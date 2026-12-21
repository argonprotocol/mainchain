use crate as pallet_crosschain_transfer;
use crate::{ChainConfig, GatewayActivityStorageProof, SourceChain};
use alloy_primitives::{Address as AlloyAddress, B256};
use alloy_sol_types::SolEvent;
use argon_ethereum_contracts::minting_gateway::{
	append_activity_root, GatewayActivityState as ContractGatewayActivityState,
	TransferToArgonStarted,
};
use argon_primitives::{
	bitcoin::{
		BitcoinCosignScriptPubkey, BitcoinHeight, BitcoinXPub, CompressedBitcoinPubkey, Satoshis,
	},
	tick::Ticker,
	treasury::BondLotId,
	vault::{
		BitcoinLockFunding, BitcoinVaultProvider, CosignRequest, CosignerGuarantee,
		LostBitcoinCompensation, RegistrationVaultData, ReserveSecuritizationRequest,
		VaultArgonotSecuritization, VaultError,
	},
	AccountSecurityProvider, AssetKind, EthereumAccountStorageProof,
	EthereumAccountStorageWitnessRef, EthereumBlockNumber, EthereumExecutionBlockProof,
	EthereumLog, EthereumProofBlock, EthereumReceiptLogProofBatch, EthereumStorageSlotProof,
	EthereumVerifyError, EthereumVerifyProvider, GatewayTransferObserver,
	GatewayTransferObserverWeightInfo, OperationalAccountsHook, PriceProvider, TickProvider,
	TreasuryPoolProvider, UniswapPurchase, UniswapPurchaseProvider, VaultId, VotingSchedule,
};
use frame_support::traits::{StorageInstance, StorageMapShim};
use pallet_prelude::*;
use sp_arithmetic::FixedU128;
use sp_runtime::{
	traits::{AccountIdConversion, ConstU128, ConstU64},
	AccountId32,
};
use std::collections::BTreeMap;

const LEGACY_TOKEN_GATEWAY_PALLET_ID: [u8; 8] = [0xa0, 0x9b, 0x1c, 0x60, 0xe8, 0x65, 0x02, 0x45];

type Block = frame_system::mocking::MockBlock<Test>;
pub type TestAccountId = AccountId32;
type ArgonToken = pallet_balances::Instance1;
type OwnershipToken = pallet_balances::Instance2;

frame_support::construct_runtime!(
	pub enum Test {
		System: frame_system,
		Balances: pallet_balances::<Instance1>::{Pallet, Call, Storage, Config<T>, Event<T>},
		Ownership: pallet_balances::<Instance2>::{Pallet, Call, Storage, Config<T>, Event<T>},
		CrosschainTransfer: pallet_crosschain_transfer,
		AccountCommitments: pallet_account_commitments,
	}
);

#[derive_impl(frame_system::config_preludes::TestDefaultConfig as frame_system::DefaultConfig)]
impl frame_system::Config for Test {
	type AccountId = TestAccountId;
	type Lookup = IdentityLookup<Self::AccountId>;
	type Block = Block;
	type AccountData = pallet_balances::AccountData<Balance>;
	type DbWeight = RocksDbWeight;
}

