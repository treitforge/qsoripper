#include <windows.h>
#include <process.h>
#include <stdint.h>
#include <stdio.h>
#include <string.h>
#include <wchar.h>

#include "qsoripper_ffi.h"

typedef int32_t (*fn_qsr_log_qso)(struct QsrClient *, const struct QsrLogQsoRequest *, struct QsrLogQsoResult *);
typedef int32_t (*fn_qsr_update_qso)(struct QsrClient *, const struct QsrUpdateQsoRequest *);
typedef int32_t (*fn_qsr_get_qso)(struct QsrClient *, const char *, struct QsrQsoDetail *);
typedef int32_t (*fn_qsr_delete_qso)(struct QsrClient *, const char *);
typedef int32_t (*fn_qsr_get_space_weather)(struct QsrClient *, struct QsrSpaceWeather *);
typedef int32_t (*fn_qsr_lookup)(struct QsrClient *, const char *, struct QsrLookupResult *);

enum Field {
    FIELD_CALLSIGN, FIELD_BAND, FIELD_MODE,
    FIELD_RST_SENT, FIELD_RST_RCVD,
    FIELD_COMMENT, FIELD_NOTES,
    FIELD_FREQ, FIELD_DATE, FIELD_TIME,
    FIELD_TIME_OFF, FIELD_STATION_CALLSIGN, FIELD_QTH,
    FIELD_WORKED_OPERATOR_CALLSIGN, FIELD_WORKED_NAME,
    FIELD_WORKED_GRID, FIELD_WORKED_COUNTRY, FIELD_WORKED_DXCC,
    FIELD_WORKED_CQ_ZONE, FIELD_WORKED_ITU_ZONE, FIELD_WORKED_CONTINENT,
    FIELD_TX_POWER, FIELD_SUBMODE, FIELD_CONTEST_ID,
    FIELD_SERIAL_SENT, FIELD_SERIAL_RCVD,
    FIELD_EXCHANGE_SENT, FIELD_EXCHANGE_RCVD,
    FIELD_PROP_MODE, FIELD_SAT_NAME, FIELD_SAT_MODE,
    FIELD_IOTA, FIELD_ARRL_SECTION, FIELD_WORKED_STATE, FIELD_WORKED_COUNTY,
    FIELD_SKCC,
    FIELD_QSL_SENT_STATUS, FIELD_QSL_SENT_DATE,
    FIELD_QSL_RCVD_STATUS, FIELD_QSL_RCVD_DATE,
    FIELD_LOTW_SENT, FIELD_LOTW_RCVD,
    FIELD_EQSL_SENT, FIELD_EQSL_RCVD,
    FIELD_QRZ_LOG_ID, FIELD_QRZ_BOOK_ID,
    FIELD_SNAPSHOT_STATION_CALLSIGN, FIELD_SNAPSHOT_OPERATOR_CALLSIGN,
    FIELD_SNAPSHOT_PROFILE, FIELD_SNAPSHOT_OPERATOR_NAME,
    FIELD_SNAPSHOT_GRID, FIELD_SNAPSHOT_COUNTRY,
    FIELD_SNAPSHOT_STATE, FIELD_SNAPSHOT_COUNTY,
    FIELD_SNAPSHOT_ARRL_SECTION, FIELD_SNAPSHOT_DXCC,
    FIELD_SNAPSHOT_CQ_ZONE, FIELD_SNAPSHOT_ITU_ZONE,
    FIELD_SNAPSHOT_LATITUDE, FIELD_SNAPSHOT_LONGITUDE,
    FIELD_CW_RX_WPM, FIELD_CW_TRANSCRIPT,
    FIELD_LOCAL_ID, FIELD_SYNC_STATUS, FIELD_CREATED_AT,
    FIELD_UPDATED_AT, FIELD_EXTRA_FIELDS,
    FIELD_COUNT
};

int qsr_test_ui_text_to_wide(const char *text, wchar_t *wbuf, int wbuf_len);
UINT qsr_test_ui_text_codepage(void);
void qsr_test_reset_state(void);
void qsr_test_set_backend_ffi(struct QsrClient *client, fn_qsr_log_qso log_qso_fn, fn_qsr_update_qso update_qso_fn);
void qsr_test_set_log_in_progress(int active);
void qsr_test_set_backend_ffi_get_delete_weather(struct QsrClient *client, fn_qsr_get_qso get_qso_fn, fn_qsr_delete_qso delete_qso_fn, fn_qsr_get_space_weather get_space_weather_fn);
void qsr_test_set_form_basics(const char *callsign, const char *date, const char *time_str);
void qsr_test_capture_submitted_form(void);
void qsr_test_complete_log(int success);
const char *qsr_test_get_callsign(void);
void qsr_test_set_automatic_timestamp(const char *date, const char *time_str);
const char *qsr_test_get_date_field(void);
const char *qsr_test_get_time_field(void);
void qsr_test_insert_char(enum Field field, char ch);
void qsr_test_select_all_field(enum Field field);
void qsr_test_set_band_mode_indices(int band_idx, int mode_idx);
void qsr_test_set_freq_field(const char *freq);
void qsr_test_set_selected_recent_qso(const char *local_id, const char *callsign);
void qsr_test_set_focused_field(enum Field field);
void qsr_test_set_rig_enabled(int enabled);
void qsr_test_apply_rig_result(int connected, const char *freq_display, const char *freq_mhz, const char *band, const char *mode);
const char *qsr_test_get_freq_field(void);
const char *qsr_test_get_rst_sent(void);
const char *qsr_test_get_worked_grid(void);
void qsr_test_clear_lookup(void);
void qsr_test_load_signed_report(void);
void qsr_test_load_report(const char *report);
int qsr_test_ffi_reports_supported(void);
void qsr_test_load_detail_values(const char *band, const char *mode);
const char *qsr_test_get_rst_rcvd(void);
int qsr_test_needs_band_or_mode_selection(void);
void qsr_test_select_next_value(enum Field field);
void qsr_test_set_time_off(const char *value);
const char *qsr_test_get_status(void);
int qsr_test_freq_field_width_chars(void);
unsigned long long qsr_test_parse_freq_hz(const char *freq);
int qsr_test_frequency_is_valid(const char *freq);
int qsr_test_optional_u32_is_valid(const char *text);
void qsr_test_invoke_log_qso(void);
void qsr_test_invoke_load_selected_qso(void);
void qsr_test_invoke_delete_selected_qso(void);
void qsr_test_invoke_fetch_space_weather(void);
unsigned qsr_test_get_lookup_generation(void);
const char *qsr_test_get_last_looked_up(void);
int qsr_test_lookup_retry_scheduled(void);
const char *qsr_test_lookup_error(void);
int qsr_test_lookup_not_found(void);
unsigned qsr_test_lookup_retry_delay(void);
int qsr_test_lookup_retry_waits_until_deadline(void);
void qsr_test_set_lookup_in_progress(int active);
int qsr_test_lookup_in_progress(void);
int qsr_test_pending_debounce_survives_inflight(void);
void qsr_test_run_ffi_lookup(struct QsrClient *client, fn_qsr_lookup lookup_fn, const char *callsign);
void qsr_test_apply_lookup_failure(const char *callsign, unsigned generation);
void qsr_test_clear_form(void);
void qsr_test_apply_lookup_result(const char *callsign, unsigned generation, int has_data);
int qsr_test_qso_duration_seconds(const char *time_on, const char *time_off);
int qsr_test_advanced_tab_for_field(enum Field field);
const char *qsr_test_advanced_tab_name(int tab);
int qsr_test_advanced_tab_field_count(int tab);
const char *qsr_test_advanced_field_label(enum Field field);
int qsr_test_get_advanced_tab(void);
void qsr_test_set_advanced_tab(int tab);
void qsr_test_cycle_advanced_tab(int delta);
int qsr_test_advanced_view_enabled(void);
void qsr_test_set_qso_list_focused(int focused);
void qsr_test_toggle_advanced_view(void);

