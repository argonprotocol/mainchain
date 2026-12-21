mod bitcoin;
pub use bitcoin::*;

use alloc::{collections::BTreeMap, vec::Vec};
use polkadot_sdk::*;

use super::{
	bitcoin::{Satoshis, SATOSHIS_PER_BITCOIN},
	block_seal::{BlockPayout, FrameId, MiningAuthority},
	inherents::BlockSealInherent,
	tick::{Tick, Ticker},
	Balance, BlockSealAuthorityId, ComputeDifficulty, Moment, NotaryId, NotebookHeader,
	NotebookNumber, NotebookSecret, PriceIndex, TransferToLocalchainId, VaultId, VoteMinimum,
	VotingSchedule, MICROGONS_PER_ARGON,
};
use codec::{Codec, Decode, DecodeWithMemTracking, Encode, FullCodec, HasCompact, MaxEncodedLen};
use polkadot_sdk::{
	frame_support::{dispatch::PostDispatchInfo, traits::UnfilteredDispatchable, weights::Weight},
	sp_runtime::Permill,
};
use scale_info::TypeInfo;
use sp_application_crypto::RuntimeAppPublic;
use sp_arithmetic::{
	traits::{EnsureAddAssign, Zero},
	FixedI128, FixedPointNumber,
};
use sp_core::{H160, H256, U256};
use sp_runtime::{
	traits::{
		AtLeast32BitUnsigned, Block as BlockT, CheckedDiv, Dispatchable, Get, NumberFor, OpaqueKeys,
	},
	transaction_validity::TransactionValidityError,
	DispatchError, DispatchResult, DispatchResultWithInfo, FixedU128, Saturating,
};

use super::{
	ethereum::{
		EthereumAccountStorageProof, EthereumAccountStorageWitnessRef, EthereumBlockNumber,
		EthereumExecutionBlockProof, EthereumProofBlock, EthereumReceiptLogProofBatch,
		EthereumVerifyError, StabilizerPoolPriceSource, UniswapPurchase,
	},
	gateway::{AccountTransferTotals, AssetKind, GatewayState, SourceChain},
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
	fn has_outstanding_bids(accounts: u32) -> Weight;
}

impl MiningSlotProviderWeightInfo for () {
	fn has_active_rewards_account_seat() -> Weight {
		Weight::zero()
	}

	fn has_outstanding_bids(_: u32) -> Weight {
		Weight::zero()
	}
}

pub trait OperationalAccountProviderWeightInfo {
	fn default_account() -> Weight;
	fn linked_accounts() -> Weight {
		Self::default_account()
	}
	fn unclaimed_activation_grant() -> Weight {
		Weight::zero()
	}
	fn operational_account() -> Weight {
		Weight::zero()
	}
	fn upstream_vault() -> Weight {
		Weight::zero()
	}
	fn is_eligible() -> Weight;
}

impl OperationalAccountProviderWeightInfo for () {
	fn default_account() -> Weight {
		Weight::zero()
	}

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

pub trait CrosschainTransferProviderWeightInfo {
	/// Read one outstanding export with its collateral reservations.
	fn pending_transfer_out() -> Weight {
		Weight::zero()
	}

	fn is_crosschain_activated() -> Weight;

	fn account_transfer_totals() -> Weight;
}

impl CrosschainTransferProviderWeightInfo for () {
	fn is_crosschain_activated() -> Weight {
		Weight::zero()
	}

	fn account_transfer_totals() -> Weight {
		Weight::zero()
	}
}

/// Read confirmed account transfers and outstanding requests from the crosschain gateway.
pub trait CrosschainTransferProvider<AccountId> {
	type Weights: CrosschainTransferProviderWeightInfo;
	type Balance: Copy + Default + Saturating;

	fn is_crosschain_activated() -> bool;

	/// Ordinary deposits and confirmed withdrawals for both native assets, grouped by wallet.
	fn account_transfer_totals(account_id: &AccountId) -> AccountTransferTotals<Self::Balance>;

	/// IDs of all pending outbound gateway requests, including both ARGON and ARGONOT.
	fn pending_transfer_out_ids() -> impl Iterator<Item = H256> {
		core::iter::empty()
	}