parameter_types! {
	pub static ExistentialDeposit: Balance = 1;
	pub static OwnershipExistentialDeposit: Balance = 1;
	pub const CrosschainTransferPalletId: PalletId = PalletId(*b"xchaintr");
	pub CrosschainTransferEthereumBurnAccount: TestAccountId = CrosschainTransferPalletId::get()
		.into_sub_account_truncating((pallet_crosschain_transfer::SourceChain::Ethereum, *b"burn"));
	pub static MaxActivitiesPerGatewayProof: u32 = 128;
	pub const MaxActivitiesPerReceiptProof: u32 = 16;
	pub const MaxReceiptProofsPerExtrinsic: u32 = 6;
	pub const MaxCouncilMembers: u32 = 100;
	pub const MaxQueueApprovalsPerCall: u32 = 32;
	pub const TransferOutValidityEthereumBlocks: EthereumBlockNumber = 72_000;
	pub const MaxVerifiedExecutionBlockAgeTicks: Tick = 60;
	pub const TransferOutMintingAuthorityTipBasisPoints: u32 = 150;
	pub const MinTransferCollateralIncrement: Balance = 10_000;
	pub const DefaultMinimumMintingAuthorityMicrogonValue: Balance = 10_000;
	pub const MaxPendingTransferOutsPerDestinationChain: u32 = 100;
	pub const CouncilRotationFrames: FrameId = 10;
	pub static CurrentFrameId: FrameId = 1;
	pub static CurrentTick: Tick = 0;
	pub static CurrentTicker: Ticker = Ticker::new(1_000, 2);
	pub static ArgonPriceInUsd: FixedU128 = FixedU128::one();
	pub static ArgonotPriceInUsd: FixedU128 = FixedU128::one();
	pub static EthereumPriceInUsd: Option<FixedU128> = None;
	pub static EthereumGasPriceInWei: Option<u128> = None;
	pub static LowestMicrogonsPerArgonot: Option<Balance> = None;
	pub static ProofVerificationAllowed: bool = true;
	pub static RejectPurchaseAdmission: bool = false;
	pub static RejectTransferIn: bool = false;
	pub static ProofVerificationRejectedTransactionIndexes: Vec<u64> = Vec::new();
	pub static LatestExecutionBlockNumber: Option<EthereumBlockNumber> = Some(1_000);
	pub static LatestExecutionBlockTimestamp: Option<u64> = Some(0);
	pub static ReceivedTransfers: Vec<(TestAccountId, AssetKind, Balance)> = Vec::new();
	pub static RequestedTransfers: Vec<H256> = Vec::new();
	pub static FinalizedTransfers: Vec<H256> = Vec::new();
	pub static RefundedTransfers: Vec<H256> = Vec::new();
	pub static MigrationOperatorVaults: Vec<TestAccountId> = Vec::new();
	pub static OperatorFinancialWallets: BTreeMap<TestAccountId, Vec<TestAccountId>> = BTreeMap::new();
	pub static ArgonFlowUpdates: Vec<(TestAccountId, Balance)> = Vec::new();
pub static RegistrationVaultDataByOperator:
	BTreeMap<TestAccountId, RegistrationVaultData<Balance>> = BTreeMap::new();
pub static ArgonotSecuritizationByOperator:
	BTreeMap<TestAccountId, VaultArgonotSecuritization<Balance>> = BTreeMap::new();
pub static ActiveBondAmountsByVaultAndAccount:
	BTreeMap<(VaultId, TestAccountId), Balance> = BTreeMap::new();
pub static EncumberedBondMicrogonsByAccount:
	BTreeMap<TestAccountId, Balance> = BTreeMap::new();
}

pub struct MigrationAccountSecurity;
impl AccountSecurityProvider<TestAccountId> for MigrationAccountSecurity {
	type Weights = ();

	fn default_account(account: &TestAccountId) -> TestAccountId {
		OperatorFinancialWallets::get()
			.into_iter()
			.find_map(|(default, wallets)| wallets.contains(account).then_some(default))
			.unwrap_or_else(|| account.clone())
	}

	fn linked_accounts(account: &TestAccountId) -> Vec<TestAccountId> {
		OperatorFinancialWallets::get()
			.remove(&Self::default_account(account))
			.unwrap_or_else(|| vec![account.clone()])
	}

	fn max_linked_accounts() -> u32 {
		102
	}

	fn register_account_group(_: &TestAccountId) -> DispatchResult {
		Ok(())
	}
}

pub struct MockPriceProvider;
impl PriceProvider<Balance> for MockPriceProvider {
	type Weights = ();

	fn get_latest_btc_price_in_usd() -> Option<FixedU128> {
		Some(FixedU128::one())
	}

	fn get_latest_argon_price_in_usd() -> Option<FixedU128> {
		Some(ArgonPriceInUsd::get())
	}

	fn get_argonot_price_in_usd() -> Option<FixedU128> {
		Some(ArgonotPriceInUsd::get())
	}

	fn get_average_ethereum_prices(_frames: FrameId) -> Option<(FixedU128, u128)> {
		Some((EthereumPriceInUsd::get()?, EthereumGasPriceInWei::get()?))
	}

	fn get_target_argon_price_in_usd() -> Option<FixedU128> {
		Some(ArgonPriceInUsd::get())
	}

	fn get_lowest_microgons_per_argonot(_frames: FrameId) -> Option<Balance> {
		LowestMicrogonsPerArgonot::get().or_else(Self::get_microgons_per_argonot)
	}

	fn get_argon_cpi() -> Option<argon_primitives::ArgonCPI> {
		None
	}

	fn get_average_cpi_for_ticks(_tick_range: (Tick, Tick)) -> argon_primitives::ArgonCPI {
		Default::default()
	}

	fn get_circulation() -> Balance {
		0
	}

	fn get_redemption_r_value() -> Option<FixedU128> {
		None
	}
}

