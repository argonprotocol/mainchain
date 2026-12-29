use crate::{
	aux_client::ArgonAux,
	error::Error,
	metrics::ConsensusMetrics,
	state_anchor::{
		resolve_best_or_finalized_state_hash, resolve_stateful_hash,
		ResolveBestOrFinalizedStateHashError, StateAnchorClient, DEFAULT_STATE_LOOKBACK_DEPTH,
	},
};
use argon_notary_apis::{
	get_download_path_suffix, get_header_url, get_notebook_url,
	notebook::{NotebookRpcClient, RawHeadersSubscription},
	ArchiveHost, Client, DownloadKind, DownloadPolicy, DownloadTrustMode, SystemRpcClient,
};
use argon_primitives::{
	ensure,
	notary::{
		NotaryNotebookAuditSummary, NotaryNotebookDetails, NotaryNotebookRawVotes, NotaryState,
		NotebookBytes, SignedHeaderBytes,
	},
	notebook::NotebookNumber,
	prelude::sc_client_api::BlockBackend,
	tick::{Tick, Ticker},
	BlockSealApis, BlockSealAuthorityId, BlockVotingPower, NotaryApis, NotaryId, NotebookApis,
	NotebookAuditResult, NotebookHeaderData, TickApis, VoteMinimum, VotingSchedule,
};
use argon_runtime::{NotaryRecordT, NotebookVerifyError};
use codec::Codec;
use futures::{future::join_all, task::noop_waker_ref, Stream, StreamExt};
use log::{info, trace, warn};
use polkadot_sdk::*;
use rand::prelude::SliceRandom;
use sc_client_api::{AuxStore, BlockchainEvents};
use sc_service::TaskManager;
use sc_utils::mpsc::{tracing_unbounded, TracingUnboundedReceiver, TracingUnboundedSender};
use sp_api::ProvideRuntimeApi;
use sp_blockchain::HeaderBackend;
use sp_core::H256;
use sp_runtime::{
	traits::{Block as BlockT, Header},
	DispatchError,
};
use std::{
	collections::{BTreeMap, BTreeSet},
	default::Default,
	marker::PhantomData,
	ops::Range,
	pin::Pin,
	sync::Arc,
	task::{Context, Poll},
	time::{Duration, Instant},
};
use substrate_prometheus_endpoint::Registry;
use tokio::{
	sync::{Mutex, RwLock},
	time,
};
use tracing::error;

const MAX_QUEUE_DEPTH: usize = 1440 * 2; // a notary can be down 2 days before we start dropping history
const MAX_NOTEBOOK_SUBSCRIPTION_TICK_LAG: Tick = 2;

pub trait NotaryApisExt<B: BlockT, AC> {
	fn has_block_state(&self, block_hash: B::Hash) -> bool;
	fn notaries(&self, block_hash: B::Hash) -> Result<Vec<NotaryRecordT>, Error>;
	fn latest_notebook_by_notary(
		&self,
		block_hash: B::Hash,
	) -> Result<BTreeMap<NotaryId, (NotebookNumber, Tick)>, Error>;
	fn current_tick(&self, block_hash: B::Hash) -> Result<Tick, Error>;
	#[allow(clippy::too_many_arguments)]
	fn audit_notebook_and_get_votes(
		&self,
		block_hash: B::Hash,
		version: u32,
		notary_id: NotaryId,
		notebook_number: NotebookNumber,
		notebook_tick: Tick,
		header_hash: H256,
		notebook: &[u8],
		notebook_dependencies: Vec<NotaryNotebookAuditSummary>,
		block_hashes: &[B::Hash],
	) -> Result<Result<NotaryNotebookRawVotes, NotebookVerifyError>, Error>;
	fn vote_minimum(&self, block_hash: B::Hash) -> Result<VoteMinimum, Error>;
	fn decode_signed_raw_notebook_header(
		&self,
		block_hash: &B::Hash,
		raw_header: Vec<u8>,
	) -> Result<Result<NotaryNotebookDetails<B::Hash>, DispatchError>, Error>;
	fn best_hash(&self) -> B::Hash;
	fn finalized_hash(&self) -> B::Hash;
	fn parent_hash(&self, hash: &B::Hash) -> Result<Option<B::Hash>, Error>;
}

impl<B, C, AC> NotaryApisExt<B, AC> for C
where
	B: BlockT,
	C: ProvideRuntimeApi<B> + HeaderBackend<B> + BlockBackend<B>,
	C::Api: NotaryApis<B, NotaryRecordT>
		+ NotebookApis<B, NotebookVerifyError>
		+ BlockSealApis<B, AC, BlockSealAuthorityId>
		+ TickApis<B>,
	AC: Clone + Codec,
{
	fn has_block_state(&self, block_hash: B::Hash) -> bool {
		self.block_status(block_hash).unwrap_or(sp_consensus::BlockStatus::Unknown) ==
			sp_consensus::BlockStatus::InChainWithState
	}

	fn notaries(&self, block_hash: B::Hash) -> Result<Vec<NotaryRecordT>, Error> {
		self.runtime_api().notaries(block_hash).map_err(Into::into)
	}
	fn latest_notebook_by_notary(
		&self,
		block_hash: B::Hash,
	) -> Result<BTreeMap<NotaryId, (NotebookNumber, Tick)>, Error> {
		self.runtime_api().latest_notebook_by_notary(block_hash).map_err(Into::into)
	}
	fn current_tick(&self, block_hash: B::Hash) -> Result<Tick, Error> {
		self.runtime_api().current_tick(block_hash).map_err(Into::into)
	}
	fn audit_notebook_and_get_votes(
		&self,
		block_hash: B::Hash,
		version: u32,
		notary_id: NotaryId,
		notebook_number: NotebookNumber,
		notebook_tick: Tick,
		header_hash: H256,
		notebook: &[u8],
		notebook_dependencies: Vec<NotaryNotebookAuditSummary>,
		_block_hashes: &[B::Hash],
	) -> Result<Result<NotaryNotebookRawVotes, NotebookVerifyError>, Error> {
		self.runtime_api()
			.audit_notebook_and_get_votes_v2(
				block_hash,
				version,
				notary_id,
				notebook_number,
				notebook_tick,
				header_hash,
				&notebook.to_vec(),
				notebook_dependencies,
			)
			.map_err(Into::into)
	}
	fn vote_minimum(&self, block_hash: B::Hash) -> Result<VoteMinimum, Error> {
		self.runtime_api().vote_minimum(block_hash).map_err(Into::into)
	}
	fn decode_signed_raw_notebook_header(
		&self,
		block_hash: &B::Hash,
		raw_header: Vec<u8>,
	) -> Result<Result<NotaryNotebookDetails<B::Hash>, DispatchError>, Error> {
		self.runtime_api()
			.decode_signed_raw_notebook_header(*block_hash, raw_header)
			.map_err(Into::into)
	}
	fn best_hash(&self) -> B::Hash {
		self.info().best_hash
	}
	fn finalized_hash(&self) -> B::Hash {
		self.info().finalized_hash
	}
	fn parent_hash(&self, hash: &B::Hash) -> Result<Option<B::Hash>, Error> {
		if *hash == self.info().genesis_hash {
			return Ok(None);
		}

		let header = self.header(*hash)?.ok_or_else(|| {
			Error::BlockNotFound(format!("Unable to find parent block: {hash:?}"))
		})?;
		Ok(Some(*header.parent_hash()))
	}
}

#[allow(clippy::too_many_arguments)]
pub fn run_notary_sync<B, C, AC>(
	task_manager: &TaskManager,
	client: Arc<C>,
	aux_client: ArgonAux<B, C>,
	no_work_delay_millis: u64,
	notebook_downloader: NotebookDownloader,
	registry: Option<&Registry>,
	ticker: Ticker,
	is_solving_blocks: bool,
) -> Arc<NotaryClient<B, C, AC>>
where
	B: BlockT,
	C: ProvideRuntimeApi<B>
		+ BlockchainEvents<B>
		+ BlockBackend<B>
		+ HeaderBackend<B>
		+ AuxStore
		+ Send
		+ Sync
		+ 'static,
	C::Api: NotebookApis<B, NotebookVerifyError>
		+ BlockSealApis<B, AC, BlockSealAuthorityId>
		+ NotaryApis<B, NotaryRecordT>
		+ TickApis<B>,
	AC: Codec + Clone + Send + Sync + 'static,
{
	let metrics = registry.and_then(|r| ConsensusMetrics::new(r, client.clone()).ok());
	let metrics = Arc::new(metrics);

	let notary_client = Arc::new(NotaryClient::new(
		client.clone(),
		aux_client.clone(),
		notebook_downloader,
		metrics,
		ticker,
		is_solving_blocks,
	));

	let notary_client_clone = Arc::clone(&notary_client);
	let notary_client_poll = Arc::clone(&notary_client);
	let best_block = client.best_hash();
	let notary_sync_task = async move {
		let idle_delay = if ticker.tick_duration_millis <= 10_000 { 100 } else { 1000 };
		let idle_delay = Duration::from_millis(idle_delay);
		let initial_notary_hash = match resolve_best_or_finalized_state_hash(
			notary_client_poll.as_ref(),
			best_block,
			client.finalized_hash(),
			DEFAULT_STATE_LOOKBACK_DEPTH,
		) {
			Ok(hash) => Some(hash),
			Err(ResolveBestOrFinalizedStateHashError::NoAvailableStateHash) => None,
			Err(ResolveBestOrFinalizedStateHashError::Client(err)) => {
				warn!("Could not resolve a stateful hash for initial notary update - {err:?}");
				None
			},
		};
		if let Some(initial_notary_hash) = initial_notary_hash {
			notary_client_poll
				.update_notaries(&initial_notary_hash)
				.await
				.unwrap_or_else(|e| {
					warn!("Could not update notaries at startup hash {initial_notary_hash} - {e:?}")
				});
		} else {
			trace!("Skipping initial notary update because no stateful hash is available yet");
		}

		let mut best_block = Box::pin(client.every_import_notification_stream());
		let mut health_tick = time::interval(
			Duration::from_millis(ticker.tick_duration_millis / 3).max(Duration::from_secs(5)),
		);
		health_tick.set_missed_tick_behavior(time::MissedTickBehavior::Delay);

		loop {
			tokio::select! {
				Some((notary_id, notebook_number)) =  notary_client_poll.poll_subscriptions() => {
					trace!( "Next notebook pushed (notary {notary_id}, notebook {notebook_number})");
				},
				Some(ref block) = best_block.next() => {
					if block.is_new_best {
						let best_hash = block.hash;
						if !client.has_block_state(best_hash) {
							// We don't have the block state yet, so we can't update notaries
							continue;
						}
						if let Err(e) = notary_client_poll.update_notaries(&best_hash).await {
							warn!(

								"Could not update notaries at best hash {best_hash} - {e:?}"
							);
						}
					}
				},
				_ = health_tick.tick() => {
					let best_hash = client.best_hash();
					if client.has_block_state(best_hash) {
						let _ = notary_client_poll.update_notaries(&best_hash).await;
					}
				},
				// Prevent thrashing the polling when nothing is returned
				_yield = time::sleep(idle_delay) => {},
			}
		}
	};

	let notary_queue_task = async move {
		let notary_client = notary_client_clone;
		loop {
			let has_more_work = notary_client
				.process_queues(None)
				.await
				.inspect_err(|err| {
					warn!("Error while processing notary queues: {err:?}");
				})
				.unwrap_or(false);

			let mut delay = 20;
			if !has_more_work {
				delay = no_work_delay_millis
			}
			tokio::time::sleep(Duration::from_millis(delay)).await;
		}
	};
	let handle = task_manager.spawn_essential_handle();
	handle.spawn("notary_sync_task", "notary_sync", notary_sync_task);
	// Making this blocking due to the runtime calls and potentially heavy decodes
	handle.spawn_blocking("notary_queue_task", "notary_queue", notary_queue_task);

	notary_client
}