static HANDLE g_log_entered = NULL;
static HANDLE g_release_log = NULL;
static HANDLE g_load_entered = NULL;
static HANDLE g_release_load = NULL;
static HANDLE g_delete_entered = NULL;
static HANDLE g_release_delete = NULL;
static HANDLE g_weather_entered = NULL;
static HANDLE g_release_weather = NULL;

static int32_t __cdecl stub_log_qso(struct QsrClient *client, const struct QsrLogQsoRequest *req, struct QsrLogQsoResult *res)
{
    (void)client;
    (void)req;
    (void)res;
    SetEvent(g_log_entered);
    WaitForSingleObject(g_release_log, 3000);
    return 0;
}

static int32_t __cdecl stub_update_qso(struct QsrClient *client, const struct QsrUpdateQsoRequest *req)
{
    (void)client;
    (void)req;
    return 0;
}

static int32_t __cdecl stub_get_qso(struct QsrClient *client, const char *local_id, struct QsrQsoDetail *detail)
{
    (void)client;
    (void)local_id;
    (void)detail;
    SetEvent(g_load_entered);
    WaitForSingleObject(g_release_load, 3000);
    return 0;
}

static int32_t __cdecl stub_delete_qso(struct QsrClient *client, const char *local_id)
{
    (void)client;
    (void)local_id;
    SetEvent(g_delete_entered);
    WaitForSingleObject(g_release_delete, 3000);
    return 0;
}

static int32_t __cdecl stub_get_space_weather(struct QsrClient *client, struct QsrSpaceWeather *sw)
{
    (void)client;
    (void)sw;
    SetEvent(g_weather_entered);
    WaitForSingleObject(g_release_weather, 3000);
    return 0;
}

static unsigned __stdcall invoke_log_thread(void *arg)
{
    (void)arg;
    qsr_test_invoke_log_qso();
    return 0;
}

static unsigned __stdcall invoke_load_thread(void *arg)
{
    (void)arg;
    qsr_test_invoke_load_selected_qso();
    return 0;
}

static unsigned __stdcall invoke_delete_thread(void *arg)
{
    (void)arg;
    qsr_test_invoke_delete_selected_qso();
    return 0;
}

static unsigned __stdcall invoke_weather_thread(void *arg)
{
    (void)arg;
    qsr_test_invoke_fetch_space_weather();
    return 0;
}

static int fail(const char *msg)
{
    fprintf(stderr, "FAIL: %s\n", msg);
    return 1;
}

static int test_issue_262_utf8_conversion(void)
{
    if (qsr_test_ui_text_codepage() != CP_UTF8) {
        return fail("UI text conversion is not using CP_UTF8");
    }
    wchar_t wbuf[64];
    int wlen = qsr_test_ui_text_to_wide("caf\xC3\xA9", wbuf, 64);
    if (wlen <= 4) {
        return fail("UTF-8 conversion returned no content");
    }
    if (wbuf[0] != L'c' || wbuf[1] != L'a' || wbuf[2] != L'f' || wbuf[3] != 0x00E9) {
        return fail("UTF-8 text was not converted correctly in UI path");
    }
    return 0;
}

static int test_issue_199_rig_tuning_updates_freq_field(void)
{
    qsr_test_reset_state();
    qsr_test_set_rig_enabled(1);
    qsr_test_set_form_basics("K1ABC", "2026-01-02", "03:04");
    qsr_test_set_band_mode_indices(0, 0);
    qsr_test_set_focused_field(FIELD_CALLSIGN);
    qsr_test_set_freq_field("14.000.000");

    qsr_test_apply_rig_result(1, "14.225.123", "14.225123", "20M", "SSB");

    if (strcmp(qsr_test_get_freq_field(), "14.225.123") != 0) {
        return fail("Rig tuning did not refresh frequency field while callsign was populated");
    }
    return 0;
}

static int test_rig_poll_preserves_manual_frequency_and_report(void)
{
    qsr_test_reset_state();
    qsr_test_set_rig_enabled(1);
    qsr_test_select_all_field(FIELD_FREQ);
    qsr_test_insert_char(FIELD_FREQ, '7');
    qsr_test_select_all_field(FIELD_RST_SENT);
    qsr_test_insert_char(FIELD_RST_SENT, '4');
    qsr_test_set_focused_field(FIELD_CALLSIGN);
    qsr_test_apply_rig_result(1, "14.225.123", "14.225123", "20M", "SSB");
    if (strcmp(qsr_test_get_freq_field(), "7") != 0) return fail("rig replaced manual frequency");
    if (strcmp(qsr_test_get_rst_sent(), "4") != 0) return fail("rig replaced manual report");
    return 0;
}

