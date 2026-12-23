param([switch]$VerifyOnly, [switch]$GuiOnly, [switch]$ProviderRaceOnly)

$ErrorActionPreference = 'Stop'
if (-not $IsLinux -or -not (Test-Path '/.dockerenv') -or -not (Test-Path '/proc/net/dev')) {
    throw 'The integration test requires an isolated Linux container.'
}
$interfaces = @(Get-Content '/proc/net/dev' | Select-Object -Skip 2 | ForEach-Object {
    ($_ -split ':', 2)[0].Trim()
} | Where-Object { -not [string]::IsNullOrWhiteSpace($_) -and $_ -ne 'lo' })
if ($interfaces.Count -ne 0) {
    throw 'The test container has a network interface other than loopback.'
}
if (Test-Path '/run/dbus/system_bus_socket') {
    throw 'The test container must not expose a system message bus.'
}
if ($env:HOME -ne '/tmp/qsoripper-test-home' -or
    $env:DBUS_SESSION_BUS_ADDRESS -ne 'unix:path=/nonexistent/qsoripper-test-bus') {
    throw 'The test container does not use the isolated home and message bus.'
}
New-Item -ItemType Directory -Path $env:HOME -Force | Out-Null
$env:DOTNET_CLI_HOME = $env:HOME
$env:XDG_DATA_HOME = Join-Path $env:HOME 'data'
$env:XDG_CONFIG_HOME = Join-Path $env:HOME 'config'
New-Item -ItemType Directory -Path $env:XDG_DATA_HOME, $env:XDG_CONFIG_HOME -Force | Out-Null
Write-Host 'Offline container isolation checks passed.'
if ($VerifyOnly) {
    $rustBinary = '/workspace/src/rust/target/release/qsoripper-server'
    if (Test-Path -LiteralPath $rustBinary) {
        & ldd $rustBinary | Out-Host
        if ($LASTEXITCODE -ne 0) { throw 'The staged Rust engine cannot load its libraries.' }
    }
    return
}

if ($ProviderRaceOnly) {
    $env:QSORIPPER_PROVIDER_RACE_TEST = '1'
    & dotnet vstest '/workspace/src/dotnet/QsoRipper.Gui.Tests/bin/Release/net10.0/QsoRipper.Gui.Tests.dll' '--TestCaseFilter:FullyQualifiedName~IsolatedProviderRaceTests'
    if ($LASTEXITCODE -ne 0) { throw 'Offline provider race failed.' }
    return
}

if (-not $GuiOnly) {
    & (Join-Path $PSScriptRoot 'Run-EngineConformance.ps1') -SkipBuild -EnforceOffline -OutputDirectory '/workspace/test-results/conformance'
    if ($LASTEXITCODE -ne 0) { throw 'Engine conformance failed.' }
}
& (Join-Path $PSScriptRoot 'Run-AvaloniaEngineSmoke.ps1') -EnforceOffline
if ($LASTEXITCODE -ne 0) { throw 'Avalonia engine smoke test failed.' }
