//! Durable requests for create operations whose result may be unknown.

use anyhow::{bail, Context};
use prost::Message;
use qsoripper_core::proto::qsoripper::services::LogQsoOnceRequest;
use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
};

const MAX_PENDING_BYTES: usize = 4 * 1024 * 1024;

pub(crate) fn is_oversized(request: &LogQsoOnceRequest) -> bool {
    request.encoded_len() > MAX_PENDING_BYTES
}

pub(crate) struct PendingCreate {
    pub(crate) request: LogQsoOnceRequest,
    pub(crate) retry: bool,
    pub(crate) draft_session: Option<u64>,
}

pub(crate) fn operation_directory() -> anyhow::Result<PathBuf> {
    #[cfg(windows)]
    let base = std::env::var_os("LOCALAPPDATA").context("LOCALAPPDATA is not set")?;
    #[cfg(not(windows))]
    let base = match std::env::var_os("XDG_DATA_HOME") {
        Some(path) if Path::new(&path).is_absolute() => path,
        _ => PathBuf::from(std::env::var_os("HOME").context("HOME is not set")?)
            .join(".local")
            .join("share")
            .into_os_string(),
    };
    Ok(PathBuf::from(base)
        .join("QsoRipper")
        .join("tui-pending-creates"))
}

pub(crate) fn rejected_directory(pending: &Path) -> anyhow::Result<PathBuf> {
    Ok(pending
        .parent()
        .context("pending QSO directory has no parent")?
        .join("tui-rejected-creates"))
}

fn ensure_directory(dir: &Path) -> anyhow::Result<()> {
    if dir.is_dir() {
        return Ok(());
    }
    let parent = dir
        .parent()
        .context("pending QSO directory has no parent")?;
    ensure_directory(parent)?;
    #[cfg(unix)]
    let created = {
        use std::os::unix::fs::DirBuilderExt;
        fs::DirBuilder::new().mode(0o700).create(dir)
    };
    #[cfg(not(unix))]
    let created = fs::create_dir(dir);
    match created {
        Ok(()) => {
            #[cfg(unix)]
            sync_directory(parent)?;
        }
        Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists && dir.is_dir() => {}
        Err(error) => return Err(error).context("cannot create pending QSO directory"),
    }
    Ok(())
}

fn validate_directory(dir: &Path) -> anyhow::Result<bool> {
    let metadata = match fs::symlink_metadata(dir) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(false),
        Err(error) => return Err(error.into()),
    };
    if !metadata.file_type().is_dir() {
        bail!("pending QSO path is not a directory");
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if metadata.permissions().mode() & 0o077 != 0 {
            bail!("pending QSO directory is not private");
        }
    }
    Ok(true)
}

fn operation_path(dir: &Path, id: &str) -> anyhow::Result<PathBuf> {
    let id = uuid::Uuid::parse_str(id).context("invalid operation ID")?;
    Ok(dir.join(format!("{id}.qso")))
}

fn validate(request: &LogQsoOnceRequest) -> anyhow::Result<()> {
    let _ = uuid::Uuid::parse_str(&request.operation_id).context("invalid operation ID")?;
    let _ = uuid::Uuid::parse_str(&request.expected_logbook_id).context("invalid logbook ID")?;
    if request.qso.is_none() {
        bail!("missing QSO in pending operation");
    }
    Ok(())
}

#[cfg(unix)]
fn sync_directory(dir: &Path) -> anyhow::Result<()> {
    fs::File::open(dir)?.sync_all()?;
    Ok(())
}

pub(crate) fn persist(dir: &Path, request: &LogQsoOnceRequest) -> anyhow::Result<()> {
    validate(request)?;
    let encoded = request.encode_to_vec();
    if encoded.len() > MAX_PENDING_BYTES {
        bail!("pending QSO exceeds the supported size");
    }
    validate_directory(dir)?;
    ensure_directory(dir)?;
    validate_directory(dir)?;
    let path = operation_path(dir, &request.operation_id)?;
    let mut temp = tempfile::NamedTempFile::new_in(dir)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        temp.as_file()
            .set_permissions(fs::Permissions::from_mode(0o600))?;
    }
    temp.write_all(&encoded)?;
    temp.as_file().sync_all()?;
    temp.persist_noclobber(path).map_err(|e| e.error)?;
    #[cfg(unix)]
    sync_directory(dir)?;
    Ok(())
}

pub(crate) fn persist_or_confirm(dir: &Path, request: &LogQsoOnceRequest) -> anyhow::Result<()> {
    match persist(dir, request) {
        Ok(()) => Ok(()),
        Err(error) => {
            if load(dir).is_ok_and(|items| items.contains(request)) {
                #[cfg(unix)]
                sync_directory(dir)?;
                Ok(())
            } else {
                Err(error)
            }
        }
    }
}

pub(crate) fn load(dir: &Path) -> anyhow::Result<Vec<LogQsoOnceRequest>> {
    if !validate_directory(dir)? {
        return Ok(Vec::new());
    }
    let mut paths = fs::read_dir(dir)?
        .map(|e| e.map(|e| e.path()))
        .collect::<Result<Vec<_>, _>>()?;
    paths.sort();
    let mut requests = Vec::new();
    for path in paths {
        if path.extension().and_then(|s| s.to_str()) != Some("qso") {
            continue;
        }
        let metadata = fs::symlink_metadata(&path)?;
        if !metadata.is_file() || metadata.len() > MAX_PENDING_BYTES as u64 {
            bail!("invalid pending QSO file");
        }
        let request = LogQsoOnceRequest::decode(fs::read(&path)?.as_slice())?;
        validate(&request)?;
        if path != operation_path(dir, &request.operation_id)? {
            bail!("pending QSO ID does not match its file");
        }
        requests.push(request);
    }
    Ok(requests)
}

