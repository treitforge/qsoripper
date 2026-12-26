//! Concurrent FFI calls against a private in-process gRPC server.

#![allow(
    unsafe_code,
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::wildcard_imports
)]

use std::ffi::{CStr, CString};
use std::sync::{mpsc, Arc, Barrier, Mutex};
use std::time::Duration;

use qsoripper_core::proto::qsoripper::services::{
    logbook_service_server::{LogbookService, LogbookServiceServer},
    lookup_service_server::{LookupService, LookupServiceServer},
    rig_control_service_server::{RigControlService, RigControlServiceServer},
    *,
};
use qsoripper_ffi::{
    qsr_ack_pending_create, qsr_connect, qsr_disconnect, qsr_edit_open, qsr_edit_save_structured,
    qsr_edit_session_free, qsr_extra_fields_count, qsr_extra_fields_free, qsr_extra_fields_get,
    qsr_get_rig_status, qsr_last_error, qsr_list_unresolved_uploads, qsr_log_qso,
    qsr_log_qso_once_structured, qsr_lookup, qsr_pending_create_count, qsr_pending_create_details,
    qsr_pending_create_open, qsr_resolve_unresolved_upload, qsr_retry_pending_create,
    qsr_unresolved_upload_count, qsr_unresolved_upload_free, qsr_unresolved_upload_get,
    QsrEditSession, QsrExtraField, QsrExtraFields, QsrLogQsoRequest, QsrLogQsoResult,
    QsrLookupResult, QsrMergeConflict, QsrQsoDetail, QsrRigStatus, QsrUnresolvedUploadEntry,
    QsrUnresolvedUploadList, QsrUpdateQsoRequest,
};
use tokio::sync::{oneshot, Notify};
use tokio_stream::wrappers::TcpListenerStream;
use tonic::{Request, Response, Status};

struct LookupFixture {
    started: mpsc::Sender<()>,
    release: Arc<Notify>,
}

#[tonic::async_trait]
impl LookupService for LookupFixture {
    async fn lookup(
        &self,
        request: Request<LookupRequest>,
    ) -> Result<Response<LookupResponse>, Status> {
        match request.into_inner().callsign.as_str() {
            "SLOW" => {
                self.started
                    .send(())
                    .map_err(|_| Status::cancelled("test stopped"))?;
                self.release.notified().await;
                Ok(Response::new(LookupResponse::default()))
            }
            "ERROR_A" => Err(Status::invalid_argument("error from call A")),
            "ERROR_B" => Err(Status::unavailable("error from call B")),
            _ => Err(Status::invalid_argument("unexpected call")),
        }
    }

    type StreamLookupStream = tokio_stream::Empty<Result<StreamLookupResponse, Status>>;

    async fn stream_lookup(
        &self,
        _: Request<StreamLookupRequest>,
    ) -> Result<Response<Self::StreamLookupStream>, Status> {
        Err(Status::unimplemented("unused"))
    }
    async fn get_cached_callsign(
        &self,
        _: Request<GetCachedCallsignRequest>,
    ) -> Result<Response<GetCachedCallsignResponse>, Status> {
        Err(Status::unimplemented("unused"))
    }
    async fn get_dxcc_entity(
        &self,
        _: Request<GetDxccEntityRequest>,
    ) -> Result<Response<GetDxccEntityResponse>, Status> {
        Err(Status::unimplemented("unused"))
    }
    async fn batch_lookup(
        &self,
        _: Request<BatchLookupRequest>,
    ) -> Result<Response<BatchLookupResponse>, Status> {
        Err(Status::unimplemented("unused"))
    }
}

struct RigFixture;

struct LogbookFixture {
    once_requests: Arc<Mutex<Vec<LogQsoOnceRequest>>>,
    resolutions: Arc<Mutex<Vec<ResolveUnresolvedUploadRequest>>>,
}

