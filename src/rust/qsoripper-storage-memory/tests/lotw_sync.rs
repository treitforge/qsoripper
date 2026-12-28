//! `LoTW` sync tests for the in-memory storage adapter.

#![allow(clippy::expect_used)]

use prost_types::Timestamp;
use qsoripper_core::adif::parse_adi_qsos;
use qsoripper_core::lotw::{
    execute_sync, upload_single_qso, LotwApi, LotwError, LotwReport, LotwUploadResult,
};
use qsoripper_core::proto::qsoripper::domain::{Band, LotwSyncStatus, Mode, QslStatus, QsoRecord};
use qsoripper_core::proto::qsoripper::services::LogQsoOnceSyncState;
use qsoripper_core::storage::{
    CreateOperation, LogbookCounts, LogbookStore, QsoHistoryPage, QsoListQuery, StorageError,
    SyncMetadata,
};
use qsoripper_storage_memory::MemoryStorage;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::sync::Mutex;
use tokio::sync::Notify;

struct MockLotwApi {
    report: LotwReport,
    edit_on_fetch: Option<(Arc<MemoryStorage>, QsoRecord)>,
    upload_error: Option<&'static str>,
    fetch_error: Option<&'static str>,
    fetched_since: Mutex<Vec<Option<String>>>,
    uploaded: Mutex<Vec<String>>,
}

struct BlockingLotwApi {
    calls: AtomicUsize,
    started: Notify,
    release: Notify,
}

struct ContendedStore(MemoryStorage);

#[tonic::async_trait]
impl LogbookStore for ContendedStore {
    async fn logbook_identity(&self) -> Result<String, StorageError> {
        self.0.logbook_identity().await
    }
    async fn try_upload_lease(
        &self,
        id: &str,
        provider: qsoripper_core::storage::CreateSyncProvider,
    ) -> Result<Option<Box<dyn Send>>, StorageError> {
        self.0.try_upload_lease(id, provider).await
    }
    async fn begin_upload_claim(
        &self,
        id: &str,
        provider: qsoripper_core::storage::CreateSyncProvider,
        operation: Option<&str>,
    ) -> Result<Option<qsoripper_core::storage::UploadClaim>, StorageError> {
        self.0.begin_upload_claim(id, provider, operation).await
    }
    async fn list_upload_claims(
        &self,
    ) -> Result<Vec<qsoripper_core::storage::UploadClaim>, StorageError> {
        self.0.list_upload_claims().await
    }
    async fn complete_upload_claim(
        &self,
        _: &qsoripper_core::storage::UploadClaim,
        _: qsoripper_core::storage::UploadCompletion,
        _: Option<i32>,
    ) -> Result<bool, StorageError> {
        Err(StorageError::backend(
            "Could not record the LoTW upload result",
        ))
    }
    async fn insert_qso(&self, qso: &QsoRecord) -> Result<(), StorageError> {
        self.0.insert_qso(qso).await
    }
    async fn update_qso(&self, qso: &QsoRecord) -> Result<bool, StorageError> {
        self.0.update_qso(qso).await
    }
    async fn update_qso_if_unchanged(
        &self,
        _: &QsoRecord,
        _: &QsoRecord,
    ) -> Result<bool, StorageError> {
        Ok(false)
    }
    async fn update_qrz_sync_metadata(
        &self,
        id: &str,
        expected: Option<&Timestamp>,
        remote_id: &str,
    ) -> Result<Option<QsoRecord>, StorageError> {
        self.0
            .update_qrz_sync_metadata(id, expected, remote_id)
            .await
    }
    async fn delete_qso(&self, id: &str) -> Result<bool, StorageError> {
        self.0.delete_qso(id).await
    }
    async fn soft_delete_qso(
        &self,
        id: &str,
        time: i64,
        pending: bool,
    ) -> Result<bool, StorageError> {
        self.0.soft_delete_qso(id, time, pending).await
    }
    async fn restore_qso(&self, id: &str) -> Result<bool, StorageError> {
        self.0.restore_qso(id).await
    }
    async fn get_qso(&self, id: &str) -> Result<Option<QsoRecord>, StorageError> {
        self.0.get_qso(id).await
    }
    async fn list_qsos(&self, query: &QsoListQuery) -> Result<Vec<QsoRecord>, StorageError> {
        self.0.list_qsos(query).await
    }
    async fn list_qso_history(
        &self,
        call: &str,
        limit: u32,
    ) -> Result<QsoHistoryPage, StorageError> {
        self.0.list_qso_history(call, limit).await
    }
    async fn qso_counts(&self) -> Result<LogbookCounts, StorageError> {
        self.0.qso_counts().await
    }
    async fn get_sync_metadata(&self) -> Result<SyncMetadata, StorageError> {
        self.0.get_sync_metadata().await
    }
    async fn upsert_sync_metadata(&self, metadata: &SyncMetadata) -> Result<(), StorageError> {
        self.0.upsert_sync_metadata(metadata).await
    }
    async fn purge_deleted_qsos(
        &self,
        ids: &[String],
        older: Option<i64>,
    ) -> Result<u32, StorageError> {
        self.0.purge_deleted_qsos(ids, older).await
    }
}

