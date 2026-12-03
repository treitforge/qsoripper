#include "extra_editor.h"
#include <limits.h>
#include <stdint.h>
#include <stdlib.h>
#include <string.h>

enum { ID_LIST = 100, ID_KEY, ID_VALUE, ID_ADD, ID_REMOVE, ID_APPLY, ID_CANCEL, ID_HINT };

typedef struct {
    ExtraMap draft;
    const ExtraMap *original;
    HWND window, list, key, value, hint;
    size_t selected;
    int updating, key_dirty, value_dirty, changed, has_selection, uneditable, result;
} Editor;

static wchar_t *to_wide(const char *text, size_t length)
{
    if (length > INT_MAX || memchr(text, 0, length)) return NULL;
    if (!length) return calloc(1, sizeof(wchar_t));
    int count = MultiByteToWideChar(CP_UTF8, MB_ERR_INVALID_CHARS, text, (int)length, NULL, 0);
    if (!count) return NULL;
    wchar_t *wide = calloc((size_t)count + 1, sizeof(*wide));
    if (!wide) return NULL;
    if (!MultiByteToWideChar(CP_UTF8, MB_ERR_INVALID_CHARS, text, (int)length, wide, count)) {
        free(wide);
        return NULL;
    }
    return wide;
}

static char *control_utf8(HWND control, size_t *length)
{
    int chars = GetWindowTextLengthW(control);
    wchar_t *wide = calloc((size_t)chars + 1, sizeof(*wide));
    if (!wide) return NULL;
    if (GetWindowTextW(control, wide, chars + 1) != chars) { free(wide); return NULL; }
    int bytes = chars ? WideCharToMultiByte(CP_UTF8, WC_ERR_INVALID_CHARS, wide, chars, NULL, 0, NULL, NULL) : 0;
    if (chars && !bytes) { free(wide); return NULL; }
    char *text = malloc((size_t)bytes + 1);
    if (!text) { free(wide); return NULL; }
    if (bytes && !WideCharToMultiByte(CP_UTF8, WC_ERR_INVALID_CHARS, wide, chars, text, bytes, NULL, NULL)) {
        free(text); free(wide); return NULL;
    }
    free(wide);
    text[bytes] = 0;
    *length = (size_t)bytes;
    return text;
}

static void show_error(Editor *editor, const wchar_t *text)
{
    SetWindowTextW(editor->hint, text);
}

static int commit_row(Editor *editor)
{
    if (!editor->has_selection || (!editor->key_dirty && !editor->value_dirty)) return 1;
    const ExtraField *original = &editor->draft.items[editor->selected];
    size_t key_len = 0, value_len = 0;
    char *key = editor->key_dirty ? control_utf8(editor->key, &key_len) : NULL;
    char *value = editor->value_dirty ? control_utf8(editor->value, &value_len) : NULL;
    if ((!editor->key_dirty || key) && (!editor->value_dirty || value)) {
        const char *new_key = editor->key_dirty ? key : original->key;
        const char *new_value = editor->value_dirty ? value : original->value;
        if (!editor->key_dirty) key_len = original->key_len;
        if (!editor->value_dirty) value_len = original->value_len;
        if (extra_map_replace(&editor->draft, editor->selected, new_key, key_len, new_value, value_len)) {
            free(key); free(value);
            editor->key_dirty = 0;
            editor->value_dirty = 0;
            editor->changed = 1;
            return 1;
        }
    }
    free(key); free(value);
    show_error(editor, L"Could not store the field. Check text and memory.");
    return 0;
}

static void update_list(Editor *editor)
{
    SendMessageW(editor->list, LB_RESETCONTENT, 0, 0);
    for (size_t i = 0; i < editor->draft.count; ++i) {
        ExtraField *entry = &editor->draft.items[i];
        wchar_t *key = to_wide(entry->key, entry->key_len);
        SendMessageW(editor->list, LB_ADDSTRING, 0, (LPARAM)(key && *key ? key : L"(new field)"));
        free(key);
    }
    if (editor->has_selection) SendMessageW(editor->list, LB_SETCURSEL, (WPARAM)editor->selected, 0);
}

