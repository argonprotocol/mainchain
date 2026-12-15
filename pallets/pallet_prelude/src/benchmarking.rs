use frame_support::traits::{
	fungible::{Balanced, Credit},
	tokens::{Balance as TokenBalance, Imbalance},
};
mod bitcoin_fissions;
mod treasury_positions;
mod treasury_rewards;
pub use bitcoin_fissions::{
	set_benchmark_lock_fission_guarantees, BenchmarkBitcoinFissionsProvider,
};
pub use treasury_positions::{
	reset_benchmark_treasury_positions, BenchmarkTreasuryPositionProvider,
	BenchmarkVaultEarningsProvider,
};
pub use treasury_rewards::BenchmarkTreasuryRewardProvider;

use crate::*;
use alloc::{
	collections::{BTreeMap, BTreeSet},
	vec,
	vec::Vec,
};
use argon_primitives::{
	bitcoin::{
		BitcoinCosignScriptPubkey, BitcoinHeight, BitcoinLockId, BitcoinNetwork, BitcoinXPub,
		CompressedBitcoinPubkey, Satoshis, UtxoRef,
	},
	block_seal::{FrameId, MiningAuthority},
	digests::{
		BlockVoteDigest, NotebookDigest, AUTHOR_DIGEST_ID, BLOCK_VOTES_DIGEST_ID,
		NOTEBOOKS_DIGEST_ID, TICK_DIGEST_ID,
	},
	notary::{NotaryProvider, NotarySignature},
	providers::{
		AuthorityProvider, BitcoinUtxoTracker, BlockRewardAccountsProvider, BlockSealerInfo,
		BlockSealerProvider, MiningFrameProvider, MiningFrameTransitionProvider, NotebookProvider,
		OperationalRewardsPayer, OperationalRewardsProvider,
	},
	tick::{Tick, TickDigest, Ticker},
	vault::{
		BitcoinLockFunding, BitcoinVaultProvider, CosignRequest, CosignerGuarantee,
		LostBitcoinCompensation, RegistrationVaultData, ReserveSecuritizationRequest,
		TreasuryVaultProvider, Vault, VaultError, VaultParticipationCapacity, VaultSecuritization,
		VaultTreasuryFrameEarnings,
	},
	ArgonCPI, CrosschainGatewayProvider, GatewayState, NotaryId, NotebookNumber, NotebookSecret,
	OperationalRewardPayout, PriceProvider, SourceChain, VaultId, VotingSchedule,
};
use codec::{Decode, Encode, FullCodec, HasCompact};
use core::{iter::Sum, marker::PhantomData};
use frame_benchmarking::account;

const ACCOUNT_SECURITY_WALLET_COUNT: &[u8] = b":benchmark:account-security-wallet-count";
const ACCOUNT_COMMITMENT_ELIGIBILITY: &[u8] = b":benchmark:account-commitment-eligibility";

pub fn set_benchmark_account_commitment_eligibility(eligible: bool) {
	frame_support::storage::unhashed::put(ACCOUNT_COMMITMENT_ELIGIBILITY, &eligible);
	frame_benchmarking::benchmarking::add_to_whitelist(
		ACCOUNT_COMMITMENT_ELIGIBILITY.to_vec().into(),
	);
}

pub fn benchmark_account_commitment_eligibility() -> Option<bool> {
	frame_support::storage::unhashed::get(ACCOUNT_COMMITMENT_ELIGIBILITY)
}

pub struct BenchmarkAccountCommitmentsProvider;
impl<AccountId, Call> argon_primitives::AccountCommitmentsProvider<AccountId, Call>
	for BenchmarkAccountCommitmentsProvider
{
	type Weights = ();

	fn is_fully_committed(_: &AccountId) -> (bool, Weight) {
		(benchmark_account_commitment_eligibility().unwrap_or(false), Weight::zero())
	}
}

pub fn set_benchmark_account_security_wallet_count(count: u32) {
	frame_support::storage::unhashed::put(ACCOUNT_SECURITY_WALLET_COUNT, &count);
	frame_benchmarking::benchmarking::add_to_whitelist(
		ACCOUNT_SECURITY_WALLET_COUNT.to_vec().into(),
	);
}

