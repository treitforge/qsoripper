# Build the CLI and both engines before this test.
param([switch]$EnforceOffline)

$environmentComparer = if ($IsWindows) { [StringComparer]::OrdinalIgnoreCase } else { [StringComparer]::Ordinal }
$originalEnvironment = [Collections.Generic.Dictionary[string, string]]::new($environmentComparer)
$isolatedEnvironmentNames = [Collections.Generic.HashSet[string]]::new($environmentComparer)
foreach ($name in @('XDG_CONFIG_HOME', 'XDG_DATA_HOME', 'APPDATA', 'LOCALAPPDATA', 'DOTNET_CLI_HOME')) {
    $null = $isolatedEnvironmentNames.Add($name)
}
foreach ($entry in [Environment]::GetEnvironmentVariables('Process').GetEnumerator()) {
    if ($entry.Key -like 'QSORIPPER_*' -or $isolatedEnvironmentNames.Contains($entry.Key)) {
        $originalEnvironment.Add($entry.Key, $entry.Value)
    }
}

try {
    $ErrorActionPreference = 'Stop'
    if ($EnforceOffline) {
        & (Join-Path $PSScriptRoot 'OfflineContainerEntry.ps1') -VerifyOnly
    }
    $repo = Split-Path -Parent $PSScriptRoot
    $runRoot = Join-Path ([IO.Path]::GetTempPath()) ('qsoripper-gui-integration-' + [Guid]::NewGuid().ToString('N'))
    $null = New-Item -ItemType Directory -Path $runRoot
    $env:XDG_CONFIG_HOME = Join-Path $runRoot 'xdg-config'
    $env:XDG_DATA_HOME = Join-Path $runRoot 'xdg-data'
    $null = New-Item -ItemType Directory -Path $env:XDG_CONFIG_HOME, $env:XDG_DATA_HOME
    if ($IsWindows) {
        $env:APPDATA = Join-Path $runRoot 'appdata'
        $env:LOCALAPPDATA = Join-Path $runRoot 'localappdata'
        $null = New-Item -ItemType Directory -Path $env:APPDATA, $env:LOCALAPPDATA
    }
    foreach ($key in @(Get-ChildItem Env: | Where-Object { $_.Name -like 'QSORIPPER_*' } | ForEach-Object Name)) {
        [Environment]::SetEnvironmentVariable($key, [Management.Automation.Language.NullString]::Value, 'Process')
    }
    $cli = Join-Path $repo 'src/dotnet/QsoRipper.Cli/bin/Release/net10.0/QsoRipper.Cli.dll'
    $testAssembly = Join-Path $repo 'src/dotnet/QsoRipper.Gui.Tests/bin/Release/net10.0/QsoRipper.Gui.Tests.dll'
    if (-not (Test-Path -LiteralPath $testAssembly -PathType Leaf)) { throw 'The Release GUI test assembly is missing.' }
    foreach ($profile in @('local-dotnet', 'local-rust')) {
        $scenario = Join-Path $runRoot $profile
        $runtime = Join-Path $scenario 'run'
        $config = Join-Path $scenario 'config.toml'
        $null = New-Item -ItemType Directory -Path $scenario, $runtime -Force
        $null = New-Item -ItemType File -Path (Join-Path $scenario '.env')
        $listener = [Net.Sockets.TcpListener]::new([Net.IPAddress]::Loopback, 0)
        $listener.Start()
        $address = $listener.LocalEndpoint.ToString()
        $listener.Stop()
        try {
            & (Join-Path $repo 'start-qsoripper.ps1') -Engine $profile -ListenAddress $address -Storage memory -ConfigPath $config -RuntimeDirectory $runtime -Isolated -SkipBuild
            if ($LASTEXITCODE -ne 0) { throw "Engine failed to start: $profile" }
            $state = Get-Content (Join-Path $runtime 'qsoripper-engine.json') -Raw | ConvertFrom-Json
            $endpoint = "http://$($state.listenAddress)"
            $statusOutput = & dotnet $cli --endpoint $endpoint --engine $profile setup --status --json
            $status = $statusOutput | ConvertFrom-Json
            if ([IO.Path]::GetFullPath($status.status.configPath) -cne [IO.Path]::GetFullPath($config)) { throw 'Unexpected engine config; refusing to write.' }
            $snapshot = (& dotnet $cli --endpoint $endpoint --engine $profile config --json) | ConvertFrom-Json
            if ($snapshot.activeStorageBackend -ne 'memory') { throw 'Unexpected engine storage; refusing to write.' }
            $env:QSORIPPER_STATION_CALLSIGN = 'K7TST'
            $env:QSORIPPER_OPERATOR_CALLSIGN = 'K7TST'
            $env:QSORIPPER_PROFILE_NAME = 'Integration Test'
            $env:QSORIPPER_GRID = 'CN87'
            & dotnet $cli --endpoint $endpoint --engine $profile setup --from-env
            if ($LASTEXITCODE -ne 0) { throw 'Could not configure synthetic station.' }
            $env:QSORIPPER_GUI_TEST_ENDPOINT = $endpoint
            $env:QSORIPPER_GUI_TEST_CONFIG = $config
            $env:QSORIPPER_GUI_TEST_ROOT = $runRoot
            Write-Host "Running GUI integration with $profile"
            & dotnet vstest $testAssembly --TestCaseFilter:FullyQualifiedName~IsolatedEngineGuiTests
            if ($LASTEXITCODE -ne 0) { throw "GUI integration failed: $profile" }
        }
        finally {
            if (Test-Path (Join-Path $runtime 'qsoripper-engine.json')) {
                & (Join-Path $repo 'stop-qsoripper.ps1') -Engine $profile -RuntimeDirectory $runtime
            }
        }
    }
    Write-Host "GUI integration passed. Isolated artifacts: $runRoot"
}
finally {
    foreach ($key in @([Environment]::GetEnvironmentVariables('Process').Keys)) {
        if ($key -like 'QSORIPPER_*' -or $isolatedEnvironmentNames.Contains($key)) {
            [Environment]::SetEnvironmentVariable($key, [Management.Automation.Language.NullString]::Value, 'Process')
        }
    }
    foreach ($entry in $originalEnvironment.GetEnumerator()) {
        [Environment]::SetEnvironmentVariable($entry.Key, $entry.Value, 'Process')
    }
}
