#![cfg_attr(not(feature = "std"), no_std)]

extern crate alloc;
extern crate core;

#[cfg(feature = "runtime-benchmarks")]
mod benchmarking;
mod check_fee_wrapper;
#[cfg(test)]
mod mock;
#[cfg(test)]
mod test;
pub mod weights;

use argon_primitives::TxSponsor;
pub use check_fee_wrapper::*;
use core::marker::PhantomData;
use frame_support::traits::OriginTrait;
pub use pallet::*;
use pallet_prelude::*;
pub use weights::*;

/// Runtime-owned fee access for a complete submission. Native dispatch keeps its authority;
/// this filter only selects fee treatment and rejects requests already satisfied on chain.
pub trait FeeCallFilter<T: Config> {
	/// Reject requests already satisfied on chain; repeated immediately before charging.
	fn ensure_fresh(
		call: &T::RuntimeCall,
		signer: Option<&T::AccountId>,
	) -> Result<(), TransactionValidityError>;
	/// Select a whole-submission pool key without reserving skipped children's keys.
	fn pool_key(call: &T::RuntimeCall, signer: Option<&T::AccountId>) -> Option<Vec<u8>>;
	/// Select an explicitly authorized fee payer without changing the dispatch origin.
	fn sponsor(
		signer: &T::AccountId,
		call: &T::RuntimeCall,
	) -> Option<TxSponsor<T::AccountId, T::Balance>>;
	/// Whether successful outer dispatch qualifies for a transaction-fee refund.
	fn refund_fee_on_success(call: &T::RuntimeCall) -> bool;
	/// Full inspection cost, including the inclusion-time freshness recheck.
	fn weight(call: &T::RuntimeCall) -> Weight;

	#[cfg(feature = "runtime-benchmarks")]
	fn benchmark_sponsor_call(
		_signer: &T::AccountId,
		_real: &T::AccountId,
		_calls: u32,
	) -> Option<T::RuntimeCall> {
		None
	}
	#[cfg(feature = "runtime-benchmarks")]
	fn benchmark_refund_call(_calls: u32) -> Option<T::RuntimeCall> {
		None
	}
}

#[frame_support::pallet]
pub mod pallet {
	use super::*;
	use pallet_prelude::argon_primitives::{
		CallTxPoolKeyProvider, CallTxValidityProvider, CurrentTransactionFeeProvider,
		CurrentTransactionFeeProviderWeightInfo, FeelessCallTxPoolKeyProvider,
		FeelessCallWeightInfo,
	};

	#[pallet::config]
	pub trait Config: polkadot_sdk::frame_system::Config {
		type WeightInfo: WeightInfo;

		/// Owning-pallet weights for FRAME's `feeless_if` checks.
		type FeelessCallWeights: FeelessCallWeightInfo<Self::RuntimeCall>;

		type Balance: AtLeast32BitUnsigned
			+ codec::FullCodec
			+ Copy
			+ MaybeSerializeDeserialize
			+ DecodeWithMemTracking
			+ core::fmt::Debug
			+ Default
			+ From<u128>
			+ Into<u128>
			+ TypeInfo
			+ MaxEncodedLen;

		/// Provides DoS protection for Feeless keys where you can supply a unique key to each type
		/// to prevent multiple instances from entering the tx pool
		type FeelessCallTxPoolKeyProviders: FeelessCallTxPoolKeyProvider<Self::RuntimeCall>;

		/// Owning pallets that supply pool keys after the call filter resolves native wrappers.
		type CallTxPoolKeyProviders: CallTxPoolKeyProvider<Self::RuntimeCall, Self::AccountId>;

		/// Owning pallets that check freshness after the call filter resolves native wrappers.
		type CallTxValidityProviders: CallTxValidityProvider<Self::RuntimeCall, Self::AccountId>;

		/// Resolve fee access through the runtime's shared call traversal.
		type CallFilter: FeeCallFilter<Self>;
	}

	#[pallet::pallet]
	pub struct Pallet<T>(_);

	#[pallet::error]
	pub enum Error<T> {
		/// The requested tip + fee is higher than the maximum allowed by the sponsor
		SponsoredFeeTooHigh,
	}

	#[pallet::event]
	#[pallet::generate_deposit(pub(super) fn deposit_event)]
	pub enum Event<T: Config> {
		/// A transaction fee was skipped.
		FeeSkipped { origin: <T::RuntimeOrigin as OriginTrait>::PalletsOrigin },
		/// A transaction fee was delegated
		FeeDelegated {
			origin: <T::RuntimeOrigin as OriginTrait>::PalletsOrigin,
			from: T::AccountId,
			to: T::AccountId,
		},
	}

	pub struct CurrentTransactionFeeWeightAdapter<T>(PhantomData<T>);
	impl<T: Config> CurrentTransactionFeeProviderWeightInfo for CurrentTransactionFeeWeightAdapter<T> {
		fn current_transaction_fee() -> Weight {
			T::DbWeight::get().reads(1)
		}
	}

	impl<T> CurrentTransactionFeeProvider<T::Balance> for Pallet<T>
	where
		T: Config + pallet_transaction_payment::Config,
		<<<T as pallet_transaction_payment::Config>::OnChargeTransaction as pallet_transaction_payment::TxCreditHold<
			T,
		>>::Credit as frame_support::traits::SuppressedDrop>::Inner:
			frame_support::traits::Imbalance<T::Balance>,
	{
		type Weights = CurrentTransactionFeeWeightAdapter<T>;

		fn reimbursable_fee() -> Option<T::Balance> {
			let fee = pallet_transaction_payment::Pallet::<T>::remaining_txfee::<T::Balance>();
			(fee != T::Balance::default()).then_some(fee)
		}
	}
}
