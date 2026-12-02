//! Integration tests for the QsoRipper FFI library.
//!
//! These tests exercise the C ABI against a dedicated engine with memory storage.
//! Set `QSORIPPER_TEST_ENDPOINT` to the test engine's loopback endpoint.
//! Set `QSORIPPER_TEST_CONFIG_PATH` to its absolute, temporary config path.
//! Put a file named `.qsoripper-ffi-isolated-test` beside that config.
//! Its exact contents must be `QSORIPPER_FFI_ISOLATED_TEST_V1`.
//! Start the engine without user credentials or external integrations.
//! The marker helps prevent accidents. It does not block malicious or concurrent changes.
//! The engine tests skip when no test endpoint is specified.

#![allow(
    unsafe_code,
    clippy::undocumented_unsafe_blocks,
    clippy::cast_sign_loss,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::doc_markdown,
    clippy::borrow_as_ptr
)]

use std::ffi::CString;
use std::path::Path;
use std::time::Duration;

use qsoripper_core::proto::qsoripper::domain::{QsoRecord, RstReport};
use qsoripper_core::proto::qsoripper::services::{
    developer_control_service_client::DeveloperControlServiceClient,
    logbook_service_client::LogbookServiceClient, setup_service_client::SetupServiceClient,
    GetQsoRequest, GetRuntimeConfigRequest, GetSetupStatusRequest, GetSyncStatusRequest,
    GetSyncStatusResponse, RuntimeConfigSnapshot, SetupStatus,
};

use qsoripper_ffi::{
    QsrLogQsoRequest, QsrLogQsoResult, QsrLookupResult, QsrQsoDetail, QsrQsoList, QsrRigStatus,
    QsrRstReport, QsrSpaceWeather, QsrUpdateQsoRequest,
};

// Re-declare FFI functions for linking.
// When running integration tests the crate is compiled as an rlib, so we can
// call the public `extern "C"` symbols directly.
extern "C" {
    fn qsr_connect(endpoint: *const std::os::raw::c_char) -> *mut std::ffi::c_void;
    fn qsr_disconnect(client: *mut std::ffi::c_void);
    fn qsr_last_error() -> *const std::os::raw::c_char;
    fn qsr_log_qso(
        client: *mut std::ffi::c_void,
        req: *const QsrLogQsoRequest,
        out: *mut QsrLogQsoResult,
    ) -> i32;
    fn qsr_update_qso(client: *mut std::ffi::c_void, req: *const QsrUpdateQsoRequest) -> i32;
    fn qsr_log_qso_hz(
        client: *mut std::ffi::c_void,
        req: *const QsrLogQsoRequest,
        out: *mut QsrLogQsoResult,
        frequency_hz: u64,
    ) -> i32;
    fn qsr_update_qso_hz(
        client: *mut std::ffi::c_void,
        req: *const QsrUpdateQsoRequest,
        frequency_hz: u64,
    ) -> i32;
    fn qsr_log_qso_hz_reports(
        client: *mut std::ffi::c_void,
        req: *const QsrLogQsoRequest,
        out: *mut QsrLogQsoResult,
        frequency_hz: u64,
        rst_sent: *const std::os::raw::c_char,
        rst_rcvd: *const std::os::raw::c_char,
    ) -> i32;
    fn qsr_update_qso_hz_reports(
        client: *mut std::ffi::c_void,
        req: *const QsrUpdateQsoRequest,
        frequency_hz: u64,
        rst_sent: *const std::os::raw::c_char,
        rst_rcvd: *const std::os::raw::c_char,
        report_changes: u32,
    ) -> i32;
    fn qsr_get_qso(
        client: *mut std::ffi::c_void,
        local_id: *const std::os::raw::c_char,
        out: *mut QsrQsoDetail,
    ) -> i32;
    fn qsr_delete_qso(client: *mut std::ffi::c_void, local_id: *const std::os::raw::c_char) -> i32;
    fn qsr_list_qsos(client: *mut std::ffi::c_void, out: *mut QsrQsoList) -> i32;
    fn qsr_free_qso_list(list: *mut QsrQsoList);
    fn qsr_lookup(
        client: *mut std::ffi::c_void,
        callsign: *const std::os::raw::c_char,
        out: *mut QsrLookupResult,
    ) -> i32;
    fn qsr_get_rig_status(client: *mut std::ffi::c_void, out: *mut QsrRigStatus) -> i32;
    fn qsr_get_space_weather(client: *mut std::ffi::c_void, out: *mut QsrSpaceWeather) -> i32;
}

/// Read a null-terminated `[u8]` field as a Rust `&str`.
fn buf_as_str(buf: &[u8]) -> &str {
    let end = buf.iter().position(|&b| b == 0).unwrap_or(buf.len());
    std::str::from_utf8(&buf[..end]).unwrap_or("")
}

/// Write a Rust string into a fixed-size `[u8]` field, null-terminated.
fn fill_buf(buf: &mut [u8], s: &str) {
    let bytes = s.as_bytes();
    let len = bytes.len().min(buf.len().saturating_sub(1));
    buf[..len].copy_from_slice(&bytes[..len]);
    buf[len] = 0;
    for b in &mut buf[len + 1..] {
        *b = 0;
    }
}

