#Requires -Version 7.2
<#
.SYNOPSIS
Builds and verifies a local TentTimer release candidate. No publishing.
.EXAMPLE
pwsh -NoProfile -File scripts/rust/package.ps1 -Test -VerifyInstallation -Tag v2.0.0 -OutputDirectory D:\Builds\TentTimer-2.0.0
#>
[CmdletBinding()]
param(
    [switch]$Test,
    [switch]$VerifyInstallation,
    [ValidateNotNullOrEmpty()][string]$Tag,
    [ValidateNotNullOrEmpty()][string]$OutputDirectory
)

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'
$root = [IO.Path]::GetFullPath((Join-Path $PSScriptRoot '..\..'))

function Assert-TentTimerDestination([string]$Directory) {
    if ($Directory -cnotmatch '\A[a-zA-Z]:\\.' -or [IO.File]::Exists($Directory)) {
        throw 'Choose a dedicated local output directory.'
    }
    $item = [IO.DirectoryInfo]::new($Directory)
    while ($null -ne $item) {
        if ($item.Exists -and ($item.Attributes -band [IO.FileAttributes]::ReparsePoint)) {
            throw "Output directory is redirected at $($item.FullName)."
        }
        $item = $item.Parent
    }
    if ([IO.Directory]::Exists($Directory) -and
        @(Get-ChildItem -LiteralPath $Directory -Force).Count -ne 0) {
        throw "Output directory must be new or empty. Existing files were preserved in $Directory."
    }
}

function Write-TentTimerArtifact([string]$Path, [byte[]]$Bytes) {
    $file = [IO.File]::Open($Path, 'CreateNew', 'Write', 'None')
    try {
        $file.Write($Bytes, 0, $Bytes.Length)
        $file.Flush($true)
    } finally {
        $file.Dispose()
    }
    $digest = [Convert]::ToHexString([Security.Cryptography.SHA256]::HashData($Bytes))
    if ((Get-FileHash -LiteralPath $Path -Algorithm SHA256).Hash -cne $digest) {
        throw "Read-back verification failed for $Path."
    }
    return $digest.ToLowerInvariant()
}

function Invoke-TentTimerVerification([string]$Program, [string[]]$Arguments) {
    $start = [Diagnostics.ProcessStartInfo]::new($Program)
    $start.WorkingDirectory = [IO.Path]::GetDirectoryName($Program)
    $start.UseShellExecute = $false
    $start.CreateNoWindow = $true
    $start.WindowStyle = 'Hidden'
    $start.RedirectStandardError = $true
    foreach ($argument in $Arguments) { $start.ArgumentList.Add($argument) }
    $child = [Diagnostics.Process]::Start($start)
    try {
        $diagnostic = $child.StandardError.ReadToEndAsync()
        if (-not $child.WaitForExit(120000)) { throw "Timed out running $($Arguments[0])." }
        if ($child.ExitCode -ne 0) { throw "Failed $($Arguments[0]). $($diagnostic.Result)" }
    } finally {
        $child.Dispose()
    }
}

# Test the exact pair in a fresh Cargo-owned folder. Exercise real files, shell
# link serialization, private profile migration and the hidden wizard with an
# in-memory registry. No live settings, power plans or installed app launches.
function Test-TentTimerInstallation([string]$Application, [string]$Setup, [string]$Zip) {
    $values = @{
        TT_SETUP_APP = $Application
        TT_SETUP_NOTICE = Join-Path $root 'NOTICE'
        TT_SETUP_TEST_INSTALLER = $Setup
        TT_SETUP_TEST_ZIP = $Zip
    }
    $saved = @{}
    Push-Location -LiteralPath $root
    try {
        foreach ($item in $values.GetEnumerator()) {
            $saved[$item.Key] = [Environment]::GetEnvironmentVariable($item.Key)
            [Environment]::SetEnvironmentVariable($item.Key, $item.Value)
        }
        $measure = 'scenarios::measure_installed_size'
        $wizard = 'ui::preview::candidate_install_import_keep_reinstall_then_confirm_purge'
        $lines = & cargo.exe test --locked -p tt-setup -- --ignored --exact --nocapture --test-threads=1 $measure $wizard
        $exit = $LASTEXITCODE
        $lines | ForEach-Object { Write-Host $_ }
        if ($exit -ne 0 -or
            ($lines -join [Environment]::NewLine) -cnotmatch 'test result: ok\. 2 passed; 0 failed;' -or
            ($lines -join [Environment]::NewLine) -cnotmatch 'TT_INSTALL_MEASURE=\{') {
            throw 'The installation measurement and isolated wizard checks must both pass.'
        }
    } finally {
        foreach ($item in $saved.GetEnumerator()) {
            [Environment]::SetEnvironmentVariable($item.Key, $item.Value)
        }
        Pop-Location
    }
}

