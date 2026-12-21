use crate::{CommitmentTerms, Config};
use core::marker::PhantomData;
use pallet_prelude::{
	argon_primitives::{
		AccountCommitmentsProvider, AccountCommitmentsProviderWeightInfo, AccountSecurityProvider,
		AccountSecurityProviderWeightInfo, GatewayTransferObserverWeightInfo,
		LocalchainTransferObserverWeightInfo, OperationalAccountProvider,
		OperationalAccountProviderWeightInfo, PriceProvider, PriceProviderWeightInfo,
	},
	frame_system, Balance, Get, Weight,
};

pub(crate) type WalletWeights<T> = <<T as Config>::AccountSecurity as AccountSecurityProvider<
	<T as frame_system::Config>::AccountId,
>>::Weights;

type PriceWeights<T> = <<T as Config>::PriceProvider as PriceProvider<Balance>>::Weights;

pub(crate) type OperatorWeights<T> =
	<<T as Config>::OperationalAccounts as OperationalAccountProvider<
		<T as frame_system::Config>::AccountId,
	>>::Weights;

type CommitmentWeights<T> = <<T as Config>::AccountCommitments as AccountCommitmentsProvider<
	<T as frame_system::Config>::AccountId,
	<T as frame_system::Config>::RuntimeCall,
>>::Weights;

/// Full rolling terms need no operator discovery; other terms inspect every bounded group wallet.
pub fn set_commitment<T: Config>(terms: Option<CommitmentTerms>) -> Weight {
	let enrollment = T::WeightInfo::set_commitment()
		.saturating_add(WalletWeights::<T>::default_account())
		.saturating_add(WalletWeights::<T>::register_account_group());
	if terms == Some(CommitmentTerms { notice_frames: T::MaxNoticeFrames::get() }) {
		return enrollment
	}
	enrollment.saturating_add(WalletWeights::<T>::linked_accounts()).saturating_add(
		OperatorWeights::<T>::operational_account()
			.saturating_mul(T::AccountSecurity::max_linked_accounts().into()),
	)
}

/// Charge account resolution and ARGONOT valuation separately from notice storage work.
pub fn request_withdrawable_funds<T: Config>() -> Weight {
	T::WeightInfo::request_withdrawable_funds()
		.saturating_add(WalletWeights::<T>::default_account().saturating_mul(2))
		.saturating_add(PriceWeights::<T>::get_average_microgons_per_argonot())
}

pub fn commit_withdrawable_funds<T: Config>(notices: u32) -> Weight {
	T::WeightInfo::commit_withdrawable_funds(notices)
		.saturating_add(WalletWeights::<T>::default_account())
}

/// Include the sender, recipient and settlement lookups, and both payment valuations.
pub fn prepare_withdrawal<T: Config>(notices: u32) -> Weight {
	T::WeightInfo::prepare_withdrawal(notices)
		.saturating_add(WalletWeights::<T>::default_account().saturating_mul(5))
		.saturating_add(PriceWeights::<T>::get_average_microgons_per_argonot().saturating_mul(2))
}

/// Value all bounded primary and fee wallets, the exiting principal and both approved burn assets.
pub fn approve_principal_exit<T: Config>() -> Weight {
	let accounts = T::AccountSecurity::max_linked_accounts();
	T::WeightInfo::approve_principal_exit()
		.saturating_add(WalletWeights::<T>::default_account().saturating_mul(2))
		.saturating_add(PriceWeights::<T>::get_average_microgons_per_argonot().saturating_mul(3))
		.saturating_add(WalletWeights::<T>::linked_accounts())
		.saturating_add(CommitmentWeights::<T>::ensure_principal_exit_allowed(accounts))
		.saturating_add(CommitmentWeights::<T>::non_wallet_balances(accounts))
		.saturating_add(CommitmentWeights::<T>::exempt_wallet_balances(accounts))
}

/// Charge account resolution separately from the benchmarked import storage work.
pub fn import_investment<T: Config>(accounts: u32) -> Weight {
	T::WeightInfo::import_investment(accounts)
		.saturating_add(WalletWeights::<T>::default_account().saturating_mul(u64::from(accounts)))
}

pub trait WeightInfo {
	fn activate() -> Weight;
	fn import_investment(accounts: u32) -> Weight;

	fn on_referral_reward_paid() -> Weight;
	fn record_investment() -> Weight;
	fn set_commitment() -> Weight;
	fn active_commitment() -> Weight;
	fn is_fully_committed(wallets: u32) -> Weight;
	fn reward_share() -> Weight;
	fn request_withdrawable_funds() -> Weight;
	fn approve_principal_exit() -> Weight;
	fn commit_withdrawable_funds(_notices: u32) -> Weight;
	fn prepare_withdrawal(_notices: u32) -> Weight;
	fn on_transfer_out_requested() -> Weight;
	fn on_transfer_out_finalized(notices: u32) -> Weight;
	fn on_transfer_out_refunded(notices: u32) -> Weight;
	fn on_frame_start() -> Weight;
	fn check_registration() -> Weight;
	fn merge_account_records(accounts: u32) -> Weight;
}
impl WeightInfo for () {
	fn activate() -> Weight {
		Weight::zero()
	}

