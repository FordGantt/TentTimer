#Requires -Version 7.2
<#
.SYNOPSIS
Builds the Windows x64 application and its self-contained installer.
.DESCRIPTION
Run from a native x64 Rust shell with MinGW-w64 (gcc and Binutils) or the
Visual Studio x64 developer tools (including Windows SDK rc.exe). Cargo
chooses the target directory. Use -Test to run the locked workspace tests.
#>
[CmdletBinding()]
param(
    [switch]$Test,
    [ValidateNotNullOrEmpty()][string]$Tag
)

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'
if (-not $IsWindows -or -not [Environment]::Is64BitProcess) {
    throw 'Use 64-bit PowerShell 7 on Windows.'
}
$root = [IO.Path]::GetFullPath((Join-Path $PSScriptRoot '..\..'))

function Invoke-TentTimerBuild([string]$Package, [string]$Binary, [string]$PackageId) {
    # The executable reported by Cargo also covers CARGO_TARGET_DIR, custom
    # build.target and target-specific output layouts.
    $lines = & cargo.exe build --locked --release -p $Package --bin $Binary --message-format=json-render-diagnostics
    if ($LASTEXITCODE -ne 0) { throw "Failed to build $Package." }
    $buildOutput = $null
    $artifacts = @(foreach ($line in $lines) {
        $message = ConvertFrom-Json -InputObject $line
        if ($message.reason -ceq 'build-script-executed' -and $message.package_id -ceq $PackageId) {
            $buildOutput = $message.out_dir
        }
        if ($message.reason -ceq 'compiler-artifact' -and $message.package_id -ceq $PackageId -and
            $message.target.name -ceq $Binary -and
            'bin' -cin $message.target.kind -and $message.executable) {
            $message.executable
        }
    })
    if ($artifacts.Count -ne 1 -or -not [IO.File]::Exists($artifacts[0])) {
        throw "Expected one Cargo executable for $Package."
    }
    return [pscustomobject]@{ Executable = $artifacts[0]; Output = $buildOutput }
}

# Cargo links a complete GUI wizard that contains only the expected payload
# lengths and hashes. Add the compressed payload after the executable, so
# Uninstall.exe can be an exact copy of the original smaller, linked file.
function New-TentTimerPackage([string]$Wizard, [string]$Output) {
    $payloadFile = Join-Path $Output 'payload.bin'
    $stub = [IO.File]::ReadAllBytes($Wizard)
    $payload = [IO.File]::ReadAllBytes($payloadFile)
    if ($stub.Length % 8 -ne 0 -or $payload.Length % 8 -ne 0) {
        throw 'The wizard and overlay must both be 8-byte aligned.'
    }
    $proof = [Convert]::ToHexString([Security.Cryptography.SHA256]::HashData($stub)).ToLowerInvariant()
    $memory = [IO.MemoryStream]::new()
    try {
        $memory.Write($stub)
        $memory.Write([Text.Encoding]::ASCII.GetBytes($proof))
        $memory.Write($payload)
        $bytes = $memory.ToArray()
    } finally {
        $memory.Dispose()
    }
    $hash = [Convert]::ToHexString([Security.Cryptography.SHA256]::HashData($bytes))
    $path = Join-Path $Output "bundle-$($hash.Substring(0,16)).exe"
    if (-not [IO.File]::Exists($path)) {
        $file = [IO.File]::Open($path, 'CreateNew', 'Write', 'None')
        try {
            $file.Write($bytes)
            $file.Flush($true)
        } finally {
            $file.Dispose()
        }
    }
    if (([IO.File]::GetAttributes($path) -band [IO.FileAttributes]::ReparsePoint) -or
        (Get-FileHash -LiteralPath $path -Algorithm SHA256).Hash -cne $hash) {
        throw 'The assembled package does not match the linked wizard and payload.'
    }
    return $path
}