static int test_lookup_preserves_manual_grid(void)
{
    qsr_test_reset_state();
    qsr_test_set_form_basics("K1ABC", "2026-01-02", "03:04");
    qsr_test_select_all_field(FIELD_WORKED_GRID);
    qsr_test_insert_char(FIELD_WORKED_GRID, 'X');
    qsr_test_apply_lookup_result("K1ABC", qsr_test_get_lookup_generation(), 1);
    if (strcmp(qsr_test_get_worked_grid(), "X") != 0) return fail("lookup replaced manual grid");
    qsr_test_clear_lookup();
    if (strcmp(qsr_test_get_worked_grid(), "X") != 0) return fail("callsign edit cleared manual grid");
    return 0;
}

static int test_failed_lookup_shows_error_and_schedules_retry(void)
{
    qsr_test_reset_state();
    qsr_test_set_form_basics("K1ABC", "2026-01-02", "03:04");
    qsr_test_apply_lookup_failure("K1ABC", qsr_test_get_lookup_generation());
    if (qsr_test_get_last_looked_up()[0]) return fail("failed lookup marked callsign complete");
    if (!qsr_test_lookup_error()[0]) return fail("failed lookup did not show an error");
    if (!qsr_test_lookup_retry_scheduled()) return fail("failed lookup did not schedule retry");
    if (qsr_test_lookup_retry_delay() != 2000) return fail("lookup retry did not start with a bounded delay");
    if (!qsr_test_lookup_retry_waits_until_deadline()) return fail("lookup retry did not honor its deadline");
    qsr_test_apply_lookup_failure("K1ABC", qsr_test_get_lookup_generation());
    if (qsr_test_lookup_retry_delay() != 4000) return fail("lookup retry did not back off");
    qsr_test_apply_lookup_result("K1ABC", qsr_test_get_lookup_generation(), 1);
    if (qsr_test_lookup_retry_delay() != 0) return fail("successful lookup did not clear retry delay");
    return 0;
}

static int32_t failing_lookup(struct QsrClient *client, const char *callsign, struct QsrLookupResult *result)
{
    (void)client;
    (void)callsign;
    (void)result;
    return -1;
}

static int32_t not_found_lookup(struct QsrClient *client, const char *callsign, struct QsrLookupResult *result)
{
    (void)client;
    (void)callsign;
    result->not_found = 1;
    return 0;
}

static int test_ffi_lookup_unavailable_or_failed_retries(void)
{
    qsr_test_reset_state();
    qsr_test_set_form_basics("K1ABC", "2026-01-02", "03:04");
    qsr_test_run_ffi_lookup(NULL, failing_lookup, "K1ABC");
    if (!qsr_test_lookup_error()[0] || !qsr_test_lookup_retry_scheduled() || qsr_test_get_last_looked_up()[0])
        return fail("unavailable FFI lookup was treated as complete");

    qsr_test_reset_state();
    qsr_test_set_form_basics("K1ABC", "2026-01-02", "03:04");
    qsr_test_run_ffi_lookup((struct QsrClient *)1, failing_lookup, "K1ABC");
    if (!qsr_test_lookup_error()[0] || !qsr_test_lookup_retry_scheduled() || qsr_test_get_last_looked_up()[0])
        return fail("failed FFI lookup was treated as complete");

    qsr_test_reset_state();
    qsr_test_set_form_basics("K1ABC", "2026-01-02", "03:04");
    qsr_test_run_ffi_lookup((struct QsrClient *)1, not_found_lookup, "K1ABC");
    if (qsr_test_lookup_error()[0] || qsr_test_lookup_retry_scheduled() ||
        strcmp(qsr_test_get_last_looked_up(), "K1ABC") != 0)
        return fail("not-found lookup did not complete normally");
    return 0;
}

static int test_clear_form_resets_lookup_status(void)
{
    qsr_test_reset_state();
    qsr_test_set_form_basics("K1ABC", "2026-01-02", "03:04");
    qsr_test_apply_lookup_failure("K1ABC", qsr_test_get_lookup_generation());
    if (!qsr_test_lookup_error()[0]) return fail("lookup failure was not recorded");
    qsr_test_clear_form();
    if (qsr_test_lookup_error()[0]) return fail("clear form retained lookup failure");

    qsr_test_set_form_basics("K1ABC", "2026-01-02", "03:04");
    qsr_test_run_ffi_lookup((struct QsrClient *)1, not_found_lookup, "K1ABC");
    if (!qsr_test_lookup_not_found()) return fail("lookup not-found was not recorded");
    qsr_test_clear_form();
    if (qsr_test_lookup_not_found()) return fail("clear form retained lookup not-found");
    return 0;
}

static int test_obsolete_lookup_failure_does_not_retry(void)
{
    qsr_test_reset_state();
    qsr_test_set_form_basics("K1OLD", "2026-01-02", "03:04");
    unsigned old_generation = qsr_test_get_lookup_generation();
    qsr_test_set_lookup_in_progress(1);
    qsr_test_clear_lookup();
    if (qsr_test_lookup_in_progress()) return fail("new callsign was blocked by obsolete lookup");
    qsr_test_set_form_basics("K1NEW", NULL, NULL);
    qsr_test_set_lookup_in_progress(1);
    qsr_test_apply_lookup_failure("K1OLD", old_generation);
    if (qsr_test_lookup_error()[0] || qsr_test_lookup_retry_scheduled() || !qsr_test_lookup_in_progress())
        return fail("obsolete lookup failure changed current lookup state");
    if (!qsr_test_pending_debounce_survives_inflight())
        return fail("pending debounce was lost while lookup was in flight");
    return 0;
}

static int test_portable_lookup_does_not_fill_grid(void)
{
    qsr_test_reset_state();
    qsr_test_set_form_basics("W1AW/8", "2026-01-02", "03:04");
    qsr_test_apply_lookup_result("W1AW/8", qsr_test_get_lookup_generation(), 1);
    if (qsr_test_get_worked_grid()[0]) return fail("portable lookup filled home grid");
    qsr_test_select_all_field(FIELD_WORKED_GRID);
    qsr_test_insert_char(FIELD_WORKED_GRID, 'X');
    qsr_test_apply_lookup_result("W1AW/8", qsr_test_get_lookup_generation(), 1);
    return strcmp(qsr_test_get_worked_grid(), "X") == 0 ? 0 : fail("portable lookup replaced manual grid");
}

static int test_invalid_end_time_keeps_draft(void)
{
    qsr_test_reset_state();
    qsr_test_set_form_basics("K1ABC", "2026-01-02", "03:04");
    qsr_test_set_time_off("25:61");
    qsr_test_invoke_log_qso();
    if (strstr(qsr_test_get_status(), "Invalid end time") == NULL) return fail("invalid end time was not reported");
    return 0;
}

