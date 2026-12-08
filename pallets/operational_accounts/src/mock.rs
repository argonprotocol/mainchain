use crate::{
	AccountOwnershipProof, OpaqueEncryptionPubkey, Registration, RegistrationV1,
	UpstreamAccessProof, MINING_ACCOUNT_PROOF_MESSAGE_KEY, VAULT_ACCOUNT_PROOF_MESSAGE_KEY,
};
use argon_primitives::Signature;
use sp_core::{sr25519, Pair};
use sp_runtime::{traits::IdentifyAccount, AccountId32, MultiSigner};

use crate as pallet_operational_accounts;
use argon_primitives::{
	bitcoin::{
		BitcoinCosignScriptPubkey, BitcoinHeight, BitcoinXPub, CompressedBitcoinPubkey, Satoshis,
	},
	tick::Ticker,
	treasury::BondLotId,
	vault::{
		BitcoinLockFunding, BitcoinVaultProvider, CosignRequest, CosignerGuarantee,
		LostBitcoinCompensation, RegistrationVaultData, ReserveSecuritizationRequest,
	},
	AccountCommitmentsProvider, BitcoinFissionsProvider, CrosschainTransferProvider,
	MiningSlotProvider, OperationalRewardsPayer, TickProvider, TreasuryPoolProvider,
	VotingSchedule, MICROGONS_PER_ARGON,
};
use frame_support::traits::{
	fungible::{Inspect, Mutate},
	Currency,
};
use pallet_balances::AccountData;
use pallet_prelude::*;
use std::collections::{BTreeMap, BTreeSet};

use argon_primitives::{vault::VaultError, AccountId, AccountTransferTotals, VaultId};

pub type TestAccountId = AccountId;

type Block = frame_system::mocking::MockBlock<Test>;

frame_support::construct_runtime!(
	pub enum Test {
		System: frame_system,
		Balances: pallet_balances,
		OperationalAccounts: pallet_operational_accounts,
	}
);

#[derive_impl(frame_system::config_preludes::TestDefaultConfig as frame_system::DefaultConfig)]
impl frame_system::Config for Test {
	type AccountId = TestAccountId;
	type Lookup = IdentityLookup<Self::AccountId>;
	type Block = Block;
	type AccountData = AccountData<Balance>;
	type DbWeight = RocksDbWeight;
}

parameter_types! {
	pub static ExistentialDeposit: Balance = 10;
	pub static CurrentTick: Tick = 1;
}

pub struct MockTickProvider;
impl TickProvider<Block> for MockTickProvider {
	type Weights = ();

	fn previous_tick() -> Tick {
		CurrentTick::get().saturating_sub(1)
	}

	fn current_tick() -> Tick {
		CurrentTick::get()
	}

	fn elapsed_ticks() -> Tick {
		1
	}

	fn voting_schedule() -> VotingSchedule {
		unimplemented!()
	}

	fn ticker() -> Ticker {
		Ticker::new(1, 2)
	}

	fn blocks_at_tick(_: Tick) -> Vec<H256> {
		Vec::new()
	}
}

