use anyhow::Context;
use argon_client::{
	api::{notaries::storage::types, storage},
	FetchAt, MainchainClient,
};
use argon_notary::{
	block_watch::spawn_block_sync,
	ensure,
	notebook_closer::{spawn_notebook_closer, NOTARY_KEYID},
	s3_archive::S3Archive,
	server::{
		ArchiveSettings, RpcConfig, RpcRateLimitMode, DEFAULT_RATE_LIMIT_MAX_SLOWDOWNS,
		MAX_RATE_LIMIT_MAX_SLOWDOWNS,
	},
	NotaryServer,
};
use argon_notary_apis::error::Error as NotaryApiError;
use argon_primitives::{tick::Ticker, AccountId, CryptoType, KeystoreParams, NotaryId};
use clap::{Parser, Subcommand};
use futures::StreamExt;
use polkadot_sdk::*;
use prometheus::Registry;
use sp_core::{crypto::Ss58Codec, sr25519, ByteArray, Pair};
use sqlx::{migrate, postgres::PgPoolOptions};
use std::{env, sync::Arc, time::Duration};
use tokio::{sync::RwLock, task::JoinHandle};
use tracing::warn;

#[derive(Parser, Debug)]
#[command(version = env!("IMPL_VERSION"), about, author, arg_required_else_help = true, long_about = None)]
struct Cli {
	#[command(subcommand)]
	command: Commands,
}

#[derive(Subcommand, Debug)]
enum Commands {
	/// Starts a notary server
	Run {
		/// Start in dev mode (in memory keystore with a default key and with random minio bucket)
		#[clap(long)]
		dev: bool,

		/// Bind to a specific address on this machine
		#[clap(short, long, env, default_value = "127.0.0.1:0")]
		bind_addr: String,

		/// What mainchain RPC websocket url do you want to reach out use to sync blocks?
		#[clap(short, long, env, default_value = "ws://127.0.0.1:9944")]
		trusted_rpc_url: String,

		/// Required notary id you are running
		#[clap(short, long, env = "ARGON_NOTARY_ID", default_value = "1")]
		notary_id: NotaryId,

		/// The notary operator account id. Required if notary is not registered yet
		#[clap(short, long, env = "ARGON_OPERATOR_ACCOUNT_ID")]
		operator_address: Option<String>,

		#[allow(missing_docs)]
		#[clap(flatten)]
		keystore_params: KeystoreParams,

		#[clap(short, long, env = "DATABASE_URL")]
		db_url: String,

		/// Should this node sync blocks? Multiple nodes should NOT sync blocks.
		#[clap(short, long, env, default_value = "true")]
		sync_blocks: bool,

		/// Should this node finalize notebook?
		#[clap(short, long, env, default_value = "true")]
		finalize_notebooks: bool,

		/// Per-request RPC rate limit mode (`per-connection` or `per-ip`).
		#[clap(long, env = "ARGON_RPC_RATE_LIMIT_MODE", default_value = "per-ip")]
		rpc_rate_limit_mode: RpcRateLimitMode,

		/// Maximum number of rate-limit retries to sleep through before rejecting a request.
		#[clap(
			long,
			env = "ARGON_RPC_RATE_LIMIT_MAX_SLOWDOWNS",
			default_value_t = DEFAULT_RATE_LIMIT_MAX_SLOWDOWNS
		)]
		rpc_rate_limit_max_slowdowns: usize,

		/// Trust proxy headers (`x-forwarded-for`, `x-real-ip`) when deriving per-IP keys.
		/// Only enable this when the node is behind trusted proxies.
		#[clap(long, env = "ARGON_RPC_RATE_LIMIT_TRUST_PROXY_HEADERS", default_value_t = false)]
		rpc_rate_limit_trust_proxy_headers: bool,

		/// Prometheus metrics bind port. Use `0` to choose an ephemeral local port.
		#[clap(long, env = "ARGON_PROMETHEUS_PORT")]
		prometheus_port: Option<u16>,

		/// An s3 compatible endpoint for the archive (use minIO for self-hosted). Optional if
		/// using a default region or in dev.
		#[clap(long, env = "AWS_S3_ENDPOINT")]
		archive_endpoint: Option<String>,

		/// The s3 compatible bucket-name for writing to the archive. Optional if dev.
		#[clap(long)]
		archive_bucket: Option<String>,

		/// An s3 compatible region for the archive. Optional if dev. NOTE: credentials must be
		/// available in env using default AWS/s3 host or env vars.
		#[clap(long, env = "AWS_S3_REGION")]
		archive_region: Option<String>,

		/// The public read host for the archive (should include a bucket-name if in url). Optional
		/// only if dev.
		#[clap(long)]
		archive_public_host: Option<String>,
	},
	/// Inserts a Notary compatible key into the keystore. NOTE: you still need to register it in
	/// mainchain
	InsertKey {
		#[allow(missing_docs)]
		#[clap(flatten)]
		keystore_params: KeystoreParams,
		/// The secret key URI.
		/// If the value is a file, the file content is used as URI.
		/// If not given, you will be prompted for the URI.
		#[arg(long, verbatim_doc_comment)]
		suri: Option<String>,
		/// Verify that the generated address matches this one
		#[clap(long)]
		verify_address: Option<String>,
	},
	/// Migrate a notary database
	Migrate {
		/// The database url
		#[clap(short, long, env = "DATABASE_URL")]
		db_url: String,
	},
}

