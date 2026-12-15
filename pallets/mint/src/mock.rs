use pallet_balances::AccountData;
use pallet_prelude::*;

use crate as pallet_mint;
use crate::{MintIndex, MintedBitcoinMicrogons, PendingBitcoinMint, PendingBitcoinMintsByIndex};
use argon_primitives::{
	treasury::{
		BitcoinLockPosition, NetworkPositionQuantities, PositionQuantities, PositionQuantity,
		TreasuryPositionProvider, UpstreamPosition,
	},
	AccountCommitmentsProvider, AccountCommitmentsProviderWeightInfo, BlockRewardAccountsProvider,
	PriceProvider, VaultId,
};
use frame_support::traits::fungible::Unbalanced;
use pallet_prelude::argon_primitives::{MiningFrameProvider, MiningFrameTransitionProvider};

type Block = frame_system::mocking::MockBlock<Test>;

// Configure a mock runtime to test the pallet.
frame_support::construct_runtime!(
	pub enum Test
	{
		System: frame_system,
		Balances: pallet_balances,
		Mint: pallet_mint
	}
);

#[derive_impl(frame_system::config_preludes::TestDefaultConfig as frame_system::DefaultConfig)]
impl frame_system::Config for Test {
	type Block = Block;
	type AccountData = AccountData<Balance>;
}

parameter_types! {
	pub static ExistentialDeposit: Balance = 10;
}

impl pallet_balances::Config for Test {
	type MaxLocks = ();
	type MaxReserves = ();
	type ReserveIdentifier = ();
	type Balance = Balance;
	type RuntimeEvent = RuntimeEvent;
	type DustRemoval = ();
	type ExistentialDeposit = ExistentialDeposit;
	type AccountStore = System;
	type WeightInfo = ();
	type FreezeIdentifier = ();
	type MaxFreezes = ();
	type RuntimeHoldReason = RuntimeHoldReason;
	type RuntimeFreezeReason = RuntimeFreezeReason;
	type DoneSlashHandler = ();
}

parameter_types! {
	pub static MaxPendingMintsPerUtxo: u32 = 50;
	pub static MaxPendingMintPayoutWindowSize: u32 = 1_000;
	pub static MaxBelowTargetBitcoinMintWeightPerBlock: Weight = Weight::MAX;
	pub static BitcoinMintPayoutPercentPerFrame: Percent = Percent::from_percent(10);
	pub static BitcoinPricePerUsd: Option<FixedU128> = Some(FixedU128::from_float(62000.00));
	pub static ArgonPricePerUsd: Option<FixedU128> = Some(FixedU128::from_float(1.00));
	pub static ArgonCPI: Option<argon_primitives::ArgonCPI> = Some(FixedI128::from_float(-1.00));
	pub static AverageCPI: argon_primitives::ArgonCPI = FixedI128::from_float(-1.00);
	pub const MiningFundingAccount: u64 = 98;
	pub storage MiningAllocations: Vec<(FrameId, Balance, u32)> = vec![];
	pub storage LastMiningAllocationFrame: Option<FrameId> = None;
	pub static RejectMiningFunding: bool = false;
	pub static MinerRewardsAccounts: Vec<(u64, FrameId)> = vec![];
	pub static ArgonCirculation: Balance = 100_000;
	pub static CurrentFrameId: FrameId = 1;
	pub static IsNewFrameStart: Option<u64> = None;
	pub static MaxMiners: u32 = 1000;
	pub static FullyCommittedAccounts: Vec<u64> = vec![];
	pub static NextMiningTick: Tick = 10;
	pub static MiningFrameTicks: (Tick, Tick) = (0, 10);
}

pub struct StaticMiningFrameProvider;
impl MiningFrameTransitionProvider for StaticMiningFrameProvider {
	type Weights = ();

