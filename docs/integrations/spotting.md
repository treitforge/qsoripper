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

## Prepare one contact

1. Open a new contact in the desktop app or TUI.
2. Press **Ctrl+O** to open the POTA and SOTA list.
3. Select a report with the arrow keys.
4. Check the UTC time, callsign, frequency, mode, and site.
5. If the matching park or summit applies, press **Space** to include it.
6. To tune a configured radio, press **F6**.
7. Press **Enter** in the list to fill the form.
8. Check the form against the contact you made.
9. Press **Ctrl+G** to correct the worked references if necessary.
10. Use the normal save command to log the contact.

The desktop app also has a **Spots** button and a **Tools** menu item.
The list stays in place while you select a report.
Press **F5** for a new snapshot.
If the selected report changed, select a report again.
Press **Esc** to return to the form.
Finish or clear a previous contact before you prepare another one.
Preparation and tuning never save a QSO.

A station can operate from a park and a summit at the same time.
The engine looks for one report from the other program within 120 seconds.
Both reports must be current and have the same callsign, frequency, and known mode.
Check the proposed site before you include it.
You can always enter both programs in **Worked site**, for example `US-0015,US-10000,W7O/CC-002`.
The active visit supplies your own references and its session ID when you save.
See [portable logging](activity-catalog.md#use-the-desktop-app-or-terminal) to start a visit.

An estimated mode has a question mark.
An unknown or unsupported mode leaves the current mode in the form.
Check the mode and reports before you save.
The form keeps your changes when new rig data arrives.
Automatic rig updates resume after you save or clear the contact.

The history check uses the complete callsign, including the portable suffix.
During a visit, a previous contact on the same band and mode in that visit indicates a possible duplicate.
Outside a visit, the check uses the same UTC date, band, mode, and worked site.
You can log the contact after either warning.

## Enable radio tuning

Tuning is off by default.
Use an engine that only trusted clients can access.
Configure rig control on the engine with the intended host and port.
Use a rigctld endpoint that permits frequency and mode changes.
A read-only CatHub endpoint can continue to supply rig data with tuning off.
To permit tuning, set these variables before you start the engine.

```powershell
$env:QSORIPPER_RIGCTLD_ENABLED = '1'
$env:QSORIPPER_SPOTTING_TUNE_ENABLED = '1'
```

Only **Tune radio** or **F6** in the spots window requests a change.
The engine checks that the radio reports receive and simplex operation.
It rejects a stale, changed, or unsupported frequency.
It sends no transmit command.
For an estimated, unknown, or unsupported mode, the engine changes only the frequency.
If a tune fails, check the radio before you continue.
The radio can change frequency before a reply or a mode command fails.
You can still prepare the form or log manually.

## Test without a network connection

Set the source enable flag and replace `_ENABLED` with `_FILE` for the JSON path.
For example, set `QSORIPPER_SPOTTING_POTA_FILE` to a local array of POTA reports.
Use current UTC timestamps.
The minimum interval for files is one second.
The engine never requests the network feed if the file fails.
Keep TCP cluster access off for this test.
