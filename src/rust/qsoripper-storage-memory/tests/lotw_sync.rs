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
    async fn update_provider_metadata(
        &self,
        provider: qsoripper_core::storage::CreateSyncProvider,
        metadata: &SyncMetadata,
    ) -> Result<(), StorageError> {
        self.0.update_provider_metadata(provider, metadata).await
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
        let mut confirmation = confirmation("report", 1_786_157_400);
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
        confirmations: vec![confirmation(
            "report",
            local.utc_timestamp.expect("timestamp").seconds,
        )],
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
    confirmation.qsl_received_status = QslStatus::Yes.into();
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
        confirmations: vec![confirmation("report-1", 1_754_621_460)],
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
    let mut unmatched = confirmation("remote-1", 1_754_621_400);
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
        &[Some("1970-01-01".into())]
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
async fn invalid_lotw_status_cannot_authorize_an_upload() {
    let store = MemoryStorage::new();
    let mut local = qso("local-1", 1_754_621_400);
    local.lotw_sync_status = i32::MAX;
    store.insert_qso(&local).await.expect("insert QSO");
    let api = MockLotwApi::successful(LotwReport::default());

    let result = execute_sync(&api, &store, false, true, false)
        .await
        .expect("upload sync");

    assert_eq!(result.uploaded_records, 0);
    assert!(api.uploaded.lock().expect("uploads").is_empty());
}

#[tokio::test]
async fn lotw_import_refresh_can_exclude_a_queued_contact_and_a_stale_file_cannot_requeue_it() {
    use qsoripper_core::application::logbook::LogbookEngine;
    let store = Arc::new(MemoryStorage::new());
    let engine = LogbookEngine::new(store.clone());
    for (status, refresh, counts) in [
        ("Q", false, (1, 0)),
        ("N", true, (0, 1)),
        ("Q", true, (0, 0)),
    ] {
        let adif = format!("<STATION_CALLSIGN:6>KC7AVA<CALL:4>W1AW<QSO_DATE:8>20260203<TIME_ON:6>120000<BAND:3>20M<MODE:2>CW<LOTW_QSL_SENT:1>{status}<EOR>");
        let records = parse_adi_qsos(adif.as_bytes()).await.expect("parse");
        let summary = engine
            .import_adif_qsos(records, None, refresh)
            .await
            .expect("import");
        assert_eq!((summary.records_imported, summary.records_updated), counts);
    }
    let api = MockLotwApi::successful(LotwReport::default());
    let result = execute_sync(&api, store.as_ref(), false, true, false)
        .await
        .expect("sync");
    assert_eq!(result.uploaded_records, 0);
    assert!(api.uploaded.lock().expect("uploads").is_empty());
}

#[tokio::test]
async fn lotw_edit_and_merge_can_exclude_an_upload_even_while_an_attempt_finishes() {
    use qsoripper_core::application::logbook::LogbookEngine;
    use qsoripper_core::storage::{CreateSyncProvider, UploadCompletion};

    for merge in [false, true] {
        let store = Arc::new(MemoryStorage::new());
        let engine = LogbookEngine::new(store.clone());
        let local = qso("local", 1_754_621_400);
        store.insert_qso(&local).await.expect("insert");
        let claim = store
            .begin_upload_claim("local", CreateSyncProvider::Lotw, None)
            .await
            .expect("reserve")
            .expect("claim");
        let mut edit = local.clone();
        edit.lotw_sent_status = QslStatus::Ignore.into();
        edit.notes = Some("Operator correction".into());
        let saved = if merge {
            engine.merge_qso_update(local, edit).await.expect("merge")
        } else {
            engine.update_qso(edit).await.expect("edit")
        };
        assert_eq!(saved.lotw_sent_status, QslStatus::Ignore as i32);
        assert!(store
            .complete_upload_claim(
                &claim,
                UploadCompletion::Succeeded { qrz_logid: None },
                None
            )
            .await
            .expect("complete"));
        let mut saved = store.get_qso("local").await.expect("read").expect("saved");
        assert!(saved.lotw_sent_date.is_some());
        saved.lotw_sent_status = QslStatus::Yes.into();
        let saved = engine.update_qso(saved).await.expect("stale edit");
        assert_eq!(saved.lotw_sent_status, QslStatus::Ignore as i32);
        assert!(!qsoripper_core::storage::upload_is_eligible(
            &saved,
            CreateSyncProvider::Lotw
        ));
    }
}

#[tokio::test]
async fn lotw_notes_do_not_trigger_another_upload_but_frequency_changes_do() {
    use qsoripper_core::application::logbook::LogbookEngine;
    for status in [LotwSyncStatus::Uploaded, LotwSyncStatus::Confirmed] {
        let store = Arc::new(MemoryStorage::new());
        let engine = LogbookEngine::new(store.clone());
        let mut local = qso("local", 1_754_621_400);
        local.lotw_sync_status = status.into();
        local.lotw_sent = Some(true);
        local.lotw_sent_status = QslStatus::Yes.into();
        store.insert_qso(&local).await.expect("insert");
        local.notes = Some("Local notes".into());
        local.comment = Some("A new comment".into());
        let mut edited = engine.update_qso(local).await.expect("edit");
        assert_eq!(edited.lotw_sync_status, status as i32);
        let api = MockLotwApi::successful(LotwReport::default());
        let result = execute_sync(&api, store.as_ref(), false, true, false)
            .await
            .expect("sync");
        assert_eq!(result.uploaded_records, 0);
        edited.frequency_hz = Some(14_074_000);
        let changed = engine.update_qso(edited).await.expect("correction");
        assert_eq!(changed.lotw_sync_status, LotwSyncStatus::Modified as i32);
        let result = execute_sync(&api, store.as_ref(), false, true, false)
            .await
            .expect("sync");
        assert_eq!(result.uploaded_records, 1);
    }
}

#[tokio::test]
async fn lotw_failed_start_completes_the_create_journal_without_blocking_explicit_retry() {
    use qsoripper_core::lotw::{upload_created_qso, LotwClient, LotwConfig};
    use qsoripper_core::proto::qsoripper::domain::StationProfile;
    let store = MemoryStorage::new();
    let local = qso("original", 1_754_621_400);
    let operation = CreateOperation {
        operation_id: "once".into(),
        request_digest: vec![1],
        local_id: local.local_id.clone(),
        qrz_sync_state: LogQsoOnceSyncState::NotRequested.into(),
        lotw_sync_state: LogQsoOnceSyncState::Pending.into(),
        qrz_logid: None,
    };
    store
        .create_qso_once(
            &store.logbook_identity().await.expect("id"),
            &operation,
            &local,
        )
        .await
        .expect("save");
    let missing = std::env::temp_dir()
        .join(qsoripper_core::domain::qso::new_local_id())
        .join("missing");
    let client = LotwClient::new(
        LotwConfig::for_sync("", "", missing, "Test", true, false).expect("config"),
    )
    .expect("client")
    .with_upload_station(Some(StationProfile {
        station_callsign: local.station_callsign.clone(),
        ..Default::default()
    }));
    assert!(matches!(
        upload_created_qso(&client, &store, &local, "once").await,
        Err(LotwError::NotSent(_))
    ));
    let stored = store
        .get_create_operation("once")
        .await
        .expect("journal")
        .expect("entry");
    assert_eq!(stored.lotw_sync_state, LogQsoOnceSyncState::Failed as i32);
    assert!(store.list_upload_claims().await.expect("review").is_empty());
    let retry = MockLotwApi::successful(LotwReport::default());
    let result = execute_sync(&retry, &store, false, true, false)
        .await
        .expect("retry");
    assert_eq!(result.uploaded_records, 1);
}

#[tokio::test]
async fn lotw_missing_signer_releases_only_the_attempted_station_for_retry() {
    use qsoripper_core::lotw::{LotwClient, LotwConfig};
    use qsoripper_core::proto::qsoripper::domain::{StationProfile, StationSnapshot};
    let store = MemoryStorage::new();
    let mut home = qso("home", 1_754_621_400);
    home.station_snapshot = Some(StationSnapshot {
        station_callsign: "KC7AVA".into(),
        grid: Some("CN87ab".into()),
        ..Default::default()
    });
    let mut away = qso("away", 1_754_621_401);
    away.station_snapshot = Some(StationSnapshot {
        station_callsign: "KC7AVA".into(),
        grid: Some("DM34".into()),
        ..Default::default()
    });
    let mut other = qso("other", 1_754_621_402);
    other.station_callsign = "K7TST".into();
    for local in [&home, &away, &other] {
        store.insert_qso(local).await.expect("insert");
    }
    let missing = std::env::temp_dir()
        .join(qsoripper_core::domain::qso::new_local_id())
        .join("missing");
    let config = LotwConfig::new("K7TST", "fixture", missing, "Test station").expect("config");
    let api = LotwClient::new(config)
        .expect("client")
        .with_upload_station(Some(StationProfile {
            station_callsign: "kc7ava".into(),
            grid: Some("CN87".into()),
            ..Default::default()
        }));
    let result = execute_sync(&api, &store, false, true, false)
        .await
        .expect("sync");
    assert_eq!((result.uploaded_records, result.error_records), (0, 3));
    assert!(store.list_upload_claims().await.expect("claims").is_empty());
    assert_eq!(
        store
            .get_qso("home")
            .await
            .expect("read")
            .expect("home")
            .lotw_sync_status,
        LotwSyncStatus::Failed as i32
    );
    assert_eq!(store.get_qso("away").await.expect("read"), Some(away));
    assert_eq!(store.get_qso("other").await.expect("read"), Some(other));
    let retry = MockLotwApi::successful(LotwReport::default());
    let saved = upload_single_qso(&retry, &store, &home)
        .await
        .expect("retry");
    assert_eq!(saved.lotw_sync_status, LotwSyncStatus::Uploaded as i32);
}

#[tokio::test]
async fn lotw_exclusions_apply_to_batches_single_uploads_and_claims() {
    use qsoripper_core::storage::CreateSyncProvider;

    let store = MemoryStorage::new();
    let api = MockLotwApi::successful(LotwReport::default());
    for (id, status, sent) in [
        ("no", QslStatus::No, Some(false)),
        ("ignore", QslStatus::Ignore, None),
        ("legacy", QslStatus::Unspecified, Some(false)),
        ("queued", QslStatus::Queued, None),
        ("requested", QslStatus::Requested, None),
        ("absent", QslStatus::Unspecified, None),
    ] {
        let mut local = qso(id, 1_754_621_400);
        local.lotw_sent_status = status.into();
        local.lotw_sent = sent;
        store.insert_qso(&local).await.expect("insert");
    }
    let result = execute_sync(&api, &store, false, true, false)
        .await
        .expect("sync");
    assert_eq!(result.uploaded_records, 3);
    assert_eq!(result.error_records, 0);
    for id in ["no", "ignore", "legacy"] {
        let stale = qso(id, 1_754_621_400);
        assert!(upload_single_qso(&api, &store, &stale).await.is_err());
        assert!(store
            .begin_upload_claim(id, CreateSyncProvider::Lotw, None)
            .await
            .expect("claim")
            .is_none());
        let local = store.get_qso(id).await.expect("read").expect("local");
        assert_eq!(local.lotw_sync_status, LotwSyncStatus::LocalOnly as i32);
        assert!(local.lotw_sent_date.is_none());
    }
    let mut uploaded = api.uploaded.lock().expect("uploads").clone();
    uploaded.sort();
    assert_eq!(uploaded, ["absent", "queued", "requested"]);
    assert!(store.list_upload_claims().await.expect("claims").is_empty());
}

#[tokio::test]
async fn lotw_rejects_negative_missing_and_contradictory_confirmation_status() {
    for (card, lotw, received) in [
        (QslStatus::No, QslStatus::Unspecified, None),
        (QslStatus::Unspecified, QslStatus::Unspecified, None),
        (QslStatus::Yes, QslStatus::No, Some(false)),
        (QslStatus::Ignore, QslStatus::Yes, Some(true)),
    ] {
        let store = MemoryStorage::new();
        let local = qso("local", 1_754_621_400);
        store.insert_qso(&local).await.expect("insert");
        let mut remote = local.clone();
        remote.qsl_received_status = card.into();
        remote.lotw_received_status = lotw.into();
        remote.lotw_received = received;
        let api = MockLotwApi::successful(LotwReport {
            confirmations: vec![confirmation("valid", 1_754_621_400), remote],
            high_water: Some("2026-08-02 12:00:00".into()),
        });
        let result = execute_sync(&api, &store, false, false, true)
            .await
            .expect("sync");
        assert_eq!((result.confirmed_records, result.error_records), (0, 1));
        assert_eq!(store.get_qso("local").await.expect("read"), Some(local));
        assert!(store
            .get_sync_metadata()
            .await
            .expect("metadata")
            .lotw_last_qsl
            .is_none());
    }
}

#[tokio::test]
async fn lotw_matches_the_station_not_the_owner_and_requires_the_exact_mode() {
    let store = MemoryStorage::new();
    let mut local = qso("local", 1_754_621_400);
    local.owner_callsign = Some("W1AW".into());
    local.submode = Some("FT8".into());
    store.insert_qso(&local).await.expect("insert");
    let mut wrong = confirmation("wrong", 1_754_621_400);
    wrong.station_callsign = "W1AW".into();
    wrong
        .extra_fields
        .insert("APP_LOTW_OWNCALL".into(), "KC7AVA".into());
    let mut legacy = confirmation("legacy", 1_754_621_400);
    legacy.worked_callsign = "n7xak".into();
    legacy.station_callsign.clear();
    legacy
        .extra_fields
        .insert("APP_LOTW_OWNCALL".into(), "kc7ava".into());
    let mut mode = legacy.clone();
    mode.mode = Mode::Cw.into();
    let mut submode = legacy.clone();
    submode.submode = Some("FT4".into());
    let mut outside = legacy.clone();
    outside.utc_timestamp = Some(Timestamp {
        seconds: 1_754_621_400 + 1800,
        nanos: 1,
    });
    legacy.utc_timestamp = Some(timestamp(1_754_621_400 - 1800));
    let api = MockLotwApi::successful(LotwReport {
        confirmations: vec![wrong, mode, submode, outside, legacy],
        high_water: None,
    });
    let result = execute_sync(&api, &store, false, false, true)
        .await
        .expect("sync");
    assert_eq!((result.confirmed_records, result.unmatched_records), (1, 4));
    let saved = store.get_qso("local").await.expect("read").expect("local");
    assert_eq!(saved.lotw_received, Some(true));
    assert!(saved.lotw_received_date.is_none());
}

fn confirmation(id: &str, seconds: i64) -> QsoRecord {
    QsoRecord {
        qsl_received_status: QslStatus::Yes.into(),
        ..qso(id, seconds)
    }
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