/// Error type for the CLI.
#[derive(Debug, thiserror::Error)]
enum Error {
	#[error("Invalid input: {0}")]
	Input(String),

	#[error("Key store operation failed")]
	KeystoreOperation,
}

impl From<&str> for Error {
	fn from(s: &str) -> Error {
		Error::Input(s.to_string())
	}
}

impl From<String> for Error {
	fn from(s: String) -> Error {
		Error::Input(s)
	}
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
	let cli = Cli::parse();
	color_backtrace::install();
	tracing_subscriber::FmtSubscriber::builder()
		.with_env_filter(tracing_subscriber::EnvFilter::from_default_env())
		.try_init()
		.expect("setting default subscriber failed");

	match cli.command {
		Commands::Run {
			db_url,
			bind_addr,
			trusted_rpc_url,
			mut operator_address,
			notary_id,
			sync_blocks,
			finalize_notebooks,
			dev,
			keystore_params,
			archive_bucket,
			mut archive_public_host,
			archive_endpoint,
			archive_region,
			rpc_rate_limit_trust_proxy_headers,
			rpc_rate_limit_mode,
			rpc_rate_limit_max_slowdowns,
			prometheus_port,
		} => {
			ensure!(
				rpc_rate_limit_max_slowdowns <= MAX_RATE_LIMIT_MAX_SLOWDOWNS,
				Error::Input(format!(
					"rpc_rate_limit_max_slowdowns must be <= {MAX_RATE_LIMIT_MAX_SLOWDOWNS}",
				)),
			);

			let pool = PgPoolOptions::new()
				.max_connections(100)
				.connect(&db_url)
				.await
				.context("failed to connect to db")?;
			tracing::info!(
				"Running notary. DB={}:{}/{}, Mainchain={}",
				pool.connect_options().get_host(),
				pool.connect_options().get_port(),
				pool.connect_options().get_database().unwrap_or_default(),
				trusted_rpc_url
			);

			let keystore = if dev {
				if operator_address.is_none() {
					operator_address =
						Some(sr25519::Pair::from_string("//Ferdie", None)?.public().to_ss58check());
				}
				keystore_params.open_in_memory(
					"//Ferdie//notary",
					CryptoType::Ed25519,
					NOTARY_KEYID,
				)?
			} else {
				keystore_params.open()?
			};

			let s3_buckets = if dev {
				let (buckets, host) =
					S3Archive::rand_minio_test_bucket(notary_id, archive_bucket, archive_endpoint)
						.await?;
				if archive_public_host.is_none() {
					archive_public_host.replace(host.archive_host);
				}
				buckets
			} else {
				let archive_region = archive_region.ok_or(Error::Input(
					"Archive region is required when not dev mode".to_string(),
				));
				let archive_bucket = archive_bucket.ok_or(Error::Input(
					"Archive bucket is required when not dev mode".to_string(),
				))?;
				let region = S3Archive::get_region(archive_region.unwrap(), archive_endpoint)?;
				S3Archive::new(notary_id, region, archive_bucket).await?
			};

			let archive_host = archive_public_host
				.ok_or(Error::Input("Archive public host is required".to_string()))?;

			let (operator_account_id, ticker, version_policy) =
				check_notary(notary_id, trusted_rpc_url.clone(), operator_address.clone()).await?;
			let notebook_version_policy = Arc::new(RwLock::new(version_policy));
			let prom_registry = Registry::new();
			let server = NotaryServer::start(
				notary_id,
				operator_account_id.clone(),
				pool.clone(),
				ArchiveSettings { archive_host },
				// uses prometheus 9116
				RpcConfig {
					rate_limit_trust_proxy_headers: rpc_rate_limit_trust_proxy_headers,
					rate_limit_mode: rpc_rate_limit_mode,
					rate_limit_max_slowdowns: rpc_rate_limit_max_slowdowns,
					prometheus_port,
					..RpcConfig::default()
				},
				ticker,
				bind_addr,
				prom_registry.clone(),
			)
			.await?;

			if sync_blocks {
				let handle = spawn_block_sync(
					trusted_rpc_url.clone(),
					notary_id,
					pool.clone(),
					ticker,
					Duration::from_secs(5),
					notebook_version_policy.clone(),
				)
				.await?;
				tokio::spawn(async move {
					let _ = handle.await.inspect_err(|e| {
						warn!("Block watch exiting {}", e);
					});
				});
			}
			// print to stdout - ignore log filters
			println!("Listening on ws://{}", server.addr);

			if finalize_notebooks {
				let handles = spawn_notebook_closer(
					pool.clone(),
					notary_id,
					operator_account_id,
					keystore,
					ticker,
					server.completed_notebook_sender.clone(),
					s3_buckets.clone(),
					server.notary_metrics.clone(),
					notebook_version_policy,
				)?;

				wait_for_notebook_processing_shutdown(&server, handles).await?;
			} else {
				server.wait_for_close().await;
			}

			tracing::info!("Notary server closed");
		},
		Commands::InsertKey { suri, keystore_params, verify_address } => {
			let (_, address) = keystore_params
				.open_with_account(suri.as_ref(), CryptoType::Ed25519, NOTARY_KEYID, false)
				.map_err(|e| {
					tracing::error!("Failed to insert key: {}", e);
					Error::KeystoreOperation
				})?;
			if let Some(verify_address) = verify_address &&
				*verify_address != address
			{
				warn!(
					?address,
					?verify_address,
					"The provided key does not match the `verify_address` param"
				);
				return Err(Error::Input(
					"The provided key does not match the `verify_address` param".to_string(),
				)
				.into());
			}
		},
		Commands::Migrate { db_url } => {
			let pool = PgPoolOptions::new()
				.max_connections(1)
				.connect(&db_url)
				.await
				.context("failed to connect to db")?;

			migrate!().run(&pool).await?;
		},
	};

