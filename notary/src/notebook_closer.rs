use crate::{
	notary_metrics::NotaryMetrics,
	s3_archive::S3Archive,
	server::NotebookHeaderInfo,
	stores::{
		notebook::{NotebookBytes, NotebookStore},
		notebook_audit_failure::NotebookAuditFailureStore,
		notebook_header::NotebookHeaderStore,
		notebook_status::{NotebookFinalizationStep, NotebookStatusStore},
		registered_key::RegisteredKeyStore,
		BoxFutureResult,
	},
};
use argon_notary_apis::error::Error;
use argon_primitives::{
	tick::{Tick, Ticker},
	AccountId, NotaryId, NotebookNumber, NotebookVersionPolicy, SignedNotebookHeader,
	NOTEBOOK_VERSION,
};
use futures::FutureExt;
use polkadot_sdk::*;
use sc_utils::notification::NotificationSender;
use sp_core::{ed25519, H256};
use sp_keystore::KeystorePtr;
use sqlx::{postgres::PgListener, Error as SqlxError, PgPool};
use std::{
	sync::Arc,
	time::{Duration, Instant},
};
use tokio::{sync::RwLock, task::JoinHandle};

pub const NOTARY_KEYID: sp_core::crypto::KeyTypeId = sp_core::crypto::KeyTypeId(*b"nota");

#[derive(Clone)]
pub struct NotebookCloser {
	pub pool: PgPool,
	pub keystore: KeystorePtr,
	pub notary_id: NotaryId,
	pub operator_account_id: AccountId,
	pub ticker: Ticker,
	pub s3_buckets: S3Archive,
	pub notary_metrics: Arc<NotaryMetrics>,
	pub notebook_version_policy: Arc<RwLock<NotebookVersionPolicy>>,
}

pub struct FinalizedNotebookHeaderListener {
	pool: PgPool,
	completed_notebook_sender: NotificationSender<NotebookHeaderInfo>,
	last_notebook_number: NotebookNumber,
	listener: PgListener,
	notification_timeout: Duration,
}
impl FinalizedNotebookHeaderListener {
	pub async fn connect(
		pool: PgPool,
		completed_notebook_sender: NotificationSender<NotebookHeaderInfo>,
		notification_timeout: Duration,
	) -> anyhow::Result<Self> {
		let last_notebook_number =
			NotebookHeaderStore::latest(&pool).await?.last_closed_notebook_number;
		let listener = Self::connect_listener(&pool).await?;

		Ok(Self {
			pool,
			completed_notebook_sender,
			last_notebook_number,
			listener,
			notification_timeout,
		})
	}

	async fn connect_listener(pool: &PgPool) -> anyhow::Result<PgListener> {
		let mut listener = PgListener::connect_with(pool).await?;
		listener.listen("notebook_finalized").await?;
		Ok(listener)
	}

	pub async fn next(&mut self) -> anyhow::Result<Option<SignedNotebookHeader>> {
		let notification =
			match tokio::time::timeout(self.notification_timeout, self.listener.recv()).await {
				Ok(notification) => notification?,
				Err(_) => {
					tracing::warn!(
					"No finalized notebook notifications received for {:?}; reconnecting listener",
					self.notification_timeout
				);
					self.try_reconnect().await?;
					return Ok(None);
				},
			};
		let notebook_number = notification
			.payload()
			.parse()
			.map_err(|e| anyhow::anyhow!("Error parsing notified notebook number {e:?}"))?;

		if notebook_number <= self.last_notebook_number {
			return Ok(None);
		}

		Ok(Some(self.notify_closed_notebook(notebook_number).await?))
	}

	async fn notify_closed_notebook(
		&mut self,
		notebook_number: NotebookNumber,
	) -> anyhow::Result<SignedNotebookHeader> {
		let header = NotebookHeaderStore::load_with_signature(&self.pool, notebook_number).await?;
		let hash = header.header.hash();

		self.completed_notebook_sender.notify(|| Ok((header.clone(), hash))).map_err(
			|e: anyhow::Error| {
				anyhow::anyhow!("Error sending completed notebook notification {e:?}")
			},
		)?;

		self.last_notebook_number = header.header.notebook_number;

		Ok(header)
	}

	async fn reconnect(&mut self, delay: Duration) -> anyhow::Result<()> {
		loop {
			match self.try_reconnect().await {
				Ok(()) => return Ok(()),
				Err(e) => {
					tracing::error!(
						"Error reconnecting finalized notebook header listener {:?}",
						e
					);
					if is_closed_pool_error(&e) {
						return Err(e);
					}

					tokio::time::sleep(delay).await;
				},
			}
		}
	}

	async fn try_reconnect(&mut self) -> anyhow::Result<()> {
		self.listener = Self::connect_listener(&self.pool).await?;

		let latest = NotebookHeaderStore::latest(&self.pool).await?;
		if latest.last_closed_notebook_number > self.last_notebook_number {
			self.notify_closed_notebook(latest.last_closed_notebook_number).await?;
		}

		Ok(())
	}

	pub async fn create_task(&'_ mut self) -> anyhow::Result<()> {
		loop {
			match self.next().await {
				Ok(Some(_)) | Ok(None) => (),
				Err(e) => {
					tracing::error!("Error listening for finalized notebook header {:?}", e);
					if is_closed_pool_error(&e) {
						return Err(e);
					}
					self.reconnect(Duration::from_secs(1)).await?;
				},
			}
		}
	}
}

fn is_closed_pool_error(error: &anyhow::Error) -> bool {
	error
		.chain()
		.filter_map(|source| source.downcast_ref::<SqlxError>())
		.any(|source| matches!(source, SqlxError::PoolClosed))
}

