#requires -Version 7.4
# Create review artifacts only. This script never tags, signs, pushes or publishes a release.
[CmdletBinding()]
param([ValidateNotNullOrEmpty()][string] $Tag)

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
$props = [xml](Get-Content -LiteralPath (Join-Path $root 'Directory.Build.props') -Raw)
$product = [string]$props.Project.PropertyGroup[0].Product
$version = [string]$props.Project.PropertyGroup[0].Version
$author = [string]$props.Project.PropertyGroup[0].Company
if ($product -cne 'TentTimer' -or !$author -or $version -cnotmatch '\A[0-9]+\.[0-9]+\.[0-9]+\z' -or
    $props.SelectNodes('/Project/PropertyGroup/Version').Count -ne 1) {
    throw 'Invalid product metadata in Directory.Build.props.'
}
if ($PSBoundParameters.ContainsKey('Tag') -and $Tag -cne "v$version") {
    throw "Tag must equal v$version."
}

$main = "$product.exe"
$rid = 'win-x64'
$outputs = [ordered]@{
    "$product-$rid-Portable.zip" = "$product-v$version-Windows-x64.zip"
    "$product-$rid-Setup.exe" = "$product-v$version-Setup-x64.exe"
}
$artifacts = Join-Path $root 'artifacts'
$release = Join-Path $artifacts 'release'
$work = Join-Path $artifacts "pack-$([guid]::NewGuid().ToString('N'))"
$publish = Join-Path $work 'publish'
$payload = Join-Path $work 'payload'

function Assert-ReleaseDirectory {
    foreach ($path in $artifacts, $release) {
        if ((Test-Path -LiteralPath $path) -and
            ((Get-Item -Force -LiteralPath $path).Attributes -band [IO.FileAttributes]::ReparsePoint)) {
            throw "Refusing redirected output directory: $path"
        }
    }
    if (Test-Path -LiteralPath $release) {
        foreach ($file in Get-ChildItem -Force -LiteralPath $release) {
            if ($file.PSIsContainer -or ($file.Attributes -band [IO.FileAttributes]::ReparsePoint) -or
                ($file.Name -cnotin $outputs.Values -and $file.Name -cne 'SHA256SUMS.txt')) {
                throw "Move previous releases and unrelated files out of $release before packaging."
            }
        }
    }
}