const TEST_MARKER: &[u8] = b"QSORIPPER_FFI_ISOLATED_TEST_V1";

fn check_test_marker(config_path: &Path) -> Result<(), &'static str> {
    if !config_path.is_absolute() {
        return Err("the test config path must be absolute");
    }
    let marker = config_path
        .parent()
        .ok_or("the test config must have a parent directory")?
        .join(".qsoripper-ffi-isolated-test");
    let metadata = std::fs::symlink_metadata(&marker)
        .map_err(|_| "create the isolated FFI test marker beside the config")?;
    if !metadata.is_file() || metadata.len() != TEST_MARKER.len() as u64 {
        return Err("the isolated FFI test marker is invalid");
    }
    if std::fs::read(marker).map_err(|_| "cannot read the isolated FFI test marker")? != TEST_MARKER
    {
        return Err("the isolated FFI test marker is invalid");
    }
    Ok(())
}

fn runtime_flag(config: &RuntimeConfigSnapshot, key: &str) -> Result<Option<bool>, &'static str> {
    let Some(value) = config.values.iter().find(|value| value.key == key) else {
        return Ok(None);
    };
    if value.secret || value.redacted || !value.has_value {
        return Err("test engine safety setting is unavailable");
    }
    match value.display_value.to_ascii_lowercase().as_str() {
        "true" => Ok(Some(true)),
        "false" => Ok(Some(false)),
        _ => Err("test engine safety setting is invalid"),
    }
}

fn check_test_engine_safety(
    setup: &SetupStatus,
    config: &RuntimeConfigSnapshot,
    sync: &GetSyncStatusResponse,
) -> Result<(), &'static str> {
    if !setup.config_file_exists || config.active_storage_backend != "memory" {
        return Err("FFI tests require an existing test config and memory storage");
    }
    if sync.auto_sync_enabled || sync.is_syncing || sync.next_sync.is_some() {
        return Err("FFI tests require QRZ sync to be disabled and idle");
    }
    if setup.qrz_xml_username.is_some() {
        return Err("FFI tests require no QRZ account presence");
    }
    let auto_sync = runtime_flag(config, "QSORIPPER_SYNC_AUTO_ENABLED")?;
    if auto_sync == Some(true)
        || setup
            .sync_config
            .as_ref()
            .is_some_and(|value| value.auto_sync_enabled)
        || (auto_sync.is_none() && setup.sync_config.is_none())
    {
        return Err("FFI tests require auto-sync to be disabled");
    }
    let wsjtx = runtime_flag(config, "QSORIPPER_WSJTX_INGEST_ENABLED")?;
    if wsjtx == Some(true)
        || setup
            .wsjtx_ingest
            .as_ref()
            .is_some_and(|value| value.enabled)
        || setup.wsjtx_ingest_status.as_ref().is_some_and(|value| {
            value.enabled || value.running || value.udp_running || value.adif_tail_running
        })
        || (wsjtx.is_none() && setup.wsjtx_ingest_status.is_none())
    {
        return Err("FFI tests require WSJT-X ingestion to be disabled and idle");
    }
    for (key, setup_has_secret) in [
        (
            "QSORIPPER_QRZ_LOGBOOK_API_KEY",
            setup.has_qrz_logbook_api_key,
        ),
        ("QSORIPPER_QRZ_XML_PASSWORD", setup.has_qrz_xml_password),
    ] {
        let value = config
            .values
            .iter()
            .find(|value| value.key == key)
            .ok_or("QRZ credential presence is unavailable")?;
        if !value.secret || (value.redacted && !value.has_value) {
            return Err("QRZ credential presence metadata is invalid");
        }
        if setup_has_secret || value.has_value {
            return Err("FFI tests require no QRZ credential presence");
        }
    }
    let username = config
        .values
        .iter()
        .find(|value| value.key == "QSORIPPER_QRZ_XML_USERNAME")
        .ok_or("QRZ account presence is unavailable")?;
    if username.secret || username.redacted || username.has_value {
        return Err("FFI tests require no QRZ account presence");
    }
    Ok(())
}

fn safe_test_engine_state() -> (SetupStatus, RuntimeConfigSnapshot, GetSyncStatusResponse) {
    use qsoripper_core::proto::qsoripper::domain::SyncConfig;
    use qsoripper_core::proto::qsoripper::services::{RuntimeConfigValue, WsjtxIngestStatus};

    let setup = SetupStatus {
        config_file_exists: true,
        sync_config: Some(SyncConfig::default()),
        wsjtx_ingest_status: Some(WsjtxIngestStatus::default()),
        ..SetupStatus::default()
    };
    let config = RuntimeConfigSnapshot {
        active_storage_backend: "memory".to_owned(),
        values: [
            "QSORIPPER_QRZ_LOGBOOK_API_KEY",
            "QSORIPPER_QRZ_XML_PASSWORD",
        ]
        .into_iter()
        .map(|key| RuntimeConfigValue {
            key: key.to_owned(),
            secret: true,
            ..RuntimeConfigValue::default()
        })
        .chain(std::iter::once(RuntimeConfigValue {
            key: "QSORIPPER_QRZ_XML_USERNAME".to_owned(),
            ..RuntimeConfigValue::default()
        }))
        .collect(),
        ..RuntimeConfigSnapshot::default()
    };
    (setup, config, GetSyncStatusResponse::default())
}