	fn reward_share() -> Weight {
		Weight::zero()
	}

	fn on_referral_reward_paid() -> Weight {
		Weight::zero()
	}

	fn import_investment(_: u32) -> Weight {
		Weight::zero()
	}

	fn approve_principal_exit() -> Weight {
		Weight::zero()
	}
	fn record_investment() -> Weight {
		Weight::zero()
	}

	fn active_commitment() -> Weight {
		Weight::zero()
	}
	fn is_fully_committed(_: u32) -> Weight {
		Weight::zero()
	}
	fn request_withdrawable_funds() -> Weight {
		Weight::zero()
	}
	fn commit_withdrawable_funds(_notices: u32) -> Weight {
		Weight::zero()
	}
	fn prepare_withdrawal(_notices: u32) -> Weight {
		Weight::zero()
	}
	fn on_transfer_out_requested() -> Weight {
		Weight::zero()
	}
	fn on_transfer_out_finalized(_: u32) -> Weight {
		Weight::zero()
	}
	fn on_transfer_out_refunded(_: u32) -> Weight {
		Weight::zero()
	}
	fn set_commitment() -> Weight {
		Weight::zero()
	}
	fn on_frame_start() -> Weight {
		Weight::zero()
	}
	fn check_registration() -> Weight {
		Weight::zero()
	}
	fn merge_account_records(_: u32) -> Weight {
		Weight::zero()
	}
}

/// Supplies the pallet's callback weights through the provider interfaces.
pub struct ProviderWeightAdapter<T>(PhantomData<T>);

impl<T: Config> GatewayTransferObserverWeightInfo for ProviderWeightAdapter<T> {
	fn on_transfer_in() -> Weight {
		T::WeightInfo::record_investment()
			.saturating_add(WalletWeights::<T>::default_account())
			.saturating_add(PriceWeights::<T>::get_average_microgons_per_argonot())
	}

	fn on_transfer_out_requested() -> Weight {
		T::WeightInfo::on_transfer_out_requested()
	}

	fn on_transfer_out_finalized() -> Weight {
		T::WeightInfo::on_transfer_out_finalized(T::MaxWithdrawalNotices::get())
			.saturating_add(WalletWeights::<T>::default_account())
	}

	fn on_transfer_out_refunded() -> Weight {
		let tracked = T::WeightInfo::on_transfer_out_refunded(T::MaxWithdrawalNotices::get())
			.saturating_add(WalletWeights::<T>::default_account());
		let historical = <Self as GatewayTransferObserverWeightInfo>::on_transfer_in()
			.saturating_add(T::DbWeight::get().reads_writes(1, 1));
		tracked.max(historical)
	}
}

impl<T: Config> LocalchainTransferObserverWeightInfo for ProviderWeightAdapter<T> {
	fn on_transfer_in() -> Weight {
		T::WeightInfo::record_investment().saturating_add(WalletWeights::<T>::default_account())
	}

	fn on_requested() -> Weight {
		T::WeightInfo::on_transfer_out_requested()
	}

	fn on_settled() -> Weight {
		<Self as GatewayTransferObserverWeightInfo>::on_transfer_out_refunded()
			.max(<Self as GatewayTransferObserverWeightInfo>::on_transfer_out_finalized())
	}
}

impl<T: Config> AccountCommitmentsProviderWeightInfo for ProviderWeightAdapter<T> {
	fn merge_account_records(accounts: u32) -> Weight {
		T::WeightInfo::merge_account_records(accounts).saturating_add(
			OperatorWeights::<T>::operational_account().saturating_mul(accounts.into()),
		)
	}

	fn ensure_wallet_is_empty() -> Weight {
		T::DbWeight::get().reads(3).saturating_add(Self::ensure_wallets_can_leave(1))
	}

	fn on_accounts_unlinked(accounts: u32) -> Weight {
		T::DbWeight::get()
			.reads_writes(u64::from(accounts) + 2, u64::from(accounts))
			.saturating_add(Weight::from_parts(0, 4_000 * (u64::from(accounts) + 1)))
	}

	fn ensure_wallets_can_leave(accounts: u32) -> Weight {
		T::DbWeight::get()
			.reads(2 + u64::from(accounts) * 6)
			.saturating_add(
				OperatorWeights::<T>::operational_account().saturating_mul(accounts.into()),
			)
			.saturating_add(CommitmentWeights::<T>::non_wallet_balances(accounts))
			.saturating_add(CommitmentWeights::<T>::ensure_principal_exit_allowed(accounts))
	}

	fn on_referral_reward_paid() -> Weight {
		T::WeightInfo::on_referral_reward_paid()
			.saturating_add(WalletWeights::<T>::default_account())
	}

	fn reward_share() -> Weight {
		T::WeightInfo::reward_share().saturating_add(WalletWeights::<T>::default_account())
	}

	fn is_fully_committed() -> Weight {
		T::WeightInfo::is_fully_committed(T::AccountSecurity::max_linked_accounts())
			.saturating_add(WalletWeights::<T>::default_account())
			.saturating_add(WalletWeights::<T>::linked_accounts())
	}
}