impl pallet_balances::Config for Test {
	type MaxLocks = ConstU32<0>;
	type MaxReserves = ConstU32<0>;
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
	pub const MaxAvailableAccessCodes: u32 = 2;
	pub const MaxAccessCodeAwardsPerFrame: u32 = 2;
	pub const MinimumUniswapTransfer: Balance = 250;
	pub const MinimumBitcoin: Balance = 2_000 * MICROGONS_PER_ARGON;
	pub const BitcoinLiquidityTolerance: Percent = Percent::from_percent(1);
	pub const MinimumBonds: Balance = 200;
	pub const OperationalMinimumUniswapTransfer: Balance = 3_000;
	pub const OperationalMinimumVaultSecuritization: Balance = 2_000 * MICROGONS_PER_ARGON;
	pub const BitcoinLockSizeForAccessCode: Balance = 5_000;
	pub const MiningSeatsForOperational: u32 = 2;
	pub const MiningSeatsPerAccessCode: u32 = 5;
	pub const OperationalCertificationsPerBonusReward: u32 = 5;
	pub const OperationalCertificationReward: Balance = 1_000;
	pub const OperationalCertificationBonusReward: Balance = 500;
	pub static IsCrosschainActivated: bool = true;
	pub static MicrogonsInByAccount:
		BTreeMap<TestAccountId, Balance> = BTreeMap::new();
	pub static MicrogonsOutByAccount:
		BTreeMap<TestAccountId, Balance> = BTreeMap::new();
	pub static FissionLiquidityByAccount:
		BTreeMap<TestAccountId, Balance> = BTreeMap::new();
	pub static RegistrationVaultDataByAccount:
		BTreeMap<TestAccountId, RegistrationVaultData<Balance>> = BTreeMap::new();
	pub static ActiveBondAmountsByVaultAndAccount:
		BTreeMap<(VaultId, TestAccountId), Balance> = BTreeMap::new();
	pub static ActiveMiningRewardsAccounts: BTreeSet<TestAccountId> = BTreeSet::new();
	pub static OperationalVaultsMarkedOperational: BTreeSet<TestAccountId> = BTreeSet::new();
	pub static ClaimableTreasuryBalance: Balance = 0;
	pub static ReferralRewards: Vec<(TestAccountId, Balance)> = Vec::new();
	pub static ClaimedOperationalRewards: Vec<(TestAccountId, Balance)> = Vec::new();
}

pub struct MockVaultProvider;
impl BitcoinVaultProvider for MockVaultProvider {
	type Weights = ();
	type Balance = Balance;
	type AccountId = TestAccountId;

	fn is_owner(_vault_id: VaultId, _account_id: &Self::AccountId) -> bool {
		false
	}

	fn get_vault_operator(_vault_id: VaultId) -> Option<Self::AccountId> {
		None
	}

	fn get_vault_delegate(_vault_id: VaultId) -> Option<Self::AccountId> {
		None
	}

	fn get_vault_id(account_id: &Self::AccountId) -> Option<VaultId> {
		RegistrationVaultDataByAccount::get()
			.get(account_id)
			.map(|entry| entry.vault_id)
	}

	fn get_registration_vault_data(
		account_id: &Self::AccountId,
	) -> Option<RegistrationVaultData<Self::Balance>> {
		RegistrationVaultDataByAccount::get().get(account_id).cloned()
	}

	fn get_committed_securitization(
		account_id: &Self::AccountId,
		_min_frames_remaining: FrameId,
	) -> Option<Self::Balance> {
		Self::get_registration_vault_data(account_id).map(|entry| entry.activated_securitization)
	}

	fn get_held_argonots(account_id: &Self::AccountId) -> Option<Self::Balance> {
		Self::get_vault_id(account_id).map(|_| Default::default())
	}

	fn encumber_argonots(
		_account_id: &Self::AccountId,
		_amount: Self::Balance,
	) -> Result<(), VaultError> {
		Ok(())
	}

	fn release_encumbered_argonots(
		_account_id: &Self::AccountId,
		_amount: Self::Balance,
	) -> Result<(), VaultError> {
		Ok(())
	}

	fn burn_encumbered_argonots(
		_account_id: &Self::AccountId,
		_amount: Self::Balance,
	) -> Result<(), VaultError> {
		Ok(())
	}

	fn account_became_operational(vault_operator_account: &TestAccountId) {
		OperationalVaultsMarkedOperational::mutate(|entries| {
			entries.insert(vault_operator_account.clone());
		});
	}

	fn record_bitcoin_lock_funding(
		_vault_id: VaultId,
		_before: BitcoinLockFunding<Self::Balance>,
		_after: BitcoinLockFunding<Self::Balance>,
	) -> Result<(), VaultError> {
		unimplemented!()
	}

