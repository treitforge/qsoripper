//! C-ABI gRPC client shim for the QsoRipper engine.
//!
//! This crate compiles to a shared library (`cdylib`) that exposes simple C functions
//! for communicating with the QsoRipper Rust engine over gRPC. It replaces the
//! CLI-based `CreateProcess` approach used by the win32 app with direct gRPC calls.
//!
//! # Architecture
//!
//! ```text
//! Win32 app (C) ──► qsoripper-ffi.dll (Rust, tonic gRPC client) ──► qsoripper-server
//! ```
//!
//! The FFI library owns a tokio runtime internally; C callers see only synchronous functions.
//! Concurrent calls can share a client handle when their input and output buffers do not alias.
//! The caller must wait for all calls to finish before disconnecting the handle.

#![allow(unsafe_code, clippy::doc_markdown)]

mod client;
mod pending_create;
mod types;

use std::{
    collections::HashMap,
    ffi::{CStr, CString},
    os::raw::c_char,
    sync::{Mutex, OnceLock},
};

pub use types::{
    QsrLogQsoRequest, QsrLogQsoResult, QsrLookupResult, QsrQsoDetail, QsrQsoList, QsrQsoSummary,
    QsrRigStatus, QsrRstReport, QsrSpaceWeather, QsrUpdateQsoRequest,
};

use client::QsrClient;
pub use client::{QsrEditSession, QsrMergeConflict};
pub use types::QsrExtraField;

/// Owned structured field list. Entry pointers stay valid until it is freed.
pub struct QsrExtraFields {
    fields: Vec<(String, String)>,
}

/// One borrowed unresolved upload. Strings remain valid until its list is freed.
#[repr(C)]
pub struct QsrUnresolvedUploadEntry {
    /// Expected logbook identity.
    pub logbook_id: *const c_char,
    /// QSO identity.
    pub local_id: *const c_char,
    /// Opaque attempt revision.
    pub revision: *const c_char,
    /// Operator-facing provider and attempted QSO context.
    pub context: *const c_char,
    /// Provider (1 QRZ, 2 LoTW).
    pub provider: i32,
    /// State (1 in flight, 2 unknown).
    pub state: i32,
}

struct OwnedUnresolvedUpload {
    logbook_id: CString,
    local_id: CString,
    revision: CString,
    context: CString,
    provider: i32,
    state: i32,
}

/// Owned unresolved upload list.
pub struct QsrUnresolvedUploadList {
    entries: Vec<OwnedUnresolvedUpload>,
}

/// Fetch unresolved uploads from the current logbook.
///
/// # Safety
/// Client and output pointers must be valid. The caller must free the returned list.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn qsr_list_unresolved_uploads(
    client: *mut QsrClient,
    out: *mut *mut QsrUnresolvedUploadList,
) -> i32 {
    let (Some(client), Some(out)) = (unsafe { client.as_ref() }, unsafe { out.as_mut() }) else {
        return -1;
    };
    *out = std::ptr::null_mut();
    let (identity, uploads) = match client.list_unresolved_uploads() {
        Ok(result) => result,
        Err(error) => {
            client::set_error(error);
            return -1;
        }
    };
    let mut entries = Vec::with_capacity(uploads.len());
    for upload in uploads {
        let Some(qso) = upload.attempted_qso.as_ref() else {
            client::set_error("Incomplete upload context.");
            return -1;
        };
        if upload.local_id.is_empty()
            || upload.local_id.len() > 4096
            || upload.revision.is_empty()
            || upload.revision.len() > 4096
            || qso.worked_callsign.is_empty()
            || qso.worked_callsign.len() > 4096
            || qso.utc_timestamp.is_none()
        {
            client::set_error("Unsupported or incomplete upload context.");
            return -1;
        }
        let mut detail = QsrQsoDetail::default();
        client::populate_qso_detail(qso, &mut detail);
        let timestamp = qso.utc_timestamp.as_ref().and_then(|timestamp| {
            let nanos = u32::try_from(timestamp.nanos).ok()?;
            time::OffsetDateTime::from_unix_timestamp(timestamp.seconds)
                .ok()?
                .replace_nanosecond(nanos)
                .ok()?
                .format(&time::format_description::well_known::Rfc3339)
                .ok()
        });
        let Some(timestamp) = timestamp else {
            client::set_error("Invalid upload timestamp.");
            return -1;
        };
        let provider = match upload.provider {
            1 => "QRZ",
            2 => "LoTW",
            _ => "Unsupported provider",
        };
        let state = match upload.state {
            1 => "in flight",
            2 => "unknown",
            _ => "unsupported state",
        };
        let freq = client::buf_to_str(&detail.freq_mhz);
        let frequency = if freq.is_empty() {
            "frequency not set".to_string()
        } else {
            format!("{freq} MHz")
        };
        let context = format!(
            "{} | {} | {} | {} {} {} | {} | QSO {}",
            provider,
            qso.worked_callsign,
            timestamp,
            client::buf_to_str(&detail.band),
            client::buf_to_str(&detail.mode),
            frequency,
            state,
            upload.local_id,
        );
        let strings = (
            CString::new(identity.as_str()),
            CString::new(upload.local_id),
            CString::new(upload.revision),
            CString::new(context),
        );
        let (Ok(logbook_id), Ok(local_id), Ok(revision), Ok(context)) = strings else {
            client::set_error("Invalid upload context.");
            return -1;
        };
        entries.push(OwnedUnresolvedUpload {
            logbook_id,
            local_id,
            revision,
            context,
            provider: upload.provider,
            state: upload.state,
        });
    }
    *out = Box::into_raw(Box::new(QsrUnresolvedUploadList { entries }));
    0
}

