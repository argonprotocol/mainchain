// Error code for InvalidTransaction::Custom when sponsored fee is too high
const INVALID_TX_SPONSORED_FEE_TOO_HIGH: u8 = 1;
use crate::{
	pallet::{Config, Event, Pallet},
	FeeCallFilter, WeightInfo as _,
};
use alloc::vec::Vec;
use codec::EncodeLike;
use frame_support::dispatch::{CheckIfFeeless, DispatchInfo, PostDispatchInfo};
use pallet_prelude::{
	argon_primitives::{FeelessCallTxPoolKeyProvider, FeelessCallWeightInfo, TxSponsor},
	sp_runtime::traits::{
		DispatchOriginOf, Implication, PostDispatchInfoOf, TransactionExtension, Zero,
	},
	Decode, DecodeWithMemTracking, DispatchInfoOf, DispatchResult, Encode, OriginFor, OriginTrait,
	TransactionSource, TransactionValidityError, ValidTransaction, ValidateResult, Weight, *,
};
use pallet_transaction_payment::OnChargeTransaction;
use scale_info::{StaticTypeInfo, TypeInfo};
use sp_runtime::traits;
use Intermediate::*;

/// A [`TransactionExtension`] that checks if a call can be feeless and allows protecting against
/// dos by providing a unique tx pool key
#[derive(Encode, Decode, DecodeWithMemTracking, Clone, Eq, PartialEq)]
pub struct CheckFeeWrapper<T, S>(pub S, core::marker::PhantomData<T>);

// Make this extension "invisible" from the outside (ie metadata type information)
impl<T, S: StaticTypeInfo> TypeInfo for CheckFeeWrapper<T, S> {
	type Identity = S;
	fn type_info() -> scale_info::Type {
		S::type_info()
	}
}

impl<T, S: Encode> core::fmt::Debug for CheckFeeWrapper<T, S> {
	#[cfg(feature = "std")]
	fn fmt(&self, f: &mut core::fmt::Formatter) -> core::fmt::Result {
		write!(f, "CheckFeelessCall<{:?}>", self.0.encode())
	}
	#[cfg(not(feature = "std"))]
	fn fmt(&self, _: &mut core::fmt::Formatter) -> core::fmt::Result {
		Ok(())
	}
}

impl<T, S> From<S> for CheckFeeWrapper<T, S> {
	fn from(s: S) -> Self {
		Self(s, core::marker::PhantomData)
	}
}

pub enum Intermediate<T, O, A> {
	/// The wrapped extension should be applied.
	RequiresFee {
		inner: T,
		transaction_origin: O,
		delegated_origin: O,
		tx_sponsor: A,
		refund_fee_on_success: bool,
	},
	/// The wrapped extension should be skipped.
	Feeless { origin: O, inner_weight: Weight },
}

impl<T: Config + pallet_transaction_payment::Config, S> CheckFeeWrapper<T, S> {
	pub(crate) fn insert_pool_key(keys: &mut Vec<Vec<u8>>, key: Vec<u8>) {
		if !keys.contains(&key) {
			keys.push(key);
		}
	}

	fn fee_control_weight(call: &RuntimeCallOf<T>) -> Weight {
		<T as Config>::WeightInfo::regular()
			.saturating_add(T::CallFilter::weight(call))
			.saturating_add(<T as Config>::WeightInfo::pool_key_insertion(1))
			.saturating_add(T::FeelessCallWeights::is_feeless(call))
			// The origin is unavailable here; reserve the post-dispatch event path.
			.saturating_add(<T as Config>::WeightInfo::post_event())
	}
}

