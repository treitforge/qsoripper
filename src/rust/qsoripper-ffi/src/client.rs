//! Internal gRPC client wrapper.
//!
//! Manages a tokio runtime and tonic channels, providing synchronous
//! blocking calls suitable for the C FFI boundary.

// The date-parsing and struct-population code uses index-based access
// with validated lengths. Suppress pedantic indexing/slicing warnings.
#![allow(
    clippy::indexing_slicing,
    clippy::cast_precision_loss,
    clippy::similar_names
)]

use std::ffi::CStr;
use std::fmt::Write as _;
use std::os::raw::c_char;

use tonic::transport::Channel;

use qsoripper_core::domain::band::{band_from_adif, band_to_adif};
use qsoripper_core::domain::mode::{mode_from_adif, mode_to_adif};
use qsoripper_core::domain::validation::ContactFields;
use qsoripper_core::proto::qsoripper::domain::{
    Band, Mode, QslStatus, QsoRecord, RigConnectionStatus, RstReport, StationSnapshot, SyncStatus,
};
use qsoripper_core::proto::qsoripper::services::{
    logbook_service_client::LogbookServiceClient, lookup_service_client::LookupServiceClient,
    merge_qso_update_response, rig_control_service_client::RigControlServiceClient,
    space_weather_service_client::SpaceWeatherServiceClient, DeleteQsoRequest,
    GetCurrentSpaceWeatherRequest, GetLogbookIdentityRequest, GetQsoRequest, GetRigSnapshotRequest,
    ListQsosRequest, ListUnresolvedUploadsRequest, LogQsoOnceRequest, LogQsoOnceResponse,
    LogQsoRequest, LookupRequest, MergeQsoUpdateRequest, QsoMergeConflict, QsoMergeResolution,
    ResolveUnresolvedUploadRequest, UnresolvedUpload, UpdateQsoRequest,
};

use crate::register_qso_list_allocation;
use crate::types::{
    str_to_buf, QsrLogQsoRequest, QsrLogQsoResult, QsrLookupResult, QsrQsoDetail, QsrQsoList,
    QsrQsoSummary, QsrRigStatus, QsrRstReport, QsrSpaceWeather, QsrUpdateQsoRequest,
};

thread_local! {
    /// Null-terminated error text owned by the calling thread.
    static LAST_ERROR: std::cell::RefCell<Vec<u8>> = std::cell::RefCell::new(vec![0]);
}

/// Set the last error message.
pub(crate) fn set_error(msg: impl Into<String>) {
    let message = msg.into();
    LAST_ERROR.with(|error| {
        let mut error = error.borrow_mut();
        error.clear();
        error.extend_from_slice(message.as_bytes());
        error.push(0);
    });
}

/// Get the last error message as a C string pointer.
/// The pointer is valid until the next FFI call.
/// Returns an empty string if no error.
pub(crate) fn last_error_cstr() -> *const c_char {
    LAST_ERROR.with(|error| error.borrow().as_ptr().cast::<c_char>())
}

/// Read a null-terminated UTF-8 C string, returning an empty string on null/invalid.
pub(crate) unsafe fn cstr_to_str<'a>(ptr: *const c_char) -> &'a str {
    if ptr.is_null() {
        return "";
    }
    unsafe { CStr::from_ptr(ptr) }.to_str().unwrap_or("")
}

/// Read a null-terminated string from a fixed-size byte buffer.
pub(crate) fn buf_to_str(buf: &[u8]) -> &str {
    let end = buf.iter().position(|&b| b == 0).unwrap_or(buf.len());
    std::str::from_utf8(&buf[..end]).unwrap_or("")
}

/// Format a frequency in Hz to radio-style display: "14.225.000" or "3.536.500".
/// Pattern: `<MHz>.<kHz>.<fractional kHz in Hz>`
fn format_freq_radio_style(freq_hz: u64) -> String {
    let mhz = freq_hz / 1_000_000;
    let khz = (freq_hz % 1_000_000) / 1_000;
    let hz = freq_hz % 1_000;
    format!("{mhz}.{khz:03}.{hz:03}")
}

fn format_freq_mhz(freq_hz: u64) -> String {
    let mhz = freq_hz / 1_000_000;
    let frac = freq_hz % 1_000_000;
    format!("{mhz}.{frac:06}")
}

/// Opaque client handle holding the runtime and gRPC channels.
pub struct QsrClient {
    runtime: tokio::runtime::Runtime,
    logbook: LogbookServiceClient<Channel>,
    lookup: LookupServiceClient<Channel>,
    rig: RigControlServiceClient<Channel>,
    weather: SpaceWeatherServiceClient<Channel>,
}

/// An immutable snapshot captured when an operator starts an edit.
pub struct QsrEditSession {
    pub(crate) base: QsoRecord,
}

/// Captured conflict and the exact request that produced it.
pub struct QsrMergeConflict {
    pub(crate) details: QsoMergeConflict,
    pub(crate) request: MergeQsoUpdateRequest,
}

impl QsrClient {
    pub(crate) fn list_unresolved_uploads(
        &self,
    ) -> Result<(String, Vec<UnresolvedUpload>), String> {
        let identity = self.logbook_identity()?;
        if uuid::Uuid::parse_str(&identity).is_err() {
            return Err("Invalid logbook identity.".into());
        }
        let mut logbook = self.logbook.clone();
        let mut request = tonic::Request::new(ListUnresolvedUploadsRequest {
            expected_logbook_id: identity.clone(),
        });
        request.set_timeout(std::time::Duration::from_secs(5));
        let response = self
            .runtime
            .block_on(logbook.list_unresolved_uploads(request))
            .map_err(|_| "Could not load unresolved uploads.".to_string())?
            .into_inner();
        if response.uploads.len() > 4096 {
            return Err("Too many unresolved uploads to display.".into());
        }
        Ok((identity, response.uploads))
    }

    pub(crate) fn resolve_unresolved_upload(
        &self,
        request: ResolveUnresolvedUploadRequest,
    ) -> Result<(), String> {
        let mut logbook = self.logbook.clone();
        let mut request = tonic::Request::new(request);
        request.set_timeout(std::time::Duration::from_secs(5));
        self.runtime
            .block_on(logbook.resolve_unresolved_upload(request))
            .map(|_| ())
            .map_err(|_| "Could not resolve the upload. Refresh the list and try again.".into())
    }

    fn logbook_identity(&self) -> Result<String, String> {
        let mut logbook = self.logbook.clone();
        let mut request = tonic::Request::new(GetLogbookIdentityRequest {});
        request.set_timeout(std::time::Duration::from_secs(5));
        self.runtime
            .block_on(logbook.get_logbook_identity(request))
            .map(|response| response.into_inner().logbook_id)
            .map_err(|_| "Could not verify the logbook identity. The QSO was not sent.".to_string())
    }

