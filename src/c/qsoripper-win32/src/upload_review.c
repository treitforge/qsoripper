#include "upload_review.h"
#include <wchar.h>

enum { ID_ITEMS = 401, ID_LOGID, ID_UPLOADED, ID_RETRY, ID_CANCEL, ID_HINT };

typedef struct {
    HWND window, list, logid, hint;
    const UploadReviewItem *items;
    size_t count, selected;
    UploadReviewChoice *choice;
    int result;
} UploadReviewDialog;

int upload_review_validate(const UploadReviewItem *item, int action, const wchar_t *logid)
{
    if (!item || item->state != 2 || (item->provider != 1 && item->provider != 2) ||
        (action != 1 && action != 2)) return 0;
    if (action == 1 && item->provider == 1) {
        if (!logid) return 0;
        while (*logid == L' ' || *logid == L'\t' || *logid == L'\r' || *logid == L'\n') ++logid;
        return *logid != 0;
    }
    return 1;
}

static HWND control(HWND parent, const wchar_t *class_name, const wchar_t *text,
                    DWORD style, int x, int y, int width, int height, int id)
{
    HWND child = CreateWindowExW(0, class_name, text, WS_CHILD | WS_VISIBLE | style,
        x, y, width, height, parent, (HMENU)(INT_PTR)id, GetModuleHandleW(NULL), NULL);
    if (child) SendMessageW(child, WM_SETFONT, (WPARAM)GetStockObject(DEFAULT_GUI_FONT), TRUE);
    return child;
}

static void select_item(UploadReviewDialog *dialog, size_t index)
{
    if (index >= dialog->count) return;
    dialog->selected = index;
    const UploadReviewItem *item = &dialog->items[index];
    int can_resolve = item->state == 2 && (item->provider == 1 || item->provider == 2);
    EnableWindow(GetDlgItem(dialog->window, ID_UPLOADED), can_resolve);
    EnableWindow(GetDlgItem(dialog->window, ID_RETRY), can_resolve);
    EnableWindow(dialog->logid, item->state == 2 && item->provider == 1);
    SetWindowTextW(dialog->logid, L"");
    SetWindowTextW(dialog->hint, item->state == 1
        ? L"The upload is still in progress. Wait until it finishes before resolving it."
        : can_resolve ? L"Check the provider log first. These choices do not send an upload."
        : L"This upload cannot be resolved by this version of QsoRipper.");
}

