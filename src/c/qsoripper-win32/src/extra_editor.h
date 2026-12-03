#ifndef QSORIPPER_EXTRA_EDITOR_H
#define QSORIPPER_EXTRA_EDITOR_H

#include <windows.h>
#include "extra_fields.h"

/* Returns one after Apply, zero after Cancel, and minus one on failure. */
int extra_editor_show(HWND owner, ExtraMap *map);

#endif