#[test]
fn test_engine_safety_rejects_external_write_risks() {
    use qsoripper_core::proto::qsoripper::services::{RuntimeConfigValue, WsjtxIngestSettings};

    let (setup, config, sync) = safe_test_engine_state();
    assert_eq!(check_test_engine_safety(&setup, &config, &sync), Ok(()));

    let mut unsafe_setup = setup.clone();
    unsafe_setup.config_file_exists = false;
    assert!(check_test_engine_safety(&unsafe_setup, &config, &sync).is_err());
    unsafe_setup = setup.clone();
    unsafe_setup.has_qrz_logbook_api_key = true;
    assert!(check_test_engine_safety(&unsafe_setup, &config, &sync).is_err());
    unsafe_setup = setup.clone();
    unsafe_setup.has_qrz_xml_password = true;
    assert!(check_test_engine_safety(&unsafe_setup, &config, &sync).is_err());
    unsafe_setup = setup.clone();
    unsafe_setup.qrz_xml_username = Some("test".to_owned());
    assert!(check_test_engine_safety(&unsafe_setup, &config, &sync).is_err());
    unsafe_setup = setup.clone();
    unsafe_setup
        .sync_config
        .as_mut()
        .expect("sync config")
        .auto_sync_enabled = true;
    assert!(check_test_engine_safety(&unsafe_setup, &config, &sync).is_err());
    unsafe_setup = setup.clone();
    unsafe_setup
        .wsjtx_ingest_status
        .as_mut()
        .expect("ingest status")
        .running = true;
    assert!(check_test_engine_safety(&unsafe_setup, &config, &sync).is_err());
    unsafe_setup = setup.clone();
    unsafe_setup.wsjtx_ingest_status = None;
    assert!(check_test_engine_safety(&unsafe_setup, &config, &sync).is_err());
    unsafe_setup = setup.clone();
    unsafe_setup.wsjtx_ingest = Some(WsjtxIngestSettings {
        enabled: true,
        ..WsjtxIngestSettings::default()
    });
    assert!(check_test_engine_safety(&unsafe_setup, &config, &sync).is_err());

    let mut unsafe_config = config.clone();
    unsafe_config.active_storage_backend = "sqlite".to_owned();
    assert!(check_test_engine_safety(&setup, &unsafe_config, &sync).is_err());
    unsafe_config = config.clone();
    unsafe_config.values[0].has_value = true;
    assert!(check_test_engine_safety(&setup, &unsafe_config, &sync).is_err());
    unsafe_config = config.clone();
    unsafe_config.values[0].secret = false;
    assert!(check_test_engine_safety(&setup, &unsafe_config, &sync).is_err());
    unsafe_config = config.clone();
    unsafe_config.values[0].redacted = true;
    assert!(check_test_engine_safety(&setup, &unsafe_config, &sync).is_err());
    unsafe_config = config.clone();
    unsafe_config.values[1].has_value = true;
    assert!(check_test_engine_safety(&setup, &unsafe_config, &sync).is_err());
    unsafe_config = config.clone();
    unsafe_config.values[2].has_value = true;
    assert!(check_test_engine_safety(&setup, &unsafe_config, &sync).is_err());
    unsafe_config = config.clone();
    unsafe_config.values.clear();
    assert!(check_test_engine_safety(&setup, &unsafe_config, &sync).is_err());
    unsafe_config = config.clone();
    unsafe_config.values.push(RuntimeConfigValue {
        key: "QSORIPPER_SYNC_AUTO_ENABLED".to_owned(),
        has_value: true,
        display_value: "true".to_owned(),
        ..RuntimeConfigValue::default()
    });
    assert!(check_test_engine_safety(&setup, &unsafe_config, &sync).is_err());
    unsafe_config
        .values
        .last_mut()
        .expect("sync setting")
        .display_value = "unknown".to_owned();
    assert!(check_test_engine_safety(&setup, &unsafe_config, &sync).is_err());
    unsafe_config
        .values
        .last_mut()
        .expect("sync setting")
        .display_value = "false".to_owned();
    unsafe_config
        .values
        .last_mut()
        .expect("sync setting")
        .redacted = true;
    assert!(check_test_engine_safety(&setup, &unsafe_config, &sync).is_err());
    unsafe_config = config.clone();
    unsafe_config.values.push(RuntimeConfigValue {
        key: "QSORIPPER_WSJTX_INGEST_ENABLED".to_owned(),
        has_value: true,
        display_value: "true".to_owned(),
        ..RuntimeConfigValue::default()
    });
    assert!(check_test_engine_safety(&setup, &unsafe_config, &sync).is_err());
}

