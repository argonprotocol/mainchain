use frame_support::traits::GetStorageVersion;
use pallet_balances::{AccountData, Instance2};
use pallet_prelude::*;

use crate as pallet_mint;
use crate::{MintIndex, MintedBitcoinMicrogons, PendingBitcoinMint, PendingBitcoinMintsByIndex};
use argon_primitives::{
	treasury::TreasuryPositionProvider, BlockRewardAccountsProvider, PriceProvider,
};
use frame_support::traits::{fungible::Unbalanced, StorageMapShim};
use pallet_prelude::argon_primitives::{MiningFrameProvider, MiningFrameTransitionProvider};

type Block = frame_system::mocking::MockBlock<Test>;

// Configure a mock runtime to test the pallet.
frame_support::construct_runtime!(
	pub enum Test
	{
		System: frame_system,
		Balances: pallet_balances,
		Ownership: pallet_balances::<Instance2>,
		TreasuryPositions: pallet_treasury_positions,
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
	pub static BitcoinMintPayoutPercentPerFrame: Percent = Percent::from_percent(10);
	pub static BitcoinPricePerUsd: Option<FixedU128> = Some(FixedU128::from_float(62000.00));
	pub static ArgonPricePerUsd: Option<FixedU128> = Some(FixedU128::from_float(1.00));
	pub static ArgonCPI: Option<argon_primitives::ArgonCPI> = Some(FixedI128::from_float(-1.00));
	pub static AverageCPI: argon_primitives::ArgonCPI = FixedI128::from_float(-1.00);
	pub static MinerRewardsAccounts: Vec<(u64, FrameId)> = vec![];
	pub static RetiredMiningAccounts: Vec<u64> = vec![];
	pub static ActivatedMiningAccounts: Vec<u64> = vec![];
	pub static ArgonCirculation: Balance = 100_000;
	pub static CurrentFrameId: FrameId = 1;
	pub static IsNewFrameStart: Option<u64> = None;
	pub static MaxMiners: u32 = 1000;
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
	fn get_mining_seat_changes() -> (Vec<(u64, Balance)>, Vec<(u64, Balance)>) {
		(
			RetiredMiningAccounts::get().into_iter().map(|account| (account, 100)).collect(),
			ActivatedMiningAccounts::get()
				.into_iter()
				.map(|account| (account, 100))
				.collect(),
		)
	}
	fn is_compute_block_eligible_for_rewards() -> bool {
		todo!()
	}
}

impl pallet_mint::Config for Test {
	type PositionProvider = TreasuryPositions;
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

parameter_types! {
	pub static VisitedMints: u32 = 0;
}

pub struct MintWeights;
impl crate::weights::WeightInfo for MintWeights {
	fn on_initialize(visited_mints: u32) -> Weight {
		VisitedMints::set(visited_mints);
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
	{
		RetiredMiningAccounts::set(vec![]);
		ActivatedMiningAccounts::set(vec![]);
		let mut ext = new_test_with_genesis::<Test>(|_t| {});
		ext.execute_with(|| {
			TreasuryPositions::in_code_storage_version().put::<TreasuryPositions>();
			for (account, _) in MinerRewardsAccounts::get() {
				TreasuryPositions::mining_seats_changed(&account, 0, 1, 0, 100).unwrap();
			}
		});
		ext
	}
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

#[derive_impl(pallet_balances::config_preludes::TestDefaultConfig)]
impl pallet_balances::Config<Instance2> for Test {
	type Balance = Balance;
	type ExistentialDeposit = ExistentialDeposit;
	type AccountStore =
		StorageMapShim<pallet_balances::Account<Test, Instance2>, u64, AccountData<Balance>>;
}
parameter_types! { pub const CollectPalletId: PalletId = PalletId(*b"arg/colt"); }
impl pallet_treasury_positions::Config for Test {
	type BurnEventHandler = Mint;
	type Balance = Balance;
	type Currency = Balances;
	type OwnershipCurrency = Ownership;
	type PalletId = CollectPalletId;
	type MaxEarningChangesPerCall = ConstU32<32>;
	type MiningFrameTransitionProvider = StaticMiningFrameProvider;
	type BlockRewardAccountsProvider = StaticBlockRewardAccountsProvider;
	type BitcoinPositionProvider = ();
	type TreasuryPoolProvider = ();
	type EarningsSettlementProvider = ();
	type VaultEarningsProvider = ();
	type OperationalAccountProvider = ();
	type WeightInfo = ();
	type PriceProvider = StaticPriceProvider;
}