static void show_row(Editor *editor, size_t index)
{
    editor->updating = 1;
    editor->has_selection = index < editor->draft.count;
    editor->selected = index;
    editor->uneditable = 0;
    wchar_t *key = NULL, *value = NULL;
    if (editor->has_selection) {
        ExtraField *entry = &editor->draft.items[index];
        key = to_wide(entry->key, entry->key_len);
        value = to_wide(entry->value, entry->value_len);
        editor->uneditable = !key || !value;
    }
    SetWindowTextW(editor->key, key ? key : L"");
    SetWindowTextW(editor->value, value ? value : L"");
    free(key); free(value);
    EnableWindow(editor->key, editor->has_selection && !editor->uneditable);
    EnableWindow(editor->value, editor->has_selection && !editor->uneditable);
    show_error(editor, editor->uneditable
        ? L"This field contains text the editor cannot display. It stays unchanged unless removed."
        : L"Select a field. Enter adds a line in the value. Ctrl+S applies.");
    editor->key_dirty = 0;
    editor->value_dirty = 0;
    editor->updating = 0;
    update_list(editor);
}

static int validate_map(Editor *editor)
{
    for (size_t i = 0; i < editor->draft.count; ++i) {
        const ExtraField *entry = &editor->draft.items[i];
        if (!entry->key_len) {
            int existed = 0;
            for (size_t j = 0; j < editor->original->count; ++j)
                if (!editor->original->items[j].key_len) existed = 1;
            if (!existed) { show_error(editor, L"Enter a key for each new field."); return 0; }
        }
        for (size_t j = 0; j < i; ++j) {
            const ExtraField *other = &editor->draft.items[j];
            if (entry->key_len == other->key_len && !memcmp(entry->key, other->key, entry->key_len)) {
                show_error(editor, L"Extra field keys must be unique."); return 0;
            }
        }
    }
    return 1;
}

static HWND add_control(HWND parent, const wchar_t *class_name, const wchar_t *text,
                        DWORD style, int x, int y, int width, int height, int id)
{
    HWND control = CreateWindowExW(0, class_name, text, WS_CHILD | WS_VISIBLE | style,
                                   x, y, width, height, parent, (HMENU)(INT_PTR)id,
                                   GetModuleHandleW(NULL), NULL);
    if (control) SendMessageW(control, WM_SETFONT, (WPARAM)GetStockObject(DEFAULT_GUI_FONT), TRUE);
    return control;
}

static LRESULT CALLBACK editor_proc(HWND window, UINT message, WPARAM wparam, LPARAM lparam)
{
    Editor *editor = (Editor *)GetWindowLongPtrW(window, GWLP_USERDATA);
    if (message == WM_NCCREATE) {
        editor = (Editor *)((CREATESTRUCTW *)lparam)->lpCreateParams;
        editor->window = window;
        SetWindowLongPtrW(window, GWLP_USERDATA, (LONG_PTR)editor);
    }
    if (!editor) return DefWindowProcW(window, message, wparam, lparam);
    switch (message) {
    case WM_CREATE:
        editor->list = add_control(window, L"LISTBOX", L"", WS_TABSTOP | WS_BORDER | LBS_NOTIFY | WS_VSCROLL, 12, 32, 175, 215, ID_LIST);
        add_control(window, L"STATIC", L"Fields", 0, 12, 10, 175, 20, 0);
        add_control(window, L"STATIC", L"Key", 0, 200, 10, 390, 20, 0);
        editor->key = add_control(window, L"EDIT", L"", WS_TABSTOP | WS_BORDER | ES_AUTOHSCROLL, 200, 32, 390, 24, ID_KEY);
        add_control(window, L"STATIC", L"Value", 0, 200, 65, 390, 20, 0);
        editor->value = add_control(window, L"EDIT", L"", WS_TABSTOP | WS_BORDER | WS_VSCROLL | ES_MULTILINE | ES_AUTOVSCROLL | ES_WANTRETURN, 200, 87, 390, 160, ID_VALUE);
        SendMessageW(editor->key, EM_SETLIMITTEXT, 4u * 1024u * 1024u, 0);
        SendMessageW(editor->value, EM_SETLIMITTEXT, 4u * 1024u * 1024u, 0);
        add_control(window, L"BUTTON", L"Add", WS_TABSTOP | BS_PUSHBUTTON, 12, 257, 82, 27, ID_ADD);
        add_control(window, L"BUTTON", L"Remove", WS_TABSTOP | BS_PUSHBUTTON, 105, 257, 82, 27, ID_REMOVE);
        editor->hint = add_control(window, L"STATIC", L"", 0, 12, 294, 578, 36, ID_HINT);
        add_control(window, L"BUTTON", L"Apply", WS_TABSTOP | BS_DEFPUSHBUTTON, 408, 340, 85, 29, ID_APPLY);
        add_control(window, L"BUTTON", L"Cancel", WS_TABSTOP | BS_PUSHBUTTON, 505, 340, 85, 29, ID_CANCEL);
        if (!editor->list || !editor->key || !editor->value || !editor->hint) return -1;
        show_row(editor, 0);
        SetFocus(editor->draft.count ? editor->list : GetDlgItem(window, ID_ADD));
        return 0;
    case WM_COMMAND: {
        int id = LOWORD(wparam), notification = HIWORD(wparam);
        if (notification == EN_CHANGE && !editor->updating) {
            if (id == ID_KEY) editor->key_dirty = 1;
            if (id == ID_VALUE) editor->value_dirty = 1;
        }
        if (id == ID_LIST && notification == LBN_SELCHANGE) {
            LRESULT next = SendMessageW(editor->list, LB_GETCURSEL, 0, 0);
            if (next != LB_ERR && commit_row(editor)) show_row(editor, (size_t)next);
            else if (editor->has_selection) SendMessageW(editor->list, LB_SETCURSEL, (WPARAM)editor->selected, 0);
        } else if (id == ID_ADD && notification == BN_CLICKED) {
            if (commit_row(editor) && extra_map_append(&editor->draft, "", 0, "", 0)) {
                editor->changed = 1;
                show_row(editor, editor->draft.count - 1);
                SetFocus(editor->key);
            } else show_error(editor, L"Could not add a field.");
        } else if (id == ID_REMOVE && notification == BN_CLICKED && editor->has_selection) {
            size_t selected = editor->selected;
            extra_map_remove(&editor->draft, selected);
            editor->changed = 1;
            if (selected >= editor->draft.count && selected) selected--;
            show_row(editor, selected);
        } else if (id == ID_APPLY && notification == BN_CLICKED) {
            if (commit_row(editor) && (!editor->changed || validate_map(editor))) { editor->result = 1; DestroyWindow(window); }
        } else if (id == ID_CANCEL && notification == BN_CLICKED) {
            DestroyWindow(window);
        }
        return 0;
    }
    case WM_CLOSE:
        DestroyWindow(window);
        return 0;
    default:
        return DefWindowProcW(window, message, wparam, lparam);
    }
}