#[tonic::async_trait]
impl LogbookService for LogbookFixture {
    async fn list_unresolved_uploads(
        &self,
        request: Request<ListUnresolvedUploadsRequest>,
    ) -> Result<Response<ListUnresolvedUploadsResponse>, Status> {
        if request.into_inner().expected_logbook_id != "11111111-1111-4111-8111-111111111111" {
            return Err(Status::failed_precondition("logbook changed"));
        }
        let qso = qsoripper_core::proto::qsoripper::domain::QsoRecord {
            worked_callsign: "K1TEST".into(),
            utc_timestamp: Some(prost_types::Timestamp {
                seconds: 1_767_328_800,
                nanos: 0,
            }),
            ..Default::default()
        };
        Ok(Response::new(ListUnresolvedUploadsResponse {
            uploads: vec![
                UnresolvedUpload {
                    local_id: "fixture-qso".into(),
                    revision: "opaque revision".into(),
                    provider: 1,
                    state: 2,
                    attempted_qso: Some(qso.clone()),
                    attempted_at: None,
                },
                UnresolvedUpload {
                    local_id: "in-flight".into(),
                    revision: "opaque revision".into(),
                    provider: 2,
                    state: 1,
                    attempted_qso: Some(qso),
                    attempted_at: None,
                },
            ],
        }))
    }
    async fn resolve_unresolved_upload(
        &self,
        request: Request<ResolveUnresolvedUploadRequest>,
    ) -> Result<Response<ResolveUnresolvedUploadResponse>, Status> {
        let request = request.into_inner();
        if request.local_id == "in-flight"
            || request.expected_revision != "opaque revision"
            || request.expected_logbook_id != "11111111-1111-4111-8111-111111111111"
        {
            return Err(Status::failed_precondition("stale"));
        }
        self.resolutions.lock().unwrap().push(request);
        Ok(Response::new(ResolveUnresolvedUploadResponse {}))
    }
    async fn get_logbook_identity(
        &self,
        _: Request<GetLogbookIdentityRequest>,
    ) -> Result<Response<GetLogbookIdentityResponse>, Status> {
        Ok(Response::new(GetLogbookIdentityResponse {
            logbook_id: "11111111-1111-4111-8111-111111111111".into(),
        }))
    }
    async fn log_qso_once(
        &self,
        request: Request<LogQsoOnceRequest>,
    ) -> Result<Response<LogQsoOnceResponse>, Status> {
        let mut requests = self.once_requests.lock().unwrap();
        requests.push(request.into_inner());
        let call = requests
            .last()
            .and_then(|request| request.qso.as_ref())
            .map(|qso| qso.worked_callsign.as_str());
        if call == Some("K1SEALED") || call == Some("K1BROKEN") {
            return Ok(Response::new(LogQsoOnceResponse {
                disposition: 3,
                qrz_logid: (call == Some("K1BROKEN")).then(String::new),
                ..Default::default()
            }));
        }
        if requests
            .last()
            .and_then(|request| request.qso.as_ref())
            .is_some_and(|qso| qso.worked_callsign == "K1REJ")
        {
            return Err(Status::invalid_argument("invalid test QSO"));
        }
        if requests.len() == 1 {
            return Err(Status::unavailable("reply lost"));
        }
        Ok(Response::new(LogQsoOnceResponse {
            local_id: "22222222-2222-4222-8222-222222222222".into(),
            qso_state: 1,
            disposition: 2,
            qrz_sync_state: 1,
            lotw_sync_state: 1,
            ..Default::default()
        }))
    }
    async fn log_qso(
        &self,
        req: Request<LogQsoRequest>,
    ) -> Result<Response<LogQsoResponse>, Status> {
        let Some(qso) = req.into_inner().qso else {
            return Err(Status::invalid_argument("missing fixture QSO"));
        };
        if qso.worked_callsign != "K1TEST" {
            return Err(Status::invalid_argument("unexpected fixture QSO"));
        }
        if !qso.extra_fields.is_empty()
            && (qso.extra_fields.get("APP_NEW")
                != Some(&format!("  {}\nOTHER=x\r\n ", "é".repeat(200)))
                || qso.extra_fields.get("EMPTY").map(String::as_str) != Some("")
                || qso.extra_fields.len() != 2)
        {
            return Err(Status::invalid_argument("structured map mismatch"));
        }
        Ok(Response::new(LogQsoResponse {
            local_id: "fixture-id".into(),
            ..Default::default()
        }))
    }
    async fn update_qso(
        &self,
        _: Request<UpdateQsoRequest>,
    ) -> Result<Response<UpdateQsoResponse>, Status> {
        Err(Status::unimplemented("unused"))
    }
    async fn merge_qso_update(
        &self,
        req: Request<MergeQsoUpdateRequest>,
    ) -> Result<Response<MergeQsoUpdateResponse>, Status> {
        let req = req.into_inner();
        let base = req
            .base_qso
            .ok_or_else(|| Status::invalid_argument("missing base"))?;
        if base.local_id == "fixture-id" {
            return Err(Status::unimplemented("unused"));
        }
        if base.local_id == "conflict-id" {
            let mut current = base.clone();
            current.comment = Some("current".into());
            let group = QsoMergeConflictGroup {
                field_paths: vec!["comment".into()],
                extra_field_keys: Vec::new(),
            };
            if req.resolution_current.is_none() {
                return Ok(Response::new(MergeQsoUpdateResponse {
                    result: Some(merge_qso_update_response::Result::Conflict(
                        QsoMergeConflict {
                            current_qso: Some(current),
                            groups: vec![group],
                        },
                    )),
                    ..Default::default()
                }));
            }
            if req.resolution_current != Some(current)
                || req.resolutions
                    != vec![QsoMergeResolution {
                        group: Some(group),
                        choice: 2,
                    }]
            {
                return Err(Status::invalid_argument("bad conflict resolution"));
            }
            return Ok(Response::new(MergeQsoUpdateResponse {
                result: Some(merge_qso_update_response::Result::Qso(req.qso.unwrap())),
                ..Default::default()
            }));
        }
        let qso = req
            .qso
            .ok_or_else(|| Status::invalid_argument("missing desired"))?;
        if base.extra_fields.get("APP_TEXT").map(String::as_str) != Some("  hi\nNEW=value  ")
            || qso.extra_fields.get("APP_NEW")
                != Some(&format!("  {}\nOTHER=x\r\n ", "é".repeat(200)))
            || qso.extra_fields.get("EMPTY").map(String::as_str) != Some("")
            || qso.extra_fields.contains_key("APP_TEXT")
        {
            return Err(Status::invalid_argument("structured map mismatch"));
        }
        Ok(Response::new(MergeQsoUpdateResponse {
            result: Some(merge_qso_update_response::Result::Qso(qso)),
            ..Default::default()
        }))
    }
    async fn delete_qso(
        &self,
        _: Request<DeleteQsoRequest>,
    ) -> Result<Response<DeleteQsoResponse>, Status> {
        Err(Status::unimplemented("unused"))
    }
    async fn restore_qso(
        &self,
        _: Request<RestoreQsoRequest>,
    ) -> Result<Response<RestoreQsoResponse>, Status> {
        Err(Status::unimplemented("unused"))
    }
    async fn purge_deleted_qsos(
        &self,
        _: Request<PurgeDeletedQsosRequest>,
    ) -> Result<Response<PurgeDeletedQsosResponse>, Status> {
        Err(Status::unimplemented("unused"))
    }
    async fn get_qso(
        &self,
        req: Request<GetQsoRequest>,
    ) -> Result<Response<GetQsoResponse>, Status> {
        let mut qso = qsoripper_core::proto::qsoripper::domain::QsoRecord {
            local_id: req.into_inner().local_id,
            worked_callsign: "K1TEST".into(),
            band: qsoripper_core::domain::band::band_from_adif("20M")
                .unwrap()
                .into(),
            mode: qsoripper_core::domain::mode::mode_from_adif("SSB")
                .unwrap()
                .into(),
            utc_timestamp: Some(prost_types::Timestamp {
                seconds: 1_767_322_800,
                nanos: 123_000_000,
            }),
            ..Default::default()
        };
        qso.extra_fields
            .insert("APP_TEXT".into(), "  hi\nNEW=value  ".into());
        Ok(Response::new(GetQsoResponse { qso: Some(qso) }))
    }
    type ListQsosStream = tokio_stream::Empty<Result<ListQsosResponse, Status>>;
    async fn list_qsos(
        &self,
        _: Request<ListQsosRequest>,
    ) -> Result<Response<Self::ListQsosStream>, Status> {
        Err(Status::unimplemented("unused"))
    }
    type BackfillQsoEnrichmentStream =
        tokio_stream::Empty<Result<BackfillQsoEnrichmentResponse, Status>>;
    async fn backfill_qso_enrichment(
        &self,
        _: Request<BackfillQsoEnrichmentRequest>,
    ) -> Result<Response<Self::BackfillQsoEnrichmentStream>, Status> {
        Err(Status::unimplemented("unused"))
    }
    type SyncWithQrzStream = tokio_stream::Empty<Result<SyncWithQrzResponse, Status>>;
    async fn sync_with_qrz(
        &self,
        _: Request<SyncWithQrzRequest>,
    ) -> Result<Response<Self::SyncWithQrzStream>, Status> {
        Err(Status::unimplemented("unused"))
    }
    type SyncWithLotwStream = tokio_stream::Empty<Result<SyncWithLotwResponse, Status>>;
    async fn sync_with_lotw(
        &self,
        _: Request<SyncWithLotwRequest>,
    ) -> Result<Response<Self::SyncWithLotwStream>, Status> {
        Err(Status::unimplemented("unused"))
    }
    async fn get_sync_status(
        &self,
        _: Request<GetSyncStatusRequest>,
    ) -> Result<Response<GetSyncStatusResponse>, Status> {
        Err(Status::unimplemented("unused"))
    }
    async fn import_adif(
        &self,
        _: Request<tonic::Streaming<ImportAdifRequest>>,
    ) -> Result<Response<ImportAdifResponse>, Status> {
        Err(Status::unimplemented("unused"))
    }
    type ExportAdifStream = tokio_stream::Empty<Result<ExportAdifResponse, Status>>;
    async fn export_adif(
        &self,
        _: Request<ExportAdifRequest>,
    ) -> Result<Response<Self::ExportAdifStream>, Status> {
        Err(Status::unimplemented("unused"))
    }
}