type NotebookCloserHandles = (JoinHandle<anyhow::Result<()>>, JoinHandle<anyhow::Result<()>>);
#[allow(clippy::too_many_arguments)]
pub fn spawn_notebook_closer(
	pool: PgPool,
	notary_id: NotaryId,
	operator_account_id: AccountId,
	keystore: KeystorePtr,
	ticker: Ticker,
	completed_notebook_sender: NotificationSender<NotebookHeaderInfo>,
	s3_buckets: S3Archive,
	notary_metrics: Arc<NotaryMetrics>,
	notebook_version_policy: Arc<RwLock<NotebookVersionPolicy>>,
) -> anyhow::Result<NotebookCloserHandles> {
	let notification_timeout = Duration::from_millis(ticker.tick_duration_millis.saturating_mul(2));
	let pool1 = pool.clone();
	let handle_1 = tokio::spawn(async move {
		let mut notebook_closer = NotebookCloser {
			pool: pool1,
			notary_id,
			keystore,
			operator_account_id,
			ticker,
			s3_buckets,
			notary_metrics,
			notebook_version_policy,
		};
		notebook_closer.create_task().await?;
		Ok(())
	});

	let handle_2 = tokio::spawn(async move {
		let mut listener = FinalizedNotebookHeaderListener::connect(
			pool,
			completed_notebook_sender,
			notification_timeout,
		)
		.await?;
		listener.create_task().await?;
		Ok(())
	});
	Ok((handle_1, handle_2))
}

impl NotebookCloser {
	pub async fn create_task(&'_ mut self) -> anyhow::Result<(), Error> {
		loop {
			self.check_required_notebook_version(self.ticker.current()).await?;
			let has_failed_audit =
				match NotebookAuditFailureStore::has_unresolved_audit_failure(&self.pool).await {
					Ok(has_failed_audit) => has_failed_audit,
					Err(e) => {
						tracing::error!("Error checking for unresolved audit failure {:?}", e);
						if is_closed_database_error(&e) {
							return Err(e);
						}
						tokio::time::sleep(Duration::from_secs(1)).await;
						continue;
					},
				};

			if let Some(has_failed_audit) = has_failed_audit {
				tracing::error!(
					"This notary has a failed audit. Need to shut down processing. Notebook={}, Reason={}",
					has_failed_audit.notebook_number,
					has_failed_audit.failure_reason
				);
				return Err(Error::NotaryFailedAudit(has_failed_audit.notebook_number as _));
			}
			self.iterate_notebook_close_loop().await;
			let tick = self.ticker.current();
			let next_tick = self.ticker.time_for_tick(tick + 1);
			let loop_millis = if self.ticker.tick_duration_millis <= 2000 { 200 } else { 1000 };
			let sleep = next_tick.min(loop_millis) + 1;
			tokio::time::sleep(Duration::from_millis(sleep)).await;
		}
	}

	pub(super) async fn iterate_notebook_close_loop(&mut self) {
		if let Err(e) = &self.try_rotate_notebook().await {
			tracing::error!("Error rotating notebook: {:?}", e);
		}
		if let Err(e) = self.try_close_notebook().await {
			tracing::error!("Error closing open notebook: {:?}", e);
		}
	}

	pub(super) fn try_rotate_notebook(&self) -> BoxFutureResult<'_, ()> {
		async move {
			let mut tx = self.pool.begin().await?;
			// NOTE: must rotate existing first. The db has a constraint to only allow a single open
			// notebook at a time.
			let notebook_number = match NotebookStatusStore::step_up_expired_open(&mut tx).await? {
				Some(notebook_number) => notebook_number,
				None => return Ok(()),
			};
			let next_notebook = notebook_number + 1u32;
			let tick = self.ticker.current();
			let end_time = self.ticker.time_for_tick(tick + 1);

			NotebookHeaderStore::create(&mut tx, self.notary_id, next_notebook, tick, end_time)
				.await?;

			tx.commit().await?;
			Ok(())
		}
		.boxed()
	}

	pub(super) fn try_close_notebook(&mut self) -> BoxFutureResult<'_, ()> {
		async move {
			let start_time = Instant::now();
			let mut tx = self.pool.begin().await?;
			let (notebook_number, tick) =
				match NotebookStatusStore::find_and_lock_ready_for_close(&mut tx).await? {
					Some(notebook_number) => notebook_number,
					None => return Ok(()),
				};

			self.check_required_notebook_version(tick).await?;
			NotebookHeaderStore::get_or_create_secret(&mut tx, notebook_number).await?;
			tx.commit().await?;

			// The secret must survive a later upload or completion-commit failure.
			let mut tx = self.pool.begin().await?;
			let ready = NotebookStatusStore::find_and_lock_ready_for_close(&mut tx).await?;
			if ready != Some((notebook_number, tick)) {
				return Ok(());
			}
			let public = RegisteredKeyStore::get_valid_public(&mut *tx, tick).await?;
			let NotebookBytes { signed_header, notebook } = NotebookStore::close_notebook(
				&mut tx,
				notebook_number,
				tick,
				public,
				self.operator_account_id.clone(),
				&self.keystore,
			)
			.await?;
			let header_bytes = signed_header.len();
			let notebook_bytes = notebook.len();

			self.s3_buckets.put_notebook(notebook_number, notebook).await?;
			self.s3_buckets.put_header(notebook_number, signed_header).await?;

			NotebookStatusStore::next_step(
				&mut *tx,
				notebook_number,
				NotebookFinalizationStep::ReadyForClose,
			)
			.await?;
			tx.commit().await?;

			let expected_tick_time = self
				.ticker
				.duration_after_tick_ends(tick)
				.saturating_sub(Duration::from_millis(self.ticker.tick_duration_millis));
			let time_after_tick = expected_tick_time.as_micros();
			self.notary_metrics.on_notebook_close(
				Instant::now(),
				start_time,
				time_after_tick,
				notebook_bytes,
				header_bytes,
			);

			Ok(())
		}
		.boxed()
	}
	async fn check_required_notebook_version(&self, tick: Tick) -> Result<(), Error> {
		let required_version = self.notebook_version_policy.read().await.required_version_at(tick);
		if required_version > NOTEBOOK_VERSION {
			return Err(Error::UnsupportedNotebookVersion {
				required_version,
				supported_version: NOTEBOOK_VERSION,
			});
		}
		Ok(())
	}
}