impl pallet_balances::Config<ArgonToken> for Test {
	type RuntimeEvent = RuntimeEvent;
	type RuntimeHoldReason = RuntimeHoldReason;
	type RuntimeFreezeReason = RuntimeFreezeReason;
	type WeightInfo = ();
	type Balance = Balance;
	type DustRemoval = ();
	type ExistentialDeposit = ExistentialDeposit;
	type AccountStore = System;
	type ReserveIdentifier = [u8; 8];
	type FreezeIdentifier = u8;
	type MaxLocks = ();
	type MaxReserves = ();
	type MaxFreezes = ConstU32<1>;
	type DoneSlashHandler = ();
}

impl pallet_balances::Config<OwnershipToken> for Test {
	type RuntimeEvent = RuntimeEvent;
	type RuntimeHoldReason = RuntimeHoldReason;
	type RuntimeFreezeReason = RuntimeFreezeReason;
	type WeightInfo = ();
	type Balance = Balance;
	type DustRemoval = ();
	type ExistentialDeposit = OwnershipExistentialDeposit;
	type AccountStore = StorageMapShim<
		pallet_balances::Account<Test, OwnershipToken>,
		TestAccountId,
		pallet_balances::AccountData<Balance>,
	>;
	type ReserveIdentifier = [u8; 8];
	type FreezeIdentifier = u8;
	type MaxLocks = ();
	type MaxReserves = ();
	type MaxFreezes = ConstU32<1>;
	type DoneSlashHandler = ();
}

pub struct MockEthereumVerifier;
impl EthereumVerifyProvider for MockEthereumVerifier {
	type Weights = ();

	fn verify_receipt_logs<MaxProofBlocks, MaxReceiptLogs>(
		proof_batch: &EthereumReceiptLogProofBatch<MaxProofBlocks, MaxReceiptLogs>,
	) -> Result<(), EthereumVerifyError>
	where
		MaxProofBlocks: Get<u32>,
		MaxReceiptLogs: Get<u32>,
	{
		if !ProofVerificationAllowed::get() {
			return Err(EthereumVerifyError::InvalidProof);
		}
		let rejected_indexes = ProofVerificationRejectedTransactionIndexes::get();
		if proof_batch
			.blocks
			.iter()
			.flat_map(|block| &block.receipt_logs)
			.any(|log| rejected_indexes.contains(&log.transaction_index))
		{
			return Err(EthereumVerifyError::InvalidProof);
		}
		Ok(())
	}

	fn verify_storage_at_block<'a>(
		block: &EthereumExecutionBlockProof,
		_accounts: impl IntoIterator<Item = (H160, EthereumAccountStorageWitnessRef<'a>)>,
	) -> Result<EthereumProofBlock, EthereumVerifyError> {
		if !ProofVerificationAllowed::get() {
			return Err(EthereumVerifyError::InvalidProof);
		}

		Ok(EthereumProofBlock {
			hash: block.anchor_block_hash,
			number: Self::latest_execution_block_number().unwrap_or_default(),
			timestamp_millis: Self::latest_execution_block_timestamp().unwrap_or_default(),
		})
	}

	fn latest_execution_block_number() -> Option<EthereumBlockNumber> {
		LatestExecutionBlockNumber::get()
	}

	fn latest_execution_block_timestamp() -> Option<u64> {
		LatestExecutionBlockTimestamp::get()
	}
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
		CurrentTick::get()
	}

	fn voting_schedule() -> VotingSchedule {
		todo!()
	}

	fn ticker() -> Ticker {
		CurrentTicker::get()
	}

	fn blocks_at_tick(_tick: Tick) -> Vec<<Block as sp_runtime::traits::Block>::Hash> {
		Vec::new()
	}
}

pub struct MockGatewayTransferObserver;
impl GatewayTransferObserverWeightInfo for MockGatewayTransferObserver {
	fn on_transfer_in() -> Weight {
		Weight::from_parts(1, 0)
	}
	fn on_transfer_out_requested() -> Weight {
		Weight::from_parts(2, 0)
	}
	fn on_transfer_out_finalized() -> Weight {
		Weight::from_parts(3, 0)
	}
	fn on_transfer_out_refunded() -> Weight {
		Weight::from_parts(7, 0)
	}
}

impl GatewayTransferObserver<TestAccountId, Balance> for MockGatewayTransferObserver {
	type Weights = Self;

	fn on_transfer_in(
		recipient: &TestAccountId,
		asset: AssetKind,
		amount: Balance,
	) -> DispatchResult {
		if RejectTransferIn::get() {
			return Err(DispatchError::Other("investment accounting unavailable"))
		}
		ReceivedTransfers::mutate(|transfers| transfers.push((recipient.clone(), asset, amount)));
		Ok(())
	}