    fn send_pending_create(
        &self,
        request: LogQsoOnceRequest,
    ) -> Result<LogQsoOnceResponse, tonic::Code> {
        let mut logbook = self.logbook.clone();
        let mut request = tonic::Request::new(request);
        request.set_timeout(std::time::Duration::from_secs(5));
        self.runtime
            .block_on(logbook.log_qso_once(request))
            .map(tonic::Response::into_inner)
            .map_err(|status| status.code())
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn log_once_structured(
        &self,
        req: &QsrLogQsoRequest,
        out: &mut QsrLogQsoResult,
        state: &mut i32,
        operation_id: &mut [u8],
        frequency_hz: u64,
        reports: (&str, &str),
        extra_fields: std::collections::HashMap<String, String>,
    ) -> i32 {
        let mut qso = match build_qso_record_inner(req, true, Some(frequency_hz), Some(reports)) {
            Ok(qso) => qso,
            Err(error) => {
                set_error(error);
                return -1;
            }
        };
        qso.extra_fields = extra_fields;
        let identity = match self.logbook_identity() {
            Ok(identity) => identity,
            Err(error) => {
                set_error(error);
                return -1;
            }
        };
        let request = LogQsoOnceRequest {
            operation_id: uuid::Uuid::new_v4().to_string(),
            expected_logbook_id: identity,
            qso: Some(qso),
            sync_to_qrz: false,
            sync_to_lotw: false,
        };
        let Ok(dir) = crate::pending_create::operation_directory() else {
            set_error("Could not locate the pending QSO directory. The QSO was not sent.");
            return -1;
        };
        if crate::pending_create::persist(&dir, &request).is_err() {
            set_error("Could not save the pending QSO. The QSO was not sent.");
            return -1;
        }
        str_to_buf(&request.operation_id, operation_id);
        self.finish_pending_create(request, out, state)
    }

    fn finish_pending_create(
        &self,
        request: LogQsoOnceRequest,
        out: &mut QsrLogQsoResult,
        state: &mut i32,
    ) -> i32 {
        if request.sync_to_qrz || request.sync_to_lotw {
            set_error("This pending QSO requests remote sync and cannot be retried here.");
            return -1;
        }
        match self.send_pending_create(request) {
            Ok(response) => {
                if valid_rejected_response(&response) {
                    set_error("The QSO was rejected. Review pending QSOs to restore the draft or discard it.");
                    return -3;
                }
                if !valid_create_response(&response) {
                    set_error("The save result is unknown. Retry the saved operation.");
                    return -2;
                }
                str_to_buf(&response.local_id, &mut out.local_id);
                *state = response.qso_state;
                0
            }
            Err(error) => {
                if error == tonic::Code::InvalidArgument {
                    set_error("The engine rejected this attempt. The save result is unknown; review pending QSOs.");
                } else {
                    set_error("The save result is unknown. Retry the saved operation.");
                }
                -2
            }
        }
    }

    pub(crate) fn retry_pending_create(
        &self,
        operation_id: &str,
        out: &mut QsrLogQsoResult,
        state: &mut i32,
    ) -> i32 {
        let Ok(dir) = crate::pending_create::operation_directory() else {
            set_error("Could not locate pending QSOs.");
            return -1;
        };
        let Ok(requests) = crate::pending_create::load(&dir) else {
            set_error("Could not read pending QSOs.");
            return -1;
        };
        let Some(request) = requests
            .into_iter()
            .find(|request| request.operation_id == operation_id)
        else {
            set_error("Pending QSO no longer exists.");
            return -1;
        };
        match self.logbook_identity() {
            Ok(identity) if identity == request.expected_logbook_id => {}
            Ok(_) => {
                set_error("The pending QSO belongs to a different logbook.");
                return -1;
            }
            Err(error) => {
                set_error(error);
                return -1;
            }
        }
        self.finish_pending_create(request, out, state)
    }

    /// Connect to the engine at the given endpoint (e.g. `"http://127.0.0.1:50051"`).
    pub(crate) fn connect(endpoint: &str) -> Result<Box<Self>, String> {
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(1)
            .enable_all()
            .build()
            .map_err(|e| format!("Failed to create tokio runtime: {e}"))?;

        let channel = runtime
            .block_on(
                Channel::from_shared(endpoint.to_string())
                    .map_err(|e| e.to_string())?
                    .connect(),
            )
            .map_err(|e| format!("Failed to connect to {endpoint}: {e}"))?;

        Ok(Box::new(Self {
            runtime,
            logbook: LogbookServiceClient::new(channel.clone()),
            lookup: LookupServiceClient::new(channel.clone()),
            rig: RigControlServiceClient::new(channel.clone()),
            weather: SpaceWeatherServiceClient::new(channel),
        }))
    }

    /// Log a new QSO. Returns 0 on success.
    pub(crate) fn log_qso(&self, req: &QsrLogQsoRequest, out: &mut QsrLogQsoResult) -> i32 {
        self.log_qso_with_frequency(req, out, None)
    }

    pub(crate) fn log_qso_with_frequency(
        &self,
        req: &QsrLogQsoRequest,
        out: &mut QsrLogQsoResult,
        frequency_hz: Option<u64>,
    ) -> i32 {
        self.log_qso_with_reports(req, out, frequency_hz, None)
    }

    pub(crate) fn log_qso_with_reports(
        &self,
        req: &QsrLogQsoRequest,
        out: &mut QsrLogQsoResult,
        frequency_hz: Option<u64>,
        reports: Option<(&str, &str)>,
    ) -> i32 {
        let qso = match build_qso_record_inner(req, false, frequency_hz, reports) {
            Ok(q) => q,
            Err(e) => {
                set_error(e);
                return -1;
            }
        };
        let mut logbook = self.logbook.clone();
        match self.runtime.block_on(logbook.log_qso(LogQsoRequest {
            qso: Some(qso),
            sync_to_qrz: false,
            sync_to_lotw: false,
        })) {
            Ok(resp) => {
                str_to_buf(&resp.into_inner().local_id, &mut out.local_id);
                0
            }
            Err(e) => {
                set_error(format!("LogQso failed: {}", e.message()));
                -1
            }
        }
    }

    pub(crate) fn log_qso_structured(
        &self,
        req: &QsrLogQsoRequest,
        out: &mut QsrLogQsoResult,
        frequency_hz: u64,
        reports: (&str, &str),
        extra_fields: std::collections::HashMap<String, String>,
    ) -> i32 {
        let mut qso = match build_qso_record_inner(req, true, Some(frequency_hz), Some(reports)) {
            Ok(qso) => qso,
            Err(error) => {
                set_error(error);
                return -1;
            }
        };
        qso.extra_fields = extra_fields;
        let mut logbook = self.logbook.clone();
        match self.runtime.block_on(logbook.log_qso(LogQsoRequest {
            qso: Some(qso),
            sync_to_qrz: false,
            sync_to_lotw: false,
        })) {
            Ok(response) => {
                str_to_buf(&response.into_inner().local_id, &mut out.local_id);
                0
            }
            Err(error) => {
                set_error(format!("LogQso failed: {}", error.message()));
                -1
            }
        }
    }

    pub(crate) fn edit_open(
        &self,
        local_id: &str,
        out: &mut QsrQsoDetail,
    ) -> Result<QsrEditSession, String> {
        let mut logbook = self.logbook.clone();
        let response = self
            .runtime
            .block_on(logbook.get_qso(GetQsoRequest {
                local_id: local_id.to_string(),
            }))
            .map_err(|error| format!("GetQso failed: {}", error.message()))?;
        let base = response
            .into_inner()
            .qso
            .ok_or_else(|| "QSO not found".to_string())?;
        populate_qso_detail(&base, out);
        Ok(QsrEditSession { base })
    }

    pub(crate) fn edit_save_structured(
        &self,
        session: &QsrEditSession,
        req: &QsrUpdateQsoRequest,
        frequency_hz: u64,
        reports: (&str, &str, u32),
        extra_fields: Option<std::collections::HashMap<String, String>>,
    ) -> Result<Option<QsrMergeConflict>, String> {
        if buf_to_str(&req.local_id) != session.base.local_id {
            return Err("Edit session does not match the QSO".into());
        }
        let mut qso = build_qso_update_with_frequency_and_extra(
            &req.qso,
            session.base.clone(),
            Some(frequency_hz),
            true,
            Some(reports),
        )?;
        if let Some(extra_fields) = extra_fields {
            qso.extra_fields = extra_fields;
        }
        self.send_merge(MergeQsoUpdateRequest {
            base_qso: Some(session.base.clone()),
            qso: Some(qso),
            sync_to_qrz: false,
            sync_to_lotw: false,
            resolution_current: None,
            resolutions: Vec::new(),
        })
    }

    pub(crate) fn resolve_merge(
        &self,
        conflict: &QsrMergeConflict,
        choices: &[u32],
    ) -> Result<Option<QsrMergeConflict>, String> {
        if choices.len() != conflict.details.groups.len()
            || choices.iter().any(|choice| !matches!(choice, 1 | 2))
        {
            return Err("Choose a value for each conflict group.".into());
        }
        let mut request = conflict.request.clone();
        request
            .resolution_current
            .clone_from(&conflict.details.current_qso);
        request.resolutions = conflict
            .details
            .groups
            .iter()
            .cloned()
            .zip(choices)
            .map(|(group, choice)| QsoMergeResolution {
                group: Some(group),
                choice: i32::try_from(*choice).unwrap_or_default(),
            })
            .collect();
        self.send_merge(request)
    }

    fn send_merge(
        &self,
        request: MergeQsoUpdateRequest,
    ) -> Result<Option<QsrMergeConflict>, String> {
        let mut logbook = self.logbook.clone();
        match self
            .runtime
            .block_on(logbook.merge_qso_update(request.clone()))
        {
            Ok(response) => match response.into_inner().result {
                Some(merge_qso_update_response::Result::Qso(qso)) => {
                    if request
                        .base_qso
                        .as_ref()
                        .is_some_and(|base| base.local_id == qso.local_id)
                    {
                        Ok(None)
                    } else {
                        Err("The engine returned an unexpected QSO. Check the record before retrying.".into())
                    }
                }
                Some(merge_qso_update_response::Result::Conflict(details)) => {
                    if details.groups.is_empty()
                        || details
                            .current_qso
                            .as_ref()
                            .zip(request.base_qso.as_ref())
                            .is_none_or(|(current, base)| current.local_id != base.local_id)
                    {
                        return Err("The engine returned incomplete conflict details.".into());
                    }
                    Ok(Some(QsrMergeConflict { details, request }))
                }
                None => Err(
                    "The engine returned no saved QSO. Check the record before retrying.".into(),
                ),
            },
            Err(error) if error.code() == tonic::Code::Unimplemented => {
                Err("This engine does not support protected QSO edits.".into())
            }
            Err(_) => Err("Failed to update QSO.".into()),
        }
    }

    /// Update an existing QSO. Returns 0 on success.
    pub(crate) fn update_qso(&self, req: &QsrUpdateQsoRequest) -> i32 {
        self.update_qso_with_frequency(req, None)
    }

    pub(crate) fn update_qso_with_frequency(
        &self,
        req: &QsrUpdateQsoRequest,
        frequency_hz: Option<u64>,
    ) -> i32 {
        self.update_qso_with_reports(req, frequency_hz, None)
    }

    pub(crate) fn update_qso_with_reports(
        &self,
        req: &QsrUpdateQsoRequest,
        frequency_hz: Option<u64>,
        reports: Option<(&str, &str, u32)>,
    ) -> i32 {
        let local_id = buf_to_str(&req.local_id).to_string();
        let mut logbook = self.logbook.clone();
        let existing = match self.runtime.block_on(logbook.get_qso(GetQsoRequest {
            local_id: local_id.clone(),
        })) {
            Ok(response) => {
                let Some(qso) = response.into_inner().qso else {
                    set_error(format!("QSO not found: {local_id}"));
                    return -1;
                };
                qso
            }
            Err(e) => {
                set_error(format!("GetQso before update failed: {}", e.message()));
                return -1;
            }
        };
        let mut qso = match build_qso_update_with_frequency_and_extra(
            &req.qso,
            existing,
            frequency_hz,
            false,
            reports,
        ) {
            Ok(qso) => qso,
            Err(error) => {
                set_error(error);
                return -1;
            }
        };
        qso.local_id = local_id;

        match self.runtime.block_on(logbook.update_qso(UpdateQsoRequest {
            qso: Some(qso),
            sync_to_qrz: false,
            sync_to_lotw: false,
        })) {
            Ok(_) => 0,
            Err(e) => {
                set_error(format!("UpdateQso failed: {}", e.message()));
                -1
            }
        }
    }

    /// Get a single QSO by local_id. Returns 0 on success.
    pub(crate) fn get_qso(&self, local_id: &str, out: &mut QsrQsoDetail) -> i32 {
        let mut logbook = self.logbook.clone();
        match self.runtime.block_on(logbook.get_qso(GetQsoRequest {
            local_id: local_id.to_string(),
        })) {
            Ok(resp) => {
                if let Some(qso) = resp.into_inner().qso {
                    populate_qso_detail(&qso, out);
                    0
                } else {
                    set_error(format!("QSO not found: {local_id}"));
                    -1
                }
            }
            Err(e) => {
                set_error(format!("GetQso failed: {}", e.message()));
                -1
            }
        }
    }

    /// Delete a QSO by local_id. Returns 0 on success.
    pub(crate) fn delete_qso(&self, local_id: &str) -> i32 {
        let mut logbook = self.logbook.clone();
        match self.runtime.block_on(logbook.delete_qso(DeleteQsoRequest {
            local_id: local_id.to_string(),
            delete_from_qrz: false,
        })) {
            Ok(_) => 0,
            Err(e) => {
                set_error(format!("DeleteQso failed: {}", e.message()));
                -1
            }
        }
    }

    /// List all QSOs. Returns a heap-allocated list.
    pub(crate) fn list_qsos(&self, out: &mut QsrQsoList) -> i32 {
        let mut logbook = self.logbook.clone();
        let stream_result = self.runtime.block_on(logbook.list_qsos(ListQsosRequest {
            limit: 0,
            ..Default::default()
        }));

        let mut stream = match stream_result {
            Ok(resp) => resp.into_inner(),
            Err(e) => {
                set_error(format!("ListQsos failed: {}", e.message()));
                return -1;
            }
        };

        let mut items: Vec<QsrQsoSummary> = Vec::new();

        loop {
            match self.runtime.block_on(stream.message()) {
                Ok(Some(resp)) => {
                    if let Some(qso) = resp.qso {
                        items.push(qso_to_summary(&qso));
                    }
                }
                Ok(None) => break,
                Err(e) => {
                    set_error(format!("ListQsos stream error: {}", e.message()));
                    return -1;
                }
            }
        }

        let allocation_len = items.len();
        #[allow(clippy::cast_possible_truncation, clippy::cast_possible_wrap)]
        let count = allocation_len as i32;

        if items.is_empty() {
            out.items = std::ptr::null_mut();
            out.count = 0;
        } else {
            let boxed = items.into_boxed_slice();
            out.count = count;
            out.items = Box::into_raw(boxed).cast::<QsrQsoSummary>();
            register_qso_list_allocation(out.items, allocation_len);
        }

        0
    }

    /// Lookup a callsign. Returns 0 on success.
    pub(crate) fn lookup(&self, callsign: &str, out: &mut QsrLookupResult) -> i32 {
        let mut lookup = self.lookup.clone();
        match self.runtime.block_on(lookup.lookup(LookupRequest {
            callsign: callsign.to_string(),
            skip_cache: false,
        })) {
            Ok(resp) => {
                let result = resp.into_inner().result.unwrap_or_default();
                populate_lookup_result(callsign, &result, out);
                0
            }
            Err(e) => {
                set_error(format!("Lookup failed: {}", e.code()));
                -1
            }
        }
    }

    /// Get rig snapshot. Returns 0 on success.
    pub(crate) fn get_rig_snapshot(&self, out: &mut QsrRigStatus) -> i32 {
        let mut rig = self.rig.clone();
        match self
            .runtime
            .block_on(rig.get_rig_snapshot(GetRigSnapshotRequest {}))
        {
            Ok(resp) => {
                if let Some(snapshot) = resp.into_inner().snapshot {
                    populate_rig_status(&snapshot, out);
                }
                0
            }
            Err(e) => {
                set_error(format!("GetRigSnapshot failed: {}", e.message()));
                -1
            }
        }
    }

    /// Get current space weather. Returns 0 on success.
    pub(crate) fn get_space_weather(&self, out: &mut QsrSpaceWeather) -> i32 {
        let mut weather = self.weather.clone();
        match self
            .runtime
            .block_on(weather.get_current_space_weather(GetCurrentSpaceWeatherRequest {}))
        {
            Ok(resp) => {
                if let Some(snapshot) = resp.into_inner().snapshot {
                    out.has_data = 1;
                    out.k_index = snapshot.planetary_k_index.unwrap_or(0.0);
                    out.solar_flux = snapshot.solar_flux_index.unwrap_or(0.0);
                    #[allow(clippy::cast_possible_wrap)]
                    {
                        out.sunspot_number = snapshot.sunspot_number.unwrap_or(0) as i32;
                    }
                }
                0
            }
            Err(e) => {
                set_error(format!("GetSpaceWeather failed: {}", e.message()));
                -1
            }
        }
    }
}

fn valid_create_response(response: &LogQsoOnceResponse) -> bool {
    uuid::Uuid::parse_str(&response.local_id).is_ok_and(|id| !id.is_nil())
        && (1..=3).contains(&response.qso_state)
        && (1..=2).contains(&response.disposition)
        && response.qrz_sync_state == 1
        && response.lotw_sync_state == 1
        && response.qrz_logid.is_none()
        && response.qrz_sync_error.is_none()
        && response.lotw_sync_error.is_none()
}

fn valid_rejected_response(response: &LogQsoOnceResponse) -> bool {
    response.disposition == 3
        && response.local_id.is_empty()
        && response.qso_state == 0
        && response.qrz_sync_state == 0
        && response.lotw_sync_state == 0
        && response.qrz_logid.is_none()
        && response.qrz_sync_error.is_none()
        && response.lotw_sync_error.is_none()
}

#[cfg(test)]
mod create_response_tests {
    use super::*;

    #[test]
    fn malformed_response_never_resolves_a_pending_operation() {
        let mut response = LogQsoOnceResponse::default();
        assert!(!valid_create_response(&response));
        response.local_id = uuid::Uuid::new_v4().to_string();
        assert!(!valid_create_response(&response));
        response.disposition = 1;
        response.qrz_sync_state = 1;
        response.lotw_sync_state = 1;
        for state in 1..=3 {
            response.qso_state = state;
            assert!(valid_create_response(&response));
        }
        response.local_id = "bad".into();
        assert!(!valid_create_response(&response));
        response.local_id = uuid::Uuid::nil().to_string();
        assert!(!valid_create_response(&response));
        response.local_id = uuid::Uuid::new_v4().to_string();
        response.qso_state = 99;
        assert!(!valid_create_response(&response));
        response.qso_state = 1;
        response.qrz_sync_state = 0;
        assert!(!valid_create_response(&response));
        response.qrz_sync_state = 1;
        response.lotw_sync_state = 5;
        assert!(!valid_create_response(&response));
        response.lotw_sync_state = 1;
        response.qrz_sync_error = Some(String::new());
        assert!(!valid_create_response(&response));
    }

