#!/usr/bin/env pwsh
<#
.SYNOPSIS
    Pester tests for build.ps1 quality gate parity with CI.
.DESCRIPTION
    Validates that local check-rust and check-dotnet functions include the
    same quality gates that CI enforces (coverage thresholds, vuln checks).
#>

$repoRoot = Split-Path -Parent $PSScriptRoot
$scriptPath = Join-Path $repoRoot 'build.ps1'
$global:BuildTestsScriptContent = Get-Content $scriptPath -Raw
$buildAndTestPath = Join-Path $repoRoot 'build-and-test.ps1'
$global:BuildTestsBuildAndTestContent = Get-Content $buildAndTestPath -Raw
$testScriptPath = Join-Path $repoRoot 'test.ps1'
$global:BuildTestsTestScriptContent = Get-Content $testScriptPath -Raw
$rustWorkflowPath = Join-Path $repoRoot '.github' 'workflows' 'rust-quality.yml'
$global:BuildTestsRustWorkflowContent = Get-Content $rustWorkflowPath -Raw
$dotnetWorkflowPath = Join-Path $repoRoot '.github' 'workflows' 'dotnet-quality.yml'
$global:BuildTestsDotnetWorkflowContent = Get-Content $dotnetWorkflowPath -Raw
$win32WorkflowPath = Join-Path $repoRoot '.github' 'workflows' 'win32-quality.yml'
$global:BuildTestsWin32WorkflowContent = Get-Content $win32WorkflowPath -Raw
$powershellWorkflowPath = Join-Path $repoRoot '.github' 'workflows' 'powershell-quality.yml'
$global:BuildTestsPowershellWorkflowContent = Get-Content $powershellWorkflowPath -Raw
$engineConformanceWorkflowPath = Join-Path $repoRoot '.github' 'workflows' 'engine-conformance.yml'
$global:BuildTestsEngineConformanceWorkflowContent = Get-Content $engineConformanceWorkflowPath -Raw
$win32MainPath = Join-Path $repoRoot 'src' 'c' 'qsoripper-win32' 'src' 'main.c'
$global:BuildTestsWin32MainContent = Get-Content $win32MainPath -Raw

# Extract function bodies for targeted checks
function Get-FunctionBody([string]$Content, [string]$FunctionName) {
    $pattern = "(?ms)function\s+$FunctionName\s*\{(.+?)^\}"
    if ($Content -match $pattern) { return $Matches[1] }
    return ''
}

$global:BuildTestsCheckRustBody = Get-FunctionBody $global:BuildTestsScriptContent 'Check-Rust'
$global:BuildTestsCheckDotnetBody = Get-FunctionBody $global:BuildTestsScriptContent 'Check-Dotnet'

function Get-CFunctionBody([string]$Content, [string]$FunctionSignature) {
    $escaped = [regex]::Escape($FunctionSignature)
    $pattern = "(?ms)$escaped\s*\{(.+?)^\}"
    if ($Content -match $pattern) { return $Matches[1] }
    return ''
}

$win32MainPath = Join-Path $repoRoot 'src' 'c' 'qsoripper-win32' 'src' 'main.c'
$global:BuildTestsWin32MainContent = Get-Content $win32MainPath -Raw
$global:BuildTestsLogQsoBody = Get-CFunctionBody $global:BuildTestsWin32MainContent 'static void LogQso(void)'

function global:Assert-BuildMatches([string]$Actual, [string]$Pattern) {
    if ($Actual -notmatch $Pattern) {
        throw "Expected text to match regex '$Pattern'."
    }
}

function global:Assert-BuildNotMatches([string]$Actual, [string]$Pattern) {
    if ($Actual -match $Pattern) {
        throw "Expected text not to match regex '$Pattern'."
    }
}

function global:Assert-BuildEquals($Actual, $Expected) {
    if ($Actual -ne $Expected) {
        throw "Expected '$Expected' but got '$Actual'."
    }
}