#[tonic::async_trait]
impl RigControlService for RigFixture {
    async fn get_rig_status(
        &self,
        _: Request<GetRigStatusRequest>,
    ) -> Result<Response<GetRigStatusResponse>, Status> {
        Err(Status::unimplemented("unused"))
    }
    async fn get_rig_snapshot(
        &self,
        _: Request<GetRigSnapshotRequest>,
    ) -> Result<Response<GetRigSnapshotResponse>, Status> {
        Ok(Response::new(GetRigSnapshotResponse::default()))
    }
    async fn test_rig_connection(
        &self,
        _: Request<TestRigConnectionRequest>,
    ) -> Result<Response<TestRigConnectionResponse>, Status> {
        Err(Status::unimplemented("unused"))
    }
}

struct Fixture {
    endpoint: String,
    started: mpsc::Receiver<()>,
    release: Arc<Notify>,
    shutdown: Option<oneshot::Sender<()>>,
    thread: Option<std::thread::JoinHandle<()>>,
    finished: mpsc::Receiver<()>,
    once_requests: Arc<Mutex<Vec<LogQsoOnceRequest>>>,
    resolutions: Arc<Mutex<Vec<ResolveUnresolvedUploadRequest>>>,
}

impl Fixture {
    fn start() -> Self {
        let (endpoint_tx, endpoint_rx) = mpsc::sync_channel(1);
        let (started_tx, started_rx) = mpsc::channel();
        let (shutdown_tx, shutdown_rx) = oneshot::channel();
        let (finished_tx, finished_rx) = mpsc::channel();
        let release = Arc::new(Notify::new());
        let once_requests = Arc::new(Mutex::new(Vec::new()));
        let server_once_requests = Arc::clone(&once_requests);
        let resolutions = Arc::new(Mutex::new(Vec::new()));
        let server_resolutions = Arc::clone(&resolutions);
        let server_release = Arc::clone(&release);
        let thread = std::thread::spawn(move || {
            let runtime = tokio::runtime::Builder::new_multi_thread()
                .enable_all()
                .build()
                .unwrap();
            runtime.block_on(async move {
                let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
                endpoint_tx
                    .send(format!("http://{}", listener.local_addr().unwrap()))
                    .unwrap();
                tonic::transport::Server::builder()
                    .add_service(LogbookServiceServer::new(LogbookFixture {
                        once_requests: server_once_requests,
                        resolutions: server_resolutions,
                    }))
                    .add_service(LookupServiceServer::new(LookupFixture {
                        started: started_tx,
                        release: server_release,
                    }))
                    .add_service(RigControlServiceServer::new(RigFixture))
                    .serve_with_incoming_shutdown(TcpListenerStream::new(listener), async {
                        let _ = shutdown_rx.await;
                    })
                    .await
                    .unwrap();
            });
            let _ = finished_tx.send(());
        });
        Self {
            endpoint: endpoint_rx.recv_timeout(Duration::from_secs(5)).unwrap(),
            started: started_rx,
            release,
            shutdown: Some(shutdown_tx),
            thread: Some(thread),
            finished: finished_rx,
            once_requests,
            resolutions,
        }
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        self.release.notify_one();
        if let Some(shutdown) = self.shutdown.take() {
            let _ = shutdown.send(());
        }
        if self.finished.recv_timeout(Duration::from_secs(2)).is_ok() {
            if let Some(thread) = self.thread.take() {
                thread.join().unwrap();
            }
        }
    }
}