#[test]
fn test_engine_safety_rejects_active_or_scheduled_sync() {
    let (setup, config, sync) = safe_test_engine_state();
    let mut unsafe_sync = sync.clone();
    unsafe_sync.auto_sync_enabled = true;
    assert!(check_test_engine_safety(&setup, &config, &unsafe_sync).is_err());
    unsafe_sync = sync.clone();
    unsafe_sync.is_syncing = true;
    assert!(check_test_engine_safety(&setup, &config, &unsafe_sync).is_err());
    unsafe_sync = sync;
    unsafe_sync.next_sync = Some(prost_types::Timestamp::default());
    assert!(check_test_engine_safety(&setup, &config, &unsafe_sync).is_err());
}

#[test]
fn test_marker_rejects_relative_and_missing_paths() {
    assert!(check_test_marker(Path::new("config.toml")).is_err());
    let missing = std::env::temp_dir()
        .join(format!("qsoripper-ffi-no-marker-{}", std::process::id()))
        .join("config.toml");
    assert!(check_test_marker(&missing).is_err());
}

fn verify_test_engine(endpoint: &str) -> bool {
    let config_path = std::env::var("QSORIPPER_TEST_CONFIG_PATH")
        .expect("Set QSORIPPER_TEST_CONFIG_PATH to the dedicated test config path");
    check_test_marker(Path::new(&config_path)).expect("invalid isolated FFI test marker");
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("test runtime");
    runtime.block_on(async {
        let target = tonic::transport::Endpoint::from_shared(endpoint.to_owned())
            .expect("valid test endpoint");
        assert_eq!(target.uri().host(), Some("127.0.0.1"), "use IPv4 loopback");
        let port = target.uri().port_u16().expect("use a dedicated test port");
        assert!(!matches!(port, 50051 | 50052), "use a dedicated test port");
        let channel = target
            .connect_timeout(Duration::from_secs(5))
            .timeout(Duration::from_secs(5))
            .connect()
            .await
            .expect("connect to the test engine");
        let setup = SetupServiceClient::new(channel.clone())
            .get_setup_status(GetSetupStatusRequest {})
            .await
            .expect("read test engine setup")
            .into_inner()
            .status
            .expect("test engine setup status");
        assert!(
            Path::new(&config_path).is_absolute()
                && Path::new(&setup.config_path) == Path::new(&config_path),
            "the engine does not use the dedicated test config"
        );
        assert!(
            !setup.has_qrz_logbook_api_key
                && !setup.has_qrz_xml_password
                && setup.qrz_xml_username.is_none(),
            "the test engine reports QRZ account or credential presence"
        );
        let config = DeveloperControlServiceClient::new(channel.clone())
            .get_runtime_config(GetRuntimeConfigRequest {})
            .await
            .expect("read test engine runtime config")
            .into_inner()
            .snapshot
            .expect("test engine runtime config");
        let sync = LogbookServiceClient::new(channel)
            .get_sync_status(GetSyncStatusRequest {})
            .await
            .expect("read test engine sync status")
            .into_inner();
        check_test_engine_safety(&setup, &config, &sync).expect("unsafe FFI test engine");
        config.lookup_provider_summary.starts_with("Disabled:")
    })
}

/// Connect to the server, returning a raw client pointer.
/// Panics if connection fails.
fn connect() -> *mut std::ffi::c_void {
    connect_if_safe(false).expect("ordinary FFI connection cannot be skipped")
}

fn connect_if_safe(require_disabled_lookup: bool) -> Option<*mut std::ffi::c_void> {
    let endpoint = std::env::var("QSORIPPER_TEST_ENDPOINT").expect("test endpoint");
    let lookup_disabled = verify_test_engine(&endpoint);
    if require_disabled_lookup && !lookup_disabled {
        return None;
    }
    let c_endpoint = CString::new(endpoint.clone()).expect("CString::new failed");
    let client = unsafe { qsr_connect(c_endpoint.as_ptr()) };
    assert!(
        !client.is_null(),
        "qsr_connect failed for {endpoint}: {}",
        last_error()
    );
    Some(client)
}

fn last_error() -> String {
    let ptr = unsafe { qsr_last_error() };
    if ptr.is_null() {
        return String::new();
    }
    unsafe { std::ffi::CStr::from_ptr(ptr) }
        .to_string_lossy()
        .into_owned()
}

fn read_record(local_id: &str) -> QsoRecord {
    let endpoint = std::env::var("QSORIPPER_TEST_ENDPOINT").expect("test endpoint");
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("test runtime");
    runtime.block_on(async {
        let channel = tonic::transport::Endpoint::from_shared(endpoint)
            .expect("valid test endpoint")
            .connect()
            .await
            .expect("connect to test engine");
        LogbookServiceClient::new(channel)
            .get_qso(GetQsoRequest {
                local_id: local_id.to_owned(),
            })
            .await
            .expect("get test record")
            .into_inner()
            .qso
            .expect("test record exists")
    })
}

fn assert_numeric_report(report: &RstReport, raw: &str, tone: Option<u32>) {
    assert_eq!(report.raw, raw);
    assert_eq!(
        (report.readability, report.strength, report.tone),
        (Some(5), Some(9), tone)
    );
}