type PendingNotebook = (NotebookNumber, Option<SignedHeaderBytes>, Instant);

type NotebookCount = u32;
pub type VotingPowerInfo = (Tick, BlockVotingPower, NotebookCount);

pub struct NotaryClient<B: BlockT, C: AuxStore, AC> {
	client: Arc<C>,
	pub notary_client_by_id: Arc<RwLock<BTreeMap<NotaryId, Arc<Client>>>>,
	pub notary_archive_host_by_id: Arc<RwLock<BTreeMap<NotaryId, String>>>,
	pub notaries_by_id: Arc<RwLock<BTreeMap<NotaryId, NotaryRecordT>>>,
	pub subscriptions_by_id: Arc<RwLock<BTreeMap<NotaryId, Pin<Box<RawHeadersSubscription>>>>>,
	tick_voting_power_sender: Arc<Mutex<TracingUnboundedSender<VotingPowerInfo>>>,
	pub tick_voting_power_receiver: Arc<Mutex<TracingUnboundedReceiver<VotingPowerInfo>>>,
	notebook_queue_by_id: Arc<RwLock<BTreeMap<NotaryId, Vec<PendingNotebook>>>>,
	header_retry_after_by_notary: RwLock<BTreeMap<NotaryId, Instant>>,
	last_notebook_tick_by_id: Arc<RwLock<BTreeMap<NotaryId, Tick>>>,
	aux_client: ArgonAux<B, C>,
	notebook_downloader: NotebookDownloader,
	pub(crate) metrics: Arc<Option<ConsensusMetrics<C>>>,
	pub pause_queue_processing: Arc<RwLock<bool>>,
	ticker: Ticker,
	queue_lock: Arc<Mutex<()>>,
	_block: PhantomData<AC>,
	is_solving_blocks: bool,
}

impl<B, C, AC> StateAnchorClient<B::Hash> for NotaryClient<B, C, AC>
where
	B: BlockT,
	C: NotaryApisExt<B, AC> + AuxStore + Send + Sync + 'static,
	AC: Clone + Codec + Send + Sync + 'static,
{
	type Error = Error;

	fn has_block_state(&self, hash: B::Hash) -> bool {
		self.client.has_block_state(hash)
	}

	fn parent_hash(&self, hash: &B::Hash) -> Result<Option<B::Hash>, Self::Error> {
		self.client.parent_hash(hash)
	}
}