	/// Sender, asset, principal and authority tip for a pending request, in units of its asset.
	fn pending_transfer_out(
		_id: H256,
	) -> Option<(AccountId, AssetKind, Self::Balance, Self::Balance)> {
		None
	}
}

impl<AccountId> CrosschainTransferProvider<AccountId> for () {
	type Weights = ();
	type Balance = u128;

	fn is_crosschain_activated() -> bool {
		false
	}

	fn account_transfer_totals(_account_id: &AccountId) -> AccountTransferTotals<Self::Balance> {
		Default::default()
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

	/// Whether any of the group's funding wallets has a pending offer or a winning bid
	/// in the upcoming cohort. A seat already activated has completed its auction.
	fn has_outstanding_bids(funding_accounts: &[AccountId]) -> bool;
}

/// Native asset amounts used in account commitment valuation, reported once by their owner.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct AccountCommitmentBalances {
	/// ARGON amount across the supplied linked wallets, in microgons.
	pub microgons: Balance,
	/// ARGONOT amount across the supplied linked wallets, in micronots.
	pub micronots: Balance,
}

#[derive(Debug, PartialEq, Eq)]
pub enum AccountCommitmentsError {
	/// A wallet still funds a pending mining offer or a bid in the upcoming cohort.
	OutstandingMiningBid,
	/// Earnings must be collected, including rewards awaiting frame close.
	UncollectedEarnings,
	/// An owning pallet could not establish whether the account can exit.
	Other(DispatchError),
}

impl From<DispatchError> for AccountCommitmentsError {
	fn from(error: DispatchError) -> Self {
		Self::Other(error)
	}
}

/// AccountSecurity's resolved account groups. Source registrations remain owned by their pallets.
/// Only the group registry implements this service; relationship sources are not subscribers.
pub trait AccountSecurityProvider<AccountId: Clone> {
	type Weights: AccountSecurityProviderWeightInfo;

	/// Current group default, or the queried wallet for a standalone account.
	fn default_account(account: &AccountId) -> AccountId;
	/// Every financial member, including wallets without an operational role.
	fn linked_accounts(account: &AccountId) -> Vec<AccountId>;
	/// Linked wallets and the weight of the relationship lookups actually performed.
	fn linked_accounts_with_weight(account: &AccountId) -> (Vec<AccountId>, Weight) {
		(Self::linked_accounts(account), Self::Weights::linked_accounts())
	}
	/// Storage-free bound on the complete group, including its primary wallets.
	fn max_linked_accounts() -> u32;
	/// Initialize the resolved financial group and its existing primary operational wallets.
	fn register_account_group(account: &AccountId) -> DispatchResult;
}

pub trait AccountSecurityProviderWeightInfo {
	fn default_account() -> Weight;
	fn linked_accounts() -> Weight;
	fn register_account_group() -> Weight;
}

impl<AccountId: Clone> AccountSecurityProvider<AccountId> for () {
	type Weights = ();

	fn default_account(account: &AccountId) -> AccountId {
		account.clone()
	}
	fn linked_accounts(account: &AccountId) -> Vec<AccountId> {
		alloc::vec![account.clone()]
	}
	fn max_linked_accounts() -> u32 {
		1
	}
	fn register_account_group(_: &AccountId) -> DispatchResult {
		Ok(())
	}
}

impl AccountSecurityProviderWeightInfo for () {
	fn default_account() -> Weight {
		Weight::zero()
	}
	fn linked_accounts() -> Weight {
		Weight::zero()
	}
	fn register_account_group() -> Weight {
		Weight::zero()
	}
}

/// External payment inspected before dispatch by account commitments. This is not stored.
#[derive(Clone, Copy)]
pub struct AccountCommitmentTransfer {
	/// Native asset used for both principal and fee.
	pub asset: AssetKind,
	/// Principal requiring withdrawal eligibility, in microgons or micronots for this asset.
	pub amount: Balance,
	/// Protocol service fee paid from usable funds without notice, in the same native units.
	/// Principal plus fee must remain affordable and retain their full investment valuation.
	pub fee: Balance,
}

/// Account commitment policy, referral payouts and fund reporting by participating pallets.
pub trait AccountCommitmentsProvider<AccountId, RuntimeCall> {
	type Weights: AccountCommitmentsProviderWeightInfo;

