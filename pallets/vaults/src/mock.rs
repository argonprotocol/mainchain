use crate as pallet_vaults;
use crate::VaultConfig;
use argon_bitcoin::{
	primitives::{
		BitcoinCosignScriptPubkey, BitcoinLockId, BitcoinSignature, CompressedBitcoinPubkey,
		Satoshis, UtxoRef,
	},
	CosignReleaser,
};
use argon_primitives::{
	bitcoin::{BitcoinHeight, BitcoinNetwork, OpaqueBitcoinXpub},
	tick::Ticker,
	vault::VaultTerms,
	CollectBlockerProvider, CrosschainGatewayProvider, GatewayState, MiningFrameProvider,
	OperationalAccountProvider, OperationalAccountsHook, SourceChain, TickProvider, VotingSchedule,
};
use bitcoin::{
	bip32::{ChildNumber, Xpriv, Xpub},
	key::Secp256k1,
};
use core::time::Duration;
use frame_support::{
	storage::unhashed,
	traits::{Currency, OnGenesis, UnixTime},
};
use k256::elliptic_curve::rand_core::{OsRng, RngCore};
use pallet_bitcoin_locks::BitcoinVerifier;
use pallet_prelude::{
	argon_primitives::{
		ArgonCPI, BitcoinUtxoTracker, MiningFrameTransitionProvider, PriceProvider,
	},
	*,
};
use sp_runtime::testing::TestSignature;
use std::collections::{BTreeMap, BTreeSet};

pub(crate) const TEN_PCT: FixedU128 = FixedU128::from_rational(110, 100);

type Block = frame_system::mocking::MockBlock<Test>;

// Configure a mock runtime to test the pallet.
frame_support::construct_runtime!(
	pub enum Test
	{
		System: frame_system,
		Balances: pallet_balances,
		Vaults: pallet_vaults,
		BitcoinLocks: pallet_bitcoin_locks,
		BitcoinFissions: pallet_bitcoin_fissions,
		TreasuryPositions: pallet_treasury_positions
	}
);

#[derive_impl(frame_system::config_preludes::TestDefaultConfig as frame_system::DefaultConfig)]
impl frame_system::Config for Test {
	type Block = Block;
	type AccountData = pallet_balances::AccountData<Balance>;
	type DbWeight = RocksDbWeight;
}

parameter_types! {

	pub static ExistentialDeposit: Balance = 10;
	pub const BlocksPerYear:u32 = 1440*365;
	pub static GetBitcoinNetwork: BitcoinNetwork = BitcoinNetwork::Regtest;
	pub const SecuritizationHoldBlocks: BitcoinHeight = 144;
}

impl pallet_balances::Config for Test {
	type RuntimeEvent = RuntimeEvent;
	type RuntimeHoldReason = RuntimeHoldReason;
	type RuntimeFreezeReason = RuntimeFreezeReason;
	type WeightInfo = ();
	type Balance = Balance;
	type DustRemoval = ();
	type ExistentialDeposit = ExistentialDeposit;
	type AccountStore = System;
	type ReserveIdentifier = ();
	type FreezeIdentifier = ();
	type MaxLocks = ConstU32<0>;
	type MaxReserves = ConstU32<0>;
	type MaxFreezes = ();
	type DoneSlashHandler = ();
}

pub fn set_argons(account_id: u64, amount: Balance) {
	let _ = Balances::make_free_balance_be(&account_id, amount);
	drop(Balances::issue(amount));
}

parameter_types! {
	pub static NextSlot: BlockNumberFor<Test> = 100;
	pub static MiningWindowBlocks: BlockNumberFor<Test> = 100;
	pub const FundingChangeBlockDelay: BlockNumberFor<Test> = 60;

	pub static CurrentTick: Tick = 1;
	pub static DidStartNewFrame: bool = false;
	pub static PreviousTick: Tick = 1;
	pub static ElapsedTicks: Tick = 4;
	pub static CurrentFrameId: FrameId = 1;

	pub static LastBitcoinHeightChange: (BitcoinHeight, BitcoinHeight) = (10, 11);
	pub static IsSlotBiddingStarted: bool = false;
	pub const TicksPerFrame: Tick = 10;

	pub const BidPoolAccountId: u64 = 10000;
	pub const TreasuryReservesAccountId: u64 = 10001;

	pub static LastBidPoolDistribution: (FrameId, Tick) = (0, 0);

	pub static MaxTreasuryContributors: u32 = 10;
	pub static MinimumArgonsPerContributor: u128 = 100_000_000;
	pub static MaxVaultsPerPool: u32 = 100;
	pub static MaxPendingUnlocksPerFrame: u32 = 100;
	pub static TreasuryExitDelayFrames: FrameId = 10;
	pub static VaultPalletId: PalletId = PalletId(*b"bidPools");
	pub const OperationalMinimumVaultSecuritization: Balance = 2_000;
	pub static PercentForTreasuryReserves: Percent = Percent::from_percent(20);
	pub static OverdueCollectBlockers: BTreeSet<u64> = BTreeSet::new();
	pub static OperationalAccountsInviteOnly: bool = false;
	pub static UpgradedOperationalAccounts: BTreeSet<u64> = BTreeSet::new();

}
pub struct StaticMiningFrameProvider;
impl MiningFrameTransitionProvider for StaticMiningFrameProvider {
	type Weights = ();