	fn set_bitcoin_lock_flexible(
		_vault_id: VaultId,
		_activated_securitization: Self::Balance,
		_is_flexible: bool,
	) -> Result<(), VaultError> {
		unimplemented!()
	}

	fn reserve_securitization(
		_vault_id: VaultId,
		_locker: &Self::AccountId,
		_securitization: &CosignerGuarantee<Self::Balance>,
		_request: ReserveSecuritizationRequest<Self::Balance>,
	) -> Result<(Self::Balance, Self::Balance), VaultError> {
		unimplemented!()
	}

	fn release_bitcoin_lock_securitization(
		_vault_id: VaultId,
		_securitization: &CosignerGuarantee<Self::Balance>,
		_funded_satoshis: Satoshis,
		_lock_expiration: BitcoinHeight,
		_is_flexible: bool,
	) -> Result<(), VaultError> {
		unimplemented!()
	}

	fn burn(
		_vault_id: VaultId,
		_guarantees: &[(&CosignerGuarantee<Self::Balance>, Satoshis)],
		_lock_expiration: BitcoinHeight,
		_is_flexible: bool,
		_market_rate: Self::Balance,
	) -> Result<Self::Balance, VaultError> {
		unimplemented!()
	}

	fn compensate_lost_bitcoin(
		_vault_id: VaultId,
		_beneficiary: &Self::AccountId,
		_securitization: &CosignerGuarantee<Self::Balance>,
		_funded_satoshis: Satoshis,
		_lock_expiration: BitcoinHeight,
		_is_flexible: bool,
		_market_rate: Self::Balance,
	) -> Result<LostBitcoinCompensation<Self::Balance>, VaultError> {
		unimplemented!()
	}

	fn create_utxo_script_pubkey(
		_vault_id: VaultId,
		_owner_pubkey: CompressedBitcoinPubkey,
		_vault_claim_height: BitcoinHeight,
		_open_claim_height: BitcoinHeight,
		_current_height: BitcoinHeight,
	) -> Result<(BitcoinXPub, BitcoinXPub, BitcoinCosignScriptPubkey), VaultError> {
		unimplemented!()
	}

	fn update_pending_cosign(
		_vault_id: VaultId,
		_collect_due_frame: FrameId,
		_request: CosignRequest<Self::AccountId>,
		_should_remove: bool,
	) {
	}
}

pub struct MockMiningSlotProvider;
impl MiningSlotProvider<TestAccountId> for MockMiningSlotProvider {
	type Weights = ();

	fn has_outstanding_bids(_: &[TestAccountId]) -> bool {
		false
	}

	fn has_active_rewards_account_seat(account_id: &TestAccountId) -> bool {
		ActiveMiningRewardsAccounts::get().contains(account_id)
	}
}

pub struct MockBitcoinFissionsProvider;
impl BitcoinFissionsProvider<TestAccountId, Balance> for MockBitcoinFissionsProvider {
	type Weights = ();

	fn get_account_fission_liquidity(account_id: &TestAccountId) -> Balance {
		FissionLiquidityByAccount::get().get(account_id).copied().unwrap_or_default()
	}
}

pub struct MockTreasuryPoolProvider;
impl TreasuryPoolProvider<TestAccountId> for MockTreasuryPoolProvider {
	type MaxBondCollateralLots = ConstU32<10>;
	type Weights = ();
	type Balance = Balance;

	fn vault_securitization_changed(
		_vault_id: VaultId,
		_securitization: Self::Balance,
	) -> DispatchResult {
		Ok(())
	}

	fn has_vault_bond_participation(vault_id: VaultId, account_id: &TestAccountId) -> bool {
		Self::active_vault_bond_amount(vault_id, account_id) > 0
	}

