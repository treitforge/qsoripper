#include "conflict_editor.h"
#include <stdlib.h>

enum { ID_GROUP = 301, ID_ORIGINAL, ID_CURRENT, ID_DRAFT, ID_KEEP_CURRENT, ID_KEEP_DRAFT, ID_RESOLVE, ID_CANCEL, ID_HINT };
typedef struct {
    const ConflictGroup *groups;
    size_t count, selected;
    uint32_t *choices;
    HWND window, list, original, current, draft, hint;
    int result;
} ConflictDialog;

static HWND control(HWND parent, const wchar_t *class_name, const wchar_t *text,
                    DWORD style, int x, int y, int width, int height, int id)
{
    HWND child = CreateWindowExW(0, class_name, text, WS_CHILD | WS_VISIBLE | style,
        x, y, width, height, parent, (HMENU)(INT_PTR)id, GetModuleHandleW(NULL), NULL);
    if (child) SendMessageW(child, WM_SETFONT, (WPARAM)GetStockObject(DEFAULT_GUI_FONT), TRUE);
    return child;
}

static void show_group(ConflictDialog *dialog, size_t index)
{
    if (index >= dialog->count) return;
    dialog->selected = index;
    const ConflictGroup *group = &dialog->groups[index];
    SetWindowTextW(dialog->original, group->original);
    SetWindowTextW(dialog->current, group->current);
    SetWindowTextW(dialog->draft, group->draft);
    SendDlgItemMessageW(dialog->window, ID_KEEP_CURRENT, BM_SETCHECK,
                        dialog->choices[index] == 1 ? BST_CHECKED : BST_UNCHECKED, 0);
    SendDlgItemMessageW(dialog->window, ID_KEEP_DRAFT, BM_SETCHECK,
                        dialog->choices[index] == 2 ? BST_CHECKED : BST_UNCHECKED, 0);
    SetWindowTextW(dialog->hint, L"Choose Current or Draft for each group. The original is shown for comparison.");
}