fn error() -> String {
    unsafe { CStr::from_ptr(qsr_last_error()) }
        .to_string_lossy()
        .into_owned()
}

#[test]
fn unresolved_upload_resolution_uses_snapshot_and_never_uploads() {
    let fixture = Fixture::start();
    let endpoint = CString::new(fixture.endpoint.clone()).unwrap();
    let client = unsafe { qsr_connect(endpoint.as_ptr()) };
    assert!(!client.is_null());
    let mut list: *mut QsrUnresolvedUploadList = std::ptr::null_mut();
    assert_eq!(
        unsafe { qsr_list_unresolved_uploads(client, &raw mut list) },
        0
    );
    assert_eq!(unsafe { qsr_unresolved_upload_count(list) }, 2);
    let mut entry: QsrUnresolvedUploadEntry = unsafe { std::mem::zeroed() };
    assert_eq!(
        unsafe { qsr_unresolved_upload_get(list, 0, &raw mut entry) },
        0
    );
    assert_eq!(entry.provider, 1);
    assert_eq!(entry.state, 2);
    assert!(unsafe { CStr::from_ptr(entry.context) }
        .to_string_lossy()
        .contains("K1TEST"));
    assert_eq!(
        unsafe {
            qsr_resolve_unresolved_upload(
                client,
                entry.logbook_id,
                entry.local_id,
                entry.provider,
                entry.revision,
                1,
                std::ptr::null(),
            )
        },
        -1
    );
    let mut inflight: QsrUnresolvedUploadEntry = unsafe { std::mem::zeroed() };
    assert_eq!(
        unsafe { qsr_unresolved_upload_get(list, 1, &raw mut inflight) },
        0
    );
    assert_eq!(inflight.state, 1);
    assert_eq!(
        unsafe {
            qsr_resolve_unresolved_upload(
                client,
                inflight.logbook_id,
                inflight.local_id,
                inflight.provider,
                inflight.revision,
                2,
                std::ptr::null(),
            )
        },
        -1
    );
    let logid = CString::new("verified-id").unwrap();
    assert_eq!(
        unsafe {
            qsr_resolve_unresolved_upload(
                client,
                entry.logbook_id,
                entry.local_id,
                entry.provider,
                entry.revision,
                1,
                logid.as_ptr(),
            )
        },
        0
    );
    let stale = CString::new("stale").unwrap();
    assert_eq!(
        unsafe {
            qsr_resolve_unresolved_upload(
                client,
                entry.logbook_id,
                entry.local_id,
                entry.provider,
                stale.as_ptr(),
                2,
                std::ptr::null(),
            )
        },
        -1
    );
    unsafe { qsr_unresolved_upload_free(list) };
    unsafe { qsr_disconnect(client) };
    let resolutions = fixture.resolutions.lock().unwrap();
    assert_eq!(resolutions.len(), 1);
    assert_eq!(resolutions[0].expected_revision, "opaque revision");
    assert_eq!(resolutions[0].qrz_logid.as_deref(), Some("verified-id"));
    assert_eq!(resolutions[0].action, 1);
    assert!(fixture.once_requests.lock().unwrap().is_empty());
}

fn private_tempdir() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(dir.path(), std::fs::Permissions::from_mode(0o700)).unwrap();
    }
    dir
}

#[test]
fn protected_create_survives_lost_reply() {
    const CHILD_ENDPOINT: &str = "QSORIPPER_FFI_PENDING_TEST_ENDPOINT";
    if let Ok(endpoint) = std::env::var(CHILD_ENDPOINT) {
        let endpoint = CString::new(endpoint).unwrap();
        let client = unsafe { qsr_connect(endpoint.as_ptr()) };
        assert!(!client.is_null());
        let mut request: QsrLogQsoRequest = unsafe { std::mem::zeroed() };
        request.callsign[..6].copy_from_slice(b"K1TEST");
        request.band[..3].copy_from_slice(b"20M");
        request.mode[..3].copy_from_slice(b"SSB");
        request.datetime[..16].copy_from_slice(b"2026-01-02 03:00");
        let mut output: QsrLogQsoResult = unsafe { std::mem::zeroed() };
        let mut state = 0;
        let mut id = [0_u8; 37];
        let report = CString::new("59").unwrap();
        assert_eq!(
            unsafe {
                qsr_log_qso_once_structured(
                    client,
                    &raw const request,
                    &raw mut output,
                    &raw mut state,
                    id.as_mut_ptr(),
                    id.len(),
                    14_225_123,
                    report.as_ptr(),
                    report.as_ptr(),
                    std::ptr::null(),
                    0,
                )
            },
            -2
        );
        assert_eq!(qsr_pending_create_count(), 1);
        let mut found_id = [0_u8; 37];
        let mut callsign = [0_u8; 32];
        assert_eq!(
            unsafe {
                qsr_pending_create_details(
                    0,
                    found_id.as_mut_ptr(),
                    found_id.len(),
                    callsign.as_mut_ptr(),
                    callsign.len(),
                )
            },
            0
        );
        assert_eq!(id, found_id);
        assert_eq!(&callsign[..6], b"K1TEST");
        let id_c = CString::new(&id[..36]).unwrap();
        assert_eq!(
            unsafe {
                qsr_retry_pending_create(client, id_c.as_ptr(), &raw mut output, &raw mut state)
            },
            0
        );
        assert_eq!(state, 1);
        assert_eq!(
            qsr_pending_create_count(),
            1,
            "keep journal until the caller acknowledges"
        );
        assert_eq!(unsafe { qsr_ack_pending_create(id_c.as_ptr()) }, 0);
        assert_eq!(qsr_pending_create_count(), 0);
        unsafe { qsr_disconnect(client) };
        return;
    }
    let fixture = Fixture::start();
    let temp = private_tempdir();
    let result = std::process::Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "protected_create_survives_lost_reply",
            "--nocapture",
        ])
        .env(CHILD_ENDPOINT, &fixture.endpoint)
        .env("XDG_DATA_HOME", temp.path())
        .env("LOCALAPPDATA", temp.path())
        .output()
        .unwrap();
    assert!(
        result.status.success(),
        "child test failed: {}",
        String::from_utf8_lossy(&result.stdout)
    );
    let requests = fixture.once_requests.lock().unwrap();
    assert_eq!(requests.len(), 2);
    assert_eq!(requests[0], requests[1]);
    assert!(!requests[0].sync_to_qrz && !requests[0].sync_to_lotw);
    assert_eq!(
        requests[0].qso.as_ref().unwrap().frequency_hz,
        Some(14_225_123)
    );
}