pub(crate) fn remove(dir: &Path, request: &LogQsoOnceRequest) -> anyhow::Result<()> {
    if !validate_directory(dir)? {
        bail!("pending QSO directory is missing");
    }
    match fs::remove_file(operation_path(dir, &request.operation_id)?) {
        Ok(()) => {}
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => return Err(error.into()),
    }
    #[cfg(unix)]
    sync_directory(dir)?;
    Ok(())
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::default_trait_access)]
mod tests {
    use super::*;
    #[test]
    fn pending_requests_round_trip_without_overwriting_other_files() {
        let temp = tempfile::tempdir().unwrap();
        let dir = temp.path().join("nested").join("pending");
        let request = LogQsoOnceRequest {
            operation_id: uuid::Uuid::new_v4().to_string(),
            expected_logbook_id: uuid::Uuid::new_v4().to_string(),
            qso: Some(Default::default()),
            sync_to_qrz: true,
            sync_to_lotw: false,
        };
        persist(&dir, &request).unwrap();
        assert!(persist(&dir, &request).is_err());
        assert_eq!(load(&dir).unwrap(), vec![request.clone()]);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            for path in [&dir, &temp.path().join("nested")] {
                assert_eq!(
                    fs::metadata(path).unwrap().permissions().mode() & 0o777,
                    0o700
                );
            }
            assert_eq!(
                fs::metadata(operation_path(&dir, &request.operation_id).unwrap())
                    .unwrap()
                    .permissions()
                    .mode()
                    & 0o777,
                0o600
            );
        }
        remove(&dir, &request).unwrap();
        assert!(load(&dir).unwrap().is_empty());
    }
    #[test]
    fn corrupt_pending_file_blocks_recovery() {
        let temp = tempfile::tempdir().unwrap();
        fs::write(temp.path().join("corrupt.qso"), [0xff]).unwrap();
        assert!(load(temp.path()).is_err());
    }

    #[test]
    fn separate_operations_survive_restart_and_one_completion() {
        let temp = tempfile::tempdir().unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(temp.path(), fs::Permissions::from_mode(0o700)).unwrap();
        }
        let make_request = || LogQsoOnceRequest {
            operation_id: uuid::Uuid::new_v4().to_string(),
            expected_logbook_id: uuid::Uuid::new_v4().to_string(),
            qso: Some(Default::default()),
            ..Default::default()
        };
        let first = make_request();
        let second = make_request();
        persist(temp.path(), &first).unwrap();
        persist(temp.path(), &second).unwrap();
        let recovered = load(temp.path()).unwrap();
        assert_eq!(recovered.len(), 2);
        assert!(recovered.contains(&first));
        assert!(recovered.contains(&second));
        remove(temp.path(), &first).unwrap();
        assert_eq!(load(temp.path()).unwrap(), vec![second]);
    }

    #[cfg(unix)]
    #[test]
    fn rejects_shared_or_symlinked_journal_directories() {
        use std::os::unix::fs::{symlink, PermissionsExt};
        let temp = tempfile::tempdir().unwrap();
        let shared = temp.path().join("shared");
        fs::create_dir(&shared).unwrap();
        fs::set_permissions(&shared, fs::Permissions::from_mode(0o755)).unwrap();
        assert!(load(&shared).is_err());
        let target = temp.path().join("target");
        fs::create_dir(&target).unwrap();
        fs::set_permissions(&target, fs::Permissions::from_mode(0o700)).unwrap();
        let link = temp.path().join("link");
        symlink(&target, &link).unwrap();
        assert!(load(&link).is_err());
        let request = LogQsoOnceRequest {
            operation_id: uuid::Uuid::new_v4().to_string(),
            expected_logbook_id: uuid::Uuid::new_v4().to_string(),
            qso: Some(Default::default()),
            ..Default::default()
        };
        assert!(persist(&link, &request).is_err());
        assert!(fs::read_dir(&target).unwrap().next().is_none());
    }

    #[test]
    fn rejects_oversized_request_before_creating_the_journal() {
        let temp = tempfile::tempdir().unwrap();
        let dir = temp.path().join("pending");
        let mut request = LogQsoOnceRequest {
            operation_id: uuid::Uuid::new_v4().to_string(),
            expected_logbook_id: uuid::Uuid::new_v4().to_string(),
            qso: Some(Default::default()),
            ..Default::default()
        };
        let initial_len = MAX_PENDING_BYTES - 128;
        request.qso.as_mut().unwrap().notes = Some("x".repeat(initial_len));
        let overhead = request.encoded_len() - initial_len;
        request.qso.as_mut().unwrap().notes = Some("x".repeat(MAX_PENDING_BYTES - overhead + 1));
        assert_eq!(request.encoded_len(), MAX_PENDING_BYTES + 1);
        assert!(persist(&dir, &request).is_err());
        assert!(!dir.exists());
        request.qso.as_mut().unwrap().notes = Some("x".repeat(MAX_PENDING_BYTES - overhead));
        assert_eq!(request.encoded_len(), MAX_PENDING_BYTES);
        persist(&dir, &request).unwrap();
        assert_eq!(load(&dir).unwrap(), vec![request]);
    }
}
