#[cfg(feature = "std")]
use crate::serialize_unsafe_u128_as_string;
use polkadot_sdk::*;

use crate::{tick::Tick, AccountId, BlockVotingPower, MerkleProof, NotaryId, NotebookNumber};
use alloc::{collections::BTreeSet, vec::Vec};
use codec::{Codec, Compact, Decode, DecodeWithMemTracking, Encode, EncodeLike, MaxEncodedLen};
use polkadot_sdk::sp_runtime::Permill;
use serde::{Deserialize, Serialize};
use sp_core::{H256, U256};
use sp_crypto_hashing::blake2_256;
use sp_runtime::{scale_info::TypeInfo, MultiSignature};

pub type VoteMinimum = u128;

#[derive(
	Clone,
	PartialEq,
	Eq,
	Encode,
	Decode,
	DecodeWithMemTracking,
	Debug,
	TypeInfo,
	MaxEncodedLen,
	Serialize,
	Deserialize,
)]
#[serde(rename_all = "camelCase")]
pub struct BlockVoteT<Hash>
where
	Hash: Codec,
{
	/// The creator of the block vote
	pub account_id: AccountId,
	/// The block hash being voted on. Must be in last 2 ticks.
	pub block_hash: Hash,
	/// A user chosen index per account for this notebook
	#[codec(compact)]
	pub index: u32,
	/// The voting power of this vote, determined from the amount of tax
	#[codec(compact)]
	#[cfg_attr(feature = "std", serde(with = "serialize_unsafe_u128_as_string"))]
	pub power: BlockVotingPower,
	/// A signature of the vote by the account_id
	pub signature: MultiSignature,
	/// The claimer of rewards
	pub block_rewards_account_id: AccountId,
	/// The tick of the block vote
	#[codec(compact)]
	pub tick: Tick,
}

#[derive(Encode)]
struct BlockVoteHashMessage<Hash>
where
	Hash: Codec,
{
	prefix: &'static str,
	account_id: AccountId,
	block_hash: Hash,
	index: u32,
	power: BlockVotingPower,
	block_rewards_account_id: AccountId,
	tick: Tick,
}

pub type BlockVote = BlockVoteT<H256>;

pub type VotingKey = H256;
const PROXY_VOTE: [u8; 32] = [0; 32];
pub const ABSOLUTE_TAX_VOTE_MINIMUM: u128 = 1_000;

impl BlockVote {
	/// Total voting power and distinct non-proxy block hashes for the supplied vote set.
	/// Callers select submitted votes or final account/index entries according to notebook version.
	/// Returns `None` if total voting power exceeds `u128::MAX`.
	pub fn calculate_power_and_blocks<'a>(
		votes: impl IntoIterator<Item = &'a Self>,
	) -> Option<(BlockVotingPower, BTreeSet<H256>)> {
		let mut power = 0u128;
		let mut blocks = BTreeSet::new();
		for vote in votes {
			power = power.checked_add(vote.power)?;
			if !vote.is_proxy_vote() {
				blocks.insert(vote.block_hash);
			}
		}
		Some((power, blocks))
	}
}

impl<Hash: Codec + Clone + PartialEq + From<[u8; 32]>> BlockVoteT<Hash> {
	pub fn hash(&self) -> H256 {
		const PREFIX: &str = "BlockVote";
		BlockVoteHashMessage {
			prefix: PREFIX,
			account_id: self.account_id.clone(),
			block_hash: self.block_hash.clone(),
			index: self.index,
			power: self.power,
			block_rewards_account_id: self.block_rewards_account_id.clone(),
			tick: self.tick,
		}
		.using_encoded(blake2_256)
		.into()
	}

	pub fn is_proxy_vote(&self) -> bool {
		self.block_hash == Hash::from(PROXY_VOTE)
	}

