use crate::server::ArchiveSettings;
use anyhow::bail;
use argon_notary_apis::{get_header_bucket, get_notebook_bucket, Error, Error::ArchiveError};
use argon_primitives::{NotaryId, NotebookNumber};
use base64::Engine;
use md5::{Digest, Md5};
use rusoto_core::{request::BufferedHttpResponse, Region};
use rusoto_credential::DefaultCredentialsProvider;
use rusoto_s3::{
	DeleteBucketRequest, HeadBucketError, HeadBucketRequest, PutBucketPolicyRequest,
	PutObjectOutput, PutObjectRequest, S3Client, S3,
};
use std::{env, str::FromStr};
use tokio::task;
use tracing::{info, trace, warn};
use uuid::Uuid;

#[derive(Clone)]
pub struct S3Archive {
	pub bucket_name: String,
	pub credentials_provider: DefaultCredentialsProvider,
	pub notary_id: NotaryId,
	pub client: S3Client,
	remove_bucket_on_drop: bool,
}

impl Drop for S3Archive {
	fn drop(&mut self) {
		if self.remove_bucket_on_drop {
			let client = self.client.clone(); // Clone the client to use in async context
			let bucket_name = self.bucket_name.clone();

			task::spawn(async move {
				match client
					.delete_bucket(DeleteBucketRequest {
						bucket: bucket_name.clone(),
						expected_bucket_owner: None,
					})
					.await
				{
					Ok(_) => info!("Deleted bucket {}", bucket_name),
					Err(err) => warn!("Failed to delete bucket: {:?}", err),
				}
			});
			info!("Deleted bucket {}", self.bucket_name);
		}
	}
}

impl S3Archive {
	/// Get the region from the region string and endpoint string
	/// AWS, Digital Ocean, Yandex and Wasabi regions will all automatically translate
	pub fn get_region(region: String, endpoint: Option<String>) -> anyhow::Result<Region, Error> {
		Ok(match endpoint {
			Some(endpoint) => Region::Custom { name: region, endpoint: endpoint.to_string() },
			None => Region::from_str(&region)
				.map_err(|e| ArchiveError(format!("Error parsing region {e}")))?,
		})
	}

