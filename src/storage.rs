use std::{
    collections::BTreeSet,
    fs::{self, File, OpenOptions},
    io::{self, Write},
    path::PathBuf,
    time::{Duration, Instant},
};

use axum::http::StatusCode;
use reqwest::{Client, Url};
use serde::{Deserialize, Serialize};
use tokio::sync::Mutex;

use crate::models::OfficeState;

type StorageError = Box<dyn std::error::Error + Send + Sync>;

#[derive(Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Credentials {
    pub telegram: String,
    pub wordpress: String,
    #[serde(default)]
    pub gemini: String,
    #[serde(default)]
    pub coupang_access_key: String,
    #[serde(default)]
    pub coupang_secret_key: String,
    #[serde(default)]
    pub pool_secrets: std::collections::BTreeMap<String, String>,
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SavedOffice {
    pub office: OfficeState,
    pub credentials: Credentials,
    pub seen_feed_links: BTreeSet<String>,
    #[serde(default)]
    pub seen_postback_txs: BTreeSet<String>,
}

pub struct DurableOffice {
    store: Backend,
    current: Mutex<(SavedOffice, u64)>,
}

impl DurableOffice {
    pub async fn open(http: Client, initial: SavedOffice) -> Result<Self, StorageError> {
        let store = if let Ok(bucket) = std::env::var("APEX_STATE_BUCKET") {
            let object =
                std::env::var("APEX_STATE_OBJECT").unwrap_or_else(|_| "office.json".into());
            Backend::Cloud(Box::new(CloudStore::new(http, &bucket, &object)?))
        } else {
            let default_path = if std::env::var_os("K_SERVICE").is_some() {
                "/tmp/apex-office.json"
            } else {
                "data/office.json"
            };
            let path = std::env::var("APEX_STATE_FILE").unwrap_or_else(|_| default_path.into());
            Backend::Local(LocalStore::open(PathBuf::from(path))?)
        };
        Self::open_backend(store, initial).await
    }

    async fn open_backend(store: Backend, initial: SavedOffice) -> Result<Self, StorageError> {
        let current = match store.load().await? {
            Some(latest) => latest,
            None => match store.save(&initial, 0).await? {
                Some(generation) => (initial, generation),
                None => store
                    .load()
                    .await?
                    .ok_or("State disappeared during startup")?,
            },
        };
        Ok(Self {
            store,
            current: Mutex::new(current),
        })
    }

    pub async fn read<T>(&self, read: impl FnOnce(&SavedOffice) -> T) -> T {
        read(&self.current.lock().await.0)
    }

    // Operations are pure state changes. On a Cloud Storage generation conflict we
    // reload and rerun the operation against the latest state before acknowledging it.
    pub async fn update<T>(
        &self,
        change: impl Fn(&mut SavedOffice) -> Result<T, StatusCode>,
    ) -> Result<T, StatusCode> {
        let mut current = self.current.lock().await;
        for _ in 0..4 {
            let mut next = current.0.clone();
            let result = change(&mut next)?;
            if next == current.0 {
                return Ok(result);
            }
            match self.store.save(&next, current.1).await {
                Ok(Some(generation)) => {
                    *current = (next, generation);
                    return Ok(result);
                }
                Ok(None) => match self.store.load().await {
                    Ok(Some(latest)) => *current = latest,
                    _ => break,
                },
                Err(error) => {
                    eprintln!("Could not save office state: {error}");
                    break;
                }
            }
        }
        Err(StatusCode::SERVICE_UNAVAILABLE)
    }

    pub async fn refresh(&self) -> Result<(), StorageError> {
        if matches!(self.store, Backend::Cloud(_)) {
            let mut current = self.current.lock().await;
            if let Some(latest) = self.store.load_if_changed(current.1).await? {
                *current = latest;
            }
        }
        Ok(())
    }
}

enum Backend {
    Local(LocalStore),
    Cloud(Box<CloudStore>),
}

impl Backend {
    async fn load(&self) -> Result<Option<(SavedOffice, u64)>, StorageError> {
        match self {
            Self::Local(local) => match fs::read(&local.path) {
                Ok(bytes) => Ok(Some((serde_json::from_slice(&bytes)?, 0))),
                Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
                Err(error) => Err(error.into()),
            },
            Self::Cloud(cloud) => cloud.load(None).await,
        }
    }

    async fn load_if_changed(
        &self,
        generation: u64,
    ) -> Result<Option<(SavedOffice, u64)>, StorageError> {
        match self {
            Self::Cloud(cloud) => cloud.load(Some(generation)).await,
            Self::Local(_) => Ok(None),
        }
    }

    async fn save(
        &self,
        office: &SavedOffice,
        generation: u64,
    ) -> Result<Option<u64>, StorageError> {
        match self {
            Self::Local(local) => {
                local.save(office)?;
                Ok(Some(0))
            }
            Self::Cloud(cloud) => cloud.save(office, generation).await,
        }
    }
}

struct LocalStore {
    path: PathBuf,
    _lock: File,
}

impl LocalStore {
    fn open(path: PathBuf) -> Result<Self, StorageError> {
        fs::create_dir_all(parent(&path))?;
        let lock = private_file(&sidecar(&path, ".lock"))?;
        lock.try_lock()?;
        Ok(Self { path, _lock: lock })
    }

    fn save(&self, office: &SavedOffice) -> Result<(), StorageError> {
        let temporary = sidecar(&self.path, ".tmp");
        let mut file = private_file(&temporary)?;
        file.set_len(0)?;
        serde_json::to_writer(&file, office)?;
        file.flush()?;
        file.sync_all()?;
        fs::rename(&temporary, &self.path)?;
        #[cfg(unix)]
        File::open(parent(&self.path))?.sync_all()?;
        Ok(())
    }
}