/// Return the number of entries in an unresolved upload list.
///
/// # Safety
/// The list must be valid or null.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn qsr_unresolved_upload_count(
    list: *const QsrUnresolvedUploadList,
) -> usize {
    unsafe { list.as_ref() }.map_or(0, |list| list.entries.len())
}

/// Borrow one unresolved upload from a list.
///
/// # Safety
/// The list and output must be valid for the call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn qsr_unresolved_upload_get(
    list: *const QsrUnresolvedUploadList,
    index: usize,
    out: *mut QsrUnresolvedUploadEntry,
) -> i32 {
    let (Some(list), Some(out)) = (unsafe { list.as_ref() }, unsafe { out.as_mut() }) else {
        return -1;
    };
    let Some(entry) = list.entries.get(index) else {
        return -1;
    };
    *out = QsrUnresolvedUploadEntry {
        logbook_id: entry.logbook_id.as_ptr(),
        local_id: entry.local_id.as_ptr(),
        revision: entry.revision.as_ptr(),
        context: entry.context.as_ptr(),
        provider: entry.provider,
        state: entry.state,
    };
    0
}

/// Free an unresolved upload list.
///
/// # Safety
/// The pointer must be null or an unfreed list returned by this API.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn qsr_unresolved_upload_free(list: *mut QsrUnresolvedUploadList) {
    if !list.is_null() {
        drop(unsafe { Box::from_raw(list) });
    }
}

/// Record the operator's decision without sending an upload.
///
/// # Safety
/// All non-null strings and the client must be valid for the call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn qsr_resolve_unresolved_upload(
    client: *mut QsrClient,
    logbook_id: *const c_char,
    local_id: *const c_char,
    provider: i32,
    revision: *const c_char,
    action: i32,
    qrz_logid: *const c_char,
) -> i32 {
    let Some(client) = (unsafe { client.as_ref() }) else {
        return -1;
    };
    if logbook_id.is_null()
        || local_id.is_null()
        || revision.is_null()
        || !matches!(provider, 1 | 2)
        || !matches!(action, 1 | 2)
    {
        return -1;
    }
    let logbook_id = unsafe { client::cstr_to_str(logbook_id) };
    let local_id = unsafe { client::cstr_to_str(local_id) };
    let revision = unsafe { client::cstr_to_str(revision) };
    if logbook_id.is_empty() || local_id.is_empty() || revision.is_empty() || revision.len() > 4096
    {
        return -1;
    }
    let qrz_logid = if provider == 1 && action == 1 {
        if qrz_logid.is_null() {
            return -1;
        }
        let id = unsafe { client::cstr_to_str(qrz_logid) };
        if id.trim().is_empty() || id.len() > 4096 {
            return -1;
        }
        Some(id.to_string())
    } else {
        None
    };
    let request = qsoripper_core::proto::qsoripper::services::ResolveUnresolvedUploadRequest {
        expected_logbook_id: logbook_id.to_string(),
        local_id: local_id.to_string(),
        provider,
        expected_revision: revision.to_string(),
        action,
        qrz_logid,
    };
    match client.resolve_unresolved_upload(request) {
        Ok(()) => 0,
        Err(error) => {
            client::set_error(error);
            -1
        }
    }
}

#[allow(deprecated)]
fn conflict_field_value(
    qso: &qsoripper_core::proto::qsoripper::domain::QsoRecord,
    path: &str,
) -> Option<String> {
    use qsoripper_core::domain::{band::band_to_adif, mode::mode_to_adif};
    use qsoripper_core::proto::qsoripper::domain::{Band, Mode};
    let band = |value| {
        Band::try_from(value)
            .ok()
            .and_then(band_to_adif)
            .map_or_else(|| format!("Unknown ({value})"), str::to_string)
    };
    let mode = |value| {
        Mode::try_from(value)
            .ok()
            .and_then(mode_to_adif)
            .map_or_else(|| format!("Unknown ({value})"), str::to_string)
    };
    let timestamp = |value: &Option<prost_types::Timestamp>| {
        value
            .as_ref()
            .map_or_else(|| "None".to_string(), |value| format!("Some({value})"))
    };
    match path {
        "band" => return Some(band(qso.band)),
        "band_rx" => return Some(band(qso.band_rx)),
        "mode" => return Some(mode(qso.mode)),
        "utc_timestamp" => return Some(timestamp(&qso.utc_timestamp)),
        "utc_end_timestamp" => return Some(timestamp(&qso.utc_end_timestamp)),
        "qsl_sent_date" => return Some(timestamp(&qso.qsl_sent_date)),
        "qsl_received_date" => return Some(timestamp(&qso.qsl_received_date)),
        _ => {}
    }
    macro_rules! fields {
        ($($field:ident),+ $(,)?) => {
            match path {
                $(stringify!($field) => Some(format!("{:?}", qso.$field)),)+
                _ => None,
            }
        };
    }
    fields!(
        worked_callsign,
        frequency_hz,
        frequency_khz,
        submode,
        frequency_rx_hz,
        frequency_rx_khz,
        rst_sent,
        rst_received,
        tx_power,
        qsl_sent_status,
        qsl_received_status,
        eqsl_sent,
        eqsl_received,
        worked_operator_callsign,
        worked_operator_name,
        worked_grid,
        worked_country,
        worked_dxcc,
        worked_state,
        worked_cq_zone,
        worked_itu_zone,
        worked_county,
        worked_iota,
        worked_continent,
        worked_arrl_section,
        skcc,
        contest_id,
        serial_sent,
        serial_received,
        exchange_sent,
        exchange_received,
        prop_mode,
        sat_name,
        sat_mode,
        notes,
        comment,
        worked_latitude,
        worked_longitude,
        worked_altitude_meters,
        worked_gridsquare_ext,
        owner_callsign,
        qso_complete,
        cw_decode_rx_wpm,
        cw_decode_transcript,
    )
}