	/// Creates a public access bucket for testing. NOTE: you need to have minio running on
	/// localhost:9000
	pub async fn rand_minio_test_bucket(
		notary_id: NotaryId,
		archive_bucket: Option<String>,
		archive_endpoint: Option<String>,
	) -> anyhow::Result<(S3Archive, ArchiveSettings)> {
		let access_key = "minioadmin";
		let secret_key = "minioadmin";
		// this is unsafe because it happens in an async context and we are setting global
		// environment variables since it's a test, we can assume that the environment is
		// controlled and this is safe
		unsafe {
			env::set_var("AWS_ACCESS_KEY_ID", access_key);
			env::set_var("AWS_SECRET_ACCESS_KEY", secret_key);
		}
		let minio_endpoint = archive_endpoint.unwrap_or("http://localhost:9000".to_string());

		let bucket_name = archive_bucket.unwrap_or(format!("notary-archives-{}", Uuid::new_v4()));
		let credentials_provider = DefaultCredentialsProvider::new()?;
		let region = Self::get_region("us-east-1".to_string(), Some(minio_endpoint.clone()))?;
		let client = S3Client::new_with(
			rusoto_core::request::HttpClient::new()?,
			credentials_provider.clone(),
			region,
		);
		let mut remove_bucket_on_drop = false;
		if let Err(e) = client
			.head_bucket(HeadBucketRequest {
				bucket: bucket_name.clone(),
				expected_bucket_owner: None,
			})
			.await
		{
			remove_bucket_on_drop = true;
			if matches!(&e, rusoto_core::RusotoError::Service(HeadBucketError::NoSuchBucket(_))) ||
				matches!(&e, rusoto_core::RusotoError::Unknown(BufferedHttpResponse { headers, .. }) if headers.get("x-minio-error-code").cloned().unwrap_or_default() == "NoSuchBucket")
			{
				let _ = client
					.create_bucket(rusoto_s3::CreateBucketRequest {
						acl: Some("public-read".to_string()),
						bucket: bucket_name.clone(),
						..Default::default()
					})
					.await
					.inspect_err(|e| {
						warn!("Failed to create bucket  {}: {:?}", bucket_name.clone(), e);
					})?;

				client
					.put_bucket_policy(PutBucketPolicyRequest {
						bucket: bucket_name.clone(),
						policy: format!(
							r#"{{
					"Version": "2012-10-17",
					"Statement": [
						{{
							"Sid": "PublicReadGetObject",
							"Effect": "Allow",
							"Principal": "*",
							"Action": "s3:GetObject",
							"Resource": "arn:aws:s3:::{}/**"
						}}
					]
				}}"#,
							bucket_name.clone()
						),
						..Default::default()
					})
					.await
					.inspect_err(|e| {
						warn!("Failed to put bucket policy {}: {:?}", bucket_name.clone(), e);
					})?;
			} else {
				bail!("Error checking for bucket in minio: {:?}", e.to_string());
			}
		}

		let buckets = Self {
			bucket_name: bucket_name.clone(),
			notary_id,
			client,
			credentials_provider,
			remove_bucket_on_drop,
		};

		Ok((buckets, ArchiveSettings { archive_host: format!("{minio_endpoint}/{bucket_name}") }))
	}

	pub async fn new(
		notary_id: NotaryId,
		region: Region,
		bucket_name: String,
	) -> anyhow::Result<S3Archive, Error> {
		let credentials_provider = DefaultCredentialsProvider::new()
			.map_err(|e| ArchiveError(format!("Error creating credentials {e}")))?;

		let client = S3Client::new_with(
			rusoto_core::request::HttpClient::new().map_err(|e| ArchiveError(e.to_string()))?,
			credentials_provider.clone(),
			region,
		);
		client
			.head_bucket(HeadBucketRequest {
				bucket: bucket_name.clone(),
				expected_bucket_owner: None,
			})
			.await
			.map_err(|e| ArchiveError(e.to_string()))?;

		Ok(Self {
			bucket_name,
			notary_id,
			client,
			credentials_provider,
			remove_bucket_on_drop: false,
		})
	}

	async fn put_public(
		&self,
		key: String,
		body: Vec<u8>,
	) -> anyhow::Result<PutObjectOutput, Error> {
		let content_length = body.len() as i64;
		let digest = Md5::digest(body.as_slice());
		let digest = base64::engine::general_purpose::STANDARD.encode(digest);
		let response_data = self
			.client
			.put_object(PutObjectRequest {
				key,
				bucket: self.bucket_name.clone(),
				acl: Some("public-read".to_string()),
				body: Some(body.into()),
				content_type: Some("application/octet-stream".to_string()),
				content_length: Some(content_length),
				content_md5: Some(digest),
				..Default::default()
			})
			.await
			.map_err(|e| ArchiveError(e.to_string()))?;
		Ok(response_data)
	}

	pub async fn put_notebook(
		&self,
		notebook_number: NotebookNumber,
		notebook: Vec<u8>,
	) -> anyhow::Result<(), Error> {
		let bucket_path = get_notebook_bucket(self.notary_id);
		let key = format!("{bucket_path}/{notebook_number}.scale");
		let res = self.put_public(key, notebook).await?;
		trace!(?res, notebook_number, "Put header");
		Ok(())
	}

	pub async fn put_header(
		&self,
		notebook_number: NotebookNumber,
		header: Vec<u8>,
	) -> anyhow::Result<(), Error> {
		let bucket_path = get_header_bucket(self.notary_id);
		let key = format!("{bucket_path}/{notebook_number}.scale");
		let res = self.put_public(key, header).await?;
		trace!(?res, notebook_number, "Put header");
		Ok(())
	}
}

#[cfg(test)]
mod publication_tests {
	use std::{
		collections::BTreeMap,
		sync::{Arc, Mutex},
		time::Duration,
	};

	use codec::{Decode, Encode};
	use futures::StreamExt;
	use polkadot_sdk::*;
	use rusoto_core::{
		request::{DispatchSignedRequestFuture, HttpResponse},
		signature::{SignedRequest, SignedRequestPayload},
		ByteStream, DispatchSignedRequest, HttpDispatchError,
	};
	use rusoto_credential::StaticProvider;
	use sp_keyring::Sr25519Keyring::Ferdie;
	use sp_keystore::{testing::MemoryKeystore, Keystore};
	use sqlx::PgPool;
	use substrate_prometheus_endpoint::Registry;
	use tokio::sync::RwLock;

	use super::*;
	use crate::{
		notary_metrics::NotaryMetrics,
		notebook_closer::{FinalizedNotebookHeaderListener, NotebookCloser, NOTARY_KEYID},
		server::NotebookHeaderStream,
		stores::{
			notebook::NotebookStore,
			notebook_header::NotebookHeaderStore,
			notebook_status::{NotebookFinalizationStep, NotebookStatusStore},
			registered_key::RegisteredKeyStore,
		},
	};
	use argon_primitives::{tick::Ticker, Notebook, NotebookVersionPolicy, SignedNotebookHeader};

