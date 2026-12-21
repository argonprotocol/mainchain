use super::*;
use alloc::collections::BTreeMap;
use argon_primitives::{
	treasury::CollectAmounts, AccountCommitmentBalances, ArgonCPI, OperationalAccountProvider,
	MICROGONS_PER_ARGON,
};
use frame_support::traits::{StorageMapShim, VariantCount};
use polkadot_sdk::pallet_balances::{self, Account, AccountData, Instance1};

frame_support::construct_runtime!(pub enum Test {
	System: frame_system,
	Balances: pallet_balances,
	Ownership: pallet_balances::<Instance1>,
	AccountCommitments: crate,
});

crate::transactional_call!(TransactionalCall, RuntimeCall, AccountCommitments);

pub fn terms(notice_frames: FrameId) -> CommitmentTerms {
	CommitmentTerms { notice_frames }
}

pub fn effective_terms(account: u64) -> Option<CommitmentTerms> {
	if ProgramState::<Test>::get() != ProgramStatus::Active {
		return None;
	}
	let record = CommitmentsByDefaultAccount::<Test>::get(LinkedWallets::default_account(&account))
		.commitment?;
	AccountCommitments::active_terms_at_frame(record, CurrentFrame::get())
}

#[derive_impl(frame_system::config_preludes::TestDefaultConfig as frame_system::DefaultConfig)]
impl frame_system::Config for Test {
	type Block = frame_system::mocking::MockBlock<Test>;
	type AccountData = AccountData<Balance>;
}

#[derive(
	Clone,
	Copy,
	Debug,
	PartialEq,
	Eq,
	Encode,
	Decode,
	DecodeWithMemTracking,
	TypeInfo,
	MaxEncodedLen,
)]
pub enum TestHoldReason {
	WithdrawableFunds,
	GatewayTip,
}

impl From<HoldReason> for TestHoldReason {
	fn from(reason: HoldReason) -> Self {
		match reason {
			HoldReason::WithdrawableFunds => Self::WithdrawableFunds,
		}
	}
}

impl VariantCount for TestHoldReason {
	const VARIANT_COUNT: u32 = 2;
}

#[derive_impl(pallet_balances::config_preludes::TestDefaultConfig)]
impl pallet_balances::Config for Test {
	type Balance = Balance;
	type AccountStore = System;
	type RuntimeHoldReason = TestHoldReason;
}

#[derive_impl(pallet_balances::config_preludes::TestDefaultConfig)]
impl pallet_balances::Config<Instance1> for Test {
	type Balance = Balance;
	type RuntimeHoldReason = TestHoldReason;
	type AccountStore = StorageMapShim<Account<Test, Instance1>, u64, AccountData<Balance>>;
}

parameter_types! {
	pub static CurrentArgonotQuote: Option<Balance> = Some(MICROGONS_PER_ARGON);
	pub static PreviousArgonotQuote: Option<Balance> = Some(MICROGONS_PER_ARGON);
	pub static CurrentFrame: FrameId = 1;
	pub static MaxNoticeFrames: FrameId = 365;
	pub static ProgramExitCirculation: Balance = 1_000_000_000_000 * MICROGONS_PER_ARGON;
}

parameter_types! {
	pub static UncollectedEarnings: BTreeMap<u64, CollectAmounts<Balance>> = BTreeMap::new();
	pub static MiningBidFunders: Vec<u64> = Vec::new();
	pub static ActiveMiningBidCosts: BTreeMap<u64, Balance> = BTreeMap::new();
	pub static UnclaimedActivationGrants: BTreeMap<u64, Balance> = BTreeMap::new();
	pub static RegisteredOperatorAccounts: Vec<u64> = Vec::new();
}

pub struct MockTransfers;

pub struct MockOperators;
impl OperationalAccountProvider<u64> for MockOperators {
	type Weights = ();

	fn operational_account(account: &u64) -> Option<u64> {
		RegisteredOperatorAccounts::get()
			.into_iter()
			.find(|operator| operator == account)
	}

	fn is_eligible(account: &u64) -> bool {
		Self::operational_account(account).is_some()
	}
}

pub struct LinkedWallets;
impl AccountSecurityProvider<u64> for LinkedWallets {
	fn max_linked_accounts() -> u32 {
		3
	}
	type Weights = ();

	fn register_account_group(_: &u64) -> DispatchResult {
		Ok(())
	}

	fn linked_accounts(account: &u64) -> Vec<u64> {
		#[cfg(feature = "runtime-benchmarks")]
		if let Some(wallets) =
			pallet_prelude::benchmarking::benchmark_account_security_wallets(account)
		{
			return wallets
		}
		if Self::default_account(account) == 1 {
			vec![1, 2]
		} else {
			vec![*account]
		}
	}

	fn default_account(account: &u64) -> u64 {
		if *account == 2 {
			1
		} else {
			*account
		}
	}
}

pub struct MockPriceProvider;
impl PriceProvider<Balance> for MockPriceProvider {
	type Weights = ();

	fn get_microgons_per_argonot() -> Option<Balance> {
		CurrentArgonotQuote::get()
	}

	fn get_average_microgons_per_argonot(_: FrameId) -> Option<Balance> {
		PreviousArgonotQuote::get()
	}