if ($OutputDirectory) {
    $OutputDirectory = $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($OutputDirectory)
    Assert-TentTimerDestination $OutputDirectory
}
$buildOptions = @{ Test = $Test }
if ($Tag) { $buildOptions.Tag = $Tag }
$build = & (Join-Path $PSScriptRoot 'build.ps1') @buildOptions
$version = $build.Version
if (-not $OutputDirectory) { $OutputDirectory = Join-Path $root "artifacts\rust-v2\v$version" }
Assert-TentTimerDestination $OutputDirectory

$utf8 = [Text.UTF8Encoding]::new($false, $true)
$notice = Join-Path $root 'NOTICE'
$readme = [IO.File]::ReadAllText((Join-Path $root 'docs\README-portable.txt'), $utf8)
$readme = $readme.Replace('@VERSION@', $version) -replace '\r\n?|\n', "`r`n"
if (-not $readme.StartsWith("TentTimer v$version  |  FordGantt  |  Windows 11 x64`r`n", [StringComparison]::Ordinal)) {
    throw "The first line of docs/README-portable.txt must match v$version."
}
$readme = $readme.TrimEnd([char[]]"`r`n") + "`r`n"

# No staging directory scan. The runtime updater accepts these five names
# directly at the archive root and verifies the native x64 image and marker.
$files = [ordered]@{
    'TentTimer.exe' = [IO.File]::ReadAllBytes($build.Application)
    'TentTimer.portable' = [Text.Encoding]::ASCII.GetBytes("TentTimer portable v2`n")
    'README.txt' = $utf8.GetBytes([char]0xfeff + $readme)
    'LICENSE.txt' = [IO.File]::ReadAllBytes((Join-Path $root 'LICENSE'))
    'NOTICE.txt' = [IO.File]::ReadAllBytes($notice)
}
$memory = [IO.MemoryStream]::new()
try {
    $archive = [IO.Compression.ZipArchive]::new($memory, 'Create', $true, $utf8)
    try {
        foreach ($file in $files.GetEnumerator()) {
            $entry = $archive.CreateEntry($file.Key, [IO.Compression.CompressionLevel]::Optimal)
            $entry.LastWriteTime = [DateTimeOffset]::new(2000, 1, 1, 0, 0, 0, [TimeSpan]::Zero)
            $entry.ExternalAttributes = 0
            $stream = $entry.Open()
            try {
                $stream.Write($file.Value, 0, $file.Value.Length)
            } finally {
                $stream.Dispose()
            }
        }
    } finally {
        $archive.Dispose()
    }
    $portable = $memory.ToArray()
} finally {
    $memory.Dispose()
}

$setupName = "TentTimer-v$version-Setup-x64.exe"
$zipName = "TentTimer-v$version-Portable-x64.zip"
$setupPath = Join-Path $OutputDirectory $setupName
$zipPath = Join-Path $OutputDirectory $zipName
$checksumPath = Join-Path $OutputDirectory 'SHA256SUMS.txt'
$null = [IO.Directory]::CreateDirectory($OutputDirectory)
Assert-TentTimerDestination $OutputDirectory
$setupHash = Write-TentTimerArtifact $setupPath ([IO.File]::ReadAllBytes($build.Installer))
$zipHash = Write-TentTimerArtifact $zipPath $portable

# Reopen the exact candidate files using the shipping installer's read-only
# verification commands. A failed check leaves no completed checksum list.
$setupFile = [IO.File]::OpenRead($setupPath)
try {
    $zipFile = [IO.File]::OpenRead($zipPath)
    try {
        if ((Get-FileHash -InputStream $setupFile -Algorithm SHA256).Hash -ne $setupHash -or
            (Get-FileHash -InputStream $zipFile -Algorithm SHA256).Hash -ne $zipHash) {
            throw 'A candidate changed before verification.'
        }
        Invoke-TentTimerVerification $setupPath @('--verify-package', $build.Application, $notice)
        Invoke-TentTimerVerification $build.Uninstaller @('--verify-uninstaller', $setupPath)
        Invoke-TentTimerVerification $setupPath @('--verify-portable', $zipPath, $build.Application)
        if ($VerifyInstallation) { Test-TentTimerInstallation $build.Application $setupPath $zipPath }
        $sums = "$zipHash  $zipName`n$setupHash  $setupName`n"
        $null = Write-TentTimerArtifact $checksumPath ([Text.Encoding]::ASCII.GetBytes($sums))
    } finally {
        $zipFile.Dispose()
    }
} finally {
    $setupFile.Dispose()
}
Write-Host "Verified local TentTimer v$version release candidates in $OutputDirectory"
Write-Host $sums