Describe 'Linux build and launch scripts' {
    It 'skips the Win32 cross-build when its tools are missing' -Skip:(-not $IsLinux) {
        $repo = Split-Path -Parent $PSScriptRoot
        $pwsh = (Get-Process -Id $PID).Path
        $savedPath = $env:PATH
        try {
            $env:PATH = $TestDrive
            $output = & $pwsh -NoProfile -File (Join-Path $repo 'build.ps1') win32
        }
        finally {
            $env:PATH = $savedPath
        }
        Assert-BuildEquals $LASTEXITCODE 0
        Assert-BuildMatches ($output -join "`n") 'Skipping Win32 cross-build: cmake is missing'
    }

    It 'publishes a Windows executable in the requested configuration' -Skip:(-not $IsLinux -or
        @(Get-Command cmake, make, x86_64-w64-mingw32-gcc, x86_64-w64-mingw32-windres -CommandType Application -ErrorAction SilentlyContinue).Count -lt 4) {
        $repo = Split-Path -Parent $PSScriptRoot
        $pwsh = (Get-Process -Id $PID).Path
        $sourceRoot = Join-Path $TestDrive 'src' 'c'
        $null = New-Item -ItemType Directory -Path $sourceRoot -Force
        Copy-Item (Join-Path $repo 'build.ps1') $TestDrive
        Copy-Item (Join-Path $repo 'src' 'c' 'qsoripper-win32') $sourceRoot -Recurse

        & $pwsh -NoProfile -File (Join-Path $TestDrive 'build.ps1') win32 -Configuration Debug

        Assert-BuildEquals $LASTEXITCODE 0
        $exe = Join-Path $TestDrive 'artifacts' 'publish' 'qsoripper-win32' 'Debug' 'qsoripper-win32.exe'
        $stream = [System.IO.File]::OpenRead($exe)
        try {
            Assert-BuildEquals $stream.ReadByte() 77
            Assert-BuildEquals $stream.ReadByte() 90
        }
        finally {
            $stream.Dispose()
        }
    }

    It 'selects debug artifacts and forwards arguments to the launcher' -Skip:(-not $IsLinux) {
        $repo = Split-Path -Parent $PSScriptRoot
        $pwsh = (Get-Process -Id $PID).Path
        $scripts = Join-Path $TestDrive 'scripts'
        $debug = Join-Path $TestDrive 'src' 'rust' 'target' 'debug'
        $null = New-Item -ItemType Directory -Path $scripts, $debug -Force
        Copy-Item (Join-Path $repo 'launcher.ps1') $TestDrive
        Copy-Item (Join-Path $repo 'scripts' 'Initialize-DotnetRoot.ps1') $scripts
        Copy-Item (Join-Path $repo 'scripts' 'CatHubBootstrap.ps1') $scripts
        $launcher = Join-Path $debug 'qsoripper-launcher'
        @('#!/bin/sh', 'printf ''%s\n'' "$*"') | Set-Content -LiteralPath $launcher
        & chmod +x $launcher
        Assert-BuildEquals $LASTEXITCODE 0
        $output = & $pwsh -NoProfile -File (Join-Path $TestDrive 'launcher.ps1') -Dev --help
        Assert-BuildEquals $LASTEXITCODE 0
        Assert-BuildEquals ($output -join "`n") '--debug --help'
    }

    It 'leaves the engine controls alone with NoEngines' {
        $repo = Split-Path -Parent $PSScriptRoot
        $pwsh = (Get-Process -Id $PID).Path
        $scripts = Join-Path $TestDrive 'scripts'
        $null = New-Item -ItemType Directory -Path $scripts -Force
        Copy-Item (Join-Path $repo 'runall.ps1') $TestDrive
        Copy-Item (Join-Path $repo 'scripts' 'Initialize-DotnetRoot.ps1') $scripts
        $engineStub = 'Set-Content (Join-Path $PSScriptRoot "engine-called") "Unexpected engine control"'
        Set-Content (Join-Path $TestDrive 'stop-qsoripper.ps1') $engineStub
        Set-Content (Join-Path $TestDrive 'start-qsoripper.ps1') $engineStub

        $null = & $pwsh -NoProfile -File (Join-Path $TestDrive 'runall.ps1') -SkipBuild -NoEngines -NoGui -NoDebugHost -NoCwScope

        Assert-BuildEquals $LASTEXITCODE 0
        Assert-BuildEquals (Test-Path (Join-Path $TestDrive 'engine-called')) $false
    }

    It 'does not identify a shell that mentions the Rust binary as an engine' -Skip:(-not $IsLinux) {
        $repo = Split-Path -Parent $PSScriptRoot
        $ast = [System.Management.Automation.Language.Parser]::ParseFile(
            (Join-Path $repo 'start-qsoripper.ps1'), [ref]$null, [ref]$null)
        $function = $ast.Find({
            param($node)
            $node -is [System.Management.Automation.Language.FunctionDefinitionAst] -and
                $node.Name -eq 'Test-LinuxQsoRipperEngine'
        }, $false)
        . ([scriptblock]::Create($function.Extent.Text))
        $startInfo = [System.Diagnostics.ProcessStartInfo]::new('sh')
        $startInfo.ArgumentList.Add('-c')
        $startInfo.ArgumentList.Add('sleep 1; : qsoripper-server')
        $shell = [System.Diagnostics.Process]::Start($startInfo)
        try {
            Assert-BuildEquals (Test-LinuxQsoRipperEngine ([pscustomobject]@{ EngineId = 'rust-tonic' }) $shell) $false
        }
        finally {
            $null = $shell.WaitForExit(5000)
        }
    }

    It 'finishes stopping a Rust engine when its parent has not reaped it' -Skip:(-not $IsLinux) {
        $repo = Split-Path -Parent $PSScriptRoot
        . (Join-Path $repo 'scripts' 'EngineProcess.ps1')
        foreach ($scriptName in 'start-qsoripper.ps1', 'stop-qsoripper.ps1') {
            $ast = [System.Management.Automation.Language.Parser]::ParseFile(
                (Join-Path $repo $scriptName), [ref]$null, [ref]$null)
            $definition = $ast.Find({
                param($node)
                $node -is [System.Management.Automation.Language.FunctionDefinitionAst] -and
                    $node.Name -in @('Stop-TrackedProcess', 'Wait-ForProcessStop')
            }, $false)
            . ([scriptblock]::Create($definition.Extent.Text))
        }

        $script:EngineProcessState = 'S'
        Mock Get-Process { [pscustomobject]@{ Id = 123 } } -ParameterFilter { $Id -eq 123 }
        Mock Get-Content { "123 (qsoripper-serve) $script:EngineProcessState 1" } -ParameterFilter {
            $LiteralPath -eq '/proc/123/stat'
        }
        Mock Stop-Process { $script:EngineProcessState = 'Z' } -ParameterFilter { $Id -eq 123 }
        Mock Start-Sleep {}
        Stop-TrackedProcess -ProcessId 123
        Stop-TrackedProcess -ProcessId 123
        Wait-ForProcessStop -ProcessId 123 -TimeoutSeconds 2 | Should -BeTrue
        Should -Invoke Stop-Process -Times 1 -Exactly
        Should -Invoke Start-Sleep -Times 2 -Exactly
    }
}

