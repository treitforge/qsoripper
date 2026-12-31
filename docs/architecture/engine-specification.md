# QsoRipper Engine Specification

> **Version 1.0** - The authoritative contract for implementing a QsoRipper engine in any language.
>
> This is a living document. When proto files, services, or behavioral contracts change, update this specification in the same change.

A QsoRipper engine is the core runtime that owns QSO logging, callsign lookup, rig control, space weather, contest calendar lookup, station profiles, and external sync. Engines expose a gRPC API over HTTP/2 that any client - TUI, GUI, CLI, or web - can consume. The architecture is explicitly multi-engine: any conformant implementation, regardless of language, can serve as the engine behind any QsoRipper client.

This document is self-contained. A developer can implement a conformant engine with this specification and the `.proto` files under `proto/`.

---

## 1. Overview

QsoRipper is a high-performance ham radio logging system.
The **engine** owns all data, integrations, and business logic.
The clients use the engine through gRPC.
Clients include the TUI, GUI, CLI, and DebugHost.

Key architectural properties:

- **Protocol Buffers are the single source of truth** for all shared types and service contracts. The `.proto` files under `proto/` define every message, enum, and RPC.
- **Engines are interchangeable.** Any implementation that passes the conformance harness is a valid engine.
- **Clients never own business logic.** They render state, capture input, and call RPCs.
- **ADIF is an edge concern.** Internal IPC uses protobuf exclusively. ADIF is only for external file interchange and QRZ API communication.
- **Offline-first.** Local logging must work without any network connectivity. External integrations degrade gracefully.

---

## 2. Architecture

### 2.1 Engine Role

The engine is a long-running server process responsible for:

| Responsibility | Description |
|---|---|
| QSO storage | Persistent CRUD for QSO records via a pluggable storage backend |
| Callsign lookup | QRZ XML lookups with caching, deduplication, and DXCC enrichment |
| QRZ logbook sync | Bidirectional synchronization with the QRZ logbook API |
| LoTW sync | Signed TQSL uploads and LoTW confirmation downloads |
| Rig control | Polling a rigctld daemon for logging-relevant frequency, mode, split, and power state |
| Space weather | Fetching and caching NOAA space weather indices |
| Contest calendar | Fetching and caching active contest metadata |
| Station profiles | Managing station identity and per-session overrides |
| Setup/bootstrap | First-run wizard state, credential validation, and configuration persistence |
| Runtime config | Live developer-facing configuration overrides |

The engine does **not** own any UI rendering, keyboard handling, or display logic.

### 2.2 Client-Engine Separation

```
┌─────────────┐  ┌─────────────┐  ┌─────────────┐
│     TUI     │  │     GUI     │  │  DebugHost  │
│   (Rust)    │  │  (Avalonia) │  │   (Blazor)  │
└──────┬──────┘  └──────┬──────┘  └──────┬──────┘
       │                │                │
       └────────┬───────┴────────┬───────┘
                │   gRPC/HTTP2   │
          ┌─────┴────────────────┴─────┐
          │         Engine             │
          │   (Rust or .NET or ...)    │
          └────────────────────────────┘
```

Clients connect to the engine through one configured gRPC endpoint.
The Rust profile uses `http://127.0.0.1:50051`.
The .NET profile uses `http://127.0.0.1:50052`.
Thus, both engines can operate at the same time.
Browser clients can use a gRPC-Web proxy.

### 2.3 Protocol Buffers as Contract Core

All shared types live under `proto/`:

| Directory | Contents |
|---|---|
| `proto/domain/` | Domain model messages and enums (QsoRecord, CallsignRecord, Band, Mode, and other items) |
| `proto/services/` | Service definitions, RPC envelopes, and service-layer support types |

Engines generate language-specific bindings from these files. In Rust, `prost` and `tonic` generate types during the build. In C#, `Grpc.Tools` generates them. Never write generated types manually.

The 1-1-1 rule applies: one top-level message, enum, or service per `.proto` file. Every RPC uses unique `XxxRequest`/`XxxResponse` envelopes. See `docs/architecture/data-model.md` for the full proto conventions.

### 2.4 Transport: gRPC over HTTP/2

- Native gRPC clients (CLI, TUI, GUI) connect directly over HTTP/2.
- Browser clients (DebugHost) connect through a gRPC-Web proxy that translates between gRPC-Web and native gRPC.
- The engine listens on a configurable address controlled by `QSORIPPER_SERVER_ADDR` or the launcher. Standalone defaults are `127.0.0.1:50051` for Rust and `127.0.0.1:50052` for .NET.
- TLS is not necessary for local development. Production deployments must use TLS or a reverse proxy.

---

## 3. Required gRPC Services

An engine must implement all services in this section except where marked **optional**. Each subsection documents every RPC with its exact types, streaming mode, expected behavior, and error semantics.

For generated protobuf runtimes, absent optional scalar fields must be **omitted**, not assigned `null`. A successful handler must never fail while materializing a response just because an optional string/error field is not present.

### 3.1 EngineService

**Proto file:** `proto/services/engine_service.proto`

A stable handshake endpoint that identifies the engine implementation. Clients use this to verify connectivity and discover engine capabilities.

#### RPCs

| RPC | Request | Response | Mode |
|---|---|---|---|
| `GetEngineInfo` | `GetEngineInfoRequest` | `GetEngineInfoResponse` | Unary |

#### GetEngineInfo

Returns metadata about the running engine.

**Behavior:**
- Must always succeed if the engine is running.
- Returns the engine's identity (`engine_id`, `display_name`), version string, and a list of supported capability strings.
- The response is an `EngineInfo` message (see `proto/services/engine_info.proto`) containing:
  - `engine_id` - stable identifier (for example, `"rust-tonic"` or `"dotnet-aspnet"`)
  - `display_name` - human-readable label
  - `version` - implementation version. Rust reports SemVer. .NET can report the four-component assembly version form.
  - `capabilities` - repeated list of capability names (see §8)

**Error semantics:**
- This RPC must not fail during normal operation.
- `UNAVAILABLE` - engine is shutting down.

### 3.2 LogbookService

**Proto file:** `proto/services/logbook_service.proto`

The primary QSO CRUD and sync surface. This is the most critical service in the engine.

#### RPCs

| RPC | Request | Response | Mode |
|---|---|---|---|
| `GetLogbookIdentity` | `GetLogbookIdentityRequest` | `GetLogbookIdentityResponse` | Unary |
| `LogQsoOnce` | `LogQsoOnceRequest` | `LogQsoOnceResponse` | Unary |
| `LogQso` | `LogQsoRequest` | `LogQsoResponse` | Unary |
| `UpdateQso` | `UpdateQsoRequest` | `UpdateQsoResponse` | Unary |
| `MergeQsoUpdate` | `MergeQsoUpdateRequest` | `MergeQsoUpdateResponse` | Unary |
| `DeleteQso` | `DeleteQsoRequest` | `DeleteQsoResponse` | Unary |
| `RestoreQso` | `RestoreQsoRequest` | `RestoreQsoResponse` | Unary |
| `PurgeDeletedQsos` | `PurgeDeletedQsosRequest` | `PurgeDeletedQsosResponse` | Unary |
| `GetQso` | `GetQsoRequest` | `GetQsoResponse` | Unary |
| `ListQsos` | `ListQsosRequest` | `stream ListQsosResponse` | Server-streaming |
| `BackfillQsoEnrichment` | `BackfillQsoEnrichmentRequest` | `stream BackfillQsoEnrichmentResponse` | Server-streaming |
| `SyncWithQrz` | `SyncWithQrzRequest` | `stream SyncWithQrzResponse` | Server-streaming |
| `SyncWithLotw` | `SyncWithLotwRequest` | `stream SyncWithLotwResponse` | Server-streaming |
| `GetSyncStatus` | `GetSyncStatusRequest` | `GetSyncStatusResponse` | Unary |
| `ListUnresolvedUploads` | `ListUnresolvedUploadsRequest` | `ListUnresolvedUploadsResponse` | Unary |
| `ResolveUnresolvedUpload` | `ResolveUnresolvedUploadRequest` | `ResolveUnresolvedUploadResponse` | Unary |
| `ImportAdif` | `stream ImportAdifRequest` | `ImportAdifResponse` | Client-streaming |
| `ExportAdif` | `ExportAdifRequest` | `stream ExportAdifResponse` | Server-streaming |

#### GetLogbookIdentity

Return the stable UUID of the current logbook. The identity stays with the logbook data across engine restarts and engine implementations. A different logbook has a different identity.

#### LogQsoOnce

This RPC gives a client a safe way to retry an uncertain local create. The client supplies a non-nil operation UUID, the expected logbook UUID, the QSO, and the requested sync flags. The client keeps these values unchanged for each retry.

The engine rejects a different logbook identity with `FAILED_PRECONDITION`. It computes the version-one SHA-256 digest from the complete submitted QSO and the sync flags. The digest uses the `qsoripper-log-once-v1` prefix, canonical protobuf field order, and sorted map entries. The operation UUID and logbook UUID are not part of the digest.

Keep the submitted order of repeated fields when calculating the digest.
This includes both POTA lists.
Do not include the current station profile or a server-selected location in the request digest.

The engine commits the QSO and operation journal entry in one storage transaction. It returns `INSERTED` for the first commit. A retry with the same UUID and digest returns `REPLAYED` and the original local ID. A retry with the same UUID and a different digest returns `ALREADY_EXISTS`. Replay does not require an active station and does not repeat remote sync.

If QSO validation fails, the engine can atomically record a rejected operation instead of creating a QSO. It returns `REJECTED` only when the journal proves that the operation cannot create a QSO. Concurrent requests with the same UUID return the result that won the storage transaction. A retry of a rejected operation returns `REJECTED`. The client can discard its pending request after a valid `REJECTED` response and submit a corrected QSO with a new operation UUID. A rejected response has an empty local ID and unspecified QSO and sync states. It has no remote ID or error fields. Errors do not prove rejection and leave the save status unknown.

The operation journal remains for the lifetime of the logbook. It remains after a soft delete or purge. The response reports whether the QSO is active, deleted, or purged. After purge, the journal retains the digest, IDs, and sync states, but no QSO contents or remote QSO ID.

A rejected operation retains only the operation UUID and request digest. Its journal entry has an empty local ID, zero sync states, and no remote ID. Both engine implementations must interpret this entry as rejected.

The response reports each requested remote sync as succeeded, failed, or unknown. Failed means that the engine did not send the upload. Unknown means that the remote service may have accepted it. A pending operation reports unknown. A sync that the client did not request reports not requested. A lost response or internal error leaves the local save status unknown. The client can retry the same frozen request against the same logbook without creating a duplicate.

`LogQso` remains available for legacy clients. It does not provide this retry guarantee. Clients must not fall back to `LogQso` for an uncertain `LogQsoOnce` request.

Avalonia and the CLI allow five seconds for each logbook identity check.
They allow 15 seconds for each `LogQsoOnce` call.
If the call times out, keep the saved request. The engine can complete the operation before the client gets a response.

#### ListUnresolvedUploads

Return the remote upload attempts that have no confirmed result. The request supplies the expected logbook UUID. The engine rejects a different UUID with `FAILED_PRECONDITION`.

Each item identifies the QSO, provider, and attempt revision. The attempted QSO and attempt time help the operator find the remote record. The revision is an opaque value that changes for each new attempt.

`IN_FLIGHT` means that the sender holds the upload lock. `UNKNOWN` means that the sender no longer holds the lock and the engine cannot prove the remote result. The engine must treat a lock error as an inability to resolve the item. The engine must not report a successful resolution when it cannot establish that the sender stopped.

#### ResolveUnresolvedUpload

Record the operator's decision for one unknown upload. The request supplies the expected logbook UUID, QSO ID, provider, attempt revision, and action. The engine rejects a different logbook UUID with `FAILED_PRECONDITION`. It rejects a stale revision with `ABORTED`. It rejects an active upload with `FAILED_PRECONDITION`.

The engine takes the same provider and QSO lock as the sender before it checks the revision. It retains this lock until it commits the decision. The operation does not contact the remote provider. The decision, the upload claim, the related create journal, and QSO sync metadata change in one local transaction. The engine retains an audit record of the decision.

For `ALREADY_UPLOADED`, the operator confirms that the attempted QSO exists in the remote log. QRZ requires a verified, non-empty `qrz_logid`. The engine links that ID to the QSO. LoTW records an uploaded status, not a confirmation. The engine preserves local edits made after the attempt. If the current QSO differs from the uploaded record, its sync state must show that it has changed.

For `VERIFIED_NOT_UPLOADED_ALLOW_RETRY`, the operator confirms that the attempted QSO is absent from the remote log. The engine removes the block on a later upload. The resolution does not initiate that upload. The engine rejects an unsupported action or a QRZ ID that is not applicable to the decision with `INVALID_ARGUMENT`.

#### Remote upload claims

Before a provider send, the engine takes a provider and QSO lock. Under that lock, it atomically checks the current QSO and records an upload claim. The claim identifies the attempt and the QSO snapshot sent to the provider. The engine keeps the lock until it commits the result or stops the send. The primary logbook transaction must not stay open during network I/O.

The engine must not send a second upload for the same provider and QSO while an unresolved claim exists. A crash or uncertain provider result leaves the claim for manual reconciliation. The engine must not expire an unknown claim by time alone. A failure that occurs before the send can release the claim and permit a later attempt.

Cooperating engines that share a logbook must use the same lock and claim state. A process exit must release its lock without removing an unresolved claim. Lock or storage errors must prevent the send. Engines must report blocked uploads in the sync result. Legacy engines do not provide this coordination.

All engines that use one logbook at the same time must support upload claims. Use one canonical path for the SQLite logbook. Distinct hard-link names for one logbook are not supported.

The engine must reject a purge of a QSO that has an unresolved upload. The error must direct the operator to reconcile the upload first. After reconciliation, a purge removes the attempted QSO snapshot and audit content. The engine retains only the records needed to preserve operation integrity.

#### LogQso

Creates a new QSO record in the local logbook.

**Behavior:**
1. Generate a new `local_id` (UUID v4).
2. Normalize the `worked_callsign` (trim whitespace, convert to uppercase).
3. Validate required fields: `worked_callsign`, `band`, `mode`, `utc_timestamp` must be present and non-default.
   If an RST component is present, `readability` MUST be 1 through 5.
   The `strength` and `tone` components MUST be 1 through 9 when present.
   A signed digital value can use `raw` without structured components.
   A worked latitude, longitude, or altitude value MUST be finite when present.
   Apply the time and frequency rules below to both `LogQso` and `LogQsoOnce`.
4. Stamp `station_callsign` from the active station profile.
5. Capture a `StationSnapshot` from the active station context and attach it to the QSO.
6. Set `created_at` and `updated_at` to the current UTC time.
7. Set QRZ and LoTW sync states to local-only. Clear remote linkage, confirmation fields, and soft-delete state.
   Keep a LoTW upload exclusion. Ignore a client claim of upload or confirmation success.
8. Persist the record via the storage backend.
9. If `sync_to_qrz=true`, immediately push the new record to QRZ Logbook.
   This operation uses the per-operation sync in Section 7.3.
   - On success, use the QRZ-assigned `qrz_logid`.
   - Set `sync_status=SYNC_STATUS_SYNCED`.
   - Write the row to storage.
   - Set `LogQsoResponse.sync_success=true`.
   - On failure, keep `sync_status=SYNC_STATUS_LOCAL_ONLY`.
   - Set `sync_success=false`.
   - Put a clear message in `sync_error`.
   - The local save MUST succeed for all sync results.
   - If sync was not requested, set `sync_success=false` and omit `sync_error`.
10. If `sync_to_lotw=true`, apply the upload rules in `SyncWithLotw` after the local save.
    - Do not hold the shared logbook lock while TQSL runs.
    - Set `LogQsoResponse.lotw_sync_success=true` on success.
    - Keep the local QSO on failure. Put a safe message in `lotw_sync_error`.
    - For an excluded QSO, `LogQsoOnce` records a failed LoTW request without an upload claim.
11. Return the generated `local_id` and a successful QRZ `qrz_logid`.
    The response does not contain a `QsoRecord`.
    Clients that need the stored row call `GetQso`.

**Time and frequency rules**

- Compare the complete UTC timestamps, including nanoseconds.
  If present, `utc_end_timestamp` must equal or follow `utc_timestamp`.
  The TUI and Win32 interpret an earlier time of day without an end date as the next UTC day.
- Check the transmit and receive values separately.
  A split or satellite contact can use different bands.
  The transmit band is mandatory. The receive band is optional.
  Each specified band must be a defined `Band` value.
- A frequency is optional. Use the value in Hz if present.
  Otherwise, convert the legacy value from kHz to Hz without unsigned overflow.
  The result must be positive.
- If the rig frequency table identifies a band, the specified band for that frequency must match.
  Accept positive frequencies outside the table. Do not infer a missing receive band.

**Error semantics:**
- `INVALID_ARGUMENT` - missing or invalid required fields.
- `FAILED_PRECONDITION` - no active station profile set (station context unavailable).
- `INTERNAL` - storage write failure.

#### UpdateQso

Updates an existing QSO record by `local_id`.

**Behavior:**
1. Look up the existing record by `local_id`.
2. Treat `request.qso` as a full replacement of all caller-owned QSO fields. Proto3 default values clear scalar fields, absent optional fields clear those fields, and `extra_fields` replaces the existing map. This RPC is not a patch operation because the request has no `FieldMask`.
3. Set `updated_at` to the current UTC time.
4. If the QSO was previously synced, set `sync_status` to `SYNC_STATUS_MODIFIED`.
   The engine owns `sync_status` and `qrz_logid` during an update.
   A client request MUST NOT change these values.
   A client MUST NOT change a `LOCAL_ONLY` row to `SYNCED` through `UpdateQso`.
   A client also MUST NOT claim a `qrz_logid`.
   An edit changes `SYNCED` to `MODIFIED`.
   A successful step 6 sync changes `MODIFIED` to `SYNCED`.
5. Persist the updated record.
6. If `sync_to_qrz=true`, immediately push the updated record to QRZ Logbook.
   This operation uses the per-operation sync in Section 7.3.
   - If the row has a `qrz_logid`, use REPLACE.
   - If the row does not have a `qrz_logid`, use INSERT.
   - On success, save the QRZ-assigned `qrz_logid`.
   - Set `sync_status=SYNC_STATUS_SYNCED`.
   - Set `UpdateQsoResponse.sync_success=true`.
   - On failure, keep the current local sync state.
   - Set `sync_success=false`.
   - Put a clear message in `sync_error`.
   - If sync was not requested, set `sync_success=false` and omit `sync_error`.
   - The local save MUST succeed for all sync results.
7. Preserve LoTW confirmation fields from the stored record.
   Keep an existing upload exclusion. Accept a new exclusion on an update, a merge, or an import refresh.
   Change an uploaded or confirmed state to `LOTW_SYNC_STATUS_MODIFIED` only if the contact data changes.
   Compare both callsigns, UTC start, both bands, both frequencies, mode, submode, propagation mode, satellite name, and satellite mode.
   Changes to notes, comments, or location details for the other station do not require another upload.
8. If `sync_to_lotw=true`, apply the upload rules in `SyncWithLotw`.
   Use the LoTW result fields in `UpdateQsoResponse`.
9. Return `success=true`.
   The response does not contain a `QsoRecord`.
   Clients that need the stored row call `GetQso`.

The engine preserves all engine-owned fields from the existing row.
These fields include `local_id`, `station_callsign`, `station_snapshot`, `activation_session_id`, `created_at`, `qrz_logid`, and `qrz_bookid`.
Use `SetQsoActivation` to change a link. See section 3.14.
They also include sync state, delete state, and optional QRZ linkage.
When a client shows the station callsign, station snapshot, QRZ links, or LoTW confirmations, it must make these values read-only.
The operator can change the active station profile for new QSOs without changing an existing QSO.

For an RST component that a client changes, apply the `LogQso` range rules.
The engine MUST preserve an unchanged legacy component even if it is outside those ranges.
The engine MUST preserve an unchanged nonfinite legacy worked coordinate.
An added or changed worked coordinate MUST be finite.
Check the time pair, transmit values, and receive values as three independent groups.
Apply the time and frequency rules only to groups that changed.
Use the stored record for this comparison.
These client validation rules do not change ADIF import behavior.
The engine resolves records only by `local_id`.
A missing ID is `INVALID_ARGUMENT`.
An unknown ID is `NOT_FOUND`.

Clients that round-trip a complete `QsoRecord` during an edit MUST preserve `RstReport.raw`.
Signed digital reports include values such as `+11` and `-10`.
They are not legacy RST digit fields.
They MUST remain exact when an unrelated field changes.
This requirement includes a QRZ enrichment change.

**Error semantics:**
- `NOT_FOUND` - no QSO with the given `local_id`.
- `INVALID_ARGUMENT` - invalid field values.
- `INTERNAL` - storage write failure.

#### MergeQsoUpdate

The client sends the original QSO and its edited QSO. Both records identify the same local QSO. The engine compares the original, draft, and current records. It applies non-overlapping changes and preserves engine-owned fields. It treats each extra-field key as a separate value.

Related values form conflict groups. These include band and frequency, mode and submode, receive band and frequency, and start and end time. Callsign changes can also form a group with station enrichment fields. When both clients change a group to different values, the engine returns the current QSO and the conflicting groups. It does not commit the draft or start sync.

The operator chooses the current value or draft value for each complete conflict group. The client retries with those choices and the exact current QSO from the conflict response. If the current QSO changed again, the engine returns a new conflict response. The client must compare the new values before it retries. The engine uses an atomic comparison and update to prevent a change between its comparison and commit.

The engine returns the stored QSO after a successful update and any requested sync. The legacy `UpdateQso` RPC remains available and accepts a full replacement without the original record. Legacy updates do not get the concurrent merge guarantee.