fn parent(path: &std::path::Path) -> &std::path::Path {
    path.parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| ".".as_ref())
}

fn sidecar(path: &std::path::Path, suffix: &str) -> PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(suffix);
    name.into()
}

fn private_file(path: &std::path::Path) -> io::Result<File> {
    let mut options = OpenOptions::new();
    options.read(true).write(true).create(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    options.open(path)
}

struct CloudStore {
    http: Client,
    object_url: Url,
    upload_url: Url,
    object: String,
    token: Mutex<Option<(String, Instant)>>,
}

#[derive(Deserialize)]
struct ObjectMetadata {
    generation: String,
}

#[derive(Deserialize)]
struct AccessToken {
    access_token: String,
    expires_in: u64,
}

impl CloudStore {
    fn new(http: Client, bucket: &str, object: &str) -> Result<Self, StorageError> {
        if bucket.is_empty() || object.is_empty() {
            return Err("Cloud Storage bucket and object must be nonempty".into());
        }
        let mut object_url = Url::parse("https://storage.googleapis.com/storage/v1/b/")?;
        object_url
            .path_segments_mut()
            .expect("HTTPS URL")
            .pop_if_empty()
            .extend([bucket, "o", object]);
        let mut upload_url = Url::parse("https://storage.googleapis.com/upload/storage/v1/b/")?;
        upload_url
            .path_segments_mut()
            .expect("HTTPS URL")
            .pop_if_empty()
            .extend([bucket, "o"]);
        Ok(Self {
            http,
            object_url,
            upload_url,
            object: object.into(),
            token: Mutex::new(None),
        })
    }

    async fn token(&self) -> Result<String, StorageError> {
        let mut cache = self.token.lock().await;
        if let Some((token, expires)) = &*cache {
            if Instant::now() < *expires {
                return Ok(token.clone());
            }
        }
        let token: AccessToken = self.http
            .get("http://metadata.google.internal/computeMetadata/v1/instance/service-accounts/default/token")
            .header("Metadata-Flavor", "Google")
            .send().await?.error_for_status()?.json().await?;
        let expires = Instant::now() + Duration::from_secs(token.expires_in.saturating_sub(60));
        *cache = Some((token.access_token.clone(), expires));
        Ok(token.access_token)
    }

    async fn load(&self, known: Option<u64>) -> Result<Option<(SavedOffice, u64)>, StorageError> {
        let token = self.token().await?;
        for _ in 0..3 {
            let mut request = self.http.get(self.object_url.clone()).bearer_auth(&token);
            if let Some(generation) = known {
                request = request.query(&[("ifGenerationNotMatch", generation)]);
            }
            let info = request.send().await?;
            match info.status() {
                StatusCode::NOT_FOUND if known.is_none() => return Ok(None),
                StatusCode::NOT_MODIFIED => return Ok(None),
                _ => {}
            }
            let info: ObjectMetadata = info.error_for_status()?.json().await?;
            let generation: u64 = info.generation.parse()?;
            let media = self
                .http
                .get(self.object_url.clone())
                .query(&[("alt", "media"), ("generation", &info.generation)])
                .bearer_auth(&token)
                .send()
                .await?;
            if media.status() == StatusCode::NOT_FOUND {
                continue;
            }
            return Ok(Some((media.error_for_status()?.json().await?, generation)));
        }
        Err("State object changed while being read".into())
    }

    async fn save(
        &self,
        office: &SavedOffice,
        generation: u64,
    ) -> Result<Option<u64>, StorageError> {
        let response = self
            .http
            .post(self.upload_url.clone())
            .query(&[
                ("uploadType", "media"),
                ("name", &self.object),
                ("ifGenerationMatch", &generation.to_string()),
            ])
            .bearer_auth(self.token().await?)
            .json(office)
            .send()
            .await?;
        if response.status() == StatusCode::PRECONDITION_FAILED {
            return Ok(None);
        }
        let info: ObjectMetadata = response.error_for_status()?.json().await?;
        Ok(Some(info.generation.parse()?))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn committed_campaigns_and_feed_history_survive_reopening_the_store() {
        let directory = std::env::temp_dir().join(format!(
            "apex-state-test-{}-{}",
            std::process::id(),
            chrono::Utc::now().timestamp_nanos_opt().unwrap()
        ));
        let path = directory.join("office.json");
        let initial = SavedOffice {
            office: OfficeState::new(false, String::new(), String::new()),
            credentials: Credentials::default(),
            seen_feed_links: Default::default(),
            seen_postback_txs: Default::default(),
        };
        let backend = Backend::Local(LocalStore::open(path.clone()).unwrap());
        let office = DurableOffice::open_backend(backend, initial.clone())
            .await
            .unwrap();
        assert!(LocalStore::open(path.clone()).is_err());
        office
            .update(|state| {
                state.office.inject_sample_offer(None);
                state.office.auto_schedule.daily_limit = 7;
                state
                    .seen_feed_links
                    .insert("https://example.com/offer".into());
                Ok(())
            })
            .await
            .unwrap();
        drop(office);

        let backend = Backend::Local(LocalStore::open(path).unwrap());
        let reopened = DurableOffice::open_backend(backend, initial).await.unwrap();
        reopened
            .read(|state| {
                assert_eq!(state.office.campaigns[0].id, "CP-101");
                assert!(state.office.campaigns[0].is_demo);
                assert_eq!(state.office.auto_schedule.daily_limit, 7);
                assert!(state.seen_feed_links.contains("https://example.com/offer"));
            })
            .await;
        drop(reopened);
        fs::remove_dir_all(directory).unwrap();
    }
}
