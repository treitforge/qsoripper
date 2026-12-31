# ARRL Logbook of the World

QsoRipper can get LoTW confirmations and upload contacts through TrustedQSL (TQSL).
You can use either function independently.
A LoTW failure does not remove a local contact.

## Configuration

Set the options on the computer that runs the engine.
You can put nonsecret settings in the shared `config.toml` file.

```toml
[lotw]
username = "KC7AVA"
tqsl_path = "C:\\Program Files (x86)\\TrustedQSL\\tqsl.exe"
station_location = "Home"
timeout_seconds = 60
```

Environment variables take priority over the file settings.

| Function | Required settings |
|---|---|
| Download | `username` or `QSORIPPER_LOTW_USERNAME`, and `QSORIPPER_LOTW_PASSWORD` |
| Upload | The TQSL executable, a station location, and an active station profile |

For uploads, you can set `QSORIPPER_LOTW_TQSL_PATH` and `QSORIPPER_LOTW_STATION_LOCATION`.
Set `QSORIPPER_LOTW_TIMEOUT_SECONDS` to change the timeout.
The default is 60 seconds.

Keep passwords out of the file.
Use `QSORIPPER_LOTW_CERTIFICATE_PASSWORD` only if the certificate requires a passphrase.
TQSL accepts the passphrase through the `-p` argument.
Other users with access to process arguments can see it. [TQSL command line](https://lotw.arrl.org/lotw-help/cmdline/)

Use the default ARRL report address for your account.
The `QSORIPPER_LOTW_REPORT_URL` setting changes the destination of your login information.
The engine requires HTTPS except for local tests on the loopback interface.
It rejects redirects and addresses with credentials, a query, or a fragment.

## Get confirmations

Start the engine with the download settings.
Run this command in the repository directory.

```powershell
.\cli.ps1 -- lotw-sync --download
```

This command never starts TQSL.
The first download requests confirmations since January 1, 1970.
Later downloads use the last successful report time.
To check the full history again, run this command.

```powershell
.\cli.ps1 -- lotw-sync --download --full
```

QsoRipper checks the record count and the confirmation status before it updates the log.
It rejects a partial report or a record without a positive confirmation.
After a report error, the next download uses the previous time. [ARRL report fields](https://lotw.arrl.org/lotw-help/developer-query-qsos-qsls/)

A match requires the same station callsign, worked callsign, band, and mode.
Two specified submodes must agree.
The UTC start times can differ by up to 30 minutes.
The owner and operator callsigns cannot replace the station callsign.

One match sets the contact to `CONFIRMED`.
Multiple matches cause a conflict. No match increases the unmatched count.
QsoRipper keeps local notes, comments, and existing location data.
It can fill missing grid, country, state, county, DXCC, CQ zone, and ITU zone values.

## Upload contacts

1. Install TQSL on the engine computer.
2. Install your callsign certificate in TQSL.
3. Create the station location in TQSL.
4. Check the location and certificate against the active QsoRipper profile.
5. Check each contact that needs upload review.

```powershell
.\cli.ps1 -- upload-review-list
```

The engine checks the saved station against the active station.
It checks the callsign and known grid, DXCC, state, and county values.
It holds contacts with conflicting data and reports errors for them.
It cannot verify the contents of the TQSL location or certificate.

The command below sends **all eligible contacts** for the active station to TQSL.
Run it only when you are ready to upload.

```powershell
.\cli.ps1 -- lotw-sync --upload
```

Use both `--upload` and `--download` to upload first and then get confirmations.
Add `--json` to get the final result as JSON.
A failed phase returns a nonzero exit code. Check the counts for both phases.

| ADIF `LOTW_QSL_SENT` | Upload behavior |
|---|---|
| `N` or `I` | Exclude the contact. |
| `R`, `Q`, or no value | Permit upload if the contact is eligible. |
| `Y` | Skip a previous upload unless the contact data changed. |

An explicit false value exports as `N`. An absent flag stays absent.
This keeps the correction for [issue #14](https://github.com/treitforge/qsoripper/issues/14). [ADIF QSL status](https://adif.org/317/ADIF_317.htm)

A successful upload does not prove a confirmation.
A change to notes or comments alone does not cause another upload.
An exclusion added during an upload prevents future sends. It cannot cancel the current attempt.

## Recovery

If TQSL cannot start, check its path and the temporary folder.
If TQSL returns code `8`, check for duplicates and expired certificates.
TQSL processed no contacts in that attempt.
After you correct the cause, you can request another upload.

For a timeout, partial upload, or connection failure, check `upload-review-list`.
Compare each attempt with your LoTW account before you use `upload-review-resolve`.
Confirm a previous upload only when you find the contact in LoTW.
Allow a retry only when you know that LoTW did not receive the contact.
Leave uncertain attempts open for review.