static LRESULT CALLBACK conflict_proc(HWND window, UINT message, WPARAM wparam, LPARAM lparam)
{
    ConflictDialog *dialog = (ConflictDialog *)GetWindowLongPtrW(window, GWLP_USERDATA);
    if (message == WM_NCCREATE) {
        dialog = (ConflictDialog *)((CREATESTRUCTW *)lparam)->lpCreateParams;
        dialog->window = window;
        SetWindowLongPtrW(window, GWLP_USERDATA, (LONG_PTR)dialog);
    }
    if (!dialog) return DefWindowProcW(window, message, wparam, lparam);
    switch (message) {
    case WM_CREATE:
        control(window, L"STATIC", L"Conflicting groups", 0, 12, 10, 170, 20, 0);
        dialog->list = control(window, L"LISTBOX", L"", WS_TABSTOP | WS_BORDER | WS_VSCROLL | LBS_NOTIFY, 12, 32, 170, 315, ID_GROUP);
        control(window, L"STATIC", L"Original", 0, 195, 10, 440, 20, 0);
        dialog->original = control(window, L"EDIT", L"", WS_TABSTOP | WS_BORDER | WS_VSCROLL | ES_MULTILINE | ES_AUTOVSCROLL | ES_READONLY, 195, 32, 440, 65, ID_ORIGINAL);
        control(window, L"STATIC", L"Current", 0, 195, 104, 440, 20, 0);
        dialog->current = control(window, L"EDIT", L"", WS_TABSTOP | WS_BORDER | WS_VSCROLL | ES_MULTILINE | ES_AUTOVSCROLL | ES_READONLY, 195, 126, 440, 65, ID_CURRENT);
        control(window, L"STATIC", L"Draft", 0, 195, 198, 440, 20, 0);
        dialog->draft = control(window, L"EDIT", L"", WS_TABSTOP | WS_BORDER | WS_VSCROLL | ES_MULTILINE | ES_AUTOVSCROLL | ES_READONLY, 195, 220, 440, 65, ID_DRAFT);
        SendMessageW(dialog->original, EM_SETLIMITTEXT, 16u * 1024u * 1024u, 0);
        SendMessageW(dialog->current, EM_SETLIMITTEXT, 16u * 1024u * 1024u, 0);
        SendMessageW(dialog->draft, EM_SETLIMITTEXT, 16u * 1024u * 1024u, 0);
        control(window, L"BUTTON", L"Use current", WS_TABSTOP | BS_AUTORADIOBUTTON | WS_GROUP, 195, 296, 135, 24, ID_KEEP_CURRENT);
        control(window, L"BUTTON", L"Use draft", WS_TABSTOP | BS_AUTORADIOBUTTON, 340, 296, 135, 24, ID_KEEP_DRAFT);
        dialog->hint = control(window, L"STATIC", L"", 0, 12, 356, 623, 38, ID_HINT);
        control(window, L"BUTTON", L"Resolve", WS_TABSTOP | BS_DEFPUSHBUTTON, 453, 405, 85, 29, ID_RESOLVE);
        control(window, L"BUTTON", L"Cancel", WS_TABSTOP | BS_PUSHBUTTON, 550, 405, 85, 29, ID_CANCEL);
        if (!dialog->list || !dialog->original || !dialog->current || !dialog->draft || !dialog->hint) return -1;
        for (size_t i = 0; i < dialog->count; ++i)
            SendMessageW(dialog->list, LB_ADDSTRING, 0, (LPARAM)dialog->groups[i].label);
        SendMessageW(dialog->list, LB_SETCURSEL, 0, 0);
        show_group(dialog, 0);
        return 0;
    case WM_COMMAND: {
        int id = LOWORD(wparam), notification = HIWORD(wparam);
        if (id == ID_GROUP && notification == LBN_SELCHANGE) {
            LRESULT selection = SendMessageW(dialog->list, LB_GETCURSEL, 0, 0);
            if (selection != LB_ERR) show_group(dialog, (size_t)selection);
        } else if (id == ID_KEEP_CURRENT && notification == BN_CLICKED) {
            dialog->choices[dialog->selected] = 1;
        } else if (id == ID_KEEP_DRAFT && notification == BN_CLICKED) {
            dialog->choices[dialog->selected] = 2;
        } else if (id == ID_RESOLVE && notification == BN_CLICKED) {
            for (size_t i = 0; i < dialog->count; ++i) {
                if (dialog->choices[i] != 1 && dialog->choices[i] != 2) {
                    SendMessageW(dialog->list, LB_SETCURSEL, (WPARAM)i, 0);
                    show_group(dialog, i);
                    SetWindowTextW(dialog->hint, L"Choose Current or Draft for every group before resolving.");
                    return 0;
                }
            }
            dialog->result = 1;
            DestroyWindow(window);
        } else if (id == ID_CANCEL && notification == BN_CLICKED) DestroyWindow(window);
        return 0;
    }
    case WM_CLOSE:
        DestroyWindow(window);
        return 0;
    default:
        return DefWindowProcW(window, message, wparam, lparam);
    }
}

int conflict_editor_show(HWND owner, const ConflictGroup *groups, size_t count, uint32_t *choices)
{
    static const wchar_t class_name[] = L"QsoRipperConflictEditor";
    if (!groups || !count || !choices) return -1;
    WNDCLASSW wc = {0};
    wc.lpfnWndProc = conflict_proc;
    wc.hInstance = GetModuleHandleW(NULL);
    wc.hCursor = LoadCursorW(NULL, IDC_ARROW);
    wc.hbrBackground = (HBRUSH)(COLOR_WINDOW + 1);
    wc.lpszClassName = class_name;
    if (!RegisterClassW(&wc) && GetLastError() != ERROR_CLASS_ALREADY_EXISTS) return -1;
    ConflictDialog dialog = {0};
    dialog.groups = groups; dialog.count = count; dialog.choices = choices;
    HWND window = CreateWindowExW(WS_EX_DLGMODALFRAME, class_name, L"Resolve QSO changes",
        WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU, CW_USEDEFAULT, CW_USEDEFAULT, 665, 480,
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