fn is_closed_database_error(error: &Error) -> bool {
	matches!(error, Error::Database(message) if message.contains("pool closed"))
}

pub fn notary_sign(
	keystore: &KeystorePtr,
	public: &ed25519::Public,
	hash: &H256,
) -> anyhow::Result<ed25519::Signature, Error> {
	let sig = keystore
		.ed25519_sign(NOTARY_KEYID, public, &hash[..])
		.map_err(|e| {
			Error::InternalError(format!(
				"Unable to sign notebook header for submission to mainchain {e}"
			))
		})?
		.unwrap_or_else(|| {
			panic!(
				"Could not sign the notebook header. Ensure the notary key {public:?} is installed in the keystore"
			)
		});
	Ok(sig)
}

#[cfg(test)]
mod tests {
	use anyhow::{anyhow, bail};
	use chrono::{Duration as ChronoDuration, Utc};
	use frame_support::assert_ok;
	use futures::{task::noop_waker_ref, StreamExt};
	use prometheus::Registry;
	use sp_core::{bounded_vec, crypto::AccountId32, ed25519::Public, sr25519::Signature, Pair};
	use sp_keyring::{
		sr25519::Keyring,
		Sr25519Keyring,
		Sr25519Keyring::{Alice, Bob, Ferdie},
	};
	use sp_keystore::{testing::MemoryKeystore, Keystore, KeystoreExt};
	use sqlx::PgPool;
	use std::{
		future::Future,
		net::{IpAddr, SocketAddr},
		pin::Pin,
		sync::Arc,
		task::{Context, Poll},
		time::Duration,
	};
	use subxt::{blocks::Block, tx::TxProgress};
	use tokio::sync::Mutex;

	use super::*;
	use crate::{
		block_watch::spawn_block_sync,
		notebook_closer::NOTARY_KEYID,
		server::NotebookHeaderStream,
		stores::{notarizations::NotarizationsStore, notebook_status::NotebookStatusStore},
		NotaryServer,
	};
	use argon_client::{
		api,
		api::{
			runtime_types,
			runtime_types::{
				argon_primitives::notary::NotaryMeta, argon_runtime::RuntimeCall,
				pallet_notaries::pallet::Call as NotaryCall,
			},
			storage, tx,
		},
		conversion::SubxtRuntime,
		signer::Sr25519Signer,
		ArgonConfig, ArgonOnlineClient, FetchAt, MainchainClient, ReconnectingClient,
		TxInBlockWithEvents,
	};
	use argon_notary_apis::localchain::BalanceChangeResult;
	use argon_notary_audit::VerifyError;
	use argon_primitives::{
		fork_power::ForkPower,
		host::Host,
		prelude::*,
		AccountOrigin,
		AccountType::{Deposit, Tax},
		ArgonDigests, BalanceChange, BalanceProof, BalanceTip, BlockSealDigest, BlockVote,
		BlockVoteDigest, Domain, DomainHash, DomainTopLevel, HashOutput, MerkleProof,
		NoteType::{ChannelHoldClaim, ChannelHoldSettle},
		NotebookDigest, ParentVotingKeyDigest, SignedNotebookHeader, TransferToLocalchainId,
		VotingSchedule, DOMAIN_LEASE_COST,
	};
	use argon_testing::start_argon_test_node;
	use serial_test::serial;

	#[sqlx::test]
	async fn test_silent_listener_reconnects_and_publishes_latest_closed_notebook(
		pool: PgPool,
	) -> anyhow::Result<()> {
		let keystore = MemoryKeystore::new();
		let keystore = KeystoreExt::new(keystore);
		let notary_key =
			keystore.ed25519_generate_new(NOTARY_KEYID, None).expect("should have a key");

		create_closed_notebook(&pool, &keystore, &notary_key, 1).await?;

		let (completed_notebook_sender, completed_notebook_stream) =
			NotebookHeaderStream::channel();
		let mut listener = FinalizedNotebookHeaderListener::connect(
			pool.clone(),
			completed_notebook_sender,
			Duration::from_millis(10),
		)
		.await?;
		let mut subscription = completed_notebook_stream.subscribe(10);

		listener.listener = PgListener::connect_with(&pool).await?;
		create_closed_notebook(&pool, &keystore, &notary_key, 2).await?;

		listener.next().await?;

		let (header, _) =
			tokio::time::timeout(Duration::from_secs(1), subscription.next()).await?.expect(
				"should publish the latest closed notebook after the silent listener times out",
			);
		assert_eq!(header.header.notebook_number, 2);

		Ok(())
	}

