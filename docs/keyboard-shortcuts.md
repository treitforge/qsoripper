# QsoRipper Keyboard Shortcuts Reference

All three QsoRipper surfaces - GUI (Avalonia), TUI (ratatui), and Win32 - share a
keyboard-first design philosophy. This document is the authoritative reference for
shortcuts across surfaces.

## Navigation

| Action | GUI | TUI | Win32 | Notes |
|---|---|---|---|---|
| Help / shortcuts | F1 | F1 | F1 | All surfaces: overlay with full shortcut list |
| Focus QSO grid/list | F3 | F3 | F3 | Consistent across all surfaces |
| Focus search | F4 or Ctrl+F | F4 | F4 | GUI adds Ctrl+F alias |
| Focus QSO logger | Ctrl+N | Tab (cycles) | Tab (cycles) | GUI has explicit focus command |
| Quit | Ctrl+Q or Alt+X | Ctrl+Q | Ctrl+Q | GUI adds Alt+X (Windows convention) |
| Close overlay / cancel | Esc | Esc | Esc | Consistent: closes topmost overlay, then clears logger |

## QSO Logging

| Action | GUI | TUI | Win32 | Notes |
|---|---|---|---|---|
| Log QSO | Ctrl+Enter or F10 | F10 or Alt+Enter | F10 or Shift+Enter or Alt+Enter | F10 is shared across all. GUI adds Ctrl+Enter |
| Reset QSO timer | F7 | F7 | F7 | Consistent across all surfaces |
| Cycle band | ←/→ on band button | ←/→ in band field | ←/→ in band field | Same gesture, different control types |
| Cycle mode | ←/→ on mode button | ←/→ in mode field | ←/→ in mode field | Same gesture, different control types |
| Jump to callsign | Alt+C | Alt+C | Alt+C | Consistent across all surfaces |
| Jump to band | Alt+B | Alt+B | Alt+B | Consistent across all surfaces |
| Jump to mode | Alt+M | Alt+M | Alt+M | Consistent across all surfaces |
| Open QSO Card | Alt+A or Ctrl+L | - | - | GUI only (overlay form). TUI/Win32 show fields inline |

In Win32, the footer shows F10 Log for a new QSO.
It shows F10 Update when you edit a saved QSO.
The Win32 form shows a read-only preview for long text or text with more than one line.
Use the GUI card to edit these notes, comments, or CW transcripts.

### Pending saves

If a save times out, the engine can already have the QSO.
Use Retry pending QSO in the GUI or File > Pending QSOs in Win32.
The retry uses the original request.
When the engine confirms the save, the form keeps later input.

In the TUI, press F9 to retry a save with an unknown result.
After confirmation, press F10 to log a different callsign as a new QSO.
To correct the saved QSO, press F3.
Select the QSO.
Press Enter to open it for editing.

### Frequency entry

All three surfaces accept decimal MHz and radio-style frequency values.
For radio-style values, the digits after the second period give the fractional kHz.
For example, `14.225.1` is 14.225100 MHz, `14.225.12` is 14.225120 MHz,
and `14.225.123` is 14.225123 MHz.

### TUI contact workflow

The TUI requests recent contacts every 30 seconds.
A list refresh keeps your draft.
The TUI asks before it replaces an unsaved draft with a saved QSO.
An entered end time takes priority over the timer.
After a save, the next contact keeps the band, mode, and frequency.
A connected rig can update these values during entry of a new callsign.

Use F4 to search.
Use Left, Right, Home, and End to move the search cursor.
The list marks a callsign that is too long for its column.
Open the QSO to see the full callsign.

Press Ctrl+A to select the text in an entry field.
Press Ctrl+U to clear the field.
Ctrl+H and Ctrl+Backspace also clear the field when the terminal sends the control key.
Some terminals send a plain Backspace instead.
In that case, Backspace deletes one character or the selected text.

### Callsign lookup for a saved QSO

The TUI shows stored fields when you open a QSO.
List refresh, selection, and opening do not request provider data.
Press Ctrl+L in the entry form or advanced card to request a lookup.
A callsign change also requests a lookup after 250 milliseconds without further changes.
The callsign must have at least three characters.

