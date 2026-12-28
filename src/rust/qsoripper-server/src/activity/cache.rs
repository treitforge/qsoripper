//! Per-program disk and memory snapshots. Provider I/O never holds a logbook lock.

use super::{provider, search::Index};
use prost::Message;
use qsoripper_core::proto::qsoripper::domain::{
    ActivityCatalogSnapshot, ActivityCatalogStatus, ActivityProgram,
};
use qsoripper_core::utc::from_timestamp;
use sha2::{Digest, Sha256};
use std::{
    fs::{self, File},
    io::{ErrorKind, Read, Write},
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};
use time::OffsetDateTime;
use tokio::sync::{Mutex, OnceCell, RwLock};

const MAX_BYTES: usize = 64 * 1024 * 1024;
const CORRUPT: &str = "The activity cache is unreadable. Refresh the catalog.";
const UNAVAILABLE: &str = "The activity source is unavailable.";
const TOO_LARGE: &str = "The activity catalog exceeds the size limit.";
const WRITE_FAILED: &str = "The engine could not save the activity cache.";

pub(super) struct Cache {
    program: ActivityProgram,
    path: PathBuf,
    file: Option<PathBuf>,
    state: OnceCell<RwLock<State>>,
    refresh: Mutex<()>,
}

#[derive(Default)]
struct State {
    index: Option<Arc<Index>>,
    error: Option<&'static str>,
}

fn read_bounded(file: File) -> Result<Vec<u8>, &'static str> {
    let mut bytes = Vec::new();
    file.take(MAX_BYTES as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| UNAVAILABLE)?;
    if bytes.len() > MAX_BYTES {
        return Err(TOO_LARGE);
    }
    Ok(bytes)
}

fn load(path: &Path, program: ActivityProgram) -> Result<Option<Arc<Index>>, &'static str> {
    let file = match File::open(path) {
        Ok(file) => file,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
        Err(_) => return Err(CORRUPT),
    };
    let bytes = read_bounded(file).map_err(|_| CORRUPT)?;
    let (digest, payload) = bytes.split_at_checked(32).ok_or(CORRUPT)?;
    if digest != Sha256::digest(payload).as_slice() {
        return Err(CORRUPT);
    }
    let snapshot = ActivityCatalogSnapshot::decode(payload).map_err(|_| CORRUPT)?;
    if snapshot.program() != program
        || snapshot
            .refreshed_at
            .as_ref()
            .and_then(from_timestamp)
            .is_none()
        || snapshot.source.is_empty()
        || snapshot.source_version.len() != 64
        || snapshot.locations.len() > provider::MAX_ROWS
        || snapshot.locations.is_empty()
        || !snapshot
            .locations
            .is_sorted_by(|a, b| a.reference < b.reference)
        || snapshot.locations.iter().any(|s| {
            s.program() != program
                || !provider::valid_reference(program, &s.reference)
                || s.coordinates.as_ref().is_some_and(|p| {
                    qsoripper_core::geodesy::validate_point(p).is_err() || s.grid.is_empty()
                })
        })
    {
        return Err(CORRUPT);
    }
    Ok(Some(Arc::new(Index::new(snapshot))))
}

pub(super) fn persist(path: &Path, snapshot: &ActivityCatalogSnapshot) -> Result<(), &'static str> {
    if snapshot.encoded_len() > MAX_BYTES - 32 {
        return Err(TOO_LARGE);
    }
    let dir = path.parent().ok_or(WRITE_FAILED)?;
    fs::create_dir_all(dir).map_err(|_| WRITE_FAILED)?;
    let payload = snapshot.encode_to_vec();
    let mut temp = tempfile::NamedTempFile::new_in(dir).map_err(|_| WRITE_FAILED)?;
    temp.write_all(&Sha256::digest(&payload))
        .and_then(|()| temp.write_all(&payload))
        .and_then(|()| temp.as_file().sync_all())
        .map_err(|_| WRITE_FAILED)?;
    temp.persist(path).map_err(|_| WRITE_FAILED)?;
    Ok(())
}