fn update_reports(
    client: *mut std::ffi::c_void,
    req: &QsrUpdateQsoRequest,
    frequency_hz: u64,
    sent: &str,
    received: &str,
    flags: u32,
) -> i32 {
    let sent = CString::new(sent).expect("valid sent report");
    let received = CString::new(received).expect("valid received report");
    unsafe {
        qsr_update_qso_hz_reports(
            client,
            req,
            frequency_hz,
            sent.as_ptr(),
            received.as_ptr(),
            flags,
        )
    }
}

macro_rules! skip_if_no_server {
    () => {
        if std::env::var_os("QSORIPPER_TEST_ENDPOINT").is_none() {
            eprintln!("SKIP: no dedicated QsoRipper test endpoint specified");
            return;
        }
    };
}

#[test]
fn connect_and_disconnect() {
    skip_if_no_server!();
    let client = connect();
    unsafe { qsr_disconnect(client) };
}

#[test]
fn legacy_log_qso_round_trip() {
    skip_if_no_server!();
    let client = connect();
    let mut req: QsrLogQsoRequest = unsafe { std::mem::zeroed() };
    fill_buf(&mut req.callsign, "N0LEG");
    fill_buf(&mut req.band, "20M");
    fill_buf(&mut req.mode, "SSB");
    fill_buf(&mut req.datetime, "2025-01-15 14:30");
    req.freq_khz = 14_225;
    let mut result: QsrLogQsoResult = unsafe { std::mem::zeroed() };
    assert_eq!(
        unsafe { qsr_log_qso(client, &req, &mut result) },
        0,
        "{}",
        last_error()
    );
    let local_id = buf_as_str(&result.local_id);
    assert!(!local_id.is_empty(), "legacy log must return a local ID");
    let stored = read_record(local_id);
    assert_eq!(stored.worked_callsign, "N0LEG");
    assert_eq!(stored.frequency_hz, Some(14_225_000));
    unsafe { qsr_disconnect(client) };
}

#[test]
fn exact_frequency_round_trip() {
    skip_if_no_server!();
    let client = connect();
    let mut req: QsrLogQsoRequest = unsafe { std::mem::zeroed() };
    fill_buf(&mut req.callsign, "N0TEST");
    fill_buf(&mut req.band, "20M");
    fill_buf(&mut req.mode, "SSB");
    fill_buf(&mut req.datetime, "2025-01-15 14:30");
    req.freq_khz = 14_225;
    let mut result: QsrLogQsoResult = unsafe { std::mem::zeroed() };
    assert_eq!(
        unsafe { qsr_log_qso_hz(client, &req, &mut result, 14_225_150) },
        0,
        "{}",
        last_error()
    );
    let id = CString::new(buf_as_str(&result.local_id)).expect("valid local ID");
    let mut detail: QsrQsoDetail = unsafe { std::mem::zeroed() };
    assert_eq!(unsafe { qsr_get_qso(client, id.as_ptr(), &mut detail) }, 0);
    assert_eq!(buf_as_str(&detail.freq_mhz), "14.225150");
    let mut update: QsrUpdateQsoRequest = unsafe { std::mem::zeroed() };
    fill_buf(&mut update.local_id, buf_as_str(&result.local_id));
    update.qso = req;
    assert_eq!(
        unsafe { qsr_update_qso_hz(client, &update, 14_225_400) },
        0,
        "{}",
        last_error()
    );
    assert_eq!(unsafe { qsr_get_qso(client, id.as_ptr(), &mut detail) }, 0);
    assert_eq!(buf_as_str(&detail.freq_mhz), "14.225400");
    assert_eq!(
        unsafe { qsr_update_qso_hz(client, &update, 0) },
        0,
        "{}",
        last_error()
    );
    assert_eq!(unsafe { qsr_get_qso(client, id.as_ptr(), &mut detail) }, 0);
    assert!(buf_as_str(&detail.freq_mhz).is_empty());
    unsafe { qsr_disconnect(client) };
}

#[test]
fn raw_reports_and_exact_frequency_round_trip() {
    skip_if_no_server!();
    // connect() verifies the loopback endpoint, config path, and memory storage.
    let client = connect();
    let mut req: QsrLogQsoRequest = unsafe { std::mem::zeroed() };
    fill_buf(&mut req.callsign, "N0RPT");
    fill_buf(&mut req.band, "20M");
    fill_buf(&mut req.mode, "SSB");
    fill_buf(&mut req.datetime, "2025-01-15 14:30");
    req.freq_khz = 14_074;
    let sent = CString::new("-10").expect("valid sent report");
    let received = CString::new("+02").expect("valid received report");
    let mut result: QsrLogQsoResult = unsafe { std::mem::zeroed() };
    assert_eq!(
        unsafe {
            qsr_log_qso_hz_reports(
                client,
                &req,
                &mut result,
                14_074_123,
                sent.as_ptr(),
                received.as_ptr(),
            )
        },
        0,
        "{}",
        last_error()
    );
    let local_id = buf_as_str(&result.local_id).to_owned();
    let record = read_record(&local_id);
    assert_eq!(record.frequency_hz, Some(14_074_123));
    assert_eq!(record.rst_sent.expect("sent report").raw, "-10");
    assert_eq!(record.rst_received.expect("received report").raw, "+02");

    let mut update: QsrUpdateQsoRequest = unsafe { std::mem::zeroed() };
    fill_buf(&mut update.local_id, &local_id);
    update.qso = req;
    assert_eq!(
        update_reports(client, &update, 14_074_456, "RPT-123456", "599", 3),
        0,
        "{}",
        last_error()
    );
    let record = read_record(&local_id);
    assert_eq!(record.frequency_hz, Some(14_074_456));
    assert_eq!(record.rst_sent.expect("sent report").raw, "RPT-123456");
    let numeric = record.rst_received.expect("received report");
    assert_numeric_report(&numeric, "599", Some(9));
    assert_report_change_flags(client, &update, &local_id);
    unsafe { qsr_disconnect(client) };
}