unsafe fn structured_fields(
    fields: *const QsrExtraField,
    count: usize,
) -> Result<std::collections::HashMap<String, String>, String> {
    use std::collections::HashMap;
    if count == 0 {
        return Ok(HashMap::new());
    }
    if fields.is_null() || count > isize::MAX as usize / std::mem::size_of::<QsrExtraField>() {
        return Err("Invalid extra field array".into());
    }
    let entries = unsafe { std::slice::from_raw_parts(fields, count) };
    let mut result = HashMap::with_capacity(count);
    for entry in entries {
        let read = |ptr: *const u8, len: usize| -> Result<&str, String> {
            if len == 0 {
                return Ok("");
            }
            if ptr.is_null() || len > isize::MAX as usize {
                return Err("Invalid extra field bytes".into());
            }
            let bytes = unsafe { std::slice::from_raw_parts(ptr, len) };
            std::str::from_utf8(bytes).map_err(|_| "Extra fields must be UTF-8".into())
        };
        let key = read(entry.key, entry.key_len)?;
        let value = read(entry.value, entry.value_len)?;
        if result.insert(key.to_string(), value.to_string()).is_some() {
            return Err("Duplicate extra field key".into());
        }
    }
    Ok(result)
}

/// Open a protected edit and capture the exact record as the merge base.
///
/// # Safety
/// Pointers must be valid. The returned session must be released. Wait for
/// active calls before disconnecting.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn qsr_edit_open(
    client: *mut QsrClient,
    local_id: *const c_char,
    detail: *mut QsrQsoDetail,
    out: *mut *mut QsrEditSession,
) -> i32 {
    let (Some(client), Some(detail), Some(out)) = (
        unsafe { client.as_ref() },
        unsafe { detail.as_mut() },
        unsafe { out.as_mut() },
    ) else {
        return -1;
    };
    *out = std::ptr::null_mut();
    if local_id.is_null() {
        client::set_error("QSO ID is required");
        return -1;
    }
    let Ok(local_id) = (unsafe { CStr::from_ptr(local_id) }).to_str() else {
        client::set_error("QSO ID must be UTF-8");
        return -1;
    };
    match client.edit_open(local_id, detail) {
        Ok(session) => {
            *out = std::sync::Arc::into_raw(std::sync::Arc::new(session)).cast_mut();
            0
        }
        Err(error) => {
            client::set_error(error);
            -1
        }
    }
}

/// Retain an edit session for a second owner.
///
/// # Safety
/// The session must be a live pointer returned by this API.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn qsr_edit_session_clone(
    session: *const QsrEditSession,
) -> *mut QsrEditSession {
    if session.is_null() {
        return std::ptr::null_mut();
    }
    unsafe { std::sync::Arc::increment_strong_count(session) };
    session.cast_mut()
}

/// Release one session reference.
///
/// # Safety
/// The pointer must be null or a live reference returned by this API.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn qsr_edit_session_free(session: *mut QsrEditSession) {
    if !session.is_null() {
        drop(unsafe { std::sync::Arc::from_raw(session) });
    }
}

/// Return whether the captured grid has an unverified import source.
///
/// # Safety
/// The session must be null or a live reference returned by this API.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn qsr_edit_grid_unverified(session: *const QsrEditSession) -> i32 {
    unsafe { session.as_ref() }
        .is_some_and(|session| session.base.worked_grid_unverified)
        .into()
}

/// Copy the base record's complete extra-field map into an owned list.
///
/// # Safety
/// The session must remain live for the duration of the call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn qsr_edit_extra_fields(
    session: *const QsrEditSession,
) -> *mut QsrExtraFields {
    let Some(session) = (unsafe { session.as_ref() }) else {
        return std::ptr::null_mut();
    };
    let mut fields: Vec<_> = session
        .base
        .extra_fields
        .iter()
        .map(|(key, value)| (key.clone(), value.clone()))
        .collect();
    fields.sort_by(|a, b| a.0.cmp(&b.0));
    Box::into_raw(Box::new(QsrExtraFields { fields }))
}

/// Return the number of entries in an owned list.
///
/// # Safety
/// The pointer must be null or a live list returned by this API.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn qsr_extra_fields_count(fields: *const QsrExtraFields) -> usize {
    unsafe { fields.as_ref() }.map_or(0, |fields| fields.fields.len())
}

/// Return borrowed entry bytes valid until the list is freed.
///
/// # Safety
/// Both pointers must be valid. The returned byte pointers must not be mutated.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn qsr_extra_fields_get(
    fields: *const QsrExtraFields,
    index: usize,
    out: *mut QsrExtraField,
) -> i32 {
    let (Some(fields), Some(out)) = (unsafe { fields.as_ref() }, unsafe { out.as_mut() }) else {
        return -1;
    };
    let Some((key, value)) = fields.fields.get(index) else {
        return -1;
    };
    *out = QsrExtraField {
        key: key.as_ptr(),
        key_len: key.len(),
        value: value.as_ptr(),
        value_len: value.len(),
    };
    0
}

/// Free an owned structured field list.
///
/// # Safety
/// The pointer must be null or an unfreed list returned by this API.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn qsr_extra_fields_free(fields: *mut QsrExtraFields) {
    if !fields.is_null() {
        drop(unsafe { Box::from_raw(fields) });
    }
}