Describe 'Engine startup' {
    It 'keeps engine logs writable after the launcher exits' -Skip:(-not $IsLinux) {
        $repo = Split-Path -Parent $PSScriptRoot
        $pwsh = (Get-Process -Id $PID).Path
        $fixtureRoot = Join-Path $TestDrive 'log fixture'
        $binaryDirectory = Join-Path $fixtureRoot 'src' 'rust' 'target' 'debug'
        $runtimeDirectory = Join-Path $fixtureRoot 'runtime with spaces'
        $null = New-Item -ItemType Directory -Path $binaryDirectory
        $scripts = New-Item -ItemType Directory -Path (Join-Path $fixtureRoot 'scripts')
        Copy-Item (Join-Path $repo 'scripts' 'EngineProcess.ps1') $scripts.FullName
        Copy-Item (Join-Path $repo 'start-qsoripper.ps1') $fixtureRoot
        $binary = Join-Path $binaryDirectory 'qsoripper-server'
        @'
#!/usr/bin/env pwsh
$listener = [Net.Sockets.TcpListener]::new([Net.IPAddress]::Loopback, [int]($args[1] -split ':')[1])
$listener.Start()
try {
    $trigger = Join-Path (Get-Location).Path 'write-logs'
    for ($attempt = 0; $attempt -lt 100; $attempt++) {
        if (Test-Path -LiteralPath $trigger) {
            [Console]::WriteLine('stdout after launch')
            [Console]::Error.WriteLine('stderr after launch')
            break
        }
        Start-Sleep -Milliseconds 50
    }
}
finally {
    $listener.Stop()
}
'@ | Set-Content -LiteralPath $binary
        & chmod +x $binary
        $LASTEXITCODE | Should -Be 0

        $listener = [Net.Sockets.TcpListener]::new([Net.IPAddress]::Loopback, 0)
        $listener.Start()
        $listenAddress = $listener.LocalEndpoint.ToString()
        $listener.Stop()

        $null = & $pwsh -NoProfile -File (Join-Path $fixtureRoot 'start-qsoripper.ps1') -Engine rust -SkipBuild `
            -ConfigPath (Join-Path $fixtureRoot 'config.toml') -RuntimeDirectory $runtimeDirectory -ListenAddress $listenAddress
        $LASTEXITCODE | Should -Be 0
        $null = New-Item -ItemType File -Path (Join-Path $fixtureRoot 'write-logs')
        $stdout = Join-Path $runtimeDirectory 'qsoripper-local-rust.stdout.log'
        $stderr = Join-Path $runtimeDirectory 'qsoripper-local-rust.stderr.log'
        for ($attempt = 0; $attempt -lt 40; $attempt++) {
            if ((Get-Item -LiteralPath $stderr).Length -gt 0) {
                break
            }
            Start-Sleep -Milliseconds 50
        }
        Get-Content -LiteralPath $stdout -Raw | Should -Match 'stdout after launch'
        Get-Content -LiteralPath $stderr -Raw | Should -Match 'stderr after launch'
    }

    It 'rejects a conformance endpoint that reports a different config' {
        $repo = Split-Path -Parent $PSScriptRoot
        $ast = [System.Management.Automation.Language.Parser]::ParseFile(
            (Join-Path $repo 'tests' 'Run-EngineConformance.ps1'), [ref]$null, [ref]$null)
        $definition = $ast.Find({
            param($node)
            $node -is [System.Management.Automation.Language.FunctionDefinitionAst] -and
                $node.Name -eq 'Assert-TestEngineConfig'
        }, $false)
        . ([scriptblock]::Create($definition.Extent.Text))
        $testConfig = Join-Path $TestDrive 'test-config.toml'
        $otherConfig = Join-Path $TestDrive 'other-config.toml'

        { Assert-TestEngineConfig -ExpectedPath $testConfig -ReportedPath $testConfig } | Should -Not -Throw
        { Assert-TestEngineConfig -ExpectedPath $testConfig -ReportedPath $otherConfig } |
            Should -Throw '*does not use the conformance config*'
    }

    It 'rejects an occupied endpoint without recording a new process' {
        $repo = Split-Path -Parent $PSScriptRoot
        $pwsh = (Get-Process -Id $PID).Path
        Copy-Item (Join-Path $repo 'start-qsoripper.ps1') $TestDrive
        $scripts = New-Item -ItemType Directory -Path (Join-Path $TestDrive 'scripts') -Force
        Copy-Item (Join-Path $repo 'scripts' 'EngineProcess.ps1') $scripts.FullName
        $binaryDirectory = Join-Path $TestDrive 'src' 'rust' 'target' 'debug'
        $null = New-Item -ItemType Directory -Path $binaryDirectory -Force
        $binaryName = if ($IsWindows) { 'qsoripper-server.exe' } else { 'qsoripper-server' }
        $null = New-Item -ItemType File -Path (Join-Path $binaryDirectory $binaryName)
        $runtimeDirectory = Join-Path $TestDrive 'engine-state'

        $listener = [System.Net.Sockets.TcpListener]::new([System.Net.IPAddress]::Loopback, 0)
        try {
            $listener.Start()
            $output = & $pwsh -NoProfile -File (Join-Path $TestDrive 'start-qsoripper.ps1') -Engine rust -SkipBuild `
                -ConfigPath (Join-Path $TestDrive 'config.toml') -RuntimeDirectory $runtimeDirectory `
                -ListenAddress $listener.LocalEndpoint.ToString() 2>&1
            $LASTEXITCODE | Should -Not -Be 0
            ($output -join "`n") | Should -Match 'Endpoint already in use'
            (Test-Path (Join-Path $runtimeDirectory 'qsoripper-engine.json')) | Should -BeFalse
        }
        finally {
            $listener.Stop()
        }
    }
}