#[tokio::test]
async fn successful_upload_reports_failure_when_sync_metadata_cannot_be_recorded() {
    let store = ContendedStore(MemoryStorage::new());
    let snapshot = qso("contended", 1_754_621_400);
    store.insert_qso(&snapshot).await.expect("insert QSO");
    let api = MockLotwApi::successful(LotwReport::default());

    let error = upload_single_qso(&api, &store, &snapshot)
        .await
        .expect_err("a failed metadata patch must leave the upload outcome uncertain");
    assert!(error.to_string().contains("Could not record"));
    assert_eq!(*api.uploaded.lock().expect("uploads"), vec!["contended"]);
    assert_eq!(
        store
            .get_qso("contended")
            .await
            .expect("read QSO")
            .expect("QSO")
            .lotw_sync_status,
        snapshot.lotw_sync_status
    );
}

#[tonic::async_trait]
impl LotwApi for BlockingLotwApi {
    async fn upload_qsos(&self, qsos: &[QsoRecord]) -> Result<LotwUploadResult, LotwError> {
        if self.calls.fetch_add(1, Ordering::SeqCst) == 0 {
            self.started.notify_one();
            self.release.notified().await;
        }
        Ok(LotwUploadResult {
            submitted: u32::try_from(qsos.len()).unwrap_or(u32::MAX),
        })
    }

    async fn fetch_confirmations(&self, _: Option<&str>) -> Result<LotwReport, LotwError> {
        Ok(LotwReport::default())
    }
}

#[tokio::test]
async fn bulk_upload_followed_by_waiting_single_upload_sends_qso_once() {
    let store = Arc::new(MemoryStorage::new());
    let snapshot = qso("overlap", 1_754_621_400);
    store.insert_qso(&snapshot).await.expect("insert QSO");
    let api = Arc::new(BlockingLotwApi {
        calls: AtomicUsize::new(0),
        started: Notify::new(),
        release: Notify::new(),
    });
    let lock = Arc::new(tokio::sync::Mutex::new(()));
    let bulk = {
        let (api, store, lock) = (api.clone(), store.clone(), lock.clone());
        tokio::spawn(async move {
            let _guard = lock.lock().await;
            execute_sync(api.as_ref(), store.as_ref(), false, true, false)
                .await
                .expect("bulk sync");
        })
    };
    api.started.notified().await;
    let single = {
        let (api, store, lock) = (api.clone(), store.clone(), lock.clone());
        tokio::spawn(async move {
            let _guard = lock.lock().await;
            upload_single_qso(api.as_ref(), store.as_ref(), &snapshot)
                .await
                .expect("single sync")
        })
    };
    api.release.notify_one();
    bulk.await.expect("bulk task");
    let saved = single.await.expect("single task");
    assert_eq!(api.calls.load(Ordering::SeqCst), 1);
    assert_eq!(
        LotwSyncStatus::try_from(saved.lotw_sync_status),
        Ok(LotwSyncStatus::Uploaded)
    );
}