    #[test]
    fn failed_sync_cannot_apply_to_ffi_requests_without_remote_sync() {
        let response = LogQsoOnceResponse {
            local_id: uuid::Uuid::new_v4().to_string(),
            disposition: 1,
            qso_state: 1,
            qrz_sync_state: 4,
            lotw_sync_state: 1,
            ..Default::default()
        };
        assert!(!valid_create_response(&response));
    }

    #[test]
    fn rejected_response_requires_every_field_to_be_empty() {
        let response = LogQsoOnceResponse {
            disposition: 3,
            ..LogQsoOnceResponse::default()
        };
        assert!(valid_rejected_response(&response));
        let mut invalid = response.clone();
        invalid.local_id = "id".into();
        assert!(!valid_rejected_response(&invalid));
        let mut invalid = response.clone();
        invalid.qso_state = 1;
        assert!(!valid_rejected_response(&invalid));
        let mut invalid = response.clone();
        invalid.qrz_sync_state = 1;
        assert!(!valid_rejected_response(&invalid));
        let mut invalid = response.clone();
        invalid.lotw_sync_state = 1;
        assert!(!valid_rejected_response(&invalid));
        let mut invalid = response.clone();
        invalid.qrz_logid = Some(String::new());
        assert!(!valid_rejected_response(&invalid));
        let mut invalid = response.clone();
        invalid.qrz_sync_error = Some(String::new());
        assert!(!valid_rejected_response(&invalid));
        let mut invalid = response;
        invalid.lotw_sync_error = Some(String::new());
        assert!(!valid_rejected_response(&invalid));
    }
}

// ── Conversion helpers ──────────────────────────────────────────────────

fn round_to_khz(hz: u64) -> u64 {
    hz / 1000 + u64::from(hz % 1000 >= 500)
}

#[allow(deprecated)]
fn transmit_hz(qso: &QsoRecord) -> Option<u64> {
    qso.frequency_hz
        .or_else(|| qso.frequency_khz?.checked_mul(1000))
}

#[allow(deprecated)]
fn apply_exact_frequency(qso: &mut QsoRecord, hz: u64) {
    qso.frequency_hz = (hz != 0).then_some(hz);
    qso.frequency_khz = (hz != 0).then_some(round_to_khz(hz));
}

#[cfg(test)]
fn build_qso_update_with_frequency(
    req: &QsrLogQsoRequest,
    existing: QsoRecord,
    frequency_hz: Option<u64>,
) -> Result<QsoRecord, String> {
    build_qso_update_with_frequency_and_extra(req, existing, frequency_hz, false, None)
}

fn build_qso_update_with_frequency_and_extra(
    req: &QsrLogQsoRequest,
    existing: QsoRecord,
    frequency_hz: Option<u64>,
    force_preserve_extra: bool,
    reports: Option<(&str, &str, u32)>,
) -> Result<QsoRecord, String> {
    let previous = ContactFields::from(&existing);
    let previous_reports =
        reports.map(|_| (existing.rst_sent.clone(), existing.rst_received.clone()));
    let mut qso = build_qso_update_inner(req, existing, frequency_hz, force_preserve_extra)?;
    if let (Some((sent, received, changes)), Some((previous_sent, previous_received))) =
        (reports, previous_reports)
    {
        qso.rst_sent = update_report_from_text(sent, previous_sent, changes & 1 != 0);
        qso.rst_received = update_report_from_text(received, previous_received, changes & 2 != 0);
    }
    ContactFields::from(&qso).validate(Some(&previous))?;
    Ok(qso)
}

#[cfg(test)]
fn build_qso_update(req: &QsrLogQsoRequest, existing: QsoRecord) -> Result<QsoRecord, String> {
    build_qso_update_with_frequency(req, existing, None)
}

fn original_mode(req: &QsrLogQsoRequest, detail: &QsrQsoDetail, original: i32) -> Option<Mode> {
    // The ABI has seven bytes for the mode name. CONTESTI and DIGITALVOICE exceed that limit.
    if buf_to_str(&req.mode) != buf_to_str(&detail.mode) {
        return None;
    }
    Mode::try_from(original)
        .ok()
        .filter(|mode| *mode != Mode::Unspecified)
}

fn build_qso_update_inner(
    req: &QsrLogQsoRequest,
    existing: QsoRecord,
    frequency_hz: Option<u64>,
    force_preserve_extra: bool,
) -> Result<QsoRecord, String> {
    let mut detail = QsrQsoDetail::default();
    populate_qso_detail(&existing, &mut detail);
    let preserve_extra =
        force_preserve_extra || buf_to_str(&req.extra_fields) == buf_to_str(&detail.extra_fields);
    let unchanged_mode = original_mode(req, &detail, existing.mode);
    let edited = parse_qso_record(req, preserve_extra, frequency_hz, unchanged_mode)?;
    let old_frequency = transmit_hz(&existing);
    let unchanged_frequency = match frequency_hz {
        Some(hz) => old_frequency == (hz != 0).then_some(hz),
        None => old_frequency.map_or(0, round_to_khz) == req.freq_khz,
    };
    let mut merged = apply_ffi_edit(existing.clone(), edited);
    macro_rules! preserve_unchanged {
        ($request:ident, $display:ident, $field:ident) => {
            if buf_to_str(&req.$request) == buf_to_str(&detail.$display) {
                merged.$field = existing.$field;
            }
        };
    }
    preserve_unchanged!(callsign, callsign, worked_callsign);
    preserve_unchanged!(station_callsign, station_callsign, station_callsign);
    preserve_unchanged!(comment, comment, comment);
    preserve_unchanged!(notes, notes, notes);
    preserve_unchanged!(
        worked_operator_callsign,
        worked_operator_callsign,
        worked_operator_callsign
    );
    preserve_unchanged!(worked_name, worked_name, worked_operator_name);
    preserve_unchanged!(worked_grid, worked_grid, worked_grid);
    preserve_unchanged!(worked_country, worked_country, worked_country);
    preserve_unchanged!(worked_dxcc, worked_dxcc, worked_dxcc);
    preserve_unchanged!(worked_cq_zone, worked_cq_zone, worked_cq_zone);
    preserve_unchanged!(worked_itu_zone, worked_itu_zone, worked_itu_zone);
    preserve_unchanged!(worked_continent, worked_continent, worked_continent);
    preserve_unchanged!(tx_power, tx_power, tx_power);
    if buf_to_str(&req.submode) == buf_to_str(&detail.submode) {
        merged.submode = existing.submode.filter(|_| merged.mode == existing.mode);
    }
    preserve_unchanged!(contest_id, contest_id, contest_id);
    preserve_unchanged!(serial_sent, serial_sent, serial_sent);
    preserve_unchanged!(serial_rcvd, serial_rcvd, serial_received);
    preserve_unchanged!(exchange_sent, exchange_sent, exchange_sent);
    preserve_unchanged!(exchange_rcvd, exchange_rcvd, exchange_received);
    preserve_unchanged!(prop_mode, prop_mode, prop_mode);
    preserve_unchanged!(sat_name, sat_name, sat_name);
    preserve_unchanged!(sat_mode, sat_mode, sat_mode);
    preserve_unchanged!(iota, iota, worked_iota);
    preserve_unchanged!(arrl_section, arrl_section, worked_arrl_section);
    preserve_unchanged!(worked_state, worked_state, worked_state);
    preserve_unchanged!(worked_county, worked_county, worked_county);
    preserve_unchanged!(skcc, skcc, skcc);
    preserve_unchanged!(qsl_sent_status, qsl_sent_status, qsl_sent_status);
    preserve_unchanged!(qsl_rcvd_status, qsl_rcvd_status, qsl_received_status);
    preserve_unchanged!(qsl_sent_date, qsl_sent_date, qsl_sent_date);
    preserve_unchanged!(qsl_rcvd_date, qsl_rcvd_date, qsl_received_date);
    preserve_unchanged!(lotw_sent, lotw_sent, lotw_sent);
    preserve_unchanged!(lotw_rcvd, lotw_rcvd, lotw_received);
    preserve_unchanged!(eqsl_sent, eqsl_sent, eqsl_sent);
    preserve_unchanged!(eqsl_rcvd, eqsl_rcvd, eqsl_received);
    preserve_unchanged!(qrz_log_id, qrz_log_id, qrz_logid);
    preserve_unchanged!(qrz_book_id, qrz_book_id, qrz_bookid);
    preserve_unchanged!(cw_rx_wpm, cw_rx_wpm, cw_decode_rx_wpm);
    preserve_unchanged!(cw_transcript, cw_transcript, cw_decode_transcript);
    if buf_to_str(&req.datetime)
        == format!("{} {}", buf_to_str(&detail.date), buf_to_str(&detail.time))
    {
        merged.utc_timestamp = existing.utc_timestamp;
    }
    let displayed_end = if buf_to_str(&detail.time_off).is_empty() {
        String::new()
    } else {
        format!(
            "{} {}",
            buf_to_str(&detail.date),
            buf_to_str(&detail.time_off)
        )
    };
    if buf_to_str(&req.time_off) == displayed_end {
        merged.utc_end_timestamp = existing.utc_end_timestamp;
    }
    if unchanged_frequency {
        merged.frequency_hz = existing.frequency_hz;
        #[allow(deprecated)]
        {
            merged.frequency_khz = existing.frequency_khz;
        }
    }
    if preserve_extra {
        merged.extra_fields = existing.extra_fields;
    }
    if rst_matches_display(&req.rst_sent, &detail.rst_sent) {
        merged.rst_sent = existing.rst_sent;
    }
    if rst_matches_display(&req.rst_rcvd, &detail.rst_rcvd) {
        merged.rst_received = existing.rst_received;
    }
    Ok(merged)
}

fn rst_matches_display(report: &QsrRstReport, display: &[u8]) -> bool {
    let bytes = buf_to_str(display).as_bytes();
    let digit = |index: usize| {
        bytes
            .get(index)
            .map_or(0, |c| i32::from(*c) - i32::from(b'0'))
    };
    if bytes.len() < 2 {
        return report.readability == 0 && report.strength == 0 && report.tone == 0;
    }
    report.readability == digit(0) && report.strength == digit(1) && report.tone == digit(2)
}

#[allow(deprecated)]
fn apply_ffi_edit(mut existing: QsoRecord, edited: QsoRecord) -> QsoRecord {
    existing.qrz_logid = edited.qrz_logid;
    existing.qrz_bookid = edited.qrz_bookid;
    existing.station_callsign = edited.station_callsign;
    existing.worked_callsign = edited.worked_callsign;
    existing.utc_timestamp = edited.utc_timestamp;
    existing.band = edited.band;
    existing.mode = edited.mode;
    existing.frequency_khz = edited.frequency_khz;
    existing.frequency_hz = edited.frequency_hz;
    existing.submode = edited.submode;
    existing.station_snapshot = edited.station_snapshot;
    existing.utc_end_timestamp = edited.utc_end_timestamp;
    existing.rst_sent = edited.rst_sent;
    existing.rst_received = edited.rst_received;
    existing.tx_power = edited.tx_power;
    existing.qsl_sent_status = edited.qsl_sent_status;
    existing.qsl_received_status = edited.qsl_received_status;
    existing.lotw_sent = edited.lotw_sent;
    existing.lotw_received = edited.lotw_received;
    existing.eqsl_sent = edited.eqsl_sent;
    existing.eqsl_received = edited.eqsl_received;
    existing.qsl_sent_date = edited.qsl_sent_date;
    existing.qsl_received_date = edited.qsl_received_date;
    existing.worked_operator_callsign = edited.worked_operator_callsign;
    existing.worked_operator_name = edited.worked_operator_name;
    existing.worked_grid = edited.worked_grid;
    existing.worked_country = edited.worked_country;
    existing.worked_dxcc = edited.worked_dxcc;
    existing.worked_state = edited.worked_state;
    existing.worked_cq_zone = edited.worked_cq_zone;
    existing.worked_itu_zone = edited.worked_itu_zone;
    existing.worked_county = edited.worked_county;
    existing.worked_iota = edited.worked_iota;
    existing.worked_continent = edited.worked_continent;
    existing.worked_arrl_section = edited.worked_arrl_section;
    existing.skcc = edited.skcc;
    existing.contest_id = edited.contest_id;
    existing.serial_sent = edited.serial_sent;
    existing.serial_received = edited.serial_received;
    existing.exchange_sent = edited.exchange_sent;
    existing.exchange_received = edited.exchange_received;
    existing.prop_mode = edited.prop_mode;
    existing.sat_name = edited.sat_name;
    existing.sat_mode = edited.sat_mode;
    existing.notes = edited.notes;
    existing.comment = edited.comment;
    existing.extra_fields = edited.extra_fields;
    existing.cw_decode_rx_wpm = edited.cw_decode_rx_wpm;
    existing.cw_decode_transcript = edited.cw_decode_transcript;
    existing
}

/// Build a `QsoRecord` proto from the FFI request struct.
#[cfg(test)]
fn build_qso_record(req: &QsrLogQsoRequest) -> Result<QsoRecord, String> {
    build_qso_record_inner(req, false, None, None)
}

fn build_qso_record_inner(
    req: &QsrLogQsoRequest,
    skip_extra: bool,
    frequency_hz: Option<u64>,
    reports: Option<(&str, &str)>,
) -> Result<QsoRecord, String> {
    let mut qso = parse_qso_record(req, skip_extra, frequency_hz, None)?;
    if let Some((sent, received)) = reports {
        qso.rst_sent = report_from_text(sent);
        qso.rst_received = report_from_text(received);
    }
    ContactFields::from(&qso).validate(None)?;
    Ok(qso)
}

fn parse_qso_record(
    req: &QsrLogQsoRequest,
    skip_extra: bool,
    frequency_hz: Option<u64>,
    unchanged_mode: Option<Mode>,
) -> Result<QsoRecord, String> {
    let callsign = buf_to_str(&req.callsign);
    let station_callsign = buf_to_str(&req.station_callsign);
    let band_str = buf_to_str(&req.band);
    let mode_str = buf_to_str(&req.mode);
    let datetime_str = buf_to_str(&req.datetime);

    if station_callsign.trim().is_empty() {
        // Optional at the FFI layer: leave empty so the server can materialize
        // it from the active station profile (legacy Win32 app behavior).
    }

    let band = band_from_adif(&band_str.to_uppercase())
        .ok_or_else(|| format!("Unknown band: {band_str}"))?;
    let mode = unchanged_mode
        .or_else(|| mode_from_adif(mode_str))
        .ok_or_else(|| format!("Unknown mode: {mode_str}"))?;

    let timestamp = parse_datetime(datetime_str)?;

    let mut qso = QsoRecord {
        worked_callsign: callsign.to_uppercase(),
        station_callsign: station_callsign.to_uppercase(),
        band: band.into(),
        mode: mode.into(),
        utc_timestamp: Some(timestamp),
        ..Default::default()
    };

    // RST
    if req.rst_sent.readability > 0 {
        qso.rst_sent = Some(build_rst_report(&req.rst_sent));
    }

    if req.rst_rcvd.readability > 0 {
        qso.rst_received = Some(build_rst_report(&req.rst_rcvd));
    }

    if let Some(hz) = frequency_hz {
        apply_exact_frequency(&mut qso, hz);
    } else if req.freq_khz > 0 {
        qso.frequency_hz = Some(
            req.freq_khz
                .checked_mul(1000)
                .ok_or("Frequency is too large")?,
        );
        #[allow(deprecated)]
        {
            qso.frequency_khz = Some(req.freq_khz);
        }
    }

    set_optional_str(&req.comment, |s| qso.comment = Some(s.to_string()));
    set_optional_str(&req.notes, |s| qso.notes = Some(s.to_string()));
    set_optional_str(&req.worked_name, |s| {
        qso.worked_operator_name = Some(s.to_string());
    });
    set_optional_str(&req.worked_grid, |s| qso.worked_grid = Some(s.to_string()));
    set_optional_str(&req.worked_country, |s| {
        qso.worked_country = Some(s.to_string());
    });
    set_optional_u32(&req.worked_dxcc, "worked DXCC", |v| {
        qso.worked_dxcc = Some(v);
    })?;
    set_optional_u32(&req.worked_cq_zone, "worked CQ zone", |v| {
        qso.worked_cq_zone = Some(v);
    })?;
    set_optional_u32(&req.worked_itu_zone, "worked ITU zone", |v| {
        qso.worked_itu_zone = Some(v);
    })?;
    set_optional_str(&req.worked_continent, |s| {
        qso.worked_continent = Some(s.to_string());
    });
    set_optional_str(&req.tx_power, |s| qso.tx_power = Some(s.to_string()));
    set_optional_str(&req.submode, |s| qso.submode = Some(s.to_string()));
    set_optional_str(&req.contest_id, |s| qso.contest_id = Some(s.to_string()));
    set_optional_str(&req.serial_sent, |s| qso.serial_sent = Some(s.to_string()));
    set_optional_str(&req.serial_rcvd, |s| {
        qso.serial_received = Some(s.to_string());
    });
    set_optional_str(&req.exchange_sent, |s| {
        qso.exchange_sent = Some(s.to_string());
    });
    set_optional_str(&req.exchange_rcvd, |s| {
        qso.exchange_received = Some(s.to_string());
    });
    set_optional_str(&req.prop_mode, |s| qso.prop_mode = Some(s.to_string()));
    set_optional_str(&req.sat_name, |s| qso.sat_name = Some(s.to_string()));
    set_optional_str(&req.sat_mode, |s| qso.sat_mode = Some(s.to_string()));
    set_optional_str(&req.iota, |s| qso.worked_iota = Some(s.to_string()));
    set_optional_str(&req.arrl_section, |s| {
        qso.worked_arrl_section = Some(s.to_string());
    });
    set_optional_str(&req.worked_state, |s| {
        qso.worked_state = Some(s.to_string());
    });
    set_optional_str(&req.worked_county, |s| {
        qso.worked_county = Some(s.to_string());
    });
    set_optional_str(&req.skcc, |s| qso.skcc = Some(s.to_string()));
    set_optional_str(&req.worked_operator_callsign, |s| {
        qso.worked_operator_callsign = Some(s.to_uppercase());
    });
    populate_qsl_fields(req, &mut qso)?;
    populate_station_snapshot(req, &mut qso)?;
    populate_transcript_and_extra_fields(req, &mut qso, skip_extra)?;

    let time_off = buf_to_str(&req.time_off);
    if !time_off.is_empty() {
        qso.utc_end_timestamp = Some(parse_end_datetime(timestamp, time_off)?);
    }

    Ok(qso)
}

fn parse_end_datetime(
    start: prost_types::Timestamp,
    time_off: &str,
) -> Result<prost_types::Timestamp, String> {
    let mut end = parse_datetime(time_off)?;
    // Win32 supplies the start date for its time-only end field.
    if end.seconds < start.seconds
        && end.seconds.div_euclid(86_400) == start.seconds.div_euclid(86_400)
    {
        end.seconds += 86_400;
    }
    Ok(end)
}

/// If the buffer is non-empty, call the setter with the string value.
fn set_optional_str(buf: &[u8], setter: impl FnOnce(&str)) {
    let s = buf_to_str(buf);
    if !s.is_empty() {
        setter(s);
    }
}

fn set_optional_u32(buf: &[u8], field_name: &str, setter: impl FnOnce(u32)) -> Result<(), String> {
    let s = buf_to_str(buf);
    if !s.is_empty() {
        setter(
            s.parse::<u32>()
                .map_err(|_| format!("Invalid {field_name}: {s}"))?,
        );
    }
    Ok(())
}

fn set_optional_f64(buf: &[u8], field_name: &str, setter: impl FnOnce(f64)) -> Result<(), String> {
    let s = buf_to_str(buf);
    if !s.is_empty() {
        setter(
            s.parse::<f64>()
                .map_err(|_| format!("Invalid {field_name}: {s}"))?,
        );
    }
    Ok(())
}

fn parse_qsl_status(buf: &[u8], field_name: &str) -> Result<Option<QslStatus>, String> {
    let s = buf_to_str(buf).trim().to_ascii_uppercase();
    if s.is_empty() {
        return Ok(None);
    }
    let status = match s.as_str() {
        "N" | "NO" => QslStatus::No,
        "Y" | "YES" => QslStatus::Yes,
        "R" | "REQUESTED" => QslStatus::Requested,
        "Q" | "QUEUED" => QslStatus::Queued,
        "I" | "IGNORE" | "IGNORED" => QslStatus::Ignore,
        "UNSPECIFIED" => QslStatus::Unspecified,
        _ => return Err(format!("Invalid {field_name}: {s}")),
    };
    Ok(Some(status))
}

fn parse_optional_bool(buf: &[u8], field_name: &str) -> Result<Option<bool>, String> {
    let s = buf_to_str(buf).trim().to_ascii_uppercase();
    if s.is_empty() {
        return Ok(None);
    }
    match s.as_str() {
        "Y" | "YES" | "TRUE" | "1" => Ok(Some(true)),
        "N" | "NO" | "FALSE" | "0" => Ok(Some(false)),
        _ => Err(format!("Invalid {field_name}: {s}")),
    }
}

fn parse_date(buf: &[u8], field_name: &str) -> Result<Option<prost_types::Timestamp>, String> {
    let s = buf_to_str(buf);
    if s.is_empty() {
        return Ok(None);
    }
    parse_datetime(&format!("{s} 00:00"))
        .map(Some)
        .map_err(|e| format!("Invalid {field_name}: {e}"))
}

fn populate_qsl_fields(req: &QsrLogQsoRequest, qso: &mut QsoRecord) -> Result<(), String> {
    if let Some(status) = parse_qsl_status(&req.qsl_sent_status, "QSL sent status")? {
        qso.qsl_sent_status = status.into();
    }
    if let Some(status) = parse_qsl_status(&req.qsl_rcvd_status, "QSL received status")? {
        qso.qsl_received_status = status.into();
    }
    qso.lotw_sent = parse_optional_bool(&req.lotw_sent, "LoTW sent")?;
    qso.lotw_received = parse_optional_bool(&req.lotw_rcvd, "LoTW received")?;
    qso.eqsl_sent = parse_optional_bool(&req.eqsl_sent, "eQSL sent")?;
    qso.eqsl_received = parse_optional_bool(&req.eqsl_rcvd, "eQSL received")?;
    qso.qsl_sent_date = parse_date(&req.qsl_sent_date, "QSL sent date")?;
    qso.qsl_received_date = parse_date(&req.qsl_rcvd_date, "QSL received date")?;
    set_optional_str(&req.qrz_log_id, |s| qso.qrz_logid = Some(s.to_string()));
    set_optional_str(&req.qrz_book_id, |s| qso.qrz_bookid = Some(s.to_string()));
    Ok(())
}

fn populate_station_snapshot(req: &QsrLogQsoRequest, qso: &mut QsoRecord) -> Result<(), String> {
    let has_snapshot = [
        &req.snapshot_station_callsign[..],
        &req.snapshot_operator_callsign[..],
        &req.snapshot_profile[..],
        &req.snapshot_operator_name[..],
        &req.snapshot_grid[..],
        &req.snapshot_country[..],
        &req.snapshot_state[..],
        &req.snapshot_county[..],
        &req.snapshot_arrl_section[..],
        &req.snapshot_dxcc[..],
        &req.snapshot_cq_zone[..],
        &req.snapshot_itu_zone[..],
        &req.snapshot_latitude[..],
        &req.snapshot_longitude[..],
    ]
    .iter()
    .any(|buf| !buf_to_str(buf).is_empty());
    if !has_snapshot {
        return Ok(());
    }

    let mut snapshot = StationSnapshot {
        station_callsign: buf_to_str(&req.snapshot_station_callsign).to_uppercase(),
        ..Default::default()
    };
    if snapshot.station_callsign.is_empty() {
        snapshot.station_callsign = buf_to_str(&req.station_callsign).to_uppercase();
    }
    set_optional_str(&req.snapshot_operator_callsign, |s| {
        snapshot.operator_callsign = Some(s.to_uppercase());
    });
    set_optional_str(&req.snapshot_profile, |s| {
        snapshot.profile_name = Some(s.to_string());
    });
    set_optional_str(&req.snapshot_operator_name, |s| {
        snapshot.operator_name = Some(s.to_string());
    });
    set_optional_str(&req.snapshot_grid, |s| {
        snapshot.grid = Some(s.to_uppercase());
    });
    set_optional_str(&req.snapshot_country, |s| {
        snapshot.country = Some(s.to_string());
    });
    set_optional_str(&req.snapshot_state, |s| {
        snapshot.state = Some(s.to_string());
    });
    set_optional_str(&req.snapshot_county, |s| {
        snapshot.county = Some(s.to_string());
    });
    set_optional_str(&req.snapshot_arrl_section, |s| {
        snapshot.arrl_section = Some(s.to_uppercase());
    });
    set_optional_u32(&req.snapshot_dxcc, "station DXCC", |v| {
        snapshot.dxcc = Some(v);
    })?;
    set_optional_u32(&req.snapshot_cq_zone, "station CQ zone", |v| {
        snapshot.cq_zone = Some(v);
    })?;
    set_optional_u32(&req.snapshot_itu_zone, "station ITU zone", |v| {
        snapshot.itu_zone = Some(v);
    })?;
    set_optional_f64(&req.snapshot_latitude, "station latitude", |v| {
        snapshot.latitude = Some(v);
    })?;
    set_optional_f64(&req.snapshot_longitude, "station longitude", |v| {
        snapshot.longitude = Some(v);
    })?;
    qso.station_snapshot = Some(snapshot);
    Ok(())
}

fn populate_transcript_and_extra_fields(
    req: &QsrLogQsoRequest,
    qso: &mut QsoRecord,
    skip_extra: bool,
) -> Result<(), String> {
    set_optional_u32(&req.cw_rx_wpm, "CW RX WPM", |v| {
        qso.cw_decode_rx_wpm = Some(v);
    })?;
    set_optional_str(&req.cw_transcript, |s| {
        qso.cw_decode_transcript = Some(s.to_string());
    });
    let extra = if skip_extra {
        ""
    } else {
        buf_to_str(&req.extra_fields)
    };
    for line in extra.lines().map(str::trim).filter(|line| !line.is_empty()) {
        let Some((key, value)) = line.split_once('=') else {
            return Err(format!("Invalid extra ADIF field: {line}"));
        };
        qso.extra_fields
            .insert(key.trim().to_ascii_uppercase(), value.trim().to_string());
    }
    Ok(())
}

/// Build a proto `RstReport` from the FFI `QsrRstReport`.
#[allow(clippy::cast_sign_loss)]
fn build_rst_report(rst: &QsrRstReport) -> RstReport {
    let r = rst.readability as u32;
    let s = rst.strength as u32;
    let t = rst.tone as u32;
    let raw = if t > 0 {
        format!("{r}{s}{t}")
    } else {
        format!("{r}{s}")
    };
    RstReport {
        readability: Some(r),
        strength: Some(s),
        tone: if t > 0 { Some(t) } else { None },
        raw,
    }
}

fn report_from_text(text: &str) -> Option<RstReport> {
    if text.is_empty() {
        return None;
    }
    let mut report = RstReport {
        raw: text.to_owned(),
        ..Default::default()
    };
    let bytes = text.as_bytes();
    if matches!(bytes.len(), 2 | 3) && bytes.iter().all(u8::is_ascii_digit) {
        report.readability = Some(u32::from(bytes[0] - b'0'));
        report.strength = Some(u32::from(bytes[1] - b'0'));
        if bytes.len() == 3 {
            report.tone = Some(u32::from(bytes[2] - b'0'));
        }
    }
    Some(report)
}

fn update_report_from_text(
    text: &str,
    previous: Option<RstReport>,
    changed: bool,
) -> Option<RstReport> {
    if changed {
        report_from_text(text)
    } else {
        previous
    }
}

/// Parse "YYYY-MM-DD HH:MM" or "YYYY-MM-DD HH:MM:SS" into a protobuf Timestamp.
fn parse_datetime(s: &str) -> Result<prost_types::Timestamp, String> {
    let s = s.trim();
    if s.is_empty() {
        return Err("Empty datetime".to_string());
    }

    let mut datetime_parts = s.split_whitespace();
    let date_part = datetime_parts
        .next()
        .ok_or_else(|| format!("Invalid datetime format: {s}"))?;
    let time_part = datetime_parts
        .next()
        .ok_or_else(|| format!("Invalid datetime format: {s}"))?;
    if datetime_parts.next().is_some() {
        return Err(format!("Invalid datetime format: {s}"));
    }

    let date_parts: Vec<&str> = date_part.split('-').collect();
    if date_parts.len() != 3 {
        return Err(format!("Invalid date: {date_part}"));
    }

    let year: i32 = date_parts[0]
        .parse()
        .map_err(|_| format!("Invalid year: {}", date_parts[0]))?;
    let month: u32 = date_parts[1]
        .parse()
        .map_err(|_| format!("Invalid month: {}", date_parts[1]))?;
    let day: u32 = date_parts[2]
        .parse()
        .map_err(|_| format!("Invalid day: {}", date_parts[2]))?;

    if !(1..=12).contains(&month) {
        return Err(format!("Month out of range: {month}"));
    }
    let max_day = days_in_month(year, month);
    if !(1..=max_day).contains(&day) {
        return Err(format!("Day out of range: {day}"));
    }

    let time_parts: Vec<&str> = time_part.split(':').collect();
    if !(time_parts.len() == 2 || time_parts.len() == 3) {
        return Err(format!("Invalid time: {time_part}"));
    }

    let hour: u32 = time_parts[0]
        .parse()
        .map_err(|_| format!("Invalid hour: {}", time_parts[0]))?;
    let minute: u32 = time_parts[1]
        .parse()
        .map_err(|_| format!("Invalid minute: {}", time_parts[1]))?;
    let second: u32 = if time_parts.len() > 2 {
        time_parts[2]
            .parse()
            .map_err(|_| format!("Invalid second: {}", time_parts[2]))?
    } else {
        0
    };
    if hour > 23 {
        return Err(format!("Hour out of range: {hour}"));
    }
    if minute > 59 {
        return Err(format!("Minute out of range: {minute}"));
    }
    if second > 59 {
        return Err(format!("Second out of range: {second}"));
    }

    // Calculate Unix timestamp from components (UTC)
    #[allow(clippy::cast_possible_wrap)]
    let days = days_from_civil(year, month, day);
    #[allow(clippy::cast_possible_wrap)]
    let secs = i64::from(days) * 86400
        + i64::from(hour) * 3600
        + i64::from(minute) * 60
        + i64::from(second);

    Ok(prost_types::Timestamp {
        seconds: secs,
        nanos: 0,
    })
}

/// Days from civil date (Chrono-free algorithm from Howard Hinnant).
#[allow(clippy::cast_possible_wrap, clippy::cast_sign_loss)]
fn days_from_civil(year: i32, month: u32, day: u32) -> i32 {
    let y = if month <= 2 { year - 1 } else { year };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = (y - era * 400) as u32;
    let m = month;
    let doy = if m > 2 {
        (153 * (m - 3) + 2) / 5 + day - 1
    } else {
        (153 * (m + 9) + 2) / 5 + day - 1
    };
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe as i32 - 719_468
}

fn is_leap_year(year: i32) -> bool {
    (year % 4 == 0 && year % 100 != 0) || (year % 400 == 0)
}

fn days_in_month(year: i32, month: u32) -> u32 {
    match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 => {
            if is_leap_year(year) {
                29
            } else {
                28
            }
        }
        _ => 0,
    }
}