impl<B, C, AC> NotaryClient<B, C, AC>
where
	B: BlockT,
	C: NotaryApisExt<B, AC> + AuxStore + Send + Sync + 'static,
	AC: Clone + Codec + Send + Sync + 'static,
{
	pub fn new(
		client: Arc<C>,
		aux_client: ArgonAux<B, C>,
		notebook_downloader: NotebookDownloader,
		metrics: Arc<Option<ConsensusMetrics<C>>>,
		ticker: Ticker,
		is_solving_blocks: bool,
	) -> Self {
		let (tick_voting_power_sender, tick_voting_power_receiver) =
			tracing_unbounded("node::consensus::notebook_tick_stream", 100);

		Self {
			client,
			subscriptions_by_id: Default::default(),
			notary_client_by_id: Default::default(),
			notary_archive_host_by_id: Default::default(),
			notaries_by_id: Default::default(),
			notebook_queue_by_id: Default::default(),
			header_retry_after_by_notary: Default::default(),
			last_notebook_tick_by_id: Default::default(),
			tick_voting_power_sender: Arc::new(Mutex::new(tick_voting_power_sender)),
			tick_voting_power_receiver: Arc::new(Mutex::new(tick_voting_power_receiver)),
			pause_queue_processing: Default::default(),
			aux_client,
			notebook_downloader,
			metrics,
			ticker,
			queue_lock: Arc::new(Mutex::new(())),
			is_solving_blocks,
			_block: PhantomData,
		}
	}

	pub async fn update_notaries(&self, block_hash: &B::Hash) -> Result<(), Error> {
		let notaries = self.client.notaries(*block_hash)?;
		let current_tick = self.client.current_tick(*block_hash)?;
		let mut reconnect_ids = BTreeSet::new();

		{
			let next_notaries_by_id =
				notaries.iter().map(|n| (n.notary_id, n.clone())).collect::<BTreeMap<_, _>>();
			let mut notaries_by_id = self.notaries_by_id.write().await;
			if next_notaries_by_id != *notaries_by_id {
				for notary in &notaries {
					if let Some(existing) = notaries_by_id.get(&notary.notary_id) &&
						existing.meta.hosts[0] != notary.meta.hosts[0]
					{
						reconnect_ids.insert(notary.notary_id);
					}
				}
				*notaries_by_id = next_notaries_by_id.clone();

				let existing_notary_ids =
					self.notary_client_by_id.read().await.keys().copied().collect::<Vec<_>>();
				for id in existing_notary_ids {
					if let Some(entry) = notaries_by_id.get(&id) &&
						Self::should_connect_to_notary(entry)
					{
						continue;
					}
					self.disconnect(&id, None).await;
				}
			}
		}

		for notary in notaries {
			let notary_id = notary.notary_id;
			match notary.state {
				NotaryState::Locked { .. } => {
					// don't reconnect to a locked notary
					continue;
				},
				NotaryState::Reactivated { reprocess_notebook_number } => {
					if let Some(queue) = self.notebook_queue_by_id.write().await.get_mut(&notary_id)
					{
						for (n, body, _) in queue.iter_mut() {
							if *n == reprocess_notebook_number {
								body.take();
								break;
							}
						}
					}
					self.aux_client.reprocess_notebook(notary_id, reprocess_notebook_number)?;
				},
				_ => {},
			}

			// don't connect if exceeded queue depth
			if self.queue_depth(notary_id).await > MAX_QUEUE_DEPTH {
				continue;
			}

			self.disconnect_if_subscription_stale(notary_id, current_tick).await;

			let is_connected =
				self.has_client(notary_id).await && self.has_subscription(notary_id).await;

			if !is_connected || reconnect_ids.contains(&notary_id) {
				info!("Connecting to notary id={notary_id}");
				if let Err(e) = self.connect_to_notary(notary_id).await {
					self.disconnect(
						&notary_id,
						Some(format!("Notary {notary_id} sync failed. {e:?}")),
					)
					.await;
					continue;
				}

				if let Err(e) = self.subscribe_to_notebooks(notary_id).await {
					self.disconnect(
						&notary_id,
						Some(format!("Notary {notary_id} subscription failed. {e:?}")),
					)
					.await;
				}
			}
		}

		Ok(())
	}

	pub async fn next_subscription(
		&self,
		wait_duration: Duration,
	) -> Option<(NotaryId, NotebookNumber)> {
		let now = Instant::now();
		loop {
			if let Some((notary_id, notebook_number)) = self.poll_subscriptions().await {
				return Some((notary_id, notebook_number));
			}
			if now.elapsed() > wait_duration {
				return None;
			}
			// yield thread
			tokio::task::yield_now().await;
		}
	}

	pub async fn poll_subscriptions(&self) -> Option<(NotaryId, NotebookNumber)> {
		let mut subscription_ids =
			self.subscriptions_by_id.read().await.keys().copied().collect::<Vec<_>>();

		// If there are no subscriptions, return early
		if subscription_ids.is_empty() {
			return None;
		}

		// Shuffle the subscriptions to randomize the polling order
		subscription_ids.shuffle(&mut rand::rng());

		// Poll each subscription in the randomized order
		for notary_id in subscription_ids {
			let next = {
				let mut subscriptions = self.subscriptions_by_id.write().await;
				if let Some(sub) = subscriptions.get_mut(&notary_id) {
					sub.as_mut().poll_next(&mut Context::from_waker(noop_waker_ref()))
				} else {
					continue;
				}
			};

			match next {
				Poll::Ready(Some(Ok(download_info))) => {
					let notebook_number = download_info.notebook_number;
					self.last_notebook_tick_by_id
						.write()
						.await
						.insert(notary_id, download_info.tick);
					if let Some(metrics) = self.metrics.as_ref() {
						metrics.notebook_notification_received(
							notary_id,
							download_info.tick,
							&self.ticker,
						);
					}
					if let Ok(did_overflow) =
						self.enqueue_notebook(notary_id, notebook_number, None, None).await &&
						did_overflow
					{
						info!("Overflowed queue for notary {notary_id}");
						self.unsubscribe_if_overflowed(notary_id).await;
					}
					return Some((notary_id, notebook_number));
				},
				Poll::Ready(Some(Err(e))) => self.disconnect(&notary_id, Some(e.to_string())).await,
				Poll::Ready(None) => self.disconnect(&notary_id, None).await, // Subscription ended
				_ => {},
			}
		}
		None
	}

	pub async fn process_queues(
		self: &Arc<Self>,
		importing_with_parent_hash: Option<B::Hash>,
	) -> Result<bool, Error> {
		// Only respect pause flag when running under normal sync.
		// When importing a specific block (e.g. during verification), always allow processing.
		if *self.pause_queue_processing.read().await && importing_with_parent_hash.is_none() {
			return Ok(false);
		}
		let Some(_lock) = self.queue_lock.try_lock().ok() else {
			return Ok(true);
		};
		let is_import_context = importing_with_parent_hash.is_some();
		let best_hash = importing_with_parent_hash.unwrap_or(self.client.best_hash());
		let finalized_hash = if is_import_context {
			match resolve_stateful_hash(
				self.as_ref(),
				self.client.finalized_hash(),
				DEFAULT_STATE_LOOKBACK_DEPTH,
			)? {
				Some(hash) => hash,
				None => return Ok(true),
			}
		} else {
			self.client.finalized_hash()
		};
		if !self.client.has_block_state(finalized_hash) || !self.client.has_block_state(best_hash) {
			return Ok(is_import_context);
		}
		let queued_notaries =
			self.notebook_queue_by_id.read().await.keys().cloned().collect::<Vec<_>>();

		let handles = queued_notaries.into_iter().map(|notary_id| {
			let finalized_notebook_number =
				self.latest_notebook_in_runtime(finalized_hash, notary_id);

			let self_clone: Arc<Self> = Arc::clone(self);
			tokio::spawn(async move {
				let retry_after =
					self_clone.header_retry_after_by_notary.read().await.get(&notary_id).copied();
				if retry_after.is_some_and(|retry_after| retry_after > Instant::now()) {
					return Ok::<_, Error>(true);
				}
				if retry_after.is_some() {
					self_clone.header_retry_after_by_notary.write().await.remove(&notary_id);
				}

				let Some((notebook_number, raw_header, time)) =
					self_clone.get_next(notary_id, finalized_notebook_number).await
				else {
					// `get_next` also returns `None` after requeueing a notebook whose header is
					// still unavailable, so queue depth distinguishes pending work from an empty
					// queue.
					let has_more_work = self_clone.queue_depth(notary_id).await > 0;
					if has_more_work {
						self_clone
							.header_retry_after_by_notary
							.write()
							.await
							.insert(notary_id, Instant::now() + Duration::from_secs(1));
					}
					return Ok::<_, Error>(has_more_work);
				};
				match self_clone
					.process_notebook(
						notary_id,
						notebook_number,
						finalized_notebook_number,
						&best_hash,
						raw_header.clone(),
						time,
					)
					.await
				{
					Ok(()) => {
						let has_more_work = self_clone.queue_depth(notary_id).await > 0;
						trace!(
							"Processed notebook {notebook_number} for notary {notary_id}. More work? {has_more_work}"
						);
						Ok::<_, Error>(has_more_work)
					},
					Err(e) => {
						if matches!(
							e,
							Error::MissingNotebooksError(_) |
								Error::NotebookAuditBeforeTick(_) |
								Error::StateUnavailableError
						) {
							trace!("In queue, re-queuing notebook for notary {notary_id} - {e:?}");
							self_clone
								.enqueue_notebook(
									notary_id,
									notebook_number,
									Some(raw_header),
									Some(time),
								)
								.await?;
							// wait for continue processing
							tokio::time::sleep(Duration::from_secs(1)).await;
							return Ok::<_, Error>(true);
						}
						Err(e)
					},
				}
			})
		});
		let results = join_all(handles).await;

		let mut has_more_work = false;
		for result in results {
			match result {
				Ok(inner_result) => match inner_result {
					Ok(x) => has_more_work = has_more_work || x,
					Err(err) => warn!("Error processing notebooks for a notary {err:?}"),
				},
				Err(join_error) => {
					warn!("Error while processing notary queue - {join_error:?}");
				},
			}
		}
		self.log_queue_depth().await;
		Ok(has_more_work)
	}

	async fn log_queue_depth(&self) {
		if let Some(metrics) = self.metrics.as_ref() {
			let notary_queue = self.notebook_queue_by_id.read().await;
			for (notary_id, queue) in notary_queue.iter() {
				metrics.record_queue_depth(*notary_id, queue.len() as u64);
			}
		}
	}

	async fn queue_depth(&self, notary_id: NotaryId) -> usize {
		let notary_queue = self.notebook_queue_by_id.read().await;
		notary_queue.get(&notary_id).map_or(0usize, |q| q.len())
	}

	async fn get_next(
		&self,
		notary_id: NotaryId,
		finalized_notebook_number: NotebookNumber,
	) -> Option<(NotebookNumber, SignedHeaderBytes, Instant)> {
		let (notebook_number, mut bytes, queue_time) = {
			let mut queues = self.notebook_queue_by_id.write().await;
			let mut next = None;
			let mut finalized_notebooks_trimmed = 0u32;
			let mut queue_range: Range<NotebookNumber> = 0..0;
			while let Some(queue) = queues.get_mut(&notary_id) {
				if queue.is_empty() {
					return None;
				}
				queue_range = Range { start: queue[0].0, end: queue[queue.len() - 1].0 };

				let (notebook_number, bytes, queue_time) = queue.remove(0);
				if notebook_number > finalized_notebook_number {
					next = Some((notebook_number, bytes, queue_time));
					break;
				} else {
					finalized_notebooks_trimmed += 1;
				}
			}

			if tracing::enabled!(tracing::Level::TRACE) {
				tracing::trace!(
					?finalized_notebooks_trimmed,
					notary_id,
					"Dequeuing notebook for notary. Queue: {:?}",
					queue_range,
				);
			}
			next?
		};

		if bytes.is_none() {
			bytes = self.download_header(notary_id, notebook_number, None).await.ok();
		}
		if let Some(bytes) = bytes {
			Some((notebook_number, bytes, queue_time))
		} else {
			self.enqueue_notebook(notary_id, notebook_number, None, Some(queue_time))
				.await
				.ok();
			None
		}
	}

	/// Enqueue the notebook and return true if the queue overflowed
	async fn enqueue_notebook(
		&self,
		notary_id: NotaryId,
		notebook_number: NotebookNumber,
		header_bytes: Option<SignedHeaderBytes>,
		enqueue_time: Option<Instant>,
	) -> Result<bool, Error> {
		let mut notebook_queue_by_id = self.notebook_queue_by_id.write().await;

		let queue = notebook_queue_by_id.entry(notary_id).or_insert_with(Vec::new);
		let entry = queue.iter().position(|(n, _, _)| *n == notebook_number);
		if let Some(index) = entry {
			// only overwrite if missing
			if queue[index].1.is_none() {
				trace!(
					"Overwriting notebook {} header in queue for notary {} with header? {}",
					notebook_number,
					notary_id,
					header_bytes.is_some()
				);
				queue[index].1 = header_bytes;
			}
			Ok(false)
		} else {
			trace!(
				"Queuing notebook {} for notary {} with header? {}",
				notebook_number,
				notary_id,
				header_bytes.is_some()
			);
			// look from back of list since we're normally appending
			let pos = queue
				.iter()
				.rposition(|(n, _, _)| *n < notebook_number)
				.map(|p| p + 1)
				.unwrap_or(0);
			queue.insert(
				pos,
				(notebook_number, header_bytes, enqueue_time.unwrap_or(Instant::now())),
			);

			Ok(queue.len() > MAX_QUEUE_DEPTH)
		}
	}

	async fn unsubscribe_if_overflowed(&self, notary_id: NotaryId) {
		if self.queue_depth(notary_id).await <= MAX_QUEUE_DEPTH {
			return;
		}

		self.subscriptions_by_id.write().await.remove(&notary_id);
	}

	async fn download_header(
		&self,
		notary_id: NotaryId,
		notebook_number: NotebookNumber,
		mut download_url: Option<String>,
	) -> Result<SignedHeaderBytes, Error> {
		let expected_archive_origin =
			self.notary_archive_host_by_id.read().await.get(&notary_id).cloned();
		if download_url.is_none() &&
			let Some(archive_host) = expected_archive_origin.as_ref()
		{
			download_url = Some(get_header_url(archive_host, notary_id, notebook_number));
		}
		self.notebook_downloader
			.get_header(notary_id, notebook_number, download_url, expected_archive_origin)
			.await
			.map_err(|e| {
				Error::NotaryError(format!(
					"Could not get notary {notary_id}, notebook {notebook_number} from notebook downloader - {e:?}"
				))
			})
	}

	async fn download_notebook(
		&self,
		notary_id: NotaryId,
		notebook_number: NotebookNumber,
	) -> Result<NotebookBytes, Error> {
		let expected_archive_origin =
			self.notary_archive_host_by_id.read().await.get(&notary_id).cloned();
		let download_url = if let Some(archive_host) = expected_archive_origin.as_ref() {
			Some(get_notebook_url(archive_host, notary_id, notebook_number))
		} else if self.notebook_downloader.is_strict() {
			None
		} else {
			let client = self.get_or_connect_to_client(notary_id).await.ok();
			if let Some(client) = client {
				client.get_notebook_download_url(notebook_number).await.ok()
			} else {
				None
			}
		};
		let bytes = self
			.notebook_downloader
			.get_body(notary_id, notebook_number, download_url, expected_archive_origin)
			.await
			.map_err(|e| {
				Error::NotaryError(format!(
					"Could not download notebook {notebook_number} from notary {notary_id} - {e:?}"
				))
			})?;
		Ok(bytes)
	}

	async fn connect_to_notary(&self, id: NotaryId) -> Result<(), Error> {
		let client = self.get_or_connect_to_client(id).await?;
		let notebook_meta = client.metadata().await.map_err(|e| {
			Error::NotaryError(format!("Could not get metadata from notary - {e:?}"))
		})?;
		let archive_host = client.get_archive_base_url().await.map_err(|e| {
			Error::NotaryError(format!("Could not get archive host from notary - {e:?}"))
		})?;
		self.notary_archive_host_by_id.write().await.insert(id, archive_host.clone());
		if notebook_meta.last_closed_notebook_number > 0 {
			self.last_notebook_tick_by_id
				.write()
				.await
				.insert(id, notebook_meta.last_closed_notebook_tick);
			self.enqueue_notebook(id, notebook_meta.last_closed_notebook_number, None, None)
				.await?;
		}
		Ok(())
	}

	pub async fn disconnect(&self, notary_id: &NotaryId, reason: Option<String>) {
		info!(
			"Notary client disconnected from notary #{notary_id} (or could not connect). Reason? {reason:?}"
		);
		self.notary_client_by_id.write().await.remove(notary_id);
		self.subscriptions_by_id.write().await.remove(notary_id);
		self.last_notebook_tick_by_id.write().await.remove(notary_id);
	}

	async fn disconnect_if_subscription_stale(&self, notary_id: NotaryId, current_tick: Tick) {
		if !self.has_subscription(notary_id).await {
			return;
		}

		let Some(last_notebook_tick) =
			self.last_notebook_tick_by_id.read().await.get(&notary_id).copied()
		else {
			return;
		};

		let tick_lag = current_tick.saturating_sub(last_notebook_tick);
		if tick_lag <= MAX_NOTEBOOK_SUBSCRIPTION_TICK_LAG {
			return;
		}

		warn!(
			"Disconnecting stale notary subscription. notary_id={notary_id} last_notebook_tick={last_notebook_tick} current_tick={current_tick} tick_lag={tick_lag}",
		);
		self.disconnect(&notary_id, Some("stale notebook subscription".to_string()))
			.await;
	}

	async fn subscribe_to_notebooks(&self, id: NotaryId) -> Result<(), Error> {
		let client = self.get_or_connect_to_client(id).await?;
		let stream: RawHeadersSubscription = client.subscribe_headers().await.map_err(|e| {
			Error::NotaryError(format!("Could not subscribe to notebooks from notary - {e:?}"))
		})?;
		self.subscriptions_by_id.write().await.insert(id, Box::pin(stream));
		Ok(())
	}

	pub async fn process_notebook(
		&self,
		notary_id: NotaryId,
		notebook_number: NotebookNumber,
		finalized_notebook_number: NotebookNumber,
		best_hash: &B::Hash,
		raw_header: SignedHeaderBytes,
		enqueue_time: Instant,
	) -> Result<(), Error> {
		let mut best_hash = *best_hash;
		if notebook_number <= finalized_notebook_number {
			tracing::info!(
				notary_id,
				notebook_number,
				finalized_notebook_number,
				"Skipping audit of finalized notebook.",
			);
			return Ok(());
		}

		let mut latest_notebook_in_runtime = self.latest_notebook_in_runtime(best_hash, notary_id);
		if latest_notebook_in_runtime >= notebook_number {
			let mut counter = 0;
			while latest_notebook_in_runtime >= notebook_number {
				counter += 1;
				// NOTE: if this goes past 256 finalized blocks, it will hit the limit that nodes
				// store by default
				if counter >= 500 {
					return Err(Error::NotaryError(format!(
						"Could not find place to audit this notebook {notebook_number} in runtime"
					)));
				}

				tracing::trace!(
					notary_id,
					notebook_number,
					latest_notebook_in_runtime,
					trying_block_hash = ?best_hash,
					"Checking if we can audit at parent block",
				);
				let Some(parent_hash) = self.client.parent_hash(&best_hash)? else {
					return Err(Error::StateUnavailableError);
				};

				if !self.client.has_block_state(parent_hash) {
					return Err(Error::StateUnavailableError);
				}

				best_hash = parent_hash;
				latest_notebook_in_runtime = self.latest_notebook_in_runtime(best_hash, notary_id);
			}
			tracing::info!(
				notary_id,
				notebook_number,
				latest_notebook_in_runtime,
				at_block_hash = ?best_hash,
				"Will audit notebook at block.",
			);
		}

		let notebook_details = self
			.client
			.decode_signed_raw_notebook_header(&best_hash, raw_header.0.clone())?
			.map_err(|e| {
				Error::NotaryError(format!(
					"Unable to decode notebook header in runtime. Notary={notary_id}, notebook={notebook_number} -> {e:?}"
				))
			})?;

		let tick = notebook_details.tick;

		ensure!(
			notary_id == notebook_details.notary_id,
			Error::NotaryError("Notary ID mismatch".to_string())
		);
		ensure!(
			notebook_number == notebook_details.notebook_number,
			Error::NotaryError("Notebook number mismatch".to_string())
		);

		let audit_result = self.audit_notebook(&best_hash, &notebook_details).await?;
		let runtime_tick = self.client.current_tick(best_hash)?;
		let voting_power = self.aux_client.store_notebook_result(
			audit_result,
			raw_header,
			notebook_details,
			finalized_notebook_number,
			runtime_tick,
		)?;

		if let Some(metrics) = self.metrics.as_ref() {
			metrics.notebook_processed(notary_id, tick, enqueue_time, &self.ticker);
		}

		if self.is_solving_blocks {
			self.tick_voting_power_sender
				.lock()
				.await
				.unbounded_send(voting_power)
				.map_err(|e| {
					Error::NotaryError(format!(
						"Could not send tick state to sender (notary {notary_id}, notebook {notebook_number}) - {e:?}"
					))
				})?;
		}
		Ok(())
	}

	pub async fn verify_notebook_audits(
		self: &Arc<Self>,
		parent_hash: &B::Hash,
		notebook_audit_results: Vec<NotebookAuditResult<NotebookVerifyError>>,
	) -> Result<(), Error> {
		for _ in 0..2 {
			let mut missing_audits_by_notary = BTreeMap::new();
			let notary_ids = self.get_notary_ids().await;
			let mut needs_notary_updates = false;
			for digest_record in &notebook_audit_results {
				let notary_audits =
					self.aux_client.get_notary_audit_history(digest_record.notary_id)?.get();

				let audit = notary_audits.get(&digest_record.notebook_number);

				if let Some(audit) = audit {
					if digest_record.audit_first_failure != audit.audit_first_failure {
						return Err(Error::InvalidNotebookDigest(format!(
							"Notary {}, notebook #{} has an audit mismatch \"{:?}\" with local result. \"{:?}\"",
							digest_record.notary_id,
							digest_record.notebook_number,
							digest_record.audit_first_failure,
							audit.audit_first_failure
						)));
					}
				} else {
					if !notary_ids.contains(&digest_record.notary_id) ||
						!self.has_client(digest_record.notary_id).await
					{
						needs_notary_updates = true;
					}
					self.enqueue_notebook(
						digest_record.notary_id,
						digest_record.notebook_number,
						None,
						None,
					)
					.await?;
					missing_audits_by_notary
						.entry(digest_record.notary_id)
						.or_insert_with(Vec::new)
						.push(digest_record.notebook_number);
				}
			}
			if missing_audits_by_notary.is_empty() {
				return Ok(());
			}

			info!(
				"Notebook digest has missing audits. Will attempt to catchup now. {missing_audits_by_notary:#?}"
			);

			if needs_notary_updates {
				self.update_notaries(parent_hash).await?;
			}

			// Drain queues while missing audits catch up. Keep the old generous lower bound so
			// import verification has time to download and audit notebooks after reconnects.
			let start = Instant::now();
			let wait_time = (missing_audits_by_notary.len() * 5).max(120);

			// if we're importing a specific block, then network syncing should be off
			while self.process_queues(Some(*parent_hash)).await? {
				tokio::time::sleep(Duration::from_millis(30)).await;
				let mut has_more_work = false;
				for (notary_id, audits) in missing_audits_by_notary.iter_mut() {
					let notary_audits = self.aux_client.get_notary_audit_history(*notary_id)?.get();
					audits.retain(|notebook_number| !notary_audits.contains_key(notebook_number));
					if !audits.is_empty() {
						has_more_work = true;
					}
				}
				if !has_more_work {
					break;
				}
				if start.elapsed() > Duration::from_secs(wait_time as u64) {
					warn!("Timed out waiting for missing audits. {missing_audits_by_notary:#?}");
					return Err(Error::UnableToSyncNotary(format!(
						"Could not process all missing audits in {wait_time} seconds"
					)));
				}
			}
		}
		Err(Error::InvalidNotebookDigest(
			"Notebook digest record could not verify all records in local storage".to_string(),
		))
	}

	async fn get_notebook_dependencies(
		&self,
		notary_id: NotaryId,
		notebook_number: NotebookNumber,
		best_hash: &B::Hash,
	) -> Result<Vec<NotaryNotebookAuditSummary>, Error> {
		let mut notebook_dependencies = vec![];
		let mut missing_notebooks = vec![];

		let latest_block_notebook = self.latest_notebook_in_runtime(*best_hash, notary_id);

		// get any missing notebooks
		if latest_block_notebook < notebook_number - 1 {
			let notary_notebooks = self.aux_client.get_audit_summaries(notary_id)?.get();
			for notebook_number_needed in (latest_block_notebook + 1)..notebook_number {
				if let Some(summary) =
					notary_notebooks.iter().find(|s| s.notebook_number == notebook_number_needed)
				{
					notebook_dependencies.push(summary.clone());
				} else {
					missing_notebooks.push(notebook_number_needed);
				}
			}
		}

		if !missing_notebooks.is_empty() {
			for missing in &missing_notebooks {
				self.enqueue_notebook(notary_id, *missing, None, None).await?;
			}
			let notebook_range =
				missing_notebooks[0]..=missing_notebooks[missing_notebooks.len() - 1];
			info!("Missing notebooks for notary {notary_id}. Enqueued: {notebook_range:?}");
			return Err(Error::MissingNotebooksError(format!(
				"Missing notebooks #{notebook_range:?} to audit {notebook_number} for notary {notary_id}"
			)));
		}
		Ok(notebook_dependencies)
	}

	async fn audit_notebook(
		&self,
		best_hash: &B::Hash,
		notebook_details: &NotaryNotebookDetails<B::Hash>,
	) -> Result<NotebookAuditResult<NotebookVerifyError>, Error> {
		let tick = notebook_details.tick;
		let notary_id = notebook_details.notary_id;
		let notebook_number = notebook_details.notebook_number;
		let notebook_dependencies =
			self.get_notebook_dependencies(notary_id, notebook_number, best_hash).await?;
		tracing::trace!(
			notary_id,
			notebook_number,
			best_hash = ?best_hash,
			tick,
			notebook_dependencies = notebook_dependencies.len(),
			"Attempting to audit notebook",
		);

		let full_notebook = self.download_notebook(notary_id, notebook_number).await?;
		tracing::trace!(
			notary_id,
			notebook_number,
			bytes = full_notebook.0.len(),
			"Notebook downloaded.",
		);

		// audit on the best block since we're adding dependencies
		let audit_failure_reason = match self.client.audit_notebook_and_get_votes(
			*best_hash,
			notebook_details.version,
			notary_id,
			notebook_number,
			tick,
			notebook_details.header_hash,
			&full_notebook.0,
			notebook_dependencies.clone(),
			&notebook_details.blocks_with_votes,
		)? {
			Ok(votes) => {
				let vote_count = votes.raw_votes.len();
				self.aux_client.store_votes(tick, votes)?;

				tracing::info!(
					notary_id,
					notebook_number,
					tick,
					"Notebook audit successful. {vote_count} block vote(s).",
				);
				None
			},
			Err(error) => {
				// if this is a catchup notebook error, then it's our problem
				if error == NotebookVerifyError::CatchupNotebooksMissing {
					tracing::warn!(
						notary_id,
						notebook_number,
						?notebook_dependencies,
						?best_hash,
						"Notebook audit failed for notary. Incorrect catchup provided",
					);
					return Err(Error::MissingNotebooksError(format!(
						"Possibly missing notebooks? Invalid catchup notebooks provided to audit. Notary {notary_id}, #{notebook_number}, tick {tick}.",
					)));
				}

				// if audit fails and the tick is greater than the runtime, then we should just
				// signal upwards that this should try again. Once the tick has passed, we'll
				// consider it failed.
				if tick > self.client.current_tick(*best_hash)? {
					return Err(Error::NotebookAuditBeforeTick(format!(
						"Notebook tick is > runtime. Notary={notary_id}, notebook={notebook_number}, tick={tick}"
					)));
				}

				tracing::warn!(
					notary_id,
					notebook_number,
					tick,
					"Notebook audit failed ({})",
					error
				);
				Some(error)
			},
		};

		Ok(NotebookAuditResult {
			notary_id,
			tick,
			notebook_number,
			audit_first_failure: audit_failure_reason,
		})
	}

	fn should_connect_to_notary(notary_record: &NotaryRecordT) -> bool {
		!matches!(notary_record.state, NotaryState::Locked { .. })
	}

	async fn get_notary_ids(&self) -> Vec<NotaryId> {
		self.notaries_by_id.read().await.keys().copied().collect()
	}

	async fn get_notary_host(&self, notary_id: NotaryId) -> Result<String, Error> {
		let notaries = self.notaries_by_id.read().await;
		let record = notaries
			.get(&notary_id)
			.ok_or_else(|| Error::NotaryError("No rpc endpoints found for notary".to_string()))?;
		let host =
			record.meta.hosts.first().ok_or_else(|| {
				Error::NotaryError("No rpc endpoint found for notary".to_string())
			})?;
		host.clone().try_into().map_err(|e| {
			Error::NotaryError(format!(
				"Could not convert host to string for notary {notary_id} - {e:?}"
			))
		})
	}

	async fn get_or_connect_to_client(
		&self,
		notary_id: NotaryId,
	) -> Result<Arc<argon_notary_apis::Client>, Error> {
		if let std::collections::btree_map::Entry::Vacant(e) =
			self.notary_client_by_id.write().await.entry(notary_id)
		{
			let host_str = self.get_notary_host(notary_id).await?;
			let c = argon_notary_apis::create_client(&host_str).await.map_err(|e| {
				Error::NotaryError(format!(
					"Could not connect to notary {notary_id} ({host_str}) for audit - {e:?}"
				))
			})?;
			let c = Arc::new(c);
			e.insert(c.clone());
		}
		self.get_client(notary_id)
			.await
			.ok_or_else(|| Error::NotaryError("Could not connect to notary for audit".to_string()))
	}

	async fn has_client(&self, notary_id: NotaryId) -> bool {
		self.notary_client_by_id.read().await.contains_key(&notary_id)
	}

	async fn has_subscription(&self, notary_id: NotaryId) -> bool {
		self.subscriptions_by_id.read().await.contains_key(&notary_id)
	}

	async fn get_client(&self, notary_id: NotaryId) -> Option<Arc<argon_notary_apis::Client>> {
		self.notary_client_by_id.read().await.get(&notary_id).cloned()
	}

	fn latest_notebook_in_runtime(
		&self,
		block_hash: B::Hash,
		notary_id: NotaryId,
	) -> NotebookNumber {
		if let Ok(latest_notebooks_in_runtime) = self.client.latest_notebook_by_notary(block_hash) &&
			let Some((latest_notebook, _)) = latest_notebooks_in_runtime.get(&notary_id)
		{
			return *latest_notebook;
		}
		0
	}
}

