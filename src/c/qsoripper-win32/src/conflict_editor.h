#ifndef QSORIPPER_CONFLICT_EDITOR_H
#define QSORIPPER_CONFLICT_EDITOR_H

#include <windows.h>
#include <stddef.h>
#include <stdint.h>

typedef struct {
    const wchar_t *label;
    const wchar_t *original;
    const wchar_t *current;
    const wchar_t *draft;
} ConflictGroup;

/* Choices must be zero initially. Returns one only after all groups are chosen. */
int conflict_editor_show(HWND owner, const ConflictGroup *groups, size_t count, uint32_t *choices);

#endif