	fn is_new_frame_started() -> Option<FrameId> {
		IsNewFrameStart::get()
	}
	fn get_current_frame_id() -> FrameId {
		CurrentFrameId::get()
	}
}
impl MiningFrameProvider for StaticMiningFrameProvider {
	fn get_next_frame_tick() -> Tick {
		NextMiningTick::get()
	}

	fn is_seat_bidding_started() -> bool {
		true
	}
	fn get_tick_range_for_frame(_frame_id: FrameId) -> Option<(Tick, Tick)> {
		Some(MiningFrameTicks::get())
	}
}
pub struct StaticPriceProvider;
impl PriceProvider<Balance> for StaticPriceProvider {
	type Weights = ();

	fn get_argon_cpi() -> Option<argon_primitives::ArgonCPI> {
		ArgonCPI::get()
	}
	fn get_latest_argon_price_in_usd() -> Option<FixedU128> {
		ArgonPricePerUsd::get()
	}
	fn get_argonot_price_in_usd() -> Option<FixedU128> {
		ArgonPricePerUsd::get()
	}
	fn get_target_argon_price_in_usd() -> Option<FixedU128> {
		ArgonPricePerUsd::get()
	}
	fn get_latest_btc_price_in_usd() -> Option<FixedU128> {
		BitcoinPricePerUsd::get()
	}
	fn get_redemption_r_value() -> Option<FixedU128> {
		None
	}
	fn get_circulation() -> Balance {
		ArgonCirculation::get()
	}
	fn get_average_cpi_for_ticks(_tick_range: (Tick, Tick)) -> argon_primitives::ArgonCPI {
		AverageCPI::get()
	}
}

pub struct StaticBlockRewardAccountsProvider;
impl BlockRewardAccountsProvider<u64> for StaticBlockRewardAccountsProvider {
	type Weights = ();

	fn get_block_rewards_account(_author: &u64) -> Option<(u64, FrameId)> {
		todo!("not used by mint")
	}

	fn get_mint_rewards_accounts() -> Vec<(u64, FrameId)> {
		MinerRewardsAccounts::get()
	}
	fn is_compute_block_eligible_for_rewards() -> bool {
		todo!()
	}
}

impl pallet_mint::Config for Test {
	type AccountCommitments = MockCommitments;
	type MaxBelowTargetBitcoinMintWeightPerBlock = MaxBelowTargetBitcoinMintWeightPerBlock;
	type PositionProvider = MockPositions;
	type WeightInfo = MintWeights;
	type Currency = Balances;
	type Balance = Balance;
	type MaxPendingMintsPerUtxo = MaxPendingMintsPerUtxo;
	type MaxPendingMintPayoutWindowSize = MaxPendingMintPayoutWindowSize;
	type PriceProvider = StaticPriceProvider;
	type BlockRewardAccountsProvider = StaticBlockRewardAccountsProvider;
	type MaxMintHistoryToMaintain = ConstU32<10>;
	type MaxPossibleMiners = MaxMiners;
	type MiningFrameProvider = StaticMiningFrameProvider;
	type BitcoinMintPayoutPercentPerFrame = BitcoinMintPayoutPercentPerFrame;
}

pub struct MockCommitments;
impl AccountCommitmentsProvider<u64, RuntimeCall> for MockCommitments {
	type Weights = MockCommitmentWeights;

	fn is_fully_committed(account: &u64) -> (bool, Weight) {
		#[cfg(feature = "runtime-benchmarks")]
		if let Some(eligible) =
			pallet_prelude::benchmarking::benchmark_account_commitment_eligibility()
		{
			return (eligible, MockCommitmentWeights::is_fully_committed())
		}
		(
			FullyCommittedAccounts::get().contains(account),
			MockCommitmentWeights::is_fully_committed(),
		)
	}
}

pub struct MockCommitmentWeights;
impl argon_primitives::AccountCommitmentsProviderWeightInfo for MockCommitmentWeights {
	fn is_fully_committed() -> Weight {
		Weight::from_parts(100, 0)
	}
}

