use crate::{weights, Config, Pallet};
use core::marker::PhantomData;
use pallet_prelude::*;
use polkadot_sdk::{
	frame_support::{
		dispatch::{DispatchInfo, PostDispatchInfo},
		storage::with_storage_layer,
		traits::UnfilteredDispatchable,
	},
	sp_runtime::{traits::Dispatchable, DispatchResultWithInfo},
};

use argon_primitives::CallDispatcher;

/// Defines the runtime-local call adapter used by the extrinsic and native wrappers.
#[macro_export]
macro_rules! transactional_call {
	($name:ident, $native:ty, $handler:ty) => {
		#[derive(
			Clone,
			PartialEq,
			Eq,
			Debug,
			codec::Encode,
			codec::Decode,
			codec::DecodeWithMemTracking,
			ref_cast::RefCast,
		)]
		#[repr(transparent)]
		pub struct $name(pub $native);

		// Keep generated imports scoped to these impls, independent of the caller's imports.
		const _: () = {
			use argon_primitives::CallDispatcher;
			use polkadot_sdk::{
				frame_support::{
					dispatch::{DispatchInfo, DispatchResultWithPostInfo, GetDispatchInfo},
					traits::{IsSubType, IsType, UnfilteredDispatchable},
				},
				sp_runtime::{traits::Dispatchable, DispatchResultWithInfo},
			};
			use ref_cast::RefCast;
			use scale_info::{Type, TypeInfo};

			impl TypeInfo for $name {
				type Identity = <$native as TypeInfo>::Identity;

				fn type_info() -> Type {
					<$native as TypeInfo>::type_info()
				}
			}

			impl From<$native> for $name {
				fn from(call: $native) -> Self {
					Self(call)
				}
			}

			impl From<$name> for $native {
				fn from(call: $name) -> Self {
					call.0
				}
			}

			impl IsType<$native> for $name {
				fn from_ref(call: &$native) -> &Self {
					RefCast::ref_cast(call)
				}

				fn into_ref(&self) -> &$native {
					&self.0
				}

				fn from_mut(call: &mut $native) -> &mut Self {
					RefCast::ref_cast_mut(call)
				}

				fn into_mut(&mut self) -> &mut $native {
					&mut self.0
				}
			}

			impl<PalletCall> IsSubType<PalletCall> for $name
			where
				$native: IsSubType<PalletCall>,
			{
				fn is_sub_type(&self) -> Option<&PalletCall> {
					IsSubType::is_sub_type(&self.0)
				}
			}

			impl GetDispatchInfo for $name {
				fn get_dispatch_info(&self) -> DispatchInfo {
					let mut info = GetDispatchInfo::get_dispatch_info(&self.0);
					info.call_weight
						.saturating_accrue(<$handler as CallDispatcher<$native>>::weight(&self.0));
					info
				}
			}

			impl Dispatchable for $name {
				type RuntimeOrigin = <$native as Dispatchable>::RuntimeOrigin;
				type Config = <$native as Dispatchable>::Config;
				type Info = <$native as Dispatchable>::Info;
				type PostInfo = <$native as Dispatchable>::PostInfo;

				fn dispatch(
					self,
					origin: Self::RuntimeOrigin,
				) -> DispatchResultWithInfo<Self::PostInfo> {
					<$handler as CallDispatcher<$native>>::dispatch(self.0, origin, false)
				}
			}

			impl UnfilteredDispatchable for $name {
				type RuntimeOrigin = <$native as Dispatchable>::RuntimeOrigin;

				fn dispatch_bypass_filter(
					self,
					origin: Self::RuntimeOrigin,
				) -> DispatchResultWithPostInfo {
					<$handler as CallDispatcher<$native>>::dispatch(self.0, origin, true)
				}
			}
		};
	};
}

/// Keeps the native extension tuple's signing bytes and metadata while accepting transactional
/// calls. Withdrawal mutations run at dispatch, within each executing child's storage layer.
#[derive(Clone, PartialEq, Eq, Debug, Encode, Decode, DecodeWithMemTracking)]
pub struct CheckAccountCommitments<Call, Extension>(pub Extension, PhantomData<fn() -> Call>);

impl<Call, Extension> From<Extension> for CheckAccountCommitments<Call, Extension> {
	fn from(extension: Extension) -> Self {
		Self(extension, PhantomData)
	}
}

impl<Call: 'static, Extension: TypeInfo + 'static> TypeInfo
	for CheckAccountCommitments<Call, Extension>
{
	type Identity = Extension::Identity;

	fn type_info() -> scale_info::Type {
		Extension::type_info()
	}
}