/// Log a QSO with exact report and structured field values.
///
/// # Safety
/// All inputs must be valid for the call. Each field byte span must be readable.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn qsr_log_qso_structured(
    client: *mut QsrClient,
    req: *const QsrLogQsoRequest,
    out: *mut QsrLogQsoResult,
    frequency_hz: u64,
    sent: *const c_char,
    received: *const c_char,
    fields: *const QsrExtraField,
    count: usize,
) -> i32 {
    let (Some(client), Some(req), Some(out)) = (
        unsafe { client.as_ref() },
        unsafe { req.as_ref() },
        unsafe { out.as_mut() },
    ) else {
        return -1;
    };
    let Some(reports) = (unsafe { report_strings(sent, received) }) else {
        return -1;
    };
    let fields = match unsafe { structured_fields(fields, count) } {
        Ok(fields) => fields,
        Err(error) => {
            client::set_error(error);
            return -1;
        }
    };
    client.log_qso_structured(req, out, frequency_hz, reports, fields)
}

/// Save a frozen QSO using a durable create-once operation.
/// Returns zero on success, -1 before sending, -2 when unknown, or -3 when rejected.
///
/// # Safety
/// All inputs must be valid for the call. Each field byte span must be readable.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn qsr_log_qso_once_structured(
    client: *mut QsrClient,
    req: *const QsrLogQsoRequest,
    out: *mut QsrLogQsoResult,
    state: *mut i32,
    operation_id: *mut u8,
    id_capacity: usize,
    frequency_hz: u64,
    sent: *const c_char,
    received: *const c_char,
    fields: *const QsrExtraField,
    count: usize,
) -> i32 {
    if operation_id.is_null() || id_capacity < 37 {
        return -1;
    }
    let (Some(client), Some(req), Some(out), Some(state)) = (
        unsafe { client.as_ref() },
        unsafe { req.as_ref() },
        unsafe { out.as_mut() },
        unsafe { state.as_mut() },
    ) else {
        return -1;
    };
    let Some(reports) = (unsafe { report_strings(sent, received) }) else {
        return -1;
    };
    let fields = match unsafe { structured_fields(fields, count) } {
        Ok(fields) => fields,
        Err(error) => {
            client::set_error(error);
            return -1;
        }
    };
    let id = unsafe { std::slice::from_raw_parts_mut(operation_id, id_capacity) };
    client.log_once_structured(req, out, state, id, frequency_hz, reports, fields)
}

/// Return the number of durable pending operations, or -1 if they cannot be read.
#[unsafe(no_mangle)]
pub extern "C" fn qsr_pending_create_count() -> i32 {
    if let Ok(requests) =
        pending_create::operation_directory().and_then(|dir| pending_create::load(&dir))
    {
        i32::try_from(requests.len()).unwrap_or(i32::MAX)
    } else {
        client::set_error("Could not read pending QSOs.");
        -1
    }
}

/// Copy a pending operation's identity and callsign into caller-owned buffers.
///
/// # Safety
/// Both output buffers must be valid for their capacities.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn qsr_pending_create_details(
    index: usize,
    id: *mut u8,
    id_capacity: usize,
    buffer: *mut u8,
    capacity: usize,
) -> i32 {
    if buffer.is_null() || capacity == 0 || id.is_null() || id_capacity < 37 {
        return -1;
    }
    let Ok(requests) =
        pending_create::operation_directory().and_then(|dir| pending_create::load(&dir))
    else {
        client::set_error("Could not read pending QSOs.");
        return -1;
    };
    let Some(request) = requests.get(index) else {
        return -1;
    };
    let Some(qso) = request.qso.as_ref() else {
        return -1;
    };
    let output = unsafe { std::slice::from_raw_parts_mut(buffer, capacity) };
    let id_output = unsafe { std::slice::from_raw_parts_mut(id, id_capacity) };
    types::str_to_buf(&qso.worked_callsign, output);
    types::str_to_buf(&request.operation_id, id_output);
    0
}

/// Open a pending request as a draft without removing its durable record.
///
/// # Safety
/// All pointers must be valid for the call. The caller owns the field list.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn qsr_pending_create_open(
    operation_id: *const c_char,
    detail: *mut QsrQsoDetail,
    fields_out: *mut *mut QsrExtraFields,
) -> i32 {
    if operation_id.is_null() {
        return -1;
    }
    let (Some(detail), Some(fields_out)) =
        (unsafe { detail.as_mut() }, unsafe { fields_out.as_mut() })
    else {
        return -1;
    };
    *fields_out = std::ptr::null_mut();
    let id = unsafe { client::cstr_to_str(operation_id) };
    let Ok(requests) =
        pending_create::operation_directory().and_then(|dir| pending_create::load(&dir))
    else {
        client::set_error("Could not read pending QSOs.");
        return -1;
    };
    let Some(qso) = requests
        .into_iter()
        .find(|request| request.operation_id == id)
        .and_then(|request| request.qso)
    else {
        client::set_error("Pending QSO no longer exists.");
        return -1;
    };
    client::populate_qso_detail(&qso, detail);
    let mut fields: Vec<(String, String)> = qso.extra_fields.into_iter().collect();
    fields.sort_unstable_by(|left, right| left.0.cmp(&right.0));
    *fields_out = Box::into_raw(Box::new(QsrExtraFields { fields }));
    0
}

/// Retry the exact request saved for a pending operation.
///
/// # Safety
/// The client and output pointers must be valid for the call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn qsr_retry_pending_create(
    client: *mut QsrClient,
    operation_id: *const c_char,
    out: *mut QsrLogQsoResult,
    state: *mut i32,
) -> i32 {
    if operation_id.is_null() {
        return -1;
    }
    let (Some(client), Some(out), Some(state)) = (
        unsafe { client.as_ref() },
        unsafe { out.as_mut() },
        unsafe { state.as_mut() },
    ) else {
        return -1;
    };
    client.retry_pending_create(unsafe { client::cstr_to_str(operation_id) }, out, state)
}