	fn on_transfer_out_requested(id: H256) {
		RequestedTransfers::mutate(|ids| ids.push(id));
		AccountCommitments::on_transfer_out_requested(id);
	}

	fn on_transfer_out_finalized(id: H256) {
		FinalizedTransfers::mutate(|ids| ids.push(id));
		AccountCommitments::on_transfer_out_finalized(id);
	}

	fn on_transfer_out_refunded(
		id: H256,
		recipient: &TestAccountId,
		asset: AssetKind,
		amount: Balance,
	) -> DispatchResult {
		RefundedTransfers::mutate(|ids| ids.push(id));
		AccountCommitments::on_transfer_out_refunded(id, recipient, asset, amount)
	}
}

pub struct MockOperationalAccountsHook;
impl OperationalAccountsHook<TestAccountId, Balance> for MockOperationalAccountsHook {
	type Weights = ();
	fn account_uniswap_argon_transfers_in_updated(account_id: &TestAccountId) {
		let amount = crate::TransferTotalsByAccount::<Test>::get(account_id).microgons_in;
		ArgonFlowUpdates::mutate(|updates| updates.push((account_id.clone(), amount)));
	}
}

pub struct MockVaultProvider;
impl BitcoinVaultProvider for MockVaultProvider {
	type Weights = ();
	type Balance = Balance;
	type AccountId = TestAccountId;

	fn is_owner(vault_id: VaultId, account_id: &Self::AccountId) -> bool {
		RegistrationVaultDataByOperator::get()
			.get(account_id)
			.map(|entry| entry.vault_id == vault_id)
			.unwrap_or(false)
	}

	fn get_vault_operator(vault_id: VaultId) -> Option<Self::AccountId> {
		RegistrationVaultDataByOperator::get().iter().find_map(|(account_id, entry)| {
			(entry.vault_id == vault_id).then_some(account_id.clone())
		})
	}

	fn get_vault_delegate(_vault_id: VaultId) -> Option<Self::AccountId> {
		None
	}

	fn get_vault_id(account_id: &Self::AccountId) -> Option<VaultId> {
		RegistrationVaultDataByOperator::get()
			.get(account_id)
			.map(|entry| entry.vault_id)
	}

	fn get_registration_vault_data(
		account_id: &Self::AccountId,
	) -> Option<RegistrationVaultData<Self::Balance>> {
		RegistrationVaultDataByOperator::get().get(account_id).cloned()
	}

	fn get_committed_securitization(
		account_id: &Self::AccountId,
		_min_frames_remaining: FrameId,
	) -> Option<Self::Balance> {
		Self::get_registration_vault_data(account_id).map(|entry| entry.activated_securitization)
	}

	fn get_held_argonots(account_id: &Self::AccountId) -> Option<Self::Balance> {
		Self::get_vault_id(account_id).map(|_| {
			ArgonotSecuritizationByOperator::get()
				.get(account_id)
				.map(|commitment| commitment.held_micronots)
				.unwrap_or_default()
		})
	}

	fn encumber_argonots(
		account_id: &Self::AccountId,
		amount: Self::Balance,
	) -> Result<(), VaultError> {
		Self::get_vault_id(account_id).ok_or(VaultError::VaultNotFound)?;
		let mut commitment = ArgonotSecuritizationByOperator::get()
			.get(account_id)
			.cloned()
			.unwrap_or_default();
		let Some(next_encumbered) = commitment.encumbered_micronots.checked_add(amount) else {
			return Err(VaultError::InternalError);
		};
		if next_encumbered > commitment.held_micronots {
			return Err(VaultError::ArgonotsBelowEncumberedBacking);
		}
		commitment.encumbered_micronots = next_encumbered;
		ArgonotSecuritizationByOperator::mutate(|entries| {
			entries.insert(account_id.clone(), commitment);
		});
		Ok(())
	}

	fn release_encumbered_argonots(
		account_id: &Self::AccountId,
		amount: Self::Balance,
	) -> Result<(), VaultError> {
		Self::get_vault_id(account_id).ok_or(VaultError::VaultNotFound)?;
		let mut commitment = ArgonotSecuritizationByOperator::get()
			.get(account_id)
			.cloned()
			.unwrap_or_default();
		commitment.encumbered_micronots = commitment.encumbered_micronots.saturating_sub(amount);
		ArgonotSecuritizationByOperator::mutate(|entries| {
			entries.insert(account_id.clone(), commitment);
		});
		Ok(())
	}

