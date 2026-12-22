#requires -Version 7.4
[CmdletBinding()]
param([switch] $Screenshots)

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'
if (!$IsWindows -or [Runtime.InteropServices.RuntimeInformation]::ProcessArchitecture -ne 'X64') {
    throw 'Build the Windows release with x64 PowerShell on Windows.'
}

$root = Split-Path -Parent $PSScriptRoot
$results = Join-Path $root "artifacts/tests/$([guid]::NewGuid().ToString('N'))"
$originalData = $env:TENTTIMER_DATA_DIR
$originalScreens = $env:TENTTIMER_TEST_ARTIFACTS
$originalTestTelemetry = $env:TESTINGPLATFORM_TELEMETRY_OPTOUT
Push-Location -LiteralPath $root
try {
    $env:TESTINGPLATFORM_TELEMETRY_OPTOUT = '1'
    $env:TENTTIMER_DATA_DIR = Join-Path $results 'profile'
    $env:TENTTIMER_TEST_ARTIFACTS = if ($Screenshots) { Join-Path $results 'screens' } else { $null }
    & (Join-Path $PSScriptRoot 'Sync-Version.ps1') -Check
    $solution = 'TentTimer.slnx'
    dotnet restore $solution --locked-mode --configfile nuget.config -m:1 -nr:false -p:TreatWarningsAsErrors=true
    if ($LASTEXITCODE -ne 0) { throw 'Locked restore failed. Review the dependency versions and lock files.' }
    dotnet build $solution -c Release --no-restore -m:1 -nr:false -p:UseSharedCompilation=false -p:TreatWarningsAsErrors=true
    if ($LASTEXITCODE -ne 0) { throw 'Release build failed.' }

    # Give each test assembly an unambiguous results file, even if two finish in the same second.
    $projects = ([xml](Get-Content -Raw -LiteralPath $solution)).SelectNodes("//Project[starts-with(@Path,'tests/')]")
    if ($projects.Count -eq 0) { throw 'No test projects in the solution.' }
    $passed = 0
    foreach ($project in $projects) {
        $name = [IO.Path]::GetFileNameWithoutExtension($project.Path)
        dotnet test --project $project.Path -c Release --no-build --no-restore `
            --results-directory $results --timeout 8m --report-trx --report-trx-filename "$name.trx"
        if ($LASTEXITCODE -ne 0) { throw "Test command failed for $name." }
        $report = [xml](Get-Content -Raw -LiteralPath (Join-Path $results "$name.trx"))
        $counts = $report.TestRun.ResultSummary.Counters
        if ([int]$counts.total -eq 0 -or [int]$counts.passed -ne [int]$counts.total) {
            throw "Incomplete test run for $name."
        }
        $passed += [int]$counts.passed
    }
    Write-Host "$passed tests passed. Results in $results"
}
finally {
    $env:TESTINGPLATFORM_TELEMETRY_OPTOUT = $originalTestTelemetry
    $env:TENTTIMER_TEST_ARTIFACTS = $originalScreens
    $env:TENTTIMER_DATA_DIR = $originalData
    Pop-Location
}