	fn is_new_frame_started() -> Option<FrameId> {
		Some(CurrentFrameId::get())
	}
	fn get_current_frame_id() -> FrameId {
		CurrentFrameId::get()
	}
}

impl MiningFrameProvider for StaticMiningFrameProvider {
	fn get_next_frame_tick() -> Tick {
		NextSlot::get()
	}

	fn is_seat_bidding_started() -> bool {
		IsSlotBiddingStarted::get()
	}
	fn get_tick_range_for_frame(frame_id: FrameId) -> Option<(Tick, Tick)> {
		let current_frame = CurrentFrameId::get();
		let frame_offset = frame_id.checked_sub(current_frame)?;
		let starting_tick = NextSlot::get()
			.saturating_sub(TicksPerFrame::get())
			.saturating_add(frame_offset.saturating_mul(TicksPerFrame::get()));
		Some((starting_tick, starting_tick.saturating_add(TicksPerFrame::get())))
	}
}

pub struct StaticTickProvider;
impl TickProvider<Block> for StaticTickProvider {
	type Weights = ();

	fn previous_tick() -> Tick {
		PreviousTick::get()
	}
	fn current_tick() -> Tick {
		CurrentTick::get()
	}
	fn elapsed_ticks() -> Tick {
		ElapsedTicks::get()
	}
	fn voting_schedule() -> VotingSchedule {
		todo!()
	}
	fn ticker() -> Ticker {
		Ticker::new(1, 2)
	}
	fn blocks_at_tick(_: Tick) -> Vec<H256> {
		todo!()
	}
}

pub struct MockCollectBlockerProvider;
impl CollectBlockerProvider<u64> for MockCollectBlockerProvider {
	type Weights = ();

	fn has_overdue_collect_blocker(account_id: &u64) -> bool {
		OverdueCollectBlockers::get().contains(account_id)
	}
}

pub struct MockOperationalAccountProvider;
impl OperationalAccountProvider<u64> for MockOperationalAccountProvider {
	type Weights = ();

	fn is_eligible(account_id: &u64) -> bool {
		!OperationalAccountsInviteOnly::get() ||
			UpgradedOperationalAccounts::get().contains(account_id)
	}
}

const LAST_VAULT_FUNDING_REPORT: &[u8] = b"vaults-test:last-vault-funding-report";

pub struct MockOperationalAccountsHook;
impl MockOperationalAccountsHook {
	pub fn last_vault_funding_report() -> Option<(u64, Balance)> {
		unhashed::get(LAST_VAULT_FUNDING_REPORT)
	}
}

impl OperationalAccountsHook<u64, Balance> for MockOperationalAccountsHook {
	type Weights = ();

	fn vault_bitcoin_lock_funded(operator: &u64, total_locked: Balance) {
		unhashed::put(LAST_VAULT_FUNDING_REPORT, &(*operator, total_locked));
	}
}

impl pallet_vaults::Config for Test {
	type AccountSecurity = MockFinancialGroups;
	type BurnEventHandler = TestBurnEventHandler;
	type WeightInfo = ();
	type Currency = Balances;
	type OwnershipCurrency = Balances;
	type Balance = Balance;
	type RuntimeHoldReason = RuntimeHoldReason;
	type MaxPendingTermModificationsPerTick = ConstU32<100>;
	type CurrentFrameId = CurrentFrameId;
	type MiningFrameProvider = StaticMiningFrameProvider;
	type GetBitcoinNetwork = GetBitcoinNetwork;
	type BitcoinBlockHeightChange = LastBitcoinHeightChange;
	type SecuritizationExitNoticeBlocks = ConstU64<52_560>;
	type BitcoinLockDurationBlocks = LockDurationBlocks;
	type TicksPerBitcoinBlock = TicksPerBitcoinBlock;
	type TicksPerFrame = TicksPerFrame;
	type TickProvider = StaticTickProvider;
	type MaxVaults = ConstU32<100>;
	type MaxPendingCosignsPerVault = ConstU32<100>;
	type RevenueCollectionExpirationFrames = ConstU64<10>;
	type OperationalMinimumVaultSecuritization = OperationalMinimumVaultSecuritization;
	type OperationalAccountsHook = MockOperationalAccountsHook;
	type TreasuryPoolProvider = ();
	type PositionProvider = TreasuryPositions;
	type OperationalAccountProvider = MockOperationalAccountProvider;
	type CollectBlockerProvider = MockCollectBlockerProvider;
}