#[test]
fn invalid_argument_retains_pending_operation() {
    const CHILD_ENDPOINT: &str = "QSORIPPER_FFI_REJECT_TEST_ENDPOINT";
    if let Ok(endpoint) = std::env::var(CHILD_ENDPOINT) {
        let endpoint = CString::new(endpoint).unwrap();
        let client = unsafe { qsr_connect(endpoint.as_ptr()) };
        assert!(!client.is_null());
        let mut request: QsrLogQsoRequest = unsafe { std::mem::zeroed() };
        request.callsign[..5].copy_from_slice(b"K1REJ");
        request.band[..3].copy_from_slice(b"20M");
        request.mode[..3].copy_from_slice(b"SSB");
        request.datetime[..16].copy_from_slice(b"2026-01-02 03:00");
        let mut output: QsrLogQsoResult = unsafe { std::mem::zeroed() };
        let mut state = 0;
        let mut id = [0_u8; 37];
        let report = CString::new("59").unwrap();
        assert_eq!(
            unsafe {
                qsr_log_qso_once_structured(
                    client,
                    &raw const request,
                    &raw mut output,
                    &raw mut state,
                    id.as_mut_ptr(),
                    id.len(),
                    14_225_123,
                    report.as_ptr(),
                    report.as_ptr(),
                    std::ptr::null(),
                    0,
                )
            },
            -2
        );
        assert!(error().contains("rejected this attempt"));
        assert!(error().contains("unknown"));
        assert_eq!(qsr_pending_create_count(), 1);
        let id = CString::new(&id[..36]).unwrap();
        assert_eq!(
            unsafe {
                qsr_retry_pending_create(client, id.as_ptr(), &raw mut output, &raw mut state)
            },
            -2
        );
        assert_eq!(qsr_pending_create_count(), 1);
        unsafe { qsr_disconnect(client) };
        return;
    }
    let fixture = Fixture::start();
    let temp = private_tempdir();
    let result = std::process::Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "invalid_argument_retains_pending_operation",
            "--nocapture",
        ])
        .env(CHILD_ENDPOINT, &fixture.endpoint)
        .env("XDG_DATA_HOME", temp.path())
        .env("LOCALAPPDATA", temp.path())
        .output()
        .unwrap();
    assert!(
        result.status.success(),
        "child test failed: {}",
        String::from_utf8_lossy(&result.stdout)
    );
    let requests = fixture.once_requests.lock().unwrap();
    assert_eq!(requests.len(), 2);
    assert_eq!(requests[0], requests[1]);
}

#[test]
fn sealed_rejection_survives_process_restart() {
    const CHILD_ENDPOINT: &str = "QSORIPPER_FFI_SEALED_TEST_ENDPOINT";
    const PHASE: &str = "QSORIPPER_FFI_SEALED_TEST_PHASE";
    if let Ok(endpoint) = std::env::var(CHILD_ENDPOINT) {
        let endpoint = CString::new(endpoint).unwrap();
        let client = unsafe { qsr_connect(endpoint.as_ptr()) };
        assert!(!client.is_null());
        let mut output: QsrLogQsoResult = unsafe { std::mem::zeroed() };
        let mut state = 0;
        let mut id = [0_u8; 37];
        if std::env::var(PHASE).unwrap() == "stage" {
            let mut request: QsrLogQsoRequest = unsafe { std::mem::zeroed() };
            request.callsign[..8].copy_from_slice(b"K1SEALED");
            request.band[..3].copy_from_slice(b"20M");
            request.mode[..3].copy_from_slice(b"SSB");
            request.datetime[..16].copy_from_slice(b"2026-01-02 03:00");
            request.comment[..7].copy_from_slice(b"restore");
            let report = CString::new("59").unwrap();
            let extra = QsrExtraField {
                key: b"APP_TEST".as_ptr(),
                key_len: 8,
                value: b"first\nsecond".as_ptr(),
                value_len: 12,
            };
            assert_eq!(
                unsafe {
                    qsr_log_qso_once_structured(
                        client,
                        &raw const request,
                        &raw mut output,
                        &raw mut state,
                        id.as_mut_ptr(),
                        id.len(),
                        14_225_123,
                        report.as_ptr(),
                        report.as_ptr(),
                        &raw const extra,
                        1,
                    )
                },
                -3
            );
        } else {
            verify_rejected_draft(client.cast());
        }
        assert_eq!(
            qsr_pending_create_count(),
            i32::from(std::env::var(PHASE).unwrap() == "stage")
        );
        unsafe { qsr_disconnect(client) };
        return;
    }
    let fixture = Fixture::start();
    let temp = private_tempdir();
    for phase in ["stage", "resume"] {
        let result = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "sealed_rejection_survives_process_restart",
                "--nocapture",
            ])
            .env(CHILD_ENDPOINT, &fixture.endpoint)
            .env(PHASE, phase)
            .env("XDG_DATA_HOME", temp.path())
            .env("LOCALAPPDATA", temp.path())
            .output()
            .unwrap();
        assert!(
            result.status.success(),
            "child test failed: {}",
            String::from_utf8_lossy(&result.stdout)
        );
    }
    let requests = fixture.once_requests.lock().unwrap();
    assert_eq!(requests.len(), 2);
    assert_eq!(requests[0], requests[1]);
}