impl MockLotwApi {
    fn successful(report: LotwReport) -> Self {
        Self {
            report,
            edit_on_fetch: None,
            upload_error: None,
            fetch_error: None,
            fetched_since: Mutex::new(Vec::new()),
            uploaded: Mutex::new(Vec::new()),
        }
    }

    fn failing(upload_error: Option<&'static str>, fetch_error: Option<&'static str>) -> Self {
        Self {
            report: LotwReport::default(),
            edit_on_fetch: None,
            upload_error,
            fetch_error,
            fetched_since: Mutex::new(Vec::new()),
            uploaded: Mutex::new(Vec::new()),
        }
    }
}

#[tonic::async_trait]
impl LotwApi for MockLotwApi {
    async fn upload_qsos(&self, qsos: &[QsoRecord]) -> Result<LotwUploadResult, LotwError> {
        self.uploaded
            .lock()
            .expect("capture uploads")
            .extend(qsos.iter().map(|q| q.local_id.clone()));
        if let Some(message) = self.upload_error {
            return Err(LotwError::Tqsl(message.to_string()));
        }
        Ok(LotwUploadResult {
            submitted: u32::try_from(qsos.len()).unwrap_or(u32::MAX),
        })
    }

    async fn fetch_confirmations(&self, since: Option<&str>) -> Result<LotwReport, LotwError> {
        self.fetched_since
            .lock()
            .expect("capture confirmation high-water")
            .push(since.map(str::to_string));
        if let Some(message) = self.fetch_error {
            return Err(LotwError::Network(message.to_string()));
        }
        if let Some((store, edit)) = &self.edit_on_fetch {
            assert!(store.update_qso(edit).await.expect("edit during download"));
        }
        Ok(self.report.clone())
    }
}

#[tokio::test]
async fn bulk_sync_skips_unresolved_lotw_create_but_not_qrz_create() {
    let store = MemoryStorage::new();
    let logbook_id = store.logbook_identity().await.expect("logbook identity");
    for (id, qrz_state, lotw_state) in [
        (
            "lotw-pending",
            LogQsoOnceSyncState::NotRequested,
            LogQsoOnceSyncState::Pending,
        ),
        (
            "lotw-unknown",
            LogQsoOnceSyncState::NotRequested,
            LogQsoOnceSyncState::Unknown,
        ),
        (
            "qrz-unknown",
            LogQsoOnceSyncState::Unknown,
            LogQsoOnceSyncState::NotRequested,
        ),
    ] {
        let operation = CreateOperation {
            operation_id: id.to_string(),
            request_digest: vec![1],
            local_id: id.to_string(),
            qrz_sync_state: qrz_state as i32,
            lotw_sync_state: lotw_state as i32,
            qrz_logid: None,
        };
        store
            .create_qso_once(&logbook_id, &operation, &qso(id, 1_754_621_400))
            .await
            .expect("create QSO");
    }
    let api = MockLotwApi::successful(LotwReport::default());
    let result = execute_sync(&api, &store, false, true, false)
        .await
        .expect("sync");
    assert_eq!(*api.uploaded.lock().expect("uploads"), vec!["qrz-unknown"]);
    assert_eq!(result.error_records, 2);
    assert!(result
        .error_summary
        .as_deref()
        .is_some_and(|text| text.contains("unresolved")));
}

