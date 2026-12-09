<#
.SYNOPSIS
    Runs isolated engine integration tests without an external network.
.DESCRIPTION
    Copies source and selected build outputs to a new temporary directory.
    The container has no access to the host home, message bus, or user data.
    Build the Release CLI, GUI tests, and both engines before this command.
#>
[CmdletBinding()]
param(
    [string]$Image = 'qsoripper-tui-hunt:local',
    [switch]$VerifyOnly,
    [switch]$StageBuilds,
    [switch]$GuiOnly,
    [switch]$ProviderRaceOnly
)

$ErrorActionPreference = 'Stop'
if (-not $IsLinux) { throw 'This offline test runner requires a Linux host.' }
$repo = [IO.Path]::GetFullPath((Split-Path -Parent $PSScriptRoot))
$stage = Join-Path ([IO.Path]::GetTempPath()) ('qsoripper-offline-' + [Guid]::NewGuid().ToString('N'))
New-Item -ItemType Directory -Path $stage | Out-Null

function Copy-SafeFile([string]$RelativePath) {
    $normalized = $RelativePath.Replace('\', '/')
    if ($normalized -match '(^|/)(\.git|\.env[^/]*|data|artifacts)(/|$)' -or
        $normalized -match '(?i)\.(db|sqlite|sqlite3|pem|pfx|p12|key)$' -or
        [IO.Path]::IsPathRooted($normalized) -or $normalized -match '(^|/)\.\.(/|$)') {
        return
    }
    if ($normalized -notmatch '^(src|tests|scripts|shared|proto|config)/' -and
        $normalized -notin @('start-qsoripper.ps1', 'stop-qsoripper.ps1', 'build.ps1', 'Directory.Build.props', 'Directory.Build.targets', 'Directory.Packages.props', 'global.json', 'NuGet.config')) {
        return
    }
    $source = Join-Path $repo $normalized
    if (-not (Test-Path -LiteralPath $source -PathType Leaf)) { return }
    $cursor = Get-Item -LiteralPath $source -Force
    while ($null -ne $cursor -and $cursor.FullName -ne $repo) {
        if (($cursor.Attributes -band [IO.FileAttributes]::ReparsePoint) -ne 0) {
            throw "Refusing a linked test input: $normalized"
        }
        $cursor = $cursor.Parent
    }
    $destination = Join-Path $stage $normalized
    New-Item -ItemType Directory -Path (Split-Path -Parent $destination) -Force | Out-Null
    Copy-Item -LiteralPath $source -Destination $destination
}

$files = @(& git -C $repo -c core.quotepath=false ls-files --cached --others --exclude-standard)
if ($LASTEXITCODE -ne 0) { throw 'Could not list test inputs.' }
foreach ($file in $files) { Copy-SafeFile $file }

if (-not $VerifyOnly -or $StageBuilds) {
    $outputRoots = @(
        'src/dotnet/QsoRipper.Cli/bin/Release/net10.0',
        'src/dotnet/QsoRipper.Engine.DotNet/bin/Release/net10.0',
        'src/dotnet/QsoRipper.Gui.Tests/bin/Release/net10.0'
    )
    foreach ($root in $outputRoots) {
        $fullRoot = Join-Path $repo $root
        if (-not (Test-Path -LiteralPath $fullRoot -PathType Container)) { throw "Build output is missing: $root" }
        foreach ($file in Get-ChildItem -LiteralPath $fullRoot -File -Recurse) {
            Copy-SafeFile ([IO.Path]::GetRelativePath($repo, $file.FullName))
        }
    }
    $rustBinary = 'src/rust/target/release/qsoripper-server'
    if (-not (Test-Path -LiteralPath (Join-Path $repo $rustBinary) -PathType Leaf)) { throw 'The Release Rust engine is missing.' }
    Copy-SafeFile $rustBinary
    & chmod 755 (Join-Path $stage $rustBinary)
    if ($LASTEXITCODE -ne 0) { throw 'Could not set the test engine executable mode.' }
}

$testUid = (& id -u).Trim()
$testGid = (& id -g).Trim()
if ($LASTEXITCODE -ne 0 -or $testUid -notmatch '^\d+$' -or $testGid -notmatch '^\d+$') { throw 'Could not identify the test user.' }
$dockerArgs = @(
    'run', '--rm', '--network', 'none', '--read-only', '--cap-drop', 'ALL',
    '--security-opt', 'no-new-privileges', '--pids-limit', '256',
    '--user', "${testUid}:${testGid}", '--tmpfs', '/tmp:rw,nosuid,nodev',
    '--tmpfs', '/run:rw,nosuid,nodev', '--tmpfs', '/root:rw,nosuid,nodev',
    '--mount', "type=bind,source=$stage,destination=/workspace",
    '--workdir', '/workspace', '--env', 'HOME=/tmp/qsoripper-test-home',
    '--env', 'DBUS_SESSION_BUS_ADDRESS=unix:path=/nonexistent/qsoripper-test-bus',
    '--entrypoint', 'pwsh', $Image, '-NoProfile', '-File', '/workspace/tests/OfflineContainerEntry.ps1'
)
if ($VerifyOnly) { $dockerArgs += '-VerifyOnly' }
if ($GuiOnly) { $dockerArgs += '-GuiOnly' }
if ($ProviderRaceOnly) { $dockerArgs += '-ProviderRaceOnly' }
Write-Host "Isolated test files: $stage"
& docker @dockerArgs
if ($LASTEXITCODE -ne 0) { throw 'Offline container test failed.' }
