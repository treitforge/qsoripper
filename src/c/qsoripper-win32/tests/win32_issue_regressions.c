#include <windows.h>
#include <process.h>
#include <stdint.h>
#include <stdio.h>
#include <string.h>
#include <wchar.h>

#include "qsoripper_ffi.h"

typedef int32_t (*fn_qsr_log_qso)(struct QsrClient *, const struct QsrLogQsoRequest *, struct QsrLogQsoResult *);
typedef int32_t (*fn_qsr_update_qso)(struct QsrClient *, const struct QsrUpdateQsoRequest *);
typedef int32_t (*fn_qsr_log_qso_hz_reports)(struct QsrClient *, const struct QsrLogQsoRequest *, struct QsrLogQsoResult *, uint64_t, const char *, const char *);
typedef int32_t (*fn_qsr_update_qso_hz_reports)(struct QsrClient *, const struct QsrUpdateQsoRequest *, uint64_t, const char *, const char *, uint32_t);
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
int qsr_test_timer_after_message(HWND hwnd, UINT message, WPARAM key, int start_timer);
void qsr_test_set_backend_ffi(struct QsrClient *client, fn_qsr_log_qso log_qso_fn, fn_qsr_update_qso update_qso_fn);
void qsr_test_set_pending_count(int count);
void qsr_test_set_safe_log_result(int result);
void qsr_test_disable_safe_log(void);
int qsr_test_safe_dispatch(void);
void qsr_test_complete_log_unknown(void);
void qsr_test_complete_log_rejected(void);
int qsr_test_restored_pending_allowed(const char *restored, const char *pending, int count);
int qsr_test_cli_saved_operation(const char *json, const char *expected);
int qsr_test_upload_logid_frame(const char *logid, unsigned char **frame, size_t *frame_len);
void qsr_test_set_report_exports(fn_qsr_log_qso_hz_reports log_fn, fn_qsr_update_qso_hz_reports update_fn);
int qsr_test_dispatch_report_save(int is_update, uint64_t hz, const char *sent, const char *received, uint32_t changes);
int qsr_test_unchanged_extra_dispatch(void);
int qsr_test_append_conflict_field(char *text, size_t capacity, size_t *offset, const QsrExtraField *field);
void qsr_test_set_log_in_progress(int active);
void qsr_test_set_backend_ffi_get_delete_weather(struct QsrClient *client, fn_qsr_get_qso get_qso_fn, fn_qsr_delete_qso delete_qso_fn, fn_qsr_get_space_weather get_space_weather_fn);
void qsr_test_set_form_basics(const char *callsign, const char *date, const char *time_str);
void qsr_test_capture_submitted_form(void);
void qsr_test_pending_result(const char *id, int recovery, int success);
void qsr_test_delete_field(enum Field field);
void qsr_test_complete_log(int success);
const char *qsr_test_get_callsign(void);
void qsr_test_set_automatic_timestamp(const char *date, const char *time_str);
const char *qsr_test_get_date_field(void);
const char *qsr_test_get_time_field(void);
void qsr_test_insert_char(enum Field field, char ch);
int qsr_test_report_input_allowed(enum Field field, WPARAM ch);
uint32_t qsr_test_report_changes(void);
void qsr_test_select_all_field(enum Field field);
void qsr_test_set_band_mode_indices(int band_idx, int mode_idx);
void qsr_test_set_freq_field(const char *freq);
void qsr_test_set_selected_recent_qso(const char *local_id, const char *callsign);
void qsr_test_set_focused_field(enum Field field);
void qsr_test_set_rig_enabled(int enabled);
void qsr_test_apply_rig_result(int connected, const char *freq_display, const char *freq_mhz, const char *band, const char *mode);
const char *qsr_test_get_freq_field(void);
const char *qsr_test_get_band(void);
const char *qsr_test_get_mode(void);
const char *qsr_test_get_rst_sent(void);
void qsr_test_set_rst_sent(const char *report);
void qsr_test_set_rst_rcvd(const char *report);
void qsr_test_fill_log_request(struct QsrLogQsoRequest *req);
const char *qsr_test_get_worked_grid(void);
const char *qsr_test_get_qth(void);
void qsr_test_clear_lookup(void);
void qsr_test_load_signed_report(void);
void qsr_test_load_report(const char *report);
int qsr_test_ffi_reports_supported(void);
void qsr_test_load_detail_values(const char *band, const char *mode);
void qsr_test_load_frequency(const char *frequency);
const char *qsr_test_get_rst_rcvd(void);
int qsr_test_needs_band_or_mode_selection(void);
void qsr_test_select_next_value(enum Field field);
void qsr_test_set_time_off(const char *value);
const char *qsr_test_get_status(void);
void qsr_test_paint_advanced_field(HDC dc, enum Field field, int focused);
const char *qsr_test_save_shortcut(void);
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
void qsr_test_cli_prepare_new_qso(void);
int qsr_test_cli_set_field(const char *name, const char *value);
int qsr_test_cli_build(char *cmd, size_t size, int is_update);
int qsr_test_cli_load_qso_json(const char *json);
int qsr_test_grid_unverified(void);
int qsr_test_cli_parse_summary(const char *json, struct QsrQsoSummary *output);
int qsr_test_cli_parse_lookup(const char *json, struct QsrLookupResult *output);
void qsr_test_cli_parse_rig(const char *json, struct QsrRigStatus *output);
void qsr_test_cli_parse_weather(const char *json, struct QsrSpaceWeather *output);

static HANDLE g_log_entered = NULL;
static HANDLE g_release_log = NULL;
static HANDLE g_log_finished = NULL;
static struct QsrLogQsoRequest g_log_before;
static struct QsrLogQsoRequest g_log_after;
static HANDLE g_load_entered = NULL;
static HANDLE g_release_load = NULL;
static HANDLE g_delete_entered = NULL;
static HANDLE g_release_delete = NULL;
static HANDLE g_weather_entered = NULL;
static HANDLE g_release_weather = NULL;
static int g_report_kind;
static uint64_t g_report_hz;
static uint32_t g_report_changes;
static char g_report_sent[8];
static char g_report_received[8];

static int32_t __cdecl stub_log_reports(struct QsrClient *client, const struct QsrLogQsoRequest *req,
                                        struct QsrLogQsoResult *res, uint64_t hz,
                                        const char *sent, const char *received)
{
    (void)client; (void)req; (void)res;
    g_report_kind = 1;
    g_report_hz = hz;
    snprintf(g_report_sent, sizeof(g_report_sent), "%s", sent);
    snprintf(g_report_received, sizeof(g_report_received), "%s", received);
    return 0;
}

static int32_t __cdecl stub_update_reports(struct QsrClient *client, const struct QsrUpdateQsoRequest *req,
                                           uint64_t hz, const char *sent, const char *received, uint32_t changes)
{
    (void)client; (void)req;
    g_report_kind = 2;
    g_report_hz = hz;
    g_report_changes = changes;
    snprintf(g_report_sent, sizeof(g_report_sent), "%s", sent);
    snprintf(g_report_received, sizeof(g_report_received), "%s", received);
    return 0;
}

