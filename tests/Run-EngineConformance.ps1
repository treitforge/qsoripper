#!/usr/bin/env pwsh
<#
.SYNOPSIS
    Runs a client-visible conformance scenario against both local engine implementations.

.DESCRIPTION
    Builds the .NET CLI if needed, starts the Rust and managed .NET engines one at a time
    through the standard launcher helper, drives the same CLI workflow against each engine,
    and verifies that the client-observable logbook behavior matches after swapping engines.

.PARAMETER IncludeTui
    Run the keyboard and ADIF tests with both engines and both storage backends.

.PARAMETER CliExecutable
    Use this published CLI executable for all commands.
#>

[CmdletBinding()]
param(
    [string]$OutputDirectory,
    [switch]$SkipBuild,
    [switch]$IncludeTui,
    [string]$CliExecutable,
    [switch]$EnforceOffline
)

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'
if ($EnforceOffline) { & (Join-Path $PSScriptRoot 'OfflineContainerEntry.ps1') -VerifyOnly }

$repoRoot = Split-Path -Parent $PSScriptRoot
$startScript = Join-Path $repoRoot 'start-qsoripper.ps1'
$stopScript = Join-Path $repoRoot 'stop-qsoripper.ps1'
$dotnetRoot = Join-Path (Join-Path $repoRoot 'src') 'dotnet'
$cliRoot = Join-Path $dotnetRoot 'QsoRipper.Cli'
$cliProject = Join-Path $cliRoot 'QsoRipper.Cli.csproj'
$guiTestProject = Join-Path $dotnetRoot 'QsoRipper.Gui.Tests/QsoRipper.Gui.Tests.csproj'
$guiTestDll = Join-Path $dotnetRoot 'QsoRipper.Gui.Tests/bin/Release/net10.0/QsoRipper.Gui.Tests.dll'
$cliDll = Join-Path (Join-Path (Join-Path $cliRoot 'bin') 'Release') 'net10.0'
$cliDll = Join-Path $cliDll 'QsoRipper.Cli.dll'
if ($CliExecutable) {
    $CliExecutable = (Resolve-Path -LiteralPath $CliExecutable).ProviderPath
}

if ([string]::IsNullOrWhiteSpace($OutputDirectory)) {
    $artifactsRoot = Join-Path $repoRoot 'artifacts'
    $OutputDirectory = Join-Path $artifactsRoot 'conformance'
}

$runId = [Guid]::NewGuid().ToString('N')
$runDirectory = Join-Path ([IO.Path]::GetFullPath($OutputDirectory)) $runId
$null = New-Item -ItemType Directory -Path $runDirectory -Force
$null = New-Item -ItemType File -Path (Join-Path $runDirectory '.merge-conformance-fixture')
$engineRuntimeDirectory = Join-Path $runDirectory 'engine'
$engineStatePath = Join-Path $engineRuntimeDirectory 'qsoripper-engine.json'
$null = New-Item -ItemType Directory -Path $engineRuntimeDirectory
# Stop the Rust engine's dotenv search at the test directory.
$null = New-Item -ItemType File -Path (Join-Path $engineRuntimeDirectory '.env')
$script:engineEndpoint = $null

$stationCallsign = 'K7TST'
$profileName = 'Conformance'
$grid = 'CN87'
$workedCallsign = 'W1AW'
$qsoComment = 'Engine conformance smoke'
$qsoNotes = 'Shared CLI scenario'
$updatedComment = 'Engine conformance updated'
$updatedGrid = 'FN31'
$qsoTime = '2026-04-15T12:00:00Z'

function Write-Step([string]$Message) {
    Write-Host "`n>> $Message" -ForegroundColor Cyan
}

function Stop-TestEngine {
    & $stopScript -RuntimeDirectory $engineRuntimeDirectory | Out-Null
    $script:engineEndpoint = $null
}

function Invoke-Cli {
    param(
        [string[]]$Arguments,
        [hashtable]$Environment = @{}
    )

    $startInfo = [System.Diagnostics.ProcessStartInfo]::new()
    $startInfo.FileName = if ($CliExecutable) { $CliExecutable } else { 'dotnet' }
    $startInfo.WorkingDirectory = $repoRoot
    $startInfo.RedirectStandardOutput = $true
    $startInfo.RedirectStandardError = $true
    $startInfo.UseShellExecute = $false
    if (-not $CliExecutable) { $startInfo.ArgumentList.Add($cliDll) }
    $startInfo.ArgumentList.Add('--endpoint')
    $startInfo.ArgumentList.Add($script:engineEndpoint)

    foreach ($name in @($startInfo.Environment.Keys | Where-Object { $_ -like 'QSORIPPER_*' })) {
        $null = $startInfo.Environment.Remove($name)
    }

    foreach ($argument in $Arguments) {
        $startInfo.ArgumentList.Add($argument)
    }

    foreach ($entry in $Environment.GetEnumerator()) {
        $startInfo.Environment[$entry.Key] = [string]$entry.Value
    }

    $process = [System.Diagnostics.Process]::Start($startInfo)
    if ($null -eq $process) {
        throw "Failed to start CLI process."
    }

    $stdout = $process.StandardOutput.ReadToEnd()
    $stderr = $process.StandardError.ReadToEnd()
    $process.WaitForExit()

    [pscustomobject]@{
        ExitCode = $process.ExitCode
        StdOut = $stdout
        StdErr = $stderr
    }
}