Describe 'build.ps1 Check-Rust CI parity (Bug #202)' {

    It 'runs tests with coverage via cargo-llvm-cov when available' {
        # Check-Rust must reference cargo-llvm-cov for coverage collection
        Assert-BuildMatches $global:BuildTestsCheckRustBody 'cargo-llvm-cov'
    }

    It 'checks Rust coverage against a threshold' {
        # Must reference a numeric threshold (80) for coverage validation
        Assert-BuildMatches $global:BuildTestsCheckRustBody '80'
    }

    It 'fails if Rust coverage is below threshold' {
        # Must have exit/throw logic tied to coverage check
        Assert-BuildMatches $global:BuildTestsCheckRustBody 'coverage.*threshold|threshold.*coverage|below.*threshold'
    }
}

Describe 'build.ps1 Rust coverage exclusion parity (Bug #269)' {

    It 'excludes qsoripper-ffi during local cargo llvm-cov runs' {
        Assert-BuildMatches $global:BuildTestsCheckRustBody "'--exclude', 'qsoripper-ffi'"
    }

    It 'matches CI ignore-filename-regex for stress and ffi' {
        Assert-BuildMatches $global:BuildTestsCheckRustBody "ignore-filename-regex 'qsoripper-\(stress\|ffi\)'"
    }

    It 'CI workflow still excludes qsoripper-ffi' {
        Assert-BuildMatches $global:BuildTestsRustWorkflowContent '--exclude qsoripper-ffi'
    }
}