pub async fn get_notebook_header_data<B: BlockT, C, AccountId: Codec>(
	client: &Arc<C>,
	aux_client: &ArgonAux<B, C>,
	parent_hash: &B::Hash,
	voting_schedule: &VotingSchedule,
) -> Result<NotebookHeaderData<NotebookVerifyError>, Error>
where
	C: ProvideRuntimeApi<B> + HeaderBackend<B> + AuxStore + 'static,
	C::Api: NotebookApis<B, NotebookVerifyError>
		+ NotaryApis<B, NotaryRecordT>
		+ BlockSealApis<B, AccountId, BlockSealAuthorityId>,
{
	let latest_notebooks_in_runtime =
		client.runtime_api().latest_notebook_by_notary(*parent_hash)?;
	let mut headers = NotebookHeaderData::default();
	let mut tick_notebooks = vec![];

	const MAX_NOTEBOOKS_PER_NOTARY: u32 = 20;
	let notaries = client.runtime_api().notaries(*parent_hash)?;
	for notary in notaries {
		if matches!(notary.state, NotaryState::Locked { .. }) {
			continue;
		}
		let (latest_runtime_notebook_number, _) =
			latest_notebooks_in_runtime.get(&notary.notary_id).unwrap_or(&(0, 0));
		let (mut notary_headers, tick_notebook) = match aux_client.get_notary_notebooks_for_header(
			notary.notary_id,
			*latest_runtime_notebook_number,
			voting_schedule,
			MAX_NOTEBOOKS_PER_NOTARY,
		) {
			Ok(x) => x,
			Err(e) => {
				error!(
					error = ?e,
					notary_id = notary.notary_id,
					notebook_tick = voting_schedule.notebook_tick(),
					"Error building notary notebooks");
				continue;
			},
		};

		let res = headers
			.notebook_digest
			.notebooks
			.try_append(&mut notary_headers.notebook_digest.notebooks.to_vec());
		if let Err(e) = res {
			error!(
				error = ?e,
				notary_id = notary.notary_id,
				notebook_tick = voting_schedule.notebook_tick(),
				"Error appending notary notebooks to digest"
			);
			break;
		}
		headers.signed_headers.append(&mut notary_headers.signed_headers);
		if let Some(tick_notebook) = tick_notebook {
			tick_notebooks.push(tick_notebook);
		}
	}

	headers.vote_digest = client.runtime_api().create_vote_digest(
		*parent_hash,
		voting_schedule.notebook_tick(),
		tick_notebooks,
	)?;
	Ok(headers)
}