function Assert-ActivationCommands {
    param([string]$EngineProfile, [string]$Storage)

    function Invoke-VisitCommand([string[]]$Options) {
        $result = Invoke-Cli -Arguments (@('--engine', $EngineProfile, 'activation', '--json') + $Options)
        Assert-CommandSucceeded -Result $result -Description "$EngineProfile activation $($Options[0])"
        return ($result.StdOut | ConvertFrom-Json)
    }

    $sites = Invoke-VisitCommand @('search', 'pota', 'Acadia')
    if ($sites.locations[0].reference -cne 'US-0001') { throw 'Missing local catalog match.' }
    $start = @('start', 'pota', 'us-0001', 'US-0002', 'W7O/CC-002', '--operation-id', [Guid]::NewGuid().ToString('D'))
    $visit = Invoke-VisitCommand $start
    $id = $visit.sessionId
    if ($visit.stationSnapshot.activityLocation.grid -cne 'FN54VH' -or (Invoke-VisitCommand $start).sessionId -cne $id) {
        throw 'The start retry or snapshot did not match the original visit.'
    }
    $nearby = Invoke-Cli -Arguments @('spots', 'pota', '--call', 'K7HNT/P', '--band', '20m', '--json')
    Assert-CommandSucceeded -Result $nearby -Description "$EngineProfile spots during a visit"
    if (($nearby.StdOut | ConvertFrom-Json).spots[0].distanceKm -gt 0.01) {
        throw 'Spot distance did not use the active visit.'
    }
    $conflict = Invoke-Cli -Arguments @('--engine', $EngineProfile, 'activation', 'start', 'sota', 'W7O/CC-001')
    if ($conflict.ExitCode -ne 2) { throw 'A second activation must fail without replacing the first.' }
    $logged = Invoke-Cli -Arguments @('--engine', $EngineProfile, 'log', 'W1P2P/P', '20m', 'CW', '--pota-ref', 'US-0015,US-10000',
        '--sota-ref', 'W7O/CC-001', '--no-enrich')
    Assert-CommandSucceeded -Result $logged -Description 'CLI park-to-park contact'
    $active = Invoke-VisitCommand @('status')
    if ($active.session.sessionId -cne $id -or $active.qsoCount -ne 1) { throw 'Incorrect active count.' }
    $stopped = Invoke-VisitCommand @('stop')
    if ($stopped.status -cne 'ACTIVATION_STATUS_CLOSED') { throw 'The visit did not stop.' }
    $null = Invoke-VisitCommand @('resume', $id)
    $null = Invoke-VisitCommand @('stop', $id)
    $null = Invoke-VisitCommand @('start', 'sota', 'W7O/CC-001')
    $summit = Invoke-Cli -Arguments @('--engine', $EngineProfile, 'log', 'W1S2S/P', '40m', 'CW', '--sota-ref', 'W7O/CC-002', '--no-enrich')
    Assert-CommandSucceeded -Result $summit -Description 'CLI summit-to-summit contact'
    $closed = Invoke-VisitCommand @('stop')
    $sota = Invoke-VisitCommand @('show', $closed.sessionId)
    if ($sota.qsos.Count -ne 1 -or $sota.qsos[0].mySotaRef -cne 'W7O/CC-001' -or $sota.qsos[0].sotaRef -cne 'W7O/CC-002') {
        throw 'Wrong summit references.'
    }
    $page = Invoke-VisitCommand @('list', '--limit', '2')
    $show = Invoke-VisitCommand @('show', $id)
    if ($page.sessions.sessionId -cnotcontains $id -or $show.qsos.Count -ne 1 -or
        $show.qsos[0].mySotaRef -cne 'W7O/CC-002' -or $show.qsos[0].sotaRef -cne 'W7O/CC-001' -or
        ($show.qsos[0].myPotaRefs -join ',') -cne 'US-0001,US-0002' -or ($show.qsos[0].potaRefs -join ',') -cne 'US-0015,US-10000') {
        throw 'The CLI did not preserve both sets of park references.'
    }
    $localId = $show.qsos[0].localId
    $null = Invoke-VisitCommand @('detach', $localId, $id)
    $null = Invoke-VisitCommand @('assign', $localId, $id)
    $file = Join-Path $runDirectory "$EngineProfile-$Storage-visit.adi"
    $null = Invoke-VisitCommand @('export', $id, '--output', $file, '--format', 'adif')
    $adif = Get-Content -LiteralPath $file -Raw
    if ($adif -notmatch '<MY_POTA_REF:15>US-0001,US-0002' -or $adif -notmatch '<POTA_REF:16>US-0015,US-10000' -or
        $adif -notmatch '<MY_SOTA_REF:10>W7O/CC-002' -or
        $adif -notmatch '<SOTA_REF:10>W7O/CC-001' -or $adif -match 'W1S2S' -or $adif.Contains($id) -or
        [regex]::Matches($adif, '(?i)<eor>').Count -ne 1) {
        throw 'The CLI export must contain only the linked contact with all its references.'
    }
}

function Build-TerminalVisitTest {
    # Use one test binary for all storage and engine combinations.
    Push-Location (Join-Path $repoRoot 'src/rust')
    try {
        $results = & cargo test --no-run -p qsoripper-tui --message-format=json-render-diagnostics
        if ($LASTEXITCODE -ne 0) { throw 'The TUI test build failed.' }
        foreach ($line in $results) {
            $item = $line | ConvertFrom-Json
            if ($item.reason -eq 'compiler-artifact' -and $item.target.name -eq 'qsoripper-tui' -and
                $item.profile.test -and $item.executable) {
                return $item.executable
            }
        }
        throw 'Cargo did not report the TUI test binary.'
    } finally {
        Pop-Location
    }
}

function Assert-TerminalVisit {
    param([string]$ConfigPath, [string]$Storage)

    $info = [Diagnostics.ProcessStartInfo]::new($terminalTest)
    $info.UseShellExecute = $false
    $info.WorkingDirectory = $runDirectory
    $info.RedirectStandardOutput = $true
    $info.RedirectStandardError = $true
    foreach ($argument in @('portable::live::portable_visit', '--exact', '--ignored')) {
        $info.ArgumentList.Add($argument)
    }
    foreach ($name in @($info.Environment.Keys | Where-Object { $_ -like 'QSORIPPER_*' })) {
        $null = $info.Environment.Remove($name)
    }
    $info.Environment['QSORIPPER_TUI_TEST_ENDPOINT'] = $script:engineEndpoint
    $info.Environment['QSORIPPER_TUI_TEST_ROOT'] = $runDirectory
    $info.Environment['QSORIPPER_TUI_TEST_CONFIG'] = $ConfigPath
    $info.Environment['QSORIPPER_TUI_TEST_STORAGE'] = $Storage
    $process = [Diagnostics.Process]::Start($info)
    try {
        $output = $process.StandardOutput.ReadToEndAsync()
        $errors = $process.StandardError.ReadToEndAsync()
        $process.WaitForExit()
        $stdout = $output.GetAwaiter().GetResult()
        $stderr = $errors.GetAwaiter().GetResult()
        if ($process.ExitCode -ne 0 -or $stdout -notmatch 'test result: ok\. 1 passed') {
            throw "Terminal conformance failed or did not run.`n$stdout`n$stderr"
        }
    } finally {
        $process.Dispose()
    }
}

function Assert-WorkedActivityLocation {
    param([string]$EngineProfile)

    $prefix = @('--engine', $EngineProfile)
    $logged = Invoke-Cli -Arguments ($prefix + @('log', 'W1TST/P', '20m', 'CW', '--worked-site', 'us-0001', '--no-enrich'))
    Assert-CommandSucceeded -Result $logged -Description "$EngineProfile log at a worked park"
    if ($logged.StdOut -notmatch 'QSO logged:\s+(?<id>[^\r\n]+)') {
        throw "No local ID for the worked park."
    }
    $id = $Matches.id.Trim()
    $saved = Invoke-Cli -Arguments ($prefix + @('get', $id, '--json'))
    Assert-CommandSucceeded -Result $saved -Description "$EngineProfile read worked park"
    $row = ($saved.StdOut | ConvertFrom-Json).qso
    if ($row.workedGrid -cne 'FN54VH' -or $row.potaRefs[0] -cne 'US-0001' -or
        (Get-ObjectPropertyValue -Object $row -Name 'myPotaRefs')) {
        throw "The worked park must set only the remote grid and reference."
    }

    $logged = Invoke-Cli -Arguments ($prefix + @('log', 'W1TST/8', '40m', 'CW', '--no-enrich'))
    Assert-CommandSucceeded -Result $logged -Description "$EngineProfile log without a site"
    if ($logged.StdOut -notmatch 'QSO logged:\s+(?<id>[^\r\n]+)') {
        throw "No local ID for the portable contact."
    }
    $id = $Matches.id.Trim()
    $edited = Invoke-Cli -Arguments ($prefix + @('update', $id, '--worked-site', 'w7o/cc-001'))
    Assert-CommandSucceeded -Result $edited -Description "$EngineProfile select a worked summit"
    $saved = Invoke-Cli -Arguments ($prefix + @('get', $id, '--json'))
    Assert-CommandSucceeded -Result $saved -Description "$EngineProfile read worked summit"
    $row = ($saved.StdOut | ConvertFrom-Json).qso
    if ($row.workedGrid -cne 'CN84FM' -or $row.sotaRef -cne 'W7O/CC-001' -or
        (Get-ObjectPropertyValue -Object $row -Name 'mySotaRef')) {
        throw "The worked summit must set only the remote grid and reference."
    }
}