#[tokio::test]
async fn sync_uploads_and_confirms_without_replacing_notes() {
    let store = MemoryStorage::new();
    let mut local = qso("local-1", 1_786_157_400);
    local.notes = Some("Keep this operator note.".to_string());
    store.insert_qso(&local).await.expect("insert local QSO");

    let confirmations = parse_adi_qsos(include_bytes!(
        "../../../../tests/fixtures/lotw_confirmations.adi"
    ))
    .await
    .expect("parse LoTW fixture");
    let api = MockLotwApi::successful(LotwReport {
        confirmations,
        high_water: Some("2026-08-09 12:34:56".to_string()),
    });

    let result = execute_sync(&api, &store, false, true, true)
        .await
        .expect("LoTW sync");

    assert_eq!(result.uploaded_records, 1);
    assert_eq!(result.confirmed_records, 1);
    let saved = store
        .get_qso("local-1")
        .await
        .expect("read QSO")
        .expect("saved QSO");
    assert_eq!(
        LotwSyncStatus::try_from(saved.lotw_sync_status),
        Ok(LotwSyncStatus::Confirmed)
    );
    assert_eq!(
        QslStatus::try_from(saved.lotw_sent_status),
        Ok(QslStatus::Yes)
    );
    assert_eq!(saved.worked_grid.as_deref(), Some("DM34"));
    assert_eq!(saved.notes.as_deref(), Some("Keep this operator note."));
    assert_eq!(
        store
            .get_sync_metadata()
            .await
            .expect("read metadata")
            .lotw_last_qsl
            .as_deref(),
        Some("2026-08-09 12:34:56")
    );
}

#[tokio::test]
async fn confirmation_keeps_local_grid_and_flags_only_new_portable_grids() {
    for (call, initial, marked, expected, expected_marker) in [
        ("W1AW/8", None, false, "FN31", true),
        ("W1AW/8", Some("EN80"), false, "EN80", false),
        ("W1AW/8", Some("EN80"), true, "EN80", true),
        ("W1AW", None, false, "FN31", false),
        ("W1AW", Some("EM79"), false, "EM79", false),
    ] {
        let store = MemoryStorage::new();
        let mut local = qso("local", 1_786_157_400);
        local.worked_callsign = call.into();
        local.worked_grid = initial.map(String::from);
        local.worked_grid_unverified = marked;
        local.worked_state = Some("OH".into());
        local.worked_cq_zone = Some(4);
        store.insert_qso(&local).await.expect("insert");
        let mut confirmation = qso("report", 1_786_157_400);
        confirmation.worked_callsign = call.into();
        confirmation.worked_grid = Some("FN31".into());
        confirmation.worked_state = Some("CT".into());
        confirmation.worked_cq_zone = Some(5);
        confirmation.worked_dxcc = Some(291);
        let api = MockLotwApi::successful(LotwReport {
            confirmations: vec![confirmation],
            high_water: None,
        });
        let result = execute_sync(&api, &store, false, false, true)
            .await
            .expect("sync");
        assert_eq!(result.confirmed_records, 1);
        let saved = store.get_qso("local").await.expect("read").expect("QSO");
        assert_eq!(saved.worked_grid.as_deref(), Some(expected));
        assert_eq!(saved.worked_grid_unverified, expected_marker);
        assert_eq!(saved.worked_state.as_deref(), Some("OH"));
        assert_eq!(saved.worked_cq_zone, Some(4));
        assert_eq!(saved.worked_dxcc, Some(291));
    }
}

#[tokio::test]
async fn repeated_confirmation_write_conflicts_do_not_report_success() {
    let store = ContendedStore(MemoryStorage::new());
    let local = qso("local", 1_786_157_400);
    store.insert_qso(&local).await.expect("insert");
    let api = MockLotwApi::successful(LotwReport {
        confirmations: vec![local],
        high_water: None,
    });
    let result = execute_sync(&api, &store, false, false, true)
        .await
        .expect("sync");
    assert_eq!(result.confirmed_records, 0);
    assert_eq!(result.unmatched_records, 0);
    assert_eq!(result.conflict_records, 1);
    let saved = store.get_qso("local").await.expect("read").expect("QSO");
    assert_ne!(saved.lotw_received, Some(true));
}

