# Live POTA, SOTA, and DX spots

The engine reads spots for all its clients.
Each source is off by default.
The settings for [individual spot checks](activity-catalog.md) do not start a live feed.

## Enable a source

Set the environment variables on the engine host before you start the engine.
For example, use PowerShell to enable the two portable programs.

```powershell
$env:QSORIPPER_SPOTTING_POTA_ENABLED = '1'
$env:QSORIPPER_SPOTTING_SOTA_ENABLED = '1'
.\start-qsoripper.ps1 -Engine local-rust
```

Use `local-dotnet` for the .NET engine.
Restart the engine after a settings change.
Set only the sources you need.

| Setting | Source |
| --- | --- |
| `QSORIPPER_SPOTTING_POTA_ENABLED` | [POTA activators](https://api.pota.app/spot/activator) |
| `QSORIPPER_SPOTTING_SOTA_ENABLED` | [Latest 100 SOTAwatch reports](https://api2.sota.org.uk/api/spots/100/all/all) |
| `QSORIPPER_SPOTTING_DX_WEB_ENABLED` | [SpottedHam DX cluster reports](https://spottedham.com/ham-radio-spot-feed-api.php) |
| `QSORIPPER_SPOTTING_DX_CLUSTER_ENABLED` | The TCP cluster that you select |

Use `1` or `true` to enable a source.
You can omit the `QSORIPPER_` prefix.
The prefixed value has priority.
The engine also accepts `DXWATCH` as a settings alias for `DX_WEB`.
The HTTP fallback uses the SpottedHam public feed.
For each HTTP source, replace `_ENABLED` with `_POLL_INTERVAL_SECONDS` to set the interval.
The default is 60 seconds.
The range is 30 to 3,600 seconds.
Each request has a four-second timeout and a 4 MiB limit.

For a TCP cluster, also set `QSORIPPER_SPOTTING_DX_CLUSTER_ADDRESS` and `QSORIPPER_SPOTTING_DX_CLUSTER_CALLSIGN`.
Set `QSORIPPER_SPOTTING_DX_CLUSTER_PORT` if the port differs from 7300.
The engine sends your callsign in clear text to this server.
Use a cluster that accepts callsign login without a password.
The engine reads DX reports and never posts a spot.
After a disconnect, it retries after one second.
The retry interval doubles to a maximum of 60 seconds.

## Check the feed

Use the CLI for a snapshot or a continuous display.

```powershell
qsoripper-cli spots status
qsoripper-cli spots pota --band 20m --mode CW
qsoripper-cli spots sota --max-age 900 --json
qsoripper-cli spots dx --call 'JA*' --limit 30
qsoripper-cli spots all --follow --json
```

Age is in seconds.
Use Ctrl+C to stop continuous output.
Each JSON line in follow mode is a complete replacement snapshot.
Open **Live Spots** in DebugHost to view a source or all sources.
Select a callsign to inspect one message.
Select **Inspect snapshot** for the complete response.

A question mark after a mode identifies an estimate from the comment.
The engine recognizes CW, SSB, USB, LSB, FM, AM, FT8, FT4, RTTY, and PSK31 as separate words.
Conflicting words leave the mode unknown.
A single question mark indicates an unknown mode.
Check the mode before you log the contact.

Check the source status if no rows appear.
A failed source retains its last reports with a stale indication.
The engine also marks reports stale after 15 minutes.
Reports expire after one hour at the latest.
You can continue to log manually if a source fails.

## Test without a network connection

Set the source enable flag and replace `_ENABLED` with `_FILE` for the JSON path.
For example, set `QSORIPPER_SPOTTING_POTA_FILE` to a local array of POTA reports.
Use current UTC timestamps.
The minimum interval for files is one second.
The engine never requests the network feed if the file fails.
Keep TCP cluster access off for this test.