pub struct StaticBitcoinUtxoTracker;
impl BitcoinUtxoTracker for StaticBitcoinUtxoTracker {
	type Weights = ();

	fn get_synched_height() -> BitcoinHeight {
		SynchedBitcoinHeight::get()
	}

	fn set_funding_utxos(_lock_id: BitcoinLockId, _utxo_refs: Vec<UtxoRef>) -> DispatchResult {
		Ok(())
	}

	fn ignore_orphaned_utxo(_utxo_ref: UtxoRef) -> DispatchResult {
		Ok(())
	}

	fn unwatch_utxo(_lock_id: BitcoinLockId, utxo_ref: &UtxoRef) {
		let _ = utxo_ref;
	}

	fn watch_for_utxo(
		lock_id: BitcoinLockId,
		script_pubkey: BitcoinCosignScriptPubkey,
	) -> Result<(), DispatchError> {
		WatchedUtxosById::mutate(|watched_utxos| {
			watched_utxos.insert(lock_id, script_pubkey);
		});
		Ok(())
	}

	fn unwatch(lock_id: BitcoinLockId) {
		WatchedUtxosById::mutate(|watched_utxos| {
			watched_utxos.remove(&lock_id);
		});
	}
}

parameter_types! {
	pub static MaxConcurrentlyReleasingLocks: u32 = 10;
	pub static BitcoinPriceInUsd: Option<FixedU128> = Some(FixedU128::from_rational(62_000, 1));
	pub static ArgonPriceInUsd: Option<FixedU128> = Some(FixedU128::from_rational(100, 100));
	pub static ArgonTargetPriceInUsd: Option<FixedU128> = Some(FixedU128::from_rational(100, 100));
	pub static LockReleaseCosignDeadlineFrames: FrameId = 5;
	pub static OrphanedUtxoReleaseExpiryFrames: FrameId = 5;
	pub static LockReclamationBlocks: BitcoinHeight = 30;
	pub static LockDurationBlocks: BitcoinHeight = 144 * 365;
	pub static BitcoinBlockHeightChange: (BitcoinHeight, BitcoinHeight) = (0, 0);
	pub static SynchedBitcoinHeight: BitcoinHeight = 0;
	pub static MinimumLockSatoshis: Satoshis = 10_000_000;

	pub static NextBitcoinLockId: BitcoinLockId = 1;
	pub static WatchedUtxosById: BTreeMap<BitcoinLockId, BitcoinCosignScriptPubkey> = BTreeMap::new();

	pub static CanceledLocks: Vec<(VaultId, Balance)> = Vec::new();

	pub static ChargeFee: bool = false;

	pub static VaultViewOfCosignPendingLocks: BTreeMap<VaultId,  BTreeSet<BitcoinLockId>> = BTreeMap::new();

	pub const TicksPerBitcoinBlock: u64 = 10;
}

pub struct StaticPriceProvider;
impl PriceProvider<Balance> for StaticPriceProvider {
	type Weights = ();

	fn get_latest_btc_price_in_usd() -> Option<FixedU128> {
		BitcoinPriceInUsd::get()
	}
	fn get_latest_argon_price_in_usd() -> Option<FixedU128> {
		ArgonPriceInUsd::get()
	}
	fn get_argonot_price_in_usd() -> Option<FixedU128> {
		ArgonPriceInUsd::get()
	}
	fn get_target_argon_price_in_usd() -> Option<FixedU128> {
		ArgonTargetPriceInUsd::get()
	}
	fn get_argon_cpi() -> Option<ArgonCPI> {
		let ratio = ArgonTargetPriceInUsd::get()? / ArgonPriceInUsd::get()?;
		let ratio_as_cpi = ArgonCPI::from_inner(ratio.into_inner() as i128);
		Some(ratio_as_cpi - One::one())
	}
	fn get_redemption_r_value() -> Option<FixedU128> {
		Some(ArgonPriceInUsd::get()? / ArgonTargetPriceInUsd::get()?)
	}
	fn get_circulation() -> Balance {
		1000
	}
	fn get_average_cpi_for_ticks(_tick_range: (Tick, Tick)) -> ArgonCPI {
		Self::get_argon_cpi().unwrap_or_default()
	}
}

