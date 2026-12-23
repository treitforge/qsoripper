BeforeAll {
    $smokeScript = Join-Path $PSScriptRoot 'Run-AvaloniaEngineSmoke.ps1'
    $envNames = @('XDG_CONFIG_HOME', 'XDG_DATA_HOME', 'APPDATA', 'LOCALAPPDATA', 'DOTNET_CLI_HOME')
    $environmentComparer = if ($IsWindows) { [StringComparer]::OrdinalIgnoreCase } else { [StringComparer]::Ordinal }
    $trackedNames = [Collections.Generic.HashSet[string]]::new($environmentComparer)
    foreach ($name in $envNames) { $null = $trackedNames.Add($name) }

    function Get-SmokeEnvironment {
        $values = [Collections.Generic.Dictionary[string, string]]::new($environmentComparer)
        foreach ($entry in [Environment]::GetEnvironmentVariables('Process').GetEnumerator()) {
            if ($entry.Key -like 'QSORIPPER_*' -or $trackedNames.Contains($entry.Key)) {
                $values.Add($entry.Key, $entry.Value)
            }
        }
        return ,$values
    }

    function Restore-SmokeEnvironment($values) {
        foreach ($key in @([Environment]::GetEnvironmentVariables('Process').Keys)) {
            if ($key -like 'QSORIPPER_*' -or $trackedNames.Contains($key)) {
                [Environment]::SetEnvironmentVariable($key, [Management.Automation.Language.NullString]::Value, 'Process')
            }
        }
        foreach ($entry in $values.GetEnumerator()) {
            [Environment]::SetEnvironmentVariable($entry.Key, $entry.Value, 'Process')
        }
    }

    function Assert-SmokeEnvironmentRestored($expected) {
        $actual = Get-SmokeEnvironment
        if ($actual.Count -ne $expected.Count) {
            $missing = @($expected.Keys | Where-Object { -not $actual.ContainsKey($_) })
            $extra = @($actual.Keys | Where-Object { -not $expected.ContainsKey($_) })
            throw "The smoke test changed the environment variable names. Missing: $($missing -join ', ') Extra: $($extra -join ', ')"
        }
        foreach ($entry in $expected.GetEnumerator()) {
            if (-not $actual.ContainsKey($entry.Key) -or $actual[$entry.Key] -cne $entry.Value) {
                throw "The smoke test did not restore environment variable $($entry.Key)."
            }
        }
    }

    function Set-SmokeTestEnvironment {
        foreach ($name in $envNames) { [Environment]::SetEnvironmentVariable($name, "original-$name", 'Process') }
        [Environment]::SetEnvironmentVariable('QSORIPPER_STATION_CALLSIGN', 'original-call', 'Process')
        [Environment]::SetEnvironmentVariable('QSORIPPER_TEST_EMPTY', '', 'Process')
        [Environment]::SetEnvironmentVariable('QSORIPPER_GUI_TEST_ENDPOINT', [Management.Automation.Language.NullString]::Value, 'Process')
        if (-not $IsWindows) {
            [Environment]::SetEnvironmentVariable('qsoripper_test_case', 'lowercase', 'Process')
            [Environment]::SetEnvironmentVariable('QSORIPPER_TEST_CASE', 'uppercase', 'Process')
        }
    }

    function New-SmokeFixture([string]$name, [bool]$includeAssembly) {
        $root = Join-Path $TestDrive $name
        $tests = Join-Path $root 'tests'
        New-Item -ItemType Directory -Path $tests -Force | Out-Null
        Copy-Item -LiteralPath $smokeScript -Destination (Join-Path $tests 'Run-AvaloniaEngineSmoke.ps1')
        @'
param([switch]$VerifyOnly)
$env:DOTNET_CLI_HOME = 'temporary-offline-home'
'@ | Set-Content (Join-Path $tests 'OfflineContainerEntry.ps1')
        if ($includeAssembly) {
            $testBin = Join-Path $root 'src/dotnet/QsoRipper.Gui.Tests/bin/Release/net10.0'
            New-Item -ItemType Directory -Path $testBin -Force | Out-Null
            New-Item -ItemType File -Path (Join-Path $testBin 'QsoRipper.Gui.Tests.dll') | Out-Null
            @'
param($Engine, $ListenAddress, $Storage, $ConfigPath, $RuntimeDirectory, [switch]$Isolated, [switch]$SkipBuild)
$global:SmokeFixtureConfig = $ConfigPath
[IO.File]::WriteAllText((Join-Path $RuntimeDirectory 'qsoripper-engine.json'), (@{ listenAddress = $ListenAddress } | ConvertTo-Json -Compress))
$global:LASTEXITCODE = 0
'@ | Set-Content (Join-Path $root 'start-qsoripper.ps1')
            @'
param($Engine, $RuntimeDirectory)
$global:LASTEXITCODE = 0
'@ | Set-Content (Join-Path $root 'stop-qsoripper.ps1')
        }
        return (Join-Path $tests 'Run-AvaloniaEngineSmoke.ps1')
    }
}

Describe 'Avalonia smoke environment isolation' {
    It 'restores values, empty values, and absent variables after an early failure' {
        $original = Get-SmokeEnvironment
        try {
            Set-SmokeTestEnvironment
            $expected = Get-SmokeEnvironment
            $fixture = New-SmokeFixture 'failure' $false
            { & $fixture -EnforceOffline } | Should -Throw '*Release GUI test assembly is missing*'
            Assert-SmokeEnvironmentRestored $expected
        }
        finally { Restore-SmokeEnvironment $original }
    }

    It 'restores the environment after both successful mock engine runs' {
        $original = Get-SmokeEnvironment
        try {
            Set-SmokeTestEnvironment
            $expected = Get-SmokeEnvironment
            $fixture = New-SmokeFixture 'success' $true
            Mock dotnet {
                $global:LASTEXITCODE = 0
                if ($args -contains '--status') {
                    return (@{ status = @{ configPath = $global:SmokeFixtureConfig } } | ConvertTo-Json -Compress)
                }
                if ($args -contains 'config') { return '{"activeStorageBackend":"memory"}' }
            }
            & $fixture -EnforceOffline
            Assert-SmokeEnvironmentRestored $expected
        }
        finally { Restore-SmokeEnvironment $original }
    }

    It 'restores the environment when a mock test run fails after station setup' {
        $original = Get-SmokeEnvironment
        try {
            Set-SmokeTestEnvironment
            $expected = Get-SmokeEnvironment
            $fixture = New-SmokeFixture 'late-failure' $true
            Mock dotnet {
                $global:LASTEXITCODE = 0
                if ($args -contains '--status') {
                    return (@{ status = @{ configPath = $global:SmokeFixtureConfig } } | ConvertTo-Json -Compress)
                }
                if ($args -contains 'config') { return '{"activeStorageBackend":"memory"}' }
                if ($args -contains 'vstest') { throw 'Synthetic GUI failure' }
            }
            { & $fixture -EnforceOffline } | Should -Throw '*Synthetic GUI failure*'
            Assert-SmokeEnvironmentRestored $expected
        }
        finally { Restore-SmokeEnvironment $original }
    }
}