function Assert-TentTimerProgram([string]$Path, [string]$Version, [string]$OriginalName) {
    $info = [Diagnostics.FileVersionInfo]::GetVersionInfo($Path)
    $internal = if ($OriginalName -ceq 'TentTimer.exe') { 'TentTimer' } else { 'TentTimer.Setup' }
    if ($info.FileVersion -cne "$Version.0" -or $info.InternalName -cne $internal -or
        $info.CompanyName -cne 'FordGantt' -or $info.ProductName -cne 'TentTimer' -or
        $info.ProductVersion -cne $Version -or $info.OriginalFilename -cne $OriginalName) {
        throw "Product metadata mismatch in $Path."
    }

    # GNU tools may supply a second default manifest. Reject a merged table
    # instead of shipping an app with ambiguous elevation or DPI behavior.
    $image = [Text.Encoding]::Latin1.GetString([IO.File]::ReadAllBytes($Path))
    # A MinGW runtime on the runner PATH can hide an external dependency.
    # Inspect imports, not raw strings: Rust can embed fallback DLL names.
    if ('host: x86_64-pc-windows-gnu' -cin $compiler) {
        $imports = & objdump.exe -p $Path
        if ($LASTEXITCODE -ne 0) { throw "Cannot inspect imports for $OriginalName." }
        if ($imports -match '^\s*DLL Name:\s+(libgcc_s_[a-z0-9_]+-\d+|libstdc\+\+-\d+|libwinpthread-\d+)\.dll\s*$') {
            throw "Unexpected MinGW runtime dependency in $OriginalName. Use static runtime linkage."
        }
    }
    $tag = '<requestedExecutionLevel'
    if ($image.IndexOf($tag, [StringComparison]::Ordinal) -ne $image.LastIndexOf($tag, [StringComparison]::Ordinal) -or
        !$image.Contains('<requestedExecutionLevel level="asInvoker" uiAccess="false"') -or
        !$image.Contains(('name="FordGantt.' + $internal + '"')) -or !$image.Contains('>PerMonitorV2<')) {
        throw "Missing or conflicting application manifest in $Path."
    }
    $reader = [IO.BinaryReader]::new([IO.File]::OpenRead($Path))
    try {
        if ($reader.ReadUInt16() -ne 0x5a4d) { throw "Missing DOS header in $Path." }
        $reader.BaseStream.Position = 0x3c
        $offset = $reader.ReadUInt32()
        $reader.BaseStream.Position = $offset
        if ($reader.ReadUInt32() -ne 0x4550 -or $reader.ReadUInt16() -ne 0x8664) {
            throw "Expected Windows x64 in $Path."
        }
        $reader.BaseStream.Position = $offset + 24
        if ($reader.ReadUInt16() -ne 0x20b) { throw "Expected PE32+ in $Path." }
        $reader.BaseStream.Position = $offset + 24 + 68
        if ($reader.ReadUInt16() -ne 2) { throw "Expected a GUI executable in $Path." }
    } finally {
        $reader.Dispose()
    }
}

# Use Cargo's unit-separated form so one --remap-path-prefix argument can
# contain spaces. Cargo gives it priority over ordinary whitespace flags.
# rustc applies the last matching prefix, so list more specific roots last.
function Set-TentTimerSourceMappings([object]$Metadata) {
    $homePath = [Environment]::GetFolderPath('UserProfile')
    $cargoPath = if ($env:CARGO_HOME) { $env:CARGO_HOME } else { Join-Path $homePath '.cargo' }
    $locations = [ordered]@{
        user = $homePath
        cargo = $cargoPath
        source = $root
        workspace = $Metadata.workspace_root
        target = $Metadata.target_directory
    }
    if ($env:RUSTUP_HOME) { $locations.rustup = $env:RUSTUP_HOME }
    if ($env:CARGO_BUILD_BUILD_DIR) { $locations.output = $env:CARGO_BUILD_BUILD_DIR }
    $locations.sysroot = & rustc.exe --print sysroot
    if ($LASTEXITCODE -ne 0) { throw 'Unable to resolve rustc sysroot.' }
    $map = @{}
    foreach ($pair in $locations.GetEnumerator()) {
        if (!$pair.Value) { continue }
        $path = [IO.Path]::TrimEndingDirectorySeparator([IO.Path]::GetFullPath($pair.Value, $root))
        if ($path -eq [IO.Path]::GetPathRoot($path)) { throw 'Use a subdirectory for build files.' }
        $map[$path] = $pair.Key
    }
    $unit = [char]31
    $flags = [Collections.Generic.List[string]]::new()
    if ($null -ne $env:CARGO_ENCODED_RUSTFLAGS) {
        if ($env:CARGO_ENCODED_RUSTFLAGS) {
            $flags.AddRange($env:CARGO_ENCODED_RUSTFLAGS.Split($unit))
        }
    } elseif ($env:RUSTFLAGS) {
        $flags.AddRange([string[]]($env:RUSTFLAGS.Trim() -split '\s+'))
    }
    foreach ($path in ($map.Keys | Sort-Object Length)) {
        $flags.Add("--remap-path-prefix=$path=tt/$($map[$path])")
    }
    $env:CARGO_ENCODED_RUSTFLAGS = $flags -join $unit
    return $map.Keys
}