	#[sqlx::test]
	async fn test_reconnect_publishes_latest_closed_notebook(pool: PgPool) -> anyhow::Result<()> {
		let _ = tracing_subscriber::fmt::try_init();
		let keystore = MemoryKeystore::new();
		let keystore = KeystoreExt::new(keystore);
		let notary_key =
			keystore.ed25519_generate_new(NOTARY_KEYID, None).expect("should have a key");

		create_closed_notebook(&pool, &keystore, &notary_key, 1).await?;

		let (completed_notebook_sender, completed_notebook_stream) =
			NotebookHeaderStream::channel();
		let mut listener = FinalizedNotebookHeaderListener::connect(
			pool.clone(),
			completed_notebook_sender,
			Duration::from_secs(1),
		)
		.await?;
		let mut subscription = completed_notebook_stream.subscribe(10);

		create_closed_notebook(&pool, &keystore, &notary_key, 2).await?;
		listener.reconnect(Duration::ZERO).await?;

		let (header, _) = tokio::time::timeout(Duration::from_secs(1), subscription.next())
			.await?
			.expect("should publish the latest closed notebook");
		assert_eq!(header.header.notebook_number, 2);
		assert!(tokio::time::timeout(Duration::from_millis(100), subscription.next())
			.await
			.is_err());

		Ok(())
	}

