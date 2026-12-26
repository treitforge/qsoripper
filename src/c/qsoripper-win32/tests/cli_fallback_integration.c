#include <windows.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#include "json_parser.h"
#include "extra_fields.h"

void qsr_test_set_cli_path(const WCHAR *path);
char *qsr_test_run_qr_command(const char *args);
char *qsr_test_run_qr_command_input(const char *args, const unsigned char *bytes, size_t length);
void qsr_test_cli_prepare_new_qso(void);
int qsr_test_cli_set_field(const char *name, const char *value);
int qsr_test_cli_build(char *cmd, size_t size, int is_update);
int qsr_test_cli_saved_operation(const char *json, const char *expected);
int qsr_test_cli_load_qso_json(const char *json);
int qsr_test_cli_parse_list(const char *json, const char *local_id);

static char endpoint[64];

static int dedicated_loopback(const char *value)
{
    const char prefix[] = "http://127.0.0.1:";
    if (strncmp(value, prefix, sizeof(prefix) - 1) != 0) return 0;
    const char *digits = value + sizeof(prefix) - 1;
    size_t length = strlen(digits);
    if (length == 0 || length > 5 || strspn(digits, "0123456789") != length) return 0;
    unsigned long port = strtoul(digits, NULL, 10);
    return port > 0 && port <= 65535 && port != 50051 && port != 50052;
}

static int absolute_path(const WCHAR *path)
{
    return path[0] && path[1] == L':' && path[2] == L'\\';
}

static int has_test_marker(const WCHAR *config)
{
    WCHAR marker[MAX_PATH];
    if (!absolute_path(config) || wcscpy_s(marker, MAX_PATH, config) != 0) return 0;
    WCHAR *filename = wcsrchr(marker, L'\\') + 1;
    if (wcscpy_s(filename, MAX_PATH - (size_t)(filename - marker), L".qsoripper-ffi-isolated-test") != 0)
        return 0;
    DWORD attributes = GetFileAttributesW(marker);
    if (attributes == INVALID_FILE_ATTRIBUTES ||
        (attributes & (FILE_ATTRIBUTE_DIRECTORY | FILE_ATTRIBUTE_REPARSE_POINT))) return 0;
    HANDLE file = CreateFileW(marker, GENERIC_READ, FILE_SHARE_READ, NULL, OPEN_EXISTING, 0, NULL);
    if (file == INVALID_HANDLE_VALUE) return 0;
    const char expected[] = "QSORIPPER_FFI_ISOLATED_TEST_V1";
    char bytes[sizeof(expected)];
    DWORD length = 0;
    BOOL read_ok = ReadFile(file, bytes, (DWORD)sizeof(bytes), &length, NULL);
    CloseHandle(file);
    return read_ok && length == sizeof(expected) - 1 && memcmp(bytes, expected, length) == 0;
}

static char *run_cli(const char *args)
{
    char command[8192];
    int length = snprintf(command, sizeof(command), "--endpoint %s %s", endpoint, args);
    if (length < 0 || (size_t)length >= sizeof(command)) return NULL;
    return qsr_test_run_qr_command(command);
}

static char *run_cli_input(const char *args, const unsigned char *bytes, size_t length)
{
    char command[8192];
    int count = snprintf(command, sizeof(command), "--endpoint %s %s", endpoint, args);
    if (count < 0 || (size_t)count >= sizeof(command)) return NULL;
    return qsr_test_run_qr_command_input(command, bytes, length);
}

static int value_equals(const char *object, const char *key, const char *expected)
{
    char *value = json_get_string(object, key);
    int matches = value && strcmp(value, expected) == 0;
    free(value);
    return matches;
}

static int value_absent(const char *object, const char *key)
{
    char *value = json_get_string(object, key);
    int absent = value == NULL;
    free(value);
    return absent;
}

static int flag_off(const char *object, const char *key)
{
    return value_absent(object, key) || value_equals(object, key, "false");
}

static int runtime_credentials_absent(const char *runtime)
{
    const char *keys[] = {
        "QSORIPPER_QRZ_XML_USERNAME",
        "QSORIPPER_QRZ_XML_PASSWORD",
        "QSORIPPER_QRZ_LOGBOOK_API_KEY"
    };
    unsigned checked = 0;
    /* The runtime snapshot has multiple arrays. Locate the values array by name. */
    const char *values = strstr(runtime, "\"values\":");
    if (!values) return 0;
    for (int i = 0; ; i++) {
        const char *element = json_array_nth(values, i);
        if (!element) break;
        char *entry = json_extract_object(element);
        if (!entry) return 0;
        for (size_t k = 0; k < sizeof(keys) / sizeof(keys[0]); k++) {
            if (value_equals(entry, "key", keys[k]) && flag_off(entry, "hasValue")) {
                checked |= 1u << k;
            }
        }
        free(entry);
    }
    return checked == 7u;
}