static int test_invalid_frequency_keeps_draft(void)
{
    const char *invalid[] = {"bad", "14.2junk", "0", "-1", "14.999.9999"};
    for (size_t i = 0; i < sizeof(invalid) / sizeof(invalid[0]); i++) {
        qsr_test_reset_state();
        qsr_test_set_form_basics("K1ABC", "2026-01-02", "03:04");
        qsr_test_set_freq_field(invalid[i]);
        qsr_test_invoke_log_qso();
        if (strstr(qsr_test_get_status(), "Invalid frequency") == NULL)
            return fail("invalid frequency was not reported");
        if (strcmp(qsr_test_get_callsign(), "K1ABC") != 0)
            return fail("invalid frequency cleared the draft");
    }
    return 0;
}

static int test_invalid_numeric_fields_report_the_field_and_keep_draft(void)
{
    const struct { enum Field field; const char *value; const char *label; } cases[] = {
        {FIELD_WORKED_DXCC, "4294967296", "DXCC"},
        {FIELD_WORKED_CQ_ZONE, "-1", "CQ zone"},
        {FIELD_WORKED_ITU_ZONE, "1x", "ITU zone"},
        {FIELD_CW_RX_WPM, "abc", "CW"},
    };
    for (size_t i = 0; i < sizeof(cases) / sizeof(cases[0]); i++) {
        qsr_test_reset_state();
        qsr_test_set_backend_ffi((struct QsrClient *)0x1, stub_log_qso, stub_update_qso);
        qsr_test_set_log_in_progress(1);
        qsr_test_set_form_basics("K1ABC", "2026-01-02", "03:04");
        qsr_test_select_all_field(cases[i].field);
        for (const char *p = cases[i].value; *p; p++) qsr_test_insert_char(cases[i].field, *p);
        qsr_test_invoke_log_qso();
        if (!strstr(qsr_test_get_status(), cases[i].label)) return fail("invalid numeric field was not identified");
        if (strcmp(qsr_test_get_callsign(), "K1ABC") != 0) return fail("invalid numeric field cleared the draft");
    }
    return 0;
}

static int test_optional_uint_validation_matches_ffi(void)
{
    const char *valid[] = {"", "0", "00", "+0", "+3", "4294967295", "+4294967295"};
    const char *invalid[] = {"+", "-0", "-1", " 1", "1 ", "1x", "++1", "4294967296"};
    for (size_t i = 0; i < sizeof(valid) / sizeof(valid[0]); i++)
        if (!qsr_test_optional_u32_is_valid(valid[i])) return fail("valid optional integer rejected");
    for (size_t i = 0; i < sizeof(invalid) / sizeof(invalid[0]); i++)
        if (qsr_test_optional_u32_is_valid(invalid[i])) return fail("invalid optional integer accepted");
    return 0;
}

static int test_changed_signed_report_is_rejected(void)
{
    qsr_test_reset_state();
    qsr_test_set_backend_ffi((struct QsrClient *)0x1, stub_log_qso, stub_update_qso);
    qsr_test_load_signed_report();
    if (!qsr_test_ffi_reports_supported()) return fail("unchanged signed report was rejected");
    qsr_test_select_all_field(FIELD_RST_SENT);
    qsr_test_insert_char(FIELD_RST_SENT, '-');
    qsr_test_insert_char(FIELD_RST_SENT, '1');
    qsr_test_insert_char(FIELD_RST_SENT, '1');
    qsr_test_invoke_log_qso();
    if (strstr(qsr_test_get_status(), "report") == NULL)
        return fail("changed signed report was not rejected");
    return 0;
}

static int test_changed_raw_report_is_rejected(void)
{
    qsr_test_reset_state();
    qsr_test_set_backend_ffi((struct QsrClient *)0x1, stub_log_qso, stub_update_qso);
    qsr_test_load_report("599A");
    if (!qsr_test_ffi_reports_supported()) return fail("unchanged raw report was rejected");
    qsr_test_select_all_field(FIELD_RST_SENT);
    qsr_test_insert_char(FIELD_RST_SENT, '5');
    qsr_test_insert_char(FIELD_RST_SENT, '9');
    qsr_test_insert_char(FIELD_RST_SENT, '9');
    qsr_test_insert_char(FIELD_RST_SENT, 'B');
    qsr_test_invoke_log_qso();
    if (strstr(qsr_test_get_status(), "report") == NULL)
        return fail("changed raw report was not rejected");
    return 0;
}

static int test_unsupported_band_or_mode_blocks_save(void)
{
    const char *bands[] = {"UNKNOWN", "20M"};
    const char *modes[] = {"SSB", "UNKNOWN"};
    for (int i = 0; i < 2; i++) {
        qsr_test_reset_state();
        qsr_test_load_detail_values(bands[i], modes[i]);
        qsr_test_invoke_log_qso();
        if (strstr(qsr_test_get_status(), "unsupported") == NULL)
            return fail("unsupported band or mode did not block save");
        qsr_test_select_next_value(i == 0 ? FIELD_BAND : FIELD_MODE);
        if (qsr_test_needs_band_or_mode_selection())
            return fail("explicit selection did not enable save");
    }
    return 0;
}

static int test_missing_frequency_and_reports_remain_empty(void)
{
    qsr_test_reset_state();
    qsr_test_load_detail_values("20M", "SSB");
    if (qsr_test_get_freq_field()[0] || qsr_test_get_rst_sent()[0] || qsr_test_get_rst_rcvd()[0])
        return fail("loading a QSO added missing frequency or reports");
    return 0;
}

static int test_valid_frequency_forms_are_accepted(void)
{
    const char *valid[] = {"", "   ", "14.225", "14.225.123", "14.225.12", "146.520.000"};
    for (size_t i = 0; i < sizeof(valid) / sizeof(valid[0]); i++) {
        if (!qsr_test_frequency_is_valid(valid[i])) return fail("valid frequency was rejected");
    }
    return 0;
}

static int test_engine_managed_field_rejects_edits(void)
{
    qsr_test_reset_state();
    qsr_test_select_all_field(FIELD_SNAPSHOT_GRID);
    qsr_test_insert_char(FIELD_SNAPSHOT_GRID, 'X');
    if (strstr(qsr_test_get_status(), "managed by the engine") == NULL)
        return fail("engine-managed field accepted input");
    return 0;
}