	#[sqlx::test]
	#[serial]
	async fn test_submitting_votes(pool: PgPool) -> anyhow::Result<()> {
		let _ = tracing_subscriber::fmt::try_init();
		let ctx = start_argon_test_node().await;

		let notary_operator = Bob.to_account_id();

		let notary_id = 1;
		let ws_url = ctx.client.url.clone();
		let keystore = MemoryKeystore::new();
		let keystore = KeystoreExt::new(keystore);
		let notary_key =
			keystore.ed25519_generate_new(NOTARY_KEYID, None).expect("should have a key");

		let mut client = ReconnectingClient::new(vec![ws_url.clone()]);
		let ticker: Ticker = client.get().await?.lookup_ticker().await?;

		let prometheus_registry = Registry::new();
		let notary_metrics = Arc::new(NotaryMetrics::new(&prometheus_registry)?);
		let server = NotaryServer::create_http_server(
			"127.0.0.1:0",
			Default::default(),
			prometheus_registry,
		)
		.await?;
		let addr = server.local_addr()?;
		let notebook_version_policy = Arc::new(RwLock::new(NotebookVersionPolicy::default()));
		let block_tracker = spawn_block_sync(
			ws_url.clone(),
			1,
			pool.clone(),
			ticker,
			Duration::from_millis(100),
			notebook_version_policy.clone(),
		)
		.await?;
		let block_tracker = Arc::new(Mutex::new(Some(block_tracker)));

		let (s3_buckets, archive_settings) =
			S3Archive::rand_minio_test_bucket(notary_id, None, None).await?;

		let mut notary_server = NotaryServer::start_with(
			server,
			notary_id,
			notary_operator.clone(),
			archive_settings,
			ticker,
			pool.clone(),
			notary_metrics.clone(),
		)
		.await?;

		let watches = spawn_notebook_closer(
			pool.clone(),
			notary_id,
			notary_operator.clone(),
			keystore.clone(),
			ticker,
			notary_server.completed_notebook_sender.clone(),
			s3_buckets,
			notary_metrics.clone(),
			notebook_version_policy,
		)?;

		propose_bob_as_notary(&ctx.client.live, notary_key, addr).await?;

		activate_notary(&pool, &ctx.client.live, &notary_operator).await?;

		let bob_balance = 8_000_000;
		// Submit a transfer to localchain and wait for result
		let bob_transfer = create_localchain_transfer(&ctx.client.live, Bob, bob_balance).await?;
		let ferdie_transfer =
			create_localchain_transfer(&ctx.client.live, Ferdie, 1_000_000).await?;
		println!("bob and ferdie transfers created");
		wait_for_transfers(&pool, vec![bob_transfer, ferdie_transfer]).await?;
		println!("bob and ferdie transfers confirmed");

		let domain_hash = Domain::new("HelloWorld", DomainTopLevel::Entertainment).hash();
		let result = submit_balance_change_to_notary_and_create_domain(
			&notary_server.notary_metrics,
			&pool,
			&ticker,
			ferdie_transfer,
			domain_hash,
			Alice.to_account_id(),
		)
		.await?;

		// wait for domain finalized
		let start_tick = ticker.current();
		let max_wait_ticks = if std::env::var("CI").is_ok() { 60 } else { 20 };
		loop {
			let status = NotebookStatusStore::get(&pool, result.notebook_number).await?;
			if status.finalized_time.is_some() {
				break;
			}
			let current_tick = ticker.current();
			if current_tick.saturating_sub(start_tick) > max_wait_ticks {
				panic!(
					"Should have finalized notebook {} after {} ticks (start {}, now {}, step {})",
					result.notebook_number,
					max_wait_ticks,
					start_tick,
					current_tick,
					status.step as i32
				);
			}
			check_block_watch_status(block_tracker.clone()).await?;
			tokio::time::sleep(tokio::time::Duration::from_millis(50)).await;
		}
		let zone_block = set_zone_record(&ctx.client.live, domain_hash, Alice).await?;
		println!("set zone record");
		assert_eq!(
			ctx.client
				.fetch_storage(
					&storage()
						.domains()
						.zone_records_by_domain(argon_client::types::H256::from(domain_hash)),
					FetchAt::Block(zone_block)
				)
				.await?
				.unwrap()
				.payment_account,
			Alice.to_account_id().into(),
			"Should have stored alice as payment key"
		);

		// Record the balance change
		let result =
			submit_balance_change_to_notary(&notary_metrics, &pool, &ticker, bob_transfer).await?;
		let origin = AccountOrigin {
			account_uid: result.new_account_origins[0].account_uid,
			notebook_number: result.notebook_number,
		};

		let (hold_note, hold_result) = create_channel_hold(
			&notary_metrics,
			&pool,
			bob_balance as u128,
			5_000_000,
			&ticker,
			result.tick,
			origin.clone(),
			Alice.to_account_id(),
		)
		.await?;

		println!("created channel hold. Waiting for notebook {}", hold_result.notebook_number);

		let channel_hold_expiration_ticks = ticker.channel_hold_expiration_ticks;

		let mut header_sub = notary_server.completed_notebook_stream.subscribe(100);
		let mut notebook_proof: Option<MerkleProof> = None;
		loop {
			let next_header = header_sub.next().await;
			let Some((SignedNotebookHeader { header, .. }, _)) = next_header else {
				break;
			};

			println!("Header complete {}", header.notebook_number);
			if header.notebook_number == hold_result.notebook_number {
				notebook_proof = Some(
					NotebookStore::get_balance_proof(
						&pool,
						notary_id,
						hold_result.notebook_number,
						&BalanceTip {
							account_origin: origin.clone(),
							balance: bob_balance as u128,
							account_id: Bob.to_account_id(),
							channel_hold_note: Some(hold_note.clone()),
							change_number: 2,
							account_type: Deposit,
						},
					)
					.await?,
				);
			}
			if header.tick >= hold_result.tick + channel_hold_expiration_ticks {
				println!("Expiration of channel_hold ready");
				break;
			}
		}
		check_block_watch_status(block_tracker.clone()).await?;

		assert!(notebook_proof.is_some(), "Should have a notebook proof");

		let best_hash = ctx.client.best_block_hash().await.expect("should find a best block");

		println!(
			"Got a notebook proof at block {:?}. Current tick {}. Runtime Tick {}",
			best_hash,
			ticker.current(),
			ctx.client
				.call(api::runtime_apis::tick_apis::TickApis.current_tick(), Some(best_hash))
				.await?
		);

		let vote_power = (hold_note.microgons as f64 * 0.2f64) as u128;

		let mut channel_hold_result = None;
		let start_tick = ticker.current();
		let max_wait_ticks = if std::env::var("CI").is_ok() { 20 } else { 10 };
		loop {
			let vote_tick = ticker.current();
			if vote_tick.saturating_sub(start_tick) > max_wait_ticks {
				break;
			}
			let voting_schedule = VotingSchedule::when_creating_votes(vote_tick);
			let grandparent_tick = voting_schedule.grandparent_votes_tick();
			let Ok((best_grandparent, _)) = ctx.client.get_vote_block_hash(vote_tick).await else {
				let best_hash = ctx.client.best_block_hash().await?;
				let recent_blocks = ctx
					.client
					.fetch_storage(
						&api::ticks::storage::StorageApi.recent_blocks_at_ticks(grandparent_tick),
						FetchAt::Block(best_hash),
					)
					.await?
					.map(|blocks| blocks.0.len())
					.unwrap_or(0);
				println!(
					"No vote block hash for tick {vote_tick} (grandparent tick {grandparent_tick}, recent_blocks_at_ticks={recent_blocks}). Waiting",
				);
				tokio::time::sleep(
					ticker.duration_to_next_tick().saturating_sub(Duration::from_millis(200)),
				)
				.await;
				continue;
			};
			match settle_channel_hold_and_vote(
				&notary_metrics,
				&pool,
				&ticker,
				vote_tick,
				hold_note.clone(),
				best_grandparent,
				BalanceProof {
					balance: bob_balance as u128,
					notebook_number: hold_result.notebook_number,
					tick: hold_result.tick,
					notebook_proof: notebook_proof.clone(),
					notary_id,
					account_origin: origin.clone(),
				},
			)
			.await
			{
				Ok(result) => {
					channel_hold_result = Some(result);
					break;
				},
				Err(e) => match e.downcast_ref() {
					Some(&Error::BalanceChangeVerifyError(VerifyError::InvalidBlockVoteTick {
						..
					})) => {
						tokio::time::sleep(Duration::from_millis(100)).await;
						continue;
					},
					_ => bail!(e),
				},
			}
		}

		let channel_hold_result = channel_hold_result.unwrap_or_else(|| {
			panic!(
				"Should have channel hold result after waiting {} ticks (start {}, now {})",
				max_wait_ticks,
				start_tick,
				ticker.current()
			)
		});

		println!("ChannelHold result is {channel_hold_result:?}");

		let voting_schedule = VotingSchedule::when_creating_votes(channel_hold_result.tick);
		let mut best_sub = ctx.client.live.blocks().subscribe_finalized().await?;
		let mut did_see_voting_key = false;
		let mut last_block_fork = ForkPower::default();
		while let Some(block) = best_sub.next().await {
			match block {
				Ok(block) => {
					let block_hash = block.hash();
					let (tick, votes, seal, parent_key, notebooks, fork_power) = get_digests(block);

					println!(
						"Got block with tick {tick}. Notebooks: {:?}, {:?} {:?} {:?}",
						votes,
						notebooks.notebooks,
						if matches!(seal, BlockSealDigest::Compute { .. }) {
							"Compute"
						} else {
							"Vote"
						},
						block_hash
					);
					assert!(fork_power >= last_block_fork, "Should have increasing fork power");
					last_block_fork = fork_power;
					if let Some(notebook) = notebooks.notebooks.first() {
						assert_eq!(notebook.audit_first_failure, None);
						if notebook.notebook_number == channel_hold_result.notebook_number &&
							tick == voting_schedule.block_tick()
						{
							assert_eq!(votes.votes_count, 1, "Should have votes");
							assert_eq!(votes.voting_power, vote_power);
							if let Some(Some(parent_voting_key)) = ctx
								.client
								.fetch_storage(
									&storage().block_seal().parent_voting_key(),
									FetchAt::Block(block_hash),
								)
								.await?
							{
								assert_eq!(
									parent_voting_key.0,
									parent_key
										.parent_voting_key
										.expect("Should have parent voting key")
										.0
								);
								did_see_voting_key = true;
							}
							break;
						}
						// if we went past the notebook then this version won't work
						else if notebook.notebook_number >= channel_hold_result.notebook_number {
							did_see_voting_key = true;
							break;
						}
					}

					// give finalized chain extra time to include the notebook at the expected tick
					if tick >= voting_schedule.block_tick() + 10 {
						break;
					}
				},
				_ => break,
			}
		}
		assert!(did_see_voting_key, "Should have seen a voting key");
		watches.0.abort();
		watches.1.abort();
		client.close().await;
		notary_server.stop().await;
		Ok(())
	}