	/// Merge these previously independent wallets' recorded investment into the group default.
	fn merge_account_records(_default: &AccountId, _accounts: &[AccountId]) -> DispatchResult {
		Ok(())
	}
	/// Merge wallets into an operator group that is bound to the maximum rolling notice.
	fn merge_operational_account_records(
		_default: &AccountId,
		_accounts: &[AccountId],
	) -> DispatchResult {
		Ok(())
	}
	/// No funds, principal credit, holds, positions or unresolved activity may be adopted without
	/// the wallet's consent. This check never changes storage.
	fn ensure_wallet_is_empty(_account: &AccountId) -> DispatchResult {
		Ok(())
	}

	/// Reject departure while the group has withdrawal reservations, or these wallets still own
	/// committed funds or unresolved activity.
	fn ensure_wallets_can_leave(_default: &AccountId, _accounts: &[AccountId]) -> DispatchResult {
		Ok(())
	}
	/// Preserve completed history for cleared wallets becoming standalone, without restoring
	/// investment credit already merged into their former group.
	fn on_accounts_unlinked(_default: &AccountId, _accounts: &[AccountId]) -> DispatchResult {
		Ok(())
	}

	/// Recognize a transfer owned by this provider, separating principal from its service fee.
	/// Unrelated calls return `None`.
	fn get_call_transfer(_call: &RuntimeCall) -> Option<AccountCommitmentTransfer> {
		None
	}

	/// Maximum reward share allowed by this provider. Tuples apply the lowest share.
	fn reward_share(_account: &AccountId) -> Permill {
		Permill::one()
	}

	/// Whether the account's group has maximum rolling terms and no funds outside its commitment.
	/// This permits Bitcoin-backed payouts below target; past settled withdrawals do not
	/// disqualify.
	/// Returns eligibility and the weight of the lookups actually performed.
	fn is_fully_committed(_account: &AccountId) -> (bool, Weight) {
		(false, Weight::zero())
	}

	/// Report the referral portion paid to the claimant. An active commitment makes it
	/// withdrawable.
	fn on_referral_reward_paid(_claimant: &AccountId, _amount: Balance) -> DispatchResult {
		Ok(())
	}

	/// Value owned outside wallet balances and still subject to the commitment, in native units.
	/// The supplied accounts are one group's distinct wallets. Count each claim or position once.
	/// Read existing state without settling earnings or moving funds.
	fn non_wallet_balances(
		_accounts: &[AccountId],
	) -> Result<AccountCommitmentBalances, DispatchError> {
		Ok(AccountCommitmentBalances::default())
	}

	/// Wallet balances already allocated outside the commitment, in native units.
	/// Report only exemptions owned by this provider. Ordinary product holds remain committed.
	fn exempt_wallet_balances(
		_accounts: &[AccountId],
	) -> Result<AccountCommitmentBalances, DispatchError> {
		Ok(AccountCommitmentBalances::default())
	}

	/// Reject outstanding activity that prevents a principal exit without changing storage.
	fn ensure_principal_exit_allowed(
		_accounts: &[AccountId],
	) -> Result<(), AccountCommitmentsError> {
		Ok(())
	}
}

pub trait AccountCommitmentsProviderWeightInfo {
	fn merge_account_records(_accounts: u32) -> Weight {
		Weight::zero()
	}
	fn ensure_wallet_is_empty() -> Weight {
		Weight::zero()
	}
	fn ensure_wallets_can_leave(_accounts: u32) -> Weight {
		Weight::zero()
	}
	fn on_accounts_unlinked(_accounts: u32) -> Weight {
		Weight::zero()
	}

	fn reward_share() -> Weight {
		Weight::zero()
	}

	fn is_fully_committed() -> Weight {
		Weight::zero()
	}

	fn on_referral_reward_paid() -> Weight {
		Weight::zero()
	}

	fn non_wallet_balances(_accounts: u32) -> Weight {
		Weight::zero()
	}