	fn burn_encumbered_argonots(
		account_id: &Self::AccountId,
		amount: Self::Balance,
	) -> Result<(), VaultError> {
		Self::get_vault_id(account_id).ok_or(VaultError::VaultNotFound)?;
		let mut commitment = ArgonotSecuritizationByOperator::get()
			.get(account_id)
			.cloned()
			.unwrap_or_default();
		commitment.held_micronots = commitment
			.held_micronots
			.checked_sub(amount)
			.ok_or(VaultError::ArgonotsBelowEncumberedBacking)?;
		commitment.encumbered_micronots = commitment
			.encumbered_micronots
			.checked_sub(amount)
			.ok_or(VaultError::ArgonotsBelowEncumberedBacking)?;
		ArgonotSecuritizationByOperator::mutate(|entries| {
			entries.insert(account_id.clone(), commitment);
		});
		Ok(())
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
		ActiveBondAmountsByVaultAndAccount::get()
			.iter()
			.filter(|((_, entry_account_id), _)| entry_account_id == account_id)
			.fold(0, |total, (_, amount)| total.saturating_add(*amount))
	}

	fn encumber_bond_microgons(
		account_id: &TestAccountId,
		microgon_amount: Self::Balance,
		_bond_lot_ids: Option<&[BondLotId]>,
	) -> DispatchResult {
		if microgon_amount.is_zero() {
			return Ok(());
		}

		let active_bond_microgons = ActiveBondAmountsByVaultAndAccount::get()
			.iter()
			.filter(|((_, entry_account_id), _)| entry_account_id == account_id)
			.fold(0, |total, (_, amount)| total.saturating_add(*amount));
		let next_encumbered = encumbered_bond_microgons(account_id).saturating_add(microgon_amount);
		if active_bond_microgons < next_encumbered {
			return Err(DispatchError::Other("ActiveBondAmountBelowEncumberedBacking"));
		}

		EncumberedBondMicrogonsByAccount::mutate(|entries| {
			let entry = entries.entry(account_id.clone()).or_default();
			*entry = entry.saturating_add(microgon_amount);
		});
		Ok(())
	}

	fn release_encumbered_bond_microgons(
		account_id: &TestAccountId,
		microgon_amount: Self::Balance,
	) -> DispatchResult {
		if microgon_amount.is_zero() {
			return Ok(());
		}

		EncumberedBondMicrogonsByAccount::mutate(|entries| {
			let entry = entries.entry(account_id.clone()).or_default();
			*entry = entry.saturating_sub(microgon_amount);
		});
		Ok(())
	}

	fn burn_encumbered_bond_microgons(
		account_id: &TestAccountId,
		microgon_amount: Self::Balance,
	) -> DispatchResult {
		if microgon_amount.is_zero() {
			return Ok(());
		}

		let current_encumbered = encumbered_bond_microgons(account_id);
		ensure!(current_encumbered >= microgon_amount, DispatchError::Other("InsufficientBond"));
		EncumberedBondMicrogonsByAccount::mutate(|entries| {
			let entry = entries.entry(account_id.clone()).or_default();
			*entry = entry.saturating_sub(microgon_amount);
		});
		ActiveBondAmountsByVaultAndAccount::mutate(|entries| {
			let mut remaining = microgon_amount;
			for ((_, entry_account_id), amount) in entries.iter_mut() {
				if *entry_account_id != *account_id || remaining.is_zero() {
					continue;
				}

				let burned = (*amount).min(remaining);
				*amount = amount.saturating_sub(burned);
				remaining = remaining.saturating_sub(burned);
			}
		});
		Ok(())
	}
}

pub struct RecordedPurchasesInstance;
impl StorageInstance for RecordedPurchasesInstance {
	fn pallet_prefix() -> &'static str {
		"MockPurchaseProvider"
	}
	const STORAGE_PREFIX: &'static str = "Purchases";
}

pub type RecordedPurchases =
	StorageValue<RecordedPurchasesInstance, Vec<(TestAccountId, UniswapPurchase)>, ValueQuery>;

pub struct MockPurchaseProvider;
impl UniswapPurchaseProvider<TestAccountId> for MockPurchaseProvider {
	type Weights = ();

	fn record_transferred_purchase(
		account: &TestAccountId,
		purchase: &UniswapPurchase,
	) -> DispatchResult {
		RecordedPurchases::append((account.clone(), purchase.clone()));
		ensure!(!RejectPurchaseAdmission::get(), TokenError::FundsUnavailable);
		Ok(())
	}
}

// Nonzero cleanup weights let proof tests exercise FRAME block-weight reclamation.
pub struct TestWeightInfo;