function Assert-ProtectedMergeConformance {
    param(
        [string]$ConfigPath,
        [string]$Storage,
        [ValidateSet('merge', 'once', 'reconciliation', 'activity', 'activation', 'spots', 'hunter')][string]$TestKind = 'merge',
        [string]$Phase = '',
        [string]$StatePath = ''
    )

    $startInfo = [System.Diagnostics.ProcessStartInfo]::new()
    $startInfo.FileName = 'dotnet'
    $startInfo.WorkingDirectory = $repoRoot
    $startInfo.RedirectStandardOutput = $true
    $startInfo.RedirectStandardError = $true
    $startInfo.UseShellExecute = $false
    $testFilter = switch ($TestKind) {
        'once' { 'FullyQualifiedName~IsolatedIdempotencyConformanceTests' }
        'reconciliation' { 'FullyQualifiedName~IsolatedReconciliationConformanceTests' }
        'activity' { 'FullyQualifiedName~IsolatedActivityConformanceTests.OfflineSitesAndStationHistorySurviveEngineSwitch' }
        'activation' { 'FullyQualifiedName~IsolatedActivityConformanceTests.ActivationSessionsSurviveEngineSwitch' }
        'spots' { 'FullyQualifiedName~IsolatedActivityConformanceTests.LiveSpotsReplaceFailedFeeds' }
        'hunter' { 'FullyQualifiedName~IsolatedActivityConformanceTests.HunterAndChaserUseLocalFeedsWithoutAnActivation' }
        default { 'FullyQualifiedName~IsolatedMergeConformanceTests' }
    }
    foreach ($argument in @('vstest', $guiTestDll, "--TestCaseFilter:$testFilter")) {
        $startInfo.ArgumentList.Add($argument)
    }
    foreach ($name in @($startInfo.Environment.Keys | Where-Object { $_ -like 'QSORIPPER_*' })) {
        $null = $startInfo.Environment.Remove($name)
    }
    $startInfo.Environment['QSORIPPER_MERGE_TEST_ENDPOINT'] = $script:engineEndpoint
    $startInfo.Environment['QSORIPPER_MERGE_TEST_ROOT'] = $runDirectory
    $startInfo.Environment['QSORIPPER_MERGE_TEST_CONFIG'] = $ConfigPath
    $startInfo.Environment['QSORIPPER_MERGE_TEST_STORAGE'] = $Storage
    if ($TestKind -eq 'hunter') {
        $startInfo.Environment['QSORIPPER_TEST_OFFLINE_SPOTS'] = '1'
    }
    if (-not [string]::IsNullOrEmpty($Phase)) {
        $startInfo.Environment['QSORIPPER_ONCE_TEST_PHASE'] = $Phase
        $startInfo.Environment['QSORIPPER_ONCE_TEST_STATE'] = $StatePath
    }
    $process = [Diagnostics.Process]::Start($startInfo)
    if ($null -eq $process) { throw 'Failed to start merge conformance test.' }
    $stdoutTask = $process.StandardOutput.ReadToEndAsync()
    $stderrTask = $process.StandardError.ReadToEndAsync()
    $process.WaitForExit()
    $stdout = $stdoutTask.GetAwaiter().GetResult()
    $stderr = $stderrTask.GetAwaiter().GetResult()
    if ($process.ExitCode -ne 0 -or $stdout -notmatch 'Passed!\s+-\s+Failed:\s+0,\s+Passed:\s+1,\s+Skipped:\s+0') {
        throw "$TestKind conformance failed or did not run.`nSTDOUT:`n$stdout`nSTDERR:`n$stderr"
    }
}

function Assert-CommandSucceeded {
    param(
        [pscustomobject]$Result,
        [string]$Description
    )

    if ($Result.ExitCode -ne 0) {
        throw "$Description failed with exit code $($Result.ExitCode).`nSTDOUT:`n$($Result.StdOut)`nSTDERR:`n$($Result.StdErr)"
    }
}

function Get-StartedEngineState {
    if (-not (Test-Path -LiteralPath $engineStatePath)) {
        throw "Engine state file was not created at $engineStatePath."
    }

    return Get-Content -LiteralPath $engineStatePath -Raw | ConvertFrom-Json
}

function Assert-TestEngineConfig([string]$ExpectedPath, [string]$ReportedPath) {
    $pathComparison = if ($IsWindows) { [StringComparison]::OrdinalIgnoreCase } else { [StringComparison]::Ordinal }
    if ([string]::IsNullOrWhiteSpace($ReportedPath) -or
        -not [string]::Equals([IO.Path]::GetFullPath($ExpectedPath), [IO.Path]::GetFullPath($ReportedPath), $pathComparison)) {
        throw 'The responding engine does not use the conformance config. Stopping before any test writes.'
    }
}

function Get-ObjectPropertyValue {
    param(
        $Object,
        [string]$Name,
        [object]$DefaultValue = ''
    )

    if ($null -eq $Object) {
        return $DefaultValue
    }

    $property = $Object.PSObject.Properties[$Name]
    if ($null -eq $property) {
        return $DefaultValue
    }

    return $property.Value
}

function ConvertFrom-JsonArray([string]$Json) {
    if ([string]::IsNullOrWhiteSpace($Json)) {
        return @()
    }

    return @($Json | ConvertFrom-Json)
}

function Get-RstDisplay($Rst) {
    if ($null -eq $Rst) {
        return $null
    }

    $raw = Get-ObjectPropertyValue -Object $Rst -Name 'raw' -DefaultValue $null
    if ($null -ne $raw) {
        return [string]$raw
    }

    $readability = [string](Get-ObjectPropertyValue -Object $Rst -Name 'readability')
    $strength = [string](Get-ObjectPropertyValue -Object $Rst -Name 'strength')
    $tone = [string](Get-ObjectPropertyValue -Object $Rst -Name 'tone')
    return "$readability$strength$tone"
}

function Normalize-QsoRecord($Qso) {
    $stationSnapshot = Get-ObjectPropertyValue -Object $Qso -Name 'stationSnapshot' -DefaultValue $null
    $rstSent = Get-ObjectPropertyValue -Object $Qso -Name 'rstSent' -DefaultValue $null
    $rstReceived = Get-ObjectPropertyValue -Object $Qso -Name 'rstReceived' -DefaultValue $null

    [ordered]@{
        workedCallsign = [string](Get-ObjectPropertyValue -Object $Qso -Name 'workedCallsign')
        stationCallsign = [string](Get-ObjectPropertyValue -Object $Qso -Name 'stationCallsign')
        band = [string](Get-ObjectPropertyValue -Object $Qso -Name 'band')
        mode = [string](Get-ObjectPropertyValue -Object $Qso -Name 'mode')
        utcTimestamp = [string](Get-ObjectPropertyValue -Object $Qso -Name 'utcTimestamp')
        comment = [string](Get-ObjectPropertyValue -Object $Qso -Name 'comment')
        notes = [string](Get-ObjectPropertyValue -Object $Qso -Name 'notes')
        rstSent = [string](Get-RstDisplay $rstSent)
        rstReceived = [string](Get-RstDisplay $rstReceived)
        stationSnapshotCallsign = [string](Get-ObjectPropertyValue -Object $stationSnapshot -Name 'stationCallsign')
        stationSnapshotGrid = [string](Get-ObjectPropertyValue -Object $stationSnapshot -Name 'grid')
    }
}

function Parse-AdifRecords {
    param([string]$Text)

    $records = [System.Collections.Generic.List[object]]::new()
    $current = [ordered]@{}
    $index = 0

    while ($index -lt $Text.Length) {
        $tagStart = $Text.IndexOf('<', $index)
        if ($tagStart -lt 0) {
            break
        }

        $tagEnd = $Text.IndexOf('>', $tagStart)
        if ($tagEnd -lt 0) {
            break
        }

        $header = $Text.Substring($tagStart + 1, $tagEnd - $tagStart - 1)
        $index = $tagEnd + 1

        if ($header -match '^(?i)eoh$') {
            continue
        }

        if ($header -match '^(?i)eor$') {
            if ($current.Count -gt 0) {
                $records.Add([pscustomobject]$current)
                $current = [ordered]@{}
            }

            continue
        }

        if ($header -notmatch '^(?<name>[^:>]+):(?<length>\d+)(:(?<type>[^:>]+))?$') {
            continue
        }

        $fieldLength = [int]$Matches.length
        if ($index + $fieldLength -gt $Text.Length) {
            throw "ADIF field '$($Matches.name)' length exceeded remaining export payload."
        }

        $fieldName = $Matches.name.ToUpperInvariant()
        $fieldValue = $Text.Substring($index, $fieldLength)
        $index += $fieldLength
        $current[$fieldName] = $fieldValue
    }

    if ($current.Count -gt 0) {
        $records.Add([pscustomobject]$current)
    }

    return @($records)
}