static int safe_engine(const WCHAR *expected_config)
{
    char config[MAX_PATH * 4];
    if (!has_test_marker(expected_config) ||
        !WideCharToMultiByte(CP_UTF8, 0, expected_config, -1, config, (int)sizeof(config), NULL, NULL))
        return 0;

    char *response = run_cli("setup --status --json");
    char *setup = json_get_object(response, "status");
    char *sync = json_get_object(setup, "syncConfig");
    char *ingest = json_get_object(setup, "wsjtxIngestStatus");
    char *station = json_get_object(setup, "stationProfile");
    char *runtime = run_cli("config --json");
    int verified = setup && sync && ingest && station && runtime &&
        value_equals(setup, "configPath", config) &&
        value_equals(setup, "configFileExists", "true") &&
        value_equals(station, "stationCallsign", "K7TST") &&
        value_absent(setup, "qrzXmlUsername") &&
        flag_off(setup, "hasQrzXmlPassword") && flag_off(setup, "hasQrzLogbookApiKey") &&
        flag_off(sync, "autoSyncEnabled") && flag_off(ingest, "enabled") &&
        flag_off(ingest, "running") && flag_off(ingest, "udpRunning") && flag_off(ingest, "adifTailRunning") &&
        value_equals(runtime, "activeStorageBackend", "memory") && runtime_credentials_absent(runtime);
    free(runtime);
    free(station);
    free(ingest);
    free(sync);
    free(setup);
    free(response);
    return verified;
}

static int empty_array(const char *json)
{
    if (!json) return 0;
    const char *p = json + strspn(json, " \r\n\t");
    if (*p++ != '[') return 0;
    p += strspn(p, " \r\n\t");
    if (*p++ != ']') return 0;
    return p[strspn(p, " \r\n\t")] == '\0';
}

#define CHECK(condition, message) do { \
    if (!(condition)) { fprintf(stderr, "%s\n", message); goto cleanup; } \
} while (0)