	#[derive(Default)]
	struct ArchiveObjects {
		fail_path: Option<String>,
		writes: Vec<(String, Vec<u8>)>,
		objects: BTreeMap<String, Vec<u8>>,
	}

	#[derive(Clone)]
	struct ArchiveDispatcher(Arc<Mutex<ArchiveObjects>>);

	impl DispatchSignedRequest for ArchiveDispatcher {
		fn dispatch(
			&self,
			request: SignedRequest,
			_: Option<Duration>,
		) -> DispatchSignedRequestFuture {
			let objects = self.0.clone();
			Box::pin(async move {
				assert_eq!(request.method, "PUT");
				let body = match request.payload {
					Some(SignedRequestPayload::Buffer(bytes)) => bytes.to_vec(),
					Some(SignedRequestPayload::Stream(mut stream)) => {
						let mut body = Vec::new();
						while let Some(chunk) = stream.next().await {
							let chunk = chunk.map_err(|e| HttpDispatchError::new(e.to_string()))?;
							body.extend_from_slice(&chunk);
						}
						body
					},
					None => Vec::new(),
				};
				let mut objects = objects.lock().unwrap();
				objects.writes.push((request.path.clone(), body.clone()));
				if objects.fail_path.as_ref().is_some_and(|path| request.path.ends_with(path)) {
					return Ok(HttpResponse {
						status: 503u16.try_into().unwrap(),
						body: ByteStream::from(
							b"<Error><Code>ServiceUnavailable</Code></Error>".to_vec(),
						),
						headers: Default::default(),
					});
				}
				objects.objects.insert(request.path, body);
				Ok(HttpResponse {
					status: 200u16.try_into().unwrap(),
					body: ByteStream::from(Vec::new()),
					headers: Default::default(),
				})
			})
		}
	}

