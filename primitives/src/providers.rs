use alloc::{collections::BTreeMap, vec::Vec};
use polkadot_sdk::*;

use super::{
	bitcoin::{
		BitcoinCosignScriptPubkey, BitcoinHeight, BitcoinLockId, FissionId, LiquidId,
		LiquidRepayPrices, Satoshis, UtxoRef, SATOSHIS_PER_BITCOIN,
	},
	block_seal::{BlockPayout, FrameId, MiningAuthority},
	inherents::BlockSealInherent,
	tick::{Tick, Ticker},
	Balance, BlockSealAuthorityId, ComputeDifficulty, Moment, NotaryId, NotebookHeader,
	NotebookNumber, NotebookSecret, PriceIndex, RValueHighWaterMark, TransferToLocalchainId,
	VaultId, VoteMinimum, VotingSchedule, MICROGONS_PER_ARGON,
};
use codec::{Codec, Decode, DecodeWithMemTracking, Encode, FullCodec, HasCompact, MaxEncodedLen};
use polkadot_sdk::{frame_support::weights::Weight, sp_runtime::Permill};
use scale_info::TypeInfo;
use sp_application_crypto::RuntimeAppPublic;
use sp_arithmetic::{traits::Zero, FixedI128, FixedPointNumber};
use sp_core::{H160, H256, U256};
use sp_runtime::{
	traits::{AtLeast32BitUnsigned, Block as BlockT, CheckedDiv, Get, NumberFor, OpaqueKeys},
	transaction_validity::TransactionValidityError,
	DispatchError, DispatchResult, FixedU128, Saturating,
};

use super::{
	ethereum::{
		EthereumAccountStorageProof, EthereumAccountStorageWitnessRef, EthereumBlockNumber,
		EthereumExecutionBlockProof, EthereumProofBlock, EthereumReceiptLogProofBatch,
		EthereumVerifyError, StabilizerPoolPriceSource, UniswapPurchase,
	},
	gateway::{GatewayState, SourceChain},
	vault::{BitcoinSecuritizationBasis, CosignerGuarantee},
};

pub trait NotebookProviderWeightInfo {
	fn notebooks_in_block() -> Weight;
	fn vote_eligible_notebook_count(n: u32) -> Weight;
	fn eligible_notebooks_for_vote(n: u32) -> Weight;
	fn get_eligible_tick_votes_root() -> Weight;
	fn is_notary_locked_at_tick() -> Weight;
}

impl NotebookProviderWeightInfo for () {
	fn notebooks_in_block() -> Weight {
		Weight::zero()
	}

	fn vote_eligible_notebook_count(_n: u32) -> Weight {
		Weight::zero()
	}

	fn eligible_notebooks_for_vote(_n: u32) -> Weight {
		Weight::zero()
	}

	fn get_eligible_tick_votes_root() -> Weight {
		Weight::zero()
	}

	fn is_notary_locked_at_tick() -> Weight {
		Weight::zero()
	}
}

pub trait ChainTransferLookupWeightInfo {
	fn is_valid_transfer_to_localchain() -> Weight;
}

impl ChainTransferLookupWeightInfo for () {
	fn is_valid_transfer_to_localchain() -> Weight {
		Weight::zero()
	}
}

pub trait MiningSlotProviderWeightInfo {
	fn has_active_rewards_account_seat() -> Weight;
}

impl MiningSlotProviderWeightInfo for () {
	fn has_active_rewards_account_seat() -> Weight {
		Weight::zero()
	}
}

pub trait OperationalAccountProviderWeightInfo {
	fn operational_account() -> Weight {
		Weight::zero()
	}
	fn upstream_vault() -> Weight {
		Weight::zero()
	}
	fn is_eligible() -> Weight;
}

impl OperationalAccountProviderWeightInfo for () {
	fn is_eligible() -> Weight {
		Weight::zero()
	}
}

pub trait TreasuryPoolProviderWeightInfo {
	fn vault_securitization_changed() -> Weight {
		Weight::zero()
	}
	fn has_vault_bond_participation() -> Weight;
	fn active_vault_bond_amount() -> Weight;
	fn active_account_vault_bond_amount() -> Weight;
	fn encumber_bond_microgons() -> Weight;
	fn release_encumbered_bond_microgons() -> Weight;
	fn burn_encumbered_bond_microgons() -> Weight;
}

impl TreasuryPoolProviderWeightInfo for () {
	fn has_vault_bond_participation() -> Weight {
		Weight::zero()
	}

	fn active_vault_bond_amount() -> Weight {
		Weight::zero()
	}

	fn active_account_vault_bond_amount() -> Weight {
		Weight::zero()
	}

	fn encumber_bond_microgons() -> Weight {
		Weight::zero()
	}

	fn release_encumbered_bond_microgons() -> Weight {
		Weight::zero()
	}

	fn burn_encumbered_bond_microgons() -> Weight {
		Weight::zero()
	}
}

pub trait TickProviderWeightInfo {
	fn previous_tick() -> Weight;
	fn current_tick() -> Weight;
	fn elapsed_ticks() -> Weight;
	fn ticker() -> Weight;
	fn blocks_at_tick() -> Weight;
}

impl TickProviderWeightInfo for () {
	fn previous_tick() -> Weight {
		Weight::zero()
	}

	fn current_tick() -> Weight {
		Weight::zero()
	}

	fn elapsed_ticks() -> Weight {
		Weight::zero()
	}

	fn ticker() -> Weight {
		Weight::zero()
	}

	fn blocks_at_tick() -> Weight {
		Weight::zero()
	}
}

pub trait OperationalRewardsProviderWeightInfo {
	fn pending_rewards() -> Weight;
	fn mark_reward_paid() -> Weight;
}

impl OperationalRewardsProviderWeightInfo for () {
	fn pending_rewards() -> Weight {
		Weight::zero()
	}

	fn mark_reward_paid() -> Weight {
		Weight::zero()
	}
}

pub trait BitcoinUtxoTrackerWeightInfo {
	fn get_block_height_change() -> Weight;
	fn get_confirmed_height() -> Weight;
	fn watch_for_utxo() -> Weight;
	fn unwatch_utxo() -> Weight;
	fn unwatch() -> Weight;
}

impl BitcoinUtxoTrackerWeightInfo for () {
	fn get_block_height_change() -> Weight {
		Weight::zero()
	}
	fn get_confirmed_height() -> Weight {
		Weight::zero()
	}
	fn watch_for_utxo() -> Weight {
		Weight::zero()
	}

	fn unwatch_utxo() -> Weight {
		Weight::zero()
	}

	fn unwatch() -> Weight {
		Weight::zero()
	}
}

pub trait BitcoinUtxoEventsWeightInfo {
	fn utxo_detected() -> Weight;
	fn spent() -> Weight;
}

impl BitcoinUtxoEventsWeightInfo for () {
	fn utxo_detected() -> Weight {
		Weight::zero()
	}

	fn spent() -> Weight {
		Weight::zero()
	}
}

pub trait BitcoinFissionMintingWeightInfo {
	fn request_mint() -> Weight;
	fn record_mint_repayment() -> Weight;
}

impl BitcoinFissionMintingWeightInfo for () {
	fn request_mint() -> Weight {
		Weight::zero()
	}

	fn record_mint_repayment() -> Weight {
		Weight::zero()
	}
}

pub trait CrosschainGatewayProviderWeightInfo {
	fn last_state_by_chain() -> Weight;
}

impl CrosschainGatewayProviderWeightInfo for () {
	fn last_state_by_chain() -> Weight {
		Weight::zero()
	}
}

/// The gateway owns proof progress; consumers choose how much source history they retain.
pub trait CrosschainGatewayProvider<Balance> {
	type Weights: CrosschainGatewayProviderWeightInfo;

	fn last_state_by_chain(source_chain: SourceChain) -> Option<GatewayState<Balance>>;
}

impl<Balance> CrosschainGatewayProvider<Balance> for () {
	type Weights = ();

	fn last_state_by_chain(_source_chain: SourceChain) -> Option<GatewayState<Balance>> {
		None
	}
}

pub trait UniswapTransferProviderWeightInfo {
	fn is_crosschain_activated() -> Weight;

	fn account_uniswap_argon_transfers_in_amount() -> Weight;
}

impl UniswapTransferProviderWeightInfo for () {
	fn is_crosschain_activated() -> Weight {
		Weight::zero()
	}

	fn account_uniswap_argon_transfers_in_amount() -> Weight {
		Weight::zero()
	}
}

pub trait UniswapTransferProvider<AccountId> {
	type Weights: UniswapTransferProviderWeightInfo;
	type Balance: Copy + Default + Saturating;

	fn is_crosschain_activated() -> bool;

	fn account_uniswap_argon_transfers_in_amount(account_id: &AccountId) -> Self::Balance;
}

impl<AccountId> UniswapTransferProvider<AccountId> for () {
	type Weights = ();
	type Balance = u128;

	fn is_crosschain_activated() -> bool {
		false
	}

	fn account_uniswap_argon_transfers_in_amount(_account_id: &AccountId) -> Self::Balance {
		0
	}
}

pub trait LiquidRepaymentProviderWeightInfo {
	fn has_pending_repayment() -> Weight;
	fn oldest_pending_purchase_tick() -> Weight;
}

impl LiquidRepaymentProviderWeightInfo for () {
	fn oldest_pending_purchase_tick() -> Weight {
		Weight::zero()
	}
	fn has_pending_repayment() -> Weight {
		Weight::zero()
	}
}

/// Purchase commitments remain pending until their held principal settles successfully.
pub trait LiquidRepaymentProvider<AccountId> {
	type Weights: LiquidRepaymentProviderWeightInfo;