#[tokio::test]
async fn confirmation_cannot_attach_a_home_grid_after_a_portable_correction() {
    let store = Arc::new(MemoryStorage::new());
    let mut local = qso("local", 1_786_157_400);
    store.insert_qso(&local).await.expect("insert");
    let mut confirmation = local.clone();
    confirmation.worked_grid = Some("FN31".into());
    let mut api = MockLotwApi::successful(LotwReport {
        confirmations: vec![confirmation],
        high_water: None,
    });
    local.worked_callsign.push_str("/8");
    api.edit_on_fetch = Some((store.clone(), local.clone()));

    let result = execute_sync(&api, store.as_ref(), false, false, true)
        .await
        .expect("sync");
    assert_eq!(result.confirmed_records, 0);
    assert_eq!(result.unmatched_records, 1);
    let saved = store.get_qso("local").await.expect("read").expect("QSO");
    assert_eq!(saved.worked_callsign, local.worked_callsign);
    assert!(saved.worked_grid.is_none());
    assert_ne!(saved.lotw_received, Some(true));
}

#[tokio::test]
async fn sync_marks_ambiguous_matches_as_conflicts() {
    let store = MemoryStorage::new();
    store
        .insert_qso(&qso("local-1", 1_754_621_400))
        .await
        .expect("insert first QSO");
    store
        .insert_qso(&qso("local-2", 1_754_621_520))
        .await
        .expect("insert second QSO");
    let api = MockLotwApi::successful(LotwReport {
        confirmations: vec![qso("report-1", 1_754_621_460)],
        high_water: None,
    });

    let result = execute_sync(&api, &store, true, false, true)
        .await
        .expect("LoTW sync");

    assert_eq!(result.conflict_records, 1);
    for local_id in ["local-1", "local-2"] {
        let saved = store
            .get_qso(local_id)
            .await
            .expect("read QSO")
            .expect("saved QSO");
        assert_eq!(
            LotwSyncStatus::try_from(saved.lotw_sync_status),
            Ok(LotwSyncStatus::Conflict)
        );
    }
}

#[tokio::test]
async fn sync_persists_upload_and_download_failures_for_retry() {
    let store = MemoryStorage::new();
    store
        .insert_qso(&qso("local-1", 1_754_621_400))
        .await
        .expect("insert QSO");
    let api = MockLotwApi::failing(Some("signing failed"), Some("report unavailable"));

    let result = execute_sync(&api, &store, false, true, true)
        .await
        .expect("LoTW sync result");

    assert_eq!(result.error_records, 2);
    let error = result.error_summary.expect("error summary");
    assert!(error.contains("signing failed"));
    assert!(error.contains("report unavailable"));
    let saved = store
        .get_qso("local-1")
        .await
        .expect("read QSO")
        .expect("saved QSO");
    assert_eq!(
        LotwSyncStatus::try_from(saved.lotw_sync_status),
        Ok(LotwSyncStatus::LocalOnly)
    );
    assert_eq!(
        store
            .list_upload_claims()
            .await
            .expect("upload claims")
            .len(),
        1
    );
}