	async fn check_block_watch_status(
		block_tracker: Arc<Mutex<Option<tokio::task::JoinHandle<()>>>>,
	) -> anyhow::Result<()> {
		let mut block_tracker_lock = block_tracker.lock().await;
		if let Some(mut block_tracker_inner) = block_tracker_lock.take() {
			let waker = noop_waker_ref();
			let mut cx = Context::from_waker(waker);
			match Pin::new(&mut block_tracker_inner).poll(&mut cx) {
				Poll::Ready(Err(e)) => {
					tracing::error!("Error tracking blocks {:?}", e);
					return Err(anyhow!(e.to_string()));
				},
				_ => {
					*block_tracker_lock = Some(block_tracker_inner);
				},
			}
		}
		Ok(())
	}

	fn get_digests(
		block: Block<ArgonConfig, ArgonOnlineClient>,
	) -> (
		Tick,
		BlockVoteDigest,
		BlockSealDigest,
		ParentVotingKeyDigest,
		NotebookDigest<VerifyError>,
		ForkPower,
	) {
		let mut tick = None;
		let mut votes = None;
		let mut block_seal = None;
		let mut notebook_digest = None;
		let mut parent_voting_key = None;
		let mut fork_power = None;
		for digest in block.header().runtime_digest().logs.iter() {
			if let Some(d) = digest.as_tick() {
				tick = Some(d);
			} else if let Some(d) = digest.as_block_vote() {
				votes = Some(d);
			} else if let Some(d) = digest.as_parent_voting_key() {
				parent_voting_key = Some(d);
			} else if let Some(d) = digest.as_fork_power() {
				fork_power = Some(d);
			} else if let Some(d) = digest.as_notebooks() {
				notebook_digest = Some(d);
			} else if let Some(d) = digest.as_block_seal() {
				block_seal = Some(d);
			}
		}
		let tick = tick.expect("Should have a tick").0;
		let votes = votes.expect("Should have votes");
		let block_seal = block_seal.expect("Should have block seal");
		let notebook_digest = notebook_digest.expect("Should have notebook digest");
		let fork_power = fork_power.expect("Should have fork power");
		let parent_voting_key = parent_voting_key.expect("Should have parent voting key");

		(tick, votes, block_seal, parent_voting_key, notebook_digest, fork_power)
	}

	async fn propose_bob_as_notary(
		client: &ArgonOnlineClient,
		notary_key: Public,
		addr: SocketAddr,
	) -> anyhow::Result<()> {
		let ip = match addr.ip() {
			IpAddr::V4(ip) => ip,
			IpAddr::V6(_) => panic!("Should be ipv4"),
		};
		let host: Host = format!("ws://{}:{}", ip, addr.port()).into();
		let notary_proposal = tx().notaries().propose(NotaryMeta {
			name: runtime_types::argon_primitives::notary::NotaryName(
				"test".as_bytes().to_vec().into(),
			),
			hosts: vec![runtime_types::argon_primitives::host::Host(host.0.into())].into(),
			public: notary_key.0,
		});
		println!("notary proposal {:?}", notary_proposal.call_data());
		let signer: Sr25519Signer = Bob.pair().into();
		let tx_progress = client
			.tx()
			.sign_and_submit_then_watch_default(&notary_proposal, &signer)
			.await?;
		let result = wait_for_in_block(tx_progress).await;

		assert_ok!(&result);

		println!("notary in block {:?}", result?.block_hash());
		Ok(())
	}