# Scan uncompressed payload inputs as well as the final PE images. Latin-1
# preserves every byte offset, including unaligned UTF-16 strings in a PE.
function Assert-TentTimerSourcePrivacy([string]$File, [string[]]$Roots) {
    $binary = [Text.Encoding]::Latin1.GetString([IO.File]::ReadAllBytes($File))
    foreach ($encoding in @([Text.Encoding]::UTF8, [Text.Encoding]::Unicode)) {
        foreach ($directory in $Roots) {
            foreach ($path in @($directory, $directory.Replace('\','/'), $directory.Replace('\','\\'))) {
                $needle = [Text.Encoding]::Latin1.GetString($encoding.GetBytes($path))
                if ($binary.Contains($needle, [StringComparison]::OrdinalIgnoreCase)) {
                    throw "A local directory is embedded in $([IO.Path]::GetFileName($File)). Use the remapped release build."
                }
            }
        }
    }
}

$oldEncodedFlags = $env:CARGO_ENCODED_RUSTFLAGS
$oldApp = $env:TT_SETUP_APP
$oldNotice = $env:TT_SETUP_NOTICE
Push-Location -LiteralPath $root
try {
    $env:TT_SETUP_APP = $null
    $env:TT_SETUP_NOTICE = $null
    $compiler = & rustc.exe -vV
    if ($LASTEXITCODE -ne 0) { throw 'Unable to identify the Rust toolchain.' }
    $compiler | Out-Host
    if ('host: x86_64-pc-windows-gnu' -cin $compiler) {
        $resourceTool = if ($env:WINDRES) { $env:WINDRES } else { 'windres.exe' }
        $null = Get-Command -Name $resourceTool -CommandType Application
        if ($env:GITHUB_ACTIONS -eq 'true') {
            # Record the actual hosted image and tool versions. The image
            # inventory advertises GCC but tests only part of Binutils.
            "Image $env:ImageVersion, PowerShell $($PSVersionTable.PSVersion)" | Out-Host
            foreach ($tool in @('gcc.exe', 'ld.exe', 'dlltool.exe', 'objdump.exe', $resourceTool)) {
                $native = Get-Command -Name $tool -CommandType Application | Select-Object -First 1
                $output = & $native.Source --version
                if ($LASTEXITCODE -ne 0) { throw "Unavailable native tool $tool." }
                @($output)[0] | Out-Host
            }
        }
        $machine = & gcc.exe -dumpmachine
        if ($LASTEXITCODE -ne 0 -or $machine -cne 'x86_64-w64-mingw32') {
            throw 'Put the x64 MinGW-w64 bin directory on PATH.'
        }
    } elseif ('host: x86_64-pc-windows-msvc' -cin $compiler) {
        $null = Get-Command -Name rc.exe -CommandType Application
    } else {
        throw 'Expected native x86_64-pc-windows-gnu or x86_64-pc-windows-msvc Rust.'
    }
    $json = & cargo.exe metadata --locked --format-version=1 --no-deps
    if ($LASTEXITCODE -ne 0) { throw 'Unable to read Cargo workspace metadata.' }
    $metadata = ConvertFrom-Json -InputObject ($json -join '')
    if ('host: x86_64-pc-windows-gnu' -cin $compiler -and $metadata.target_directory -cmatch '[^\x00-\x7F]') {
        Write-Warning 'Some MinGW dlltool versions fail on non-ASCII build paths. If linking fails, set CARGO_TARGET_DIR to a short local ASCII path. Setup accepts Unicode installation paths.'
    }
    $app = @($metadata.packages | Where-Object name -CEQ 'tt-app')
    $setup = @($metadata.packages | Where-Object name -CEQ 'tt-setup')
    if ($app.Count -ne 1 -or $setup.Count -ne 1 -or
        $app[0].version -cne $setup[0].version -or
        $app[0].version -cnotmatch '\A(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)\z') {
        throw 'Expected tt-app and tt-setup to share one stable X.Y.Z workspace version.'
    }
    $version = $app[0].version
    if ($Tag -and $Tag -cne "v$version") { throw "Expected the exact tag v$version." }
    if ($Test) {
        & cargo.exe test --locked --workspace | Out-Host
        if ($LASTEXITCODE -ne 0) { throw 'Workspace tests failed.' }
    }

    $sourceRoots = @(Set-TentTimerSourceMappings $metadata)
    $program = (Invoke-TentTimerBuild 'tt-app' 'TentTimer' $app[0].id).Executable
    Assert-TentTimerProgram $program $version 'TentTimer.exe'
    Assert-TentTimerSourcePrivacy $program $sourceRoots
    foreach ($relative in @('LICENSE', 'NOTICE', 'docs\README-portable.txt')) {
        Assert-TentTimerSourcePrivacy (Join-Path $root $relative) $sourceRoots
    }
    $env:TT_SETUP_APP = $program
    $env:TT_SETUP_NOTICE = Join-Path $root 'NOTICE'
    $wizard = Invoke-TentTimerBuild 'tt-setup' 'tt-setup' $setup[0].id
    $installer = New-TentTimerPackage $wizard.Executable $wizard.Output
    Assert-TentTimerProgram $installer $version "TentTimer-v$version-Setup-x64.exe"
    Assert-TentTimerSourcePrivacy $wizard.Executable $sourceRoots
    Assert-TentTimerSourcePrivacy $installer $sourceRoots
    [pscustomobject]@{
        Version = $version
        Application = $program
        Installer = $installer
        Uninstaller = $wizard.Executable
    }
} finally {
    $env:CARGO_ENCODED_RUSTFLAGS = $oldEncodedFlags
    $env:TT_SETUP_APP = $oldApp
    $env:TT_SETUP_NOTICE = $oldNotice
    Pop-Location
}