static int test_freq_field_fits_vhf_radio_style_frequency(void)
{
    if (qsr_test_freq_field_width_chars() < 12) {
        return fail("Frequency field is too narrow for 146.520.000 style values");
    }
    return 0;
}

static int test_legacy_two_digit_radio_frequency_tail_still_parses(void)
{
    if (qsr_test_parse_freq_hz("14.225.12") != 14225120ULL) {
        return fail("Legacy two-digit radio frequency tail did not parse as tens of Hz");
    }
    return 0;
}

static int test_failed_save_preserves_form(void)
{
    qsr_test_reset_state();
    qsr_test_set_form_basics("K1FIRST", "2026-01-02", "03:04");
    qsr_test_capture_submitted_form();
    qsr_test_complete_log(0);
    return strcmp(qsr_test_get_callsign(), "K1FIRST") == 0 ? 0 : fail("failed save cleared the draft");
}

static int test_completed_save_preserves_new_draft(void)
{
    qsr_test_reset_state();
    qsr_test_set_form_basics("K1FIRST", "2026-01-02", "03:04");
    qsr_test_capture_submitted_form();
    qsr_test_set_form_basics("K1NEXT", NULL, NULL);
    qsr_test_complete_log(1);
    return strcmp(qsr_test_get_callsign(), "K1NEXT") == 0 ? 0 : fail("save completion cleared a newer draft");
}

static int test_completed_save_clears_unchanged_form(void)
{
    qsr_test_reset_state();
    qsr_test_set_form_basics("K1FIRST", "2026-01-02", "03:04");
    qsr_test_capture_submitted_form();
    qsr_test_complete_log(1);
    return qsr_test_get_callsign()[0] == 0 ? 0 : fail("successful save did not clear the saved draft");
}

static int test_completed_save_keeps_manual_frequency_without_rig(void)
{
    qsr_test_reset_state();
    qsr_test_set_rig_enabled(0);
    qsr_test_set_form_basics("K1FIRST", "2026-01-02", "03:04");
    qsr_test_set_freq_field("14.074.123");
    qsr_test_capture_submitted_form();
    qsr_test_complete_log(1);
    if (qsr_test_get_callsign()[0]) return fail("successful save retained callsign");
    if (strcmp(qsr_test_get_freq_field(), "14.074.123") != 0) return fail("successful save reset manual frequency");
    qsr_test_clear_form();
    return strcmp(qsr_test_get_freq_field(), "14.225.000") == 0 ? 0 : fail("explicit clear did not reset frequency");
}

static int test_lookup_during_save_does_not_keep_saved_form(void)
{
    qsr_test_reset_state();
    qsr_test_set_form_basics("K1FIRST", "2026-01-02", "03:04");
    qsr_test_capture_submitted_form();
    qsr_test_apply_lookup_result("K1FIRST", qsr_test_get_lookup_generation(), 1);
    qsr_test_complete_log(1);
    return qsr_test_get_callsign()[0] == 0 ? 0 : fail("lookup kept a saved draft open");
}

static int test_lookup_during_save_preserves_a_new_draft(void)
{
    qsr_test_reset_state();
    qsr_test_set_form_basics("K1FIRST", "2026-01-02", "03:04");
    qsr_test_capture_submitted_form();
    qsr_test_set_form_basics("K1NEXT", NULL, NULL);
    qsr_test_apply_lookup_result("K1NEXT", qsr_test_get_lookup_generation(), 1);
    qsr_test_complete_log(1);
    return strcmp(qsr_test_get_callsign(), "K1NEXT") == 0 ? 0 : fail("lookup caused a new draft to be cleared");
}

static int test_issue_263_log_is_non_blocking(void)
{
    qsr_test_reset_state();
    qsr_test_set_form_basics("K1ABC", "2026-01-02", "03:04");
    qsr_test_set_band_mode_indices(0, 0);
    qsr_test_set_backend_ffi((struct QsrClient *)0x1, stub_log_qso, stub_update_qso);

    g_log_entered = CreateEventW(NULL, TRUE, FALSE, NULL);
    g_release_log = CreateEventW(NULL, TRUE, FALSE, NULL);
    if (!g_log_entered || !g_release_log) {
        return fail("failed to create test events");
    }

    uintptr_t tid = _beginthreadex(NULL, 0, invoke_log_thread, NULL, 0, NULL);
    if (!tid) {
        return fail("failed to start log invocation thread");
    }
    HANDLE thread = (HANDLE)tid;

    if (WaitForSingleObject(g_log_entered, 3000) != WAIT_OBJECT_0) {
        return fail("log backend call was not invoked");
    }

    DWORD wait = WaitForSingleObject(thread, 100);
    SetEvent(g_release_log);
    WaitForSingleObject(thread, 3000);
    CloseHandle(thread);
    CloseHandle(g_log_entered);
    CloseHandle(g_release_log);

    if (wait != WAIT_OBJECT_0) {
        return fail("LogQso blocked caller while backend call was in flight");
    }

    return 0;
}

static int test_issue_263_load_selected_qso_is_non_blocking(void)
{
    qsr_test_reset_state();
    qsr_test_set_selected_recent_qso("load-1", "K1ABC");
    qsr_test_set_backend_ffi_get_delete_weather((struct QsrClient *)0x1, stub_get_qso, NULL, NULL);

    g_load_entered = CreateEventW(NULL, TRUE, FALSE, NULL);
    g_release_load = CreateEventW(NULL, TRUE, FALSE, NULL);
    if (!g_load_entered || !g_release_load) {
        return fail("failed to create load test events");
    }

    uintptr_t tid = _beginthreadex(NULL, 0, invoke_load_thread, NULL, 0, NULL);
    if (!tid) {
        return fail("failed to start load invocation thread");
    }
    HANDLE thread = (HANDLE)tid;

    if (WaitForSingleObject(g_load_entered, 3000) != WAIT_OBJECT_0) {
        return fail("load backend call was not invoked");
    }

    DWORD wait = WaitForSingleObject(thread, 100);
    SetEvent(g_release_load);
    WaitForSingleObject(thread, 3000);
    CloseHandle(thread);
    CloseHandle(g_load_entered);
    CloseHandle(g_release_load);

    if (wait != WAIT_OBJECT_0) {
        return fail("LoadSelectedQso blocked caller while backend call was in flight");
    }
    return 0;
}

