use crate::Config;
use argon_primitives::{
	treasury::{TreasuryPositionProvider, TreasuryPositionProviderWeightInfo},
	vault::{BitcoinVaultProvider, BitcoinVaultProviderWeightInfo},
	AccountCommitmentsProvider, AccountCommitmentsProviderWeightInfo, BitcoinFissionsProvider,
	BitcoinFissionsProviderWeightInfo, CrosschainTransferProvider,
	CrosschainTransferProviderWeightInfo, MiningSlotProvider, MiningSlotProviderWeightInfo,
	OperationalAccountProviderWeightInfo, OperationalAccountsHookWeightInfo,
	OperationalRegistrationHook, OperationalRegistrationHookWeightInfo, OperationalRewardsPayer,
	OperationalRewardsPayerWeightInfo, TickProvider, TickProviderWeightInfo, TreasuryPoolProvider,
	TreasuryPoolProviderWeightInfo,
};
use core::marker::PhantomData;
use pallet_prelude::*;

/// Weight functions needed for this pallet.
pub trait WeightInfo {
	fn provider_default_account() -> Weight {
		Weight::zero()
	}

	fn provider_unclaimed_activation_grant() -> Weight;

	fn provider_upstream_vault() -> Weight {
		Weight::zero()
	}
	fn register() -> Weight;
	fn set_name() -> Weight;
	fn set_reward_config() -> Weight;
	fn force_set_progress() -> Weight;
	fn activate() -> Weight;
	fn claim_rewards() -> Weight;
	fn on_vault_created() -> Weight;
	fn on_vault_bitcoin_lock_funded() -> Weight;
	fn on_mining_seat_won() -> Weight;
	fn on_frame_start(ready_count: u32) -> Weight;
	fn on_account_bitcoin_amount_updated() -> Weight;
	fn on_account_vault_bond_total_updated() -> Weight;
	fn on_account_uniswap_argon_transfers_in_updated() -> Weight;
}

type VaultProviderWeights<T> = <<T as Config>::VaultProvider as BitcoinVaultProvider>::Weights;
type RegistrationHookWeights<T> =
	<<T as Config>::OperationalRegistrationHook as OperationalRegistrationHook<
		<T as frame_system::Config>::AccountId,
	>>::Weights;
type MiningSlotProviderWeights<T> = <<T as Config>::MiningSlotProvider as MiningSlotProvider<
	<T as frame_system::Config>::AccountId,
>>::Weights;
type CrosschainTransferProviderWeights<T> =
	<<T as Config>::CrosschainTransferProvider as CrosschainTransferProvider<
		<T as frame_system::Config>::AccountId,
	>>::Weights;
type TreasuryPoolProviderWeights<T> =
	<<T as Config>::TreasuryPoolProvider as TreasuryPoolProvider<
		<T as frame_system::Config>::AccountId,
	>>::Weights;
type BitcoinFissionsProviderWeights<T> =
	<<T as Config>::BitcoinFissionsProvider as BitcoinFissionsProvider<
		<T as frame_system::Config>::AccountId,
		<T as Config>::Balance,
	>>::Weights;
type TickProviderWeights<T> =
	<<T as Config>::TickProvider as TickProvider<<T as frame_system::Config>::Block>>::Weights;

#[allow(clippy::type_complexity)]
pub struct WithProviderWeights<
	T,
	Base,
	VaultProviderWeight = VaultProviderWeights<T>,
	MiningSlotProviderWeight = MiningSlotProviderWeights<T>,
	CrosschainTransferWeight = CrosschainTransferProviderWeights<T>,
	TreasuryPoolProviderWeight = TreasuryPoolProviderWeights<T>,
	BitcoinFissionsProviderWeight = BitcoinFissionsProviderWeights<T>,
	TickProviderWeight = TickProviderWeights<T>,
