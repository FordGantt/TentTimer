# Check the reviewed self-contained Windows payload before building either release artifact.
[CmdletBinding()]
param(
    [Parameter(Mandatory)]
    [ValidateNotNullOrEmpty()]
    [string] $PublishDir
)

$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
$publish = (Resolve-Path -LiteralPath $PublishDir).ProviderPath
$thirdParty = Join-Path $root 'third_party'
$inventory = Get-Content -Raw -LiteralPath (Join-Path $thirdParty 'runtime.json') | ConvertFrom-Json
$deps = Get-Content -Raw -LiteralPath (Join-Path $publish 'TentTimer.deps.json') | ConvertFrom-Json
if ($inventory.schema -ne 1 -or $inventory.target -cne 'win-x64' -or $deps.runtimeTarget.name -cnotlike '*/win-x64') {
    throw 'Expected a reviewed win-x64 inventory and a Windows x64 publish directory.'
}

function Assert-NoticeCopy([string] $Source, [string] $Destination) {
    if (!(Test-Path -LiteralPath $Destination -PathType Leaf) -or (Get-Item -LiteralPath $Source).Length -eq 0 -or
        (Get-FileHash -LiteralPath $Source -Algorithm SHA256).Hash -ne (Get-FileHash -LiteralPath $Destination -Algorithm SHA256).Hash) {
        throw "Missing or changed notice in the published application: $Destination"
    }
}

$expected = @()
$notices = @()
foreach ($component in $inventory.components) {
    if (!$component.packages -or !$component.notices) { throw "Incomplete notice mapping for $($component.name)" }
    $expected += $component.packages
    $notices += $component.notices
}
if (!$expected -or $expected.Count -ne @($expected | Sort-Object -Unique).Count) {
    throw 'The runtime inventory is empty or contains duplicate package entries.'
}
$actual = @($deps.libraries.PSObject.Properties | Where-Object { $_.Value.type -in 'package', 'runtimepack' } |
    ForEach-Object { $_.Name })
if (!$actual) { throw 'No runtime libraries found in TentTimer.deps.json.' }
$differences = Compare-Object -ReferenceObject $expected -DifferenceObject $actual -CaseSensitive
if ($differences) {
    throw "Review dependency changes and update third_party/runtime.json: $($differences.InputObject -join ', ')"
}
$tools = Get-Content -Raw -LiteralPath (Join-Path $root '.config/dotnet-tools.json') | ConvertFrom-Json
if ("Velopack/$($tools.tools.vpk.version)" -cnotin $expected) {
    throw 'Review the Velopack release tool and library versions together.'
}

foreach ($name in 'LICENSE', 'NOTICE') {
    $destination = Join-Path $publish "$name.txt"
    if (!(Test-Path -LiteralPath $destination -PathType Leaf)) { $destination = Join-Path $publish $name }
    Assert-NoticeCopy (Join-Path $root $name) $destination
}
foreach ($name in 'README.md', 'runtime.json') {
    Assert-NoticeCopy (Join-Path $thirdParty $name) (Join-Path $publish "third_party/$name")
}
$uniqueNotices = @($notices | Sort-Object -Unique)
foreach ($name in $uniqueNotices) {
    if ($name -cnotmatch '^[A-Za-z0-9][A-Za-z0-9.-]*\.txt$') { throw "Invalid license file name: $name" }
    Assert-NoticeCopy (Join-Path $thirdParty "licenses/$name") (Join-Path $publish "third_party/licenses/$name")
}
Write-Host "Notices verified for $($actual.Count) packages and runtime packs, $($uniqueNotices.Count) license and attribution files."
