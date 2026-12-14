use super::Config;
use argon_primitives::{
	treasury::{TreasuryPositionProvider, TreasuryPositionProviderWeightInfo},
	AccountCommitmentsProvider, BitcoinFissionMintingWeightInfo, BlockRewardAccountsProvider,
	BlockRewardAccountsProviderWeightInfo, MiningFrameTransitionProvider,
	MiningFrameTransitionProviderWeightInfo, PriceProvider, PriceProviderWeightInfo,
};
use pallet_prelude::*;

/// Weight functions needed for this pallet.
pub trait WeightInfo {
	fn on_finalize() -> Weight {
		Weight::zero()
	}
	fn on_initialize(scanned: u32, payout_attempts: u32) -> Weight {
		let skipped = scanned.saturating_sub(payout_attempts);
		let scan_weight =
			Self::on_initialize_scanning(skipped).saturating_sub(Self::on_initialize_scanning(0));
		Self::on_initialize_minting(payout_attempts).saturating_add(scan_weight)
	}
	fn on_initialize_scanning(scanned: u32) -> Weight;
	fn on_initialize_minting(payout_attempts: u32) -> Weight;
	fn provider_mint_requested() -> Weight;
	fn provider_mint_repaid() -> Weight;
}

type Positions<T> = <<T as Config>::PositionProvider as TreasuryPositionProvider<
	<T as frame_system::Config>::AccountId,
	<T as Config>::Balance,
>>::Weights;
type Accounts<T> = <<T as Config>::BlockRewardAccountsProvider as BlockRewardAccountsProvider<
	<T as frame_system::Config>::AccountId,
>>::Weights;
type FrameWeights<T> =
	<<T as Config>::MiningFrameProvider as MiningFrameTransitionProvider>::Weights;
type PriceWeights<T> =
	<<T as Config>::PriceProvider as PriceProvider<<T as Config>::Balance>>::Weights;

pub(crate) type CommitmentWeights<T> =
	<<T as Config>::AccountCommitments as AccountCommitmentsProvider<
		<T as frame_system::Config>::AccountId,
		<T as frame_system::Config>::RuntimeCall,
	>>::Weights;

/// Reserve the CPI read and both hooks' frame checks, plus settlement when a frame starts.
pub fn block_hooks<T: Config>() -> Weight {
	let block_weight = FrameWeights::<T>::is_new_frame_started()
		.saturating_mul(2)
		.saturating_add(PriceWeights::<T>::get_argon_cpi());
	if T::MiningFrameProvider::is_new_frame_started().is_none() {
		return block_weight
	}

	let settlement = T::WeightInfo::on_finalize()
		.saturating_add(PriceWeights::<T>::get_argon_cpi())
		.saturating_add(Positions::<T>::allocate_mining_mint())
		.saturating_add(Accounts::<T>::get_mint_rewards_cohorts())
		.saturating_add(PriceWeights::<T>::get_average_cpi_for_ticks())
		.saturating_add(PriceWeights::<T>::get_liquidity_change_needed());
	block_weight.saturating_add(settlement)
}

pub struct FissionMintingWeightAdapter<T>(PhantomData<T>);
impl<T: Config> BitcoinFissionMintingWeightInfo for FissionMintingWeightAdapter<T> {
	fn request_mint() -> Weight {
		<T as Config>::WeightInfo::provider_mint_requested()
	}

	fn record_mint_repayment() -> Weight {
		<T as Config>::WeightInfo::provider_mint_repaid()
	}
}

// For backwards compatibility and tests.
impl WeightInfo for () {
	fn on_initialize_scanning(_: u32) -> Weight {
		Weight::zero()
	}
	fn on_initialize_minting(_: u32) -> Weight {
		Weight::zero()
	}

	fn provider_mint_requested() -> Weight {
		Weight::zero()
	}

	fn provider_mint_repaid() -> Weight {
		Weight::zero()
	}
}