#[tokio::test]
async fn incremental_sync_preserves_high_water_and_reports_unmatched_qsos() {
    let store = MemoryStorage::new();
    let mut uploaded = qso("local-1", 1_754_621_400);
    uploaded.lotw_sync_status = LotwSyncStatus::Uploaded.into();
    store.insert_qso(&uploaded).await.expect("insert QSO");
    store
        .upsert_sync_metadata(&SyncMetadata {
            lotw_last_qsl: Some("2026-08-01 01:02:03".to_string()),
            ..SyncMetadata::default()
        })
        .await
        .expect("save metadata");
    let mut unmatched = qso("remote-1", 1_754_621_400);
    unmatched.worked_callsign = "W1AW".to_string();
    let api = MockLotwApi::successful(LotwReport {
        confirmations: vec![unmatched],
        high_water: None,
    });

    let result = execute_sync(&api, &store, false, true, true)
        .await
        .expect("incremental sync");

    assert_eq!(result.uploaded_records, 0);
    assert_eq!(result.unmatched_records, 1);
    assert_eq!(
        result.confirmation_high_water.as_deref(),
        Some("2026-08-01 01:02:03")
    );
    assert_eq!(
        api.fetched_since
            .lock()
            .expect("read captured high-water")
            .as_slice(),
        &[Some("2026-08-01 01:02:03".to_string())]
    );
}

#[tokio::test]
async fn full_sync_does_not_send_saved_high_water() {
    let store = MemoryStorage::new();
    store
        .upsert_sync_metadata(&SyncMetadata {
            lotw_last_qsl: Some("2026-08-01 01:02:03".to_string()),
            ..SyncMetadata::default()
        })
        .await
        .expect("save metadata");
    let api = MockLotwApi::successful(LotwReport::default());

    let result = execute_sync(&api, &store, true, false, true)
        .await
        .expect("full sync");

    assert_eq!(result.total_records, 0);
    assert_eq!(
        api.fetched_since
            .lock()
            .expect("read captured high-water")
            .as_slice(),
        &[None]
    );
}

#[tokio::test]
async fn single_upload_marks_unchanged_qso_as_uploaded() {
    let store = MemoryStorage::new();
    let snapshot = qso("local-1", 1_754_621_400);
    store.insert_qso(&snapshot).await.expect("insert QSO");
    let api = MockLotwApi::successful(LotwReport::default());

    let saved = upload_single_qso(&api, &store, &snapshot)
        .await
        .expect("single upload");

    assert_eq!(
        LotwSyncStatus::try_from(saved.lotw_sync_status),
        Ok(LotwSyncStatus::Uploaded)
    );
    assert_eq!(saved.lotw_sent, Some(true));
    assert!(saved.lotw_sent_date.is_some());
}

#[tokio::test]
async fn single_upload_uses_newer_record_when_edit_precedes_upload() {
    let store = MemoryStorage::new();
    let snapshot = qso("local-1", 1_754_621_400);
    store.insert_qso(&snapshot).await.expect("insert QSO");
    let mut current = snapshot.clone();
    current.updated_at = Some(timestamp(1_754_621_401));
    current.notes = Some("Edited before upload".to_string());
    current.lotw_sync_status = LotwSyncStatus::Modified as i32;
    store.update_qso(&current).await.expect("edit QSO");
    let api = MockLotwApi::successful(LotwReport::default());
    let saved = upload_single_qso(&api, &store, &snapshot)
        .await
        .expect("upload");
    assert_eq!(saved.notes.as_deref(), Some("Edited before upload"));
    assert_eq!(
        LotwSyncStatus::try_from(saved.lotw_sync_status),
        Ok(LotwSyncStatus::Uploaded)
    );
}

#[tokio::test]
async fn single_upload_keeps_concurrent_edit_pending() {
    let store = Arc::new(MemoryStorage::new());
    let snapshot = qso("local-1", 1_754_621_400);
    store.insert_qso(&snapshot).await.expect("insert QSO");
    let api = Arc::new(BlockingLotwApi {
        calls: AtomicUsize::new(0),
        started: Notify::new(),
        release: Notify::new(),
    });
    let upload = {
        let (store, api, snapshot) = (store.clone(), api.clone(), snapshot.clone());
        tokio::spawn(async move {
            upload_single_qso(api.as_ref(), store.as_ref(), &snapshot)
                .await
                .expect("single upload")
        })
    };
    api.started.notified().await;
    let mut current = snapshot.clone();
    current.updated_at = Some(timestamp(1_754_621_401));
    current.notes = Some("Changed during upload".to_string());
    store.update_qso(&current).await.expect("update QSO");
    api.release.notify_one();
    let saved = upload.await.expect("upload task");

    assert_eq!(
        LotwSyncStatus::try_from(saved.lotw_sync_status),
        Ok(LotwSyncStatus::Modified)
    );
    assert_eq!(saved.notes.as_deref(), Some("Changed during upload"));
}