static LRESULT CALLBACK review_proc(HWND window, UINT message, WPARAM wparam, LPARAM lparam)
{
    UploadReviewDialog *dialog = (UploadReviewDialog *)GetWindowLongPtrW(window, GWLP_USERDATA);
    if (message == WM_NCCREATE) {
        dialog = (UploadReviewDialog *)((CREATESTRUCTW *)lparam)->lpCreateParams;
        dialog->window = window;
        SetWindowLongPtrW(window, GWLP_USERDATA, (LONG_PTR)dialog);
    }
    if (!dialog) return DefWindowProcW(window, message, wparam, lparam);
    switch (message) {
    case WM_CREATE:
        control(window, L"STATIC", L"&Unresolved uploads", 0, 12, 10, 600, 20, 0);
        dialog->list = control(window, L"LISTBOX", L"", WS_TABSTOP | WS_BORDER | WS_VSCROLL | WS_HSCROLL | LBS_NOTIFY,
                               12, 32, 630, 210, ID_ITEMS);
        control(window, L"STATIC", L"QRZ &LOGID (required when marked uploaded)", 0, 12, 250, 380, 20, 0);
        dialog->logid = control(window, L"EDIT", L"", WS_TABSTOP | WS_BORDER | ES_AUTOHSCROLL,
                                12, 274, 630, 25, ID_LOGID);
        if (dialog->logid) SendMessageW(dialog->logid, EM_SETLIMITTEXT, 1024, 0);
        dialog->hint = control(window, L"STATIC", L"", 0, 12, 307, 630, 38, ID_HINT);
        control(window, L"BUTTON", L"&Already uploaded", WS_TABSTOP | BS_PUSHBUTTON, 12, 355, 155, 30, ID_UPLOADED);
        control(window, L"BUTTON", L"&Not uploaded - allow retry", WS_TABSTOP | BS_PUSHBUTTON, 178, 355, 205, 30, ID_RETRY);
        control(window, L"BUTTON", L"&Cancel", WS_TABSTOP | BS_PUSHBUTTON, 557, 355, 85, 30, ID_CANCEL);
        if (!dialog->list || !dialog->logid || !dialog->hint) return -1;
        for (size_t i = 0; i < dialog->count; ++i)
            SendMessageW(dialog->list, LB_ADDSTRING, 0, (LPARAM)dialog->items[i].label);
        SendMessageW(dialog->list, LB_SETHORIZONTALEXTENT, 1600, 0);
        SendMessageW(dialog->list, LB_SETCURSEL, 0, 0);
        select_item(dialog, 0);
        return 0;
    case WM_COMMAND: {
        int id = LOWORD(wparam), notification = HIWORD(wparam);
        if (id == ID_ITEMS && notification == LBN_SELCHANGE) {
            LRESULT selection = SendMessageW(dialog->list, LB_GETCURSEL, 0, 0);
            if (selection != LB_ERR) select_item(dialog, (size_t)selection);
        } else if ((id == ID_UPLOADED || id == ID_RETRY) && notification == BN_CLICKED) {
            int action = id == ID_UPLOADED ? 1 : 2;
            wchar_t logid[1025] = {0};
            GetWindowTextW(dialog->logid, logid, 1025);
            const UploadReviewItem *item = &dialog->items[dialog->selected];
            if (!upload_review_validate(item, action, logid)) {
                SetWindowTextW(dialog->hint, L"For QRZ, enter the LOGID from the provider log before marking it uploaded.");
                SetFocus(dialog->logid);
                return 0;
            }
            const wchar_t *confirm = action == 1
                ? L"Have you verified that this exact QSO was uploaded to the selected provider?"
                : L"Have you verified that this exact QSO was not uploaded? A later sync may retry it automatically.";
            if (MessageBoxW(window, confirm, L"Confirm upload result", MB_YESNO | MB_ICONQUESTION | MB_DEFBUTTON2) != IDYES) return 0;
            dialog->choice->selected = dialog->selected;
            dialog->choice->action = action;
            if (item->provider == 1 && action == 1) {
                const wchar_t *start = logid;
                while (*start == L' ' || *start == L'\t' || *start == L'\r' || *start == L'\n') ++start;
                size_t length = wcslen(start);
                if (length > 1024) length = 1024;
                wmemcpy(dialog->choice->qrz_logid, start, length);
                dialog->choice->qrz_logid[length] = 0;
                while (length && (dialog->choice->qrz_logid[length - 1] == L' ' ||
                    dialog->choice->qrz_logid[length - 1] == L'\t' ||
                    dialog->choice->qrz_logid[length - 1] == L'\r' || dialog->choice->qrz_logid[length - 1] == L'\n'))
                    dialog->choice->qrz_logid[--length] = 0;
            }
            dialog->result = 1;
            DestroyWindow(window);
        } else if (id == ID_CANCEL && notification == BN_CLICKED) DestroyWindow(window);
        return 0;
    }
    case WM_CLOSE: DestroyWindow(window); return 0;
    default: return DefWindowProcW(window, message, wparam, lparam);
    }
}

int upload_review_show(HWND owner, const UploadReviewItem *items, size_t count, UploadReviewChoice *choice)
{
    static const wchar_t class_name[] = L"QsoRipperUploadReview";
    if (!items || !count || !choice) return -1;
    WNDCLASSW wc = {0};
    wc.lpfnWndProc = review_proc;
    wc.hInstance = GetModuleHandleW(NULL);
    wc.hCursor = LoadCursorW(NULL, IDC_ARROW);
    wc.hbrBackground = (HBRUSH)(COLOR_WINDOW + 1);
    wc.lpszClassName = class_name;
    if (!RegisterClassW(&wc) && GetLastError() != ERROR_CLASS_ALREADY_EXISTS) return -1;
    UploadReviewDialog dialog = {0};
    dialog.items = items; dialog.count = count; dialog.choice = choice;
    HWND window = CreateWindowExW(WS_EX_DLGMODALFRAME, class_name, L"Review unresolved uploads",
        WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU, CW_USEDEFAULT, CW_USEDEFAULT, 675, 435,
        owner, NULL, wc.hInstance, &dialog);
    if (!window) return -1;
    EnableWindow(owner, FALSE);
    ShowWindow(window, SW_SHOW);
    SetFocus(dialog.list);
    MSG msg;
    while (IsWindow(window)) {
        int result = GetMessageW(&msg, NULL, 0, 0);
        if (result <= 0) { if (result == 0) PostQuitMessage((int)msg.wParam); break; }
        if (msg.message == WM_KEYDOWN && msg.wParam == VK_ESCAPE && GetAncestor(msg.hwnd, GA_ROOT) == window) {
            DestroyWindow(window); continue;
        }
        if (!IsDialogMessageW(window, &msg)) { TranslateMessage(&msg); DispatchMessageW(&msg); }
    }
    EnableWindow(owner, TRUE);
    SetForegroundWindow(owner);
    return dialog.result;
}