pub struct NotebookDownloader {
	pub archive_hosts: Vec<ArchiveHost>,
	pub trust_mode: DownloadTrustMode,
	pub header_max_bytes: Option<u64>,
	pub notebook_max_bytes: Option<u64>,
}

const DOWNLOAD_TIMEOUT: Duration = Duration::from_secs(60);

impl NotebookDownloader {
	pub fn new<AR, S>(
		archive_hosts: AR,
		trust_mode: DownloadTrustMode,
		header_max_bytes: Option<u64>,
		notebook_max_bytes: Option<u64>,
	) -> Result<Self, Error>
	where
		AR: IntoIterator<Item = S>,
		S: AsRef<str>,
	{
		let archive_hosts = archive_hosts
			.into_iter()
			.map(|host| ArchiveHost::new(host.as_ref().to_string()))
			.collect::<Result<Vec<_>, _>>()
			.map_err(|e| Error::NotaryArchiveError(e.to_string()))?;
		Ok(Self { archive_hosts, trust_mode, header_max_bytes, notebook_max_bytes })
	}

	pub fn is_strict(&self) -> bool {
		matches!(self.trust_mode, DownloadTrustMode::Strict)
	}

	pub async fn get_header(
		&self,
		notary_id: NotaryId,
		notebook_number: NotebookNumber,
		download_url: Option<String>,
		expected_archive_origin: Option<String>,
	) -> Result<SignedHeaderBytes, Error> {
		let path_suffix =
			get_download_path_suffix(DownloadKind::Header, notary_id, notebook_number);
		if let Some(url) = download_url {
			let policy = DownloadPolicy {
				trust_mode: self.trust_mode,
				expected_origin: expected_archive_origin.clone(),
				expected_path_suffix: Some(path_suffix.clone()),
				max_bytes: self.header_max_bytes,
			};
			if let Ok(header) =
				ArchiveHost::download_header_bytes_with_policy(url, DOWNLOAD_TIMEOUT, &policy).await
			{
				return Ok(header);
			}
		}
		for archive_host in &self.archive_hosts {
			let url = archive_host.get_header_url(notary_id, notebook_number);
			let policy = DownloadPolicy {
				trust_mode: self.trust_mode,
				expected_origin: Some(archive_host.url.as_str().to_string()),
				expected_path_suffix: Some(path_suffix.clone()),
				max_bytes: self.header_max_bytes,
			};
			if let Ok(header) =
				ArchiveHost::download_header_bytes_with_policy(url, DOWNLOAD_TIMEOUT, &policy).await
			{
				return Ok(header);
			}
		}
		Err(Error::NotaryError("Could not get header from notary or archive".to_string()))
	}

	/// Get notebook body from notary or archive
	pub async fn get_body(
		&self,
		notary_id: NotaryId,
		notebook_number: NotebookNumber,
		download_url: Option<String>,
		expected_archive_origin: Option<String>,
	) -> Result<NotebookBytes, Error> {
		let path_suffix =
			get_download_path_suffix(DownloadKind::Notebook, notary_id, notebook_number);
		if let Some(url) = download_url {
			let policy = DownloadPolicy {
				trust_mode: self.trust_mode,
				expected_origin: expected_archive_origin.clone(),
				expected_path_suffix: Some(path_suffix.clone()),
				max_bytes: self.notebook_max_bytes,
			};
			if let Ok(body) =
				ArchiveHost::download_notebook_bytes_with_policy(url, DOWNLOAD_TIMEOUT, &policy)
					.await
			{
				return Ok(body);
			}
		}
		for archive_host in &self.archive_hosts {
			let url = archive_host.get_notebook_url(notary_id, notebook_number);
			let policy = DownloadPolicy {
				trust_mode: self.trust_mode,
				expected_origin: Some(archive_host.url.as_str().to_string()),
				expected_path_suffix: Some(path_suffix.clone()),
				max_bytes: self.notebook_max_bytes,
			};
			if let Ok(body) =
				ArchiveHost::download_notebook_bytes_with_policy(url, DOWNLOAD_TIMEOUT, &policy)
					.await
			{
				return Ok(body);
			}
		}
		Err(Error::NotaryError("Could not get body from notary or archive".to_string()))
	}
}

#[cfg(test)]
mod test {
	use super::*;
	use crate::{
		block_creator::prepare_notebook_retry, error::Error, mock_notary::MockNotary,
		notary_client::NotaryApisExt,
	};
	use argon_primitives::{
		notary::{
			NotaryMeta, NotaryNotebookAuditSummary, NotaryNotebookAuditSummaryDetails,
			NotaryNotebookRawVotes, NotaryRecordWithState,
		},
		tick::TickDigest,
		AccountId, ChainTransfer, Digestset, NotaryId, NotebookDigest, NotebookHeader,
		NotebookMeta, NotebookNumber, SignedNotebookHeader,
	};
	use argon_runtime::Block;
	use codec::{Decode, Encode};

	use crate::mock_notary::setup_logs;
	use frame_support::{assert_ok, traits::OnInitialize};
	use sp_blockchain::{ApplyExtrinsicFailed, Error as BlockchainError};
	use sp_core::{bounded_vec, Pair, H256};
	use sp_keyring::Ed25519Keyring;
	use sp_runtime::transaction_validity::InvalidTransaction;
	use std::collections::BTreeMap;

	#[derive(Clone, Default)]
	struct TestNode {
		pub aux: Arc<parking_lot::Mutex<BTreeMap<Vec<u8>, Vec<u8>>>>,
		pub notaries: Arc<parking_lot::Mutex<Vec<NotaryRecordT>>>,
		pub latest_notebook_by_notary:
			Arc<parking_lot::Mutex<BTreeMap<NotaryId, (NotebookNumber, Tick)>>>,
		pub audit_dependencies: Arc<parking_lot::Mutex<Vec<NotaryNotebookAuditSummary>>>,
		#[allow(clippy::type_complexity)]
		pub notebook_audit_votes: Arc<parking_lot::Mutex<Option<Vec<(Vec<u8>, BlockVotingPower)>>>>,
		pub current_tick: Arc<parking_lot::Mutex<Tick>>,
		pub audit_failure: Arc<parking_lot::Mutex<Option<NotebookVerifyError>>>,
		pub block_chain: Arc<parking_lot::Mutex<Vec<H256>>>,
		pub block_latest_notebook: Arc<parking_lot::Mutex<BTreeMap<H256, (NotebookNumber, Tick)>>>,
		pub decode_intercept:
			Arc<parking_lot::Mutex<Option<NotaryNotebookDetails<<Block as BlockT>::Hash>>>>,
		pub decode_intercepted_at_block: Arc<parking_lot::Mutex<Option<<Block as BlockT>::Hash>>>,
		pub block_state_by_hash: Arc<parking_lot::Mutex<BTreeMap<H256, bool>>>,
		pub best_hash: Arc<parking_lot::Mutex<H256>>,
		pub finalized_hash: Arc<parking_lot::Mutex<H256>>,
	}

	impl TestNode {
		fn new() -> Self {
			Self {
				best_hash: Arc::new(parking_lot::Mutex::new(H256::from_slice(&[1; 32]))),
				finalized_hash: Arc::new(parking_lot::Mutex::new(H256::from_slice(&[0; 32]))),
				..Default::default()
			}
		}

		pub fn add_notary(&self, notary: &MockNotary) -> usize {
			let index = self.notaries.lock().len();
			(*self.notaries.lock()).push(NotaryRecordWithState {
				notary_id: notary.notary_id,
				meta: NotaryMeta {
					name: "".into(),
					public: Ed25519Keyring::Bob.public(),
					hosts: bounded_vec![notary.addr.clone().into()],
				},
				meta_updated_block: 1,
				activated_block: 1,
				meta_updated_tick: 1,
				operator_account_id: Ed25519Keyring::Bob.to_account_id(),
				state: NotaryState::Active,
			});
			index
		}

		fn set_best_hash(&self, hash: H256) {
			*self.best_hash.lock() = hash;
		}

		fn set_finalized_hash(&self, hash: H256) {
			*self.finalized_hash.lock() = hash;
		}

		fn set_block_state(&self, hash: H256, has_state: bool) {
			self.block_state_by_hash.lock().insert(hash, has_state);
		}
	}

	impl AuxStore for TestNode {
		fn insert_aux<
			'a,
			'b: 'a,
			'c: 'a,
			I: IntoIterator<Item = &'a (&'c [u8], &'c [u8])>,
			D: IntoIterator<Item = &'a &'b [u8]>,
		>(
			&self,
			insert: I,
			delete: D,
		) -> sc_client_api::blockchain::Result<()> {
			let mut aux = self.aux.lock();
			for (k, v) in insert {
				aux.insert(k.to_vec(), v.to_vec());
			}
			for k in delete {
				aux.remove(*k);
			}
			Ok(())
		}

		fn get_aux(&self, key: &[u8]) -> sc_client_api::blockchain::Result<Option<Vec<u8>>> {
			let aux = self.aux.lock();
			Ok(aux.get(key).cloned())
		}
	}

	impl NotaryApisExt<Block, AccountId> for TestNode {
		fn has_block_state(&self, block_hash: <Block as BlockT>::Hash) -> bool {
			*self.block_state_by_hash.lock().get(&block_hash).unwrap_or(&true)
		}
		fn notaries(&self, _block_hash: H256) -> Result<Vec<NotaryRecordT>, Error> {
			Ok(self.notaries.lock().clone())
		}
		fn latest_notebook_by_notary(
			&self,
			block_hash: <Block as BlockT>::Hash,
		) -> Result<BTreeMap<NotaryId, (NotebookNumber, Tick)>, Error> {
			if let Some((notebook_number, tick)) =
				self.block_latest_notebook.lock().get(&block_hash)
			{
				return Ok(BTreeMap::from_iter(vec![(1, (*notebook_number, *tick))]));
			}
			Ok(self.latest_notebook_by_notary.lock().clone())
		}
		fn current_tick(&self, _block_hash: <Block as BlockT>::Hash) -> Result<Tick, Error> {
			Ok(*self.current_tick.lock())
		}
		fn audit_notebook_and_get_votes(
			&self,
			_block_hash: <Block as BlockT>::Hash,
			_version: u32,
			notary_id: NotaryId,
			notebook_number: NotebookNumber,
			_tick: Tick,
			_header_hash: H256,
			_notebook: &[u8],
			notebook_dependencies: Vec<NotaryNotebookAuditSummary>,
			_blocks_with_votes: &[<Block as BlockT>::Hash],
		) -> Result<Result<NotaryNotebookRawVotes, NotebookVerifyError>, Error> {
			if let Some(err) = self.audit_failure.lock().take() {
				return Ok(Err(err));
			}
			*self.audit_dependencies.lock() = notebook_dependencies;
			let votes = self.notebook_audit_votes.lock().take();
			Ok(Ok(NotaryNotebookRawVotes {
				raw_votes: votes.unwrap_or_default(),
				notary_id,
				notebook_number,
			}))
		}
		fn vote_minimum(&self, _block_hash: <Block as BlockT>::Hash) -> Result<VoteMinimum, Error> {
			Ok(500)
		}
		fn decode_signed_raw_notebook_header(
			&self,
			block_hash: &<Block as BlockT>::Hash,
			raw_header: Vec<u8>,
		) -> Result<Result<NotaryNotebookDetails<<Block as BlockT>::Hash>, DispatchError>, Error>
		{
			if let Some(intercept) = self.decode_intercept.lock().take() {
				self.decode_intercepted_at_block.lock().replace(*block_hash);
				return Ok(Ok(intercept));
			}
			let header = NotebookHeader::decode(&mut raw_header.as_ref())
				.map_err(|_| Error::NotaryError("Unable to decode".to_string()))?;

			let summary = NotaryNotebookAuditSummaryDetails {
				changed_accounts_root: header.changed_accounts_root,
				account_changelist: header.changed_account_origins.clone().to_vec(),
				used_transfers_to_localchain: header
					.chain_transfers
					.iter()
					.filter_map(|t| match t {
						ChainTransfer::ToLocalchain { transfer_id } => Some(*transfer_id),
						_ => None,
					})
					.collect(),
				secret_hash: header.secret_hash,
				block_votes_root: header.block_votes_root,
			};

			Ok(Ok(NotaryNotebookDetails {
				notary_id: header.notary_id,
				notebook_number: header.notebook_number,
				version: header.version as u32,
				tick: header.tick,
				header_hash: header.hash(),
				block_votes_count: header.block_votes_count,
				block_voting_power: header.block_voting_power,
				blocks_with_votes: header.blocks_with_votes.to_vec().clone(),
				raw_audit_summary: summary.encode(),
			}))
		}
		fn best_hash(&self) -> <Block as BlockT>::Hash {
			*self.best_hash.lock()
		}
		fn finalized_hash(&self) -> <Block as BlockT>::Hash {
			*self.finalized_hash.lock()
		}
		fn parent_hash(
			&self,
			hash: &<Block as BlockT>::Hash,
		) -> Result<Option<<Block as BlockT>::Hash>, Error> {
			let block_chain = self.block_chain.lock();
			if let Some(pos) = block_chain.iter().position(|h| h == hash) {
				if pos > 0 {
					return Ok(Some(block_chain[pos - 1]));
				}
				return Ok(None);
			}
			Ok(Some(H256::from_slice(&[3; 32])))
		}
	}