/// Remove a resolved operation after the calling application receives its result.
///
/// # Safety
/// The operation ID must be a valid null-terminated string.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn qsr_ack_pending_create(operation_id: *const c_char) -> i32 {
    if operation_id.is_null() {
        return -1;
    }
    let id = unsafe { client::cstr_to_str(operation_id) };
    let result = pending_create::operation_directory().and_then(|dir| {
        let requests = pending_create::load(&dir)?;
        let request = requests
            .iter()
            .find(|request| request.operation_id == id)
            .ok_or_else(|| anyhow::anyhow!("pending QSO no longer exists"))?;
        pending_create::remove(&dir, request)
    });
    if result.is_ok() {
        0
    } else {
        client::set_error("Could not clear the pending QSO.");
        -1
    }
}

/// Merge an edit using the immutable base captured by qsr_edit_open.
///
/// # Safety
/// All inputs must be valid for the call. Each field byte span must be readable.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn qsr_edit_save_structured(
    client: *mut QsrClient,
    session: *const QsrEditSession,
    req: *const QsrUpdateQsoRequest,
    frequency_hz: u64,
    sent: *const c_char,
    received: *const c_char,
    report_changes: u32,
    fields: *const QsrExtraField,
    count: usize,
    replace_extra: u32,
    conflict_out: *mut *mut QsrMergeConflict,
) -> i32 {
    let (Some(client), Some(session), Some(req), Some(conflict_out)) = (
        unsafe { client.as_ref() },
        unsafe { session.as_ref() },
        unsafe { req.as_ref() },
        unsafe { conflict_out.as_mut() },
    ) else {
        return -1;
    };
    *conflict_out = std::ptr::null_mut();
    if report_changes & !3 != 0 || replace_extra > 1 {
        client::set_error("Unknown edit flags");
        return -1;
    }
    let Some((sent, received)) = (unsafe { report_strings(sent, received) }) else {
        return -1;
    };
    let fields = if replace_extra == 0 {
        if count != 0 {
            client::set_error("Unexpected extra fields");
            return -1;
        }
        None
    } else {
        match unsafe { structured_fields(fields, count) } {
            Ok(fields) => Some(fields),
            Err(error) => {
                client::set_error(error);
                return -1;
            }
        }
    };
    finish_merge(
        client.edit_save_structured(
            session,
            req,
            frequency_hz,
            (sent, received, report_changes),
            fields,
        ),
        conflict_out,
    )
}

fn finish_merge(
    result: Result<Option<QsrMergeConflict>, String>,
    out: &mut *mut QsrMergeConflict,
) -> i32 {
    match result {
        Ok(None) => 0,
        Ok(Some(conflict)) => {
            *out = Box::into_raw(Box::new(conflict));
            client::set_error("QSO changed in another client. Choose values for each conflict.");
            -2
        }
        Err(error) => {
            client::set_error(error);
            -1
        }
    }
}

/// Return the number of conflict groups.
///
/// # Safety
/// The pointer must be null or a live conflict returned by this API.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn qsr_merge_conflict_count(conflict: *const QsrMergeConflict) -> usize {
    unsafe { conflict.as_ref() }.map_or(0, |conflict| conflict.details.groups.len())
}

/// Return escaped field values for one conflict group and version.
///
/// # Safety
/// The pointer must be a live conflict returned by this API. The returned
/// list must be released with qsr_extra_fields_free.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn qsr_merge_conflict_fields(
    conflict: *const QsrMergeConflict,
    index: usize,
    side: u32,
) -> *mut QsrExtraFields {
    let Some(conflict) = (unsafe { conflict.as_ref() }) else {
        return std::ptr::null_mut();
    };
    let Some(group) = conflict.details.groups.get(index) else {
        return std::ptr::null_mut();
    };
    let qso = match side {
        0 => conflict.request.base_qso.as_ref(),
        1 => conflict.details.current_qso.as_ref(),
        2 => conflict.request.qso.as_ref(),
        _ => None,
    };
    let Some(qso) = qso else {
        return std::ptr::null_mut();
    };
    let mut fields = Vec::new();
    for path in &group.field_paths {
        if path == "extra_fields" {
            continue;
        }
        let Some(value) = conflict_field_value(qso, path) else {
            client::set_error("The engine returned an unsupported conflict field.");
            return std::ptr::null_mut();
        };
        fields.push((path.clone(), value));
    }
    for key in &group.extra_field_keys {
        fields.push((
            format!("extra_fields[{key:?}]"),
            format!("{:?}", qso.extra_fields.get(key)),
        ));
    }
    Box::into_raw(Box::new(QsrExtraFields { fields }))
}

/// Retry a protected edit with one choice per conflict group.
///
/// # Safety
/// Client, conflict, and output pointers must be valid. The choices array
/// must contain count readable values and remain valid for the call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn qsr_merge_conflict_resolve(
    client: *mut QsrClient,
    conflict: *const QsrMergeConflict,
    choices: *const u32,
    count: usize,
    conflict_out: *mut *mut QsrMergeConflict,
) -> i32 {
    let (Some(client), Some(conflict), Some(conflict_out)) = (
        unsafe { client.as_ref() },
        unsafe { conflict.as_ref() },
        unsafe { conflict_out.as_mut() },
    ) else {
        return -1;
    };
    *conflict_out = std::ptr::null_mut();
    if count != conflict.details.groups.len()
        || (count != 0 && choices.is_null())
        || count > isize::MAX as usize / std::mem::size_of::<u32>()
    {
        client::set_error("Choose a value for each conflict group.");
        return -1;
    }
    let choices = if count == 0 {
        &[]
    } else {
        unsafe { std::slice::from_raw_parts(choices, count) }
    };
    finish_merge(client.resolve_merge(conflict, choices), conflict_out)
}