	async fn submit_balance_change_to_notary(
		notary_metrics: &Arc<NotaryMetrics>,
		pool: &PgPool,
		ticker: &Ticker,
		transfer: (TransferToLocalchainId, u32, Keyring),
	) -> anyhow::Result<BalanceChangeResult> {
		let (transfer_id, amount, keyring) = transfer;

		let keypair = if keyring == Bob {
			Bob.pair()
		} else if keyring == Alice {
			Alice.pair()
		} else {
			Ferdie.pair()
		};
		let result = NotarizationsStore::apply(
			pool,
			1,
			&Ferdie.to_account_id(),
			ticker,
			notary_metrics,
			vec![BalanceChange {
				account_id: keypair.public().into(),
				account_type: Deposit,
				change_number: 1,
				balance: amount as u128,
				previous_balance_proof: None,
				notes: bounded_vec![Note::create(
					amount as u128,
					NoteType::ClaimFromMainchain { transfer_id },
				)],
				channel_hold_note: None,
				signature: Signature::from_raw([0u8; 64]).into(),
			}
			.sign(keypair)
			.clone()],
			vec![],
			vec![],
		)
		.await?;

		println!("submitted chain transfer to notary");

		Ok(result)
	}
	async fn submit_balance_change_to_notary_and_create_domain(
		notary_metrics: &Arc<NotaryMetrics>,
		pool: &PgPool,
		ticker: &Ticker,
		transfer: (TransferToLocalchainId, u32, Keyring),
		domain_hash: DomainHash,
		register_domain_to: AccountId,
	) -> anyhow::Result<AccountOrigin> {
		let (transfer_id, amount, keyring) = transfer;

		let keypair = if keyring == Bob {
			Bob.pair()
		} else if keyring == Alice {
			Alice.pair()
		} else {
			Ferdie.pair()
		};
		let result = NotarizationsStore::apply(
			pool,
			1,
			&Ferdie.to_account_id(),
			ticker,
			notary_metrics,
			vec![
				BalanceChange {
					account_id: keypair.public().into(),
					account_type: Deposit,
					change_number: 1,
					balance: amount as u128 - DOMAIN_LEASE_COST,
					previous_balance_proof: None,
					notes: bounded_vec![
						Note::create(amount as u128, NoteType::ClaimFromMainchain { transfer_id },),
						Note::create(DOMAIN_LEASE_COST, NoteType::LeaseDomain,)
					],
					channel_hold_note: None,
					signature: Signature::from_raw([0u8; 64]).into(),
				}
				.sign(keypair.clone())
				.clone(),
				BalanceChange {
					account_id: keypair.public().into(),
					account_type: Tax,
					change_number: 1,
					balance: DOMAIN_LEASE_COST,
					previous_balance_proof: None,
					notes: bounded_vec![Note::create(DOMAIN_LEASE_COST, NoteType::Claim,)],
					channel_hold_note: None,
					signature: Signature::from_raw([0u8; 64]).into(),
				}
				.sign(keypair.clone())
				.clone(),
			],
			vec![],
			vec![(domain_hash, register_domain_to)],
		)
		.await?;
		println!("submitted chain transfer + domain to notary");

		Ok(AccountOrigin {
			notebook_number: result.notebook_number,
			account_uid: result.new_account_origins[0].account_uid,
		})
	}

	async fn set_zone_record(
		client: &ArgonOnlineClient,
		domain_hash: DomainHash,
		account: Sr25519Keyring,
	) -> anyhow::Result<H256> {
		let signer = Sr25519Signer::new(account.pair());
		let tx_progress = client
			.tx()
			.sign_and_submit_then_watch_default(
				&tx().domains().set_zone_record(
					domain_hash.into(),
					runtime_types::argon_primitives::domain::ZoneRecord {
						payment_account: account.public().into(),
						notary_id: 1,
						versions:
							runtime_types::bounded_collections::bounded_btree_map::BoundedBTreeMap1(
								subxt::utils::KeyedVec::new(),
							),
					},
				),
				&signer,
			)
			.await?;
		let result = wait_for_in_block(tx_progress).await;
		assert_ok!(&result);
		Ok(result.unwrap().block_hash())
	}

	#[allow(clippy::too_many_arguments)]
	async fn create_channel_hold(
		notary_metrics: &Arc<NotaryMetrics>,
		pool: &PgPool,
		balance: u128,
		amount: u128,
		ticker: &Ticker,
		tick: Tick,
		account_origin: AccountOrigin,
		domain_account: AccountId,
	) -> anyhow::Result<(Note, BalanceChangeResult)> {
		let hold_note = Note::create(
			amount,
			NoteType::ChannelHold {
				recipient: domain_account,
				delegated_signer: None,
				domain_hash: None,
			},
		);
		let changes = vec![BalanceChange {
			account_id: Bob.to_account_id(),
			account_type: Deposit,
			change_number: 2,
			balance,
			previous_balance_proof: Some(BalanceProof {
				balance,
				notebook_number: account_origin.notebook_number,
				tick,
				notebook_proof: None, // notebook still open
				notary_id: 1,
				account_origin: account_origin.clone(),
			}),
			notes: bounded_vec![hold_note.clone()],
			channel_hold_note: None,
			signature: sp_core::sr25519::Signature::from_raw([0u8; 64]).into(),
		}
		.sign(Bob.pair())
		.clone()];

		let result = NotarizationsStore::apply(
			pool,
			1,
			&Ferdie.to_account_id(),
			ticker,
			notary_metrics,
			changes,
			vec![],
			vec![],
		)
		.await?;
		Ok((hold_note.clone(), result))
	}

	async fn settle_channel_hold_and_vote(
		notary_metrics: &Arc<NotaryMetrics>,
		pool: &PgPool,
		ticker: &Ticker,
		vote_tick: Tick,
		hold_note: Note,
		vote_block_hash: HashOutput,
		bob_balance_proof: BalanceProof,
	) -> anyhow::Result<BalanceChangeResult> {
		let tax = (hold_note.microgons as f64 * 0.2f64) as u128;
		let changes = vec![
			BalanceChange {
				account_id: Bob.to_account_id(),
				account_type: Deposit,
				change_number: 3,
				balance: bob_balance_proof.balance - hold_note.microgons,
				previous_balance_proof: Some(bob_balance_proof),
				channel_hold_note: Some(hold_note.clone()),
				notes: bounded_vec![Note::create(hold_note.microgons, ChannelHoldSettle)],
				signature: sp_core::sr25519::Signature::from_raw([0u8; 64]).into(),
			}
			.sign(Bob.pair())
			.clone(),
			BalanceChange {
				account_id: Alice.to_account_id(),
				account_type: Deposit,
				change_number: 1,
				balance: hold_note.microgons - tax,
				previous_balance_proof: None,
				channel_hold_note: None,
				notes: bounded_vec![
					Note::create(hold_note.microgons, ChannelHoldClaim),
					Note::create(tax, NoteType::Tax)
				],
				signature: sp_core::sr25519::Signature::from_raw([0u8; 64]).into(),
			}
			.sign(Alice.pair())
			.clone(),
			BalanceChange {
				account_id: Alice.to_account_id(),
				account_type: Tax,
				change_number: 1,
				balance: 0,
				previous_balance_proof: None,
				channel_hold_note: None,
				notes: bounded_vec![
					Note::create(tax, NoteType::Claim),
					Note::create(tax, NoteType::SendToVote)
				],
				signature: sp_core::sr25519::Signature::from_raw([0u8; 64]).into(),
			}
			.sign(Alice.pair())
			.clone(),
		];
		let result = NotarizationsStore::apply(
			pool,
			1,
			&Ferdie.to_account_id(),
			ticker,
			notary_metrics,
			changes,
			vec![BlockVote {
				account_id: Alice.to_account_id(),
				index: 1,
				tick: vote_tick,
				block_hash: vote_block_hash,
				power: tax,
				block_rewards_account_id: Alice.to_account_id(),
				signature: Signature::from_raw([0u8; 64]).into(),
			}
			.sign(Alice.pair())
			.clone()],
			vec![],
		)
		.await?;
		Ok(result)
	}