>(
	PhantomData<(
		T,
		Base,
		VaultProviderWeight,
		MiningSlotProviderWeight,
		CrosschainTransferWeight,
		TreasuryPoolProviderWeight,
		BitcoinFissionsProviderWeight,
		TickProviderWeight,
	)>,
);
impl<
		T,
		Base,
		VaultProviderWeight,
		MiningSlotProviderWeight,
		CrosschainTransferWeight,
		TreasuryPoolProviderWeight,
		BitcoinFissionsProviderWeight,
		TickProviderWeight,
	> WeightInfo
	for WithProviderWeights<
		T,
		Base,
		VaultProviderWeight,
		MiningSlotProviderWeight,
		CrosschainTransferWeight,
		TreasuryPoolProviderWeight,
		BitcoinFissionsProviderWeight,
		TickProviderWeight,
	>
where
	T: Config,
	Base: WeightInfo,
	VaultProviderWeight: BitcoinVaultProviderWeightInfo,
	MiningSlotProviderWeight: MiningSlotProviderWeightInfo,
	CrosschainTransferWeight: CrosschainTransferProviderWeightInfo,
	TreasuryPoolProviderWeight: TreasuryPoolProviderWeightInfo,
	BitcoinFissionsProviderWeight: BitcoinFissionsProviderWeightInfo,
	TickProviderWeight: TickProviderWeightInfo,
{
	fn provider_default_account() -> Weight {
		Base::provider_default_account()
	}

	fn provider_unclaimed_activation_grant() -> Weight {
		Base::provider_unclaimed_activation_grant()
	}

	fn provider_upstream_vault() -> Weight {
		Base::provider_upstream_vault()
			.saturating_add(VaultProviderWeight::get_registration_vault_data())
	}

	fn register() -> Weight {
		Base::register()
			.saturating_add(RegistrationHookWeights::<T>::on_operational_registration())
			.saturating_add(<T::PositionProvider as TreasuryPositionProvider<
				T::AccountId,
				T::Balance,
			>>::Weights::operational_account_registered())
			.saturating_add(VaultProviderWeight::get_registration_vault_data())
			.saturating_add(BitcoinFissionsProviderWeight::get_account_fission_liquidity())
			.saturating_add(MiningSlotProviderWeight::has_active_rewards_account_seat())
			.saturating_add(TreasuryPoolProviderWeight::active_account_vault_bond_amount())
			.saturating_add(CrosschainTransferWeight::is_crosschain_activated().saturating_mul(2))
			.saturating_add(CrosschainTransferWeight::account_transfer_totals().saturating_mul(3))
	}

	fn set_reward_config() -> Weight {
		Base::set_reward_config()
	}

	fn set_name() -> Weight {
		Base::set_name().saturating_add(TickProviderWeight::current_tick())
	}

	fn force_set_progress() -> Weight {
		Base::force_set_progress()
	}

	fn activate() -> Weight {
		Base::activate()
			.saturating_add(VaultProviderWeight::get_registration_vault_data())
			.saturating_add(VaultProviderWeight::account_became_operational())
			.saturating_add(CrosschainTransferWeight::is_crosschain_activated().saturating_mul(3))
	}

	fn claim_rewards() -> Weight {
		Base::claim_rewards()
			.saturating_add(<T::AccountCommitments as AccountCommitmentsProvider<
				T::AccountId,
				T::RuntimeCall,
			>>::Weights::on_referral_reward_paid())
			.saturating_add(<T::OperationalRewardsPayer as OperationalRewardsPayer<
				T::AccountId,
				T::Balance,
			>>::Weights::claim_reward())
	}

	fn on_vault_created() -> Weight {
		Base::on_vault_created()
	}

	fn on_vault_bitcoin_lock_funded() -> Weight {
		Base::on_vault_bitcoin_lock_funded()
	}

	fn on_mining_seat_won() -> Weight {
		Base::on_mining_seat_won()
	}

	fn on_frame_start(ready_count: u32) -> Weight {
		Base::on_frame_start(ready_count)
	}

	fn on_account_bitcoin_amount_updated() -> Weight {
		Base::on_account_bitcoin_amount_updated()
			.saturating_add(CrosschainTransferWeight::is_crosschain_activated().saturating_mul(2))
	}

	fn on_account_vault_bond_total_updated() -> Weight {
		Base::on_account_vault_bond_total_updated()
			.saturating_add(CrosschainTransferWeight::is_crosschain_activated().saturating_mul(2))
	}

	fn on_account_uniswap_argon_transfers_in_updated() -> Weight {
		Base::on_account_uniswap_argon_transfers_in_updated()
			.saturating_add(CrosschainTransferWeight::is_crosschain_activated().saturating_mul(2))
			.saturating_add(CrosschainTransferWeight::account_transfer_totals().saturating_mul(3))
	}
}

