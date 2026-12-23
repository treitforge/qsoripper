#include <windows.h>
#include <stdio.h>
#include <string.h>
#include "extra_editor.h"
#include "conflict_editor.h"
#include "upload_review.h"

static int phase;
static int upload_phase;
static VOID CALLBACK drive_upload(HWND owner, UINT msg, UINT_PTR id, DWORD time)
{
    (void)owner; (void)msg; (void)id; (void)time;
    if (upload_phase == 0) {
        HWND window = FindWindowW(L"QsoRipperUploadReview", NULL);
        if (!window) return;
        SendMessageW(window, WM_COMMAND, MAKEWPARAM(403, BN_CLICKED), 0);
        if (!IsWindow(window)) { upload_phase = -1; return; }
        SetWindowTextW(GetDlgItem(window, 402), L"  verified-logid  ");
        upload_phase = 1;
        PostMessageW(window, WM_COMMAND, MAKEWPARAM(403, BN_CLICKED), 0);
    } else if (upload_phase == 1) {
        HWND confirm = FindWindowW(L"#32770", L"Confirm upload result");
        if (!confirm) return;
        upload_phase = 2;
        PostMessageW(confirm, WM_COMMAND, IDYES, 0);
    }
}
static VOID CALLBACK drive(HWND owner, UINT msg, UINT_PTR id, DWORD time)
{
    (void)owner; (void)msg; (void)id; (void)time;
    HWND window = FindWindowW(phase < 2 ? L"QsoRipperExtraFieldsEditor" :
                              phase == 2 ? L"QsoRipperConflictEditor" : L"QsoRipperUploadReview", NULL);
    if (!window) return;
    if (phase == 0) {
        HWND value = GetDlgItem(window, 102);
        SendMessageW(value, EM_SETSEL, 0, -1);
        SendMessageW(value, EM_REPLACESEL, TRUE, (LPARAM)L"  value\r\nOTHER=\x96ea  ");
        SendMessageW(window, WM_COMMAND, MAKEWPARAM(105, BN_CLICKED), 0);
    } else if (phase == 1) {
        HWND value = GetDlgItem(window, 102);
        SendMessageW(value, EM_SETSEL, 0, -1);
        SendMessageW(value, EM_REPLACESEL, TRUE, (LPARAM)L"discard");
        SendMessageW(window, WM_COMMAND, MAKEWPARAM(106, BN_CLICKED), 0);
    } else if (phase == 2) {
        SendMessageW(window, WM_COMMAND, MAKEWPARAM(307, BN_CLICKED), 0);
        if (!IsWindow(window)) { phase = -1; return; }
        SendMessageW(window, WM_COMMAND, MAKEWPARAM(305, BN_CLICKED), 0);
        SendMessageW(window, WM_COMMAND, MAKEWPARAM(307, BN_CLICKED), 0);
    } else if (phase == 3) {
        if (IsWindowEnabled(GetDlgItem(window, 403)) || IsWindowEnabled(GetDlgItem(window, 404))) { phase = -1; return; }
        SendMessageW(window, WM_COMMAND, MAKEWPARAM(403, BN_CLICKED), 0);
        if (!IsWindow(window)) { phase = -1; return; }
        SendMessageW(window, WM_COMMAND, MAKEWPARAM(405, BN_CLICKED), 0);
    }
    phase++;
}

int main(void)
{
    HWND owner = CreateWindowExW(0, L"STATIC", L"test", WS_OVERLAPPEDWINDOW,
                                 0, 0, 100, 100, NULL, NULL, GetModuleHandleW(NULL), NULL);
    if (!owner) return 1;
    ExtraMap map = {0};
    if (!extra_map_append(&map, "APP_TEST", 8, "old", 3)) return 2;
    if (!extra_map_append(&map, "OLD KEY=1", 9, "legacy", 6)) return 8;
    if (!extra_map_append(&map, "", 0, "empty key", 9)) return 9;
    SetTimer(owner, 1, 20, drive);
    if (extra_editor_show(owner, &map) != 1 || phase != 1) return 3;
    const char expected[] = "  value\r\nOTHER=\xe9\x9b\xaa  ";
    if (map.count != 3 || map.items[0].value_len != sizeof(expected)-1 ||
        memcmp(map.items[0].value, expected, sizeof(expected)-1)) return 4;
    if (map.items[1].key_len != 9 || memcmp(map.items[1].key, "OLD KEY=1", 9) ||
        map.items[2].key_len != 0) return 10;
    if (extra_editor_show(owner, &map) != 0 || phase != 2) return 5;
    if (map.items[0].value_len != sizeof(expected)-1 || memcmp(map.items[0].value, expected, sizeof(expected)-1)) return 6;
    ConflictGroup group = {L"field", L"original", L"current", L"draft"};
    uint32_t choice = 0;
    if (conflict_editor_show(owner, &group, 1, &choice) != 1 || phase != 3 || choice != 1) return 7;
    UploadReviewItem inflight = {L"QRZ | K1TEST | in flight", 1, 1};
    UploadReviewItem qrz = {L"QRZ | K1TEST | unknown", 1, 2};
    UploadReviewItem lotw = {L"LoTW | K1TEST | unknown", 2, 2};
    if (upload_review_validate(&inflight, 1, L"verified") ||
        upload_review_validate(&qrz, 1, L" \t") || !upload_review_validate(&qrz, 1, L"verified") ||
        !upload_review_validate(&qrz, 2, L"") || !upload_review_validate(&lotw, 1, L"") ||
        upload_review_validate(&lotw, 99, L"")) return 11;
    UploadReviewChoice review = {0};
    if (upload_review_show(owner, &inflight, 1, &review) != 0 || phase != 4) return 12;
    KillTimer(owner, 1);
    SetTimer(owner, 2, 20, drive_upload);
    if (upload_review_show(owner, &qrz, 1, &review) != 1 || upload_phase != 2 ||
        review.selected != 0 || review.action != 1 || wcscmp(review.qrz_logid, L"verified-logid")) return 13;
    KillTimer(owner, 2);
    extra_map_free(&map);
    DestroyWindow(owner);
    puts("PASS: Win32 editor dialogs");
    return 0;
}