pub struct StaticBitcoinVerifier;
impl BitcoinVerifier<Test> for StaticBitcoinVerifier {
	fn verify_signatures(
		_utxo_releaseer: CosignReleaser,
		_pubkey: CompressedBitcoinPubkey,
		_signatures: &[BitcoinSignature],
	) -> Result<bool, DispatchError> {
		Ok(true)
	}
}
impl pallet_bitcoin_locks::Config for Test {
	type PositionProvider = MockTreasuryPositionProvider;
	type WeightInfo = ();
	type Balance = Balance;
	type FissionsProvider = BitcoinFissions;
	type Currency = Balances;
	type RuntimeHoldReason = RuntimeHoldReason;
	type BitcoinUtxoTracker = StaticBitcoinUtxoTracker;
	type PriceProvider = StaticPriceProvider;
	type BitcoinSignatureVerifier = StaticBitcoinVerifier;
	type FeeCouponSigner = polkadot_sdk::sp_runtime::testing::UintAuthorityId;
	type FeeCouponSignature = TestSignature;
	type GetBitcoinNetwork = GetBitcoinNetwork;
	type VaultProvider = Vaults;
	type TicksPerFrame = TicksPerFrame;
	type MaxConcurrentlyReleasingLocks = MaxConcurrentlyReleasingLocks;
	type LockDurationBlocks = LockDurationBlocks;
	type RolloverHeightToleranceBlocks = ConstU64<6>;
	type RolloverRequestLifetimeBlocks = ConstU64<144>;
	type SecuritizationHoldBlocks = SecuritizationHoldBlocks;
	type LockReclamationBlocks = LockReclamationBlocks;
	type LockReleaseCosignDeadlineFrames = LockReleaseCosignDeadlineFrames;
	type OrphanedUtxoReleaseExpiryFrames = OrphanedUtxoReleaseExpiryFrames;
	type BitcoinBlockHeightChange = BitcoinBlockHeightChange;
	type MaxConcurrentlyExpiringLocks = ConstU32<100>;
	type CurrentFrameId = CurrentFrameId;
	type TicksPerBitcoinBlock = TicksPerBitcoinBlock;
	type DidStartNewFrame = DidStartNewFrame;
	type MaxBtcPriceTickAge = ConstU32<100>;
	type MaxUtxosPerLock = ConstU32<10>;
	type CurrentTick = CurrentTick;
}

pub fn new_test_ext() -> TestState {
	OverdueCollectBlockers::set(BTreeSet::new());
	OperationalAccountsInviteOnly::set(false);
	UpgradedOperationalAccounts::set(BTreeSet::new());
	let mut ext = new_test_with_genesis::<Test>(|_t| {});
	ext.execute_with(|| {
		FinancialGroups::set(Vec::new());
		Vaults::on_genesis();
		TreasuryPositions::on_genesis();
	});
	ext
}

// Accounting tests bypass mint issuance and repayment tracking.
pub struct TestMinting;
impl argon_primitives::BitcoinFissionMinting<u64, Balance> for TestMinting {
	type Weights = ();
	fn request_mint(_: &u64, _: u64, _: u64, _: Balance) -> DispatchResult {
		Ok(())
	}
	fn record_mint_repayment(_: Balance) {}
}
impl pallet_bitcoin_fissions::Config for Test {
	type WeightInfo = ();
	type Balance = Balance;
	type FeeCoupon = pallet_bitcoin_locks::FeeCoupon<Test>;
	type LockProvider = BitcoinLocks;
	type Minting = TestMinting;
	type PositionProvider = MockTreasuryPositionProvider;
	type OperationalAccountsHook = ();
	type Currency = Balances;
	type LiquidRepaymentProvider = ();
	type MaxFissionsPerLock = ConstU32<50>;
	type MaxExpectedFissionsPerLiquid = ConstU32<50>;
	type MinimumRatchetPercent = MinimumRatchetPercent;
	type MiningFrameTransitionProvider = StaticMiningFrameProvider;
	type TickProvider = StaticTickProvider;
	type TimeProvider = StaticTickProvider;
	type CrosschainGatewayProvider = Test;
	type RValueHistoryFrames = ConstU32<30>;
	type MaxRValueHistoryPrunesPerBlock = ConstU32<16>;
}

parameter_types! { pub MinimumRatchetPercent: Percent = Percent::from_percent(1); }