Apply the `UpdateQso` validation rules to the merged record before storage.
The CLI uses `MergeQsoUpdate` for edits and for enrichment after Cabrillo import.
Avalonia and the CLI allow 15 seconds for each merge request.
If the deadline expires or the connection fails, the outcome is unknown. Check the current contact before a retry.
The `update` command returns exit code 2 on a conflict.
If the engine lacks this RPC, the command returns exit code 1 without a replacement write.

#### DeleteQso

Soft-deletes a QSO record by `local_id`. See §7.8 for the complete state-transition contract.

**Behavior:**
1. Look up the existing record by `local_id`.
2. Set its tombstone and, when requested and possible, queue a remote QRZ delete.
3. Return success without physically removing the row.

**Error semantics:**
- `NOT_FOUND` - no QSO with the given `local_id`.
- `INTERNAL` - storage delete failure.

#### GetQso

Retrieves a single QSO record by `local_id`.

**Behavior:**
- Return the full `QsoRecord` if found.

**Error semantics:**
- `NOT_FOUND` - no QSO with the given `local_id`.

#### ListQsos

Streams QSO records matching optional filter criteria.

**Behavior:**
- Apply filters from the request: time range (`after`/`before`), `callsign_filter`, `band_filter`, `mode_filter`, `contest_id`, `limit`, `offset`.
- `after` and `before` are **inclusive** boundaries (`utc_timestamp_ms >= after` and `utc_timestamp_ms <= before`). The result MUST include a QSO that matches a boundary.
- `callsign_filter` matches a substring in **either** `station_callsign` **or** `worked_callsign`. The engine normalizes uppercase values. Thus, database collation does not change the result.
- Sort by `QsoSortOrder` (default: newest first).
- Stream one `ListQsosResponse` per matching QSO record.
- An empty logbook produces zero stream messages (not an error).

**Error semantics:**
- `INVALID_ARGUMENT` - malformed filter values.

#### BackfillQsoEnrichment

Fills missing QSO fields with QRZ XML callsign data.

**Behavior:**

1. Select active QSO rows by `local_id`.
2. Apply the optional inclusive `after` and `before` UTC filters.
3. Exclude soft-deleted rows.
4. Normalize each exact callsign with the lookup coordinator rules.
5. Keep slash callsigns as separate keys.
6. Perform one lookup for each unique key through `LookupCoordinator`.
7. Process lookups with conservative bounded concurrency.
8. Fill only fields that are absent, empty, or whitespace-only.
9. Keep each existing nonblank field unchanged.
10. In preview mode, count changes without storage writes.
11. In apply mode, use an atomic semantic compare-and-update operation. Protobuf
    wire bytes are not a valid comparison key because map entry order is not stable.
12. If the row changed after the scan, skip the write and count a concurrent edit.

The operation supports these QSO fields:

- `worked_operator_name`
- `worked_grid`
- `worked_country`
- `worked_dxcc`
- `worked_state`
- `worked_county`
- `worked_cq_zone`
- `worked_itu_zone`
- `worked_continent`
- `worked_latitude`
- `worked_longitude`

The operation does not create QSO rows.
It does not call the QRZ Logbook API.
It does not change `qrz_logid` or `sync_status`.
It does not fill the worked grid or coordinates for portable contacts.
This rule applies to slash callsigns and contacts with a worked park or summit reference.
The lookup record does not verify the operating location for that call.
The operation keeps any existing `worked_grid` value.
Repeated apply operations are idempotent.

`BACKFILL_QSO_ENRICHMENT_MODE_UNSPECIFIED` uses preview behavior.
Only one backfill can run in one engine process.
A second request returns `RESOURCE_EXHAUSTED`.
Client cancellation stops new lookup and write work.
If a provider lookup is already active, the backfill waits for that independently
bounded shared operation to finish before releasing its one-run lease.
Each lookup waiter can cancel its own wait without cancelling shared provider work
for other callers.

`after` and `before` must be valid protobuf timestamps: seconds must be in
`[-62135596800, 253402300799]` and nanos must be in `[0, 999999999]`.
The engine returns `INVALID_ARGUMENT` for invalid timestamps or when `after` is
later than `before`.

The response values are cumulative.
`candidates` counts active rows with missing target fields and a nonblank worked callsign.
`found`, `not_found`, and `errors` count unique callsigns.
`changed`, `unchanged`, `concurrent_edits`, and `storage_errors` count QSO rows.
The server sends a terminal response with `complete=true`.
CLI clients treat a stream without that terminal response, or a completed summary
with lookup or storage errors, as failure. Not-found lookups remain successful.

#### SyncWithQrz

Initiates a bidirectional sync with the QRZ logbook API.

**Behavior:**

The sync follows the ordered lifecycle in §7.3:

1. Resolve QRZ `STATUS` and the logbook owner before downloading.
2. Under the review-safe conflict policy, pre-upload locally modified QRZ-linked rows before downloading so stale remote data cannot overwrite local corrections.
3. Download and reconcile remote QSOs.
4. Upload local-only and remaining modified rows, then push pending remote deletes.
5. Persist sync metadata from the `STATUS` result.