static int test_issue_263_delete_selected_qso_is_non_blocking(void)
{
    qsr_test_reset_state();
    qsr_test_set_selected_recent_qso("delete-1", "K1ABC");
    qsr_test_set_backend_ffi_get_delete_weather((struct QsrClient *)0x1, NULL, stub_delete_qso, NULL);

    g_delete_entered = CreateEventW(NULL, TRUE, FALSE, NULL);
    g_release_delete = CreateEventW(NULL, TRUE, FALSE, NULL);
    if (!g_delete_entered || !g_release_delete) {
        return fail("failed to create delete test events");
    }

    uintptr_t tid = _beginthreadex(NULL, 0, invoke_delete_thread, NULL, 0, NULL);
    if (!tid) {
        return fail("failed to start delete invocation thread");
    }
    HANDLE thread = (HANDLE)tid;

    if (WaitForSingleObject(g_delete_entered, 3000) != WAIT_OBJECT_0) {
        return fail("delete backend call was not invoked");
    }

    DWORD wait = WaitForSingleObject(thread, 100);
    SetEvent(g_release_delete);
    WaitForSingleObject(thread, 3000);
    CloseHandle(thread);
    CloseHandle(g_delete_entered);
    CloseHandle(g_release_delete);

    if (wait != WAIT_OBJECT_0) {
        return fail("DeleteSelectedQso blocked caller while backend call was in flight");
    }
    return 0;
}

static int test_issue_263_fetch_space_weather_is_non_blocking(void)
{
    qsr_test_reset_state();
    qsr_test_set_backend_ffi_get_delete_weather((struct QsrClient *)0x1, NULL, NULL, stub_get_space_weather);

    g_weather_entered = CreateEventW(NULL, TRUE, FALSE, NULL);
    g_release_weather = CreateEventW(NULL, TRUE, FALSE, NULL);
    if (!g_weather_entered || !g_release_weather) {
        return fail("failed to create weather test events");
    }

    uintptr_t tid = _beginthreadex(NULL, 0, invoke_weather_thread, NULL, 0, NULL);
    if (!tid) {
        return fail("failed to start weather invocation thread");
    }
    HANDLE thread = (HANDLE)tid;

    if (WaitForSingleObject(g_weather_entered, 3000) != WAIT_OBJECT_0) {
        return fail("space weather backend call was not invoked");
    }

    DWORD wait = WaitForSingleObject(thread, 100);
    SetEvent(g_release_weather);
    WaitForSingleObject(thread, 3000);
    CloseHandle(thread);
    CloseHandle(g_weather_entered);
    CloseHandle(g_release_weather);

    if (wait != WAIT_OBJECT_0) {
        return fail("FetchSpaceWeather blocked caller while backend call was in flight");
    }
    return 0;
}

static int test_issue_330_lookup_re_fires_after_esc_clear(void)
{
    /* Issue #330: after the first lookup completes, pressing Esc to clear
       the form must allow a subsequent typed callsign to re-trigger a
       lookup. The original bug was a race: an in-flight (or just-completed)
       lookup result would land after Esc and re-populate last_looked_up,
       causing the debounce check (callsign != last_looked_up) to skip
       the next lookup when the same callsign was retyped. */
    qsr_test_reset_state();

    qsr_test_set_form_basics("W1AW", NULL, NULL);
    unsigned gen0 = qsr_test_get_lookup_generation();

    /* Simulate the first lookup completing. */
    qsr_test_apply_lookup_result("W1AW", gen0, 1);
    if (strcmp(qsr_test_get_last_looked_up(), "W1AW") != 0) {
        return fail("first lookup did not record last_looked_up");
    }

    /* User presses Esc — form is cleared. Generation must advance so any
       result still in flight from the previous lookup is discarded. */
    qsr_test_clear_form();
    if (qsr_test_get_lookup_generation() == gen0) {
        return fail("ClearForm did not advance lookup generation");
    }
    if (qsr_test_get_last_looked_up()[0] != 0) {
        return fail("ClearForm did not reset last_looked_up");
    }

    /* User retypes the same callsign. */
    qsr_test_set_form_basics("W1AW", NULL, NULL);

    /* A stale lookup carrying the OLD generation lands now (the in-flight
       thread that started before Esc finally completed). It must be
       ignored — otherwise it would set last_looked_up to "W1AW" and the
       next debounce tick would skip the new lookup. */
    qsr_test_apply_lookup_result("W1AW", gen0, 1);
    if (qsr_test_get_last_looked_up()[0] != 0) {
        return fail("stale lookup result was not discarded after ClearForm");
    }

    /* A fresh lookup with the current generation is accepted. */
    unsigned gen1 = qsr_test_get_lookup_generation();
    qsr_test_apply_lookup_result("W1AW", gen1, 1);
    if (strcmp(qsr_test_get_last_looked_up(), "W1AW") != 0) {
        return fail("fresh lookup result was not applied after ClearForm");
    }
    return 0;
}

static int test_new_callsign_refreshes_automatic_timestamp(void)
{
    SYSTEMTIME before;
    SYSTEMTIME after;
    char before_date[16];
    char before_time[16];
    char after_date[16];
    char after_time[16];

    qsr_test_reset_state();
    qsr_test_set_automatic_timestamp("2020-01-02", "03:04");
    GetSystemTime(&before);
    qsr_test_insert_char(FIELD_CALLSIGN, 'K');
    GetSystemTime(&after);

    snprintf(before_date, sizeof(before_date), "%04d-%02d-%02d",
             (int)before.wYear, (int)before.wMonth, (int)before.wDay);
    snprintf(before_time, sizeof(before_time), "%02d:%02d",
             (int)before.wHour, (int)before.wMinute);
    snprintf(after_date, sizeof(after_date), "%04d-%02d-%02d",
             (int)after.wYear, (int)after.wMonth, (int)after.wDay);
    snprintf(after_time, sizeof(after_time), "%02d:%02d",
             (int)after.wHour, (int)after.wMinute);

    int matches_before =
        strcmp(qsr_test_get_date_field(), before_date) == 0 &&
        strcmp(qsr_test_get_time_field(), before_time) == 0;
    int matches_after =
        strcmp(qsr_test_get_date_field(), after_date) == 0 &&
        strcmp(qsr_test_get_time_field(), after_time) == 0;
    if (!matches_before && !matches_after) {
        return fail("new callsign did not refresh the automatic timestamp");
    }
    return 0;
}