	#[sqlx::test]
	async fn publication_retries_reuse_committed_secret(pool: PgPool) -> anyhow::Result<()> {
		let objects = Arc::new(Mutex::new(ArchiveObjects::default()));
		let body_path = format!("{}/1.scale", get_notebook_bucket(1));
		let header_path = format!("{}/1.scale", get_header_bucket(1));
		objects.lock().unwrap().fail_path = Some(body_path.clone());
		let archive = S3Archive {
			bucket_name: "publication-test".to_string(),
			notary_id: 1,
			client: S3Client::new_with(
				ArchiveDispatcher(objects.clone()),
				StaticProvider::new_minimal("synthetic".to_string(), "synthetic".to_string()),
				Region::Custom {
					name: "us-east-1".to_string(),
					endpoint: "http://archive.invalid".to_string(),
				},
			),
			credentials_provider: DefaultCredentialsProvider::new()?,
			remove_bucket_on_drop: false,
		};
		let keystore = MemoryKeystore::new();
		let public = keystore.ed25519_generate_new(NOTARY_KEYID, Some("//Ferdie"))?;
		let mut db = pool.acquire().await?;
		NotebookHeaderStore::create(&mut db, 1, 1, 1, 0).await?;
		RegisteredKeyStore::store_public(&mut *db, public, 1).await?;
		NotebookStatusStore::next_step(&mut *db, 1, NotebookFinalizationStep::Open).await?;
		drop(db);
		let mut closer = NotebookCloser {
			pool: pool.clone(),
			keystore: keystore.into(),
			notary_id: 1,
			operator_account_id: Ferdie.to_account_id(),
			ticker: Ticker::new(60_000, 2),
			s3_buckets: archive,
			notary_metrics: Arc::new(NotaryMetrics::new(&Registry::new())?),
			notebook_version_policy: Arc::new(RwLock::new(NotebookVersionPolicy::default())),
		};
		let (sender, headers) = NotebookHeaderStream::channel();
		let mut subscription = headers.subscribe(10);
		let mut listener = FinalizedNotebookHeaderListener::connect(
			pool.clone(),
			sender,
			Duration::from_millis(10),
		)
		.await?;

		assert!(closer.try_close_notebook().await.is_err());
		let secret: Option<Vec<u8>> =
			sqlx::query_scalar("SELECT secret FROM notebook_secrets WHERE notebook_number = 1")
				.fetch_optional(&pool)
				.await?;
		assert!(secret.is_some(), "the notebook secret must survive an upload failure");
		let secret = secret.unwrap();
		assert!(NotebookHeaderStore::load_with_signature(&pool, 1).await.is_err());
		assert_eq!(NotebookHeaderStore::latest(&pool).await?.last_closed_notebook_number, 0);
		assert!(listener.next().await?.is_none());
		let body = objects.lock().unwrap().writes[0].1.clone();
		let notebook = Notebook::decode(&mut body.as_slice())?;
		assert!(notebook.verify_hash());
		assert_eq!(
			notebook.header.secret_hash,
			notebook.header.hash_secret(sp_core::H256::from_slice(&secret))
		);
		assert!(objects.lock().unwrap().objects.is_empty());

		// Reload the installed key into a new closer, as on a notary restart.
		let keys = MemoryKeystore::new();
		assert_eq!(keys.ed25519_generate_new(NOTARY_KEYID, Some("//Ferdie"))?, public);
		closer = NotebookCloser { keystore: keys.into(), ..closer.clone() };
		objects.lock().unwrap().fail_path = Some(header_path.clone());
		assert!(closer.try_close_notebook().await.is_err());
		let header = objects
			.lock()
			.unwrap()
			.writes
			.iter()
			.find(|(path, _)| path.ends_with(&header_path))
			.unwrap()
			.1
			.clone();
		let signed_header = SignedNotebookHeader::decode(&mut header.as_slice())?;
		assert_eq!(signed_header.header, notebook.header);
		assert_eq!(NotebookHeaderStore::latest(&pool).await?.last_closed_notebook_number, 0);
		assert!(listener.next().await?.is_none());

		sqlx::raw_sql(
			r#"
			CREATE FUNCTION fail_publication_commit() RETURNS TRIGGER AS $$
			BEGIN
				IF NEW.step = 3 THEN
					RAISE EXCEPTION 'synthetic publication commit failure';
				END IF;
				RETURN NEW;
			END;
			$$ LANGUAGE plpgsql;
			CREATE CONSTRAINT TRIGGER fail_publication_commit
			AFTER UPDATE ON notebook_status DEFERRABLE INITIALLY DEFERRED
			FOR EACH ROW EXECUTE PROCEDURE fail_publication_commit();
		"#,
		)
		.execute(&pool)
		.await?;
		objects.lock().unwrap().fail_path = None;
		assert!(closer.try_close_notebook().await.is_err());
		assert_eq!(
			NotebookStatusStore::get(&pool, 1).await?.step as i32,
			NotebookFinalizationStep::ReadyForClose as i32
		);
		let retained: Vec<u8> =
			sqlx::query_scalar("SELECT secret FROM notebook_secrets WHERE notebook_number = 1")
				.fetch_one(&pool)
				.await?;
		assert_eq!(retained, secret);
		assert!(NotebookHeaderStore::load_with_signature(&pool, 1).await.is_err());
		assert_eq!(NotebookHeaderStore::latest(&pool).await?.last_closed_notebook_number, 0);
		assert!(listener.next().await?.is_none());

		sqlx::query("DROP TRIGGER fail_publication_commit ON notebook_status")
			.execute(&pool)
			.await?;
		let keys = MemoryKeystore::new();
		assert_eq!(keys.ed25519_generate_new(NOTARY_KEYID, Some("//Ferdie"))?, public);
		closer = NotebookCloser { keystore: keys.into(), ..closer.clone() };
		closer.try_close_notebook().await?;
		assert_eq!(NotebookHeaderStore::latest(&pool).await?.last_closed_notebook_number, 1);
		assert_eq!(NotebookHeaderStore::load_raw_header(&pool, 1).await?, header);
		assert_eq!(
			NotebookStore::load_finalized(&mut *pool.acquire().await?, 1).await?.encode(),
			body
		);
		assert_eq!(listener.next().await?.unwrap().encode(), header);
		let (observed, _) = tokio::time::timeout(Duration::from_secs(1), subscription.next())
			.await?
			.unwrap();
		assert_eq!(observed.encode(), header);

		let writes = {
			let objects = objects.lock().unwrap();
			for (path, bytes) in &objects.writes {
				if path.ends_with(&header_path) {
					assert_eq!(bytes, &header);
				} else {
					assert!(path.ends_with(&body_path));
					assert_eq!(bytes, &body);
				}
			}
			assert_eq!(objects.objects.len(), 2);
			objects.writes.len()
		};
		closer.try_close_notebook().await?;
		assert_eq!(objects.lock().unwrap().writes.len(), writes);
		assert!(listener.next().await?.is_none());
		Ok(())
	}
}