	pub fn create_default_vote(notary_account_id: AccountId, tick: Tick) -> Self {
		Self {
			account_id: notary_account_id,
			tick,
			block_hash: Hash::from(PROXY_VOTE),
			index: 0,
			power: 0,
			signature: MultiSignature::Ed25519([0; 64].into()),
			block_rewards_account_id: AccountId::new([0; 32]),
		}
	}

	pub fn is_default_vote(&self) -> bool {
		self.is_proxy_vote() &&
			self.index == 0 &&
			self.power == 0 &&
			self.block_rewards_account_id == AccountId::new([0; 32]) &&
			self.signature == MultiSignature::Ed25519([0; 64].into())
	}

	pub fn get_seal_strength(&self, notary_id: NotaryId, voting_key: H256) -> U256 {
		let seal = self.get_seal_proof(notary_id, voting_key);
		Self::calculate_seal_strength(self.power, seal)
	}

	pub fn get_seal_proof(&self, notary_id: NotaryId, voting_key: H256) -> U256 {
		Self::calculate_seal_proof(self.encode(), notary_id, voting_key)
	}

	pub fn calculate_seal_proof(
		vote_bytes: Vec<u8>,
		notary_id: NotaryId,
		voting_key: H256,
	) -> U256 {
		let hash = BlockVoteProofHashMessage { notary_id, vote_bytes, voting_key }
			.using_encoded(blake2_256);
		U256::from_big_endian(&hash[..])
	}

	pub fn calculate_seal_strength(power: BlockVotingPower, seal_proof: U256) -> U256 {
		if power <= 1 {
			return seal_proof;
		}
		let power = U256::from(power);
		seal_proof.checked_div(power).unwrap_or(U256::MAX)
	}

	pub fn seal_signature_message<H: AsRef<[u8]>>(block_hash: H) -> [u8; 32] {
		const PREFIX: &[u8] = b"BlockVoteSeal";
		let message = &[PREFIX, block_hash.as_ref()].concat();
		message.using_encoded(blake2_256)
	}

	#[cfg(feature = "std")]
	pub fn sign<S: sp_core::Pair>(&mut self, pair: S) -> &Self
	where
		S::Signature: Into<MultiSignature>,
	{
		self.signature = pair.sign(&self.hash()[..]).into();
		self
	}
}

#[derive(Encode)]
struct BlockVoteProofHashMessage {
	#[codec(compact)]
	pub notary_id: NotaryId,
	pub vote_bytes: Vec<u8>,
	pub voting_key: H256,
}

#[derive(Clone, PartialEq, Eq, Debug, TypeInfo, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BestBlockVoteSeal<AccountId: Codec, Authority: Codec> {
	/// The seal strength (a smallest u256)
	pub seal_strength: U256,
	#[codec(compact)]
	pub notary_id: NotaryId,
	pub block_vote_bytes: Vec<u8>,
	#[codec(compact)]
	pub source_notebook_number: NotebookNumber,
	/// Proof the vote was included in the block vote root of a notary header
	pub source_notebook_proof: MerkleProof,
	pub closest_miner: (AccountId, Authority),
	/// The XOR distance of the closest miner to the vote, and the percentile of the seal strength
	pub miner_nonce_score: Option<(U256, Permill)>,
}

impl<AccountId, Authority> Encode for BestBlockVoteSeal<AccountId, Authority>
where
	AccountId: Codec,
	Authority: Codec,
{
	fn encode(&self) -> Vec<u8> {
		let mut encoded = Vec::new();
		self.seal_strength.encode_to(&mut encoded);
		Compact::from(self.notary_id).encode_to(&mut encoded);
		self.block_vote_bytes.encode_to(&mut encoded);
		Compact::from(self.source_notebook_number).encode_to(&mut encoded);
		self.source_notebook_proof.encode_to(&mut encoded);
		self.closest_miner.encode_to(&mut encoded);
		if self.miner_nonce_score.is_some() {
			encoded.extend(self.miner_nonce_score.encode());
		}
		encoded
	}

	fn size_hint(&self) -> usize {
		self.seal_strength.size_hint() +
			Compact::from(self.notary_id).size_hint() +
			self.block_vote_bytes.size_hint() +
			Compact::from(self.source_notebook_number).size_hint() +
			self.source_notebook_proof.size_hint() +
			self.closest_miner.size_hint() +
			self.miner_nonce_score
				.as_ref()
				.map_or(0, |(distance, percentile)| distance.size_hint() + percentile.size_hint())
	}
}