fn verify_rejected_draft(client: *mut std::ffi::c_void) {
    let mut output: QsrLogQsoResult = unsafe { std::mem::zeroed() };
    let mut state = 0;
    let mut id = [0_u8; 37];
    let mut call = [0_u8; 32];
    assert_eq!(
        unsafe {
            qsr_pending_create_details(0, id.as_mut_ptr(), id.len(), call.as_mut_ptr(), call.len())
        },
        0
    );
    let id_c = CString::new(&id[..36]).unwrap();
    assert_eq!(
        unsafe {
            qsr_retry_pending_create(
                client.cast(),
                id_c.as_ptr(),
                &raw mut output,
                &raw mut state,
            )
        },
        -3
    );
    let mut detail: QsrQsoDetail = unsafe { std::mem::zeroed() };
    let mut fields: *mut QsrExtraFields = std::ptr::null_mut();
    assert_eq!(
        unsafe { qsr_pending_create_open(id_c.as_ptr(), &raw mut detail, &raw mut fields) },
        0
    );
    assert_eq!(&detail.callsign[..8], b"K1SEALED");
    assert_eq!(&detail.comment[..7], b"restore");
    assert_eq!(unsafe { qsr_extra_fields_count(fields) }, 1);
    let mut extra: QsrExtraField = unsafe { std::mem::zeroed() };
    assert_eq!(
        unsafe { qsr_extra_fields_get(fields, 0, &raw mut extra) },
        0
    );
    assert_eq!(
        unsafe { std::slice::from_raw_parts(extra.value, extra.value_len) },
        b"first\nsecond"
    );
    unsafe { qsr_extra_fields_free(fields) };
    assert_eq!(qsr_pending_create_count(), 1);
    assert_eq!(unsafe { qsr_ack_pending_create(id_c.as_ptr()) }, 0);
    assert_eq!(qsr_pending_create_count(), 0);
}

#[test]
fn protected_edit_fails_closed_if_server_lacks_merge_rpc() {
    let fixture = Fixture::start();
    let endpoint = CString::new(fixture.endpoint.clone()).unwrap();
    let client = unsafe { qsr_connect(endpoint.as_ptr()) };
    assert!(!client.is_null());
    let local_id = CString::new("fixture-id").unwrap();
    let mut detail: QsrQsoDetail = unsafe { std::mem::zeroed() };
    let mut session: *mut QsrEditSession = std::ptr::null_mut();
    assert_eq!(
        unsafe { qsr_edit_open(client, local_id.as_ptr(), &raw mut detail, &raw mut session) },
        0
    );
    assert!(!session.is_null());
    let mut req: QsrUpdateQsoRequest = unsafe { std::mem::zeroed() };
    req.local_id[..10].copy_from_slice(b"fixture-id");
    req.qso.callsign[..6].copy_from_slice(b"K1TEST");
    req.qso.band[..3].copy_from_slice(b"20M");
    req.qso.mode[..3].copy_from_slice(b"SSB");
    req.qso.datetime[..16].copy_from_slice(b"2026-01-02 03:00");
    let report = CString::new("").unwrap();
    let mut conflict: *mut QsrMergeConflict = std::ptr::null_mut();
    let status = unsafe {
        qsr_edit_save_structured(
            client,
            session,
            &raw const req,
            0,
            report.as_ptr(),
            report.as_ptr(),
            0,
            std::ptr::null(),
            0,
            0,
            &raw mut conflict,
        )
    };
    assert_eq!(status, -1);
    assert!(error().contains("does not support protected QSO edits"));
    unsafe { qsr_edit_session_free(session) };
    unsafe { qsr_disconnect(client) };
}

#[test]
fn structured_log_transmits_exact_values() {
    let fixture = Fixture::start();
    let endpoint = CString::new(fixture.endpoint.clone()).unwrap();
    let client = unsafe { qsr_connect(endpoint.as_ptr()) };
    let mut req: QsrLogQsoRequest = unsafe { std::mem::zeroed() };
    req.callsign[..6].copy_from_slice(b"K1TEST");
    req.band[..3].copy_from_slice(b"20M");
    req.mode[..3].copy_from_slice(b"SSB");
    req.datetime[..16].copy_from_slice(b"2026-01-02 03:00");
    let mut out: QsrLogQsoResult = unsafe { std::mem::zeroed() };
    let value = format!("  {}\nOTHER=x\r\n ", "é".repeat(200));
    let fields = [
        qsoripper_ffi::QsrExtraField {
            key: b"APP_NEW".as_ptr(),
            key_len: 7,
            value: value.as_ptr(),
            value_len: value.len(),
        },
        qsoripper_ffi::QsrExtraField {
            key: b"EMPTY".as_ptr(),
            key_len: 5,
            value: std::ptr::null(),
            value_len: 0,
        },
    ];
    let report = CString::new("").unwrap();
    let status = unsafe {
        qsoripper_ffi::qsr_log_qso_structured(
            client,
            &raw const req,
            &raw mut out,
            14_074_123,
            report.as_ptr(),
            report.as_ptr(),
            fields.as_ptr(),
            fields.len(),
        )
    };
    assert_eq!(status, 0, "{}", error());
    assert_eq!(&out.local_id[..10], b"fixture-id");
    unsafe { qsr_disconnect(client) };
}