static int32_t __cdecl stub_log_qso(struct QsrClient *client, const struct QsrLogQsoRequest *req, struct QsrLogQsoResult *res)
{
    (void)client;
    (void)res;
    g_log_before = *req;
    SetEvent(g_log_entered);
    WaitForSingleObject(g_release_log, 3000);
    g_log_after = *req;
    if (g_log_finished) SetEvent(g_log_finished);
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

static int test_rig_poll_tracks_frequency_and_preserves_manual_report(void)
{
    qsr_test_reset_state();
    qsr_test_set_rig_enabled(1);
    qsr_test_select_all_field(FIELD_FREQ);
    qsr_test_insert_char(FIELD_FREQ, '7');
    qsr_test_select_all_field(FIELD_RST_SENT);
    qsr_test_insert_char(FIELD_RST_SENT, '4');
    qsr_test_set_focused_field(FIELD_CALLSIGN);
    qsr_test_apply_rig_result(1, "14.225.123", "14.225123", "20M", "SSB");
    if (strcmp(qsr_test_get_freq_field(), "14.225.123") != 0) return fail("rig did not replace manual frequency while tracking");
    if (strcmp(qsr_test_get_rst_sent(), "4") != 0) return fail("rig replaced manual report");
    return 0;
}

static int test_alt_shortcuts_keep_polling_until_menu_entry(void)
{
    HWND hwnd = CreateWindowExW(0, L"STATIC", L"", 0, 0, 0, 0, 0, HWND_MESSAGE, NULL, NULL, NULL);
    if (!hwnd) return fail("could not create the test message window");
    int alt = qsr_test_timer_after_message(hwnd, WM_SYSKEYDOWN, VK_MENU, 1);
    int menu = qsr_test_timer_after_message(hwnd, WM_ENTERMENULOOP, 0, 1);
    int resumed = qsr_test_timer_after_message(hwnd, WM_EXITMENULOOP, 0, 0);
    DestroyWindow(hwnd);
    if (alt != 1) return fail("Alt stopped the rig and lookup timer without a menu");
    if (menu != 0) return fail("the timer ran inside the menu loop");
    if (resumed != 1) return fail("closing the menu did not restart the timer");
    return 0;
}

static int test_rig_tracks_complete_snapshot_with_active_callsign(void)
{
    qsr_test_reset_state();
    qsr_test_set_rig_enabled(1);
    qsr_test_set_form_basics("K1ABC", "2026-01-02", "03:04");
    qsr_test_set_band_mode_indices(0, 0);
    qsr_test_set_freq_field("1.900.000");
    qsr_test_set_focused_field(FIELD_FREQ);
    qsr_test_apply_rig_result(1, "14.225.123", "14.225123", "20M", "CW");
    if (strcmp(qsr_test_get_band(), "20M") || strcmp(qsr_test_get_mode(), "CW") ||
        strcmp(qsr_test_get_freq_field(), "14.225.123") || strcmp(qsr_test_get_rst_sent(), "599"))
        return fail("active contact did not track the complete rig snapshot");
    return 0;
}

static int test_rig_off_and_historical_edit_keep_form(void)
{
    qsr_test_reset_state();
    qsr_test_set_rig_enabled(0);
    qsr_test_set_form_basics("K1ABC", "2026-01-02", "03:04");
    qsr_test_set_freq_field("14.074.123");
    qsr_test_apply_rig_result(1, "7.150.000", "7.150000", "40M", "CW");
    if (strcmp(qsr_test_get_band(), "20M") || strcmp(qsr_test_get_mode(), "SSB") ||
        strcmp(qsr_test_get_freq_field(), "14.074.123")) return fail("rig-off form was changed");
    qsr_test_reset_state();
    qsr_test_set_rig_enabled(1);
    qsr_test_load_frequency("14.074123");
    qsr_test_apply_rig_result(1, "7.150.000", "7.150000", "40M", "CW");
    if (strcmp(qsr_test_get_band(), "20M") || strcmp(qsr_test_get_mode(), "SSB") ||
        strcmp(qsr_test_get_freq_field(), "14.074.123")) return fail("rig changed a historical QSO");
    return 0;
}

static int test_rig_rejects_incomplete_and_unsupported_snapshots(void)
{
    qsr_test_reset_state();
    qsr_test_set_rig_enabled(1);
    qsr_test_set_form_basics("K1ABC", "2026-01-02", "03:04");
    qsr_test_set_freq_field("14.074.123");
    qsr_test_apply_rig_result(1, "7.150.000", "7.150000", "40M", "UNSUPPORTED");
    if (strcmp(qsr_test_get_band(), "20M") || strcmp(qsr_test_get_mode(), "SSB") ||
        strcmp(qsr_test_get_freq_field(), "14.074.123") || qsr_test_needs_band_or_mode_selection())
        return fail("unsupported rig snapshot changed the form");
    qsr_test_apply_rig_result(1, "7.150.000", "7.150000", "40M", "CW");
    if (qsr_test_needs_band_or_mode_selection() || strcmp(qsr_test_get_band(), "40M") ||
        strcmp(qsr_test_get_mode(), "CW") || strcmp(qsr_test_get_freq_field(), "7.150.000"))
        return fail("valid rig snapshot did not recover tracking");
    qsr_test_apply_rig_result(1, "14.225.123", "7.150000", "20M", "SSB");
    if (strcmp(qsr_test_get_band(), "40M") ||
        strcmp(qsr_test_get_mode(), "CW") || strcmp(qsr_test_get_freq_field(), "7.150.000"))
        return fail("mismatched rig frequencies changed the form");
    qsr_test_apply_rig_result(1, "14.225.000", "14.225000", "", "SSB");
    if (strcmp(qsr_test_get_band(), "40M") ||
        strcmp(qsr_test_get_mode(), "CW") || strcmp(qsr_test_get_freq_field(), "7.150.000"))
        return fail("incomplete rig snapshot changed the form");
    qsr_test_apply_rig_result(0, "", "", "", "");
    if (strcmp(qsr_test_get_freq_field(), "7.150.000"))
        return fail("disconnected rig changed the form");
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

static int test_loading_qso_clears_previous_qth(void)
{
    qsr_test_reset_state();
    qsr_test_select_all_field(FIELD_QTH);
    qsr_test_insert_char(FIELD_QTH, 'X');
    if (strcmp(qsr_test_get_qth(), "X") != 0) return fail("QTH test setup failed");
    qsr_test_load_detail_values("20M", "SSB");
    if (qsr_test_get_qth()[0]) return fail("QSO load retained a previous QTH");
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

static int32_t provider_error_lookup(struct QsrClient *client, const char *callsign, struct QsrLookupResult *result)
{
    (void)client;
    (void)callsign;
    snprintf((char *)result->error_msg, sizeof(result->error_msg), "%s", "sensitive-marker");
    return 0;
}

static int test_provider_error_hides_details(void)
{
    qsr_test_reset_state();
    qsr_test_set_form_basics("K1ABC", "2026-01-02", "03:04");
    qsr_test_run_ffi_lookup((struct QsrClient *)1, provider_error_lookup, "K1ABC");
    if (strcmp(qsr_test_lookup_error(), "Callsign lookup failed") != 0)
        return fail("provider error details were exposed or no error was shown");
    if (qsr_test_lookup_not_found()) return fail("provider error was shown as not found");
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
    const char *invalid[] = {"bad", "14.2junk", "0", "-1", "14.999.9999", "14.0741234"};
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

static int test_protected_create_preserves_unresolved_draft(void)
{
    qsr_test_reset_state();
    qsr_test_set_backend_ffi((struct QsrClient *)0x1, stub_log_qso, stub_update_qso);
    qsr_test_set_form_basics("K1ABC", "2026-01-02", "03:04");
    qsr_test_set_pending_count(1);
    qsr_test_invoke_log_qso();
    if (!strstr(qsr_test_get_status(), "pending QSOs") || strcmp(qsr_test_get_callsign(), "K1ABC"))
        return fail("pending operation did not preserve and block duplicate draft");
    qsr_test_set_pending_count(0);
    qsr_test_disable_safe_log();
    qsr_test_invoke_log_qso();
    if (!strstr(qsr_test_get_status(), "updated backend") || strcmp(qsr_test_get_callsign(), "K1ABC"))
        return fail("old backend did not fail closed");
    qsr_test_set_backend_ffi((struct QsrClient *)0x1, stub_log_qso, stub_update_qso);
    qsr_test_set_safe_log_result(-2);
    if (qsr_test_safe_dispatch() != -2) return fail("unknown save was treated as a failure");
    qsr_test_capture_submitted_form();
    qsr_test_complete_log_unknown();
    if (!strstr(qsr_test_get_status(), "unknown") || strcmp(qsr_test_get_callsign(), "K1ABC"))
        return fail("unknown save did not preserve the draft");
    qsr_test_capture_submitted_form();
    qsr_test_set_form_basics("K1LATER", "2026-01-02", "03:05");
    qsr_test_complete_log_rejected();
    if (!strstr(qsr_test_get_status(), "rejected") || strcmp(qsr_test_get_callsign(), "K1LATER"))
        return fail("rejected save replaced a later draft");
    if (!qsr_test_restored_pending_allowed("11111111-1111-4111-8111-111111111111", "11111111-1111-4111-8111-111111111111", 1) ||
        qsr_test_restored_pending_allowed("11111111-1111-4111-8111-111111111111", "22222222-2222-4222-8222-222222222222", 1) ||
        qsr_test_restored_pending_allowed("11111111-1111-4111-8111-111111111111", "11111111-1111-4111-8111-111111111111", 2))
        return fail("restored draft ignored another pending operation");
    return 0;
}

static int test_legacy_backend_rejects_fractional_frequency(void)
{
    qsr_test_reset_state();
    qsr_test_set_backend_ffi((struct QsrClient *)0x1, stub_log_qso, stub_update_qso);
    qsr_test_set_form_basics("K1ABC", "2026-01-02", "03:04");
    qsr_test_set_freq_field("14.074.123");
    qsr_test_invoke_log_qso();
    if (strstr(qsr_test_get_status(), "cannot save that frequency") == NULL)
        return fail("legacy backend accepted a fractional kHz frequency");
    if (strcmp(qsr_test_get_callsign(), "K1ABC") != 0)
        return fail("unsupported frequency cleared the draft");

    qsr_test_reset_state();
    qsr_test_set_backend_ffi((struct QsrClient *)0x1, stub_log_qso, stub_update_qso);
    qsr_test_load_frequency("14.225150");
    qsr_test_set_freq_field("14.225.000");
    qsr_test_invoke_log_qso();
    if (strstr(qsr_test_get_status(), "cannot save that frequency") == NULL)
        return fail("legacy backend accepted an ambiguous whole kHz edit");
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

static int test_report_exports_receive_exact_values(void)
{
    qsr_test_reset_state();
    qsr_test_set_backend_ffi((struct QsrClient *)0x1, stub_log_qso, stub_update_qso);
    qsr_test_set_report_exports(stub_log_reports, stub_update_reports);
    if (!qsr_test_dispatch_report_save(0, 14225123, "-10", "599A", 0) ||
        g_report_kind != 1 || g_report_hz != 14225123 ||
        strcmp(g_report_sent, "-10") || strcmp(g_report_received, "599A"))
        return fail("new report export lost report text or frequency");
    if (!qsr_test_dispatch_report_save(1, 14225400, "", "+07", 3) ||
        g_report_kind != 2 || g_report_hz != 14225400 || g_report_changes != 3 ||
        strcmp(g_report_sent, "") || strcmp(g_report_received, "+07"))
        return fail("update report export lost report text or frequency");
    qsr_test_load_signed_report();
    qsr_test_set_log_in_progress(1);
    qsr_test_select_all_field(FIELD_RST_SENT);
    qsr_test_insert_char(FIELD_RST_SENT, '-');
    qsr_test_insert_char(FIELD_RST_SENT, '1');
    qsr_test_insert_char(FIELD_RST_SENT, '1');
    qsr_test_invoke_log_qso();
    if (strstr(qsr_test_get_status(), "already in progress") == NULL)
        return fail("new report export did not accept signed report");
    return 0;
}

static int test_legacy_report_conversion_rejects_ambiguous_edits(void)
{
    qsr_test_reset_state();
    qsr_test_load_report("599A");
    qsr_test_select_all_field(FIELD_RST_SENT);
    qsr_test_insert_char(FIELD_RST_SENT, '5');
    qsr_test_insert_char(FIELD_RST_SENT, '9');
    qsr_test_insert_char(FIELD_RST_SENT, '9');
    if (qsr_test_ffi_reports_supported()) return fail("legacy backend accepted ambiguous report edit");
    qsr_test_load_report("A");
    qsr_test_set_rst_sent("");
    if (qsr_test_ffi_reports_supported()) return fail("legacy backend accepted ambiguous report clear");
    const char *ambiguous_clears[] = { "0", "00", "000", "000LONG" };
    for (size_t i = 0; i < sizeof(ambiguous_clears) / sizeof(ambiguous_clears[0]); i++) {
        qsr_test_load_report(ambiguous_clears[i]);
        qsr_test_set_rst_sent("");
        if (qsr_test_ffi_reports_supported()) return fail("legacy backend accepted all-zero report clear");
    }
    const char *supported_clears[] = { "009", "59" };
    for (size_t i = 0; i < sizeof(supported_clears) / sizeof(supported_clears[0]); i++) {
        qsr_test_load_report(supported_clears[i]);
        qsr_test_set_rst_sent("");
        if (!qsr_test_ffi_reports_supported()) return fail("legacy backend rejected representable report clear");
    }
    qsr_test_load_report("");
    if (!qsr_test_ffi_reports_supported()) return fail("legacy backend rejected unchanged empty report");
    qsr_test_load_report("59");
    qsr_test_select_all_field(FIELD_RST_SENT);
    qsr_test_insert_char(FIELD_RST_SENT, '0');
    qsr_test_insert_char(FIELD_RST_SENT, '9');
    if (qsr_test_ffi_reports_supported()) return fail("legacy backend accepted zero readability");
    return 0;
}

static int test_legacy_report_request_preserves_utf8_bytes(void)
{
    struct QsrLogQsoRequest req;
    qsr_test_reset_state();
    qsr_test_load_report("\xc3\xa9");
    if (!qsr_test_ffi_reports_supported()) return fail("unchanged UTF-8 report was rejected");
    qsr_test_set_rst_rcvd("59\xc3\xa9");
    qsr_test_fill_log_request(&req);
    if (req.rst_sent.readability != 0xc3 - '0' ||
        req.rst_sent.strength != 0xa9 - '0' || req.rst_sent.tone != 0)
        return fail("legacy sent report changed UTF-8 byte values");
    if (req.rst_rcvd.readability != 5 || req.rst_rcvd.strength != 9 ||
        req.rst_rcvd.tone != 0xc3 - '0')
        return fail("legacy received report changed UTF-8 byte values");
    return 0;
}

static int test_legacy_report_clear_shows_backend_limit(void)
{
    qsr_test_reset_state();
    qsr_test_set_backend_ffi((struct QsrClient *)0x1, stub_log_qso, stub_update_qso);
    qsr_test_load_report("000LONG");
    qsr_test_set_rst_sent("");
    qsr_test_invoke_log_qso();
    if (strcmp(qsr_test_get_status(), "This backend cannot save that report") != 0)
        return fail("legacy report clear did not show backend limit");
    if (qsr_test_get_rst_sent()[0] != '\0')
        return fail("legacy report clear changed the draft");
    return 0;
}

static int test_report_input_and_change_tracking(void)
{
    qsr_test_reset_state();
    qsr_test_load_report("599LONG");
    if (qsr_test_report_changes() != 0) return fail("loaded reports marked changed");
    qsr_test_select_all_field(FIELD_RST_SENT);
    const char *value = "599LONG";
    for (const char *p = value; *p; p++) qsr_test_insert_char(FIELD_RST_SENT, *p);
    if (strcmp(qsr_test_get_rst_sent(), value) || qsr_test_report_changes() != 1)
        return fail("explicit edit of displayed report was not tracked");
    qsr_test_insert_char(FIELD_RST_SENT, 'X');
    if (strcmp(qsr_test_get_rst_sent(), value) || strstr(qsr_test_get_status(), "limited") == NULL)
        return fail("full report field did not report input limit");
    if (qsr_test_report_input_allowed(FIELD_RST_SENT, 0x131) ||
        strstr(qsr_test_get_status(), "ASCII") == NULL ||
        strcmp(qsr_test_get_rst_sent(), value))
        return fail("non-ASCII report input was not rejected");
    if (!qsr_test_report_input_allowed(FIELD_RST_SENT, '1'))
        return fail("ASCII report input was rejected");
    qsr_test_capture_submitted_form();
    qsr_test_select_all_field(FIELD_RST_SENT);
    for (const char *p = value; *p; p++) qsr_test_insert_char(FIELD_RST_SENT, *p);
    qsr_test_complete_log(1);
    if (strcmp(qsr_test_get_callsign(), "K1ABC") || strcmp(qsr_test_get_rst_sent(), value))
        return fail("save completion cleared a newer explicit report edit");
    return 0;
}

static int test_recovered_request_clears_only_its_own_unchanged_form(void)
{
    const char *id = "11111111-1111-4111-8111-111111111111";
    const char *other = "22222222-2222-4222-8222-222222222222";
    qsr_test_reset_state();
    qsr_test_set_form_basics("K1FIRST", "2026-01-02", "03:04");
    qsr_test_capture_submitted_form();
    qsr_test_pending_result(id, 0, 0);
    if (!strstr(qsr_test_get_status(), "File > Pending QSOs")) return fail("missing retry shortcut");
    qsr_test_pending_result(other, 1, 1);
    if (strcmp(qsr_test_get_callsign(), "K1FIRST")) return fail("unrelated replay cleared the current draft");
    qsr_test_pending_result(id, 1, 0);
    if (strcmp(qsr_test_get_callsign(), "K1FIRST")) return fail("second timeout cleared the draft");
    qsr_test_pending_result(id, 1, 1);
    if (qsr_test_get_callsign()[0]) return fail("successful replay left the same QSO ready to log again");

    qsr_test_set_form_basics("K1FIRST", "2026-01-02", "03:04");
    qsr_test_capture_submitted_form();
    qsr_test_pending_result(id, 0, 0);
    qsr_test_insert_char(FIELD_COMMENT, 'x');
    qsr_test_pending_result(id, 1, 1);
    if (strcmp(qsr_test_get_callsign(), "K1FIRST")) return fail("replay discarded a later edit");
    return 0;
}

static int test_saved_selector_values_survive_other_edits(void)
{
    const char *json = "{\"qso\":{\"localId\":\"id-1\",\"workedCallsign\":\"N0TST\","
        "\"band\":\"BAND_23CM\",\"mode\":\"MODE_MFSK\",\"submode\":\"FT4\"}}";
    qsr_test_reset_state();
    if (!qsr_test_cli_load_qso_json(json)) return fail("could not load an unlisted band and mode");
    qsr_test_cli_set_field("comment", "updated");
    QsrLogQsoRequest req = {0};
    qsr_test_fill_log_request(&req);
    if (strcmp((const char *)req.band, "23CM") || strcmp((const char *)req.mode, "MFSK") ||
        strcmp((const char *)req.submode, "FT4")) return fail("FFI replaced an unlisted band or mode");
    char cmd[4096];
    if (!qsr_test_cli_build(cmd, sizeof(cmd), 1) || strstr(cmd, "--band") ||
        strstr(cmd, "--mode") || strstr(cmd, "--submode")) return fail("CLI changed an unlisted band or mode");

    qsr_test_select_next_value(FIELD_MODE);
    qsr_test_fill_log_request(&req);
    if (strcmp((const char *)req.mode, "RTTY") || req.submode[0]) return fail("FT4 did not cycle to RTTY");
    if (!qsr_test_cli_build(cmd, sizeof(cmd), 1) || !strstr(cmd, "--mode \"RTTY\"") ||
        strstr(cmd, "--submode")) return fail("CLI did not clear the old submode");
    qsr_test_select_next_value(FIELD_MODE);
    qsr_test_fill_log_request(&req);
    if (strcmp((const char *)req.mode, "PSK") || strcmp((const char *)req.submode, "PSK31"))
        return fail("PSK31 selection did not produce PSK and PSK31");
    qsr_test_set_band_mode_indices(-1, 2);
    qsr_test_select_next_value(FIELD_MODE);
    qsr_test_fill_log_request(&req);
    if (strcmp((const char *)req.mode, "MFSK") || strcmp((const char *)req.submode, "FT4"))
        return fail("FT4 selection did not produce MFSK and FT4");
    const char *psk = "{\"qso\":{\"localId\":\"id-2\",\"workedCallsign\":\"N0TST\","
        "\"band\":\"BAND_20M\",\"mode\":\"MODE_PSK\",\"submode\":\"PSK31\"}}";
    if (!qsr_test_cli_load_qso_json(psk)) return fail("could not load PSK31");
    qsr_test_select_next_value(FIELD_MODE);
    qsr_test_fill_log_request(&req);
    if (strcmp((const char *)req.mode, "AM") || req.submode[0]) return fail("PSK31 did not cycle to AM");
    return 0;
}

static int test_long_saved_text_has_a_read_only_preview(void)
{
    char notes[301], json[768];
    memset(notes, 'N', sizeof(notes) - 1);
    notes[sizeof(notes) - 1] = 0;
    snprintf(json, sizeof(json), "{\"qso\":{\"localId\":\"id-1\",\"workedCallsign\":\"N0TST\","
        "\"band\":\"BAND_20M\",\"mode\":\"MODE_SSB\",\"comment\":\"foo\\nbar\",\"notes\":\"%s\"}}", notes);
    qsr_test_reset_state();
    if (!qsr_test_cli_load_qso_json(json)) return fail("could not load long saved notes");
    qsr_test_select_all_field(FIELD_NOTES);
    qsr_test_insert_char(FIELD_NOTES, 'x');
    if (!strstr(qsr_test_get_status(), "Read-only")) return fail("could overwrite the notes preview");
    qsr_test_delete_field(FIELD_COMMENT);
    QsrLogQsoRequest req = {0};
    qsr_test_fill_log_request(&req);
    if (strcmp((const char *)req.comment, "foo\nbar") || strlen((const char *)req.notes) != sizeof(req.notes) - 1)
        return fail("saved text changed through the preview");
    return 0;
}

static int test_long_field_is_clipped_and_scrolls_to_cursor(void)
{
    qsr_test_reset_state();
    qsr_test_cli_set_field("comment", "Long test text that exceeds the width of the field and ends in WWWWWW");
    HDC dc = CreateCompatibleDC(NULL);
    HBITMAP bitmap = CreateBitmap(480, 56, 1, 32, NULL);
    if (!dc || !bitmap) {
        if (dc) DeleteDC(dc);
        if (bitmap) DeleteObject(bitmap);
        return fail("could not create a test surface for the comment");
    }
    HGDIOBJ previous = SelectObject(dc, bitmap);
    PatBlt(dc, 0, 0, 480, 56, BLACKNESS);
    qsr_test_select_all_field(FIELD_COMMENT);
    qsr_test_paint_advanced_field(dc, FIELD_COMMENT, 1);
    COLORREF outside = GetPixel(dc, 310, 12);
    qsr_test_select_next_value(FIELD_COMMENT);
    qsr_test_paint_advanced_field(dc, FIELD_COMMENT, 1);
    COLORREF cursor = GetPixel(dc, 290, 12);
    COLORREF beyond = GetPixel(dc, 310, 12);
    SelectObject(dc, previous);
    DeleteObject(bitmap);
    DeleteDC(dc);
    if (outside != RGB(0, 0, 0) || beyond != RGB(0, 0, 0)) return fail("comment escaped its field");
    if (cursor != RGB(0, 0, 0)) return fail("cursor at the end of a long comment is not visible");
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

static int test_save_shortcut_matches_contact(void)
{
    qsr_test_reset_state();
    if (strcmp(qsr_test_save_shortcut(), "F10 Log")) return fail("new contact needs the log shortcut");
    qsr_test_load_detail_values("20M", "CW");
    if (strcmp(qsr_test_save_shortcut(), "F10 Update")) return fail("saved contact needs the update shortcut");
    return 0;
}

static int test_stored_values_look_different_from_inputs(void)
{
    qsr_test_reset_state();
    const char *json = "{\"qso\":{\"localId\":\"id-1\",\"workedCallsign\":\"K1ABC\","
        "\"stationSnapshot\":{\"profileName\":\"Long station profile for field operation - CN87 Test Site\"}}}";
    if (!qsr_test_cli_load_qso_json(json)) return fail("could not load the station profile");
    HDC dc = CreateCompatibleDC(NULL);
    HBITMAP bitmap = CreateBitmap(320, 56, 1, 32, NULL);
    if (!dc || !bitmap) {
        if (dc) DeleteDC(dc);
        if (bitmap) DeleteObject(bitmap);
        return fail("could not create test surface");
    }
    HGDIOBJ previous = SelectObject(dc, bitmap);
    qsr_test_paint_advanced_field(dc, FIELD_EQSL_SENT, 0);
    COLORREF editable = GetPixel(dc, 280, 12);
    qsr_test_paint_advanced_field(dc, FIELD_LOTW_SENT, 0);
    COLORREF stored = GetPixel(dc, 280, 12);
    COLORREF border = GetPixel(dc, 160, 12);
    qsr_test_paint_advanced_field(dc, FIELD_SNAPSHOT_GRID, 1);
    COLORREF focused = GetPixel(dc, 160, 12);
    COLORREF caret = GetPixel(dc, 163, 12);

    qsr_test_select_all_field(FIELD_SNAPSHOT_PROFILE);
    qsr_test_paint_advanced_field(dc, FIELD_SNAPSHOT_PROFILE, 1);
    /* Compare the prefix so removal of the ellipsis cannot pass this check. */
    int copied = BitBlt(dc, 163, 30, 64, 20, dc, 163, 2, SRCCOPY);
    qsr_test_select_next_value(FIELD_SNAPSHOT_PROFILE);
    qsr_test_paint_advanced_field(dc, FIELD_SNAPSHOT_PROFILE, 1);
    int scrolled = 0;
    for (int y = 2; y < 22 && !scrolled; y++)
        for (int x = 163; x < 227 && !scrolled; x++)
            scrolled = GetPixel(dc, x, y) != GetPixel(dc, x, y + 28);

    SelectObject(dc, previous);
    DeleteObject(bitmap);
    DeleteDC(dc);
    if (editable == CLR_INVALID || stored == CLR_INVALID || editable == stored)
        return fail("LoTW confirmation looks like an editable eQSL input");
    if (focused == border || caret != stored)
        return fail("snapshot focus needs a border without an insertion cursor");
    if (!copied || !scrolled) return fail("Right did not reveal more of the stored profile");
    return 0;
}

static int test_engine_managed_field_rejects_edits(void)
{
    const enum Field fields[] = {
        FIELD_STATION_CALLSIGN, FIELD_LOTW_SENT, FIELD_LOTW_RCVD, FIELD_QRZ_LOG_ID, FIELD_QRZ_BOOK_ID,
        FIELD_SNAPSHOT_STATION_CALLSIGN, FIELD_SNAPSHOT_OPERATOR_CALLSIGN, FIELD_SNAPSHOT_PROFILE,
        FIELD_SNAPSHOT_OPERATOR_NAME, FIELD_SNAPSHOT_GRID, FIELD_SNAPSHOT_COUNTRY, FIELD_SNAPSHOT_STATE,
        FIELD_SNAPSHOT_COUNTY, FIELD_SNAPSHOT_ARRL_SECTION, FIELD_SNAPSHOT_DXCC, FIELD_SNAPSHOT_CQ_ZONE,
        FIELD_SNAPSHOT_ITU_ZONE, FIELD_SNAPSHOT_LATITUDE, FIELD_SNAPSHOT_LONGITUDE
    };
    for (size_t i = 0; i < sizeof(fields) / sizeof(fields[0]); i++) {
        qsr_test_reset_state();
        qsr_test_select_all_field(fields[i]);
        qsr_test_insert_char(fields[i], 'X');
        if (strstr(qsr_test_get_status(), "managed by the engine") == NULL)
            return fail("engine-managed field accepted input");
    }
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
    if (qsr_test_parse_freq_hz("14.225.1") != 14225100ULL) {
        return fail("One-digit radio frequency tail did not parse as hundreds of Hz");
    }
    if (qsr_test_parse_freq_hz("14.225.12") != 14225120ULL) {
        return fail("Legacy two-digit radio frequency tail did not parse as tens of Hz");
    }
    if (qsr_test_parse_freq_hz("14.225.01") != 14225010ULL ||
        qsr_test_parse_freq_hz("14.225.001") != 14225001ULL ||
        qsr_test_parse_freq_hz("14.225.123") != 14225123ULL) {
        return fail("Radio frequency tail precision changed");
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

static int test_rig_update_during_save_preserves_pending_request(void)
{
    qsr_test_reset_state();
    qsr_test_set_form_basics("K1FIRST", "2026-01-02", "03:04");
    qsr_test_set_rig_enabled(1);
    qsr_test_apply_rig_result(1, "14.225.000", "14.225000", "20M", "SSB");
    qsr_test_set_backend_ffi((struct QsrClient *)0x1, stub_log_qso, stub_update_qso);
    g_log_entered = CreateEventW(NULL, TRUE, FALSE, NULL);
    g_release_log = CreateEventW(NULL, TRUE, FALSE, NULL);
    g_log_finished = CreateEventW(NULL, TRUE, FALSE, NULL);
    if (!g_log_entered || !g_release_log || !g_log_finished) return fail("failed to create rig save events");
    qsr_test_invoke_log_qso();
    if (WaitForSingleObject(g_log_entered, 3000) != WAIT_OBJECT_0) return fail("rig save did not reach backend");
    qsr_test_apply_rig_result(1, "7.150.000", "7.150000", "40M", "CW");
    SetEvent(g_release_log);
    if (WaitForSingleObject(g_log_finished, 3000) != WAIT_OBJECT_0) return fail("rig save did not finish");
    CloseHandle(g_log_entered); CloseHandle(g_release_log); CloseHandle(g_log_finished);
    g_log_entered = NULL; g_release_log = NULL; g_log_finished = NULL;
    if (memcmp(&g_log_before, &g_log_after, sizeof(g_log_before)) != 0 ||
        strcmp((char *)g_log_before.band, "20M") || strcmp((char *)g_log_before.mode, "SSB") ||
        g_log_before.freq_khz != 14225) return fail("rig changed the pending save request");
    qsr_test_complete_log(1);
    if (qsr_test_get_callsign()[0] || strcmp(qsr_test_get_band(), "40M") ||
        strcmp(qsr_test_get_mode(), "CW") || strcmp(qsr_test_get_freq_field(), "7.150.000"))
        return fail("save completion did not keep the latest rig tuple");
    return 0;
}

static int test_rig_update_during_save_preserves_new_draft(void)
{
    qsr_test_reset_state();
    qsr_test_set_rig_enabled(1);
    qsr_test_set_form_basics("K1FIRST", "2026-01-02", "03:04");
    qsr_test_capture_submitted_form();
    qsr_test_set_form_basics("K1NEXT", NULL, NULL);
    qsr_test_apply_rig_result(1, "7.150.000", "7.150000", "40M", "CW");
    qsr_test_complete_log(1);
    if (strcmp(qsr_test_get_callsign(), "K1NEXT") || strcmp(qsr_test_get_band(), "40M") ||
        strcmp(qsr_test_get_freq_field(), "7.150.000")) return fail("rig update cleared a newer draft");
    return 0;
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
    char before_date[32];
    char before_time[16];
    char after_date[32];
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

static int test_cli_command_contract_and_preservation(void)
{
    char cmd[8192];
    qsr_test_cli_prepare_new_qso();
    qsr_test_cli_set_field("comment", "caf\xC3\xA9 \\\"quote\\\"");
    qsr_test_cli_set_field("notes", "--json");
    qsr_test_cli_set_field("grid", "CN87");
    qsr_test_cli_set_field("country", "United States");
    if (!qsr_test_cli_build(cmd, sizeof(cmd), 0)) return fail("CLI log command did not build");
    if (!strstr(cmd, "log  \"N0TST\" --protected-stdin-v1  \"20M\"  \"SSB\"") ||
        !strstr(cmd, "--freq \"14.225.123\"") ||
        !strstr(cmd, "--time-off \"2026-12-01T00:10:00Z\"") ||
        !strstr(cmd, "--notes \"--json\"") || !strstr(cmd, "--grid \"CN87\"") ||
        !strstr(cmd, "caf\xC3\xA9")) return fail("CLI log arguments are incorrect");
    if (qsr_test_cli_build(cmd, 16, 0) || !strstr(qsr_test_get_status(), "too long"))
        return fail("CLI command overflow was not reported");
    qsr_test_cli_set_field("qth", "Seattle");
    if (qsr_test_cli_build(cmd, sizeof(cmd), 0) || !strstr(qsr_test_get_status(), "QTH"))
        return fail("CLI silently discarded a manual QTH");

    const char *json = "{\"qso\":{\"localId\":\"id-1\",\"workedCallsign\":\"N0TST\","
        "\"utcTimestamp\":\"2026-11-30T23:50:15Z\",\"utcEndTimestamp\":\"2026-12-01T00:10:22Z\","
        "\"band\":\"BAND_20M\",\"mode\":\"MODE_SSB\",\"frequencyHz\":\"14225123\","
        "\"rstSent\":{\"raw\":\"-10\"},\"rstReceived\":{\"raw\":\"59\"},"
        "\"comment\":\"original\",\"notes\":\"keep\",\"workedGrid\":\"CN87\"}}";
    if (!qsr_test_cli_load_qso_json(json)) return fail("CLI get response did not load");
    if (qsr_test_cli_build(cmd, sizeof(cmd), 1) || !strstr(qsr_test_get_status(), "No changes"))
        return fail("CLI no-op edit was not identified");
    qsr_test_cli_set_field("comment", "updated");
    qsr_test_cli_set_field("notes", "");
    if (!qsr_test_cli_build(cmd, sizeof(cmd), 1) || !strstr(cmd, "update  \"id-1\"") ||
        !strstr(cmd, "--comment \"updated\"") || !strstr(cmd, "--notes \"\"") ||
        strstr(cmd, "--freq") || strstr(cmd, "--rst-sent") || strstr(cmd, "--at") ||
        strstr(cmd, "--time-off")) return fail("CLI update changed an untouched field");
    qsr_test_cli_set_field("rst_sent", "+05");
    if (qsr_test_cli_build(cmd, sizeof(cmd), 1) || !strstr(qsr_test_get_status(), "report"))
        return fail("CLI accepted an unsupported report");
    return 0;
}

static int test_cli_json_contracts(void)
{
    unsigned char *frame = NULL;
    size_t frame_len = 0;
    const unsigned char expected_frame[] = "QSU1\n5\nA\xC3\xA9Z!";
    if (!qsr_test_upload_logid_frame("A\xC3\xA9Z!", &frame, &frame_len) ||
        frame_len != sizeof(expected_frame) - 1 || memcmp(frame, expected_frame, frame_len)) {
        free(frame); return fail("upload LOGID frame did not preserve UTF-8 bytes");
    }
    free(frame);
    if (qsr_test_upload_logid_frame("", &frame, &frame_len)) { free(frame); return fail("empty LOGID was accepted"); }
    const char *operation = "11111111-1111-4111-8111-111111111111";
    const char *saved = "{\"status\":\"saved\",\"operationId\":\"11111111-1111-4111-8111-111111111111\","
        "\"localId\":\"22222222-2222-4222-8222-222222222222\",\"qsoState\":1}";
    if (!qsr_test_cli_saved_operation(saved, operation) ||
        qsr_test_cli_saved_operation(saved, "33333333-3333-4333-8333-333333333333") ||
        qsr_test_cli_saved_operation("{\"status\":\"saved\"}", NULL) ||
        qsr_test_cli_saved_operation("{\"status\":\"saved\",\"qsoState\":99}", NULL))
        return fail("CLI create result did not validate identity and state");
    const char *qso = "{\"localId\":\"id-1\",\"workedCallsign\":\"N0TST\","
        "\"utcTimestamp\":\"2026-11-30T23:50:15Z\",\"band\":\"BAND_20M\","
        "\"mode\":\"MODE_SSB\",\"rstSent\":{\"raw\":\"59\"},"
        "\"rstReceived\":{\"raw\":\"57\"},\"workedGrid\":\"CN87\",\"workedCountry\":\"USA\"}";
    QsrQsoSummary row = {0};
    if (!qsr_test_cli_parse_summary(qso, &row) || strcmp((char *)row.callsign, "N0TST") ||
        strcmp((char *)row.utc, "2026-11-30 23:50") || strcmp((char *)row.band, "20M") ||
        strcmp((char *)row.mode, "SSB") || strcmp((char *)row.rst_rcvd, "57") ||
        strcmp((char *)row.grid, "CN87")) return fail("CLI list protobuf fields were not decoded");
    QsrLookupResult lookup = {0};
    const char *found = "{\"result\":{\"state\":\"LOOKUP_STATE_FOUND\",\"record\":{"
        "\"formattedName\":\"Test Operator\",\"gridSquare\":\"CN87\",\"cqZone\":3}}}";
    if (!qsr_test_cli_parse_lookup(found, &lookup) || !lookup.has_data ||
        strcmp((char *)lookup.name, "Test Operator") || strcmp((char *)lookup.grid, "CN87") ||
        lookup.cq_zone != 3) return fail("CLI lookup found response was not decoded");
    if (!qsr_test_cli_parse_lookup("{\"result\":{\"state\":\"LOOKUP_STATE_NOT_FOUND\"}}", &lookup) ||
        !lookup.not_found || lookup.has_data) return fail("CLI lookup not-found response was not decoded");
    if (qsr_test_cli_parse_lookup("{\"result\":{\"state\":\"LOOKUP_STATE_ERROR\"}}", &lookup) ||
        !lookup.error_msg[0]) return fail("CLI lookup error was not reported");
    QsrRigStatus rig = {0};
    qsr_test_cli_parse_rig("{\"status\":\"connected\",\"frequencyMhz\":\"14.225123\",\"band\":\"20m\",\"mode\":\"SSB\"}", &rig);
    if (!rig.connected || strcmp((char *)rig.freq_display, "14.225.123") ||
        strcmp((char *)rig.band, "20m")) return fail("CLI rig snapshot was not decoded");
    qsr_test_cli_parse_rig("{\"status\":\"disabled\"}", &rig);
    if (rig.connected) return fail("CLI disabled rig was reported connected");
    QsrSpaceWeather weather = {0};
    qsr_test_cli_parse_weather("{\"planetaryKIndex\":2.5,\"solarFluxIndex\":140,\"sunspotNumber\":80}", &weather);
    if (!weather.has_data || weather.k_index != 2.5 || weather.solar_flux != 140 ||
        weather.sunspot_number != 80) return fail("CLI weather fields were not decoded");
    return 0;
}

static int test_cli_numeric_fields(void)
{
    const char *reports = "{\"localId\":\"id-1\",\"workedCallsign\":\"N0TST\","
        "\"rstSent\":{\"readability\":5,\"strength\":9,\"tone\":9},"
        "\"rstReceived\":{\"readability\":4,\"strength\":8}}";
    QsrQsoSummary row = {0};
    if (!qsr_test_cli_parse_summary(reports, &row) ||
        strcmp((char *)row.rst_sent, "599") || strcmp((char *)row.rst_rcvd, "48"))
        return fail("CLI numeric reports did not round trip");
    const char *invalid = "{\"localId\":\"id-1\",\"workedCallsign\":\"N0TST\","
        "\"rstSent\":{\"readability\":2147483647,\"strength\":9},"
        "\"rstReceived\":{\"readability\":5,\"strength\":9,\"tone\":10}}";
    if (!qsr_test_cli_parse_summary(invalid, &row) || row.rst_sent[0] || row.rst_rcvd[0])
        return fail("CLI displayed a partial numeric report");

    qsr_test_cli_prepare_new_qso();
    if (!qsr_test_cli_load_qso_json("{\"qso\":{\"localId\":\"id-1\",\"workedCallsign\":\"N0TST\","
                                    "\"frequencyKhz\":14225}}") ||
        strcmp(qsr_test_get_freq_field(), "14.225.000"))
        return fail("CLI lost the legacy kHz frequency");
    if (!qsr_test_cli_load_qso_json("{\"qso\":{\"localId\":\"id-1\",\"workedCallsign\":\"N0TST\","
                                    "\"frequencyHz\":\"12345678123456\"}}") ||
        strcmp(qsr_test_get_freq_field(), "12345678.123456"))
        return fail("CLI truncated a frequency that fits in decimal MHz");
    if (qsr_test_cli_load_qso_json("{\"qso\":{\"localId\":\"id-1\",\"workedCallsign\":\"N0TST\","
                                   "\"frequencyHz\":\"18446744073709551615\"}}") ||
        qsr_test_cli_load_qso_json("{\"qso\":{\"localId\":\"id-1\",\"workedCallsign\":\"N0TST\","
                                   "\"frequencyKhz\":\"18446744073709552\"}}"))
        return fail("CLI accepted a frequency that does not fit");
    return 0;
}

static int test_imported_grid_marker(void)
{
    const char *json = "{\"qso\":{\"localId\":\"test-id\",\"workedCallsign\":\"W1AW/8\","
        "\"band\":\"BAND_20M\",\"mode\":\"MODE_CW\",\"workedGrid\":\"FN31\","
        "\"workedGridUnverified\":true}}";
    qsr_test_cli_prepare_new_qso();
    if (!qsr_test_cli_load_qso_json(json) || !qsr_test_grid_unverified())
        return fail("Imported grid marker was not displayed");
    if (!qsr_test_cli_set_field("grid", "EN80") || qsr_test_grid_unverified())
        return fail("Edited grid retained its imported marker");
    return 0;
}

static int test_conflict_field_bounds(void)
{
    QsrExtraField field = { (const uint8_t *)"key", 3, (const uint8_t *)"value", 5 };
    char text[14] = "ABCDEFGHIJKLM";
    size_t length = 1;
    if (!qsr_test_append_conflict_field(NULL, sizeof(text), &length, &field) || length != 13)
        return fail("Wrong length for conflict text");

    size_t offset = 1;
    if (qsr_test_append_conflict_field(text, length - 1, &offset, &field) ||
        offset != 1 || strcmp(text, "ABCDEFGHIJKLM"))
        return fail("Conflict text exceeded its remaining space");
    if (!qsr_test_append_conflict_field(text, length, &offset, &field) ||
        offset != length || strcmp(text, "Akey: value\r\n"))
        return fail("Conflict text did not fit its measured length");

    field.value_len = SIZE_MAX;
    offset = 0;
    if (qsr_test_append_conflict_field(text, length, &offset, &field) || offset != 0)
        return fail("Invalid conflict value length was accepted");
    field.value_len = 0;
    field.key_len = 0;
    if (!qsr_test_append_conflict_field(text, 4, &offset, &field) ||
        offset != 4 || memcmp(text, ": \r\n", 4))
        return fail("Empty conflict field lost its separators");
    return 0;
}

int main(void)
{
    int failures = 0;
    failures += test_cli_numeric_fields();
    failures += test_conflict_field_bounds();
    failures += test_imported_grid_marker();
    if (!qsr_test_unchanged_extra_dispatch()) failures += fail("unchanged structured fields were sent as a replacement");
    if (test_cli_command_contract_and_preservation() != 0) failures++;
    if (test_cli_json_contracts() != 0) failures++;
    if (test_failed_save_preserves_form() != 0) failures++;
    if (test_completed_save_preserves_new_draft() != 0) failures++;
    if (test_completed_save_clears_unchanged_form() != 0) failures++;
    if (test_completed_save_keeps_manual_frequency_without_rig() != 0) failures++;
    if (test_rig_update_during_save_preserves_pending_request() != 0) failures++;
    if (test_rig_update_during_save_preserves_new_draft() != 0) failures++;
    if (test_lookup_during_save_does_not_keep_saved_form() != 0) failures++;
    if (test_lookup_during_save_preserves_a_new_draft() != 0) failures++;
    if (test_issue_262_utf8_conversion() != 0) failures++;
    if (test_issue_199_rig_tuning_updates_freq_field() != 0) failures++;
    if (test_rig_poll_tracks_frequency_and_preserves_manual_report() != 0) failures++;
    if (test_alt_shortcuts_keep_polling_until_menu_entry() != 0) failures++;
    if (test_rig_tracks_complete_snapshot_with_active_callsign() != 0) failures++;
    if (test_rig_off_and_historical_edit_keep_form() != 0) failures++;
    if (test_rig_rejects_incomplete_and_unsupported_snapshots() != 0) failures++;
    if (test_lookup_preserves_manual_grid() != 0) failures++;
    if (test_loading_qso_clears_previous_qth() != 0) failures++;
    if (test_failed_lookup_shows_error_and_schedules_retry() != 0) failures++;
    if (test_ffi_lookup_unavailable_or_failed_retries() != 0) failures++;
    if (test_provider_error_hides_details() != 0) failures++;
    if (test_obsolete_lookup_failure_does_not_retry() != 0) failures++;
    if (test_clear_form_resets_lookup_status() != 0) failures++;
    if (test_portable_lookup_does_not_fill_grid() != 0) failures++;
    if (test_invalid_end_time_keeps_draft() != 0) failures++;
    if (test_invalid_frequency_keeps_draft() != 0) failures++;
    if (test_protected_create_preserves_unresolved_draft() != 0) failures++;
    if (test_legacy_backend_rejects_fractional_frequency() != 0) failures++;
    if (test_invalid_numeric_fields_report_the_field_and_keep_draft() != 0) failures++;
    if (test_optional_uint_validation_matches_ffi() != 0) failures++;
    if (test_changed_signed_report_is_rejected() != 0) failures++;
    if (test_changed_raw_report_is_rejected() != 0) failures++;
    if (test_report_exports_receive_exact_values() != 0) failures++;
    if (test_legacy_report_conversion_rejects_ambiguous_edits() != 0) failures++;
    if (test_legacy_report_request_preserves_utf8_bytes() != 0) failures++;
    if (test_legacy_report_clear_shows_backend_limit() != 0) failures++;
    if (test_report_input_and_change_tracking() != 0) failures++;
    if (test_unsupported_band_or_mode_blocks_save() != 0) failures++;
    if (test_saved_selector_values_survive_other_edits() != 0) failures++;
    if (test_long_saved_text_has_a_read_only_preview() != 0) failures++;
    if (test_long_field_is_clipped_and_scrolls_to_cursor() != 0) failures++;
    if (test_recovered_request_clears_only_its_own_unchanged_form() != 0) failures++;
    if (test_missing_frequency_and_reports_remain_empty() != 0) failures++;
    if (test_valid_frequency_forms_are_accepted() != 0) failures++;
    if (test_engine_managed_field_rejects_edits() != 0) failures++;
    if (test_save_shortcut_matches_contact() != 0) failures++;
    if (test_stored_values_look_different_from_inputs() != 0) failures++;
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
