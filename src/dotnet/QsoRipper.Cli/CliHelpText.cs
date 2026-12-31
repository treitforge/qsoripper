namespace QsoRipper.Cli;

internal static class CliHelpText
{
    public static string GetGeneralHelp()
    {
        return """
            QsoRipper CLI

            Usage: qsoripper-cli [options] <command> [arguments]

            Logbook:
              activation <command>             Manage POTA and SOTA visits, catalogs, and ADIF export
              spots [all|pota|sota|dx]         Show current spots and feed status
              log <call> <band> <mode>         Log a QSO (e.g., log W1AW 20m FT8)
              get <local-id>                   Get a QSO by ID
              list [filters]                   List QSOs (--callsign, --band, --mode, --limit)
              enrich [--preview | --apply]     Backfill missing QSO data from QRZ XML
              update <local-id> [fields]       Update a QSO (--grid, --freq, --enrich, etc.)
              delete <local-id>                Soft-delete a QSO (recoverable via restore)
              restore <local-id>               Restore a soft-deleted QSO
              qso list --deleted --show-id     Show trash and pending QRZ deletes
              qso restore <local-id>           Restore a QSO from trash
              purge [options]                  Permanently delete soft-deleted QSOs

            ADIF:
              import <file>                    Import QSOs from an ADIF file
              import-cabrillo <file>           Convert, import, and enrich a Cabrillo log
              export [--file out.adi]          Export QSOs to ADIF (stdout, file, or directory)

            Lookup:
              lookup <callsign>                Look up a callsign via QRZ
              stream-lookup <callsign>         Streaming lookup with progressive updates
              cache-check <callsign>           Check if a callsign is cached

            Engine:
              status                           Show sync status and QSO counts
              sync [--force]                   Sync with QRZ logbook (--force = full sync)
              lotw-sync [--download] [--upload]  Get LoTW confirmations or upload eligible contacts
              sync-status                      Detailed sync status and scheduling info
              upload-review-list               List uploads that need review (JSON)
              upload-review-resolve [args]     Record a decision for an upload
              test-logbook [--api-key <key>]   Test QRZ logbook API key
              space-weather [--refresh]        Show current NOAA space weather snapshot
              contests active [filters]        Show active or upcoming contests
              contests refresh                 Refresh contest calendar cache
              config [--set KEY=VALUE]         View or modify runtime config
              setup [--status | --from-env]    Interactive setup wizard or headless config

            Rig Control:
              rig-status                       Show rig connection and current state
              cw <subcommand>                  Exercise engine-backed CW keying

            Options:
              --engine <profile>               Engine profile (for example: rust, dotnet, local-rust)
              --endpoint, -e <url>             Engine endpoint (default: rust=50051, dotnet=50052)
              --skip-cache                     Bypass cache for lookup commands
              --json                           Output as JSON (for piping to PowerShell)
              --help, -h                       Show this help
            """;
    }