The engine can use cached data.
The TUI ignores repeat requests while a lookup is in progress for that callsign.
The lookup panel shows the result.
The list can show a missing operator name until the next refresh.
The result does not change the saved QSO or its edit fields.

## POTA and SOTA

Press **Ctrl+O** to open [POTA and SOTA spots](integrations/spotting.md#prepare-one-contact) in the desktop app or TUI.
The following shortcuts apply in the spots list.

| Action | Key |
| --- | --- |
| Select a report | Up or Down |
| Refresh the list | F5 |
| Include or remove the matching park or summit | Space |
| Tune the radio if enabled | F6 |
| Prepare a new contact without saving it | Enter |
| Return to the form | Esc |

Press **Ctrl+P** to open visits from the logger or QSO card.
Press **Ctrl+G** in the logger or card for worked references.
The following shortcuts apply only in the visits window.

| Action | Desktop app | TUI |
| --- | --- | --- |
| Change program | Program list | F2 |
| Enter local references | Ctrl+L | Ctrl+L |
| Search the local catalog | Ctrl+F, then Enter | Ctrl+F, then Enter |
| Add the selected local site | Enter | Enter |
| Add the selected worked site | Ctrl+G | Ctrl+G |
| Update the catalog | Update catalog | F4 |
| Refresh visits | F5 | F5 |
| Start a visit | Ctrl+Enter | F6 |
| Stop the active visit | Stop visit | F7 |
| Focus visit history | Tab to Visits | F3 |
| Change the history page | Newer or Older | Page Up or Page Down |
| Resume the selected visit | Resume | F8 |
| Export ADIF to a new file | Export ADIF | Ctrl+E |
| Assign the open contact | Assign to visit | F9 |
| Detach the open contact | Detach | F10 |
| Confirm the change | Confirm | Y |
| Cancel the change | Esc | Esc or N |
| Return to the logger | Esc | Esc |

See [portable logging](integrations/activity-catalog.md#use-the-desktop-app-or-terminal) for the full procedure.

## Grid / QSO List

| Action | GUI | TUI | Win32 | Notes |
|---|---|---|---|---|
| Edit selected cell | F2 | - | - | GUI only (DataGrid inline edit) |
| Save pending edits | Ctrl+S | - | - | GUI only (commit grid edits) |
| Delete selected QSO | Ctrl+D or Delete | D or Delete | D or Delete | GUI requires Ctrl+D or Delete key |
| Refresh | F5 | - | - | GUI only |
| Callsign lookup | F8 | Ctrl+L | - | Use the entry form or advanced card in the TUI. |
| Toggle inspector | Alt+Enter | - | - | GUI only (detail panel) |
| Zoom in | Ctrl++ | - | - | GUI only |
| Zoom out | Ctrl+- | - | - | GUI only |
| Reset zoom | Ctrl+0 | - | - | GUI only |

### Restore a deleted QSO

Press Ctrl+T in the GUI or TUI to open Trash.
Use the arrow keys to select a QSO.
Press R to restore the QSO.
In the TUI, press Y to confirm or N to cancel.
Press F5 to refresh Trash.
Press Esc to return to the log.

The active log excludes deleted QSOs.
Trash shows the deletion time and pending QRZ deletes.
Restore cancels a pending delete.
You cannot restore a QSO after a purge.

In the TUI, press P in Trash to review the number of QSOs for permanent deletion.
The purge excludes QSOs with pending QRZ deletes.
Press Y to confirm the purge.
Press Esc or N to cancel.
Enter does not confirm a purge.

Win32 users can use the CLI.
Run `qsoripper-cli qso list --deleted --show-id` to find the local ID.
Run `qsoripper-cli qso restore <local-id>` to restore the QSO.

### Active station profile

In the GUI, press Ctrl+, to open Settings on the Station tab.
You can also select the station callsign in the status bar.
In the QSO card, select Station and then Open active station profile.
The card keeps your draft when you return.

The engine uses the active station profile when you log a new QSO.
An existing QSO keeps its original station callsign and snapshot.
The TUI and Win32 station tabs show these values for reference.
Only the engine can change QRZ links and LoTW confirmations.

Win32 shows read-only values on a gray background.
Use Tab to select a field.
Use Left and Right to read a long value.

## System

| Action | GUI | TUI | Win32 | Notes |
|---|---|---|---|---|
| Sync with QRZ | F6 | - | - | GUI only |
| Toggle rig control | Ctrl+R | F8 | F8 | Different key: GUI uses Ctrl+R, TUI/Win32 use F8 |
| Toggle space weather | Ctrl+W | - | - | GUI only |
| Settings | Ctrl+, | - | - | GUI only (dialog) |
| Sort chooser | Ctrl+Shift+S | - | - | GUI only |
| Column chooser | Ctrl+H | - | - | GUI only |

## QSO Card (GUI only)

| Action | Shortcut | Notes |
|---|---|---|
| Switch to tab N | Alt+1..6 | 1=Core, 2=Lookup, 3=QSL, 4=Contest, 5=Station, 6=Metadata |
| Next tab | Ctrl+Tab | Wraps around |
| Previous tab | Ctrl+Shift+Tab | Wraps around |
| Save QSO | Ctrl+Enter, Ctrl+S | Saves the open card. F10 has no effect while the card is open. |
| Close card | Esc | Discards changes |

When you save a new QSO, you can enter a different callsign before the engine replies.
The card shows which callsign the engine saved.
The next save creates a new QSO for the different callsign.
To correct the first callsign, open the saved QSO from the list.

If you keep the same callsign and change other fields during the save, the card stays open in Edit mode.
When you open a saved QSO for editing, a callsign change updates that QSO.

## Settings (GUI only)

| Action | Shortcut | Notes |
|---|---|---|
| Switch to section N | Ctrl+1..5 | Numbered sections |
| Next section | Ctrl+Tab | Wraps around |
| Previous section | Ctrl+Shift+Tab | Wraps around |
| Save | Enter (on Save button) | |
| Cancel / close | Esc | |

## Surface-Specific Differences

### F2 - Edit Cell (GUI) vs Toggle Advanced (TUI/Win32)
In TUI and Win32, F2 toggles between the basic and advanced log form views.
The GUI uses F2 for DataGrid cell editing because the advanced form is a
separate overlay (Alt+A). This is an intentional divergence.

### F5/F6 - Refresh/Sync (GUI) vs Advanced Tabs (TUI/Win32)
In TUI and Win32, F5/F6 cycle between advanced form tabs. The GUI uses F5
for grid refresh and F6 for QRZ sync. The QSO card uses Ctrl+Tab and Alt+1..6
for tab switching instead.

### F8 - Callsign Card (GUI) vs Rig Toggle (TUI/Win32)
In TUI and Win32, F8 toggles rig control. The GUI uses F8 for the callsign
lookup card and Ctrl+R for rig control. This gives the GUI a dedicated key
for the frequently-used callsign lookup without losing rig control access.

### Alt+Enter - Inspector (GUI) vs Log QSO (TUI/Win32)
In TUI and Win32, Alt+Enter logs or updates a QSO. The GUI uses Alt+Enter
for the QSO inspector panel and Ctrl+Enter/F10 for logging. This avoids
conflict with the menu access key system where Alt activates the menu bar.

## Discoverability Features

### Contextual Hint Strip (GUI)
The GUI status bar includes a right-aligned contextual hint strip that changes
based on the current focus area:

| Focus Area | Hints Shown |
|---|---|
| QSO Grid | F2 edit · Ctrl+D delete · F8 lookup · Alt+Enter inspect · F5 refresh |
| Logger | Alt+C call · Alt+B band · Alt+M mode · F10 log · Esc clear · Alt+A card |
| Search | Esc clear · Enter search · F3 grid · Ctrl+N logger |

### Inline Shortcut Hints (GUI)
Toolbar buttons show their keyboard shortcuts on the button face.
Examples include "Sort Ctrl+Shift+S", "Cols Ctrl+H", and "Sync F6".
Users do not have to point at a button to find its shortcut.

### Post-Log Focus Return (GUI)
After you log a QSO with F10 or Ctrl+Enter, the logger clears the form if you made no further changes.
It returns focus to the callsign field for the next contact.
If you started another contact, the logger keeps your new draft.