impl<AccountId, Authority> EncodeLike for BestBlockVoteSeal<AccountId, Authority>
where
	AccountId: Codec,
	Authority: Codec,
{
}

impl<AccountId, Authority> Decode for BestBlockVoteSeal<AccountId, Authority>
where
	AccountId: Codec,
	Authority: Codec,
{
	fn decode<I: codec::Input>(value: &mut I) -> Result<Self, codec::Error> {
		let seal_strength = U256::decode(value)?;
		let notary_id = Compact::<NotaryId>::decode(value)?.0;
		let block_vote_bytes = Vec::<u8>::decode(value)?;
		let source_notebook_number = Compact::<NotebookNumber>::decode(value)?.0;
		let source_notebook_proof = MerkleProof::decode(value)?;
		let closest_miner = <(AccountId, Authority)>::decode(value)?;
		let miner_nonce_score = match value.remaining_len()? {
			Some(0) | None => None,
			Some(_) => Option::<(U256, Permill)>::decode(value)?,
		};

		Ok(Self {
			seal_strength,
			notary_id,
			block_vote_bytes,
			source_notebook_number,
			source_notebook_proof,
			closest_miner,
			miner_nonce_score,
		})
	}
}

/// This struct exists mostly because the mental model of the voting is so difficult to
/// conceptualize.
///
/// When a vote is created, the voter will lookup a grandparent block to vote on. This is a
/// grandparent in terms of occurring 2 ticks prior to the active one.
///
/// Current Tick = 10
/// GrandParent to Vote on = 0x233..044 from tick 8
///
/// This vote is created and submitted to a notebook in tick 10.
/// Notebook 3 - Tick 10
/// Votes in notebook 3 will have votes for blocks at tick 8.
///
/// Notebook 3 goes into a block at tick 11.
///
/// At tick 11, the block creation process looks at the votes that could be used to create a new
/// block. These are the votes from notebooks in tick 10, which will themselves have a tick of 9.
///
/// Therefor, eligible votes -> tick 9
/// Votes for blocks -> tick 7
pub struct VotingSchedule {
	pub context: VotingContext,
}

pub enum VotingContext {
	/// When creating votes, you operate on the current tick and votes are for blocks 2 back
	Voting {
		current_tick: Tick,
	},
	/// When creating a block, you operate on the current tick and include notebooks from the
	/// previous tick
	CreatingBlock {
		current_tick: Tick,
	},
	/// When in runtime, the notebooks are all 1 tick behind
	Runtime {
		current_tick: Tick,
	},
	/// When evaluating a runtime seal in the `block_seal` pallet, you are looking at notebooks
	/// from 2 ticks back
	RuntimeSeal {
		current_tick: Tick,
	},
	EvaluateRuntimeVotes {
		current_tick: Tick,
	},
}

impl VotingSchedule {
	pub fn on_notebook_tick_state(notebook_tick: Tick) -> Self {
		Self {
			context: VotingContext::CreatingBlock { current_tick: notebook_tick.saturating_add(1) },
		}
	}

	pub fn from_runtime_current_tick(current_tick: Tick) -> Self {
		Self { context: VotingContext::Runtime { current_tick } }
	}

	pub fn when_creating_votes(current_tick: Tick) -> Self {
		Self { context: VotingContext::Voting { current_tick } }
	}

