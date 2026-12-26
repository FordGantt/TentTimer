#requires -Version 7.4
# Only synchronize the current version labels. Historical changelog entries keep their original version.
[CmdletBinding()]
param([switch] $Check)

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
$props = [xml](Get-Content -LiteralPath (Join-Path $root 'Directory.Build.props') -Raw)
$nodes = $props.SelectNodes('/Project/PropertyGroup/Version')
if ($nodes.Count -ne 1 -or $nodes[0].InnerText -cnotmatch '\A[0-9]+\.[0-9]+\.[0-9]+\z') {
    throw 'Expected one stable Version in Directory.Build.props.'
}
$tag = 'v' + $nodes[0].InnerText
$pattern = [regex]'(?<![\w.])v[0-9]+\.[0-9]+\.[0-9]+(?![\w.])'
foreach ($relative in 'README.md', 'README_EN.md', 'SECURITY.md', 'docs/installation.md', 'docs/portable/README.txt', 'assets/badges/version.svg') {
    $path = Join-Path $root $relative
    $text = [IO.File]::ReadAllText($path)
    if (!$pattern.IsMatch($text)) { throw "Cannot find a version in $relative." }
    $next = $pattern.Replace($text, $tag)
    if ($text -cne $next) {
        if ($Check) { throw "Run scripts/Sync-Version.ps1 to update $relative to $tag." }
        [IO.File]::WriteAllText($path, $next)
        Write-Host "Updated $relative"
    }
}
Write-Host "Documentation version verified: $tag"