	/// Whether this owner's Liquid has any unsettled repayment purchases.
	fn has_pending_repayment(account: &AccountId, liquid_id: LiquidId) -> bool;

	/// Earliest purchase tick whose recovery window still needs shared price history.
	fn oldest_pending_purchase_tick() -> Option<Tick> {
		None
	}
}

impl<AccountId> LiquidRepaymentProvider<AccountId> for () {
	type Weights = ();

	fn has_pending_repayment(_account: &AccountId, _liquid_id: LiquidId) -> bool {
		false
	}
}

pub trait BitcoinFissionsProviderWeightInfo {
	fn has_repayment_window() -> Weight;
	fn next_r_value_high_water() -> Weight;
	fn repay_liquid(_burn_callback_weight: Weight) -> Weight;
	fn get_account_fission_liquidity() -> Weight;
	fn get_lock_fission_guarantees() -> Weight;
	fn close_for_lock() -> Weight;
}

impl BitcoinFissionsProviderWeightInfo for () {
	fn has_repayment_window() -> Weight {
		Weight::zero()
	}
	fn next_r_value_high_water() -> Weight {
		Weight::zero()
	}
	fn repay_liquid(_burn_callback_weight: Weight) -> Weight {
		Weight::zero()
	}
	fn get_account_fission_liquidity() -> Weight {
		Weight::zero()
	}

	fn get_lock_fission_guarantees() -> Weight {
		Weight::zero()
	}

	fn close_for_lock() -> Weight {
		Weight::zero()
	}
}

pub trait BitcoinFissionsProvider<AccountId, Balance> {
	/// Upper bound on active Fissions for one Bitcoin Lock, used to price worst-case work.
	/// A provider that returns Fission guarantees must supply its configured bound.
	fn max_fissions_per_lock() -> u32 {
		0
	}

	/// Checks that the Liquid has active Fissions, its creation and latest ratchet precede the
	/// purchase by more than one tick, and all source Locks outlive the hold and release notice.
	/// Creation timing is unavailable for Liquids migrated before this tracking was introduced.
	fn is_liquid_repayment_valid(
		_account: &AccountId,
		_liquid_id: LiquidId,
		_purchase_tick: Tick,
		_hold_frames: FrameId,
	) -> bool {
		false
	}

	/// First retained frame at or after `from_frame`, without loading the complete history.
	fn next_r_value_high_water(_from_frame: FrameId) -> Option<(FrameId, RValueHighWaterMark)> {
		None
	}

	/// Select Bitcoin against the captured purchase commitment, then return the recovery-adjusted
	/// microgons burned for that same Bitcoin. Purchase-time prices are required.
	/// The caller owns the storage transaction and supplies funding through `burn_callback`.
	/// Invoke `burn_callback` once for the aggregate amount. A Liquid with no remaining Fissions
	/// returns zero. Propagate failures to that boundary so all repayment and funding effects roll
	/// back together.
	fn repay_liquid<BurnCallback: FnMut(Balance) -> DispatchResult>(
		_account: &AccountId,
		_liquid_id: LiquidId,
		_budget: Balance,
		_prices: LiquidRepayPrices,
		_burn_callback: BurnCallback,
	) -> Result<Balance, DispatchError> {
		Err(DispatchError::Other("Liquid repayment unavailable"))
	}
	type Weights: BitcoinFissionsProviderWeightInfo;

	fn get_account_fission_liquidity(_account_id: &AccountId) -> Balance;

	/// Return each active Fission's redemption basis and owned cosigner guarantee.
	fn get_lock_fission_guarantees(
		_account_id: &AccountId,
		_lock_id: BitcoinLockId,
	) -> Vec<(BitcoinSecuritizationBasis<Balance>, CosignerGuarantee<Balance>)>
	where
		Balance: Codec + MaxEncodedLen,
	{
		Vec::new()
	}

	/// Close every active Fission sourced from a terminal Lock and record only the
	/// Argons actually burned by the vault as mint repayment.
	fn close_for_lock(
		_account_id: &AccountId,
		_lock_id: BitcoinLockId,
		_burned_argons: Balance,
	) -> DispatchResult {
		Ok(())
	}
}

impl<AccountId, Balance: Default> BitcoinFissionsProvider<AccountId, Balance> for () {
	type Weights = ();

	fn get_account_fission_liquidity(_account_id: &AccountId) -> Balance {
		Balance::default()
	}
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BitcoinFissionLockError {
	/// The requested source Lock does not exist.
	LockNotFound,
	/// The Fission owner does not own the source Lock.
	NoPermissions,
	/// The source Lock has no confirmed funding satoshis.
	LockNotFunded,
	/// The source Lock is already in the release process.
	LockReleasePending,
	/// The source Lock does not have enough unallocated funded satoshis.
	InsufficientFundedSatoshis,
	/// The source Lock's securitization does not cover the requested allocation and liability.
	InsufficientSecuritization,
	/// The requested target-normalized BTC value is not present in recent price history.
	IneligibleMicrogonsAtTargetPerBtc,
	/// The requested price-history entry predates the Fission's last ratchet.
	MicrogonsAtTargetPerBtcTickOlderThanCurrent,
	/// The Lock has fewer active Fission satoshis than the position being settled.
	InsufficientFissionedSatoshis,
	/// No current Bitcoin price is available to calculate the redemption amount.
	NoBitcoinPricesAvailable,
	/// The Lock allocation or resulting liability overflowed.
	Overflow,
	/// The owner could not pay for a required guarantee upgrade.
	InsufficientFunds,
	/// The Vault could not resecuritize the assigned guarantee.
	ResecuritizationFailed,
	/// The fee coupon is invalid, expired, or already consumed.
	InvalidFeeCoupon,
}

pub trait BitcoinFissionLockProviderWeightInfo {
	fn has_repayment_window() -> Weight;
	fn get_lock_expiration() -> Weight;
	fn calculate_redemption_amount() -> Weight;
	fn fission_satoshis() -> Weight;
	fn update_fission_guarantee() -> Weight;
	fn calculate_liquidity_promised() -> Weight;
	fn fuse_satoshis() -> Weight;
}

impl BitcoinFissionLockProviderWeightInfo for () {
	fn has_repayment_window() -> Weight {
		Weight::zero()
	}
	fn calculate_redemption_amount() -> Weight {
		Weight::zero()
	}
	fn get_lock_expiration() -> Weight {
		Weight::zero()
	}
	fn fission_satoshis() -> Weight {
		Weight::zero()
	}

	fn update_fission_guarantee() -> Weight {
		Weight::zero()
	}

	fn calculate_liquidity_promised() -> Weight {
		Weight::zero()
	}

	fn fuse_satoshis() -> Weight {
		Weight::zero()
	}
}

/// Lock-side validation and accounting required when funded satoshis are fissioned or fused.
pub trait BitcoinFissionLockProvider<AccountId, Balance: Codec + MaxEncodedLen> {
	type Weights: BitcoinFissionLockProviderWeightInfo;
	type FeeCoupon;

	/// Allocate Bitcoin from a Lock, transferring available coverage and purchasing any shortfall.
	/// Return the Fission liability, price-history tick, and its cosigner guarantee.
	fn fission_satoshis(
		account_id: &AccountId,
		lock_id: BitcoinLockId,
		satoshis: Satoshis,
		microgons_at_target_per_btc: Balance,
		fee_coupon: Option<Self::FeeCoupon>,
	) -> Result<(Balance, Tick, CosignerGuarantee<Balance>), BitcoinFissionLockError>;

	/// Validate the proposed Fission basis and purchase a replacement guarantee when needed.
	fn update_fission_guarantee(
		account_id: &AccountId,
		lock_id: BitcoinLockId,
		satoshis: Satoshis,
		guarantee: &mut CosignerGuarantee<Balance>,
		microgons_at_target_per_btc: Balance,
		minimum_last_ratchet_price_tick: Tick,
		fee_coupon: Option<Self::FeeCoupon>,
	) -> Result<Tick, BitcoinFissionLockError>;

	/// Calculate the formula-derived liability for satoshis at a target-normalized BTC value.
	fn calculate_liquidity_promised(
		satoshis: Satoshis,
		microgons_at_target_per_btc: Balance,
	) -> Result<Balance, BitcoinFissionLockError>;

	/// Whether the Lock outlives the purchase hold plus its required release-notice window.
	/// Use current confirmed Bitcoin height; an unknown/missing Lock or tip is ineligible.
	fn can_repay_before_expiry(_lock_id: BitcoinLockId, _hold_frames: FrameId) -> bool {
		false
	}

	/// Vault claim height determining repayment priority for an existing Lock.
	fn get_lock_expiration(
		_lock_id: BitcoinLockId,
	) -> Result<BitcoinHeight, BitcoinFissionLockError> {
		Err(BitcoinFissionLockError::LockNotFound)
	}

	/// Current redemption quote for the requested Bitcoin allocation and its original price cap.
	fn calculate_redemption_amount(
		_satoshis: Satoshis,
		_microgons_at_target_per_btc: Balance,
	) -> Result<Balance, BitcoinFissionLockError> {
		Err(BitcoinFissionLockError::NoBitcoinPricesAvailable)
	}