Describe 'build.ps1 Check-Dotnet CI parity (Bug #202)' {

    It 'runs tests with coverage collection' {
        # Check-Dotnet must reference XPlat Code Coverage for coverage collection
        Assert-BuildMatches $global:BuildTestsCheckDotnetBody 'XPlat Code Coverage|Code Coverage'
    }

    It 'checks .NET coverage against a threshold' {
        # Must reference a numeric threshold (50) for coverage validation
        Assert-BuildMatches $global:BuildTestsCheckDotnetBody '50'
    }

    It 'fails if .NET coverage is below threshold' {
        Assert-BuildMatches $global:BuildTestsCheckDotnetBody 'coverage.*threshold|threshold.*coverage|below.*threshold'
    }

    It 'runs vulnerable package check' {
        # Must reference --vulnerable for package vulnerability scanning
        Assert-BuildMatches $global:BuildTestsCheckDotnetBody '--vulnerable'
    }
}

Describe '.github/workflows/dotnet-quality.yml vulnerable package gate (Bug #259)' {

    It 'fails the workflow when vulnerable packages are reported' {
        Assert-BuildMatches $global:BuildTestsDotnetWorkflowContent 'has the following vulnerable packages'
        Assert-BuildMatches $global:BuildTestsDotnetWorkflowContent 'exit 1'
    }
}

Describe 'Win32 CLI publish/discovery path contract (WIN32-BUG-2)' {

    It 'publishes CLI to artifacts\publish\qsoripper-cli\<Configuration>' {
        Assert-BuildMatches $global:BuildTestsScriptContent "'qsoripper-cli'"
    }

    It 'probes the qsoripper-cli directory from FindCliPath candidates' {
        Assert-BuildMatches $global:BuildTestsWin32MainContent 'qsoripper-cli'
        Assert-BuildNotMatches $global:BuildTestsWin32MainContent 'QsoRipper\.Cli\\\\%s\\\\(?:net10\.0\\\\)?QsoRipper\.Cli\.exe'
    }
}

Describe 'Windows Cppcheck discovery' -Skip:(-not $IsWindows) {
    BeforeAll {
        $body = Get-Content -LiteralPath (Join-Path (Split-Path -Parent $PSScriptRoot) 'build.ps1') -Raw
        $ast = [scriptblock]::Create($body).Ast
        $definition = $ast.Find({
            param($node)
            $node -is [System.Management.Automation.Language.FunctionDefinitionAst] -and
                $node.Name -eq 'Find-Cppcheck'
        }, $false)
        . ([scriptblock]::Create($definition.Extent.Text))
    }

    It 'prefers PATH and falls back to the standard installation directories' {
        $savedPath = $env:PATH
        $savedPrograms = $env:ProgramFiles
        $savedProgramsX86 = ${env:ProgramFiles(x86)}
        try {
            $env:PATH = $TestDrive
            $env:ProgramFiles = Join-Path $TestDrive 'Program Files'
            ${env:ProgramFiles(x86)} = Join-Path $TestDrive 'Program Files (x86)'
            Find-Cppcheck | Should -BeNullOrEmpty
            $x86 = New-Item -ItemType File -Path (Join-Path ${env:ProgramFiles(x86)} 'Cppcheck' 'cppcheck.exe') -Force
            Find-Cppcheck | Should -Be $x86.FullName
            $native = New-Item -ItemType File -Path (Join-Path $env:ProgramFiles 'Cppcheck' 'cppcheck.exe') -Force
            Find-Cppcheck | Should -Be $native.FullName
            $custom = New-Item -ItemType File -Path (Join-Path $TestDrive 'cppcheck.exe')
            Find-Cppcheck | Should -Be $custom.FullName
        }
        finally {
            $env:PATH = $savedPath
            $env:ProgramFiles = $savedPrograms
            ${env:ProgramFiles(x86)} = $savedProgramsX86
        }
    }
}