type RuntimeCallOf<T> = <T as frame_system::Config>::RuntimeCall;
impl<T, S> TransactionExtension<RuntimeCallOf<T>> for CheckFeeWrapper<T, S>
where
	T: Config + pallet_transaction_payment::Config + Send + Sync,
	RuntimeCallOf<T>: CheckIfFeeless<Origin = OriginFor<T>>
		+ Dispatchable<Info = DispatchInfo, PostInfo = PostDispatchInfo>,
	<<T as pallet_transaction_payment::Config>::OnChargeTransaction as OnChargeTransaction<T>>::Balance:
		EncodeLike<T::Balance> + From<T::Balance> + Into<T::Balance>,
	S: TransactionExtension<RuntimeCallOf<T>, Pre = pallet_transaction_payment::Pre<T>, Val = pallet_transaction_payment::Val<T>>,
	<T as pallet_prelude::frame_system::Config>::RuntimeOrigin: pallet_prelude::Debug,
{

	// From the outside this extension should be "invisible", because it just extends the wrapped
	// extension with an extra check in `pre_dispatch` and `post_dispatch`. Thus, we should forward
	// the identifier of the wrapped extension to let wallets see this extension as it would only be
	// the wrapped extension itself.
	const IDENTIFIER: &'static str = S::IDENTIFIER;
	type Implicit = S::Implicit;

	fn implicit(&self) -> Result<Self::Implicit, TransactionValidityError> {
		self.0.implicit()
	}

	fn metadata() -> Vec<traits::TransactionExtensionMetadata> {
		S::metadata()
	}
	type Val = Intermediate<S::Val, DispatchOriginOf<RuntimeCallOf<T>>, Option<TxSponsor<<T as frame_system::Config>::AccountId, T::Balance>>>;
	type Pre = Intermediate<S::Pre, DispatchOriginOf<RuntimeCallOf<T>>, Option<TxSponsor<<T as frame_system::Config>::AccountId, T::Balance>>>;

	fn weight(&self, call: &RuntimeCallOf<T>) -> Weight {
		self.0.weight(call).saturating_add(Self::fee_control_weight(call))
	}

	fn validate(
		&self,
		origin: DispatchOriginOf<RuntimeCallOf<T>>,
		call: &RuntimeCallOf<T>,
		info: &DispatchInfoOf<RuntimeCallOf<T>>,
		len: usize,
		self_implicit: S::Implicit,
		inherited_implication: &impl Implication,
		source: TransactionSource,
	) -> ValidateResult<Self::Val, RuntimeCallOf<T>> {
		let signer = origin.as_signer();
		T::CallFilter::ensure_fresh(call, signer)?;
		let general_pool_key = T::CallFilter::pool_key(call, signer);
		if call.is_feeless(&origin) {
			let synthetic_fee =
				pallet_transaction_payment::Pallet::<T>::compute_fee(len as u32, info, Zero::zero());
			let mut validity = ValidTransaction {
				priority: pallet_transaction_payment::ChargeTransactionPayment::<T>::get_priority(
					info,
					len,
					Zero::zero(),
					synthetic_fee,
				),
				..Default::default()
			};

			if let Some(key) = general_pool_key {
				Self::insert_pool_key(&mut validity.provides, key);
			}
			if let Some(key) = T::FeelessCallTxPoolKeyProviders::key_for(call) {
				Self::insert_pool_key(&mut validity.provides, key);
			}

			Ok((
				validity,
				Feeless { origin: origin.clone(), inner_weight: Weight::zero() },
				origin,
			))
		} else {
			let mut delegated_origin = origin.clone();
			let mut tx_sponsor = None;
			// The injected policy owns the transaction shapes eligible for a refund.
			let refund_fee_on_success =
				T::CallFilter::refund_fee_on_success(call);

			if let Some(signer) = origin.as_signer() {
				let sponsor = T::CallFilter::sponsor(signer, call);

				if let Some(sponsor) = sponsor {
					log::debug!("fee sponsor detected: payer={:?}", sponsor.payer);
					delegated_origin.set_caller_from_signed(sponsor.payer.clone());
					tx_sponsor = Some(sponsor);
				}
			}

			let (mut validity, inner_val, _) = self.0.validate(
				delegated_origin.clone(),
				call,
				info,
				len,
				self_implicit,
				inherited_implication,
				source,
			)?;
			if let Some(max_fee_with_tip) = tx_sponsor.as_ref().and_then(|sp| sp.max_fee_with_tip)
				&& let pallet_transaction_payment::Val::<T>::Charge { fee_with_tip, .. } =
					&inner_val
			{
				let total_fee: T::Balance = (*fee_with_tip).into();
				if total_fee > max_fee_with_tip {
					return Err(TransactionValidityError::Invalid(
						InvalidTransaction::Custom(INVALID_TX_SPONSORED_FEE_TOO_HIGH),
					));
				}
			}

			if let Some(key) = general_pool_key {
				Self::insert_pool_key(&mut validity.provides, key);
			}
			if let Some(key) = tx_sponsor.as_ref().and_then(|sponsor| sponsor.unique_tx_key.clone())
			{
				Self::insert_pool_key(&mut validity.provides, key);
			}

			Ok((
				validity,
				RequiresFee {
					inner: inner_val,
					transaction_origin: origin.clone(),
					delegated_origin,
					tx_sponsor,
					refund_fee_on_success,
				},
				origin,
			))
		}
	}

	fn prepare(
		self,
		val: Self::Val,
		origin: &DispatchOriginOf<RuntimeCallOf<T>>,
		call: &RuntimeCallOf<T>,
		info: &DispatchInfoOf<RuntimeCallOf<T>>,
		len: usize,
	) -> Result<Self::Pre, TransactionValidityError> {
		T::CallFilter::ensure_fresh(call, origin.as_signer())?;

		match val {
			RequiresFee {
				inner,
				transaction_origin,
				delegated_origin,
				tx_sponsor,
				refund_fee_on_success,
			} => {
				let res = self.0.prepare(inner, &delegated_origin, call, info, len)?;
				Ok(RequiresFee {
					inner: res,
					transaction_origin,
					delegated_origin,
					tx_sponsor,
					refund_fee_on_success,
				})
			},
			Feeless { origin, .. } => {
				let inner_weight = self.0.weight(call);
				Ok(Feeless { origin, inner_weight })
			},
		}
	}

	fn post_dispatch_details(
		pre: Self::Pre,
		info: &DispatchInfoOf<RuntimeCallOf<T>>,
		post_info: &PostDispatchInfoOf<RuntimeCallOf<T>>,
		len: usize,
		result: &DispatchResult,
	) -> Result<Weight, TransactionValidityError> {
		match pre {
			RequiresFee {
				inner: pre,
				transaction_origin,
				delegated_origin: _,
				tx_sponsor,
				refund_fee_on_success,
			} => {
				let delegation = tx_sponsor.zip(transaction_origin.as_signer());
				let event_weight_refund = if delegation.is_some() {
					Weight::zero()
				} else {
					<T as Config>::WeightInfo::post_event()
				};

				// Payment settles fees before FRAME applies this extension's weight refund.
				let mut adjusted_post_info = *post_info;
				adjusted_post_info.actual_weight = Some(
					post_info.calc_actual_weight(info).saturating_sub(event_weight_refund),
				);
				if refund_fee_on_success && result.is_ok() {
					adjusted_post_info.pays_fee = Pays::No;
				}
				let inner_refund =
					S::post_dispatch_details(pre, info, &adjusted_post_info, len, result)?;

				if let Some((sponsor, from)) = delegation {
					Pallet::<T>::deposit_event(Event::<T>::FeeDelegated {
						origin: transaction_origin.clone().into_caller(),
						from: from.clone(),
						to: sponsor.payer,
					});
				}
				Ok(inner_refund.saturating_add(event_weight_refund))
			},
			Feeless { origin, inner_weight } => {
				Pallet::<T>::deposit_event(Event::<T>::FeeSkipped {
					origin: origin.into_caller(),
				});
				Ok(inner_weight)
			},
		}
	}
}
