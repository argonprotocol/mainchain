use alloc::collections::btree_map::BTreeMap;

use pallet_prelude::*;

use crate as pallet_localchain_transfer;
use argon_primitives::{
	notary::{NotaryProvider, NotarySignature},
	tick::Ticker,
	NotebookProvider, NotebookSecret, TickProvider, TransferToLocalchainId, VotingSchedule,
};
use frame_support::traits::Currency;
use sp_runtime::AccountId32;
pub(crate) type Block = frame_system::mocking::MockBlock<Test>;
pub(crate) type BlockNumber = BlockNumberFor<Test>;

// Configure a mock runtime to test the pallet.
frame_support::construct_runtime!(
	pub enum Test
	{
		System: frame_system,
		Balances: pallet_balances::<Instance1>::{Pallet, Call, Storage, Config<T>, Event<T>},
		LocalchainTransfer: pallet_localchain_transfer,
		Timestamp: pallet_timestamp,

	}
);

#[derive_impl(frame_system::config_preludes::TestDefaultConfig as frame_system::DefaultConfig)]
impl frame_system::Config for Test {
	type AccountId = AccountId32;
	type Lookup = IdentityLookup<Self::AccountId>;
	type Block = Block;
	type AccountData = pallet_balances::AccountData<Balance>;
}

parameter_types! {

	pub static ExistentialDeposit: Balance = 10;
	pub const BlocksPerYear:u32 = 1440*365;

	pub const LocalchainAccountId :u32 = 1;
	pub static MaxNotebookBlocksToRemember :u32 = 1;
	pub const MaxNotebookTransfers :u32 = 1;
	pub static MaxPendingTransfersOutPerBlock :u32 = 1;
	pub static TransferExpirationTicks :u64 = 2;
	pub static NotebookTick: Tick = 1;

	pub const LocalchainPalletId: PalletId = PalletId(*b"loclchai");

	pub static BlockSealers: BTreeMap<BlockNumber, Vec<BlockSealAuthorityId>> = BTreeMap::new();

	pub static LockedNotaries: BTreeMap<NotaryId, Tick> = BTreeMap::new();
	pub static ActiveNotaries: Vec<NotaryId> = vec![1];

	pub static IsProofOfCompute: bool = false;
}

type ArgonToken = pallet_balances::Instance1;
impl pallet_balances::Config<ArgonToken> for Test {
	type RuntimeEvent = RuntimeEvent;
	type RuntimeHoldReason = RuntimeHoldReason;
	type RuntimeFreezeReason = RuntimeFreezeReason;
	type WeightInfo = ();
	type Balance = Balance;
	type DustRemoval = ();
	type ExistentialDeposit = ExistentialDeposit;
	type AccountStore = System;
	type ReserveIdentifier = ();
	type FreezeIdentifier = RuntimeFreezeReason;
	type MaxLocks = ConstU32<0>;
	type MaxReserves = ConstU32<0>;
	type MaxFreezes = ConstU32<1>;
	type DoneSlashHandler = ();
}

pub fn set_argons(account_id: &AccountId32, amount: Balance) {
	let _ = Balances::make_free_balance_be(account_id, amount);
	drop(Balances::issue(amount));
}

pub struct StaticNotebookProvider;
impl NotebookProvider for StaticNotebookProvider {
	type Weights = ();

	fn get_eligible_tick_votes_root(_: NotaryId, _tick: Tick) -> Option<(H256, NotebookNumber)> {
		None
	}
	fn notebooks_in_block() -> Vec<(NotaryId, NotebookNumber, Tick)> {
		todo!()
	}
	fn eligible_notebooks_for_vote(
		_voting_schedule: &VotingSchedule,
	) -> Vec<(NotaryId, NotebookNumber, Option<NotebookSecret>)> {
		todo!()
	}
	fn vote_eligible_notebook_count(_voting_schedule: &VotingSchedule) -> u32 {
		todo!()
	}
	fn is_notary_locked_at_tick(notary_id: NotaryId, tick: Tick) -> bool {
		if let Some(lock_tick) = LockedNotaries::get().get(&notary_id) {
			return *lock_tick <= tick;
		}
		false
	}
}

pub struct StaticNotaryProvider;
impl NotaryProvider<Block, AccountId32> for StaticNotaryProvider {
	type Weights = ();

	fn verify_signature(
		_notary_id: NotaryId,
		_at_tick: Tick,
		_message: &H256,
		_signature: &NotarySignature,
	) -> bool {
		true
	}

	fn active_notaries() -> Vec<NotaryId> {
		ActiveNotaries::get()
	}

	fn notary_operator_account_id(_notary_id: NotaryId) -> Option<AccountId32> {
		None
	}
}

pub struct StaticTickProvider;
impl TickProvider<Block> for StaticTickProvider {
	type Weights = ();

	fn previous_tick() -> Tick {
		NotebookTick::get().saturating_sub(1)
	}

	fn current_tick() -> Tick {
		NotebookTick::get()
	}

	fn elapsed_ticks() -> Tick {
		NotebookTick::get()
	}

	fn voting_schedule() -> VotingSchedule {
		VotingSchedule::from_runtime_current_tick(Self::current_tick())
	}

	fn ticker() -> Ticker {
		Ticker::new(1000, 2)
	}

	fn blocks_at_tick(_tick: Tick) -> Vec<H256> {
		vec![]
	}
}

impl pallet_timestamp::Config for Test {
	type Moment = u64;
	type OnTimestampSet = ();
	type MinimumPeriod = ConstU64<1>;
	type WeightInfo = ();
}

parameter_types! {
	pub static RejectTransferRefund: bool = false;
	pub static RejectTransferIn: bool = false;
}

pub struct TransferObserver;
impl argon_primitives::LocalchainTransferObserver<AccountId32, Balance> for TransferObserver {
	type Weights = ();

	fn on_transfer_in(_: &AccountId32, _: Balance) -> DispatchResult {
		if RejectTransferIn::get() {
			return Err(DispatchError::Other("investment accounting unavailable"))
		}
		Ok(())
	}

	fn on_refunded(_: TransferToLocalchainId, _: &AccountId32, _: Balance) -> DispatchResult {
		if RejectTransferRefund::get() {
			return Err(DispatchError::Other("refund accounting unavailable"))
		}
		Ok(())
	}
}

impl pallet_localchain_transfer::Config for Test {
	type TransferObserver = TransferObserver;
	type WeightInfo = ();
	type Argon = Balances;
	type Balance = Balance;
	type NotebookProvider = StaticNotebookProvider;
	type NotaryProvider = StaticNotaryProvider;
	type TickProvider = StaticTickProvider;
	type EventHandler = ();
	type PalletId = LocalchainPalletId;
	type TransferExpirationTicks = TransferExpirationTicks;
	type MaxPendingTransfersOutPerBlock = MaxPendingTransfersOutPerBlock;
}

// Build genesis storage according to the mock runtime.
pub fn new_test_ext() -> TestState {
	new_test_with_genesis::<Test>(|t: &mut Storage| {
		pallet_localchain_transfer::GenesisConfig::<Test>::default()
			.assimilate_storage(t)
			.unwrap();
	})
}