impl crate::weights::WeightInfo for TestWeightInfo {
	fn count_expiring_transfers(_: u32) -> Weight {
		Weight::zero()
	}
	fn refund_transfer_with_shared_authorities() -> Weight {
		Weight::from_parts(10_000_000, 1_000)
	}
	fn refund_transfer_with_distinct_authorities() -> Weight {
		Weight::from_parts(10_000_000, 1_000)
	}

	fn provider_last_state_by_chain() -> Weight {
		Weight::zero()
	}
	fn provider_tx_pool_key() -> Weight {
		Weight::zero()
	}

	fn provider_validate_transaction() -> Weight {
		Weight::zero()
	}
	fn set_chain_config() -> Weight {
		Weight::zero()
	}

	fn force_set_global_issuance_council() -> Weight {
		Weight::zero()
	}

	fn register_council_signer() -> Weight {
		Weight::zero()
	}

	fn pause_gateway() -> Weight {
		Weight::zero()
	}

	fn unpause_gateway() -> Weight {
		Weight::zero()
	}

	fn register_minting_authority() -> Weight {
		Weight::zero()
	}

	fn deactivate_minting_authority() -> Weight {
		Weight::zero()
	}

	fn approve_queue_entries(_approvals: u32) -> Weight {
		Weight::zero()
	}

	fn prove_gateway_activity(_activities: u32) -> Weight {
		Weight::zero()
	}

	fn prove_gateway_activity_storage(_activities: u32) -> Weight {
		Weight::zero()
	}

	fn prove_gateway_purchase(_: u32) -> Weight {
		Weight::zero()
	}
	fn prove_gateway_purchase_storage(_: u32) -> Weight {
		Weight::zero()
	}

	fn schedule_global_issuance_council_rotation() -> Weight {
		Weight::zero()
	}

	fn activate_global_issuance_council_signers() -> Weight {
		Weight::zero()
	}

	fn transfer_out() -> Weight {
		Weight::zero()
	}

	fn collateralize_transfer() -> Weight {
		Weight::zero()
	}

	fn provider_is_crosschain_activated() -> Weight {
		Weight::zero()
	}

	fn provider_account_uniswap_argon_transfers_in_amount() -> Weight {
		Weight::zero()
	}

	fn provider_has_overdue_collect_blocker() -> Weight {
		Weight::zero()
	}
}

impl pallet_account_commitments::Config for Test {
	type OperationalAccounts = ();
	type AccountCommitments = CrosschainTransfer;
	type BurnEventHandler = ();
	type PriceProvider = MockPriceProvider;
	type MaxInvestmentImports = ConstU32<100>;
	type MaxWithdrawalNotices = ConstU32<16>;
	type MaxNoticeFrames = ConstU64<365>;
	type ProgramExitCirculation = ConstU128<1_000_000_000_000_000_000>;
	type Argon = Balances;
	type Argonot = Ownership;
	type RuntimeHoldReason = RuntimeHoldReason;
	type CurrentFrame = CurrentFrameId;
	type AccountSecurity = ();
	type WeightInfo = ();
}

impl pallet_crosschain_transfer::Config for Test {
	type UniswapPurchaseProvider = MockPurchaseProvider;
	type Balance = Balance;
	type EthereumBurnAccount = CrosschainTransferEthereumBurnAccount;
	type NativeCurrency = Balances;
	type OwnershipCurrency = Ownership;
	type RuntimeHoldReason = RuntimeHoldReason;
	type EthereumVerifier = MockEthereumVerifier;
	type GatewayTransferObserver = MockGatewayTransferObserver;
	type OperationalAccountsHook = MockOperationalAccountsHook;
	type VaultProvider = MockVaultProvider;
	type TreasuryPoolProvider = MockTreasuryPoolProvider;
	type PriceProvider = MockPriceProvider;
	type CurrentFrameId = CurrentFrameId;
	type CurrentTick = CurrentTick;
	type TickProvider = MockTickProvider;
	type MaxActivitiesPerGatewayProof = MaxActivitiesPerGatewayProof;
	type GatewayProofExtrinsicOverheadBytes = ConstU32<512>;
	type MaxActivitiesPerReceiptProof = MaxActivitiesPerReceiptProof;
	type MaxReceiptProofsPerExtrinsic = MaxReceiptProofsPerExtrinsic;
	type MaxCouncilMembers = MaxCouncilMembers;
	type MaxQueueApprovalsPerCall = MaxQueueApprovalsPerCall;
	type TransferOutValidityEthereumBlocks = TransferOutValidityEthereumBlocks;
	type MaxVerifiedExecutionBlockAgeTicks = MaxVerifiedExecutionBlockAgeTicks;
	type TransferOutMintingAuthorityTipBasisPoints = TransferOutMintingAuthorityTipBasisPoints;
	type MinTransferCollateralIncrement = MinTransferCollateralIncrement;
	type DefaultMinimumMintingAuthorityMicrogonValue = DefaultMinimumMintingAuthorityMicrogonValue;
	type MaxPendingTransferOutsPerDestinationChain = MaxPendingTransferOutsPerDestinationChain;
	type CouncilRotationFrames = CouncilRotationFrames;
	type WeightInfo = TestWeightInfo;
}