int extra_editor_show(HWND owner, ExtraMap *map)
{
    static const wchar_t class_name[] = L"QsoRipperExtraFieldsEditor";
    WNDCLASSW wc = {0};
    wc.lpfnWndProc = editor_proc;
    wc.hInstance = GetModuleHandleW(NULL);
    wc.hCursor = LoadCursorW(NULL, IDC_ARROW);
    wc.hbrBackground = (HBRUSH)(COLOR_WINDOW + 1);
    wc.lpszClassName = class_name;
    if (!RegisterClassW(&wc) && GetLastError() != ERROR_CLASS_ALREADY_EXISTS) return -1;
    Editor editor = {0};
    editor.original = map;
    if (!extra_map_clone(&editor.draft, map)) return -1;
    HWND window = CreateWindowExW(WS_EX_DLGMODALFRAME, class_name, L"Extra fields",
        WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU, CW_USEDEFAULT, CW_USEDEFAULT, 620, 415,
        owner, NULL, wc.hInstance, &editor);
    if (!window) { extra_map_free(&editor.draft); return -1; }
    EnableWindow(owner, FALSE);
    ShowWindow(window, SW_SHOW);
    MSG msg;
    while (IsWindow(window)) {
        int result = GetMessageW(&msg, NULL, 0, 0);
        if (result <= 0) {
            if (result == 0) PostQuitMessage((int)msg.wParam);
            break;
        }
        if (msg.message == WM_KEYDOWN && msg.wParam == VK_ESCAPE && GetAncestor(msg.hwnd, GA_ROOT) == window) {
            DestroyWindow(window);
            continue;
        }
        if (msg.message == WM_KEYDOWN && msg.wParam == 'S' && (GetKeyState(VK_CONTROL) & 0x8000) && GetAncestor(msg.hwnd, GA_ROOT) == window) {
            SendMessageW(window, WM_COMMAND, MAKEWPARAM(ID_APPLY, BN_CLICKED), 0);
            continue;
        }
        if (!IsDialogMessageW(window, &msg)) { TranslateMessage(&msg); DispatchMessageW(&msg); }
    }
    EnableWindow(owner, TRUE);
    SetForegroundWindow(owner);
    if (editor.result) { extra_map_free(map); *map = editor.draft; }
    else extra_map_free(&editor.draft);
    return editor.result;
}