static int test_replacing_selected_callsign_refreshes_automatic_timestamp(void)
{
    qsr_test_reset_state();
    qsr_test_set_form_basics("OLD", NULL, NULL);
    qsr_test_set_automatic_timestamp("2020-01-02", "03:04");
    qsr_test_select_all_field(FIELD_CALLSIGN);
    qsr_test_insert_char(FIELD_CALLSIGN, 'K');

    if (strcmp(qsr_test_get_date_field(), "2020-01-02") == 0 &&
        strcmp(qsr_test_get_time_field(), "03:04") == 0) {
        return fail("selected callsign replacement kept the stale timestamp");
    }
    return 0;
}

static int test_new_callsign_preserves_manual_timestamp(void)
{
    qsr_test_reset_state();
    qsr_test_set_form_basics(NULL, "2020-01-02", "03:04");
    qsr_test_insert_char(FIELD_CALLSIGN, 'K');

    if (strcmp(qsr_test_get_date_field(), "2020-01-02") != 0 ||
        strcmp(qsr_test_get_time_field(), "03:04") != 0) {
        return fail("new callsign replaced a manual timestamp");
    }
    return 0;
}

static int test_issue_329_qso_duration_uses_time_off(void)
{
    /* Normal case: 03:04 -> 03:19 = 15 minutes */
    int d = qsr_test_qso_duration_seconds("03:04", "03:19");
    if (d != 15 * 60) {
        return fail("duration for 03:04 -> 03:19 was not 15 minutes");
    }

    /* Same minute */
    d = qsr_test_qso_duration_seconds("12:30", "12:30");
    if (d != 0) {
        return fail("duration for identical times was not zero");
    }

    /* Wrap across midnight: 23:55 -> 00:05 = 10 minutes */
    d = qsr_test_qso_duration_seconds("23:55", "00:05");
    if (d != 10 * 60) {
        return fail("duration that crosses midnight was not 10 minutes");
    }

    /* Empty / unset time_off should report no duration */
    d = qsr_test_qso_duration_seconds("12:00", "");
    if (d != -1) {
        return fail("missing time_off should yield -1");
    }

    /* Malformed input should report no duration */
    d = qsr_test_qso_duration_seconds("12:00", "bogus");
    if (d != -1) {
        return fail("malformed time_off should yield -1");
    }

    return 0;
}

static int test_win32_advanced_editor_uses_card_pages(void)
{
    if (strcmp(qsr_test_advanced_tab_name(0), "Core") != 0 ||
        strcmp(qsr_test_advanced_tab_name(1), "Lookup") != 0 ||
        strcmp(qsr_test_advanced_tab_name(2), "QSL") != 0 ||
        strcmp(qsr_test_advanced_tab_name(3), "Contest") != 0 ||
        strcmp(qsr_test_advanced_tab_name(4), "Station") != 0 ||
        strcmp(qsr_test_advanced_tab_name(5), "Transcript") != 0 ||
        strcmp(qsr_test_advanced_tab_name(6), "Metadata") != 0) {
        return fail("advanced editor tab names do not match the Avalonia card sections");
    }

    if (qsr_test_advanced_tab_for_field(FIELD_CALLSIGN) != 0 ||
        qsr_test_advanced_tab_for_field(FIELD_TIME_OFF) != 0) {
        return fail("core QSO fields are not grouped on the Core card page");
    }

    if (qsr_test_advanced_tab_for_field(FIELD_RST_SENT) != 0 ||
        qsr_test_advanced_tab_for_field(FIELD_TX_POWER) != 0 ||
        qsr_test_advanced_tab_for_field(FIELD_STATION_CALLSIGN) != 0 ||
        qsr_test_advanced_tab_for_field(FIELD_COMMENT) != 0) {
        return fail("core QSO fields are not grouped on the Core card page");
    }

    if (strcmp(qsr_test_advanced_field_label(FIELD_CALLSIGN), "Worked Call") != 0) {
        return fail("Core page does not label the primary callsign as the worked callsign");
    }

    if (qsr_test_advanced_tab_for_field(FIELD_WORKED_OPERATOR_CALLSIGN) != 1 ||
        qsr_test_advanced_tab_for_field(FIELD_WORKED_NAME) != 1 ||
        qsr_test_advanced_tab_for_field(FIELD_WORKED_GRID) != 1 ||
        qsr_test_advanced_tab_for_field(FIELD_WORKED_COUNTRY) != 1 ||
        qsr_test_advanced_tab_for_field(FIELD_WORKED_DXCC) != 1 ||
        qsr_test_advanced_tab_for_field(FIELD_WORKED_CQ_ZONE) != 1 ||
        qsr_test_advanced_tab_for_field(FIELD_WORKED_ITU_ZONE) != 1 ||
        qsr_test_advanced_tab_for_field(FIELD_WORKED_CONTINENT) != 1 ||
        qsr_test_advanced_tab_for_field(FIELD_WORKED_COUNTY) != 1 ||
        qsr_test_advanced_tab_for_field(FIELD_SKCC) != 1) {
        return fail("lookup fields are not grouped on the Lookup card page");
    }

    if (strcmp(qsr_test_advanced_field_label(FIELD_WORKED_OPERATOR_CALLSIGN), "Operator Call") != 0) {
        return fail("Lookup page still labels the operator callsign like the worked callsign");
    }

    if (qsr_test_advanced_tab_for_field(FIELD_QSL_SENT_STATUS) != 2 ||
        qsr_test_advanced_tab_for_field(FIELD_LOTW_SENT) != 2 ||
        qsr_test_advanced_tab_for_field(FIELD_QRZ_LOG_ID) != 2) {
        return fail("QSL fields are not grouped on the QSL card page");
    }

    if (qsr_test_advanced_tab_for_field(FIELD_EXCHANGE_RCVD) != 3 ||
        qsr_test_advanced_tab_for_field(FIELD_CONTEST_ID) != 3 ||
        qsr_test_advanced_tab_for_field(FIELD_SAT_NAME) != 3) {
        return fail("contest fields are not grouped on the Contest card page");
    }

    if (qsr_test_advanced_tab_for_field(FIELD_SNAPSHOT_GRID) != 4 ||
        qsr_test_advanced_tab_for_field(FIELD_SNAPSHOT_OPERATOR_NAME) != 4 ||
        qsr_test_advanced_tab_for_field(FIELD_SNAPSHOT_LATITUDE) != 4) {
        return fail("station fields are not grouped on the Station card page");
    }

    if (qsr_test_advanced_tab_for_field(FIELD_CW_RX_WPM) != 5 ||
        qsr_test_advanced_tab_for_field(FIELD_CW_TRANSCRIPT) != 5) {
        return fail("transcript fields are not grouped on the Transcript card page");
    }

    if (qsr_test_advanced_tab_for_field(FIELD_LOCAL_ID) != 6 ||
        qsr_test_advanced_tab_for_field(FIELD_EXTRA_FIELDS) != 6) {
        return fail("metadata fields are not grouped on the Metadata card page");
    }

    for (int tab = 0; tab < 7; tab++) {
        if (qsr_test_advanced_tab_name(tab) == NULL) {
            return fail("advanced editor card page is missing");
        }
    }

    for (int tab = 0; tab < 7; tab++) {
        if (qsr_test_advanced_tab_field_count(tab) <= 0) {
            return fail("advanced editor card page has no editable fields");
        }
    }

    return 0;
}