	async fn system() -> (MockNotary, Arc<TestNode>, Arc<NotaryClient<Block, TestNode, AccountId>>)
	{
		let mut test_notary = MockNotary::new(1);
		test_notary.start().await.expect("could not start notary");
		test_notary.state.lock().await.metadata =
			Some(NotebookMeta { last_closed_notebook_number: 0, last_closed_notebook_tick: 0 });
		let archive_host = test_notary.archive_host.clone();

		let client = Arc::new(TestNode::new());
		client.add_notary(&test_notary);
		let aux_client = ArgonAux::new(client.clone());

		let ticker = Ticker::new(2000, 2);

		let notebook_downloader =
			NotebookDownloader::new(vec![archive_host], DownloadTrustMode::Dev, None, None)
				.unwrap();
		let notary_client = NotaryClient::new(
			client.clone(),
			aux_client,
			notebook_downloader,
			Arc::new(None),
			ticker,
			true,
		);
		let notary_client = Arc::new(notary_client);
		(test_notary, client, notary_client)
	}

	#[tokio::test]
	async fn adds_new_notaries() {
		let (test_notary, client, notary_client) = system().await;
		notary_client
			.update_notaries(&client.best_hash())
			.await
			.expect("Could not update notaries");
		assert_eq!(notary_client.notaries_by_id.read().await.len(), 1);
		assert_eq!(notary_client.notary_client_by_id.read().await.len(), 1);
		assert_eq!(notary_client.subscriptions_by_id.read().await.len(), 1);

		test_notary.create_notebook_header(vec![]).await;
		let next = notary_client.next_subscription(Duration::from_millis(500)).await.unwrap();
		assert_eq!(next.0, 1);

		// now mark the notary as audit failed
		(*client.notaries.lock()).get_mut(0).unwrap().state = NotaryState::Locked {
			failed_audit_reason: NotebookVerifyError::InvalidSecretProvided,
			at_tick: 1,
			notebook_number: 1,
		};
		notary_client
			.update_notaries(&client.best_hash())
			.await
			.expect("Could not update notaries");
		assert_eq!(notary_client.notaries_by_id.read().await.len(), 1);
		assert_eq!(notary_client.notary_client_by_id.read().await.len(), 0);
		assert_eq!(notary_client.subscriptions_by_id.read().await.len(), 0);
		test_notary.create_notebook_header(vec![]).await;
		let next = notary_client.next_subscription(Duration::from_millis(500)).await;
		assert!(next.is_none());
	}

	#[tokio::test]
	async fn wont_reconnect_if_queue_depth_exceeded() {
		setup_logs();
		let (test_notary, client, notary_client) = system().await;
		notary_client
			.update_notaries(&client.best_hash())
			.await
			.expect("Could not update notaries");
		assert_eq!(notary_client.notaries_by_id.read().await.len(), 1);
		assert_eq!(notary_client.notary_client_by_id.read().await.len(), 1);
		for i in 0..MAX_QUEUE_DEPTH {
			test_notary.create_notebook_header(vec![]).await;
			notary_client.next_subscription(Duration::from_millis(500)).await;
			assert_eq!(notary_client.queue_depth(1).await, i + 1);
		}

		assert_eq!(notary_client.notebook_queue_by_id.read().await.len(), 1);

		assert_eq!(notary_client.queue_depth(1).await, MAX_QUEUE_DEPTH);
		assert_eq!(notary_client.notary_client_by_id.read().await.len(), 1);
		assert_eq!(notary_client.subscriptions_by_id.read().await.len(), 1);

		test_notary.create_notebook_header(vec![]).await;
		notary_client.next_subscription(Duration::from_millis(500)).await;
		assert_eq!(notary_client.queue_depth(1).await, MAX_QUEUE_DEPTH + 1);
		// should have disconnected subscriptions, but kept notary client
		assert_eq!(notary_client.notary_client_by_id.read().await.len(), 1);
		assert_eq!(notary_client.subscriptions_by_id.read().await.len(), 0);
	}

	#[tokio::test]
	async fn handles_queueing_correctly() {
		let (_test_notary, _client, notary_client) = system().await;
		notary_client
			.enqueue_notebook(1, 3, None, None)
			.await
			.expect("Could not enqueue");
		notary_client
			.enqueue_notebook(1, 1, None, None)
			.await
			.expect("Could not enqueue");
		notary_client
			.enqueue_notebook(1, 2, None, None)
			.await
			.expect("Could not enqueue");
		assert_eq!(
			notary_client
				.notebook_queue_by_id
				.read()
				.await
				.get(&1)
				.unwrap()
				.iter()
				.map(|(n, a, _)| (*n, a.is_some()))
				.collect::<Vec<_>>(),
			vec![(1, false), (2, false), (3, false)]
		);
		let next = notary_client.get_next(1, 0).await;
		assert!(next.is_none());
		assert_eq!(notary_client.notebook_queue_by_id.read().await.get(&1).unwrap().len(), 3);

		notary_client
			.enqueue_notebook(1, 2, Some(Default::default()), None)
			.await
			.expect("Could not enqueue");
		notary_client
			.enqueue_notebook(1, 1, Some(Default::default()), None)
			.await
			.expect("Could not enqueue");

		assert_eq!(
			notary_client
				.notebook_queue_by_id
				.read()
				.await
				.get(&1)
				.unwrap()
				.iter()
				.map(|(n, a, _)| (*n, a.is_some()))
				.collect::<Vec<_>>(),
			vec![(1, true), (2, true), (3, false)]
		);

		notary_client
			.enqueue_notebook(1, 1, None, None)
			.await
			.expect("Could not enqueue");
		assert_eq!(
			notary_client
				.notebook_queue_by_id
				.read()
				.await
				.get(&1)
				.unwrap()
				.iter()
				.map(|(n, a, _)| (*n, a.is_some()))
				.collect::<Vec<_>>(),
			vec![(1, true), (2, true), (3, false)]
		);
		let next = notary_client.get_next(1, 0).await;
		assert!(next.is_some());
	}

	/// Test that if a notary disconnects and then a new block comes in, the client is able to
	/// reconnect in order to retrieve and audit the missing notebooks
	#[tokio::test]
	async fn handles_audit_reconnect() {
		setup_logs();
		let (test_notary, client, notary_client) = system().await;
		notary_client
			.update_notaries(&client.best_hash())
			.await
			.expect("Could not update notaries");

		let mut last = test_notary.create_notebook_header(vec![]).await;
		for _ in 0..12 {
			last = test_notary.create_notebook_header(vec![]).await;
		}

		// disconnect the notary
		notary_client.disconnect(&1, None).await;

		// now simulate a new block coming in
		notary_client
			.verify_notebook_audits(
				&client.best_hash(),
				vec![NotebookAuditResult {
					notary_id: 1,
					tick: last.tick,
					notebook_number: last.notebook_number,
					audit_first_failure: None,
				}],
			)
			.await
			.expect("Could not retrieve missing notebooks");
	}