function Normalize-AdifRecord($Record) {
    [ordered]@{
        workedCallsign = [string](Get-ObjectPropertyValue -Object $Record -Name 'CALL')
        stationCallsign = [string](Get-ObjectPropertyValue -Object $Record -Name 'STATION_CALLSIGN')
        band = [string](Get-ObjectPropertyValue -Object $Record -Name 'BAND')
        mode = [string](Get-ObjectPropertyValue -Object $Record -Name 'MODE')
        qsoDate = [string](Get-ObjectPropertyValue -Object $Record -Name 'QSO_DATE')
        timeOn = [string](Get-ObjectPropertyValue -Object $Record -Name 'TIME_ON')
        comment = [string](Get-ObjectPropertyValue -Object $Record -Name 'COMMENT')
        notes = [string](Get-ObjectPropertyValue -Object $Record -Name 'NOTES')
        rstSent = [string](Get-ObjectPropertyValue -Object $Record -Name 'RST_SENT')
        rstReceived = [string](Get-ObjectPropertyValue -Object $Record -Name 'RST_RCVD')
    }
}

function Write-SpotFixtures {
    param([switch]$OfflineChecks)
    $time = [DateTime]::UtcNow.AddMinutes(-2).ToString('yyyy-MM-ddTHH:mm:ssZ', [Globalization.CultureInfo]::InvariantCulture)
    $pota = @(
        @{ activator='K7HNT/P'; spotTime=$time; frequency='14062.5'; comments='CQ CW'; spotter='W1TST'; reference='US-0015'; otherReferences='US-10000'; latitude=44.31; longitude=-68.2034 }
        @{ activator='K7HNT/P'; spotTime=$time; frequency='7060'; mode='SSB'; reference='US-0015' }
        @{ activator='W1UNK'; spotTime=$time; frequency='14250'; reference='US-0002' }
    )
    $sota = @(
        @{ activatorCallsign='W7SUM/P'; summitCode='W7O/CC-001'; summitName='Mount Hood'; frequency='14.0625'; mode='CW'; timeStamp=$time }
        @{ activatorCallsign='K7HNT/P'; summitCode='W7O/CC-002'; frequency='14.0625'; mode='CW'; timeStamp=$time }
    )
    $dx = @{ ok=$true; spots=@(@{callsign='JA1TST'; source='cluster'; frequency_mhz=21.0225; spotted_utc=$time; comment='CW'}) }
    foreach ($entry in (@{POTA=$pota; SOTA=$sota; DX_WEB=$dx}).GetEnumerator()) {
        $file = Join-Path $engineRuntimeDirectory "$($entry.Key).json"
        ConvertTo-Json -InputObject $entry.Value -Depth 6 -Compress | Set-Content -LiteralPath $file -Encoding utf8NoBOM
    }
    # The on-demand checks have a separate source. A failure must leave the live feeds and saved contacts intact.
    $checks = @{
        POTA = @{ activator='IW9FFI'; spotTime=$time; frequency='14250.0'; mode='SSB'; reference='IT-1128' }
        SOTA = @{ activatorCallsign='K1TST/P'; timeStamp=$time; frequency='14.250'; mode='SSB'; summitCode='W7O/CC-002' }
    }
    foreach ($entry in $checks.GetEnumerator()) {
        $file = Join-Path $engineRuntimeDirectory "$($entry.Key)-check.json"
        $json = if ($OfflineChecks) { '{' } else { ConvertTo-Json -InputObject @($entry.Value) -Compress }
        Set-Content -LiteralPath $file -Value $json -Encoding utf8NoBOM
    }
}

function Start-TestEngine {
    param(
        [string]$EngineProfile,
        [string]$ConfigPath,
        [string]$Storage,
        [string]$SqlitePath,
        [switch]$OfflineCatalog
    )

    $listener = [System.Net.Sockets.TcpListener]::new([System.Net.IPAddress]::Loopback, 0)
    try {
        $listener.Start()
        $listenAddress = $listener.LocalEndpoint.ToString()
    }
    finally {
        $listener.Stop()
    }

    $sourceDirectory = if ($OfflineCatalog) { Join-Path $runDirectory 'offline' } else { Join-Path $PSScriptRoot 'fixtures' }
    Write-SpotFixtures -OfflineChecks:$OfflineCatalog
    $parameters = @{
        Engine = $EngineProfile
        IsolatedSpotDirectory = $engineRuntimeDirectory
        PotaCatalogFile = Join-Path $sourceDirectory 'activity_pota.csv'
        SotaCatalogFile = Join-Path $sourceDirectory 'activity_sota.csv'
        ConfigPath = $ConfigPath
        ListenAddress = $listenAddress
        RuntimeDirectory = $engineRuntimeDirectory
        Isolated = $true
    }

    if (-not [string]::IsNullOrWhiteSpace($Storage)) {
        $parameters.Storage = $Storage
    }

    if (-not [string]::IsNullOrWhiteSpace($SqlitePath)) {
        $parameters.PersistenceLocation = $SqlitePath
    }

    if ($SkipBuild) {
        $parameters.SkipBuild = $true
    }

    & $startScript @parameters | Out-Host
    if ($LASTEXITCODE -ne 0) {
        throw "Failed to start engine profile '$EngineProfile'."
    }

    $state = Get-StartedEngineState
    $script:engineEndpoint = "http://$($state.listenAddress)"
    $statusResult = Invoke-Cli -Arguments @('--engine', $EngineProfile, 'setup', '--status', '--json')
    # Setup status returns exit code 1 for an engine that needs setup.
    $response = $statusResult.StdOut | ConvertFrom-Json -ErrorAction SilentlyContinue
    $status = Get-ObjectPropertyValue -Object $response -Name 'status' -DefaultValue $null
    Assert-TestEngineConfig -ExpectedPath $ConfigPath -ReportedPath (Get-ObjectPropertyValue -Object $status -Name 'configPath')

    $runtimeResult = Invoke-Cli -Arguments @('--engine', $EngineProfile, 'config', '--json')
    if ($runtimeResult.ExitCode -ne 0) {
        throw 'Could not verify conformance storage. Stopping before any test writes.'
    }
    $runtime = $runtimeResult.StdOut | ConvertFrom-Json
    $expectedStorage = if ($Storage -eq 'memory') { 'memory' } else { 'sqlite' }
    if ($runtime.activeStorageBackend -ne $expectedStorage) {
        throw 'The engine does not use the expected conformance storage backend. Stopping before any test writes.'
    }
    if ($expectedStorage -eq 'sqlite') {
        $reportedDatabase = [IO.Path]::GetFullPath($runtime.persistenceLocation)
        $relativePath = [IO.Path]::GetRelativePath((Split-Path -Parent $ConfigPath), $reportedDatabase)
        if ([IO.Path]::IsPathRooted($relativePath) -or $relativePath -eq '..' -or
            $relativePath.StartsWith("..$([IO.Path]::DirectorySeparatorChar)")) {
            throw 'The engine database is outside the conformance directory. Stopping before any test writes.'
        }
    }
    return $state
}