	fn exempt_wallet_balances(_accounts: u32) -> Weight {
		Weight::zero()
	}

	fn ensure_principal_exit_allowed(_accounts: u32) -> Weight {
		Weight::zero()
	}
}

#[impl_trait_for_tuples::impl_for_tuples(0, 8)]
#[tuple_types_custom_trait_bound(AccountCommitmentsProvider<AccountId, RuntimeCall>)]
impl<AccountId, RuntimeCall> AccountCommitmentsProvider<AccountId, RuntimeCall> for Tuple {
	for_tuples!( type Weights = ( #( Tuple::Weights ),* ); );

	fn merge_account_records(default: &AccountId, accounts: &[AccountId]) -> DispatchResult {
		for_tuples!( #( Tuple::merge_account_records(default, accounts)?; )* );
		Ok(())
	}
	fn merge_operational_account_records(
		default: &AccountId,
		accounts: &[AccountId],
	) -> DispatchResult {
		for_tuples!( #( Tuple::merge_operational_account_records(default, accounts)?; )* );
		Ok(())
	}
	fn ensure_wallet_is_empty(account: &AccountId) -> DispatchResult {
		for_tuples!( #( Tuple::ensure_wallet_is_empty(account)?; )* );
		Ok(())
	}

	fn ensure_wallets_can_leave(default: &AccountId, accounts: &[AccountId]) -> DispatchResult {
		for_tuples!( #( Tuple::ensure_wallets_can_leave(default, accounts)?; )* );
		Ok(())
	}
	fn on_accounts_unlinked(default: &AccountId, accounts: &[AccountId]) -> DispatchResult {
		for_tuples!( #( Tuple::on_accounts_unlinked(default, accounts)?; )* );
		Ok(())
	}

	fn get_call_transfer(call: &RuntimeCall) -> Option<AccountCommitmentTransfer> {
		for_tuples!( #(
			if let Some(transfer) = Tuple::get_call_transfer(call) {
				return Some(transfer)
			}
		)* );
		None
	}

	fn reward_share(account: &AccountId) -> Permill {
		let mut share = Permill::one();
		for_tuples!( #( share = share.min(Tuple::reward_share(account)); )* );
		share
	}

	fn is_fully_committed(account: &AccountId) -> (bool, Weight) {
		let mut weight = Weight::zero();
		for_tuples!( #(
			let (eligible, lookup_weight) = Tuple::is_fully_committed(account);
			weight.saturating_accrue(lookup_weight);
			if eligible {
				return (true, weight)
			}
		)* );
		(false, weight)
	}

	fn on_referral_reward_paid(claimant: &AccountId, amount: Balance) -> DispatchResult {
		for_tuples!( #( Tuple::on_referral_reward_paid(claimant, amount)?; )* );
		Ok(())
	}

	fn non_wallet_balances(
		accounts: &[AccountId],
	) -> Result<AccountCommitmentBalances, DispatchError> {
		let mut balances = AccountCommitmentBalances::default();
		for_tuples!( #(
			let contribution = Tuple::non_wallet_balances(accounts)?;
			balances.microgons.ensure_add_assign(contribution.microgons)?;
			balances.micronots.ensure_add_assign(contribution.micronots)?;
		)* );
		Ok(balances)
	}

	fn exempt_wallet_balances(
		accounts: &[AccountId],
	) -> Result<AccountCommitmentBalances, DispatchError> {
		let mut balances = AccountCommitmentBalances::default();
		for_tuples!( #(
			let contribution = Tuple::exempt_wallet_balances(accounts)?;
			balances.microgons.ensure_add_assign(contribution.microgons)?;
			balances.micronots.ensure_add_assign(contribution.micronots)?;
		)* );
		Ok(balances)
	}

	fn ensure_principal_exit_allowed(
		accounts: &[AccountId],
	) -> Result<(), AccountCommitmentsError> {
		for_tuples!( #( Tuple::ensure_principal_exit_allowed(accounts)?; )* );
		Ok(())
	}
}

#[impl_trait_for_tuples::impl_for_tuples(0, 8)]
impl AccountCommitmentsProviderWeightInfo for Tuple {
	fn merge_account_records(accounts: u32) -> Weight {
		let mut weight = Weight::zero();
		for_tuples!( #( weight.saturating_accrue(Tuple::merge_account_records(accounts)); )* );
		weight
	}
	fn ensure_wallet_is_empty() -> Weight {
		let mut weight = Weight::zero();
		for_tuples!( #( weight.saturating_accrue(Tuple::ensure_wallet_is_empty()); )* );
		weight
	}

	fn ensure_wallets_can_leave(accounts: u32) -> Weight {
		let mut weight = Weight::zero();
		for_tuples!( #( weight.saturating_accrue(Tuple::ensure_wallets_can_leave(accounts)); )* );
		weight
	}
	fn on_accounts_unlinked(accounts: u32) -> Weight {
		let mut weight = Weight::zero();
		for_tuples!( #( weight.saturating_accrue(Tuple::on_accounts_unlinked(accounts)); )* );
		weight
	}

	fn reward_share() -> Weight {
		let mut weight = Weight::zero();
		for_tuples!( #( weight.saturating_accrue(Tuple::reward_share()); )* );
		weight
	}

	fn is_fully_committed() -> Weight {
		let mut weight = Weight::zero();
		for_tuples!( #( weight.saturating_accrue(Tuple::is_fully_committed()); )* );
		weight
	}

	fn on_referral_reward_paid() -> Weight {
		let mut weight = Weight::zero();
		for_tuples!( #( weight.saturating_accrue(Tuple::on_referral_reward_paid()); )* );
		weight
	}

	fn non_wallet_balances(accounts: u32) -> Weight {
		let mut weight = Weight::zero();
		for_tuples!( #( weight.saturating_accrue(Tuple::non_wallet_balances(accounts)); )* );
		weight
	}

	fn exempt_wallet_balances(accounts: u32) -> Weight {
		let mut weight = Weight::zero();
		for_tuples!( #( weight.saturating_accrue(Tuple::exempt_wallet_balances(accounts)); )* );
		weight
	}

	fn ensure_principal_exit_allowed(accounts: u32) -> Weight {
		let mut weight = Weight::zero();
		for_tuples!( #( weight.saturating_accrue(Tuple::ensure_principal_exit_allowed(accounts)); )* );
		weight
	}
}

pub trait OperationalAccountProvider<AccountId> {
	/// Distinct owner, vault and mining wallets of the account's operational group.
	/// A standalone wallet returns itself.
	fn linked_accounts(account: &AccountId) -> Vec<AccountId>
	where
		AccountId: Clone,
	{
		alloc::vec![account.clone()]
	}

	/// Activation grant the operator can still claim, in microgons. Claiming moves it into the
	/// wallet balance.
	fn unclaimed_activation_grant(_account: &AccountId) -> crate::Balance {
		0
	}

	/// Vault/default address of a linked group, or the standalone account itself.
	fn default_account(account: &AccountId) -> AccountId
	where
		AccountId: Clone,
	{
		account.clone()
	}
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

/// AccountSecurity owns the consent format and reconciliation used by operator registration.
pub trait OperationalRegistrationProvider<AccountId, RuntimeCall> {
	type Consent: polkadot_sdk::frame_support::Parameter + codec::MaxEncodedLen;
	fn registration_weight(consent: &Self::Consent) -> Weight;
	fn register_group(call: &RuntimeCall) -> DispatchResult;
	#[cfg(feature = "runtime-benchmarks")]
	fn benchmark_consent(default: &AccountId) -> Self::Consent;
}

impl<AccountId, RuntimeCall> OperationalRegistrationProvider<AccountId, RuntimeCall> for () {
	type Consent = ();
	fn registration_weight(_: &()) -> Weight {
		Weight::zero()
	}
	fn register_group(_: &RuntimeCall) -> DispatchResult {
		Ok(())
	}
	#[cfg(feature = "runtime-benchmarks")]
	fn benchmark_consent(_: &AccountId) {}
}

/// Cost of reconciling group state for the three accounts in an operational registration.
pub trait OperationalRegistrationHookWeightInfo {
	fn on_operational_registration() -> Weight;
}

impl OperationalRegistrationHookWeightInfo for () {
	fn on_operational_registration() -> Weight {
		Weight::zero()
	}
}

/// Reconciles group state during operational-account registration, before publishing the links.
pub trait OperationalRegistrationHook<AccountId> {
	type Weights: OperationalRegistrationHookWeightInfo;
	fn on_operational_registration(
		default_account: &AccountId,
		participants: &[AccountId],
	) -> DispatchResult;
}

impl<AccountId> OperationalRegistrationHook<AccountId> for () {
	type Weights = ();
	fn on_operational_registration(_: &AccountId, _: &[AccountId]) -> DispatchResult {
		Ok(())
	}
}

impl<A: OperationalRegistrationHookWeightInfo, B: OperationalRegistrationHookWeightInfo>
	OperationalRegistrationHookWeightInfo for (A, B)
{
	fn on_operational_registration() -> Weight {
		A::on_operational_registration().saturating_add(B::on_operational_registration())
	}
}

impl<
		AccountId,
		A: OperationalRegistrationHook<AccountId>,
		B: OperationalRegistrationHook<AccountId>,
	> OperationalRegistrationHook<AccountId> for (A, B)
{
	type Weights = (A::Weights, B::Weights);
	fn on_operational_registration(
		default_account: &AccountId,
		participants: &[AccountId],
	) -> DispatchResult {
		A::on_operational_registration(default_account, participants)?;
		B::on_operational_registration(default_account, participants)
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

/// Execution boundary used by native wrappers for an effective origin's call.
pub trait CallDispatcher<Call: Dispatchable> {
	fn dispatch(
		call: Call,
		origin: Call::RuntimeOrigin,
		bypass_filter: bool,
	) -> DispatchResultWithInfo<Call::PostInfo>;
	fn weight(call: &Call) -> Weight;
}

impl<Call> CallDispatcher<Call> for ()
where
	Call: Dispatchable<PostInfo = PostDispatchInfo>
		+ UnfilteredDispatchable<RuntimeOrigin = <Call as Dispatchable>::RuntimeOrigin>,
{
	fn dispatch(
		call: Call,
		origin: <Call as Dispatchable>::RuntimeOrigin,
		bypass_filter: bool,
	) -> DispatchResultWithInfo<Call::PostInfo> {
		if bypass_filter {
			call.dispatch_bypass_filter(origin)
		} else {
			call.dispatch(origin)
		}
	}

	fn weight(_: &Call) -> Weight {
		Weight::zero()
	}
}

pub trait LocalchainTransferObserverWeightInfo {
	fn on_transfer_in() -> Weight;
	fn on_requested() -> Weight;
	fn on_settled() -> Weight;
}

impl LocalchainTransferObserverWeightInfo for () {
	fn on_transfer_in() -> Weight {
		Weight::zero()
	}

	fn on_requested() -> Weight {
		Weight::zero()
	}

	fn on_settled() -> Weight {
		Weight::zero()
	}
}

/// Deliveries from Localchain and the lifecycle of mainchain-to-localchain transfers.
pub trait LocalchainTransferObserver<AccountId, Balance> {
	type Weights: LocalchainTransferObserverWeightInfo;

	/// The recipient received this many ARGON microgons from Localchain.
	fn on_transfer_in(_recipient: &AccountId, _amount: Balance) -> DispatchResult {
		Ok(())
	}

	fn on_requested(_id: TransferToLocalchainId) {}
	fn on_finalized(_id: TransferToLocalchainId) {}
	/// The request returned these ARGON microgons to its original sender.
	fn on_refunded(
		_id: TransferToLocalchainId,
		_recipient: &AccountId,
		_amount: Balance,
	) -> DispatchResult {
		Ok(())
	}
}

impl<AccountId, Balance> LocalchainTransferObserver<AccountId, Balance> for () {
	type Weights = ();
}

pub trait GatewayTransferObserverWeightInfo {
	fn on_transfer_in() -> Weight;
	fn on_transfer_out_requested() -> Weight;
	/// Consumes the stored reservation after destination-chain finalization.
	fn on_transfer_out_finalized() -> Weight;
	/// Restores the returned funds and their withdrawal approval.
	fn on_transfer_out_refunded() -> Weight;
}

impl GatewayTransferObserverWeightInfo for () {
	fn on_transfer_in() -> Weight {
		Weight::zero()
	}

	fn on_transfer_out_requested() -> Weight {
		Weight::zero()
	}

	fn on_transfer_out_finalized() -> Weight {
		Weight::zero()
	}

	fn on_transfer_out_refunded() -> Weight {
		Weight::zero()
	}
}

/// Inbound deliveries and the lifecycle of outbound requests for both gateway assets.
pub trait GatewayTransferObserver<AccountId, Balance> {
	type Weights: GatewayTransferObserverWeightInfo;

	/// Delivered to the local recipient, in microgons for ARGON or micronots for ARGONOT.
	/// Includes ARGON delivered from a swap.
	fn on_transfer_in(
		_recipient: &AccountId,
		_asset: crate::AssetKind,
		_amount: Balance,
	) -> DispatchResult {
		Ok(())
	}

	/// The gateway has stored the outbound request and its details can be read by ID.
	fn on_transfer_out_requested(_id: H256) {}

	/// The local request settled on its destination chain.
	fn on_transfer_out_finalized(_id: H256) {}
	/// The gateway returned the principal and tip to the local sender.
	fn on_transfer_out_refunded(
		_id: H256,
		_recipient: &AccountId,
		_asset: crate::AssetKind,
		_amount: Balance,
	) -> DispatchResult {
		Ok(())
	}
}

impl<AccountId, Balance> GatewayTransferObserver<AccountId, Balance> for () {
	type Weights = ();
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

	/// Wallet and amount in microgons, while the transfer still awaits confirmation or refund.
	fn pending_transfer_to_localchain(_id: TransferToLocalchainId) -> Option<(AccountId, Balance)> {
		None
	}

	fn is_valid_transfer_to_localchain(
		notary_id: NotaryId,
		transfer_to_localchain_id: TransferToLocalchainId,
		account_id: &AccountId,
		microgons: Balance,
		for_notebook_tick: Tick,
	) -> bool;
}

impl<AccountId, Balance> ChainTransferLookup<AccountId, Balance> for () {
	type Weights = ();

	fn is_valid_transfer_to_localchain(
		_: NotaryId,
		_: TransferToLocalchainId,
		_: &AccountId,
		_: Balance,
		_: Tick,
	) -> bool {
		false
	}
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

/// A seat's rewards account and accepted ARGON bid in microgons.
pub type MiningSeatBid<AccountId> = (AccountId, Balance);

pub trait BlockRewardAccountsProvider<AccountId: FullCodec> {
	type Weights: BlockRewardAccountsProviderWeightInfo;

	fn get_block_rewards_account(author: &AccountId) -> Option<(AccountId, FrameId)>;
	/// Returns mint reward accounts
	fn get_mint_rewards_accounts() -> Vec<(AccountId, FrameId)>;
	/// Maximum seats returned by `get_mint_rewards_accounts`, including the retiring cohort.
	fn max_mint_rewards_accounts() -> u32 {
		0
	}
	/// Seat counts by cohort for the completed frame, excluding the newly activated cohort.
	fn get_mint_rewards_cohorts() -> Vec<(FrameId, u32)> {
		let mut cohorts = BTreeMap::new();
		for (_, frame) in Self::get_mint_rewards_accounts() {
			*cohorts.entry(frame).or_insert(0) += 1;
		}
		cohorts.into_iter().collect()
	}
	/// Retired and activated rewards accounts with each seat's accepted ARGON bid, in microgons.
	fn get_mining_seat_changes() -> (Vec<MiningSeatBid<AccountId>>, Vec<MiningSeatBid<AccountId>>) {
		(Vec::new(), Vec::new())
	}
	/// Upper bound on incoming plus outgoing seats at one frame boundary.
	fn max_mining_seat_changes() -> u32 {
		0
	}
	/// Canonical active rewards accounts and accepted bids, once per seat, for upgrade
	/// initialization.
	fn get_active_mining_bids() -> Vec<MiningSeatBid<AccountId>> {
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

#[impl_trait_for_tuples::impl_for_tuples(0, 9)]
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