/// Release a conflict handle.
///
/// # Safety
/// The pointer must be null or an unfreed conflict returned by this API.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn qsr_merge_conflict_free(conflict: *mut QsrMergeConflict) {
    if !conflict.is_null() {
        drop(unsafe { Box::from_raw(conflict) });
    }
}

static QSO_LIST_ALLOCATIONS: OnceLock<Mutex<HashMap<usize, usize>>> = OnceLock::new();

fn qso_list_allocations() -> &'static Mutex<HashMap<usize, usize>> {
    QSO_LIST_ALLOCATIONS.get_or_init(|| Mutex::new(HashMap::new()))
}

pub(crate) fn register_qso_list_allocation(items: *mut QsrQsoSummary, len: usize) {
    if items.is_null() || len == 0 {
        return;
    }
    if let Ok(mut allocations) = qso_list_allocations().lock() {
        allocations.insert(items as usize, len);
    }
}

/// Connect to the QsoRipper engine at the given endpoint.
///
/// Calls may share the handle when their input and output buffers do not alias.
/// Wait for all calls to finish before disconnecting the handle.
///
/// # Parameters
/// - `endpoint`: Null-terminated UTF-8 string, e.g. `"http://127.0.0.1:50051"`.
///
/// # Returns
/// An opaque client handle, or null on failure (call `qsr_last_error`).
///
/// # Safety
/// `endpoint` must be a valid null-terminated C string.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn qsr_connect(endpoint: *const c_char) -> *mut QsrClient {
    let ep = unsafe { client::cstr_to_str(endpoint) };
    if let Ok(boxed) = QsrClient::connect(ep) {
        Box::into_raw(boxed)
    } else {
        client::set_error("WIN32-BUG-3: connect failed");
        std::ptr::null_mut()
    }
}

/// Disconnect and free the client handle.
///
/// # Safety
/// `client` must be a pointer returned by `qsr_connect`, or null (no-op).
/// No other call may use the handle during or after disconnect.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn qsr_disconnect(client: *mut QsrClient) {
    if !client.is_null() {
        drop(unsafe { Box::from_raw(client) });
    }
}

/// Get the last error message as a null-terminated UTF-8 string.
///
/// The returned pointer is valid until the next FFI call from the same thread.
#[unsafe(no_mangle)]
pub extern "C" fn qsr_last_error() -> *const c_char {
    client::last_error_cstr()
}

/// Log a new QSO.
///
/// # Returns
/// 0 on success, -1 on failure.
///
/// # Safety
/// `client` must be a valid client pointer. `req` and `out` must be valid pointers.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn qsr_log_qso(
    client: *mut QsrClient,
    req: *const QsrLogQsoRequest,
    out: *mut QsrLogQsoResult,
) -> i32 {
    let Some(c) = (unsafe { client.as_ref() }) else {
        return -1;
    };
    let Some(r) = (unsafe { req.as_ref() }) else {
        return -1;
    };
    let Some(o) = (unsafe { out.as_mut() }) else {
        return -1;
    };
    c.log_qso(r, o)
}

/// Log a QSO with a frequency in Hz. Zero clears the frequency.
///
/// # Safety
/// `client`, `req`, and `out` must be valid pointers.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn qsr_log_qso_hz(
    client: *mut QsrClient,
    req: *const QsrLogQsoRequest,
    out: *mut QsrLogQsoResult,
    frequency_hz: u64,
) -> i32 {
    let (Some(c), Some(r), Some(o)) = (
        unsafe { client.as_ref() },
        unsafe { req.as_ref() },
        unsafe { out.as_mut() },
    ) else {
        return -1;
    };
    c.log_qso_with_frequency(r, o, Some(frequency_hz))
}

/// Log a QSO with an exact frequency and report text. Empty reports clear them.
///
/// # Safety
/// `client`, `req`, and `out` must be valid. Report pointers must refer to
/// null-terminated UTF-8 strings that remain valid for the call. Each report
/// can contain at most 255 bytes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn qsr_log_qso_hz_reports(
    client: *mut QsrClient,
    req: *const QsrLogQsoRequest,
    out: *mut QsrLogQsoResult,
    frequency_hz: u64,
    sent: *const c_char,
    received: *const c_char,
) -> i32 {
    let (Some(c), Some(r), Some(o)) = (
        unsafe { client.as_ref() },
        unsafe { req.as_ref() },
        unsafe { out.as_mut() },
    ) else {
        return -1;
    };
    let Some(reports) = (unsafe { report_strings(sent, received) }) else {
        return -1;
    };
    c.log_qso_with_reports(r, o, Some(frequency_hz), Some(reports))
}

unsafe fn report_strings<'a>(
    sent: *const c_char,
    received: *const c_char,
) -> Option<(&'a str, &'a str)> {
    if sent.is_null() || received.is_null() {
        client::set_error("Report pointers must not be null");
        return None;
    }
    let (sent, received) = (unsafe { CStr::from_ptr(sent) }, unsafe {
        CStr::from_ptr(received)
    });
    if sent.to_bytes().len() > 255 || received.to_bytes().len() > 255 {
        client::set_error("Report text is too long");
        return None;
    }
    if let (Ok(sent), Ok(received)) = (sent.to_str(), received.to_str()) {
        Some((sent, received))
    } else {
        client::set_error("Reports must be UTF-8");
        None
    }
}

/// Update an existing QSO.
///
/// # Returns
/// 0 on success, -1 on failure.
///
/// # Safety
/// `client` and `req` must be valid pointers.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn qsr_update_qso(
    client: *mut QsrClient,
    req: *const QsrUpdateQsoRequest,
) -> i32 {
    let Some(c) = (unsafe { client.as_ref() }) else {
        return -1;
    };
    let Some(r) = (unsafe { req.as_ref() }) else {
        return -1;
    };
    c.update_qso(r)
}