function Invoke-ConformanceScenario {
    param(
        [string]$EngineProfile,
        [string]$ConfigPath,
        [string]$PersistencePath,
        [string]$Storage
    )

    Write-Step "Starting $EngineProfile engine"
    $engineState = Start-TestEngine -EngineProfile $EngineProfile -ConfigPath $ConfigPath -Storage $Storage -SqlitePath $PersistencePath

    $environment = @{
        QSORIPPER_STATION_CALLSIGN = $stationCallsign
        QSORIPPER_OPERATOR_CALLSIGN = $stationCallsign
        QSORIPPER_PROFILE_NAME = $profileName
        QSORIPPER_GRID = $grid
    }

    if ($Storage -ne 'memory') {
        $environment.QSORIPPER_LOG_FILE = $PersistencePath
    }

    Write-Step "Running CLI setup against $EngineProfile"
    $setupFromEnv = Invoke-Cli -Arguments @('--engine', $EngineProfile, 'setup', '--from-env') -Environment $environment
    Assert-CommandSucceeded -Result $setupFromEnv -Description "$EngineProfile setup --from-env"

    $setupStatus = Invoke-Cli -Arguments @('--engine', $EngineProfile, 'setup', '--status', '--json')
    Assert-CommandSucceeded -Result $setupStatus -Description "$EngineProfile setup --status --json"
    $setupStatusJson = $setupStatus.StdOut | ConvertFrom-Json

    if (-not $setupStatusJson.status.setupComplete) {
        throw "$EngineProfile setup did not complete successfully."
    }

    if ($setupStatusJson.status.stationProfile.stationCallsign -ne $stationCallsign) {
        throw "$EngineProfile station profile was not persisted correctly."
    }

    Write-Step "Running CLI status against $EngineProfile"
    $statusText = Invoke-Cli -Arguments @('--engine', $EngineProfile, 'status')
    Assert-CommandSucceeded -Result $statusText -Description "$EngineProfile status"

    $expectedEngineId = [string](Get-ObjectPropertyValue -Object $engineState -Name 'engineId')
    if ([string]::IsNullOrWhiteSpace($expectedEngineId)) {
        throw "$EngineProfile launcher state did not include an engine id."
    }
    if ($statusText.StdOut -notmatch [regex]::Escape("($expectedEngineId)")) {
        throw "$EngineProfile status output did not advertise engine id '$expectedEngineId'.`n$($statusText.StdOut)"
    }

    Write-Step "Running CW null-backend workflow against $EngineProfile"
    $cwStatusResult = Invoke-Cli -Arguments @('--engine', $EngineProfile, 'cw', 'status', '--json')
    Assert-CommandSucceeded -Result $cwStatusResult -Description "$EngineProfile cw status --json"
    $cwStatus = $cwStatusResult.StdOut | ConvertFrom-Json
    if ($cwStatus.backend -ne 'null' -or -not $cwStatus.available -or $cwStatus.transmitEnabled) {
        throw "$EngineProfile did not report the safe default CW status.`n$($cwStatusResult.StdOut)"
    }
    if ($cwStatus.speedWpm -ne 29 -or $cwStatus.maxTxMs -ne 45000) {
        throw "$EngineProfile did not load the shared CW TOML settings.`n$($cwStatusResult.StdOut)"
    }

    $cwListResult = Invoke-Cli -Arguments @('--engine', $EngineProfile, 'cw', 'list', '--json')
    Assert-CommandSucceeded -Result $cwListResult -Description "$EngineProfile cw list --json"
    $cwMacros = @(ConvertFrom-JsonArray $cwListResult.StdOut)
    if ($cwMacros.Count -ne 4 -or 'cq' -notin $cwMacros.name) {
        throw "$EngineProfile did not expose the shared built-in CW macros.`n$($cwListResult.StdOut)"
    }

    $cwSpeedResult = Invoke-Cli -Arguments @('--engine', $EngineProfile, 'cw', 'speed', '32', '--json')
    Assert-CommandSucceeded -Result $cwSpeedResult -Description "$EngineProfile cw speed 32 --json"
    $cwSpeed = $cwSpeedResult.StdOut | ConvertFrom-Json
    if ($cwSpeed.speedWpm -ne 32) {
        throw "$EngineProfile did not retain CW speed 32.`n$($cwSpeedResult.StdOut)"
    }

    $cwSendResult = Invoke-Cli -Arguments @('--engine', $EngineProfile, 'cw', 'send', 'CQ {MYCALL}', '--json')
    Assert-CommandSucceeded -Result $cwSendResult -Description "$EngineProfile cw send --json"
    $cwSend = $cwSendResult.StdOut | ConvertFrom-Json
    if ($cwSend.state -ne 'Accepted' -or $cwSend.expandedText -ne "CQ $stationCallsign") {
        throw "$EngineProfile CW expansion or null dispatch did not match the contract.`n$($cwSendResult.StdOut)"
    }

    Write-Step "Logging QSO through CLI against $EngineProfile"
    $logResult = Invoke-Cli -Arguments @(
        '--engine', $EngineProfile,
        'log',
        $workedCallsign,
        '20m',
        'CW',
        '--at', $qsoTime,
        '--comment', $qsoComment,
        '--notes', $qsoNotes,
        '--no-enrich'
    )
    Assert-CommandSucceeded -Result $logResult -Description "$EngineProfile log"

    if ($logResult.StdOut -notmatch 'QSO logged:\s+(?<localId>[^\r\n]+)') {
        throw "Unable to parse local id from $EngineProfile log output.`n$($logResult.StdOut)"
    }

    $localId = $Matches.localId.Trim()

    $statusJsonResult = Invoke-Cli -Arguments @('--engine', $EngineProfile, 'status', '--json')
    Assert-CommandSucceeded -Result $statusJsonResult -Description "$EngineProfile status --json"
    $statusJson = $statusJsonResult.StdOut | ConvertFrom-Json

    $listResult = Invoke-Cli -Arguments @('--engine', $EngineProfile, 'list', '--json', '--limit', '5')
    Assert-CommandSucceeded -Result $listResult -Description "$EngineProfile list --json"
    $listJson = @(ConvertFrom-JsonArray $listResult.StdOut)

    if ($listJson.Count -ne 1) {
        throw "$EngineProfile expected exactly one QSO in list output but saw $($listJson.Count)."
    }

    $getResult = Invoke-Cli -Arguments @('--engine', $EngineProfile, 'get', $localId, '--json')
    Assert-CommandSucceeded -Result $getResult -Description "$EngineProfile get --json"
    $initialGetJson = $getResult.StdOut | ConvertFrom-Json

    if ([string](Get-ObjectPropertyValue -Object $initialGetJson.qso -Name 'localId') -ne $localId) {
        throw "$EngineProfile GetQso did not return the generated local id."
    }

    Write-Step "Checking inclusive and station/worked callsign filters against $EngineProfile ($Storage)"
    $boundaryListResult = Invoke-Cli -Arguments @(
        '--engine', $EngineProfile,
        'list', '--json',
        '--after', $qsoTime,
        '--before', $qsoTime,
        '--limit', '5'
    )
    Assert-CommandSucceeded -Result $boundaryListResult -Description "$EngineProfile inclusive boundary list"
    if (@(ConvertFrom-JsonArray $boundaryListResult.StdOut).Count -ne 1) {
        throw "$EngineProfile $Storage did not include a QSO exactly on both time boundaries."
    }

    foreach ($callsignFilter in @($stationCallsign.ToLowerInvariant(), $workedCallsign.ToLowerInvariant())) {
        $callsignListResult = Invoke-Cli -Arguments @(
            '--engine', $EngineProfile,
            'list', '--json',
            '--callsign', $callsignFilter,
            '--limit', '5'
        )
        Assert-CommandSucceeded -Result $callsignListResult -Description "$EngineProfile callsign filter $callsignFilter"
        if (@(ConvertFrom-JsonArray $callsignListResult.StdOut).Count -ne 1) {
            throw "$EngineProfile $Storage did not match callsign filter '$callsignFilter' against station or worked callsign."
        }
    }

    Write-Step "Updating QSO through CLI against $EngineProfile ($Storage)"
    $updateResult = Invoke-Cli -Arguments @(
        '--engine', $EngineProfile,
        'update', $localId,
        '--comment', $updatedComment,
        '--grid', $updatedGrid
    )
    Assert-CommandSucceeded -Result $updateResult -Description "$EngineProfile update"

    $getUpdatedResult = Invoke-Cli -Arguments @('--engine', $EngineProfile, 'get', $localId, '--json')
    Assert-CommandSucceeded -Result $getUpdatedResult -Description "$EngineProfile get after update --json"
    $getJson = $getUpdatedResult.StdOut | ConvertFrom-Json
    if ($getJson.qso.comment -ne $updatedComment -or $getJson.qso.workedGrid -ne $updatedGrid) {
        throw "$EngineProfile did not persist the requested full-record update."
    }
    if ($getJson.qso.notes -ne $qsoNotes -or $getJson.qso.stationCallsign -ne $stationCallsign) {
        throw "$EngineProfile update did not preserve round-tripped caller data and engine-owned station data."
    }

    $listUpdatedResult = Invoke-Cli -Arguments @('--engine', $EngineProfile, 'list', '--json', '--limit', '5')
    Assert-CommandSucceeded -Result $listUpdatedResult -Description "$EngineProfile list after update --json"
    $listUpdatedJson = @(ConvertFrom-JsonArray $listUpdatedResult.StdOut)
    if ($listUpdatedJson.Count -ne 1 -or $listUpdatedJson[0].comment -ne $updatedComment) {
        throw "$EngineProfile list did not reflect the updated record."
    }

    $exportPath = Join-Path $runDirectory "$EngineProfile-$Storage-export.adi"
    $exportResult = Invoke-Cli -Arguments @('--engine', $EngineProfile, 'export', '--file', $exportPath)
    Assert-CommandSucceeded -Result $exportResult -Description "$EngineProfile export"
    $exportText = Get-Content -LiteralPath $exportPath -Raw
    $exportRecords = @(Parse-AdifRecords -Text $exportText)

    if ($exportText -notmatch '<CALL:4>W1AW') {
        throw "$EngineProfile export output did not contain the logged callsign."
    }

    if ($exportRecords.Count -ne 1) {
        throw "$EngineProfile export expected exactly one ADIF record but saw $($exportRecords.Count)."
    }

    $deleteResult = Invoke-Cli -Arguments @('--engine', $EngineProfile, 'delete', $localId)
    Assert-CommandSucceeded -Result $deleteResult -Description "$EngineProfile delete"

    $listAfterDeleteResult = Invoke-Cli -Arguments @('--engine', $EngineProfile, 'list', '--json', '--limit', '5')
    Assert-CommandSucceeded -Result $listAfterDeleteResult -Description "$EngineProfile list after delete --json"
    $listAfterDeleteJson = @(ConvertFrom-JsonArray $listAfterDeleteResult.StdOut)
    if ($listAfterDeleteJson.Count -ne 0) {
        throw "$EngineProfile expected zero QSOs after delete but saw $($listAfterDeleteJson.Count)."
    }

    $getAfterDeleteResult = Invoke-Cli -Arguments @('--engine', $EngineProfile, 'get', $localId, '--json')
    Assert-CommandSucceeded -Result $getAfterDeleteResult -Description "$EngineProfile get after delete --json"
    $getAfterDeleteJson = $getAfterDeleteResult.StdOut | ConvertFrom-Json
    $deletedAt = Get-ObjectPropertyValue -Object $getAfterDeleteJson.qso -Name 'deletedAt' -DefaultValue $null
    if ($null -eq $deletedAt -or [string]::IsNullOrWhiteSpace([string]$deletedAt)) {
        throw "$EngineProfile get after delete did not return a soft-deleted QSO for local id '$localId'."
    }

    Write-Step "Restoring, deleting, and purging QSO against $EngineProfile ($Storage)"
    $restoreResult = Invoke-Cli -Arguments @('--engine', $EngineProfile, 'restore', $localId)
    Assert-CommandSucceeded -Result $restoreResult -Description "$EngineProfile restore"

    $listAfterRestoreResult = Invoke-Cli -Arguments @('--engine', $EngineProfile, 'list', '--json', '--limit', '5')
    Assert-CommandSucceeded -Result $listAfterRestoreResult -Description "$EngineProfile list after restore --json"
    if (@(ConvertFrom-JsonArray $listAfterRestoreResult.StdOut).Count -ne 1) {
        throw "$EngineProfile restore did not return the QSO to the active list."
    }

    $deleteAgainResult = Invoke-Cli -Arguments @('--engine', $EngineProfile, 'delete', $localId)
    Assert-CommandSucceeded -Result $deleteAgainResult -Description "$EngineProfile second delete"
    $purgeResult = Invoke-Cli -Arguments @('--engine', $EngineProfile, 'purge', '--ids', $localId, '--confirm')
    Assert-CommandSucceeded -Result $purgeResult -Description "$EngineProfile purge"
    if ($purgeResult.StdOut -notmatch 'Purged 1 QSOs') {
        throw "$EngineProfile purge did not permanently remove exactly one soft-deleted QSO.`n$($purgeResult.StdOut)"
    }

    $getAfterPurgeResult = Invoke-Cli -Arguments @('--engine', $EngineProfile, 'get', $localId, '--json')
    if ($getAfterPurgeResult.ExitCode -eq 0) {
        throw "$EngineProfile GetQso unexpectedly found a permanently purged QSO."
    }

    Write-Step "Re-importing exported ADIF against $EngineProfile ($Storage)"
    $importResult = Invoke-Cli -Arguments @('--engine', $EngineProfile, 'import', $exportPath)
    Assert-CommandSucceeded -Result $importResult -Description "$EngineProfile import"
    if ($importResult.StdOut -notmatch 'Imported:\s+1') {
        throw "$EngineProfile import did not create exactly one QSO.`n$($importResult.StdOut)"
    }

    $listAfterImportResult = Invoke-Cli -Arguments @('--engine', $EngineProfile, 'list', '--json', '--limit', '5')
    Assert-CommandSucceeded -Result $listAfterImportResult -Description "$EngineProfile list after import --json"
    $listAfterImportJson = @(ConvertFrom-JsonArray $listAfterImportResult.StdOut)
    if ($listAfterImportJson.Count -ne 1) {
        throw "$EngineProfile expected exactly one active QSO after ADIF import but saw $($listAfterImportJson.Count)."
    }

    Write-Step "Checking protected merge against $EngineProfile ($Storage)"
    Assert-ProtectedMergeConformance -ConfigPath $ConfigPath -Storage $Storage
    Write-Step "Checking idempotent saves against $EngineProfile ($Storage)"
    Assert-ProtectedMergeConformance -ConfigPath $ConfigPath -Storage $Storage -TestKind 'once'
    Write-Step "Checking offline activity locations against $EngineProfile ($Storage)"
    Assert-ProtectedMergeConformance -ConfigPath $ConfigPath -Storage $Storage -TestKind 'activity'
    Assert-WorkedActivityLocation -EngineProfile $EngineProfile
    Write-Step "Checking spot filters, streaming and recovery against $EngineProfile ($Storage)"
    Assert-ProtectedMergeConformance -ConfigPath $ConfigPath -Storage $Storage -TestKind 'spots'
    $spots = Invoke-Cli -Arguments @('spots', 'pota', '--call', 'K7*', '--band', '20m', '--json')
    Assert-CommandSucceeded -Result $spots -Description "$EngineProfile spots pota"
    $parkRows = ($spots.StdOut | ConvertFrom-Json).spots
    if ($parkRows.Count -ne 1 -or $parkRows[0].frequencyHz -ne 14062500 -or $parkRows[0].references.Count -ne 2) {
        throw 'The CLI did not retain the exact frequency and both worked parks.'
    }
    Write-Step "Checking activation sessions against $EngineProfile ($Storage)"
    Assert-ProtectedMergeConformance -ConfigPath $ConfigPath -Storage $Storage -TestKind 'activation'
    Write-Step "Checking CLI activation logging and export against $EngineProfile ($Storage)"
    Assert-ActivationCommands -EngineProfile $EngineProfile -Storage $Storage
    if ($IncludeTui) {
        Write-Step "Checking terminal activation logging and export against $EngineProfile ($Storage)"
        Assert-TerminalVisit -ConfigPath $ConfigPath -Storage $Storage
    }

    return [pscustomobject]@{
        EngineProfile = $EngineProfile
        Storage = $Storage
        EngineId = $expectedEngineId
        SetupStatus = $setupStatusJson.status
        SyncStatus = $statusJson
        CwStatus = $cwSpeed
        Qso = Normalize-QsoRecord $getJson.qso
        ListQso = Normalize-QsoRecord $listUpdatedJson[0]
        ExportQso = Normalize-AdifRecord $exportRecords[0]
        ImportedQso = Normalize-QsoRecord $listAfterImportJson[0]
    }
}

