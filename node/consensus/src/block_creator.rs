use crate::{
	aux_client::ArgonAux, error::Error, metrics::ConsensusMetrics,
	notary_client::get_notebook_header_data,
};
use argon_bitcoin_utxo_tracker::{get_bitcoin_inherent, UtxoTracker};
use argon_primitives::{
	inherents::{
		BitcoinInherentDataProvider, BlockSealInherentDataProvider, BlockSealInherentNodeSide,
		NotebooksInherentDataProvider,
	},
	tick::{Tick, TickDigest, Ticker},
	Balance, BestBlockVoteSeal, BitcoinApis, BlockSealApis, BlockSealAuthorityId, BlockSealDigest,
	Digestset, NotaryApis, NotebookApis, NotebookHeaderData, TickApis, VotingSchedule,
};
use argon_runtime::{NotaryRecordT, NotebookVerifyError};
use codec::{Codec, MaxEncodedLen};
use frame_support::CloneNoBound;
use log::*;
use polkadot_sdk::*;
use sc_client_api::{AuxStore, TrieCacheContext};
use sc_consensus::{BlockImport, BlockImportParams, ImportResult, StateAction, StorageChanges};
use sp_api::ProvideRuntimeApi;
use sp_blockchain::{ApplyExtrinsicFailed, Error as BlockchainError, HeaderBackend};
use sp_consensus::{BlockOrigin, Environment, Proposal, ProposeArgs, Proposer};
use sp_inherents::{InherentData, InherentDataProvider};
use sp_runtime::{
	traits::{Block as BlockT, Header as HeaderT},
	Digest,
};
use sp_timestamp::Timestamp;
use std::{sync::Arc, time::Duration};
use tokio::sync::Mutex;

pub struct CreateTaxVoteBlock<Block: BlockT, AccountId: Clone + Codec> {
	pub current_tick: Tick,
	pub timestamp_millis: u64,
	pub parent_hash: Block::Hash,
	pub vote: BestBlockVoteSeal<AccountId, BlockSealAuthorityId>,
}

#[derive(CloneNoBound)]
pub struct BlockCreator<Block: BlockT, BI: Clone, Client: AuxStore, PF, JS: Clone, A: Clone, B> {
	/// Used to actually import blocks.
	pub block_import: BI,
	/// The underlying para client.
	pub client: Arc<Client>,
	/// The underlying block proposer this should call into.
	pub proposer: Arc<Mutex<PF>>,
	/// The amount of time to spend authoring each block.
	pub authoring_duration: Duration,
	pub justification_sync_link: JS,
	pub aux_client: ArgonAux<Block, Client>,
	pub backend: Arc<B>,
	pub utxo_tracker: Arc<UtxoTracker>,
	pub(crate) _phantom: std::marker::PhantomData<A>,
	pub(crate) metrics: Arc<Option<ConsensusMetrics<Client>>>,
}

pub struct ProposalMeta {
	pub notebooks: u32,
	pub tick: Tick,
	pub is_compute: bool,
}