	fn active_vault_bond_amount(vault_id: VaultId, account_id: &TestAccountId) -> Self::Balance {
		ActiveBondAmountsByVaultAndAccount::get()
			.get(&(vault_id, account_id.clone()))
			.copied()
			.unwrap_or_default()
	}

	fn active_account_vault_bond_amount(account_id: &TestAccountId) -> Self::Balance {
		let mut amount = 0;
		for ((_, owner), balance) in ActiveBondAmountsByVaultAndAccount::get() {
			if owner == *account_id {
				amount = amount.saturating_add(balance);
			}
		}
		amount
	}

	fn encumber_bond_microgons(
		_account_id: &TestAccountId,
		_microgon_amount: Self::Balance,
		_bond_lot_ids: Option<&[BondLotId]>,
	) -> DispatchResult {
		Ok(())
	}

	fn release_encumbered_bond_microgons(
		_account_id: &TestAccountId,
		_microgon_amount: Self::Balance,
	) -> DispatchResult {
		Ok(())
	}

	fn burn_encumbered_bond_microgons(
		_account_id: &TestAccountId,
		_microgon_amount: Self::Balance,
	) -> sp_runtime::DispatchResult {
		Ok(())
	}
}

pub struct MockCrosschainTransferProvider;
impl CrosschainTransferProvider<TestAccountId> for MockCrosschainTransferProvider {
	type Weights = ();
	type Balance = Balance;

	fn is_crosschain_activated() -> bool {
		IsCrosschainActivated::get()
	}

	fn account_transfer_totals(account_id: &TestAccountId) -> AccountTransferTotals<Self::Balance> {
		AccountTransferTotals {
			microgons_in: MicrogonsInByAccount::get().get(account_id).copied().unwrap_or_default(),
			microgons_out: MicrogonsOutByAccount::get()
				.get(account_id)
				.copied()
				.unwrap_or_default(),
			..Default::default()
		}
	}
}

impl AccountCommitmentsProvider<TestAccountId, RuntimeCall> for ReferralRewards {
	type Weights = ();

	fn reward_share(_: &TestAccountId) -> Permill {
		Permill::one()
	}

	fn on_referral_reward_paid(claimant: &TestAccountId, amount: Balance) -> DispatchResult {
		Self::mutate(|rewards| rewards.push((claimant.clone(), amount)));
		Ok(())
	}
}

pub struct MockOperationalRewardsPayer;
impl OperationalRewardsPayer<TestAccountId, Balance> for MockOperationalRewardsPayer {
	type Weights = ();
	fn claim_reward(account_id: &TestAccountId, amount: Balance) -> DispatchResult {
		let available = ClaimableTreasuryBalance::get();
		if amount > available {
			return Err(DispatchError::Other("insufficient mock treasury balance"));
		}

		ClaimableTreasuryBalance::set(available.saturating_sub(amount));
		ClaimedOperationalRewards::mutate(|claimed| claimed.push((account_id.clone(), amount)));
		Ok(())
	}
}

impl pallet_operational_accounts::Config for Test {
	type OperationalRegistrationHook = ();
	type AccountCommitments = ReferralRewards;
	type PositionProvider = ();
	type Balance = Balance;
	type MaxAvailableAccessCodes = MaxAvailableAccessCodes;
	type MaxAccessCodeAwardsPerFrame = MaxAccessCodeAwardsPerFrame;
	type MinimumUniswapTransfer = MinimumUniswapTransfer;
	type MinimumBitcoin = MinimumBitcoin;
	type BitcoinLiquidityTolerance = BitcoinLiquidityTolerance;
	type MinimumBonds = MinimumBonds;
	type OperationalMinimumUniswapTransfer = OperationalMinimumUniswapTransfer;
	type OperationalMinimumVaultSecuritization = OperationalMinimumVaultSecuritization;
	type BitcoinLockSizeForAccessCode = BitcoinLockSizeForAccessCode;
	type MiningSeatsForOperational = MiningSeatsForOperational;
	type MiningSeatsPerAccessCode = MiningSeatsPerAccessCode;
	type OperationalCertificationsPerBonusReward = OperationalCertificationsPerBonusReward;
	type OperationalCertificationReward = OperationalCertificationReward;
	type OperationalCertificationBonusReward = OperationalCertificationBonusReward;
	type VaultProvider = MockVaultProvider;
	type MiningSlotProvider = MockMiningSlotProvider;
	type BitcoinFissionsProvider = MockBitcoinFissionsProvider;
	type TreasuryPoolProvider = MockTreasuryPoolProvider;
	type CrosschainTransferProvider = MockCrosschainTransferProvider;
	type Currency = Balances;
	type OperationalRewardsPayer = MockOperationalRewardsPayer;
	type TickProvider = MockTickProvider;
	type WeightInfo = ();
}