/// Convert a proto `QsoRecord` to a `QsrQsoSummary`.
fn qso_to_summary(qso: &QsoRecord) -> QsrQsoSummary {
    let mut s = QsrQsoSummary {
        utc: [0; 24],
        callsign: [0; 16],
        band: [0; 8],
        mode: [0; 8],
        rst_sent: [0; 8],
        rst_rcvd: [0; 8],
        country: [0; 32],
        grid: [0; 8],
        local_id: [0; 64],
    };

    // Format UTC time as HH:MM
    if let Some(ts) = &qso.utc_timestamp {
        let total_secs = ts.seconds;
        let day_secs = total_secs.rem_euclid(86400);
        let h = day_secs / 3600;
        let m = (day_secs % 3600) / 60;
        let utc_str = format!("{h:02}:{m:02}");
        str_to_buf(&utc_str, &mut s.utc);
    }

    str_to_buf(&qso.worked_callsign, &mut s.callsign);

    let band = Band::try_from(qso.band).unwrap_or(Band::Unspecified);
    if let Some(band_str) = band_to_adif(band) {
        str_to_buf(band_str, &mut s.band);
    }

    let mode = Mode::try_from(qso.mode).unwrap_or(Mode::Unspecified);
    if let Some(mode_str) = mode_to_adif(mode) {
        str_to_buf(mode_str, &mut s.mode);
    }

    // RST sent
    if let Some(rst) = &qso.rst_sent {
        let rst_str = format_rst(rst);
        str_to_buf(&rst_str, &mut s.rst_sent);
    }

    // RST received
    if let Some(rst) = &qso.rst_received {
        let rst_str = format_rst(rst);
        str_to_buf(&rst_str, &mut s.rst_rcvd);
    }

    if let Some(country) = &qso.worked_country {
        str_to_buf(country, &mut s.country);
    }

    if let Some(grid) = &qso.worked_grid {
        str_to_buf(grid, &mut s.grid);
    }

    str_to_buf(&qso.local_id, &mut s.local_id);

    s
}

