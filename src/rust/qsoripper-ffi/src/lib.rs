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
mod types;

use std::{
    collections::HashMap,
    ffi::CStr,
    os::raw::c_char,
    sync::{Mutex, OnceLock},
};

pub use types::{
    QsrLogQsoRequest, QsrLogQsoResult, QsrLookupResult, QsrQsoDetail, QsrQsoList, QsrQsoSummary,
    QsrRigStatus, QsrRstReport, QsrSpaceWeather, QsrUpdateQsoRequest,
};

use client::QsrClient;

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
