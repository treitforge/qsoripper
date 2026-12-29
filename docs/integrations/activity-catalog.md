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

## Record a visit

Use `ActivationService` when you need a separate log for each visit.
SQLite keeps the sessions and contact links across engine restarts.
Memory storage keeps them only while the logbook remains open.

1. Select the station profile for this visit.
2. Call `StartActivation` with a new operation UUID and the program.
   Include one summit or a list of parks.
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