/// Format an RST report as a string like "59" or "599".
fn format_rst(rst: &RstReport) -> String {
    if !rst.raw.is_empty() {
        return rst.raw.clone();
    }
    let r = rst.readability.unwrap_or(0);
    let s = rst.strength.unwrap_or(0);
    match rst.tone {
        Some(t) if t > 0 => format!("{r}{s}{t}"),
        _ => format!("{r}{s}"),
    }
}

fn timestamp_date(ts: &prost_types::Timestamp) -> String {
    let (y, m, d, _, _) = timestamp_parts(ts);
    format!("{y:04}-{m:02}-{d:02}")
}

fn timestamp_datetime(ts: &prost_types::Timestamp) -> String {
    let (y, m, d, h, min) = timestamp_parts(ts);
    format!("{y:04}-{m:02}-{d:02} {h:02}:{min:02}")
}

fn timestamp_parts(ts: &prost_types::Timestamp) -> (i64, i64, i64, i64, i64) {
    let total_secs = ts.seconds;
    let days = (total_secs / 86400) + 719_468;
    let era = if days >= 0 { days } else { days - 146_096 } / 146_097;
    let doe = days - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = if m <= 2 { y + 1 } else { y };
    let day_secs = total_secs.rem_euclid(86400);
    let h = day_secs / 3600;
    let min = (day_secs % 3600) / 60;
    (y, m, d, h, min)
}

fn qsl_status_text(status: i32) -> &'static str {
    match QslStatus::try_from(status).unwrap_or(QslStatus::Unspecified) {
        QslStatus::No => "N",
        QslStatus::Yes => "Y",
        QslStatus::Requested => "R",
        QslStatus::Queued => "Q",
        QslStatus::Ignore => "I",
        QslStatus::Unspecified => "",
    }
}

fn optional_bool_text(value: Option<bool>) -> &'static str {
    match value {
        Some(true) => "Y",
        Some(false) => "N",
        None => "",
    }
}

fn sync_status_text(status: i32) -> &'static str {
    match SyncStatus::try_from(status).unwrap_or(SyncStatus::LocalOnly) {
        SyncStatus::LocalOnly => "LocalOnly",
        SyncStatus::Synced => "Synced",
        SyncStatus::Modified => "Modified",
        SyncStatus::Conflict => "Conflict",
    }
}

fn populate_confirmation_detail(qso: &QsoRecord, out: &mut QsrQsoDetail) {
    str_to_buf(
        qsl_status_text(qso.qsl_sent_status),
        &mut out.qsl_sent_status,
    );
    str_to_buf(
        qsl_status_text(qso.qsl_received_status),
        &mut out.qsl_rcvd_status,
    );
    str_to_buf(optional_bool_text(qso.lotw_sent), &mut out.lotw_sent);
    str_to_buf(optional_bool_text(qso.lotw_received), &mut out.lotw_rcvd);
    str_to_buf(optional_bool_text(qso.eqsl_sent), &mut out.eqsl_sent);
    str_to_buf(optional_bool_text(qso.eqsl_received), &mut out.eqsl_rcvd);
    if let Some(ts) = &qso.qsl_sent_date {
        str_to_buf(&timestamp_date(ts), &mut out.qsl_sent_date);
    }
    if let Some(ts) = &qso.qsl_received_date {
        str_to_buf(&timestamp_date(ts), &mut out.qsl_rcvd_date);
    }
    if let Some(v) = &qso.qrz_logid {
        str_to_buf(v, &mut out.qrz_log_id);
    }
    if let Some(v) = &qso.qrz_bookid {
        str_to_buf(v, &mut out.qrz_book_id);
    }
}

fn populate_station_snapshot_detail(qso: &QsoRecord, out: &mut QsrQsoDetail) {
    let Some(snapshot) = &qso.station_snapshot else {
        return;
    };
    str_to_buf(
        &snapshot.station_callsign,
        &mut out.snapshot_station_callsign,
    );
    if let Some(v) = &snapshot.operator_callsign {
        str_to_buf(v, &mut out.snapshot_operator_callsign);
    }
    if let Some(v) = &snapshot.profile_name {
        str_to_buf(v, &mut out.snapshot_profile);
    }
    if let Some(v) = &snapshot.operator_name {
        str_to_buf(v, &mut out.snapshot_operator_name);
    }
    if let Some(v) = &snapshot.grid {
        str_to_buf(v, &mut out.snapshot_grid);
    }
    if let Some(v) = &snapshot.country {
        str_to_buf(v, &mut out.snapshot_country);
    }
    if let Some(v) = &snapshot.state {
        str_to_buf(v, &mut out.snapshot_state);
    }
    if let Some(v) = &snapshot.county {
        str_to_buf(v, &mut out.snapshot_county);
    }
    if let Some(v) = &snapshot.arrl_section {
        str_to_buf(v, &mut out.snapshot_arrl_section);
    }
    if let Some(v) = snapshot.dxcc {
        str_to_buf(&v.to_string(), &mut out.snapshot_dxcc);
    }
    if let Some(v) = snapshot.cq_zone {
        str_to_buf(&v.to_string(), &mut out.snapshot_cq_zone);
    }
    if let Some(v) = snapshot.itu_zone {
        str_to_buf(&v.to_string(), &mut out.snapshot_itu_zone);
    }
    if let Some(v) = snapshot.latitude {
        str_to_buf(&v.to_string(), &mut out.snapshot_latitude);
    }
    if let Some(v) = snapshot.longitude {
        str_to_buf(&v.to_string(), &mut out.snapshot_longitude);
    }
}