#[test]
fn protected_edit_transmits_exact_base_and_complete_structured_map() {
    let fixture = Fixture::start();
    let endpoint = CString::new(fixture.endpoint.clone()).unwrap();
    let client = unsafe { qsr_connect(endpoint.as_ptr()) };
    assert!(!client.is_null());
    let local_id = CString::new("merge-success").unwrap();
    let mut detail: QsrQsoDetail = unsafe { std::mem::zeroed() };
    let mut session: *mut QsrEditSession = std::ptr::null_mut();
    assert_eq!(
        unsafe { qsr_edit_open(client, local_id.as_ptr(), &raw mut detail, &raw mut session) },
        0
    );
    let mut req: QsrUpdateQsoRequest = unsafe { std::mem::zeroed() };
    req.local_id[..13].copy_from_slice(b"merge-success");
    req.qso.callsign[..6].copy_from_slice(b"K1TEST");
    req.qso.band[..3].copy_from_slice(b"20M");
    req.qso.mode[..3].copy_from_slice(b"SSB");
    req.qso.datetime[..16].copy_from_slice(b"2026-01-02 03:00");
    let value = format!("  {}\nOTHER=x\r\n ", "é".repeat(200));
    let fields = [
        qsoripper_ffi::QsrExtraField {
            key: b"APP_NEW".as_ptr(),
            key_len: 7,
            value: value.as_ptr(),
            value_len: value.len(),
        },
        qsoripper_ffi::QsrExtraField {
            key: b"EMPTY".as_ptr(),
            key_len: 5,
            value: std::ptr::null(),
            value_len: 0,
        },
    ];
    let report = CString::new("").unwrap();
    let mut conflict: *mut QsrMergeConflict = std::ptr::null_mut();
    let status = unsafe {
        qsr_edit_save_structured(
            client,
            session,
            &raw const req,
            0,
            report.as_ptr(),
            report.as_ptr(),
            0,
            fields.as_ptr(),
            fields.len(),
            1,
            &raw mut conflict,
        )
    };
    assert_eq!(status, 0, "{}", error());
    unsafe { qsr_edit_session_free(session) };
    unsafe { qsr_disconnect(client) };
}

#[test]
fn protected_edit_distinguishes_concurrent_conflict() {
    let fixture = Fixture::start();
    let endpoint = CString::new(fixture.endpoint.clone()).unwrap();
    let client = unsafe { qsr_connect(endpoint.as_ptr()) };
    let local_id = CString::new("conflict-id").unwrap();
    let mut detail: QsrQsoDetail = unsafe { std::mem::zeroed() };
    let mut session: *mut QsrEditSession = std::ptr::null_mut();
    assert_eq!(
        unsafe { qsr_edit_open(client, local_id.as_ptr(), &raw mut detail, &raw mut session) },
        0
    );
    let mut req: QsrUpdateQsoRequest = unsafe { std::mem::zeroed() };
    req.local_id[..11].copy_from_slice(b"conflict-id");
    req.qso.callsign[..6].copy_from_slice(b"K1TEST");
    req.qso.band[..3].copy_from_slice(b"20M");
    req.qso.mode[..3].copy_from_slice(b"SSB");
    req.qso.datetime[..16].copy_from_slice(b"2026-01-02 03:00");
    req.qso.comment[..10].copy_from_slice(b"draft\nline");
    let report = CString::new("").unwrap();
    let mut conflict: *mut QsrMergeConflict = std::ptr::null_mut();
    let status = unsafe {
        qsr_edit_save_structured(
            client,
            session,
            &raw const req,
            0,
            report.as_ptr(),
            report.as_ptr(),
            0,
            std::ptr::null(),
            0,
            0,
            &raw mut conflict,
        )
    };
    assert_eq!(status, -2);
    assert!(error().contains("changed in another client"));
    assert_eq!(
        unsafe { qsoripper_ffi::qsr_merge_conflict_count(conflict) },
        1
    );
    for (side, expected) in [
        (0, "None"),
        (1, "Some(\"current\")"),
        (2, "Some(\"draft\\nline\")"),
    ] {
        let fields = unsafe { qsoripper_ffi::qsr_merge_conflict_fields(conflict, 0, side) };
        assert!(!fields.is_null());
        let mut field = qsoripper_ffi::QsrExtraField {
            key: std::ptr::null(),
            key_len: 0,
            value: std::ptr::null(),
            value_len: 0,
        };
        assert_eq!(
            unsafe { qsoripper_ffi::qsr_extra_fields_get(fields, 0, &raw mut field) },
            0
        );
        assert_eq!(
            unsafe { std::slice::from_raw_parts(field.key, field.key_len) },
            b"comment"
        );
        assert_eq!(
            unsafe { std::slice::from_raw_parts(field.value, field.value_len) },
            expected.as_bytes()
        );
        unsafe { qsoripper_ffi::qsr_extra_fields_free(fields) };
    }
    let choice = [2_u32];
    let mut next = std::ptr::null_mut();
    assert_eq!(
        unsafe {
            qsoripper_ffi::qsr_merge_conflict_resolve(
                client,
                conflict,
                choice.as_ptr(),
                choice.len(),
                &raw mut next,
            )
        },
        0
    );
    assert!(next.is_null());
    unsafe { qsoripper_ffi::qsr_merge_conflict_free(conflict) };
    unsafe { qsr_edit_session_free(session) };
    unsafe { qsr_disconnect(client) };
}