#[test]
fn legacy_update_preserves_utf8_reports() {
    skip_if_no_server!();
    let client = connect();
    let mut req: QsrLogQsoRequest = unsafe { std::mem::zeroed() };
    fill_buf(&mut req.callsign, "N0UTF");
    fill_buf(&mut req.band, "20M");
    fill_buf(&mut req.mode, "SSB");
    fill_buf(&mut req.datetime, "2025-01-15 14:30");
    req.freq_khz = 14_074;
    let sent = CString::new("é").expect("valid sent report");
    let received = CString::new("59é").expect("valid received report");
    let mut result: QsrLogQsoResult = unsafe { std::mem::zeroed() };
    assert_eq!(
        unsafe {
            qsr_log_qso_hz_reports(
                client,
                &req,
                &mut result,
                14_074_000,
                sent.as_ptr(),
                received.as_ptr(),
            )
        },
        0,
        "{}",
        last_error()
    );
    let local_id = buf_as_str(&result.local_id).to_owned();
    let mut update: QsrUpdateQsoRequest = unsafe { std::mem::zeroed() };
    fill_buf(&mut update.local_id, &local_id);
    update.qso = req;
    fill_buf(&mut update.qso.comment, "synthetic legacy edit");
    // These components match the bytes produced by the Win32 legacy path.
    update.qso.rst_sent = QsrRstReport {
        readability: 0xc3 - i32::from(b'0'),
        strength: 0xa9 - i32::from(b'0'),
        tone: 0,
    };
    update.qso.rst_rcvd = QsrRstReport {
        readability: 5,
        strength: 9,
        tone: 0xc3 - i32::from(b'0'),
    };
    assert_eq!(
        unsafe { qsr_update_qso(client, &update) },
        0,
        "{}",
        last_error()
    );
    let record = read_record(&local_id);
    assert_eq!(record.comment.as_deref(), Some("synthetic legacy edit"));
    assert_eq!(record.rst_sent.expect("sent report").raw, "é");
    assert_eq!(record.rst_received.expect("received report").raw, "59é");
    unsafe { qsr_disconnect(client) };
}

fn assert_report_change_flags(
    client: *mut std::ffi::c_void,
    update: &QsrUpdateQsoRequest,
    local_id: &str,
) {
    // An unchanged displayed prefix must not truncate the stored report.
    let id = CString::new(local_id).expect("valid local ID");
    let mut detail: QsrQsoDetail = unsafe { std::mem::zeroed() };
    assert_eq!(unsafe { qsr_get_qso(client, id.as_ptr(), &mut detail) }, 0);
    assert_eq!(buf_as_str(&detail.rst_sent), "RPT-123");
    assert_eq!(
        update_reports(client, update, 14_074_456, "RPT-123", "", 0),
        0,
        "{}",
        last_error()
    );
    let record = read_record(local_id);
    assert_eq!(record.rst_sent.expect("sent report").raw, "RPT-123456");
    assert_numeric_report(
        &record.rst_received.expect("received report"),
        "599",
        Some(9),
    );

    assert_eq!(update_reports(client, update, 0, "", "", 4), -1);
    assert_eq!(last_error(), "Unknown report change flags");
    let record = read_record(local_id);
    assert_eq!(record.frequency_hz, Some(14_074_456));
    assert_eq!(record.rst_sent.expect("sent report").raw, "RPT-123456");
    assert_numeric_report(
        &record.rst_received.expect("received report"),
        "599",
        Some(9),
    );

    // An explicit edit can replace the complete report with its displayed prefix.
    assert_eq!(
        update_reports(client, update, 14_074_456, "RPT-123", "", 1),
        0,
        "{}",
        last_error()
    );
    let record = read_record(local_id);
    assert_eq!(record.rst_sent.expect("sent report").raw, "RPT-123");
    assert_numeric_report(
        &record.rst_received.expect("received report"),
        "599",
        Some(9),
    );

    assert_eq!(
        update_reports(client, update, 0, "", "59", 3),
        0,
        "{}",
        last_error()
    );
    let record = read_record(local_id);
    assert!(record.frequency_hz.is_none());
    assert!(record.rst_sent.is_none());
    let numeric = record.rst_received.expect("received report");
    assert_numeric_report(&numeric, "59", None);
    assert_eq!(
        update_reports(client, update, 0, "", "", 3),
        0,
        "{}",
        last_error()
    );
    let record = read_record(local_id);
    assert!(record.rst_sent.is_none());
    assert!(record.rst_received.is_none());
}