	Ok(())
}

async fn wait_for_notebook_processing_shutdown(
	server: &NotaryServer,
	handles: (JoinHandle<anyhow::Result<()>>, JoinHandle<anyhow::Result<()>>),
) -> anyhow::Result<()> {
	let (mut notebook_closer_handle, mut finalized_header_listener_handle) = handles;
	let mut subscription = server.audit_failure_stream.subscribe(10);
	let mut shutdown_server = server.clone();
	let watching_server = server.clone();

	tokio::select! {
		failure = subscription.next() => {
			match failure {
				Some(failure) => {
					warn!("Audit failure detected in {}. Shutting down...", failure);
					notebook_closer_handle.abort();
					finalized_header_listener_handle.abort();
					tokio::time::sleep(Duration::from_secs(1)).await;
					shutdown_server.stop().await;
				},
				None => {
					return Err(anyhow::anyhow!("Audit failure stream closed unexpectedly"));
				},
			}
		},
		result = &mut notebook_closer_handle => {
			match result {
				Ok(Ok(())) => {
					return Err(anyhow::anyhow!("Notebook closer exited unexpectedly"));
				},
				Ok(Err(e)) => {
					if matches!(
						e.downcast_ref::<NotaryApiError>(),
						Some(NotaryApiError::NotaryFailedAudit(_))
					) {
						shutdown_server.stop().await;
					} else {
						return Err(anyhow::anyhow!(
							"Notebook closer failed unexpectedly: {e:?}"
						));
					}
				},
				Err(e) => {
					return Err(anyhow::anyhow!(
						"Notebook closer panicked or was cancelled unexpectedly: {e}"
					));
				},
			}
		},
		result = &mut finalized_header_listener_handle => {
			match result {
				Ok(Ok(())) => {
					return Err(anyhow::anyhow!(
						"Finalized notebook header listener exited unexpectedly"
					));
				},
				Ok(Err(e)) => {
					return Err(anyhow::anyhow!(
						"Finalized notebook header listener failed unexpectedly: {e:?}"
					));
				},
				Err(e) => {
					return Err(anyhow::anyhow!(
						"Finalized notebook header listener panicked or was cancelled unexpectedly: {e}"
					));
				},
			}
		},
		_ = watching_server.wait_for_close() => {},
	}

	Ok(())
}