impl<Block: BlockT, BI, C, PF, JS, A, B> BlockCreator<Block, BI, C, PF, JS, A, B>
where
	Block: BlockT + 'static,
	Block::Hash: Send + 'static,
	BI: BlockImport<Block> + Clone + Send + Sync + 'static,
	C: ProvideRuntimeApi<Block> + HeaderBackend<Block> + AuxStore + 'static,
	C::Api: NotebookApis<Block, NotebookVerifyError>
		+ BlockSealApis<Block, A, BlockSealAuthorityId>
		+ NotaryApis<Block, NotaryRecordT>
		+ TickApis<Block>
		+ BitcoinApis<Block, Balance>,
	PF: Environment<Block> + Send + Sync + 'static,
	PF::Proposer: Proposer<Block, Error = BlockchainError>,
	A: Codec + MaxEncodedLen + Clone + Send + Sync + 'static,
	JS: sc_consensus::JustificationSyncLink<Block> + Clone + Send + Sync + 'static,
	B: sc_client_api::Backend<Block> + Send + Sync + 'static,
{
	pub async fn propose(
		&self,
		author: A,
		submitting_tick: Tick,
		timestamp_millis: u64,
		parent_hash: Block::Hash,
		seal_inherent: BlockSealInherentNodeSide,
	) -> Option<BlockProposal<Block>> {
		let parent_header = match self.client.header(parent_hash) {
			Ok(Some(x)) => x,
			Ok(None) => {
				tracing::warn!("Parent header not found {:?}", parent_hash);
				return None;
			},
			Err(err) => {
				tracing::error!(?err, ?parent_hash, "Error while fetching parent header");
				return None;
			},
		};

		let voting_schedule = VotingSchedule::when_creating_block(submitting_tick);
		let mut notebook_headers = get_notebook_header_data(
			&self.client,
			&self.aux_client,
			&parent_hash,
			&voting_schedule,
		)
		.await
		.ok()?;

		loop {
			let (inherent_data, inherent_digest, proposal_meta) = self
				.create_inherents(
					author.clone(),
					parent_hash,
					submitting_tick,
					timestamp_millis,
					seal_inherent.clone(),
					notebook_headers.clone(),
				)
				.await
				.ok()?;

			let mut proposer = self.proposer.lock().await;
			let proposer: PF::Proposer = match proposer.init(&parent_header).await {
				Ok(x) => x,
				Err(err) => {
					tracing::warn!(?err, "Unable to propose. Creating proposer failed");
					return None;
				},
			};
			match proposer
				.propose(ProposeArgs {
					inherent_data,
					inherent_digests: inherent_digest,
					max_duration: self.authoring_duration,
					..Default::default()
				})
				.await
			{
				Ok(proposal) => return Some(BlockProposal { proposal, proposal_meta }),
				Err(err) => {
					tracing::warn!(?err, "Unable to propose. Creating proposer failed");
					notebook_headers = prepare_notebook_retry(notebook_headers, &err)?;

					tracing::warn!(
						"Retrying proposal without failed notebook reports rejected by the runtime"
					);
				},
			}
		}
	}

	async fn create_inherents(
		&self,
		author: A,
		parent_hash: Block::Hash,
		submitting_tick: Tick,
		timestamp_millis: u64,
		seal_inherent: BlockSealInherentNodeSide,
		notebook_header_data: NotebookHeaderData<NotebookVerifyError>,
	) -> Result<(InherentData, Digest, ProposalMeta), Error> {
		info!(
			"Proposing block at tick {} with {} notebooks",
			submitting_tick,
			notebook_header_data.notebook_digest.notebooks.len()
		);

		let meta = ProposalMeta {
			notebooks: notebook_header_data.notebook_digest.notebooks.len() as u32,
			tick: submitting_tick,
			is_compute: matches!(seal_inherent, BlockSealInherentNodeSide::Compute),
		};

		let timestamp = sp_timestamp::InherentDataProvider::new(Timestamp::new(timestamp_millis));
		let seal =
			BlockSealInherentDataProvider { seal: Some(seal_inherent.clone()), digest: None };
		let notebooks =
			NotebooksInherentDataProvider { raw_notebooks: notebook_header_data.signed_headers };

		let mut inherent_data =
			(timestamp, seal, notebooks).create_inherent_data().await.inspect_err(|err| {
				tracing::warn!(
					?err,
					"Unable to propose new block for authoring. Creating inherent data failed",
				);
			})?;

		let bitcoin_utxo_sync =
			get_bitcoin_inherent(&self.utxo_tracker, &self.client, &parent_hash).unwrap_or_else(
				|err| {
					tracing::warn!(?err, "Unable to get bitcoin inherent");
					None
				},
			);
		BitcoinInherentDataProvider { bitcoin_utxo_sync }
			.provide_inherent_data(&mut inherent_data)
			.await
			.inspect_err(|err| {
				tracing::warn!(?err, "Unable to provide bitcoin inherent data");
			})?;

		let inherent_digest = Digestset {
			author,
			tick: TickDigest(submitting_tick),
			block_vote: notebook_header_data.vote_digest,
			notebooks: notebook_header_data.notebook_digest,
			// these are from the runtime
			frame_info: Default::default(),
			voting_key: Default::default(),
			fork_power: Default::default(),
		}
		.create_pre_runtime_digest();

		Ok((inherent_data, inherent_digest, meta))
	}

	pub async fn submit_block(
		&self,
		block_proposal: BlockProposal<Block>,
		block_seal_digest: BlockSealDigest,
		ticker: &Ticker,
	) {
		let BlockProposal { proposal, proposal_meta } = block_proposal;

		let (pre_header, body) = proposal.block.deconstruct();
		let pre_hash = pre_header.hash();
		let parent_hash = *pre_header.parent_hash();
		let block_number = *pre_header.number();

		// seal the block.
		let seal = block_seal_digest.to_digest();
		let mut block_import_params = BlockImportParams::new(BlockOrigin::Own, pre_header);

		block_import_params.post_digests.push(seal);
		block_import_params.body = Some(body.clone());
		block_import_params.state_action =
			StateAction::ApplyChanges(StorageChanges::Changes(proposal.storage_changes));
		let post_hash = block_import_params.post_hash();

		if let Err(e) = self.backend.state_at(parent_hash, TrieCacheContext::Untrusted) {
			tracing::warn!(
				err = ?e,
				"🚽 Parent block not found in state at {}. Likely dumped. Skipping block submission.",
				parent_hash,
			);
			return;
		}

		tracing::trace!(
			"🔖 Pre-sealed block for proposal at {}. Hash now {}, previously {}.",
			block_number,
			post_hash,
			pre_hash,
		);

		// ensure we don't dump the parent block, which will get us banned if we broadcast this and
		// don't have it on request
		let _ = self.backend.pin_block(parent_hash);
		match self.block_import.import_block(block_import_params).await {
			Ok(res) => match res {
				ImportResult::Imported(_) => {
					res.handle_justification(
						&post_hash,
						block_number,
						&self.justification_sync_link,
					);
					if let Some(metrics) = self.metrics.as_ref() {
						metrics.on_block_created(ticker, &proposal_meta);
					}
					tracing::info!(
						"✅ Successfully mined block on top of: {} -> {}",
						parent_hash,
						post_hash
					);
				},
				other => {
					self.backend.unpin_block(parent_hash);
					warn!("Import of own block - result not success: {other:?}");
				},
			},
			Err(e) => {
				self.backend.unpin_block(parent_hash);
				tracing::error!(?e, "Failed to produce candidate");
			},
		}
	}
}

pub struct BlockProposal<Block: BlockT> {
	pub proposal: Proposal<Block>,
	pub proposal_meta: ProposalMeta,
}

/// A failed report can still have a header the runtime cannot accept. Keep the successful
/// prefixes for one fresh proposal; with no failure reports left, another retry is not allowed.
pub(super) fn prepare_notebook_retry(
	mut headers: NotebookHeaderData<NotebookVerifyError>,
	error: &BlockchainError,
) -> Option<NotebookHeaderData<NotebookVerifyError>> {
	let BlockchainError::ApplyExtrinsicFailed(ApplyExtrinsicFailed::Validity(validity_error)) =
		error
	else {
		return None;
	};
	if !validity_error.was_mandatory() {
		return None;
	}
	let original_count = headers.notebook_digest.notebooks.len();
	for index in (0..original_count).rev() {
		if headers.notebook_digest.notebooks[index].audit_first_failure.is_none() {
			continue;
		}
		headers.signed_headers.remove(index);
		headers.notebook_digest.notebooks.remove(index);
	}
	if headers.notebook_digest.notebooks.len() == original_count {
		return None;
	}

	Some(headers)
}