#[test]
fn connect_failure_sets_last_error() {
    let bad_endpoint = CString::new("not-a-uri").expect("CString::new failed");
    let client = unsafe { qsr_connect(bad_endpoint.as_ptr()) };
    assert!(
        client.is_null(),
        "expected qsr_connect to fail for invalid URI"
    );
    assert_eq!(
        last_error(),
        "WIN32-BUG-3: connect failed",
        "connect failure must set deterministic last_error"
    );
}

#[test]
fn log_list_get_delete_round_trip() {
    skip_if_no_server!();
    let client = connect();

    // 1. Log a QSO
    let mut req: QsrLogQsoRequest = unsafe { std::mem::zeroed() };
    fill_buf(&mut req.callsign, "N0TEST");
    fill_buf(&mut req.station_callsign, "N0TEST");
    fill_buf(&mut req.band, "20M");
    fill_buf(&mut req.mode, "SSB");
    fill_buf(&mut req.datetime, "2025-01-15 14:30");
    req.rst_sent = QsrRstReport {
        readability: 5,
        strength: 9,
        tone: 0,
    };
    req.rst_rcvd = QsrRstReport {
        readability: 5,
        strength: 9,
        tone: 0,
    };
    req.freq_khz = 14225;
    fill_buf(&mut req.comment, "FFI integration test");
    fill_buf(&mut req.worked_operator_callsign, "N0TEST/OP");
    fill_buf(&mut req.qsl_sent_status, "Y");
    fill_buf(&mut req.qsl_sent_date, "2025-01-16");
    fill_buf(&mut req.lotw_sent, "N");
    fill_buf(&mut req.qrz_log_id, "qrz-123");
    fill_buf(&mut req.snapshot_profile, "Home");
    fill_buf(&mut req.snapshot_station_callsign, "N0TEST");
    fill_buf(&mut req.snapshot_grid, "CN87");
    fill_buf(&mut req.snapshot_dxcc, "291");
    fill_buf(&mut req.cw_rx_wpm, "34");
    fill_buf(&mut req.cw_transcript, "CQ TEST");
    fill_buf(&mut req.extra_fields, "APP_TEST=value");

    let mut result: QsrLogQsoResult = unsafe { std::mem::zeroed() };
    let rc = unsafe { qsr_log_qso(client, &req, &mut result) };
    assert_eq!(rc, 0, "qsr_log_qso failed: {}", last_error());

    let local_id = buf_as_str(&result.local_id);
    assert!(!local_id.is_empty(), "local_id should not be empty");

    // 2. List QSOs — the one we just logged should be present
    let mut list: QsrQsoList = unsafe { std::mem::zeroed() };
    let rc = unsafe { qsr_list_qsos(client, &mut list) };
    assert_eq!(rc, 0, "qsr_list_qsos failed: {}", last_error());
    assert!(list.count > 0, "list should have at least one QSO");

    // Find our QSO in the list
    let found = (0..list.count).any(|i| {
        let item = unsafe { &*list.items.add(i as usize) };
        buf_as_str(&item.local_id) == local_id
    });
    assert!(found, "logged QSO not found in list");
    unsafe { qsr_free_qso_list(&mut list) };

    // 3. Get the QSO by ID
    let c_id = CString::new(local_id).expect("CString::new failed");
    let mut detail: QsrQsoDetail = unsafe { std::mem::zeroed() };
    let rc = unsafe { qsr_get_qso(client, c_id.as_ptr(), &mut detail) };
    assert_eq!(rc, 0, "qsr_get_qso failed: {}", last_error());
    assert_eq!(buf_as_str(&detail.callsign), "N0TEST");
    assert_eq!(buf_as_str(&detail.band), "20M");
    assert_eq!(buf_as_str(&detail.mode), "SSB");
    assert_eq!(buf_as_str(&detail.comment), "FFI integration test");
    assert_eq!(buf_as_str(&detail.worked_operator_callsign), "N0TEST/OP");
    assert_eq!(buf_as_str(&detail.qsl_sent_status), "Y");
    assert_eq!(buf_as_str(&detail.qsl_sent_date), "2025-01-16");
    // The server owns LoTW state, QRZ linkage, and station context on the public LogQso path.
    assert!(buf_as_str(&detail.lotw_sent).is_empty());
    assert!(buf_as_str(&detail.qrz_log_id).is_empty());
    assert!(!buf_as_str(&detail.station_callsign).is_empty());
    assert_eq!(
        buf_as_str(&detail.snapshot_station_callsign),
        buf_as_str(&detail.station_callsign)
    );
    assert_eq!(buf_as_str(&detail.cw_rx_wpm), "34");
    assert_eq!(buf_as_str(&detail.cw_transcript), "CQ TEST");
    assert!(buf_as_str(&detail.extra_fields).contains("APP_TEST=value"));

    // 4. Delete the QSO
    let rc = unsafe { qsr_delete_qso(client, c_id.as_ptr()) };
    assert_eq!(rc, 0, "qsr_delete_qso failed: {}", last_error());

    // 5. Verify soft-deleted rows are hidden from the default list but loadable by ID
    let mut detail2: QsrQsoDetail = unsafe { std::mem::zeroed() };
    let rc = unsafe { qsr_get_qso(client, c_id.as_ptr(), &mut detail2) };
    assert_eq!(
        rc,
        0,
        "qsr_get_qso failed after soft-delete: {}",
        last_error()
    );

    let mut list_after_delete: QsrQsoList = unsafe { std::mem::zeroed() };
    let rc = unsafe { qsr_list_qsos(client, &mut list_after_delete) };
    assert_eq!(rc, 0, "qsr_list_qsos failed: {}", last_error());
    let found_after_delete = (0..list_after_delete.count).any(|i| {
        let item = unsafe { &*list_after_delete.items.add(i as usize) };
        buf_as_str(&item.local_id) == local_id
    });
    assert!(
        !found_after_delete,
        "soft-deleted QSO should be hidden from default list"
    );
    unsafe { qsr_free_qso_list(&mut list_after_delete) };

    unsafe { qsr_disconnect(client) };
}