	fn get_latest_btc_price_in_usd() -> Option<FixedU128> {
		None
	}

	fn get_latest_argon_price_in_usd() -> Option<FixedU128> {
		None
	}

	fn get_argonot_price_in_usd() -> Option<FixedU128> {
		None
	}

	fn get_target_argon_price_in_usd() -> Option<FixedU128> {
		None
	}

	fn get_argon_cpi() -> Option<ArgonCPI> {
		None
	}

	fn get_average_cpi_for_ticks(_: (Tick, Tick)) -> ArgonCPI {
		Default::default()
	}

	fn get_circulation() -> Balance {
		0
	}

	fn get_redemption_r_value() -> Option<FixedU128> {
		None
	}
}

impl Config for Test {
	type OperationalAccounts = MockOperators;
	type AccountCommitments = (MockMiningSlot, MockEarnings, MockTransfers, LinkedWallets);
	type BurnEventHandler = ();
	type PriceProvider = MockPriceProvider;
	type MaxInvestmentImports = ConstU32<100>;
	type MaxWithdrawalNotices = ConstU32<16>;
	type MaxNoticeFrames = MaxNoticeFrames;
	type ProgramExitCirculation = ProgramExitCirculation;
	type Argon = Balances;
	type Argonot = Ownership;
	type RuntimeHoldReason = TestHoldReason;
	type CurrentFrame = CurrentFrame;
	type AccountSecurity = LinkedWallets;
	type WeightInfo = ();
}

pub fn start_frame(frame: FrameId, block: u64) {
	System::set_block_number(block);
	CurrentFrame::set(frame);
	AccountCommitments::on_frame_start(frame);
}

pub fn new_test_ext() -> TestState {
	let mut ext = new_test_with_genesis::<Test>(|storage| {
		crate::GenesisConfig::<Test>::default().assimilate_storage(storage).unwrap();
	});
	ext.execute_with(|| {
		CurrentArgonotQuote::set(Some(MICROGONS_PER_ARGON));
		PreviousArgonotQuote::set(Some(MICROGONS_PER_ARGON));
		UncollectedEarnings::set(BTreeMap::new());
		MiningBidFunders::set(Vec::new());
		ActiveMiningBidCosts::set(BTreeMap::new());
		UnclaimedActivationGrants::set(BTreeMap::new());
		RegisteredOperatorAccounts::set(Vec::new());
		Balances::mint_into(&5, 100 * MICROGONS_PER_ARGON).unwrap();
		AccountCommitments::activate(RuntimeOrigin::root()).unwrap();
		start_frame(1, 1);
	});
	ext
}

pub struct MockMiningSlot;
impl AccountCommitmentsProvider<u64, RuntimeCall> for MockMiningSlot {
	type Weights = ();

	fn ensure_principal_exit_allowed(accounts: &[u64]) -> Result<(), AccountCommitmentsError> {
		ensure!(
			!MiningBidFunders::get().iter().any(|funder| accounts.contains(funder)),
			AccountCommitmentsError::OutstandingMiningBid
		);
		Ok(())
	}
}

pub struct MockEarnings;
impl AccountCommitmentsProvider<u64, RuntimeCall> for MockEarnings {
	type Weights = ();

	fn non_wallet_balances(accounts: &[u64]) -> Result<AccountCommitmentBalances, DispatchError> {
		let mut balances = AccountCommitmentBalances::default();
		for account in accounts {
			balances.microgons.ensure_add_assign(
				ActiveMiningBidCosts::get().get(account).copied().unwrap_or_default(),
			)?;
		}
		Ok(balances)
	}

	fn ensure_principal_exit_allowed(accounts: &[u64]) -> Result<(), AccountCommitmentsError> {
		for account in accounts {
			ensure!(
				UncollectedEarnings::get().get(account).copied().unwrap_or_default().is_zero(),
				AccountCommitmentsError::UncollectedEarnings
			);
		}
		Ok(())
	}
}

impl AccountCommitmentsProvider<u64, RuntimeCall> for MockTransfers {
	type Weights = ();

	fn exempt_wallet_balances(
		accounts: &[u64],
	) -> Result<AccountCommitmentBalances, DispatchError> {
		let reason = TestHoldReason::GatewayTip;
		let mut balances = AccountCommitmentBalances::default();
		for account in accounts {
			balances
				.microgons
				.ensure_add_assign(Balances::balance_on_hold(&reason, account))?;
			balances
				.micronots
				.ensure_add_assign(Ownership::balance_on_hold(&reason, account))?;
		}
		Ok(balances)
	}
}

impl AccountCommitmentsProvider<u64, RuntimeCall> for LinkedWallets {
	type Weights = ();

	fn non_wallet_balances(accounts: &[u64]) -> Result<AccountCommitmentBalances, DispatchError> {
		let Some(account) = accounts.first() else {
			return Ok(AccountCommitmentBalances::default())
		};
		Ok(AccountCommitmentBalances {
			microgons: UnclaimedActivationGrants::get()
				.get(&Self::default_account(account))
				.copied()
				.unwrap_or_default(),
			..Default::default()
		})
	}
}