pub fn new_test_ext() -> TestState {
	let mut ext = new_test_with_genesis::<Test>(|t: &mut Storage| {
		pallet_operational_accounts::GenesisConfig::<Test> {
			is_operational_account_invite_only: false,
			..Default::default()
		}
		.assimilate_storage(t)
		.unwrap();
	});
	ext.execute_with(|| {
		CurrentTick::set(1);
		IsCrosschainActivated::set(true);
		MicrogonsInByAccount::set(BTreeMap::new());
		MicrogonsOutByAccount::set(BTreeMap::new());
		FissionLiquidityByAccount::set(BTreeMap::new());
		RegistrationVaultDataByAccount::set(BTreeMap::new());
		ActiveBondAmountsByVaultAndAccount::set(BTreeMap::new());
		ActiveMiningRewardsAccounts::set(BTreeSet::new());
		OperationalVaultsMarkedOperational::set(BTreeSet::new());
		ClaimableTreasuryBalance::set(0);
		ClaimedOperationalRewards::set(Vec::new());
		ReferralRewards::set(Vec::new());
	});
	ext
}

pub fn set_crosschain_activated(activated: bool) {
	IsCrosschainActivated::set(activated);
}

pub fn record_microgons_in(account_id: &TestAccountId, amount: Balance) {
	MicrogonsInByAccount::mutate(|accounts| {
		accounts.insert(account_id.clone(), amount);
	});
}

pub fn record_microgons_out(account_id: &TestAccountId, amount: Balance) {
	MicrogonsOutByAccount::mutate(|accounts| {
		accounts.insert(account_id.clone(), amount);
	});
}

pub fn record_fission_liquidity(account_id: &TestAccountId, amount: Balance) {
	FissionLiquidityByAccount::mutate(|accounts| {
		accounts.insert(account_id.clone(), amount);
	});
}

pub fn fission_liquidity(account_id: &TestAccountId) -> Balance {
	FissionLiquidityByAccount::get().get(account_id).copied().unwrap_or_default()
}

pub fn record_active_vault_bond_amount(
	vault_id: VaultId,
	account_id: &TestAccountId,
	amount: Balance,
) {
	ActiveBondAmountsByVaultAndAccount::mutate(|entries| {
		entries.insert((vault_id, account_id.clone()), amount);
	});
}

pub fn set_argon_balance(account_id: &TestAccountId, amount: Balance) {
	let current = Balances::balance(account_id);
	if amount > current {
		let _ = Balances::mint_into(account_id, amount.saturating_sub(current));
		return;
	}

	let _ = Balances::make_free_balance_be(account_id, amount);
}