pub fn new_test_ext() -> TestState {
	ExistentialDeposit::set(1);
	OwnershipExistentialDeposit::set(1);
	CurrentFrameId::set(1);
	CurrentTick::set(0);
	CurrentTicker::set(Ticker::new(1_000, 2));
	ArgonPriceInUsd::set(FixedU128::one());
	ArgonotPriceInUsd::set(FixedU128::one());
	EthereumPriceInUsd::set(None);
	EthereumGasPriceInWei::set(None);
	LowestMicrogonsPerArgonot::set(None);
	ProofVerificationAllowed::set(true);
	RejectPurchaseAdmission::set(false);
	RejectTransferIn::set(false);
	ProofVerificationRejectedTransactionIndexes::set(Vec::new());
	LatestExecutionBlockNumber::set(Some(1_000));
	LatestExecutionBlockTimestamp::set(Some(0));
	ArgonFlowUpdates::set(Vec::new());
	ReceivedTransfers::set(Vec::new());
	RequestedTransfers::set(Vec::new());
	FinalizedTransfers::set(Vec::new());
	RefundedTransfers::set(Vec::new());
	MigrationOperatorVaults::set(Vec::new());
	OperatorFinancialWallets::set(BTreeMap::new());
	RegistrationVaultDataByOperator::set(BTreeMap::new());
	ArgonotSecuritizationByOperator::set(BTreeMap::new());
	ActiveBondAmountsByVaultAndAccount::set(BTreeMap::new());
	EncumberedBondMicrogonsByAccount::set(BTreeMap::new());

	new_test_with_genesis::<Test>(|t: &mut Storage| {
		pallet_account_commitments::GenesisConfig::<Test>::default()
			.assimilate_storage(t)
			.unwrap();

		pallet_balances::GenesisConfig::<Test, ArgonToken> {
			balances: vec![(account(1), 1_000_000), (legacy_token_gateway_account(), 200_000_000)],
			dev_accounts: None,
		}
		.assimilate_storage(t)
		.unwrap();

		pallet_balances::GenesisConfig::<Test, OwnershipToken> {
			balances: vec![(legacy_token_gateway_account(), 500_000)],
			dev_accounts: None,
		}
		.assimilate_storage(t)
		.unwrap();
	})
}

pub fn account(byte: u8) -> TestAccountId {
	AccountId32::new([byte; 32])
}

pub fn h160(byte: u8) -> H160 {
	H160::repeat_byte(byte)
}

pub fn legacy_token_gateway_account() -> TestAccountId {
	PalletId(LEGACY_TOKEN_GATEWAY_PALLET_ID).into_account_truncating()
}

pub fn register_vault_operator(
	operator_account: TestAccountId,
	vault_id: VaultId,
	activated_securitization: Balance,
) {
	let operator_account_clone = operator_account.clone();
	let operator_account_for_commitment = operator_account_clone.clone();
	RegistrationVaultDataByOperator::mutate(|entries| {
		entries.insert(
			operator_account,
			RegistrationVaultData {
				vault_id,
				activated_securitization,
				securitization: activated_securitization,
			},
		);
	});
	ActiveBondAmountsByVaultAndAccount::mutate(|entries| {
		entries.insert((vault_id, operator_account_clone), activated_securitization);
	});
	ArgonotSecuritizationByOperator::mutate(|entries| {
		entries.entry(operator_account_for_commitment).or_default();
	});
}

pub fn set_argonot_securitization(
	operator_account: TestAccountId,
	amount: Balance,
) -> DispatchResult {
	let encumbered = ArgonotSecuritizationByOperator::get()
		.get(&operator_account)
		.map(|entry| entry.encumbered_micronots)
		.unwrap_or_default();
	ensure!(amount >= encumbered, TokenError::Frozen);
	ArgonotSecuritizationByOperator::mutate(|entries| {
		let entry = entries.entry(operator_account).or_default();
		entry.held_micronots = amount;
	});
	Ok(())
}

