//! Durable requests for create operations whose result may be unknown.

use anyhow::{bail, Context};
use prost::Message;
use qsoripper_core::proto::qsoripper::services::LogQsoOnceRequest;

const MAX_REQUEST_BYTES: usize = 4 * 1024 * 1024;
use std::{
    fs,
    io::{Read, Write},
    path::{Path, PathBuf},
};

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
    let base = PathBuf::from(base);
    if !base.is_absolute()
        || base
            .components()
            .any(|component| component == std::path::Component::ParentDir)
    {
        bail!("pending QSO directory must be absolute");
    }
    Ok(base.join("QsoRipper").join("win32-pending-creates"))
}

fn validate_directories(dir: &Path) -> anyhow::Result<()> {
    for path in dir.ancestors().collect::<Vec<_>>().into_iter().rev() {
        let metadata = match fs::symlink_metadata(path) {
            Ok(metadata) => metadata,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => break,
            Err(error) => return Err(error.into()),
        };
        if !metadata.is_dir() || metadata.file_type().is_symlink() {
            bail!("unsafe pending QSO directory");
        }
        #[cfg(windows)]
        {
            use std::os::windows::fs::MetadataExt;
            if metadata.file_attributes() & 0x400 != 0 {
                bail!("pending QSO directory is a reparse point");
            }
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = metadata.permissions().mode();
            if mode & 0o022 != 0 && mode & 0o1000 == 0 {
                bail!("unsafe writable pending QSO directory");
            }
        }
    }
    Ok(())
}

fn ensure_directory(dir: &Path) -> anyhow::Result<()> {
    validate_directories(dir)?;
    let mut missing = Vec::new();
    let mut cursor = dir;
    while !cursor.exists() {
        missing.push(cursor);
        cursor = cursor
            .parent()
            .context("pending QSO directory has no parent")?;
    }
    for path in missing.into_iter().rev() {
        #[cfg(unix)]
        let created = {
            use std::os::unix::fs::DirBuilderExt;
            fs::DirBuilder::new().mode(0o700).create(path)
        };
        #[cfg(not(unix))]
        let created = fs::create_dir(path);
        match created {
            Ok(()) => {
                #[cfg(unix)]
                sync_directory(
                    path.parent()
                        .context("pending QSO directory has no parent")?,
                )?;
            }
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists && path.is_dir() => {}
            Err(error) => return Err(error).context("cannot create pending QSO directory"),
        }
    }
    validate_directories(dir)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let metadata = fs::symlink_metadata(dir)?;
        if !metadata.is_dir() || metadata.permissions().mode() & 0o077 != 0 {
            bail!("pending QSO directory is not private");
        }
    }
    Ok(())
}

fn operation_path(dir: &Path, id: &str) -> anyhow::Result<PathBuf> {
    let id = uuid::Uuid::parse_str(id).context("invalid operation ID")?;
    Ok(dir.join(format!("{id}.qso")))
}

fn validate(request: &LogQsoOnceRequest) -> anyhow::Result<()> {
    let operation_id =
        uuid::Uuid::parse_str(&request.operation_id).context("invalid operation ID")?;
    let logbook_id =
        uuid::Uuid::parse_str(&request.expected_logbook_id).context("invalid logbook ID")?;
    if operation_id.is_nil()
        || logbook_id.is_nil()
        || operation_id.to_string() != request.operation_id
        || logbook_id.to_string() != request.expected_logbook_id
    {
        bail!("pending QSO identifiers are not canonical");
    }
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
    if request.encoded_len() > MAX_REQUEST_BYTES {
        bail!("pending QSO is too large");
    }
    ensure_directory(dir)?;
    let path = operation_path(dir, &request.operation_id)?;
    let mut temp = tempfile::NamedTempFile::new_in(dir)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        temp.as_file()
            .set_permissions(fs::Permissions::from_mode(0o600))?;
    }
    temp.write_all(&request.encode_to_vec())?;
    temp.as_file().sync_all()?;
    temp.persist_noclobber(path).map_err(|e| e.error)?;
    #[cfg(unix)]
    sync_directory(dir)?;
    Ok(())
}