static int test_win32_advanced_editor_cycles_card_pages(void)
{
    qsr_test_reset_state();

    qsr_test_set_advanced_tab(0);
    qsr_test_cycle_advanced_tab(1);
    if (qsr_test_get_advanced_tab() != 1) {
        return fail("advanced editor next page shortcut did not advance");
    }

    qsr_test_cycle_advanced_tab(-1);
    if (qsr_test_get_advanced_tab() != 0) {
        return fail("advanced editor previous page shortcut did not go back");
    }

    qsr_test_cycle_advanced_tab(-1);
    if (qsr_test_get_advanced_tab() != 6) {
        return fail("advanced editor previous page shortcut did not wrap");
    }

    qsr_test_cycle_advanced_tab(1);
    if (qsr_test_get_advanced_tab() != 0) {
        return fail("advanced editor next page shortcut did not wrap");
    }

    return 0;
}

static int test_win32_f2_loads_selected_qso_for_advanced_edit(void)
{
    qsr_test_reset_state();
    qsr_test_set_selected_recent_qso("edit-1", "K1ABC");
    qsr_test_set_qso_list_focused(1);
    qsr_test_set_backend_ffi_get_delete_weather((struct QsrClient *)0x1, stub_get_qso, NULL, NULL);

    g_load_entered = CreateEventW(NULL, TRUE, FALSE, NULL);
    g_release_load = CreateEventW(NULL, TRUE, FALSE, NULL);
    if (!g_load_entered || !g_release_load) {
        return fail("failed to create F2 load test events");
    }

    qsr_test_toggle_advanced_view();

    if (!qsr_test_advanced_view_enabled()) {
        return fail("F2 did not open the advanced editor");
    }

    if (WaitForSingleObject(g_load_entered, 3000) != WAIT_OBJECT_0) {
        return fail("F2 from the QSO list did not load the selected QSO");
    }

    SetEvent(g_release_load);
    Sleep(50);
    CloseHandle(g_load_entered);
    CloseHandle(g_release_load);
    g_load_entered = NULL;
    g_release_load = NULL;

    return 0;
}

int main(void)
{
    int failures = 0;
    if (test_failed_save_preserves_form() != 0) failures++;
    if (test_completed_save_preserves_new_draft() != 0) failures++;
    if (test_completed_save_clears_unchanged_form() != 0) failures++;
    if (test_completed_save_keeps_manual_frequency_without_rig() != 0) failures++;
    if (test_lookup_during_save_does_not_keep_saved_form() != 0) failures++;
    if (test_lookup_during_save_preserves_a_new_draft() != 0) failures++;
    if (test_issue_262_utf8_conversion() != 0) failures++;
    if (test_issue_199_rig_tuning_updates_freq_field() != 0) failures++;
    if (test_rig_poll_preserves_manual_frequency_and_report() != 0) failures++;
    if (test_lookup_preserves_manual_grid() != 0) failures++;
    if (test_failed_lookup_shows_error_and_schedules_retry() != 0) failures++;
    if (test_ffi_lookup_unavailable_or_failed_retries() != 0) failures++;
    if (test_obsolete_lookup_failure_does_not_retry() != 0) failures++;
    if (test_clear_form_resets_lookup_status() != 0) failures++;
    if (test_portable_lookup_does_not_fill_grid() != 0) failures++;
    if (test_invalid_end_time_keeps_draft() != 0) failures++;
    if (test_invalid_frequency_keeps_draft() != 0) failures++;
    if (test_invalid_numeric_fields_report_the_field_and_keep_draft() != 0) failures++;
    if (test_optional_uint_validation_matches_ffi() != 0) failures++;
    if (test_changed_signed_report_is_rejected() != 0) failures++;
    if (test_changed_raw_report_is_rejected() != 0) failures++;
    if (test_unsupported_band_or_mode_blocks_save() != 0) failures++;
    if (test_missing_frequency_and_reports_remain_empty() != 0) failures++;
    if (test_valid_frequency_forms_are_accepted() != 0) failures++;
    if (test_engine_managed_field_rejects_edits() != 0) failures++;
    if (test_freq_field_fits_vhf_radio_style_frequency() != 0) failures++;
    if (test_legacy_two_digit_radio_frequency_tail_still_parses() != 0) failures++;
    if (test_issue_263_log_is_non_blocking() != 0) failures++;
    if (test_issue_263_load_selected_qso_is_non_blocking() != 0) failures++;
    if (test_issue_263_delete_selected_qso_is_non_blocking() != 0) failures++;
    if (test_issue_263_fetch_space_weather_is_non_blocking() != 0) failures++;
    if (test_issue_330_lookup_re_fires_after_esc_clear() != 0) failures++;
    if (test_new_callsign_refreshes_automatic_timestamp() != 0) failures++;
    if (test_replacing_selected_callsign_refreshes_automatic_timestamp() != 0) failures++;
    if (test_new_callsign_preserves_manual_timestamp() != 0) failures++;
    if (test_issue_329_qso_duration_uses_time_off() != 0) failures++;
    if (test_win32_advanced_editor_uses_card_pages() != 0) failures++;
    if (test_win32_advanced_editor_cycles_card_pages() != 0) failures++;
    if (test_win32_f2_loads_selected_qso_for_advanced_edit() != 0) failures++;
    if (failures != 0) {
        fprintf(stderr, "FAIL: %d regression test(s) failed\n", failures);
        return 1;
    }
    puts("PASS: win32 issue regressions");
    return 0;
}