pub(crate) fn keys() -> OpaqueBitcoinXpub {
	let mut seed = [0u8; 32];
	OsRng.fill_bytes(&mut seed);

	let xpriv = Xpriv::new_master(GetBitcoinNetwork::get(), &seed).unwrap();
	let child = xpriv
		.derive_priv(
			&Secp256k1::new(),
			&[ChildNumber::from_normal_idx(0).unwrap(), ChildNumber::from_hardened_idx(1).unwrap()],
		)
		.unwrap();
	let xpub = Xpub::from_priv(&Secp256k1::new(), &child);
	OpaqueBitcoinXpub(xpub.encode())
}

pub(crate) fn default_terms(pct: FixedU128) -> VaultTerms<Balance> {
	VaultTerms { bitcoin_annual_percent_rate: pct, bitcoin_base_fee: 0 }
}

pub(crate) fn default_vault() -> VaultConfig<u64, Balance> {
	VaultConfig {
		terms: default_terms(TEN_PCT),
		delegate_account_id: None,
		bitcoin_xpubkey: keys(),
		securitization: 50_000,
	}
}

parameter_types! { pub static LastGatewayState: Option<GatewayState<u128>> = None;
pub HistoryTicker: Ticker = Ticker::new(1_000, 2); }

impl CrosschainGatewayProvider<u128> for Test {
	type Weights = ();

	fn last_state_by_chain(_source_chain: SourceChain) -> Option<GatewayState<u128>> {
		LastGatewayState::get()
	}
}

impl UnixTime for StaticTickProvider {
	fn now() -> Duration {
		Duration::from_millis(CurrentTick::get() * HistoryTicker::get().tick_duration_millis)
	}
}

parameter_types! { pub const TreasuryPositionsPalletId: PalletId = PalletId(*b"arg/colt"); }
impl pallet_treasury_positions::Config for Test {
	type AccountCommitments = ();
	type RewardReserves = ();
	type BurnEventHandler = TestBurnEventHandler;
	type OwnershipCurrency = Balances;
	type BlockRewardAccountsProvider = ();
	type Balance = Balance;
	type BitcoinPositionProvider = ();
	type TreasuryPoolProvider = ();
	type OperationalAccountProvider = ();
	type EarningsSettlementProvider = ();
	type VaultEarningsProvider = Vaults;
	type PalletId = TreasuryPositionsPalletId;
	type FramesPerMiningTerm = ConstU32<10>;
	type MaxEarningChangesPerCall = ConstU32<32>;
	type MiningFrameTransitionProvider = StaticMiningFrameProvider;
	type Currency = Balances;
	type WeightInfo = ();
	type PriceProvider = StaticPriceProvider;
}

pub fn vault_earnings(account: u64) -> Balance {
	pallet_treasury_positions::PositionsByAccount::<Test>::get(account)
		.map(|position| position.collect_accrued.vault_earnings)
		.unwrap_or_default()
}

pub fn record_vault_earnings(frame_id: FrameId, amount: Balance) {
	use argon_primitives::vault::{TreasuryVaultProvider, VaultTreasuryFrameEarnings};
	use frame_support::traits::fungible::Balanced;

	CurrentFrameId::set(frame_id);
	let mut funding = <Balances as Balanced<u64>>::issue(amount);
	assert_ok!(Vaults::record_vault_frame_earnings(
		&mut funding,
		VaultTreasuryFrameEarnings {
			vault_id: 1,
			vault_operator_account_id: 1,
			frame_id,
			earnings: amount,
			earnings_for_vault: amount,
			capital_contributed: 50_000,
			capital_contributed_by_vault: 50_000,
		}
	));
}

parameter_types! { pub storage BurnedArgons: Balance = 0; }

pub struct TestBurnEventHandler;
impl argon_primitives::BurnEventHandler<Balance> for TestBurnEventHandler {
	fn on_argon_burn(amount: &Balance) {
		BurnedArgons::set(&BurnedArgons::get().saturating_add(*amount));
	}
}

parameter_types! { pub static FinancialGroups: Vec<(u64, Vec<u64>)> = Vec::new(); }
pub struct MockFinancialGroups;
impl argon_primitives::AccountSecurityProvider<u64> for MockFinancialGroups {
	type Weights = ();
	fn default_account(account: &u64) -> u64 {
		FinancialGroups::get()
			.iter()
			.find(|(_, members)| members.contains(account))
			.map(|(default, _)| *default)
			.unwrap_or(*account)
	}
	fn linked_accounts(account: &u64) -> Vec<u64> {
		vec![*account]
	}
	fn max_linked_accounts() -> u32 {
		3
	}
	fn register_account_group(_: &u64) -> DispatchResult {
		Ok(())
	}
}