#[test]
fn update_qso_round_trip() {
    skip_if_no_server!();
    let client = connect();

    // Log a QSO
    let mut req: QsrLogQsoRequest = unsafe { std::mem::zeroed() };
    fill_buf(&mut req.callsign, "N0TEST");
    fill_buf(&mut req.station_callsign, "N0TEST");
    fill_buf(&mut req.band, "40M");
    fill_buf(&mut req.mode, "CW");
    fill_buf(&mut req.datetime, "2025-01-15 20:00");
    req.rst_sent = QsrRstReport {
        readability: 5,
        strength: 9,
        tone: 9,
    };
    req.rst_rcvd = QsrRstReport {
        readability: 5,
        strength: 8,
        tone: 9,
    };

    let mut result: QsrLogQsoResult = unsafe { std::mem::zeroed() };
    let rc = unsafe { qsr_log_qso(client, &req, &mut result) };
    assert_eq!(rc, 0, "qsr_log_qso failed: {}", last_error());
    let local_id = buf_as_str(&result.local_id).to_string();

    // Update the QSO — change comment
    let mut ureq: QsrUpdateQsoRequest = unsafe { std::mem::zeroed() };
    fill_buf(&mut ureq.local_id, &local_id);
    ureq.qso = req;
    fill_buf(&mut ureq.qso.comment, "updated via FFI");

    let rc = unsafe { qsr_update_qso(client, &ureq) };
    assert_eq!(rc, 0, "qsr_update_qso failed: {}", last_error());

    // Verify the update
    let c_id = CString::new(local_id.as_str()).expect("CString::new failed");
    let mut detail: QsrQsoDetail = unsafe { std::mem::zeroed() };
    let rc = unsafe { qsr_get_qso(client, c_id.as_ptr(), &mut detail) };
    assert_eq!(rc, 0, "qsr_get_qso failed: {}", last_error());
    assert_eq!(buf_as_str(&detail.comment), "updated via FFI");

    // Clean up
    let rc = unsafe { qsr_delete_qso(client, c_id.as_ptr()) };
    assert_eq!(rc, 0);

    unsafe { qsr_disconnect(client) };
}

#[test]
fn space_weather_does_not_crash() {
    skip_if_no_server!();
    let client = connect();

    let mut sw: QsrSpaceWeather = unsafe { std::mem::zeroed() };
    // May succeed or fail depending on server config — we just check it doesn't crash
    let _rc = unsafe { qsr_get_space_weather(client, &mut sw) };

    unsafe { qsr_disconnect(client) };
}

#[test]
fn rig_status_does_not_crash() {
    skip_if_no_server!();
    let client = connect();

    let mut rs: QsrRigStatus = unsafe { std::mem::zeroed() };
    let _rc = unsafe { qsr_get_rig_status(client, &mut rs) };

    unsafe { qsr_disconnect(client) };
}

#[test]
fn lookup_does_not_crash() {
    skip_if_no_server!();
    let Some(client) = connect_if_safe(true) else {
        eprintln!("SKIP: test engine does not explicitly report lookup disabled");
        return;
    };

    let callsign = CString::new("N0TEST").expect("CString::new failed");
    let mut lr: QsrLookupResult = unsafe { std::mem::zeroed() };
    let _rc = unsafe { qsr_lookup(client, callsign.as_ptr(), &mut lr) };

    unsafe { qsr_disconnect(client) };
}

#[test]
fn null_client_returns_error() {
    let mut list: QsrQsoList = unsafe { std::mem::zeroed() };
    let rc = unsafe { qsr_list_qsos(std::ptr::null_mut(), &mut list) };
    assert_eq!(rc, -1, "null client should return -1");
}