#[tokio::test]
async fn single_upload_failure_retains_unknown_claim() {
    let store = MemoryStorage::new();
    let snapshot = qso("local-1", 1_754_621_400);
    store.insert_qso(&snapshot).await.expect("insert QSO");
    let api = MockLotwApi::failing(Some("certificate rejected"), None);

    let error = upload_single_qso(&api, &store, &snapshot)
        .await
        .expect_err("single upload failure");

    assert!(error.to_string().contains("certificate rejected"));
    let saved = store
        .get_qso("local-1")
        .await
        .expect("read QSO")
        .expect("saved QSO");
    assert_eq!(
        LotwSyncStatus::try_from(saved.lotw_sync_status),
        Ok(LotwSyncStatus::LocalOnly)
    );
    assert_eq!(
        store
            .list_upload_claims()
            .await
            .expect("upload claims")
            .len(),
        1
    );
}

#[tokio::test]
async fn single_upload_handles_deleted_and_missing_qsos() {
    let store = MemoryStorage::new();
    let snapshot = qso("deleted", 1_754_621_400);
    store.insert_qso(&snapshot).await.expect("insert QSO");
    store
        .soft_delete_qso("deleted", 1_754_621_500_000, false)
        .await
        .expect("delete QSO");
    let api = MockLotwApi::successful(LotwReport::default());

    let deleted = upload_single_qso(&api, &store, &snapshot)
        .await
        .expect("deleted QSO remains available");
    assert!(deleted.deleted_at.is_some());
    assert_eq!(
        LotwSyncStatus::try_from(deleted.lotw_sync_status),
        Ok(LotwSyncStatus::LocalOnly)
    );

    let missing = qso("missing", 1_754_621_400);
    let error = upload_single_qso(&api, &store, &missing)
        .await
        .expect_err("missing QSO");
    assert!(error.to_string().contains("disappeared"));
}

#[tokio::test]
async fn invalid_lotw_status_is_treated_as_pending() {
    let store = MemoryStorage::new();
    let mut local = qso("local-1", 1_754_621_400);
    local.lotw_sync_status = i32::MAX;
    store.insert_qso(&local).await.expect("insert QSO");
    let api = MockLotwApi::successful(LotwReport::default());

    let result = execute_sync(&api, &store, false, true, false)
        .await
        .expect("upload sync");

    assert_eq!(result.uploaded_records, 1);
}

fn qso(local_id: &str, seconds: i64) -> QsoRecord {
    QsoRecord {
        local_id: local_id.to_string(),
        station_callsign: "KC7AVA".to_string(),
        worked_callsign: "N7XAK".to_string(),
        utc_timestamp: Some(timestamp(seconds)),
        created_at: Some(timestamp(seconds)),
        updated_at: Some(timestamp(seconds)),
        band: Band::Band20m as i32,
        mode: Mode::Ft8 as i32,
        lotw_sync_status: LotwSyncStatus::LocalOnly as i32,
        ..QsoRecord::default()
    }
}

const fn timestamp(seconds: i64) -> Timestamp {
    Timestamp { seconds, nanos: 0 }
}

#[test]
fn sync_metadata_defaults_do_not_require_qrz_values() {
    let metadata = SyncMetadata {
        lotw_last_qsl: Some("2026-08-09 12:34:56".to_string()),
        ..SyncMetadata::default()
    };
    assert_eq!(metadata.qrz_qso_count, 0);
}