	#[tokio::test]
	async fn submits_first_failed_notebook_without_successors_or_vote_power() {
		let (test_notary, client, notary_client) = system().await;
		*client.current_tick.lock() = 3;
		notary_client.update_notaries(&client.best_hash()).await.unwrap();

		for notebook_number in 1..=3 {
			let header = test_notary.create_notebook_header(vec![]).await;
			test_notary
				.state
				.lock()
				.await
				.headers
				.get_mut(&notebook_number)
				.unwrap()
				.signature = Ed25519Keyring::Bob.pair().sign(header.hash().as_ref());
			assert_eq!(
				notary_client.next_subscription(Duration::from_millis(500)).await,
				Some((1, notebook_number))
			);
			if notebook_number == 2 {
				*client.audit_failure.lock() = Some(NotebookVerifyError::InvalidBlockVoteList);
			}
			notary_client.process_queues(None).await.unwrap();
		}

		// A restarted author must also submit the failure retained in auxiliary storage.
		let restored_aux = ArgonAux::<Block, _>::new(client.clone());
		for (latest_notebook, notebook_tick, limit, expected_numbers, expected_vote_notebook) in [
			(0, 3, 20, vec![1, 2], None),
			(1, 2, 20, vec![2], None),
			(0, 1, 20, vec![1], Some(1)),
			(0, 3, 1, vec![1], None),
			(2, 3, 20, vec![3], Some(3)),
		] {
			let (headers, vote_notebook) = restored_aux
				.get_notary_notebooks_for_header(
					1,
					latest_notebook,
					&VotingSchedule::on_notebook_tick_state(notebook_tick),
					limit,
				)
				.unwrap();
			let signed_numbers = headers
				.signed_headers
				.iter()
				.map(|raw| {
					SignedNotebookHeader::decode(&mut raw.0.as_slice())
						.unwrap()
						.header
						.notebook_number
				})
				.collect::<Vec<_>>();
			assert_eq!(signed_numbers, expected_numbers);
			assert_eq!(
				headers
					.notebook_digest
					.notebooks
					.iter()
					.map(|n| n.notebook_number)
					.collect::<Vec<_>>(),
				expected_numbers
			);
			assert_eq!(vote_notebook.map(|n| n.notebook_number), expected_vote_notebook);
		}

		let (headers, _) = restored_aux
			.get_notary_notebooks_for_header(1, 1, &VotingSchedule::on_notebook_tick_state(2), 20)
			.unwrap();
		let digest = NotebookDigest::<NotebookVerifyError>::decode(
			&mut headers.notebook_digest.encode().as_slice(),
		)
		.unwrap();
		assert_eq!(
			digest.notebooks[0].audit_first_failure,
			Some(NotebookVerifyError::InvalidBlockVoteList)
		);
		notary_client
			.verify_notebook_audits(&client.best_hash(), digest.notebooks.to_vec())
			.await
			.unwrap();

		// A peer without the cached audit downloads and independently checks the same failure.
		let peer = Arc::new(TestNode {
			aux: Default::default(),
			latest_notebook_by_notary: Arc::new(parking_lot::Mutex::new(BTreeMap::from([(
				1,
				(1, 1),
			)]))),
			audit_failure: Arc::new(parking_lot::Mutex::new(Some(
				NotebookVerifyError::InvalidBlockVoteList,
			))),
			..client.as_ref().clone()
		});
		let peer_notary_client = Arc::new(NotaryClient::<Block, _, AccountId>::new(
			peer.clone(),
			ArgonAux::new(peer.clone()),
			NotebookDownloader::new(
				vec![test_notary.archive_host.clone()],
				DownloadTrustMode::Dev,
				None,
				None,
			)
			.unwrap(),
			Arc::new(None),
			Ticker::new(2000, 2),
			false,
		));
		peer_notary_client
			.verify_notebook_audits(&peer.best_hash(), digest.notebooks.to_vec())
			.await
			.unwrap();

		let mut mismatched_digest = digest;
		mismatched_digest.notebooks[0].audit_first_failure = None;
		assert!(matches!(
			peer_notary_client
				.verify_notebook_audits(&peer.best_hash(), mismatched_digest.notebooks.to_vec())
				.await,
			Err(Error::InvalidNotebookDigest(_))
		));

		// Apply the report with the real runtime and its registered signing-key provider.
		let (runtime_headers, _) = restored_aux
			.get_notary_notebooks_for_header(1, 0, &VotingSchedule::on_notebook_tick_state(2), 20)
			.unwrap();
		for valid_signature in [false, true] {
			sp_io::TestExternalities::default().execute_with(|| {
				use argon_runtime::{Notaries, Notebook, RuntimeOrigin, System, Ticks};
				let operator = Ed25519Keyring::Bob.to_account_id();
				let digests = Digestset::<NotebookVerifyError, AccountId> {
					author: operator.clone(),
					tick: TickDigest(3),
					notebooks: runtime_headers.notebook_digest.clone(),
					block_vote: Default::default(),
					frame_info: Default::default(),
					voting_key: Default::default(),
					fork_power: Default::default(),
				}
				.create_pre_runtime_digest();
				assert_ok!(Notaries::propose(
					RuntimeOrigin::signed(operator.clone()),
					NotaryMeta {
						name: "".into(),
						public: Ed25519Keyring::Bob.public(),
						hosts: Default::default(),
					},
				));
				assert_ok!(Notaries::activate(RuntimeOrigin::root(), operator));
				if !valid_signature {
					sp_io::storage::start_transaction();
				}
				System::initialize(&1, &H256::zero(), &digests);
				Ticks::on_initialize(1);

				let mut signed_headers = runtime_headers
					.signed_headers
					.iter()
					.map(|raw| SignedNotebookHeader::decode(&mut raw.0.as_slice()).unwrap())
					.collect::<Vec<_>>();
				if !valid_signature {
					signed_headers[1].signature =
						Ed25519Keyring::Alice.pair().sign(signed_headers[1].header.hash().as_ref());
					let mut rejected_headers = runtime_headers.clone();
					rejected_headers.signed_headers[1].0 = signed_headers[1].encode();
					assert!(Notebook::submit(RuntimeOrigin::none(), signed_headers).is_err());
					assert_eq!(Notebook::notary_failed_audit_by_id(1), None);
					// Discard the failed proposal's overlay before rebuilding on the same parent.
					sp_io::storage::rollback_transaction();

					let mandatory_error = BlockchainError::ApplyExtrinsicFailed(
						ApplyExtrinsicFailed::Validity(InvalidTransaction::BadMandatory.into()),
					);
					let retry_headers =
						prepare_notebook_retry(rejected_headers.clone(), &mandatory_error).unwrap();
					assert!(
						prepare_notebook_retry(retry_headers.clone(), &mandatory_error).is_none()
					);
					assert!(prepare_notebook_retry(
						rejected_headers,
						&BlockchainError::Backend("test backend error".into()),
					)
					.is_none());

					let mut retry_digests =
						Digestset::<NotebookVerifyError, AccountId>::try_from(digests).unwrap();
					retry_digests.notebooks = retry_headers.notebook_digest;
					System::initialize(
						&1,
						&H256::zero(),
						&retry_digests.create_pre_runtime_digest(),
					);
					Ticks::on_initialize(1);
					let retry_signed_headers = retry_headers
						.signed_headers
						.iter()
						.map(|raw| SignedNotebookHeader::decode(&mut raw.0.as_slice()).unwrap())
						.collect();
					assert_ok!(Notebook::submit(RuntimeOrigin::none(), retry_signed_headers));
					assert_eq!(
						Notebook::latest_notebook_by_notary(),
						BTreeMap::from([(1, (1, 1))])
					);
					assert_eq!(Notebook::notary_failed_audit_by_id(1), None);
					return;
				}

				assert_ok!(Notebook::submit(RuntimeOrigin::none(), signed_headers));
				assert_eq!(Notebook::latest_notebook_by_notary(), BTreeMap::from([(1, (1, 1))]));
				assert_eq!(
					Notebook::notary_failed_audit_by_id(1),
					Some((2, 2, NotebookVerifyError::InvalidBlockVoteList))
				);
			});
		}

		restored_aux
			.get_notary_audit_history(1)
			.unwrap()
			.mutate(|history| {
				let raw = &mut history.get_mut(&2).unwrap().raw_signed_header.0;
				raw.truncate(raw.len() - 64);
			})
			.unwrap();
		let (headers, _) = restored_aux
			.get_notary_notebooks_for_header(1, 0, &VotingSchedule::on_notebook_tick_state(2), 20)
			.unwrap();
		assert_eq!(headers.signed_headers.len(), 1);
		assert_eq!(headers.notebook_digest.notebooks.len(), 1);
		assert_eq!(headers.notebook_digest.notebooks[0].notebook_number, 1);
	}

	#[tokio::test]
	async fn waits_for_pending_headers_during_verify_notebook_audits() {
		let (test_notary, client, notary_client) = system().await;
		notary_client
			.update_notaries(&client.best_hash())
			.await
			.expect("Could not update notaries");

		let parent_hash = client.best_hash();
		let verify = {
			let notary_client = notary_client.clone();
			tokio::spawn(async move {
				notary_client
					.verify_notebook_audits(
						&parent_hash,
						vec![NotebookAuditResult {
							notary_id: 1,
							tick: 1,
							notebook_number: 1,
							audit_first_failure: None,
						}],
					)
					.await
			})
		};

		tokio::time::sleep(Duration::from_millis(100)).await;
		test_notary.create_notebook_header(vec![]).await;

		verify
			.await
			.expect("verify task should complete")
			.expect("pending notebook header should eventually be audited");
	}

	#[tokio::test]
	async fn disconnects_stale_subscription_after_missing_ticks() {
		setup_logs();
		let (mut test_notary, client, notary_client) = system().await;
		notary_client
			.update_notaries(&client.best_hash())
			.await
			.expect("Could not update notaries");

		test_notary.create_notebook_header(vec![]).await;
		let next = notary_client.next_subscription(Duration::from_millis(500)).await.unwrap();
		assert_eq!(next, (1, 1));
		assert_eq!(notary_client.last_notebook_tick_by_id.read().await.get(&1).copied(), Some(1));

		*client.current_tick.lock() = 3;
		notary_client
			.update_notaries(&client.best_hash())
			.await
			.expect("Could not update notaries");
		assert_eq!(notary_client.notary_client_by_id.read().await.len(), 1);
		assert_eq!(notary_client.subscriptions_by_id.read().await.len(), 1);
		assert_eq!(notary_client.last_notebook_tick_by_id.read().await.get(&1).copied(), Some(1));

		test_notary.stop().await;
		*client.current_tick.lock() = 4;
		notary_client
			.update_notaries(&client.best_hash())
			.await
			.expect("Could not update notaries");
		assert_eq!(notary_client.notary_client_by_id.read().await.len(), 0);
		assert_eq!(notary_client.subscriptions_by_id.read().await.len(), 0);
		assert!(notary_client.last_notebook_tick_by_id.read().await.get(&1).is_none());

		test_notary.start().await.expect("could not restart notary");
		client.notaries.lock()[0].meta.hosts = bounded_vec![test_notary.addr.clone().into()];
		notary_client
			.update_notaries(&client.best_hash())
			.await
			.expect("Could not update notaries");
		assert_eq!(notary_client.notary_client_by_id.read().await.len(), 1);
		assert_eq!(notary_client.subscriptions_by_id.read().await.len(), 1);
	}

	#[tokio::test]
	async fn supplies_missing_notebooks_on_audit() {
		let (test_notary, client, notary_client) = system().await;
		notary_client
			.update_notaries(&client.best_hash())
			.await
			.expect("Could not update notaries");

		let result = notary_client
			.get_notebook_dependencies(test_notary.notary_id, 10, &client.best_hash())
			.await
			.expect_err("Should not have all dependencies");
		assert!(matches!(result, Error::MissingNotebooksError(_)),);
		assert_eq!(
			notary_client
				.notebook_queue_by_id
				.read()
				.await
				.get(&1)
				.unwrap()
				.iter()
				.map(|(n, a, _)| (*n, a.is_some()))
				.collect::<Vec<_>>(),
			vec![
				(1, false),
				(2, false),
				(3, false),
				(4, false),
				(5, false),
				(6, false),
				(7, false),
				(8, false),
				(9, false)
			]
		);
		client.latest_notebook_by_notary.lock().insert(1, (8, 1));
		let result = notary_client
			.get_notebook_dependencies(test_notary.notary_id, 10, &client.best_hash())
			.await
			.expect_err("Should have all dependencies");

		// still missing number 9
		assert!(matches!(result, Error::MissingNotebooksError(_)),);
		println!("result: {result}");
		assert!(result.to_string().contains("#9..=9"));

		notary_client.process_queues(None).await.expect("Could not process queues");
		assert_eq!(
			notary_client
				.notebook_queue_by_id
				.read()
				.await
				.get(&1)
				.unwrap()
				.iter()
				.map(|(n, a, _)| { (*n, a.is_some()) })
				.collect::<Vec<_>>(),
			vec![(9, false)]
		);
		for _ in 0..10 {
			test_notary.create_notebook_header(vec![]).await;
		}
		tokio::time::sleep(Duration::from_millis(1010)).await;
		notary_client.process_queues(None).await.expect("Could not process queues");
		let mut rx = notary_client.tick_voting_power_receiver.lock().await;
		let next_rx = rx.next().await.expect("Could not receive");
		assert_eq!(next_rx.0, 9);
		assert_eq!(notary_client.notebook_queue_by_id.read().await.get(&1).unwrap(), &vec![]);
		let result = notary_client
			.get_notebook_dependencies(test_notary.notary_id, 10, &client.best_hash())
			.await
			.expect("Could not retrieve missing notebooks");
		assert_eq!(result.len(), 1);
		assert_eq!(result[0].notebook_number, 9);
	}

	#[tokio::test]
	async fn can_process_notebooks_in_parallel() {
		let (test_notary, client, notary_client) = system().await;
		notary_client
			.update_notaries(&client.best_hash())
			.await
			.expect("Could not update notaries");

		let mut test_notary2 = MockNotary::new(2);
		test_notary2.start().await.expect("could not start notary");
		client.add_notary(&test_notary2);
		test_notary.create_notebook_header(vec![]).await;
		test_notary2.create_notebook_header(vec![]).await;

		notary_client.next_subscription(Duration::from_millis(500)).await;
		assert_eq!(notary_client.queue_depth(1).await, 1);
		assert!(notary_client.notebook_queue_by_id.read().await.get(&2).is_none());
		notary_client.process_queues(None).await.expect("Could not process queues");
		assert_eq!(notary_client.queue_depth(1).await, 0);
		assert!(notary_client.notebook_queue_by_id.read().await.get(&2).is_none());

		let next_rx = notary_client
			.tick_voting_power_receiver
			.lock()
			.await
			.next()
			.await
			.expect("Could not receive");
		assert_eq!(next_rx, (1, 0, 1));

		notary_client
			.update_notaries(&client.best_hash())
			.await
			.expect("Could not update notaries");
		assert_eq!(notary_client.notary_client_by_id.read().await.len(), 2);
		assert_eq!(notary_client.subscriptions_by_id.read().await.len(), 2);

		test_notary.create_notebook_header(vec![]).await;
		test_notary2.create_notebook_header(vec![]).await;

		notary_client
			.next_subscription(Duration::from_millis(500))
			.await
			.expect("Could not get next");
		notary_client
			.next_subscription(Duration::from_millis(500))
			.await
			.expect("Could not get next");

		assert_eq!(notary_client.queue_depth(1).await, 1);
		assert_eq!(notary_client.notebook_queue_by_id.read().await.get(&1).unwrap()[0].0, 2);
		assert_eq!(notary_client.notebook_queue_by_id.read().await.get(&2).unwrap().len(), 2);
		assert_eq!(notary_client.notebook_queue_by_id.read().await.get(&2).unwrap()[0].0, 1);
		// should process one from each notary
		notary_client.process_queues(None).await.expect("Could not process queues");
		assert_eq!(notary_client.queue_depth(1).await, 0);
		assert_eq!(notary_client.notebook_queue_by_id.read().await.get(&2).unwrap().len(), 1);
	}