	async fn create_localchain_transfer(
		client: &ArgonOnlineClient,
		account: Keyring,
		amount: u32,
	) -> anyhow::Result<(TransferToLocalchainId, u32, Keyring)> {
		let signer: Sr25519Signer = account.pair().into();
		let in_block = client
			.tx()
			.sign_and_submit_then_watch_default(
				&tx().localchain_transfer().send_to_localchain(amount.into(), 1),
				&signer,
			)
			.await?
			.wait_for_finalized_success()
			.await?;
		let events = in_block.all_events_in_block();

		for event in events.iter().flatten() {
			if let Some(Ok(transfer)) = event
				.as_event::<api::localchain_transfer::events::TransferToLocalchain>()
				.transpose()
			{
				if transfer.account_id == account.public().into() {
					return Ok((transfer.transfer_id, transfer.amount as u32, account));
				}
			}
		}
		Err(anyhow!("Should have found the chain transfer in events"))
	}

	async fn wait_for_transfers(
		pool: &PgPool,
		transfers: Vec<(TransferToLocalchainId, u32, Keyring)>,
	) -> anyhow::Result<()> {
		let mut found = false;
		for _ in 0..5 {
			let rows = sqlx::query!("select * from chain_transfers").fetch_all(pool).await?;
			let is_complete = transfers.iter().filter_map(|(transfer_id, amount, _account)| {
				if let Some(record) =
					rows.iter().find(|r| (r.transfer_id.unwrap_or_default() as u32) == *transfer_id)
				{
					assert_eq!(
						record.amount,
						amount.to_string(),
						"Should have recorded a chain transfer amount"
					);
					return Some(());
				}
				None
			});
			if is_complete.count() == transfers.len() {
				found = true;
				break;
			}
			// wait for 500 ms
			tokio::time::sleep(tokio::time::Duration::from_millis(500)).await;
		}
		assert!(found, "Should have recorded a chain transfer");

		Ok(())
	}

	async fn create_closed_notebook(
		pool: &PgPool,
		keystore: &KeystorePtr,
		notary_key: &Public,
		notebook_number: NotebookNumber,
	) -> anyhow::Result<()> {
		let mut tx = pool.begin().await?;
		NotebookHeaderStore::create(
			&mut tx,
			1,
			notebook_number,
			notebook_number as u64,
			(Utc::now() + ChronoDuration::try_minutes(1).unwrap()).timestamp_millis() as u64,
		)
		.await?;
		NotebookHeaderStore::complete_notebook(
			&mut tx,
			notebook_number,
			vec![],
			vec![],
			0,
			[0u8; 32].into(),
			vec![],
			[0u8; 32].into(),
			0,
			Default::default(),
			0,
			|hash| notary_sign(keystore, notary_key, hash),
		)
		.await?;
		NotebookStatusStore::next_step(&mut *tx, notebook_number, NotebookFinalizationStep::Open)
			.await?;
		NotebookStatusStore::next_step(
			&mut *tx,
			notebook_number,
			NotebookFinalizationStep::ReadyForClose,
		)
		.await?;
		tx.commit().await?;
		Ok(())
	}

	async fn activate_notary(
		pool: &PgPool,
		client: &ArgonOnlineClient,
		bob_id: &AccountId32,
	) -> anyhow::Result<()> {
		let api_bob = argon_client::types::AccountId32::from(bob_id.clone());
		let signer: Sr25519Signer = Alice.pair().into();
		let notary_activated_finalized_block = client
			.tx()
			.sign_and_submit_then_watch_default(
				&tx().sudo().sudo(RuntimeCall::Notaries(NotaryCall::activate {
					operator_account: api_bob,
				})),
				&signer,
			)
			.await?
			.wait_for_finalized()
			.await?;

		let events = notary_activated_finalized_block.wait_for_success().await;

		println!("notary activated");
		assert_ok!(&events);
		let block_hash = notary_activated_finalized_block.block_hash().0;

		let mut found = false;
		for _ in 0..5 {
			let meta = sqlx::query!("select * from blocks where block_hash=$1", &block_hash)
				.fetch_optional(pool)
				.await?;
			if meta.is_some() {
				found = true;
				break;
			}
			// wait for 500 ms
			tokio::time::sleep(tokio::time::Duration::from_millis(500)).await;
		}
		assert!(found, "Should have found the finalized block");
		Ok(())
	}

	async fn wait_for_in_block(
		tx_progress: TxProgress<ArgonConfig, ArgonOnlineClient>,
	) -> anyhow::Result<TxInBlockWithEvents, Error> {
		let res = MainchainClient::wait_for_ext_in_block(tx_progress, false).await?;
		Ok(res)
	}
}