/// Update a QSO with a frequency in Hz. Zero clears the frequency.
///
/// # Safety
/// `client` and `req` must be valid pointers.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn qsr_update_qso_hz(
    client: *mut QsrClient,
    req: *const QsrUpdateQsoRequest,
    frequency_hz: u64,
) -> i32 {
    let (Some(c), Some(r)) = (unsafe { client.as_ref() }, unsafe { req.as_ref() }) else {
        return -1;
    };
    c.update_qso_with_frequency(r, Some(frequency_hz))
}

/// Update a QSO with an exact frequency and report text. Bits 0 and 1 of
/// `report_changes` select sent and received reports to update. Empty changed
/// reports clear them. Unselected reports retain their stored values.
///
/// # Safety
/// `client` and `req` must be valid. Report pointers must refer to
/// null-terminated UTF-8 strings that remain valid for the call. Each report
/// can contain at most 255 bytes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn qsr_update_qso_hz_reports(
    client: *mut QsrClient,
    req: *const QsrUpdateQsoRequest,
    frequency_hz: u64,
    sent: *const c_char,
    received: *const c_char,
    report_changes: u32,
) -> i32 {
    let (Some(c), Some(r)) = (unsafe { client.as_ref() }, unsafe { req.as_ref() }) else {
        return -1;
    };
    let Some(reports) = (unsafe { report_strings(sent, received) }) else {
        return -1;
    };
    if report_changes & !3 != 0 {
        client::set_error("Unknown report change flags");
        return -1;
    }
    c.update_qso_with_reports(
        r,
        Some(frequency_hz),
        Some((reports.0, reports.1, report_changes)),
    )
}

/// Get a single QSO by local UUID.
///
/// # Returns
/// 0 on success, -1 on failure (not found or gRPC error).
///
/// # Safety
/// `client` must be valid. `local_id` must be a null-terminated C string. `out` must be valid.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn qsr_get_qso(
    client: *mut QsrClient,
    local_id: *const c_char,
    out: *mut QsrQsoDetail,
) -> i32 {
    let Some(c) = (unsafe { client.as_ref() }) else {
        return -1;
    };
    let id = unsafe { client::cstr_to_str(local_id) };
    let Some(o) = (unsafe { out.as_mut() }) else {
        return -1;
    };
    c.get_qso(id, o)
}

/// Delete a QSO by local UUID.
///
/// # Returns
/// 0 on success, -1 on failure.
///
/// # Safety
/// `client` must be valid. `local_id` must be a null-terminated C string.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn qsr_delete_qso(client: *mut QsrClient, local_id: *const c_char) -> i32 {
    let Some(c) = (unsafe { client.as_ref() }) else {
        return -1;
    };
    let id = unsafe { client::cstr_to_str(local_id) };
    c.delete_qso(id)
}

/// List all QSOs into a heap-allocated list.
///
/// On success, `out->items` and `out->count` are populated. Free with `qsr_free_qso_list`.
///
/// # Returns
/// 0 on success, -1 on failure.
///
/// # Safety
/// `client` and `out` must be valid.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn qsr_list_qsos(client: *mut QsrClient, out: *mut QsrQsoList) -> i32 {
    let Some(c) = (unsafe { client.as_ref() }) else {
        return -1;
    };
    let Some(o) = (unsafe { out.as_mut() }) else {
        return -1;
    };
    c.list_qsos(o)
}

/// Free a QSO list returned by `qsr_list_qsos`.
///
/// # Safety
/// `list` must be a `QsrQsoList` populated by `qsr_list_qsos`, or have null `items`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn qsr_free_qso_list(list: *mut QsrQsoList) {
    let Some(l) = (unsafe { list.as_mut() }) else {
        return;
    };
    if !l.items.is_null() {
        let len = qso_list_allocations()
            .lock()
            .ok()
            .and_then(|mut allocations| allocations.remove(&(l.items as usize)));
        if let Some(len) = len {
            let slice = unsafe { Box::from_raw(std::slice::from_raw_parts_mut(l.items, len)) };
            drop(slice);
        }
        l.items = std::ptr::null_mut();
        l.count = 0;
    }
}

/// Look up a callsign.
///
/// # Returns
/// 0 on success, -1 on failure.
///
/// # Safety
/// `client` must be valid. `callsign` must be a null-terminated C string. `out` must be valid.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn qsr_lookup(
    client: *mut QsrClient,
    callsign: *const c_char,
    out: *mut QsrLookupResult,
) -> i32 {
    let Some(c) = (unsafe { client.as_ref() }) else {
        return -1;
    };
    let call = unsafe { client::cstr_to_str(callsign) };
    let Some(o) = (unsafe { out.as_mut() }) else {
        return -1;
    };
    c.lookup(call, o)
}

/// Get the current rig status / snapshot.
///
/// # Returns
/// 0 on success, -1 on failure.
///
/// # Safety
/// `client` and `out` must be valid.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn qsr_get_rig_status(client: *mut QsrClient, out: *mut QsrRigStatus) -> i32 {
    let Some(c) = (unsafe { client.as_ref() }) else {
        return -1;
    };
    let Some(o) = (unsafe { out.as_mut() }) else {
        return -1;
    };
    c.get_rig_snapshot(o)
}