fn populate_transcript_metadata_detail(qso: &QsoRecord, out: &mut QsrQsoDetail) {
    if let Some(v) = qso.cw_decode_rx_wpm {
        str_to_buf(&v.to_string(), &mut out.cw_rx_wpm);
    }
    if let Some(v) = &qso.cw_decode_transcript {
        str_to_buf(v, &mut out.cw_transcript);
    }
    str_to_buf(sync_status_text(qso.sync_status), &mut out.sync_status);
    if let Some(ts) = &qso.created_at {
        str_to_buf(&timestamp_datetime(ts), &mut out.created_at);
    }
    if let Some(ts) = &qso.updated_at {
        str_to_buf(&timestamp_datetime(ts), &mut out.updated_at);
    }
    if !qso.extra_fields.is_empty() {
        let mut text = String::new();
        let mut entries: Vec<_> = qso.extra_fields.iter().collect();
        entries.sort_by(|(left, _), (right, _)| left.cmp(right));
        for (key, value) in entries {
            let _ = writeln!(&mut text, "{key}={value}");
        }
        str_to_buf(&text, &mut out.extra_fields);
    }
}

fn populate_qso_optional_fields(qso: &QsoRecord, out: &mut QsrQsoDetail) {
    if let Some(v) = &qso.comment {
        str_to_buf(v, &mut out.comment);
    }
    if let Some(v) = &qso.notes {
        str_to_buf(v, &mut out.notes);
    }
    if let Some(v) = &qso.worked_operator_name {
        str_to_buf(v, &mut out.worked_name);
    }
    if let Some(v) = &qso.worked_operator_callsign {
        str_to_buf(v, &mut out.worked_operator_callsign);
    }
    if let Some(v) = &qso.worked_grid {
        str_to_buf(v, &mut out.worked_grid);
    }
    if let Some(v) = &qso.worked_country {
        str_to_buf(v, &mut out.worked_country);
    }
    if let Some(v) = qso.worked_dxcc {
        str_to_buf(&v.to_string(), &mut out.worked_dxcc);
    }
    if let Some(v) = qso.worked_cq_zone {
        str_to_buf(&v.to_string(), &mut out.worked_cq_zone);
    }
    if let Some(v) = qso.worked_itu_zone {
        str_to_buf(&v.to_string(), &mut out.worked_itu_zone);
    }
    if let Some(v) = &qso.worked_continent {
        str_to_buf(v, &mut out.worked_continent);
    }
    if let Some(v) = &qso.tx_power {
        str_to_buf(v, &mut out.tx_power);
    }
    if let Some(v) = &qso.submode {
        str_to_buf(v, &mut out.submode);
    }
    if let Some(v) = &qso.contest_id {
        str_to_buf(v, &mut out.contest_id);
    }
    if let Some(v) = &qso.serial_sent {
        str_to_buf(v, &mut out.serial_sent);
    }
    if let Some(v) = &qso.serial_received {
        str_to_buf(v, &mut out.serial_rcvd);
    }
    if let Some(v) = &qso.exchange_sent {
        str_to_buf(v, &mut out.exchange_sent);
    }
    if let Some(v) = &qso.exchange_received {
        str_to_buf(v, &mut out.exchange_rcvd);
    }
    if let Some(v) = &qso.prop_mode {
        str_to_buf(v, &mut out.prop_mode);
    }
    if let Some(v) = &qso.sat_name {
        str_to_buf(v, &mut out.sat_name);
    }
    if let Some(v) = &qso.sat_mode {
        str_to_buf(v, &mut out.sat_mode);
    }
    if let Some(v) = &qso.worked_iota {
        str_to_buf(v, &mut out.iota);
    }
    if let Some(v) = &qso.worked_arrl_section {
        str_to_buf(v, &mut out.arrl_section);
    }
    if let Some(v) = &qso.worked_state {
        str_to_buf(v, &mut out.worked_state);
    }
    if let Some(v) = &qso.worked_county {
        str_to_buf(v, &mut out.worked_county);
    }
    if let Some(v) = &qso.skcc {
        str_to_buf(v, &mut out.skcc);
    }
    populate_confirmation_detail(qso, out);
    populate_station_snapshot_detail(qso, out);
    populate_transcript_metadata_detail(qso, out);
}

/// Populate a `QsrQsoDetail` from a proto `QsoRecord`.
pub(crate) fn populate_qso_detail(qso: &QsoRecord, out: &mut QsrQsoDetail) {
    *out = QsrQsoDetail::default();

    str_to_buf(&qso.worked_callsign, &mut out.callsign);
    str_to_buf(&qso.station_callsign, &mut out.station_callsign);
    str_to_buf(&qso.local_id, &mut out.local_id);

    let band = Band::try_from(qso.band).unwrap_or(Band::Unspecified);
    if let Some(band_str) = band_to_adif(band) {
        str_to_buf(band_str, &mut out.band);
    }

    let mode = Mode::try_from(qso.mode).unwrap_or(Mode::Unspecified);
    if let Some(mode_str) = mode_to_adif(mode) {
        str_to_buf(mode_str, &mut out.mode);
    }

    // Date and time from timestamp
    if let Some(ts) = &qso.utc_timestamp {
        let total_secs = ts.seconds;
        let days = (total_secs / 86400) + 719_468;
        let era = if days >= 0 { days } else { days - 146_096 } / 146_097;
        let doe = days - era * 146_097;
        let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
        let y = yoe + era * 400;
        let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
        let mp = (5 * doy + 2) / 153;
        let d = doy - (153 * mp + 2) / 5 + 1;
        let m = if mp < 10 { mp + 3 } else { mp - 9 };
        let y = if m <= 2 { y + 1 } else { y };

        let date_str = format!("{y:04}-{m:02}-{d:02}");
        str_to_buf(&date_str, &mut out.date);

        let day_secs = total_secs.rem_euclid(86400);
        let h = day_secs / 3600;
        let min = (day_secs % 3600) / 60;
        let time_str = format!("{h:02}:{min:02}");
        str_to_buf(&time_str, &mut out.time);
    }

    if let Some(hz) = transmit_hz(qso) {
        if hz > 0 {
            let freq_str = format_freq_mhz(hz);
            str_to_buf(&freq_str, &mut out.freq_mhz);
        }
    }

    // RST
    if let Some(rst) = &qso.rst_sent {
        str_to_buf(&format_rst(rst), &mut out.rst_sent);
    }
    if let Some(rst) = &qso.rst_received {
        str_to_buf(&format_rst(rst), &mut out.rst_rcvd);
    }

    // Optional string fields
    populate_qso_optional_fields(qso, out);

    // Time off
    if let Some(ts) = &qso.utc_end_timestamp {
        let day_secs = ts.seconds.rem_euclid(86400);
        let h = day_secs / 3600;
        let min = (day_secs % 3600) / 60;
        let time_off_str = format!("{h:02}:{min:02}");
        str_to_buf(&time_off_str, &mut out.time_off);
    }
}

/// Populate a `QsrLookupResult` from a proto `LookupResult`.
fn populate_lookup_result(
    callsign: &str,
    result: &qsoripper_core::proto::qsoripper::domain::LookupResult,
    out: &mut QsrLookupResult,
) {
    use qsoripper_core::proto::qsoripper::domain::LookupState;

    *out = QsrLookupResult {
        has_data: 0,
        not_found: 0,
        error_msg: [0; 128],
        name: [0; 64],
        qth: [0; 64],
        grid: [0; 16],
        country: [0; 64],
        cq_zone: 0,
    };

    if !qsoripper_core::domain::lookup::matches_lookup_query(result, callsign) {
        str_to_buf("Lookup error", &mut out.error_msg);
        return;
    }
    match result.state() {
        LookupState::NotFound => {
            out.not_found = 1;
            return;
        }
        LookupState::Found if result.record.is_some() => {}
        _ => {
            str_to_buf("Lookup error", &mut out.error_msg);
            return;
        }
    }

    if let Some(record) = &result.record {
        out.has_data = 1;

        // Prefer formatted_name, fallback to first_name
        if let Some(name) = &record.formatted_name {
            str_to_buf(name, &mut out.name);
        } else if !record.first_name.is_empty() {
            str_to_buf(&record.first_name, &mut out.name);
        }

        // QTH: prefer addr2, fallback to state
        if let Some(addr2) = &record.addr2 {
            str_to_buf(addr2, &mut out.qth);
        }

        if let Some(grid) = &record.grid_square {
            str_to_buf(grid, &mut out.grid);
        }

        if let Some(country) = &record.country {
            str_to_buf(country, &mut out.country);
        }

        #[allow(clippy::cast_possible_wrap)]
        if let Some(cq) = record.cq_zone {
            out.cq_zone = cq as i32;
        }
    }
}

/// Populate a `QsrRigStatus` from a proto `RigSnapshot`.
fn populate_rig_status(
    snapshot: &qsoripper_core::proto::qsoripper::domain::RigSnapshot,
    out: &mut QsrRigStatus,
) {
    *out = QsrRigStatus {
        connected: 0,
        freq_display: [0; 32],
        freq_mhz: [0; 16],
        band: [0; 8],
        mode: [0; 16],
    };

    if snapshot.status() != RigConnectionStatus::Connected {
        return;
    }

    out.connected = 1;

    if snapshot.frequency_hz > 0 {
        let display = format_freq_radio_style(snapshot.frequency_hz);
        let mhz_str = format_freq_mhz(snapshot.frequency_hz);
        str_to_buf(&display, &mut out.freq_display);
        str_to_buf(&mhz_str, &mut out.freq_mhz);
    }

    let band_enum = Band::try_from(snapshot.band).unwrap_or(Band::Unspecified);
    if let Some(band_str) = band_to_adif(band_enum) {
        str_to_buf(band_str, &mut out.band);
    }

    let mode_enum = Mode::try_from(snapshot.mode).unwrap_or(Mode::Unspecified);
    if let Some(mode_str) = mode_to_adif(mode_enum) {
        str_to_buf(mode_str, &mut out.mode);
    }
}

#[cfg(test)]
#[allow(clippy::expect_used, clippy::unwrap_used)]
mod tests {
    #[test]
    fn last_error_is_isolated_between_threads() {
        let ready = std::sync::Arc::new(std::sync::Barrier::new(2));
        let other_ready = ready.clone();
        let thread = std::thread::spawn(move || {
            super::set_error("first thread error");
            other_ready.wait();
            other_ready.wait();
            unsafe { std::ffi::CStr::from_ptr(super::last_error_cstr()) }
                .to_string_lossy()
                .into_owned()
        });
        ready.wait();
        super::set_error("second thread error");
        ready.wait();
        assert_eq!(thread.join().unwrap(), "first thread error");
        let second =
            unsafe { std::ffi::CStr::from_ptr(super::last_error_cstr()) }.to_string_lossy();
        assert_eq!(second, "second thread error");
    }

    use super::{
        apply_exact_frequency, apply_ffi_edit, buf_to_str, build_qso_record,
        build_qso_record_inner, build_qso_update, build_qso_update_with_frequency, format_freq_mhz,
        format_freq_radio_style, parse_datetime, qso_to_summary,
    };
    use crate::types::{str_to_buf, QsrLogQsoRequest, QsrRstReport};
    use qsoripper_core::proto::qsoripper::domain::{
        Band, Mode, QslStatus, QsoCompletion, QsoRecord, StationSnapshot,
    };

    fn disconnected_test_client() -> super::QsrClient {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let channel = {
            let _guard = runtime.enter();
            tonic::transport::Endpoint::from_static("http://127.0.0.1:1").connect_lazy()
        };
        super::QsrClient {
            runtime,
            logbook: super::LogbookServiceClient::new(channel.clone()),
            lookup: super::LookupServiceClient::new(channel.clone()),
            rig: super::RigControlServiceClient::new(channel.clone()),
            weather: super::SpaceWeatherServiceClient::new(channel),
        }
    }

    #[test]
    fn frequency_exports_reject_null_arguments_before_using_the_client() {
        let mut client = disconnected_test_client();
        // SAFETY: These C ABI records contain only integer values and byte arrays.
        let request: crate::types::QsrUpdateQsoRequest = unsafe { std::mem::zeroed() };
        let mut result = crate::types::QsrLogQsoResult { local_id: [42; 64] };
        let empty = std::ffi::CString::new("").unwrap();

        // SAFETY: Non-null pointers refer to live ABI objects and C strings.
        unsafe {
            assert_eq!(
                -1,
                crate::qsr_log_qso_hz(
                    std::ptr::null_mut(),
                    &raw const request.qso,
                    &raw mut result,
                    0
                )
            );
            assert_eq!(
                -1,
                crate::qsr_log_qso_hz(&raw mut client, std::ptr::null(), &raw mut result, 0)
            );
            assert_eq!(
                -1,
                crate::qsr_log_qso_hz(
                    &raw mut client,
                    &raw const request.qso,
                    std::ptr::null_mut(),
                    0
                )
            );
            assert_eq!(
                -1,
                crate::qsr_update_qso_hz(std::ptr::null_mut(), &raw const request, 0)
            );
            assert_eq!(
                -1,
                crate::qsr_update_qso_hz(&raw mut client, std::ptr::null(), 0)
            );
            assert_eq!(
                -1,
                crate::qsr_log_qso_hz_reports(
                    std::ptr::null_mut(),
                    &raw const request.qso,
                    &raw mut result,
                    0,
                    empty.as_ptr(),
                    empty.as_ptr()
                )
            );
            assert_eq!(
                -1,
                crate::qsr_log_qso_hz_reports(
                    &raw mut client,
                    std::ptr::null(),
                    &raw mut result,
                    0,
                    empty.as_ptr(),
                    empty.as_ptr()
                )
            );
            assert_eq!(
                -1,
                crate::qsr_log_qso_hz_reports(
                    &raw mut client,
                    &raw const request.qso,
                    std::ptr::null_mut(),
                    0,
                    empty.as_ptr(),
                    empty.as_ptr()
                )
            );
            assert_eq!(
                -1,
                crate::qsr_update_qso_hz_reports(
                    std::ptr::null_mut(),
                    &raw const request,
                    0,
                    empty.as_ptr(),
                    empty.as_ptr(),
                    0
                )
            );
            assert_eq!(
                -1,
                crate::qsr_update_qso_hz_reports(
                    &raw mut client,
                    std::ptr::null(),
                    0,
                    empty.as_ptr(),
                    empty.as_ptr(),
                    0
                )
            );
        }
        assert_eq!(result.local_id, [42; 64]);
    }