pub fn benchmark_account_security_wallets<AccountId: Clone + Decode>(
	default: &AccountId,
) -> Option<Vec<AccountId>> {
	let count = frame_support::storage::unhashed::get::<u32>(ACCOUNT_SECURITY_WALLET_COUNT)?;
	let mut wallets = vec![default.clone()];
	wallets.extend((1..count).map(|i| account("commitment-linked", i, 0)));
	Some(wallets)
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct BenchmarkNotebookProviderCallCounters {
	pub notebooks_in_block: u32,
	pub vote_eligible_notebook_count: u32,
	pub eligible_notebooks_for_vote: u32,
	pub get_eligible_tick_votes_root: u32,
	pub is_notary_locked_at_tick: u32,
}

#[derive(Clone, Default)]
pub struct BenchmarkNotebookProviderState {
	pub notebooks_in_block: Vec<(NotaryId, NotebookNumber, Tick)>,
	pub notebooks_by_tick: BTreeMap<Tick, Vec<(NotaryId, NotebookNumber, Option<NotebookSecret>)>>,
	pub eligible_vote_roots: BTreeMap<(NotaryId, Tick), (H256, NotebookNumber)>,
	pub notary_locked_from_tick: BTreeMap<NotaryId, Tick>,
	pub call_counters: BenchmarkNotebookProviderCallCounters,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct BenchmarkOperationalAccountsProviderCallCounters {
	pub get_registration_vault_data: u32,
	pub get_account_fission_liquidity: u32,
	pub is_eligible: u32,
	pub has_active_rewards_account_seat: u32,
	pub has_vault_bond_participation: u32,
	pub active_vault_bond_amount: u32,
	pub active_account_vault_bond_amount: u32,
	pub is_crosschain_activated: u32,
	pub account_uniswap_argon_transfers_in_amount: u32,
	pub account_became_operational: u32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BenchmarkOperationalAccountsProviderState {
	pub vault_registration_data: Option<RegistrationVaultData<u128>>,
	pub account_bitcoin_amount: u128,
	pub is_eligible: bool,
	pub has_active_rewards_account_seat: bool,
	pub active_account_vault_bond_amount: u128,
	pub is_crosschain_activated: bool,
	pub account_uniswap_argon_transfers_in_amount: u128,
	pub call_counters: BenchmarkOperationalAccountsProviderCallCounters,
}

impl Default for BenchmarkOperationalAccountsProviderState {
	fn default() -> Self {
		Self {
			vault_registration_data: None,
			account_bitcoin_amount: 0,
			is_eligible: true,
			has_active_rewards_account_seat: false,
			active_account_vault_bond_amount: 0,
			is_crosschain_activated: false,
			account_uniswap_argon_transfers_in_amount: 0,
			call_counters: Default::default(),
		}
	}
}

#[derive(Clone, Encode, Decode, PartialEq)]
pub struct BenchmarkOperationalRewardsProviderState<AccountId, Balance>
where
	AccountId: Codec,
	Balance: Codec + Copy,
{
	pub pending_rewards: Vec<OperationalRewardPayout<AccountId, Balance>>,
	pub paid_rewards: Vec<OperationalRewardPayout<AccountId, Balance>>,
	pub max_pending_rewards: u32,
}

impl<AccountId, Balance> Default for BenchmarkOperationalRewardsProviderState<AccountId, Balance>
where
	AccountId: Codec,
	Balance: Codec + Copy,
{
	fn default() -> Self {
		Self { pending_rewards: Vec::new(), paid_rewards: Vec::new(), max_pending_rewards: 0 }
	}
}

pub fn set_all_digests<T, VerifyError>(
	author: T::AccountId,
	tick: Tick,
	block_vote: BlockVoteDigest,
	notebooks: NotebookDigest<VerifyError>,
) where
	T: frame_system::Config,
	T::AccountId: Codec,
	VerifyError: Codec + MaxEncodedLen,
{
	let digest = frame_system::Pallet::<T>::digest();
	let has_author = digest
		.logs
		.iter()
		.any(|entry| matches!(entry, DigestItem::PreRuntime(id, _) if *id == AUTHOR_DIGEST_ID));
	let has_tick = digest
		.logs
		.iter()
		.any(|entry| matches!(entry, DigestItem::PreRuntime(id, _) if *id == TICK_DIGEST_ID));
	let has_votes = digest.logs.iter().any(
		|entry| matches!(entry, DigestItem::PreRuntime(id, _) if *id == BLOCK_VOTES_DIGEST_ID),
	);
	let has_notebooks = digest
		.logs
		.iter()
		.any(|entry| matches!(entry, DigestItem::PreRuntime(id, _) if *id == NOTEBOOKS_DIGEST_ID));

	if !has_author {
		frame_system::Pallet::<T>::deposit_log(DigestItem::PreRuntime(
			AUTHOR_DIGEST_ID,
			author.encode(),
		));
	}
	if !has_tick {
		frame_system::Pallet::<T>::deposit_log(DigestItem::PreRuntime(
			TICK_DIGEST_ID,
			TickDigest(tick).encode(),
		));
	}
	if !has_votes {
		frame_system::Pallet::<T>::deposit_log(DigestItem::PreRuntime(
			BLOCK_VOTES_DIGEST_ID,
			block_vote.encode(),
		));
	}
	if !has_notebooks {
		frame_system::Pallet::<T>::deposit_log(DigestItem::PreRuntime(
			NOTEBOOKS_DIGEST_ID,
			notebooks.encode(),
		));
	}
}

pub struct BenchmarkNotaryProvider;
impl<B: BlockT, AccountId: Decode> NotaryProvider<B, AccountId> for BenchmarkNotaryProvider {
	type Weights = ();

	fn verify_signature(
		_notary_id: NotaryId,
		_at_tick: Tick,
		_message: &H256,
		_signature: &NotarySignature,
	) -> bool {
		// RFC 8032 test vector #1 (empty message): real ed25519 verify cost without runtime state
		// dependencies.
		let public = polkadot_sdk::sp_core::ed25519::Public::from_raw([
			0xd7, 0x5a, 0x98, 0x01, 0x82, 0xb1, 0x0a, 0xb7, 0xd5, 0x4b, 0xfe, 0xd3, 0xc9, 0x64,
			0x07, 0x3a, 0x0e, 0xe1, 0x72, 0xf3, 0xda, 0xa6, 0x23, 0x25, 0xaf, 0x02, 0x1a, 0x68,
			0xf7, 0x07, 0x51, 0x1a,
		]);
		let signature = NotarySignature::from_raw([
			0xe5, 0x56, 0x43, 0x00, 0xc3, 0x60, 0xac, 0x72, 0x90, 0x86, 0xe2, 0xcc, 0x80, 0x6e,
			0x82, 0x8a, 0x84, 0x87, 0x7f, 0x1e, 0xb8, 0xe5, 0xd9, 0x74, 0xd8, 0x73, 0xe0, 0x65,
			0x22, 0x49, 0x01, 0x55, 0x5f, 0xb8, 0x82, 0x15, 0x90, 0xa3, 0x3b, 0xac, 0xc6, 0x1e,
			0x39, 0x70, 0x1c, 0xf9, 0xb4, 0x6b, 0xd2, 0x5b, 0xf5, 0xf0, 0x59, 0x5b, 0xbe, 0x24,
			0x65, 0x51, 0x41, 0x43, 0x8e, 0x7a, 0x10, 0x0b,
		]);
		polkadot_sdk::sp_io::crypto::ed25519_verify(&signature, &[], &public)
	}

	fn active_notaries() -> Vec<NotaryId> {
		vec![1]
	}

	fn notary_operator_account_id(_notary_id: NotaryId) -> Option<AccountId> {
		let bytes = [0u8; 32];
		AccountId::decode(&mut &bytes[..]).ok()
	}
}

fn benchmark_authority_account_id<AccountId: Decode>() -> AccountId {
	let bytes = [1u8; 32];
	AccountId::decode(&mut &bytes[..]).expect("benchmark authority account id must decode")
}

fn benchmark_voter_account_id<AccountId: Decode>() -> AccountId {
	let bytes = [3u8; 32];
	AccountId::decode(&mut &bytes[..]).expect("benchmark voter account id must decode")
}

fn benchmark_authority_id<AuthorityId: Decode>() -> AuthorityId {
	let bytes = [2u8; 32];
	AuthorityId::decode(&mut &bytes[..]).expect("benchmark authority id must decode")
}

pub struct BenchmarkAuthorityProvider<T, AuthorityId>(PhantomData<(T, AuthorityId)>);
impl<T, AuthorityId> AuthorityProvider<AuthorityId, T::Block, T::AccountId>
	for BenchmarkAuthorityProvider<T, AuthorityId>
where
	T: frame_system::Config,
	T::AccountId: Decode + PartialEq,
	AuthorityId: Decode + PartialEq,
{
	fn authority_count() -> u32 {
		1
	}

	fn get_authority(author: T::AccountId) -> Option<AuthorityId> {
		if author == benchmark_authority_account_id::<T::AccountId>() {
			Some(benchmark_authority_id::<AuthorityId>())
		} else {
			None
		}
	}

	fn get_winning_managed_authority(
		seal_proof: U256,
		signing_key: Option<AuthorityId>,
		best_miner_nonce_score: Option<U256>,
	) -> Option<(MiningAuthority<AuthorityId, T::AccountId>, U256, Permill)> {
		let authority_id = benchmark_authority_id::<AuthorityId>();
		if let Some(expected_authority) = signing_key &&
			expected_authority != authority_id
		{
			return None;
		}
		let score = seal_proof;
		if let Some(best_score) = best_miner_nonce_score &&
			best_score <= score
		{
			return None;
		}
		Some((
			MiningAuthority {
				authority_index: (1, 0),
				authority_id,
				account_id: benchmark_authority_account_id::<T::AccountId>(),
			},
			score,
			Permill::zero(),
		))
	}

	fn get_authority_score(
		seal_proof: U256,
		authority_id: &AuthorityId,
		account: &T::AccountId,
		_ref_block_number: NumberFor<T::Block>,
	) -> Option<U256> {
		if *authority_id == benchmark_authority_id::<AuthorityId>() &&
			*account == benchmark_authority_account_id::<T::AccountId>()
		{
			Some(seal_proof)
		} else {
			None
		}
	}
}

fn notebook_entries_from_digests<T: frame_system::Config>() -> Vec<(NotaryId, NotebookNumber, Tick)>
{
	let digest = frame_system::Pallet::<T>::digest();
	for entry in digest.logs.iter() {
		if let DigestItem::PreRuntime(id, data) = entry &&
			*id == NOTEBOOKS_DIGEST_ID &&
			let Ok(notebook_digest) = NotebookDigest::<()>::decode(&mut &data[..])
		{
			return notebook_digest
				.notebooks
				.into_inner()
				.into_iter()
				.map(|notebook| (notebook.notary_id, notebook.notebook_number, notebook.tick))
				.collect();
		}
	}
	Vec::new()
}

pub struct BenchmarkNotebookProvider<T>(PhantomData<T>);
impl<T: frame_system::Config> NotebookProvider for BenchmarkNotebookProvider<T> {
	type Weights = ();

	fn get_eligible_tick_votes_root(
		notary_id: NotaryId,
		tick: Tick,
	) -> Option<(H256, NotebookNumber)> {
		let mut state = benchmark_notebook_provider_state();
		state.call_counters.get_eligible_tick_votes_root =
			state.call_counters.get_eligible_tick_votes_root.saturating_add(1);
		let mut result = state.eligible_vote_roots.get(&(notary_id, tick)).copied();
		if result.is_none() {
			result = notebook_entries_from_digests::<T>()
				.into_iter()
				.find(|(digest_notary_id, _, digest_tick)| {
					*digest_notary_id == notary_id && *digest_tick == tick
				})
				.map(|(_, notebook_number, _)| {
					(synthetic_benchmark_votes_root(notary_id, tick), notebook_number)
				});
		}
		set_benchmark_notebook_provider_state(state);
		result
	}

	fn notebooks_in_block() -> Vec<(NotaryId, NotebookNumber, Tick)> {
		let mut state = benchmark_notebook_provider_state();
		state.call_counters.notebooks_in_block =
			state.call_counters.notebooks_in_block.saturating_add(1);
		let notebooks = if state.notebooks_in_block.is_empty() {
			notebook_entries_from_digests::<T>()
		} else {
			state.notebooks_in_block.clone()
		};
		set_benchmark_notebook_provider_state(state);
		notebooks
	}

	fn vote_eligible_notebook_count(voting_schedule: &VotingSchedule) -> u32 {
		let mut state = benchmark_notebook_provider_state();
		state.call_counters.vote_eligible_notebook_count =
			state.call_counters.vote_eligible_notebook_count.saturating_add(1);
		let notebook_tick = voting_schedule.notebook_tick();
		let count = if state.notebooks_by_tick.contains_key(&notebook_tick) {
			state
				.notebooks_by_tick
				.get(&notebook_tick)
				.map(|entries| entries.len() as u32)
				.unwrap_or_default()
		} else {
			notebook_entries_from_digests::<T>()
				.into_iter()
				.filter(|(_, _, tick)| *tick == notebook_tick)
				.count() as u32
		};
		set_benchmark_notebook_provider_state(state);
		count
	}

	fn eligible_notebooks_for_vote(
		voting_schedule: &VotingSchedule,
	) -> Vec<(NotaryId, NotebookNumber, Option<NotebookSecret>)> {
		let mut state = benchmark_notebook_provider_state();
		state.call_counters.eligible_notebooks_for_vote =
			state.call_counters.eligible_notebooks_for_vote.saturating_add(1);
		let notebook_tick = voting_schedule.notebook_tick();
		let notebooks = if let Some(notebooks) = state.notebooks_by_tick.get(&notebook_tick) {
			notebooks.clone()
		} else {
			notebook_entries_from_digests::<T>()
				.into_iter()
				.filter(|(_, _, tick)| *tick == notebook_tick)
				.map(|(notary_id, notebook_number, _)| {
					(notary_id, notebook_number, Some(synthetic_benchmark_parent_secret(notary_id)))
				})
				.collect()
		};
		set_benchmark_notebook_provider_state(state);
		notebooks
	}

	fn is_notary_locked_at_tick(notary_id: NotaryId, tick: Tick) -> bool {
		let mut state = benchmark_notebook_provider_state();
		state.call_counters.is_notary_locked_at_tick =
			state.call_counters.is_notary_locked_at_tick.saturating_add(1);
		let is_locked = state
			.notary_locked_from_tick
			.get(&notary_id)
			.map(|locked_from_tick| *locked_from_tick <= tick)
			.unwrap_or(false);
		set_benchmark_notebook_provider_state(state);
		is_locked
	}
}

pub struct BenchmarkCrosschainGatewayProvider<Balance>(PhantomData<Balance>);
impl<Balance: Default> CrosschainGatewayProvider<Balance>
	for BenchmarkCrosschainGatewayProvider<Balance>
{
	type Weights = ();
	fn last_state_by_chain(_source_chain: SourceChain) -> Option<GatewayState<Balance>> {
		Some(GatewayState { last_synced_source_block_time: Some(100_000), ..Default::default() })
	}
}

pub struct BenchmarkTickProvider;

impl<B: BlockT> argon_primitives::TickProvider<B> for BenchmarkTickProvider {
	type Weights = ();

	fn previous_tick() -> Tick {
		14
	}

	fn current_tick() -> Tick {
		15
	}

	fn elapsed_ticks() -> Tick {
		10
	}

	fn voting_schedule() -> VotingSchedule {
		VotingSchedule::from_runtime_current_tick(
			<Self as argon_primitives::TickProvider<B>>::current_tick(),
		)
	}

	fn ticker() -> Ticker {
		Ticker::new(1000, 10)
	}

	fn blocks_at_tick(_tick: Tick) -> Vec<B::Hash> {
		Vec::new()
	}
}

pub struct BenchmarkBlockSealerProvider<AccountId>(PhantomData<AccountId>);
impl<AccountId: FullCodec> BlockSealerProvider<AccountId>
	for BenchmarkBlockSealerProvider<AccountId>
{
	type Weights = ();

	fn get_sealer_info() -> BlockSealerInfo<AccountId> {
		BlockSealerInfo {
			block_author_account_id: benchmark_authority_account_id::<AccountId>(),
			block_vote_rewards_account: Some(benchmark_voter_account_id::<AccountId>()),
			block_seal_authority: None,
		}
	}

	fn is_block_vote_seal() -> bool {
		false
	}
}

pub struct BenchmarkBlockRewardAccountsProvider<AccountId>(PhantomData<AccountId>);
impl<AccountId: FullCodec> BlockRewardAccountsProvider<AccountId>
	for BenchmarkBlockRewardAccountsProvider<AccountId>
{
	type Weights = ();

	fn get_block_rewards_account(_author: &AccountId) -> Option<(AccountId, FrameId)> {
		None
	}

	fn get_mint_rewards_accounts() -> Vec<(AccountId, FrameId)> {
		let state = benchmark_mining_clock();
		let starting_frame_id = state.current_frame_id.saturating_sub(1);
		(0..benchmark_block_reward_accounts_count())
			.map(|index| (account("mint-miner", index, 0), starting_frame_id))
			.collect()
	}

	fn get_mint_rewards_cohorts() -> Vec<(FrameId, u32)> {
		let last = benchmark_mining_clock().current_frame_id.saturating_sub(1);
		(last.saturating_sub(9).max(1)..=last)
			.map(|frame| (frame, benchmark_block_reward_accounts_count()))
			.collect()
	}
	fn get_mining_seat_changes() -> (Vec<(AccountId, Balance)>, Vec<(AccountId, Balance)>) {
		let accounts: Vec<_> = Self::get_mint_rewards_accounts()
			.into_iter()
			.map(|(account, _)| (account, 0))
			.collect();
		let activated = Self::get_mint_rewards_accounts()
			.into_iter()
			.map(|(account, _)| (account, 0))
			.collect();
		(accounts, activated)
	}

	fn is_compute_block_eligible_for_rewards() -> bool {
		true
	}
}

pub fn set_benchmark_block_reward_accounts_count(count: u32) {
	block_reward_accounts_count_backend::set(count);
}

pub fn benchmark_block_reward_accounts_count() -> u32 {
	block_reward_accounts_count_backend::get()
}

pub fn set_benchmark_notebook_provider_state(state: BenchmarkNotebookProviderState) {
	state_backend::set(state);
}

pub fn reset_benchmark_notebook_provider_state() {
	state_backend::reset();
}

pub fn benchmark_notebook_provider_state() -> BenchmarkNotebookProviderState {
	state_backend::get()
}

pub fn benchmark_notebook_provider_call_counters() -> BenchmarkNotebookProviderCallCounters {
	benchmark_notebook_provider_state().call_counters
}

pub fn reset_benchmark_notebook_provider_call_counters() {
	let mut state = benchmark_notebook_provider_state();
	state.call_counters = BenchmarkNotebookProviderCallCounters::default();
	set_benchmark_notebook_provider_state(state);
}

pub fn set_benchmark_operational_accounts_provider_state(
	state: BenchmarkOperationalAccountsProviderState,
) {
	operational_accounts_state_backend::set(state);
}

pub fn reset_benchmark_operational_accounts_provider_state() {
	operational_accounts_state_backend::reset();
}

pub fn benchmark_operational_accounts_provider_state() -> BenchmarkOperationalAccountsProviderState
{
	operational_accounts_state_backend::get()
}

pub fn benchmark_operational_accounts_provider_call_counters(
) -> BenchmarkOperationalAccountsProviderCallCounters {
	benchmark_operational_accounts_provider_state().call_counters
}

pub fn reset_benchmark_operational_accounts_provider_call_counters() {
	let mut state = benchmark_operational_accounts_provider_state();
	state.call_counters = BenchmarkOperationalAccountsProviderCallCounters::default();
	set_benchmark_operational_accounts_provider_state(state);
}

pub fn set_benchmark_operational_rewards_provider_state<AccountId, Balance>(
	state: BenchmarkOperationalRewardsProviderState<AccountId, Balance>,
) where
	AccountId: Codec,
	Balance: Codec + Copy,
{
	operational_rewards_provider_state_backend::set(state.encode());
}

pub fn reset_benchmark_operational_rewards_provider_state() {
	operational_rewards_provider_state_backend::reset();
}

pub fn benchmark_operational_rewards_provider_state<AccountId, Balance>(
) -> BenchmarkOperationalRewardsProviderState<AccountId, Balance>
where
	AccountId: Codec,
	Balance: Codec + Copy,
{
	decode_benchmark_state(operational_rewards_provider_state_backend::get())
}

fn mutate_benchmark_operational_rewards_provider_state<AccountId, Balance, ResultT>(
	f: impl FnOnce(&mut BenchmarkOperationalRewardsProviderState<AccountId, Balance>) -> ResultT,
) -> ResultT
where
	AccountId: Codec + Clone + PartialEq,
	Balance: Codec + Copy + Ord,
{
	let mut state = benchmark_operational_rewards_provider_state::<AccountId, Balance>();
	let result = f(&mut state);
	set_benchmark_operational_rewards_provider_state(state);
	result
}

pub struct BenchmarkOperationalRewardsProvider<AccountId, Balance, MaxPendingRewards = ConstU32<0>>(
	PhantomData<(AccountId, Balance, MaxPendingRewards)>,
);

impl<AccountId, Balance, MaxPendingRewards> OperationalRewardsProvider<AccountId, Balance>
	for BenchmarkOperationalRewardsProvider<AccountId, Balance, MaxPendingRewards>
where
	AccountId: FullCodec + Clone + PartialEq,
	Balance: FullCodec + Copy + Ord,
	MaxPendingRewards: Get<u32>,
{
	type Weights = ();

	fn pending_rewards() -> Vec<OperationalRewardPayout<AccountId, Balance>> {
		benchmark_operational_rewards_provider_state::<AccountId, Balance>().pending_rewards
	}

	fn max_pending_rewards() -> u32 {
		let configured_max = benchmark_operational_rewards_provider_state::<AccountId, Balance>()
			.max_pending_rewards;
		if configured_max > 0 {
			configured_max
		} else {
			MaxPendingRewards::get()
		}
	}

	fn mark_reward_paid(
		reward: &OperationalRewardPayout<AccountId, Balance>,
		amount_paid: Balance,
	) {
		mutate_benchmark_operational_rewards_provider_state::<AccountId, Balance, _>(|state| {
			let Some(index) = state.pending_rewards.iter().position(|entry| entry == reward) else {
				return;
			};
			let mut paid_reward = state.pending_rewards.remove(index);
			paid_reward.amount = paid_reward.amount.min(amount_paid);
			state.paid_rewards.push(paid_reward);
		});
	}
}

pub struct BenchmarkOperationalRewardsPayer;

impl<AccountId, Balance> OperationalRewardsPayer<AccountId, Balance>
	for BenchmarkOperationalRewardsPayer
where
	AccountId: FullCodec,
	Balance: FullCodec,
{
	type Weights = ();

	fn claim_reward(_account_id: &AccountId, _amount: Balance) -> DispatchResult {
		Ok(())
	}
}

pub fn synthetic_benchmark_votes_root(notary_id: NotaryId, tick: Tick) -> H256 {
	let mut bytes = [0u8; 32];
	bytes[..4].copy_from_slice(&notary_id.to_be_bytes());
	let tick_bytes = tick.to_be_bytes();
	bytes[4..(4 + tick_bytes.len())].copy_from_slice(&tick_bytes);
	H256::from(bytes)
}

pub fn synthetic_benchmark_parent_secret(notary_id: NotaryId) -> NotebookSecret {
	H256::repeat_byte((notary_id % 251) as u8 + 1)
}

#[cfg(feature = "std")]
mod state_backend {
	use super::*;
	use frame_support::parameter_types;
	parameter_types! {
		pub static BenchmarkNotebookProviderStateHolder: BenchmarkNotebookProviderState =
			BenchmarkNotebookProviderState::default();
	}

	pub(super) fn set(state: BenchmarkNotebookProviderState) {
		BenchmarkNotebookProviderStateHolder::set(state);
	}

	pub(super) fn reset() {
		BenchmarkNotebookProviderStateHolder::reset();
	}

	pub(super) fn get() -> BenchmarkNotebookProviderState {
		BenchmarkNotebookProviderStateHolder::get()
	}
}

#[cfg(feature = "std")]
mod operational_accounts_state_backend {
	use super::*;
	use frame_support::parameter_types;

	parameter_types! {
		pub static BenchmarkOperationalAccountsProviderStateHolder:
			BenchmarkOperationalAccountsProviderState =
				BenchmarkOperationalAccountsProviderState::default();
	}

	pub(super) fn set(state: BenchmarkOperationalAccountsProviderState) {
		BenchmarkOperationalAccountsProviderStateHolder::set(state);
	}

	pub(super) fn reset() {
		BenchmarkOperationalAccountsProviderStateHolder::reset();
	}

	pub(super) fn get() -> BenchmarkOperationalAccountsProviderState {
		BenchmarkOperationalAccountsProviderStateHolder::get()
	}
}

#[cfg(feature = "std")]
mod operational_rewards_provider_state_backend {
	use super::*;
	use frame_support::parameter_types;

	parameter_types! {
		pub static BenchmarkOperationalRewardsProviderStateHolder: Vec<u8> = Vec::new();
	}

	pub(super) fn set(state: Vec<u8>) {
		BenchmarkOperationalRewardsProviderStateHolder::set(state);
	}

	pub(super) fn reset() {
		BenchmarkOperationalRewardsProviderStateHolder::reset();
	}

	pub(super) fn get() -> Vec<u8> {
		BenchmarkOperationalRewardsProviderStateHolder::get()
	}
}

#[cfg(feature = "std")]
mod block_reward_accounts_count_backend {
	use super::*;
	use frame_support::parameter_types;

	parameter_types! {
		pub static BenchmarkBlockRewardAccountsCountHolder: u32 = 0;
	}

	pub(super) fn set(count: u32) {
		BenchmarkBlockRewardAccountsCountHolder::set(count);
	}

	pub(super) fn get() -> u32 {
		BenchmarkBlockRewardAccountsCountHolder::get()
	}
}

#[cfg(not(feature = "std"))]
mod state_backend {
	use super::*;
	use core::cell::UnsafeCell;

	// Runtime-benchmarks-only in-memory state for WASM execution (no `std`, so no
	// `parameter_types! { static ... }`/`thread_local!`). This is never enabled in production
	// runtime builds.
	struct BenchmarkStateCell(UnsafeCell<Option<BenchmarkNotebookProviderState>>);
	unsafe impl Sync for BenchmarkStateCell {}

	static BENCHMARK_NOTEBOOK_PROVIDER_STATE: BenchmarkStateCell =
		BenchmarkStateCell(UnsafeCell::new(None));

	pub(super) fn set(state: BenchmarkNotebookProviderState) {
		unsafe {
			*BENCHMARK_NOTEBOOK_PROVIDER_STATE.0.get() = Some(state);
		}
	}

	pub(super) fn reset() {
		set(BenchmarkNotebookProviderState::default());
	}

	pub(super) fn get() -> BenchmarkNotebookProviderState {
		unsafe { (*BENCHMARK_NOTEBOOK_PROVIDER_STATE.0.get()).clone().unwrap_or_default() }
	}
}

#[cfg(not(feature = "std"))]
mod operational_accounts_state_backend {
	use super::*;
	use core::cell::UnsafeCell;

	struct BenchmarkStateCell(UnsafeCell<Option<BenchmarkOperationalAccountsProviderState>>);
	unsafe impl Sync for BenchmarkStateCell {}

	static BENCHMARK_OPERATIONAL_ACCOUNTS_PROVIDER_STATE: BenchmarkStateCell =
		BenchmarkStateCell(UnsafeCell::new(None));

	pub(super) fn set(state: BenchmarkOperationalAccountsProviderState) {
		unsafe {
			*BENCHMARK_OPERATIONAL_ACCOUNTS_PROVIDER_STATE.0.get() = Some(state);
		}
	}

	pub(super) fn reset() {
		set(BenchmarkOperationalAccountsProviderState::default());
	}

	pub(super) fn get() -> BenchmarkOperationalAccountsProviderState {
		unsafe {
			(*BENCHMARK_OPERATIONAL_ACCOUNTS_PROVIDER_STATE.0.get())
				.clone()
				.unwrap_or_default()
		}
	}
}

#[cfg(not(feature = "std"))]
mod block_reward_accounts_count_backend {
	use core::cell::UnsafeCell;

	struct BenchmarkStateCell(UnsafeCell<u32>);
	unsafe impl Sync for BenchmarkStateCell {}

	static BENCHMARK_BLOCK_REWARD_ACCOUNTS_COUNT: BenchmarkStateCell =
		BenchmarkStateCell(UnsafeCell::new(0));

	pub(super) fn set(count: u32) {
		unsafe {
			*BENCHMARK_BLOCK_REWARD_ACCOUNTS_COUNT.0.get() = count;
		}
	}

	pub(super) fn get() -> u32 {
		unsafe { *BENCHMARK_BLOCK_REWARD_ACCOUNTS_COUNT.0.get() }
	}
}

#[cfg(not(feature = "std"))]
mod operational_rewards_provider_state_backend {
	use super::*;
	use core::cell::UnsafeCell;

	struct BenchmarkStateCell(UnsafeCell<Option<Vec<u8>>>);
	unsafe impl Sync for BenchmarkStateCell {}

	static BENCHMARK_OPERATIONAL_REWARDS_PROVIDER_STATE: BenchmarkStateCell =
		BenchmarkStateCell(UnsafeCell::new(None));

	pub(super) fn set(state: Vec<u8>) {
		unsafe {
			*BENCHMARK_OPERATIONAL_REWARDS_PROVIDER_STATE.0.get() = Some(state);
		}
	}

	pub(super) fn reset() {
		unsafe {
			*BENCHMARK_OPERATIONAL_REWARDS_PROVIDER_STATE.0.get() = None;
		}
	}

	pub(super) fn get() -> Vec<u8> {
		unsafe {
			(*BENCHMARK_OPERATIONAL_REWARDS_PROVIDER_STATE.0.get())
				.clone()
				.unwrap_or_default()
		}
	}
}

fn decode_benchmark_state<State: Decode + Default>(encoded: Vec<u8>) -> State {
	if encoded.is_empty() {
		State::default()
	} else {
		State::decode(&mut &encoded[..]).unwrap_or_default()
	}
}

#[derive(Clone, Encode, Decode, PartialEq, Eq)]
pub struct BenchmarkPriceProviderState {
	pub btc_price_in_usd: Option<FixedU128>,
	pub argon_price_in_usd: Option<FixedU128>,
	pub argonot_price_in_usd: Option<FixedU128>,
	pub argon_target_price_in_usd: Option<FixedU128>,
	pub circulation: u128,
}

impl Default for BenchmarkPriceProviderState {
	fn default() -> Self {
		Self {
			btc_price_in_usd: Some(FixedU128::from_rational(6_200_000u128, 100u128)),
			argon_price_in_usd: Some(FixedU128::one()),
			argonot_price_in_usd: Some(FixedU128::one()),
			argon_target_price_in_usd: Some(FixedU128::one()),
			circulation: 1_000,
		}
	}
}

pub fn set_benchmark_price_provider_state(state: BenchmarkPriceProviderState) {
	price_state_backend::set(state.encode());
}

pub fn reset_benchmark_price_provider_state() {
	price_state_backend::reset();
}

pub fn benchmark_price_provider_state() -> BenchmarkPriceProviderState {
	decode_benchmark_state(price_state_backend::get())
}

pub struct BenchmarkPriceProvider<Balance>(PhantomData<Balance>);
impl<Balance> PriceProvider<Balance> for BenchmarkPriceProvider<Balance>
where
	Balance:
		Codec + Copy + AtLeast32BitUnsigned + Into<u128> + From<u128> + HasCompact + MaxEncodedLen,
{
	type Weights = ();

	fn get_latest_btc_price_in_usd() -> Option<FixedU128> {
		benchmark_price_provider_state().btc_price_in_usd
	}

	fn get_latest_argon_price_in_usd() -> Option<FixedU128> {
		benchmark_price_provider_state().argon_price_in_usd
	}

	fn get_argonot_price_in_usd() -> Option<FixedU128> {
		benchmark_price_provider_state().argonot_price_in_usd
	}

	fn get_target_argon_price_in_usd() -> Option<FixedU128> {
		benchmark_price_provider_state().argon_target_price_in_usd
	}

	fn get_argon_cpi() -> Option<ArgonCPI> {
		let state = benchmark_price_provider_state();
		let ratio = state.argon_target_price_in_usd? / state.argon_price_in_usd?;
		let ratio_as_cpi = ArgonCPI::from_inner(ratio.into_inner() as i128);
		Some(ratio_as_cpi - One::one())
	}

	fn get_lowest_microgons_per_argonot(_frames: FrameId) -> Option<Balance> {
		Self::get_microgons_per_argonot()
	}

	fn get_average_microgons_per_argonot(_frame_id: FrameId) -> Option<Balance> {
		Self::get_microgons_per_argonot()
	}

	fn get_average_cpi_for_ticks(_tick_range: (Tick, Tick)) -> ArgonCPI {
		Self::get_argon_cpi().unwrap_or_default()
	}

	fn get_circulation() -> Balance {
		benchmark_price_provider_state().circulation.into()
	}

	fn get_redemption_r_value() -> Option<FixedU128> {
		let state = benchmark_price_provider_state();
		Some(state.argon_price_in_usd? / state.argon_target_price_in_usd?)
	}
}

#[derive(Clone, Encode, Decode, PartialEq, Eq)]
pub struct BenchmarkBitcoinUtxoTrackerState {
	pub watched_utxos_by_id: BTreeMap<BitcoinLockId, BitcoinCosignScriptPubkey>,
	pub bitcoin_network: BitcoinNetwork,
	pub bitcoin_block_height_change: (BitcoinHeight, BitcoinHeight),
	pub synched_bitcoin_height: BitcoinHeight,
}

impl Default for BenchmarkBitcoinUtxoTrackerState {
	fn default() -> Self {
		Self {
			watched_utxos_by_id: BTreeMap::new(),
			bitcoin_network: BitcoinNetwork::Regtest,
			bitcoin_block_height_change: (0, 0),
			synched_bitcoin_height: 0,
		}
	}
}

pub fn set_benchmark_bitcoin_utxo_tracker_state(state: BenchmarkBitcoinUtxoTrackerState) {
	bitcoin_utxo_tracker_state_backend::set(state.encode());
}

pub fn reset_benchmark_bitcoin_utxo_tracker_state() {
	bitcoin_utxo_tracker_state_backend::reset();
}

pub fn benchmark_bitcoin_utxo_tracker_state() -> BenchmarkBitcoinUtxoTrackerState {
	decode_benchmark_state(bitcoin_utxo_tracker_state_backend::get())
}

pub struct BenchmarkBitcoinUtxoTracker;
impl BitcoinUtxoTracker for BenchmarkBitcoinUtxoTracker {
	type Weights = ();
	fn get_confirmed_height() -> Option<BitcoinHeight> {
		Some(benchmark_bitcoin_utxo_tracker_state().bitcoin_block_height_change.1)
	}

	fn get_synched_height() -> BitcoinHeight {
		benchmark_bitcoin_utxo_tracker_state().synched_bitcoin_height
	}

	fn watch_for_utxo(
		lock_id: BitcoinLockId,
		script_pubkey: BitcoinCosignScriptPubkey,
	) -> Result<(), DispatchError> {
		let mut state = benchmark_bitcoin_utxo_tracker_state();
		state.watched_utxos_by_id.insert(lock_id, script_pubkey);
		set_benchmark_bitcoin_utxo_tracker_state(state);
		Ok(())
	}

	fn set_funding_utxos(_lock_id: BitcoinLockId, _utxo_refs: Vec<UtxoRef>) -> DispatchResult {
		Ok(())
	}

	fn ignore_orphaned_utxo(_utxo_ref: UtxoRef) -> DispatchResult {
		Ok(())
	}

	fn unwatch_utxo(_lock_id: BitcoinLockId, _utxo_ref: &UtxoRef) {}

	fn unwatch(lock_id: BitcoinLockId) {
		let mut state = benchmark_bitcoin_utxo_tracker_state();
		state.watched_utxos_by_id.remove(&lock_id);
		set_benchmark_bitcoin_utxo_tracker_state(state);
	}
}

pub struct BenchmarkBitcoinBlockHeightChange;
impl Get<(BitcoinHeight, BitcoinHeight)> for BenchmarkBitcoinBlockHeightChange {
	fn get() -> (BitcoinHeight, BitcoinHeight) {
		benchmark_bitcoin_utxo_tracker_state().bitcoin_block_height_change
	}
}

pub struct BenchmarkBitcoinNetwork;
impl Get<BitcoinNetwork> for BenchmarkBitcoinNetwork {
	fn get() -> BitcoinNetwork {
		benchmark_bitcoin_utxo_tracker_state().bitcoin_network
	}
}

#[derive(Clone, Encode, Decode, PartialEq, Eq)]
pub struct BenchmarkMiningClock {
	pub current_frame_id: FrameId,
	pub current_tick: Tick,
	pub did_start_new_frame: bool,
}

impl Default for BenchmarkMiningClock {
	fn default() -> Self {
		Self { current_frame_id: 1, current_tick: 1, did_start_new_frame: true }
	}
}

pub fn set_benchmark_mining_clock(state: BenchmarkMiningClock) {
	mining_clock_backend::set(state.encode());
}

pub fn reset_benchmark_mining_clock() {
	mining_clock_backend::reset();
}

pub fn benchmark_mining_clock() -> BenchmarkMiningClock {
	decode_benchmark_state(mining_clock_backend::get())
}

pub struct BenchmarkCurrentFrameId;
impl Get<FrameId> for BenchmarkCurrentFrameId {
	fn get() -> FrameId {
		benchmark_mining_clock().current_frame_id
	}
}

impl MiningFrameTransitionProvider for BenchmarkCurrentFrameId {
	type Weights = ();

	fn is_new_frame_started() -> Option<FrameId> {
		let state = benchmark_mining_clock();
		state.did_start_new_frame.then_some(state.current_frame_id)
	}

	fn get_current_frame_id() -> FrameId {
		benchmark_mining_clock().current_frame_id
	}
}

impl MiningFrameProvider for BenchmarkCurrentFrameId {
	fn get_next_frame_tick() -> Tick {
		benchmark_mining_clock().current_tick.saturating_add(1)
	}

	fn is_seat_bidding_started() -> bool {
		true
	}

	fn get_tick_range_for_frame(_frame_id: FrameId) -> Option<(Tick, Tick)> {
		let state = benchmark_mining_clock();
		Some((state.current_tick.saturating_sub(1), state.current_tick))
	}
}

pub struct BenchmarkCurrentTick;
impl Get<Tick> for BenchmarkCurrentTick {
	fn get() -> Tick {
		benchmark_mining_clock().current_tick
	}
}

impl<B: BlockT> argon_primitives::TickProvider<B> for BenchmarkCurrentTick {
	type Weights = ();
	fn current_tick() -> Tick {
		<Self as Get<Tick>>::get()
	}
	fn previous_tick() -> Tick {
		<Self as Get<Tick>>::get().saturating_sub(1)
	}
	fn elapsed_ticks() -> Tick {
		<Self as Get<Tick>>::get()
	}
	fn voting_schedule() -> VotingSchedule {
		VotingSchedule::from_runtime_current_tick(<Self as Get<Tick>>::get())
	}
	fn ticker() -> Ticker {
		Ticker::new(1_000, 2)
	}
	fn blocks_at_tick(_tick: Tick) -> Vec<B::Hash> {
		Vec::new()
	}
}

pub struct BenchmarkDidStartNewFrame;
impl Get<bool> for BenchmarkDidStartNewFrame {
	fn get() -> bool {
		benchmark_mining_clock().did_start_new_frame
	}
}

#[derive(Clone, Encode, Decode, PartialEq)]
pub struct BenchmarkBitcoinVaultProviderState<AccountId, Balance>
where
	AccountId: Codec + Ord,
	Balance: Codec + Copy + MaxEncodedLen + Default + AtLeast32BitUnsigned + TypeInfo,
{
	pub vaults: BTreeMap<VaultId, Vault<AccountId, Balance>>,
	pub vault_xpubs_by_id: BTreeMap<VaultId, (BitcoinXPub, BitcoinXPub)>,
	pub canceled_locks: Vec<(VaultId, Balance)>,
	pub treasury_frame_earnings: Vec<(VaultId, Balance)>,
	pub charge_fee: bool,
	/// Configured successful shrink/burn responses when the caller composes Vault weights.
	/// The value is the burn payout in microgons; `None` keeps the accounting fixture active.
	pub settlement_burned_amount: Option<Balance>,
	pub pending_cosigns: BTreeMap<VaultId, BTreeSet<BitcoinLockId>>,
	pub orphaned_utxo_cosigns: BTreeMap<VaultId, BTreeMap<AccountId, u32>>,
}

impl<AccountId, Balance> Default for BenchmarkBitcoinVaultProviderState<AccountId, Balance>
where
	AccountId: Codec + Ord,
	Balance: Codec + Copy + MaxEncodedLen + Default + AtLeast32BitUnsigned + TypeInfo,
{
	fn default() -> Self {
		Self {
			vaults: BTreeMap::new(),
			vault_xpubs_by_id: BTreeMap::new(),
			canceled_locks: Vec::new(),
			treasury_frame_earnings: Vec::new(),
			charge_fee: false,
			settlement_burned_amount: None,
			pending_cosigns: BTreeMap::new(),
			orphaned_utxo_cosigns: BTreeMap::new(),
		}
	}
}

pub fn set_benchmark_bitcoin_vault_provider_state<AccountId, Balance>(
	state: BenchmarkBitcoinVaultProviderState<AccountId, Balance>,
) where
	AccountId: Codec + Ord,
	Balance: Codec + Copy + MaxEncodedLen + Default + AtLeast32BitUnsigned + TypeInfo,
{
	bitcoin_vault_provider_state_backend::set(state.encode());
}

pub fn reset_benchmark_bitcoin_vault_provider_state() {
	bitcoin_vault_provider_state_backend::reset();
}

pub fn benchmark_bitcoin_vault_provider_state<AccountId, Balance>(
) -> BenchmarkBitcoinVaultProviderState<AccountId, Balance>
where
	AccountId: Codec + Ord,
	Balance: Codec + Copy + MaxEncodedLen + Default + AtLeast32BitUnsigned + TypeInfo,
{
	decode_benchmark_state(bitcoin_vault_provider_state_backend::get())
}

fn mutate_benchmark_bitcoin_vault_provider_state<AccountId, Balance, ResultT>(
	f: impl FnOnce(&mut BenchmarkBitcoinVaultProviderState<AccountId, Balance>) -> ResultT,
) -> ResultT
where
	AccountId: Codec + Ord,
	Balance: Codec + Copy + MaxEncodedLen + Default + AtLeast32BitUnsigned + TypeInfo,
{
	let mut state = benchmark_bitcoin_vault_provider_state::<AccountId, Balance>();
	let result = f(&mut state);
	set_benchmark_bitcoin_vault_provider_state(state);
	result
}

pub struct BenchmarkBitcoinVaultProvider<Currency, AccountId, Balance>(
	PhantomData<(Currency, AccountId, Balance)>,
);
impl<Currency, AccountId, Balance> BitcoinVaultProvider
	for BenchmarkBitcoinVaultProvider<Currency, AccountId, Balance>
where
	Currency: Mutate<AccountId, Balance = Balance>,
	AccountId: Codec + Clone + Ord + PartialEq,
	Balance: Codec
		+ Copy
		+ MaxEncodedLen
		+ Default
		+ AtLeast32BitUnsigned
		+ TypeInfo
		+ Clone
		+ core::fmt::Debug
		+ PartialEq
		+ Eq
		+ Sum,
{
	type Weights = ();
	type Balance = Balance;
	type AccountId = AccountId;

	fn is_owner(vault_id: VaultId, account_id: &Self::AccountId) -> bool {
		benchmark_bitcoin_vault_provider_state::<AccountId, Balance>()
			.vaults
			.get(&vault_id)
			.map(|vault| vault.operator_account_id == *account_id)
			.unwrap_or(false)
	}

	fn get_vault_operator(vault_id: VaultId) -> Option<Self::AccountId> {
		benchmark_bitcoin_vault_provider_state::<AccountId, Balance>()
			.vaults
			.get(&vault_id)
			.map(|vault| vault.operator_account_id.clone())
	}

	fn get_vault_delegate(vault_id: VaultId) -> Option<Self::AccountId> {
		benchmark_bitcoin_vault_provider_state::<AccountId, Balance>()
			.vaults
			.get(&vault_id)
			.and_then(|vault| vault.delegate_account_id.clone())
	}

	fn get_vault_id(account_id: &Self::AccountId) -> Option<VaultId> {
		benchmark_bitcoin_vault_provider_state::<AccountId, Balance>()
			.vaults
			.iter()
			.find_map(
				|(vault_id, vault)| {
					if vault.operator_account_id == *account_id {
						Some(*vault_id)
					} else {
						None
					}
				},
			)
	}

	fn get_registration_vault_data(
		account_id: &Self::AccountId,
	) -> Option<RegistrationVaultData<Self::Balance>> {
		benchmark_bitcoin_vault_provider_state::<AccountId, Balance>()
			.vaults
			.iter()
			.find_map(|(vault_id, vault)| {
				(vault.operator_account_id == *account_id).then_some(RegistrationVaultData {
					vault_id: *vault_id,
					activated_securitization: vault.get_activated_securitization(),
					securitization: vault.securitization,
				})
			})
	}

	fn get_committed_securitization(
		account_id: &Self::AccountId,
		_min_frames_remaining: FrameId,
	) -> Option<Self::Balance> {
		benchmark_bitcoin_vault_provider_state::<AccountId, Balance>()
			.vaults
			.iter()
			.find_map(|(_, vault)| {
				(vault.operator_account_id == *account_id).then_some(
					vault
						.get_activated_securitization()
						.saturating_add(vault.get_relock_capacity()),
				)
			})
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

	fn record_bitcoin_lock_funding(
		vault_id: VaultId,
		before: BitcoinLockFunding<Self::Balance>,
		after: BitcoinLockFunding<Self::Balance>,
	) -> Result<(), VaultError> {
		mutate_benchmark_bitcoin_vault_provider_state::<AccountId, Balance, _>(|state| {
			let vault = state.vaults.get_mut(&vault_id).ok_or(VaultError::VaultNotFound)?;
			vault.record_bitcoin_lock_funding(before, after)
		})
	}

	fn set_bitcoin_lock_flexible(
		vault_id: VaultId,
		activated_securitization: Self::Balance,
		is_flexible: bool,
	) -> Result<(), VaultError> {
		mutate_benchmark_bitcoin_vault_provider_state::<AccountId, Balance, _>(|state| {
			let vault = state.vaults.get_mut(&vault_id).ok_or(VaultError::VaultNotFound)?;
			vault.set_bitcoin_lock_flexible(activated_securitization, is_flexible)
		})
	}

	fn reserve_securitization(
		vault_id: VaultId,
		locker: &Self::AccountId,
		securitization: &CosignerGuarantee<Self::Balance>,
		request: ReserveSecuritizationRequest<Self::Balance>,
	) -> Result<(Self::Balance, Self::Balance), VaultError> {
		let ReserveSecuritizationRequest {
			fee_discount,
			lock_expiration,
			securitization_space_to_unreserve,
			..
		} = request;
		let (total_fee, fee_discount, charge_fee) =
			mutate_benchmark_bitcoin_vault_provider_state::<AccountId, Balance, _>(|state| {
				let charge_fee = state.charge_fee;
				let vault = state.vaults.get_mut(&vault_id).ok_or(VaultError::VaultNotFound)?;
				let is_operator = vault.operator_account_id == *locker;
				let may_use_flexible_space = !is_operator;
				vault
					.reserved_securitization_space
					.saturating_reduce(securitization_space_to_unreserve);
				vault.reserve_securitization(
					securitization,
					may_use_flexible_space,
					lock_expiration,
				)?;
				let total_fee = vault
					.terms
					.bitcoin_annual_percent_rate
					.saturating_mul_int(securitization.basis.btc_value_in_microgons())
					.saturating_add(vault.terms.bitcoin_base_fee);
				let fee_discount =
					if is_operator { total_fee } else { fee_discount.min(total_fee) };
				Ok::<_, VaultError>((total_fee, fee_discount, charge_fee))
			})?;

		if charge_fee {
			Currency::burn_from(
				locker,
				total_fee.saturating_sub(fee_discount),
				Preservation::Expendable,
				Precision::Exact,
				Fortitude::Force,
			)
			.map_err(|_| VaultError::InsufficientFunds)?;
		}

		Ok((total_fee, fee_discount))
	}

	fn resecuritize(
		vault_id: VaultId,
		locker: &Self::AccountId,
		current: &CosignerGuarantee<Balance>,
		replacement: &mut CosignerGuarantee<Balance>,
		funded_satoshis: Satoshis,
		request: ReserveSecuritizationRequest<Balance>,
	) -> Result<(Self::Balance, Self::Balance), VaultError> {
		let (total_fee, fee_discount, charge_fee, is_operator) =
			mutate_benchmark_bitcoin_vault_provider_state::<AccountId, Balance, _>(|state| {
				let charge_fee = state.charge_fee;
				let vault = state.vaults.get_mut(&vault_id).ok_or(VaultError::VaultNotFound)?;
				let is_operator = vault.operator_account_id == *locker;
				let current_microgons = current.guaranteed_microgons;
				let additional_securitization_microgons =
					replacement.guaranteed_microgons.saturating_sub(current_microgons);
				let total_fee = if additional_securitization_microgons.is_zero() {
					Balance::zero()
				} else {
					vault
						.terms
						.bitcoin_annual_percent_rate
						.saturating_mul(request.remaining_term)
						.saturating_mul_int(additional_securitization_microgons)
						.saturating_add(vault.terms.bitcoin_base_fee)
				};
				let fee_discount =
					if is_operator { total_fee } else { request.fee_discount.min(total_fee) };
				vault
					.reserved_securitization_space
					.saturating_reduce(request.securitization_space_to_unreserve);

				vault.unwind_bitcoin_lock_securitization(
					current,
					current.unactivated_securitization(funded_satoshis),
					request.lock_expiration,
					request.is_flexible,
				)?;

				if replacement.basis.satoshis > 0 {
					vault.extend_lock(
						replacement,
						request.lock_expiration,
						request.is_flexible,
						!is_operator,
					)?;
				}

				let unactivated = replacement.unactivated_securitization(funded_satoshis);
				vault.securitization_pending_activation = vault
					.securitization_pending_activation
					.checked_add(&unactivated)
					.ok_or(VaultError::InternalError)?;
				vault.securitized_satoshis = vault
					.securitized_satoshis
					.checked_sub(current.securitized_satoshis(funded_satoshis))
					.and_then(|sats| {
						sats.checked_add(replacement.securitized_satoshis(funded_satoshis))
					})
					.ok_or(VaultError::InternalError)?;
				if request.is_flexible {
					vault.flexible_securitization_locked = vault
						.flexible_securitization_locked
						.checked_sub(&unactivated)
						.ok_or(VaultError::InternalError)?;
				}
				ensure!(
					vault.securitized_satoshis <= vault.total_satoshis,
					VaultError::InternalError
				);
				Ok::<_, VaultError>((total_fee, fee_discount, charge_fee, is_operator))
			})?;

		if charge_fee && !is_operator {
			Currency::burn_from(
				locker,
				total_fee.saturating_sub(fee_discount),
				Preservation::Expendable,
				Precision::Exact,
				Fortitude::Force,
			)
			.map_err(|_| VaultError::InsufficientFunds)?;
		}

		Ok((total_fee, fee_discount))
	}
	fn extend_securitization_hold(
		_vault_id: VaultId,
		_guarantees: &[CosignerGuarantee<Balance>],
		_previous: BitcoinHeight,
		_expiration: BitcoinHeight,
	) -> Result<(), VaultError> {
		Ok(())
	}

	fn shrink_securitization(
		vault_id: VaultId,
		released: &CosignerGuarantee<Balance>,
		lock_expiration: BitcoinHeight,
		release_unused_immediately: bool,
	) -> Result<(), VaultError> {
		if benchmark_bitcoin_vault_provider_state::<AccountId, Balance>()
			.settlement_burned_amount
			.is_some()
		{
			return Ok(());
		}

		let amount = released.guaranteed_microgons;
		let held = if release_unused_immediately {
			released
				.fund_hold_extensions
				.values()
				.copied()
				.fold(Balance::zero(), |total, amount| total.saturating_add(amount))
		} else {
			amount
		};
		mutate_benchmark_bitcoin_vault_provider_state::<AccountId, Balance, _>(|state| {
			let vault = state.vaults.get_mut(&vault_id).ok_or(VaultError::VaultNotFound)?;
			ensure!(held <= amount, VaultError::InternalError);
			ensure!(amount <= vault.securitization_pending_activation, VaultError::InternalError);
			vault.update_locked_commitments(
				released,
				lock_expiration,
				Balance::zero(),
				amount,
				false,
			)?;
			vault.securitization_pending_activation.saturating_reduce(held);
			vault.schedule_release(
				held,
				released.fund_hold_extensions.iter().map(|(height, amount)| (*height, *amount)),
				lock_expiration,
				false,
			)?;
			vault.release_unactivated_securitization(amount.saturating_sub(held))?;
			state.canceled_locks.push((vault_id, amount));
			Ok(())
		})
	}

	fn release_bitcoin_lock_securitization(
		vault_id: VaultId,
		current_securitization: &CosignerGuarantee<Self::Balance>,
		lock_funded_satoshis: Satoshis,
		lock_expiration: BitcoinHeight,
		is_flexible: bool,
	) -> Result<(), VaultError> {
		mutate_benchmark_bitcoin_vault_provider_state::<AccountId, Balance, _>(|state| {
			let vault = state.vaults.get_mut(&vault_id).ok_or(VaultError::VaultNotFound)?;
			vault.release_bitcoin_lock_securitization(
				current_securitization,
				lock_funded_satoshis,
				lock_expiration,
				is_flexible,
			)?;
			Ok(())
		})
	}

	fn burn(
		vault_id: VaultId,
		guarantees: &[(&CosignerGuarantee<Self::Balance>, Satoshis)],
		lock_expiration: BitcoinHeight,
		is_flexible: bool,
		market_rate: Self::Balance,
	) -> Result<Self::Balance, VaultError> {
		if let Some(amount) =
			benchmark_bitcoin_vault_provider_state::<AccountId, Balance>().settlement_burned_amount
		{
			return Ok(amount);
		}

		mutate_benchmark_bitcoin_vault_provider_state::<AccountId, Balance, _>(|state| {
			let vault = state.vaults.get_mut(&vault_id).ok_or(VaultError::VaultNotFound)?;
			Ok(vault.burn(guarantees, market_rate, lock_expiration, is_flexible)?.burned_amount)
		})
	}

	fn compensate_lost_bitcoin(
		vault_id: VaultId,
		_beneficiary: &Self::AccountId,
		securitization: &CosignerGuarantee<Self::Balance>,
		funded_satoshis: Satoshis,
		lock_expiration: BitcoinHeight,
		is_flexible: bool,
		redemption_amount: Self::Balance,
	) -> Result<LostBitcoinCompensation<Self::Balance>, VaultError> {
		let compensation_amount =
			redemption_amount.min(securitization.securitization_for_satoshis(funded_satoshis));
		let total_burned = Self::burn(
			vault_id,
			&[(securitization, funded_satoshis)],
			lock_expiration,
			is_flexible,
			compensation_amount,
		)?;
		Ok(LostBitcoinCompensation { to_beneficiary: total_burned, burned: Self::Balance::zero() })
	}

	fn create_utxo_script_pubkey(
		vault_id: VaultId,
		_owner_pubkey: CompressedBitcoinPubkey,
		_vault_claim_height: BitcoinHeight,
		_open_claim_height: BitcoinHeight,
		_current_height: BitcoinHeight,
	) -> Result<(BitcoinXPub, BitcoinXPub, BitcoinCosignScriptPubkey), VaultError> {
		let state = benchmark_bitcoin_vault_provider_state::<AccountId, Balance>();
		let (vault_xpub, vault_claim_xpub) = state
			.vault_xpubs_by_id
			.get(&vault_id)
			.cloned()
			.ok_or(VaultError::NoVaultBitcoinPubkeysAvailable)?;
		Ok((
			vault_xpub,
			vault_claim_xpub,
			BitcoinCosignScriptPubkey::P2WSH { wscript_hash: H256::repeat_byte(vault_id as u8) },
		))
	}

	fn update_pending_cosign(
		vault_id: VaultId,
		_collect_due_frame: FrameId,
		request: CosignRequest<Self::AccountId>,
		should_remove: bool,
	) {
		match request {
			CosignRequest::Lock(lock_id) => {
				mutate_benchmark_bitcoin_vault_provider_state::<AccountId, Balance, _>(|state| {
					let entries = state.pending_cosigns.entry(vault_id).or_default();
					if should_remove {
						entries.remove(&lock_id);
					} else {
						entries.insert(lock_id);
					}
					if entries.is_empty() {
						state.pending_cosigns.remove(&vault_id);
					}
				});
			},
			CosignRequest::Orphan { owner, .. } => {
				mutate_benchmark_bitcoin_vault_provider_state::<AccountId, Balance, _>(|state| {
					let entries = state.orphaned_utxo_cosigns.entry(vault_id).or_default();
					let count = entries.entry(owner.clone()).or_default();
					if should_remove {
						*count = count.saturating_sub(1);
					} else {
						*count = count.saturating_add(1);
					}
					if *count == 0 {
						entries.remove(&owner);
					}
					if entries.is_empty() {
						state.orphaned_utxo_cosigns.remove(&vault_id);
					}
				});
			},
		}
	}
}

impl<Currency, AccountId, Balance> TreasuryVaultProvider
	for BenchmarkBitcoinVaultProvider<Currency, AccountId, Balance>
where
	Currency: Mutate<AccountId, Balance = Balance> + Balanced<AccountId>,
	AccountId: Codec + Clone + Ord + PartialEq,
	Balance: TokenBalance
		+ Codec
		+ Copy
		+ MaxEncodedLen
		+ Default
		+ AtLeast32BitUnsigned
		+ TypeInfo
		+ Clone
		+ core::fmt::Debug
		+ PartialEq
		+ Eq
		+ Sum,
{
	type Currency = Currency;
	type Weights = ();
	type Balance = Balance;
	type AccountId = AccountId;

	fn get_participation_capacity(
		vault_id: VaultId,
	) -> Option<VaultParticipationCapacity<Balance>> {
		let state = benchmark_bitcoin_vault_provider_state::<AccountId, Balance>();
		let vault = state.vaults.get(&vault_id).filter(|vault| !vault.is_closed)?;
		Some(VaultParticipationCapacity {
			available_securitization_space: vault.available_securitization_space(true, None),
			regular_bond_capacity: vault.securitization.saturating_sub(vault.exit_notice_amount()),
		})
	}

	fn get_vault_securitization(vault_id: VaultId) -> Option<Self::Balance> {
		benchmark_bitcoin_vault_provider_state::<AccountId, Balance>()
			.vaults
			.get(&vault_id)
			.filter(|vault| !vault.is_closed)
			.map(|vault| vault.securitization)
	}

	fn commit_securitization_for_bonds(
		_vault_id: VaultId,
		_regular_bond_microgons: Self::Balance,
	) -> Result<(), VaultError> {
		Ok(())
	}

	fn get_top_vaults_by_securitization(
		max_vaults: u32,
	) -> (Vec<VaultSecuritization<Self::Balance, Self::AccountId>>, Self::Balance) {
		let mut positions: Vec<_> = benchmark_bitcoin_vault_provider_state::<AccountId, Balance>()
			.vaults
			.into_iter()
			.filter_map(|(vault_id, vault)| {
				if vault.is_closed || vault.securitization.is_zero() {
					return None;
				}
				Some(VaultSecuritization {
					vault_id,
					operator_account_id: vault.operator_account_id.clone(),
					securitization: vault.securitization,
					activated_securitization: vault.get_activated_securitization(),
					bitcoin_locked_satoshis: vault.total_satoshis,
					securitized_satoshis: vault.securitized_satoshis,
					securitization_micronots: Balance::zero(),
				})
			})
			.collect();
		let total = positions
			.iter()
			.fold(Balance::zero(), |sum, vault| sum.saturating_add(vault.securitization));
		positions.sort_by(|a, b| {
			b.securitization
				.cmp(&a.securitization)
				.then_with(|| a.vault_id.cmp(&b.vault_id))
		});
		positions.truncate(max_vaults as usize);
		(positions, total)
	}

	fn commit_securitization_for_rewards(_vault_id: VaultId, _micronots: Self::Balance) {}

	fn get_vault_operator(vault_id: VaultId) -> Option<Self::AccountId> {
		benchmark_bitcoin_vault_provider_state::<AccountId, Balance>()
			.vaults
			.get(&vault_id)
			.map(|vault| vault.operator_account_id.clone())
	}

	fn get_vault_delegate(vault_id: VaultId) -> Option<Self::AccountId> {
		benchmark_bitcoin_vault_provider_state::<AccountId, Balance>()
			.vaults
			.get(&vault_id)
			.and_then(|vault| vault.delegate_account_id.clone())
	}

	fn is_vault_open(vault_id: VaultId) -> bool {
		benchmark_bitcoin_vault_provider_state::<AccountId, Balance>()
			.vaults
			.get(&vault_id)
			.map(|vault| !vault.is_closed)
			.unwrap_or(false)
	}

	fn record_vault_frame_earnings(
		funding: &mut Credit<Self::AccountId, Self::Currency>,
		profit: VaultTreasuryFrameEarnings<Self::Balance, Self::AccountId>,
	) -> DispatchResult {
		drop(funding.extract(profit.earnings_for_vault));
		mutate_benchmark_bitcoin_vault_provider_state::<AccountId, Balance, _>(|state| {
			state.treasury_frame_earnings.push((profit.vault_id, profit.earnings_for_vault));
		});
		Ok(())
	}
}

#[cfg(feature = "std")]
mod price_state_backend {
	use super::*;
	use frame_support::parameter_types;

	parameter_types! {
		pub static BenchmarkPriceProviderStateHolder: Vec<u8> = Vec::new();
	}

	pub(super) fn set(state: Vec<u8>) {
		BenchmarkPriceProviderStateHolder::set(state);
	}

	pub(super) fn reset() {
		BenchmarkPriceProviderStateHolder::reset();
	}

	pub(super) fn get() -> Vec<u8> {
		BenchmarkPriceProviderStateHolder::get()
	}
}

#[cfg(not(feature = "std"))]
mod price_state_backend {
	use super::*;
	use core::cell::UnsafeCell;

	struct BenchmarkStateCell(UnsafeCell<Option<Vec<u8>>>);
	unsafe impl Sync for BenchmarkStateCell {}

	static BENCHMARK_PRICE_PROVIDER_STATE: BenchmarkStateCell =
		BenchmarkStateCell(UnsafeCell::new(None));

	pub(super) fn set(state: Vec<u8>) {
		unsafe {
			*BENCHMARK_PRICE_PROVIDER_STATE.0.get() = Some(state);
		}
	}

	pub(super) fn reset() {
		unsafe {
			*BENCHMARK_PRICE_PROVIDER_STATE.0.get() = None;
		}
	}

	pub(super) fn get() -> Vec<u8> {
		unsafe { (*BENCHMARK_PRICE_PROVIDER_STATE.0.get()).clone().unwrap_or_default() }
	}
}

#[cfg(feature = "std")]
mod bitcoin_utxo_tracker_state_backend {
	use super::*;
	use frame_support::parameter_types;

	parameter_types! {
		pub static BenchmarkBitcoinUtxoTrackerStateHolder: Vec<u8> = Vec::new();
	}

	pub(super) fn set(state: Vec<u8>) {
		BenchmarkBitcoinUtxoTrackerStateHolder::set(state);
	}

	pub(super) fn reset() {
		BenchmarkBitcoinUtxoTrackerStateHolder::reset();
	}

	pub(super) fn get() -> Vec<u8> {
		BenchmarkBitcoinUtxoTrackerStateHolder::get()
	}
}

#[cfg(not(feature = "std"))]
mod bitcoin_utxo_tracker_state_backend {
	use super::*;
	use core::cell::UnsafeCell;

	struct BenchmarkStateCell(UnsafeCell<Option<Vec<u8>>>);
	unsafe impl Sync for BenchmarkStateCell {}

	static BENCHMARK_BITCOIN_UTXO_TRACKER_STATE: BenchmarkStateCell =
		BenchmarkStateCell(UnsafeCell::new(None));

	pub(super) fn set(state: Vec<u8>) {
		unsafe {
			*BENCHMARK_BITCOIN_UTXO_TRACKER_STATE.0.get() = Some(state);
		}
	}

	pub(super) fn reset() {
		unsafe {
			*BENCHMARK_BITCOIN_UTXO_TRACKER_STATE.0.get() = None;
		}
	}

	pub(super) fn get() -> Vec<u8> {
		unsafe { (*BENCHMARK_BITCOIN_UTXO_TRACKER_STATE.0.get()).clone().unwrap_or_default() }
	}
}

#[cfg(feature = "std")]
mod mining_clock_backend {
	use super::*;
	use frame_support::parameter_types;

	parameter_types! {
		pub static BenchmarkMiningClockHolder: Vec<u8> = Vec::new();
	}

	pub(super) fn set(state: Vec<u8>) {
		BenchmarkMiningClockHolder::set(state);
	}

	pub(super) fn reset() {
		BenchmarkMiningClockHolder::reset();
	}

	pub(super) fn get() -> Vec<u8> {
		BenchmarkMiningClockHolder::get()
	}
}

#[cfg(not(feature = "std"))]
mod mining_clock_backend {
	use super::*;
	use core::cell::UnsafeCell;

	struct BenchmarkStateCell(UnsafeCell<Option<Vec<u8>>>);
	unsafe impl Sync for BenchmarkStateCell {}

	static BENCHMARK_MINING_CLOCK: BenchmarkStateCell = BenchmarkStateCell(UnsafeCell::new(None));

	pub(super) fn set(state: Vec<u8>) {
		unsafe {
			*BENCHMARK_MINING_CLOCK.0.get() = Some(state);
		}
	}

	pub(super) fn reset() {
		unsafe {
			*BENCHMARK_MINING_CLOCK.0.get() = None;
		}
	}

	pub(super) fn get() -> Vec<u8> {
		unsafe { (*BENCHMARK_MINING_CLOCK.0.get()).clone().unwrap_or_default() }
	}
}

#[cfg(feature = "std")]
mod bitcoin_vault_provider_state_backend {
	use super::*;
	use frame_support::parameter_types;

	parameter_types! {
		pub static BenchmarkBitcoinVaultProviderStateHolder: Vec<u8> = Vec::new();
	}

	pub(super) fn set(state: Vec<u8>) {
		BenchmarkBitcoinVaultProviderStateHolder::set(state);
	}

	pub(super) fn reset() {
		BenchmarkBitcoinVaultProviderStateHolder::reset();
	}

	pub(super) fn get() -> Vec<u8> {
		BenchmarkBitcoinVaultProviderStateHolder::get()
	}
}

#[cfg(not(feature = "std"))]
mod bitcoin_vault_provider_state_backend {
	use super::*;
	use core::cell::UnsafeCell;

	struct BenchmarkStateCell(UnsafeCell<Option<Vec<u8>>>);
	unsafe impl Sync for BenchmarkStateCell {}

	static BENCHMARK_BITCOIN_VAULT_PROVIDER_STATE: BenchmarkStateCell =
		BenchmarkStateCell(UnsafeCell::new(None));

	pub(super) fn set(state: Vec<u8>) {
		unsafe {
			*BENCHMARK_BITCOIN_VAULT_PROVIDER_STATE.0.get() = Some(state);
		}
	}

	pub(super) fn reset() {
		unsafe {
			*BENCHMARK_BITCOIN_VAULT_PROVIDER_STATE.0.get() = None;
		}
	}

	pub(super) fn get() -> Vec<u8> {
		unsafe { (*BENCHMARK_BITCOIN_VAULT_PROVIDER_STATE.0.get()).clone().unwrap_or_default() }
	}
}