/// Get current space weather data.
///
/// # Returns
/// 0 on success, -1 on failure.
///
/// # Safety
/// `client` and `out` must be valid.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn qsr_get_space_weather(
    client: *mut QsrClient,
    out: *mut QsrSpaceWeather,
) -> i32 {
    let Some(c) = (unsafe { client.as_ref() }) else {
        return -1;
    };
    let Some(o) = (unsafe { out.as_mut() }) else {
        return -1;
    };
    c.get_space_weather(o)
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn edit_session_exposes_imported_grid_provenance() {
        let base = qsoripper_core::proto::qsoripper::domain::QsoRecord {
            worked_grid_unverified: true,
            ..qsoripper_core::proto::qsoripper::domain::QsoRecord::default()
        };
        let session = QsrEditSession { base };
        assert_eq!(unsafe { qsr_edit_grid_unverified(&raw const session) }, 1);
        assert_eq!(unsafe { qsr_edit_grid_unverified(std::ptr::null()) }, 0);
    }

    #[test]
    fn structured_fields_preserve_bytes_and_reject_duplicates() {
        let key = "APP_TEXT";
        let value = "  á\nOTHER=x\r\n ";
        let fields = [QsrExtraField {
            key: key.as_ptr(),
            key_len: key.len(),
            value: value.as_ptr(),
            value_len: value.len(),
        }];
        let result = unsafe { structured_fields(fields.as_ptr(), fields.len()) }.unwrap();
        assert_eq!(result.get(key).map(String::as_str), Some(value));
        let duplicate = [
            QsrExtraField {
                key: b"APP_TEXT".as_ptr(),
                key_len: 8,
                value: std::ptr::null(),
                value_len: 0,
            },
            fields[0],
        ];
        assert!(unsafe { structured_fields(duplicate.as_ptr(), duplicate.len()) }.is_err());
    }

    #[test]
    fn edit_field_list_owns_full_utf8_bytes_after_session_release() {
        let mut base = qsoripper_core::proto::qsoripper::domain::QsoRecord::default();
        let value = format!("{}\n=\0 fin", "é".repeat(200));
        base.extra_fields.insert("APP_TEXT".into(), value.clone());
        base.extra_fields.insert("EMPTY".into(), String::new());
        let session = std::sync::Arc::into_raw(std::sync::Arc::new(QsrEditSession { base }));
        let retained = unsafe { qsr_edit_session_clone(session) };
        let fields = unsafe { qsr_edit_extra_fields(session) };
        unsafe { qsr_edit_session_free(session.cast_mut()) };
        unsafe { qsr_edit_session_free(retained) };
        assert_eq!(unsafe { qsr_extra_fields_count(fields) }, 2);
        let mut field = QsrExtraField {
            key: std::ptr::null(),
            key_len: 0,
            value: std::ptr::null(),
            value_len: 0,
        };
        assert_eq!(
            unsafe { qsr_extra_fields_get(fields, 0, &raw mut field) },
            0
        );
        let actual_key = unsafe { std::slice::from_raw_parts(field.key, field.key_len) };
        let actual_value = unsafe { std::slice::from_raw_parts(field.value, field.value_len) };
        assert_eq!(actual_key, b"APP_TEXT");
        assert_eq!(actual_value, value.as_bytes());
        assert_eq!(
            unsafe { qsr_extra_fields_get(fields, 2, &raw mut field) },
            -1
        );
        unsafe { qsr_extra_fields_free(fields) };
    }

    #[test]
    fn structured_fields_preserve_legacy_keys_and_validate_utf8() {
        assert!(unsafe { structured_fields(std::ptr::null(), 0) }
            .unwrap()
            .is_empty());
        let legacy_key = QsrExtraField {
            key: b"OLD KEY=1".as_ptr(),
            key_len: 9,
            value: std::ptr::null(),
            value_len: 0,
        };
        assert!(unsafe { structured_fields(&raw const legacy_key, 1) }
            .unwrap()
            .contains_key("OLD KEY=1"));
        let invalid_utf8 = [0xff];
        let invalid_value = QsrExtraField {
            key: b"A".as_ptr(),
            key_len: 1,
            value: invalid_utf8.as_ptr(),
            value_len: 1,
        };
        assert!(unsafe { structured_fields(&raw const invalid_value, 1) }.is_err());
        assert!(unsafe { structured_fields(std::ptr::null(), 1) }.is_err());
    }

    #[test]
    fn report_input_requires_bounded_utf8_strings() {
        let valid = std::ffi::CString::new("-10").unwrap();
        let empty = std::ffi::CString::new("").unwrap();
        assert_eq!(
            unsafe { report_strings(valid.as_ptr(), empty.as_ptr()) },
            Some(("-10", ""))
        );
        assert!(unsafe { report_strings(std::ptr::null(), empty.as_ptr()) }.is_none());
        let invalid = [0xff_u8, 0];
        assert!(unsafe { report_strings(invalid.as_ptr().cast(), empty.as_ptr()) }.is_none());
        let oversized = std::ffi::CString::new("x".repeat(256)).unwrap();
        assert!(unsafe { report_strings(oversized.as_ptr(), empty.as_ptr()) }.is_none());
        let maximum = std::ffi::CString::new("x".repeat(255)).unwrap();
        assert!(unsafe { report_strings(maximum.as_ptr(), empty.as_ptr()) }.is_some());
    }

    #[test]
    fn qso_list_free_clears_pointer_even_if_count_is_negative() {
        let boxed = vec![unsafe { std::mem::zeroed::<QsrQsoSummary>() }].into_boxed_slice();
        let len = boxed.len();
        let ptr = Box::into_raw(boxed).cast::<QsrQsoSummary>();

        register_qso_list_allocation(ptr, len);

        let mut list = QsrQsoList {
            items: ptr,
            count: -7,
        };

        unsafe { qsr_free_qso_list(&raw mut list) };

        assert!(list.items.is_null());
        assert_eq!(0, list.count);
    }
}