New records use a normal INSERT. Modified records use the documented `OPTION=REPLACE` value exactly. Engines must not append a `LOGID` selector to that option. QRZ matches the duplicate from the ADIF identity fields and returns the affected `qrz_logid`. On success, update `sync_status` to `SYNC_STATUS_SYNCED` and record that returned value.

   **Previous-callsign rewrite (issue #337).** QRZ logbooks are bound to a single callsign and reject ADIF whose `STATION_CALLSIGN` does not match the logbook owner. Operators who have changed callsigns (for example KB7QOP → AE7XI) keep historical QSOs locally with the old call. To avoid those rejections, engines MUST:

   - Fetch the QRZ logbook owner callsign once per sync via QRZ `STATUS` before the download phase. Reuse the same result for the metadata phase. Do not call `STATUS` twice.
   - If `STATUS` fails or returns an empty owner, fall back to the cached `sync_metadata.qrz_logbook_owner`.
   - Per upload, when the resolved owner is non-empty and differs (case-insensitive, trimmed) from the QSO's `station_callsign`, rewrite the upload payload only:
     - Set the payload's `station_callsign` (and `station_snapshot.station_callsign`) to the owner.
     - If `station_snapshot.operator_callsign` is empty, set it to the original `station_callsign`. This action preserves the historical operator as ADIF `OPERATOR`.
   - The rewrite MUST NOT modify the local stored row. Skip the rewrite when `station_callsign` contains a `/`. These callsigns usually belong to a different QRZ logbook.

   *Known limitation:* during the next download, remote-wins merge logic can change local `station_callsign` to the book owner. The historical operator remains in `station_snapshot.operator_callsign`. A future change will transfer the original value in `APP_QSORIPPER_ORIG_STATION_CALLSIGN`.

The metadata phase updates `sync_metadata` with the QRZ QSO count, last sync timestamp, and logbook owner callsign from the initial `STATUS` call. Because `STATUS` precedes upload, the persisted `qrz_qso_count` reflects the pre-upload count. The next cycle observes the post-upload count.

The server stream MUST contain a terminal response with `complete=true`. Engines SHOULD emit intermediate responses while they produce work. Each implementation defines the intermediate detail.

**Response fields (`SyncWithQrzResponse`):**

| Field | Type | Description |
|---|---|---|
| `total_records` | `uint32` | Total records in scope for the sync pass. |
| `processed_records` | `uint32` | Records processed so far. |
| `uploaded_records` | `uint32` | Records successfully uploaded to QRZ. |
| `downloaded_records` | `uint32` | Records downloaded (inserted or merged) from QRZ. |
| `conflict_records` | `uint32` | Records flagged for conflict resolution. |
| `current_action` | `string` (optional) | Human-readable status string for progress display. |
| `complete` | `bool` | `true` on the terminal message. `false` on intermediate progress. |
| `error` | `string` (optional) | Accumulated error summary if any phase encountered failures. |
| `remote_deletes_pushed` | `uint32` | Number of pending remote deletes successfully pushed to QRZ (Phase 2.5). |
| `deletes_skipped_remote` | `uint32` | Number of download records skipped because they matched a soft-deleted local row (Phase 1). |
| `duplicate_replaces` | `uint32` | Legacy counter. Engines that follow this specification return zero. |

**Error semantics:**
- `FAILED_PRECONDITION` - QRZ logbook credentials are not configured. The engine returns this value before the first stream message.
- Failures discovered before the first stream message use the appropriate gRPC status (`UNAVAILABLE` or `INTERNAL`).
- After the first stream message, report later failures in the terminal response.
  Set `complete=true`, and populate `error`.
  This rule applies to integration, storage, parsing, and per-QSO failures.
  These failures do not change the transport status.

#### SyncWithLotw

Both engines use the same upload and confirmation rules.
An omitted `upload` or `download` field enables that phase.
Reject a request that disables both phases with `INVALID_ARGUMENT`.
Check the settings for each requested phase before the first response.
Return `FAILED_PRECONDITION` if a required setting is missing or invalid.

**Upload**

1. Select active QSOs in the local-only, queued, modified, or failed LoTW state.
2. Exclude a QSO with `LOTW_QSL_SENT=N`, `I`, an unknown sent status, or an explicit false `lotw_sent`.
   A missing flag, `R`, or `Q` permits an upload. A previous `Y` does not prevent a correction.
3. Compare the QSO with the active station profile for this request.
   Use the effective location, including any active session.
   Require the same station callsign. Check the saved station snapshot if present.
   Reject conflicting callsigns, states, counties, DXCC values, or grids.
   For two known grids, require the shorter grid to match the start of the longer grid.
   Count each incompatible QSO as an error. Continue with compatible QSOs.
4. Get the LoTW upload guard for each candidate. Check the current QSO again when the store reserves the attempt.
   Do not repeat an unresolved upload. Do not change the QRZ upload state.
5. Check the reserved records before staging. Use one temporary ADIF file and one TQSL location for the batch.
6. On complete success, set `lotw_sent_date`. Set `lotw_sent=true` and `lotw_sent_status=QSL_STATUS_YES` unless the operator added an exclusion.
   Set an unchanged QSO to `LOTW_SYNC_STATUS_UPLOADED`. Keep any later confirmation, conflict, or local correction.
7. If staging or process startup fails, the engine knows that TQSL sent no records.
   TQSL exit code `8` also indicates that TQSL processed no records.
   Mark each eligible QSO as failed. Release only the corresponding claims.
   Record a failed LoTW request for the associated `LogQsoOnce` operation. Permit a later explicit sync.
8. Keep claims for unknown results, including a timeout, partial processing, or a connection failure.
   Do not count a partial batch as uploaded. Require operator review before another attempt.

**Confirmation download**

1. Use the saved `APP_LoTW_LASTQSL` for an incremental request.
   Set `qso_qslsince=1970-01-01` for a full sync or if no valid value exists.
   This explicit date prevents an earlier account query from limiting the first download.
2. Validate the complete ADIF report before the first write.
   Require one header, an integer `APP_LoTW_NUMREC`, and that number of complete records.
   Reject duplicate fields, incomplete records, or invalid dates.
   Each record needs a call, UTC date and time, band, and mode.
   Require `QSL_RCVD=Y` or the legacy `LOTW_QSL_RCVD=Y`. Reject a contradictory value.
   A report error keeps the previous download time and does not undo a successful upload.
3. Match active QSOs by station callsign, worked callsign, band, and mode.
   Use `STATION_CALLSIGN` first. Use `APP_LoTW_OWNCALL` only as a fallback.
   Never substitute the owner or operator.
   If `MODE` is absent, use a recognized `APP_LoTW_MODE`.
   Reject a match with an unknown band, an unknown mode, or conflicting submodes.
   Permit a difference of at most 30 minutes between UTC start times, including nanoseconds.
4. For one match, set `lotw_received=true`, `lotw_received_status=QSL_STATUS_YES`, and `LOTW_SYNC_STATUS_CONFIRMED`.
   Use `LOTW_QSLRDATE`, then `QSLRDATE`, then the existing date. Do not invent a date.
   Fill missing grid, state, county, country, DXCC, CQ zone, and ITU zone values for the worked station.
   Preserve notes, comments, and existing location data.
   Set `worked_grid_unverified` when a portable contact gets a missing grid.
5. Check the current QSO before each conditional write.
   Count a lost match as unmatched. Count three failed conditional writes as a conflict.
   For multiple matches, mark the remaining candidates as conflicts. Count the report record once.
   Count a report record without a match as unmatched.
6. Save the new `APP_LoTW_LASTQSL` only after report processing succeeds.
   Retain the previous value if the report omits the field.

**Result**

The server stream MUST end with one response that has `complete=true`.
Report upload, confirmation, unmatched, conflict, and error counts.
`total_records` counts active local QSOs. `processed_records` counts uploads and report records.
Both phases can process the same QSO.
Report failures after the first response in the terminal response.
Keep the local QSO on failure.
Omit credentials, raw signer output, and report queries from errors.

#### GetSyncStatus

Returns the current sync metadata state.

**Behavior:**
- Return live local and pending-upload counts plus `sync_metadata` values: QRZ QSO count, last sync timestamp, and logbook owner callsign.
- Report `is_syncing`, `next_sync`, `auto_sync_enabled`, and `last_sync_error` from the live scheduler/sync lifecycle.
- If the Rust scheduler cannot calculate `next_sync`, it clears that field and sets `last_sync_error`.
- `auto_sync_enabled` is true only when periodic sync is enabled and a non-empty QRZ Logbook API key is available.
- If no sync has ever occurred, return zero remote count and no last-sync timestamp.

**Error semantics:**
- `INTERNAL` - storage read failure.

#### ImportAdif

Imports QSO records from a client-streamed ADIF payload.

**Behavior:**
1. Receive `ImportAdifRequest` messages, each containing an `AdifChunk` (a fragment of ADIF text).
2. Concatenate all chunks into a complete ADIF document.
3. Parse the ADIF document into individual QSO records.
4. Normalize each QSO and check for duplicates. Generate a `local_id` only for a new contact.
5. Return `records_imported`, `records_skipped`, `records_updated`, and sanitized warning strings. The response has no separate total or error fields.

For a refresh, read the current QSO and merge the import into that record.
Commit the result only if the current QSO has not changed.
If another writer changes the QSO, read it again and repeat the merge.
If the matched QSO is deleted, unavailable, or no longer matches, skip it and report a warning.
If repeated writes prevent the update, skip it and report a warning.

Treat slash callsigns and worked POTA or SOTA references as signs of portable operation.
Count imported or refreshed portable contacts with nonempty source grids.
Include their count in one warning. Do not include skipped records in that count.
Preserve the supplied grids. The import does not verify their source locations.
Set `worked_grid_unverified` on each accepted portable record with a source grid.
Keep this marker with the grid through storage and unrelated edits.
Clear the marker when an operator changes the grid.
Apply the same marker to grids downloaded from QRZ.
An unset marker does not mean that a location has been verified.

Clients must not copy a callsign lookup grid to a portable QSO.
For other contacts, the CLI can fill a missing grid.
It must preserve an explicit grid or an explicit empty value.

The operator can confirm a worked park or summit for one contact.
The CLI accepts `--worked-site` with `log` or `update`.
Set the worked reference and use `LookupActivity` with the exact program and reference.
Use the returned grid only for the same worked callsign, reference, and program.
Keep a supplied grid, an explicit clear, and any existing source warning.
On a missing or unusable result, keep the reference and leave a missing grid blank.
Do not infer a worked location from stored references, a local activation, or a catalog refresh.

**Portable activity references**

Keep one `QsoRecord` and one `local_id` for a physical contact.
Multiple parks on either side do not change the import identity or the number of records.
Keep `contest_id` independent of these fields.

| ADIF field | QsoRecord field | Content |
| --- | --- | --- |
| `MY_POTA_REF` | `my_pota_refs` | Ordered list of local parks |
| `POTA_REF` | `pota_refs` | Ordered list of worked parks |
| `MY_SOTA_REF` | `my_sota_ref` | One optional local summit |
| `SOTA_REF` | `sota_ref` | One optional worked summit |

Use one string per park in the API.
Use a comma between parks in ADIF.
Remove outer ASCII whitespace from each reference and use uppercase ASCII letters.
Keep leading zeros and location qualifiers.
Keep the first occurrence of each normalized park in its original order.
Treat a qualified reference and its unqualified form as different references.

Check the complete normalized string against these patterns.

- POTA uses `[A-Z0-9]{1,4}-[0-9]{4,5}(@[A-Z]{2}-[A-Z0-9]{1,3})?`.
- SOTA uses `[A-Z0-9]{1,6}/[A-Z0-9]{1,5}-[0-9]{3,5}`.

Reject invalid dedicated fields on create and update.
Catalog membership is optional.
Use an empty list or an absent summit to clear a field in a full update.
In a protected merge, compare each list as one ordered value.
Do not merge worked references across different worked callsigns.

On ADIF import or storage read, move valid legacy values from `extra_fields` to empty dedicated fields.
Keep an invalid source field in full in `extra_fields`, even when a dedicated value exists.
This includes a list with an empty or invalid item.
Remove valid shadow copies when a dedicated value exists.
For different case variants of one tag, use the first valid key in ordinal order.
If all variants are invalid, export only the first key in ordinal order.
An import refresh replaces each supplied valid list or summit and keeps omitted fields.
For a linked QSO, keep the local references of the activation program.
Export each standard field once.
Preserve `SIG`, `SIG_INFO`, `MY_SIG`, and `MY_SIG_INFO` independently in `extra_fields`, including their original whitespace.
A reference alone does not start an activation or verify the worked grid.

**Import identity and duplicate handling**

The local ID identifies a QSO in the logbook.
Import keys do not replace the local ID.
Search active and deleted records in this order.

1. Match the producer namespace and its canonical identifier.
2. Match the original import fingerprint.
3. Compare the current station callsign, worked callsign, band, mode, submode, frequency, and UTC timestamp.

The first registered producer is `potacat`.
Read its identifier from `APP_POTACAT_UUID`.
Accept 32 hexadecimal digits or the standard 36-character UUID with hyphens.
Reject the all-zero UUID as a key.
Use `potacat:` and the lowercase, hyphenated UUID for the index.
Keep the original ADIF value in `extra_fields` for export.
Unregistered fields and invalid UUIDs remain ordinary ADIF fields.

For POTACAT, send one WSJT-X type 12 record per physical contact.
Use the same `APP_POTACAT_UUID` for each transmission of that contact.
Put all local parks in `MY_POTA_REF` and all worked parks in `POTA_REF`.
Separate the parks with commas.
Use `MY_SOTA_REF` and `SOTA_REF` for the local and worked summits.
Keep other program fields, including WWFF data, in `extra_fields`.
See the [complete example](../../tests/fixtures/potacat_portable.adi) and [POTACAT output limits](../integrations/activity-catalog.md#check-a-contact-from-potacat).

The producer UUID identifies a contact only.
The engine has no automatic mapping from an external visit to an activation session.
Use `SetQsoActivation` for an explicit assignment after import.
Do not combine contacts with different producer UUIDs by callsign and time.

Both engines compute `APP_QSORIPPER_IMPORT_FINGERPRINT` from the normalized source QSO.
Ignore any supplied fingerprint and omit it from ADIF export.
The v1 format uses U+001F between fields.
The fields are `v1`, station callsign, worked callsign, UTC seconds with nine fractional digits, band number, mode number, submode, Hz, and legacy kHz.
Use uppercase callsigns and submode.
Use empty fields for absent values.
Keep the original producer key and fingerprint during edits.

An ambiguous key or a conflicting producer ID stops the match.
If a producer ID matches a different contact, skip the record and report an identity conflict.
Do not put the producer value or ADIF text in the warning.
If the fingerprint matches a contact that the operator corrected, keep the correction.
Never restore a deleted contact during import.

For ordinary duplicates, skip the record unless the caller requests a refresh.
Use the current contact fields to check compatibility before a refresh.
Timestamp matching must support ADIF sources that have minute precision.
N1MM contest exports are one example.

Match a second-precision QSO in the same displayed minute when either value has minute precision.
Small frequency differences must not create a duplicate when the contact identity matches.

UDP requests a refresh. Startup recovery does not.
Apply nonempty import fields to the latest compatible contact.
Keep fields that the source omitted, including operator notes.
Keep the local ID, creation time, station snapshot, confirmation state, and QRZ links.
Skip an unchanged contact without a write or a new upload.
Count only changed contacts in `records_updated`.

**Storage and migration**

Both storage adapters index producer keys and fingerprints.
Keep producer keys unique during concurrent writes.
Reserve a deleted contact's key until purge.
SQLite stores the derived keys in `qsos.external_identity` and `qsos.import_fingerprint`.
On upgrade, derive both columns from the stored protobuf records in one transaction.
Do not change the source records.
Keep all legacy rows if a key occurs more than once.
Block automatic updates for ambiguous keys.
Review the contacts before a manual correction or purge.

WSJT-X ingestion and manual ADIF imports MUST use this import path.
Future ADIF recovery inputs MUST also use it.
Thus, all sources use the same duplicate, station-profile, refresh, and storage behavior.

**Error semantics:**
- `INVALID_ARGUMENT` - ADIF content is malformed or unparseable.
- `INTERNAL` - storage write failure.

#### ExportAdif

Streams the logbook as an ADIF document.

**Behavior:**
1. Query all QSO records (optionally filtered by the request parameters).
2. Serialize each QSO to ADIF format.
3. Stream `ExportAdifResponse` messages, each containing an `AdifChunk`.
4. When `include_header=true`, the first chunk contains the ADIF header. When false, the engine emits no header.
5. Preserve `extra_fields` from imported QSOs for lossless round-trip.

**Error semantics:**
- `INTERNAL` - storage read or serialization failure.

### 3.3 LookupService

**Proto file:** `proto/services/lookup_service.proto`

Callsign lookup and DXCC enrichment.

#### RPCs

| RPC | Request | Response | Mode |
|---|---|---|---|
| `Lookup` | `LookupRequest` | `LookupResponse` | Unary |
| `StreamLookup` | `StreamLookupRequest` | `stream StreamLookupResponse` | Server-streaming |
| `GetCachedCallsign` | `GetCachedCallsignRequest` | `GetCachedCallsignResponse` | Unary |
| `GetDxccEntity` | `GetDxccEntityRequest` | `GetDxccEntityResponse` | Unary |
| `BatchLookup` | `BatchLookupRequest` | `BatchLookupResponse` | Unary |

#### Lookup

Performs a single callsign lookup.

**Behavior:**
1. Check the local lookup cache first. If a fresh, non-expired result exists, return it immediately with `cache_hit = true`.
2. If no cache hit, query the QRZ XML API.
3. Normalize the QRZ response into a `CallsignRecord`.
4. Cache the result in the `lookup_snapshots` store with an expiry timestamp.
5. Enrich with DXCC entity data if available.
6. Return a `LookupResult` containing the `CallsignRecord`, lookup state, latency, and cache hit status.
7. Populate `prior_qsos` and `prior_qso_total_count` from the local logbook for every non-`Loading` result (`Found`, `NotFound`, `Stale`, cache hit, batch entry). See [3.3.1 Prior QSO history](#331-prior-qso-history) below.

Desktop clients can use this RPC for fast entry and advanced QSO-card workflows.
These clients must debounce user input.
They must also cancel stale UI requests.
They must use this shared lookup service for callsign enrichment.
They must not duplicate QRZ XML logic in the UI.

Credentials supplied through setup remain available after an engine restart.
The engine stores them in the platform credential store.
The engine never stores them in the shared TOML file.
See §6.3.

**Slash-call fallback:** A callsign can contain a `/` modifier, such as `W1AW/7`.
If the full lookup fails, remove the modifier.
Then retry with the base callsign.
Populate `base_callsign`, `modifier_text`, and `modifier_kind` on the result.

The engine returns the requested callsign in `queried_callsign`, including for an alias or a slash callsign.
Clients compare this value with the request after trimming spaces and ignoring case.
If the values differ, the client must not use the result.
If a legacy response omits the query, a found record must identify the request by callsign, cross-reference, or alias.
An operator can still save the QSO without lookup data.

**In-flight deduplication:** If a lookup for the same callsign is already in progress, coalesce the request rather than firing a duplicate QRZ query.

**Error semantics:**
- `NOT_FOUND` - callsign not found in QRZ (this is a valid result state, not a gRPC error. Return `LookupState.LOOKUP_STATE_NOT_FOUND`).
- `UNAVAILABLE` - QRZ API unreachable (return `LookupState.LOOKUP_STATE_ERROR` in the result).
- The engine represents missing QRZ credentials with `LookupState.LOOKUP_STATE_ERROR`. It supplies a sanitized authentication or configuration message.

#### StreamLookup

Performs a callsign lookup with streaming progress updates.

**Behavior:**
- Emits a `Loading` `LookupResult` immediately, **before** any cache or provider work, so clients get instant feedback that the request is in flight.
- When `skip_cache=true`, bypass fresh and stale cache reads and proceed directly from `Loading` to provider work.
- If a fresh cache entry exists, emits a `Found` (or `NotFound`) update and closes the stream.
- If a stale cache entry exists, emits a `Stale` update with the cached record, then continues to the provider.
- After the provider call completes, emits the final `Found`, `NotFound`, or `Error` update and closes the stream.
- Engines must push updates to the transport when they produce them. Engines must not buffer the complete transition sequence.

**Error semantics:** Use the same semantics as `Lookup`.
A request error returns a final `LookupResult` with state `LOOKUP_STATE_ERROR`.
A transport failure cancels the active work without a panic.
A client stream disconnect is one transport failure.

#### GetCachedCallsign

Returns a cached lookup result without querying the external provider.

**Behavior:**
- Query the `lookup_snapshots` store for the requested callsign.
- If found and not expired, return the cached `CallsignRecord`.
- If not found or expired, return an empty result (not an error).

**Error semantics:**
- `INTERNAL` - storage read failure.

#### GetDxccEntity

Returns DXCC entity information for a given DXCC code.

**Behavior:**
- Look up the `DxccEntity` by numeric DXCC code from the engine's DXCC reference data.
- Return country name, continent, zones, and geographic data.
- Engines that derive entity data from the embedded ADIF DXCC table populate
  `dxcc_code`, `country_name`, `continent`, `cq_zone`, and `itu_zone`. Optional
  geographic fields (`utc_offset`, `latitude`, `longitude`, `notes`) remain unset
  unless the engine has access to a richer reference source (for example, QRZ DXCC
  XML).
- Prefix-based lookup (`GetDxccEntityRequest.prefix`) is reserved for a future engine
  release that integrates QRZ's prefix reduction algorithm. Engines that have not yet
  shipped prefix support must return `UNIMPLEMENTED` for that branch and `INVALID_ARGUMENT`
  when neither `dxcc_code` nor `prefix` is set.

**Error semantics:**
- `NOT_FOUND` - unknown DXCC code.
- `UNIMPLEMENTED` - request used the `prefix` branch and the engine has not yet
  implemented prefix-based DXCC resolution.
- `INVALID_ARGUMENT` - the request contains neither `dxcc_code` nor `prefix`.

#### BatchLookup

Performs lookups for multiple callsigns in a single request.

**Behavior:**
- Accept a list of callsigns.
- Perform lookups for each (cache-first, then external).
- Return a list of `LookupResult` entries, one per input callsign.
- Order of results matches order of input callsigns.
- Engines must limit concurrency.
- Reference implementations limit parallel lookups to 5.
- Engines must reuse the unary `LookupCoordinator` path. This keeps cache, debounce, and provider fallback behavior consistent.
- Empty input is valid and returns an empty `results` list.

**Error semantics:**
- The engine reports each callsign error in its `LookupResult` entry, not as a top-level gRPC error.
- `INTERNAL` - orchestration failure before the engine produces a result for each callsign.

#### 3.3.1 Prior QSO history

Every `LookupResult` returned by `Lookup`, `StreamLookup`, `GetCachedCallsign`, and `BatchLookup` (except the initial streaming `Loading` placeholder) must include the operator's prior contacts with the queried callsign:

- `prior_qsos` - most-recent-first list of `QsoHistoryEntry` records, capped at the engine's history limit (the reference implementations use 25). Each entry carries `local_id`, `utc_timestamp`, `band`, `mode`, `submode`, `frequency_hz`, `frequency_rx_hz`, and `contest_id`.
- `prior_qso_total_count` - total active prior QSOs with the worked callsign regardless of the cap, so clients can render "47 prior contacts (showing 25)".

The engine recalculates history for each response.
It does not cache history in the lookup snapshot store.
Thus, manual logbook edits appear immediately.
The query makes an exact, case-insensitive `worked_callsign` match.
It searches only active logbook rows.
A substring match can produce incorrect history, such as `K7A` matching `K7AB`.

The `Loading` streaming placeholder MUST NOT contain history.
History increases its latency.

Storage backends use a dedicated `list_qso_history(worked_callsign, limit) -> { entries, total }` query. SQLite implementations must reuse the `idx_qsos_worked_callsign` index.

The history shape supports future contest duplicate checks.
`(band, mode, contest_id)` supports the common duplicate rules.
`contest_id` separates current-contest contacts from past contacts.
Contest mode is not part of this contract.
Add it later with new `LookupRequest` and `LookupResult` fields.
This additive change must not break existing clients.

### 3.4 RigControlService

**Proto file:** `proto/services/rig_control_service.proto`

Rig integration via the rigctld protocol.

#### RPCs

| RPC | Request | Response | Mode |
|---|---|---|---|
| `GetRigStatus` | `GetRigStatusRequest` | `GetRigStatusResponse` | Unary |
| `GetRigSnapshot` | `GetRigSnapshotRequest` | `GetRigSnapshotResponse` | Unary |
| `TestRigConnection` | `TestRigConnectionRequest` | `TestRigConnectionResponse` | Unary |

#### GetRigStatus

Returns the current rig connection status.

**Behavior:**
- Return a `RigConnectionStatus` value: `Connected`, `Disconnected`, `Error`, or `Disabled`.
- If rig control is disabled via configuration, return `Disabled`.

**Error semantics:**
- This RPC must always succeed. The engine reports connection problems in the status value, not as gRPC errors.

#### GetRigSnapshot

Returns the most recent normalized logging snapshot from the rig.

**Behavior:**
- Return a `RigSnapshot` containing required transmit-side `frequency_hz`, `band`, `mode`, optional `submode`, provider diagnostic `raw_mode`, optional split receive-side `frequency_rx_hz` and `band_rx`, optional `tx_power_watts`, `status`, and `sampled_at`.
- In simplex operation, `frequency_hz` and `band` contain the current operating frequency and band. In split operation, they contain the transmit frequency and band when rigctld exposes it. `frequency_rx_hz` and `band_rx` contain the receive side.
- The rigctld provider reads the optional `TX_POWER_WATTS` level in watts.
- The provider MUST leave `tx_power_watts` absent if the endpoint rejects the level or returns an invalid value.
- The provider MUST NOT send `l RFPOWER` or `power2mW` commands during snapshot reads.
- Hamlib can change configured power during an `RFPOWER` read after a mode change.
- Frequency, mode, and split reads do not require power data.
- Split reads tolerate unsupported commands. `RPRT` errors or unparseable values leave optional fields absent without failure of the required frequency/mode snapshot.
- If the rig is disconnected or disabled, return a snapshot with appropriate status and no frequency/mode data.
- If the last snapshot is older than `QSORIPPER_RIGCTLD_STALE_THRESHOLD_MS`, mark it as stale.

**Error semantics:**
- This RPC must always succeed. The engine reports rig errors in the snapshot `status` and `error_message` fields.

#### Client logging behavior

- With rig tracking on, a new QSO uses the latest complete, supported rig snapshot.
- The client updates transmit frequency, band, and mode together. Callsign entry does not stop tracking.
- A contact prepared from a spot keeps its operating fields until the operator saves or clears the draft.
- An incomplete or unsupported snapshot does not change these three values.
- If the rig disconnects, the draft keeps its current values.
- With rig tracking off, the operator can set these values manually.
- In a new draft, a mode change updates default reports.
  The client keeps each report that the operator entered or cleared.
  It tracks the sent and received reports separately.
- The client does not apply rig updates to a historical QSO during an edit.
- The save request keeps the values from the start of the save.
- Automatic rig updates do not create a new operator draft during a retry.
  A successful retry must preserve a later operator edit.

If the client records split receive values, it uses the same snapshot for the receive and transmit values.

#### TestRigConnection

Tests TCP connectivity to a rigctld instance, including unpersisted setup values.

**Behavior:**
1. Resolve host and port independently from request overrides, then configured values, then the engine defaults.
2. Reject an explicitly supplied blank host or port outside `1..=65535` with `INVALID_ARGUMENT`. Do not silently fall back from an invalid override.
3. Attempt a TCP connection to the resolved endpoint.
4. If the connection succeeds, send a basic command (for example, `f\n`) and verify a response.
5. Return success/failure with diagnostics.

**Error semantics:**
- The engine reports connection and protocol errors in the response, not as gRPC errors.

#### Optional rig-control front door: standalone CatHub

`RigControlService` gets rig state from a rigctld-compatible endpoint.
On a multi-application station, the engine MUST NOT connect directly to the radio serial port.
Many applications share one radio.
Direct contention causes VFO changes, frequency drift, and PTT conflicts.

The supported topology uses one independently installed CatHub daemon.
CatHub owns the radio serial port.
It supplies a separate native-protocol endpoint to each client.
For polling, point `RigctldProvider` at a read-only Hamlib NET endpoint.
Optional spot tuning requires an endpoint that accepts frequency and mode changes.
See section 3.17 for the two enable conditions.
`QSORIPPER_RIGCTLD_HOST` and `QSORIPPER_RIGCTLD_PORT` identify this endpoint.
CatHub can also serve HDSDR, N1MM, ARCP-590, WSJT-X, and Log4OM.

Baseline polling does not send VFO-select or VFO-retarget commands.

CatHub puts all writes in sequence.
It owns the native radio push stream.
It controls PTT with one owner and a maximum transmit time.
The engine remains a read-mostly NET rigctl client.
It can use CatHub or a bare `rigctld`.
CatHub is not part of an engine.

Normal QsoRipper logging does not require it.

The engine uses `i`/`\get_split_freq` and `x`/`\get_split_mode` for optional split data.
CatHub serves these values from its universal radio snapshot.
The rigctld bridge forwards these commands to its private downstream rigctld.
When a backend cannot expose a value, CatHub returns `RPRT -11`.

The engine uses `l TX_POWER_WATTS` to read configured power from the Hamlib NET endpoint.
CatHub's native TS-590 backend reads the power setting with `PC;` and caches it.
CatHub returns the cached watts in one response.
The rigctld bridge leaves this value absent and skips downstream `RFPOWER` polling.
Bare rigctld and older CatHub versions can reject `TX_POWER_WATTS`.
The engine can still read the other rig fields from these endpoints.

- CatHub implementation and design: <https://github.com/treitforge/cathub>.
- QsoRipper integration setup: `docs/integrations/cathub-setup.md`.

Native `ts590` endpoints support an optional **single-VFO operating-VFO virtualization** policy.
Set `single_vfo = true` to enable it for an endpoint.
The endpoint does not expose the physical VFO letter.
It presents the operating receive VFO as VFO A.
It maps `FA` and `FB` reads and writes to the operating VFO.
It intercepts `FR` and `FT` VFO-select commands.

It forces the `IF;` active-VFO digit and split to `0`.

After an A/B switch, it sends the new operating VFO `FA`, `MD`, and `IF`.
This policy lets a single-VFO logger follow A/B switches.
N1MM Logger+ in SO1V mode is one example.
The policy is **off by default**.
Keep it off for dual-VFO control panels such as ARCP-590.
See design §8.4.2.

The same `single_vfo` policy is available on `[[hamlib_net]]` endpoints.
Some rigctld clients expect to receive on VFO A.
WSJT-X stops decoding when it sees VFO B as active.
Log4OM polls the fixed `\get_vfo_info VFOA` command.
Without virtualization, Log4OM can log the inactive VFO frequency.
A `single_vfo` Hamlib NET endpoint uses this strict contract:

- `get_vfo` reports `VFOA`.
- `get_vfo_info` maps the requested VFO to the operating VFO.
- `get_vfo_info` reports `Split: 0`.
- `get_split_vfo` reports `0` and `VFOA`.
- `set_split_vfo 1` returns `RPRT -11`.
- `\set_vfo ?` advertises only `VFOA`.

Use WSJT-X "Fake It" because this presentation cannot model a real split.
Reads and writes target the operating VFO.
Thus, frequency and mode are correct on each physical VFO.
The engine read-only endpoint keeps `single_vfo = false`.
Plain `get_freq` and `get_mode` already read the operating VFO.
Thus, WSJT-X tracks A/B without virtualization.

Log4OM polls `get_vfo_info VFOA` and requires virtualization.

Native TS-590 controllers can use the **transparent mirror** dialect.
ARCP-590 is one example.
Set `dialect = "ts590-transparent"` instead of the virtualizing `ts590` dialect.
A transparent endpoint behaves like a direct radio connection.
It forwards each request except PTT and auto-information without a change.
`format_notification` returns nothing.

The endpoint does not use a generated frame.

When auto-information is enabled, it relays the complete radio CAT stream.
This stream includes modeled and unmodeled frames.
The radio uses AI2 and reports each client change.
Thus, a transparent controller remains synchronized with the actual radio state.
This behavior prevents stale A/B state and a frozen frequency.
CatHub still owns the physical port.

PTT uses the shared single-owner lease.
CatHub virtualizes auto-information for each endpoint.
The radio remains in CatHub-owned AI2.
CatHub answers `ID;` and `PS;` locally.

Thus, the controller heartbeat does not cause radio traffic.
CatHub restores a delayed mirror with current raw state frames.
These frames include `FA`, `FB`, `FR`, `FT`, `MD`, and `IF`.
Do not use `ts590-transparent` with `single_vfo = true`.
The daemon rejects this combination during configuration validation.

For transparent relay, CatHub broadcasts a modeled native frame two times.
Virtualizing endpoints receive a combined modeled change.
Transparent endpoints receive an exact raw-native event.
CatHub broadcasts an unmodeled frame as one exact raw event.
Existing virtualizing dialects remain unchanged.
A mirror endpoint receives the exact radio stream.

The Hamlib NET endpoints accept the plain rigctld protocol.
WSJT-X, N1MM, and the engine use this protocol.
The endpoints also accept Hamlib Extended Response Protocol (ERP).
An ERP request puts a separator before the command.
`+` puts each record on a new line.
`;`, `|`, or `,` puts records on one line with that separator.

The reply repeats the long command name.
It sends labeled data records and ends with `RPRT x`.

Log4OM-NG uses only ERP.
It uses `;V ?` to get the supported VFOs.
It polls with `+\get_vfo_info VFOA`.
A conformant hub must implement ERP framing for these commands.
Plain protocol support is not sufficient for Log4OM.

##### Managed and external configuration

CatHub owns all CatHub configuration, defaults, migration, and semantic validation.
Its default path is `%APPDATA%\cathub\cathub.toml` on Windows.
On Unix, its default path is `$XDG_CONFIG_HOME/cathub/cathub.toml`.
`CATHUB_CONFIG_PATH` overrides the default path.

CatHub can also read `[cat_hub]` from the QsoRipper per-user `config.toml`.
In this mode, the launcher gives the unified path and section name to CatHub.
QsoRipper treats this table as opaque data.

For a launcher-managed process, the launcher gives CatHub `127.0.0.1:0` for the typed
WinKeyer API. CatHub binds an available loopback port. It publishes the effective endpoint
and process ID after all configured listeners bind. The launcher validates this runtime data.
It gives the endpoint to each engine through `QSORIPPER_CW_CATHUB_ENDPOINT`.
The configured Hamlib NET port stays fixed for external clients.

Multiple components write the same file.
Thus, each engine setup save MUST preserve unrelated data.
The engine replaces only its owned top-level tables:

- `logbook`
- `storage`
- `station_profile`
- `station_profiles`
- `qrz_xml`
- `qrz_logbook`
- `lotw`
- `sync`
- `rig_control`

The engine preserves `[cat_hub]`, `[launcher]`, and future component sections.
The engine replaces the `[wsjtx_ingest]` setup table only when the request contains
`SaveSetup.wsjtx_ingest`. It preserves omitted WSJT-X ingest settings. A conformant engine in any
language must implement this merge-preserving behavior rather than rewriting the whole file,
so it never clobbers another component's configuration.

The engine MUST preserve `[cat_hub]` exactly during each setup save.
The engine MUST NOT parse, validate, migrate, or write this table.
Malformed data and a newer CatHub schema MUST NOT prevent engine startup.
QsoRipper stores only its rigctld and CW client settings.
Use CatHub commands to manage either configuration layout.

### 3.5 SpaceWeatherService

**Proto file:** `proto/services/space_weather_service.proto`

Cached space weather data from NOAA SWPC.

#### RPCs

| RPC | Request | Response | Mode |
|---|---|---|---|
| `GetCurrentSpaceWeather` | `GetCurrentSpaceWeatherRequest` | `GetCurrentSpaceWeatherResponse` | Unary |
| `RefreshSpaceWeather` | `RefreshSpaceWeatherRequest` | `RefreshSpaceWeatherResponse` | Unary |

#### GetCurrentSpaceWeather

Returns the most recently cached space weather snapshot.

**Behavior:**
- Return a `SpaceWeatherSnapshot` with K-index, A-index, solar flux, sunspot number, geomagnetic storm scale, and fetch timestamps.
- If space weather is disabled, return a snapshot with `SpaceWeatherStatus.SPACE_WEATHER_STATUS_ERROR` and a sanitized explanatory error. The protobuf enum has no disabled value.
- When enabled, refresh before returning if there is no cache or the cache is past the configured refresh interval. Otherwise return the cached snapshot.
- If refresh fails after a previous successful fetch, return the cached values with `SPACE_WEATHER_STATUS_STALE`. Without usable cached data, return `SPACE_WEATHER_STATUS_ERROR`.

**Error semantics:**
- This RPC must always succeed. The engine reports unavailable data in the snapshot status.

#### RefreshSpaceWeather

Forces an immediate refresh from the NOAA APIs.

**Behavior:**
1. Fetch fresh data from NOAA SWPC endpoints (K-index JSON and solar indices text).
2. Parse and update the cached snapshot.
3. Return the new snapshot.

**Error semantics:**
- This RPC succeeds at the transport layer. The engine represents a disabled configuration or NOAA failure with an `ERROR` or `STALE` snapshot.

### 3.6 SetupService

**Proto file:** `proto/services/setup_service.proto`

First-run bootstrap and credential validation.

#### RPCs

| RPC | Request | Response | Mode |
|---|---|---|---|
| `GetSetupStatus` | `GetSetupStatusRequest` | `GetSetupStatusResponse` | Unary |
| `SaveSetup` | `SaveSetupRequest` | `SaveSetupResponse` | Unary |
| `GetSetupWizardState` | `GetSetupWizardStateRequest` | `GetSetupWizardStateResponse` | Unary |
| `ValidateSetupStep` | `ValidateSetupStepRequest` | `ValidateSetupStepResponse` | Unary |
| `TestQrzCredentials` | `TestQrzCredentialsRequest` | `TestQrzCredentialsResponse` | Unary |
| `TestQrzLogbookCredentials` | `TestQrzLogbookCredentialsRequest` | `TestQrzLogbookCredentialsResponse` | Unary |

#### GetSetupStatus

Returns the initial setup status.

**Behavior:**
- Check if a valid configuration and station profile exist.
- Return a `SetupStatus` indicating `complete` or `incomplete` with details about what is missing.
- Include configured `wsjtx_ingest` settings and live `wsjtx_ingest_status` diagnostics.
  An enabled ingestion configuration requires the WSJT-X ingest supervisor.
  A conformant supervisor MUST put its current state in `wsjtx_ingest_status`.
  See "WSJT-X ingest runtime behavior."

#### SaveSetup

Persists setup configuration and station profile.

**Behavior:**
1. Validate all provided fields.
2. Persist supplied QRZ passwords and API keys in the platform credential store. Never serialize them.
3. If credential storage fails, return `FAILED_PRECONDITION`. Do not report that setup saved the supplied secret.
4. Persist non-secret configuration and station/storage settings to the config path.
5. Apply the configuration to the running engine (activate the station profile, enable integrations).
6. Mark setup as complete.

An omitted QRZ secret keeps the stored secret unchanged.
A nonempty QRZ secret replaces the stored secret.
The engine must use the credential identifiers in §6.3.

**WSJT-X ingest (`wsjtx_ingest`) management:**
- The optional `wsjtx_ingest` field (`WsjtxIngestSettings`) lets setup clients manage the
  engine-owned `[wsjtx_ingest]` section.
- Omit `wsjtx_ingest` to leave existing WSJT-X ingest settings unchanged. When present, the
  engine persists a replacement `[wsjtx_ingest]` table with `enabled`, `udp_enabled`,
  `udp_bind`, `adif_tail_enabled`, `adif_tail_path`, `poll_interval_ms`, and `sync_to_qrz`.
- Defaults limit automatic behavior:
  - Ingestion is disabled.
  - The UDP bind is `127.0.0.1:2237`.
  - UDP is enabled when ingestion is enabled and its field is omitted.
  - ADIF tailing is disabled unless a path is supplied.
  - The poll interval has a nonzero default.
  - Immediate QRZ sync is disabled.
- Validation requires `udp_bind` to be `host:port` with port 1-65535 and `adif_tail_path` to
  be present when ADIF tailing is enabled. `poll_interval_ms=0` means use the engine default.
  The engine accepts positive values as supplied. Violations return `INVALID_ARGUMENT`.
- WSJT-X ingest is a first-class setup surface, not a TOML-only escape hatch. GUI setup wizard,
  GUI Settings, CLI `setup --status`, CLI `setup --from-env`, and the interactive CLI setup
  wizard must all project the same `WsjtxIngestSettings` fields. `setup --from-env` recognizes
  `QSORIPPER_WSJTX_INGEST_ENABLED`, `QSORIPPER_WSJTX_INGEST_UDP_ENABLED`,
  `QSORIPPER_WSJTX_INGEST_UDP_BIND`, `QSORIPPER_WSJTX_INGEST_ADIF_TAIL_ENABLED`,
  `QSORIPPER_WSJTX_INGEST_ADIF_TAIL_PATH`, `QSORIPPER_WSJTX_INGEST_POLL_INTERVAL_MS`, and
  `QSORIPPER_WSJTX_INGEST_SYNC_TO_QRZ`. CLI setup can also accept shorter non-runtime aliases
  for compatibility. Documentation and examples must use the canonical runtime names.

**WSJT-X ingest runtime behavior:**
- This runtime behavior is engine-neutral and REQUIRED: every conformant engine, regardless of
  implementation language, MUST provide WSJT-X ingestion when `wsjtx_ingest.enabled=true`. Both the
  Rust engine (`qsoripper-server`) and the .NET engine (`QsoRipper.Engine.DotNet`) implement this
  contract. A third-party engine must too. An engine MAY surface a documented capability flag if it
  cannot host long-running background work, but the default expectation is full parity.
- When enabled, a conformant engine starts a background supervisor with independent UDP and ADIF-tail
  inputs. The supervisor MUST NOT block normal logging or engine startup after the engine accepts
  configuration. The supervisor MUST observe `wsjtx_ingest` settings changes that `SaveSetup`
  applies at runtime (start, stop, rebind, or re-point the tail without a process restart).
- UDP input listens for WSJT-X Logged ADIF datagrams and ignores non-logged WSJT-X messages.
  Test and simulation helpers can accept raw ADIF and lightweight JSON-wrapped ADIF. Runtime
  framed WSJT-X packets must only import logged-QSO ADIF payloads.
- ADIF-tail input polls `wsjtx_log.adi`.
- On the first run, it scans from byte 0 for startup recovery.
- Then it imports only new complete ADIF records while the engine operates. Complete-record
  detection must honor ADIF field lengths as character counts so literal `<EOR>` text inside a
    field value cannot move the cursor. It must not advance its cursor past an incomplete trailing
    record or a failed import.

   Startup replay is only for recovery.
   It imports missing QSOs and skips existing duplicates.
   Duplicates include deleted or edited rows that retain the original import fingerprint.
  It does not replace newer local edits with older ADIF rows.
- Both inputs feed `LogbookEngine::import_adif_qsos`. Duplicate UDP events, repeated ADIF scans,
  and later manual imports must not create duplicate QSOs.
- A QSO that WSJT-X ingestion inserts or refreshes MUST include this line in `notes`:
  `QsoRipper WSJT-X import: imported_at_utc=<ISO-8601 UTC>, qso_end_to_import_ms=<signed integer|unavailable>, source=<udp_logged_adif|adif_tail>, engine=<rust|dotnet>`.
- The engine MUST keep existing operator notes and append the diagnostic on a separate line.
- The engine MUST store the same diagnostic in `APP_QSORIPPER_WSJTX_IMPORT`.
  This application field preserves the first ingest source when both inputs process the same QSO.
- The GUI SHOULD add a transient first-list-refresh diagnostic when it materializes a marked QSO.
  The diagnostic reports `first_list_refresh_at_utc`, `import_to_list_refresh_ms`, and `qso_end_to_list_refresh_ms`.
  The GUI MUST NOT persist this diagnostic or mark the QSO as changed.
- `WsjtxIngestStatus` reports the enabled state, running state, input health, and last event time.
  It also reports result counters, parse errors, the last ingest error, and the last QRZ sync result.
  A producer identity conflict sets `last_error` and increases `records_skipped`.
- When `sync_to_qrz=true`, imported or refreshed WSJT-X QSOs use the `LogQso` QRZ upload behavior.
  Success stores QRZ metadata locally. Failure keeps the local QSO for a retry and records a clear diagnostic.
  The asynchronous writeback changes only QRZ metadata and sync state.
  It applies these changes to the current local row.
  Thus, an old upload task cannot replace newer operator edits.
  QRZ upload work must not block the local UDP or tail loops.

**Error semantics:**
- `INVALID_ARGUMENT` - invalid or missing required setup fields, or invalid `wsjtx_ingest` settings.
- `INTERNAL` - failed to persist configuration.

#### GetSetupWizardState

Returns the current state of the setup wizard for multi-step UIs.

**Behavior:**
- Return the list of `SetupWizardStep` values with their completion status (`SetupWizardStepStatus`).
- The ordered enum surface is `LOG_FILE`, `STATION_PROFILES`, `QRZ_INTEGRATION`, and `REVIEW`.

#### ValidateSetupStep

Validates a single step of the setup wizard without persisting.

**Behavior:**
- Accept a `SetupWizardStep` identifier and field values.
- Validate the fields for that step.
- Return validation results per field (`SetupFieldValidation`).
- The station-profile wizard step requires profile name, station callsign, operator callsign, and grid because setup-completion guidance needs a complete operating identity. This is stricter than `SaveStationProfile`, which requires only profile name and station callsign.

**Error semantics:**
- `INVALID_ARGUMENT` - unknown step identifier.

#### TestQrzCredentials

Tests QRZ XML API credentials by performing a real lookup request.

**Behavior:**
1. Send an authenticated QRZ XML lookup for the stable test callsign `W1AW` with the provided username and password.
2. Return success if authentication succeeds and the response is valid.
3. Return failure with a descriptive message if authentication fails.

**Error semantics:**
- The engine reports authentication, rejection, and network failures as `success=false`. It supplies a sanitized response message. Malformed requests use `INVALID_ARGUMENT`.

#### TestQrzLogbookCredentials

Tests QRZ logbook API credentials.

**Behavior:**
1. Send a `STATUS` request to the QRZ logbook API with the provided API key.
2. Return success if the API responds with valid logbook metadata.
3. Return failure with a descriptive message otherwise.

**Error semantics:**
- The engine reports authentication, rejection, and network failures as `success=false`. It supplies a sanitized response message. Malformed requests use `INVALID_ARGUMENT`.

### 3.7 StationProfileService

**Proto file:** `proto/services/station_profile_service.proto`

Manages station identity profiles and session overrides.

#### RPCs

| RPC | Request | Response | Mode |
|---|---|---|---|
| `ListStationProfiles` | `ListStationProfilesRequest` | `ListStationProfilesResponse` | Unary |
| `GetStationProfile` | `GetStationProfileRequest` | `GetStationProfileResponse` | Unary |
| `SaveStationProfile` | `SaveStationProfileRequest` | `SaveStationProfileResponse` | Unary |
| `DeleteStationProfile` | `DeleteStationProfileRequest` | `DeleteStationProfileResponse` | Unary |
| `SetActiveStationProfile` | `SetActiveStationProfileRequest` | `SetActiveStationProfileResponse` | Unary |
| `GetActiveStationContext` | `GetActiveStationContextRequest` | `GetActiveStationContextResponse` | Unary |
| `SetSessionStationProfileOverride` | `SetSessionStationProfileOverrideRequest` | `SetSessionStationProfileOverrideResponse` | Unary |
| `ClearSessionStationProfileOverride` | `ClearSessionStationProfileOverrideRequest` | `ClearSessionStationProfileOverrideResponse` | Unary |

#### ListStationProfiles

Returns all saved station profiles.

**Behavior:**
- Return a list of `StationProfileRecord` entries with their profile names and data.

#### GetStationProfile

Returns a single station profile by name.

**Error semantics:**
- `NOT_FOUND` - no profile with the given name.

#### SaveStationProfile

Creates or updates a station profile.

**Behavior:**
1. Validate required fields: profile name, station callsign.
2. Persist the profile.
3. If this is the first profile and no active profile is set, automatically activate it.

**Error semantics:**
- `INVALID_ARGUMENT` - missing or invalid fields.

#### DeleteStationProfile

Deletes a station profile by name.

**Error semantics:**
- `NOT_FOUND` - no profile with the given name.
- `FAILED_PRECONDITION` - cannot delete the active profile while it is active.

#### SetActiveStationProfile

Activates a saved profile as the current station context.

**Behavior:**
- Load the named profile and set it as the active station context.
- All subsequent `LogQso` calls will stamp QSOs with this profile's station data.

**Error semantics:**
- `NOT_FOUND` - no profile with the given name.

#### GetActiveStationContext

Returns the currently active station context.

**Behavior:**
- Return the saved station profile, any session override, and the effective profile in `ActiveStationContext`.
- For an active session, use its station snapshot. See section 3.14.
- Otherwise, apply a selected activity location last. See section 3.13.
- If no active profile is set, return an empty context (not an error).

#### SetSessionStationProfileOverride

Temporarily overrides the active station profile for the current session.

**Behavior:**
- Accept a complete, valid `StationProfile` replacement. The current protobuf message is not a patch and has no field-presence model for individual scalar overrides.
- Resolve the active context from the session profile as a full replacement of the saved active profile. Clear omitted optional sections and values for the session.
- The override persists until explicitly cleared or the engine restarts.

#### ClearSessionStationProfileOverride

Removes the session override, reverting to the base active profile.

### 3.8 ContestCalendarService

**Proto file:** `proto/services/contest_calendar_service.proto`

Cached contest calendar metadata for operator "what contest is active?" queries.

#### RPCs

| RPC | Request | Response | Mode |
|---|---|---|---|
| `GetActiveContests` | `GetActiveContestsRequest` | `GetActiveContestsResponse` | Unary |
| `RefreshContestCalendar` | `RefreshContestCalendarRequest` | `RefreshContestCalendarResponse` | Unary |

#### GetActiveContests

Returns contests whose UTC window overlaps the requested time and lookahead window. If `at_utc` is omitted, the engine uses its current UTC time. `band` and `mode` filters are optional. If a contest entry does not include band or mode metadata, it only matches a band or mode filter when `include_partial_matches=true`.

**Behavior:**
- Use cached calendar data when it is fresh.
- Refresh the provider cache when there is no cache or the refresh interval has elapsed.
- Return stale cached data with `ContestCalendarStatus.CONTEST_CALENDAR_STATUS_STALE` if refresh fails after a previous successful fetch.
- Separate provider/cache status from data completeness. `ContestCalendarStatus` describes current/stale/error/disabled state, while `ContestDetailsStatus` describes whether a contest has metadata-only, partial, or full details.
- Preserve source attribution through `source_name` and `source_url`.

**Source limitation:**
The built-in WA7BNM provider uses the public RSS calendar feed and treats it as a metadata source. RSS-derived entries include name, UTC start/end, source link, and metadata-only status. The runtime engine must not scrape WA7BNM HTML detail pages for exchange, band, mode, or rules data. Richer details require an authorized data source, a user-configured source, a curated local catalog, or a reviewed catalog generated offline.

**Local details catalog:**
The engine loads a reviewed JSON catalog from `QSORIPPER_CONTEST_CALENDAR_DETAILS_PATH`. It uses the default catalog when that variable has no value. Catalog entries can match `contestId`, `sourceUrl`, or normalized contest `name`. This catalog is offline engine input. A person must review generated catalog candidates. Generator tools must obey rules-site terms.

**Error semantics:**
- This RPC must usually succeed. The engine reports unavailable data through `ContestCalendarStatus` and `error_message`.
- Proto3 accepts unknown numeric enum values. The service MUST explicitly reject unknown band or mode values with `INVALID_ARGUMENT`.

#### RefreshContestCalendar

Forces an immediate provider refresh and returns the resulting contest entries plus status metadata.

**Behavior:**
1. Fetch fresh data from the configured contest calendar provider.
2. Parse and normalize contest entries into `ContestCalendarEntry`.
3. Update the cache on success.
4. On provider failure, return stale cached data when available. Otherwise return `CONTEST_CALENDAR_STATUS_ERROR` or `CONTEST_CALENDAR_STATUS_DISABLED`.

### 3.9 CwService

**Proto file:** `proto/services/cw_service.proto`

The engine expands CW macros and sends them to the keyer.
The service does not depend on UI key bindings.
Clients can map F-keys, buttons, or CLI commands to named macros.
The engine owns macro expansion and backend dispatch.

#### RPCs

| RPC | Request | Response | Mode |
|---|---|---|---|
| `ListCwMacros` | `ListCwMacrosRequest` | `ListCwMacrosResponse` | Unary |
| `SendCwMacro` | `SendCwMacroRequest` | `SendCwMacroResponse` | Unary |
| `SendCwText` | `SendCwTextRequest` | `SendCwTextResponse` | Unary |
| `AbortCw` | `AbortCwRequest` | `AbortCwResponse` | Unary |
| `SetCwSpeed` | `SetCwSpeedRequest` | `SetCwSpeedResponse` | Unary |
| `GetCwKeyerStatus` | `GetCwKeyerStatusRequest` | `GetCwKeyerStatusResponse` | Unary |

#### Built-in macros

The first conformant implementation exposes built-in named macros. Persisted user macro profiles are a future additive feature. The default macro names are stable identifiers, not keyboard bindings:

| Name | Template | Purpose |
|---|---|---|
| `cq` | `CQ TEST {MYCALL} {MYCALL}` | Call CQ |
| `exchange` | `{HISCALL} {RST} {EXCH}` | Send current exchange |
| `tu` | `TU {MYCALL}` | Complete QSO |
| `repeat` | `{HISCALL} {RST} {EXCH}` | Repeat exchange |

#### Macro grammar

CW macro templates are ASCII text with braced tokens.
Token names are case-insensitive.
The engine rejects unknown tokens with `INVALID_ARGUMENT`.
It does not send unknown tokens as literal text.

Double braces identify literal braces: `{{` emits `{` and `}}` emits `}`.
The engine rejects unmatched braces with `INVALID_ARGUMENT`.
Expansion preserves all other whitespace and punctuation.

Defined tokens:

| Token | Source |
|---|---|
| `{MYCALL}` | Active station context station callsign. If no active station callsign exists, reject with `FAILED_PRECONDITION`. |
| `{HISCALL}` | `CwSendContext.worked_callsign`, normalized to uppercase. |
| `{RST}` | `CwSendContext.rst`. Default `599` when omitted. |
| `{EXCH}` | `CwSendContext.exchange`. |
| `{NR}` | `CwSendContext.serial`, in decimal form without initial padding. Future contest sessions can assign this value in the engine. |

#### Backend semantics

| Backend | Semantics |
|---|---|
| `CW_KEYER_BACKEND_NULL` | Always accepts valid expanded text and performs no hardware I/O. This backend exists for CI, development, and CLI smoke tests. |
| `CW_KEYER_BACKEND_WINKEYER` | Sends expanded text and control commands to a serial-connected WinKeyer-compatible hardware keyer. The engine reports serial connection errors explicitly and never silently falls back to null when WinKeyer is selected. |
| `CW_KEYER_BACKEND_CWDAEMON` | Reserved for future UDP cwdaemon support. cwdaemon is a Linux-oriented daemon. It accepts CW text over UDP and controls keying hardware. UDP does not prove completion. |

`SendCwMacro` and `SendCwText` return the expanded text and a `CwSendState`. `ACCEPTED` means the configured backend accepted the command. Only a backend that proves completion can return `COMPLETED`. `AbortCw` sends the available abort or clear-buffer command and returns `ABORT_REQUESTED`.

The WinKeyer backend is one serialized session for the engine lifetime.
During the first operation, the engine opens the serial port.
Then it sends Host Open (`00 02`).
The engine keeps the returned firmware revision.
It reuses the connection for later RPCs.
One backend worker or lock controls all keyer commands.

Thus, concurrent RPCs cannot mix serial bytes.

Before it releases the port, the engine attempts Host Close (`00 03`).
It does this during shutdown, initialization failure, or I/O failure.
It does not create and abandon a host session for each RPC.

Hardware transmission is opt-in.
`SendCwMacro` and `SendCwText` reject with `FAILED_PRECONDITION` unless `QSORIPPER_CW_TRANSMIT_ENABLED=true`.
Status and speed operations remain available for setup diagnostics.
Each accepted hardware send starts the configured safety timer.

At expiry, the engine requests WinKeyer status (`15`).
It clears the input buffer (`0A`) only when the BUSY bit remains set.
`AbortCw` cancels the active watchdog and clears the buffer immediately.
A subsequent send replaces the previous watchdog deadline.

CW configuration is read from the shared `[cw_keying]` table in `config.toml`. Each corresponding `QSORIPPER_CW_*` environment variable overrides only that TOML key. Both engines apply the same precedence and validation at startup. Setup saves preserve the entire `[cw_keying]` table verbatim because the CW service does not yet expose a configuration mutation RPC.

`CwKeyerStatus` reports the configured backend, probed availability, retained speed, optional port, optional last error, hardware transmit gate, maximum transmit duration, and optional firmware revision. For WinKeyer, status performs a real connection probe instead of inferring availability from configuration alone.

#### Error semantics

- `NOT_FOUND` - unknown macro name.
- `INVALID_ARGUMENT` - invalid speed, malformed macro text, unknown token, or missing token context.
- `FAILED_PRECONDITION` - no active station context for `{MYCALL}`, the configured backend is unavailable, or hardware text transmission was requested while the explicit transmit gate is disabled.
- `UNAVAILABLE` - keyer I/O failure. A retry can correct the failure.
- `INTERNAL` - unexpected backend failure.

### 3.10 GreatCircleService

**Proto file:** `proto/services/great_circle_service.proto`

Computes great-circle geodesics (distance, bearing, sample arc) between two
points on the sphere. Used by clients to render azimuthal map projections,
beam-heading indicators, and contact-distance displays.

#### RPCs

| RPC | Request | Response | Mode |
|---|---|---|---|
| `ComputeGreatCircle` | `ComputeGreatCircleRequest` | `ComputeGreatCircleResponse` | Unary |

#### ComputeGreatCircle

Computes the great-circle path from `origin` to `target`.

**Request fields:**
- `GeoReference origin` - required. Must contain `coordinates` or `maidenhead`.
- `GeoReference target` - required. Same constraint.
- `uint32 sample_count` - `0` selects the engine default (64). Valid range is `2..=512`. Values of `1` or `> 512` are rejected.

**`GeoReference` resolution:**
- If `coordinates` is present, it is used directly.
- Otherwise the engine resolves `maidenhead` (4, 6, or 8-character locator, case-insensitive) to the locator's center coordinates.
- If neither has a value, the engine returns `INVALID_ARGUMENT`.

**Response fields:**
- `GreatCirclePath path`:
  - `GeoPoint origin`, `target` - resolved coordinates (after Maidenhead → lat/lon expansion).
  - `double distance_km` - great-circle distance using a spherical Earth model with `R = 6371.0088 km`.
  - `optional double initial_bearing_deg`, `final_bearing_deg` - true-north bearings in `[0, 360)`. Both are absent when origin and target are the same point or antipodal (the great circle is non-unique in those cases).
  - `repeated GeoPoint samples` - `sample_count` evenly-spaced points along the geodesic, including both endpoints.

**Error semantics:**
- `INVALID_ARGUMENT` - missing reference, unresolvable Maidenhead locator, latitude/longitude out of range, NaN/Inf, or `sample_count` out of range.

**Behavior:**
- Computation is purely deterministic: identical inputs return bit-identical outputs across engine restarts and across the Rust and .NET implementations within `~1e-3` km / `~1e-3°`.
- No external I/O. The RPC must complete entirely from in-process math.
- This service is necessary. Engines without the calculation must expose the RPC and return `UNIMPLEMENTED`. Both reference engines implement it.

### 3.11 DeveloperControlService

**Proto file:** `proto/services/developer_control_service.proto`

Developer-only live configuration overrides. Not intended for end-user UIs.

#### RPCs

| RPC | Request | Response | Mode |
|---|---|---|---|
| `GetRuntimeConfig` | `GetRuntimeConfigRequest` | `GetRuntimeConfigResponse` | Unary |
| `ApplyRuntimeConfig` | `ApplyRuntimeConfigRequest` | `ApplyRuntimeConfigResponse` | Unary |
| `ResetRuntimeConfig` | `ResetRuntimeConfigRequest` | `ResetRuntimeConfigResponse` | Unary |

#### GetRuntimeConfig

Returns the full runtime configuration snapshot.

**Behavior:**
- Return a discovery-driven `RuntimeConfigSnapshot` containing fields the engine guarantees it can validate and hot-apply. Engines are not required to advertise every startup-only setting.
- Each `RuntimeConfigDefinition` supplies type, description, allowed values, secret metadata, and `default_value` when a canonical default exists.
- Each `RuntimeConfigValue` reports a redacted display value and its `RuntimeConfigValueSource`: `DEFAULT`, `BASE_CONFIG`, `SESSION_OVERRIDE`, or `RUNTIME_OVERRIDE`.
- Secret values are never returned. A configured secret sets `has_value=true`, `redacted=true`, and a redacted `display_value`.
- Engines supporting QRZ lookup, QRZ Logbook, and rig control MUST advertise the common hot-apply keys `QSORIPPER_QRZ_XML_USERNAME`, `QSORIPPER_QRZ_XML_PASSWORD`, `QSORIPPER_QRZ_LOGBOOK_API_KEY`, and `QSORIPPER_RIGCTLD_ENABLED`. Other definitions can be implementation-specific.
- The engine reports startup-only settings elsewhere. It MUST NOT advertise them here unless it can safely hot-apply them.

#### ApplyRuntimeConfig

Applies one or more runtime configuration mutations.

**Behavior:**
1. Accept a list of `RuntimeConfigMutation` entries (field name + new value + mutation kind).
2. Validate each mutation against the field's allowed values and type.
3. Apply the changes to the active engine state.
4. Return the updated configuration snapshot.

A successful response guarantees that the active integration observes the new value without a restart.

**Error semantics:**
- `INVALID_ARGUMENT` - unknown field name, invalid value, or type mismatch.

#### ResetRuntimeConfig

Resets all runtime configuration overrides to the startup/base configuration.

**Behavior:**
- Discard all runtime mutations.
- Reveal the current base value established from persisted non-secret configuration, environment variables, process-session setup secrets, and defaults. Reset does not reread files or the process environment.
- Return the reset configuration snapshot.

### 3.12 StressControlService (Optional)

**Proto file:** `proto/services/stress_control_service.proto`

Load-test control plane. Implementation is optional. Engines without stress-test support must return `UNIMPLEMENTED` for all RPCs.

#### RPCs

| RPC | Request | Response | Mode |
|---|---|---|---|
| `StartStressRun` | `StartStressRunRequest` | `StartStressRunResponse` | Unary |
| `StopStressRun` | `StopStressRunRequest` | `StopStressRunResponse` | Unary |
| `GetStressRunStatus` | `GetStressRunStatusRequest` | `GetStressRunStatusResponse` | Unary |
| `StreamStressRunEvents` | `StreamStressRunEventsRequest` | `stream StreamStressRunEventsResponse` | Server-streaming |
| `ListStressProfiles` | `ListStressProfilesRequest` | `ListStressProfilesResponse` | Unary |

#### StartStressRun

Starts a load test run with the specified profile and configuration.

#### StopStressRun

Stops a running stress test.

#### GetStressRunStatus

Returns the current state of a stress run (idle, running, completed, failed).

#### StreamStressRunEvents

Streams real-time events (log entries, metrics, vector state changes) from a running stress test.

#### ListStressProfiles

Returns available stress test profiles.

### 3.13 ActivityCatalogService

The [service contract](../../proto/services/activity_catalog_service.proto) defines seven unary RPCs.
Each engine supplies a POTA catalog and a SOTA catalog.
Access to a catalog does not require a station profile.
Supply one `ActivityProgram` per request, except for `ClearActivityLocation`.
Use `INVALID_ARGUMENT` for an unspecified or unknown program.

| RPC | Request | Response | Result |
| --- | --- | --- | --- |
| `LookupActivity` | `LookupActivityRequest` | `LookupActivityResponse` | One optional `location` |
| `SearchActivities` | `SearchActivitiesRequest` | `SearchActivitiesResponse` | Ordered `locations` |
| `NearbyActivities` | `NearbyActivitiesRequest` | `NearbyActivitiesResponse` | Ordered `results` with distance and initial bearing |
| `GetActivityCatalogStatus` | `GetActivityCatalogStatusRequest` | `GetActivityCatalogStatusResponse` | Current `status` |
| `RefreshActivityCatalog` | `RefreshActivityCatalogRequest` | `RefreshActivityCatalogResponse` | Updated `status` |
| `SelectActivityLocation` | `SelectActivityLocationRequest` | `SelectActivityLocationResponse` | New station `context` |
| `ClearActivityLocation` | `ClearActivityLocationRequest` | `ClearActivityLocationResponse` | Restored station `context` |

#### Catalog lookup

Each `ActivityLocation` contains a program, reference, display name, region, source, and source version.
Include the association and elevation in meters when available.
Use valid WGS84 coordinates only.
Keep a supplied valid Maidenhead grid in uppercase.
Otherwise, derive a six-character grid from valid coordinates.
Use the last cell at the positive latitude or longitude limit.
Keep sites without coordinates available for reference and name searches.

For lookup and selection, accept one reference of at most 64 bytes.
Apply the syntax and normalization rules in section 3.2.
Match a POTA qualifier only if the park includes that subdivision.
Keep the qualifier in the returned reference.
An unknown valid reference returns an absent `location`.
Empty catalogs return no matches.

For search, require 1 to 128 UTF-8 bytes with visible content and no control characters.
Trim outer whitespace.
Compare without regard to case.
Return an exact reference first, then reference prefixes, then names that contain the search text.
Sort each group by reference.
Return each match once.

For nearby results, use the supplied `GeoPoint` or the effective station coordinates.
If the station has only a grid, use its center.
Return `FAILED_PRECONDITION` if the engine cannot determine the origin.
Use a finite radius above zero and at most 1000 km.
The default radius is 100 km.
Exclude sites without coordinates.
Use the great-circle geometry in section 3.10.
Sort by increasing distance, then by reference.
Omit the bearing if it is undefined.

For both searches, use 20 results when `limit` is zero.
Reject limits above 100.
Return `INVALID_ARGUMENT` for invalid references, queries, coordinates, radii, or limits.
Return `RESOURCE_EXHAUSTED` when four searches are already in progress.

#### Refresh and recovery

Only an explicit refresh can contact a provider.
Read the official CSV or an operator-supplied local file.
Keep active parks and summits valid on the UTC date of refresh.
Keep the first valid row per reference.
Reject empty catalogs, invalid file structure, and data above the [deployment limits](../integrations/activity-catalog.md).
Do not store activation callsigns or other unused provider fields.

Use one versioned `ActivityCatalogSnapshot` file per program.
Keep the 32-byte SHA-256 checksum of the protobuf payload before that payload.
Share the source and version across the entries in each file.
Add them to each returned location.
The source version is the lowercase SHA-256 digest of the original CSV bytes.
Validate the cache on the first request.
Replace the file atomically before publishing the new data.
Keep the previous snapshot available during refresh.
Do not schedule a second refresh of the same program while one is in progress.

Report the source, version, entry count, UTC time of the last success, and refresh state.
Report a missing cache or a cache at least seven days old as stale.
Report a future timestamp as stale.
Permit stale lookups and selection.
A corrupt cache gives an empty result and a status error.
On refresh failure, return the last good status with a sanitized `last_error`.
Clear this process error on success.
Never require a cache read, a refresh, or a network request to save a contact.

#### Operating location

Selection requires a matching local record, valid coordinates, and an active profile.
Return `NOT_FOUND` for a missing site.
Return `FAILED_PRECONDITION` for missing coordinates or profile.
Keep the previous selection on failure.

Copy the selected record to `ActiveStationContext.activity_location` for this engine process.
Use its coordinates and grid in `effective_active_profile` and the runtime snapshot.
Keep the profile label, station callsign, and operator identity.
Omit home address fields and zones.
Use this effective origin for distance, bearing, and maps.
Keep the persisted profile and the session profile unchanged.

For `LogQso` and the first successful `LogQsoOnce`, copy the site to `station_snapshot.activity_location`.
Include its grid, coordinates, and available elevation in the station snapshot.
Fill an empty local reference field for the selected program.
Keep explicit references and their order.
Never infer a worked location from a local selection or a reference alone.
An ADIF import does not inherit the selection.

Refresh, replay, later profile changes, and unrelated edits do not replace saved location history.
Clear the selection on request, engine restart, or a change to the underlying effective station profile.
Clearing has no effect on the saved log.
The selection does not create a durable activation session.

---

### 3.14 ActivationService

An `ActivationSession` identifies one visit in one logbook.
Use the session ID to select contacts.
Two visits to the same park on the same day have different IDs.
Never infer membership from a date, time, callsign, grid, or reference.

| RPC | Purpose |
|---|---|
| `StartActivation` | Start one visit or find the result of an earlier start. |
| `StopActivation` | Close the specified visit. |
| `ResumeActivation` | Continue a closed visit with the same ID. |
| `GetActiveActivation` | Get the active session for the current station context. |
| `GetActivation` | Read one session by ID. |
| `ListActivations` | Read a page of sessions in this logbook. |
| `SetQsoActivation` | Assign, move, or detach one saved QSO. |
| `ListActivationQsos` | Stream one page of the contacts for a session. |
| `ExportActivationAdif` | Stream ADIF for all contacts in the session except those in trash. |

#### Station context and location

Use the effective station profile before a temporary location or activation changes the site.
Set `station_context_id` to the station callsign, operator callsign, and profile name, with `|` between fields.
Trim each value.
Use uppercase ASCII callsigns and keep the case of the profile name.
If the operator callsign is empty, use the station callsign.
Use an empty name for an unnamed profile.

Permit only one active session per context in the logbook.
A different operator or profile can have a separate active session.
A profile change does not close the previous session.
Return to the original context to use that session again.
`GetActiveActivation` returns an absent `session` when no session applies.
Both `GetActiveActivation` and `GetActivation` return `qso_count` when a session exists.
Count linked contacts outside Trash at the time of the query.
The count is independent of the session revision.
Clients must treat an absent count as unknown.

Save a copy of the first site's catalog record at the start.
Keep its display name, region or association, grid, coordinates, elevation, and source data when available.
Keep the station and operator identity in `station_snapshot`.
If the local catalog has no match, keep the program and reference.
Leave unknown location fields empty.
Do not copy the home location or require a network request.

An active session supplies `ActiveStationContext.activation_session_id`, `activity_location`, the effective station profile, and the origin for distance and bearing.
Start and resume clear the temporary site.
Reject temporary site selection and clearing with `FAILED_PRECONDITION` during an activation.
Stop restores the underlying station profile.
Refresh, restart, stop, and resume do not change a saved snapshot.

#### Lifecycle and retries

Require a selected station for start, stop, and resume.
Stop and resume also require the original context.
Return `FAILED_PRECONDITION` if these conditions are absent.
Use nonzero UUIDs with hyphens for session and operation IDs.
Return `INVALID_ARGUMENT` for invalid input and `NOT_FOUND` for an unknown session or contact.

For `StartActivation`, supply a new `operation_id`, a primary program, and at least one local reference.
Include up to 32 parks and one summit.
The first reference must match the primary program.
Only this reference supplies the operating location.
Keep one session ID when both programs apply to the visit.
Use the reference rules in section 3.2.
Use at most 64 ASCII bytes per input reference.
Remove duplicate parks after normalization and keep the first occurrence.
Permit up to 4,096 UTF-8 bytes of notes without NUL.

The engine assigns a new `session_id` and sets status to `ACTIVE` at revision 1.
Set `started_at`, `created_at`, and `updated_at` to the same UTC time in milliseconds.
Keep the operation ID for the life of the session.
A retry with the same context, program, ordered references, and notes returns the current session, even after a stop.
It does not reopen the session.
Return `ALREADY_EXISTS` for incompatible reuse of an operation ID or a second active visit in the same context.

Stop and resume require `session_id` and `expected_revision` in the range 1 through 2^63 minus 2.
Stop sets status to `CLOSED` and records `ended_at`.
Resume sets status to `ACTIVE` and clears `ended_at`.
Each change increments the revision and sets `updated_at`.
Keep the original start time.
If the target status already applies, accept the current or immediately preceding revision without a write.
Return `ABORTED` for other stale revisions.
Return `ALREADY_EXISTS` if another session prevents a resume.

#### Logging and corrections

Ignore a client-supplied session ID on create.
For `LogQso` and the first successful `LogQsoOnce`, read the active session for the current context.
Copy its ID, station snapshot, and local references to the new QSO in the same write.
Use `my_pota_refs` for POTA and `my_sota_ref` for SOTA.
Apply both fields for a combined visit.
Keep local references for programs outside the visit.
Keep the worked references independent.
Never read the catalog on the save path.
Replays keep the original link, even when a different session is active.

Reject conflicting local references on create or edit.
Return `INVALID_ARGUMENT` for a standard save or `REJECTED` for `LogQsoOnce`.
Preserve the link and its local references on unrelated edits, omitted fields, merges, and import refreshes.
Reject a replacement with `ABORTED` if a concurrent write changes the record between read and commit.
ADIF imports do not start a session or inherit an active session.
Never include the session or operation ID in ADIF.

For `SetQsoActivation`, supply the QSO `local_id`.
Omit `expected_session_id` for an unlinked contact.
Omit the target `session_id` to detach.
If the requested link already applies, return the saved contact without a write.
Return `ABORTED` if the expected link differs or a concurrent change prevents the write.

Accept an active or closed target session with the same station callsign.
Use its local references.
Require `replace_local_references` to replace conflicting local references for any program in the visit.
Return `FAILED_PRECONDITION` for a station mismatch, a reference conflict, or a contact in trash.
Keep the original station snapshot and worked fields.
Detach keeps the recorded local references.
Only a change to the exported references marks a synchronized contact as modified.
Membership changes do not initiate an upload.

#### Lists, deletion, and export

For both lists, use a zero-based offset up to 2,147,483,647 and a limit up to 500.
A zero limit selects 100 entries.
List sessions by descending start time and then descending session ID.
List and export contacts by ascending UTC time and then ascending local ID.
Use the exact stored link, including for a closed session.

Soft deletion keeps the link.
Hide contacts in trash unless `ListActivationQsos.include_deleted` is true.
Restore returns the contact to the list and export.
Purge removes only the contact and its link.
An empty session remains available.
Use the standard ADIF serializer and `include_header` for export.
Do not upload the result or change sync status.

#### Operator commands

The [activation CLI](../integrations/activity-catalog.md#use-the-cli) supports both programs.
Use the session ID from the engine for inspection, assignment, resume, and export.
Use the current revision for stop and resume.
An explicit stop ID must never stop a different visit.
Keep the operation ID for retries of an uncertain start.
Preserve one QSO when the operator enters several parks.
The desktop and terminal clients can preview a reference with a local catalog lookup.
This preview does not set the worked grid.
Do not use a callsign lookup to supply a home grid for a portable contact.
Keep a grid that the operator entered.
Show the active program, references, elapsed time, and contact count.
Use the effective station profile for the map origin.
Require an explicit stop before the operator changes the active visit.
Require confirmation before the operator changes a saved contact's session assignment.
Keep unrelated edits and the station snapshot when the assignment changes.
Finish the export stream before publishing a new file.
Do not overwrite an existing file.

---

### 3.15 PotaSpotService

The [service contract](../../proto/services/pota_spot_service.proto) defines one unary RPC, `MatchPotaSpot`.
Set `QSORIPPER_POTA_SPOTS_ENABLED=1` on the engine to permit requests.
Otherwise, return `FAILED_PRECONDITION` without network access.
Require a callsign, a positive frequency in Hz, and a mode.
Return `INVALID_ARGUMENT` for missing input.

On request, read the public POTA activator feed with a four-second timeout and a 4 MiB limit.
Do not send the query or station data to POTA.
Return `UNAVAILABLE` if the feed fails.
Do not change the radio, logbook, or visit.

Compare the complete callsign and mode without regard to case.
Convert the spot frequency from kHz to Hz for an exact comparison.
Treat a timestamp without an offset as UTC.
Ignore future spots, invalid spots, and spots that are 15 minutes old or older.
Ignore a spot if its remaining lifetime is zero or negative.
Return distinct valid park references in ordinal order, including additional parks.
An empty list indicates no match.
Clients must not choose between multiple parks automatically.

### 3.16 SotaSpotService

The [service contract](../../proto/services/sota_spot_service.proto) defines one unary RPC, `MatchSotaSpot`.
Set `QSORIPPER_SOTA_SPOTS_ENABLED=1` to permit requests.
Apply the input, privacy, timeout, size, error, and age rules from section 3.15.
Read the latest 100 spots from SOTAwatch on request.
Compare the complete activator callsign, including portable suffixes, and the mode without regard to case.
Convert MHz to Hz for an exact comparison.
Ignore spots at or before a QRT report for the same activator and summit.
Return distinct valid summit references in ordinal order.
Clients must not select a summit automatically if multiple summits match.

For offline checks, set `QSORIPPER_POTA_SPOTS_FILE` or `QSORIPPER_SOTA_SPOTS_FILE` to a local JSON file in the corresponding feed format.
Each service requires its own enable flag.
Read the file on each request.
Return `UNAVAILABLE` if the file cannot be read or parsed.
Never fall back to the network when a file is specified.

### 3.17 SpottingService

The [service contract](../../proto/services/spotting_service.proto) applies to both engines.
See [spot settings](../integrations/spotting.md) for the sources, defaults, and operator controls.
The engine owns one monitor per process.
It starts each enabled provider independently.
All sources are disabled by default.
No logbook operation waits for an external feed.

`GetSpots` returns a snapshot.
`GetDxSpots`, `GetPotaSpots`, and `GetSotaSpots` restrict the same query to the specified sources.
`GetSpotFeedStatus` returns the state and last success time of each source.
A failure must not disclose an endpoint, a file path, or the provider response.
`StreamSpots` sends a full snapshot immediately, after changes, and at least every 15 seconds for a responsive reader.
Slow readers can skip intermediate snapshots.
Replace the previous snapshot after each message.
Close the subscription when the caller cancels it.

Combine all filter fields with AND.
Combine selected sources with OR.
Compare the band and mode exactly.
Ignore case in the mode and callsign.
Match the complete callsign, including portable suffixes.
The pattern supports `*` for zero or more characters and `?` for one character.
Accept at most 32 ASCII pattern characters, 16 mode characters, and four source values.
Zero selects a maximum age of 3,600 seconds and a limit of 200 rows.
Return `INVALID_ARGUMENT` for invalid filters, conflicting sources, limits above 1,000, or ages above 3,600 seconds.

Keep the newest 512 observations per source in memory.
Replace an HTTP batch on success, including an empty batch.
Retain the last good batch on failure.
Mark reports stale when their source loses its connection or their age reaches 900 seconds.
Exclude future reports and reports at or beyond the specified maximum age.
Sort by descending UTC time, then source, callsign, frequency, and ordered references.
Apply filters before duplicate removal.
For the same callsign, exact Hz and ordered references, omit observations less than 120 whole seconds older than the last retained observation.
This rule combines duplicate DX reports from TCP and HTTP.
It preserves separate bands, parks, and summits.
Two reports do not establish that the station made a contact.

Use the time and frequency units in sections 3.15 and 3.16.
Honor invalid and expired park records and summit QRT reports.
Keep the primary park first, then the other distinct parks in source order.
Retain the site name, grid, position, spotter, and comment when supplied.
Limit display text to 128, 32, and 256 characters for names, spotters, and comments respectively.
Remove control characters.
If the mode is missing, use one unambiguous token from the bounded vocabulary in the [operator guide](../integrations/spotting.md).
Set `mode_inferred` for this case.
Otherwise, leave the missing mode empty.
Use the effective station position, including the active visit, and the target position for distance and initial bearing.
Use a valid grid center when coordinates are unavailable.
Omit results if the positions are unknown.

#### Spot selection

`GetSpotContext` accepts a POTA or SOTA report from a snapshot.
Return `INVALID_ARGUMENT` for a malformed selection.
Match the source, complete callsign, frequency in Hz, timestamp, ordered references, mode, and mode origin.
Derive the band from the frequency.
Use the engine clock and feed health to check freshness.
Ignore the age, stale flag, and position from the client.
Set `current` only for a matching report from a connected feed with an age below 900 seconds.
An older report can still supply fields for manual entry.

For a current report, look for one current report from the other program.
Match the callsign, frequency, and nonempty mode exactly.
The two ages must differ by less than 120 whole seconds.
Return `companion` only for one match.
The operator must select this second report before the client adds its references.
One contact can have both worked programs and both local programs.

Use active QSO records for the complete callsign to set `worked_before`.
Return the active session ID if available.
Set `worked_this_visit` for a contact in this session.
During a visit, set `possible_duplicate` for a contact on the same band and mode in the active session.
Without a visit, require the same UTC day, band, mode, and at least one shared worked reference.
An unknown mode cannot establish a duplicate.
The client must keep the references editable and preserve manual corrections.
Only an explicit save can create a QSO.
The normal save rules supply the local references and session link.

#### Radio control from a spot

Enable `TuneSpot` only when the engine has explicit rig control and `QSORIPPER_SPOTTING_TUNE_ENABLED` equals `1`.
Report this permission in `tuning_enabled`.
Require an explicit tune command.
Check the report again before a write.
Reject disabled tuning, changed reports, stale reports, and unknown bands with `FAILED_PRECONDITION`.
Reject a concurrent tune with `ABORTED`.
Return `UNAVAILABLE` if the radio rejects a command or a required reply fails.

Use the configured rigctld provider.
Require receive (`t` returns `0`) and simplex (`s` returns `0` and the VFO).
Send `F` with the frequency in whole Hz.
Require `RPRT 0` before a mode command.
For a supported reported mode, send `M` with the mode and passband `0`.
Require `RPRT 0` for this command.
Accept CW, CWR, LSB, USB, FM, AM, and RTTY.
For SSB below 10 MHz, use LSB except on 60 m.
For other SSB reports, use USB.
For missing, inferred, or unsupported modes, leave `radio_mode` empty and omit the mode command.
Never send a PTT command to change transmit state.
Never retry a write after a lost reply.
Discard the old sample after a tune attempt.
A failed tune does not prevent manual logging.

## 4. Storage Contract

### 4.1 Backend Selection

The engine must support at least two storage backends, selectable at startup:

| Backend | Env Value | Description |
|---|---|---|
| **Memory** | `memory` | In-process, non-persistent. Default. |
| **SQLite** | `sqlite` | File-backed, persistent across restarts. |

Selection is controlled by the `QSORIPPER_STORAGE_BACKEND` environment variable. If unset, the engine defaults to `memory`.

The engine must keep the open logbook when the operator changes settings without changing the storage target.
This rule includes station profile changes, session overrides, and runtime configuration resets.
Keep the logbook identity, contacts, activation sessions, trash, lookup snapshots, and pending operations.
The storage target changes when the backend changes or the active SQLite database path changes.
An unused SQLite path does not change the memory logbook.

### 4.2 In-Memory Backend

- The memory backend stores all data in process data structures (maps and vectors).
- Data is lost on engine restart.
- Suitable for testing, development, and conformance runs.
- Must implement the full `EngineStorage` trait (logbook + lookup snapshots).

### 4.3 SQLite Backend

- The SQLite backend stores data in the file that `QSORIPPER_SQLITE_PATH` or `QSORIPPER_STORAGE_PATH` specifies.
- Must use WAL journal mode for concurrent read/write performance.
- Must set `busy_timeout = 5000` (5 seconds) to handle transient lock contention.
- Must enable `foreign_keys = ON`.
- Must implement the full `EngineStorage` trait.

### 4.4 Schema

The SQLite backend uses the following schema (defined in `src/rust/qsoripper-storage-sqlite/src/migrations/0001_initial.sql`):

#### `qsos` table

The SQLite backend stores QSO records as protobuf binary blobs in a `record` column. Indexed extraction columns support efficient queries.

| Column | Type | Constraints | Description |
|---|---|---|---|
| `local_id` | `TEXT` | `PRIMARY KEY NOT NULL` | UUID v4 identifier |
| `qrz_logid` | `TEXT` | | QRZ log ID after sync |
| `qrz_bookid` | `TEXT` | | QRZ book ID after sync |
| `station_callsign` | `TEXT` | `NOT NULL` | Station callsign (indexed) |
| `worked_callsign` | `TEXT` | `NOT NULL` | Worked callsign (indexed) |
| `utc_timestamp_ms` | `INTEGER` | | UTC timestamp in milliseconds (indexed) |
| `band` | `INTEGER` | `NOT NULL` | Proto Band enum value (indexed) |
| `mode` | `INTEGER` | `NOT NULL` | Proto Mode enum value (indexed) |
| `contest_id` | `TEXT` | | Contest identifier (indexed) |
| `activation_session_id` | `TEXT` | Nullable foreign key | Exact membership in `activation_sessions` |
| `created_at_ms` | `INTEGER` | | Creation timestamp in ms |
| `updated_at_ms` | `INTEGER` | | Last update timestamp in ms |
| `sync_status` | `INTEGER` | `NOT NULL` | Proto SyncStatus enum value (indexed) |
| `record` | `BLOB` | `NOT NULL` | Full QsoRecord serialized as protobuf |

**Design rationale:** The `record` BLOB stores the complete proto-serialized `QsoRecord`. Extraction columns duplicate key fields for efficient SQL-level filtering and indexing. When reading, the engine deserializes from the `record` BLOB to get the full domain object.

#### `activation_sessions` table

Store the serialized `ActivationSession` in `record`.
Use `session_id` as the primary key and a unique index on `operation_id`.
Index `started_at_ms` and `session_id` for paging.
Enforce unique `context_id` where `status = 1` (active).
Check the expected `revision` in the same write that changes the status.
Apply these constraints across independent SQLite connections.

Index linked QSOs by `activation_session_id`, `utc_timestamp_ms`, and `local_id`.
Write the indexed fields and the protobuf record together.
Existing contacts start with a null link.
Both engines must reopen the same SQLite file with all sessions, links, and retry results intact.
The memory backend enforces the same rules for the life of the logbook.

#### `sync_metadata` table

One row contains the sync data for both services.
Each sync MUST write only its own fields in one atomic operation.
A QRZ sync cannot replace the LoTW download time or the confirmation date.
A LoTW sync cannot replace the QRZ count, owner, or sync time.
When the engine loads a legacy QRZ time, keep an existing time from the logbook.

| Column | Type | Constraints | Description |
|---|---|---|---|
| `id` | `INTEGER` | `PRIMARY KEY CHECK (id = 1)` | Always 1 (singleton) |
| `qrz_qso_count` | `INTEGER` | `NOT NULL DEFAULT 0` | QSO count reported by QRZ |
| `last_sync_ms` | `INTEGER` | | Last QRZ sync timestamp in ms |
| `qrz_logbook_owner` | `TEXT` | | QRZ logbook owner callsign |
| `lotw_last_sync_ms` | `INTEGER` | | Latest successful LoTW download in ms |
| `lotw_last_qsl` | `TEXT` | | Latest `APP_LoTW_LASTQSL` value |

The backend inserts a seed row `(1, 0)` during creation.

#### `lookup_snapshots` table

Cached callsign lookup results.

| Column | Type | Constraints | Description |
|---|---|---|---|
| `callsign` | `TEXT` | `PRIMARY KEY NOT NULL` | Normalized callsign |
| `result` | `BLOB` | `NOT NULL` | Proto-serialized `LookupResult` |
| `stored_at_ms` | `INTEGER` | `NOT NULL` | Cache timestamp in ms |
| `expires_at_ms` | `INTEGER` | | Cache expiry timestamp in ms |

### 4.5 Migration Strategy

- The engine embeds migrations in its binary and applies them during startup.
- Each migration is a numbered SQL file (for example, `0001_initial.sql`).
- The engine must track completed migrations and run only new migrations.
- Migrations must be idempotent where possible.
- Schema changes must be backward-compatible: add columns with defaults, never remove columns in active use.

### 4.6 Storage Trait

All backends must implement the `EngineStorage` trait, which decomposes into:

- **`LogbookStore`** - `insert_qso`, `update_qso`, `delete_qso`, `get_qso`, `list_qsos`, `qso_counts`, `get_sync_metadata`, `upsert_sync_metadata`, `update_provider_metadata`
- **`LookupSnapshotStore`** - `get_lookup_snapshot`, `upsert_lookup_snapshot`, `delete_lookup_snapshot`
- **`backend_name()`** - returns the backend identifier string (for example, `"memory"`, `"sqlite"`)

---

## 5. Integration Contracts

### 5.1 QRZ XML Lookup

**API endpoint:** `https://xmldata.qrz.com/xml/current/`

**Authentication:** Session-key based. The engine must:
1. Send a login request with `username` and `password` parameters.
2. Extract the `<Key>` element from the XML response.
3. Use the session key for subsequent lookup requests.
4. Handle session expiry by re-authenticating when the API returns an auth error.
5. Retry with a fresh session key on the first failure before reporting an error.

**Request format:** HTTP GET with query parameters:
- Login: `?username=<user>&password=<pass>&agent=<user_agent>`
- Lookup: `?s=<callsign>&callsign=<callsign>&agent=<user_agent>`

**Response format:** XML with namespace `http://xmldata.qrz.com`. The engine must use namespace-aware XML parsing. Key elements:
- `<Callsign>` - contains all station data fields
- `<Session>` - contains session key, error messages, subscription status

**Normalization:** Map QRZ XML fields to `CallsignRecord` proto fields immediately at the provider edge. Never expose raw XML structures beyond the QRZ adapter.

**Rate limiting:** Respect QRZ's rate limits. Implement exponential backoff on HTTP 429 or repeated failures.

**Credential env vars:**
- `QSORIPPER_QRZ_XML_USERNAME`
- `QSORIPPER_QRZ_XML_PASSWORD`
- `QSORIPPER_QRZ_USER_AGENT`
- `QSORIPPER_QRZ_XML_BASE_URL` (override for testing)

### 5.2 QRZ Logbook Sync

**API endpoint:** `https://logbook.qrz.com/api`

**Authentication:** API key passed as a `KEY` parameter in every request.

**Request format:** HTTP POST, form-encoded body.

**Operations:**

| Action | Parameters | Description |
|---|---|---|
| `STATUS` | `KEY`, `ACTION=STATUS` | Returns logbook metadata (QSO count, owner) |
| `FETCH` | `KEY`, `ACTION=FETCH`, `OPTION=ALL` | Downloads all QSOs as ADIF |
| `INSERT` | `KEY`, `ACTION=INSERT`, `ADIF=<record>` | Uploads a single QSO |
| `DELETE` | `KEY`, `ACTION=DELETE`, `LOGID=<id>` | Deletes a QSO by logid |

**Response format:** Ampersand-delimited key-value pairs. Check `RESULT` field for success/failure.

**ADIF interchange:** The logbook API uses ADIF for QSO data.
The engine must serialize and deserialize ADIF at this boundary.
Normalize numeric fields before a QRZ upload.
For example, send `TX_PWR` as a numeric watt value.
Omit it when the engine cannot safely normalize the local value.

**Credential env vars:**
- `QSORIPPER_QRZ_LOGBOOK_API_KEY`
- `QSORIPPER_QRZ_LOGBOOK_BASE_URL` (override for testing)

### 5.3 ARRL Logbook of the World

**Upload tool:** TrustedQSL (`tqsl`)

The engine writes upload records to a temporary ADIF file.
It runs TQSL with `-a compliant -d -l <location> -u <file> -x`.
It adds `-p <passphrase>` only when the certificate passphrase is configured.
The engine removes the temporary file after TQSL stops.
The passphrase can be visible in the process arguments. The engine discards signer output.
The operator must verify the TQSL certificate and location against the active station profile.

**Report endpoint:** `https://lotw.arrl.org/lotwuser/lotwreport.adi`

The engine requests confirmed QSOs with `qso_query=1`, `qso_qsl=yes`, `qso_qsldetail=yes`, `qso_mydetail=yes`, and `qso_withown=yes`.
Use HTTPS. Permit HTTP only on `localhost`, `127.0.0.1`, or `[::1]` for local tests.
Reject redirects and configured URLs with credentials, a query, or a fragment.
See the confirmation rules in `SyncWithLotw` for the `qso_qslsince` value.

**Credential environment variables:**

- `QSORIPPER_LOTW_USERNAME`
- `QSORIPPER_LOTW_PASSWORD`
- `QSORIPPER_LOTW_CERTIFICATE_PASSWORD`

See `docs/integrations/lotw.md` for operator setup.

### 5.4 Rig Control (rigctld)

**Protocol:** TCP text-based protocol (Hamlib rigctld).

**Connection:** TCP socket to `QSORIPPER_RIGCTLD_HOST`:`QSORIPPER_RIGCTLD_PORT` (default `localhost:4532`).

**Commands:**

| Command | Response | Description |
|---|---|---|
| `f\n` | Frequency in Hz (for example, `14074000`) | Get current frequency |
| `m\n` | Mode and passband (for example, `USB\n2400`) | Get current mode |
| `s\n` | Split enabled and TX VFO | Detect split operation |
| `i\n` | Split TX frequency in Hz | Get transmit frequency when split |
| `x\n` | Split TX mode and passband | Get transmit mode when split |
| `l TX_POWER_WATTS\n` | Configured power in watts (for example, `50`), or `RPRT` error | Get power from a CatHub endpoint that supports this level |

**Polling model:**
- The engine polls rigctld at a configurable interval.
- The provider keeps one serialized TCP session and reads required frequency/mode plus optional split and power state on that session for
  each poll. It MUST NOT create a new TCP connection for every snapshot.
- A timeout, EOF, or transport failure discards the session and permits one bounded reconnect and
  retry. If that retry fails, the rig status transitions to `Disconnected` or `Error`.
- Each successful poll constructs a `RigSnapshot` and caches it.
- Optional command failures do not change the connection status and do not discard required fields.
- If the snapshot is older than `QSORIPPER_RIGCTLD_STALE_THRESHOLD_MS`, the engine marks it stale.

**Read timeout:** `QSORIPPER_RIGCTLD_READ_TIMEOUT_MS` controls the per-command TCP read timeout.

### 5.4 Space Weather (NOAA SWPC)

**Data sources:**

| Data | URL | Format |
|---|---|---|
| K-index (planetary) | `https://services.swpc.noaa.gov/json/planetary_k_index_1m.json` | JSON array |
| Solar indices | `https://services.swpc.noaa.gov/text/daily-solar-indices.txt` | Fixed-width text |

**Refresh model:**
- Background refresh at `QSORIPPER_NOAA_REFRESH_INTERVAL_SECONDS` (default: 900 seconds / 15 minutes).
- Cached snapshot expires after `QSORIPPER_NOAA_STALE_AFTER_SECONDS`.
- HTTP timeout controlled by `QSORIPPER_NOAA_TIMEOUT_SECONDS`.
- If refresh fails, the engine retains the last known good snapshot and reports the error in the snapshot status.

**Parsed fields:** K-index, A-index, solar flux (SFI), sunspot number, geomagnetic storm scale.

### 5.5 Contest Calendar (WA7BNM RSS)

**Data source:** `https://www.contestcalendar.com/calendar.rss`

**Usage policy:** The built-in runtime provider is limited to the public RSS metadata feed. It must not automate access to WA7BNM HTML detail pages or copy detail-page content while serving engine requests. Exchange, band, mode, and rules details are only populated from authorized, curated, or reviewed offline-generated sources.

**Refresh model:**
- Background refresh at `QSORIPPER_CONTEST_CALENDAR_REFRESH_INTERVAL_SECONDS` (default: 3600 seconds / 1 hour).
- Cached data becomes stale after `QSORIPPER_CONTEST_CALENDAR_STALE_AFTER_SECONDS` (default: 86400 seconds / 24 hours).
- HTTP timeout controlled by `QSORIPPER_CONTEST_CALENDAR_HTTP_TIMEOUT_SECONDS`.
- If refresh fails, the engine retains the last known good calendar and reports the error in the response status.

**Parsed fields:** contest name, UTC start time, UTC end time, source URL, source name, and deterministic `contest_id`.

**Optional enrichment:** `QSORIPPER_CONTEST_CALENDAR_DETAILS_PATH` can point to a reviewed JSON file. If unset, the engine uses `data\contest-calendar\contest-details.json` when the file exists:

```json
{
  "entries": [
    {
      "name": "Example Contest",
      "sourceUrl": "https://www.contestcalendar.com/weeklycontdetails.php?ref=example",
      "bands": [ "160m", "80m", "40m", "20m", "15m", "10m" ],
      "modes": [ "cw", "ssb" ],
      "exchange": "RST + serial",
      "rulesUrl": "https://example.test/rules",
      "detailsStatus": "full"
    }
  ]
}
```

By default, the standalone generator creates a WA7BNM 12-month review file.
As an offline build step, it follows calendar detail links.
It extracts mode, bands, exchange, and the official rules URL.
It can get official rules pages to fill information gaps.
It can also use RSS metadata or a seed catalog of official rules URLs:

```powershell
dotnet run --project src\dotnet\QsoRipper.Tools.ContestCatalog -- --output artifacts\contest-calendar\contest-details.generated.json
dotnet run --project src\dotnet\QsoRipper.Tools.ContestCatalog -- --promote-candidates --output data\contest-calendar\contest-details.json
```

The default output is `artifacts\contest-calendar\contest-details.generated.json`.
The engine does not load this file.
By default, the generator writes facts as `candidateBands`, `candidateModes`, and `candidateExchange`.
A maintainer can verify these facts.
Then the maintainer can copy factual fields into `data\contest-calendar\contest-details.json`.
`--promote-candidates` writes verified candidates into the catalog fields.

It omits the review-only candidate fields.
The generator can read WA7BNM detail pages only as offline calendar metadata.
It does not use WA7BNM or ContestCalendar URLs as official rules pages.
It must not copy rules text into the catalog.

---

## 6. Configuration

### 6.1 Environment Variables

Environment variables with the `QSORIPPER_` prefix control all configuration. The engine must also load a `.env` file from the configuration path.

#### Global

| Variable | Type | Default | Description |
|---|---|---|---|
| `QSORIPPER_SERVER_ADDR` | String | Engine profile dependent | gRPC listen address (`127.0.0.1:50051` for Rust, `127.0.0.1:50052` for .NET) |
| `QSORIPPER_CONFIG_PATH` | Path | Platform-dependent | Configuration file directory |

#### Storage

| Variable | Type | Default | Description |
|---|---|---|---|
| `QSORIPPER_STORAGE_BACKEND` | Enum | `memory` | `memory` or `sqlite` |
| `QSORIPPER_STORAGE_PATH` | Path | | SQLite file directory |
| `QSORIPPER_SQLITE_PATH` | Path | | Full SQLite file path (overrides `STORAGE_PATH`) |

#### QRZ XML Lookup

| Variable | Type | Default | Description |
|---|---|---|---|
| `QSORIPPER_QRZ_XML_USERNAME` | String | | QRZ.com username |
| `QSORIPPER_QRZ_XML_PASSWORD` | String | | QRZ.com password (secret) |
| `QSORIPPER_QRZ_USER_AGENT` | String | | HTTP User-Agent for QRZ requests |
| `QSORIPPER_QRZ_XML_BASE_URL` | URL | `https://xmldata.qrz.com/xml/current/` | QRZ XML API base URL |

#### QRZ Logbook

| Variable | Type | Default | Description |
|---|---|---|---|
| `QSORIPPER_QRZ_LOGBOOK_API_KEY` | String | | QRZ logbook API key (secret) |
| `QSORIPPER_QRZ_LOGBOOK_BASE_URL` | URL | `https://logbook.qrz.com/api` | QRZ logbook API base URL |

#### ARRL Logbook of the World

Non-secret values can also use the `[lotw]` table in `config.toml`.
The table keys are `username`, `tqsl_path`, `station_location`, `report_url`, and `timeout_seconds`.

| Variable | Type | Default | Description |
|---|---|---|---|
| `QSORIPPER_LOTW_USERNAME` | String | | LoTW account name |
| `QSORIPPER_LOTW_PASSWORD` | String | | LoTW website password (secret) |
| `QSORIPPER_LOTW_TQSL_PATH` | Path | `tqsl` | TQSL executable path |
| `QSORIPPER_LOTW_STATION_LOCATION` | String | | TQSL station location name |
| `QSORIPPER_LOTW_CERTIFICATE_PASSWORD` | String | | TQSL certificate passphrase (secret) |
| `QSORIPPER_LOTW_REPORT_URL` | URL | Production report URL | LoTW report endpoint |
| `QSORIPPER_LOTW_TIMEOUT_SECONDS` | Integer | `60` | Network and TQSL timeout |

#### Contest Calendar

| Variable | Type | Default | Description |
|---|---|---|---|
| `QSORIPPER_CONTEST_CALENDAR_ENABLED` | Bool | `true` | Enable engine-backed contest calendar lookup |
| `QSORIPPER_CONTEST_CALENDAR_RSS_URL` | URL | `https://www.contestcalendar.com/calendar.rss` | Contest calendar RSS source URL |
| `QSORIPPER_CONTEST_CALENDAR_HTTP_TIMEOUT_SECONDS` | Integer | `8` | Contest calendar HTTP timeout |
| `QSORIPPER_CONTEST_CALENDAR_REFRESH_INTERVAL_SECONDS` | Integer | `3600` | Provider refresh interval |
| `QSORIPPER_CONTEST_CALENDAR_STALE_AFTER_SECONDS` | Integer | `86400` | Age after which cached contest data is stale |
| `QSORIPPER_CONTEST_CALENDAR_DETAILS_PATH` | Path | `data\contest-calendar\contest-details.json` | Optional reviewed local JSON catalog for bands, modes, exchange, and rules URL |

#### CW Keying

The engine can store the same keys under `[cw_keying]` in the shared `config.toml`: `backend`, `winkeyer_port`, `winkeyer_baud`, `cathub_endpoint`, `cathub_client_name`, `speed_wpm`, `transmit_enabled`, and `max_tx_ms`. Environment variables in the table below override the stored values.

| Variable | Type | Default | Description |
|---|---|---|---|
| `QSORIPPER_CW_KEYER_BACKEND` | Enum | `null` | CW keying backend: `null`, direct `winkeyer`, or shared `cathub`. `cwdaemon` is reserved for a future backend. |
| `QSORIPPER_CW_WINKEYER_PORT` | String | | Serial port for WinKeyer, such as `COM3` on Windows or `/dev/ttyUSB0` on Linux. Required when backend is `winkeyer`. |
| `QSORIPPER_CW_WINKEYER_BAUD` | Integer | `1200` | WinKeyer serial baud rate. Most WinKeyer devices use 1200 baud. |
| `QSORIPPER_CW_CATHUB_ENDPOINT` | URL | `http://127.0.0.1:50071` | Loopback WinKeyer broker endpoint. The launcher supplies CatHub's effective runtime endpoint. Used only by the `cathub` backend. |
| `QSORIPPER_CW_CATHUB_CLIENT_NAME` | String | `qsoripper-engine` | Stable broker client identity used for scoped queue cancellation and telemetry. |
| `QSORIPPER_CW_SPEED_WPM` | Integer | `25` | Default CW speed in words per minute. Valid range is 5 through 99. |
| `QSORIPPER_CW_TRANSMIT_ENABLED` | Bool | `false` | Explicit safety gate for hardware text transmission. The WinKeyer backend will not send text until this is `true`. |
| `QSORIPPER_CW_MAX_TX_MS` | Integer | `120000` | Maximum duration for one hardware send before a still-busy WinKeyer buffer is cleared. Valid range is 1000 through 300000 ms. |

#### Sync

| Variable | Type | Default | Description |
|---|---|---|---|
| `QSORIPPER_SYNC_AUTO_ENABLED` | Bool | `false` | Enable automatic background sync |
| `QSORIPPER_SYNC_INTERVAL_SECONDS` | Integer | `300` | Auto-sync interval in seconds |
| `QSORIPPER_SYNC_CONFLICT_POLICY` | Enum | `last_write_wins` | `last_write_wins` or `flag_for_review` |

#### Rig Control

| Variable | Type | Default | Description |
|---|---|---|---|
| `QSORIPPER_RIGCTLD_ENABLED` | Bool | `false` | Enable rigctld integration |
| `QSORIPPER_SPOTTING_TUNE_ENABLED` | String | Off | Set to `1` to permit explicit tuning from a current portable spot |
| `QSORIPPER_RIGCTLD_HOST` | String | `localhost` | rigctld TCP host |
| `QSORIPPER_RIGCTLD_PORT` | Integer | `4532` | rigctld TCP port |
| `QSORIPPER_RIGCTLD_READ_TIMEOUT_MS` | Integer | `2000` | Per-command read timeout |
| `QSORIPPER_RIGCTLD_STALE_THRESHOLD_MS` | Integer | `100` | Snapshot staleness threshold (kept at the fast interactive poll cadence so live UIs surface rig changes in the next refresh) |

#### Space Weather

| Variable | Type | Default | Description |
|---|---|---|---|
| `QSORIPPER_NOAA_SPACE_WEATHER_ENABLED` | Bool | `false` | Enable NOAA space weather |
| `QSORIPPER_NOAA_REFRESH_INTERVAL_SECONDS` | Integer | `900` | Background refresh interval |
| `QSORIPPER_NOAA_STALE_AFTER_SECONDS` | Integer | `3600` | Snapshot expiry |
| `QSORIPPER_NOAA_TIMEOUT_SECONDS` | Integer | `10` | HTTP request timeout |

#### Station Profile

| Variable | Type | Default | Description |
|---|---|---|---|
| `QSORIPPER_STATION_PROFILE_NAME` | String | | Default profile name |
| `QSORIPPER_STATION_CALLSIGN` | String | | Station callsign |
| `QSORIPPER_STATION_OPERATOR_CALLSIGN` | String | | Operator callsign (if different) |

### 6.2 Graceful Degradation Rules

The engine must start and function even when external integrations are unavailable. Degradation follows these rules:

| Missing Configuration | Behavior |
|---|---|
| QRZ XML credentials | QRZ lookups disabled. Lookup entry points return `LookupState.LOOKUP_STATE_ERROR` with a sanitized configuration message. |
| QRZ logbook API key | Logbook sync disabled. `SyncWithQrz` returns `FAILED_PRECONDITION`. |
| Missing settings for a requested LoTW phase | `SyncWithLotw` returns `FAILED_PRECONDITION`. The other phase can run in a separate request. |
| rigctld host/port | Rig control disabled. `GetRigStatus` returns `RIG_CONNECTION_STATUS_DISABLED`. |
| NOAA weather disabled | Space weather disabled. Weather RPCs return a snapshot with `SPACE_WEATHER_STATUS_ERROR`. |
| Contest calendar disabled | Contest lookup disabled. `GetActiveContests` returns `CONTEST_CALENDAR_STATUS_DISABLED`. |
| No station profile | QSO logging requires a profile. `LogQso` returns `FAILED_PRECONDITION` until a profile is set. |

**Core invariant:** Local QSO storage and CRUD always work, regardless of external integration state. The engine must never fail to start because an external service is unavailable.

### 6.3 Configuration Persistence

- The engine stores configuration in a shared TOML file at `QSORIPPER_CONFIG_PATH`.
- The `SaveSetup` RPC writes only non-secret configuration to this path.
- On startup, the engine loads persisted configuration, secure secrets, and environment variable overrides.
- Runtime config mutations (via `DeveloperControlService`) are ephemeral and do not persist across restarts unless explicitly saved.
- The persisted/default conflict policy is `LAST_WRITE_WINS`. When a present setup request explicitly supplies the proto zero value, engines normalize it to the safe `FLAG_FOR_REVIEW` policy before persistence.

#### Secret handling

- The engine MUST NOT serialize passwords, API keys, session keys, or certificate passphrases to the shared TOML file.
- `SaveSetup` MUST store supplied QRZ secrets in the platform credential store.
- `DeveloperControlService` secret mutations are process-session values.
- The secret precedence is runtime override, environment variable, platform credential store, and then unset.
- Environment variables support managed deployments and headless systems.
- Desktop setup uses the platform credential store:
  - Windows uses a generic Windows Credential Manager record.
  - macOS uses a generic Keychain password record.
  - Linux uses the Secret Service API and the default collection.
- The Rust engine selects each platform store through `keyring-core`.
  Its Linux backend is `dbus-secret-service-keyring-store`, with encrypted sessions and bundled `libdbus`.
- All conformant engines MUST use these logical identifiers:
  - Package: `com.treitforge.qsoripper`
  - Service: `qrz`
  - QRZ XML password account: `xml-password`
  - QRZ logbook API key account: `logbook-api-key`
- Platform records MUST map the logical identifiers as follows:
  - Windows target: `<package>.<service>/<account>`
  - macOS service: `<package>.<service>`, with the logical account as the Keychain account
  - Linux schema: `<package>`, with `service=<service>` and `username=<account>`
- Engines MUST read records that another conformant engine writes.
- The engine MUST continue without QRZ integration when the platform credential store is unavailable.
- A `SaveSetup` request that supplies a secret MUST fail if the engine cannot store that secret.
- Status and runtime configuration responses expose only configured/unconfigured state and redacted display text. Logs and error details never contain secret values or sensitive request payloads.
- A legacy configuration can contain plaintext QRZ secrets.
  The engine MUST try to move these values to the platform credential store.
  The engine MAY use these values for the current process if the move fails.
  It MUST immediately rewrite its owned tables without the plaintext fields.
  This migration is idempotent.

---

## 7. Behavioral Requirements

### 7.1 Station Context

Every logged QSO must carry station identity data. The station context system works as follows:

1. **Station profiles** are named and saved sets of station defaults.
   They contain callsigns, location data, DXCC, zones, coordinates, and ARRL section.

2. **Active profile** - exactly one saved profile is active at any time. A session profile set through `SetSessionStationProfileOverride` fully replaces that saved profile for runtime station context until cleared. It is not a field overlay because the current protobuf request carries a complete `StationProfile` without patch presence semantics.

3. **Station snapshot** - when the engine logs a QSO, it captures the current station context in an immutable `StationSnapshot`. It never updates this snapshot after a profile change.

4. **Materialization** - the engine must implement a `station_snapshot_from_profile` function that converts the effective `StationProfile` into a `StationSnapshot` suitable for embedding in a QSO.

### 7.2 QSO Lifecycle

#### Creating a QSO

1. Client calls `LogQso` with the worked callsign, band, mode, signal reports, and optional fields.
2. Engine generates `local_id` as UUID v4.
3. Engine normalizes `worked_callsign`: `trim().to_uppercase()`.
4. Engine validates required fields: `worked_callsign` must be non-empty, `band` must be non-default, `mode` must be non-default, `utc_timestamp` must be present.
5. Engine stamps `station_callsign` and `station_snapshot` from the active station context.
6. Engine sets `created_at` = `updated_at` = now (UTC), `sync_status` = `LOCAL_ONLY`, clears QRZ linkage, and clears delete state regardless of caller-supplied values.
7. Engine persists the `QsoRecord` via the storage backend.
8. Engine returns its generated ID and per-operation sync result. The client uses `GetQso` to retrieve the persisted record.

#### Updating a QSO

1. Client calls `UpdateQso` with a complete replacement record containing `local_id`.
2. Engine loads the existing record, replaces all caller-owned fields, preserves engine-owned fields, and sets `updated_at` = now.
3. If previously synced, engine sets `sync_status` = `MODIFIED`.
4. Engine persists and returns success. The client uses `GetQso` to retrieve the updated record.

#### Deleting a QSO

1. Client calls `DeleteQso` with `local_id` (and optional `delete_from_qrz` flag).
2. Engine performs a **soft delete** - the row stays in storage with `deleted_at` set to now (UTC). See §7.8 for full semantics.
3. If `delete_from_qrz = true`, check `qrz_logid`.
   For a non-empty value, set `pending_remote_delete = true`.
   A future sync will send the QRZ DELETE.
   This RPC does **not** call QRZ.
4. Response includes `success`, `remote_delete_queued`. The legacy `qrz_delete_success`/`qrz_delete_error` fields stay false/empty (deprecated. Do not consume).
5. A repeated delete of a soft-deleted row succeeds and can change `pending_remote_delete` from false to true.

### 7.3 Sync Lifecycle

The QRZ logbook sync is a multi-phase operation:

#### Phase 0: Status and owner resolution

Call QRZ `STATUS` once before download. Use its owner callsign for upload rewriting and its count for the eventual metadata update. If `STATUS` fails transiently, use cached owner metadata and continue where safe.

#### Phase 0.5: Push local corrections before download

Before a fetch, engines MUST resolve the QRZ logbook owner callsign.
Use `STATUS`, or use cached metadata after a temporary failure.
For applicable conflict policies, upload changed local rows that have a `qrz_logid`.
The applicable policies are `CONFLICT_POLICY_FLAG_FOR_REVIEW` and `CONFLICT_POLICY_UNSPECIFIED`.
Use `ACTION=INSERT&OPTION=REPLACE`.
QRZ identifies the existing record from the ADIF identity fields.

This upload prevents an old QRZ copy from arriving before the local correction.
Thus, it prevents an incorrect `CONFLICT` state.
Engines MUST remember each successfully uploaded `qrz_logid`.
They MUST ignore matching rows from the next `FETCH` in the same sync.
QRZ can temporarily return the old copy.

#### Phase 1: Download

1. Call QRZ logbook API `FETCH` with `OPTION=ALL` (full sync) or `OPTION=ALL,MODSINCE:YYYY-MM-DD` (incremental).
2. Parse the ADIF response into QSO records. Engines MUST recognise QRZ-specific ADIF application fields and map them onto dedicated domain fields (see §7.5 Import).
3. For each remote QSO:
    a. Prefer a direct match on `qrz_logid` if QRZ returned one for that record.
    b. Otherwise, fuzzy-match against local records: callsign (case-insensitive) + UTC timestamp (within a tolerance window, typically ±60s) + band + mode.
    c. Check whether Phase 0.5 uploaded the remote `qrz_logid`.
       If it did, skip the remote row.
       Do not replace the corrected local row with an old remote response.
    d. If matched, apply the configured `ConflictPolicy`:
       - `CONFLICT_POLICY_LAST_WRITE_WINS`: Use values in the remote record as the authority.
         Replace the applicable local fields and mark the merged row as `SYNCED`.
         An omitted QRZ field does not specify a deletion.
         Preserve each populated local field when QRZ omits the applicable remote field.
         This rule includes signal reports, contest data, QSL state, enrichment, station snapshots, notes, application fields, and split-frequency data.
         It also includes fields that later schema versions add.
         Always preserve local identity, creation metadata, update metadata, and soft-delete state.
       - `CONFLICT_POLICY_FLAG_FOR_REVIEW`: Check whether the local row is `MODIFIED`.
         If it is, preserve local fields and set `sync_status = CONFLICT`.
         Increase the conflict counter.
         If the local row is `SYNCED`, values in the remote record have priority.
         Apply the same field-preservation rules as `LAST_WRITE_WINS`.
       - `CONFLICT_POLICY_UNSPECIFIED`: Treat the zero value as `FLAG_FOR_REVIEW`.
         Section 6.3 defines this safe default.
       - For `SYNC_STATUS_LOCAL_ONLY`, link the QRZ identity and mark the row `SYNCED`.
         Do not replace locally logged contest or contact fields.
         Fill missing worked-station enrichment from the remote QRZ ADIF record.
         This enrichment includes gridsquare, country, DXCC, state, county, zones, continent, and coordinates.
         It also includes remote-only ADIF extras.
    e. If unmatched, insert as a new local record with `sync_status = SYNCED` and populate `qrz_logid` from the remote record.
4. Filter ghost records. Skip remote QSOs that do not contain the necessary callsign or timestamp. Do not increment a counter.
5. **Soft-delete suppression:** Load all local records before matching.
   Include soft-deleted rows.
   See §7.8.
   Build a set of `qrz_logid` values for locally deleted QSOs.
   Skip each remote QSO whose `qrz_logid` is in this set.
   Do not insert or merge it.
   Increment `deletes_skipped_remote`.

   This action prevents restoration before the Phase 2.5 remote delete.

#### Phase 2: Upload

1. Query local QSOs with `sync_status` in (`LOCAL_ONLY`, `MODIFIED`). Phase 2.5 MUST handle soft-deleted rows. Do not upload these rows as inserts or updates.
2. For each QSO, serialize to ADIF and call the QRZ logbook API:
   - If `sync_status = LOCAL_ONLY` (new record, no `qrz_logid`), use `ACTION=INSERT`.
   - If `sync_status = MODIFIED` and the record has a `qrz_logid`, use the documented replace form `ACTION=INSERT&OPTION=REPLACE`. QRZ identifies the existing record from the ADIF identity fields. Engines MUST NOT append a `LOGID` selector to `OPTION` or use the undocumented `ACTION=REPLACE` form.
   - If `sync_status = MODIFIED` but no `qrz_logid` is available, use `ACTION=INSERT`.
     This condition can occur after an upgrade from an engine that did not save the log ID.
     Engines SHOULD also run the repair pass in Section 7.7 before the first sync.
     This pass decreases the number of modified rows without a log ID.
3. Accept both `RESULT=OK` (insert) and `RESULT=REPLACE` (update) as success indicators when parsing the QRZ response.
4. On success, set `sync_status = SYNCED` and store the returned `LOGID` (or the supplied one for a REPLACE that echoes nothing) in `qrz_logid`.
5. If QRZ reports a duplicate for an INSERT without a known `qrz_logid`, do not send REPLACE.
   Keep the upload claim for manual review.
   Report a sanitized message that asks the operator to check the remote log.
   Do not include provider error details in this message.
6. On other per-QSO failures, report the error and continue with remaining QSOs.

A QRZ download MUST NOT merge into a QSO with an unresolved QRZ upload claim.
The engine MUST check the QSO snapshot and the claim in the same storage operation.
A guarded download merge MUST NOT link a QRZ log ID that belongs to another local QSO.

#### Phase 2.5: Push pending remote deletes

1. Query local QSOs where `deleted_at IS NOT NULL AND pending_remote_delete = true AND qrz_logid` is non-empty.
2. For each such row, take the shared QRZ and QSO lease.
   Read the current row again under the lease.
   Send `ACTION=DELETE&KEY=<api_key>&LOGIDS=<qrz_logid>` only when the current row still requests that remote delete.
   Record the delete attempt before the send.
   Keep the lease until the engine records the result.
3. Treat the following responses as success. The remote row does not exist, which satisfies the operator intent:
   - `RESULT=OK`
   - `RESULT=FAIL&REASON=<text>` where `<text>` matches a not-found indicator (case-insensitive substring match on `not found`, `no such`, `does not exist`, or `no record`)
   - HTTP 404 from the QRZ endpoint
4. On success, clear `pending_remote_delete` and `qrz_logid`.
   Thus, a later sync cannot target the detached logid.
   Keep `deleted_at` set so the row remains in the trash view.
   Increment `remote_deletes_pushed`.
5. On other failures (network, authentication, unrecognized REASON), the engine MUST leave `pending_remote_delete = true` and `qrz_logid` intact so the next sync retries. Append a description of the failure to the sync error summary.
   Keep the attempt record when the engine cannot confirm the remote result.
   A later retry uses the same QRZ ID.
   A successful or not-found response clears the attempt record with the QSO metadata in one transaction.
6. The QRZ adapter MUST return authentication errors as authentication-failure exceptions.
   It MUST NOT change them to "not found."
   Engines handle them like other Phase 2 authentication errors.

#### Phase 3: Metadata

1. Reuse the Phase 0 QRZ `STATUS` result. Do not make a second status call.
2. Update `sync_metadata` with the count, timestamp, and owner.

**Concurrent local changes:** Each local write after a QRZ network request MUST be concurrency-safe.
A download merge can replace a row only when the stored QSO still matches the decision snapshot.
This rule also applies to a conflict-state change.
Upload completion MUST patch only QRZ linkage and sync state on the current row.
Remote-delete completion MUST clear linkage on the current row.
It MUST NOT restore an old tombstone.
Operator edits, deletes, and restores MUST have priority over an old sync snapshot.

**Resilience:** A phase failure must not prevent other applicable phases.
The engine must report partial results in the stream.
A fatal Phase 1 failure MUST stop the remainder of `execute_sync`.
Metadata load and fetch failures are fatal.
Do not advance `last_sync`.
The next attempt must fetch the same window.

#### Per-Operation Sync (`sync_to_qrz=true` on LogQso/UpdateQso)

When per-operation sync is true, attempt the QRZ upload after the local save.
This applies to `LogQso` and `UpdateQso`.
This operation is independent of `SyncWithQrz`.
It returns the authoritative QRZ logid in the same request.

**Selection rule (mirrors Phase 2):**
- If the local row has a non-empty `qrz_logid`, replace it using `ACTION=INSERT&OPTION=REPLACE`. QRZ identifies the existing record from the ADIF identity fields.
- Otherwise INSERT (`ACTION=INSERT`).
- If QRZ reports a duplicate for an INSERT without a known `qrz_logid`, do not send REPLACE.
  Keep the upload claim for manual review.
  Report a sanitized message that asks the operator to check the remote log.

**Success path:** adopt the QRZ-assigned `LOGID`, set `sync_status=SYNC_STATUS_SYNCED`, write the row back to local storage, and populate the response's `sync_success=true` (and `qrz_logid` for `LogQsoResponse`).

**Failure path:** the local storage operation MUST occur before the remote call. A remote failure does not change the local result. Report the QRZ failure and keep `sync_status` unchanged. Set `sync_success=false` and put a clear message in `sync_error`. An unresolved upload claim blocks later uploads until the operator resolves it.

**Configuration not present:** if no QRZ logbook API key is configured, return `sync_success=false` with `sync_error="QRZ Logbook API key is not configured."`. The local row still persists.

**Not requested:** when `sync_to_qrz=false`, return `sync_success=false` and leave `sync_error` absent. The boolean describes a successful remote operation, not local persistence.

### 7.4 Lookup Lifecycle

#### Single Lookup Flow

```
Client calls Lookup("W1AW")
  → Engine checks lookup_snapshots cache
    → Cache HIT (not expired) → return cached result (cache_hit=true)
    → Cache MISS or expired:
      → Check in-flight dedup map
        → Already in flight → wait for existing result
        → Not in flight → register in-flight
          → Call QRZ XML API
            → Parse XML response
            → Normalize to CallsignRecord
            → Enrich with DXCC entity data
            → Cache in lookup_snapshots
            → Remove from in-flight map
          → Return result (cache_hit=false)
```

#### Slash-Call Fallback

For callsigns with modifiers (for example, `W1AW/7`, `VE3/W1AW`):

1. Attempt lookup with the full callsign.
2. If not found, extract the base callsign (strip the modifier).
3. Retry lookup with the base callsign.
4. On the result, populate:
   - `base_callsign` - the callsign used for the successful lookup
   - `modifier_text` - the modifier portion (for example, `/7`)
   - `modifier_kind` - the type of modifier (`ModifierKind` enum)
   - `callsign_ambiguity` - flags if the callsign interpretation is ambiguous

#### Zone Cascade

When DXCC data is available, cascade zone information onto the lookup result if the source record lacks it:
- CQ zone from DXCC entity if not on the callsign record
- ITU zone from DXCC entity if not on the callsign record

### 7.5 ADIF Import/Export

**ADIF is the Amateur Data Interchange Format**, used exclusively for external file interchange and QRZ API communication. Internal engine IPC always uses protobuf.

#### Import

1. Parse the ADI-format input (header + records delimited by `<eor>`).
2. Map ADIF field names to `QsoRecord` proto fields.
3. Map QRZ-specific application fields to dedicated domain fields - not generic `extra_fields` - so sync can round-trip them:
   - `APP_QRZLOG_LOGID` (canonical) and the legacy alias `APP_QRZ_LOGID` → `qrz_logid`
   - `APP_QRZLOG_QSO_ID` (canonical) and the legacy alias `APP_QRZ_BOOKID` → `qrz_bookid`
   Remove these application keys from `extra_fields` after mapping them.
   Otherwise, sync can treat the record as unlinked.
   It can then upload the record as a duplicate.
4. Map normalized ADIF fields to their dedicated proto slots rather than `extra_fields`:
   - `BAND_RX` → `band_rx` (Band enum)
   - `FREQ_RX` → `frequency_rx_hz` (MHz → Hz via string math for sub-kHz precision)
   - `LAT` / `LON` → `worked_latitude` / `worked_longitude` (parsed from `[NSEW]DDD MM.MMM` to signed decimal degrees)
   - `ALTITUDE` → `worked_altitude_meters`
   - `GRIDSQUARE_EXT` → `worked_gridsquare_ext`
   - `OWNER_CALLSIGN` → `owner_callsign`
   - `QSO_COMPLETE` → `qso_complete` (`Y`/`N`/`NIL`/`?` → `QsoCompletion` enum)
   - `MY_ALTITUDE` → `station_snapshot.altitude_meters`
   - `MY_GRIDSQUARE_EXT` → `station_snapshot.gridsquare_ext`
   - `APP_QSORIPPER_RX_WPM` → `cw_decode_rx_wpm` (parsed as unsigned integer. Non-numeric values fall back to `extra_fields`)
   - `APP_QSORIPPER_CW_TRANSCRIPT` → `cw_decode_transcript` (decoded CW transcript snapshot for the QSO. The decoder drops empty values)
   - `ARRL_SECT` and `SKCC` → worked-station `arrl_section` and `skcc_number`
   - `QSL_SENT`, `QSL_RCVD`, `QSLSDATE`, and `QSLRDATE` → typed QSL status/date fields
   - `LOTW_QSL_SENT`, `LOTW_QSL_RCVD`, `LOTW_QSLSDATE`, and `LOTW_QSLRDATE` → typed LoTW status/date fields
   - `EQSL_QSL_SENT`, `EQSL_QSL_RCVD`, `EQSL_QSLSDATE`, and `EQSL_QSLRDATE` → typed eQSL status/date fields
   - `MY_LAT`, `MY_LON`, `MY_ARRL_SECT`, `MY_CQ_ZONE`, and `MY_ITU_ZONE` → dedicated `station_snapshot` fields

   Unrecognized values (for example, malformed LAT, unknown `QSO_COMPLETE` literal) fall back to `extra_fields` under the original key.
5. Preserve any other unrecognized ADIF fields in the `extra_fields` map for lossless round-trip.
6. Generate a `local_id` for each imported record.
7. Normalize callsigns and validate required fields.
8. Insert into storage with `sync_status = LOCAL_ONLY`.

See `docs/integrations/adif-specification.md` for the authoritative field-name table.

#### Export

1. Generate an ADIF header with program name and version.
2. For each QSO, serialize proto fields back to ADIF field names.
3. Emit QRZ app fields whenever the corresponding domain field is populated:
   - `qrz_logid` → `APP_QRZLOG_LOGID`
   - `qrz_bookid` → `APP_QRZLOG_QSO_ID`
   When iterating `extra_fields`, skip keys already covered by these dedicated emissions (`APP_QRZLOG_LOGID`, `APP_QRZ_LOGID`, `APP_QRZLOG_QSO_ID`, `APP_QRZ_BOOKID`) to avoid duplicate ADIF fields.
4. Emit each populated normalized ADIF field from its dedicated proto slot.
   This rule includes station, QSL, LoTW, eQSL, SKCC, section, zone, and coordinate mappings.
   When iterating `extra_fields`, skip each key that has a dedicated field.
   Thus, the dedicated proto value wins.
   The ADIF output must not contain a field two times.
   Sanitize `cw_decode_transcript` before emitting `APP_QSORIPPER_CW_TRANSCRIPT`.

   Permit printable ASCII, CR, LF, and tab.
   This makes .NET character lengths and Rust byte lengths equal.
5. Include other `extra_fields` to preserve data from previous imports.
6. Output records delimited by `<eor>`.

### 7.6 Error Handling

#### General Principles

- Use standard gRPC status codes (see individual RPC documentation).
- Include descriptive error messages in the gRPC status detail.
- Never leak credentials, API keys, or session tokens in error messages.
- Log actionable errors server-side with enough context to diagnose issues.
- External integration failures must never crash the engine or prevent local operations.

#### Standard gRPC Status Code Usage

| Code | Usage |
|---|---|
| `OK` | Success |
| `INVALID_ARGUMENT` | Malformed request, missing required fields, invalid values |
| `NOT_FOUND` | Requested entity does not exist |
| `FAILED_PRECONDITION` | Operation cannot proceed due to system state (for example, no credentials, no active profile) |
| `UNAVAILABLE` | External service unreachable |
| `UNIMPLEMENTED` | The RPC exists but has no implementation. |
| `INTERNAL` | Unexpected server error (storage failure, serialization bug) |

### 7.7 Startup Data-Repair Pass

Engines that persist `extra_fields` as an opaque blob MUST run a best-effort data-repair pass on startup against the active logbook store. The pass:

1. **Backfill dedicated domain fields from legacy `extra_fields`.**
   Scan each QSO.
   Find records with an empty `qrz_logid` or `qrz_bookid`.
   For these records, find the related legacy application key in `extra_fields`.
   Move the value to the dedicated field.
   Remove the legacy key from `extra_fields`.
2. **Collapses duplicate rows that share a `qrz_logid`.** After the backfill, any group of QSOs with the same non-empty `qrz_logid` represents a historical duplicate-import bug. The engine keeps the oldest row as the winner, merges non-empty string fields from the losing rows into the winner, and deletes the losers. The winner keeps `sync_status = SYNCED`.
3. **Log a summary.**
   Include the backfilled row count and collapsed duplicate count.
   Include errors for each applicable row.
   A row error does not stop engine startup.

An earlier engine revision did not map QRZ application fields to dedicated columns.
See §7.5 Import.
Later syncs uploaded each QSO as a new record.
This error created duplicate logbook records.
The repair pass is idempotent.
An engine does no work after the data is clean.

### 7.8 Soft-Delete and Restore

QSOs are soft-deleted: `DeleteQso` marks the row with a tombstone instead of removing it. This preserves user data for an undo flow and lets a future sync push a corresponding remote delete to QRZ.

#### Schema

Every `QsoRecord` carries two soft-delete fields:

- `deleted_at` (optional `Timestamp`): when set, the row is considered deleted. Null on active rows.
- `pending_remote_delete` (bool): true when the engine must send the local delete to QRZ during the next sync. The engine clears it after remote deletion or restoration.

Storage backends MUST save both fields.
For older records, set `deleted_at` to null.
Set `pending_remote_delete` to false.
This startup migration is idempotent.

#### DeleteQso semantics

1. Resolve the row by `local_id`.
2. Set `deleted_at = now (UTC)`.
3. If `delete_from_qrz = true` and the row has a QRZ ID or an unresolved QRZ upload, set `pending_remote_delete = true`.
   Otherwise leave it false.
4. Persist via `SoftDeleteQso` storage path (no row removal).
5. Return `success = true`, `remote_delete_queued = pending_remote_delete`.
6. If `delete_from_qrz = true` but `qrz_logid` is empty, the response surfaces an explanatory `qrz_delete_error` - the row is still soft-deleted locally, just not queued for remote delete.
7. Re-deleting an already soft-deleted row is an idempotent success. If the second call sets `delete_from_qrz = true` and the row has a logid, it MAY upgrade `pending_remote_delete` from false to true.
8. The engine MUST NOT call the QRZ `ACTION=DELETE` API from this RPC. The sync engine performs the remote delete (§7.3 Phase 2).

#### RestoreQso semantics

1. Resolve the row by `local_id`. If not found, return `NOT_FOUND`.
2. Clear both `deleted_at` and `pending_remote_delete` via the `RestoreQso` storage path.
3. Check whether the restored row has a `qrz_logid`.
4. If it does not and `sync_status` was `SYNCED`, set the status to `LOCAL_ONLY`.
5. Set `updated_at = now`.
6. Return `success = true` and the restored `QsoRecord`.
7. Restoring a row that is not soft-deleted is an idempotent success (no-op).
8. Take the shared QRZ and QSO lease before the restore.
   Return `FAILED_PRECONDITION` if a remote delete holds the lease or its result is unknown.
   Tell the operator to complete the pending QRZ delete before restoring the QSO.

The next sync uploads a restored row without `qrz_logid`.

#### UpdateQso on a soft-deleted row

`UpdateQso` MUST reject any attempt to modify a soft-deleted row with `FAILED_PRECONDITION`. The client must call `RestoreQso` first.

#### Listing semantics

- `ListQsos` defaults to `DeletedRecordsFilter::ACTIVE_ONLY` when the filter is `UNSPECIFIED`. Engines MUST exclude soft-deleted rows from the default list.
- `DELETED_ONLY` returns only soft-deleted rows (the trash view).
- `ALL` returns both. Trash UIs must request `DELETED_ONLY`. Standard logbook views must use the default.
- `GetQso` MUST return a soft-deleted row by id (so a trash UI can fetch a single deleted row by its `local_id`).

#### Import / Export interaction

- `ImportAdif` checks active and deleted records for duplicates.
  A deleted record blocks replay until purge. Use `RestoreQso` to recover it.
- `ExportAdif` uses the default (active-only) listing so soft-deleted rows are not exported.

#### Sync interaction

- Sync Phase 1 (download) MUST skip a remote row whose `qrz_logid` matches a soft-deleted local row. The local user's delete intent wins. The sync summary SHOULD report skipped count.
- After normal Phase 2 upload, process rows where `pending_remote_delete = true`.
  Call QRZ `ACTION=DELETE&KEY=…&LOGID=…`.
  Treat success and HTTP 404 as completion.
  Then clear `qrz_logid` and `pending_remote_delete`.
  Keep `deleted_at` set.
  For other failures, keep the flags and report the error.
- `PurgeDeletedQsos` (§7.9) permanently purges soft-deleted rows. It reuses the Phase 2 flow when `include_pending_remote_deletes = true`.

---

### 7.9 Purge Deleted QSOs

`PurgeDeletedQsos` permanently removes soft-deleted rows from local storage ("empty trash"). This is a destructive, non-recoverable operation that is intentionally distinct from the recoverable `DeleteQso`.

#### Contract

- Request: `PurgeDeletedQsosRequest` with `local_ids`, `older_than`, `include_pending_remote_deletes`, and `confirm`.
- Response: `PurgeDeletedQsosResponse` with `purged_count`, `remote_deletes_pushed`, `remote_deletes_failed`, and `error_summary`.

#### Preconditions

1. `confirm` MUST be `true`. If `false`, the engine MUST return `INVALID_ARGUMENT`.
2. The engine MUST return `FAILED_PRECONDITION` during an active sync. A purge during a sync can cause an inconsistent state.

#### Eligibility

Only rows with `deleted_at IS NOT NULL` are eligible for purge. Rows that are not soft-deleted MUST be silently ignored (never purged).

- If `local_ids` is non-empty, only those IDs are eligible (still must be soft-deleted).
- If `older_than` is set, only rows with `deleted_at <= older_than` are eligible.
- If both filters are set, both must match (AND semantics).
- If both have no value, the engine purges all soft-deleted rows.

#### Remote delete behavior

When `include_pending_remote_deletes = true`:

1. Before the local hard-delete, the engine MUST iterate eligible rows that have `pending_remote_delete = true` and a non-empty `qrz_logid`.
2. For each such row, the engine SHOULD issue a QRZ `ACTION=DELETE` call using the same flow as sync Phase 2 (§7.3).
3. On success or HTTP 404 ("logid not found"): count toward `remote_deletes_pushed`. The row is then eligible for local purge.
4. On other failures, increment `remote_deletes_failed`. The engine MUST NOT purge the local row. The operator can retry.
5. If QRZ is not configured, count the applicable rows as failed. Do not purge them locally.

When `include_pending_remote_deletes = false`:

- The engine skips the remote delete. It purges local rows with `pending_remote_delete = true`. The remote QRZ QSO remains by operator choice.

#### Storage operation

The engine delegates to a `purge_deleted_qsos` storage path that performs `DELETE FROM qsos WHERE deleted_at IS NOT NULL` (with the applicable ID and timestamp filters). This is a physical row removal, not a soft-delete.

#### Idempotency

Purging an already-purged row (or a non-existent ID) is a no-op: `purged_count` simply does not include it. There is no error.

#### Sync metadata

The engine MUST NOT attempt to adjust `qrz_qso_count` or other sync metadata inline during a purge. The next `SyncWithQrz` will recompute the remote count via QRZ `STATUS` naturally. This avoids drift from partial remote-delete results.

#### Cross-references

- Soft-delete semantics: §7.8
- Sync Phase 2 remote delete flow: §7.3
- Storage trait: `purge_deleted_qsos` on `LogbookStore` / `ILogbookStore`

---

## 8. Capability Reporting

### 8.1 GetEngineInfo Contract

Every engine must implement `GetEngineInfo` to report its identity and capabilities. This is the first RPC a client calls after connecting.

**Required response fields:**

| Proto field | Example (Rust) | Example (.NET) |
|---|---|---|
| `engine_id` | `rust-tonic` | `dotnet-aspnet` |
| `display_name` | `QsoRipper Rust Engine` | `QsoRipper .NET Engine` |
| `version` | SemVer package version, for example `0.1.0` | Assembly information or version string, which can contain four numeric components |
| `capabilities` | List of supported capability strings | List of supported capability strings |

> **Note:** Earlier drafts of this spec referenced `engine_language` and `storage_backend` fields. These were never added to the `EngineInfo` proto message. Use `engine_id` to infer the implementation language if needed.

**Capability strings** indicate which optional features the engine supports. Clients use these to enable or disable UI features.

Both engines currently report the following capabilities:

| Capability | Description |
|---|---|
| `engine-info` | Engine metadata / health check |
| `logbook` | Core QSO CRUD |
| `lookup-cache` | Cached callsign lookup |
| `lookup-callsign` | Live callsign lookup |
| `lookup-stream` | Streaming callsign lookup |
| `setup` | First-run setup wizard |
| `station-profiles` | Station profile management |
| `activity-catalog` | Offline POTA and SOTA catalogs and local site selection |
| `activation-sessions` | Activation lifecycle, contact membership, and ADIF export |
| `spotting` | Spot snapshots, live feeds, source status, QSO history, and optional radio tuning |
| `runtime-config` | Runtime configuration updates |
| `rig-control` | rigctld integration |
| `space-weather` | NOAA space weather data |
| `contest-calendar` | Contest calendar lookup |
| `cw-keying` | CW macro expansion and keyer dispatch |
| `purge` | Permanent removal of soft-deleted QSOs (§7.9) |

> **Note:** Earlier drafts listed planned names (`sync`, `rig_control`, `stress`, `adif_import`, `adif_export`) that were not adopted. The canonical names use kebab-case and match both engines. New capabilities must use this convention.

Engines currently report a static set of capabilities. Configuration-gated capability reporting (for example, hiding `lookup-callsign` when no QRZ credentials are configured) is a planned enhancement.

---

## 9. Conformance Testing

### 9.1 Conformance Harness

The black-box conformance harness lives at `tests/Run-EngineConformance.ps1`. It is a PowerShell script that:

1. Starts each reference engine with both memory and SQLite storage.
2. Runs the QsoRipper CLI against each engine to exercise client-visible setup, status, CW, CRUD, restore, purge, filtering, ADIF export, and ADIF import workflows.
3. Compares normalized results across engine implementations and storage backends for field-level parity.
4. Writes a structured JSON summary to `artifacts/conformance/<run-id>/`.

The protobuf files and this specification define conformance.
The black-box harness is a required executable acceptance layer.
It is not the only test layer.
Reference-engine integration and unit tests cover other contracts.
These contracts include QRZ, gRPC status, streaming, schedulers, startup repair, and runtime configuration.
They also include rig, weather, contest, station-profile, and Great Circle behavior.

A new engine must give equivalent automated coverage for services outside the CLI.

### 9.2 Required Test Scenarios

A conformant engine must pass all of the following scenarios:

#### Setup and Status

1. `setup --from-env` succeeds and reports `setupComplete = true`.
2. `status` reports the correct engine identity and storage backend.
3. Station callsign is correctly persisted and reported.

#### QSO CRUD

4. `LogQso` creates a QSO with a generated `local_id` and correct station stamping.
5. `GetQso` returns the logged QSO with all fields intact.
6. `ListQsos` returns exactly the expected QSOs with correct ordering.
7. `UpdateQso` modifies the specified fields and updates `updated_at`.
8. `DeleteQso` soft-deletes the QSO. Default `ListQsos` hides it, and `GetQso` returns it with `deleted_at` set.
9. `RestoreQso` clears the tombstone and returns the row to the default list.
10. `PurgeDeletedQsos(confirm=true)` physically removes a re-deleted row, after which `GetQso` returns `NOT_FOUND`.
11. Inclusive time boundaries and case-insensitive station/worked callsign filters produce identical results on memory and SQLite.
12. Unary success and failure responses with optional scalar fields serialize cleanly at the service boundary without handler exceptions.

#### ADIF Round-Trip

13. `ExportAdif` produces valid ADIF output containing all logged QSOs.
14. `ImportAdif` with previously exported ADIF creates equivalent records.
15. Typed QRZ/QSL fields and `extra_fields` survive a full import → export → import round-trip.

#### Cross-Engine Parity

16. Given the same sequence of operations, the Rust and .NET engines produce field-identical `GetQso`, `ListQsos`, `ExportAdif`, and re-import results.
17. Each engine's memory and SQLite backends produce the same normalized results.
18. Both engines report `localQsoCount == 1` after logging one QSO.

#### Lookup (if credentials available)

19. `Lookup` for a known callsign returns a populated `CallsignRecord`.
20. `GetCachedCallsign` returns the cached result after a successful lookup.
21. `Lookup` for an unknown callsign returns `LOOKUP_STATE_NOT_FOUND`.

#### Degradation

22. Engine starts successfully with no QRZ credentials configured.
23. Engine starts successfully with no rigctld configured.
24. `LogQso` works when external integrations are unavailable.

---

## 10. Reference Implementations

### 10.1 Rust Engine (qsoripper-server)

| Property | Value |
|---|---|
| **Location** | `src/rust/qsoripper-server/` |
| **Core library** | `src/rust/qsoripper-core/` |
| **Language** | Rust |
| **gRPC framework** | tonic + prost |
| **Storage backends** | `qsoripper-storage-memory`, `qsoripper-storage-sqlite` |
| **Build** | `cargo build --manifest-path src/rust/Cargo.toml -p qsoripper-server` |
| **Run** | `cargo run --manifest-path src/rust/Cargo.toml -p qsoripper-server` |
| **Test** | `cargo test --manifest-path src/rust/Cargo.toml` |

**Architecture notes:**
- `qsoripper-core` owns reusable engine logic: domain mapping, proto bindings, storage traits, QRZ adapters, rig control, space weather, and ADIF parsing.
- `qsoripper-server` owns the tonic server bootstrap, runtime configuration registry, and gRPC service implementations.
- Storage backends are separate crates (`qsoripper-storage-memory`, `qsoripper-storage-sqlite`) that implement the `EngineStorage` trait from `qsoripper-core`.
- Proto generation happens in `qsoripper-core/build.rs`.

### 10.2 .NET Engine (QsoRipper.Engine.DotNet)

| Property | Value |
|---|---|
| **Location** | `src/dotnet/QsoRipper.Engine.DotNet/` |
| **Language** | C# |
| **gRPC framework** | Grpc.Tools + ASP.NET Core |
| **Storage backend** | In-memory (managed state) or SQLite (`QsoRipper.Engine.Storage.Sqlite`) |
| **Build** | `dotnet build src/dotnet/QsoRipper.Engine.DotNet/QsoRipper.Engine.DotNet.csproj` |
| **Run** | `dotnet run --project src/dotnet/QsoRipper.Engine.DotNet/QsoRipper.Engine.DotNet.csproj` |
| **Test** | `dotnet test src/dotnet/QsoRipper.Engine.DotNet.Tests/` |

**Architecture notes:**
- `GrpcServices.cs` maps gRPC service interfaces to the managed engine state.
- `ManagedEngineState.cs` implements core engine logic: QSO CRUD, station context, lookup orchestration.
- `ManagedAdifCodec.cs` handles ADIF serialization/deserialization.
- `ManagedQsoParity.cs` ensures QSO normalization and station stamping matches the Rust engine.
- Proto generation uses `Grpc.Tools` configured in the `.csproj`.

---

## Appendix A: Key Domain Types Quick Reference

| Proto File | Type | Description |
|---|---|---|
| `proto/domain/qso_record.proto` | `QsoRecord` | The core logged-contact entity |
| `proto/domain/callsign_record.proto` | `CallsignRecord` | Normalized callsign lookup result |
| `proto/domain/dxcc_entity.proto` | `DxccEntity` | DXCC entity reference data |
| `proto/domain/lookup_result.proto` | `LookupResult` | Lookup outcome with metadata |
| `proto/domain/qso_history_entry.proto` | `QsoHistoryEntry` | Compact prior-QSO summary returned with lookup results |
| `proto/domain/station_profile.proto` | `StationProfile` | Durable station defaults |
| `proto/domain/station_snapshot.proto` | `StationSnapshot` | Immutable per-QSO station capture |
| `proto/domain/rig_snapshot.proto` | `RigSnapshot` | Normalized rig frequency, mode, split, and transmitter-power snapshot |
| `proto/domain/space_weather_snapshot.proto` | `SpaceWeatherSnapshot` | Space weather indices |
| `proto/domain/contest_calendar_entry.proto` | `ContestCalendarEntry` | Normalized contest calendar entry |
| `proto/domain/sync_config.proto` | `SyncConfig` | Sync policy configuration |
| `proto/domain/band.proto` | `Band` | Band enumeration (ADIF-aligned) |
| `proto/domain/mode.proto` | `Mode` | Mode enumeration (ADIF-aligned) |
| `proto/domain/sync_status.proto` | `SyncStatus` | QSO sync state |
| `proto/domain/lookup_state.proto` | `LookupState` | Lookup result state |
| `proto/domain/conflict_policy.proto` | `ConflictPolicy` | Sync conflict resolution policy |
| `proto/domain/qso_completion.proto` | `QsoCompletion` | ADIF `QSO_COMPLETE` enum (Y/N/NIL/?) |
| `proto/domain/rig_connection_status.proto` | `RigConnectionStatus` | Rig connection state |
| `proto/domain/space_weather_status.proto` | `SpaceWeatherStatus` | Space weather data state |
| `proto/domain/contest_calendar_status.proto` | `ContestCalendarStatus` | Contest calendar cache/provider state |
| `proto/domain/contest_details_status.proto` | `ContestDetailsStatus` | Contest entry detail completeness |

## Appendix B: Proto File Conventions

- **1-1-1 rule:** One top-level message, enum, or service per `.proto` file.
- **Per-RPC envelopes:** Every RPC gets unique `XxxRequest` and `XxxResponse` messages.
- **Service declarations** contain only the `service` block. All message types live in separate files.
- **Domain types** live in `proto/domain/`. Transport/service support types live in `proto/services/`.
- Extract **reusable payloads** into dedicated messages. Wrap them in each response. Never reuse one RPC response in another RPC.
- Run `buf lint` to validate proto files. Run `buf breaking` to guard against incompatible schema changes.

See `docs/architecture/data-model.md` for the complete proto conventions and field-addition guide.

## Appendix C: Contract Evolution

Track known reference-engine differences as issues. Do not present them as accepted exceptions. Each behavior change must update contracts, implementations, and conformance coverage.
