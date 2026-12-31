# POTA and SOTA catalogs

The Rust and .NET engines implement [ActivityCatalogService](../../proto/services/activity_catalog_service.proto).
Both report the `activity-catalog` capability.
The engine can log contacts without a catalog.
A catalog refresh is an explicit operation.

## Deployment

The engine stores `pota-v1.pb` and `sota-v1.pb` in the `activity-catalog` directory beside `config.toml`.
This cache is independent of memory or SQLite storage.
Use a persistent writable directory for an offline station or a container.
Keep the same cache directory when you change engines.
The engine checks the file on first use.
Restart the engine after an external cache replacement.

Set these optional environment variables before startup.

| Variable | Purpose |
| --- | --- |
| `QSORIPPER_ACTIVITY_CACHE_DIR` | Directory for both cache files |
| `QSORIPPER_POTA_CATALOG_FILE` | Local copy of the POTA CSV |
| `QSORIPPER_SOTA_CATALOG_FILE` | Local copy of the SOTA CSV |

Use absolute paths.
For a container, use paths inside the container.
Mount provider files as read-only inputs.
Keep the cache directory writable.

By default, refresh uses the [POTA park list](https://pota.app/all_parks_ext.csv) or the [SOTA summit list](https://storage.sota.org.uk/summitslist.csv).
Allow outbound HTTPS to these hosts only if the station needs online refresh.
The engine rejects redirects.
A configured local file disables network refresh for that program.
A missing or invalid file produces an error without a network fallback.
RPC clients cannot specify a file or URL.

### Local files on Windows

Use the following example with existing copies of the official files.

```powershell
$env:QSORIPPER_ACTIVITY_CACHE_DIR = 'D:\QsoRipper\catalog'
.\start-qsoripper.ps1 -Engine local-rust -PotaCatalogFile 'D:\Radio\all_parks_ext.csv' -SotaCatalogFile 'D:\Radio\summitslist.csv'
```

Use `local-dotnet` for the .NET engine.
The file arguments set the corresponding environment variables for the engine process.
An isolated launch accepts explicit file arguments and ignores inherited catalog settings.

## Refresh

1. Call `GetActivityCatalogStatus` with `ACTIVITY_PROGRAM_POTA` or `ACTIVITY_PROGRAM_SOTA`.
2. Call `RefreshActivityCatalog` for the required program.
3. Check `last_error`, `location_count`, and `last_success` in the returned status.
4. If `refreshing` is true, check the status again when the current request finishes.

The engine reads UTF-8 CSV with one record per line.
It accepts the date line before the SOTA header.
Each download has a 60-second timeout.
The input and the cache file each have a 64 MiB limit.
The engine accepts up to 300,000 data rows per program.
Each row can contain up to 4,096 bytes and 128 commas.
Allow space for the old cache and a temporary replacement.

A cache becomes stale after seven days.
A stale cache remains available.
A failed refresh keeps the last good data and reports a process-local error.
A damaged cache requires another refresh.
The source version identifies the input bytes.
It cannot establish the current location of a worked station.

## Use a local site

1. Use `SearchActivities` or `LookupActivity` to identify a park or summit.
2. Call `SelectActivityLocation` with its program and reference.
3. Read `context.effective_active_profile` for the operating grid and coordinates.
4. Use `NearbyActivities` without an origin to search from that site.
5. Call `ClearActivityLocation` when the operation ends.

Selection applies to new operator saves from all clients of the engine process.
The engine keeps the saved station profile independent of the selection.
A restart clears the selection.
A change to the underlying station profile also clears it.
Saved contacts keep their site and source version.

Use the [engine specification](../architecture/engine-specification.md#313-activitycatalogservice) for RPC limits and errors.
These operations do not start or end a durable activation session.

## Use the desktop app or terminal

### Start a visit

1. Select the station profile for this visit.
2. Press **Ctrl+P**.
3. Select POTA or SOTA. In the terminal, **F2** changes the program.
4. Press **Ctrl+L** to enter local references.
5. Enter up to 32 parks and one summit, separated by commas.
   Select the program that supplies the operating location.
   For POTA, put the operating park first.
6. Press **Ctrl+Enter** in the desktop app or **F6** in the terminal.
7. Check the program and references.
8. Press **Esc** to return to the logger.

The logger shows the active visit, elapsed hours and minutes, and QSO count.
The engine adds the local references and visit ID to each new QSO.
For a combined visit, enter a park and a summit, for example `US-0001,W7O/CC-001`.
Use only references that apply at the station location.
You can also enter both programs in the worked site field.
The engine keeps one QSO with all four reference fields.
You can log an ordinary QSO without a visit.
An active visit supplies the station location for distance and bearing calculations.
It does not change the permanent station profile.

### Find a site

Press **Ctrl+F** in the visits window.
Enter a name or reference.
Press **Enter** to search the local catalog.
Use the arrow keys to select a result.
Press **Enter** to use it as a local site.
Alternatively, press **Ctrl+G** to add the worked site to the QSO.

Select **Update catalog** in the desktop app or press **F4** in the terminal for a catalog update.
You can enter exact references if the catalog is stale or unavailable.
The logger does not wait for a catalog update.

### Check a POTA or SOTA spot in the desktop app

The engine disables live spot checks by default.
Before engine startup, set `QSORIPPER_POTA_SPOTS_ENABLED=1` for parks or `QSORIPPER_SOTA_SPOTS_ENABLED=1` for summits.
You can enable both programs.
For offline checks, also set the applicable [spot file path](../architecture/engine-specification.md#316-sotaspotservice).
The engine reads the public feed only on request.
The callsign lookup and local catalog do not search live spots.

1. Enter the callsign, frequency in MHz, and mode for a new contact.
2. Leave **Worked site** empty.
3. From **View**, select **Check POTA spot** (**Ctrl+Shift+P**) or **Check SOTA spot** (**Ctrl+Shift+T**).
4. Check the reference before you save the contact.

The **Lookup** tab on a new QSO card also has both buttons.
One matching site fills the worked site field.
The check keeps a reference for the other program.
If the check fails or multiple sites match, enter the references manually.
The check does not tune the radio, start a visit, or save a contact.

### Log a park-to-park or summit-to-summit contact

1. Enter the callsign, band, mode, and reports.
2. Press **Ctrl+G**.
3. Enter the worked references. For example, enter `US-0015,US-10000,W7O/CC-001`.
4. Press **F10** to log one contact.

The field accepts multiple parks and one summit.
The logger does not use a home grid from callsign lookup for a portable contact.
The site name and grid are for reference.
Use the QSO card to enter a known grid.

### Stop, resume, or export

Press **Ctrl+P**.
Use **Stop visit** or **F7** to stop the active visit.
Stop the active visit before you start or resume a different one.
Use **F5** to check the result if the engine connection fails.

Select a visit in the history list.
In the terminal, press **F3** to focus the list.
Use the start time in UTC and the visit ID to distinguish visits to the same site.
Select **Resume** or press **F8** to continue the selected visit.
Select **Export ADIF** or press **Ctrl+E** to export that visit to a new file.
In the terminal, enter the file path and press **Enter**.
An export includes only linked contacts that are not in Trash.
Stopping and exporting do not start an upload.

### Correct a saved contact

Open the QSO card to change local or worked references.
Save changes to the callsign or local references before you change the visit.
Press **Ctrl+P** with the contact open.
Select the correct visit.
Select **Assign to visit** or press **F9** in the terminal.
To remove the link, select **Detach** or press **F10** in the terminal.

Review the request before you confirm.
Confirmation changes the link immediately.
Assignment replaces local references for the selected program.
Detachment keeps the references.
Both actions keep the original station snapshot.
Canceling other edits on the card does not undo a confirmed assignment.

See the [shortcut list](../keyboard-shortcuts.md#pota-and-sota).

## Check a contact from POTACAT

Use the WSJT-X binary format for the POTACAT **Extra UDP** destination.
Send each contact once to the WSJT-X listener on the engine.
Use one upload path to prevent duplicate uploads.

Check both sets of references before you export the visit.
POTACAT can send several worked parks in one `POTA_REF` list.
It can omit additional local parks and references for other programs.
This limit applies to the [POTACAT record selection](https://github.com/Waffleslop/POTACAT/blob/f7cb80919c0d178800b0b6c1e733183d47a76018/lib/qso-expand.js#L303-L318)
and [Extra UDP output](https://github.com/Waffleslop/POTACAT/blob/f7cb80919c0d178800b0b6c1e733183d47a76018/lib/logger-forward.js#L51-L83) in revision `f7cb809`.

QsoRipper keeps all valid references in the received record.
It cannot recover missing references from the callsign or time.
It does not assign the imported contact to the active visit.
Use the [correction procedure](#correct-a-saved-contact) to add missing references and assign the contact.
Do not log a second contact for an additional park.

## Use the CLI

Select the correct engine and station profile.
Use SQLite if you need to continue the visit after an engine restart.
For a catalog update, use these commands when the provider or local files are available.

```powershell
qsoripper activation catalog refresh pota
qsoripper activation catalog refresh sota
qsoripper activation catalog status pota
qsoripper activation search pota Acadia
qsoripper activation search sota "Marys Peak"
```

Only a refresh can contact a catalog provider.
If the refresh fails, the CLI returns exit code 1 and keeps the last good catalog.
Use `catalog status` to check the available sites and the result of the last refresh.
If the catalog is updating, check the status again after the update.
Exact references also work without a catalog.
The first park supplies the station location.
If the site has no coordinates or grid, the engine leaves the location unknown.

### Log and export a visit

Use the references for your actual operating location.
This example uses two parks and one contact with a portable station.
`--no-enrich` skips the callsign lookup.

```powershell
$visit = qsoripper activation start pota US-0001 US-0002 --json | ConvertFrom-Json
qsoripper log W1AW/P 20m CW --pota-ref US-0015 --no-enrich
qsoripper activation status
qsoripper activation stop $visit.sessionId
qsoripper activation list
qsoripper activation show $visit.sessionId
qsoripper activation export $visit.sessionId --format adif --output visit.adi
```

Use a new output path for each export.
Stop does not start an export or upload.
The ADIF file contains one record per linked contact outside Trash.
Two visits to the same park on one day have separate IDs.

For a summit, use one local reference.

```powershell
qsoripper activation start sota W7O/CC-001
qsoripper log W1SUM/P 40m CW --sota-ref W7O/CC-002 --no-enrich
qsoripper activation stop
```

Use `--pota-ref` and `--sota-ref` together for a contact in both programs.
Use a comma between multiple parks or repeat `--pota-ref`.
Outside a visit, use `--my-pota-ref` and `--my-sota-ref` for local references.
The `update` command replaces only the specified reference fields.
An empty value clears that field.

### Retry or correct a visit

Use `activation status` after an uncertain start.
To retry, repeat the same start with `--operation-id` and the original UUID.
To continue a stopped visit, select the original profile.
Use `activation resume <session-id>`.
Stop the current visit before you start or resume another one in the same profile.

Use `activation show <session-id>` to find the local ID of a linked contact.
Use `list --show-id` for other contacts.
Set `$localId` and `$sessionId` to the contact and visit IDs.
Select the applicable correction.

```powershell
qsoripper activation assign $localId $sessionId
qsoripper activation detach $localId $sessionId
```

For a move, add `--from <old-session-id>` to the assignment.
Add `--replace-local` only to replace conflicting local references for the programs in the visit.
Detaching retains the local references.
Neither action changes the original station snapshot or starts an upload.

## Record a visit through the API

Use `ActivationService` when you need a separate log for each visit.
SQLite keeps the sessions and contact links across engine restarts.
Memory storage keeps them only while the logbook remains open.

1. Select the station profile for this visit.
2. Call `StartActivation` with a new operation UUID and the program.
   Include up to 32 parks and one summit.
   Put the reference for your operating location first.
3. Keep the returned session ID and revision.
4. Log contacts with `LogQso` or `LogQsoOnce`.
   The engine supplies the local references.
   Supply the worked references separately.
5. Call `StopActivation` with the session ID and current revision.
6. Use `ExportActivationAdif` with that ID to export only the contacts from this visit.

Use the same operation UUID to retry an uncertain start.
Use `ResumeActivation` to continue an earlier visit.
Use a new start for a different visit to the same site.
An import never selects a session automatically.
Use `SetQsoActivation` to correct a link after logging.
See the [activation contract](../architecture/engine-specification.md#314-activationservice) for retry and correction rules.

## Confirm the worked location

Use `--worked-site` only when you know the site of the other station.
The CLI checks the local catalog, even with `--no-enrich`.

```powershell
qsoripper log W1AW/P 20m CW --worked-site US-0001 --no-enrich
qsoripper update $localId --worked-site W7O/CC-001
```

Set `$localId` to the local ID of the contact before the second command.
The CLI fills a missing grid only for the selected site.
It keeps a manual or imported grid.
Use `--grid` to correct that value.
If the catalog has no matching grid, the contact keeps the reference.
Your own station location does not change.