Describe 'CTest result summary' {
    BeforeAll {
        $ast = [scriptblock]::Create($global:BuildTestsTestScriptContent).Ast
        foreach ($name in 'New-TestCounts', 'Get-CtestCounts') {
            $definition = $ast.Find({
                param($node)
                $node -is [System.Management.Automation.Language.FunctionDefinitionAst] -and $node.Name -eq $name
            }, $false)
            . ([scriptblock]::Create($definition.Extent.Text))
        }
    }

    It 'counts skipped tests separately with both CTest summary formats' -ForEach @(
        @{ Summary = '100% tests passed out of 7'; Passed = 6; Failed = 0 }
        @{ Summary = '100% tests passed, 0 tests failed out of 7'; Passed = 6; Failed = 0 }
        @{ Summary = '86% tests passed, 1 tests failed out of 7'; Passed = 5; Failed = 1 }
    ) {
        $counts = Get-CtestCounts @(
            '7/7 Test #7: win32-cli-fallback-integration ...........***Skipped   0.01 sec'
            $Summary
            '  7 - win32-cli-fallback-integration (Skipped)'
        )
        $counts.Passed | Should -Be $Passed
        $counts.Failed | Should -Be $Failed
        $counts.Skipped | Should -Be 1
    }
}

Describe 'Local Visual Studio generator selection' {

    It 'prefers Visual Studio 2026 before Visual Studio 2022 for local builds' {
        Assert-BuildMatches $global:BuildTestsScriptContent "@\('Visual Studio 18 2026', 'Visual Studio 17 2022'\)"
        Assert-BuildMatches $global:BuildTestsTestScriptContent "@\('Visual Studio 18 2026', 'Visual Studio 17 2022'\)"
    }

    It 'does not pin Win32 CI to Visual Studio 2022' {
        Assert-BuildNotMatches $global:BuildTestsWin32WorkflowContent 'Visual Studio 17 2022'
    }

    It 'lets test.ps1 select the installed generator by default' {
        $parameters = [scriptblock]::Create($global:BuildTestsBuildAndTestContent).Ast.ParamBlock.Parameters
        ($parameters | Where-Object { $_.Name.VariablePath.UserPath -eq 'Win32Generator' }).DefaultValue.Value | Should -BeNullOrEmpty
    }
}

Describe 'PR test workflow coverage' {

    It 'runs Win32 CI through the shared test script' {
        Assert-BuildMatches $global:BuildTestsWin32WorkflowContent '\./test\.ps1 win32 -Configuration Release'
    }

    It 'runs Pester tests on pull requests' {
        Assert-BuildMatches $global:BuildTestsPowershellWorkflowContent 'pull_request:'
        Assert-BuildMatches $global:BuildTestsPowershellWorkflowContent '\./test\.ps1 pester'
    }

    It 'runs engine conformance with the terminal workflow on pull requests' {
        Assert-BuildMatches $global:BuildTestsEngineConformanceWorkflowContent 'pull_request:'
        Assert-BuildMatches $global:BuildTestsEngineConformanceWorkflowContent '\./tests/Run-EngineConformance\.ps1\s+-IncludeTui\b'
    }
}

Describe 'Local build-and-test CI coverage' {

    It 'runs build.ps1 check so formatting and coverage gates fail locally' {
        Assert-BuildMatches $global:BuildTestsBuildAndTestContent "build\.ps1'\) check -Configuration"
    }

    It 'runs test.ps1 all so Pester, Win32, and conformance suites fail locally' {
        Assert-BuildMatches $global:BuildTestsBuildAndTestContent "test\.ps1'\) all -Configuration"
    }
}

Describe 'Win32 LogQso shadowing regression (WIN32-BUG-1)' {

    It 'declares exactly one CLI command buffer in LogQso' {
        Assert-BuildEquals ([regex]::Matches($global:BuildTestsLogQsoBody, '\bchar\s+cmd\s*\[[^\]\r\n]*\]\s*[=;]').Count) 1
    }
}