pub fn set_registration_lookup(
	vault_account: TestAccountId,
	mining_account: TestAccountId,
	activated_securitization: Balance,
	securitization: Balance,
	active_vault_bond_amount: Balance,
	mining_seat_count: u32,
) {
	let account_bytes: &[u8] = vault_account.as_ref();
	let vault_id = u32::from_le_bytes(account_bytes[0..4].try_into().unwrap_or([0u8; 4]));
	RegistrationVaultDataByAccount::mutate(|entries| {
		entries.insert(
			vault_account.clone(),
			RegistrationVaultData { vault_id, activated_securitization, securitization },
		);
	});
	if active_vault_bond_amount > 0 {
		record_active_vault_bond_amount(vault_id, &vault_account, active_vault_bond_amount);
	}
	if mining_seat_count > 0 {
		ActiveMiningRewardsAccounts::mutate(|entries| {
			entries.insert(mining_account);
		});
	}
}

pub fn has_vault_operational_mark(vault_account: &TestAccountId) -> bool {
	OperationalVaultsMarkedOperational::get().contains(vault_account)
}

#[derive(Clone)]
pub(crate) struct AccountSet {
	pub(crate) owner: TestAccountId,
	pub(crate) vault: TestAccountId,
	pub(crate) mining: TestAccountId,
	pub(crate) encryption_pubkey: OpaqueEncryptionPubkey,
	owner_seed: u8,
	pub(crate) vault_proof: AccountOwnershipProof,
	pub(crate) mining_proof: AccountOwnershipProof,
}

impl AccountSet {
	pub(crate) fn registration(
		&self,
		access_proof: Option<UpstreamAccessProof<TestAccountId>>,
	) -> Registration<Test> {
		let mut registration = RegistrationV1 {
			operational_account: self.owner.clone(),
			encryption_pubkey: self.encryption_pubkey.clone(),
			operational_account_proof: AccountOwnershipProof {
				signature: sr25519::Signature::from_raw([0; 64]).into(),
			},
			vault_account: self.vault.clone(),
			mining_account: self.mining.clone(),
			vault_account_proof: self.vault_proof.clone(),
			mining_account_proof: self.mining_proof.clone(),
			access_proof,
		};
		registration.operational_account_proof.signature =
			sr25519::Pair::from_seed(&[self.owner_seed; 32])
				.sign(&registration.signing_hash())
				.into();
		Registration::V1(registration)
	}
}

fn make_linked_account(
	owner: &TestAccountId,
	seed: u8,
	domain: &[u8],
) -> (TestAccountId, AccountOwnershipProof) {
	let pair = sr25519::Pair::from_seed(&[seed; 32]);
	let account_id = MultiSigner::from(pair.public()).into_account();
	let proof = make_account_proof(owner, &account_id, seed, domain);
	(account_id, proof)
}

pub(crate) fn account_id_from_seed(seed: u8) -> TestAccountId {
	let pair = sr25519::Pair::from_seed(&[seed; 32]);
	MultiSigner::from(pair.public()).into_account()
}

pub(crate) fn make_account_proof(
	owner: &TestAccountId,
	account_id: &TestAccountId,
	seed: u8,
	domain: &[u8],
) -> AccountOwnershipProof {
	let pair = sr25519::Pair::from_seed(&[seed; 32]);
	let account_id =
		AccountId32::decode(&mut account_id.encode().as_slice()).expect("account id32");
	let message = (domain, owner, &account_id).using_encoded(blake2_256);
	let signature: Signature = pair.sign(message.as_slice()).into();
	AccountOwnershipProof { signature }
}

pub(crate) fn make_account_set(owner_seed: u8, vault_seed: u8, mining_seed: u8) -> AccountSet {
	let owner = account_id_from_seed(owner_seed);
	let encryption_pubkey = OpaqueEncryptionPubkey([owner_seed; 32]);
	let (vault, vault_proof) =
		make_linked_account(&owner, vault_seed, VAULT_ACCOUNT_PROOF_MESSAGE_KEY);
	let (mining, mining_proof) =
		make_linked_account(&owner, mining_seed, MINING_ACCOUNT_PROOF_MESSAGE_KEY);
	AccountSet { owner, vault, mining, encryption_pubkey, owner_seed, vault_proof, mining_proof }
}