/// Forward the native extension pipeline, including fee refunds and bare-extrinsic hooks.
/// `impl_tx_ext_default!` supplies no-op hooks rather than delegating to the wrapped pipeline.
#[macro_export]
macro_rules! forward_commitment_extension {
	([$($parameter:ident),*], $native:ty, $dispatch_call:ty, |$call:ident| $native_call:expr) => {
		const _: () = {
			use $crate::tx_extension::CheckAccountCommitments;
			use alloc::vec::Vec;
			use codec::Encode;
			use core::fmt::Debug;
			use polkadot_sdk::{
				frame_support::{dispatch::{DispatchInfo, PostDispatchInfo}, weights::Weight},
				sp_runtime::{
					traits::{
						DispatchInfoOf, DispatchOriginOf, Dispatchable, Implication, PostDispatchInfoOf,
						TransactionExtension, TransactionExtensionMetadata, ValidateResult,
					},
					transaction_validity::{TransactionSource, TransactionValidity, TransactionValidityError},
					DispatchResult,
				},
			};
			use scale_info::TypeInfo;

			impl<$($parameter),*> TransactionExtension<$dispatch_call>
				for CheckAccountCommitments<$native, Extension>
			where
				$native: Dispatchable<RuntimeOrigin = Origin, Info = DispatchInfo, PostInfo = PostDispatchInfo>
					+ Encode
					+ Clone
					+ Eq
					+ Debug
					+ TypeInfo
					+ Send
					+ Sync
					+ 'static,
				Extension: TransactionExtension<$native>,
				$dispatch_call: Dispatchable<RuntimeOrigin = Origin, Info = DispatchInfo, PostInfo = PostDispatchInfo>
					+ Encode,
			{
				const IDENTIFIER: &'static str = Extension::IDENTIFIER;
				type Implicit = Extension::Implicit;
				type Val = Extension::Val;
				type Pre = Extension::Pre;

				fn implicit(&self) -> Result<Self::Implicit, TransactionValidityError> {
					self.0.implicit()
				}

				fn metadata() -> Vec<TransactionExtensionMetadata> {
					Extension::metadata()
				}

				fn weight(&self, $call: &$dispatch_call) -> Weight {
					self.0.weight($native_call)
				}

				fn validate(
					&self,
					origin: DispatchOriginOf<$dispatch_call>,
					$call: &$dispatch_call,
					info: &DispatchInfoOf<$dispatch_call>,
					len: usize,
					implicit: Self::Implicit,
					implication: &impl Implication,
					source: TransactionSource,
				) -> ValidateResult<Self::Val, $dispatch_call> {
					self.0.validate(origin, $native_call, info, len, implicit, implication, source)
				}

				fn prepare(
					self,
					val: Self::Val,
					origin: &DispatchOriginOf<$dispatch_call>,
					$call: &$dispatch_call,
					info: &DispatchInfoOf<$dispatch_call>,
					len: usize,
				) -> Result<Self::Pre, TransactionValidityError> {
					self.0.prepare(val, origin, $native_call, info, len)
				}

				fn post_dispatch_details(
					pre: Self::Pre,
					info: &DispatchInfoOf<$dispatch_call>,
					post_info: &PostDispatchInfoOf<$dispatch_call>,
					len: usize,
					result: &DispatchResult,
				) -> Result<Weight, TransactionValidityError> {
					Extension::post_dispatch_details(pre, info, post_info, len, result)
				}

				fn post_dispatch(
					pre: Self::Pre,
					info: &DispatchInfoOf<$dispatch_call>,
					post_info: &mut PostDispatchInfoOf<$dispatch_call>,
					len: usize,
					result: &DispatchResult,
				) -> Result<(), TransactionValidityError> {
					Extension::post_dispatch(pre, info, post_info, len, result)
				}

				fn bare_validate(
					$call: &$dispatch_call,
					info: &DispatchInfoOf<$dispatch_call>,
					len: usize,
				) -> TransactionValidity {
					Extension::bare_validate($native_call, info, len)
				}

				fn bare_validate_and_prepare(
					$call: &$dispatch_call,
					info: &DispatchInfoOf<$dispatch_call>,
					len: usize,
				) -> Result<(), TransactionValidityError> {
					Extension::bare_validate_and_prepare($native_call, info, len)
				}

				fn bare_post_dispatch(
					info: &DispatchInfoOf<$dispatch_call>,
					post_info: &mut PostDispatchInfoOf<$dispatch_call>,
					len: usize,
					result: &DispatchResult,
				) -> Result<(), TransactionValidityError> {
					Extension::bare_post_dispatch(info, post_info, len, result)
				}
			}
		};
	};
}

forward_commitment_extension!([Call, Extension, Origin], Call, Call, |call| call);

impl<T: Config> CallDispatcher<T::RuntimeCall> for Pallet<T>
where
	T::RuntimeCall: UnfilteredDispatchable<RuntimeOrigin = T::RuntimeOrigin>
		+ Dispatchable<Info = DispatchInfo, PostInfo = PostDispatchInfo>,
{
	fn dispatch(
		call: T::RuntimeCall,
		origin: T::RuntimeOrigin,
		bypass_filter: bool,
	) -> DispatchResultWithInfo<PostDispatchInfo> {
		if !Self::is_withdrawal(&call) {
			return if bypass_filter {
				call.dispatch_bypass_filter(origin)
			} else {
				call.dispatch(origin)
			}
		}
		with_storage_layer(|| {
			let withdrawal = if let Some(account) = origin.as_signer() {
				Self::prepare_withdrawal(account, &call)?
			} else {
				None
			};

			let mut result = if bypass_filter {
				call.dispatch_bypass_filter(origin)
			} else {
				call.dispatch(origin)
			};
			let post_info = match &mut result {
				Ok(post_info) => post_info,
				Err(error) => &mut error.post_info,
			};
			if let Some(weight) = &mut post_info.actual_weight {
				weight.saturating_accrue(weights::prepare_withdrawal::<T>(
					T::MaxWithdrawalNotices::get(),
				));
			}
			let post_info = result?;
			if let Some(withdrawal) = withdrawal {
				Self::finish_withdrawal(withdrawal)?;
			}
			Ok(post_info)
		})
	}

	fn weight(call: &T::RuntimeCall) -> Weight {
		if Self::is_withdrawal(call) {
			weights::prepare_withdrawal::<T>(T::MaxWithdrawalNotices::get())
		} else {
			Weight::zero()
		}
	}
}