static int round_trip(void)
{
    const char comment[] = "Test \"caf\xc3\xa9\"\\";
    char command[4096];
    char *initial = NULL, *saved = NULL, *list = NULL, *row = NULL, *id = NULL;
    char *get = NULL, *edited = NULL, *updated = NULL, *qso = NULL, *deleted = NULL, *final = NULL;
    char *base = NULL, *operation = NULL, *ack = NULL;
    unsigned char *frame = NULL;
    size_t frame_len = 0;
    ExtraMap fields = {0};
    int result = 1;

    initial = run_cli("list --limit 2 --json");
    CHECK(empty_array(initial), "Expected an empty test log.");
    qsr_test_cli_prepare_new_qso();
    CHECK(qsr_test_cli_set_field("comment", comment), "Cannot set the test comment.");
    CHECK(qsr_test_cli_set_field("notes", "--endpoint"), "Cannot set the test notes.");
    CHECK(qsr_test_cli_set_field("frequency", "14.225.003"), "Cannot set test frequency.");
    CHECK(qsr_test_cli_set_field("grid", "CN87"), "Cannot set the test grid.");
    CHECK(qsr_test_cli_set_field("country", "United States"), "Cannot set the test country.");
    CHECK(qsr_test_cli_set_field("cq_zone", "3"), "Cannot set the test CQ zone.");
    CHECK(qsr_test_cli_build(command, sizeof(command), 0), "Cannot build the fallback log command.");
    CHECK(extra_frame_encode("", 0, 1, &fields, &frame, &frame_len), "Cannot prepare the protected create.");
    saved = run_cli_input(command, frame, frame_len);
    free(frame);
    frame = NULL;
    CHECK(qsr_test_cli_saved_operation(saved, NULL), "Fallback log command failed.");
    operation = json_get_string(saved, "operationId");
    CHECK(operation, "Missing create operation ID.");
    snprintf(command, sizeof(command), "pending-ack %s", operation);
    ack = run_cli(command);
    CHECK(ack && value_equals(ack, "status", "acknowledged") &&
          value_equals(ack, "operationId", operation), "Could not acknowledge the protected create.");

    list = run_cli("list --limit 2 --json");
    CHECK(list && !json_array_nth(list, 1), "Expected one synthetic test record.");
    row = json_extract_object(json_array_nth(list, 0));
    id = json_get_string(row, "localId");
    CHECK(id && *id && strspn(id, "0123456789abcdefABCDEF-") == strlen(id), "Expected a valid test record ID.");
    CHECK(value_equals(saved, "localId", id), "The saved ID does not match the listed record.");
    CHECK(value_equals(row, "comment", comment), "The original comment did not round trip.");
    CHECK(qsr_test_cli_parse_list(list, id), "The fallback did not parse the synthetic list row.");
    snprintf(command, sizeof(command), "get %s --json", id);
    get = run_cli(command);
    CHECK(get && qsr_test_cli_load_qso_json(get), "The fallback did not load the get response.");
    base = json_get_object(get, "qso");
    CHECK(base && extra_frame_encode(base, strlen(base), 0, &fields, &frame, &frame_len), "Cannot prepare the protected edit.");
    CHECK(qsr_test_cli_set_field("comment", ""), "Cannot clear the test comment.");
    CHECK(qsr_test_cli_set_field("callsign", "N1TST"), "Cannot change the test callsign.");
    CHECK(qsr_test_cli_build(command, sizeof(command), 1), "Cannot build the fallback update command.");
    edited = run_cli_input(command, frame, frame_len);
    CHECK(edited, "Fallback update command failed.");

    snprintf(command, sizeof(command), "get %s --json", id);
    updated = run_cli(command);
    qso = json_get_object(updated, "qso");
    CHECK(qso && value_equals(qso, "workedCallsign", "N1TST"), "The changed callsign was not saved.");
    CHECK(value_absent(qso, "comment") || value_equals(qso, "comment", ""), "The comment was not cleared.");
    CHECK(value_equals(qso, "notes", "--endpoint"), "The literal notes option was not preserved.");
    CHECK(value_equals(qso, "frequencyHz", "14225003"), "Exact frequency was not preserved.");
    CHECK(value_equals(qso, "workedGrid", "CN87") &&
          value_equals(qso, "workedCountry", "United States"), "Station details were not preserved.");
    CHECK(value_equals(qso, "workedCqZone", "3"), "The CQ zone was not preserved.");
    CHECK(value_equals(qso, "utcEndTimestamp", "2026-12-01T00:10:00Z"), "The overnight contact has the wrong end time.");

    snprintf(command, sizeof(command), "delete %s", id);
    deleted = run_cli(command);
    CHECK(deleted, "Fallback delete command failed.");
    final = run_cli("list --limit 2 --json");
    CHECK(empty_array(final), "The deleted record is still visible.");
    puts("Win32 CLI fallback round trip passed.");
    result = 0;

cleanup:
    free(ack); free(operation); free(frame); free(base); extra_map_free(&fields);
    free(final); free(deleted); free(qso); free(updated); free(edited); free(get);
    free(id); free(row); free(list); free(saved); free(initial);
    return result;
}

int main(void)
{
    DWORD endpoint_size = GetEnvironmentVariableA("QSORIPPER_WIN32_CLI_TEST_ENDPOINT", endpoint, sizeof(endpoint));
    if (endpoint_size == 0 && GetLastError() == ERROR_ENVVAR_NOT_FOUND) return 77;
    WCHAR cli[MAX_PATH], config[MAX_PATH];
    DWORD cli_size = GetEnvironmentVariableW(L"QSORIPPER_WIN32_CLI_TEST_EXE", cli, MAX_PATH);
    DWORD config_size = GetEnvironmentVariableW(L"QSORIPPER_WIN32_CLI_TEST_CONFIG", config, MAX_PATH);
    if (endpoint_size == 0 || endpoint_size >= sizeof(endpoint) || !dedicated_loopback(endpoint) ||
        cli_size == 0 || cli_size >= MAX_PATH || !absolute_path(cli) ||
        config_size == 0 || config_size >= MAX_PATH || !absolute_path(config)) {
        fputs("Set the CLI, config, and dedicated loopback endpoint for this test.\n", stderr);
        return 1;
    }
    qsr_test_set_cli_path(cli);
    if (!safe_engine(config)) {
        fputs("The engine did not pass isolation checks. No test records were written.\n", stderr);
        return 1;
    }
    /* Keep the protected create journal in the marked test directory. */
    wcsrchr(config, L'\\')[1] = L'\0';
    if (!SetEnvironmentVariableW(L"LOCALAPPDATA", config)) {
        fputs("Cannot isolate the pending QSO journal.\n", stderr);
        return 1;
    }
    return round_trip();
}