	#[tokio::test]
	async fn skips_queue_processing_when_finalized_lacks_state() {
		let (test_notary, client, notary_client) = system().await;
		notary_client
			.update_notaries(&client.best_hash())
			.await
			.expect("Could not update notaries");

		test_notary.create_notebook_header(vec![]).await;
		notary_client
			.next_subscription(Duration::from_millis(500))
			.await
			.expect("Could not get next");
		assert_eq!(notary_client.queue_depth(1).await, 1);

		let block_0 = H256::from_slice(&[0; 32]);
		let block_1 = H256::from_slice(&[1; 32]);
		let block_2 = H256::from_slice(&[2; 32]);
		client.block_chain.lock().append(&mut vec![block_0, block_1, block_2]);
		client.set_best_hash(block_2);
		client.set_finalized_hash(block_1);
		client.set_block_state(block_2, true);
		client.set_block_state(block_1, false);
		client.set_block_state(block_0, true);

		let has_more_work =
			notary_client.process_queues(None).await.expect("Could not process queues");
		assert!(!has_more_work);
		assert_eq!(notary_client.queue_depth(1).await, 1);
	}

	#[tokio::test]
	async fn skips_queue_processing_when_best_lacks_state_even_if_ancestor_has_state() {
		let (test_notary, client, notary_client) = system().await;
		notary_client
			.update_notaries(&client.best_hash())
			.await
			.expect("Could not update notaries");

		test_notary.create_notebook_header(vec![]).await;
		notary_client
			.next_subscription(Duration::from_millis(500))
			.await
			.expect("Could not get next");
		assert_eq!(notary_client.queue_depth(1).await, 1);

		let block_0 = H256::from_slice(&[0; 32]);
		let block_1 = H256::from_slice(&[1; 32]);
		let block_2 = H256::from_slice(&[2; 32]);
		client.block_chain.lock().append(&mut vec![block_0, block_1, block_2]);
		client.set_best_hash(block_2);
		client.set_finalized_hash(block_0);
		client.set_block_state(block_2, false);
		client.set_block_state(block_1, true);
		client.set_block_state(block_0, true);

		client.decode_intercept.lock().replace(NotaryNotebookDetails {
			notary_id: 1,
			notebook_number: 1,
			version: 1,
			tick: 1,
			header_hash: H256::from_slice(&[9; 32]),
			block_votes_count: 0,
			block_voting_power: 0,
			blocks_with_votes: vec![],
			raw_audit_summary: vec![],
		});

		let has_more_work =
			notary_client.process_queues(None).await.expect("Could not process queues");
		assert!(!has_more_work);
		assert_eq!(notary_client.queue_depth(1).await, 1);
		assert_eq!(*client.decode_intercepted_at_block.lock(), None);
	}

	#[tokio::test]
	async fn paused_queue_processing_returns_false_and_keeps_queue() {
		let (test_notary, client, notary_client) = system().await;
		notary_client
			.update_notaries(&client.best_hash())
			.await
			.expect("Could not update notaries");

		test_notary.create_notebook_header(vec![]).await;
		notary_client
			.next_subscription(Duration::from_millis(500))
			.await
			.expect("Could not get next");
		assert_eq!(notary_client.queue_depth(1).await, 1);

		*notary_client.pause_queue_processing.write().await = true;

		let has_more_work =
			notary_client.process_queues(None).await.expect("Could not process queues");
		assert!(!has_more_work);
		assert_eq!(notary_client.queue_depth(1).await, 1);
	}

	#[tokio::test]
	async fn keeps_import_catchup_active_when_state_is_missing() {
		let (test_notary, client, notary_client) = system().await;
		notary_client
			.update_notaries(&client.best_hash())
			.await
			.expect("Could not update notaries");

		test_notary.create_notebook_header(vec![]).await;
		notary_client
			.next_subscription(Duration::from_millis(500))
			.await
			.expect("Could not get next");
		assert_eq!(notary_client.queue_depth(1).await, 1);

		let block_0 = H256::from_slice(&[0; 32]);
		let block_1 = H256::from_slice(&[1; 32]);
		let block_2 = H256::from_slice(&[2; 32]);
		client.block_chain.lock().append(&mut vec![block_0, block_1, block_2]);
		client.set_best_hash(block_2);
		client.set_finalized_hash(block_0);
		client.set_block_state(block_0, true);
		client.set_block_state(block_1, true);
		client.set_block_state(block_2, false);

		let has_more_work = notary_client
			.process_queues(Some(block_2))
			.await
			.expect("Could not process queues");
		assert!(has_more_work);
		assert_eq!(notary_client.queue_depth(1).await, 1);
	}

	#[tokio::test]
	async fn unavailable_notary_backs_off_without_delaying_other_notaries() {
		let (test_notary, client, notary_client) = system().await;
		notary_client
			.update_notaries(&client.best_hash())
			.await
			.expect("Could not update notaries");

		let mut test_notary2 = MockNotary::new(2);
		test_notary2.start().await.expect("could not start notary");
		test_notary2.create_notebook_header(vec![]).await;
		client.add_notary(&test_notary2);
		notary_client
			.update_notaries(&client.best_hash())
			.await
			.expect("Could not update notaries");

		notary_client
			.enqueue_notebook(1, 1, None, None)
			.await
			.expect("Could not enqueue unavailable notebook");
		notary_client
			.enqueue_notebook(2, 1, None, None)
			.await
			.expect("Could not enqueue available notebook");

		let started = Instant::now();
		let has_more_work =
			notary_client.process_queues(None).await.expect("Could not process queues");

		assert!(has_more_work);
		assert!(started.elapsed() < Duration::from_millis(900));
		assert_eq!(notary_client.queue_depth(1).await, 1);
		assert_eq!(notary_client.queue_depth(2).await, 0);

		test_notary.create_notebook_header(vec![]).await;
		assert!(notary_client.process_queues(None).await.expect("Could not process queues"));
		assert_eq!(notary_client.queue_depth(1).await, 1);

		tokio::time::sleep(Duration::from_millis(1010)).await;
		assert!(!notary_client.process_queues(None).await.expect("Could not process queues"));
		assert_eq!(notary_client.queue_depth(1).await, 0);
		test_notary2.stop().await;
	}

	#[tokio::test]
	async fn uses_stateful_finalized_ancestor_during_import_catchup() {
		let (test_notary, client, notary_client) = system().await;
		notary_client
			.update_notaries(&client.best_hash())
			.await
			.expect("Could not update notaries");

		test_notary.create_notebook_header(vec![]).await;
		notary_client
			.next_subscription(Duration::from_millis(500))
			.await
			.expect("Could not get next");
		assert_eq!(notary_client.queue_depth(1).await, 1);

		let block_0 = H256::from_slice(&[0; 32]);
		let block_1 = H256::from_slice(&[1; 32]);
		let block_2 = H256::from_slice(&[2; 32]);
		client.block_chain.lock().append(&mut vec![block_0, block_1, block_2]);
		client.set_best_hash(block_2);
		client.set_finalized_hash(block_1);
		client.set_block_state(block_0, true);
		client.set_block_state(block_1, false);
		client.set_block_state(block_2, true);

		client.decode_intercept.lock().replace(NotaryNotebookDetails {
			notary_id: 1,
			notebook_number: 1,
			version: 1,
			tick: 1,
			header_hash: H256::from_slice(&[9; 32]),
			block_votes_count: 0,
			block_voting_power: 0,
			blocks_with_votes: vec![],
			raw_audit_summary: vec![],
		});

		let has_more_work = notary_client
			.process_queues(Some(block_2))
			.await
			.expect("Could not process queues");
		assert!(!has_more_work);
		assert_eq!(notary_client.queue_depth(1).await, 0);
		assert_eq!(*client.decode_intercepted_at_block.lock(), Some(block_2));
	}

	#[tokio::test]
	async fn requeues_notebooks_failing_audit_before_tick() {
		let (test_notary, client, notary_client) = system().await;
		notary_client
			.update_notaries(&client.best_hash())
			.await
			.expect("Could not update notaries");

		test_notary.create_notebook_header(vec![]).await;
		test_notary.create_notebook_header(vec![]).await;
		test_notary.create_notebook_header(vec![]).await;

		notary_client
			.next_subscription(Duration::from_millis(500))
			.await
			.expect("Could not get next");
		notary_client
			.next_subscription(Duration::from_millis(500))
			.await
			.expect("Could not get next");
		assert_eq!(notary_client.queue_depth(1).await, 2);
		notary_client
			.next_subscription(Duration::from_millis(500))
			.await
			.expect("Could not get next");
		assert_eq!(notary_client.queue_depth(1).await, 3);

		notary_client.process_queues(None).await.expect("Could not process queues");
		notary_client.process_queues(None).await.expect("Could not process queues");
		assert_eq!(notary_client.queue_depth(1).await, 1);

		*client.current_tick.lock() = 2;
		client
			.audit_failure
			.lock()
			.replace(NotebookVerifyError::InvalidChainTransfersList);
		notary_client.process_queues(None).await.expect("Could not process queues");
		assert_eq!(notary_client.queue_depth(1).await, 1);
	}

	#[tokio::test]
	async fn finds_correct_parent_if_already_audited() {
		let (_test_notary, client, notary_client) = system().await;
		notary_client
			.update_notaries(&client.best_hash())
			.await
			.expect("Could not update notaries");

		let block_0 = H256::from_slice(&[0; 32]);
		let block_1 = H256::from_slice(&[1; 32]);
		let block_2 = H256::from_slice(&[2; 32]);
		let block_3 = H256::from_slice(&[3; 32]);
		let block_4 = H256::from_slice(&[4; 32]);

		client
			.block_chain
			.lock()
			.append(&mut vec![block_0, block_1, block_2, block_3, block_4]);
		client.block_latest_notebook.lock().insert(block_0, (1, 1));
		client.block_latest_notebook.lock().insert(block_1, (2, 1));
		client.block_latest_notebook.lock().insert(block_2, (2, 1));
		client.block_latest_notebook.lock().insert(block_3, (3, 1));
		client.block_latest_notebook.lock().insert(block_4, (3, 1));

		client.decode_intercept.lock().replace(NotaryNotebookDetails {
			notary_id: 1,
			notebook_number: 3,
			version: 1,
			tick: 1,
			header_hash: H256::from_slice(&[1; 32]),
			block_votes_count: 0,
			block_voting_power: 0,
			blocks_with_votes: vec![],
			raw_audit_summary: vec![],
		});
		let _ = notary_client
			.process_notebook(
				1,
				3,
				2,
				&H256::from_slice(&[4; 32]),
				SignedHeaderBytes(vec![]),
				Instant::now(),
			)
			.await;

		let attempted_decode_at = client.decode_intercepted_at_block.lock().take();
		assert_eq!(attempted_decode_at, Some(block_2));
	}
}