function Assert-SharedSetupRoundTrip {
    param(
        [string]$FirstEngineProfile,
        [string]$SecondEngineProfile,
        [string]$ScenarioId
    )

    $scenarioDirectory = Join-Path $runDirectory $ScenarioId
    $null = New-Item -ItemType Directory -Path $scenarioDirectory -Force
    $configPath = Join-Path $scenarioDirectory 'config.toml'
    $persistencePath = Join-Path $scenarioDirectory 'shared-setup.db'
    $environment = @{
        QSORIPPER_LOG_FILE = $persistencePath
        QSORIPPER_STATION_CALLSIGN = $stationCallsign
        QSORIPPER_OPERATOR_CALLSIGN = $stationCallsign
        QSORIPPER_PROFILE_NAME = $profileName
        QSORIPPER_GRID = $grid
    }

    Write-Step "Seeding shared setup with $FirstEngineProfile"
    $null = Start-TestEngine -EngineProfile $FirstEngineProfile -ConfigPath $configPath -Storage 'sqlite' -SqlitePath $persistencePath
    $seedSetup = Invoke-Cli -Arguments @('--engine', $FirstEngineProfile, 'setup', '--from-env') -Environment $environment
    Assert-CommandSucceeded -Result $seedSetup -Description "$FirstEngineProfile setup round-trip seed"
    $operationState = Join-Path $scenarioDirectory 'idempotent-operation.pb'
    Write-Step "Seeding idempotent save with $FirstEngineProfile"
    Assert-ProtectedMergeConformance -ConfigPath $configPath -Storage 'sqlite' -TestKind 'once' -Phase 'seed' -StatePath $operationState
    Write-Step "Seeding upload reconciliation and portable grid with $FirstEngineProfile"
    Assert-ProtectedMergeConformance -ConfigPath $configPath -Storage 'sqlite' -TestKind 'reconciliation' -Phase 'seed' -StatePath $operationState
    Write-Step "Checking on-demand POTA and SOTA logging with $FirstEngineProfile"
    Assert-ProtectedMergeConformance -ConfigPath $configPath -Storage 'sqlite' -TestKind 'hunter' -Phase 'seed' -StatePath $operationState
    # Leave the summit selected until restart to check that only the saved contact retains it.
    Write-Step "Saving activity catalogs and portable contacts with $FirstEngineProfile"
    Assert-ProtectedMergeConformance -ConfigPath $configPath -Storage 'sqlite' -TestKind 'activity' -Phase 'seed' -StatePath $operationState
    Stop-TestEngine

    Write-Step "Verifying shared setup on $SecondEngineProfile"
    $null = Start-TestEngine -EngineProfile $SecondEngineProfile -ConfigPath $configPath -Storage '' -SqlitePath '' -OfflineCatalog
    $statusResult = Invoke-Cli -Arguments @('--engine', $SecondEngineProfile, 'setup', '--status', '--json')
    Assert-CommandSucceeded -Result $statusResult -Description "$SecondEngineProfile setup --status round-trip"
    $statusJson = $statusResult.StdOut | ConvertFrom-Json
    $runtimeResult = Invoke-Cli -Arguments @('--engine', $SecondEngineProfile, 'config', '--json')
    Assert-CommandSucceeded -Result $runtimeResult -Description "$SecondEngineProfile config --json round-trip"
    $runtimeJson = $runtimeResult.StdOut | ConvertFrom-Json

    if (-not $statusJson.status.setupComplete) {
        throw "$ScenarioId did not preserve setup completeness when switching from $FirstEngineProfile to $SecondEngineProfile."
    }

    if ($statusJson.status.stationProfile.stationCallsign -ne $stationCallsign) {
        throw "$ScenarioId did not preserve the station profile when switching from $FirstEngineProfile to $SecondEngineProfile."
    }

    if ([string]::IsNullOrWhiteSpace($statusJson.status.activeStationProfileId)) {
        throw "$ScenarioId did not preserve the active station profile id when switching from $FirstEngineProfile to $SecondEngineProfile."
    }

    if ($runtimeJson.activeStorageBackend -ne 'sqlite') {
        throw "$ScenarioId did not reload sqlite storage from shared config when switching from $FirstEngineProfile to $SecondEngineProfile."
    }

    if ([string]::IsNullOrWhiteSpace($runtimeJson.persistenceLocation)) {
        throw "$ScenarioId did not report a persistence path after switching from $FirstEngineProfile to $SecondEngineProfile."
    }

    if ([System.IO.Path]::GetFullPath($runtimeJson.persistenceLocation) -ne [System.IO.Path]::GetFullPath($persistencePath)) {
        throw "$ScenarioId did not preserve the shared persistence path when switching from $FirstEngineProfile to $SecondEngineProfile."
    }

    Write-Step "Replaying idempotent save with $SecondEngineProfile"
    Assert-ProtectedMergeConformance -ConfigPath $configPath -Storage 'sqlite' -TestKind 'once' -Phase 'replay' -StatePath $operationState
    Write-Step "Checking upload reconciliation and portable grid with $SecondEngineProfile"
    Assert-ProtectedMergeConformance -ConfigPath $configPath -Storage 'sqlite' -TestKind 'reconciliation' -Phase 'replay' -StatePath $operationState
    Write-Step "Checking offline catalogs and portable contacts with $SecondEngineProfile"
    Assert-ProtectedMergeConformance -ConfigPath $configPath -Storage 'sqlite' -TestKind 'activity' -Phase 'replay' -StatePath $operationState
    Write-Step "Checking offline POTA and SOTA corrections with $SecondEngineProfile"
    Assert-ProtectedMergeConformance -ConfigPath $configPath -Storage 'sqlite' -TestKind 'hunter' -Phase 'replay' -StatePath $operationState
    $update = Invoke-Cli -Arguments @('--engine', $SecondEngineProfile, 'activation', 'catalog', 'refresh', 'pota', '--json')
    $cache = $update.StdOut | ConvertFrom-Json
    if ($update.ExitCode -ne 1 -or -not $cache.lastError -or $cache.locationCount -ne 5) {
        throw 'A failed catalog refresh must report the error and keep the last usable park list.'
    }

    Write-Step "Starting a durable activation with $SecondEngineProfile"
    Assert-ProtectedMergeConformance -ConfigPath $configPath -Storage 'sqlite' -TestKind 'activation' -Phase 'seed' -StatePath $operationState
    Stop-TestEngine

    Write-Step "Checking the active session and export with $FirstEngineProfile"
    $null = Start-TestEngine -EngineProfile $FirstEngineProfile -ConfigPath $configPath -Storage '' -SqlitePath '' -OfflineCatalog
    Assert-ProtectedMergeConformance -ConfigPath $configPath -Storage 'sqlite' -TestKind 'activation' -Phase 'replay' -StatePath $operationState
    Stop-TestEngine
}

