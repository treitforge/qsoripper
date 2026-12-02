//! Concurrent FFI calls against a private in-process gRPC server.

#![allow(
    unsafe_code,
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::wildcard_imports
)]

use std::ffi::{CStr, CString};
use std::sync::{mpsc, Arc, Barrier};
use std::time::Duration;

use qsoripper_core::proto::qsoripper::services::{
    logbook_service_server::{LogbookService, LogbookServiceServer},
    lookup_service_server::{LookupService, LookupServiceServer},
    rig_control_service_server::{RigControlService, RigControlServiceServer},
    *,
};
use qsoripper_ffi::{
    qsr_connect, qsr_disconnect, qsr_get_rig_status, qsr_last_error, qsr_log_qso, qsr_lookup,
    QsrLogQsoRequest, QsrLogQsoResult, QsrLookupResult, QsrRigStatus,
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
            "ERROR_B" => Err(Status::invalid_argument("error from call B")),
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

struct LogbookFixture;

#[tonic::async_trait]
impl LogbookService for LogbookFixture {
    async fn log_qso(
        &self,
        req: Request<LogQsoRequest>,
    ) -> Result<Response<LogQsoResponse>, Status> {
        if req
            .into_inner()
            .qso
            .is_none_or(|q| q.worked_callsign != "K1TEST")
        {
            return Err(Status::invalid_argument("unexpected fixture QSO"));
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
    async fn get_qso(&self, _: Request<GetQsoRequest>) -> Result<Response<GetQsoResponse>, Status> {
        Err(Status::unimplemented("unused"))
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
}

impl Fixture {
    fn start() -> Self {
        let (endpoint_tx, endpoint_rx) = mpsc::sync_channel(1);
        let (started_tx, started_rx) = mpsc::channel();
        let (shutdown_tx, shutdown_rx) = oneshot::channel();
        let (finished_tx, finished_rx) = mpsc::channel();
        let release = Arc::new(Notify::new());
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
                    .add_service(LogbookServiceServer::new(LogbookFixture))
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
    assert!(
        results[0].1.contains("error from call A"),
        "{}",
        results[0].1
    );
    assert!(
        results[1].1.contains("error from call B"),
        "{}",
        results[1].1
    );
}