pub struct ProviderWeightAdapter<T>(PhantomData<T>);

impl<T: Config> AccountCommitmentsProviderWeightInfo for ProviderWeightAdapter<T> {
	fn non_wallet_balances(accounts: u32) -> Weight {
		T::WeightInfo::provider_unclaimed_activation_grant().saturating_mul(accounts.into())
	}
}

impl<T: Config> OperationalAccountProviderWeightInfo for ProviderWeightAdapter<T> {
	fn default_account() -> Weight {
		T::WeightInfo::provider_default_account()
	}

	fn unclaimed_activation_grant() -> Weight {
		T::WeightInfo::provider_unclaimed_activation_grant()
	}

	fn operational_account() -> Weight {
		T::WeightInfo::provider_upstream_vault()
	}
	fn upstream_vault() -> Weight {
		T::WeightInfo::provider_upstream_vault()
	}
	fn is_eligible() -> Weight {
		T::DbWeight::get().reads(3)
	}
}

// For backwards compatibility and tests.
impl WeightInfo for () {
	fn provider_unclaimed_activation_grant() -> Weight {
		Weight::zero()
	}

	fn register() -> Weight {
		Weight::zero()
	}
	fn set_name() -> Weight {
		Weight::zero()
	}
	fn set_reward_config() -> Weight {
		Weight::zero()
	}
	fn force_set_progress() -> Weight {
		Weight::zero()
	}
	fn activate() -> Weight {
		Weight::zero()
	}
	fn claim_rewards() -> Weight {
		Weight::zero()
	}
	fn on_vault_created() -> Weight {
		Weight::zero()
	}
	fn on_vault_bitcoin_lock_funded() -> Weight {
		Weight::zero()
	}
	fn on_mining_seat_won() -> Weight {
		Weight::zero()
	}
	fn on_frame_start(_ready_count: u32) -> Weight {
		Weight::zero()
	}
	fn on_account_bitcoin_amount_updated() -> Weight {
		Weight::zero()
	}
	fn on_account_vault_bond_total_updated() -> Weight {
		Weight::zero()
	}
	fn on_account_uniswap_argon_transfers_in_updated() -> Weight {
		Weight::zero()
	}
}

impl<T: Config> OperationalAccountsHookWeightInfo for ProviderWeightAdapter<T> {
	fn vault_created() -> Weight {
		T::WeightInfo::on_vault_created()
	}
	fn vault_bitcoin_lock_funded() -> Weight {
		T::WeightInfo::on_vault_bitcoin_lock_funded()
	}
	fn mining_seat_won() -> Weight {
		T::WeightInfo::on_mining_seat_won()
	}
	fn account_bitcoin_amount_changed() -> Weight {
		T::WeightInfo::on_account_bitcoin_amount_updated()
	}
	fn account_vault_bond_total_updated() -> Weight {
		T::WeightInfo::on_account_vault_bond_total_updated()
	}
	fn account_uniswap_argon_transfers_in_updated() -> Weight {
		T::WeightInfo::on_account_uniswap_argon_transfers_in_updated()
	}
}