async fn download(url: &'static str) -> Result<Vec<u8>, &'static str> {
    let client = reqwest::Client::builder()
        .https_only(true)
        .timeout(Duration::from_secs(60))
        .redirect(reqwest::redirect::Policy::none())
        .user_agent("QsoRipper/1.0")
        .build()
        .map_err(|_| UNAVAILABLE)?;
    let mut response = client.get(url).send().await.map_err(|_| UNAVAILABLE)?;
    if response.status() != reqwest::StatusCode::OK {
        return Err(UNAVAILABLE);
    }
    if response
        .content_length()
        .is_some_and(|n| n > MAX_BYTES as u64)
    {
        return Err(TOO_LARGE);
    }
    let mut bytes = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(|_| UNAVAILABLE)? {
        if bytes.len() + chunk.len() > MAX_BYTES {
            return Err(TOO_LARGE);
        }
        bytes.extend_from_slice(&chunk);
    }
    Ok(bytes)
}

impl Cache {
    pub(super) fn new(program: ActivityProgram, dir: &Path, file: Option<PathBuf>) -> Self {
        let name = if program == ActivityProgram::Pota {
            "pota-v1.pb"
        } else {
            "sota-v1.pb"
        };
        Self {
            program,
            file,
            path: dir.join(name),
            state: OnceCell::new(),
            refresh: Mutex::new(()),
        }
    }

    fn source(&self) -> &'static str {
        match (self.program, self.file.is_some()) {
            (ActivityProgram::Pota, true) => "POTA CSV",
            (ActivityProgram::Pota, false) => "https://pota.app/all_parks_ext.csv",
            (_, true) => "SOTA CSV",
            (_, false) => "https://storage.sota.org.uk/summitslist.csv",
        }
    }

    async fn state(&self) -> &RwLock<State> {
        self.state
            .get_or_init(|| async {
                let path = self.path.clone();
                let program = self.program;
                match tokio::task::spawn_blocking(move || load(&path, program)).await {
                    Ok(Ok(index)) => RwLock::new(State { index, error: None }),
                    _ => RwLock::new(State {
                        index: None,
                        error: Some(CORRUPT),
                    }),
                }
            })
            .await
    }

    pub(super) async fn index(&self) -> Option<Arc<Index>> {
        self.state().await.read().await.index.clone()
    }

    pub(super) async fn status(&self) -> ActivityCatalogStatus {
        let state = self.state().await.read().await;
        let snapshot = state.index.as_ref().map(|index| &index.snapshot);
        let last_success = snapshot.and_then(|s| s.refreshed_at);
        let now = OffsetDateTime::now_utc();
        ActivityCatalogStatus {
            program: self.program.into(),
            source: snapshot.map_or_else(|| self.source().to_owned(), |s| s.source.clone()),
            source_version: snapshot
                .map(|s| s.source_version.clone())
                .unwrap_or_default(),
            last_success,
            last_error: state.error.map(str::to_owned),
            location_count: snapshot
                .and_then(|s| u32::try_from(s.locations.len()).ok())
                .unwrap_or(0),
            stale: last_success
                .as_ref()
                .and_then(from_timestamp)
                .is_none_or(|at| now - at >= time::Duration::days(7) || at > now),
            refreshing: self.refresh.try_lock().is_err(),
        }
    }

    async fn fetch(&self) -> Result<Arc<Index>, &'static str> {
        let source = self.source();
        let bytes = if let Some(file) = self.file.clone() {
            tokio::task::spawn_blocking(move || {
                read_bounded(File::open(file).map_err(|_| UNAVAILABLE)?)
            })
            .await
            .map_err(|_| UNAVAILABLE)??
        } else {
            download(source).await?
        };
        let path = self.path.clone();
        let program = self.program;
        tokio::task::spawn_blocking(move || {
            let snapshot = provider::parse(
                program,
                source.to_owned(),
                &bytes,
                OffsetDateTime::now_utc(),
            )?;
            persist(&path, &snapshot)?;
            Ok(Arc::new(Index::new(snapshot)))
        })
        .await
        .map_err(|_| provider::INVALID)?
    }

    pub(super) async fn refresh(&self) -> ActivityCatalogStatus {
        let state = self.state().await;
        if let Ok(_guard) = self.refresh.try_lock() {
            let result = self.fetch().await;
            let mut current = state.write().await;
            match result {
                Ok(index) => {
                    *current = State {
                        index: Some(index),
                        error: None,
                    }
                }
                Err(error) => current.error = Some(error),
            }
        }
        self.status().await
    }
}