	pub fn when_evaluating_runtime_seals(current_tick: Tick) -> Self {
		Self { context: VotingContext::RuntimeSeal { current_tick } }
	}

	pub fn when_evaluating_runtime_votes(current_tick: Tick) -> Self {
		Self { context: VotingContext::EvaluateRuntimeVotes { current_tick } }
	}

	pub fn new(context: VotingContext) -> Self {
		Self { context }
	}

	pub fn when_creating_block(current_tick: Tick) -> Self {
		Self { context: VotingContext::CreatingBlock { current_tick } }
	}

	/// Which tick will the notebook be included in
	pub fn block_tick(&self) -> Tick {
		match self.context {
			VotingContext::CreatingBlock { current_tick } => current_tick,
			VotingContext::Runtime { current_tick } => current_tick,
			VotingContext::RuntimeSeal { current_tick } => current_tick,
			VotingContext::Voting { current_tick } => current_tick.saturating_add(1),
			VotingContext::EvaluateRuntimeVotes { current_tick } => current_tick,
		}
	}

	/// The parent block of the block with the notebook included in it
	///
	/// -> Block at Tick 3 -> Parent Notebook (notebook tick 2) <-- Parent Tick
	/// -> Block at Tick 4 -> Notebook (notebook tick 3)
	pub fn parent_block_tick(&self) -> Tick {
		self.block_tick().saturating_sub(1)
	}

	pub fn notebook_tick(&self) -> Tick {
		match self.context {
			VotingContext::CreatingBlock { current_tick } => current_tick.saturating_sub(1),
			VotingContext::Runtime { current_tick } => current_tick.saturating_sub(1),
			VotingContext::RuntimeSeal { current_tick } => current_tick.saturating_sub(2),
			VotingContext::Voting { current_tick } => current_tick,
			VotingContext::EvaluateRuntimeVotes { current_tick } => current_tick.saturating_sub(1),
		}
	}

	/// there won't be a grandparent block to vote for until block 2, and those votes
	/// don't count until tick 3
	pub fn is_voting_started(&self) -> bool {
		self.notebook_tick() >= 3
	}

	/// When do we evaluate the votes relative to the current notebook
	pub fn eligible_votes_tick(&self) -> Tick {
		match self.context {
			VotingContext::CreatingBlock { .. } => self.notebook_tick().saturating_sub(1),
			VotingContext::Runtime { .. } => self.notebook_tick().saturating_sub(1),
			VotingContext::RuntimeSeal { .. } => self.notebook_tick(),
			VotingContext::Voting { .. } => self.notebook_tick().saturating_sub(1),
			VotingContext::EvaluateRuntimeVotes { .. } => self.notebook_tick(),
		}
	}

	/// Which blocks were voted on relative to the current notebook
	pub fn grandparent_votes_tick(&self) -> Tick {
		self.notebook_tick().saturating_sub(2)
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn vote_totals_exclude_proxy_hashes_and_check_overflow() {
		let default_vote = BlockVote::create_default_vote(AccountId::new([1; 32]), 1);
		assert_eq!(
			BlockVote::calculate_power_and_blocks([&default_vote]),
			Some((0, BTreeSet::new()))
		);
		let mut direct_vote = default_vote.clone();
		direct_vote.block_hash = H256::repeat_byte(1);
		direct_vote.power = 2;
		let mut same_block_vote = direct_vote.clone();
		same_block_vote.index = 1;
		same_block_vote.power = 3;
		let mut proxy_vote = default_vote;
		proxy_vote.index = 2;
		proxy_vote.power = 4;
		assert_eq!(
			BlockVote::calculate_power_and_blocks([&direct_vote, &same_block_vote, &proxy_vote]),
			Some((9, BTreeSet::from([H256::repeat_byte(1)])))
		);

		direct_vote.power = u128::MAX;
		assert_eq!(BlockVote::calculate_power_and_blocks([&direct_vote, &proxy_vote]), None);
	}
}