/// Check the notary operator account id and ticker
async fn check_notary(
	notary_id: NotaryId,
	mainchain_url: String,
	operator_address: Option<String>,
) -> anyhow::Result<(AccountId, Ticker, argon_primitives::NotebookVersionPolicy)> {
	let client = MainchainClient::try_until_connected(&mainchain_url, 2500, 10000).await?;
	let ticker: Ticker = client.lookup_ticker().await?;
	let version_policy = client.notebook_version_policy().await?;
	let required_version = version_policy.required_version_at(ticker.current());
	if required_version > argon_primitives::NOTEBOOK_VERSION {
		return Err(NotaryApiError::UnsupportedNotebookVersion {
			required_version,
			supported_version: argon_primitives::NOTEBOOK_VERSION,
		}
		.into());
	}
	let active_notaries = client
		.fetch_storage(&storage().notaries().active_notaries(), FetchAt::Finalized)
		.await?
		.unwrap_or(types::active_notaries::ActiveNotaries::from(Vec::new()));

	let operator_account_id = if let Some(address) = operator_address {
		Some(
			AccountId::from_ss58check_with_version(address.as_str())
				.map_err(|_| Error::Input("Invalid account id".to_string()))
				.map(|(a, _version)| a)?,
		)
	} else {
		None
	};

	if let Some(notary) = active_notaries.0.iter().find(|n| n.notary_id == notary_id) {
		if let Some(operator_account_id) = operator_account_id &&
			notary.operator_account_id.0 != operator_account_id.as_slice()
		{
			return Err(Error::Input("Notary operator account id does not match".to_string()).into());
		}
		return Ok((notary.operator_account_id.0.into(), ticker, version_policy));
	}
	if let Some(operator_account_id) = operator_account_id {
		return Ok((operator_account_id, ticker, version_policy));
	}
	Err(Error::Input("Notary not registered".to_string()).into())
}