#[test]
fn a_slow_lookup_does_not_block_a_rig_request() {
    let fixture = Fixture::start();
    let endpoint = CString::new(fixture.endpoint.clone()).unwrap();
    let client = unsafe { qsr_connect(endpoint.as_ptr()) };
    assert!(!client.is_null(), "{}", error());
    let client_addr = client as usize;
    let (lookup_done_tx, lookup_done_rx) = mpsc::channel();
    let lookup = std::thread::spawn(move || {
        let call = CString::new("SLOW").unwrap();
        let mut result: QsrLookupResult = unsafe { std::mem::zeroed() };
        let status = unsafe { qsr_lookup(client_addr as *mut _, call.as_ptr(), &raw mut result) };
        let _ = lookup_done_tx.send(());
        status
    });
    fixture
        .started
        .recv_timeout(Duration::from_secs(5))
        .unwrap();
    let (done_tx, done_rx) = mpsc::sync_channel(1);
    let rig = std::thread::spawn(move || {
        let mut result: QsrRigStatus = unsafe { std::mem::zeroed() };
        let status = unsafe { qsr_get_rig_status(client_addr as *mut _, &raw mut result) };
        let _ = done_tx.send(status);
    });
    let fast_result = done_rx.recv_timeout(Duration::from_secs(2));
    fixture.release.notify_one();
    if fast_result.is_err() {
        done_rx
            .recv_timeout(Duration::from_secs(5))
            .expect("rig request did not finish after lookup release");
    }
    lookup_done_rx
        .recv_timeout(Duration::from_secs(5))
        .expect("lookup did not finish after release");
    rig.join().unwrap();
    let lookup_status = lookup.join().unwrap();
    unsafe { qsr_disconnect(client) };
    assert_eq!(lookup_status, 0);
    assert_eq!(fast_result.unwrap(), 0, "rig call waited for lookup");
}

#[test]
fn a_slow_lookup_does_not_block_a_qso_save() {
    let fixture = Fixture::start();
    let endpoint = CString::new(fixture.endpoint.clone()).unwrap();
    let client = unsafe { qsr_connect(endpoint.as_ptr()) };
    assert!(!client.is_null(), "{}", error());
    let client_addr = client as usize;
    let (lookup_done_tx, lookup_done_rx) = mpsc::channel();
    let lookup = std::thread::spawn(move || {
        let call = CString::new("SLOW").unwrap();
        let mut result: QsrLookupResult = unsafe { std::mem::zeroed() };
        let status = unsafe { qsr_lookup(client_addr as *mut _, call.as_ptr(), &raw mut result) };
        let _ = lookup_done_tx.send(());
        status
    });
    fixture
        .started
        .recv_timeout(Duration::from_secs(5))
        .unwrap();
    let (done_tx, done_rx) = mpsc::sync_channel(1);
    let save = std::thread::spawn(move || {
        let mut req: QsrLogQsoRequest = unsafe { std::mem::zeroed() };
        req.callsign[..6].copy_from_slice(b"K1TEST");
        req.band[..3].copy_from_slice(b"20M");
        req.mode[..3].copy_from_slice(b"SSB");
        req.datetime[..16].copy_from_slice(b"2026-01-02 03:04");
        let mut result: QsrLogQsoResult = unsafe { std::mem::zeroed() };
        let status = unsafe { qsr_log_qso(client_addr as *mut _, &raw const req, &raw mut result) };
        let _ = done_tx.send((status, result.local_id));
    });
    let fast_result = done_rx.recv_timeout(Duration::from_secs(2));
    fixture.release.notify_one();
    if fast_result.is_err() {
        done_rx
            .recv_timeout(Duration::from_secs(5))
            .expect("save did not finish after lookup release");
    }
    lookup_done_rx
        .recv_timeout(Duration::from_secs(5))
        .expect("lookup did not finish after release");
    save.join().unwrap();
    let lookup_status = lookup.join().unwrap();
    unsafe { qsr_disconnect(client) };
    assert_eq!(lookup_status, 0);
    let (status, local_id) = fast_result.expect("QSO save waited for lookup");
    assert_eq!(status, 0);
    assert_eq!(&local_id[..10], b"fixture-id");
}

#[test]
fn concurrent_errors_remain_local_to_each_calling_thread() {
    let fixture = Fixture::start();
    let endpoint = CString::new(fixture.endpoint.clone()).unwrap();
    let client = unsafe { qsr_connect(endpoint.as_ptr()) };
    assert!(!client.is_null(), "{}", error());
    let client_addr = client as usize;
    let barrier = Arc::new(Barrier::new(2));
    let (done_tx, done_rx) = mpsc::channel();
    let mut threads = Vec::new();
    for name in ["ERROR_A", "ERROR_B"] {
        let barrier = Arc::clone(&barrier);
        let done_tx = done_tx.clone();
        threads.push(std::thread::spawn(move || {
            let call = CString::new(name).unwrap();
            let mut result: QsrLookupResult = unsafe { std::mem::zeroed() };
            let status =
                unsafe { qsr_lookup(client_addr as *mut _, call.as_ptr(), &raw mut result) };
            barrier.wait();
            let _ = done_tx.send(());
            (status, error())
        }));
    }
    done_rx
        .recv_timeout(Duration::from_secs(5))
        .expect("first error request did not finish");
    done_rx
        .recv_timeout(Duration::from_secs(5))
        .expect("second error request did not finish");
    let results: Vec<_> = threads
        .into_iter()
        .map(|thread| thread.join().unwrap())
        .collect();
    unsafe { qsr_disconnect(client) };
    assert_eq!(results[0].0, -1);
    assert_eq!(results[1].0, -1);
    for ((_, message), code) in results
        .iter()
        .zip([tonic::Code::InvalidArgument, tonic::Code::Unavailable])
    {
        assert_eq!(message, &format!("Lookup failed: {code}"));
        assert!(!message.contains("error from call"));
    }
}