	/// Return a Fission's Bitcoin and guarantee to its Lock. The caller owns pricing and burn.
	fn fuse_satoshis(
		account_id: &AccountId,
		lock_id: BitcoinLockId,
		satoshis: Satoshis,
		guarantee: CosignerGuarantee<Balance>,
	) -> Result<(), BitcoinFissionLockError>;
}

impl<AccountId, Balance: Codec + MaxEncodedLen> BitcoinFissionLockProvider<AccountId, Balance>
	for ()
{
	type Weights = ();
	type FeeCoupon = ();

	fn fission_satoshis(
		_account_id: &AccountId,
		_lock_id: BitcoinLockId,
		_satoshis: Satoshis,
		_microgons_at_target_per_btc: Balance,
		_fee_coupon: Option<Self::FeeCoupon>,
	) -> Result<(Balance, Tick, CosignerGuarantee<Balance>), BitcoinFissionLockError> {
		Err(BitcoinFissionLockError::LockNotFound)
	}

	fn update_fission_guarantee(
		_account_id: &AccountId,
		_lock_id: BitcoinLockId,
		_satoshis: Satoshis,
		_guarantee: &mut CosignerGuarantee<Balance>,
		_microgons_at_target_per_btc: Balance,
		_minimum_last_ratchet_price_tick: Tick,
		_fee_coupon: Option<Self::FeeCoupon>,
	) -> Result<Tick, BitcoinFissionLockError> {
		Err(BitcoinFissionLockError::LockNotFound)
	}

	fn calculate_liquidity_promised(
		_satoshis: Satoshis,
		_microgons_at_target_per_btc: Balance,
	) -> Result<Balance, BitcoinFissionLockError> {
		Err(BitcoinFissionLockError::LockNotFound)
	}

	fn fuse_satoshis(
		_account_id: &AccountId,
		_lock_id: BitcoinLockId,
		_satoshis: Satoshis,
		_guarantee: CosignerGuarantee<Balance>,
	) -> Result<(), BitcoinFissionLockError> {
		Err(BitcoinFissionLockError::LockNotFound)
	}
}

/// Mint requests and repayment accounting produced by owner-scoped Fissions.
pub trait BitcoinFissionMinting<AccountId: Codec, Balance: Codec + Copy> {
	type Weights: BitcoinFissionMintingWeightInfo;

	/// Queue a Fission's mint entitlement without minting it immediately.
	fn request_mint(
		account_id: &AccountId,
		fission_id: FissionId,
		lock_id: BitcoinLockId,
		amount: Balance,
	) -> DispatchResult;