    #[test]
    fn report_exports_reject_invalid_input_without_sending_a_request() {
        let mut client = disconnected_test_client();
        // SAFETY: This C ABI record contains only integer values and byte arrays.
        let request: crate::types::QsrUpdateQsoRequest = unsafe { std::mem::zeroed() };
        let mut result = crate::types::QsrLogQsoResult { local_id: [42; 64] };
        let empty = std::ffi::CString::new("").unwrap();
        let invalid_utf8 = [0xff_u8, 0];
        let too_long = std::ffi::CString::new("x".repeat(256)).unwrap();
        let cases = [
            (
                std::ptr::null(),
                empty.as_ptr(),
                "Report pointers must not be null",
            ),
            (
                empty.as_ptr(),
                std::ptr::null(),
                "Report pointers must not be null",
            ),
            (
                invalid_utf8.as_ptr().cast(),
                empty.as_ptr(),
                "Reports must be UTF-8",
            ),
            (
                empty.as_ptr(),
                invalid_utf8.as_ptr().cast(),
                "Reports must be UTF-8",
            ),
            (too_long.as_ptr(), empty.as_ptr(), "Report text is too long"),
            (empty.as_ptr(), too_long.as_ptr(), "Report text is too long"),
        ];
        for (sent, received, expected) in cases {
            // SAFETY: Non-null pointers refer to live ABI objects and terminated byte strings.
            unsafe {
                assert_eq!(
                    -1,
                    crate::qsr_log_qso_hz_reports(
                        &raw mut client,
                        &raw const request.qso,
                        &raw mut result,
                        0,
                        sent,
                        received
                    )
                );
                assert_eq!(
                    std::ffi::CStr::from_ptr(crate::qsr_last_error())
                        .to_str()
                        .unwrap(),
                    expected
                );
                assert_eq!(
                    -1,
                    crate::qsr_update_qso_hz_reports(
                        &raw mut client,
                        &raw const request,
                        0,
                        sent,
                        received,
                        3
                    )
                );
                assert_eq!(
                    std::ffi::CStr::from_ptr(crate::qsr_last_error())
                        .to_str()
                        .unwrap(),
                    expected
                );
            }
        }
        // SAFETY: All pointers refer to live ABI objects and terminated UTF-8 strings.
        unsafe {
            assert_eq!(
                -1,
                crate::qsr_update_qso_hz_reports(
                    &raw mut client,
                    &raw const request,
                    0,
                    empty.as_ptr(),
                    empty.as_ptr(),
                    4
                )
            );
            assert_eq!(
                std::ffi::CStr::from_ptr(crate::qsr_last_error())
                    .to_str()
                    .unwrap(),
                "Unknown report change flags"
            );
        }
        assert_eq!(result.local_id, [42; 64]);
    }

    #[test]
    fn ffi_edit_preserves_fields_not_exposed_by_the_abi() {
        let mut existing = QsoRecord {
            local_id: "ffi-edit".into(),
            notes: Some("clear me".into()),
            worked_latitude: Some(47.61),
            worked_longitude: Some(-122.33),
            worked_altitude_meters: Some(120.0),
            worked_gridsquare_ext: Some("AB".into()),
            frequency_rx_hz: Some(14_076_000),
            owner_callsign: Some("K7OWNER".into()),
            qso_complete: QsoCompletion::Yes as i32,
            ..Default::default()
        };
        existing.band_rx = qsoripper_core::proto::qsoripper::domain::Band::Band20m as i32;
        let edited = QsoRecord {
            comment: Some("updated through FFI".into()),
            notes: None,
            ..Default::default()
        };

        let merged = apply_ffi_edit(existing, edited);

        assert_eq!(merged.comment.as_deref(), Some("updated through FFI"));
        assert!(merged.notes.is_none());
        assert_eq!(merged.worked_latitude, Some(47.61));
        assert_eq!(merged.worked_longitude, Some(-122.33));
        assert_eq!(merged.worked_altitude_meters, Some(120.0));
        assert_eq!(merged.worked_gridsquare_ext.as_deref(), Some("AB"));
        assert_eq!(merged.frequency_rx_hz, Some(14_076_000));
        assert_eq!(merged.owner_callsign.as_deref(), Some("K7OWNER"));
        assert_eq!(merged.qso_complete, QsoCompletion::Yes as i32);
    }

    fn baseline_request() -> QsrLogQsoRequest {
        let mut req: QsrLogQsoRequest = unsafe { std::mem::zeroed() };
        str_to_buf("W1AW", &mut req.callsign);
        str_to_buf("K7TST", &mut req.station_callsign);
        str_to_buf("20M", &mut req.band);
        str_to_buf("SSB", &mut req.mode);
        str_to_buf("2025-01-15 14:30", &mut req.datetime);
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
        req
    }

    #[test]
    fn comment_edits_preserve_all_stored_bands_and_modes() {
        let mut source = build_qso_record(&baseline_request()).unwrap();
        for value in 1..=i32::from(Mode::Wspr) {
            let mode = Mode::try_from(value).unwrap();
            source.mode = mode.into();
            source.submode = (mode == Mode::Mfsk).then(|| "FT4".into());
            let mut detail = crate::types::QsrQsoDetail::default();
            super::populate_qso_detail(&source, &mut detail);
            let mut req = baseline_request();
            req.mode = detail.mode;
            req.submode = detail.submode;
            str_to_buf("new comment", &mut req.comment);
            let updated = build_qso_update(&req, source.clone()).unwrap();
            assert_eq!(updated.mode, source.mode);
            assert_eq!(updated.submode, source.submode);
            assert_eq!(updated.comment.as_deref(), Some("new comment"));
        }

        source.mode = Mode::Ssb.into();
        for value in 1..=i32::from(Band::Submm) {
            source.band = Band::try_from(value).unwrap().into();
            let mut detail = crate::types::QsrQsoDetail::default();
            super::populate_qso_detail(&source, &mut detail);
            let mut req = baseline_request();
            req.band = detail.band;
            str_to_buf("new comment", &mut req.comment);
            let updated = build_qso_update(&req, source.clone()).unwrap();
            assert_eq!(updated.band, source.band);
        }
    }

    #[test]
    fn changing_mode_clears_only_the_previous_submode() {
        let mut existing = build_qso_record(&baseline_request()).unwrap();
        existing.mode = Mode::Mfsk.into();
        existing.submode = Some("FT4".into());
        let mut req = baseline_request();
        str_to_buf("FT4", &mut req.submode);
        let updated = build_qso_update(&req, existing.clone()).unwrap();
        assert_eq!(updated.mode, i32::from(Mode::Ssb));
        assert_eq!(updated.submode, None);
        str_to_buf("USB", &mut req.submode);
        let updated = build_qso_update(&req, existing).unwrap();
        assert_eq!(updated.submode.as_deref(), Some("USB"));
    }

    #[test]
    fn mismatched_lookup_clears_previous_ffi_values() {
        use qsoripper_core::proto::qsoripper::domain::{CallsignRecord, LookupResult, LookupState};
        let result = LookupResult {
            state: LookupState::Found as i32,
            queried_callsign: "W1AW".into(),
            record: Some(CallsignRecord {
                callsign: "W1AW".into(),
                grid_square: Some("FN31".into()),
                ..Default::default()
            }),
            ..Default::default()
        };
        // SAFETY: The ABI record contains only integers and byte arrays.
        let mut output: crate::types::QsrLookupResult = unsafe { std::mem::zeroed() };
        super::populate_lookup_result("W1AW", &result, &mut output);
        assert_eq!(output.has_data, 1);
        super::populate_lookup_result("K1OTHER", &result, &mut output);
        assert_eq!(output.has_data, 0);
        assert!(buf_to_str(&output.grid).is_empty());
        assert!(!buf_to_str(&output.error_msg).is_empty());
    }

    #[test]
    fn invalid_structured_report_does_not_reach_the_engine() {
        let mut req = baseline_request();
        req.rst_sent.readability = 9;
        let error = build_qso_record(&req).unwrap_err();
        assert!(error.contains("rst_sent.readability"));
        let client = disconnected_test_client();
        let mut result = crate::types::QsrLogQsoResult { local_id: [42; 64] };
        assert_eq!(
            client.log_qso_with_reports(&req, &mut result, None, Some(("-10", "590"))),
            -1
        );
        // SAFETY: The error string stays valid until the next FFI call on this thread.
        let error = unsafe { std::ffi::CStr::from_ptr(crate::qsr_last_error()) }
            .to_str()
            .unwrap();
        assert!(error.contains("rst_received.tone"), "{error}");
        assert_eq!(result.local_id, [42; 64]);
    }

    #[test]
    fn wrong_band_is_rejected_before_ffi_create_or_update() {
        let mut req = baseline_request();
        req.freq_khz = 7_100;
        assert!(build_qso_record(&req).unwrap_err().contains("band"));
        let legacy = QsoRecord {
            band: Band::Band20m as i32,
            frequency_hz: Some(7_100_000),
            ..Default::default()
        };
        assert!(build_qso_update_with_frequency(&req, legacy.clone(), Some(7_100_000)).is_ok());
        assert!(
            build_qso_update_with_frequency(&req, legacy, Some(7_100_123))
                .unwrap_err()
                .contains("band")
        );
    }

    #[test]
    fn win32_time_only_end_rolls_over_at_midnight() {
        let mut req = baseline_request();
        str_to_buf("2025-01-15 23:59", &mut req.datetime);
        str_to_buf("2025-01-15 00:01", &mut req.time_off);
        let next_day = Some(parse_datetime("2025-01-16 00:01").unwrap());
        assert_eq!(build_qso_record(&req).unwrap().utc_end_timestamp, next_day);
        assert_eq!(
            build_qso_update_with_frequency(&req, QsoRecord::default(), None)
                .unwrap()
                .utc_end_timestamp,
            next_day
        );
        str_to_buf("2025-01-14 00:01", &mut req.time_off);
        assert!(build_qso_record(&req).is_err());
    }

    #[test]
    fn unchanged_ffi_edit_preserves_original_precision_and_end_date() {
        let mut req = baseline_request();
        str_to_buf("2025-01-15 23:59", &mut req.datetime);
        str_to_buf("2025-01-15 00:01", &mut req.time_off);
        req.freq_khz = 14_225;
        let mut start = parse_datetime("2025-01-15 23:59").unwrap();
        start.seconds += 37;
        start.nanos = 123_000_000;
        let mut end = parse_datetime("2025-01-16 00:01").unwrap();
        end.seconds += 42;
        let existing = QsoRecord {
            utc_timestamp: Some(start),
            utc_end_timestamp: Some(end),
            frequency_hz: Some(14_225_150),
            ..Default::default()
        };
        let updated = build_qso_update(&req, existing).unwrap();
        assert_eq!(updated.utc_timestamp, Some(start));
        assert_eq!(updated.utc_end_timestamp, Some(end));
        assert_eq!(updated.frequency_hz, Some(14_225_150));
    }

    #[test]
    fn exact_frequency_updates_and_clears_without_rounding() {
        let mut req = baseline_request();
        req.freq_khz = 14_225;
        let existing = QsoRecord {
            frequency_hz: Some(14_225_150),
            ..Default::default()
        };
        let changed =
            build_qso_update_with_frequency(&req, existing.clone(), Some(14_225_400)).unwrap();
        assert_eq!(changed.frequency_hz, Some(14_225_400));
        let unchanged =
            build_qso_update_with_frequency(&req, existing.clone(), Some(14_225_150)).unwrap();
        assert_eq!(unchanged.frequency_hz, Some(14_225_150));
        let cleared = build_qso_update_with_frequency(&req, existing, Some(0)).unwrap();
        assert_eq!(cleared.frequency_hz, None);
        #[allow(deprecated)]
        {
            assert_eq!(cleared.frequency_khz, None);
        }
        let mut created = build_qso_record(&req).unwrap();
        apply_exact_frequency(&mut created, 14_074_123);
        assert_eq!(created.frequency_hz, Some(14_074_123));

        req.freq_khz = u64::MAX;
        let unchanged = build_qso_update_with_frequency(
            &req,
            QsoRecord {
                frequency_hz: Some(14_225_150),
                ..Default::default()
            },
            Some(14_225_150),
        )
        .unwrap();
        assert_eq!(unchanged.frequency_hz, Some(14_225_150));
        let cleared = build_qso_update_with_frequency(&req, QsoRecord::default(), Some(0)).unwrap();
        assert_eq!(cleared.frequency_hz, None);
        #[allow(deprecated)]
        {
            assert_eq!(cleared.frequency_khz, None);
        }
        let created = build_qso_record_inner(&req, false, Some(14_074_123), None).unwrap();
        assert_eq!(created.frequency_hz, Some(14_074_123));
        assert!(build_qso_record(&req).is_err());
    }