pub(crate) fn load(dir: &Path) -> anyhow::Result<Vec<LogQsoOnceRequest>> {
    validate_directories(dir)?;
    if !dir.exists() {
        return Ok(Vec::new());
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if fs::symlink_metadata(dir)?.permissions().mode() & 0o077 != 0 {
            bail!("pending QSO directory is not private");
        }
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
        if !metadata.is_file() || metadata.len() > MAX_REQUEST_BYTES as u64 {
            bail!("invalid pending QSO file");
        }
        let mut options = fs::OpenOptions::new();
        options.read(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
            if metadata.permissions().mode() & 0o077 != 0 {
                bail!("pending QSO file is not private");
            }
            options.custom_flags(libc::O_NOFOLLOW);
        }
        #[cfg(windows)]
        {
            use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
            if metadata.file_attributes() & 0x400 != 0 {
                bail!("pending QSO file is a reparse point");
            }
            options.custom_flags(0x0020_0000);
        }
        let file = options.open(&path)?;
        let opened = file.metadata()?;
        if !opened.is_file() {
            bail!("invalid pending QSO file");
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            if opened.permissions().mode() & 0o077 != 0 {
                bail!("pending QSO file is not private");
            }
        }
        #[cfg(windows)]
        {
            use std::os::windows::fs::MetadataExt;
            if opened.file_attributes() & 0x400 != 0 {
                bail!("pending QSO file is a reparse point");
            }
        }
        let mut bytes = Vec::new();
        file.take(MAX_REQUEST_BYTES as u64 + 1)
            .read_to_end(&mut bytes)?;
        if bytes.len() > MAX_REQUEST_BYTES {
            bail!("invalid pending QSO file");
        }
        let request = LogQsoOnceRequest::decode(bytes.as_slice())?;
        validate(&request)?;
        if path != operation_path(dir, &request.operation_id)? {
            bail!("pending QSO ID does not match its file");
        }
        requests.push(request);
    }
    Ok(requests)
}

pub(crate) fn remove(dir: &Path, request: &LogQsoOnceRequest) -> anyhow::Result<()> {
    validate_directories(dir)?;
    fs::remove_file(operation_path(dir, &request.operation_id)?)?;
    #[cfg(unix)]
    sync_directory(dir)?;
    Ok(())
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    fn private_tempdir() -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(dir.path(), fs::Permissions::from_mode(0o700)).unwrap();
        }
        dir
    }
    #[test]
    fn pending_requests_round_trip_without_overwriting_other_files() {
        let temp = private_tempdir();
        let dir = temp.path().join("nested").join("pending");
        let request = LogQsoOnceRequest {
            operation_id: uuid::Uuid::new_v4().to_string(),
            expected_logbook_id: uuid::Uuid::new_v4().to_string(),
            qso: Some(qsoripper_core::proto::qsoripper::domain::QsoRecord::default()),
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
        let temp = private_tempdir();
        fs::write(temp.path().join("corrupt.qso"), [0xff]).unwrap();
        assert!(load(temp.path()).is_err());
    }

    #[test]
    fn oversized_request_is_not_persisted() {
        let temp = private_tempdir();
        let dir = temp.path().join("pending");
        let mut request = LogQsoOnceRequest {
            operation_id: uuid::Uuid::new_v4().to_string(),
            expected_logbook_id: uuid::Uuid::new_v4().to_string(),
            qso: Some(qsoripper_core::proto::qsoripper::domain::QsoRecord::default()),
            ..LogQsoOnceRequest::default()
        };
        request.qso.as_mut().unwrap().comment = Some("x".repeat(MAX_REQUEST_BYTES));
        assert!(persist(&dir, &request).is_err());
        assert!(load(&dir).unwrap().is_empty());
        request.qso.as_mut().unwrap().comment = Some("x".repeat(MAX_REQUEST_BYTES - 1024));
        persist(&dir, &request).unwrap();
        assert_eq!(load(&dir).unwrap(), vec![request]);
    }

    #[cfg(unix)]
    #[test]
    fn journal_refuses_symlinked_ancestor_and_entry() {
        use std::os::unix::fs::symlink;
        let temp = private_tempdir();
        let target = temp.path().join("target");
        fs::create_dir(&target).unwrap();
        symlink(&target, temp.path().join("link")).unwrap();
        let linked_dir = temp.path().join("link").join("pending");
        let request = LogQsoOnceRequest {
            operation_id: uuid::Uuid::new_v4().to_string(),
            expected_logbook_id: uuid::Uuid::new_v4().to_string(),
            qso: Some(qsoripper_core::proto::qsoripper::domain::QsoRecord::default()),
            ..LogQsoOnceRequest::default()
        };
        assert!(persist(&linked_dir, &request).is_err());
        assert!(!target.join("pending").exists());
        let dir = temp.path().join("pending");
        persist(&dir, &request).unwrap();
        let file = operation_path(&dir, &request.operation_id).unwrap();
        fs::remove_file(&file).unwrap();
        let outside = temp.path().join("outside");
        fs::write(&outside, b"untouched").unwrap();
        symlink(&outside, &file).unwrap();
        assert!(load(&dir).is_err());
        assert_eq!(fs::read(&outside).unwrap(), b"untouched");
    }
}