function Assert-EquivalentRecords {
    param(
        [System.Collections.IDictionary]$Left,
        [System.Collections.IDictionary]$Right,
        [string]$Description
    )

    foreach ($key in $Left.Keys) {
        if ($Left[$key] -ne $Right[$key]) {
            throw "$Description mismatch for '$key'. Left='$($Left[$key])' Right='$($Right[$key])'."
        }
    }
}

function Select-ScenarioResult {
    param(
        [object[]]$Results,
        [string]$EngineProfile
    )

    $candidates = @(
        $Results |
            Where-Object {
                $null -ne $_ -and
                $null -ne $_.PSObject.Properties['Qso'] -and
                $null -ne $_.PSObject.Properties['ListQso'] -and
                $null -ne $_.PSObject.Properties['SyncStatus'] -and
                $null -ne $_.PSObject.Properties['ExportQso']
            }
    )

    if ($candidates.Count -ne 1) {
        $types = $Results | ForEach-Object {
            if ($null -eq $_) {
                '<null>'
            }
            else {
                $_.GetType().FullName
            }
        }

        throw "Expected exactly one structured scenario result for $EngineProfile but found $($candidates.Count). Output types: $($types -join ', ')."
    }

    return $candidates[0]
}

try {
    if ($IncludeTui) {
        Write-Step "Building the isolated terminal test"
        $terminalTest = Build-TerminalVisitTest
    }
    if (-not $CliExecutable -and (-not $SkipBuild -or -not (Test-Path -LiteralPath $cliDll))) {
        Write-Step 'Building QsoRipper CLI (Release)'
        dotnet build $cliProject -c Release
        if ($LASTEXITCODE -ne 0) {
            throw "Failed to build QsoRipper CLI."
        }
    }
    if (-not $SkipBuild -or -not (Test-Path -LiteralPath $guiTestDll)) {
        Write-Step 'Building protected merge conformance test (Release)'
        dotnet build $guiTestProject -c Release
        if ($LASTEXITCODE -ne 0) { throw 'Failed to build protected merge conformance test.' }
    }

    $scenarioResults = @{}
    foreach ($engineProfile in @('rust', 'dotnet')) {
        foreach ($storage in @('memory', 'sqlite')) {
            $scenarioId = "$engineProfile-$storage"
            $scenarioDirectory = Join-Path $runDirectory $scenarioId
            $null = New-Item -ItemType Directory -Path $scenarioDirectory -Force
            $configPath = Join-Path $scenarioDirectory 'config.toml'
            $persistencePath = Join-Path $scenarioDirectory 'conformance-log.db'
            @'
[cw_keying]
backend = "null"
speed_wpm = 29
transmit_enabled = false
max_tx_ms = 45000
future_key = "preserve-me"
'@ | Set-Content -LiteralPath $configPath

            $scenarioOutput = @(Invoke-ConformanceScenario -EngineProfile $engineProfile -ConfigPath $configPath -PersistencePath $persistencePath -Storage $storage)
            $scenarioResults[$scenarioId] = Select-ScenarioResult -Results $scenarioOutput -EngineProfile $engineProfile
            Stop-TestEngine

            $configContent = Get-Content -LiteralPath $configPath -Raw
            if ($configContent -notmatch 'future_key\s*=\s*"preserve-me"') {
                throw "$scenarioId setup save did not preserve the shared [cw_keying] table verbatim."
            }
        }
    }

    Assert-SharedSetupRoundTrip -FirstEngineProfile 'rust' -SecondEngineProfile 'dotnet' -ScenarioId 'rust-to-dotnet'
    Assert-SharedSetupRoundTrip -FirstEngineProfile 'dotnet' -SecondEngineProfile 'rust' -ScenarioId 'dotnet-to-rust'

    foreach ($storage in @('memory', 'sqlite')) {
        $rustResult = $scenarioResults["rust-$storage"]
        $dotnetResult = $scenarioResults["dotnet-$storage"]
        Assert-EquivalentRecords -Left $rustResult.Qso -Right $dotnetResult.Qso -Description "$storage GetQso"
        Assert-EquivalentRecords -Left $rustResult.ListQso -Right $dotnetResult.ListQso -Description "$storage ListQsos"
        Assert-EquivalentRecords -Left $rustResult.ExportQso -Right $dotnetResult.ExportQso -Description "$storage ExportAdif"
        Assert-EquivalentRecords -Left $rustResult.ImportedQso -Right $dotnetResult.ImportedQso -Description "$storage ImportAdif"
    }

    foreach ($engineProfile in @('rust', 'dotnet')) {
        $memoryResult = $scenarioResults["$engineProfile-memory"]
        $sqliteResult = $scenarioResults["$engineProfile-sqlite"]
        Assert-EquivalentRecords -Left $memoryResult.Qso -Right $sqliteResult.Qso -Description "$engineProfile storage GetQso"
        Assert-EquivalentRecords -Left $memoryResult.ImportedQso -Right $sqliteResult.ImportedQso -Description "$engineProfile storage ImportAdif"
    }

    $baselineCwStatus = $scenarioResults['rust-memory'].CwStatus | ConvertTo-Json -Compress
    foreach ($result in $scenarioResults.Values) {
        if (($result.CwStatus | ConvertTo-Json -Compress) -ne $baselineCwStatus) {
            throw "$($result.EngineProfile) $($result.Storage) CW status did not match the shared null-backend workflow."
        }
        if ($result.SyncStatus.localQsoCount -ne 1) {
            throw "Expected $($result.EngineProfile) $($result.Storage) to report one local QSO after logging."
        }
    }

    $summary = [pscustomobject]@{
        scenarios = @(
            $scenarioResults.Values |
                Sort-Object EngineProfile, Storage |
                ForEach-Object {
                    [pscustomobject]@{
                        engine = $_.EngineProfile
                        storage = $_.Storage
                        localQsoCount = $_.SyncStatus.localQsoCount
                        qso = $_.Qso
                        importedQso = $_.ImportedQso
                    }
                }
        )
        exports = [pscustomobject]@{
            rustMemory = Join-Path $runDirectory 'rust-memory-export.adi'
            rustSqlite = Join-Path $runDirectory 'rust-sqlite-export.adi'
            dotnetMemory = Join-Path $runDirectory 'dotnet-memory-export.adi'
            dotnetSqlite = Join-Path $runDirectory 'dotnet-sqlite-export.adi'
        }
    }

    $summaryPath = Join-Path $runDirectory 'engine-conformance-summary.json'
    $summary | ConvertTo-Json -Depth 6 | Set-Content -LiteralPath $summaryPath

    Write-Host "`nEngine conformance scenario passed." -ForegroundColor Green
    Write-Host "Artifacts: $runDirectory" -ForegroundColor Green
    exit 0
}
finally {
    Stop-TestEngine
}