    #[test]
    fn unchanged_multiline_extra_fields_survive_ffi_edit() {
        let mut req = baseline_request();
        str_to_buf("APP_TEST=  hello\nworld  \n", &mut req.extra_fields);
        let mut existing = QsoRecord::default();
        existing
            .extra_fields
            .insert("APP_TEST".into(), "  hello\nworld  ".into());
        let updated = build_qso_update(&req, existing).unwrap();
        assert_eq!(
            updated.extra_fields.get("APP_TEST").unwrap(),
            "  hello\nworld  "
        );
    }

    #[test]
    fn unchanged_ffi_edit_keeps_original_signal_report() {
        let mut req = baseline_request();
        req.rst_sent = QsrRstReport {
            readability: -3,
            strength: 1,
            tone: 0,
        };
        let original = qsoripper_core::proto::qsoripper::domain::RstReport {
            raw: "-10".into(),
            ..Default::default()
        };
        let existing = QsoRecord {
            rst_sent: Some(original.clone()),
            ..Default::default()
        };
        let updated = build_qso_update(&req, existing).unwrap();
        assert_eq!(updated.rst_sent, Some(original));
    }

    #[test]
    fn explicit_end_date_change_is_applied() {
        let mut req = baseline_request();
        str_to_buf("2025-01-17 00:01", &mut req.time_off);
        let existing = QsoRecord {
            utc_timestamp: Some(parse_datetime("2025-01-15 23:59").unwrap()),
            utc_end_timestamp: Some(parse_datetime("2025-01-16 00:01").unwrap()),
            ..Default::default()
        };
        let updated = build_qso_update(&req, existing).unwrap();
        assert_eq!(
            updated.utc_end_timestamp,
            Some(parse_datetime("2025-01-17 00:01").unwrap())
        );
    }

    #[test]
    fn malformed_end_time_is_rejected() {
        let mut req = baseline_request();
        str_to_buf("2025-01-15 25:60", &mut req.time_off);
        assert!(build_qso_record(&req).is_err());
    }

    #[test]
    #[allow(deprecated)]
    fn legacy_frequency_overflow_cannot_hide_hz_or_corrupt_an_edit() {
        let mut qso = build_qso_record(&baseline_request()).unwrap();
        qso.frequency_hz = Some(14_074_123);
        qso.frequency_khz = Some(u64::MAX);
        let mut detail = crate::types::QsrQsoDetail::default();
        super::populate_qso_detail(&qso, &mut detail);
        assert_eq!(buf_to_str(&detail.freq_mhz), "14.074123");
        qso.frequency_hz = None;
        super::populate_qso_detail(&qso, &mut detail);
        assert!(buf_to_str(&detail.freq_mhz).is_empty());
        let saved = build_qso_update_with_frequency(&baseline_request(), qso, Some(0)).unwrap();
        assert_eq!(saved.frequency_khz, Some(u64::MAX));
    }

    #[test]
    fn digital_report_display_uses_raw_value() {
        let report = qsoripper_core::proto::qsoripper::domain::RstReport {
            raw: "-10".into(),
            ..Default::default()
        };
        assert_eq!(super::format_rst(&report), "-10");
        let qso = QsoRecord {
            rst_sent: Some(report),
            ..Default::default()
        };
        let mut detail = crate::types::QsrQsoDetail::default();
        super::populate_qso_detail(&qso, &mut detail);
        assert_eq!(buf_to_str(&detail.rst_sent), "-10");
        assert_eq!(buf_to_str(&qso_to_summary(&qso).rst_sent), "-10");
    }

    #[test]
    fn report_text_supports_raw_and_numeric_values() {
        let raw = super::report_from_text("-12").unwrap();
        assert_eq!(raw.raw, "-12");
        assert_eq!(raw.readability, None);
        assert_eq!(raw.strength, None);
        let numeric = super::report_from_text("590").unwrap();
        assert_eq!(numeric.raw, "590");
        assert_eq!(numeric.readability, Some(5));
        assert_eq!(numeric.strength, Some(9));
        assert_eq!(numeric.tone, Some(0));
        assert_eq!(super::report_from_text(""), None);
    }

    #[test]
    fn report_update_preserves_hidden_data_and_allows_clear() {
        let previous = qsoripper_core::proto::qsoripper::domain::RstReport {
            raw: "599LONGVALUE".into(),
            readability: Some(5),
            strength: Some(9),
            tone: Some(9),
        };
        assert_eq!(
            super::update_report_from_text("599LONG", Some(previous.clone()), false),
            Some(previous.clone())
        );
        assert_eq!(
            super::update_report_from_text("599LONG", Some(previous.clone()), true)
                .unwrap()
                .raw,
            "599LONG"
        );
        assert_eq!(
            super::update_report_from_text("", Some(previous), true),
            None
        );
        assert_eq!(super::update_report_from_text("", None, false), None);
        assert_eq!(
            super::update_report_from_text("-11", None, true)
                .unwrap()
                .raw,
            "-11"
        );
    }

    #[test]
    fn unchanged_truncated_text_and_qsl_dates_are_preserved() {
        let long_text = format!("{}é and the remainder", "x".repeat(254));
        let mut qsl_time = parse_datetime("2025-01-15 14:30").unwrap();
        qsl_time.seconds += 37;
        qsl_time.nanos = 123_000_000;
        let existing = QsoRecord {
            notes: Some(long_text.clone()),
            cw_decode_transcript: Some(long_text.clone()),
            qsl_sent_date: Some(qsl_time),
            qsl_received_date: Some(qsl_time),
            ..Default::default()
        };
        let mut detail = crate::types::QsrQsoDetail::default();
        super::populate_qso_detail(&existing, &mut detail);
        assert_eq!(buf_to_str(&detail.notes), "x".repeat(254));
        let mut req = baseline_request();
        req.notes = detail.notes;
        req.cw_transcript = detail.cw_transcript;
        req.qsl_sent_date = detail.qsl_sent_date;
        req.qsl_rcvd_date = detail.qsl_rcvd_date;
        let updated = build_qso_update(&req, existing).unwrap();
        assert_eq!(updated.notes.as_deref(), Some(long_text.as_str()));
        assert_eq!(
            updated.cw_decode_transcript.as_deref(),
            Some(long_text.as_str())
        );
        assert_eq!(updated.qsl_sent_date, Some(qsl_time));
        assert_eq!(updated.qsl_received_date, Some(qsl_time));
    }

    #[test]
    fn edited_truncated_text_and_qsl_date_are_applied() {
        let mut req = baseline_request();
        str_to_buf("updated", &mut req.notes);
        str_to_buf("new transcript", &mut req.cw_transcript);
        str_to_buf("2025-01-16", &mut req.qsl_sent_date);
        let existing = QsoRecord {
            notes: Some("x".repeat(300)),
            cw_decode_transcript: Some("x".repeat(300)),
            qsl_sent_date: Some(parse_datetime("2025-01-15 14:30").unwrap()),
            ..Default::default()
        };
        let updated = build_qso_update(&req, existing).unwrap();
        assert_eq!(updated.notes.as_deref(), Some("updated"));
        assert_eq!(
            updated.cw_decode_transcript.as_deref(),
            Some("new transcript")
        );
        assert_eq!(
            updated.qsl_sent_date,
            Some(parse_datetime("2025-01-16 00:00").unwrap())
        );
    }

    #[test]
    fn unchanged_unknown_qsl_statuses_are_preserved() {
        let req = baseline_request();
        let existing = QsoRecord {
            qsl_sent_status: 777,
            qsl_received_status: 778,
            ..Default::default()
        };
        let updated = build_qso_update(&req, existing).unwrap();
        assert_eq!(updated.qsl_sent_status, 777);
        assert_eq!(updated.qsl_received_status, 778);
    }

    #[test]
    fn build_qso_record_populates_station_callsign() {
        let req = baseline_request();
        let qso = build_qso_record(&req).expect("build_qso_record should succeed");
        assert_eq!(qso.station_callsign, "K7TST");
        assert_eq!(qso.worked_callsign, "W1AW");
        assert!(
            !qso.station_callsign.trim().is_empty(),
            "station_callsign must be populated so the server's persistence validator accepts the QSO"
        );
    }

    #[test]
    fn frequency_formatters_preserve_hz_fractional_digits() {
        assert_eq!(format_freq_radio_style(14_074_123), "14.074.123");
        assert_eq!(format_freq_radio_style(14_074_000), "14.074.000");
        assert_eq!(format_freq_mhz(14_074_123), "14.074123");
    }

    #[test]
    fn build_qso_record_leaves_station_callsign_empty_for_server_materialization() {
        let mut req = baseline_request();
        req.station_callsign = [0u8; 32];
        let qso = build_qso_record(&req)
            .expect("empty station_callsign is optional so the server can materialize it");
        assert!(
            qso.station_callsign.trim().is_empty(),
            "empty FFI station_callsign must round-trip as empty so the server fills it"
        );
    }

    #[test]
    fn build_qso_record_populates_advanced_card_fields() {
        let mut req = baseline_request();
        str_to_buf("W1AW/OP", &mut req.worked_operator_callsign);
        str_to_buf("Y", &mut req.qsl_sent_status);
        str_to_buf("N", &mut req.lotw_sent);
        str_to_buf("2025-01-16", &mut req.qsl_sent_date);
        str_to_buf("123", &mut req.qrz_log_id);
        str_to_buf("Home", &mut req.snapshot_profile);
        str_to_buf("K7TST", &mut req.snapshot_station_callsign);
        str_to_buf("CN87", &mut req.snapshot_grid);
        str_to_buf("291", &mut req.snapshot_dxcc);
        str_to_buf("34", &mut req.cw_rx_wpm);
        str_to_buf("CQ TEST", &mut req.cw_transcript);
        str_to_buf("APP_TEST=value", &mut req.extra_fields);

        let qso = build_qso_record(&req).expect("advanced card fields should map");

        assert_eq!(qso.worked_operator_callsign.as_deref(), Some("W1AW/OP"));
        assert_eq!(qso.qsl_sent_status, QslStatus::Yes as i32);
        assert_eq!(qso.lotw_sent, Some(false));
        assert!(qso.qsl_sent_date.is_some());
        assert_eq!(qso.qrz_logid.as_deref(), Some("123"));
        assert_eq!(qso.cw_decode_rx_wpm, Some(34));
        assert_eq!(qso.cw_decode_transcript.as_deref(), Some("CQ TEST"));
        assert_eq!(
            qso.extra_fields.get("APP_TEST").map(String::as_str),
            Some("value")
        );
        let snapshot = qso
            .station_snapshot
            .expect("station snapshot should be present");
        assert_eq!(snapshot.profile_name.as_deref(), Some("Home"));
        assert_eq!(snapshot.station_callsign, "K7TST");
        assert_eq!(snapshot.grid.as_deref(), Some("CN87"));
        assert_eq!(snapshot.dxcc, Some(291));
    }

    #[test]
    fn qso_to_summary_does_not_use_station_snapshot_country_when_worked_country_missing() {
        let qso = QsoRecord {
            worked_callsign: "JA1ABC".to_string(),
            station_snapshot: Some(StationSnapshot {
                country: Some("United States".to_string()),
                ..StationSnapshot::default()
            }),
            ..QsoRecord::default()
        };

        let summary = qso_to_summary(&qso);

        assert_eq!("", buf_to_str(&summary.country));
    }

    #[test]
    fn qso_to_summary_uses_explicit_worked_country_when_present() {
        let qso = QsoRecord {
            worked_callsign: "JA1ABC".to_string(),
            worked_country: Some("Japan".to_string()),
            station_snapshot: Some(StationSnapshot {
                country: Some("United States".to_string()),
                ..StationSnapshot::default()
            }),
            ..QsoRecord::default()
        };

        let summary = qso_to_summary(&qso);

        assert_eq!("Japan", buf_to_str(&summary.country));
    }

    #[test]
    fn rust_bug_1_parse_datetime_rejects_out_of_range_components() {
        let invalid_inputs = [
            "2025-13-01 12:00",
            "2025-00-01 12:00",
            "2025-01-32 12:00",
            "2025-02-29 12:00",
            "2024-02-30 12:00",
            "2025-01-01 24:00",
            "2025-01-01 12:60",
            "2025-01-01 12:00:60",
            "2025-01-01 12:00:AA",
        ];

        for input in invalid_inputs {
            assert!(
                parse_datetime(input).is_err(),
                "Expected parse_datetime to reject invalid input: {input}"
            );
        }
    }
}