function Assert-AppArchive([string] $Path, [string] $Prefix, [string[]] $ExtraFiles) {
    $zip = [IO.Compression.ZipFile]::OpenRead($Path)
    try {
        $expected = [Collections.Generic.HashSet[string]]::new([StringComparer]::Ordinal)
        foreach ($name in $ExtraFiles) { [void]$expected.Add($name) }
        foreach ($file in Get-ChildItem -LiteralPath $publish -File -Recurse) {
            $relative = [IO.Path]::GetRelativePath($publish, $file.FullName).Replace('\', '/')
            # Velopack omits this .NET dump utility and native debug symbols from both packages.
            if ($relative -cin 'createdump.exe', 'libHarfBuzzSharp.pdb', 'libSkiaSharp.pdb') { continue }
            $entry = $zip.GetEntry("$Prefix$relative")
            if (!$entry) { throw "Missing application file: $relative" }
            [void]$expected.Add($entry.FullName)
            $stream = $entry.Open()
            try {
                if ((Get-FileHash -InputStream $stream -Algorithm SHA256).Hash -cne
                    (Get-FileHash -LiteralPath $file.FullName -Algorithm SHA256).Hash) {
                    throw "Mismatched application file: $relative"
                }
            }
            finally { $stream.Dispose() }
        }
        foreach ($entry in $zip.Entries) {
            if (!$expected.Remove($entry.FullName)) { throw "Unexpected or duplicate entry: $($entry.FullName)" }
            if ($entry.FullName -match '(^|/)(settings\.json|schedules\.json|history\.json|.*\.(log|pdb|pfx|trx))$') {
                throw "Unexpected private file: $($entry.FullName)"
            }
        }
        if ($expected.Count) { throw "Missing package components: $($expected -join ', ')" }
    }
    finally { $zip.Dispose() }
}

# The pinned Velopack tool appends the complete NuGet payload to the unsigned setup stub.
function Assert-SetupPayload([string] $Setup, [string] $Package) {
    $size = (Get-Item -LiteralPath $Package).Length
    $stream = [IO.File]::OpenRead($Setup)
    try {
        if ($size -le 0 -or $stream.Length -le $size) { throw 'Invalid setup size.' }
        [void]$stream.Seek(-$size, [IO.SeekOrigin]::End)
        if ((Get-FileHash -InputStream $stream -Algorithm SHA256).Hash -cne
            (Get-FileHash -LiteralPath $Package -Algorithm SHA256).Hash) {
            throw 'The installer does not contain the reviewed application package.'
        }
    }
    finally { $stream.Dispose() }
}

$createdWork = $false
Assert-ReleaseDirectory
Push-Location -LiteralPath $root
try {
    & (Join-Path $PSScriptRoot 'Build.ps1')
    dotnet tool restore --configfile nuget.config
    if ($LASTEXITCODE -ne 0) { throw 'Failed to restore the local Velopack tool.' }

    # Keep publish intermediates separate from the symbol-bearing assemblies used by tests.
    New-Item -Path $work -ItemType Directory | Out-Null
    $createdWork = $true
    $appProject = 'src/TentTimer.App/TentTimer.App.csproj'
    $build = Join-Path $work 'build'
    # The app declares win-x64. A global restore RID would also change library lock files.
    dotnet restore $appProject --artifacts-path $build --locked-mode --configfile nuget.config -m:1 -nr:false -p:TreatWarningsAsErrors=true
    if ($LASTEXITCODE -ne 0) { throw 'Failed to restore the isolated publish tree.' }
    $publishArgs = @('publish', $appProject, '-c', 'Release', '-r', $rid,
        '--artifacts-path', $build, '--no-restore', '--self-contained', 'true', '-o', $publish, '-m:1', '-nr:false',
        '-p:UseSharedCompilation=false', '-p:TreatWarningsAsErrors=true', '-p:TentTimerRepository=',
        '-p:DebugType=None', '-p:DebugSymbols=false')
    dotnet @publishArgs
    if ($LASTEXITCODE -ne 0) { throw 'Failed to publish the self-contained Windows app.' }
    $meta = (Get-Item -LiteralPath (Join-Path $publish $main)).VersionInfo
    if ($meta.ProductVersion -cne $version -or $meta.FileVersion -cne "$version.0" -or
        $meta.CompanyName -cne $author -or $meta.ProductName -cne $product -or
        $meta.InternalName -cne $product -or $meta.OriginalFilename -cne $main -or $meta.FileDescription -cne $product) {
        throw 'Windows host metadata does not match the project.'
    }
    & (Join-Path $PSScriptRoot 'Verify-Notices.ps1') -PublishDir $publish

    $packArgs = @('pack', '--packId', $product, '--packVersion', $version, '--packDir', $publish,
        '--packTitle', $product, '--packAuthors', $author, '--channel', $rid, '--runtime', $rid,
        '--outputDir', $payload, '--mainExe', $main, '--icon', (Join-Path $root 'assets/icons/tenttimer.ico'),
        '--shortcuts', 'Desktop,StartMenuRoot')
    dotnet tool run vpk -- @packArgs
    if ($LASTEXITCODE -ne 0) { throw 'Velopack failed.' }
    Assert-AppArchive (Join-Path $payload "$product-$rid-Portable.zip") 'current/' @(
        '.portable', $main, 'Update.exe', 'current/sq.version')
    $package = Join-Path $payload "$product-$version-$rid-full.nupkg"
    Assert-AppArchive $package 'lib/app/' @(
        '[Content_Types].xml', 'setup.ico', "$product.nuspec", '_rels/.rels', 'lib/app/sq.version',
        'lib/app/Squirrel.exe', "lib/app/$($product)_ExecutionStub.exe")
    Assert-SetupPayload (Join-Path $payload "$product-$rid-Setup.exe") $package
    Assert-ReleaseDirectory
    [void][IO.Directory]::CreateDirectory($release)
    $checksums = foreach ($file in $outputs.GetEnumerator()) {
        $source = Join-Path $payload $file.Key
        $dest = Join-Path $release $file.Value
        if ((Get-Item -LiteralPath $source).Length -eq 0) { throw "Empty package: $source" }
        Copy-Item -LiteralPath $source -Destination $dest -Force
        $hash = (Get-FileHash -LiteralPath $dest -Algorithm SHA256).Hash
        if ($hash -cne (Get-FileHash -LiteralPath $source -Algorithm SHA256).Hash) { throw "Copy failed: $dest" }
        "$($hash.ToLowerInvariant())  $($file.Value)"
    }
    [IO.File]::WriteAllText((Join-Path $release 'SHA256SUMS.txt'), ($checksums -join "`n") + "`n", [Text.Encoding]::ASCII)
    Write-Host "Local review artifacts are in $release"
}
finally {
    Pop-Location
    # Never remove arbitrary output directories, user data or redirected trees.
    if ($createdWork -and (Test-Path -LiteralPath $work -PathType Container) -and
        (Resolve-Path -LiteralPath $work).ProviderPath -ceq $work -and
        [IO.Path]::GetDirectoryName($work) -ceq $artifacts -and
        [IO.Path]::GetFileName($work) -cmatch '\Apack-[0-9a-f]{32}\z' -and
        !((Get-Item -LiteralPath $artifacts).Attributes -band [IO.FileAttributes]::ReparsePoint) -and
        !((Get-Item -LiteralPath $work).Attributes -band [IO.FileAttributes]::ReparsePoint) -and
        !(Get-ChildItem -LiteralPath $work -Force -Recurse -Attributes ReparsePoint | Select-Object -First 1)) {
        Remove-Item -LiteralPath $work -Force -Recurse
    }
}