pub fn set_active_vault_bond_amount(
	vault_id: VaultId,
	operator_account: TestAccountId,
	amount: Balance,
) {
	ActiveBondAmountsByVaultAndAccount::mutate(|entries| {
		entries.insert((vault_id, operator_account), amount);
	});
}

pub fn active_bond_microgons(operator_account: &TestAccountId) -> Balance {
	ActiveBondAmountsByVaultAndAccount::get()
		.iter()
		.filter(|((_, entry_account_id), _)| entry_account_id == operator_account)
		.fold(0, |total, (_, amount)| total.saturating_add(*amount))
}

pub fn encumbered_bond_microgons(operator_account: &TestAccountId) -> Balance {
	EncumberedBondMicrogonsByAccount::get()
		.get(operator_account)
		.copied()
		.unwrap_or_default()
}

pub fn held_argonot_micronots(operator_account: &TestAccountId) -> Balance {
	ArgonotSecuritizationByOperator::get()
		.get(operator_account)
		.map(|entry| entry.held_micronots)
		.unwrap_or_default()
}

pub fn encumbered_argonot_micronots(operator_account: &TestAccountId) -> Balance {
	ArgonotSecuritizationByOperator::get()
		.get(operator_account)
		.map(|entry| entry.encumbered_micronots)
		.unwrap_or_default()
}

pub(super) fn chain_config() -> ChainConfig {
	ChainConfig::Evm {
		chain_id: 1,
		gateway: h160(0x21),
		argon_token: h160(0x31),
		argonot_token: h160(0x32),
	}
}

/// Build locator commitments from real event encodings for the external-proof mock.
pub(super) fn storage_proof(
	block_number: u64,
	activity_root_seed: H256,
	logs: Vec<EthereumLog>,
) -> GatewayActivityStorageProof<MaxActivitiesPerGatewayProof> {
	let config = chain_config();
	let mut root = B256::from(activity_root_seed.0);
	let decoded = logs
		.iter()
		.map(|log| CrosschainTransfer::decode_evm_gateway_activity(&config, log).unwrap())
		.collect::<Vec<_>>();
	for activity in &decoded {
		root = append_activity_root(root, B256::from(activity.leaf_hash(&config).0));
	}

	let first = decoded.first().expect("a locator contains activity");
	let last = decoded.last().unwrap();
	let mut value = H256::zero();
	value.0[4..12].copy_from_slice(&last.gateway_activity_nonce().to_be_bytes());
	let (range_slot, root_slot) = CrosschainTransfer::gateway_activity_locator_slots(1);
	let slots = vec![
		EthereumStorageSlotProof {
			slot: range_slot,
			value: CrosschainTransfer::gateway_activity_locator_range_slot_value(
				block_number,
				first.gateway_activity_nonce(),
				last.gateway_activity_nonce(),
			),
			node_indexes: Default::default(),
		},
		EthereumStorageSlotProof {
			slot: root_slot,
			value: H256::from_slice(root.as_slice()),
			node_indexes: Default::default(),
		},
		EthereumStorageSlotProof { slot: H256::zero(), value, node_indexes: Default::default() },
	];
	GatewayActivityStorageProof {
		locator_index: 1,
		activity_root_seed,
		storage_proof: EthereumAccountStorageProof {
			execution_block_proof: EthereumExecutionBlockProof {
				anchor_block_hash: H256::repeat_byte(1),
				target_to_anchor_header_chain: Default::default(),
			},
			account_proof: Default::default(),
			storage_proof: Default::default(),
			slots: slots.try_into().unwrap(),
		},
		activity_logs: logs.try_into().unwrap(),
	}
}

pub(super) fn transfer_to_argon_log(
	recipient: TestAccountId,
	nonce: u64,
	amount: u128,
) -> EthereumLog {
	let circulation =
		Balances::balance(&CrosschainTransfer::burn_account(SourceChain::Ethereum)) - amount;
	let event = TransferToArgonStarted {
		from: AlloyAddress::repeat_byte(0x11),
		token: AlloyAddress::repeat_byte(0x31),
		amount,
		argonAccountId: B256::from(<[u8; 32]>::from(recipient)),
		gatewayState: ContractGatewayActivityState {
			gatewayActivityNonce: nonce,
			argonApprovalsNonce: 0,
			argonCirculation: circulation,
			argonotCirculation: 0,
		},
	};
	EthereumLog {
		address: h160(0x21),
		topics: event
			.encode_topics()
			.into_iter()
			.map(|topic| H256::from_slice(topic.0.as_slice()))
			.collect::<Vec<_>>()
			.try_into()
			.unwrap(),
		data: event.encode_data().try_into().unwrap(),
	}
}
