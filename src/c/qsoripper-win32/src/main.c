/* ==========================================================================
 * QsoRipper Win32 — Pure Win32/GDI ham radio logging application
 * Single-file C implementation using owner-drawn controls.
 * Compile: cl /W4 /WX /analyze /DUNICODE /D_UNICODE main.c /link user32.lib gdi32.lib
 *          shell32.lib comctl32.lib
 * ========================================================================== */

#define WIN32_LEAN_AND_MEAN
#define _CRT_SECURE_NO_WARNINGS
#include <windows.h>
#include <windowsx.h>
#include <commctrl.h>
#include <shellapi.h>
#include <process.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <time.h>
#include <stdint.h>
#include <limits.h>
#include <ctype.h>
#include "qsoripper_ffi.h"
#include "backend_ffi_gate.h"
#include "json_parser.h"
#include "app.h"
#include "extra_fields.h"
#include "extra_editor.h"
#include "conflict_editor.h"
#include "upload_review.h"

/* ── Compile-time settings ─────────────────────────────────────────────── */

#define APP_TITLE       L"QsoRipper"
#define WINDOW_CLASS    L"QsoRipperWin32"
#define FONT_NAME       L"Consolas"
#define FONT_SIZE       14
#define TIMER_ID        1
#define TIMER_MS        100
#define STATUS_LIFETIME_MS  3000
#define LOOKUP_DEBOUNCE_MS  500
#define LOOKUP_RETRY_INITIAL_MS 2000
#define LOOKUP_RETRY_MAX_MS 60000
#define RIG_POLL_MS         500
#define SPACE_WEATHER_REFRESH_MS (60 * 60 * 1000ULL)
/* Tuning / behaviour constants */
#define MAX_FIELD_LEN   256
#define FREQ_FIELD_WIDTH_CHARS 12

/* ── Menu item IDs ─────────────────────────────────────────────────────── */

#define IDM_FILE_EXIT        1001
#define IDM_FILE_PENDING     1002
#define IDM_FILE_UPLOAD_REVIEW 1003
#define IDM_HELP_KEYBOARD    1101
#define IDM_HELP_ABOUT       1102

/* Custom window messages */
#define WM_APP_LOOKUP_DONE   (WM_APP + 1)
#define WM_APP_RIG_DONE      (WM_APP + 2)
#define WM_APP_QSO_LOADED    (WM_APP + 3)
#define WM_APP_LOG_DONE      (WM_APP + 4)
#define WM_APP_WEATHER_DONE  (WM_APP + 5)
#define WM_APP_QSO_DETAIL_DONE (WM_APP + 6)
#define WM_APP_QSO_DELETE_DONE (WM_APP + 7)
#define WM_APP_PENDING_DONE  (WM_APP + 8)
#define WM_APP_PENDING_ACK_FAILED (WM_APP + 9)
#define WM_APP_UPLOAD_REVIEW_DONE (WM_APP + 10)

/* ── Color palette (Win2K classic theme) ────────────────────────────────── */

#define CLR_BG          RGB(212, 208, 200)  /* COLOR_BTNFACE */
#define CLR_FIELD_BG    RGB(255, 255, 255)  /* White field background */
#define CLR_TEXT        RGB(0, 0, 0)        /* Black text */
#define CLR_CYAN        RGB(0, 128, 128)    /* Teal for accents */
#define CLR_YELLOW      RGB(255, 255, 0)
#define CLR_ORANGE      RGB(220, 100, 0)
#define CLR_WHITE       RGB(255, 255, 255)
#define CLR_GRAY        RGB(50, 50, 50)
#define CLR_DARKGRAY    RGB(20, 20, 20)
#define CLR_GREEN           RGB(0, 128, 0)
#define CLR_BRIGHT_GREEN    RGB(0, 255, 0)
#define CLR_RED         RGB(192, 0, 0)
#define CLR_BLUE_BG     RGB(0, 0, 128)      /* Navy selection */
#define CLR_FORM_BORDER RGB(128, 128, 128)  /* Group box border */
#define CLR_MAGENTA     RGB(128, 0, 128)
#define CLR_FOOTER_BG   RGB(0, 0, 128)      /* Navy footer */
#define CLR_FOOTER_FG   RGB(255, 255, 255)  /* White footer text */
#define CLR_LABEL       RGB(0, 0, 0)        /* Black labels */
#define CLR_HEADER_BG   RGB(0, 0, 128)      /* Navy header */
#define CLR_HEADER_FG   RGB(255, 255, 255)  /* White header text */
#define CLR_HIGHLIGHT   RGB(0, 0, 128)      /* Selection highlight */
#define CLR_HILITE_FG   RGB(255, 255, 255)  /* Selection text */

/* ── Band / Mode constants ─────────────────────────────────────────────── */

static const char *BANDS[] = {
    "160M","80M","60M","40M","30M","20M","17M","15M","12M","10M","6M","2M","70CM"
};
static const char *MODES[] = {
    "SSB","CW","FT8","FT4","RTTY","PSK31","AM","FM"
};
static const double BAND_DEFAULT_FREQS[] = {
    1.900, 3.750, 5.330, 7.150, 10.125, 14.225, 18.100,
    21.200, 24.940, 28.400, 50.125, 146.520, 446.000
};
#define DEFAULT_BAND_IDX 5
#define NUM_BANDS 13
#define NUM_MODES 8

/* ── Form fields ───────────────────────────────────────────────────────── */

enum Field {
    FIELD_CALLSIGN, FIELD_BAND, FIELD_MODE,
    FIELD_RST_SENT, FIELD_RST_RCVD,
    FIELD_COMMENT,  FIELD_NOTES,
    FIELD_FREQ,     FIELD_DATE, FIELD_TIME,
    /* Advanced fields */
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

static const char *FIELD_LABELS[] = {
    "Callsign", "Band", "Mode",
    "RST Sent", "RST Rcvd",
    "Comment",  "Notes",
    "Freq MHz", "Date", "Time",
    /* Advanced labels */
    "Time Off", "Station Call", "QTH", "Worked Op Call", "Name",
    "Grid", "Country", "DXCC",
    "CQ Zone", "ITU Zone", "Continent",
    "TX Power", "Submode", "Contest ID",
    "Serial Sent", "Serial Rcvd",
    "Exch Sent", "Exch Rcvd",
    "Prop Mode", "Sat Name", "Sat Mode",
    "IOTA", "ARRL Sect", "State", "County", "SKCC",
    "QSL Sent", "QSL Sent Date",
    "QSL Rcvd", "QSL Rcvd Date",
    "LoTW Sent", "LoTW Rcvd",
    "eQSL Sent", "eQSL Rcvd",
    "QRZ Log ID", "QRZ Book ID",
    "Station Call", "Operator Call",
    "Profile", "Operator Name",
    "Grid", "Country",
    "State", "County",
    "ARRL Sect", "DXCC",
    "CQ Zone", "ITU Zone",
    "Latitude", "Longitude",
    "CW RX WPM", "CW Transcript",
    "Local ID", "Sync Status", "Created",
    "Updated", "Extra ADIF"
};

static const char *AdvancedFieldLabel(enum Field f)
{
    switch (f) {
    case FIELD_CALLSIGN:
        return "Worked Call";
    case FIELD_WORKED_OPERATOR_CALLSIGN:
        return "Operator Call";
    case FIELD_SNAPSHOT_STATION_CALLSIGN:
        return "Profile Stn Call";
    case FIELD_SNAPSHOT_OPERATOR_CALLSIGN:
        return "Profile Op Call";
    default:
        return FIELD_LABELS[f];
    }
}

static const int FIELD_MAX_LEN[] = {
    30, 0, 0,  /* callsign, band(cycle), mode(cycle) */
    8,  8,      /* rst sent, rst rcvd */
    250, 250,   /* comment, notes */
    14, 14, 14, /* freq, date, time */
    /* Advanced max lengths */
    14, 30, 60, 30, 60, /* time_off, station callsign, qth, worked_operator, worked_name */
    14, 60, 14,         /* worked_grid, worked_country, worked_dxcc */
    14, 14, 8,          /* worked_cq_zone, worked_itu_zone, worked_continent */
    14, 14, 30,         /* tx_power, submode, contest_id */
    14, 14,             /* serial_sent, serial_rcvd */
    60, 60,             /* exchange_sent, exchange_rcvd */
    14, 30, 14,         /* prop_mode, sat_name, sat_mode */
    14, 14, 14, 30, 16, /* iota, arrl_section, worked_state, worked_county, skcc */
    14, 14, 14, 14,     /* qsl statuses and dates */
    6, 6, 6, 6,         /* lotw/eqsl tri-state fields */
    30, 30,             /* qrz ids */
    30, 30,             /* station and operator callsigns */
    60, 60,             /* station profile and operator name */
    14, 60, 14, 30,     /* station grid, country, state, county */
    14, 14, 14, 14,     /* station arrl, dxcc, cq, itu */
    20, 20,             /* station latitude, longitude */
    8, 250,             /* cw rx wpm, transcript */
    63, 20, 24, 24, 250 /* local id, sync status, created, updated, extra fields */
};

/* ── Async lookup message structs ──────────────────────────────────────── */

typedef struct {
    HWND hwnd;
    char callsign[64];
    unsigned generation;
} LookupThreadArg;

typedef struct {
    char callsign[64];
    char name[64];
    char qth[64];
    char grid[16];
    char country[64];
    int  cq_zone;
    int  has_data;
    int  not_found;
    char error_msg[128];
    unsigned generation;
} LookupResultMsg;

/* ── Rig poll message structs ──────────────────────────────────────────── */

typedef struct {
    HWND hwnd;
} RigPollArg;

typedef struct {
    int  connected;
    char freq_display[32];
    char freq_mhz[16];
    char band[8];
    char mode[16];
} RigPollResult;

typedef struct {
    HWND hwnd;
} SpaceWeatherArg;

typedef struct {
    int has_data;
    double k_index;
    double solar_flux;
    int sunspot_number;
} SpaceWeatherResult;

typedef struct {
    HWND hwnd;
    char local_id[64];
} QsoDetailLoadArg;

typedef struct {
    int loaded;
    char local_id[64];
    QsrQsoDetail detail;
    struct QsrEditSession *session;
    ExtraMap extra_fields;
} QsoDetailLoadResult;

typedef struct {
    HWND hwnd;
    char local_id[64];
    char callsign[16];
} QsoDeleteArg;

typedef struct {
    int ok;
    char callsign[16];
} QsoDeleteResult;

static void LoadSelectedQso(void);

/* ── Recent QSO record ─────────────────────────────────────────────────── */

typedef struct {
    char utc[24];
    char callsign[16];
    char band[8];
    char mode[8];
    char rst_sent[8];
    char rst_rcvd[8];
    char country[32];
    char grid[8];
    char local_id[64];
} RecentQso;

/* ── Application state ─────────────────────────────────────────────────── */

typedef struct {
    /* Focus / navigation */
    enum Field focused_field;
    int band_idx, mode_idx;
    int qso_list_focused;
    int search_focused;
    int field_all_selected;   /* 1 = next keypress replaces entire field */
    int qso_selected;        /* -1 = none */
    int running;
    int help_visible;

    /* QSO timer */
    int qso_timer_active;
    ULONGLONG qso_started_at;
    int timestamp_automatic;

    /* Form field buffers */
    char callsign[32];
    char station_callsign[32];
    char rst_sent[8];
    char rst_rcvd[8];
    char comment[256];
    char notes[256];
    char freq_mhz[16];
    char original_freq_mhz[16];
    int rst_sent_manual;
    int rst_rcvd_manual;
    uint64_t rst_sent_revision;
    uint64_t rst_rcvd_revision;
    int lookup_field_manual[FIELD_COUNT];
    char date[16];
    char time_str[16];

    /* Advanced view state */
    int advanced_view;        /* 0 = basic, 1 = advanced */
    int advanced_tab;         /* 0=Core, 1=Lookup, 2=QSL, 3=Contest, 4=Station, 5=Transcript, 6=Metadata */

    /* Advanced field buffers */
    char time_off[16];
    char qth[64];
    char worked_operator_callsign[32];
    char worked_name[64];
    char worked_grid[16];
    char imported_grid[16];
    int imported_grid_unverified;
    char worked_country[64];
    char worked_dxcc[16];
    char worked_cq_zone[16];
    char worked_itu_zone[16];
    char worked_continent[8];
    char tx_power[16];
    char submode[16];
    char contest_id[32];
    char serial_sent[16];
    char serial_rcvd[16];
    char exchange_sent[64];
    char exchange_rcvd[64];
    char prop_mode[16];
    char sat_name[32];
    char sat_mode[16];
    char iota[16];
    char arrl_section[16];
    char worked_state[16];
    char worked_county[32];
    char skcc[16];
    char qsl_sent_status[16];
    char qsl_sent_date[16];
    char qsl_rcvd_status[16];
    char qsl_rcvd_date[16];
    char lotw_sent[8];
    char lotw_rcvd[8];
    char eqsl_sent[8];
    char eqsl_rcvd[8];
    char qrz_log_id[32];
    char qrz_book_id[32];
    char snapshot_station_callsign[32];
    char snapshot_operator_callsign[32];
    char snapshot_profile[64];
    char snapshot_operator_name[64];
    char snapshot_grid[16];
    char snapshot_country[64];
    char snapshot_state[16];
    char snapshot_county[32];
    char snapshot_arrl_section[16];
    char snapshot_dxcc[16];
    char snapshot_cq_zone[16];
    char snapshot_itu_zone[16];
    char snapshot_latitude[24];
    char snapshot_longitude[24];
    char cw_rx_wpm[8];
    char cw_transcript[256];
    char metadata_local_id[64];
    char sync_status[24];
    char created_at[32];
    char updated_at[32];
    char extra_fields[256];

    /* Cursor positions per field */
    int cursor_pos[FIELD_COUNT];

    /* Hit-test rectangles for click-to-focus (populated during paint) */
    RECT field_rects[FIELD_COUNT];
    RECT advanced_tab_rects[7];
    int  field_rects_valid;
    int  qso_list_y;  /* top of QSO list panel for click detection */
    int  qso_list_row_h; /* row height in QSO list */

    /* Search */
    char search_text[64];
    int search_cursor;

    /* Status bar */
    char status_text[256];
    int status_is_error;
    ULONGLONG status_created_at;

    /* Lookup */
    char lookup_name[64];
    char lookup_qth[64];
    char lookup_grid[16];
    char lookup_country[64];
    int  lookup_cq_zone;
    int  has_lookup;
    int  lookup_in_progress;
    int  lookup_not_found;
    char lookup_error[128];
    ULONGLONG lookup_retry_at;
    unsigned lookup_retry_delay_ms;
    int  log_in_progress;

    /* Recent QSOs (heap-allocated; grows as needed) */
    RecentQso *recent_qsos;
    int recent_count;
    int recent_capacity;
    int qso_loading;

    /* Scroll offset for QSO list */
    int qso_scroll;
    int qso_page_size;

    /* Space weather */
    double k_index;
    double solar_flux;
    int sunspot_number;
    int has_weather;
    int weather_loading;
    ULONGLONG last_weather_refresh;

    /* Rig control */
    int  rig_enabled;
    int  rig_connected;
    int  rig_poll_in_progress;
    ULONGLONG last_rig_poll;
    char rig_freq_display[32];
    char rig_freq_mhz[16];
    char rig_band[8];
    char rig_mode[16];

    /* Editing existing QSO */
    char editing_local_id[64];
    char unsupported_band[32];
    char unsupported_mode[32];
    int band_requires_selection;
    int mode_requires_selection;
    char original_rst_sent[8];
    char original_rst_rcvd[8];
    int qso_detail_loading;
    int qso_delete_in_progress;

    /* Lookup debounce */
    ULONGLONG last_callsign_change;
    char last_looked_up[32];
    /* Generation counter for in-flight lookups. Incremented when the form
       is cleared (Esc, Log, QSO load) so any pending result whose generation
       no longer matches is discarded and cannot poison last_looked_up. */
    unsigned lookup_generation;

    /* Confirm delete dialog */
    int confirm_delete_visible;

    /* GDI objects */
    HFONT hFont;
    HFONT hFontBold;
    HFONT hFontMed;
    HFONT hFontMedBold;
    HFONT hFontSmall;
    HFONT hFontSmallBold;
    int char_w, char_h;
    int med_cw, med_ch;
    int list_cw, list_ch;

    HWND hwnd;
} AppState;

static AppState g_state;
static AppState g_submitted_form;
static char g_submitted_operation_id[37];
static AppState g_loaded_form;
static int FormMatchesSubmitted(AppState *submitted);

/* ── Backend mode ──────────────────────────────────────────────────────── */

enum BackendMode { BACKEND_CLI, BACKEND_FFI };

/* Function pointer types for dynamically loaded FFI functions */
typedef struct QsrClient *(*fn_qsr_connect)(const char *);
typedef void (*fn_qsr_disconnect)(struct QsrClient *);
typedef const char *(*fn_qsr_last_error)(void);
typedef int32_t (*fn_qsr_log_qso)(struct QsrClient *, const struct QsrLogQsoRequest *, struct QsrLogQsoResult *);
typedef int32_t (*fn_qsr_update_qso)(struct QsrClient *, const struct QsrUpdateQsoRequest *);
typedef int32_t (*fn_qsr_log_qso_hz)(struct QsrClient *, const struct QsrLogQsoRequest *, struct QsrLogQsoResult *, uint64_t);
typedef int32_t (*fn_qsr_update_qso_hz)(struct QsrClient *, const struct QsrUpdateQsoRequest *, uint64_t);
typedef int32_t (*fn_qsr_log_qso_hz_reports)(struct QsrClient *, const struct QsrLogQsoRequest *, struct QsrLogQsoResult *, uint64_t, const char *, const char *);
typedef int32_t (*fn_qsr_update_qso_hz_reports)(struct QsrClient *, const struct QsrUpdateQsoRequest *, uint64_t, const char *, const char *, uint32_t);
typedef int32_t (*fn_qsr_get_qso)(struct QsrClient *, const char *, struct QsrQsoDetail *);
typedef int32_t (*fn_qsr_edit_open)(struct QsrClient *, const char *, struct QsrQsoDetail *, struct QsrEditSession **);
typedef struct QsrEditSession *(*fn_qsr_edit_session_clone)(const struct QsrEditSession *);
typedef void (*fn_qsr_edit_session_free)(struct QsrEditSession *);
typedef struct QsrExtraFields *(*fn_qsr_edit_extra_fields)(const struct QsrEditSession *);
typedef int32_t (*fn_qsr_edit_grid_unverified)(const struct QsrEditSession *);
typedef size_t (*fn_qsr_extra_fields_count)(const struct QsrExtraFields *);
typedef int32_t (*fn_qsr_extra_fields_get)(const struct QsrExtraFields *, size_t, struct QsrExtraField *);
typedef void (*fn_qsr_extra_fields_free)(struct QsrExtraFields *);
typedef int32_t (*fn_qsr_log_qso_structured)(struct QsrClient *, const struct QsrLogQsoRequest *, struct QsrLogQsoResult *, uint64_t, const char *, const char *, const struct QsrExtraField *, size_t);
typedef int32_t (*fn_qsr_log_qso_once_structured)(struct QsrClient *, const struct QsrLogQsoRequest *, struct QsrLogQsoResult *, int32_t *, uint8_t *, size_t, uint64_t, const char *, const char *, const struct QsrExtraField *, size_t);
typedef int32_t (*fn_qsr_pending_create_count)(void);
typedef int32_t (*fn_qsr_pending_create_details)(size_t, uint8_t *, size_t, uint8_t *, size_t);
typedef int32_t (*fn_qsr_pending_create_open)(const char *, struct QsrQsoDetail *, struct QsrExtraFields **);
typedef int32_t (*fn_qsr_retry_pending_create)(struct QsrClient *, const char *, struct QsrLogQsoResult *, int32_t *);
typedef int32_t (*fn_qsr_ack_pending_create)(const char *);
typedef int32_t (*fn_qsr_list_unresolved_uploads)(struct QsrClient *, struct QsrUnresolvedUploadList **);
typedef size_t (*fn_qsr_unresolved_upload_count)(const struct QsrUnresolvedUploadList *);
typedef int32_t (*fn_qsr_unresolved_upload_get)(const struct QsrUnresolvedUploadList *, size_t, QsrUnresolvedUploadEntry *);
typedef void (*fn_qsr_unresolved_upload_free)(struct QsrUnresolvedUploadList *);
typedef int32_t (*fn_qsr_resolve_unresolved_upload)(struct QsrClient *, const char *, const char *, int32_t, const char *, int32_t, const char *);
typedef int32_t (*fn_qsr_edit_save_structured)(struct QsrClient *, const struct QsrEditSession *, const struct QsrUpdateQsoRequest *, uint64_t, const char *, const char *, uint32_t, const struct QsrExtraField *, size_t, uint32_t, struct QsrMergeConflict **);
typedef size_t (*fn_qsr_merge_conflict_count)(const struct QsrMergeConflict *);
typedef struct QsrExtraFields *(*fn_qsr_merge_conflict_fields)(const struct QsrMergeConflict *, size_t, uint32_t);
typedef int32_t (*fn_qsr_merge_conflict_resolve)(struct QsrClient *, const struct QsrMergeConflict *, const uint32_t *, size_t, struct QsrMergeConflict **);
typedef void (*fn_qsr_merge_conflict_free)(struct QsrMergeConflict *);
typedef int32_t (*fn_qsr_delete_qso)(struct QsrClient *, const char *);
typedef int32_t (*fn_qsr_list_qsos)(struct QsrClient *, struct QsrQsoList *);
typedef void (*fn_qsr_free_qso_list)(struct QsrQsoList *);
typedef int32_t (*fn_qsr_lookup)(struct QsrClient *, const char *, struct QsrLookupResult *);
typedef int32_t (*fn_qsr_get_rig_status)(struct QsrClient *, struct QsrRigStatus *);
typedef int32_t (*fn_qsr_get_space_weather)(struct QsrClient *, struct QsrSpaceWeather *);

static struct {
    enum BackendMode mode;

    /* FFI state */
    HMODULE           ffi_dll;
    struct QsrClient *ffi_client;
    fn_qsr_connect          pf_connect;
    fn_qsr_disconnect       pf_disconnect;
    fn_qsr_last_error       pf_last_error;
    fn_qsr_log_qso          pf_log_qso;
    fn_qsr_update_qso       pf_update_qso;
    fn_qsr_log_qso_hz       pf_log_qso_hz;
    fn_qsr_update_qso_hz    pf_update_qso_hz;
    fn_qsr_log_qso_hz_reports pf_log_qso_hz_reports;
    fn_qsr_update_qso_hz_reports pf_update_qso_hz_reports;
    fn_qsr_get_qso          pf_get_qso;
    fn_qsr_edit_open pf_edit_open;
    fn_qsr_edit_session_clone pf_edit_session_clone;
    fn_qsr_edit_session_free pf_edit_session_free;
    fn_qsr_edit_extra_fields pf_edit_extra_fields;
    fn_qsr_edit_grid_unverified pf_edit_grid_unverified;
    fn_qsr_extra_fields_count pf_extra_fields_count;
    fn_qsr_extra_fields_get pf_extra_fields_get;
    fn_qsr_extra_fields_free pf_extra_fields_free;
    fn_qsr_log_qso_structured pf_log_qso_structured;
    fn_qsr_log_qso_once_structured pf_log_qso_once_structured;
    fn_qsr_pending_create_count pf_pending_create_count;
    fn_qsr_pending_create_details pf_pending_create_details;
    fn_qsr_pending_create_open pf_pending_create_open;
    fn_qsr_retry_pending_create pf_retry_pending_create;
    fn_qsr_ack_pending_create pf_ack_pending_create;
    fn_qsr_list_unresolved_uploads pf_list_unresolved_uploads;
    fn_qsr_unresolved_upload_count pf_unresolved_upload_count;
    fn_qsr_unresolved_upload_get pf_unresolved_upload_get;
    fn_qsr_unresolved_upload_free pf_unresolved_upload_free;
    fn_qsr_resolve_unresolved_upload pf_resolve_unresolved_upload;
    fn_qsr_edit_save_structured pf_edit_save_structured;
    fn_qsr_merge_conflict_count pf_merge_conflict_count;
    fn_qsr_merge_conflict_fields pf_merge_conflict_fields;
    fn_qsr_merge_conflict_resolve pf_merge_conflict_resolve;
    fn_qsr_merge_conflict_free pf_merge_conflict_free;
    fn_qsr_delete_qso       pf_delete_qso;
    fn_qsr_list_qsos        pf_list_qsos;
    fn_qsr_free_qso_list    pf_free_qso_list;
    fn_qsr_lookup            pf_lookup;
    fn_qsr_get_rig_status   pf_get_rig_status;
    fn_qsr_get_space_weather pf_get_space_weather;
    BackendFfiGate ffi_gate;

    /* CLI state */
    char cli_path[MAX_PATH];
} g_backend;

static ExtraMap g_extra_map;
static struct QsrEditSession *g_edit_session;
static unsigned long long g_extra_revision;
static unsigned long long g_submitted_extra_revision;
static int g_extra_modified;
static int g_extra_available;
static char *g_cli_base_qso;
static size_t g_cli_base_qso_len;
static struct QsrMergeConflict *g_pending_conflict;
static AppState g_conflict_form;
static unsigned long long g_conflict_extra_revision;
static char g_restored_rejected_id[37];
static int g_upload_review_busy;

static int StructuredFfiAvailable(void)
{
    return g_backend.pf_edit_open && g_backend.pf_edit_session_clone && g_backend.pf_edit_session_free &&
           g_backend.pf_edit_extra_fields && g_backend.pf_extra_fields_count &&
           g_backend.pf_extra_fields_get && g_backend.pf_extra_fields_free &&
           g_backend.pf_log_qso_structured && g_backend.pf_edit_save_structured &&
           g_backend.pf_merge_conflict_count && g_backend.pf_merge_conflict_fields &&
           g_backend.pf_merge_conflict_resolve && g_backend.pf_merge_conflict_free;
}

/* ── Forward declarations ──────────────────────────────────────────────── */

static LRESULT CALLBACK WndProc(HWND, UINT, WPARAM, LPARAM);
static void PaintAll(HWND hwnd, HDC hdc, RECT *rc);
static void OnKeyDown(HWND hwnd, WPARAM vk, LPARAM lp);
static void OnChar(HWND hwnd, WPARAM ch);
static void OnTimer(HWND hwnd);
static int IsOperationId(const char *id);
static void StartPendingAck(HWND hwnd, const char *id);
static void ReviewRejectedCreate(HWND hwnd, const char *id);
static void StartUploadReview(HWND hwnd);
static int ParseCliQso(const char *json, QsrQsoDetail *detail);
static void ApplyLoadedQsoDetail(const char *local_id, const QsrQsoDetail *detail);
static void InitState(void);
static void ClearForm(void);
static void ApplyLookupResult(LookupResultMsg *res);
static void PerformFfiLookup(const char *callsign, LookupResultMsg *res);
static int LookupRetryReady(ULONGLONG now);
static int LookupDebounceReady(ULONGLONG now);
static void ClearLookupDisplay(void);
static int FieldIsEngineManaged(enum Field f);
static int FfiReportsSupported(void);
static int ReportInputAllowed(enum Field f, WPARAM ch);
static uint32_t ReportChanges(void);
static void SetStatus(const char *msg, int is_error);
static void LogQso(void);
static void RefreshQsoList(void);
static void RefreshQsoListAsync(HWND hwnd);
static void FetchSpaceWeather(void);
static void LoadSelectedQso(void);
static void DeleteSelectedQso(void);
static int  AdvancedFormHeight(void);
static int  PaintAdvancedForm(HDC hdc, int y_start, int w);
static void InitBackend(void);
static void ShutdownBackend(void);
static int AcquireFfiClient(struct QsrClient **client_out);
static void ReleaseFfiClient(void);

static char *FieldBuffer(enum Field f);
static int   FieldMaxLen(enum Field f);
static void  DrawField(HDC, int, int, int, const char *, int, int, int, int);
static void  DrawTextField(HDC, enum Field, int, int, int, int, int, int);
static void  DrawCycleField(HDC, int, int, int, const char *, int, int, int);
static void  ApplyModeDefaults(void);
static void  InsertChar(enum Field f, char c);
static int   UiTextToWide(const char *text, int len, wchar_t *wbuf, int wbuf_len);
static void  ApplyRigPollResult(const RigPollResult *res);
static void  ApplyLoadedQsoDetail(const char *local_id, const QsrQsoDetail *detail);

/* ── Utility: safe string helpers ──────────────────────────────────────── */

static void safe_strcpy(char *dst, size_t dstsz, const char *src)
{
    if (!src) { dst[0] = 0; return; }
    size_t len = strlen(src);
    if (len >= dstsz) len = dstsz - 1;
    memcpy(dst, src, len);
    dst[len] = 0;
}

static void safe_strcat(char *dst, size_t dstsz, const char *src)
{
    size_t cur = strlen(dst);
    size_t avail = dstsz - cur;
    if (avail <= 1) return;
    safe_strcpy(dst + cur, avail, src);
}

/* Parse "HH:MM" into seconds since midnight, or -1 on error. */
static int parse_hhmm_to_seconds(const char *s)
{
    if (!s) return -1;
    if (!(s[0] >= '0' && s[0] <= '9')) return -1;
    if (!(s[1] >= '0' && s[1] <= '9')) return -1;
    if (s[2] != ':') return -1;
    if (!(s[3] >= '0' && s[3] <= '9')) return -1;
    if (!(s[4] >= '0' && s[4] <= '9')) return -1;
    if (s[5] != 0) return -1;
    int h = (s[0] - '0') * 10 + (s[1] - '0');
    int m = (s[3] - '0') * 10 + (s[4] - '0');
    if (h > 23 || m > 59) return -1;
    return h * 3600 + m * 60;
}

/* Compute duration in seconds between two "HH:MM" timestamps.
   Returns -1 if either input cannot be parsed. If time_off is earlier
   than time_on (e.g. a QSO that crossed midnight) the result wraps by
   adding 24 hours so the displayed duration is non-negative. */
static int qso_duration_seconds(const char *time_on, const char *time_off)
{
    int on = parse_hhmm_to_seconds(time_on);
    int off = parse_hhmm_to_seconds(time_off);
    if (on < 0 || off < 0) return -1;
    int diff = off - on;
    if (diff < 0) diff += 24 * 3600;
    return diff;
}

/* Convert raw MHz decimal string to radio-style: "14.225000" -> "14.225.000" */
static void freq_to_radio_style(const char *mhz_str, char *out, size_t outsz)
{
    if (outsz == 0) return;
    double mhz = atof(mhz_str);
    if (!(mhz >= 0.0 && mhz <= 1000000000.0)) { out[0] = 0; return; }
    unsigned long long hz = (unsigned long long)(mhz * 1000000.0 + 0.5);
    unsigned long long whole_mhz = hz / 1000000;
    unsigned long long khz = (hz % 1000000) / 1000;
    unsigned long long fractional_hz = hz % 1000;
    int written = snprintf(out, outsz, "%llu.%03llu.%03llu", whole_mhz, khz, fractional_hz);
    if (written < 0 || (size_t)written >= outsz) {
        /* Decimal MHz needs one fewer separator and preserves the exact Hz. */
        safe_strcpy(out, outsz, strlen(mhz_str) < outsz ? mhz_str : "");
    }
}

/* Parse radio-style freq "14.225.000" to raw MHz double (14.225000).
   Also accepts plain decimal "14.22500". */
static double freq_parse_mhz(const char *s)
{
    /* Count dots to detect radio-style format */
    int dots = 0;
    for (const char *p = s; *p; p++)
        if (*p == '.') dots++;

    if (dots == 2) {
        /* Radio-style: MHz.kHz.Hz. Two-digit legacy tails are tens of Hz. */
        unsigned long long whole_mhz = 0, khz = 0, fractional_hz = 0;
        char tail[16] = {0};
        if (sscanf(s, "%llu.%llu.%15[0-9]", &whole_mhz, &khz, tail) >= 2) {
            size_t tail_len = strlen(tail);
            if (tail_len > 0) {
                fractional_hz = strtoull(tail, NULL, 10);
                if (tail_len == 1)
                    fractional_hz *= 100;
                else if (tail_len == 2)
                    fractional_hz *= 10;
            }
            return (double)whole_mhz + (double)khz / 1000.0 + (double)fractional_hz / 1000000.0;
        }
        return 0.0;
    }
    return atof(s);
}

static int frequency_is_valid(const char *s)
{
    while (isspace((unsigned char)*s)) s++;
    if (!*s) return 1;

    int dots = 0;
    int digits[3] = {0, 0, 0};
    const char *p = s;
    while (*p && !isspace((unsigned char)*p)) {
        if (*p == '.') {
            if (++dots > 2) return 0;
        } else if (*p >= '0' && *p <= '9') {
            digits[dots]++;
        } else {
            return 0;
        }
        p++;
    }
    while (isspace((unsigned char)*p)) p++;
    if (*p || digits[0] + digits[1] + digits[2] == 0) return 0;
    if (dots == 2 && (!digits[0] || !digits[1] || !digits[2] || digits[1] > 3 || digits[2] > 3)) return 0;
    if (dots == 1 && digits[1] > 6) return 0;

    double mhz = freq_parse_mhz(s);
    return mhz >= 0.000001 && mhz <= 1000000000.0;
}

static uint64_t frequency_hz(const char *text)
{
    return (uint64_t)(freq_parse_mhz(text) * 1000000.0 + 0.5);
}

/* ── CLI runner: execute `qr <args>` and capture stdout ────────────────── */

static WCHAR g_cli_path[MAX_PATH];

static int TryCliCandidate(const WCHAR *base, const WCHAR *config, int versioned)
{
    if (versioned)
        _snwprintf(g_cli_path, MAX_PATH,
                   L"%s\\qsoripper-cli\\%s\\net10.0\\QsoRipper.Cli.exe", base, config);
    else
        _snwprintf(g_cli_path, MAX_PATH,
                   L"%s\\qsoripper-cli\\%s\\QsoRipper.Cli.exe", base, config);
    g_cli_path[MAX_PATH - 1] = L'\0';
    return GetFileAttributesW(g_cli_path) != INVALID_FILE_ATTRIBUTES;
}

static void FindCliPath(void)
{
    DWORD path_len = GetEnvironmentVariableW(L"QSORIPPER_CLI_PATH", g_cli_path, MAX_PATH);
    if (path_len > 0 && path_len < MAX_PATH && GetFileAttributesW(g_cli_path) != INVALID_FILE_ATTRIBUTES)
        return;
    /* Try to find QsoRipper.Cli.exe relative to our own exe:
       We're at: .../artifacts/publish/qsoripper-win32/Release/qsoripper-win32.exe
       CLI is at: .../artifacts/publish/qsoripper-cli/{Debug|Release}[/net10.0]/QsoRipper.Cli.exe */
    WCHAR module[MAX_PATH];
    GetModuleFileNameW(NULL, module, MAX_PATH);

    /* Walk up to artifacts/publish */
    WCHAR *p = wcsrchr(module, L'\\');
    if (p) *p = 0; /* strip exe name */
    p = wcsrchr(module, L'\\');
    int is_debug = p && _wcsicmp(p + 1, L"Debug") == 0;
    if (p) *p = 0; /* strip Release|Debug */
    p = wcsrchr(module, L'\\');
    if (p) *p = 0; /* strip qsoripper-win32 */

    const WCHAR *preferred = is_debug ? L"Debug" : L"Release";
    const WCHAR *alternate = is_debug ? L"Release" : L"Debug";
    if (TryCliCandidate(module, preferred, 1)) return;
    if (TryCliCandidate(module, preferred, 0)) return;
    if (TryCliCandidate(module, alternate, 1)) return;
    if (TryCliCandidate(module, alternate, 0)) return;

    /* Fallback: assume on PATH — log a diagnostic so developers can tell
       the launcher didn't find a local build artifact. */
    OutputDebugStringW(L"FindCliPath: no local CLI artifact found; "
                       L"falling back to PATH lookup for QsoRipper.Cli.exe\n");
    wcscpy_s(g_cli_path, MAX_PATH, L"QsoRipper.Cli.exe");
}

typedef struct {
    HANDLE pipe;
    unsigned char *bytes;
    size_t length;
} CliInput;

static unsigned __stdcall WriteCliInput(void *param)
{
    CliInput *input = (CliInput *)param;
    size_t offset = 0;
    while (offset < input->length) {
        DWORD wrote = 0;
        DWORD chunk = input->length - offset > 65536 ? 65536 : (DWORD)(input->length - offset);
        if (!WriteFile(input->pipe, input->bytes + offset, chunk, &wrote, NULL) || !wrote) break;
        offset += wrote;
    }
    CloseHandle(input->pipe);
    free(input->bytes);
    free(input);
    return 0;
}

static char *RunQrCommandWithInputExit(const char *args, const unsigned char *input_bytes,
                                       size_t input_length, DWORD *exit_code_out, size_t *output_length_out)
{
    SECURITY_ATTRIBUTES sa = {0};
    sa.nLength = sizeof(sa);
    sa.bInheritHandle = TRUE;

    HANDLE hReadPipe, hWritePipe, inputRead = NULL, inputWrite = NULL;
    if (!CreatePipe(&hReadPipe, &hWritePipe, &sa, 0))
        return NULL;
    SetHandleInformation(hReadPipe, HANDLE_FLAG_INHERIT, 0);
    if (input_bytes && (!CreatePipe(&inputRead, &inputWrite, &sa, 0) ||
        !SetHandleInformation(inputWrite, HANDLE_FLAG_INHERIT, 0))) {
        if (inputRead) CloseHandle(inputRead);
        if (inputWrite) CloseHandle(inputWrite);
        CloseHandle(hReadPipe); CloseHandle(hWritePipe);
        return NULL;
    }

    /* Build wide command line: "<g_cli_path>" <args>
       g_cli_path is already wide; args is ASCII — widen it in place.
       Heap-allocate to avoid a 16 KB stack frame (C6262). */
    enum { CMD_CHARS = 8192 };
    WCHAR *wcmdline = (WCHAR *)malloc(CMD_CHARS * sizeof(WCHAR));
    if (!wcmdline) {
        if (inputRead) CloseHandle(inputRead);
        if (inputWrite) CloseHandle(inputWrite);
        CloseHandle(hReadPipe);
        CloseHandle(hWritePipe);
        return NULL;
    }
    int pos = _snwprintf(wcmdline, CMD_CHARS, L"\"%s\" ", g_cli_path);
    if (pos < 0 || pos >= CMD_CHARS) { /* overflow */
        if (inputRead) CloseHandle(inputRead);
        if (inputWrite) CloseHandle(inputWrite);
        free(wcmdline);
        CloseHandle(hReadPipe);
        CloseHandle(hWritePipe);
        return NULL;
    }
    /* Convert the narrow args to wide and append */
    if (!MultiByteToWideChar(CP_UTF8, 0, args, -1, wcmdline + pos, CMD_CHARS - pos)) {
        if (inputRead) CloseHandle(inputRead);
        if (inputWrite) CloseHandle(inputWrite);
        free(wcmdline);
        CloseHandle(hReadPipe);
        CloseHandle(hWritePipe);
        return NULL;
    }
    wcmdline[CMD_CHARS - 1] = L'\0';

    STARTUPINFOW si = {0};
    si.cb = sizeof(si);
    si.dwFlags = STARTF_USESTDHANDLES | STARTF_USESHOWWINDOW;
    si.hStdOutput = hWritePipe;
    HANDLE nullError = INVALID_HANDLE_VALUE;
    if (input_bytes || output_length_out)
        nullError = CreateFileW(L"NUL", GENERIC_WRITE, FILE_SHARE_READ | FILE_SHARE_WRITE,
                                &sa, OPEN_EXISTING, FILE_ATTRIBUTE_NORMAL, NULL);
    if ((input_bytes || output_length_out) && nullError == INVALID_HANDLE_VALUE) {
        if (inputRead) CloseHandle(inputRead);
        if (inputWrite) CloseHandle(inputWrite);
        free(wcmdline); CloseHandle(hReadPipe); CloseHandle(hWritePipe);
        return NULL;
    }
    si.hStdError  = nullError != INVALID_HANDLE_VALUE ? nullError : hWritePipe;
    si.hStdInput  = inputRead ? inputRead : INVALID_HANDLE_VALUE;
    si.wShowWindow = SW_HIDE;

    PROCESS_INFORMATION pi = {0};

    if (!CreateProcessW(NULL, wcmdline, NULL, NULL, TRUE,
                        CREATE_NO_WINDOW, NULL, NULL, &si, &pi)) {
        if (nullError != INVALID_HANDLE_VALUE) CloseHandle(nullError);
        if (inputRead) CloseHandle(inputRead);
        if (inputWrite) CloseHandle(inputWrite);
        free(wcmdline);
        CloseHandle(hReadPipe);
        CloseHandle(hWritePipe);
        return NULL;
    }
    if (nullError != INVALID_HANDLE_VALUE) CloseHandle(nullError);
    free(wcmdline);
    CloseHandle(hWritePipe);
    if (inputRead) CloseHandle(inputRead);
    if (inputWrite) {
        CliInput *input = (CliInput *)calloc(1, sizeof(*input));
        if (input) {
            input->bytes = (unsigned char *)malloc(input_length ? input_length : 1);
            if (input->bytes) {
                if (input_length) memcpy(input->bytes, input_bytes, input_length);
                input->length = input_length;
                input->pipe = inputWrite;
                uintptr_t writer = _beginthreadex(NULL, 0, WriteCliInput, input, 0, NULL);
                if (writer) CloseHandle((HANDLE)writer);
                else { CloseHandle(inputWrite); free(input->bytes); free(input); }
            } else { CloseHandle(inputWrite); free(input); }
        } else CloseHandle(inputWrite);
    }

    /* Read all stdout (byte stream — CLI outputs UTF-8) */
    char *output = (char *)malloc(8192);
    if (!output) {
        WaitForSingleObject(pi.hProcess, 5000);
        CloseHandle(pi.hProcess);
        CloseHandle(pi.hThread);
        CloseHandle(hReadPipe);
        return NULL;
    }
    DWORD totalRead = 0;
    DWORD capacity = 8192;
    for (;;) {
        if (totalRead + 1024 >= capacity) {
            if (capacity > MAXDWORD / 2) {
                free(output); CloseHandle(pi.hProcess); CloseHandle(pi.hThread); CloseHandle(hReadPipe);
                return NULL;
            }
            DWORD newCapacity = capacity * 2;
            char *grown = (char *)realloc(output, newCapacity);
            if (!grown) {
                free(output);
                WaitForSingleObject(pi.hProcess, 5000);
                CloseHandle(pi.hProcess);
                CloseHandle(pi.hThread);
                CloseHandle(hReadPipe);
                return NULL;
            }
            output = grown;
            capacity = newCapacity;
        }
        DWORD bytesRead = 0;
        if (!ReadFile(hReadPipe, output + totalRead, 1024, &bytesRead, NULL) || bytesRead == 0)
            break;
        totalRead += bytesRead;
    }
    output[totalRead] = 0;
    if (output_length_out) *output_length_out = totalRead;

    DWORD wait_result = WaitForSingleObject(pi.hProcess, 5000);
    DWORD exit_code = 1;
    BOOL got_exit_code = (wait_result == WAIT_OBJECT_0) &&
                         GetExitCodeProcess(pi.hProcess, &exit_code);
    CloseHandle(pi.hProcess);
    CloseHandle(pi.hThread);
    CloseHandle(hReadPipe);

    if (!got_exit_code) {
        free(output);
        return NULL;
    }
    if (exit_code_out) *exit_code_out = exit_code;
    return output;
}

static char *RunQrCommandWithExit(const char *args, DWORD *exit_code_out)
{
    return RunQrCommandWithInputExit(args, NULL, 0, exit_code_out, NULL);
}

static char *RunQrCommand(const char *args)
{
    DWORD exit_code = 1;
    char *output = RunQrCommandWithExit(args, &exit_code);
    if (exit_code != 0) { free(output); return NULL; }
    return output;
}

#ifdef QSORIPPER_WIN32_TESTING
char *qsr_test_run_qr_command_input(const char *args, const unsigned char *bytes, size_t length)
{
    DWORD exit_code = 1;
    char *output = RunQrCommandWithInputExit(args, bytes, length, &exit_code, NULL);
    if (exit_code != 0) { free(output); return NULL; }
    return output;
}
void qsr_test_set_cli_path(const WCHAR *path)
{
    if (!path) {
        g_cli_path[0] = L'\0';
        return;
    }
    wcsncpy_s(g_cli_path, MAX_PATH, path, _TRUNCATE);
}

char *qsr_test_run_qr_command(const char *args)
{
    return RunQrCommand(args);
}

int qsr_test_ui_text_to_wide(const char *text, wchar_t *wbuf, int wbuf_len)
{
    if (!text || !wbuf || wbuf_len <= 0) return 0;
    return UiTextToWide(text, -1, wbuf, wbuf_len);
}

UINT qsr_test_ui_text_codepage(void)
{
    return CP_UTF8;
}

void qsr_test_reset_state(void)
{
    InitState();
    g_submitted_operation_id[0] = 0;
    ZeroMemory(&g_backend, sizeof(g_backend));
    g_restored_rejected_id[0] = 0;
}

static int qsr_test_pending_count_value;
static int qsr_test_safe_log_result;
static char qsr_test_pending_id[37];
static int32_t qsr_test_pending_count(void) { return qsr_test_pending_count_value; }
static int32_t qsr_test_pending_details(size_t i, uint8_t *id, size_t id_len, uint8_t *call, size_t call_len)
{
    if (i != 0 || !qsr_test_pending_id[0]) return -1;
    safe_strcpy((char *)id, id_len, qsr_test_pending_id);
    safe_strcpy((char *)call, call_len, "K1REJ");
    return 0;
}
static int32_t qsr_test_pending_open(const char *id, QsrQsoDetail *detail, struct QsrExtraFields **fields)
{ (void)id; (void)detail; (void)fields; return -1; }
static int32_t qsr_test_pending_retry(struct QsrClient *client, const char *id, QsrLogQsoResult *out, int32_t *state)
{ (void)client; (void)id; (void)out; (void)state; return -1; }
static int32_t qsr_test_pending_ack(const char *id) { (void)id; return 0; }
static int32_t qsr_test_safe_log(struct QsrClient *client, const QsrLogQsoRequest *req,
    QsrLogQsoResult *out, int32_t *state, uint8_t *id, size_t id_size, uint64_t hz, const char *sent, const char *received,
    const QsrExtraField *fields, size_t count)
{
    (void)hz; (void)sent; (void)received; (void)fields; (void)count;
    if (qsr_test_safe_log_result) return qsr_test_safe_log_result;
    safe_strcpy((char *)id, id_size, "00000000-0000-4000-8000-000000000001");
    safe_strcpy((char *)out->local_id, sizeof(out->local_id), "00000000-0000-4000-8000-000000000002");
    *state = 1;
    return g_backend.pf_log_qso(client, req, out);
}

void qsr_test_set_pending_count(int count) { qsr_test_pending_count_value = count; }
void qsr_test_set_safe_log_result(int result) { qsr_test_safe_log_result = result; }
void qsr_test_disable_safe_log(void) { g_backend.pf_log_qso_once_structured = NULL; }

void qsr_test_set_backend_ffi(struct QsrClient *client,
                              fn_qsr_log_qso log_qso_fn,
                              fn_qsr_update_qso update_qso_fn)
{
    g_backend.mode = BACKEND_FFI;
    g_backend.pf_log_qso = log_qso_fn;
    g_backend.pf_update_qso = update_qso_fn;
    qsr_test_pending_count_value = 0;
    qsr_test_safe_log_result = 0;
    qsr_test_pending_id[0] = 0;
    g_backend.pf_log_qso_once_structured = qsr_test_safe_log;
    g_backend.pf_pending_create_count = qsr_test_pending_count;
    g_backend.pf_pending_create_details = qsr_test_pending_details;
    g_backend.pf_pending_create_open = qsr_test_pending_open;
    g_backend.pf_retry_pending_create = qsr_test_pending_retry;
    g_backend.pf_ack_pending_create = qsr_test_pending_ack;
    backend_ffi_gate_init(&g_backend.ffi_gate, client);
}

void qsr_test_set_report_exports(fn_qsr_log_qso_hz_reports log_fn,
                                 fn_qsr_update_qso_hz_reports update_fn)
{
    g_backend.pf_log_qso_hz_reports = log_fn;
    g_backend.pf_update_qso_hz_reports = update_fn;
}

void qsr_test_set_log_in_progress(int active) { g_state.log_in_progress = active; }

void qsr_test_set_backend_ffi_get_delete_weather(struct QsrClient *client,
                                                 fn_qsr_get_qso get_qso_fn,
                                                 fn_qsr_delete_qso delete_qso_fn,
                                                 fn_qsr_get_space_weather get_space_weather_fn)
{
    g_backend.mode = BACKEND_FFI;
    g_backend.pf_get_qso = get_qso_fn;
    g_backend.pf_delete_qso = delete_qso_fn;
    g_backend.pf_get_space_weather = get_space_weather_fn;
    backend_ffi_gate_init(&g_backend.ffi_gate, client);
}

void qsr_test_set_form_basics(const char *callsign, const char *date, const char *time_str)
{
    if (callsign) safe_strcpy(g_state.callsign, sizeof(g_state.callsign), callsign);
    if (date) safe_strcpy(g_state.date, sizeof(g_state.date), date);
    if (time_str) safe_strcpy(g_state.time_str, sizeof(g_state.time_str), time_str);
    if (date || time_str) g_state.timestamp_automatic = 0;
}

void qsr_test_set_automatic_timestamp(const char *date, const char *time_str)
{
    if (date) safe_strcpy(g_state.date, sizeof(g_state.date), date);
    if (time_str) safe_strcpy(g_state.time_str, sizeof(g_state.time_str), time_str);
    g_state.timestamp_automatic = 1;
}

const char *qsr_test_get_date_field(void)
{
    return g_state.date;
}

const char *qsr_test_get_time_field(void)
{
    return g_state.time_str;
}

void qsr_test_insert_char(enum Field field, char ch)
{
    InsertChar(field, ch);
}
int qsr_test_report_input_allowed(enum Field field, WPARAM ch) { return ReportInputAllowed(field, ch); }
uint32_t qsr_test_report_changes(void) { return ReportChanges(); }

void qsr_test_select_all_field(enum Field field)
{
    g_state.focused_field = field;
    g_state.field_all_selected = 1;
}

void qsr_test_set_band_mode_indices(int band_idx, int mode_idx)
{
    if (band_idx >= 0 && band_idx < NUM_BANDS) g_state.band_idx = band_idx;
    if (mode_idx >= 0 && mode_idx < NUM_MODES) g_state.mode_idx = mode_idx;
}

void qsr_test_set_freq_field(const char *freq)
{
    if (freq) safe_strcpy(g_state.freq_mhz, sizeof(g_state.freq_mhz), freq);
}

void qsr_test_set_selected_recent_qso(const char *local_id, const char *callsign)
{
    free(g_state.recent_qsos);
    g_state.recent_qsos = (RecentQso *)calloc(1, sizeof(RecentQso));
    if (!g_state.recent_qsos) {
        g_state.recent_count = 0;
        g_state.recent_capacity = 0;
        g_state.qso_selected = -1;
        return;
    }
    if (local_id) safe_strcpy(g_state.recent_qsos[0].local_id, sizeof(g_state.recent_qsos[0].local_id), local_id);
    if (callsign) safe_strcpy(g_state.recent_qsos[0].callsign, sizeof(g_state.recent_qsos[0].callsign), callsign);
    g_state.recent_count = 1;
    g_state.recent_capacity = 1;
    g_state.qso_selected = 0;
}

void qsr_test_set_focused_field(enum Field field)
{
    if (field >= 0 && field < FIELD_COUNT) {
        g_state.focused_field = field;
    }
}

void qsr_test_set_rig_enabled(int enabled)
{
    g_state.rig_enabled = enabled;
}

void qsr_test_apply_rig_result(int connected, const char *freq_display,
                               const char *freq_mhz, const char *band, const char *mode)
{
    RigPollResult res;
    ZeroMemory(&res, sizeof(res));
    res.connected = connected;
    if (freq_display) safe_strcpy(res.freq_display, sizeof(res.freq_display), freq_display);
    if (freq_mhz) safe_strcpy(res.freq_mhz, sizeof(res.freq_mhz), freq_mhz);
    if (band) safe_strcpy(res.band, sizeof(res.band), band);
    if (mode) safe_strcpy(res.mode, sizeof(res.mode), mode);
    ApplyRigPollResult(&res);
}

const char *qsr_test_get_freq_field(void)
{
    return g_state.freq_mhz;
}
const char *qsr_test_get_band(void) { return BANDS[g_state.band_idx]; }
const char *qsr_test_get_mode(void) { return MODES[g_state.mode_idx]; }

const char *qsr_test_get_rst_sent(void) { return g_state.rst_sent; }
void qsr_test_set_rst_sent(const char *report) { safe_strcpy(g_state.rst_sent, sizeof(g_state.rst_sent), report); }
void qsr_test_set_rst_rcvd(const char *report) { safe_strcpy(g_state.rst_rcvd, sizeof(g_state.rst_rcvd), report); }
const char *qsr_test_get_worked_grid(void) { return g_state.worked_grid; }
const char *qsr_test_get_qth(void) { return g_state.qth; }
void qsr_test_clear_lookup(void) { ClearLookupDisplay(); }
void qsr_test_load_report(const char *report)
{
    QsrQsoDetail detail;
    ZeroMemory(&detail, sizeof(detail));
    safe_strcpy((char *)detail.callsign, sizeof(detail.callsign), "K1ABC");
    safe_strcpy((char *)detail.band, sizeof(detail.band), "20M");
    safe_strcpy((char *)detail.mode, sizeof(detail.mode), "SSB");
    safe_strcpy((char *)detail.rst_sent, sizeof(detail.rst_sent), report);
    ApplyLoadedQsoDetail("test-id", &detail);
}
void qsr_test_load_signed_report(void) { qsr_test_load_report("-10"); }
void qsr_test_load_detail_values(const char *band, const char *mode)
{
    QsrQsoDetail detail;
    ZeroMemory(&detail, sizeof(detail));
    safe_strcpy((char *)detail.callsign, sizeof(detail.callsign), "K1ABC");
    safe_strcpy((char *)detail.band, sizeof(detail.band), band);
    safe_strcpy((char *)detail.mode, sizeof(detail.mode), mode);
    ApplyLoadedQsoDetail("test-id", &detail);
}
void qsr_test_load_frequency(const char *frequency)
{
    QsrQsoDetail detail;
    ZeroMemory(&detail, sizeof(detail));
    safe_strcpy((char *)detail.callsign, sizeof(detail.callsign), "K1ABC");
    safe_strcpy((char *)detail.band, sizeof(detail.band), "20M");
    safe_strcpy((char *)detail.mode, sizeof(detail.mode), "SSB");
    safe_strcpy((char *)detail.freq_mhz, sizeof(detail.freq_mhz), frequency);
    ApplyLoadedQsoDetail("test-id", &detail);
}
const char *qsr_test_get_rst_rcvd(void) { return g_state.rst_rcvd; }
int qsr_test_needs_band_or_mode_selection(void) { return g_state.band_requires_selection || g_state.mode_requires_selection; }
void qsr_test_select_next_value(enum Field field)
{
    g_state.focused_field = field;
    OnKeyDown(NULL, VK_RIGHT, 0);
}
void qsr_test_delete_field(enum Field field)
{
    qsr_test_select_all_field(field);
    OnKeyDown(NULL, VK_BACK, 0);
}
int qsr_test_ffi_reports_supported(void) { return FfiReportsSupported(); }
void qsr_test_set_time_off(const char *value) { safe_strcpy(g_state.time_off, sizeof(g_state.time_off), value); }
const char *qsr_test_get_status(void) { return g_state.status_text; }

int qsr_test_freq_field_width_chars(void)
{
    return FREQ_FIELD_WIDTH_CHARS;
}

unsigned long long qsr_test_parse_freq_hz(const char *freq)
{
    return (unsigned long long)(freq_parse_mhz(freq) * 1000000.0 + 0.5);
}
int qsr_test_frequency_is_valid(const char *freq) { return frequency_is_valid(freq); }

void qsr_test_invoke_log_qso(void)
{
    LogQso();
}

void qsr_test_invoke_load_selected_qso(void)
{
    LoadSelectedQso();
}

void qsr_test_invoke_delete_selected_qso(void)
{
    DeleteSelectedQso();
}

void qsr_test_invoke_fetch_space_weather(void)
{
    FetchSpaceWeather();
}

unsigned qsr_test_get_lookup_generation(void)
{
    return g_state.lookup_generation;
}

const char *qsr_test_get_last_looked_up(void)
{
    return g_state.last_looked_up;
}

int qsr_test_lookup_retry_scheduled(void) { return g_state.last_callsign_change != 0; }
const char *qsr_test_lookup_error(void) { return g_state.lookup_error; }
int qsr_test_lookup_not_found(void) { return g_state.lookup_not_found; }
unsigned qsr_test_lookup_retry_delay(void) { return g_state.lookup_retry_delay_ms; }
int qsr_test_lookup_retry_waits_until_deadline(void)
{
    return g_state.lookup_retry_at && !LookupRetryReady(g_state.lookup_retry_at - 1) &&
           LookupRetryReady(g_state.lookup_retry_at);
}
void qsr_test_set_lookup_in_progress(int active) { g_state.lookup_in_progress = active; }
int qsr_test_lookup_in_progress(void) { return g_state.lookup_in_progress; }
int qsr_test_pending_debounce_survives_inflight(void)
{
    g_state.last_callsign_change = 1;
    g_state.lookup_retry_at = 0;
    g_state.lookup_in_progress = 1;
    int blocked = !LookupDebounceReady(1001);
    g_state.lookup_in_progress = 0;
    return blocked && LookupDebounceReady(1001) && g_state.last_callsign_change == 1;
}
void qsr_test_run_ffi_lookup(struct QsrClient *client, fn_qsr_lookup lookup_fn, const char *callsign)
{
    LookupResultMsg *res = (LookupResultMsg *)calloc(1, sizeof(LookupResultMsg));
    if (!res) return;
    g_backend.mode = BACKEND_FFI;
    g_backend.pf_lookup = lookup_fn;
    backend_ffi_gate_init(&g_backend.ffi_gate, client);
    safe_strcpy(res->callsign, sizeof(res->callsign), callsign);
    res->generation = g_state.lookup_generation;
    PerformFfiLookup(callsign, res);
    ApplyLookupResult(res);
}
void qsr_test_apply_lookup_failure(const char *callsign, unsigned generation)
{
    LookupResultMsg *res = (LookupResultMsg *)calloc(1, sizeof(LookupResultMsg));
    if (!res) return;
    safe_strcpy(res->callsign, sizeof(res->callsign), callsign);
    safe_strcpy(res->error_msg, sizeof(res->error_msg), "Lookup failed");
    res->generation = generation;
    ApplyLookupResult(res);
}

void qsr_test_clear_form(void)
{
    ClearForm();
}

void qsr_test_apply_lookup_result(const char *callsign, unsigned generation, int has_data)
{
    LookupResultMsg *res = (LookupResultMsg *)calloc(1, sizeof(LookupResultMsg));
    if (!res) return;
    if (callsign) safe_strcpy(res->callsign, sizeof(res->callsign), callsign);
    res->generation = generation;
    res->has_data = has_data ? 1 : 0;
    if (has_data) {
        safe_strcpy(res->name,    sizeof(res->name),    "Test Name");
        safe_strcpy(res->qth,     sizeof(res->qth),     "Test QTH");
        safe_strcpy(res->grid,    sizeof(res->grid),    "FN31");
        safe_strcpy(res->country, sizeof(res->country), "United States");
        res->cq_zone = 5;
    }
    /* ApplyLookupResult takes ownership and frees res. */
    ApplyLookupResult(res);
}

int qsr_test_qso_duration_seconds(const char *time_on, const char *time_off)
{
    return qso_duration_seconds(time_on, time_off);
}
#endif

/* Append a properly quoted Windows command-line argument to cmd.
   Follows the Microsoft C/C++ argument parsing rules:
     - Wrap the value in double quotes.
     - Escape every embedded " as \".
     - Before each " (including the closing one), double any immediately
       preceding run of backslashes so they are not mis-parsed as escapes.
   See: https://learn.microsoft.com/en-us/cpp/c-language/parsing-c-command-line-arguments */
static int AppendArg(char *cmd, size_t cmd_sz, const char *flag, const char *val)
{
    if (!val || strlen(cmd) + strlen(flag) + strlen(val) * 2 + 5 >= cmd_sz) {
        SetStatus("Command is too long", 1);
        return 0;
    }
    safe_strcat(cmd, cmd_sz, " ");
    safe_strcat(cmd, cmd_sz, flag);
    safe_strcat(cmd, cmd_sz, " \"");

    size_t cur = strlen(cmd);
    const char *s = val;
    while (*s) {
        size_t num_bs = 0;
        while (*s == '\\') {
            num_bs++;
            s++;
        }

        if (*s == '"') {
            for (size_t i = 0; i < num_bs * 2 + 1; i++) {
                if (cur + 1 < cmd_sz) cmd[cur++] = '\\';
            }
            if (cur + 1 < cmd_sz) cmd[cur++] = '"';
            s++;
        } else if (*s == '\0') {
            for (size_t i = 0; i < num_bs * 2; i++) {
                if (cur + 1 < cmd_sz) cmd[cur++] = '\\';
            }
        } else {
            for (size_t i = 0; i < num_bs; i++) {
                if (cur + 1 < cmd_sz) cmd[cur++] = '\\';
            }
            if (cur + 1 < cmd_sz) cmd[cur++] = *s;
            s++;
        }
    }
    cmd[cur] = '\0';

    safe_strcat(cmd, cmd_sz, "\"");
    return 1;
}

/* ── Field buffer accessor ─────────────────────────────────────────────── */

static char *FieldBufferForState(AppState *state, enum Field f)
{
    switch (f) {
    case FIELD_CALLSIGN:      return state->callsign;
    case FIELD_STATION_CALLSIGN:return state->station_callsign;
    case FIELD_RST_SENT:      return state->rst_sent;
    case FIELD_RST_RCVD:      return state->rst_rcvd;
    case FIELD_COMMENT:       return state->comment;
    case FIELD_NOTES:         return state->notes;
    case FIELD_FREQ:          return state->freq_mhz;
    case FIELD_DATE:          return state->date;
    case FIELD_TIME:          return state->time_str;
    case FIELD_TIME_OFF:      return state->time_off;
    case FIELD_QTH:           return state->qth;
    case FIELD_WORKED_OPERATOR_CALLSIGN:return state->worked_operator_callsign;
    case FIELD_WORKED_NAME:   return state->worked_name;
    case FIELD_WORKED_GRID:   return state->worked_grid;
    case FIELD_WORKED_COUNTRY:return state->worked_country;
    case FIELD_WORKED_DXCC:   return state->worked_dxcc;
    case FIELD_WORKED_CQ_ZONE:return state->worked_cq_zone;
    case FIELD_WORKED_ITU_ZONE:return state->worked_itu_zone;
    case FIELD_WORKED_CONTINENT:return state->worked_continent;
    case FIELD_TX_POWER:      return state->tx_power;
    case FIELD_SUBMODE:       return state->submode;
    case FIELD_CONTEST_ID:    return state->contest_id;
    case FIELD_SERIAL_SENT:   return state->serial_sent;
    case FIELD_SERIAL_RCVD:   return state->serial_rcvd;
    case FIELD_EXCHANGE_SENT: return state->exchange_sent;
    case FIELD_EXCHANGE_RCVD: return state->exchange_rcvd;
    case FIELD_PROP_MODE:     return state->prop_mode;
    case FIELD_SAT_NAME:      return state->sat_name;
    case FIELD_SAT_MODE:      return state->sat_mode;
    case FIELD_IOTA:          return state->iota;
    case FIELD_ARRL_SECTION:  return state->arrl_section;
    case FIELD_WORKED_STATE:  return state->worked_state;
    case FIELD_WORKED_COUNTY: return state->worked_county;
    case FIELD_SKCC:          return state->skcc;
    case FIELD_QSL_SENT_STATUS:return state->qsl_sent_status;
    case FIELD_QSL_SENT_DATE: return state->qsl_sent_date;
    case FIELD_QSL_RCVD_STATUS:return state->qsl_rcvd_status;
    case FIELD_QSL_RCVD_DATE: return state->qsl_rcvd_date;
    case FIELD_LOTW_SENT:     return state->lotw_sent;
    case FIELD_LOTW_RCVD:     return state->lotw_rcvd;
    case FIELD_EQSL_SENT:     return state->eqsl_sent;
    case FIELD_EQSL_RCVD:     return state->eqsl_rcvd;
    case FIELD_QRZ_LOG_ID:    return state->qrz_log_id;
    case FIELD_QRZ_BOOK_ID:   return state->qrz_book_id;
    case FIELD_SNAPSHOT_STATION_CALLSIGN:return state->snapshot_station_callsign;
    case FIELD_SNAPSHOT_OPERATOR_CALLSIGN:return state->snapshot_operator_callsign;
    case FIELD_SNAPSHOT_PROFILE:return state->snapshot_profile;
    case FIELD_SNAPSHOT_OPERATOR_NAME:return state->snapshot_operator_name;
    case FIELD_SNAPSHOT_GRID:return state->snapshot_grid;
    case FIELD_SNAPSHOT_COUNTRY:return state->snapshot_country;
    case FIELD_SNAPSHOT_STATE:return state->snapshot_state;
    case FIELD_SNAPSHOT_COUNTY:return state->snapshot_county;
    case FIELD_SNAPSHOT_ARRL_SECTION:return state->snapshot_arrl_section;
    case FIELD_SNAPSHOT_DXCC:return state->snapshot_dxcc;
    case FIELD_SNAPSHOT_CQ_ZONE:return state->snapshot_cq_zone;
    case FIELD_SNAPSHOT_ITU_ZONE:return state->snapshot_itu_zone;
    case FIELD_SNAPSHOT_LATITUDE:return state->snapshot_latitude;
    case FIELD_SNAPSHOT_LONGITUDE:return state->snapshot_longitude;
    case FIELD_CW_RX_WPM:     return state->cw_rx_wpm;
    case FIELD_CW_TRANSCRIPT: return state->cw_transcript;
    case FIELD_LOCAL_ID:      return state->metadata_local_id;
    case FIELD_SYNC_STATUS:   return state->sync_status;
    case FIELD_CREATED_AT:    return state->created_at;
    case FIELD_UPDATED_AT:    return state->updated_at;
    case FIELD_EXTRA_FIELDS:  return state->extra_fields;
    default: return NULL; /* band/mode are cycle selectors, FIELD_COUNT sentinel */
    }
}


static char *FieldBuffer(enum Field f)
{
    return FieldBufferForState(&g_state, f);
}

static const char *CliFieldOption(enum Field field, int is_update)
{
    (void)is_update;
    switch (field) {
    case FIELD_RST_SENT: return "--rst-sent";
    case FIELD_RST_RCVD: return "--rst-rcvd";
    case FIELD_COMMENT: return "--comment";
    case FIELD_NOTES: return "--notes";
    case FIELD_WORKED_NAME: return "--name";
    case FIELD_WORKED_GRID: return "--grid";
    case FIELD_WORKED_COUNTRY: return "--country";
    case FIELD_WORKED_CQ_ZONE: return "--cq-zone";
    case FIELD_TX_POWER: return "--tx-power";
    case FIELD_SUBMODE: return "--submode";
    case FIELD_CONTEST_ID: return "--contest-id";
    case FIELD_SERIAL_SENT: return "--serial-sent";
    case FIELD_SERIAL_RCVD: return "--serial-rcvd";
    case FIELD_EXCHANGE_SENT: return "--exchange-sent";
    case FIELD_EXCHANGE_RCVD: return "--exchange-rcvd";
    case FIELD_PROP_MODE: return "--prop-mode";
    case FIELD_SAT_NAME: return "--sat-name";
    case FIELD_SAT_MODE: return "--sat-mode";
    case FIELD_IOTA: return "--iota";
    case FIELD_ARRL_SECTION: return "--arrl-section";
    case FIELD_WORKED_STATE: return "--state";
    case FIELD_WORKED_COUNTY: return "--worked-county";
    case FIELD_SKCC: return "--skcc";
    default: return NULL;
    }
}

static int CliReportSupported(const char *report)
{
    size_t length = strlen(report);
    if (length < 2 || length > 3) return 0;
    for (size_t i = 0; i < length; i++)
        if (report[i] < '0' || report[i] > '9') return 0;
    return 1;
}

static int CliEndTimestamp(char *buffer, size_t size)
{
    unsigned year, month, day;
    if (sscanf(g_state.date, "%u-%u-%u", &year, &month, &day) != 3 ||
        year > 9999 || month > 12 || day > 31) return 0;
    if (strcmp(g_state.time_off, g_state.time_str) < 0) {
        SYSTEMTIME date = {0}; FILETIME filetime;
        date.wYear = (WORD)year; date.wMonth = (WORD)month; date.wDay = (WORD)day;
        if (!SystemTimeToFileTime(&date, &filetime)) return 0;
        ULARGE_INTEGER ticks;
        ticks.LowPart = filetime.dwLowDateTime; ticks.HighPart = filetime.dwHighDateTime;
        ticks.QuadPart += 864000000000ULL;
        filetime.dwLowDateTime = ticks.LowPart; filetime.dwHighDateTime = ticks.HighPart;
        if (!FileTimeToSystemTime(&filetime, &date)) return 0;
        year = date.wYear; month = date.wMonth; day = date.wDay;
    }
    return snprintf(buffer, size, "%04u-%02u-%02uT%s:00Z", year, month, day, g_state.time_off) > 0;
}

static const char *FormBand(const AppState *form)
{
    return form->band_requires_selection ? form->unsupported_band : BANDS[form->band_idx];
}

static const char *FormMode(const AppState *form)
{
    if (form->mode_requires_selection) return form->unsupported_mode;
    const char *mode = MODES[form->mode_idx];
    if (strcmp(mode, "FT4") == 0) return "MFSK";
    if (strcmp(mode, "PSK31") == 0) return "PSK";
    return mode;
}

static const char *ModeLabel(const char *mode, const char *submode)
{
    if (_stricmp(mode, "MFSK") == 0 && _stricmp(submode, "FT4") == 0) return "FT4";
    if (_stricmp(mode, "PSK") == 0 && _stricmp(submode, "PSK31") == 0) return "PSK31";
    return mode;
}

static const char *DisplayMode(const AppState *form)
{
    return ModeLabel(FormMode(form), form->submode);
}

static int BuildCliSaveCommand(char *cmd, size_t size, int is_update)
{
    safe_strcpy(cmd, size, is_update ? "update" : "log");
    if (is_update && strcmp(g_state.editing_local_id, g_loaded_form.editing_local_id) != 0) {
        SetStatus("Load the QSO before editing", 1); return 0;
    }
    if (!AppendArg(cmd, size, "", is_update ? g_state.editing_local_id : g_state.callsign)) return 0;
    if (is_update) safe_strcat(cmd, size, " --edit-stdin-v1");
    else safe_strcat(cmd, size, " --protected-stdin-v1");
    size_t base_length = strlen(cmd);
    if (!is_update) {
        if (!AppendArg(cmd, size, "", FormBand(&g_state)) ||
            !AppendArg(cmd, size, "", FormMode(&g_state))) return 0;
        safe_strcat(cmd, size, " --no-enrich");
    } else {
        if (strcmp(g_state.callsign, g_loaded_form.callsign) != 0 &&
            !AppendArg(cmd, size, "--call", g_state.callsign)) return 0;
        if (strcmp(FormBand(&g_state), FormBand(&g_loaded_form)) != 0 &&
            !AppendArg(cmd, size, "--band", FormBand(&g_state))) return 0;
        if (strcmp(FormMode(&g_state), FormMode(&g_loaded_form)) != 0 &&
            !AppendArg(cmd, size, "--mode", FormMode(&g_state))) return 0;
    }

    if (!is_update || strcmp(g_state.date, g_loaded_form.date) != 0 ||
        strcmp(g_state.time_str, g_loaded_form.time_str) != 0) {
        char timestamp[64];
        snprintf(timestamp, sizeof(timestamp), "%sT%s:00Z", g_state.date, g_state.time_str);
        if (!AppendArg(cmd, size, "--at", timestamp)) return 0;
    }
    if ((!is_update && g_state.time_off[0]) ||
        (is_update && strcmp(g_state.time_off, g_loaded_form.time_off) != 0)) {
        char timestamp[64];
        if (!g_state.time_off[0]) { SetStatus("This backend cannot clear end time", 1); return 0; }
        if (!CliEndTimestamp(timestamp, sizeof(timestamp))) { SetStatus("Invalid end date", 1); return 0; }
        if (!AppendArg(cmd, size, "--time-off", timestamp)) return 0;
    }
    if ((!is_update && g_state.freq_mhz[0]) ||
        (is_update && strcmp(g_state.freq_mhz, g_loaded_form.freq_mhz) != 0)) {
        if (!g_state.freq_mhz[0]) { SetStatus("This backend cannot clear frequency", 1); return 0; }
        if (!AppendArg(cmd, size, "--freq", g_state.freq_mhz)) return 0;
    }

    if (g_state.lookup_field_manual[FIELD_QTH] &&
        (is_update ? strcmp(g_state.qth, g_loaded_form.qth) != 0 : g_state.qth[0] != 0)) {
        SetStatus("This backend cannot save QTH", 1); return 0;
    }
    for (int i = 0; i < FIELD_COUNT; i++) {
        enum Field field = (enum Field)i;
        if (field == FIELD_CALLSIGN || field == FIELD_BAND || field == FIELD_MODE ||
            field == FIELD_DATE || field == FIELD_TIME || field == FIELD_TIME_OFF ||
            field == FIELD_FREQ || field == FIELD_QTH || field == FIELD_EXTRA_FIELDS || FieldIsEngineManaged(field)) continue;
        const char *value = FieldBufferForState(&g_state, field);
        const char *original = FieldBufferForState(&g_loaded_form, field);
        if (!value || !original || (is_update ? strcmp(value, original) == 0 : !value[0])) continue;
        if (field == FIELD_SUBMODE && is_update && !value[0] &&
            strcmp(FormMode(&g_state), FormMode(&g_loaded_form)) != 0) continue;
        const char *option = CliFieldOption(field, is_update);
        if (!option) { SetStatus("This backend cannot save that field", 1); return 0; }
        if ((field == FIELD_RST_SENT || field == FIELD_RST_RCVD) && !CliReportSupported(value)) {
            SetStatus("This backend cannot save that report", 1); return 0;
        }
        if (!AppendArg(cmd, size, option, value)) return 0;
    }
    if (!is_update && (!CliReportSupported(g_state.rst_sent) || !CliReportSupported(g_state.rst_rcvd))) {
        SetStatus("This backend cannot save that report", 1); return 0;
    }
    if (is_update && strlen(cmd) == base_length && !g_extra_modified) { SetStatus("No changes to save", 0); return 0; }
    return 1;
}

static int FieldMaxLen(enum Field f)
{
    if (f >= 0 && f < FIELD_COUNT)
        return FIELD_MAX_LEN[f];
    return 0;
}

/* ── GDI drawing helpers ───────────────────────────────────────────────── */

static int UiTextToWide(const char *text, int len, wchar_t *wbuf, int wbuf_len)
{
    return MultiByteToWideChar(CP_UTF8, 0, text, len, wbuf, wbuf_len);
}

static void DrawText_A(HDC hdc, int x, int y, COLORREF fg, const char *text)
{
    SetTextColor(hdc, fg);
    SetBkMode(hdc, TRANSPARENT);
    int len = (int)strlen(text);
    /* Convert to wide */
    wchar_t wbuf[1024];
    int wlen = UiTextToWide(text, len, wbuf, 1024);
    TextOutW(hdc, x, y, wbuf, wlen);
}

static void DrawText_A_BG(HDC hdc, int x, int y, COLORREF fg, COLORREF bg, const char *text)
{
    SetTextColor(hdc, fg);
    SetBkColor(hdc, bg);
    SetBkMode(hdc, OPAQUE);
    int len = (int)strlen(text);
    wchar_t wbuf[1024];
    int wlen = UiTextToWide(text, len, wbuf, 1024);
    TextOutW(hdc, x, y, wbuf, wlen);
    SetBkMode(hdc, TRANSPARENT);
}

static void FillRect_Color(HDC hdc, int x, int y, int w, int h, COLORREF clr)
{
    RECT r = { x, y, x + w, y + h };
    HBRUSH br = CreateSolidBrush(clr);
    FillRect(hdc, &r, br);
    DeleteObject(br);
}

static void DrawBox(HDC hdc, int x, int y, int w, int h, COLORREF border)
{
    HPEN pen = CreatePen(PS_SOLID, 1, border);
    HPEN oldPen = (HPEN)SelectObject(hdc, pen);
    HBRUSH oldBr = (HBRUSH)SelectObject(hdc, GetStockObject(NULL_BRUSH));
    Rectangle(hdc, x, y, x + w, y + h);
    SelectObject(hdc, oldBr);
    SelectObject(hdc, oldPen);
    DeleteObject(pen);
}

static void DrawHLine(HDC hdc, int x1, int x2, int y, COLORREF clr)
{
    HPEN pen = CreatePen(PS_SOLID, 1, clr);
    HPEN old = (HPEN)SelectObject(hdc, pen);
    MoveToEx(hdc, x1, y, NULL);
    LineTo(hdc, x2, y);
    SelectObject(hdc, old);
    DeleteObject(pen);
}

static char FieldHotkey(enum Field f)
{
    switch (f) {
    case FIELD_CALLSIGN:      return 'C';
    case FIELD_BAND:          return 'B';
    case FIELD_MODE:          return 'M';
    case FIELD_RST_SENT:      return 'S';
    case FIELD_RST_RCVD:      return 'R';
    case FIELD_COMMENT:       return 'O';
    case FIELD_NOTES:         return 'N';
    case FIELD_FREQ:          return 'Z';
    case FIELD_DATE:          return 'D';
    case FIELD_TIME:          return 'T';
    case FIELD_WORKED_NAME:   return 'A';
    case FIELD_WORKED_GRID:   return 'G';
    case FIELD_WORKED_COUNTRY:return 'Y';
    case FIELD_WORKED_DXCC:   return 'X';
    case FIELD_WORKED_CQ_ZONE:return 'Z';
    case FIELD_WORKED_ITU_ZONE:return 'V';
    case FIELD_WORKED_CONTINENT:return 'H';
    case FIELD_TIME_OFF:      return 'I';
    case FIELD_QTH:           return 'Q';
    case FIELD_TX_POWER:      return 'W';
    case FIELD_SUBMODE:       return 'U';
    case FIELD_SERIAL_SENT:   return 'E';
    case FIELD_PROP_MODE:     return 'P';
    case FIELD_SKCC:          return 'K';
    default:                  return 0;
    }
}

static void DrawLabelWithHotkey(HDC hdc, int x, int y, COLORREF fg,
                                const char *label, char hotkey, int cw, int ch)
{
    DrawText_A(hdc, x, y, fg, label);
    if (!hotkey) return;
    hotkey = (char)toupper((unsigned char)hotkey);
    int len = (int)strlen(label);
    for (int i = 0; i < len; i++) {
        if (toupper((unsigned char)label[i]) == hotkey) {
            DrawHLine(hdc, x + i * cw, x + (i + 1) * cw,
                      y + ch, fg);
            return;
        }
    }
}

/* Draw a chip-style label: colored background with text */
static void DrawChip(HDC hdc, int x, int y, COLORREF bg, COLORREF fg,
                     const char *text, int cw, int ch)
{
    int tw = (int)strlen(text) * cw + 8;
    FillRect_Color(hdc, x, y, tw, ch + 2, bg);
    DrawText_A(hdc, x + 4, y + 1, fg, text);
}

/* ── Draw a text field (owner-drawn edit box) ──────────────────────────── */

static int NeedsFullEditor(enum Field field)
{
    if (!g_state.editing_local_id[0] ||
        (field != FIELD_COMMENT && field != FIELD_NOTES && field != FIELD_CW_TRANSCRIPT))
        return 0;
    const char *original = FieldBufferForState(&g_loaded_form, field);
    return original && (strlen(original) >= (size_t)FieldMaxLen(field) || strpbrk(original, "\r\n") != NULL);
}

static void DrawFieldValue(HDC hdc, RECT area, const char *value, COLORREF fg,
                           int cursor, int editable, int selected)
{
    WCHAR text[1024];
    int length = value ? (int)strlen(value) : 0;
    int count = length ? UiTextToWide(value, length, text, ARRAYSIZE(text)) : 0;
    for (int i = 0; i < count; i++)
        if (text[i] == L'\r' || text[i] == L'\n' || text[i] == L'\t') text[i] = L' ';

    SetTextColor(hdc, selected ? CLR_HILITE_FG : fg);
    SetBkMode(hdc, TRANSPARENT);
    if (cursor < 0) {
        if (selected) {
            SetBkColor(hdc, CLR_HIGHLIGHT);
            SetBkMode(hdc, OPAQUE);
        }
        if (count) DrawTextW(hdc, text, count, &area, DT_NOPREFIX | DT_SINGLELINE | DT_END_ELLIPSIS);
        SetBkMode(hdc, TRANSPARENT);
        return;
    }

    /* The form tracks byte offsets. Measure the displayed prefix for a UTF-8 value. */
    int chars = cursor >= length ? count : UiTextToWide(value, cursor, NULL, 0);
    SIZE extent = {0};
    if (chars > 0 && chars <= count) GetTextExtentPoint32W(hdc, text, chars, &extent);
    int width = area.right - area.left - (editable ? 2 : 0);
    int offset = extent.cx > width ? extent.cx - width : 0;
    if (count) ExtTextOutW(hdc, area.left - offset, area.top, ETO_CLIPPED, &area, text, (UINT)count, NULL);
    if (editable) FillRect_Color(hdc, area.left + extent.cx - offset, area.top, 2, area.bottom - area.top, CLR_TEXT);
}

static void DrawField(HDC hdc, int x, int y, int width_chars,
                      const char *value, int cursor, int focused,
                      int cw, int ch)
{
    int box_w = width_chars * cw + 6;
    int box_h = ch + 4;

    /* Background — white field with sunken-style border */
    COLORREF bg = CLR_FIELD_BG;
    COLORREF fg = focused ? CLR_TEXT : CLR_DARKGRAY;
    FillRect_Color(hdc, x, y, box_w, box_h, bg);

    /* 3D sunken border */
    if (focused) {
        DrawBox(hdc, x, y, box_w, box_h, CLR_HIGHLIGHT);
    } else {
        HPEN dark = CreatePen(PS_SOLID, 1, RGB(128, 128, 128));
        HPEN light = CreatePen(PS_SOLID, 1, RGB(255, 255, 255));
        HPEN old = (HPEN)SelectObject(hdc, dark);
        MoveToEx(hdc, x, y + box_h - 1, NULL);
        LineTo(hdc, x, y); LineTo(hdc, x + box_w - 1, y);
        SelectObject(hdc, light);
        MoveToEx(hdc, x + box_w - 1, y, NULL);
        LineTo(hdc, x + box_w - 1, y + box_h - 1); LineTo(hdc, x, y + box_h - 1);
        SelectObject(hdc, old);
        DeleteObject(dark); DeleteObject(light);
    }

    int selected = focused && g_state.field_all_selected && value && value[0];
    RECT area = { x + 3, y + 2, x + box_w - 3, y + box_h - 2 };
    DrawFieldValue(hdc, area, value, fg, focused && !selected ? cursor : -1, 1, selected);
}

/* Draw a cycle selector (Band/Mode) with ◀ ▶ indicators */
static void DrawCycleField(HDC hdc, int x, int y, int width_chars,
                           const char *value, int focused, int cw, int ch)
{
    int box_w = width_chars * cw + 6;
    int box_h = ch + 4;

    COLORREF bg = CLR_FIELD_BG;
    FillRect_Color(hdc, x, y, box_w, box_h, bg);
    /* Sunken border, highlight when focused */
    if (focused) {
        DrawBox(hdc, x, y, box_w, box_h, CLR_HIGHLIGHT);
    } else {
        HPEN dark = CreatePen(PS_SOLID, 1, RGB(128, 128, 128));
        HPEN light = CreatePen(PS_SOLID, 1, RGB(255, 255, 255));
        HPEN old = (HPEN)SelectObject(hdc, dark);
        MoveToEx(hdc, x, y + box_h - 1, NULL);
        LineTo(hdc, x, y); LineTo(hdc, x + box_w - 1, y);
        SelectObject(hdc, light);
        MoveToEx(hdc, x + box_w - 1, y, NULL);
        LineTo(hdc, x + box_w - 1, y + box_h - 1); LineTo(hdc, x, y + box_h - 1);
        SelectObject(hdc, old);
        DeleteObject(dark); DeleteObject(light);
    }

    COLORREF fg = focused ? CLR_HIGHLIGHT : CLR_DARKGRAY;

    RECT area = { x + 3, y + 2, x + box_w - 3, y + box_h - 2 };
    if (focused && (int)strlen(value) + 4 <= width_chars) {
        char buf[64];
        snprintf(buf, sizeof(buf), "< %s >", value);
        DrawFieldValue(hdc, area, buf, fg, -1, 0, 0);
    } else {
        DrawFieldValue(hdc, area, value, fg, -1, 0, 0);
    }
}

/* ── Populate date/time with current UTC ───────────────────────────────── */

static void SetCurrentDateTime(void)
{
    SYSTEMTIME st;
    GetSystemTime(&st);
    int length = snprintf(g_state.date, sizeof(g_state.date), "%04d-%02d-%02d",
                          (int)st.wYear, (int)st.wMonth, (int)st.wDay);
    if (length != 10) g_state.date[0] = 0;
    snprintf(g_state.time_str, sizeof(g_state.time_str),
              "%02d:%02d",
              (int)st.wHour, (int)st.wMinute);
}

/* ── Set focused field with select-all ──────────────────────────────────── */

static void SetFocusField(enum Field f)
{
    g_state.focused_field = f;
    g_state.field_all_selected = (f != FIELD_BAND && f != FIELD_MODE);
    if (FieldIsEngineManaged(f)) SetStatus("Read-only: managed by the engine", 0);
    else if (NeedsFullEditor(f)) SetStatus("Read-only preview. Use the GUI to edit long or multiline text.", 0);
    else if (f == FIELD_EXTRA_FIELDS) SetStatus("Press Enter to edit extra fields", 0);
}

static void OpenExtraEditor(HWND hwnd)
{
    if ((g_backend.mode == BACKEND_FFI && (!StructuredFfiAvailable() ||
         (g_state.editing_local_id[0] && !g_edit_session))) ||
        (g_backend.mode == BACKEND_CLI && g_state.editing_local_id[0] && !g_extra_available)) {
        SetStatus("Structured extra fields need an updated backend", 1);
        return;
    }
    ExtraMap before = {0};
    if (!extra_map_clone(&before, &g_extra_map)) {
        SetStatus("Could not open extra fields", 1);
        return;
    }
    int result = extra_editor_show(hwnd, &g_extra_map);
    if (result < 0) SetStatus("Could not open extra fields", 1);
    else if (result && !extra_map_equal(&before, &g_extra_map)) {
        g_extra_modified = 1;
        g_extra_revision++;
        snprintf(g_state.extra_fields, sizeof(g_state.extra_fields), "%llu fields - Enter to edit", (unsigned long long)g_extra_map.count);
        SetStatus("Extra fields updated in draft", 0);
    }
    extra_map_free(&before);
    InvalidateRect(hwnd, NULL, FALSE);
}

/* ── Initialize application state ──────────────────────────────────────── */

static void InitState(void)
{
    memset(&g_state, 0, sizeof(g_state));
    g_state.focused_field = FIELD_CALLSIGN;
    g_state.field_all_selected = 1;
    g_state.band_idx = DEFAULT_BAND_IDX;
    g_state.mode_idx = 0;
    g_state.qso_selected = -1;
    g_state.running = 1;
    g_state.rig_enabled = 1;
    safe_strcpy(g_state.rst_sent, sizeof(g_state.rst_sent), "59");
    safe_strcpy(g_state.rst_rcvd, sizeof(g_state.rst_rcvd), "59");

    { char _tmp[32]; snprintf(_tmp, sizeof(_tmp), "%.6f", BAND_DEFAULT_FREQS[DEFAULT_BAND_IDX]); freq_to_radio_style(_tmp, g_state.freq_mhz, sizeof(g_state.freq_mhz)); }

    SetCurrentDateTime();
    g_state.timestamp_automatic = 1;
}

static void ClearForm(void)
{
    g_restored_rejected_id[0] = 0;
    extra_map_free(&g_extra_map);
    if (g_edit_session && g_backend.pf_edit_session_free) g_backend.pf_edit_session_free(g_edit_session);
    g_edit_session = NULL;
    free(g_cli_base_qso);
    g_cli_base_qso = NULL;
    g_cli_base_qso_len = 0;
    g_extra_modified = 0;
    g_extra_available = 0;
    g_extra_revision++;
    g_state.rst_sent_manual = 0;
    g_state.rst_rcvd_manual = 0;
    g_state.rst_sent_revision = 0;
    g_state.rst_rcvd_revision = 0;
    memset(g_state.lookup_field_manual, 0, sizeof(g_state.lookup_field_manual));
    g_state.callsign[0] = 0;
    g_state.comment[0] = 0;
    g_state.notes[0] = 0;
    { char _tmp[32]; snprintf(_tmp, sizeof(_tmp), "%.6f", BAND_DEFAULT_FREQS[g_state.band_idx]); freq_to_radio_style(_tmp, g_state.freq_mhz, sizeof(g_state.freq_mhz)); }
    SetCurrentDateTime();
    g_state.timestamp_automatic = 1;

    g_state.has_lookup = 0;
    g_state.lookup_not_found = 0;
    g_state.lookup_error[0] = 0;
    g_state.lookup_name[0] = 0;
    g_state.lookup_qth[0] = 0;
    g_state.lookup_grid[0] = 0;
    g_state.lookup_country[0] = 0;
    g_state.lookup_cq_zone = 0;
    g_state.editing_local_id[0] = 0;
    g_state.band_requires_selection = 0;
    g_state.mode_requires_selection = 0;
    g_state.original_rst_sent[0] = 0;
    g_state.original_rst_rcvd[0] = 0;
    g_state.original_freq_mhz[0] = 0;
    g_state.qso_timer_active = 0;
    g_state.qso_started_at = 0;
    g_state.last_looked_up[0] = 0;
    g_state.last_callsign_change = 0;
    g_state.lookup_retry_at = 0;
    g_state.lookup_retry_delay_ms = 0;
    /* Invalidate any in-flight lookup so its result cannot resurrect
       last_looked_up after the form is cleared. See issue #330. */
    g_state.lookup_generation++;
    g_state.lookup_in_progress = 0;
    SetFocusField(FIELD_CALLSIGN);
    g_state.qso_list_focused = 0;
    g_state.search_focused = 0;
    memset(g_state.cursor_pos, 0, sizeof(g_state.cursor_pos));
    ApplyModeDefaults();

    /* Clear advanced field buffers */
    g_state.time_off[0] = 0;
    g_state.qth[0] = 0;
    g_state.worked_name[0] = 0;
    g_state.worked_grid[0] = 0;
    g_state.imported_grid[0] = 0;
    g_state.imported_grid_unverified = 0;
    g_state.worked_country[0] = 0;
    g_state.worked_dxcc[0] = 0;
    g_state.worked_cq_zone[0] = 0;
    g_state.worked_itu_zone[0] = 0;
    g_state.worked_continent[0] = 0;
    g_state.tx_power[0] = 0;
    g_state.contest_id[0] = 0;
    g_state.serial_sent[0] = 0;
    g_state.serial_rcvd[0] = 0;
    g_state.exchange_sent[0] = 0;
    g_state.exchange_rcvd[0] = 0;
    g_state.prop_mode[0] = 0;
    g_state.sat_name[0] = 0;
    g_state.sat_mode[0] = 0;
    g_state.iota[0] = 0;
    g_state.arrl_section[0] = 0;
    g_state.worked_state[0] = 0;
    g_state.worked_county[0] = 0;
    g_state.skcc[0] = 0;
}

static void ClearFormAfterSave(void)
{
    char frequency[sizeof(g_state.freq_mhz)];
    safe_strcpy(frequency, sizeof(frequency), g_state.freq_mhz);
    ClearForm();
    safe_strcpy(g_state.freq_mhz, sizeof(g_state.freq_mhz), frequency);
}

static void ApplyModeDefaults(void)
{
    const char *mode = MODES[g_state.mode_idx];
    const char *submode = strcmp(mode, "FT4") == 0 || strcmp(mode, "PSK31") == 0 ? mode : "";
    safe_strcpy(g_state.submode, sizeof(g_state.submode), submode);
    g_state.cursor_pos[FIELD_SUBMODE] = (int)strlen(submode);
    const char *rst = (_stricmp(mode, "CW") == 0 || _stricmp(mode, "RTTY") == 0)
                      ? "599" : "59";
    if (!g_state.rst_sent_manual) {
        safe_strcpy(g_state.rst_sent, sizeof(g_state.rst_sent), rst);
        g_state.cursor_pos[FIELD_RST_SENT] = (int)strlen(rst);
    }
    if (!g_state.rst_rcvd_manual) {
        safe_strcpy(g_state.rst_rcvd, sizeof(g_state.rst_rcvd), rst);
        g_state.cursor_pos[FIELD_RST_RCVD] = (int)strlen(rst);
    }
}


static void SetStatus(const char *msg, int is_error)
{
    safe_strcpy(g_state.status_text, sizeof(g_state.status_text), msg);
    g_state.status_is_error = is_error;
    g_state.status_created_at = GetTickCount64();
}

/* ── FFI integration: Log QSO ──────────────────────────────────────────── */

static void fill_log_request(QsrLogQsoRequest *req)
{
    memset(req, 0, sizeof(*req));
    safe_strcpy((char *)req->callsign, sizeof(req->callsign), g_state.callsign);
    safe_strcpy((char *)req->station_callsign, sizeof(req->station_callsign), g_state.station_callsign);
    safe_strcpy((char *)req->band, sizeof(req->band), FormBand(&g_state));
    safe_strcpy((char *)req->mode, sizeof(req->mode), FormMode(&g_state));

    char dt[64];
    snprintf(dt, sizeof(dt), "%s %s", g_state.date, g_state.time_str);
    safe_strcpy((char *)req->datetime, sizeof(req->datetime), dt);

    /* Parse RST strings into components */
    int len = (int)strlen(g_state.rst_sent);
    if (len >= 2) {
        req->rst_sent.readability = (unsigned char)g_state.rst_sent[0] - '0';
        req->rst_sent.strength    = (unsigned char)g_state.rst_sent[1] - '0';
        if (len >= 3) req->rst_sent.tone = (unsigned char)g_state.rst_sent[2] - '0';
    }
    len = (int)strlen(g_state.rst_rcvd);
    if (len >= 2) {
        req->rst_rcvd.readability = (unsigned char)g_state.rst_rcvd[0] - '0';
        req->rst_rcvd.strength    = (unsigned char)g_state.rst_rcvd[1] - '0';
        if (len >= 3) req->rst_rcvd.tone = (unsigned char)g_state.rst_rcvd[2] - '0';
    }

    if (g_state.freq_mhz[0]) {
        unsigned long long freq_khz =
            (unsigned long long)(freq_parse_mhz(g_state.freq_mhz) * 1000.0 + 0.5);
        req->freq_khz = freq_khz;
    }

    safe_strcpy((char *)req->comment,       sizeof(req->comment),       g_state.comment);
    safe_strcpy((char *)req->notes,          sizeof(req->notes),          g_state.notes);
    safe_strcpy((char *)req->worked_operator_callsign, sizeof(req->worked_operator_callsign), g_state.worked_operator_callsign);
    safe_strcpy((char *)req->worked_name,    sizeof(req->worked_name),    g_state.worked_name);
    safe_strcpy((char *)req->worked_grid,    sizeof(req->worked_grid),    g_state.worked_grid);
    safe_strcpy((char *)req->worked_country, sizeof(req->worked_country), g_state.worked_country);
    safe_strcpy((char *)req->worked_dxcc,    sizeof(req->worked_dxcc),    g_state.worked_dxcc);
    safe_strcpy((char *)req->worked_cq_zone, sizeof(req->worked_cq_zone), g_state.worked_cq_zone);
    safe_strcpy((char *)req->worked_itu_zone,sizeof(req->worked_itu_zone),g_state.worked_itu_zone);
    safe_strcpy((char *)req->worked_continent,sizeof(req->worked_continent),g_state.worked_continent);
    safe_strcpy((char *)req->tx_power,       sizeof(req->tx_power),       g_state.tx_power);
    safe_strcpy((char *)req->submode,        sizeof(req->submode),        g_state.submode);
    safe_strcpy((char *)req->contest_id,     sizeof(req->contest_id),     g_state.contest_id);
    safe_strcpy((char *)req->serial_sent,    sizeof(req->serial_sent),    g_state.serial_sent);
    safe_strcpy((char *)req->serial_rcvd,    sizeof(req->serial_rcvd),    g_state.serial_rcvd);
    safe_strcpy((char *)req->exchange_sent,  sizeof(req->exchange_sent),  g_state.exchange_sent);
    safe_strcpy((char *)req->exchange_rcvd,  sizeof(req->exchange_rcvd),  g_state.exchange_rcvd);
    safe_strcpy((char *)req->prop_mode,      sizeof(req->prop_mode),      g_state.prop_mode);
    safe_strcpy((char *)req->sat_name,       sizeof(req->sat_name),       g_state.sat_name);
    safe_strcpy((char *)req->sat_mode,       sizeof(req->sat_mode),       g_state.sat_mode);
    safe_strcpy((char *)req->iota,           sizeof(req->iota),           g_state.iota);
    safe_strcpy((char *)req->arrl_section,   sizeof(req->arrl_section),   g_state.arrl_section);
    safe_strcpy((char *)req->worked_state,   sizeof(req->worked_state),   g_state.worked_state);
    safe_strcpy((char *)req->worked_county,  sizeof(req->worked_county),  g_state.worked_county);
    safe_strcpy((char *)req->skcc,           sizeof(req->skcc),           g_state.skcc);
    safe_strcpy((char *)req->qsl_sent_status, sizeof(req->qsl_sent_status), g_state.qsl_sent_status);
    safe_strcpy((char *)req->qsl_sent_date, sizeof(req->qsl_sent_date), g_state.qsl_sent_date);
    safe_strcpy((char *)req->qsl_rcvd_status, sizeof(req->qsl_rcvd_status), g_state.qsl_rcvd_status);
    safe_strcpy((char *)req->qsl_rcvd_date, sizeof(req->qsl_rcvd_date), g_state.qsl_rcvd_date);
    safe_strcpy((char *)req->lotw_sent, sizeof(req->lotw_sent), g_state.lotw_sent);
    safe_strcpy((char *)req->lotw_rcvd, sizeof(req->lotw_rcvd), g_state.lotw_rcvd);
    safe_strcpy((char *)req->eqsl_sent, sizeof(req->eqsl_sent), g_state.eqsl_sent);
    safe_strcpy((char *)req->eqsl_rcvd, sizeof(req->eqsl_rcvd), g_state.eqsl_rcvd);
    safe_strcpy((char *)req->qrz_log_id, sizeof(req->qrz_log_id), g_state.qrz_log_id);
    safe_strcpy((char *)req->qrz_book_id, sizeof(req->qrz_book_id), g_state.qrz_book_id);
    safe_strcpy((char *)req->snapshot_station_callsign, sizeof(req->snapshot_station_callsign), g_state.snapshot_station_callsign);
    safe_strcpy((char *)req->snapshot_operator_callsign, sizeof(req->snapshot_operator_callsign), g_state.snapshot_operator_callsign);
    safe_strcpy((char *)req->snapshot_profile, sizeof(req->snapshot_profile), g_state.snapshot_profile);
    safe_strcpy((char *)req->snapshot_operator_name, sizeof(req->snapshot_operator_name), g_state.snapshot_operator_name);
    safe_strcpy((char *)req->snapshot_grid, sizeof(req->snapshot_grid), g_state.snapshot_grid);
    safe_strcpy((char *)req->snapshot_country, sizeof(req->snapshot_country), g_state.snapshot_country);
    safe_strcpy((char *)req->snapshot_state, sizeof(req->snapshot_state), g_state.snapshot_state);
    safe_strcpy((char *)req->snapshot_county, sizeof(req->snapshot_county), g_state.snapshot_county);
    safe_strcpy((char *)req->snapshot_arrl_section, sizeof(req->snapshot_arrl_section), g_state.snapshot_arrl_section);
    safe_strcpy((char *)req->snapshot_dxcc, sizeof(req->snapshot_dxcc), g_state.snapshot_dxcc);
    safe_strcpy((char *)req->snapshot_cq_zone, sizeof(req->snapshot_cq_zone), g_state.snapshot_cq_zone);
    safe_strcpy((char *)req->snapshot_itu_zone, sizeof(req->snapshot_itu_zone), g_state.snapshot_itu_zone);
    safe_strcpy((char *)req->snapshot_latitude, sizeof(req->snapshot_latitude), g_state.snapshot_latitude);
    safe_strcpy((char *)req->snapshot_longitude, sizeof(req->snapshot_longitude), g_state.snapshot_longitude);
    safe_strcpy((char *)req->cw_rx_wpm, sizeof(req->cw_rx_wpm), g_state.cw_rx_wpm);
    safe_strcpy((char *)req->cw_transcript, sizeof(req->cw_transcript), g_state.cw_transcript);
    safe_strcpy((char *)req->extra_fields, sizeof(req->extra_fields), g_state.extra_fields);

    if (g_state.time_off[0] && g_state.date[0]) {
        char off[64];
        snprintf(off, sizeof(off), "%s %s", g_state.date, g_state.time_off);
        safe_strcpy((char *)req->time_off, sizeof(req->time_off), off);
    }
}

#ifdef QSORIPPER_WIN32_TESTING
void qsr_test_fill_log_request(QsrLogQsoRequest *req) { fill_log_request(req); }
#endif

static int AcquireFfiClient(struct QsrClient **client_out)
{
    if (g_backend.mode != BACKEND_FFI) return 0;
    return backend_ffi_gate_try_acquire(&g_backend.ffi_gate, (void **)client_out);
}

static void ReleaseFfiClient(void)
{
    backend_ffi_gate_release(&g_backend.ffi_gate);
}

typedef struct {
    HWND hwnd;
    int is_update;
    QsrLogQsoRequest req;
    QsrUpdateQsoRequest ureq;
    uint64_t frequency_hz;
    char rst_sent[8];
    char rst_rcvd[8];
    uint32_t report_changes;
    char callsign[32];
    int band_idx;
    int mode_idx;
    ExtraMap extra_fields;
    struct QsrEditSession *edit_session;
    uint32_t replace_extra;
    int is_recovery;
    char pending_id[37];
    char replaced_rejected_id[37];
} LogQsoThreadArg;

typedef struct {
    int is_update;
    int success;
    int conflict;
    int is_resolution;
    int resolution_failed;
    int is_recovery;
    int unknown;
    int rejected;
    int32_t qso_state;
    char error_text[192];
    char pending_id[37];
    char replaced_rejected_id[37];
    struct QsrMergeConflict *conflict_handle;
    char callsign[32];
    int band_idx;
    int mode_idx;
} LogQsoResultMsg;

typedef struct {
    HWND hwnd;
    struct QsrMergeConflict *conflict;
    uint32_t *choices;
    size_t count;
} ConflictResolveArg;

static int FormMatchesSnapshot(AppState *submitted, unsigned long long extra_revision)
{
    if (g_extra_revision != extra_revision ||
        strcmp(FormBand(&g_state), FormBand(submitted)) != 0 ||
        strcmp(FormMode(&g_state), FormMode(submitted)) != 0 ||
        g_state.qso_timer_active != submitted->qso_timer_active ||
        g_state.qso_started_at != submitted->qso_started_at ||
        g_state.rst_sent_revision != submitted->rst_sent_revision ||
        g_state.rst_rcvd_revision != submitted->rst_rcvd_revision ||
        g_state.lookup_generation != submitted->lookup_generation ||
        strcmp(g_state.editing_local_id, submitted->editing_local_id) != 0)
        return 0;

    for (int i = 0; i < FIELD_COUNT; i++) {
        const char *current = FieldBufferForState(&g_state, (enum Field)i);
        const char *original = FieldBufferForState(submitted, (enum Field)i);
        if (current && original && strcmp(current, original) != 0)
            return 0;
    }
    return 1;
}

static int FormMatchesSubmitted(AppState *submitted)
{
    return FormMatchesSnapshot(submitted, g_submitted_extra_revision);
}

static void CaptureSubmittedForm(void)
{
    g_submitted_form = g_state;
    g_submitted_extra_revision = g_extra_revision;
    g_submitted_operation_id[0] = 0;
}

static int TrackingSubmittedForm(void)
{
    return (g_state.log_in_progress || g_submitted_operation_id[0]) && FormMatchesSubmitted(&g_submitted_form);
}

/* The FFI supplies the lengths again on the copy pass. Check both passes. */
static int AppendConflictField(char *text, size_t capacity, size_t *offset, const QsrExtraField *field)
{
    if (*offset > capacity || capacity - *offset < 4) return 0;
    size_t available = capacity - *offset - 4;
    if (field->key_len > available || field->value_len > available - field->key_len ||
        (field->key_len && !field->key) || (field->value_len && !field->value)) return 0;
    if (text) {
        char *key = text + *offset;
        if (field->key_len) memcpy(key, field->key, field->key_len);
        memcpy(key + field->key_len, ": ", 2);
        char *value = key + field->key_len + 2;
        if (field->value_len) memcpy(value, field->value, field->value_len);
        memcpy(value + field->value_len, "\r\n", 2);
    }
    *offset += field->key_len + field->value_len + 4;
    return 1;
}

#ifdef QSORIPPER_WIN32_TESTING
int qsr_test_append_conflict_field(char *text, size_t capacity, size_t *offset, const QsrExtraField *field)
{
    return AppendConflictField(text, capacity, offset, field);
}
#endif

static wchar_t *ConflictSideText(const struct QsrMergeConflict *conflict, size_t index, uint32_t side)
{
    struct QsrExtraFields *fields = g_backend.pf_merge_conflict_fields(conflict, index, side);
    if (!fields) return NULL;
    size_t count = g_backend.pf_extra_fields_count(fields), length = 0;
    for (size_t i = 0; i < count; ++i) {
        QsrExtraField field = {0};
        if (g_backend.pf_extra_fields_get(fields, i, &field) != 0 ||
            !AppendConflictField(NULL, 16u * 1024u * 1024u, &length, &field)) {
            g_backend.pf_extra_fields_free(fields); return NULL;
        }
    }
    char *text = (char *)malloc(length + 1);
    if (!text) { g_backend.pf_extra_fields_free(fields); return NULL; }
    size_t offset = 0;
    for (size_t i = 0; i < count; ++i) {
        QsrExtraField field = {0};
        if (g_backend.pf_extra_fields_get(fields, i, &field) != 0 ||
            !AppendConflictField(text, length, &offset, &field)) {
            free(text); g_backend.pf_extra_fields_free(fields); return NULL;
        }
    }
    g_backend.pf_extra_fields_free(fields);
    if (offset != length || offset > INT_MAX || memchr(text, 0, offset)) { free(text); return NULL; }
    int chars = offset ? MultiByteToWideChar(CP_UTF8, MB_ERR_INVALID_CHARS, text, (int)offset, NULL, 0) : 0;
    if (offset && !chars) { free(text); return NULL; }
    wchar_t *wide = (wchar_t *)calloc((size_t)chars + 1, sizeof(*wide));
    if (!wide) { free(text); return NULL; }
    if (chars && !MultiByteToWideChar(CP_UTF8, MB_ERR_INVALID_CHARS, text, (int)offset, wide, chars)) {
        free(wide); free(text); return NULL;
    }
    free(text);
    return wide;
}

static void FreeConflictGroup(ConflictGroup *group)
{
    free((void *)group->label);
    free((void *)group->original);
    free((void *)group->current);
    free((void *)group->draft);
}

static void FreeConflictGroups(ConflictGroup *groups, size_t count)
{
    if (!groups) return;
    for (size_t i = 0; i < count; ++i) FreeConflictGroup(&groups[i]);
    free(groups);
}

static ConflictGroup *BuildConflictGroups(const struct QsrMergeConflict *conflict, size_t count)
{
    if (!count || count > 4096) return NULL;
    ConflictGroup *groups = (ConflictGroup *)calloc(count, sizeof(*groups));
    if (!groups) return NULL;
    for (size_t i = 0; i < count; ++i) {
        groups[i].original = ConflictSideText(conflict, i, 0);
        groups[i].current = ConflictSideText(conflict, i, 1);
        groups[i].draft = ConflictSideText(conflict, i, 2);
        if (groups[i].original) {
            const wchar_t *end = wcschr(groups[i].original, L':');
            size_t length = end ? (size_t)(end - groups[i].original) : wcslen(groups[i].original);
            if (length > 80) length = 80;
            wchar_t *label = (wchar_t *)calloc(length + 1, sizeof(*label));
            if (label) memcpy(label, groups[i].original, length * sizeof(*label));
            groups[i].label = label;
        }
        if (!groups[i].label || !groups[i].original || !groups[i].current || !groups[i].draft) {
            FreeConflictGroups(groups, count);
            return NULL;
        }
    }
    return groups;
}

static wchar_t *ConflictJsonText(const char *object, const char *key)
{
    char *text = json_get_string(object, key);
    if (!text) return NULL;
    int chars = MultiByteToWideChar(CP_UTF8, MB_ERR_INVALID_CHARS, text, -1, NULL, 0);
    wchar_t *wide = chars ? (wchar_t *)malloc((size_t)chars * sizeof(*wide)) : NULL;
    if (wide && !MultiByteToWideChar(CP_UTF8, MB_ERR_INVALID_CHARS, text, -1, wide, chars)) {
        free(wide);
        wide = NULL;
    }
    free(text);
    return wide;
}

static int ReviewCliConflict(HWND hwnd, const char *cmd, char **output, DWORD *exit_code)
{
    while (*output && *exit_code == 2) {
        char *conflict = json_get_object(*output, "conflict");
        char *array = json_get_array(*output, "display");
        size_t count = 0;
        if (array) while (count <= 4096 && json_array_nth(array, (int)count)) count++;
        ConflictGroup *groups = count && count <= 4096 ? (ConflictGroup *)calloc(count, sizeof(*groups)) : NULL;
        uint32_t *choices = groups ? (uint32_t *)calloc(count, sizeof(*choices)) : NULL;
        int valid = conflict && array && groups && choices;
        for (size_t i = 0; valid && i < count; ++i) {
            char *entry = json_extract_object(json_array_nth(array, (int)i));
            if (!entry) { valid = 0; break; }
            groups[i].label = ConflictJsonText(entry, "label");
            groups[i].original = ConflictJsonText(entry, "original");
            groups[i].current = ConflictJsonText(entry, "current");
            groups[i].draft = ConflictJsonText(entry, "draft");
            valid = groups[i].label && groups[i].original && groups[i].current && groups[i].draft;
            free(entry);
        }
        free(array);
        if (!valid || conflict_editor_show(hwnd, groups, count, choices) != 1) {
            FreeConflictGroups(groups, count); free(choices); free(conflict);
            return 0;
        }
        FreeConflictGroups(groups, count);
        unsigned char *frame = NULL;
        size_t length = 0;
        int encoded = extra_frame_encode_resolution(g_cli_base_qso, g_cli_base_qso_len, g_extra_modified,
            &g_extra_map, conflict, strlen(conflict), choices, count, &frame, &length);
        free(choices); free(conflict);
        if (!encoded) return 0;
        free(*output);
        *output = RunQrCommandWithInputExit(cmd, frame, length, exit_code, NULL);
        free(frame);
    }
    return *output && *exit_code == 0;
}

static unsigned __stdcall ResolveConflictThread(void *param)
{
    ConflictResolveArg *arg = (ConflictResolveArg *)param;
    LogQsoResultMsg *res = (LogQsoResultMsg *)calloc(1, sizeof(*res));
    struct QsrClient *ffi_client = NULL;
    if (res) { res->is_update = 1; res->is_resolution = 1; }
    if (AcquireFfiClient(&ffi_client)) {
        if (res) {
            int result = g_backend.pf_merge_conflict_resolve(ffi_client, arg->conflict, arg->choices, arg->count,
                                                            &res->conflict_handle);
            res->success = result == 0;
            res->conflict = result == -2;
            if (result != 0 && result != -2) {
                res->conflict = 1;
                res->resolution_failed = 1;
                res->conflict_handle = arg->conflict;
                arg->conflict = NULL;
            }
        }
        if (arg->conflict) g_backend.pf_merge_conflict_free(arg->conflict);
        if (!PostMessage(arg->hwnd, WM_APP_LOG_DONE, 0, (LPARAM)res)) {
            if (res && res->conflict_handle) g_backend.pf_merge_conflict_free(res->conflict_handle);
            free(res);
        }
        res = NULL;
        ReleaseFfiClient();
    } else {
        if (res) {
            res->conflict = 1;
            res->resolution_failed = 1;
            res->conflict_handle = arg->conflict;
        }
        if (!PostMessage(arg->hwnd, WM_APP_LOG_DONE, 0, (LPARAM)res)) free(res);
        res = NULL;
    }
    free(arg->choices);
    free(arg);
    return 0;
}

static void ReviewPendingConflict(HWND hwnd)
{
    if (!g_pending_conflict) { SetStatus("No QSO conflict to review", 1); return; }
    if (g_state.log_in_progress) { SetStatus("A save is in progress", 1); return; }
    size_t count = g_backend.pf_merge_conflict_count(g_pending_conflict);
    ConflictGroup *groups = BuildConflictGroups(g_pending_conflict, count);
    uint32_t *choices = count && count <= 4096 ? (uint32_t *)calloc(count, sizeof(*choices)) : NULL;
    if (!groups || !choices) {
        FreeConflictGroups(groups, count); free(choices);
        SetStatus("Could not display the conflict; the draft is unchanged", 1);
        return;
    }
    int result = conflict_editor_show(hwnd, groups, count, choices);
    FreeConflictGroups(groups, count);
    if (result != 1) { free(choices); return; }
    ConflictResolveArg *arg = (ConflictResolveArg *)calloc(1, sizeof(*arg));
    if (!arg) { free(choices); SetStatus("Could not resolve the conflict", 1); return; }
    arg->hwnd = hwnd;
    arg->conflict = g_pending_conflict;
    arg->choices = choices;
    arg->count = count;
    g_state.log_in_progress = 1;
    HANDLE thread = (HANDLE)_beginthreadex(NULL, 0, ResolveConflictThread, arg, 0, NULL);
    if (!thread) { g_state.log_in_progress = 0; free(arg); free(choices); SetStatus("Could not start conflict resolution", 1); return; }
    g_pending_conflict = NULL;
    CloseHandle(thread);
    SetStatus("Resolving QSO changes...", 0);
}

static void ApplyLogQsoResult(LogQsoResultMsg *res)
{
    if (res) {
        if (res->success && res->qso_state == 2) {
            SetStatus("The saved QSO was deleted", 1);
        } else if (res->success && res->qso_state == 3) {
            SetStatus("The saved QSO was purged", 1);
        } else if (res->success) {
            if (res->is_recovery) {
                SetStatus("Pending QSO resolved", 0);
            } else
            if (res->is_update) {
                SetStatus("QSO updated", 0);
            } else {
                char status_msg[128];
                snprintf(status_msg, sizeof(status_msg), "Logged %s on %s %s",
                         res->callsign, BANDS[res->band_idx], MODES[res->mode_idx]);
                SetStatus(status_msg, 0);
            }
        } else if (res->rejected) {
            SetStatus("QSO rejected. Review pending QSOs to restore or discard the draft", 1);
        } else if (res->unknown) {
            if (!res->is_update && !res->is_recovery && IsOperationId(res->pending_id))
                safe_strcpy(g_submitted_operation_id, sizeof(g_submitted_operation_id), res->pending_id);
            SetStatus(res->is_update ? "Update result unknown. Check the saved QSO before trying again." :
                      "Save result unknown. Use File > Pending QSOs to retry", 1);
        } else if (res->error_text[0]) {
            SetStatus(res->error_text, 1);
        } else if (res->conflict) {
            SetStatus("QSO changed in another client; review the conflict", 1);
        } else {
            SetStatus(res->is_update ? "Failed to update QSO" : "Failed to log QSO", 1);
        }
    } else {
        SetStatus("Failed to log QSO", 1);
    }
    if (!res) return;
    /* A recovered request can belong to another draft or a previous session. */
    int same_request = g_submitted_operation_id[0] && !strcmp(res->pending_id, g_submitted_operation_id);
    if (res->success && (!res->is_recovery || (same_request && res->qso_state == 1)) &&
        FormMatchesSubmitted(&g_submitted_form))
        ClearFormAfterSave();
    if (same_request && (res->success || res->rejected)) g_submitted_operation_id[0] = 0;
}

#ifdef QSORIPPER_WIN32_TESTING
void qsr_test_capture_submitted_form(void) { CaptureSubmittedForm(); g_state.log_in_progress = 1; }
void qsr_test_pending_result(const char *id, int recovery, int success)
{
    LogQsoResultMsg result = {0};
    result.is_recovery = recovery;
    result.success = success;
    result.unknown = !success;
    result.qso_state = success ? 1 : 0;
    safe_strcpy(result.pending_id, sizeof(result.pending_id), id);
    g_state.log_in_progress = 0;
    ApplyLogQsoResult(&result);
}
const char *qsr_test_get_callsign(void) { return g_state.callsign; }
void qsr_test_complete_log(int success)
{
    LogQsoResultMsg result;
    memset(&result, 0, sizeof(result));
    result.success = success;
    ApplyLogQsoResult(&result);
    g_state.log_in_progress = 0;
}
void qsr_test_complete_log_unknown(void)
{
    LogQsoResultMsg result = {0};
    result.unknown = 1;
    ApplyLogQsoResult(&result);
    g_state.log_in_progress = 0;
}
void qsr_test_complete_log_rejected(void)
{
    LogQsoResultMsg result = {0};
    result.rejected = 1;
    ApplyLogQsoResult(&result);
    g_state.log_in_progress = 0;
}
#endif

static int SaveQsoWithFfi(struct QsrClient *ffi_client, const LogQsoThreadArg *arg, struct QsrMergeConflict **conflict_out, int32_t *state_out, char *pending_id)
{
    QsrExtraField *fields = NULL;
    if (arg->extra_fields.count) {
        fields = (QsrExtraField *)calloc(arg->extra_fields.count, sizeof(*fields));
        if (!fields) return 0;
        for (size_t i = 0; i < arg->extra_fields.count; ++i) {
            const ExtraField *item = &arg->extra_fields.items[i];
            fields[i].key = (const uint8_t *)item->key;
            fields[i].key_len = item->key_len;
            fields[i].value = (const uint8_t *)item->value;
            fields[i].value_len = item->value_len;
        }
    }
    if (arg->is_update && arg->edit_session && g_backend.pf_edit_save_structured) {
        int result = g_backend.pf_edit_save_structured(ffi_client, arg->edit_session, &arg->ureq,
            arg->frequency_hz, arg->rst_sent, arg->rst_rcvd, arg->report_changes,
            arg->replace_extra ? fields : NULL, arg->replace_extra ? arg->extra_fields.count : 0,
            arg->replace_extra, conflict_out);
        free(fields);
        return result == 0 ? 1 : (result == -2 ? -1 : 0);
    }
    if (!arg->is_update && g_backend.pf_log_qso_once_structured) {
        QsrLogQsoResult log_res = {0};
        int32_t state = 0;
        uint8_t id[37] = {0};
        int result = g_backend.pf_log_qso_once_structured(ffi_client, &arg->req, &log_res, &state,
            id, sizeof(id), arg->frequency_hz, arg->rst_sent, arg->rst_rcvd, fields, arg->extra_fields.count);
        if (result == 0 && (!IsOperationId((const char *)id) ||
            !IsOperationId((const char *)log_res.local_id) || state < 1 || state > 3)) result = -2;
        if (state_out) *state_out = state;
        if (pending_id) safe_strcpy(pending_id, 37, (const char *)id);
        free(fields);
        return result == 0 ? 1 : (result == -2 ? -2 : (result == -3 ? -3 : 0));
    }
    free(fields);
    if (arg->is_update) {
        if (g_backend.pf_update_qso_hz_reports)
            return g_backend.pf_update_qso_hz_reports(ffi_client, &arg->ureq, arg->frequency_hz, arg->rst_sent, arg->rst_rcvd, arg->report_changes) == 0;
        if (g_backend.pf_update_qso_hz)
            return g_backend.pf_update_qso_hz(ffi_client, &arg->ureq, arg->frequency_hz) == 0;
        return g_backend.pf_update_qso(ffi_client, &arg->ureq) == 0;
    }
    QsrLogQsoResult log_res;
    memset(&log_res, 0, sizeof(log_res));
    if (g_backend.pf_log_qso_hz_reports)
        return g_backend.pf_log_qso_hz_reports(ffi_client, &arg->req, &log_res, arg->frequency_hz, arg->rst_sent, arg->rst_rcvd) == 0;
    if (g_backend.pf_log_qso_hz)
        return g_backend.pf_log_qso_hz(ffi_client, &arg->req, &log_res, arg->frequency_hz) == 0;
    return g_backend.pf_log_qso(ffi_client, &arg->req, &log_res) == 0;
}

#ifdef QSORIPPER_WIN32_TESTING
static struct QsrClient { int unused; } test_client;
static struct QsrEditSession { int unused; } test_edit_session;

int qsr_test_safe_dispatch(void)
{
    LogQsoThreadArg arg = {0};
    return SaveQsoWithFfi(&test_client, &arg, NULL, NULL, NULL);
}
int qsr_test_dispatch_report_save(int is_update, uint64_t hz, const char *sent, const char *received, uint32_t changes)
{
    LogQsoThreadArg arg;
    memset(&arg, 0, sizeof(arg));
    arg.is_update = is_update;
    arg.frequency_hz = hz;
    arg.report_changes = changes;
    safe_strcpy(arg.rst_sent, sizeof(arg.rst_sent), sent);
    safe_strcpy(arg.rst_rcvd, sizeof(arg.rst_rcvd), received);
    fn_qsr_log_qso_once_structured previous = g_backend.pf_log_qso_once_structured;
    g_backend.pf_log_qso_once_structured = NULL;
    int result = SaveQsoWithFfi(&test_client, &arg, NULL, NULL, NULL);
    g_backend.pf_log_qso_once_structured = previous;
    return result;
}

static int32_t test_structured_save(struct QsrClient *client, const struct QsrEditSession *session,
    const QsrUpdateQsoRequest *req, uint64_t hz, const char *sent, const char *received,
    uint32_t changes, const QsrExtraField *fields, size_t count, uint32_t replace,
    struct QsrMergeConflict **conflict)
{
    (void)client; (void)session; (void)req; (void)hz; (void)sent; (void)received; (void)changes; (void)conflict;
    return !replace && !fields && !count ? 0 : -1;
}

int qsr_test_unchanged_extra_dispatch(void)
{
    LogQsoThreadArg arg = {0};
    arg.is_update = 1;
    arg.edit_session = &test_edit_session;
    if (!extra_map_append(&arg.extra_fields, "OLD KEY=1", 9, "value", 5)) return 0;
    fn_qsr_edit_save_structured previous = g_backend.pf_edit_save_structured;
    g_backend.pf_edit_save_structured = test_structured_save;
    int result = SaveQsoWithFfi(&test_client, &arg, NULL, NULL, NULL);
    g_backend.pf_edit_save_structured = previous;
    extra_map_free(&arg.extra_fields);
    return result == 1;
}
#endif

static int CliSavedOperation(const char *json, const char *expected, char *id_out, int32_t *state_out)
{
    char *status = json ? json_get_string(json, "status") : NULL;
    char *id = json ? json_get_string(json, "operationId") : NULL;
    char *local_id = json ? json_get_string(json, "localId") : NULL;
    int state = json ? json_get_int(json, "qsoState", 0) : 0;
    int valid = status && strcmp(status, "saved") == 0 && id && IsOperationId(id) &&
                (!expected || strcmp(id, expected) == 0) && local_id && IsOperationId(local_id) &&
                state >= 1 && state <= 3;
    if (valid) { safe_strcpy(id_out, 37, id); *state_out = state; }
    free(status); free(id); free(local_id);
    return valid;
}

static int CliNotSent(const char *status)
{
    return status && (!strcmp(status, "not_sent") || !strcmp(status, "unsupported") ||
        !strcmp(status, "different_logbook") || !strcmp(status, "not_found") || !strcmp(status, "unavailable"));
}

static int CliRejectedOperation(const char *json, const char *expected, char *id_out)
{
    char *status = json ? json_get_string(json, "status") : NULL;
    char *id = json ? json_get_string(json, "operationId") : NULL;
    int valid = status && !strcmp(status, "rejected") && id && IsOperationId(id) &&
                (!expected || !strcmp(id, expected));
    if (valid) safe_strcpy(id_out, 37, id);
    free(status); free(id);
    return valid;
}

#ifdef QSORIPPER_WIN32_TESTING
int qsr_test_cli_saved_operation(const char *json, const char *expected)
{
    char id[37] = {0};
    int32_t state = 0;
    return CliSavedOperation(json, expected, id, &state);
}
#endif

static unsigned __stdcall LogQsoThread(void *param)
{
    LogQsoThreadArg *arg = (LogQsoThreadArg *)param;
    LogQsoResultMsg *res = (LogQsoResultMsg *)calloc(1, sizeof(LogQsoResultMsg));
    if (res) {
        res->is_update = arg->is_update;
        res->is_recovery = arg->is_recovery;
        safe_strcpy(res->replaced_rejected_id, sizeof(res->replaced_rejected_id), arg->replaced_rejected_id);
        if (arg->is_recovery) safe_strcpy(res->pending_id, sizeof(res->pending_id), arg->pending_id);
        res->band_idx = arg->band_idx;
        res->mode_idx = arg->mode_idx;
        safe_strcpy(res->callsign, sizeof(res->callsign), arg->callsign);
    }

    struct QsrClient *ffi_client = NULL;
    if (arg->is_recovery && g_backend.mode == BACKEND_CLI) {
        char command[96];
        DWORD exit_code = 1;
        snprintf(command, sizeof(command), "pending-retry %s", arg->pending_id);
        char *out = RunQrCommandWithInputExit(command, NULL, 0, &exit_code, NULL);
        if (res) {
            char *status = out ? json_get_string(out, "status") : NULL;
            res->success = exit_code == 0 && CliSavedOperation(out, arg->pending_id, res->pending_id, &res->qso_state);
            res->rejected = exit_code == 1 && CliRejectedOperation(out, arg->pending_id, res->pending_id);
            res->unknown = !res->success && !res->rejected && !CliNotSent(status);
            if (!res->success && !res->unknown)
                safe_strcpy(res->error_text, sizeof(res->error_text),
                            !strcmp(status, "different_logbook") ? "The pending QSO belongs to a different logbook" :
                            "Could not retry the pending QSO");
            free(status);
        }
        free(out);
        if (!PostMessage(arg->hwnd, WM_APP_LOG_DONE, 0, (LPARAM)res)) free(res);
    } else if (AcquireFfiClient(&ffi_client)) {
        if (res) {
            int result;
            if (arg->is_recovery) {
                QsrLogQsoResult out = {0};
                int code = g_backend.pf_retry_pending_create(ffi_client, arg->pending_id, &out, &res->qso_state);
                if (code == 0 && (!IsOperationId((const char *)out.local_id) ||
                    res->qso_state < 1 || res->qso_state > 3)) code = -2;
                result = code == 0 ? 1 : (code == -2 ? -2 : (code == -3 ? -3 : 0));
            } else {
                result = SaveQsoWithFfi(ffi_client, arg, &res->conflict_handle, &res->qso_state, res->pending_id);
            }
            res->success = result == 1;
            res->conflict = result == -1;
            res->unknown = result == -2;
            res->rejected = result == -3;
            if (!res->success && g_backend.pf_last_error)
                safe_strcpy(res->error_text, sizeof(res->error_text), g_backend.pf_last_error());
        }
        if (arg->edit_session && g_backend.pf_edit_session_free) g_backend.pf_edit_session_free(arg->edit_session);
        if (!PostMessage(arg->hwnd, WM_APP_LOG_DONE, 0, (LPARAM)res)) {
            if (res && res->conflict_handle && g_backend.pf_merge_conflict_free) g_backend.pf_merge_conflict_free(res->conflict_handle);
            free(res);
        }
        ReleaseFfiClient();
    } else {
        /* The DLL can be unloading, so do not call its release functions here. */
        if (!PostMessage(arg->hwnd, WM_APP_LOG_DONE, 0, (LPARAM)res)) free(res);
    }

    extra_map_free(&arg->extra_fields);
    free(arg);
    return 0;
}

static int PendingCreateList(char **cli_list)
{
    *cli_list = NULL;
    if (g_backend.mode == BACKEND_FFI)
        return g_backend.pf_pending_create_count ? g_backend.pf_pending_create_count() : -1;
    DWORD exit_code = 1;
    char *out = RunQrCommandWithInputExit("pending-list", NULL, 0, &exit_code, NULL);
    if (!out || exit_code != 0 || out[0] != '[') { free(out); return -1; }
    int count = 0;
    while (count < 4096 && json_array_nth(out, count)) count++;
    if (count == 4096) { free(out); return -1; }
    if (!count) {
        const char *p = out + 1;
        while (*p == ' ' || *p == '\t' || *p == '\r' || *p == '\n') p++;
        if (*p++ != ']') { free(out); return -1; }
        while (*p == ' ' || *p == '\t' || *p == '\r' || *p == '\n') p++;
        if (*p) { free(out); return -1; }
    }
    *cli_list = out;
    return count;
}

static int IsOperationId(const char *id)
{
    if (strlen(id) != 36) return 0;
    for (int i = 0; i < 36; ++i) {
        if (i == 8 || i == 13 || i == 18 || i == 23) {
            if (id[i] != '-') return 0;
        } else if (!((id[i] >= '0' && id[i] <= '9') || (id[i] >= 'a' && id[i] <= 'f'))) return 0;
    }
    return 1;
}

typedef struct { HWND hwnd; char id[37]; } PendingAckArg;

static unsigned __stdcall PendingAckThread(void *param)
{
    PendingAckArg *arg = (PendingAckArg *)param;
    int ok = 0;
    if (g_backend.mode == BACKEND_CLI) {
        char command[96]; DWORD exit_code = 1;
        snprintf(command, sizeof(command), "pending-ack %s", arg->id);
        char *output = RunQrCommandWithInputExit(command, NULL, 0, &exit_code, NULL);
        char *status = output ? json_get_string(output, "status") : NULL;
        char *id = output ? json_get_string(output, "operationId") : NULL;
        ok = output && exit_code == 0 && status && !strcmp(status, "acknowledged") && id && !strcmp(id, arg->id);
        free(status); free(id);
        free(output);
    } else {
        struct QsrClient *client = NULL;
        if (AcquireFfiClient(&client)) {
            ok = g_backend.pf_ack_pending_create && g_backend.pf_ack_pending_create(arg->id) == 0;
            ReleaseFfiClient();
        }
    }
    if (!ok) PostMessage(arg->hwnd, WM_APP_PENDING_ACK_FAILED, 0, 0);
    free(arg);
    return 0;
}

static void StartPendingAck(HWND hwnd, const char *id)
{
    if (!IsOperationId(id)) return;
    PendingAckArg *arg = (PendingAckArg *)calloc(1, sizeof(*arg));
    if (!arg) { SetStatus("Saved, but the pending QSO needs review", 1); return; }
    arg->hwnd = hwnd;
    safe_strcpy(arg->id, sizeof(arg->id), id);
    HANDLE thread = (HANDLE)_beginthreadex(NULL, 0, PendingAckThread, arg, 0, NULL);
    if (!thread) { free(arg); SetStatus("Saved, but the pending QSO needs review", 1); return; }
    CloseHandle(thread);
}

static void AckReplacedRejected(HWND hwnd, const char *old_id, const char *new_id)
{
    if (!IsOperationId(old_id) || !IsOperationId(new_id) || !strcmp(old_id, new_id)) return;
    StartPendingAck(hwnd, old_id);
    if (!strcmp(g_restored_rejected_id, old_id)) g_restored_rejected_id[0] = 0;
}

static int PendingCreateDetails(char *cli_list, int index, char *id, size_t id_size, char *callsign, size_t callsign_size)
{
    if (g_backend.mode == BACKEND_FFI)
        return g_backend.pf_pending_create_details &&
            g_backend.pf_pending_create_details((size_t)index, (uint8_t *)id, id_size,
                                                 (uint8_t *)callsign, callsign_size) == 0;
    const char *element = json_array_nth(cli_list, index);
    char *object = element ? json_extract_object(element) : NULL;
    char *operation = object ? json_get_string(object, "operationId") : NULL;
    char *call = object ? json_get_string(object, "callsign") : NULL;
    int valid = operation && call && IsOperationId(operation);
    if (valid) { safe_strcpy(id, id_size, operation); safe_strcpy(callsign, callsign_size, call); }
    free(operation); free(call); free(object);
    return valid;
}

static int OnlyRestoredRejectedPending(int count, char *cli_list)
{
    char id[37] = {0}, callsign[64] = {0};
    return count == 1 && g_restored_rejected_id[0] &&
        PendingCreateDetails(cli_list, 0, id, sizeof(id), callsign, sizeof(callsign)) &&
        !strcmp(id, g_restored_rejected_id);
}

#ifdef QSORIPPER_WIN32_TESTING
int qsr_test_restored_pending_allowed(const char *restored, const char *pending, int count)
{
    safe_strcpy(g_restored_rejected_id, sizeof(g_restored_rejected_id), restored);
    safe_strcpy(qsr_test_pending_id, sizeof(qsr_test_pending_id), pending);
    return OnlyRestoredRejectedPending(count, NULL);
}
#endif

static int LoadPendingDraft(const char *id, QsrQsoDetail *detail, ExtraMap *extra)
{
    if (g_backend.mode == BACKEND_FFI) {
        struct QsrExtraFields *fields = NULL;
        if (!g_backend.pf_pending_create_open || !g_backend.pf_extra_fields_count ||
            !g_backend.pf_extra_fields_get || !g_backend.pf_extra_fields_free ||
            g_backend.pf_pending_create_open(id, detail, &fields) != 0 || !fields) return 0;
        int ok = 1;
        size_t count = g_backend.pf_extra_fields_count(fields);
        for (size_t i = 0; i < count; ++i) {
            QsrExtraField field = {0};
            if (g_backend.pf_extra_fields_get(fields, i, &field) != 0 ||
                !extra_map_append(extra, (const char *)field.key, field.key_len,
                                  (const char *)field.value, field.value_len)) { ok = 0; break; }
        }
        g_backend.pf_extra_fields_free(fields);
        if (!ok) extra_map_free(extra);
        return ok;
    }
    char command[96]; DWORD exit_code = 1; size_t length = 0;
    snprintf(command, sizeof(command), "pending-get %s", id);
    char *output = RunQrCommandWithInputExit(command, NULL, 0, &exit_code, &length);
    char *base = NULL; size_t base_len = 0; int replace = 0;
    int ok = output && exit_code == 0 &&
        extra_frame_decode((const unsigned char *)output, length, &base, &base_len, &replace, extra) &&
        replace && base_len && !memchr(base, 0, base_len) && ParseCliQso(base, detail);
    free(base); free(output);
    if (!ok) extra_map_free(extra);
    return ok;
}

static void ReviewRejectedCreate(HWND hwnd, const char *id)
{
    if (!IsOperationId(id)) return;
    int choice = MessageBoxW(hwnd,
        L"This QSO was rejected and was not logged.\r\n\r\n"
        L"Choose Yes to restore the saved draft. Choose No to discard it. Choose Cancel to keep it for later.",
        L"Rejected QSO", MB_YESNOCANCEL | MB_ICONQUESTION);
    if (choice == IDNO) {
        if (MessageBoxW(hwnd, L"Discard this rejected draft?", L"Discard rejected QSO",
                        MB_YESNO | MB_ICONWARNING | MB_DEFBUTTON2) == IDYES) {
            if (!strcmp(g_restored_rejected_id, id)) g_restored_rejected_id[0] = 0;
            StartPendingAck(hwnd, id);
            SetStatus("Removing rejected draft...", 0);
        }
        return;
    }
    if (choice != IDYES) return;
    QsrQsoDetail detail = {0}; ExtraMap extra = {0};
    if (!LoadPendingDraft(id, &detail, &extra)) { SetStatus("Could not restore rejected draft", 1); return; }
    if (MessageBoxW(hwnd, L"Restore this draft and replace the current form?", L"Restore rejected QSO",
                    MB_YESNO | MB_ICONWARNING | MB_DEFBUTTON2) != IDYES) {
        extra_map_free(&extra); return;
    }
    ApplyLoadedQsoDetail("", &detail);
    g_extra_map = extra;
    g_extra_available = 1;
    g_extra_modified = 1;
    g_extra_revision++;
    snprintf(g_state.extra_fields, sizeof(g_state.extra_fields), "%llu fields - Enter to edit", (unsigned long long)g_extra_map.count);
    safe_strcpy(g_restored_rejected_id, sizeof(g_restored_rejected_id), id);
    SetStatus("Rejected draft restored. Correct it and save", 1);
}

static unsigned __stdcall CheckPendingCreatesThread(void *param)
{
    HWND hwnd = (HWND)param;
    char *cli_list = NULL;
    int count = -1;
    struct QsrClient *client = NULL;
    if (g_backend.mode == BACKEND_CLI) {
        count = PendingCreateList(&cli_list);
    } else if (AcquireFfiClient(&client)) {
        count = PendingCreateList(&cli_list);
        ReleaseFfiClient();
    }
    free(cli_list);
    PostMessage(hwnd, WM_APP_PENDING_DONE, (WPARAM)(count < 0 ? 1 : count > 0 ? 2 : 0), 0);
    return 0;
}

static void ReviewPendingCreates(HWND hwnd)
{
    if (g_state.log_in_progress) { SetStatus("A save is already in progress", 1); return; }
    if (g_backend.mode == BACKEND_FFI && (!g_backend.pf_pending_create_count ||
        !g_backend.pf_pending_create_details || !g_backend.pf_pending_create_open ||
        !g_backend.pf_retry_pending_create || !g_backend.pf_ack_pending_create)) {
        SetStatus("Pending QSO recovery needs an updated backend", 1);
        return;
    }
    char *cli_list = NULL;
    int count = PendingCreateList(&cli_list);
    if (count <= 0) {
        free(cli_list);
        SetStatus(count < 0 ? "Could not read pending QSOs" : "No pending QSOs", count < 0);
        return;
    }
    for (int i = 0; i < count; ++i) {
        char id[37] = {0}, callsign[64] = {0}, message[256];
        if (!PendingCreateDetails(cli_list, i, id, sizeof(id), callsign, sizeof(callsign))) {
            free(cli_list);
            SetStatus("Could not read pending QSO", 1);
            return;
        }
        snprintf(message, sizeof(message),
                 "The save result for %s is unknown.\r\n\r\nRetry this saved operation?\r\n\r\nChoose No to see the next operation.", callsign);
        int choice = MessageBoxA(hwnd, message, "Pending QSO", MB_YESNOCANCEL | MB_ICONQUESTION);
        if (choice == IDCANCEL) { free(cli_list); return; }
        if (choice != IDYES) continue;
        LogQsoThreadArg *arg = (LogQsoThreadArg *)calloc(1, sizeof(*arg));
        if (!arg) { free(cli_list); SetStatus("Could not start recovery", 1); return; }
        arg->hwnd = hwnd;
        arg->is_recovery = 1;
        safe_strcpy(arg->pending_id, sizeof(arg->pending_id), id);
        free(cli_list);
        g_state.log_in_progress = 1;
        HANDLE thread = (HANDLE)_beginthreadex(NULL, 0, LogQsoThread, arg, 0, NULL);
        if (!thread) {
            g_state.log_in_progress = 0;
            free(arg);
            SetStatus("Could not start recovery", 1);
            return;
        }
        CloseHandle(thread);
        SetStatus("Checking pending QSO...", 0);
        return;
    }
    free(cli_list);
}

typedef struct {
    char *logbook_id, *local_id, *revision;
    wchar_t *label;
    int provider, state;
} UploadRow;

typedef struct {
    HWND hwnd;
    int resolve, provider, action;
    char *logbook_id, *local_id, *revision, *qrz_logid;
} UploadReviewTask;

typedef struct {
    int resolve, success;
    UploadRow *rows;
    size_t count;
} UploadReviewResult;

static char *CopyUploadText(const char *value)
{
    if (!value) return NULL;
    size_t length = strlen(value);
    if (length > 16384) return NULL;
    char *copy = (char *)malloc(length + 1);
    if (copy) memcpy(copy, value, length + 1);
    return copy;
}

static wchar_t *UploadLabelToWide(const char *value)
{
    int length = MultiByteToWideChar(CP_UTF8, MB_ERR_INVALID_CHARS, value, -1, NULL, 0);
    if (length <= 0 || length > 32768) return NULL;
    wchar_t *copy = (wchar_t *)calloc((size_t)length, sizeof(wchar_t));
    if (copy && !MultiByteToWideChar(CP_UTF8, MB_ERR_INVALID_CHARS, value, -1, copy, length)) {
        free(copy); return NULL;
    }
    return copy;
}

static void FreeUploadRow(UploadRow *row)
{
    free(row->logbook_id);
    free(row->local_id);
    free(row->revision);
    free(row->label);
}

static void FreeUploadRows(UploadRow *rows, size_t count)
{
    if (!rows) return;
    for (size_t i = 0; i < count; ++i) FreeUploadRow(&rows[i]);
    free(rows);
}

static int SetUploadRow(UploadRow *row, const char *book, const char *local, const char *revision,
                        const char *label, int provider, int state)
{
    if (!book || !local || !revision || !label || !IsOperationId(book) || !*local || !*revision ||
        strlen(local) > 4096 || strlen(revision) > 4096) return 0;
    row->logbook_id = CopyUploadText(book); row->local_id = CopyUploadText(local);
    row->revision = CopyUploadText(revision); row->label = UploadLabelToWide(label);
    row->provider = provider; row->state = state;
    return row->logbook_id && row->local_id && row->revision && row->label;
}

static int ReadUploadRowsFfi(struct QsrClient *client, UploadReviewResult *result)
{
    if (!g_backend.pf_list_unresolved_uploads || !g_backend.pf_unresolved_upload_count ||
        !g_backend.pf_unresolved_upload_get || !g_backend.pf_unresolved_upload_free ||
        !g_backend.pf_resolve_unresolved_upload) return 0;
    struct QsrUnresolvedUploadList *list = NULL;
    if (g_backend.pf_list_unresolved_uploads(client, &list) != 0 || !list) return 0;
    size_t count = g_backend.pf_unresolved_upload_count(list);
    int ok = count <= 4096;
    if (ok && count) { result->rows = (UploadRow *)calloc(count, sizeof(UploadRow)); ok = result->rows != NULL; }
    if (ok) {
        result->count = count;
        for (size_t i = 0; i < count; ++i) {
            QsrUnresolvedUploadEntry entry = {0};
            if (g_backend.pf_unresolved_upload_get(list, i, &entry) != 0 ||
                !SetUploadRow(&result->rows[i], entry.logbook_id, entry.local_id, entry.revision,
                              entry.context, entry.provider, entry.state)) { ok = 0; break; }
        }
    }
    g_backend.pf_unresolved_upload_free(list);
    return ok;
}

static int ReadUploadRowsCli(UploadReviewResult *result)
{
    DWORD code = 1;
    char *output = RunQrCommandWithInputExit("upload-review-list", NULL, 0, &code, NULL);
    if (!output || code != 0 || output[0] != '[') { free(output); return 0; }
    size_t count = 0;
    while (count < 4096 && json_array_nth(output, (int)count)) count++;
    if (count == 4096) { free(output); return 0; }
    if (!count) {
        const char *p = output + 1;
        while (*p == ' ' || *p == '\t' || *p == '\r' || *p == '\n') p++;
        if (*p++ != ']') { free(output); return 0; }
        while (*p == ' ' || *p == '\t' || *p == '\r' || *p == '\n') p++;
        if (*p) { free(output); return 0; }
    }
    if (count) result->rows = (UploadRow *)calloc(count, sizeof(UploadRow));
    if (count && !result->rows) { free(output); return 0; }
    result->count = count;
    int ok = 1;
    for (size_t i = 0; i < count; ++i) {
        char *obj = json_extract_object(json_array_nth(output, (int)i));
        char *book = obj ? json_get_string(obj, "logbookId") : NULL;
        char *local = obj ? json_get_string(obj, "localId") : NULL;
        char *revision = obj ? json_get_string(obj, "revision") : NULL;
        char *call = obj ? json_get_string(obj, "workedCallsign") : NULL;
        char *utc = obj ? json_get_string(obj, "utcTimestamp") : NULL;
        char *provider_text = obj ? json_get_string(obj, "provider") : NULL;
        char *state_text = obj ? json_get_string(obj, "state") : NULL;
        char *band = obj ? json_get_string(obj, "band") : NULL;
        char *mode = obj ? json_get_string(obj, "mode") : NULL;
        char *frequency = obj ? json_get_string(obj, "frequencyHz") : NULL;
        if (frequency && !strcmp(frequency, "null")) { free(frequency); frequency = CopyUploadText("not set"); }
        int provider = provider_text && !strcmp(provider_text, "qrz") ? 1 :
                       provider_text && !strcmp(provider_text, "lotw") ? 2 : 0;
        int state = state_text && !strcmp(state_text, "in_flight") ? 1 :
                    state_text && !strcmp(state_text, "unknown") ? 2 : 0;
        size_t needed = call && utc && band && mode && frequency && local
            ? strlen(call) + strlen(utc) + strlen(band) + strlen(mode) + strlen(frequency) + strlen(local) + 96 : 0;
        char *label = needed && needed <= 16384 ? (char *)malloc(needed) : NULL;
        if (label) snprintf(label, needed, "%s | %s | %s | %s %s %s%s | %s | QSO %s",
                            provider == 1 ? "QRZ" : provider == 2 ? "LoTW" : "Unsupported provider",
                            call, utc, band, mode, frequency, strcmp(frequency, "not set") ? " Hz" : "",
                            state == 1 ? "in flight" : state == 2 ? "unknown" : "unsupported state", local);
        if (!label || !*call || !*utc || !SetUploadRow(&result->rows[i], book, local, revision, label, provider, state)) ok = 0;
        free(label); free(book); free(local); free(revision); free(call); free(utc); free(provider_text);
        free(state_text); free(band); free(mode); free(frequency); free(obj);
        if (!ok) break;
    }
    free(output);
    return ok;
}

static int BuildUploadLogIdFrame(const char *logid, unsigned char **frame, size_t *frame_len)
{
    *frame = NULL; *frame_len = 0;
    size_t length = logid ? strlen(logid) : 0;
    if (!length || length > 4096) return 0;
    char header[32]; int header_len = snprintf(header, sizeof(header), "QSU1\n%u\n", (unsigned)length);
    if (header_len <= 0 || (size_t)header_len >= sizeof(header)) return 0;
    *frame_len = (size_t)header_len + length;
    *frame = (unsigned char *)malloc(*frame_len);
    if (!*frame) return 0;
    memcpy(*frame, header, (size_t)header_len);
    memcpy(*frame + header_len, logid, length);
    return 1;
}

#ifdef QSORIPPER_WIN32_TESTING
int qsr_test_upload_logid_frame(const char *logid, unsigned char **frame, size_t *frame_len)
{ return BuildUploadLogIdFrame(logid, frame, frame_len); }
#endif

static int ResolveUploadCli(const UploadReviewTask *task)
{
    char command[8192] = "upload-review-resolve";
    const char *provider = task->provider == 1 ? "qrz" : "lotw";
    const char *action = task->action == 1 ? "uploaded" : "not-uploaded";
    size_t arg_lengths = strlen(task->logbook_id) + strlen(task->local_id) + strlen(provider) +
                         strlen(task->revision) + strlen(action);
    if (arg_lengths > (sizeof(command) - 256) / 2) return 0;
    if (!AppendArg(command, sizeof(command), "", task->logbook_id) ||
        !AppendArg(command, sizeof(command), "", task->local_id) ||
        !AppendArg(command, sizeof(command), "", provider) ||
        !AppendArg(command, sizeof(command), "", task->revision) ||
        !AppendArg(command, sizeof(command), "", action)) return 0;
    unsigned char *frame = NULL; size_t frame_len = 0;
    if (task->provider == 1 && task->action == 1) {
        if (!BuildUploadLogIdFrame(task->qrz_logid, &frame, &frame_len)) return 0;
        safe_strcat(command, sizeof(command), " --logid-stdin");
    }
    DWORD code = 1;
    char *output = RunQrCommandWithInputExit(command, frame, frame_len, &code, NULL);
    char *status = output ? json_get_string(output, "status") : NULL;
    int success = code == 0 && status && !strcmp(status, "resolved");
    free(status); free(frame); free(output);
    return success;
}

static unsigned __stdcall UploadReviewThread(void *param)
{
    UploadReviewTask *task = (UploadReviewTask *)param;
    UploadReviewResult *result = (UploadReviewResult *)calloc(1, sizeof(*result));
    if (result) {
        result->resolve = task->resolve;
        if (g_backend.mode == BACKEND_FFI) {
            struct QsrClient *client = NULL;
            if (AcquireFfiClient(&client)) {
                if (task->resolve && g_backend.pf_resolve_unresolved_upload)
                    result->success = g_backend.pf_resolve_unresolved_upload(client, task->logbook_id,
                        task->local_id, task->provider, task->revision, task->action, task->qrz_logid) == 0;
                else if (!task->resolve) result->success = ReadUploadRowsFfi(client, result);
                ReleaseFfiClient();
            }
        } else if (task->resolve) result->success = ResolveUploadCli(task);
        else result->success = ReadUploadRowsCli(result);
    }
    if (!PostMessage(task->hwnd, WM_APP_UPLOAD_REVIEW_DONE, 0, (LPARAM)result)) {
        if (result) { FreeUploadRows(result->rows, result->count); free(result); }
    }
    free(task->logbook_id); free(task->local_id); free(task->revision); free(task->qrz_logid); free(task);
    return 0;
}

static int StartUploadTask(UploadReviewTask *task)
{
    HANDLE thread = (HANDLE)_beginthreadex(NULL, 0, UploadReviewThread, task, 0, NULL);
    if (!thread) return 0;
    CloseHandle(thread); g_upload_review_busy = 1;
    return 1;
}

static void StartUploadReview(HWND hwnd)
{
    if (g_upload_review_busy) { SetStatus("Upload review is already in progress", 1); return; }
    UploadReviewTask *task = (UploadReviewTask *)calloc(1, sizeof(*task));
    if (!task) { SetStatus("Could not start upload review", 1); return; }
    task->hwnd = hwnd;
    if (!StartUploadTask(task)) { free(task); SetStatus("Could not start upload review", 1); return; }
    SetStatus("Loading unresolved uploads...", 0);
}

static int FfiReportSupported(const char *report, const char *original, int dirty)
{
    if (g_state.editing_local_id[0] && strcmp(report, original) == 0) return !dirty;
    size_t len = strlen(report);
    size_t original_len = strlen(original);
    if (len == 0) {
        if (!g_state.editing_local_id[0]) return 1;
        /* The legacy update compares the first three display bytes to zero. */
        if (original_len < 2 ||
            (original[0] == '0' && original[1] == '0' &&
             (original_len == 2 || original[2] == '0'))) return 0;
        return 1;
    }
    if (len != 2 && len != 3) return 0;
    for (size_t i = 0; i < len; i++) {
        if (report[i] < '0' || report[i] > '9') return 0;
    }
    /* The legacy request cannot represent zero readability or a zero tone. */
    if (report[0] == '0' || (len == 3 && report[2] == '0')) return 0;
    if (g_state.editing_local_id[0] && original_len >= 2 &&
        report[0] == original[0] && report[1] == original[1] &&
        (len == 3 ? report[2] - '0' : 0) ==
            (original_len >= 3 ? original[2] - '0' : 0)) return 0;
    return 1;
}

static int FfiReportsSupported(void)
{
    return FfiReportSupported(g_state.rst_sent, g_state.original_rst_sent, g_state.rst_sent_revision != 0) &&
           FfiReportSupported(g_state.rst_rcvd, g_state.original_rst_rcvd, g_state.rst_rcvd_revision != 0);
}

static uint32_t ReportChanges(void)
{
    uint32_t changes = 0;
    if (g_state.rst_sent_revision || strcmp(g_state.rst_sent, g_state.original_rst_sent)) changes |= 1;
    if (g_state.rst_rcvd_revision || strcmp(g_state.rst_rcvd, g_state.original_rst_rcvd)) changes |= 2;
    return changes;
}

static int ReportInputAllowed(enum Field f, WPARAM ch)
{
    if ((f == FIELD_RST_SENT || f == FIELD_RST_RCVD) && ch > 127) {
        SetStatus("Reports support ASCII characters only", 1);
        return 0;
    }
    return 1;
}

static int OptionalU32IsValid(const char *text)
{
    uint32_t value = 0;
    if (!*text) return 1;
    if (*text == '+') text++;
    if (!*text) return 0;
    for (; *text; text++) {
        if (*text < '0' || *text > '9') return 0;
        uint32_t digit = (uint32_t)(*text - '0');
        if (value > (UINT32_MAX - digit) / 10) return 0;
        value = value * 10 + digit;
    }
    return 1;
}

#ifdef QSORIPPER_WIN32_TESTING
int qsr_test_optional_u32_is_valid(const char *text) { return OptionalU32IsValid(text); }
#endif

static void LogQso(void)
{
    if (g_state.callsign[0] == 0) {
        SetStatus("Callsign is required", 1);
        return;
    }

    int is_update = g_state.editing_local_id[0] != 0;
    /* A protected edit has the complete source record, even for values outside the selectors. */
    if ((g_state.band_requires_selection || g_state.mode_requires_selection) &&
        (!is_update || (!g_edit_session && !g_cli_base_qso) || !FormBand(&g_state)[0] || !FormMode(&g_state)[0])) {
        SetStatus("unsupported band or mode: select a supported value", 1);
        return;
    }

    if (!frequency_is_valid(g_state.freq_mhz)) {
        SetStatus("Invalid frequency", 1);
        return;
    }

    if (!OptionalU32IsValid(g_state.worked_dxcc)) {
        SetStatus("Invalid worked DXCC", 1);
        return;
    }
    if (!OptionalU32IsValid(g_state.worked_cq_zone)) {
        SetStatus("Invalid worked CQ zone", 1);
        return;
    }
    if (!OptionalU32IsValid(g_state.worked_itu_zone)) {
        SetStatus("Invalid worked ITU zone", 1);
        return;
    }
    if (!OptionalU32IsValid(g_state.cw_rx_wpm)) {
        SetStatus("Invalid CW RX WPM", 1);
        return;
    }

    if (g_state.log_in_progress) {
        SetStatus("Log/update already in progress", 1);
        return;
    }
    int reports_available = is_update ? (g_backend.pf_edit_save_structured != NULL || g_backend.pf_update_qso_hz_reports != NULL)
                                      : (g_backend.pf_log_qso_structured != NULL || g_backend.pf_log_qso_hz_reports != NULL);
    if (g_backend.mode == BACKEND_FFI && !is_update && g_extra_modified && !g_backend.pf_log_qso_structured) {
        SetStatus("Extra fields need an updated backend; the draft is unchanged", 1);
        return;
    }
    if (g_backend.mode == BACKEND_FFI && !reports_available && !FfiReportsSupported()) {
        SetStatus("This backend cannot save that report", 1);
        return;
    }

    if (g_state.time_off[0] && parse_hhmm_to_seconds(g_state.time_off) < 0) {
        SetStatus("Invalid end time (use HH:MM)", 1);
        return;
    }

    /* Auto-fill time_off with current UTC when logging a new QSO, only if timer was started */
    uint64_t hz = frequency_hz(g_state.freq_mhz);
    if (g_backend.mode == BACKEND_FFI &&
        !reports_available &&
        !(is_update ? g_backend.pf_update_qso_hz != NULL : g_backend.pf_log_qso_hz != NULL)) {
        uint64_t original_hz = is_update ? frequency_hz(g_state.original_freq_mhz) : 0;
        if ((hz % 1000 != 0 && hz != original_hz) ||
            (is_update && original_hz % 1000 != 0 && hz != original_hz &&
             (original_hz + 500) / 1000 == hz / 1000)) {
            SetStatus("This backend cannot save that frequency", 1);
            return;
        }
    }
    if (!is_update && g_state.qso_timer_active && !g_state.time_off[0]) {
        SYSTEMTIME st;
        GetSystemTime(&st);
        snprintf(g_state.time_off, sizeof(g_state.time_off),
                  "%02d:%02d", (int)st.wHour, (int)st.wMinute);
    }

    if (g_backend.mode == BACKEND_FFI) {
        if (!is_update && (!g_backend.pf_log_qso_once_structured || !g_backend.pf_pending_create_count ||
                           !g_backend.pf_pending_create_details || !g_backend.pf_pending_create_open ||
                           !g_backend.pf_retry_pending_create || !g_backend.pf_ack_pending_create)) {
            SetStatus("Safe logging needs an updated backend; the draft is unchanged", 1);
            return;
        }
        if (!is_update) {
            char *pending = NULL;
            int count = PendingCreateList(&pending);
            int allowed = count == 0 || OnlyRestoredRejectedPending(count, pending);
            free(pending);
            if (!allowed) {
                SetStatus(count < 0 ? "Could not read pending QSOs" : "Resolve pending QSOs from the File menu before logging", 1);
                return;
            }
        }
        if (is_update && (!g_edit_session || !g_backend.pf_edit_save_structured || !g_backend.pf_edit_session_clone)) {
            SetStatus("Safe editing needs an updated backend; the draft is unchanged", 1);
            return;
        }
        if (is_update && g_pending_conflict) {
            ReviewPendingConflict(g_state.hwnd);
            return;
        }
        LogQsoThreadArg *arg = (LogQsoThreadArg *)calloc(1, sizeof(LogQsoThreadArg));
        if (!arg) {
            SetStatus("Failed to allocate logging task", 1);
            return;
        }

        arg->hwnd = g_state.hwnd;
        arg->is_update = is_update;
        if (!is_update) safe_strcpy(arg->replaced_rejected_id, sizeof(arg->replaced_rejected_id), g_restored_rejected_id);
        arg->frequency_hz = hz;
        safe_strcpy(arg->rst_sent, sizeof(arg->rst_sent), g_state.rst_sent);
        safe_strcpy(arg->rst_rcvd, sizeof(arg->rst_rcvd), g_state.rst_rcvd);
        arg->report_changes = ReportChanges();
        CaptureSubmittedForm();
        arg->replace_extra = g_extra_modified ? 1u : 0u;
        if (!extra_map_clone(&arg->extra_fields, &g_extra_map)) {
            free(arg);
            SetStatus("Could not copy extra fields", 1);
            return;
        }
        if (is_update) {
            arg->edit_session = g_backend.pf_edit_session_clone(g_edit_session);
            if (!arg->edit_session) {
                extra_map_free(&arg->extra_fields);
                free(arg);
                SetStatus("Could not retain the edit session", 1);
                return;
            }
        }
        arg->band_idx = g_state.band_idx;
        arg->mode_idx = g_state.mode_idx;
        safe_strcpy(arg->callsign, sizeof(arg->callsign), g_state.callsign);

        if (is_update) {
            safe_strcpy((char *)arg->ureq.local_id, sizeof(arg->ureq.local_id), g_state.editing_local_id);
            fill_log_request(&arg->ureq.qso);
        } else {
            fill_log_request(&arg->req);
        }

        g_state.log_in_progress = 1;
        SetStatus("Saving QSO...", 0);
        HANDLE h = (HANDLE)_beginthreadex(NULL, 0, LogQsoThread, arg, 0, NULL);
        if (h) {
            CloseHandle(h);
        } else {
            g_state.log_in_progress = 0;
            extra_map_free(&arg->extra_fields);
            if (arg->edit_session) g_backend.pf_edit_session_free(arg->edit_session);
            free(arg);
            SetStatus("Failed to start background logging", 1);
            return;
        }
        return;
    } else {
        /* CLI path */
        char cmd[8192];
        if (is_update && !g_cli_base_qso) {
            SetStatus("Safe editing needs an updated CLI; the draft is unchanged", 1);
            return;
        }
        if (!BuildCliSaveCommand(cmd, sizeof(cmd), is_update)) return;

        DWORD exit_code = 1;
        unsigned char *frame = NULL;
        size_t frame_len = 0;
        if (!is_update) {
            char *pending = NULL;
            int pending_count = PendingCreateList(&pending);
            int allowed = pending_count == 0 || OnlyRestoredRejectedPending(pending_count, pending);
            free(pending);
            if (!allowed) {
                SetStatus(pending_count < 0 ? "Could not read pending QSOs" :
                          "Resolve pending QSOs from the File menu before logging", 1);
                return;
            }
        }
        int framed = 1;
        if (framed && !extra_frame_encode(is_update ? g_cli_base_qso : "", is_update ? g_cli_base_qso_len : 0,
                                          is_update ? g_extra_modified : 1, &g_extra_map, &frame, &frame_len)) {
            SetStatus("Could not prepare extra fields", 1);
            return;
        }
        if (!is_update) CaptureSubmittedForm();
        char *out = RunQrCommandWithInputExit(cmd, frame, frame_len, &exit_code, NULL);
        free(frame);
        if (is_update && exit_code == 2 && out)
            ReviewCliConflict(g_state.hwnd, cmd, &out, &exit_code);
        char *status = !is_update && out ? json_get_string(out, "status") : NULL;
        char saved_id[37] = {0};
        char rejected_id[37] = {0};
        char replaced_id[37] = {0};
        safe_strcpy(replaced_id, sizeof(replaced_id), g_restored_rejected_id);
        int32_t qso_state = 0;
        int saved = !is_update && out && CliSavedOperation(out, NULL, saved_id, &qso_state);
        int rejected = !is_update && out && exit_code == 1 && CliRejectedOperation(out, NULL, rejected_id);
        char *unknown_id = !is_update && out && exit_code == 2 && status && !strcmp(status, "unknown")
            ? json_get_string(out, "operationId") : NULL;
        const char *new_id = saved ? saved_id : rejected ? rejected_id : unknown_id;
        if (new_id) AckReplacedRejected(g_state.hwnd, replaced_id, new_id);
        if (unknown_id && IsOperationId(unknown_id))
            safe_strcpy(g_submitted_operation_id, sizeof(g_submitted_operation_id), unknown_id);
        free(unknown_id);
        if (out && exit_code == 0 && (is_update || saved)) {
            if (is_update)
                SetStatus("QSO updated", 0);
            else if (qso_state == 2)
                SetStatus("The saved QSO was deleted", 1);
            else if (qso_state == 3)
                SetStatus("The saved QSO was purged", 1);
            else {
                char msg[128];
                snprintf(msg, sizeof(msg), "Logged %s on %s %s",
                          g_state.callsign, BANDS[g_state.band_idx],
                          MODES[g_state.mode_idx]);
                SetStatus(msg, 0);
            }
            free(status);
            free(out);
            if (!is_update) StartPendingAck(g_state.hwnd, saved_id);
        } else {
            int unknown = !is_update && !rejected && !CliNotSent(status);
            free(status);
            free(out);
            if (rejected) {
                SetStatus("QSO rejected. Review pending QSOs to restore or discard the draft", 1);
                ReviewRejectedCreate(g_state.hwnd, rejected_id);
                return;
            }
            SetStatus(unknown ? "Save result unknown. Use File > Pending QSOs to retry" :
                      exit_code == 2 && is_update ? "QSO changed in another client; review the conflict" :
                      (is_update ? "Failed to update QSO" : "Failed to log QSO"), 1);
            return;
        }
    }

    ClearFormAfterSave();
    RefreshQsoList();
}

/* ── FFI integration: Refresh QSO list ─────────────────────────────────── */

typedef struct {
    HWND hwnd;
} QsoLoadArg;

typedef struct {
    RecentQso *qsos;
    int count;
    int capacity;
} QsoLoadResult;

static void CopyJsonField(const char *json, const char *key, void *destination, size_t size)
{
    char *value = json_get_string(json, key);
    if (value) { safe_strcpy((char *)destination, size, value); free(value); }
}

static void CopyJsonEnum(const char *json, const char *key, const char *prefix, void *destination, size_t size)
{
    char *value = json_get_string(json, key);
    if (value) {
        const char *display = strncmp(value, prefix, strlen(prefix)) == 0 ? value + strlen(prefix) : value;
        safe_strcpy((char *)destination, size, display);
        for (char *p = (char *)destination; *p; p++) if (*p == '_') *p = '.';
        free(value);
    }
}

static void CopyJsonTimestamp(const char *json, const char *key, void *date, size_t date_size,
                              void *time, size_t time_size)
{
    char *value = json_get_string(json, key);
    if (!value) return;
    if (strlen(value) >= 16) {
        if (date && date_size > 10) { memcpy(date, value, 10); ((char *)date)[10] = 0; }
        if (time && time_size > 5) { memcpy(time, value + 11, 5); ((char *)time)[5] = 0; }
    }
    free(value);
}

static void CopyJsonReport(const char *json, const char *key, void *destination, size_t size)
{
    char *report = json_get_object(json, key);
    if (!report) return;
    char *raw = json_get_string(report, "raw");
    if (raw) { safe_strcpy((char *)destination, size, raw); free(raw); }
    else {
        int readability = json_get_int(report, "readability", 0);
        int strength = json_get_int(report, "strength", 0);
        int tone = json_get_int(report, "tone", 0);
        if (readability >= 1 && readability <= 5 && strength >= 1 && strength <= 9 &&
            tone >= 0 && tone <= 9) {
            if (tone > 0) snprintf((char *)destination, size, "%d%d%d", readability, strength, tone);
            else snprintf((char *)destination, size, "%d%d", readability, strength);
        }
    }
    free(report);
}

static void CopyJsonQsl(const char *json, const char *key, void *destination, size_t size)
{
    char *value = json_get_string(json, key);
    if (!value) return;
    const char *display = "";
    if (strcmp(value, "QSL_STATUS_YES") == 0) display = "Y";
    else if (strcmp(value, "QSL_STATUS_NO") == 0) display = "N";
    else if (strcmp(value, "QSL_STATUS_REQUESTED") == 0) display = "R";
    else if (strcmp(value, "QSL_STATUS_QUEUED") == 0) display = "Q";
    else if (strcmp(value, "QSL_STATUS_IGNORE") == 0) display = "I";
    safe_strcpy((char *)destination, size, display);
    free(value);
}

static void CopyJsonBool(const char *json, const char *key, void *destination, size_t size)
{
    char *value = json_get_string(json, key);
    if (!value) return;
    if (strcmp(value, "true") == 0) safe_strcpy((char *)destination, size, "Y");
    else if (strcmp(value, "false") == 0) safe_strcpy((char *)destination, size, "N");
    free(value);
}

static void ApplyCliGridProvenance(const char *json)
{
    char *unverified = json_get_string(json, "workedGridUnverified");
    g_state.imported_grid_unverified = unverified && strcmp(unverified, "true") == 0;
    free(unverified);
    safe_strcpy(g_state.imported_grid, sizeof(g_state.imported_grid), g_state.worked_grid);
}

static int ImportedGridIsUnverified(void)
{
    return g_state.imported_grid_unverified
        && _stricmp(g_state.imported_grid, g_state.worked_grid) == 0;
}

static int ParseCliQso(const char *json, QsrQsoDetail *detail)
{
    if (!json || !detail) return 0;
    memset(detail, 0, sizeof(*detail));
#define COPY_QSO(key, field) CopyJsonField(json, key, detail->field, sizeof(detail->field))
    COPY_QSO("localId", local_id); COPY_QSO("workedCallsign", callsign);
    if (!detail->local_id[0] || !detail->callsign[0]) return 0;
    CopyJsonEnum(json, "band", "BAND_", detail->band, sizeof(detail->band));
    CopyJsonEnum(json, "mode", "MODE_", detail->mode, sizeof(detail->mode));
    CopyJsonTimestamp(json, "utcTimestamp", detail->date, sizeof(detail->date), detail->time, sizeof(detail->time));
    CopyJsonTimestamp(json, "utcEndTimestamp", NULL, 0, detail->time_off, sizeof(detail->time_off));
    char *frequency = json_get_string(json, "frequencyHz");
    unsigned long long scale = 1;
    if (!frequency) {
        frequency = json_get_string(json, "frequencyKhz");
        scale = 1000;
    }
    if (frequency) {
        unsigned long long value = strtoull(frequency, NULL, 10);
        int valid = *frequency && strspn(frequency, "0123456789") == strlen(frequency) &&
                    value <= ULLONG_MAX / scale;
        free(frequency);
        if (!valid) return 0;
        value *= scale;
        int written = snprintf((char *)detail->freq_mhz, sizeof(detail->freq_mhz),
                               "%llu.%06llu", value / 1000000ULL, value % 1000000ULL);
        if (written < 0 || (size_t)written >= sizeof(detail->freq_mhz)) return 0;
    }
    CopyJsonReport(json, "rstSent", detail->rst_sent, sizeof(detail->rst_sent));
    CopyJsonReport(json, "rstReceived", detail->rst_rcvd, sizeof(detail->rst_rcvd));
    COPY_QSO("stationCallsign", station_callsign); COPY_QSO("comment", comment); COPY_QSO("notes", notes);
    COPY_QSO("workedOperatorCallsign", worked_operator_callsign); COPY_QSO("workedOperatorName", worked_name);
    COPY_QSO("workedGrid", worked_grid); COPY_QSO("workedCountry", worked_country); COPY_QSO("workedDxcc", worked_dxcc);
    COPY_QSO("workedCqZone", worked_cq_zone); COPY_QSO("workedItuZone", worked_itu_zone); COPY_QSO("workedContinent", worked_continent);
    COPY_QSO("txPower", tx_power); COPY_QSO("submode", submode); COPY_QSO("contestId", contest_id);
    COPY_QSO("serialSent", serial_sent); COPY_QSO("serialReceived", serial_rcvd);
    COPY_QSO("exchangeSent", exchange_sent); COPY_QSO("exchangeReceived", exchange_rcvd);
    COPY_QSO("propMode", prop_mode); COPY_QSO("satName", sat_name); COPY_QSO("satMode", sat_mode);
    COPY_QSO("workedIota", iota); COPY_QSO("workedArrlSection", arrl_section); COPY_QSO("workedState", worked_state);
    COPY_QSO("workedCounty", worked_county); COPY_QSO("skcc", skcc);
    COPY_QSO("qrzLogid", qrz_log_id); COPY_QSO("qrzBookid", qrz_book_id);
    COPY_QSO("cwDecodeRxWpm", cw_rx_wpm); COPY_QSO("cwDecodeTranscript", cw_transcript);
    COPY_QSO("syncStatus", sync_status); COPY_QSO("createdAt", created_at); COPY_QSO("updatedAt", updated_at);
#undef COPY_QSO
    CopyJsonQsl(json, "qslSentStatus", detail->qsl_sent_status, sizeof(detail->qsl_sent_status));
    CopyJsonQsl(json, "qslReceivedStatus", detail->qsl_rcvd_status, sizeof(detail->qsl_rcvd_status));
    CopyJsonTimestamp(json, "qslSentDate", detail->qsl_sent_date, sizeof(detail->qsl_sent_date), NULL, 0);
    CopyJsonTimestamp(json, "qslReceivedDate", detail->qsl_rcvd_date, sizeof(detail->qsl_rcvd_date), NULL, 0);
    CopyJsonBool(json, "lotwSent", detail->lotw_sent, sizeof(detail->lotw_sent));
    CopyJsonBool(json, "lotwReceived", detail->lotw_rcvd, sizeof(detail->lotw_rcvd));
    CopyJsonBool(json, "eqslSent", detail->eqsl_sent, sizeof(detail->eqsl_sent));
    CopyJsonBool(json, "eqslReceived", detail->eqsl_rcvd, sizeof(detail->eqsl_rcvd));
    char *extra = json_get_object(json, "extraFields");
    if (extra) { safe_strcpy((char *)detail->extra_fields, sizeof(detail->extra_fields), extra); free(extra); }
    char *snapshot = json_get_object(json, "stationSnapshot");
    if (snapshot) {
#define COPY_SNAPSHOT(key, field) CopyJsonField(snapshot, key, detail->field, sizeof(detail->field))
        COPY_SNAPSHOT("stationCallsign", snapshot_station_callsign); COPY_SNAPSHOT("operatorCallsign", snapshot_operator_callsign);
        COPY_SNAPSHOT("profileName", snapshot_profile); COPY_SNAPSHOT("operatorName", snapshot_operator_name);
        COPY_SNAPSHOT("grid", snapshot_grid); COPY_SNAPSHOT("country", snapshot_country); COPY_SNAPSHOT("state", snapshot_state);
        COPY_SNAPSHOT("county", snapshot_county); COPY_SNAPSHOT("arrlSection", snapshot_arrl_section);
        COPY_SNAPSHOT("dxcc", snapshot_dxcc); COPY_SNAPSHOT("cqZone", snapshot_cq_zone); COPY_SNAPSHOT("ituZone", snapshot_itu_zone);
        COPY_SNAPSHOT("latitude", snapshot_latitude); COPY_SNAPSHOT("longitude", snapshot_longitude);
#undef COPY_SNAPSHOT
        free(snapshot);
    }
    return 1;
}

static int ParseCliSummary(const char *json, RecentQso *summary)
{
    char date[11] = {0}, time[6] = {0};
    CopyJsonField(json, "localId", summary->local_id, sizeof(summary->local_id));
    CopyJsonField(json, "workedCallsign", summary->callsign, sizeof(summary->callsign));
    if (!summary->local_id[0] || !summary->callsign[0]) return 0;
    CopyJsonTimestamp(json, "utcTimestamp", date, sizeof(date), time, sizeof(time));
    snprintf(summary->utc, sizeof(summary->utc), "%s %s", date, time);
    CopyJsonEnum(json, "band", "BAND_", summary->band, sizeof(summary->band));
    CopyJsonEnum(json, "mode", "MODE_", summary->mode, sizeof(summary->mode));
    CopyJsonReport(json, "rstSent", summary->rst_sent, sizeof(summary->rst_sent));
    CopyJsonReport(json, "rstReceived", summary->rst_rcvd, sizeof(summary->rst_rcvd));
    CopyJsonField(json, "workedCountry", summary->country, sizeof(summary->country));
    CopyJsonField(json, "workedGrid", summary->grid, sizeof(summary->grid));
    return 1;
}

static unsigned __stdcall QsoLoadThread(void *param)
{
    QsoLoadArg *arg = (QsoLoadArg *)param;
    QsoLoadResult *res = (QsoLoadResult *)calloc(1, sizeof(QsoLoadResult));
    if (!res) { free(arg); return 0; }

    if (g_backend.mode == BACKEND_FFI) {
        struct QsrClient *ffi_client = NULL;
        QsrQsoList list;
        memset(&list, 0, sizeof(list));

        if (AcquireFfiClient(&ffi_client) &&
            g_backend.pf_list_qsos(ffi_client, &list) == 0 &&
            list.count > 0) {
            res->qsos = (RecentQso *)calloc((size_t)list.count, sizeof(RecentQso));
            if (res->qsos) {
                res->count = list.count;
                res->capacity = list.count;
                for (int i = 0; i < list.count; i++) {
                    QsrQsoSummary *s = &list.items[i];
                    RecentQso *q = &res->qsos[i];
                    safe_strcpy(q->utc,      sizeof(q->utc),      (const char *)s->utc);
                    safe_strcpy(q->callsign, sizeof(q->callsign), (const char *)s->callsign);
                    safe_strcpy(q->band,     sizeof(q->band),     (const char *)s->band);
                    safe_strcpy(q->mode,     sizeof(q->mode),     (const char *)s->mode);
                    safe_strcpy(q->rst_sent, sizeof(q->rst_sent), (const char *)s->rst_sent);
                    safe_strcpy(q->rst_rcvd, sizeof(q->rst_rcvd), (const char *)s->rst_rcvd);
                    safe_strcpy(q->country,  sizeof(q->country),  (const char *)s->country);
                    safe_strcpy(q->grid,     sizeof(q->grid),     (const char *)s->grid);
                    safe_strcpy(q->local_id, sizeof(q->local_id), (const char *)s->local_id);
                }
            }
            g_backend.pf_free_qso_list(&list);
        }
        if (ffi_client) {
            ReleaseFfiClient();
        }
    } else {
        /* CLI path */
        char *out = RunQrCommand("list --limit 0 --json");
        if (out) {
            /* Count QSOs in the JSON array */
            int count = 0;
            for (int i = 0; ; i++) {
                if (!json_array_nth(out, i)) break;
                count++;
            }
            if (count > 0) {
                res->qsos = (RecentQso *)calloc((size_t)count, sizeof(RecentQso));
                if (res->qsos) {
                    res->count = count;
                    res->capacity = count;
                    for (int i = 0; i < count; i++) {
                        const char *elem = json_array_nth(out, i);
                        if (!elem) break;
                        char *obj = json_extract_object(elem);
                        if (!obj) continue;
                        ParseCliSummary(obj, &res->qsos[i]);
                        free(obj);
                    }
                }
            }
            free(out);
        }
    }

    if (!PostMessage(arg->hwnd, WM_APP_QSO_LOADED, 0, (LPARAM)res))
        free(res);

    free(arg);
    return 0;
}

static void RefreshQsoListAsync(HWND hwnd)
{
    QsoLoadArg *arg = (QsoLoadArg *)malloc(sizeof(QsoLoadArg));
    if (!arg) return;
    arg->hwnd = hwnd;
    g_state.qso_loading = 1;
    HANDLE h = (HANDLE)_beginthreadex(NULL, 0, QsoLoadThread, arg, 0, NULL);
    if (h) CloseHandle(h);
    else { free(arg); g_state.qso_loading = 0; }
}

static void RefreshQsoList(void)
{
    RefreshQsoListAsync(g_state.hwnd);
}

/* ── FFI integration: Lookup callsign ──────────────────────────────────── */

static void ClearLookupDisplay(void)
{
    g_state.has_lookup = 0;
    g_state.lookup_in_progress = 0;
    g_state.lookup_not_found = 0;
    g_state.lookup_error[0] = 0;
    g_state.lookup_name[0] = 0;
    g_state.lookup_qth[0] = 0;
    g_state.lookup_grid[0] = 0;
    g_state.lookup_country[0] = 0;
    g_state.lookup_cq_zone = 0;
    g_state.last_looked_up[0] = 0;
    g_state.lookup_retry_at = 0;
    g_state.lookup_retry_delay_ms = 0;
    /* Invalidate any in-flight lookup so a stale result cannot poison
       last_looked_up after the user edits the callsign. See issue #330. */
    g_state.lookup_generation++;
    /* Clear form fields that were auto-populated from lookup */
    if (!g_state.lookup_field_manual[FIELD_WORKED_NAME]) { g_state.worked_name[0] = 0; g_state.cursor_pos[FIELD_WORKED_NAME] = 0; }
    if (!g_state.lookup_field_manual[FIELD_WORKED_GRID]) { g_state.worked_grid[0] = 0; g_state.cursor_pos[FIELD_WORKED_GRID] = 0; }
    if (!g_state.lookup_field_manual[FIELD_WORKED_COUNTRY]) { g_state.worked_country[0] = 0; g_state.cursor_pos[FIELD_WORKED_COUNTRY] = 0; }
    if (!g_state.lookup_field_manual[FIELD_WORKED_CQ_ZONE]) { g_state.worked_cq_zone[0] = 0; g_state.cursor_pos[FIELD_WORKED_CQ_ZONE] = 0; }
    if (!g_state.lookup_field_manual[FIELD_QTH]) { g_state.qth[0] = 0; g_state.cursor_pos[FIELD_QTH] = 0; }
}

static void ScheduleLookupRetry(void)
{
    unsigned next_delay = g_state.lookup_retry_delay_ms
        ? g_state.lookup_retry_delay_ms * 2 : LOOKUP_RETRY_INITIAL_MS;
    g_state.lookup_retry_delay_ms = next_delay > LOOKUP_RETRY_MAX_MS
        ? LOOKUP_RETRY_MAX_MS : next_delay;
    ULONGLONG now = GetTickCount64();
    g_state.lookup_retry_at = now + g_state.lookup_retry_delay_ms;
    g_state.last_callsign_change = now ? now : 1;
}

static int LookupRetryReady(ULONGLONG now)
{
    return !g_state.lookup_retry_at || now >= g_state.lookup_retry_at;
}

static int LookupDebounceReady(ULONGLONG now)
{
    return g_state.last_callsign_change > 0 && strlen(g_state.callsign) >= 3 &&
           now - g_state.last_callsign_change >= LOOKUP_DEBOUNCE_MS &&
           LookupRetryReady(now) && !g_state.lookup_in_progress;
}

/* Apply a completed lookup result. Discards results whose generation no
   longer matches g_state.lookup_generation: those belong to a lookup that
   was started before the form was cleared (Esc) or before the user edited
   the callsign, and applying them would resurrect last_looked_up and
   block the next debounce-triggered lookup. See issue #330. */
static void ApplyLookupResult(LookupResultMsg *res)
{
    if (!res) return;
    if (res->generation != g_state.lookup_generation) {
        free(res);
        return;
    }
    int submitted_unchanged = TrackingSubmittedForm();
    if (_stricmp(res->callsign, g_state.callsign) == 0) {
        if (res->has_data) {
            safe_strcpy(g_state.lookup_name, sizeof(g_state.lookup_name), res->name);
            safe_strcpy(g_state.lookup_qth,  sizeof(g_state.lookup_qth),  res->qth);
            safe_strcpy(g_state.lookup_grid, sizeof(g_state.lookup_grid), res->grid);
            safe_strcpy(g_state.lookup_country, sizeof(g_state.lookup_country), res->country);
            g_state.lookup_cq_zone = res->cq_zone;
            g_state.has_lookup = 1;
            g_state.lookup_not_found = 0;
            g_state.lookup_error[0] = 0;
            if (!g_state.lookup_field_manual[FIELD_WORKED_NAME] && !g_state.editing_local_id[0])
                safe_strcpy(g_state.worked_name, sizeof(g_state.worked_name), res->name);
            g_state.cursor_pos[FIELD_WORKED_NAME] = (int)strlen(g_state.worked_name);
            if (!g_state.lookup_field_manual[FIELD_WORKED_GRID] && !g_state.editing_local_id[0] &&
                !strchr(g_state.callsign, '/'))
                safe_strcpy(g_state.worked_grid, sizeof(g_state.worked_grid), res->grid);
            g_state.cursor_pos[FIELD_WORKED_GRID] = (int)strlen(g_state.worked_grid);
            if (!g_state.lookup_field_manual[FIELD_WORKED_COUNTRY] && !g_state.editing_local_id[0])
                safe_strcpy(g_state.worked_country, sizeof(g_state.worked_country), res->country);
            g_state.cursor_pos[FIELD_WORKED_COUNTRY] = (int)strlen(g_state.worked_country);
            if (!g_state.lookup_field_manual[FIELD_WORKED_CQ_ZONE] && !g_state.editing_local_id[0]) {
                if (res->cq_zone > 0)
                    snprintf(g_state.worked_cq_zone, sizeof(g_state.worked_cq_zone), "%d", res->cq_zone);
                else
                    g_state.worked_cq_zone[0] = 0;
            }
            g_state.cursor_pos[FIELD_WORKED_CQ_ZONE] = (int)strlen(g_state.worked_cq_zone);
            if (!g_state.lookup_field_manual[FIELD_QTH] && !g_state.editing_local_id[0])
                safe_strcpy(g_state.qth, sizeof(g_state.qth), res->qth);
            g_state.cursor_pos[FIELD_QTH] = (int)strlen(g_state.qth);
        } else if (res->not_found) {
            g_state.lookup_not_found = 1;
            g_state.lookup_error[0] = 0;
        } else if (res->error_msg[0]) {
            g_state.lookup_not_found = 0;
            safe_strcpy(g_state.lookup_error, sizeof(g_state.lookup_error), res->error_msg);
        }
        if (res->has_data || res->not_found) {
            safe_strcpy(g_state.last_looked_up, sizeof(g_state.last_looked_up), res->callsign);
            g_state.lookup_retry_at = 0;
            g_state.lookup_retry_delay_ms = 0;
        } else {
            if (!res->error_msg[0])
                safe_strcpy(g_state.lookup_error, sizeof(g_state.lookup_error), "Callsign lookup failed");
            ScheduleLookupRetry();
        }
    }
    g_state.lookup_in_progress = 0;
    if (submitted_unchanged) g_submitted_form = g_state;
    free(res);
}

static void PerformFfiLookup(const char *callsign, LookupResultMsg *res)
{
    struct QsrClient *ffi_client = NULL;
    QsrLookupResult lr;
    memset(&lr, 0, sizeof(lr));
    if (!AcquireFfiClient(&ffi_client)) {
        safe_strcpy(res->error_msg, sizeof(res->error_msg), "Callsign lookup unavailable");
        return;
    }
    if (!g_backend.pf_lookup || g_backend.pf_lookup(ffi_client, callsign, &lr) != 0) {
        safe_strcpy(res->error_msg, sizeof(res->error_msg), "Callsign lookup failed");
    } else if (lr.has_data) {
        res->has_data = 1;
        safe_strcpy(res->name, sizeof(res->name), (const char *)lr.name);
        safe_strcpy(res->qth, sizeof(res->qth), (const char *)lr.qth);
        safe_strcpy(res->grid, sizeof(res->grid), (const char *)lr.grid);
        safe_strcpy(res->country, sizeof(res->country), (const char *)lr.country);
        res->cq_zone = lr.cq_zone;
    } else if (lr.not_found) {
        res->not_found = 1;
    } else if (lr.error_msg[0]) {
        safe_strcpy(res->error_msg, sizeof(res->error_msg), "Callsign lookup failed");
    } else {
        safe_strcpy(res->error_msg, sizeof(res->error_msg), "Callsign lookup failed");
    }
    ReleaseFfiClient();
}

static void ParseCliLookup(const char *json, LookupResultMsg *res)
{
    char *result = json_get_object(json, "result");
    if (!result) { safe_strcpy(res->error_msg, sizeof(res->error_msg), "Callsign lookup failed"); return; }
    char *state = json_get_string(result, "state");
    if (state && strcmp(state, "LOOKUP_STATE_FOUND") == 0) {
        char *record = json_get_object(result, "record");
        if (record) {
            res->has_data = 1;
            CopyJsonField(record, "formattedName", res->name, sizeof(res->name));
            if (!res->name[0]) {
                char *first = json_get_string(record, "firstName");
                char *last = json_get_string(record, "lastName");
                if (first) safe_strcpy(res->name, sizeof(res->name), first);
                if (last) { if (res->name[0]) safe_strcat(res->name, sizeof(res->name), " "); safe_strcat(res->name, sizeof(res->name), last); }
                free(first); free(last);
            }
            CopyJsonField(record, "addr2", res->qth, sizeof(res->qth));
            CopyJsonField(record, "gridSquare", res->grid, sizeof(res->grid));
            CopyJsonField(record, "country", res->country, sizeof(res->country));
            res->cq_zone = json_get_int(record, "cqZone", 0);
            free(record);
        }
    } else if (state && strcmp(state, "LOOKUP_STATE_NOT_FOUND") == 0) {
        res->not_found = 1;
    }
    if (!res->has_data && !res->not_found)
        safe_strcpy(res->error_msg, sizeof(res->error_msg), "Callsign lookup failed");
    free(state);
    free(result);
}

static unsigned __stdcall LookupThread(void *param)
{
    LookupThreadArg *arg = (LookupThreadArg *)param;
    LookupResultMsg *res = (LookupResultMsg *)calloc(1, sizeof(LookupResultMsg));
    if (!res) { free(arg); return 0; }

    safe_strcpy(res->callsign, sizeof(res->callsign), arg->callsign);
    res->generation = arg->generation;

    if (g_backend.mode == BACKEND_FFI) {
        PerformFfiLookup(arg->callsign, res);
    } else {
        /* CLI path */
        char cmd[256];
        safe_strcpy(cmd, sizeof(cmd), "lookup");
        if (!AppendArg(cmd, sizeof(cmd), "", arg->callsign)) {
            safe_strcpy(res->error_msg, sizeof(res->error_msg), "Callsign lookup failed");
            if (!PostMessage(arg->hwnd, WM_APP_LOOKUP_DONE, 0, (LPARAM)res)) free(res);
            free(arg);
            return 0;
        }
        safe_strcat(cmd, sizeof(cmd), " --json");
        DWORD exit_code = 1;
        char *out = RunQrCommandWithExit(cmd, &exit_code);
        if (out && (exit_code == 0 || exit_code == 1)) ParseCliLookup(out, res);
        else safe_strcpy(res->error_msg, sizeof(res->error_msg), "Callsign lookup failed");
        free(out);
    }

    if (!PostMessage(arg->hwnd, WM_APP_LOOKUP_DONE, 0, (LPARAM)res))
        free(res);

    free(arg);
    return 0;
}

/* ── FFI integration: Rig snapshot poll ────────────────────────────────── */

static void ParseCliRigStatus(const char *json, RigPollResult *res)
{
    char *status = json_get_string(json, "status");
    if (status && strcmp(status, "connected") == 0) {
        res->connected = 1;
        char *frequency = json_get_string(json, "frequencyMhz");
        if (frequency) {
            safe_strcpy(res->freq_mhz, sizeof(res->freq_mhz), frequency);
            freq_to_radio_style(frequency, res->freq_display, sizeof(res->freq_display));
            free(frequency);
        }
        CopyJsonField(json, "band", res->band, sizeof(res->band));
        CopyJsonField(json, "mode", res->mode, sizeof(res->mode));
    }
    free(status);
}

static unsigned __stdcall RigPollThread(void *param)
{
    RigPollArg *arg = (RigPollArg *)param;
    RigPollResult *res = (RigPollResult *)calloc(1, sizeof(RigPollResult));
    if (!res) { free(arg); return 0; }

    if (g_backend.mode == BACKEND_FFI) {
        struct QsrClient *ffi_client = NULL;
        QsrRigStatus rs;
        memset(&rs, 0, sizeof(rs));
        if (AcquireFfiClient(&ffi_client) &&
            g_backend.pf_get_rig_status(ffi_client, &rs) == 0 &&
            rs.connected) {
            res->connected = 1;
            safe_strcpy(res->freq_display, sizeof(res->freq_display), (const char *)rs.freq_display);
            safe_strcpy(res->freq_mhz,    sizeof(res->freq_mhz),     (const char *)rs.freq_mhz);
            safe_strcpy(res->band,         sizeof(res->band),          (const char *)rs.band);
            safe_strcpy(res->mode,         sizeof(res->mode),          (const char *)rs.mode);
        }
        if (ffi_client) {
            ReleaseFfiClient();
        }
    } else {
        /* CLI path */
        char *out = RunQrCommand("rig-status --json");
        if (out) {
            ParseCliRigStatus(out, res);
            free(out);
        }
    }

    if (!PostMessage(arg->hwnd, WM_APP_RIG_DONE, 0, (LPARAM)res))
        free(res);

    free(arg);
    return 0;
}

static void ApplyRigPollResult(const RigPollResult *res)
{
    if (!res) return;
    int submitted_unchanged = TrackingSubmittedForm();
    if (g_state.rig_enabled) {
        g_state.rig_connected = res->connected;
        if (res->connected) {
            safe_strcpy(g_state.rig_freq_display, sizeof(g_state.rig_freq_display), res->freq_display);
            safe_strcpy(g_state.rig_freq_mhz, sizeof(g_state.rig_freq_mhz), res->freq_mhz);
            safe_strcpy(g_state.rig_band, sizeof(g_state.rig_band), res->band);
            safe_strcpy(g_state.rig_mode, sizeof(g_state.rig_mode), res->mode);
            if (!g_state.editing_local_id[0]) {
                int band_idx = -1, mode_idx = -1;
                for (int bi = 0; bi < NUM_BANDS; bi++) {
                    if (_stricmp(BANDS[bi], res->band) == 0) {
                        band_idx = bi;
                        break;
                    }
                }
                for (int mi = 0; mi < NUM_MODES; mi++) {
                    if (_stricmp(MODES[mi], res->mode) == 0) {
                        mode_idx = mi;
                        break;
                    }
                }
                int complete = res->freq_display[0] && res->freq_mhz[0] &&
                    res->band[0] && res->mode[0] &&
                    strlen(res->freq_display) < sizeof(g_state.freq_mhz) &&
                    frequency_is_valid(res->freq_display) && frequency_is_valid(res->freq_mhz) &&
                    frequency_hz(res->freq_display) == frequency_hz(res->freq_mhz);
                if (complete && band_idx >= 0 && mode_idx >= 0) {
                    g_state.band_idx = band_idx;
                    if (g_state.mode_idx != mode_idx) {
                        g_state.mode_idx = mode_idx;
                        ApplyModeDefaults();
                    }
                    if (strcmp(g_state.freq_mhz, res->freq_display) != 0) {
                        safe_strcpy(g_state.freq_mhz, sizeof(g_state.freq_mhz), res->freq_display);
                        g_state.cursor_pos[FIELD_FREQ] = (int)strlen(g_state.freq_mhz);
                    }
                }
            }
        }
    }
    if (submitted_unchanged) g_submitted_form = g_state;
}

/* ── FFI integration: Fetch space weather ──────────────────────────────── */

static unsigned __stdcall SpaceWeatherThread(void *param)
{
    SpaceWeatherArg *arg = (SpaceWeatherArg *)param;
    SpaceWeatherResult *res = (SpaceWeatherResult *)calloc(1, sizeof(SpaceWeatherResult));
    if (!res) { free(arg); return 0; }

    struct QsrClient *ffi_client = NULL;
    QsrSpaceWeather sw;
    memset(&sw, 0, sizeof(sw));
    if (AcquireFfiClient(&ffi_client) &&
        g_backend.pf_get_space_weather(ffi_client, &sw) == 0 &&
        sw.has_data) {
        res->has_data = 1;
        res->k_index = sw.k_index;
        res->solar_flux = sw.solar_flux;
        res->sunspot_number = sw.sunspot_number;
    }
    if (ffi_client) {
        ReleaseFfiClient();
    }

    if (!PostMessage(arg->hwnd, WM_APP_WEATHER_DONE, 0, (LPARAM)res))
        free(res);

    free(arg);
    return 0;
}

static void ApplyCliWeather(const char *json)
{
    g_state.k_index = json_get_double(json, "planetaryKIndex", 0.0);
    g_state.solar_flux = json_get_double(json, "solarFluxIndex", 0.0);
    g_state.sunspot_number = json_get_int(json, "sunspotNumber", 0);
    if (g_state.solar_flux > 0 || g_state.k_index > 0) g_state.has_weather = 1;
}

static void FetchSpaceWeather(void)
{
    if (g_backend.mode == BACKEND_FFI) {
        if (g_state.weather_loading) {
            return;
        }
        SpaceWeatherArg *arg = (SpaceWeatherArg *)calloc(1, sizeof(SpaceWeatherArg));
        if (!arg) {
            return;
        }
        arg->hwnd = g_state.hwnd;
        g_state.weather_loading = 1;
        HANDLE h = (HANDLE)_beginthreadex(NULL, 0, SpaceWeatherThread, arg, 0, NULL);
        if (h) {
            CloseHandle(h);
        } else {
            g_state.weather_loading = 0;
            free(arg);
        }
        return;
    } else {
        /* CLI path */
        char *out = RunQrCommand("space-weather --json");
        if (out) {
            ApplyCliWeather(out);
            free(out);
        }
    }
}

/* ── FFI integration: Load selected QSO into form ──────────────────────── */

static unsigned __stdcall QsoDetailLoadThread(void *param)
{
    QsoDetailLoadArg *arg = (QsoDetailLoadArg *)param;
    QsoDetailLoadResult *res = (QsoDetailLoadResult *)calloc(1, sizeof(QsoDetailLoadResult));
    if (!res) { free(arg); return 0; }

    safe_strcpy(res->local_id, sizeof(res->local_id), arg->local_id);
    struct QsrClient *ffi_client = NULL;
    if (AcquireFfiClient(&ffi_client)) {
        if (StructuredFfiAvailable()) {
            if (g_backend.pf_edit_open(ffi_client, arg->local_id, &res->detail, &res->session) == 0 && res->session) {
                struct QsrExtraFields *fields = g_backend.pf_edit_extra_fields(res->session);
                if (fields) {
                    size_t count = g_backend.pf_extra_fields_count(fields);
                    res->loaded = 1;
                    for (size_t i = 0; i < count; ++i) {
                        QsrExtraField field = {0};
                        if (g_backend.pf_extra_fields_get(fields, i, &field) != 0 ||
                            !extra_map_append(&res->extra_fields, (const char *)field.key, field.key_len,
                                              (const char *)field.value, field.value_len)) {
                            res->loaded = 0;
                            break;
                        }
                    }
                    g_backend.pf_extra_fields_free(fields);
                }
            }
        } else if (g_backend.pf_get_qso(ffi_client, arg->local_id, &res->detail) == 0) {
            /* Older libraries may display a QSO, but cannot save a protected edit. */
            res->loaded = 1;
        }
    }
    if (!PostMessage(arg->hwnd, WM_APP_QSO_DETAIL_DONE, 0, (LPARAM)res)) {
        extra_map_free(&res->extra_fields);
        if (ffi_client && res->session && g_backend.pf_edit_session_free) g_backend.pf_edit_session_free(res->session);
        free(res);
    }
    if (ffi_client) ReleaseFfiClient();

    free(arg);
    return 0;
}

static void ApplyLoadedQsoDetail(const char *local_id, const QsrQsoDetail *detail)
{
    if (!local_id || !detail) return;

    ClearForm();

    safe_strcpy(g_state.callsign, sizeof(g_state.callsign), (const char *)detail->callsign);
    safe_strcpy(g_state.station_callsign, sizeof(g_state.station_callsign), (const char *)detail->station_callsign);

    /* Match band to index */
    {
        const char *b = (const char *)detail->band;
        g_state.band_requires_selection = 1;
        safe_strcpy(g_state.unsupported_band, sizeof(g_state.unsupported_band), b);
        for (int i = 0; i < NUM_BANDS; i++) {
            if (_stricmp(BANDS[i], b) == 0) { g_state.band_idx = i; g_state.band_requires_selection = 0; break; }
        }
    }

    /* Match mode to index */
    {
        const char *m = ModeLabel((const char *)detail->mode, (const char *)detail->submode);
        g_state.mode_requires_selection = 1;
        safe_strcpy(g_state.unsupported_mode, sizeof(g_state.unsupported_mode), (const char *)detail->mode);
        for (int i = 0; i < NUM_MODES; i++) {
            if (_stricmp(MODES[i], m) == 0) { g_state.mode_idx = i; g_state.mode_requires_selection = 0; break; }
        }
    }

    safe_strcpy(g_state.date,     sizeof(g_state.date),     (const char *)detail->date);
    safe_strcpy(g_state.time_str, sizeof(g_state.time_str), (const char *)detail->time);
    g_state.timestamp_automatic = 0;

    if (detail->freq_mhz[0])
        freq_to_radio_style((const char *)detail->freq_mhz, g_state.freq_mhz, sizeof(g_state.freq_mhz));
    else g_state.freq_mhz[0] = 0;
    safe_strcpy(g_state.original_freq_mhz, sizeof(g_state.original_freq_mhz), g_state.freq_mhz);

    if (detail->rst_sent[0])
        safe_strcpy(g_state.rst_sent, sizeof(g_state.rst_sent), (const char *)detail->rst_sent);
    else g_state.rst_sent[0] = 0;

    if (detail->rst_rcvd[0])
        safe_strcpy(g_state.rst_rcvd, sizeof(g_state.rst_rcvd), (const char *)detail->rst_rcvd);
    else g_state.rst_rcvd[0] = 0;

    safe_strcpy(g_state.time_off, sizeof(g_state.time_off), (const char *)detail->time_off);

    safe_strcpy(g_state.comment,       sizeof(g_state.comment),       (const char *)detail->comment);
    safe_strcpy(g_state.notes,          sizeof(g_state.notes),          (const char *)detail->notes);
    safe_strcpy(g_state.worked_operator_callsign, sizeof(g_state.worked_operator_callsign), (const char *)detail->worked_operator_callsign);
    safe_strcpy(g_state.worked_name,    sizeof(g_state.worked_name),    (const char *)detail->worked_name);
    g_state.qth[0] = 0;
    safe_strcpy(g_state.worked_grid,    sizeof(g_state.worked_grid),    (const char *)detail->worked_grid);
    safe_strcpy(g_state.worked_country, sizeof(g_state.worked_country), (const char *)detail->worked_country);
    safe_strcpy(g_state.worked_dxcc,    sizeof(g_state.worked_dxcc),    (const char *)detail->worked_dxcc);
    safe_strcpy(g_state.worked_cq_zone, sizeof(g_state.worked_cq_zone), (const char *)detail->worked_cq_zone);
    safe_strcpy(g_state.worked_itu_zone,sizeof(g_state.worked_itu_zone),(const char *)detail->worked_itu_zone);
    safe_strcpy(g_state.worked_continent,sizeof(g_state.worked_continent),(const char *)detail->worked_continent);
    safe_strcpy(g_state.tx_power,       sizeof(g_state.tx_power),       (const char *)detail->tx_power);
    safe_strcpy(g_state.submode,        sizeof(g_state.submode),        (const char *)detail->submode);
    safe_strcpy(g_state.contest_id,     sizeof(g_state.contest_id),     (const char *)detail->contest_id);
    safe_strcpy(g_state.serial_sent,    sizeof(g_state.serial_sent),    (const char *)detail->serial_sent);
    safe_strcpy(g_state.serial_rcvd,    sizeof(g_state.serial_rcvd),    (const char *)detail->serial_rcvd);
    safe_strcpy(g_state.exchange_sent,  sizeof(g_state.exchange_sent),  (const char *)detail->exchange_sent);
    safe_strcpy(g_state.exchange_rcvd,  sizeof(g_state.exchange_rcvd),  (const char *)detail->exchange_rcvd);
    safe_strcpy(g_state.prop_mode,      sizeof(g_state.prop_mode),      (const char *)detail->prop_mode);
    safe_strcpy(g_state.sat_name,       sizeof(g_state.sat_name),       (const char *)detail->sat_name);
    safe_strcpy(g_state.sat_mode,       sizeof(g_state.sat_mode),       (const char *)detail->sat_mode);
    safe_strcpy(g_state.iota,           sizeof(g_state.iota),           (const char *)detail->iota);
    safe_strcpy(g_state.arrl_section,   sizeof(g_state.arrl_section),   (const char *)detail->arrl_section);
    safe_strcpy(g_state.worked_state,   sizeof(g_state.worked_state),   (const char *)detail->worked_state);
    safe_strcpy(g_state.worked_county,  sizeof(g_state.worked_county),  (const char *)detail->worked_county);
    safe_strcpy(g_state.skcc,           sizeof(g_state.skcc),           (const char *)detail->skcc);
    safe_strcpy(g_state.qsl_sent_status, sizeof(g_state.qsl_sent_status), (const char *)detail->qsl_sent_status);
    safe_strcpy(g_state.qsl_sent_date, sizeof(g_state.qsl_sent_date), (const char *)detail->qsl_sent_date);
    safe_strcpy(g_state.qsl_rcvd_status, sizeof(g_state.qsl_rcvd_status), (const char *)detail->qsl_rcvd_status);
    safe_strcpy(g_state.qsl_rcvd_date, sizeof(g_state.qsl_rcvd_date), (const char *)detail->qsl_rcvd_date);
    safe_strcpy(g_state.lotw_sent, sizeof(g_state.lotw_sent), (const char *)detail->lotw_sent);
    safe_strcpy(g_state.lotw_rcvd, sizeof(g_state.lotw_rcvd), (const char *)detail->lotw_rcvd);
    safe_strcpy(g_state.eqsl_sent, sizeof(g_state.eqsl_sent), (const char *)detail->eqsl_sent);
    safe_strcpy(g_state.eqsl_rcvd, sizeof(g_state.eqsl_rcvd), (const char *)detail->eqsl_rcvd);
    safe_strcpy(g_state.qrz_log_id, sizeof(g_state.qrz_log_id), (const char *)detail->qrz_log_id);
    safe_strcpy(g_state.qrz_book_id, sizeof(g_state.qrz_book_id), (const char *)detail->qrz_book_id);
    safe_strcpy(g_state.snapshot_station_callsign, sizeof(g_state.snapshot_station_callsign), (const char *)detail->snapshot_station_callsign);
    safe_strcpy(g_state.snapshot_operator_callsign, sizeof(g_state.snapshot_operator_callsign), (const char *)detail->snapshot_operator_callsign);
    safe_strcpy(g_state.snapshot_profile, sizeof(g_state.snapshot_profile), (const char *)detail->snapshot_profile);
    safe_strcpy(g_state.snapshot_operator_name, sizeof(g_state.snapshot_operator_name), (const char *)detail->snapshot_operator_name);
    safe_strcpy(g_state.snapshot_grid, sizeof(g_state.snapshot_grid), (const char *)detail->snapshot_grid);
    safe_strcpy(g_state.snapshot_country, sizeof(g_state.snapshot_country), (const char *)detail->snapshot_country);
    safe_strcpy(g_state.snapshot_state, sizeof(g_state.snapshot_state), (const char *)detail->snapshot_state);
    safe_strcpy(g_state.snapshot_county, sizeof(g_state.snapshot_county), (const char *)detail->snapshot_county);
    safe_strcpy(g_state.snapshot_arrl_section, sizeof(g_state.snapshot_arrl_section), (const char *)detail->snapshot_arrl_section);
    safe_strcpy(g_state.snapshot_dxcc, sizeof(g_state.snapshot_dxcc), (const char *)detail->snapshot_dxcc);
    safe_strcpy(g_state.snapshot_cq_zone, sizeof(g_state.snapshot_cq_zone), (const char *)detail->snapshot_cq_zone);
    safe_strcpy(g_state.snapshot_itu_zone, sizeof(g_state.snapshot_itu_zone), (const char *)detail->snapshot_itu_zone);
    safe_strcpy(g_state.snapshot_latitude, sizeof(g_state.snapshot_latitude), (const char *)detail->snapshot_latitude);
    safe_strcpy(g_state.snapshot_longitude, sizeof(g_state.snapshot_longitude), (const char *)detail->snapshot_longitude);
    safe_strcpy(g_state.cw_rx_wpm, sizeof(g_state.cw_rx_wpm), (const char *)detail->cw_rx_wpm);
    safe_strcpy(g_state.cw_transcript, sizeof(g_state.cw_transcript), (const char *)detail->cw_transcript);
    safe_strcpy(g_state.metadata_local_id, sizeof(g_state.metadata_local_id), local_id);
    safe_strcpy(g_state.sync_status, sizeof(g_state.sync_status), (const char *)detail->sync_status);
    safe_strcpy(g_state.created_at, sizeof(g_state.created_at), (const char *)detail->created_at);
    safe_strcpy(g_state.updated_at, sizeof(g_state.updated_at), (const char *)detail->updated_at);
    safe_strcpy(g_state.extra_fields, sizeof(g_state.extra_fields), (const char *)detail->extra_fields);

    safe_strcpy(g_state.editing_local_id, sizeof(g_state.editing_local_id), local_id);
    safe_strcpy(g_state.original_rst_sent, sizeof(g_state.original_rst_sent), g_state.rst_sent);
    safe_strcpy(g_state.original_rst_rcvd, sizeof(g_state.original_rst_rcvd), g_state.rst_rcvd);
    g_state.rst_sent_revision = 0;
    g_state.rst_rcvd_revision = 0;
    g_state.rst_sent_manual = 1;
    g_state.rst_rcvd_manual = 1;
    g_state.lookup_field_manual[FIELD_WORKED_NAME] = 1;
    g_state.lookup_field_manual[FIELD_WORKED_GRID] = 1;
    g_state.lookup_field_manual[FIELD_WORKED_COUNTRY] = 1;
    g_state.lookup_field_manual[FIELD_WORKED_CQ_ZONE] = 1;
    g_state.lookup_field_manual[FIELD_QTH] = 1;

    g_state.cursor_pos[FIELD_CALLSIGN] = (int)strlen(g_state.callsign);
    g_state.cursor_pos[FIELD_RST_SENT] = (int)strlen(g_state.rst_sent);
    g_state.cursor_pos[FIELD_RST_RCVD] = (int)strlen(g_state.rst_rcvd);
    g_state.cursor_pos[FIELD_FREQ]     = (int)strlen(g_state.freq_mhz);
    g_state.cursor_pos[FIELD_DATE]     = (int)strlen(g_state.date);
    g_state.cursor_pos[FIELD_TIME]     = (int)strlen(g_state.time_str);

    g_state.qso_list_focused = 0;
    SetFocusField(FIELD_CALLSIGN);
    SetStatus("QSO loaded for editing", 0);
    g_loaded_form = g_state;
}

static void LoadSelectedQso(void)
{
    if (g_state.qso_selected < 0 || g_state.qso_selected >= g_state.recent_count)
        return;

    RecentQso *q = &g_state.recent_qsos[g_state.qso_selected];
    if (q->local_id[0] == 0) {
        SetStatus("No QSO ID for selection", 1);
        return;
    }

    /* Temporary struct to hold detail fields regardless of path */
    QsrQsoDetail detail;
    memset(&detail, 0, sizeof(detail));
    int loaded = 0;
    char *cli_base = NULL;
    size_t cli_base_len = 0;
    ExtraMap cli_extra = {0};

    if (g_backend.mode == BACKEND_FFI) {
        if (g_state.qso_detail_loading) {
            SetStatus("QSO load already in progress", 1);
            return;
        }
        QsoDetailLoadArg *arg = (QsoDetailLoadArg *)calloc(1, sizeof(QsoDetailLoadArg));
        if (!arg) {
            SetStatus("Failed to allocate QSO load task", 1);
            return;
        }
        arg->hwnd = g_state.hwnd;
        safe_strcpy(arg->local_id, sizeof(arg->local_id), q->local_id);
        g_state.qso_detail_loading = 1;
        HANDLE h = (HANDLE)_beginthreadex(NULL, 0, QsoDetailLoadThread, arg, 0, NULL);
        if (h) {
            CloseHandle(h);
        } else {
            g_state.qso_detail_loading = 0;
            free(arg);
            SetStatus("Failed to start background QSO load", 1);
        }
        return;
    } else {
        /* CLI path */
        char cmd[256];
        safe_strcpy(cmd, sizeof(cmd), "get");
        if (!AppendArg(cmd, sizeof(cmd), "", q->local_id)) return;
        safe_strcat(cmd, sizeof(cmd), " --edit-stdout-v1");
        DWORD exit_code = 1;
        size_t length = 0;
        char *out = RunQrCommandWithInputExit(cmd, NULL, 0, &exit_code, &length);
        if (out && exit_code == 0) {
            int replace = 0;
            if (extra_frame_decode((const unsigned char *)out, length, &cli_base, &cli_base_len,
                                   &replace, &cli_extra) && replace && cli_base_len &&
                !memchr(cli_base, 0, cli_base_len)) loaded = ParseCliQso(cli_base, &detail);
        }
        free(out);
    }

    if (!loaded) {
        free(cli_base);
        extra_map_free(&cli_extra);
        SetStatus("Failed to load QSO data", 1);
        return;
    }

    ApplyLoadedQsoDetail(q->local_id, &detail);
    if (cli_base) {
        ApplyCliGridProvenance(cli_base);
        g_cli_base_qso = cli_base;
        g_cli_base_qso_len = cli_base_len;
        g_extra_map = cli_extra;
        g_extra_available = 1;
        snprintf(g_state.extra_fields, sizeof(g_state.extra_fields), "%llu fields - Enter to edit", (unsigned long long)g_extra_map.count);
    }
}

/* ── FFI integration: Delete selected QSO ──────────────────────────────── */

static unsigned __stdcall QsoDeleteThread(void *param)
{
    QsoDeleteArg *arg = (QsoDeleteArg *)param;
    QsoDeleteResult *res = (QsoDeleteResult *)calloc(1, sizeof(QsoDeleteResult));
    if (!res) { free(arg); return 0; }

    safe_strcpy(res->callsign, sizeof(res->callsign), arg->callsign);
    struct QsrClient *ffi_client = NULL;
    if (AcquireFfiClient(&ffi_client)) {
        res->ok = (g_backend.pf_delete_qso(ffi_client, arg->local_id) == 0);
    }
    if (ffi_client) {
        ReleaseFfiClient();
    }

    if (!PostMessage(arg->hwnd, WM_APP_QSO_DELETE_DONE, 0, (LPARAM)res))
        free(res);

    free(arg);
    return 0;
}

static void DeleteSelectedQso(void)
{
    if (g_state.qso_selected < 0 || g_state.qso_selected >= g_state.recent_count)
        return;

    RecentQso *q = &g_state.recent_qsos[g_state.qso_selected];
    if (q->local_id[0] == 0) {
        SetStatus("No QSO ID available for delete", 1);
        return;
    }

    int ok = 0;
    if (g_backend.mode == BACKEND_FFI) {
        if (g_state.qso_delete_in_progress) {
            SetStatus("Delete already in progress", 1);
            return;
        }
        QsoDeleteArg *arg = (QsoDeleteArg *)calloc(1, sizeof(QsoDeleteArg));
        if (!arg) {
            SetStatus("Failed to allocate delete task", 1);
            return;
        }
        arg->hwnd = g_state.hwnd;
        safe_strcpy(arg->local_id, sizeof(arg->local_id), q->local_id);
        safe_strcpy(arg->callsign, sizeof(arg->callsign), q->callsign);
        g_state.qso_delete_in_progress = 1;
        HANDLE h = (HANDLE)_beginthreadex(NULL, 0, QsoDeleteThread, arg, 0, NULL);
        if (h) {
            CloseHandle(h);
        } else {
            g_state.qso_delete_in_progress = 0;
            free(arg);
            SetStatus("Failed to start background delete", 1);
            return;
        }
        return;
    } else {
        char cmd[256];
        safe_strcpy(cmd, sizeof(cmd), "delete");
        if (!AppendArg(cmd, sizeof(cmd), "", q->local_id)) return;
        safe_strcat(cmd, sizeof(cmd), " --json");
        char *out = RunQrCommand(cmd);
        if (out) { ok = 1; free(out); }
    }

    if (ok) {
        char msg[128];
        snprintf(msg, sizeof(msg), "Deleted QSO with %s", q->callsign);
        SetStatus(msg, 0);
    } else {
        SetStatus("Failed to delete QSO", 1);
    }

    g_state.qso_selected = -1;
    g_state.confirm_delete_visible = 0;
    RefreshQsoList();
}

/* ── Drawing: Header bar ───────────────────────────────────────────────── */

static void PaintHeader(HDC hdc, RECT *rc)
{
    int cw = g_state.char_w;
    int ch = g_state.char_h;
    int header_h = ch * 3 + 4;
    int w = rc->right - rc->left;

    FillRect_Color(hdc, 0, 0, w, header_h, CLR_HEADER_BG);

    /* Left: title (top-justified with small padding) */
    SelectObject(hdc, g_state.hFontBold);
    DrawText_A(hdc, cw, 2, CLR_HEADER_FG, "QsoRipper");
    SelectObject(hdc, g_state.hFont);

    /* Center: space weather */
    if (g_state.has_weather) {
        char weather[128];
        COLORREF kclr = g_state.k_index <= 3 ? CLR_BRIGHT_GREEN :
                        g_state.k_index <= 5 ? CLR_YELLOW : CLR_RED;
        snprintf(weather, sizeof(weather),
                  "K:%.0f  SFI:%.0f  SN:%d",
                  g_state.k_index, g_state.solar_flux,
                  g_state.sunspot_number);
        int tw = (int)strlen(weather) * cw;
        int cx = (w - tw) / 2;
        /* Draw K-index colored, rest white */
        char kbuf[16];
        snprintf(kbuf, sizeof(kbuf), "K:%.0f", g_state.k_index);
        DrawText_A_BG(hdc, cx, ch, kclr, CLR_HEADER_BG, kbuf);
        int kw = (int)strlen(kbuf) * cw;
        char rest[100];
        snprintf(rest, sizeof(rest), "  SFI:%.0f  SN:%d",
                  g_state.solar_flux, g_state.sunspot_number);
        DrawText_A_BG(hdc, cx + kw, ch, CLR_HEADER_FG, CLR_HEADER_BG, rest);
    } else {
        int cx = (w - 22 * cw) / 2;
        DrawText_A_BG(hdc, cx, ch, CLR_HEADER_FG, CLR_HEADER_BG, "Loading space weather...");
    }

    /* Right: UTC clock */
    {
        SYSTEMTIME st;
        GetSystemTime(&st);
        char clk[32];
        snprintf(clk, sizeof(clk), "%02d:%02d:%02d UTC",
                  (int)st.wHour, (int)st.wMinute, (int)st.wSecond);
        int tw = (int)strlen(clk) * cw;
        DrawText_A_BG(hdc, w - tw - cw, ch, CLR_YELLOW, CLR_HEADER_BG, clk);
    }

    /* Row 2: rig status */
    {
        int ry = ch * 2;
        if (!g_state.rig_enabled) {
            DrawText_A_BG(hdc, cw, ry, CLR_HEADER_FG, CLR_HEADER_BG, "  Rig: OFF");
        } else if (g_state.rig_connected && g_state.rig_freq_display[0]) {
            char rigbuf[64];
            snprintf(rigbuf, sizeof(rigbuf), "* %s  %s",
                      g_state.rig_freq_display, g_state.rig_mode);
            DrawText_A_BG(hdc, cw, ry, CLR_BRIGHT_GREEN, CLR_HEADER_BG, rigbuf);
        } else {
            DrawText_A_BG(hdc, cw, ry, CLR_YELLOW, CLR_HEADER_BG, "? Rig: waiting...");
        }
    }
}

/* ── Drawing: Status bar ───────────────────────────────────────────────── */

static int PaintStatus(HDC hdc, int y, int w)
{
    int ch = g_state.char_h;
    int bar_h = ch + 4;

    FillRect_Color(hdc, 0, y, w, bar_h, CLR_BG);

    if (g_state.status_text[0] != 0) {
        ULONGLONG elapsed = GetTickCount64() - g_state.status_created_at;
        if (elapsed < STATUS_LIFETIME_MS) {
            COLORREF clr = g_state.status_is_error ? CLR_RED : CLR_GREEN;
            DrawText_A(hdc, g_state.char_w * 2, y + 2, clr, g_state.status_text);
        } else {
            g_state.status_text[0] = 0;
        }
    }

    return y + bar_h;
}

/* ── Drawing: Log form ─────────────────────────────────────────────────── */

static int PaintLogForm(HDC hdc, int y_start, int w)
{
    int cw = g_state.char_w;
    int ch = g_state.char_h;
    int row_h = ch + 8;
    int pad = cw * 2;
    int label_w = cw * 10;
    /* 8 content rows + border padding */
    int form_h = row_h * 8 + 10;
    int focused_form = !g_state.qso_list_focused && !g_state.search_focused;

    /* Form border */
    COLORREF border_clr = focused_form ? CLR_FORM_BORDER : CLR_DARKGRAY;
    DrawBox(hdc, 4, y_start, w - 8, form_h, border_clr);

    /* Title (small font) */
    {
        const char *title = g_state.editing_local_id[0] ? " Edit QSO " : " Log QSO ";
        COLORREF title_clr = g_state.editing_local_id[0] ? CLR_ORANGE : CLR_CYAN;
        SelectObject(hdc, g_state.hFontSmallBold);
        DrawText_A_BG(hdc, pad, y_start, title_clr, CLR_BG, title);
        SelectObject(hdc, g_state.hFont);
    }

    int y = y_start + ch + 4;

    /* Row 1: Callsign, Band, Mode */
    {
        DrawLabelWithHotkey(hdc, pad, y + 3, CLR_LABEL, "Callsign", FieldHotkey(FIELD_CALLSIGN), cw, ch);
        int fw = 14 * cw + 6, fh = ch + 4;
        DrawField(hdc, pad + label_w, y, 14,
                  g_state.callsign, g_state.cursor_pos[FIELD_CALLSIGN],
                  focused_form && g_state.focused_field == FIELD_CALLSIGN, cw, ch);
        SetRect(&g_state.field_rects[FIELD_CALLSIGN], pad + label_w, y, pad + label_w + fw, y + fh);

        int bx = pad + label_w + 14 * cw + 16;
        DrawLabelWithHotkey(hdc, bx, y + 3, CLR_LABEL, "Band", FieldHotkey(FIELD_BAND), cw, ch);
        int bfw = 8 * cw + 6;
        DrawCycleField(hdc, bx + 5 * cw, y, 8,
                       FormBand(&g_state),
                       focused_form && g_state.focused_field == FIELD_BAND, cw, ch);
        SetRect(&g_state.field_rects[FIELD_BAND], bx + 5 * cw, y, bx + 5 * cw + bfw, y + fh);

        int mx = bx + 5 * cw + 8 * cw + 16;
        DrawLabelWithHotkey(hdc, mx, y + 3, CLR_LABEL, "Mode", FieldHotkey(FIELD_MODE), cw, ch);
        DrawCycleField(hdc, mx + 5 * cw, y, 8,
                       DisplayMode(&g_state),
                       focused_form && g_state.focused_field == FIELD_MODE, cw, ch);
        SetRect(&g_state.field_rects[FIELD_MODE], mx + 5 * cw, y, mx + 5 * cw + bfw, y + fh);
    }
    y += row_h;

    /* Row 2: RST Sent, RST Rcvd */
    {
        DrawLabelWithHotkey(hdc, pad, y + 3, CLR_LABEL, "RST Sent", FieldHotkey(FIELD_RST_SENT), cw, ch);
        DrawField(hdc, pad + label_w, y, 6,
                  g_state.rst_sent, g_state.cursor_pos[FIELD_RST_SENT],
                  focused_form && g_state.focused_field == FIELD_RST_SENT, cw, ch);

        int rx = pad + label_w + 6 * cw + 16;
        DrawLabelWithHotkey(hdc, rx, y + 3, CLR_LABEL, "RST Rcvd", FieldHotkey(FIELD_RST_RCVD), cw, ch);
        DrawField(hdc, rx + 10 * cw, y, 6,
                  g_state.rst_rcvd, g_state.cursor_pos[FIELD_RST_RCVD],
                  focused_form && g_state.focused_field == FIELD_RST_RCVD, cw, ch);
    }
    y += row_h;

    /* Row 3: Comment */
    {
        int field_chars = (w - pad * 2 - label_w - 12) / cw;
        if (field_chars > 60) field_chars = 60;
        if (field_chars < 10) field_chars = 10;
        DrawLabelWithHotkey(hdc, pad, y + 3, CLR_LABEL, "Comment", FieldHotkey(FIELD_COMMENT), cw, ch);
        DrawTextField(hdc, FIELD_COMMENT, pad + label_w, y, field_chars,
                      focused_form && g_state.focused_field == FIELD_COMMENT, cw, ch);
    }
    y += row_h;

    /* Row 4: Notes */
    {
        int field_chars = (w - pad * 2 - label_w - 12) / cw;
        if (field_chars > 60) field_chars = 60;
        if (field_chars < 10) field_chars = 10;
        DrawLabelWithHotkey(hdc, pad, y + 3, CLR_LABEL, "Notes", FieldHotkey(FIELD_NOTES), cw, ch);
        DrawTextField(hdc, FIELD_NOTES, pad + label_w, y, field_chars,
                      focused_form && g_state.focused_field == FIELD_NOTES, cw, ch);
    }
    y += row_h;

    /* Row 5: Freq, Date, Time */
    {
        DrawLabelWithHotkey(hdc, pad, y + 3, CLR_LABEL, "Freq MHz", FieldHotkey(FIELD_FREQ), cw, ch);
        DrawField(hdc, pad + label_w, y, FREQ_FIELD_WIDTH_CHARS,
                  g_state.freq_mhz, g_state.cursor_pos[FIELD_FREQ],
                  focused_form && g_state.focused_field == FIELD_FREQ, cw, ch);

        int dx = pad + label_w + FREQ_FIELD_WIDTH_CHARS * cw + 16;
        DrawLabelWithHotkey(hdc, dx, y + 3, CLR_LABEL, "Date", FieldHotkey(FIELD_DATE), cw, ch);
        DrawField(hdc, dx + 5 * cw, y, 12,
                  g_state.date, g_state.cursor_pos[FIELD_DATE],
                  focused_form && g_state.focused_field == FIELD_DATE, cw, ch);

        int tx = dx + 5 * cw + 12 * cw + 16;
        DrawLabelWithHotkey(hdc, tx, y + 3, CLR_LABEL, "Time", FieldHotkey(FIELD_TIME), cw, ch);
        DrawField(hdc, tx + 5 * cw, y, 6,
                  g_state.time_str, g_state.cursor_pos[FIELD_TIME],
                  focused_form && g_state.focused_field == FIELD_TIME, cw, ch);
    }
    y += row_h;

    /* Row 6: QSO Duration */
    {
        char dur[48];
        if (g_state.qso_timer_active) {
            ULONGLONG elapsed = GetTickCount64() - g_state.qso_started_at;
            int secs = (int)(elapsed / 1000);
            int mins = secs / 60;
            secs %= 60;
            snprintf(dur, sizeof(dur), "QSO Duration: %02d:%02d", mins, secs);
            DrawText_A(hdc, pad, y + 3, CLR_GREEN, dur);
        } else if (g_state.callsign[0] != 0) {
            DrawText_A(hdc, pad, y + 3, CLR_DARKGRAY, "Press F7 to start timer");
        } else {
            int total = qso_duration_seconds(g_state.time_str, g_state.time_off);
            if (total >= 0) {
                int mins = total / 60;
                int secs = total % 60;
                snprintf(dur, sizeof(dur), "QSO Duration: %02d:%02d", mins, secs);
                DrawText_A(hdc, pad, y + 3, CLR_DARKGRAY, dur);
            } else {
                DrawText_A(hdc, pad, y + 3, CLR_DARKGRAY, "QSO Duration: ---");
            }
        }
    }
    y += row_h;

    return y_start + form_h;
}

/* ── Advanced card editor tab field definitions ─────────────────────────── */

#define ADV_TAB_COUNT 7
#define ADV_TAB_CORE 0
#define ADV_TAB_LOOKUP 1
#define ADV_TAB_QSL 2
#define ADV_TAB_CONTEST 3
#define ADV_TAB_STATION 4
#define ADV_TAB_TRANSCRIPT 5
#define ADV_TAB_METADATA 6

static const enum Field ADV_TAB_CORE_FIELDS[] = {
    FIELD_CALLSIGN, FIELD_DATE, FIELD_TIME, FIELD_TIME_OFF,
    FIELD_BAND, FIELD_MODE, FIELD_FREQ, FIELD_RST_SENT,
    FIELD_RST_RCVD, FIELD_STATION_CALLSIGN, FIELD_TX_POWER, FIELD_SUBMODE,
    FIELD_COMMENT, FIELD_NOTES
};

static const enum Field ADV_TAB_LOOKUP_FIELDS[] = {
    FIELD_WORKED_OPERATOR_CALLSIGN, FIELD_WORKED_NAME,
    FIELD_WORKED_GRID, FIELD_WORKED_COUNTRY,
    FIELD_WORKED_DXCC, FIELD_WORKED_STATE,
    FIELD_WORKED_CQ_ZONE, FIELD_WORKED_ITU_ZONE,
    FIELD_WORKED_COUNTY, FIELD_IOTA,
    FIELD_WORKED_CONTINENT, FIELD_ARRL_SECTION,
    FIELD_SKCC
};

static const enum Field ADV_TAB_QSL_FIELDS[] = {
    FIELD_QSL_SENT_STATUS, FIELD_QSL_SENT_DATE,
    FIELD_QSL_RCVD_STATUS, FIELD_QSL_RCVD_DATE,
    FIELD_LOTW_SENT, FIELD_LOTW_RCVD,
    FIELD_EQSL_SENT, FIELD_EQSL_RCVD,
    FIELD_QRZ_LOG_ID, FIELD_QRZ_BOOK_ID
};

static const enum Field ADV_TAB_CONTEST_FIELDS[] = {
    FIELD_CONTEST_ID, FIELD_SERIAL_SENT, FIELD_SERIAL_RCVD,
    FIELD_EXCHANGE_SENT, FIELD_EXCHANGE_RCVD,
    FIELD_PROP_MODE, FIELD_SAT_NAME, FIELD_SAT_MODE
};

static const enum Field ADV_TAB_STATION_FIELDS[] = {
    FIELD_SNAPSHOT_STATION_CALLSIGN, FIELD_SNAPSHOT_OPERATOR_CALLSIGN,
    FIELD_SNAPSHOT_PROFILE, FIELD_SNAPSHOT_OPERATOR_NAME,
    FIELD_SNAPSHOT_GRID, FIELD_SNAPSHOT_COUNTRY,
    FIELD_SNAPSHOT_STATE, FIELD_SNAPSHOT_COUNTY,
    FIELD_SNAPSHOT_ARRL_SECTION, FIELD_SNAPSHOT_DXCC,
    FIELD_SNAPSHOT_CQ_ZONE, FIELD_SNAPSHOT_ITU_ZONE,
    FIELD_SNAPSHOT_LATITUDE, FIELD_SNAPSHOT_LONGITUDE
};

static const enum Field ADV_TAB_TRANSCRIPT_FIELDS[] = {
    FIELD_CW_RX_WPM, FIELD_CW_TRANSCRIPT
};

static const enum Field ADV_TAB_METADATA_FIELDS[] = {
    FIELD_LOCAL_ID, FIELD_SYNC_STATUS, FIELD_CREATED_AT,
    FIELD_UPDATED_AT, FIELD_EXTRA_FIELDS
};

static const enum Field *ADV_TABS[] = {
    ADV_TAB_CORE_FIELDS, ADV_TAB_LOOKUP_FIELDS, ADV_TAB_QSL_FIELDS,
    ADV_TAB_CONTEST_FIELDS, ADV_TAB_STATION_FIELDS,
    ADV_TAB_TRANSCRIPT_FIELDS, ADV_TAB_METADATA_FIELDS
};

static const int ADV_TAB_COUNTS[] = {
    sizeof(ADV_TAB_CORE_FIELDS) / sizeof(ADV_TAB_CORE_FIELDS[0]),
    sizeof(ADV_TAB_LOOKUP_FIELDS) / sizeof(ADV_TAB_LOOKUP_FIELDS[0]),
    sizeof(ADV_TAB_QSL_FIELDS) / sizeof(ADV_TAB_QSL_FIELDS[0]),
    sizeof(ADV_TAB_CONTEST_FIELDS) / sizeof(ADV_TAB_CONTEST_FIELDS[0]),
    sizeof(ADV_TAB_STATION_FIELDS) / sizeof(ADV_TAB_STATION_FIELDS[0]),
    sizeof(ADV_TAB_TRANSCRIPT_FIELDS) / sizeof(ADV_TAB_TRANSCRIPT_FIELDS[0]),
    sizeof(ADV_TAB_METADATA_FIELDS) / sizeof(ADV_TAB_METADATA_FIELDS[0])
};

static const char *ADV_TAB_NAMES[] = {
    "Core", "Lookup", "QSL", "Contest", "Station", "Transcript", "Metadata"
};

static const char *ADV_TAB_DESCRIPTIONS[] = {
    "Identity, UTC timing, band/mode, reports, comments and notes",
    "Worked operator lookup, location, DXCC, zone and award fields",
    "QSL workflow, LoTW/eQSL status and QRZ log identifiers",
    "Contest identifiers, serial numbers, exchange text, propagation and satellite details",
    "Read-only. For new QSOs, open Settings (Ctrl+,) in the GUI.",
    "CW decode speed and transcript text",
    "Engine metadata and extra ADIF fields"
};

static const enum Field *AdvTabFields(int tab, int *count)
{
    *count = ADV_TAB_COUNTS[tab];
    return ADV_TABS[tab];
}

static int AdvTabFieldIndex(int tab, enum Field f)
{
    int i, cnt;
    const enum Field *fields = AdvTabFields(tab, &cnt);
    for (i = 0; i < cnt; i++) {
        if (fields[i] == f) return i;
    }
    return -1;
}

static int AdvTabForField(enum Field f)
{
    int t;
    for (t = 0; t < ADV_TAB_COUNT; t++) {
        if (AdvTabFieldIndex(t, f) >= 0) return t;
    }
    return -1;
}

static void ToggleAdvancedView(HWND hwnd)
{
    if (!g_state.advanced_view && g_state.qso_list_focused &&
        g_state.qso_selected >= 0 && g_state.qso_selected < g_state.recent_count) {
        g_state.advanced_view = 1;
        g_state.advanced_tab = ADV_TAB_CORE;
        g_state.qso_list_focused = 0;
        g_state.search_focused = 0;
        LoadSelectedQso();
        InvalidateRect(hwnd, NULL, FALSE);
        return;
    }

    g_state.advanced_view = !g_state.advanced_view;
    if (g_state.advanced_view) {
        int field_tab = AdvTabForField(g_state.focused_field);
        if (field_tab >= 0) {
            g_state.advanced_tab = field_tab;
        } else if (AdvTabFieldIndex(g_state.advanced_tab,
                                    g_state.focused_field) < 0) {
            int cnt;
            const enum Field *flds = AdvTabFields(g_state.advanced_tab, &cnt);
            SetFocusField(flds[0]);
        }
    } else {
        if (g_state.focused_field > FIELD_TIME)
            SetFocusField(FIELD_CALLSIGN);
    }
    g_state.qso_list_focused = 0;
    g_state.search_focused = 0;
    InvalidateRect(hwnd, NULL, FALSE);
}

static void SetAdvancedTab(int tab)
{
    int cnt;
    const enum Field *fields;
    if (tab < 0 || tab >= ADV_TAB_COUNT) return;
    g_state.advanced_tab = tab;
    fields = AdvTabFields(g_state.advanced_tab, &cnt);
    if (cnt > 0) SetFocusField(fields[0]);
}

static void CycleAdvancedTab(int delta)
{
    SetAdvancedTab((g_state.advanced_tab + ADV_TAB_COUNT + delta) % ADV_TAB_COUNT);
}

#ifdef QSORIPPER_WIN32_TESTING
int qsr_test_advanced_tab_for_field(enum Field f)
{
    return AdvTabForField(f);
}

const char *qsr_test_advanced_tab_name(int tab)
{
    if (tab < 0 || tab >= ADV_TAB_COUNT) return NULL;
    return ADV_TAB_NAMES[tab];
}

int qsr_test_advanced_tab_field_count(int tab)
{
    if (tab < 0 || tab >= ADV_TAB_COUNT) return 0;
    return ADV_TAB_COUNTS[tab];
}

const char *qsr_test_advanced_field_label(enum Field f)
{
    if (f < 0 || f >= FIELD_COUNT) return NULL;
    return AdvancedFieldLabel(f);
}

int qsr_test_get_advanced_tab(void)
{
    return g_state.advanced_tab;
}

void qsr_test_set_advanced_tab(int tab)
{
    SetAdvancedTab(tab);
}

void qsr_test_cycle_advanced_tab(int delta)
{
    CycleAdvancedTab(delta);
}

int qsr_test_advanced_view_enabled(void)
{
    return g_state.advanced_view;
}

void qsr_test_set_qso_list_focused(int focused)
{
    g_state.qso_list_focused = focused ? 1 : 0;
}

void qsr_test_toggle_advanced_view(void)
{
    ToggleAdvancedView(g_state.hwnd);
}
#endif

static int CountAdvancedRows(const enum Field *fields, int count)
{
    int rows = 0;
    int i;
    for (i = 0; i < count; ) {
        if (fields[i] == FIELD_COMMENT || fields[i] == FIELD_NOTES ||
            fields[i] == FIELD_CW_TRANSCRIPT || fields[i] == FIELD_EXTRA_FIELDS) {
            rows++; i++;
        } else {
            rows++; i++;
            if (i < count && fields[i] != FIELD_COMMENT &&
                fields[i] != FIELD_NOTES && fields[i] != FIELD_CW_TRANSCRIPT &&
                fields[i] != FIELD_EXTRA_FIELDS) {
                i++; /* paired into same row */
            }
        }
    }
    return rows;
}

static int AdvancedFormHeight(void)
{
    int cnt;
    const enum Field *fields = AdvTabFields(g_state.advanced_tab, &cnt);
    int rows = CountAdvancedRows(fields, cnt);
    int ch = g_state.char_h;
    int row_h = ch + 8;

    if (g_state.advanced_tab == ADV_TAB_LOOKUP && rows < 10) rows = 10;
    if (cnt == 0 && rows < 3) rows = 3;

    return ch * 3 + row_h * (rows + 3) + 42;
}

static void DrawCardPanel(HDC hdc, int x, int y, int w, int h,
                          const char *title, const char *subtitle,
                          COLORREF border, int cw, int ch)
{
    FillRect_Color(hdc, x, y, w, h, CLR_BG);
    DrawBox(hdc, x, y, w, h, border);
    SelectObject(hdc, g_state.hFontSmallBold);
    DrawText_A_BG(hdc, x + cw, y, border, CLR_BG, title);
    SelectObject(hdc, g_state.hFont);
    if (subtitle && subtitle[0])
        DrawText_A(hdc, x + cw, y + ch + 6, CLR_GRAY, subtitle);
}

static void DrawTextField(HDC hdc, enum Field field, int x, int y, int width_chars,
                          int focused, int cw, int ch)
{
    const char *value = FieldBuffer(field);
    if (!FieldIsEngineManaged(field) && !NeedsFullEditor(field)) {
        DrawField(hdc, x, y, width_chars, value, g_state.cursor_pos[field], focused, cw, ch);
        return;
    }

    int w = width_chars * cw + 6;
    int h = ch + 4;
    FillRect_Color(hdc, x, y, w, h, CLR_BG);
    DrawBox(hdc, x, y, w, h, focused ? CLR_HIGHLIGHT : CLR_FORM_BORDER);
    RECT area = { x + 3, y + 2, x + w - 3, y + h - 2 };
    int cursor = focused && !g_state.field_all_selected ? g_state.cursor_pos[field] : -1;
    DrawFieldValue(hdc, area, value, CLR_TEXT, cursor, 0, 0);
}

static void DrawAdvancedEditorField(HDC hdc, enum Field f, int x, int y,
                                    int label_w, int field_chars,
                                    int focused_form, int cw, int ch)
{
    int field_x = x + label_w;
    int box_w = field_chars * cw + 6;
    int box_h = ch + 4;

    int stored = FieldIsEngineManaged(f) || NeedsFullEditor(f);
    DrawLabelWithHotkey(hdc, x, y + 3, stored ? CLR_GRAY : CLR_LABEL, AdvancedFieldLabel(f),
                        FieldHotkey(f), cw, ch);
    if (f == FIELD_BAND) {
        DrawCycleField(hdc, field_x, y, field_chars, FormBand(&g_state),
                       focused_form && g_state.focused_field == f, cw, ch);
    } else if (f == FIELD_MODE) {
        DrawCycleField(hdc, field_x, y, field_chars, DisplayMode(&g_state),
                       focused_form && g_state.focused_field == f, cw, ch);
    } else {
        DrawTextField(hdc, f, field_x, y, field_chars, focused_form && g_state.focused_field == f, cw, ch);
    }

    SetRect(&g_state.field_rects[f], field_x, y, field_x + box_w, y + box_h);
}

#ifdef QSORIPPER_WIN32_TESTING
void qsr_test_paint_advanced_field(HDC dc, enum Field field, int focused)
{
    g_state.focused_field = field;
    DrawAdvancedEditorField(dc, field, 0, 0, 160, 16, focused, 8, 20);
}
#endif

/* ── Drawing: Advanced card editor ─────────────────────────────────────── */

static int PaintAdvancedForm(HDC hdc, int y_start, int w)
{
    int cw = g_state.char_w;
    int ch = g_state.char_h;
    int row_h = ch + 8;
    int pad = cw * 2;
    int label_w = cw * 16;
    int focused_form = !g_state.qso_list_focused && !g_state.search_focused;
    int tab = g_state.advanced_tab;
    int field_count, form_h, y, i, t;
    const enum Field *fields;
    COLORREF border_clr;

    fields = AdvTabFields(tab, &field_count);
    form_h = AdvancedFormHeight();

    border_clr = focused_form ? CLR_MAGENTA : CLR_DARKGRAY;
    DrawBox(hdc, 4, y_start, w - 8, form_h, border_clr);

    /* Title (small font) */
    {
        char title[64];
        const char *pfx = g_state.editing_local_id[0] ? "Edit" : "Advanced";
        snprintf(title, sizeof(title), " %s QSO Card - %s ", pfx, ADV_TAB_NAMES[tab]);
        SelectObject(hdc, g_state.hFontSmallBold);
        DrawText_A_BG(hdc, pad, y_start, CLR_MAGENTA, CLR_BG, title);
        SelectObject(hdc, g_state.hFont);
    }

    DrawText_A(hdc, pad, y_start + ch + 2, CLR_DARKGRAY,
               "F5/F6 pages - Alt+1..7 jumps - F10 saves - Esc closes card");

    y = y_start + ch * 2 + 8;

    /* Tab bar */
    {
        int tx = pad;
        for (t = 0; t < ADV_TAB_COUNT; t++) {
            char tab_label[32];
            COLORREF bg = (t == tab) ? CLR_CYAN : CLR_DARKGRAY;
            COLORREF fg = (t == tab) ? CLR_BG : CLR_WHITE;
            int tw;
            snprintf(tab_label, sizeof(tab_label), " %d %s ", t + 1, ADV_TAB_NAMES[t]);
            DrawChip(hdc, tx, y, bg, fg, tab_label, cw, ch);
            tw = (int)strlen(tab_label) * cw + 8;
            SetRect(&g_state.advanced_tab_rects[t], tx, y, tx + tw, y + ch + 2);
            tx += tw + 10;
        }
    }
    y += row_h;

    /* Compact desktop card surface: one grouped panel per logical page. */
    {
        int card_x = pad;
        int card_y = y;
        int card_w = w - pad * 2;
        int card_h = form_h - (card_y - y_start) - row_h;
        int col_w = (card_w - cw * 4) / 2;
        int field_w = (col_w - label_w - 8) / cw;
        const char *card_title = ADV_TAB_NAMES[tab];
        const char *card_subtitle = ADV_TAB_DESCRIPTIONS[tab];

        if (field_w > 30) field_w = 30;
        if (field_w < 8) field_w = 8;

        DrawCardPanel(hdc, card_x, card_y, card_w, card_h,
                      card_title, card_subtitle, CLR_FORM_BORDER, cw, ch);
        y = card_y + ch * 2 + 10;

        for (i = 0; i < field_count; ) {
            enum Field f1 = fields[i];
            int full_w = (f1 == FIELD_COMMENT || f1 == FIELD_NOTES ||
                          f1 == FIELD_CW_TRANSCRIPT || f1 == FIELD_EXTRA_FIELDS);
            int left_x = card_x + cw * 2;

            DrawAdvancedEditorField(hdc, f1, left_x, y, label_w,
                                    full_w ? ((card_w - cw * 4 - label_w - 8) / cw)
                                           : field_w,
                                    focused_form, cw, ch);
            i++;

            /* Second field in same row (if first wasn't full-width) */
            if (!full_w && i < field_count) {
                enum Field f2 = fields[i];
                if (f2 != FIELD_COMMENT && f2 != FIELD_NOTES &&
                    f2 != FIELD_CW_TRANSCRIPT && f2 != FIELD_EXTRA_FIELDS) {
                    int col2_x = card_x + cw * 2 + col_w + cw * 4;
                    DrawAdvancedEditorField(hdc, f2, col2_x, y, label_w,
                                            field_w, focused_form, cw, ch);
                    i++;
                }
            }

            y += row_h;
        }

        if (tab == ADV_TAB_LOOKUP) {
            int summary_y = y + 4;
            int summary_h = ch * 4 + 12;
            char line[192];
            DrawBox(hdc, card_x + cw * 2, summary_y, card_w - cw * 4,
                    summary_h, CLR_DARKGRAY);
            SelectObject(hdc, g_state.hFontSmallBold);
            DrawText_A(hdc, card_x + cw * 3, summary_y + 4,
                       CLR_TEXT, "Lookup Summary");
            SelectObject(hdc, g_state.hFont);
            snprintf(line, sizeof(line), "%s", g_state.worked_name);
            DrawText_A(hdc, card_x + cw * 3, summary_y + ch + 6,
                       CLR_TEXT, line);
            snprintf(line, sizeof(line), "%s", g_state.worked_country);
            DrawText_A(hdc, card_x + cw * 3, summary_y + ch * 2 + 8,
                       CLR_GRAY, line);
            snprintf(line, sizeof(line), "%s%s", g_state.worked_grid,
                     ImportedGridIsUnverified() ? " (unverified)" : "");
            DrawText_A(hdc, card_x + cw * 3, summary_y + ch * 3 + 10,
                       CLR_GRAY, line);
        }

    }

    return y_start + form_h;
}

/* ── Drawing: Lookup panel─────────────────────────────────────────────── */

static int PaintLookup(HDC hdc, int y_start, int w)
{
    int cw = g_state.med_cw;
    int ch = g_state.med_ch;
    int panel_h = ch * 5 + 8;
    int pad = g_state.char_w * 2;

    DrawBox(hdc, 4, y_start, w - 8, panel_h, CLR_CYAN);
    SelectObject(hdc, g_state.hFontSmallBold);
    DrawText_A_BG(hdc, pad, y_start, CLR_CYAN, CLR_BG, " Callsign Lookup ");
    SelectObject(hdc, g_state.hFontMed);

    int y = y_start + ch + 4;

    if (g_state.has_lookup) {
        char line[128];

        SelectObject(hdc, g_state.hFontMedBold);
        DrawText_A(hdc, pad + cw, y, CLR_TEXT, g_state.lookup_name);
        SelectObject(hdc, g_state.hFontMed);
        y += ch + 2;

        snprintf(line, sizeof(line), "QTH: %s", g_state.lookup_qth);
        DrawText_A(hdc, pad + cw, y, CLR_GRAY, line);

        if (g_state.lookup_grid[0]) {
            int gx = pad + cw + (int)(strlen(line) + 2) * cw;
            snprintf(line, sizeof(line), "Grid: %s", g_state.lookup_grid);
            DrawText_A(hdc, gx, y, CLR_GRAY, line);
        }
        y += ch + 2;

        snprintf(line, sizeof(line), "Country: %s   CQ Zone: %d",
                  g_state.lookup_country, g_state.lookup_cq_zone);
        DrawText_A(hdc, pad + cw, y, CLR_GRAY, line);
    } else if (g_state.lookup_in_progress) {
        static const char *dots[] = { ".", "..", "..." };
        int frame = (int)(GetTickCount64() / 400) % 3;
        char line[64];
        snprintf(line, sizeof(line), "Looking up%s", dots[frame]);
        DrawText_A(hdc, pad + cw, y + ch, CLR_CYAN, line);
    } else if (g_state.lookup_not_found) {
        DrawText_A(hdc, pad + cw, y + ch, CLR_ORANGE, "Callsign not found");
    } else if (g_state.lookup_error[0]) {
        DrawText_A(hdc, pad + cw, y + ch, CLR_RED, g_state.lookup_error);
    } else {
        DrawText_A(hdc, pad + cw, y + ch, CLR_DARKGRAY, "");
    }

    SelectObject(hdc, g_state.hFont);
    return y_start + panel_h + 2;
}

/* ── Drawing: QSOs table ─────────────────────────────────────────────────── */

static int PaintRecentQsos(HDC hdc, int y_start, int w, int bottom)
{
    int cw = g_state.char_w;
    int ch = g_state.char_h;
    int lcw = g_state.med_cw;
    int lch = g_state.med_ch;
    int pad = cw * 2;
    int list_row_h = lch + 3;
    int panel_h = bottom - y_start - list_row_h - 4;
    if (panel_h < list_row_h * 3) panel_h = list_row_h * 3;

    /* Store layout metrics for click and double-click detection */
    g_state.qso_list_y = y_start;
    g_state.qso_list_row_h = list_row_h;

    /* Border color depends on focus state */
    COLORREF border_clr = CLR_CYAN;
    if (g_state.search_focused)
        border_clr = CLR_MAGENTA;
    else if (g_state.qso_list_focused)
        border_clr = CLR_GREEN;

    DrawBox(hdc, 4, y_start, w - 8, panel_h, border_clr);

    /* Title with total count (small font) */
    {
        char title[64];
        if (g_state.qso_loading)
            snprintf(title, sizeof(title), " QSOs (loading...) ");
        else if (g_state.search_focused)
            snprintf(title, sizeof(title), " Search QSOs (%d) ", g_state.recent_count);
        else if (g_state.qso_list_focused)
            snprintf(title, sizeof(title), " QSOs (%d) (focused) ", g_state.recent_count);
        else
            snprintf(title, sizeof(title), " QSOs (%d) ", g_state.recent_count);
        SelectObject(hdc, g_state.hFontSmallBold);
        DrawText_A_BG(hdc, pad, y_start, border_clr, CLR_BG, title);
        SelectObject(hdc, g_state.hFont);
    }

    int y = y_start + ch + 4;

    /* Search bar (if search focused) — uses main font */
    if (g_state.search_focused) {
        DrawText_A(hdc, pad + cw, y + 1, CLR_CYAN, "Search:");
        DrawField(hdc, pad + cw + 8 * cw, y, 30,
                  g_state.search_text, g_state.search_cursor, 1, cw, ch);
        y += (ch + 4) + 2;
    }

    /* Switch to medium font for table header and rows */
    SelectObject(hdc, g_state.hFontMedBold);

    /* Table header */
    {
        char hdr[256];
        snprintf(hdr, sizeof(hdr),
                  "%-19s %-10s %-5s %-5s %-4s %-4s %-16s %-6s",
                  "UTC", "Callsign", "Band", "Mode",
                  "Sent", "Rcvd", "Country", "Grid");
        DrawText_A(hdc, pad + lcw, y + 1, CLR_HIGHLIGHT, hdr);
        SelectObject(hdc, g_state.hFontMed);
        y += list_row_h;
        DrawHLine(hdc, pad, w - pad, y, CLR_DARKGRAY);
        y += 2;
    }

    /* Store first-row y for hit-testing */
    int rows_start_y = y;
    (void)rows_start_y;

    /* Rows */
    int max_rows = (y_start + panel_h - y) / list_row_h;
    if (max_rows < 1) max_rows = 1;
    g_state.qso_page_size = max_rows;

    /* Adjust scroll to keep selection visible */
    if (g_state.qso_selected >= 0) {
        if (g_state.qso_selected < g_state.qso_scroll)
            g_state.qso_scroll = g_state.qso_selected;
        if (g_state.qso_selected >= g_state.qso_scroll + max_rows)
            g_state.qso_scroll = g_state.qso_selected - max_rows + 1;
    }
    if (g_state.qso_scroll < 0) g_state.qso_scroll = 0;

    for (int i = 0; i < max_rows && (g_state.qso_scroll + i) < g_state.recent_count; i++) {
        int idx = g_state.qso_scroll + i;
        RecentQso *q = &g_state.recent_qsos[idx];

        /* Filter by search text */
        if (g_state.search_text[0]) {
            char upper_call[16], upper_search[64];
            int j;
            for (j = 0; q->callsign[j]; j++)
                upper_call[j] = (char)toupper((unsigned char)q->callsign[j]);
            upper_call[j] = 0;
            for (j = 0; g_state.search_text[j]; j++)
                upper_search[j] = (char)toupper((unsigned char)g_state.search_text[j]);
            upper_search[j] = 0;
            if (!strstr(upper_call, upper_search) &&
                !strstr(q->country, g_state.search_text))
                continue;
        }

        int selected = (idx == g_state.qso_selected) && g_state.qso_list_focused;

        char row[256];
        snprintf(row, sizeof(row),
                  "%-19s %-10s %-5s %-5s %-4s %-4s %-16s %-6s",
                  q->utc, q->callsign, q->band, q->mode,
                  q->rst_sent, q->rst_rcvd, q->country, q->grid);

        if (selected) {
            FillRect_Color(hdc, pad, y, w - pad * 2, list_row_h, CLR_HIGHLIGHT);
            DrawText_A_BG(hdc, pad + lcw, y + 2, CLR_HILITE_FG, CLR_HIGHLIGHT, row);
        } else {
            char utc_part[sizeof(q->utc) + 1];
            snprintf(utc_part, sizeof(utc_part), "%-19s ", q->utc);
            DrawText_A(hdc, pad + lcw, y + 2, CLR_TEXT, utc_part);

            int call_x = pad + lcw + 20 * lcw;
            char call_part[sizeof(q->callsign) + 1];
            snprintf(call_part, sizeof(call_part), "%-10s ", q->callsign);
            SelectObject(hdc, g_state.hFontMedBold);
            DrawText_A(hdc, call_x, y + 2, CLR_HIGHLIGHT, call_part);
            SelectObject(hdc, g_state.hFontMed);

            int rest_x = call_x + 11 * lcw;
            char rest_part[128];
            snprintf(rest_part, sizeof(rest_part),
                      "%-5s %-5s %-4s %-4s %-16s %-6s",
                      q->band, q->mode, q->rst_sent, q->rst_rcvd,
                      q->country, q->grid);
            DrawText_A(hdc, rest_x, y + 2, CLR_TEXT, rest_part);
        }

        y += list_row_h;
    }

    /* Restore main font */
    SelectObject(hdc, g_state.hFont);

    if (g_state.recent_count == 0 && !g_state.qso_loading) {
        DrawText_A(hdc, pad + cw, y + 2, CLR_DARKGRAY, "No QSOs logged yet");
    }

    return y_start + panel_h;
}

/* ── Drawing: Footer ───────────────────────────────────────────────────── */

static const char *SaveShortcut(void)
{
    return g_state.editing_local_id[0] ? "F10 Update" : "F10 Log";
}

#ifdef QSORIPPER_WIN32_TESTING
const char *qsr_test_save_shortcut(void) { return SaveShortcut(); }
#endif

static void PaintFooter(HDC hdc, int y, int w)
{
    int cw = g_state.list_cw;
    int ch = g_state.list_ch;
    int bar_h = ch + 4;

    FillRect_Color(hdc, 0, y, w, bar_h, CLR_BG);
    DrawHLine(hdc, 0, w, y, CLR_CYAN);

    SelectObject(hdc, g_state.hFontSmall);
    int x = cw;
    y += 2;

    const char *shortcuts[] = {
        "Ctrl+Q Quit", "F1 Help", "F2 Advanced", SaveShortcut(), "Tab Next",
        "F3 List", "F4 Search", "F7 Timer", "F8 Rig", NULL
    };
    for (int i = 0; shortcuts[i]; i++) {
        DrawChip(hdc, x, y, CLR_FOOTER_BG, CLR_FOOTER_FG, shortcuts[i], cw, ch);
        x += (int)strlen(shortcuts[i]) * cw + 10;
        if (x > w - 10 * cw) break;
    }
    SelectObject(hdc, g_state.hFont);
}

/* ── Drawing: Help overlay ─────────────────────────────────────────────── */

static void PaintHelp(HDC hdc, int w, int h)
{
    int cw = g_state.char_w;
    int ch = g_state.char_h;

    int ow = cw * 52;
    int oh = ch * 27;
    int ox = (w - ow) / 2;
    int oy = (h - oh) / 2;

    int header_h = ch * 3;

    /* Body */
    FillRect_Color(hdc, ox, oy + header_h, ow, oh - header_h, CLR_BG);

    /* Navy header band */
    FillRect_Color(hdc, ox, oy, ow, header_h, CLR_HEADER_BG);
    DrawBox(hdc, ox, oy, ow, oh, CLR_HEADER_BG);

    SelectObject(hdc, g_state.hFontBold);
    DrawText_A(hdc, ox + cw * 2, oy + ch, CLR_HEADER_FG, "QsoRipper Help");
    SelectObject(hdc, g_state.hFont);

    /* Divider between header and body */
    DrawHLine(hdc, ox, ox + ow, oy + header_h, CLR_CYAN);

    /* Outer border */
    DrawBox(hdc, ox, oy, ow, oh, CLR_CYAN);

    int y = oy + header_h + ch / 2;
    const char *lines[] = {
        "Ctrl+Q          Quit application",
        "F1              Toggle this help",
        "F2              Toggle advanced view",
        "F3              Toggle QSO list focus",
        "F4              Toggle search",
        "F7              Start QSO timer",
        "F8              Toggle rig control",
        "F5 / F6         Advanced page next/previous",
        "Alt+1..7        Advanced page direct",
        "F10 / Alt+Enter Log QSO (or update)",
        "Tab / Shift+Tab Navigate fields",
        "Left / Right    Cycle Band/Mode",
        "Esc             Clear form / exit focus",
        "Backspace       Delete character",
        "Alt+C/B/M/S/R   Jump to field",
        "Alt+O/N/Z/D/T   Jump to field",
        "Up / Down       Navigate QSO list",
        "Enter           Load selected QSO",
        "D / Delete      Move QSO to trash",
        "Use the CLI to restore before purge",
        "  list --deleted --show-id",
        "  restore <local-id>  (cancels pending delete)",
        "      Press F1 or Esc to close",
        NULL
    };
    for (int i = 0; lines[i]; i++) {
        DrawText_A(hdc, ox + cw * 2, y, CLR_TEXT, lines[i]);
        y += ch;
    }
}

/* ── Drawing: Delete confirmation dialog ───────────────────────────────── */

static void PaintConfirmDelete(HDC hdc, int w, int h)
{
    int cw = g_state.char_w;
    int ch = g_state.char_h;

    int ow = cw * 40;
    int oh = ch * 8;
    int ox = (w - ow) / 2;
    int oy = (h - oh) / 2;

    FillRect_Color(hdc, ox, oy, ow, oh, RGB(40, 0, 0));
    DrawBox(hdc, ox, oy, ow, oh, CLR_RED);

    SelectObject(hdc, g_state.hFontBold);
    DrawText_A(hdc, ox + cw * 2, oy + ch, CLR_RED, "Delete QSO?");
    SelectObject(hdc, g_state.hFont);

    if (g_state.qso_selected >= 0 && g_state.qso_selected < g_state.recent_count) {
        char msg[128];
        snprintf(msg, sizeof(msg), "Delete QSO with %s?",
                  g_state.recent_qsos[g_state.qso_selected].callsign);
        DrawText_A(hdc, ox + cw * 2, oy + ch * 3, CLR_WHITE, msg);
    }

    DrawText_A(hdc, ox + cw * 2, oy + ch * 5, CLR_HEADER_FG,
               "Y = confirm   N/Esc = cancel");
}

/* ── Main paint routine (double-buffered) ──────────────────────────────── */

static void PaintAll(HWND hwnd, HDC hdc_screen, RECT *rc)
{
    int w = rc->right - rc->left;
    int h = rc->bottom - rc->top;
    int ch = g_state.char_h;

    /* Create back buffer */
    HDC hdc = CreateCompatibleDC(hdc_screen);
    HBITMAP hbm = CreateCompatibleBitmap(hdc_screen, w, h);
    HBITMAP oldBm = (HBITMAP)SelectObject(hdc, hbm);
    HFONT oldFont = (HFONT)SelectObject(hdc, g_state.hFont);

    /* Clear background */
    FillRect_Color(hdc, 0, 0, w, h, CLR_BG);

    int y = 0;

    /* Header (3 rows) */
    PaintHeader(hdc, rc);
    y = ch * 3 + 4;

    /* Status bar */
    y = PaintStatus(hdc, y, w);

    /* Log form */
    if (g_state.advanced_view)
        y = PaintAdvancedForm(hdc, y, w);
    else
        y = PaintLogForm(hdc, y, w);
    y += 2;

    /* Lookup panel */
    y = PaintLookup(hdc, y, w);
    y += 2;

    /* Footer position (small font height) */
    int footer_y = h - g_state.list_ch - 6;

    /* Recent QSOs (fill between lookup and footer) */
    PaintRecentQsos(hdc, y, w, footer_y);

    /* Footer */
    PaintFooter(hdc, footer_y, w);

    /* Overlays */
    if (g_state.help_visible) {
        PaintHelp(hdc, w, h);
    }
    if (g_state.confirm_delete_visible) {
        PaintConfirmDelete(hdc, w, h);
    }

    /* Blit to screen */
    BitBlt(hdc_screen, 0, 0, w, h, hdc, 0, 0, SRCCOPY);

    SelectObject(hdc, oldFont);
    SelectObject(hdc, oldBm);
    DeleteObject(hbm);
    DeleteDC(hdc);

    (void)hwnd;
}

/* ── Keyboard: field editing ───────────────────────────────────────────── */

static int FieldIsEngineManaged(enum Field f)
{
    return f == FIELD_STATION_CALLSIGN ||
        (f >= FIELD_SNAPSHOT_STATION_CALLSIGN && f <= FIELD_SNAPSHOT_LONGITUDE) ||
        f == FIELD_LOTW_SENT || f == FIELD_LOTW_RCVD ||
        f == FIELD_QRZ_LOG_ID || f == FIELD_QRZ_BOOK_ID ||
        f == FIELD_LOCAL_ID || f == FIELD_SYNC_STATUS ||
        f == FIELD_CREATED_AT || f == FIELD_UPDATED_AT;
}

static int CanEditField(enum Field f)
{
    if (FieldIsEngineManaged(f)) {
        SetStatus("This field is managed by the engine", 1);
        return 0;
    }
    if (NeedsFullEditor(f)) {
        SetStatus("Read-only preview. Use the GUI to edit long or multiline text.", 1);
        return 0;
    }
    return 1;
}

static void InsertChar(enum Field f, char c)
{
    if (!CanEditField(f)) return;
    g_state.lookup_field_manual[f] = 1;
    if (f == FIELD_RST_SENT) g_state.rst_sent_manual = 1;
    if (f == FIELD_RST_RCVD) g_state.rst_rcvd_manual = 1;
    int starting_callsign =
        f == FIELD_CALLSIGN &&
        (g_state.callsign[0] == '\0' || g_state.field_all_selected);
    if (f == FIELD_DATE || f == FIELD_TIME) {
        g_state.timestamp_automatic = 0;
    }
    if (starting_callsign &&
        g_state.timestamp_automatic &&
        !g_state.qso_timer_active &&
        g_state.editing_local_id[0] == '\0') {
        SetCurrentDateTime();
    }

    if (g_state.field_all_selected) {
        char *clrbuf = FieldBuffer(f);
        if (clrbuf) clrbuf[0] = '\0';
        g_state.cursor_pos[f] = 0;
        g_state.field_all_selected = 0;
    }

    char *buf = FieldBuffer(f);
    if (!buf) return;
    int maxlen = FieldMaxLen(f);
    int len = (int)strlen(buf);
    if (len >= maxlen - 1) {
        if (f == FIELD_RST_SENT || f == FIELD_RST_RCVD)
            SetStatus("Report is limited to 7 characters", 1);
        return;
    }

    if (f == FIELD_RST_SENT) g_state.rst_sent_revision++;
    if (f == FIELD_RST_RCVD) g_state.rst_rcvd_revision++;

    int pos = g_state.cursor_pos[f];
    if (pos > len) pos = len;

    /* Shift right */
    memmove(buf + pos + 1, buf + pos, (size_t)(len - pos + 1));
    buf[pos] = c;
    g_state.cursor_pos[f] = pos + 1;

    /* Auto-uppercase callsign */
    if (f == FIELD_CALLSIGN) {
        for (int i = 0; buf[i]; i++)
            buf[i] = (char)toupper((unsigned char)buf[i]);
    }
}

static void DeleteChar(enum Field f)
{
    if (!CanEditField(f)) return;
    g_state.lookup_field_manual[f] = 1;
    if (f == FIELD_RST_SENT) g_state.rst_sent_manual = 1;
    if (f == FIELD_RST_RCVD) g_state.rst_rcvd_manual = 1;
    if (g_state.field_all_selected) {
        if (f == FIELD_RST_SENT) g_state.rst_sent_revision++;
        if (f == FIELD_RST_RCVD) g_state.rst_rcvd_revision++;
        if (f == FIELD_DATE || f == FIELD_TIME) {
            g_state.timestamp_automatic = 0;
        }
        char *clrbuf = FieldBuffer(f);
        if (clrbuf) clrbuf[0] = '\0';
        g_state.cursor_pos[f] = 0;
        g_state.field_all_selected = 0;
        return;
    }

    char *buf = FieldBuffer(f);
    if (!buf) return;
    int pos = g_state.cursor_pos[f];
    if (pos <= 0) return;
    if (f == FIELD_RST_SENT) g_state.rst_sent_revision++;
    if (f == FIELD_RST_RCVD) g_state.rst_rcvd_revision++;
    if (f == FIELD_DATE || f == FIELD_TIME) {
        g_state.timestamp_automatic = 0;
    }
    int len = (int)strlen(buf);
    memmove(buf + pos - 1, buf + pos, (size_t)(len - pos + 1));
    g_state.cursor_pos[f] = pos - 1;
}

/* ── Keyboard: Band/Mode type-select ───────────────────────────────────── */

static void TypeSelectBand(char c)
{
    c = (char)toupper((unsigned char)c);
    /* Find next band starting with this char after current */
    for (int attempt = 0; attempt < NUM_BANDS; attempt++) {
        int idx = (g_state.band_idx + 1 + attempt) % NUM_BANDS;
        if (toupper((unsigned char)BANDS[idx][0]) == c) {
            g_state.band_idx = idx;
            g_state.band_requires_selection = 0;
            { char _tmp[32]; snprintf(_tmp, sizeof(_tmp), "%.6f", BAND_DEFAULT_FREQS[idx]); freq_to_radio_style(_tmp, g_state.freq_mhz, sizeof(g_state.freq_mhz)); }
            g_state.cursor_pos[FIELD_FREQ] = (int)strlen(g_state.freq_mhz);
            return;
        }
    }
}

static void TypeSelectMode(char c)
{
    c = (char)toupper((unsigned char)c);
    for (int attempt = 0; attempt < NUM_MODES; attempt++) {
        int idx = (g_state.mode_idx + 1 + attempt) % NUM_MODES;
        if (toupper((unsigned char)MODES[idx][0]) == c) {
            if (idx == g_state.mode_idx && !g_state.mode_requires_selection) return;
            g_state.mode_idx = idx;
            g_state.mode_requires_selection = 0;
            ApplyModeDefaults();
            return;
        }
    }
}

/* ── Keyboard: main handler ────────────────────────────────────────────── */

static void OnKeyDown(HWND hwnd, WPARAM vk, LPARAM lp)
{
    int alt_down = (GetKeyState(VK_MENU) & 0x8000) != 0;
    int ctrl_down = (GetKeyState(VK_CONTROL) & 0x8000) != 0;
    int shift_down = (GetKeyState(VK_SHIFT) & 0x8000) != 0;

    (void)lp;

    /* ── Confirm delete dialog ───────────────────────────────────── */
    if (g_state.confirm_delete_visible) {
        if (vk == 'Y') {
            DeleteSelectedQso();
        } else {
            g_state.confirm_delete_visible = 0;
        }
        InvalidateRect(hwnd, NULL, FALSE);
        return;
    }

    /* ── Help overlay ────────────────────────────────────────────── */
    if (g_state.help_visible) {
        if (vk == VK_F1 || vk == VK_ESCAPE) {
            g_state.help_visible = 0;
            InvalidateRect(hwnd, NULL, FALSE);
        }
        return;
    }

    /* ── Global shortcuts ────────────────────────────────────────── */

    /* Ctrl+Q: quit */
    if (ctrl_down && vk == 'Q') {
        PostQuitMessage(0);
        return;
    }

    if (ctrl_down && vk == 'R' && g_pending_conflict) {
        ReviewPendingConflict(hwnd);
        return;
    }

    /* F1: help */
    if (vk == VK_F1) {
        g_state.help_visible = !g_state.help_visible;
        InvalidateRect(hwnd, NULL, FALSE);
        return;
    }

    /* F2: toggle advanced view */
    if (vk == VK_F2) {
        ToggleAdvancedView(hwnd);
        return;
    }

    /* F5: next advanced tab */
    if (vk == VK_F5 && g_state.advanced_view) {
        CycleAdvancedTab(1);
        InvalidateRect(hwnd, NULL, FALSE);
        return;
    }

    /* F6: previous advanced tab */
    if (vk == VK_F6 && g_state.advanced_view) {
        CycleAdvancedTab(-1);
        InvalidateRect(hwnd, NULL, FALSE);
        return;
    }

    if (ctrl_down && vk == VK_TAB && g_state.advanced_view) {
        CycleAdvancedTab(shift_down ? -1 : 1);
        InvalidateRect(hwnd, NULL, FALSE);
        return;
    }

    /* F3: toggle QSO list focus */
    if (vk == VK_F3) {
        g_state.search_focused = 0;
        g_state.qso_list_focused = !g_state.qso_list_focused;
        if (g_state.qso_list_focused && g_state.qso_selected < 0 &&
            g_state.recent_count > 0) {
            g_state.qso_selected = 0;
        }
        InvalidateRect(hwnd, NULL, FALSE);
        return;
    }

    /* F4: toggle search */
    if (vk == VK_F4) {
        g_state.search_focused = !g_state.search_focused;
        if (g_state.search_focused) {
            g_state.qso_list_focused = 1;
        }
        InvalidateRect(hwnd, NULL, FALSE);
        return;
    }

    /* F7: start QSO timer and update Time field to now */
    if (vk == VK_F7) {
        g_state.qso_timer_active = 1;
        g_state.qso_started_at = GetTickCount64();
        SetCurrentDateTime();
        g_state.timestamp_automatic = 0;
        InvalidateRect(hwnd, NULL, FALSE);
        return;
    }

    /* F8: toggle rig control */
    if (vk == VK_F8) {
        g_state.rig_enabled = !g_state.rig_enabled;
        if (!g_state.rig_enabled) {
            g_state.rig_connected = 0;
            g_state.rig_freq_display[0] = 0;
            g_state.rig_freq_mhz[0] = 0;
            g_state.rig_band[0] = 0;
            g_state.rig_mode[0] = 0;
            SetStatus("Rig control OFF", 0);
        } else {
            g_state.last_rig_poll = 0;
            SetStatus("Rig control ON", 0);
        }
        InvalidateRect(hwnd, NULL, FALSE);
        return;
    }

    /* F10, Shift+Enter, or Alt+Enter: log/update QSO */
    if (vk == VK_F10 || (shift_down && vk == VK_RETURN) || (alt_down && vk == VK_RETURN)) {
        LogQso();
        InvalidateRect(hwnd, NULL, FALSE);
        return;
    }

    /* ── Alt+key: jump to field ──────────────────────────────────── */
    if (alt_down && !ctrl_down) {
        enum Field target = FIELD_COUNT;
        if (g_state.advanced_view && vk >= '1' && vk <= '7') {
            SetAdvancedTab((int)(vk - '1'));
            g_state.qso_list_focused = 0;
            g_state.search_focused = 0;
            InvalidateRect(hwnd, NULL, FALSE);
            return;
        }
        switch (vk) {
        case 'C': target = FIELD_CALLSIGN; break;
        case 'B': target = FIELD_BAND; break;
        case 'M': target = FIELD_MODE; break;
        case 'S': target = FIELD_RST_SENT; break;
        case 'R': target = FIELD_RST_RCVD; break;
        case 'O': target = FIELD_COMMENT; break;
        case 'N': target = FIELD_NOTES; break;
        case 'Z': target = FIELD_FREQ; break;
        case 'D': target = FIELD_DATE; break;
        case 'T': target = FIELD_TIME; break;
        case 'A': target = FIELD_WORKED_NAME; break;
        case 'I': target = FIELD_TIME_OFF; break;
        case 'Q': target = FIELD_QTH; break;
        case 'W': target = FIELD_TX_POWER; break;
        case 'U': target = FIELD_SUBMODE; break;
        case 'E': target = FIELD_SERIAL_SENT; break;
        case 'P': target = FIELD_PROP_MODE; break;
        case 'K': target = FIELD_SKCC; break;
        }
        if (target != FIELD_COUNT) {
            if (g_state.advanced_view) {
                int target_tab = AdvTabForField(target);
                if (target_tab >= 0) {
                    g_state.advanced_tab = target_tab;
                }
            }
            SetFocusField(target);
            g_state.qso_list_focused = 0;
            g_state.search_focused = 0;
            InvalidateRect(hwnd, NULL, FALSE);
            return;
        }
    }

    /* ── Search mode ─────────────────────────────────────────────── */
    if (g_state.search_focused) {
        if (vk == VK_ESCAPE) {
            g_state.search_focused = 0;
            g_state.search_text[0] = 0;
            g_state.search_cursor = 0;
            InvalidateRect(hwnd, NULL, FALSE);
            return;
        }
        if (vk == VK_BACK) {
            if (g_state.search_cursor > 0) {
                int len = (int)strlen(g_state.search_text);
                memmove(g_state.search_text + g_state.search_cursor - 1,
                        g_state.search_text + g_state.search_cursor,
                        (size_t)(len - g_state.search_cursor + 1));
                g_state.search_cursor--;
            }
            InvalidateRect(hwnd, NULL, FALSE);
            return;
        }
        if (vk == VK_LEFT) {
            if (g_state.search_cursor > 0) g_state.search_cursor--;
            InvalidateRect(hwnd, NULL, FALSE);
            return;
        }
        if (vk == VK_RIGHT) {
            if (g_state.search_cursor < (int)strlen(g_state.search_text))
                g_state.search_cursor++;
            InvalidateRect(hwnd, NULL, FALSE);
            return;
        }
        /* Tab exits search to list */
        if (vk == VK_TAB) {
            g_state.search_focused = 0;
            g_state.qso_list_focused = 1;
            InvalidateRect(hwnd, NULL, FALSE);
            return;
        }
        /* Other keys handled in OnChar */
        return;
    }

    /* ── QSO list navigation ─────────────────────────────────────── */
    if (g_state.qso_list_focused) {
        if (vk == VK_ESCAPE) {
            g_state.qso_list_focused = 0;
            g_state.qso_selected = -1;
            InvalidateRect(hwnd, NULL, FALSE);
            return;
        }
        if (vk == VK_UP) {
            if (g_state.qso_selected > 0)
                g_state.qso_selected--;
            else if (g_state.recent_count > 0)
                g_state.qso_selected = 0;
            InvalidateRect(hwnd, NULL, FALSE);
            return;
        }
        if (vk == VK_DOWN) {
            if (g_state.qso_selected < g_state.recent_count - 1)
                g_state.qso_selected++;
            InvalidateRect(hwnd, NULL, FALSE);
            return;
        }
        if (vk == VK_HOME && ctrl_down) {
            g_state.qso_selected = g_state.recent_count > 0 ? 0 : -1;
            g_state.qso_scroll = 0;
            InvalidateRect(hwnd, NULL, FALSE);
            return;
        }
        if (vk == VK_END && ctrl_down) {
            g_state.qso_selected = g_state.recent_count - 1;
            InvalidateRect(hwnd, NULL, FALSE);
            return;
        }
        if (vk == VK_PRIOR) { /* Page Up */
            int page = g_state.qso_page_size > 0 ? g_state.qso_page_size : 10;
            g_state.qso_selected -= page;
            if (g_state.qso_selected < 0) g_state.qso_selected = 0;
            InvalidateRect(hwnd, NULL, FALSE);
            return;
        }
        if (vk == VK_NEXT) { /* Page Down */
            int page = g_state.qso_page_size > 0 ? g_state.qso_page_size : 10;
            g_state.qso_selected += page;
            if (g_state.qso_selected >= g_state.recent_count)
                g_state.qso_selected = g_state.recent_count - 1;
            InvalidateRect(hwnd, NULL, FALSE);
            return;
        }
        if (vk == VK_RETURN) {
            LoadSelectedQso();
            InvalidateRect(hwnd, NULL, FALSE);
            return;
        }
        if (vk == 'D' || vk == VK_DELETE) {
            if (g_state.qso_selected >= 0) {
                g_state.confirm_delete_visible = 1;
                InvalidateRect(hwnd, NULL, FALSE);
            }
            return;
        }
        if (vk == VK_TAB) {
            g_state.qso_list_focused = 0;
            SetFocusField(FIELD_CALLSIGN);
            InvalidateRect(hwnd, NULL, FALSE);
            return;
        }
        return;
    }

    /* ── Form navigation ─────────────────────────────────────────── */

    if (g_state.advanced_view && g_state.focused_field == FIELD_EXTRA_FIELDS &&
        vk == VK_RETURN && !ctrl_down && !shift_down && !alt_down) {
        OpenExtraEditor(hwnd);
        return;
    }
    if (g_state.advanced_view && g_state.focused_field == FIELD_EXTRA_FIELDS &&
        (vk == VK_BACK || vk == VK_DELETE)) {
        SetStatus("Press Enter to edit extra fields", 0);
        return;
    }

    /* Escape: in advanced view return to basic, otherwise clear form */
    if (vk == VK_ESCAPE) {
        if (g_state.advanced_view) {
            g_state.advanced_view = 0;
            if (g_state.focused_field > FIELD_TIME)
                SetFocusField(FIELD_CALLSIGN);
        } else {
            ClearForm();
        }
        InvalidateRect(hwnd, NULL, FALSE);
        return;
    }

    /* Tab: next field */
    if (vk == VK_TAB) {
        if (g_state.advanced_view) {
            /* Navigate within current tab's fields */
            int cnt;
            const enum Field *flds =
                AdvTabFields(g_state.advanced_tab, &cnt);
            int idx = AdvTabFieldIndex(g_state.advanced_tab,
                                       g_state.focused_field);
            if (idx < 0) idx = 0;
            if (shift_down)
                idx = (idx + cnt - 1) % cnt;
            else
                idx = (idx + 1) % cnt;
            SetFocusField(flds[idx]);
        } else {
            /* Basic view: cycle through basic fields only */
            enum Field nf;
            if (shift_down) {
                nf = (g_state.focused_field > FIELD_CALLSIGN)
                    ? (enum Field)(g_state.focused_field - 1)
                    : FIELD_TIME;
            } else {
                nf = (g_state.focused_field < FIELD_TIME)
                    ? (enum Field)(g_state.focused_field + 1)
                    : FIELD_CALLSIGN;
            }
            SetFocusField(nf);
        }
        InvalidateRect(hwnd, NULL, FALSE);
        return;
    }

    /* Left/Right: cycle for band/mode, cursor move for text fields */
    if (vk == VK_LEFT) {
        if (g_state.focused_field == FIELD_BAND) {
            g_state.band_idx = (g_state.band_idx + NUM_BANDS - 1) % NUM_BANDS;
            g_state.band_requires_selection = 0;
            { char _tmp[32]; snprintf(_tmp, sizeof(_tmp), "%.6f", BAND_DEFAULT_FREQS[g_state.band_idx]); freq_to_radio_style(_tmp, g_state.freq_mhz, sizeof(g_state.freq_mhz)); }
            g_state.cursor_pos[FIELD_FREQ] = (int)strlen(g_state.freq_mhz);
        } else if (g_state.focused_field == FIELD_MODE) {
            g_state.mode_idx = (g_state.mode_idx + NUM_MODES - 1) % NUM_MODES;
            g_state.mode_requires_selection = 0;
            ApplyModeDefaults();
        } else {
            enum Field f = g_state.focused_field;
            if (g_state.field_all_selected) {
                g_state.field_all_selected = 0;
                g_state.cursor_pos[f] = 0;
            } else if (g_state.cursor_pos[f] > 0) {
                g_state.cursor_pos[f]--;
            }
        }
        InvalidateRect(hwnd, NULL, FALSE);
        return;
    }
    if (vk == VK_RIGHT) {
        if (g_state.focused_field == FIELD_BAND) {
            g_state.band_idx = (g_state.band_idx + 1) % NUM_BANDS;
            g_state.band_requires_selection = 0;
            { char _tmp[32]; snprintf(_tmp, sizeof(_tmp), "%.6f", BAND_DEFAULT_FREQS[g_state.band_idx]); freq_to_radio_style(_tmp, g_state.freq_mhz, sizeof(g_state.freq_mhz)); }
            g_state.cursor_pos[FIELD_FREQ] = (int)strlen(g_state.freq_mhz);
        } else if (g_state.focused_field == FIELD_MODE) {
            g_state.mode_idx = (g_state.mode_idx + 1) % NUM_MODES;
            g_state.mode_requires_selection = 0;
            ApplyModeDefaults();
        } else {
            enum Field f = g_state.focused_field;
            char *buf = FieldBuffer(f);
            if (g_state.field_all_selected) {
                g_state.field_all_selected = 0;
                if (buf) g_state.cursor_pos[f] = (int)strlen(buf);
            } else if (buf && g_state.cursor_pos[f] < (int)strlen(buf)) {
                g_state.cursor_pos[f]++;
            }
        }
        InvalidateRect(hwnd, NULL, FALSE);
        return;
    }

    /* Backspace */
    if (vk == VK_BACK) {
        enum Field f = g_state.focused_field;
        if (f != FIELD_BAND && f != FIELD_MODE) {
            DeleteChar(f);

            /* Trigger lookup debounce if callsign changed */
            if (f == FIELD_CALLSIGN) {
                ClearLookupDisplay();
                g_state.last_callsign_change = GetTickCount64();
            }
        }
        InvalidateRect(hwnd, NULL, FALSE);
        return;
    }

    /* Home / End */
    if (vk == VK_HOME) {
        g_state.field_all_selected = 0;
        g_state.cursor_pos[g_state.focused_field] = 0;
        InvalidateRect(hwnd, NULL, FALSE);
        return;
    }
    if (vk == VK_END) {
        g_state.field_all_selected = 0;
        char *buf = FieldBuffer(g_state.focused_field);
        if (buf)
            g_state.cursor_pos[g_state.focused_field] = (int)strlen(buf);
        InvalidateRect(hwnd, NULL, FALSE);
        return;
    }
}

/* ── Character input ───────────────────────────────────────────────────── */

static void OnChar(HWND hwnd, WPARAM ch)
{
    /* Filter control characters */
    if (ch < 32 || ch == 127) return;

    /* Search mode */
    if (g_state.search_focused) {
        int len = (int)strlen(g_state.search_text);
        if (len < (int)sizeof(g_state.search_text) - 1) {
            int pos = g_state.search_cursor;
            memmove(g_state.search_text + pos + 1,
                    g_state.search_text + pos,
                    (size_t)(len - pos + 1));
            g_state.search_text[pos] = (char)ch;
            g_state.search_cursor++;
        }
        InvalidateRect(hwnd, NULL, FALSE);
        return;
    }

    /* QSO list: should not receive chars normally */
    if (g_state.qso_list_focused) return;
    if (g_state.advanced_view && g_state.focused_field == FIELD_EXTRA_FIELDS) return;

    /* Band/Mode: type-select */
    if (g_state.focused_field == FIELD_BAND) {
        TypeSelectBand((char)ch);
        InvalidateRect(hwnd, NULL, FALSE);
        return;
    }
    if (g_state.focused_field == FIELD_MODE) {
        TypeSelectMode((char)ch);
        InvalidateRect(hwnd, NULL, FALSE);
        return;
    }

    /* Normal field input */
    if (!ReportInputAllowed(g_state.focused_field, ch)) {
        InvalidateRect(hwnd, NULL, FALSE);
        return;
    }
    InsertChar(g_state.focused_field, (char)ch);

    /* Callsign lookup debounce */
    if (g_state.focused_field == FIELD_CALLSIGN) {
        ClearLookupDisplay();
        g_state.last_callsign_change = GetTickCount64();
    }

    InvalidateRect(hwnd, NULL, FALSE);
}

/* ── Timer tick ────────────────────────────────────────────────────────── */

static void OnTimer(HWND hwnd)
{
    if (LookupDebounceReady(GetTickCount64())) {
        g_state.last_callsign_change = 0;
        if (_stricmp(g_state.callsign, g_state.last_looked_up) != 0) {
            LookupThreadArg *arg = (LookupThreadArg *)malloc(sizeof(LookupThreadArg));
            if (arg) {
                arg->hwnd = hwnd;
                safe_strcpy(arg->callsign, sizeof(arg->callsign), g_state.callsign);
                arg->generation = g_state.lookup_generation;
                g_state.lookup_in_progress = 1;
                uintptr_t h = _beginthreadex(NULL, 0, LookupThread, arg, 0, NULL);
                if (h) CloseHandle((HANDLE)h);
                else {
                    free(arg);
                    g_state.lookup_in_progress = 0;
                    safe_strcpy(g_state.lookup_error, sizeof(g_state.lookup_error), "Callsign lookup unavailable");
                    ScheduleLookupRetry();
                }
            } else {
                safe_strcpy(g_state.lookup_error, sizeof(g_state.lookup_error), "Callsign lookup unavailable");
                ScheduleLookupRetry();
            }
        }
    }

    /* Rig poll: every RIG_POLL_MS when enabled and no poll in flight */
    if (g_state.rig_enabled && !g_state.rig_poll_in_progress) {
        ULONGLONG now = GetTickCount64();
        if (now - g_state.last_rig_poll >= RIG_POLL_MS) {
            g_state.last_rig_poll = now;
            RigPollArg *rarg = (RigPollArg *)malloc(sizeof(RigPollArg));
            if (rarg) {
                rarg->hwnd = hwnd;
                g_state.rig_poll_in_progress = 1;
                uintptr_t rh = _beginthreadex(NULL, 0, RigPollThread, rarg, 0, NULL);
                if (rh) CloseHandle((HANDLE)rh);
                else { free(rarg); g_state.rig_poll_in_progress = 0; }
            }
        }
    }

    /* Space weather: refresh every hour */
    if (!g_state.weather_loading) {
        ULONGLONG now_sw = GetTickCount64();
        if (now_sw - g_state.last_weather_refresh >= SPACE_WEATHER_REFRESH_MS) {
            g_state.last_weather_refresh = now_sw;
            FetchSpaceWeather();
        }
    }

    InvalidateRect(hwnd, NULL, FALSE);
}

/* ── Window procedure ──────────────────────────────────────────────────── */

static LRESULT CALLBACK WndProc(HWND hwnd, UINT msg, WPARAM wParam, LPARAM lParam)
{
    switch (msg) {
    case WM_CREATE:
    {
        /* Create fonts */
        HDC hdc = GetDC(hwnd);
        int dpi = GetDeviceCaps(hdc, LOGPIXELSY);
        int fontHeight = -MulDiv(FONT_SIZE, dpi, 72);
        int medFontHeight = -MulDiv(11, dpi, 72);
        int smallFontHeight = -MulDiv(9, dpi, 72);

        g_state.hFont = CreateFontW(
            fontHeight, 0, 0, 0, FW_NORMAL, FALSE, FALSE, FALSE,
            DEFAULT_CHARSET, OUT_DEFAULT_PRECIS, CLIP_DEFAULT_PRECIS,
            CLEARTYPE_QUALITY, FIXED_PITCH | FF_MODERN, FONT_NAME);

        g_state.hFontBold = CreateFontW(
            fontHeight, 0, 0, 0, FW_BOLD, FALSE, FALSE, FALSE,
            DEFAULT_CHARSET, OUT_DEFAULT_PRECIS, CLIP_DEFAULT_PRECIS,
            CLEARTYPE_QUALITY, FIXED_PITCH | FF_MODERN, FONT_NAME);

        g_state.hFontMed = CreateFontW(
            medFontHeight, 0, 0, 0, FW_NORMAL, FALSE, FALSE, FALSE,
            DEFAULT_CHARSET, OUT_DEFAULT_PRECIS, CLIP_DEFAULT_PRECIS,
            CLEARTYPE_QUALITY, FIXED_PITCH | FF_MODERN, FONT_NAME);

        g_state.hFontMedBold = CreateFontW(
            medFontHeight, 0, 0, 0, FW_BOLD, FALSE, FALSE, FALSE,
            DEFAULT_CHARSET, OUT_DEFAULT_PRECIS, CLIP_DEFAULT_PRECIS,
            CLEARTYPE_QUALITY, FIXED_PITCH | FF_MODERN, FONT_NAME);

        g_state.hFontSmall = CreateFontW(
            smallFontHeight, 0, 0, 0, FW_NORMAL, FALSE, FALSE, FALSE,
            DEFAULT_CHARSET, OUT_DEFAULT_PRECIS, CLIP_DEFAULT_PRECIS,
            CLEARTYPE_QUALITY, FIXED_PITCH | FF_MODERN, FONT_NAME);

        g_state.hFontSmallBold = CreateFontW(
            smallFontHeight, 0, 0, 0, FW_BOLD, FALSE, FALSE, FALSE,
            DEFAULT_CHARSET, OUT_DEFAULT_PRECIS, CLIP_DEFAULT_PRECIS,
            CLEARTYPE_QUALITY, FIXED_PITCH | FF_MODERN, FONT_NAME);

        /* Measure main font character size */
        HFONT old = (HFONT)SelectObject(hdc, g_state.hFont);
        TEXTMETRICW tm;
        GetTextMetricsW(hdc, &tm);
        g_state.char_w = tm.tmAveCharWidth;
        g_state.char_h = tm.tmHeight;

        /* Measure medium font character size */
        SelectObject(hdc, g_state.hFontMed);
        GetTextMetricsW(hdc, &tm);
        g_state.med_cw = tm.tmAveCharWidth;
        g_state.med_ch = tm.tmHeight;

        /* Measure small font character size */
        SelectObject(hdc, g_state.hFontSmall);
        GetTextMetricsW(hdc, &tm);
        g_state.list_cw = tm.tmAveCharWidth;
        g_state.list_ch = tm.tmHeight;

        SelectObject(hdc, old);
        ReleaseDC(hwnd, hdc);

        g_state.hwnd = hwnd;

        /* Start timer */
        SetTimer(hwnd, TIMER_ID, TIMER_MS, NULL);

        /* Build menu bar */
        {
            HMENU hMenuBar = CreateMenu();

            HMENU hFile = CreatePopupMenu();
            AppendMenuW(hFile, MF_STRING, IDM_FILE_PENDING, L"&Pending QSOs...");
            AppendMenuW(hFile, MF_STRING, IDM_FILE_UPLOAD_REVIEW, L"Review &uploads...");
            AppendMenuW(hFile, MF_STRING, IDM_FILE_EXIT, L"E&xit\tAlt+F4");

            HMENU hHelp = CreatePopupMenu();
            AppendMenuW(hHelp, MF_STRING, IDM_HELP_KEYBOARD, L"&Keyboard Shortcuts\tF1");
            AppendMenuW(hHelp, MF_STRING, IDM_HELP_ABOUT,    L"&About QsoRipper");

            AppendMenuW(hMenuBar, MF_POPUP, (UINT_PTR)hFile, L"&File");
            AppendMenuW(hMenuBar, MF_POPUP, (UINT_PTR)hHelp, L"&Help");

            SetMenu(hwnd, hMenuBar);
        }

        /* Kick off async data loads so the window appears immediately */
        RefreshQsoListAsync(hwnd);
        g_state.last_weather_refresh = GetTickCount64();
        FetchSpaceWeather();
        if (g_backend.mode == BACKEND_FFI)
            SetStatus("Connected via gRPC (FFI)", 0);
        else
            SetStatus("Using CLI proxy", 0);
        HANDLE pending_thread = (HANDLE)_beginthreadex(NULL, 0, CheckPendingCreatesThread, hwnd, 0, NULL);
        if (pending_thread) CloseHandle(pending_thread);
        break;
    }

    case WM_COMMAND:
        switch (LOWORD(wParam)) {
        case IDM_FILE_UPLOAD_REVIEW:
            StartUploadReview(hwnd);
            InvalidateRect(hwnd, NULL, FALSE);
            break;
        case IDM_FILE_PENDING:
            ReviewPendingCreates(hwnd);
            InvalidateRect(hwnd, NULL, FALSE);
            break;
        case IDM_FILE_EXIT:
            DestroyWindow(hwnd);
            break;
        case IDM_HELP_KEYBOARD:
            g_state.help_visible = !g_state.help_visible;
            InvalidateRect(hwnd, NULL, FALSE);
            break;
        case IDM_HELP_ABOUT:
            MessageBoxW(hwnd,
                L"QsoRipper\r\n\r\n"
                L"Keyboard-first ham radio logging.\r\n\r\n"
                L"Press F1 for keyboard shortcuts.",
                L"About QsoRipper", MB_OK | MB_ICONINFORMATION);
            break;
        }
        break;

    case WM_DESTROY:
        KillTimer(hwnd, TIMER_ID);
        if (g_state.hFont) DeleteObject(g_state.hFont);
        if (g_state.hFontBold) DeleteObject(g_state.hFontBold);
        if (g_state.hFontMed) DeleteObject(g_state.hFontMed);
        if (g_state.hFontMedBold) DeleteObject(g_state.hFontMedBold);
        if (g_state.hFontSmall) DeleteObject(g_state.hFontSmall);
        if (g_state.hFontSmallBold) DeleteObject(g_state.hFontSmallBold);
        free(g_state.recent_qsos);
        ShutdownBackend();
        PostQuitMessage(0);
        break;

    case WM_ERASEBKGND:
        return 1; /* Prevent flicker — we paint everything */

    case WM_PAINT:
    {
        PAINTSTRUCT ps;
        HDC hdc = BeginPaint(hwnd, &ps);
        RECT rc;
        GetClientRect(hwnd, &rc);
        PaintAll(hwnd, hdc, &rc);
        EndPaint(hwnd, &ps);
        break;
    }

    case WM_SIZE:
        InvalidateRect(hwnd, NULL, FALSE);
        break;

    case WM_TIMER:
        if (wParam == TIMER_ID)
            OnTimer(hwnd);
        break;

    case WM_KEYDOWN:
        OnKeyDown(hwnd, wParam, lParam);
        break;

    case WM_CHAR:
        OnChar(hwnd, wParam);
        break;

    case WM_SYSKEYDOWN:
        /* Let Windows handle menu keys and Alt+F4. Field shortcuts also start with Alt. */
        if (wParam == VK_MENU || wParam == VK_SPACE || wParam == VK_F4 ||
            wParam == 'F'     || wParam == 'H') {
            return DefWindowProcW(hwnd, msg, wParam, lParam);
        }
        /* Handle our custom Alt+key field-navigation shortcuts */
        OnKeyDown(hwnd, wParam, lParam);
        return 0;

    case WM_SYSCHAR:
        /* Let menu accelerator chars and system chars reach DefWindowProc */
        if (wParam == 'f' || wParam == 'F' || wParam == 'h' || wParam == 'H' ||
            wParam == ' ') {
            return DefWindowProcW(hwnd, msg, wParam, lParam);
        }
        return 0;

    case WM_MENUCHAR:
        /* Suppress the error beep when an Alt+key has no matching menu item */
        return MAKELRESULT(0, MNC_CLOSE);

    case WM_ENTERMENULOOP:
        /* Only a real menu loop has a matching exit to resume rig and lookup work. */
        KillTimer(hwnd, TIMER_ID);
        break;

    case WM_EXITMENULOOP:
        SetTimer(hwnd, TIMER_ID, TIMER_MS, NULL);
        break;

    case WM_APP_LOG_DONE:
    {
        LogQsoResultMsg *res = (LogQsoResultMsg *)lParam;
        g_state.log_in_progress = 0;
        if (res && res->conflict && res->conflict_handle) {
            if (!res->is_resolution) {
                g_conflict_form = g_submitted_form;
                g_conflict_extra_revision = g_submitted_extra_revision;
            }
            g_pending_conflict = res->conflict_handle;
            res->conflict_handle = NULL;
            SetStatus(res->resolution_failed ? "Could not resolve changes. Press Ctrl+R to retry" :
                      "QSO changed in another client. Press Ctrl+R to review", 1);
            if (!res->resolution_failed && FormMatchesSnapshot(&g_conflict_form, g_conflict_extra_revision))
                ReviewPendingConflict(hwnd);
        } else if (res && res->is_resolution && res->success) {
            SetStatus("QSO updated", 0);
            if (FormMatchesSnapshot(&g_conflict_form, g_conflict_extra_revision))
                ClearFormAfterSave();
        } else {
            ApplyLogQsoResult(res);
        }
        if (res && res->success && !res->is_update && res->pending_id[0])
            StartPendingAck(hwnd, res->pending_id);
        if (res && (res->success || res->unknown || res->rejected))
            AckReplacedRejected(hwnd, res->replaced_rejected_id, res->pending_id);
        if (res && res->rejected)
            ReviewRejectedCreate(hwnd, res->pending_id);
        free(res);
        RefreshQsoList();
        InvalidateRect(hwnd, NULL, FALSE);
        break;
    }

    case WM_APP_PENDING_DONE:
        if (wParam == 1) SetStatus("Could not read pending QSOs", 1);
        else if (wParam == 2) SetStatus("Pending QSOs need review in the File menu", 1);
        InvalidateRect(hwnd, NULL, FALSE);
        break;

    case WM_APP_PENDING_ACK_FAILED:
        SetStatus("Could not remove pending QSO; review the File menu", 1);
        InvalidateRect(hwnd, NULL, FALSE);
        break;

    case WM_APP_UPLOAD_REVIEW_DONE:
    {
        UploadReviewResult *result = (UploadReviewResult *)lParam;
        g_upload_review_busy = 0;
        if (!result || !result->success) {
            SetStatus("Could not review uploads. Refresh and try again", 1);
        } else if (result->resolve) {
            SetStatus("Upload result recorded. No upload was sent", 0);
        } else if (!result->count) {
            SetStatus("No unresolved uploads", 0);
        } else {
            UploadReviewItem *items = (UploadReviewItem *)calloc(result->count, sizeof(*items));
            if (!items) SetStatus("Could not display unresolved uploads", 1);
            else {
                for (size_t i = 0; i < result->count; ++i) {
                    items[i].label = result->rows[i].label;
                    items[i].provider = result->rows[i].provider;
                    items[i].state = result->rows[i].state;
                }
                UploadReviewChoice choice = {0};
                int selected = upload_review_show(hwnd, items, result->count, &choice);
                free(items);
                if (selected == 1 && choice.selected < result->count) {
                    UploadRow *row = &result->rows[choice.selected];
                    UploadReviewTask *task = (UploadReviewTask *)calloc(1, sizeof(*task));
                    if (task) {
                        task->hwnd = hwnd; task->resolve = 1; task->provider = row->provider; task->action = choice.action;
                        task->logbook_id = CopyUploadText(row->logbook_id);
                        task->local_id = CopyUploadText(row->local_id);
                        task->revision = CopyUploadText(row->revision);
                        if (row->provider == 1 && choice.action == 1) {
                            int length = WideCharToMultiByte(CP_UTF8, WC_ERR_INVALID_CHARS, choice.qrz_logid, -1, NULL, 0, NULL, NULL);
                            if (length > 1 && length <= 4097) {
                                task->qrz_logid = (char *)malloc((size_t)length);
                                if (task->qrz_logid && !WideCharToMultiByte(CP_UTF8, WC_ERR_INVALID_CHARS,
                                    choice.qrz_logid, -1, task->qrz_logid, length, NULL, NULL)) {
                                    free(task->qrz_logid); task->qrz_logid = NULL;
                                }
                            }
                        }
                        if (task->logbook_id && task->local_id && task->revision &&
                            (row->provider != 1 || choice.action != 1 || task->qrz_logid) && StartUploadTask(task)) {
                            SetStatus("Recording upload result...", 0);
                        } else {
                            free(task->logbook_id); free(task->local_id); free(task->revision); free(task->qrz_logid); free(task);
                            SetStatus("Could not record upload result", 1);
                        }
                    } else SetStatus("Could not record upload result", 1);
                }
            }
        }
        if (result) { FreeUploadRows(result->rows, result->count); free(result); }
        InvalidateRect(hwnd, NULL, FALSE);
        break;
    }

    case WM_APP_LOOKUP_DONE:
    {
        LookupResultMsg *res = (LookupResultMsg *)lParam;
        ApplyLookupResult(res);
        InvalidateRect(hwnd, NULL, FALSE);
        break;
    }

    case WM_APP_RIG_DONE:
    {
        RigPollResult *res = (RigPollResult *)lParam;
        g_state.rig_poll_in_progress = 0;
        ApplyRigPollResult(res);
        if (res) free(res);
        InvalidateRect(hwnd, NULL, FALSE);
        break;
    }

    case WM_APP_QSO_LOADED:
    {
        QsoLoadResult *res = (QsoLoadResult *)lParam;
        g_state.qso_loading = 0;
        if (res) {
            free(g_state.recent_qsos);
            g_state.recent_qsos = res->qsos;
            g_state.recent_count = res->count;
            g_state.recent_capacity = res->capacity;
            free(res);
        }
        InvalidateRect(hwnd, NULL, FALSE);
        break;
    }

    case WM_APP_WEATHER_DONE:
    {
        SpaceWeatherResult *res = (SpaceWeatherResult *)lParam;
        g_state.weather_loading = 0;
        if (res) {
            if (res->has_data) {
                g_state.k_index = res->k_index;
                g_state.solar_flux = res->solar_flux;
                g_state.sunspot_number = res->sunspot_number;
                g_state.has_weather = 1;
            }
            free(res);
        }
        InvalidateRect(hwnd, NULL, FALSE);
        break;
    }

    case WM_APP_QSO_DETAIL_DONE:
    {
        QsoDetailLoadResult *res = (QsoDetailLoadResult *)lParam;
        g_state.qso_detail_loading = 0;
        if (res) {
            if (res->loaded) {
                ApplyLoadedQsoDetail(res->local_id, &res->detail);
                if (res->session) {
                    g_state.imported_grid_unverified = g_backend.pf_edit_grid_unverified
                        && g_backend.pf_edit_grid_unverified(res->session);
                    safe_strcpy(g_state.imported_grid, sizeof(g_state.imported_grid), g_state.worked_grid);
                    g_edit_session = res->session;
                    res->session = NULL;
                    g_extra_map = res->extra_fields;
                    memset(&res->extra_fields, 0, sizeof(res->extra_fields));
                    g_extra_available = 1;
                    snprintf(g_state.extra_fields, sizeof(g_state.extra_fields), "%llu fields - Enter to edit", (unsigned long long)g_extra_map.count);
                }
            } else {
                SetStatus("Failed to load QSO data", 1);
            }
            extra_map_free(&res->extra_fields);
            if (res->session && g_backend.pf_edit_session_free) g_backend.pf_edit_session_free(res->session);
            free(res);
        } else {
            SetStatus("Failed to load QSO data", 1);
        }
        InvalidateRect(hwnd, NULL, FALSE);
        break;
    }

    case WM_APP_QSO_DELETE_DONE:
    {
        QsoDeleteResult *res = (QsoDeleteResult *)lParam;
        g_state.qso_delete_in_progress = 0;
        if (res) {
            if (res->ok) {
                char status_msg[128];
                snprintf(status_msg, sizeof(status_msg), "Deleted QSO with %s", res->callsign);
                SetStatus(status_msg, 0);
            } else {
                SetStatus("Failed to delete QSO", 1);
            }
            free(res);
        } else {
            SetStatus("Failed to delete QSO", 1);
        }
        g_state.qso_selected = -1;
        g_state.confirm_delete_visible = 0;
        RefreshQsoList();
        InvalidateRect(hwnd, NULL, FALSE);
        break;
    }

    case WM_MOUSEWHEEL:
        if (g_state.qso_list_focused) {
            int delta = GET_WHEEL_DELTA_WPARAM(wParam);
            if (delta > 0 && g_state.qso_selected > 0)
                g_state.qso_selected--;
            else if (delta < 0 && g_state.qso_selected < g_state.recent_count - 1)
                g_state.qso_selected++;
            InvalidateRect(hwnd, NULL, FALSE);
        }
        break;

    case WM_LBUTTONDOWN:
    {
        int mx = GET_X_LPARAM(lParam);
        int my = GET_Y_LPARAM(lParam);
        int cw = g_state.char_w;
        int ch = g_state.char_h;
        if (cw == 0 || ch == 0) break;

        RECT rc;
        GetClientRect(hwnd, &rc);
        (void)rc; /* layout uses cw/ch relative math */

        /* Compute layout positions matching PaintAll */
        int header_h = ch * 3 + 4;
        int status_h = ch + 4;
        int row_h = ch + 8;
        int form_start = header_h + status_h;
        int form_h = g_state.advanced_view
            ? AdvancedFormHeight()
            : (row_h * 9 + ch + 10);
        int form_end = form_start + form_h;
        int lookup_h = ch * 5 + 8;
        int qso_list_start = form_end + lookup_h;

        /* Click in advanced card editor? */
        if (my >= form_start && my < form_end && g_state.advanced_view) {
            POINT pt;
            int i;
            pt.x = mx;
            pt.y = my;

            for (i = 0; i < ADV_TAB_COUNT; i++) {
                if (PtInRect(&g_state.advanced_tab_rects[i], pt)) {
                    SetAdvancedTab(i);
                    g_state.qso_list_focused = 0;
                    g_state.search_focused = 0;
                    InvalidateRect(hwnd, NULL, FALSE);
                    return 0;
                }
            }

            for (i = 0; i < FIELD_COUNT; i++) {
                if (PtInRect(&g_state.field_rects[i], pt) &&
                    AdvTabFieldIndex(g_state.advanced_tab, (enum Field)i) >= 0) {
                    SetFocusField((enum Field)i);
                    g_state.qso_list_focused = 0;
                    g_state.search_focused = 0;
                    InvalidateRect(hwnd, NULL, FALSE);
                    return 0;
                }
            }
        }

        /* Click in basic form area? */
        if (my >= form_start && my < form_end && !g_state.advanced_view) {
            int pad = cw * 2;
            int label_w = cw * 10;
            int fy = form_start + ch + 4; /* first row y */
            int row = (my - fy) / row_h;
            int clicked = -1;

            if (row == 0) {
                /* Callsign / Band / Mode */
                int cx = pad + label_w;
                int bx = cx + 14 * cw + 16 + 5 * cw;
                int modex = bx + 8 * cw + 16 + 5 * cw;
                if (mx >= cx && mx < cx + 14 * cw + 6) clicked = FIELD_CALLSIGN;
                else if (mx >= bx && mx < bx + 8 * cw + 6) clicked = FIELD_BAND;
                else if (mx >= modex && mx < modex + 8 * cw + 6) clicked = FIELD_MODE;
            } else if (row == 1) {
                /* RST Sent / RST Rcvd */
                int cx = pad + label_w;
                int rx = cx + 6 * cw + 16 + 9 * cw;
                if (mx >= cx && mx < cx + 6 * cw + 6) clicked = FIELD_RST_SENT;
                else if (mx >= rx && mx < rx + 6 * cw + 6) clicked = FIELD_RST_RCVD;
            } else if (row == 2) {
                clicked = FIELD_COMMENT;
            } else if (row == 3) {
                clicked = FIELD_NOTES;
            } else if (row == 4) {
                /* Freq / Date / Time */
                int cx = pad + label_w;
                int dx = cx + FREQ_FIELD_WIDTH_CHARS * cw + 16 + 5 * cw;
                int tx = dx + 12 * cw + 16 + 5 * cw;
                if (mx >= cx && mx < cx + FREQ_FIELD_WIDTH_CHARS * cw + 6) clicked = FIELD_FREQ;
                else if (mx >= dx && mx < dx + 12 * cw + 6) clicked = FIELD_DATE;
                else if (mx >= tx && mx < tx + 6 * cw + 6) clicked = FIELD_TIME;
            }

            if (clicked >= 0) {
                g_state.focused_field = (enum Field)clicked;
                g_state.qso_list_focused = 0;
                g_state.search_focused = 0;
                /* Place cursor at click position within the field */
                char *buf = FieldBuffer((enum Field)clicked);
                if (buf) {
                    int field_x;
                    if (clicked == FIELD_CALLSIGN) field_x = pad + label_w;
                    else if (clicked == FIELD_COMMENT || clicked == FIELD_NOTES) field_x = pad + label_w;
                    else if (clicked == FIELD_RST_SENT) field_x = pad + label_w;
                    else if (clicked == FIELD_FREQ) field_x = pad + label_w;
                    else field_x = 0;
                    int pos = (mx - field_x - 3) / cw;
                    int len = (int)strlen(buf);
                    if (pos < 0) pos = 0;
                    if (pos > len) pos = len;
                    g_state.cursor_pos[clicked] = pos;
                }
                InvalidateRect(hwnd, NULL, FALSE);
            }
        }
        /* Click in QSO list area? */
        else if (my >= qso_list_start && g_state.recent_count > 0) {
            int lrh = g_state.qso_list_row_h > 0 ? g_state.qso_list_row_h : (ch + 4);
            int header_row_h = lrh + 2;
            int list_content_start = qso_list_start + ch + 4 + header_row_h;
            if (my >= list_content_start) {
                int row_idx = (my - list_content_start) / lrh + g_state.qso_scroll;
                if (row_idx >= 0 && row_idx < g_state.recent_count) {
                    g_state.qso_list_focused = 1;
                    g_state.search_focused = 0;
                    g_state.qso_selected = row_idx;
                    InvalidateRect(hwnd, NULL, FALSE);
                }
            } else {
                /* Clicked in QSO list header area — just focus the list */
                g_state.qso_list_focused = 1;
                g_state.search_focused = 0;
                if (g_state.qso_selected < 0 && g_state.recent_count > 0)
                    g_state.qso_selected = 0;
                InvalidateRect(hwnd, NULL, FALSE);
            }
        }
        break;
    }

    case WM_LBUTTONDBLCLK:
    {
        int mx = GET_X_LPARAM(lParam);
        int my = GET_Y_LPARAM(lParam);
        int cw = g_state.char_w;
        int ch = g_state.char_h;
        if (cw == 0 || ch == 0) break;
        (void)mx;

        int header_h = ch * 3 + 4;
        int status_h = ch + 4;
        int row_h = ch + 8;
        int form_start = header_h + status_h;
        int form_h = g_state.advanced_view
            ? AdvancedFormHeight()
            : (row_h * 9 + ch + 10);
        int form_end = form_start + form_h;
        int lookup_h = ch * 5 + 8;
        int qso_list_start = form_end + lookup_h;

        if (my >= qso_list_start && g_state.recent_count > 0) {
            int lrh = g_state.qso_list_row_h > 0 ? g_state.qso_list_row_h : (ch + 4);
            int header_row_h = lrh + 2;
            int list_content_start = qso_list_start + ch + 4 + header_row_h;
            if (my >= list_content_start) {
                int row_idx = (my - list_content_start) / lrh + g_state.qso_scroll;
                if (row_idx >= 0 && row_idx < g_state.recent_count) {
                    g_state.qso_selected = row_idx;
                    LoadSelectedQso();
                    InvalidateRect(hwnd, NULL, FALSE);
                }
            }
        }
        break;
    }

    case WM_GETMINMAXINFO:
    {
        MINMAXINFO *mmi = (MINMAXINFO *)lParam;
        mmi->ptMinTrackSize.x = 800;
        mmi->ptMinTrackSize.y = 600;
        break;
    }

    default:
        return DefWindowProcW(hwnd, msg, wParam, lParam);
    }
    return 0;
}

/* ── Backend initialization ────────────────────────────────────────────── */

static int InitFFIBackend(void)
{
    /* Build absolute path to DLL next to our EXE */
    char dll_path[MAX_PATH];
    GetModuleFileNameA(NULL, dll_path, MAX_PATH);
    char *slash = strrchr(dll_path, '\\');
    if (slash) *(slash + 1) = 0;
    safe_strcat(dll_path, MAX_PATH, "qsoripper_ffi.dll");

    g_backend.ffi_dll = LoadLibraryA(dll_path);
    if (!g_backend.ffi_dll) return 0;

    /* Resolve all function pointers */
    #define RESOLVE(name) \
        g_backend.pf_##name = (fn_qsr_##name)(void *)GetProcAddress(g_backend.ffi_dll, "qsr_" #name); \
        if (!g_backend.pf_##name) { FreeLibrary(g_backend.ffi_dll); g_backend.ffi_dll = NULL; return 0; }

    RESOLVE(connect)
    RESOLVE(disconnect)
    RESOLVE(last_error)
    RESOLVE(log_qso)
    RESOLVE(update_qso)
    RESOLVE(get_qso)
    RESOLVE(delete_qso)
    RESOLVE(list_qsos)
    RESOLVE(free_qso_list)
    RESOLVE(lookup)
    RESOLVE(get_rig_status)
    RESOLVE(get_space_weather)
    #undef RESOLVE

    g_backend.pf_log_qso_hz = (fn_qsr_log_qso_hz)(void *)GetProcAddress(g_backend.ffi_dll, "qsr_log_qso_hz");
    g_backend.pf_update_qso_hz = (fn_qsr_update_qso_hz)(void *)GetProcAddress(g_backend.ffi_dll, "qsr_update_qso_hz");
    g_backend.pf_log_qso_hz_reports = (fn_qsr_log_qso_hz_reports)(void *)GetProcAddress(g_backend.ffi_dll, "qsr_log_qso_hz_reports");
    g_backend.pf_update_qso_hz_reports = (fn_qsr_update_qso_hz_reports)(void *)GetProcAddress(g_backend.ffi_dll, "qsr_update_qso_hz_reports");
    g_backend.pf_edit_open = (fn_qsr_edit_open)(void *)GetProcAddress(g_backend.ffi_dll, "qsr_edit_open");
    g_backend.pf_edit_session_clone = (fn_qsr_edit_session_clone)(void *)GetProcAddress(g_backend.ffi_dll, "qsr_edit_session_clone");
    g_backend.pf_edit_session_free = (fn_qsr_edit_session_free)(void *)GetProcAddress(g_backend.ffi_dll, "qsr_edit_session_free");
    g_backend.pf_edit_extra_fields = (fn_qsr_edit_extra_fields)(void *)GetProcAddress(g_backend.ffi_dll, "qsr_edit_extra_fields");
    g_backend.pf_edit_grid_unverified = (fn_qsr_edit_grid_unverified)(void *)GetProcAddress(g_backend.ffi_dll, "qsr_edit_grid_unverified");
    g_backend.pf_extra_fields_count = (fn_qsr_extra_fields_count)(void *)GetProcAddress(g_backend.ffi_dll, "qsr_extra_fields_count");
    g_backend.pf_extra_fields_get = (fn_qsr_extra_fields_get)(void *)GetProcAddress(g_backend.ffi_dll, "qsr_extra_fields_get");
    g_backend.pf_extra_fields_free = (fn_qsr_extra_fields_free)(void *)GetProcAddress(g_backend.ffi_dll, "qsr_extra_fields_free");
    g_backend.pf_log_qso_structured = (fn_qsr_log_qso_structured)(void *)GetProcAddress(g_backend.ffi_dll, "qsr_log_qso_structured");
    g_backend.pf_log_qso_once_structured = (fn_qsr_log_qso_once_structured)(void *)GetProcAddress(g_backend.ffi_dll, "qsr_log_qso_once_structured");
    g_backend.pf_pending_create_count = (fn_qsr_pending_create_count)(void *)GetProcAddress(g_backend.ffi_dll, "qsr_pending_create_count");
    g_backend.pf_pending_create_details = (fn_qsr_pending_create_details)(void *)GetProcAddress(g_backend.ffi_dll, "qsr_pending_create_details");
    g_backend.pf_pending_create_open = (fn_qsr_pending_create_open)(void *)GetProcAddress(g_backend.ffi_dll, "qsr_pending_create_open");
    g_backend.pf_retry_pending_create = (fn_qsr_retry_pending_create)(void *)GetProcAddress(g_backend.ffi_dll, "qsr_retry_pending_create");
    g_backend.pf_ack_pending_create = (fn_qsr_ack_pending_create)(void *)GetProcAddress(g_backend.ffi_dll, "qsr_ack_pending_create");
    g_backend.pf_list_unresolved_uploads = (fn_qsr_list_unresolved_uploads)(void *)GetProcAddress(g_backend.ffi_dll, "qsr_list_unresolved_uploads");
    g_backend.pf_unresolved_upload_count = (fn_qsr_unresolved_upload_count)(void *)GetProcAddress(g_backend.ffi_dll, "qsr_unresolved_upload_count");
    g_backend.pf_unresolved_upload_get = (fn_qsr_unresolved_upload_get)(void *)GetProcAddress(g_backend.ffi_dll, "qsr_unresolved_upload_get");
    g_backend.pf_unresolved_upload_free = (fn_qsr_unresolved_upload_free)(void *)GetProcAddress(g_backend.ffi_dll, "qsr_unresolved_upload_free");
    g_backend.pf_resolve_unresolved_upload = (fn_qsr_resolve_unresolved_upload)(void *)GetProcAddress(g_backend.ffi_dll, "qsr_resolve_unresolved_upload");
    g_backend.pf_edit_save_structured = (fn_qsr_edit_save_structured)(void *)GetProcAddress(g_backend.ffi_dll, "qsr_edit_save_structured");
    g_backend.pf_merge_conflict_count = (fn_qsr_merge_conflict_count)(void *)GetProcAddress(g_backend.ffi_dll, "qsr_merge_conflict_count");
    g_backend.pf_merge_conflict_fields = (fn_qsr_merge_conflict_fields)(void *)GetProcAddress(g_backend.ffi_dll, "qsr_merge_conflict_fields");
    g_backend.pf_merge_conflict_resolve = (fn_qsr_merge_conflict_resolve)(void *)GetProcAddress(g_backend.ffi_dll, "qsr_merge_conflict_resolve");
    g_backend.pf_merge_conflict_free = (fn_qsr_merge_conflict_free)(void *)GetProcAddress(g_backend.ffi_dll, "qsr_merge_conflict_free");

    /* Try to connect */
    g_backend.ffi_client = g_backend.pf_connect("http://127.0.0.1:50051");
    if (!g_backend.ffi_client) {
        FreeLibrary(g_backend.ffi_dll);
        g_backend.ffi_dll = NULL;
        return 0;
    }
    backend_ffi_gate_init(&g_backend.ffi_gate, g_backend.ffi_client);

    return 1;
}

static void InitBackend(void)
{
    char env_val[32] = {0};
    GetEnvironmentVariableA("QSORIPPER_BACKEND", env_val, sizeof(env_val));

    if (_stricmp(env_val, "cli") == 0) {
        /* Forced CLI mode */
        FindCliPath();
        g_backend.mode = BACKEND_CLI;
        return;
    }

    if (_stricmp(env_val, "ffi") == 0) {
        /* Forced FFI mode — fail hard if unavailable */
        if (!InitFFIBackend()) {
            MessageBoxA(NULL, "FFI backend requested but qsoripper_ffi.dll not available or server not running.",
                        "Backend Error", MB_ICONERROR);
            ExitProcess(1);
        }
        g_backend.mode = BACKEND_FFI;
        return;
    }

    /* Auto: try FFI first, fall back to CLI */
    if (InitFFIBackend()) {
        g_backend.mode = BACKEND_FFI;
    } else {
        FindCliPath();
        g_backend.mode = BACKEND_CLI;
    }
}

static void ShutdownBackend(void)
{
    if (g_backend.mode == BACKEND_FFI) {
        if (g_pending_conflict && g_backend.pf_merge_conflict_free) {
            g_backend.pf_merge_conflict_free(g_pending_conflict);
            g_pending_conflict = NULL;
        }
        if (g_edit_session && g_backend.pf_edit_session_free) {
            g_backend.pf_edit_session_free(g_edit_session);
            g_edit_session = NULL;
        }
        struct QsrClient *client_to_disconnect = NULL;
        backend_ffi_gate_begin_shutdown(&g_backend.ffi_gate, (void **)&client_to_disconnect);
        g_backend.ffi_client = NULL;
        if (client_to_disconnect) {
            g_backend.pf_disconnect(client_to_disconnect);
        }
        if (g_backend.ffi_dll) {
            FreeLibrary(g_backend.ffi_dll);
            g_backend.ffi_dll = NULL;
        }
    }
}

/* ── Entry point ───────────────────────────────────────────────────────── */

#ifdef QSORIPPER_WIN32_TESTING
int qsr_test_timer_after_message(HWND hwnd, UINT message, WPARAM key, int start_timer)
{
    if (start_timer && !SetTimer(hwnd, TIMER_ID, TIMER_MS, NULL)) return -1;
    WndProc(hwnd, message, key, 0);
    return KillTimer(hwnd, TIMER_ID) ? 1 : 0;
}

void qsr_test_cli_set_sample(void)
{
    InitState();
    safe_strcpy(g_state.callsign, sizeof(g_state.callsign), "N0TEST");
    safe_strcpy(g_state.date, sizeof(g_state.date), "2026-01-02");
    safe_strcpy(g_state.time_str, sizeof(g_state.time_str), "03:04");
    safe_strcpy(g_state.freq_mhz, sizeof(g_state.freq_mhz), "14.225.123");
}

void qsr_test_cli_prepare_new_qso(void)
{
    qsr_test_cli_set_sample();
    g_backend.mode = BACKEND_CLI;
    safe_strcpy(g_state.callsign, sizeof(g_state.callsign), "N0TST");
    safe_strcpy(g_state.date, sizeof(g_state.date), "2026-11-30");
    safe_strcpy(g_state.time_str, sizeof(g_state.time_str), "23:50");
    safe_strcpy(g_state.time_off, sizeof(g_state.time_off), "00:10");
}

int qsr_test_cli_set_field(const char *name, const char *value)
{
    if (!name || !value) return 0;
#define SET_FIELD(label, field) if (strcmp(name, label) == 0) { safe_strcpy(g_state.field, sizeof(g_state.field), value); return 1; }
    SET_FIELD("callsign", callsign)
    SET_FIELD("comment", comment)
    SET_FIELD("notes", notes)
    SET_FIELD("frequency", freq_mhz)
    SET_FIELD("grid", worked_grid)
    SET_FIELD("country", worked_country)
    SET_FIELD("cq_zone", worked_cq_zone)
    SET_FIELD("time_off", time_off)
    SET_FIELD("rst_sent", rst_sent)
    SET_FIELD("rst_received", rst_rcvd)
#undef SET_FIELD
    if (strcmp(name, "qth") == 0) {
        safe_strcpy(g_state.qth, sizeof(g_state.qth), value);
        g_state.lookup_field_manual[FIELD_QTH] = 1;
        return 1;
    }
    return 0;
}

void qsr_test_cli_set_comment(const char *value) { safe_strcpy(g_state.comment, sizeof(g_state.comment), value); }
void qsr_test_cli_set_notes(const char *value) { safe_strcpy(g_state.notes, sizeof(g_state.notes), value); }
int qsr_test_cli_build(char *cmd, size_t size, int is_update) { return BuildCliSaveCommand(cmd, size, is_update); }

int qsr_test_cli_load_qso_json(const char *json)
{
    char *qso = json_get_object(json, "qso");
    if (!qso) return 0;
    QsrQsoDetail *detail = (QsrQsoDetail *)calloc(1, sizeof(*detail));
    if (!detail) { free(qso); return 0; }
    int ok = ParseCliQso(qso, detail);
    if (ok) {
        ApplyLoadedQsoDetail((const char *)detail->local_id, detail);
        ApplyCliGridProvenance(qso);
    }
    free(detail);
    free(qso);
    return ok;
}

int qsr_test_grid_unverified(void) { return ImportedGridIsUnverified(); }

int qsr_test_cli_parse_list(const char *json, const char *local_id)
{
    for (int i = 0; ; i++) {
        const char *element = json_array_nth(json, i);
        if (!element) break;
        char *object = json_extract_object(element);
        if (!object) continue;
        RecentQso row = {0};
        int match = ParseCliSummary(object, &row) && strcmp(row.local_id, local_id) == 0;
        free(object);
        if (match) return row.callsign[0] && row.utc[0] && row.band[0] && row.mode[0];
    }
    return 0;
}

int qsr_test_cli_parse_summary(const char *json, QsrQsoSummary *output)
{
    if (!output) return 0;
    RecentQso row = {0};
    if (!ParseCliSummary(json, &row)) return 0;
    memset(output, 0, sizeof(*output));
#define COPY_ROW(field) safe_strcpy((char *)output->field, sizeof(output->field), row.field)
    COPY_ROW(utc); COPY_ROW(callsign); COPY_ROW(band); COPY_ROW(mode); COPY_ROW(rst_sent);
    COPY_ROW(rst_rcvd); COPY_ROW(country); COPY_ROW(grid); COPY_ROW(local_id);
#undef COPY_ROW
    return 1;
}

int qsr_test_cli_parse_lookup(const char *json, QsrLookupResult *output)
{
    if (!output) return 0;
    LookupResultMsg result = {0};
    ParseCliLookup(json, &result);
    memset(output, 0, sizeof(*output));
    output->has_data = result.has_data; output->not_found = result.not_found; output->cq_zone = result.cq_zone;
#define COPY_LOOKUP(field) safe_strcpy((char *)output->field, sizeof(output->field), result.field)
    COPY_LOOKUP(name); COPY_LOOKUP(qth); COPY_LOOKUP(grid); COPY_LOOKUP(country); COPY_LOOKUP(error_msg);
#undef COPY_LOOKUP
    return result.has_data || result.not_found;
}

void qsr_test_cli_parse_rig(const char *json, QsrRigStatus *output)
{
    RigPollResult result = {0};
    ParseCliRigStatus(json, &result);
    memset(output, 0, sizeof(*output));
    output->connected = result.connected;
#define COPY_RIG(field) safe_strcpy((char *)output->field, sizeof(output->field), result.field)
    COPY_RIG(freq_mhz); COPY_RIG(freq_display); COPY_RIG(band); COPY_RIG(mode);
#undef COPY_RIG
}

void qsr_test_cli_parse_weather(const char *json, QsrSpaceWeather *output)
{
    ApplyCliWeather(json);
    memset(output, 0, sizeof(*output));
    output->has_data = g_state.has_weather;
    output->k_index = g_state.k_index;
    output->solar_flux = g_state.solar_flux;
    output->sunspot_number = g_state.sunspot_number;
}
#endif

_Use_decl_annotations_
int WINAPI wWinMain(HINSTANCE hInstance, HINSTANCE hPrevInstance,
                    LPWSTR lpCmdLine, int nCmdShow)
{
    (void)hPrevInstance;
    (void)lpCmdLine;

    /* Initialize common controls (for visual styles if needed) */
    INITCOMMONCONTROLSEX icc = { sizeof(icc), ICC_STANDARD_CLASSES };
    InitCommonControlsEx(&icc);

    /* Initialize app state */
    InitState();
    InitBackend();

    /* Register window class */
    WNDCLASSEXW wc = {0};
    wc.cbSize        = sizeof(wc);
    wc.style         = CS_HREDRAW | CS_VREDRAW | CS_DBLCLKS;
    wc.lpfnWndProc   = WndProc;
    wc.hInstance      = hInstance;
    wc.hCursor       = LoadCursor(NULL, IDC_ARROW);
    wc.hbrBackground = NULL; /* We handle all painting */
    wc.lpszClassName = WINDOW_CLASS;
    wc.hIcon         = (HICON)LoadImageW(hInstance, MAKEINTRESOURCEW(IDI_APP_ICON),
                                         IMAGE_ICON,
                                         GetSystemMetrics(SM_CXICON),
                                         GetSystemMetrics(SM_CYICON),
                                         LR_DEFAULTCOLOR | LR_SHARED);
    if (!wc.hIcon) {
        wc.hIcon = LoadIcon(NULL, IDI_APPLICATION);
    }
    wc.hIconSm       = (HICON)LoadImageW(hInstance, MAKEINTRESOURCEW(IDI_APP_ICON),
                                         IMAGE_ICON,
                                         GetSystemMetrics(SM_CXSMICON),
                                         GetSystemMetrics(SM_CYSMICON),
                                         LR_DEFAULTCOLOR | LR_SHARED);
    if (!wc.hIconSm) {
        wc.hIconSm = LoadIcon(NULL, IDI_APPLICATION);
    }

    if (!RegisterClassExW(&wc)) {
        MessageBoxW(NULL, L"Failed to register window class",
                    APP_TITLE, MB_ICONERROR);
        return 1;
    }

    /* Calculate initial window size: 100 cols x 40 rows equivalent */
    int init_w = 1100;
    int init_h = 700;

    HWND hwnd = CreateWindowExW(
        0, WINDOW_CLASS, APP_TITLE,
        WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN,
        CW_USEDEFAULT, CW_USEDEFAULT, init_w, init_h,
        NULL, NULL, hInstance, NULL);

    if (!hwnd) {
        MessageBoxW(NULL, L"Failed to create window",
                    APP_TITLE, MB_ICONERROR);
        return 1;
    }

    ShowWindow(hwnd, nCmdShow);
    UpdateWindow(hwnd);

    /* Message loop */
    MSG msg;
    while (GetMessageW(&msg, NULL, 0, 0)) {
        TranslateMessage(&msg);
        DispatchMessageW(&msg);
    }

    return (int)msg.wParam;
}