    public static string GetCommandHelp(string command)
    {
        return command switch
        {
            "spots" => """
                Usage: qsoripper-cli spots [all|pota|sota|dx] [filters] [--follow] [--json]
                       qsoripper-cli spots status [--json]

                Use --band 20m, --mode CW, --call JA*, --max-age 900, or --limit 100.
                Age is in seconds (1 to 3600). The limit is 1 to 1000 rows.
                Each update replaces the previous snapshot. Ctrl+C stops follow mode.
                A mode with ? is inferred. A single ? means no mode is available.
                Enable live sources on the engine. See docs/integrations/spotting.md.
                """,
            "activation" => """
                Usage: qsoripper-cli activation <command> [--json]

                start pota <park> [refs...]     Start at the first park. You can add one summit.
                start sota <summit> [parks...]  Start at the summit. You can add up to 32 parks.
                status                          Show the active visit and QSO count.
                stop [session-id]               Stop a visit without exporting or uploading.
                resume <session-id>             Resume a stopped visit in its station profile.
                list [--offset N] [--limit N]   List visits, most recent first.
                show <session-id>               Inspect a visit and its contacts.
                assign <local-id> <session-id>  Link a QSO. Add --from <old-id> to move it.
                                               Add --replace-local to replace conflicting local sites.
                detach <local-id> <session-id>  Remove the link and retain the recorded sites.
                export <session-id> --output <new-file> [--format adif]
                catalog status <pota|sota>      Check the local catalog.
                catalog refresh <pota|sota>     Refresh the catalog from the configured source.
                search <pota|sota> <name|ref>   Find sites offline.

                Start accepts --notes <text> and --operation-id <uuid>.
                Reuse the operation ID only to retry the same request.
                Exact references work without catalog data.
                Use log W1AW/P 20m CW --pota-ref US-0002 --no-enrich for offline P2P entry.
                """,
            "upload-review-list" => "List uploads that need review. Output is JSON.",
            "upload-review-resolve" => """
                Usage: upload-review-resolve <logbook-id> <local-id> <provider> <revision> <decision> [--logid-stdin]

                Check the remote log before you record a decision.
                Use qrz or lotw for the provider.
                Use uploaded or not-uploaded for the decision.
                A QRZ uploaded decision requires --logid-stdin.
                Send QSU1, a newline, the UTF-8 byte count, a newline, then the ID bytes on standard input.
                A decision does not start an upload.
                """,
            "log" => """
                Usage: log <callsign> [band] [mode] [options]

                Log a new QSO. Auto-enriches with QRZ data (grid, country, etc.)

                  --from-rig           Auto-fill band, mode, and frequency from the rig
                  --band <band>        Override band (e.g., 20m)
                  --mode <mode>        Override mode (e.g., CW)
                  --station <call>     Your station callsign (if not set via setup)
                  --at <time>          QSO time (default: now). Relative (30.minutes) or absolute.
                  --rst-sent <rst>     RST sent (e.g., 59, 599)
                  --rst-rcvd <rst>     RST received
                  --freq <mhz>         Frequency in MHz, such as 14.074.123
                  --grid <grid>        Worked station grid square
                  --pota-ref <refs>    Worked parks, comma separated or repeated
                  --sota-ref <ref>     Worked summit
                  --my-pota-ref <refs> Local parks outside an activation
                  --my-sota-ref <ref>  Local summit outside an activation
                  --worked-site <ref>  Confirm a park or summit for this call. Fill a missing grid offline.
                  --country <name>     Worked station country
                  --cq-zone <zone>     Worked station CQ zone (1 through 40)
                  --comment <text>     Comment text
                  --notes <text>       Notes text
                  --no-enrich          Skip automatic QRZ lookup enrichment

                Without --from-rig, band and mode are required positional arguments.
                With --from-rig, omitted values are filled from the rig. Explicit values
                always take priority over rig-derived values.

                Examples:
                  log W1AW 20m FT8
                  log W1AW --from-rig
                  log W1AW 40m CW --from-rig --comment "Nice signal"
                  log K7ABV 20m SSB --at 30.minutes
                """,
            "get" => """
                Usage: get <local-id>

                Retrieve a QSO by its local ID (returned by the log command).
                """,
            "list" => """
                Usage: list [options]

                List QSOs with optional filters. By default shows only active (non-deleted) QSOs.

                  --callsign <call>    Filter by worked callsign
                  --band <band>        Filter by band (e.g., 20m)
                  --mode <mode>        Filter by mode (e.g., FT8)
                  --after <time>       QSOs after this time (e.g., 2.days, 3.hours, 2026-04-10)
                  --before <time>      QSOs before this time
                  --limit <n>          Max results (default: 20)
                  --show-id            Include the QSO local ID column
                  --show-rst           Include RST sent/received columns
                  --show-comment       Include comment/notes column (default)
                  --deleted            Show only soft-deleted QSOs (trash view)
                  --include-deleted    Show all QSOs including soft-deleted ones
                """,
            "update" => """
                Usage: update <local-id> [options]

                Update fields on an existing QSO.
                The engine must support MergeQsoUpdate. A conflict returns exit code 2.
                Use get to check the current QSO before you try again.

                  --call <call>        Change the worked callsign
                  --at <time>          Change timestamp. Relative (30.minutes) or absolute.
                  --grid <grid>        Set grid square (e.g., CN87)
                  --pota-ref <refs>    Replace the worked parks. Use commas for a list.
                  --sota-ref <ref>     Replace the worked summit.
                  --my-pota-ref <refs> Replace local parks on an unlinked contact.
                  --my-sota-ref <ref>  Replace the local summit on an unlinked contact.
                                       Use an empty value to clear a reference field.
                  --worked-site <ref>  Confirm a park or summit for this call. Keep existing grid values.
                  --country <name>     Set country
                  --cq-zone <zone>     Set CQ zone (1 through 40). An empty value clears it.
                  --state <abbr>       Set state (e.g., WA)
                  --freq <mhz>         Set frequency in MHz
                  --band <band>        Change band
                  --mode <mode>        A mode change clears the old submode.
                  --submode <name>     Set the submode for this contact.
                  --rst-sent <rst>     Update RST sent
                  --rst-rcvd <rst>     Update RST received
                  --comment <text>     Set comment/notes
                  --enrich             Fill missing fields from QRZ. Keep explicit values.

                Examples:
                  update abc123 --grid CN87 --freq 14.074
                  update abc123 --at "2026-04-12T01:51:00Z"
                  update abc123 --enrich
                """,
            "enrich" => """
                Usage: enrich [--preview | --apply] [options]

                Fill missing QSO enrichment fields from QRZ XML callsign data.
                Preview is the default. Existing local values are not changed or cleared.

                  --preview            Show the changes without storing them
                  --apply              Store the missing enrichment values
                  --after <utc>        Include QSOs at or after an ISO 8601 UTC time
                  --before <utc>       Include QSOs at or before an ISO 8601 UTC time

                Examples:
                  enrich
                  enrich --apply
                  enrich --preview --after 2026-08-01T00:00:00Z
                """,
            "delete" => """
                Usage: delete <local-id>

                Soft-delete a QSO by its local ID. The QSO is moved to trash and hidden from
                normal list output, but remains recoverable via the restore command until purged.
                Use --show-id on the list command to find local IDs.
                """,
            "cw" => """
                Usage: cw <subcommand> [options]

                Exercise engine-backed CW macro keying.

                CW speed must be 5 through 99 WPM. Hardware text transmission is disabled
                unless the engine starts with QSORIPPER_CW_TRANSMIT_ENABLED=true.

                  cw status
                  cw list
                  cw send <text> [--his-call <call>] [--rst <rst>] [--exchange <text>] [--nr <n>] [--speed <wpm>]
                  cw macro <name> [--his-call <call>] [--rst <rst>] [--exchange <text>] [--nr <n>] [--speed <wpm>]
                  cw speed <wpm>
                  cw abort

                Examples:
                  cw status
                  cw send "CQ TEST {MYCALL}"
                  cw macro exchange --his-call W1AW --exchange WA --nr 12
                """,
            "restore" => """
                Usage: restore <local-id>

                Restore a soft-deleted QSO by its local ID. Clears deleted_at and cancels any
                pending remote delete so the QSO reappears in normal list output.
                If the QRZ copy was already deleted, the QSO is re-queued for upload on the
                next sync. Use list --deleted --show-id to find local IDs of trashed QSOs.
                """,
            "purge" => """
                Usage: purge [options]

                Permanently remove soft-deleted QSOs from storage ("empty trash").
                This is non-recoverable. By default, prompts for confirmation.

                  --older-than <duration>    Only purge QSOs deleted before this duration
                                             (e.g., 7.days, 30.days, 1.hours)
                  --ids <id1,id2,...>         Only purge specific local IDs (comma-separated)
                  --include-pending-remote-deletes
                                             Include QSOs with pending QRZ remote deletes
                  --confirm                  Skip interactive confirmation prompt

                Examples:
                  purge                              Purge all deleted QSOs (with confirmation)
                  purge --older-than 30.days         Purge QSOs deleted more than 30 days ago
                  purge --ids abc123,def456          Purge specific QSOs
                  purge --confirm                    Skip confirmation prompt
                """,
            "import" => """
                Usage: import <file-path> [--refresh]

                Import QSOs from an ADIF (.adi) file.

                  --refresh            Update existing records instead of skipping duplicates.
                                       Non-empty import fields overwrite; fields absent from the
                                       import are preserved.
                """,
            "import-cabrillo" => """
                Usage: import-cabrillo <file-path> [options]

                Convert a Cabrillo log to ADIF, import its QSOs, and apply QRZ XML enrichment.
                The command ignores X-QSO records and keeps contest exchanges.

                  --refresh                Update duplicate records with non-empty import fields
                  --no-enrich              Do not apply QRZ enrichment after import
                  --digital-mode <mode>    Set the ADIF mode for generic Cabrillo DG records
                  --adif-output <path>     Keep a copy of the converted ADIF data

                Examples:
                  import-cabrillo cq-ww.log
                  import-cabrillo ft8-roundup.log --digital-mode FT8
                  import-cabrillo field-day.log --adif-output field-day.adi
                """,
            "export" => """
                Usage: export [options]

                Export QSOs to ADIF format.

                  --file <path>        Write to file (default: stdout). If <path> is a
                                       directory, writes <logdbname>-yyyy-MM-dd.adi there.
                  --include-header     Include ADIF header
                  --after <time>       Only QSOs after this time. Relative (2.days, 3.hours)
                                       or absolute (2026-04-21, 2026-04-21T18:03:42Z).
                  --before <time>      Only QSOs before this time. Same formats as --after.
                  --contest <id>       Only QSOs tagged with this contest id (e.g., CQWWSSB).

                Examples:
                  export --file recent.adi --after 7.days
                  export --file cqww.adi --contest CQWWSSB
                  export --after 2026-04-21T18:03:42Z --file new-for-lotw.adi
                """,
            "lookup" => """
                Usage: lookup <callsign> [--skip-cache]

                Look up a callsign via QRZ.
                """,
            "stream-lookup" => """
                Usage: stream-lookup <callsign> [--skip-cache]

                Streaming lookup with progressive state updates.
                """,
            "cache-check" => """
                Usage: cache-check <callsign>

                Check if a callsign is in the engine's cache.
                """,
            "config" => """
                Usage: config [options]

                View or modify runtime configuration.

                  --set KEY=VALUE      Set a config value
                  --reset              Reset all overrides to defaults
                """,
            "setup" => """
                Usage: setup [--status] [--from-env]

                Interactive setup wizard for first-run configuration. Walks through
                persistence settings, station profile, and optional QRZ integration step by step.

                Modes:
                  (default)          Interactive wizard — prompts for each setting
                  --status           Show current setup status (read-only)
                  --from-env         Headless setup from environment variables (no prompts)

                Environment variables for --from-env:
                  QSORIPPER_LOG_FILE              Legacy alias for persistence.path
                  QSORIPPER_PERSISTENCE_<FIELD>   Persistence field values (for example PATH)
                  QSORIPPER_STATION_CALLSIGN      Station callsign (required)
                  QSORIPPER_OPERATOR_CALLSIGN     Operator callsign (defaults to station)
                  QSORIPPER_PROFILE_NAME          Profile name (defaults to "Default")
                  QSORIPPER_GRID                  Grid square
                  QSORIPPER_QRZ_XML_USERNAME      QRZ XML username (optional)
                  QSORIPPER_QRZ_XML_PASSWORD      QRZ XML password (optional)
                  QSORIPPER_WSJTX_INGEST_ENABLED  Enable WSJT-X QSO ingestion (optional)
                  QSORIPPER_WSJTX_INGEST_UDP_BIND WSJT-X UDP bind, e.g. 127.0.0.1:2237
                  QSORIPPER_WSJTX_INGEST_ADIF_TAIL_PATH
                                                   WSJT-X ADIF log path for tail recovery

                Examples:
                  setup                           Start the interactive wizard
                  setup --status                  Check if setup is complete
                  setup --from-env                Configure from environment variables
                """,
            "status" => """
                Usage: status

                Show engine identity, sync status, and QSO counts.
                """,
            "rig-status" => """
                Usage: rig-status

                Show rig connection status, endpoint, and current radio state
                (frequency, band, mode) when connected.
                """,
            "sync" => """
                Usage: sync [--force]

                Trigger a sync with the QRZ logbook. Shows streaming progress updates and
                a summary including downloaded, uploaded, conflict, and delete counters.

                  --force              Run a full sync instead of incremental
                """,
            "lotw-sync" => """
                lotw-sync [--download [--full]] [--upload] [--json]

                Select --download, --upload, or both.
                --download gets confirmations. Add --full to ignore the saved time.
                --upload sends eligible contacts through TQSL with the configured station location.
                Check upload-review-list before you retry an upload with an unknown result.
                --json prints the final result as JSON.
                """,
            "sync-status" => """
                Usage: sync-status

                Show detailed sync status: local/QRZ counts, pending uploads,
                auto-sync scheduling, and last error.
                """,
            "test-logbook" => """
                Usage: test-logbook [--api-key <key>]

                Test QRZ logbook API key by querying the logbook STATUS endpoint.
                Uses the configured key if --api-key is not provided.

                  --api-key <key>      API key to test (optional)
                """,
            "space-weather" => """
                Usage: space-weather [--refresh]

                Show the current engine-backed NOAA space weather snapshot.

                  --refresh          Force an immediate refresh before printing
                  --json             Output the snapshot as JSON
                """,
            "contests" => """
                Usage: contests active [--band 20m] [--mode CW] [--at <utc>] [--lookahead-hours N]
                       contests refresh

                Show engine-backed active contests from the contest calendar cache.
                Partial source matches are included by default because the initial
                WA7BNM RSS source does not publish band, mode, or exchange details.

                  --band <band>             Filter by band, such as 20m
                  --mode <mode>             Filter by mode, such as CW or SSB
                  --at <utc>                Query time, default engine current UTC
                  --lookahead-hours <n>     Include contests starting soon
                  --exact-matches           Exclude metadata-only partial matches
                  --include-partial         Include metadata-only partial matches
                  --refresh                 Force an immediate refresh before printing
                  --json                    Output the response as JSON
                """,
            _ => $"No help available for '{command}'."
        };
    }
}