	/// Reduce the global Bitcoin-minted total after Argons are burned to settle Fission liability.
	fn record_mint_repayment(amount: Balance);
}

#[impl_trait_for_tuples::impl_for_tuples(1, 5)]
impl BitcoinFissionMintingWeightInfo for Tuple {
	fn request_mint() -> Weight {
		let mut weight = Weight::zero();
		for_tuples!( #( weight = weight.saturating_add(Tuple::request_mint()); )* );
		weight
	}

	fn record_mint_repayment() -> Weight {
		let mut weight = Weight::zero();
		for_tuples!( #( weight = weight.saturating_add(Tuple::record_mint_repayment()); )* );
		weight
	}
}

#[impl_trait_for_tuples::impl_for_tuples(1, 5)]
#[tuple_types_custom_trait_bound(BitcoinFissionMinting<AccountId, Balance>)]
impl<AccountId: Codec, Balance: Codec + Copy> BitcoinFissionMinting<AccountId, Balance> for Tuple {
	for_tuples!( type Weights = ( #( Tuple::Weights ),* ); );

	fn request_mint(
		account_id: &AccountId,
		fission_id: FissionId,
		lock_id: BitcoinLockId,
		amount: Balance,
	) -> DispatchResult {
		for_tuples!( #( Tuple::request_mint(account_id, fission_id, lock_id, amount)?; )* );
		Ok(())
	}

	fn record_mint_repayment(amount: Balance) {
		for_tuples!( #( Tuple::record_mint_repayment(amount); )* );
	}
}

pub trait EthereumVerifyProviderWeightInfo {
	fn verify_receipt_logs(proof_blocks: u32, extra_activities: u32) -> Weight;
	fn verify_account_storage_proof(storage_slots: u32, headers: u32) -> Weight;
	fn latest_execution_block_number() -> Weight;
	fn latest_execution_block_timestamp() -> Weight;
}

impl EthereumVerifyProviderWeightInfo for () {
	fn verify_receipt_logs(_proof_blocks: u32, _extra_activities: u32) -> Weight {
		Weight::zero()
	}

	fn verify_account_storage_proof(_storage_slots: u32, _headers: u32) -> Weight {
		Weight::zero()
	}

	fn latest_execution_block_number() -> Weight {
		Weight::zero()
	}

	fn latest_execution_block_timestamp() -> Weight {
		Weight::zero()
	}
}

pub trait EthereumVerifyProvider {
	type Weights: EthereumVerifyProviderWeightInfo;

	fn verify_receipt_logs<MaxProofBlocks, MaxReceiptLogs>(
		proof_batch: &EthereumReceiptLogProofBatch<MaxProofBlocks, MaxReceiptLogs>,
	) -> Result<(), EthereumVerifyError>
	where
		MaxProofBlocks: Get<u32>,
		MaxReceiptLogs: Get<u32>;

	/// Authenticate the storage witness and return the execution block it proves.
	fn verify_account_storage_proof<MaxStorageSlots>(
		account_address: H160,
		proof: &EthereumAccountStorageProof<MaxStorageSlots>,
	) -> Result<EthereumProofBlock, EthereumVerifyError>
	where
		MaxStorageSlots: Get<u32>,
	{
		Self::verify_storage_at_block(
			&proof.execution_block_proof,
			[(account_address, proof.into())],
		)
	}

	/// Authenticate the execution header once and check every account against its state root.
	fn verify_storage_at_block<'a>(
		block: &EthereumExecutionBlockProof,
		accounts: impl IntoIterator<Item = (H160, EthereumAccountStorageWitnessRef<'a>)>,
	) -> Result<EthereumProofBlock, EthereumVerifyError>;

	fn latest_execution_block_number() -> Option<EthereumBlockNumber>;
	fn latest_execution_block_timestamp() -> Option<Moment>;
}

impl EthereumVerifyProvider for () {
	type Weights = ();

	fn verify_receipt_logs<MaxProofBlocks, MaxReceiptLogs>(
		_proof_batch: &EthereumReceiptLogProofBatch<MaxProofBlocks, MaxReceiptLogs>,
	) -> Result<(), EthereumVerifyError>
	where
		MaxProofBlocks: Get<u32>,
		MaxReceiptLogs: Get<u32>,
	{
		Err(EthereumVerifyError::VerifierUnavailable)
	}

	fn verify_storage_at_block<'a>(
		_block: &EthereumExecutionBlockProof,
		_accounts: impl IntoIterator<Item = (H160, EthereumAccountStorageWitnessRef<'a>)>,
	) -> Result<EthereumProofBlock, EthereumVerifyError> {
		Err(EthereumVerifyError::VerifierUnavailable)
	}

	fn latest_execution_block_number() -> Option<EthereumBlockNumber> {
		None
	}

	fn latest_execution_block_timestamp() -> Option<Moment> {
		None
	}
}

pub trait CurrentTransactionFeeProviderWeightInfo {
	fn current_transaction_fee() -> Weight;
}

impl CurrentTransactionFeeProviderWeightInfo for () {
	fn current_transaction_fee() -> Weight {
		Weight::zero()
	}
}

pub trait CurrentTransactionFeeProvider<Balance> {
	type Weights: CurrentTransactionFeeProviderWeightInfo;

	fn reimbursable_fee() -> Option<Balance>;
}

impl<Balance> CurrentTransactionFeeProvider<Balance> for () {
	type Weights = ();

	fn reimbursable_fee() -> Option<Balance> {
		None
	}
}

pub trait MiningSlotProvider<AccountId> {
	type Weights: MiningSlotProviderWeightInfo;

	fn has_active_rewards_account_seat(account_id: &AccountId) -> bool;
}

pub trait OperationalAccountProvider<AccountId> {
	/// Registered operational owner of a primary or linked account.
	fn operational_account(_account: &AccountId) -> Option<AccountId> {
		None
	}
	fn upstream_vault(_account: &AccountId) -> Option<(AccountId, VaultId)> {
		None
	}
	type Weights: OperationalAccountProviderWeightInfo;

	fn is_eligible(account_id: &AccountId) -> bool;
}

impl<AccountId> OperationalAccountProvider<AccountId> for () {
	type Weights = ();

	fn is_eligible(_account_id: &AccountId) -> bool {
		true
	}
}

pub trait TreasuryPoolProvider<AccountId> {
	/// Maximum concrete bond lots backing one operator across its authorities.
	type MaxBondCollateralLots: Get<u32>;
	type Weights: TreasuryPoolProviderWeightInfo;
	type Balance;

	/// Refresh flexible-bond displacement after a vault's open securitization changes.
	fn vault_securitization_changed(
		vault_id: VaultId,
		securitization: Self::Balance,
	) -> DispatchResult;

	/// Whether the account currently has any active vault bond participation in the given vault.
	fn has_vault_bond_participation(vault_id: VaultId, account_id: &AccountId) -> bool;
	/// The account's active non-releasing vault bond amount in the given vault.
	fn active_vault_bond_amount(vault_id: VaultId, account_id: &AccountId) -> Self::Balance;
	/// The account's active non-releasing vault bond amount across all vaults.
	fn active_account_vault_bond_amount(account_id: &AccountId) -> Self::Balance;
	/// Reserve existing held backing immediately, before it can authorize gateway issuance.
	/// Optional lot IDs choose the backing; otherwise Treasury selects it automatically.
	fn encumber_bond_microgons(
		account_id: &AccountId,
		microgon_amount: Self::Balance,
		bond_lot_ids: Option<&[crate::treasury::BondLotId]>,
	) -> DispatchResult;
	/// Queue an encumbrance release. Success accepts the request; funds stay encumbered until
	/// Treasury processes it under its block settlement limit.
	fn release_encumbered_bond_microgons(
		account_id: &AccountId,
		microgon_amount: Self::Balance,
	) -> DispatchResult;
	/// Queue a burn against reserved backing. Currency, lots and positions change atomically
	/// when Treasury processes the request; pending bonds retain their existing payout terms.
	fn burn_encumbered_bond_microgons(
		account_id: &AccountId,
		microgon_amount: Self::Balance,
	) -> DispatchResult;
}

impl<AccountId> TreasuryPoolProvider<AccountId> for () {
	type MaxBondCollateralLots = polkadot_sdk::frame_support::traits::ConstU32<10>;
	type Weights = ();
	type Balance = u128;

	fn vault_securitization_changed(
		_vault_id: VaultId,
		_securitization: Self::Balance,
	) -> DispatchResult {
		Ok(())
	}

	fn has_vault_bond_participation(_vault_id: VaultId, _account_id: &AccountId) -> bool {
		false
	}

	fn active_vault_bond_amount(_vault_id: VaultId, _account_id: &AccountId) -> Self::Balance {
		0
	}

	fn active_account_vault_bond_amount(_account_id: &AccountId) -> Self::Balance {
		0
	}

	fn encumber_bond_microgons(
		_account_id: &AccountId,
		_microgon_amount: Self::Balance,
		_bond_lot_ids: Option<&[crate::treasury::BondLotId]>,
	) -> DispatchResult {
		Ok(())
	}

	fn release_encumbered_bond_microgons(
		_account_id: &AccountId,
		_microgon_amount: Self::Balance,
	) -> DispatchResult {
		Ok(())
	}

	fn burn_encumbered_bond_microgons(
		_account_id: &AccountId,
		_microgon_amount: Self::Balance,
	) -> DispatchResult {
		Ok(())
	}
}

pub trait CollectBlockerProviderWeightInfo {
	fn has_overdue_collect_blocker() -> Weight;
}

impl CollectBlockerProviderWeightInfo for () {
	fn has_overdue_collect_blocker() -> Weight {
		Weight::zero()
	}
}

pub trait CollectBlockerProvider<AccountId> {
	type Weights: CollectBlockerProviderWeightInfo;

	fn has_overdue_collect_blocker(account_id: &AccountId) -> bool;
}

impl<AccountId> CollectBlockerProvider<AccountId> for () {
	type Weights = ();

	fn has_overdue_collect_blocker(_account_id: &AccountId) -> bool {
		false
	}
}

pub trait BlockSealSpecProviderWeightInfo {
	fn grandparent_vote_minimum() -> Weight;
	fn compute_difficulty() -> Weight;
	fn compute_key_block_hash() -> Weight;
}

impl BlockSealSpecProviderWeightInfo for () {
	fn grandparent_vote_minimum() -> Weight {
		Weight::zero()
	}

	fn compute_difficulty() -> Weight {
		Weight::zero()
	}

	fn compute_key_block_hash() -> Weight {
		Weight::zero()
	}
}

pub trait BlockSealerProviderWeightInfo {
	fn get_sealer_info() -> Weight;
	fn is_block_vote_seal() -> Weight;
}

impl BlockSealerProviderWeightInfo for () {
	fn get_sealer_info() -> Weight {
		Weight::zero()
	}

	fn is_block_vote_seal() -> Weight {
		Weight::zero()
	}
}

pub trait NotebookProvider {
	type Weights: NotebookProviderWeightInfo;

	/// Returns a block voting root only if submitted in time for previous block
	fn get_eligible_tick_votes_root(
		notary_id: NotaryId,
		tick: Tick,
	) -> Option<(H256, NotebookNumber)>;

	fn notebooks_in_block() -> Vec<(NotaryId, NotebookNumber, Tick)>;

	/// Returns notebooks that are eligible for vote processing under a schedule.
	fn eligible_notebooks_for_vote(
		voting_schedule: &VotingSchedule,
	) -> Vec<(NotaryId, NotebookNumber, Option<NotebookSecret>)>;

	/// Returns the notebook count eligible for voting for the current schedule.
	fn vote_eligible_notebook_count(voting_schedule: &VotingSchedule) -> u32;

	fn is_notary_locked_at_tick(notary_id: NotaryId, tick: Tick) -> bool;
}

fn btc_price_in_microgons<
	Balance: Codec + Copy + AtLeast32BitUnsigned + Into<u128> + From<u128> + HasCompact + MaxEncodedLen,
>(
	satoshis: Satoshis,
	btc_usd_price: FixedU128,
	argon_usd_price: FixedU128,
) -> Option<Balance> {
	let satoshis = FixedU128::saturating_from_integer(satoshis);
	let satoshis_per_bitcoin = FixedU128::saturating_from_integer(SATOSHIS_PER_BITCOIN);
	let microgons_per_argon = FixedU128::saturating_from_integer(MICROGONS_PER_ARGON);

	let satoshi_cents =
		satoshis.saturating_mul(btc_usd_price).checked_div(&satoshis_per_bitcoin)?;

	let microgons = satoshi_cents
		.saturating_mul(microgons_per_argon)
		.checked_div(&argon_usd_price)?;

	Some(microgons.saturating_mul_int(Balance::one()))
}

/// Supplies the currently approved stabilizer pool and the revision an oracle must report.
pub trait StabilizerPoolPriceSourceProvider {
	type Weights: StabilizerPoolPriceSourceProviderWeightInfo;

	fn price_source() -> Option<StabilizerPoolPriceSource>;
}

pub trait StabilizerPoolPriceSourceProviderWeightInfo {
	fn price_source() -> Weight;
}

impl StabilizerPoolPriceSourceProviderWeightInfo for () {
	fn price_source() -> Weight {
		Weight::zero()
	}
}

/// Accepted oracle observations. Consumers own their retention and valuation policy.
pub trait PriceIndexUpdated {
	/// The pool source is present only when the oracle supplied the current approved revision.
	fn on_price_index(index: &PriceIndex, pool_source: Option<StabilizerPoolPriceSource>);
	fn on_price_index_weight() -> Weight;
}

#[impl_trait_for_tuples::impl_for_tuples(0, 3)]
impl PriceIndexUpdated for Tuple {
	fn on_price_index(index: &PriceIndex, pool_source: Option<StabilizerPoolPriceSource>) {
		for_tuples!( #( Tuple::on_price_index(index, pool_source); )* );
	}

	#[allow(clippy::let_and_return)]
	fn on_price_index_weight() -> Weight {
		let mut weight = Weight::zero();
		for_tuples!( #( weight = weight.saturating_add(Tuple::on_price_index_weight()); )* );
		weight
	}
}

/// Records authenticated purchases after gateway delivery. The caller rolls back admission on
/// error while preserving delivery; the funds stay spendable without rewards or a repayment hold.
pub trait UniswapPurchaseProvider<AccountId> {
	type Weights: UniswapPurchaseProviderWeightInfo;
	fn record_transferred_purchase(
		account: &AccountId,
		purchase: &UniswapPurchase,
	) -> DispatchResult;
}

impl<AccountId> UniswapPurchaseProvider<AccountId> for () {
	type Weights = ();
	fn record_transferred_purchase(_: &AccountId, _: &UniswapPurchase) -> DispatchResult {
		Ok(())
	}
}

pub trait UniswapPurchaseProviderWeightInfo {
	fn record_transferred_purchase() -> Weight;
}

impl UniswapPurchaseProviderWeightInfo for () {
	fn record_transferred_purchase() -> Weight {
		Weight::zero()
	}
}

pub trait PriceProviderWeightInfo {
	/// Current ARGON CPI lookup, including quote freshness checks.
	fn get_argon_cpi() -> Weight;
	/// Current BTC, target ARGON and redemption R-value lookups used by a redemption quote.
	fn get_redemption_prices() -> Weight;
	fn get_average_cpi_for_ticks() -> Weight;
	fn get_lowest_microgons_per_argonot() -> Weight;
	/// Includes a repeated lookup of the same history entry during a frame transition.
	fn get_average_microgons_per_argonot() -> Weight;
	fn get_ethereum_prices() -> Weight;
	fn get_liquidity_change_needed() -> Weight;
}

impl PriceProviderWeightInfo for () {
	fn get_argon_cpi() -> Weight {
		Weight::zero()
	}
	fn get_redemption_prices() -> Weight {
		Weight::zero()
	}

	fn get_average_cpi_for_ticks() -> Weight {
		Weight::zero()
	}
	fn get_lowest_microgons_per_argonot() -> Weight {
		Weight::zero()
	}

	fn get_average_microgons_per_argonot() -> Weight {
		Weight::zero()
	}

	fn get_ethereum_prices() -> Weight {
		Weight::zero()
	}

	fn get_liquidity_change_needed() -> Weight {
		Weight::zero()
	}
}

pub trait PriceProvider<
	Balance: Codec + Copy + AtLeast32BitUnsigned + Into<u128> + From<u128> + HasCompact + MaxEncodedLen,
>
{
	type Weights: PriceProviderWeightInfo;

	/// Price of the given satoshis in argon microgons at current market
	fn get_btc_price_in_market_microgons(satoshis: Satoshis) -> Option<Balance> {
		btc_price_in_microgons(
			satoshis,
			Self::get_latest_btc_price_in_usd()?,
			Self::get_latest_argon_price_in_usd()?,
		)
	}

	fn get_btc_price_in_target_microgons(satoshis: Satoshis) -> Option<Balance> {
		btc_price_in_microgons(
			satoshis,
			Self::get_latest_btc_price_in_usd()?,
			Self::get_target_argon_price_in_usd()?,
		)
	}

	/// Prices of a single bitcoin in USD
	fn get_latest_btc_price_in_usd() -> Option<FixedU128>;

	/// Prices of a single argon in USD
	fn get_latest_argon_price_in_usd() -> Option<FixedU128>;

	/// Price of a single Argonot in USD.
	fn get_argonot_price_in_usd() -> Option<FixedU128>;

	/// Average Ether/USD and wei-per-gas prices across the requested trailing frame horizon.
	fn get_average_ethereum_prices(_frames: FrameId) -> Option<(FixedU128, u128)> {
		None
	}

	/// Average target-microgon value of one Ether and wei-per-gas price across the requested
	/// trailing frame horizon.
	fn get_average_ethereum_prices_in_microgons(frames: FrameId) -> Option<(Balance, u128)> {
		let (ethereum_usd_price, wei_per_gas) = Self::get_average_ethereum_prices(frames)?;
		let argon_usd_target_price = Self::get_target_argon_price_in_usd()?;
		if ethereum_usd_price.is_zero() || argon_usd_target_price.is_zero() || wei_per_gas == 0 {
			return None;
		}

		let microgons_per_eth = ethereum_usd_price
			.checked_div(&argon_usd_target_price)?
			.saturating_mul_int(MICROGONS_PER_ARGON)
			.into();
		Some((microgons_per_eth, wei_per_gas))
	}

	/// Target price of a single argon in USD.
	fn get_target_argon_price_in_usd() -> Option<FixedU128>;

	/// Current council floor price of one whole Argonot, measured in microgons.
	fn get_microgons_per_argonot() -> Option<Balance> {
		let argon_usd_price = Self::get_latest_argon_price_in_usd()?;
		if argon_usd_price.is_zero() {
			return None;
		}
		let argonot_usd_price = Self::get_argonot_price_in_usd()?;
		if argonot_usd_price.is_zero() {
			return None;
		}

		Some(
			argonot_usd_price
				.checked_div(&argon_usd_price)?
				.saturating_mul_int(MICROGONS_PER_ARGON)
				.into(),
		)
	}

	/// Lowest council floor price of one whole Argonot, measured in microgons, across the
	/// requested trailing frame horizon.
	fn get_lowest_microgons_per_argonot(_frames: FrameId) -> Option<Balance> {
		Self::get_microgons_per_argonot()
	}

	/// Average council price of one whole Argonot, measured in microgons, for a specific frame.
	fn get_average_microgons_per_argonot(_frame_id: FrameId) -> Option<Balance> {
		Self::get_microgons_per_argonot()
	}

	/// The argon CPI is the US CPI deconstructed by the Argon market price in Dollars.
	fn get_argon_cpi() -> Option<ArgonCPI>;

	/// Report-weighted Argon CPI over complete buckets in the requested tick range.
	fn get_average_cpi_for_ticks(tick_range: (Tick, Tick)) -> ArgonCPI;

	fn get_circulation() -> Balance;

	fn get_liquidity_change_needed() -> Option<i128> {
		let argon_cpi = Self::get_argon_cpi()?;
		if argon_cpi.is_zero() {
			return None;
		}

		let circulation: u128 = Self::get_circulation().into();
		// flip price to get liquidity change needed
		Some(argon_cpi.mul(FixedI128::from(-1)).saturating_mul_int(circulation as i128))
	}

	fn get_redemption_r_value() -> Option<FixedU128>;
}

pub trait BitcoinUtxoTracker {
	type Weights: BitcoinUtxoTrackerWeightInfo;

	/// Latest confirmed Bitcoin tip, even if its watched UTXO changes are not yet processed.
	/// None means a claim-deadline safety check cannot establish remaining Bitcoin time.
	fn get_confirmed_height() -> Option<BitcoinHeight> {
		None
	}

	/// Highest Bitcoin block whose UTXO changes have been processed by the tracker.
	fn get_synched_height() -> BitcoinHeight;

	fn watch_for_utxo(
		lock_id: BitcoinLockId,
		script_pubkey: BitcoinCosignScriptPubkey,
	) -> Result<(), DispatchError>;
	fn unwatch_utxo(lock_id: BitcoinLockId, utxo_ref: &UtxoRef);
	fn unwatch(lock_id: BitcoinLockId);
}

pub trait BitcoinUtxoEvents<AccountId> {
	type Weights: BitcoinUtxoEventsWeightInfo;

	fn utxo_detected(
		lock_id: BitcoinLockId,
		utxo_ref: UtxoRef,
		satoshis: Satoshis,
		bitcoin_height: BitcoinHeight,
	) -> DispatchResult;
	/// Apply consumer policy for a spent output, including removing the exact output or its entire
	/// watched address from the UTXO tracker.
	fn spent(
		lock_id: BitcoinLockId,
		utxo_ref: UtxoRef,
		bitcoin_height: BitcoinHeight,
	) -> DispatchResult;
}

#[impl_trait_for_tuples::impl_for_tuples(1, 5)]
impl BitcoinUtxoEventsWeightInfo for Tuple {
	fn utxo_detected() -> Weight {
		let mut weight = Weight::zero();
		for_tuples!( #( weight = weight.saturating_add(Tuple::utxo_detected()); )* );
		weight
	}

	fn spent() -> Weight {
		let mut weight = Weight::zero();
		for_tuples!( #( weight = weight.saturating_add(Tuple::spent()); )* );
		weight
	}
}

#[impl_trait_for_tuples::impl_for_tuples(0, 5)]
#[tuple_types_custom_trait_bound(BitcoinUtxoEvents<AccountId>)]
impl<AccountId> BitcoinUtxoEvents<AccountId> for Tuple {
	for_tuples!( type Weights = ( #( Tuple::Weights ),* ); );

	fn utxo_detected(
		lock_id: BitcoinLockId,
		utxo_ref: UtxoRef,
		satoshis: Satoshis,
		bitcoin_height: BitcoinHeight,
	) -> DispatchResult {
		for_tuples!( #( Tuple::utxo_detected(lock_id, utxo_ref.clone(), satoshis, bitcoin_height)?; )* );
		Ok(())
	}

	fn spent(
		lock_id: BitcoinLockId,
		utxo_ref: UtxoRef,
		bitcoin_height: BitcoinHeight,
	) -> DispatchResult {
		for_tuples!( #( Tuple::spent(lock_id, utxo_ref.clone(), bitcoin_height)?; )* );
		Ok(())
	}
}

/// Cost of reconciling security for the three accounts in an operational registration.
pub trait AccountSecurityProviderWeightInfo {
	fn on_operational_registration() -> Weight;
}

impl AccountSecurityProviderWeightInfo for () {
	fn on_operational_registration() -> Weight {
		Weight::zero()
	}
}

/// Reconciles security during operational-account registration, before publishing the links.
pub trait AccountSecurityProvider<AccountId> {
	type Weights: AccountSecurityProviderWeightInfo;
	fn on_operational_registration(
		default_account: &AccountId,
		participants: &[AccountId],
	) -> DispatchResult;
}

impl<AccountId> AccountSecurityProvider<AccountId> for () {
	type Weights = ();
	fn on_operational_registration(_: &AccountId, _: &[AccountId]) -> DispatchResult {
		Ok(())
	}
}

pub trait OperationalAccountsHookWeightInfo {
	fn vault_created() -> Weight;
	fn vault_bitcoin_lock_funded() -> Weight;
	fn mining_seat_won() -> Weight;
	fn account_bitcoin_amount_changed() -> Weight;
	fn account_vault_bond_total_updated() -> Weight;
	fn account_uniswap_argon_transfers_in_updated() -> Weight;
}

impl OperationalAccountsHookWeightInfo for () {
	fn vault_created() -> Weight {
		Weight::zero()
	}
	fn vault_bitcoin_lock_funded() -> Weight {
		Weight::zero()
	}
	fn mining_seat_won() -> Weight {
		Weight::zero()
	}
	fn account_bitcoin_amount_changed() -> Weight {
		Weight::zero()
	}
	fn account_vault_bond_total_updated() -> Weight {
		Weight::zero()
	}
	fn account_uniswap_argon_transfers_in_updated() -> Weight {
		Weight::zero()
	}
}

#[impl_trait_for_tuples::impl_for_tuples(1, 5)]
impl OperationalAccountsHookWeightInfo for Tuple {
	fn vault_created() -> Weight {
		let mut weight = Weight::zero();
		for_tuples!( #( weight = weight.saturating_add(Tuple::vault_created()); )* );
		weight
	}
	fn vault_bitcoin_lock_funded() -> Weight {
		let mut weight = Weight::zero();
		for_tuples!( #( weight = weight.saturating_add(Tuple::vault_bitcoin_lock_funded()); )* );
		weight
	}
	fn mining_seat_won() -> Weight {
		let mut weight = Weight::zero();
		for_tuples!( #( weight = weight.saturating_add(Tuple::mining_seat_won()); )* );
		weight
	}
	fn account_bitcoin_amount_changed() -> Weight {
		let mut weight = Weight::zero();
		for_tuples!( #( weight = weight.saturating_add(Tuple::account_bitcoin_amount_changed()); )* );
		weight
	}
	fn account_vault_bond_total_updated() -> Weight {
		let mut weight = Weight::zero();
		for_tuples!( #( weight = weight.saturating_add(Tuple::account_vault_bond_total_updated()); )* );
		weight
	}
	fn account_uniswap_argon_transfers_in_updated() -> Weight {
		let mut weight = Weight::zero();
		for_tuples!( #( weight = weight.saturating_add(Tuple::account_uniswap_argon_transfers_in_updated()); )* );
		weight
	}
}

pub trait OperationalAccountsHook<AccountId, Balance> {
	type Weights: OperationalAccountsHookWeightInfo;
	fn vault_created(_vault_operator_account: &AccountId) {}
	fn vault_bitcoin_lock_funded(_vault_operator_account: &AccountId, _total_locked: Balance) {}
	fn mining_seat_won(_miner_account: &AccountId) {}
	fn account_bitcoin_amount_changed(
		_account_id: &AccountId,
		_amount: Balance,
		_is_increase: bool,
	) {
	}
	fn account_vault_bond_total_updated(_account_id: &AccountId, _amount: Balance) {}
	fn account_uniswap_argon_transfers_in_updated(_account_id: &AccountId) {}
}

#[allow(clippy::let_and_return)]
#[impl_trait_for_tuples::impl_for_tuples(0, 5)]
#[tuple_types_custom_trait_bound(OperationalAccountsHook<AccountId, Balance>)]
impl<AccountId, Balance> OperationalAccountsHook<AccountId, Balance> for Tuple
where
	Balance: Copy,
{
	for_tuples!( type Weights = ( #(Tuple::Weights),* ); );
	fn vault_created(vault_operator_account: &AccountId) {
		for_tuples!( #( Tuple::vault_created(vault_operator_account); )* );
	}

	fn vault_bitcoin_lock_funded(vault_operator_account: &AccountId, total_locked: Balance) {
		for_tuples!(
			#( Tuple::vault_bitcoin_lock_funded(vault_operator_account, total_locked); )*
		);
	}

	fn mining_seat_won(miner_account: &AccountId) {
		for_tuples!( #( Tuple::mining_seat_won(miner_account); )* );
	}

	fn account_bitcoin_amount_changed(account_id: &AccountId, amount: Balance, is_increase: bool) {
		for_tuples!(
			#( Tuple::account_bitcoin_amount_changed(account_id, amount, is_increase); )*
		);
	}

	fn account_vault_bond_total_updated(account_id: &AccountId, amount: Balance) {
		for_tuples!( #( Tuple::account_vault_bond_total_updated(account_id, amount); )* );
	}

	fn account_uniswap_argon_transfers_in_updated(account_id: &AccountId) {
		for_tuples!( #( Tuple::account_uniswap_argon_transfers_in_updated(account_id); )* );
	}
}

#[derive(
	Encode, Decode, DecodeWithMemTracking, Clone, PartialEq, Eq, TypeInfo, MaxEncodedLen, Debug,
)]
pub enum OperationalRewardKind {
	#[codec(index = 0)]
	Certification,
	#[codec(index = 1)]
	OperationalCertificationBonus,
}

#[derive(
	Encode, Decode, DecodeWithMemTracking, Clone, PartialEq, Eq, TypeInfo, MaxEncodedLen, Debug,
)]
pub struct OperationalRewardPayout<AccountId, Balance> {
	pub operational_account: AccountId,
	pub payout_account: AccountId,
	pub reward_kind: OperationalRewardKind,
	pub amount: Balance,
}

pub trait OperationalRewardsProvider<AccountId: FullCodec, Balance: FullCodec> {
	type Weights: OperationalRewardsProviderWeightInfo;

	fn pending_rewards() -> Vec<OperationalRewardPayout<AccountId, Balance>>;
	fn max_pending_rewards() -> u32;
	/// Mark a queued reward as processed and record how much was actually paid.
	fn mark_reward_paid(reward: &OperationalRewardPayout<AccountId, Balance>, amount_paid: Balance);
}

impl<AccountId: FullCodec, Balance: FullCodec> OperationalRewardsProvider<AccountId, Balance>
	for ()
{
	type Weights = ();

	fn pending_rewards() -> Vec<OperationalRewardPayout<AccountId, Balance>> {
		Vec::new()
	}

	fn max_pending_rewards() -> u32 {
		0
	}

	fn mark_reward_paid(
		_reward: &OperationalRewardPayout<AccountId, Balance>,
		_amount_paid: Balance,
	) {
	}
}

pub trait OperationalRewardsPayerWeightInfo {
	fn claim_reward() -> Weight;
}
impl OperationalRewardsPayerWeightInfo for () {
	fn claim_reward() -> Weight {
		Weight::zero()
	}
}

pub trait OperationalRewardsPayer<AccountId: FullCodec, Balance: FullCodec> {
	type Weights: OperationalRewardsPayerWeightInfo;
	fn claim_reward(_account_id: &AccountId, _amount: Balance) -> DispatchResult {
		Err(DispatchError::Other("operational reward payer unavailable"))
	}
}

impl<AccountId: FullCodec, Balance: FullCodec> OperationalRewardsPayer<AccountId, Balance> for () {
	type Weights = ();
}

/// Argon CPI is the US CPI deconstructed by the Argon market price in Dollars
pub type ArgonCPI = FixedI128;

pub trait ChainTransferLookup<AccountId, Balance> {
	type Weights: ChainTransferLookupWeightInfo;

	fn is_valid_transfer_to_localchain(
		notary_id: NotaryId,
		transfer_to_localchain_id: TransferToLocalchainId,
		account_id: &AccountId,
		microgons: Balance,
		for_notebook_tick: Tick,
	) -> bool;
}

pub trait BlockSealSpecProvider<Block: BlockT> {
	type Weights: BlockSealSpecProviderWeightInfo;

	fn grandparent_vote_minimum() -> Option<VoteMinimum>;
	fn compute_difficulty() -> ComputeDifficulty;
	fn compute_key_block_hash() -> Option<Block::Hash>;
}

#[derive(Encode, Decode, Clone, PartialEq, Eq, TypeInfo, MaxEncodedLen, Debug)]
pub struct BlockSealerInfo<AccountId: FullCodec, AuthorityId: FullCodec = BlockSealAuthorityId> {
	pub block_author_account_id: AccountId,
	/// The voting account, if a block seal
	pub block_vote_rewards_account: Option<AccountId>,
	pub block_seal_authority: Option<AuthorityId>,
}

pub trait BlockSealerProvider<AccountId: FullCodec, AuthorityId: FullCodec = BlockSealAuthorityId> {
	type Weights: BlockSealerProviderWeightInfo;

	fn get_sealer_info() -> BlockSealerInfo<AccountId, AuthorityId>;
	fn is_block_vote_seal() -> bool;
}

pub trait BlockRewardAccountsProviderWeightInfo {
	fn get_active_mining_bids() -> Weight {
		Weight::zero()
	}
	fn get_mint_rewards_cohorts() -> Weight {
		Weight::zero()
	}
	fn get_mining_seat_changes() -> Weight {
		Weight::zero()
	}
	fn get_block_rewards_account() -> Weight;
	fn is_compute_block_eligible_for_rewards() -> Weight;
}

impl BlockRewardAccountsProviderWeightInfo for () {
	fn get_block_rewards_account() -> Weight {
		Weight::zero()
	}

	fn is_compute_block_eligible_for_rewards() -> Weight {
		Weight::zero()
	}
}

pub trait BlockRewardAccountsProvider<AccountId: FullCodec> {
	type Weights: BlockRewardAccountsProviderWeightInfo;

	fn get_block_rewards_account(author: &AccountId) -> Option<(AccountId, FrameId)>;
	/// Returns mint reward accounts
	fn get_mint_rewards_accounts() -> Vec<(AccountId, FrameId)>;
	/// Seat counts by cohort for the completed frame, excluding the newly activated cohort.
	fn get_mint_rewards_cohorts() -> Vec<(FrameId, u32)> {
		let mut cohorts = BTreeMap::new();
		for (_, frame) in Self::get_mint_rewards_accounts() {
			*cohorts.entry(frame).or_insert(0) += 1;
		}
		cohorts.into_iter().collect()
	}
	/// Retired and activated rewards accounts with each seat's accepted ARGON bid, in microgons.
	fn get_mining_seat_changes() -> (Vec<(AccountId, Balance)>, Vec<(AccountId, Balance)>) {
		(Vec::new(), Vec::new())
	}
	/// Upper bound on incoming plus outgoing seats at one frame boundary.
	fn max_mining_seat_changes() -> u32 {
		0
	}
	/// Canonical active rewards accounts and accepted bids, once per seat, for upgrade
	/// initialization.
	fn get_active_mining_bids() -> Vec<(AccountId, Balance)> {
		Self::get_mint_rewards_accounts()
			.into_iter()
			.map(|(account, _)| (account, 0))
			.collect()
	}
	/// Is a compute block still eligible for rewards?
	fn is_compute_block_eligible_for_rewards() -> bool;
}

impl<AccountId: FullCodec> BlockRewardAccountsProvider<AccountId> for () {
	type Weights = ();
	fn get_block_rewards_account(_: &AccountId) -> Option<(AccountId, FrameId)> {
		None
	}
	fn get_mint_rewards_accounts() -> Vec<(AccountId, FrameId)> {
		Vec::new()
	}
	fn is_compute_block_eligible_for_rewards() -> bool {
		false
	}
}

pub trait MiningFrameTransitionProviderWeightInfo {
	fn is_first_block_after_frame_start() -> Weight {
		Weight::zero()
	}
	fn is_new_frame_started() -> Weight;
	fn get_current_frame_id() -> Weight;
}

impl MiningFrameTransitionProviderWeightInfo for () {
	fn is_new_frame_started() -> Weight {
		Weight::zero()
	}
	fn get_current_frame_id() -> Weight {
		Weight::zero()
	}
}

pub trait MiningFrameTransitionProvider {
	type Weights: MiningFrameTransitionProviderWeightInfo;

	/// Whether the preceding block finalized a new mining frame.
	fn is_first_block_after_frame_start() -> bool {
		false
	}
	fn is_new_frame_started() -> Option<FrameId>;
	fn get_current_frame_id() -> FrameId;
}

impl MiningFrameTransitionProvider for () {
	type Weights = ();

	fn is_new_frame_started() -> Option<FrameId> {
		None
	}

	fn get_current_frame_id() -> FrameId {
		0
	}
}

/// Provides the Bitcoin-minted Argons that have not been explicitly repaid.
pub trait BitcoinMintedProvider<Balance> {
	fn minted_bitcoin_microgons() -> Balance;
}

pub trait MiningFrameProvider {
	fn get_next_frame_tick() -> Tick;
	fn is_seat_bidding_started() -> bool;
	fn get_tick_range_for_frame(frame_id: FrameId) -> Option<(Tick, Tick)>;
}

pub trait AuthorityProvider<AuthorityId, Block, AccountId>
where
	Block: BlockT,
	AuthorityId: PartialEq,
{
	fn authority_count() -> u32;
	fn get_authority(author: AccountId) -> Option<AuthorityId>;
	fn get_winning_managed_authority(
		seal_proof: U256,
		signing_key: Option<AuthorityId>,
		best_miner_nonce_score: Option<U256>,
	) -> Option<(MiningAuthority<AuthorityId, AccountId>, U256, Permill)>;
	fn get_authority_score(
		seal_proof: U256,
		authority_id: &AuthorityId,
		account: &AccountId,
		ref_block_number: NumberFor<Block>,
	) -> Option<U256>;
}

pub trait TickProvider<B: BlockT> {
	type Weights: TickProviderWeightInfo;

	/// The previous tick
	fn previous_tick() -> Tick;
	/// The current tick supplied by the Node tier
	fn current_tick() -> Tick;
	/// Ticks elapsed since genesis
	fn elapsed_ticks() -> Tick;
	/// The schedule for when voting is eligible
	fn voting_schedule() -> VotingSchedule;
	fn ticker() -> Ticker;
	fn blocks_at_tick(tick: Tick) -> Vec<B::Hash>;
}

/// An event handler to listen for submitted notebook
pub trait NotebookEventHandler {
	fn notebook_submitted(header: &NotebookHeader);
	fn notebook_submitted_weight(header: &NotebookHeader) -> Weight {
		let _ = header;
		Weight::zero()
	}
}

#[impl_trait_for_tuples::impl_for_tuples(5)]
impl NotebookEventHandler for Tuple {
	fn notebook_submitted(header: &NotebookHeader) {
		for_tuples!( #( Tuple::notebook_submitted(&header); )* );
	}
	fn notebook_submitted_weight(header: &NotebookHeader) -> Weight {
		let weights: &[Weight] = &[for_tuples!( #( Tuple::notebook_submitted_weight(header) ),* )];
		weights.iter().fold(Weight::zero(), |acc, w| acc.saturating_add(*w))
	}
}

/// An event handler to listen for submitted block seals
pub trait BlockSealEventHandler {
	fn block_seal_read(seal: &BlockSealInherent, vote_seal_proof: Option<U256>);
	fn block_seal_read_weight(_seal: &BlockSealInherent) -> Weight {
		Weight::zero()
	}
}

#[impl_trait_for_tuples::impl_for_tuples(5)]
impl BlockSealEventHandler for Tuple {
	fn block_seal_read(seal: &BlockSealInherent, vote_seal_proof: Option<U256>) {
		for_tuples!( #( Tuple::block_seal_read(seal, vote_seal_proof); )* );
	}

	#[allow(clippy::let_and_return)]
	fn block_seal_read_weight(seal: &BlockSealInherent) -> Weight {
		let mut weight = Weight::zero();
		for_tuples!( #( weight = weight.saturating_add(Tuple::block_seal_read_weight(seal)); )* );
		weight
	}
}

/// An event handler to listen for submitted notebook
pub trait BurnEventHandler<Balance> {
	fn on_argon_burn(microgons: &Balance);
}

#[impl_trait_for_tuples::impl_for_tuples(5)]
impl<Balance> BurnEventHandler<Balance> for Tuple {
	fn on_argon_burn(microgons: &Balance) {
		for_tuples!( #( Tuple::on_argon_burn(microgons); )* );
	}
}

pub trait BlockRewardsEventHandler<AccountId: Codec, Balance: Codec + MaxEncodedLen> {
	fn rewards_created(payout: &[BlockPayout<AccountId, Balance>]);
}

#[impl_trait_for_tuples::impl_for_tuples(5)]
impl<AccountId: Codec, Balance: Codec + MaxEncodedLen> BlockRewardsEventHandler<AccountId, Balance>
	for Tuple
{
	fn rewards_created(payout: &[BlockPayout<AccountId, Balance>]) {
		for_tuples!( #( Tuple::rewards_created(&payout); )* );
	}
}

pub trait OnNewSlot<AccountId> {
	type Key: Decode + RuntimeAppPublic;
	fn on_frame_start(_frame_id: FrameId) {}

	fn on_frame_start_weight(_frame_id: FrameId) -> Weight {
		Weight::zero()
	}

	fn rotate_grandpas(
		_current_frame_id: FrameId,
		_removed_authorities: Vec<(&AccountId, Self::Key)>,
		_added_authorities: Vec<(&AccountId, Self::Key)>,
	) {
	}
}

pub trait SlotEvents<AccountId> {
	fn on_frame_start(_frame_id: FrameId) {}
	fn on_frame_start_weight(_frame_id: FrameId) -> Weight {
		Weight::zero()
	}
	fn rotate_grandpas<Ks: OpaqueKeys>(
		_current_frame_id: FrameId,
		_removed_authorities: Vec<(AccountId, Ks)>,
		_added_authorities: Vec<(AccountId, Ks)>,
	) {
	}
}

#[impl_trait_for_tuples::impl_for_tuples(0, 8)]
#[tuple_types_custom_trait_bound(OnNewSlot<AId>)]
impl<AId> SlotEvents<AId> for Tuple {
	fn on_frame_start(frame_id: FrameId) {
		for_tuples!( #( Tuple::on_frame_start(frame_id); )* );
	}

	#[allow(clippy::let_and_return)]
	fn on_frame_start_weight(frame_id: FrameId) -> Weight {
		let mut weight = Weight::zero();
		for_tuples!( #( weight = weight.saturating_add(Tuple::on_frame_start_weight(frame_id)); )* );
		weight
	}

	fn rotate_grandpas<Ks: OpaqueKeys>(
		current_frame_id: FrameId,
		removed_authorities: Vec<(AId, Ks)>,
		added_authorities: Vec<(AId, Ks)>,
	) {
		for_tuples!(
		#(
			let removed_keys =
				removed_authorities.iter().filter_map(|k| {
					k.1.get::<Tuple::Key>(<Tuple::Key as RuntimeAppPublic>::ID).map(|k1| (&k.0, k1))
				}).collect::<Vec<_>>();
			let added_keys  =
				added_authorities.iter().filter_map(|k| {
					k.1.get::<Tuple::Key>(<Tuple::Key as RuntimeAppPublic>::ID).map(|k1| (&k.0, k1))
				}).collect::<Vec<_>>();
			Tuple::rotate_grandpas(current_frame_id, removed_keys, added_keys);
		)*
		)
	}
}

/// Weight of FRAME feeless authorization checks owned by the participating pallets.
pub trait FeelessCallWeightInfo<RuntimeCall> {
	/// Weight of the call's FRAME `feeless_if` authorization check, including rejection.
	fn is_feeless(call: &RuntimeCall) -> Weight;
}

#[impl_trait_for_tuples::impl_for_tuples(5)]
impl<RuntimeCall> FeelessCallWeightInfo<RuntimeCall> for Tuple {
	fn is_feeless(call: &RuntimeCall) -> Weight {
		let weights: &[Weight] = &[for_tuples!( #( Tuple::is_feeless(call) ),* )];
		weights.iter().fold(Weight::zero(), |weight, next| weight.saturating_add(*next))
	}
}

/// Maps a runtime call to a unique key that safeguards the pool against repeated feeless calls.
pub trait FeelessCallTxPoolKeyProvider<RuntimeCall> {
	fn key_for(call: &RuntimeCall) -> Option<Vec<u8>>;
}

#[impl_trait_for_tuples::impl_for_tuples(5)]
impl<RuntimeCall> FeelessCallTxPoolKeyProvider<RuntimeCall> for Tuple {
	fn key_for(call: &RuntimeCall) -> Option<Vec<u8>> {
		for_tuples!(
			#(
			if let Some(key) = Tuple::key_for(call) {
				return Some(key);
			}
			)*
		);
		None
	}
}

/// Provides a mapping from any runtime call to a unique key used to safeguard the transaction
/// pool against repeated concurrent submissions of the same logical request.
pub trait CallTxPoolKeyProviderWeightInfo<RuntimeCall> {
	fn key_for(call: &RuntimeCall) -> Weight;
}

pub trait CallTxPoolKeyProvider<RuntimeCall, AccountId> {
	type Weights: CallTxPoolKeyProviderWeightInfo<RuntimeCall>;

	fn key_for(call: &RuntimeCall, signer: Option<&AccountId>) -> Option<Vec<u8>>;
}

#[impl_trait_for_tuples::impl_for_tuples(5)]
impl<RuntimeCall> CallTxPoolKeyProviderWeightInfo<RuntimeCall> for Tuple {
	fn key_for(call: &RuntimeCall) -> Weight {
		let weights: &[Weight] = &[for_tuples!( #( Tuple::key_for(call) ),* )];
		weights.iter().fold(Weight::zero(), |weight, next| weight.saturating_add(*next))
	}
}

#[impl_trait_for_tuples::impl_for_tuples(5)]
impl<RuntimeCall, AccountId> CallTxPoolKeyProvider<RuntimeCall, AccountId> for Tuple {
	for_tuples!( type Weights = ( #( Tuple::Weights ),* ); );

	fn key_for(call: &RuntimeCall, signer: Option<&AccountId>) -> Option<Vec<u8>> {
		for_tuples!(
			#(
			if let Some(key) = Tuple::key_for(call, signer) {
				return Some(key);
			}
			)*
		);
		None
	}
}

/// Provides transaction-validity checks for runtime calls that need best-state-aware stale
/// rejection before they reach inclusion.
pub trait CallTxValidityProviderWeightInfo<RuntimeCall> {
	fn validate(call: &RuntimeCall) -> Weight;
}

pub trait CallTxValidityProvider<RuntimeCall, AccountId> {
	type Weights: CallTxValidityProviderWeightInfo<RuntimeCall>;

	fn validate(
		call: &RuntimeCall,
		signer: Option<&AccountId>,
	) -> Result<(), TransactionValidityError>;
}

#[impl_trait_for_tuples::impl_for_tuples(5)]
impl<RuntimeCall> CallTxValidityProviderWeightInfo<RuntimeCall> for Tuple {
	fn validate(call: &RuntimeCall) -> Weight {
		let weights: &[Weight] = &[for_tuples!( #( Tuple::validate(call) ),* )];
		weights.iter().fold(Weight::zero(), |weight, next| weight.saturating_add(*next))
	}
}

#[impl_trait_for_tuples::impl_for_tuples(5)]
impl<RuntimeCall, AccountId> CallTxValidityProvider<RuntimeCall, AccountId> for Tuple {
	for_tuples!( type Weights = ( #( Tuple::Weights ),* ); );

	fn validate(
		call: &RuntimeCall,
		signer: Option<&AccountId>,
	) -> Result<(), TransactionValidityError> {
		for_tuples!(
			#(
			Tuple::validate(call, signer)?;
			)*
		);
		Ok(())
	}
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct TxSponsor<AccountId, Balance> {
	/// The account that will pay for the transaction fee.
	pub payer: AccountId,
	/// The maximum fee (including tip) that the sponsor is willing to pay
	pub max_fee_with_tip: Option<Balance>,
	/// A unique key to identify this sponsored transaction in the tx pool to prevent dos
	/// attacks
	pub unique_tx_key: Option<Vec<u8>>,
}

/// A configurable hook that can recognize calls whose transaction fee should be charged to a
/// different account during fee validation and payment.
///
/// Return a `Some(TxSponsor)` if another account has explicitly authorized paying the fee for the
/// `signer` for the given `call`. Otherwise return `None`.
pub trait TransactionSponsorProvider<AccountId, RuntimeCall, Balance> {
	fn get_transaction_sponsor(
		signer: &AccountId,
		call: &RuntimeCall,
	) -> Option<TxSponsor<AccountId, Balance>>;

	#[cfg(feature = "runtime-benchmarks")]
	fn benchmark_call(_signer: &AccountId, _real: &AccountId, _calls: u32) -> Option<RuntimeCall> {
		None
	}
}

#[impl_trait_for_tuples::impl_for_tuples(5)]
impl<AccountId, RuntimeCall, Balance> TransactionSponsorProvider<AccountId, RuntimeCall, Balance>
	for Tuple
{
	#[cfg(feature = "runtime-benchmarks")]
	fn benchmark_call(signer: &AccountId, real: &AccountId, calls: u32) -> Option<RuntimeCall> {
		for_tuples!( #(
			if let Some(call) = Tuple::benchmark_call(signer, real, calls) {
				return Some(call);
			}
		)* );
		None
	}

	fn get_transaction_sponsor(
		signer: &AccountId,
		call: &RuntimeCall,
	) -> Option<TxSponsor<AccountId, Balance>> {
		for_tuples!(
			#(
			if let Some(sponsor) = Tuple::get_transaction_sponsor(signer, call) {
				return Some(sponsor);
			}
			)*
		);
		None
	}
}

/// Provides runtime-defined call combinations whose fees should be refunded after successful
/// dispatch.
///
/// This is evaluated against the effective call after proxy unwrapping, allowing the runtime to
/// keep fee-refund policy close to its own call-shape and proxy rules instead of hard-coding
/// pallet-specific combinations inside `pallet_fee_control`.
pub trait CallFeeRefundProviderWeightInfo<RuntimeCall> {
	fn refund_fee_on_success(call: &RuntimeCall) -> Weight;
}

pub trait CallFeeRefundProvider<RuntimeCall> {
	type Weights: CallFeeRefundProviderWeightInfo<RuntimeCall>;

	fn refund_fee_on_success(call: &RuntimeCall) -> bool;

	/// Build a full-scan policy input when the policy is owned by the runtime.
	#[cfg(feature = "runtime-benchmarks")]
	fn benchmark_call(_calls: u32) -> Option<RuntimeCall> {
		None
	}
}

#[impl_trait_for_tuples::impl_for_tuples(5)]
impl<RuntimeCall> CallFeeRefundProviderWeightInfo<RuntimeCall> for Tuple {
	fn refund_fee_on_success(call: &RuntimeCall) -> Weight {
		let weights: &[Weight] = &[for_tuples!( #( Tuple::refund_fee_on_success(call) ),* )];
		weights.iter().fold(Weight::zero(), |weight, next| weight.saturating_add(*next))
	}
}

#[impl_trait_for_tuples::impl_for_tuples(5)]
impl<RuntimeCall> CallFeeRefundProvider<RuntimeCall> for Tuple {
	for_tuples!( type Weights = ( #( Tuple::Weights ),* ); );

	#[cfg(feature = "runtime-benchmarks")]
	fn benchmark_call(calls: u32) -> Option<RuntimeCall> {
		for_tuples!( #(
			if let Some(call) = Tuple::benchmark_call(calls) {
				return Some(call);
			}
		)* );
		None
	}

	fn refund_fee_on_success(call: &RuntimeCall) -> bool {
		for_tuples!(
			#(
			if Tuple::refund_fee_on_success(call) {
				return true;
			}
			)*
		);
		false
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	struct First;
	struct Second;
	struct FirstWeights;
	struct SecondWeights;

	impl BitcoinUtxoEventsWeightInfo for FirstWeights {
		fn utxo_detected() -> Weight {
			Weight::from_parts(10, 1)
		}

		fn spent() -> Weight {
			Weight::from_parts(11, 1)
		}
	}

	impl BitcoinUtxoEventsWeightInfo for SecondWeights {
		fn utxo_detected() -> Weight {
			Weight::from_parts(20, 2)
		}

		fn spent() -> Weight {
			Weight::from_parts(21, 2)
		}
	}

	impl UniswapTransferProviderWeightInfo for FirstWeights {
		fn is_crosschain_activated() -> Weight {
			Weight::from_parts(50, 5)
		}

		fn account_uniswap_argon_transfers_in_amount() -> Weight {
			Weight::from_parts(51, 5)
		}
	}

	impl UniswapTransferProviderWeightInfo for SecondWeights {
		fn is_crosschain_activated() -> Weight {
			Weight::from_parts(60, 6)
		}

		fn account_uniswap_argon_transfers_in_amount() -> Weight {
			Weight::from_parts(61, 6)
		}
	}

	impl BitcoinUtxoEvents<u64> for First {
		type Weights = FirstWeights;

		fn utxo_detected(
			_lock_id: BitcoinLockId,
			_utxo_ref: UtxoRef,
			_received_satoshis: Satoshis,
			_bitcoin_height: BitcoinHeight,
		) -> DispatchResult {
			Ok(())
		}

		fn spent(
			_lock_id: BitcoinLockId,
			_utxo_ref: UtxoRef,
			_bitcoin_height: BitcoinHeight,
		) -> DispatchResult {
			Ok(())
		}
	}

	impl BitcoinUtxoEvents<u64> for Second {
		type Weights = SecondWeights;

		fn utxo_detected(
			_lock_id: BitcoinLockId,
			_utxo_ref: UtxoRef,
			_received_satoshis: Satoshis,
			_bitcoin_height: BitcoinHeight,
		) -> DispatchResult {
			Ok(())
		}

		fn spent(
			_lock_id: BitcoinLockId,
			_utxo_ref: UtxoRef,
			_bitcoin_height: BitcoinHeight,
		) -> DispatchResult {
			Ok(())
		}
	}

	impl UniswapTransferProvider<u64> for First {
		type Weights = FirstWeights;
		type Balance = u128;

		fn is_crosschain_activated() -> bool {
			false
		}

		fn account_uniswap_argon_transfers_in_amount(_account_id: &u64) -> Self::Balance {
			0
		}
	}

	impl UniswapTransferProvider<u64> for Second {
		type Weights = SecondWeights;
		type Balance = u128;

		fn is_crosschain_activated() -> bool {
			false
		}

		fn account_uniswap_argon_transfers_in_amount(_account_id: &u64) -> Self::Balance {
			0
		}
	}

	#[test]
	fn tuple_bitcoin_utxo_event_weights_sum_member_weights() {
		type Weights = <(First, Second) as BitcoinUtxoEvents<u64>>::Weights;
		assert_eq!(Weights::utxo_detected(), Weight::from_parts(30, 3));
		assert_eq!(Weights::spent(), Weight::from_parts(32, 3));
	}
}