parameter_types! {
	pub static VisitedMints: u32 = 0;
}

pub struct MintWeights;
impl crate::weights::WeightInfo for MintWeights {
	fn on_initialize(visited_mints: u32, _: u32) -> Weight {
		VisitedMints::set(visited_mints);
		Weight::zero()
	}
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

pub fn new_test_ext() -> TestState {
	RejectMiningFunding::set(false);
	FullyCommittedAccounts::set(vec![]);
	MaxBelowTargetBitcoinMintWeightPerBlock::set(Weight::MAX);
	new_test_with_genesis::<Test>(|_t| {})
}

pub(crate) fn pending_mints() -> Vec<(MintIndex, PendingBitcoinMint<Test>)> {
	let mut pending = PendingBitcoinMintsByIndex::<Test>::iter().collect::<Vec<_>>();
	pending.sort_by_key(|(queue_index, _)| *queue_index);
	pending
}

pub(crate) fn set_issuance_sources(mining: Balance, bitcoin: Balance) {
	MintedBitcoinMicrogons::<Test>::set(bitcoin);
	Balances::set_total_issuance(mining.saturating_add(bitcoin));
}

pub(crate) fn set_cpi(value: f64) {
	ArgonCPI::set(Some(FixedI128::from_float(value)));
	AverageCPI::set(FixedI128::from_float(value));
}

/// The funding contract Mint consumes, without account positions or Collect behavior.
pub struct MockPositions;
impl TreasuryPositionProvider<u64, Balance> for MockPositions {
	type Weights = ();

	fn allocate_mining_mint(
		frame: FrameId,
		per_seat: Balance,
		seats: u32,
	) -> Result<bool, DispatchError> {
		if LastMiningAllocationFrame::get() == Some(frame) {
			return Ok(false)
		}
		LastMiningAllocationFrame::set(&Some(frame));
		let mut allocations = MiningAllocations::get();
		allocations.push((frame, per_seat, seats));
		MiningAllocations::set(&allocations);
		ensure!(!RejectMiningFunding::get(), DispatchError::Unavailable);
		Self::prepare_collect()?;
		Balances::mint_into(&MiningFundingAccount::get(), per_seat * u128::from(seats))?;
		Ok(true)
	}
	fn prepare_collect() -> DispatchResult {
		let missing = ExistentialDeposit::get()
			.saturating_sub(Balances::balance(&MiningFundingAccount::get()));
		Balances::mint_into(&MiningFundingAccount::get(), missing)?;
		Ok(())
	}

	fn operational_account_registered(_: &u64) -> DispatchResult {
		unreachable!()
	}
	fn bond_principal(_: &u64) -> Balance {
		unreachable!()
	}
	fn account_quantities(_: &u64) -> PositionQuantities<Balance> {
		unreachable!()
	}
	fn network_totals() -> NetworkPositionQuantities<Balance> {
		unreachable!()
	}
	fn account_quantity_updated<Amount: Into<u128>>(
		_: &u64,
		_: PositionQuantity,
		_: Amount,
		_: Amount,
	) -> DispatchResult {
		unreachable!()
	}
	fn network_securitized_satoshis_updated(_: u128, _: u128) -> DispatchResult {
		unreachable!()
	}
	fn upstream_position(_: &u64) -> Option<UpstreamPosition<Balance>> {
		unreachable!()
	}
	fn set_upstream_position(_: &u64, _: Option<UpstreamPosition<Balance>>) {
		unreachable!()
	}
	fn bitcoin_position_updated(
		_: &u64,
		_: VaultId,
		_: BitcoinLockPosition<Balance>,
		_: BitcoinLockPosition<Balance>,
	) -> DispatchResult {
		unreachable!()
	}
	fn bond_position_updated(_: &u64, _: VaultId, _: Balance, _: Balance) -> DispatchResult {
		unreachable!()
	}
}
