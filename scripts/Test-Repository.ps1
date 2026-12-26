#requires -Version 7.4
# Inspect the Git index, not local test output. Only print file names when a check fails.
[CmdletBinding()]
param()

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
Push-Location -LiteralPath $root
try {
    $top = git rev-parse --show-toplevel
    if ($LASTEXITCODE -ne 0 -or [IO.Path]::GetFullPath($top) -ne $root) { throw 'Expected the project Git root.' }
    $index = @(git -c core.quotepath=false ls-files --stage)
    if ($LASTEXITCODE -ne 0 -or !$index.Count) { throw 'Unable to read a nonempty Git index.' }
    $files = [Collections.Generic.HashSet[string]]::new([StringComparer]::OrdinalIgnoreCase)
    $privatePath = @(
        '(^|/)(bin|obj|artifacts|TestResults|test-results|\.vs|\.idea|\.vscode|\.nuget|\.dotnet|\.ssh|\.aws|profiles|wallpapers|recordings|backups?|shutdown-audit|automation/runs|[^/]+\.runs)(/|$)'
        '(^|/)(settings\.json.*|update-check\.json.*|options\.json|presented\.json|mac-wakes\.json|schedules\.json.*|history\.json.*|theme-[a-f0-9]{32}\.json.*|presets\.dat.*|\.env(\..*)?|secrets\.json|id_rsa|id_ed25519)$'
        '\.(exe|dll|so|dylib|msi|msix|zip|rar|7z|bundle|nupkg|bak|user|lnk|log|db|dat|sqlite3?|pfx|pem|key|crt|cer|snk|p12|pdb|binlog|trx|dmp|vhdx?|iso)$'
    ) -join '|'
    foreach ($row in $index) {
        if ($row -cnotmatch '^100(644|755) [a-f0-9]+ 0\t(.+)$') { throw 'Resolve unmerged, redirected or nested Git entries.' }
        $path = $Matches[2]
        if (!$files.Add($path)) { throw "File names conflict on Windows: $path" }
        if ($path -match $privatePath) { throw "Unexpected private file or binary: $path" }
        if ($path -match '\.(png|jpe?g|ico|svg|webp|gif|bmp|tiff?|icns|psd)$' -and
            $path -cnotmatch '^assets/icons/tenttimer(\.ico|(-1024)?\.png)$|^assets/badges/(version|license|platform|languages)\.svg$|^docs/screenshots/(editor|overview|advanced|appearance|presets)-(en|zh)\.png$') {
            throw "Review image provenance and privacy before adding $path."
        }
    }

    foreach ($required in 'LICENSE', 'NOTICE', 'README.md', 'README_EN.md', 'docs/portable/README.txt', 'third_party/runtime.json',
        'src/TentTimer.App/App.axaml', 'src/TentTimer.App/Program.cs', 'TentTimer.slnx') {
        if (!$files.Contains($required)) { throw "Missing from Git: $required" }
    }
    foreach ($folder in 'src','tests') {
        foreach ($file in Get-ChildItem -LiteralPath $folder -File -Recurse -Force) {
            $path = [IO.Path]::GetRelativePath($root, $file.FullName).Replace('\', '/')
            if ($path -match '/(bin|obj|TestResults|\.vs)/') { continue }
            if ($path -match '\.(cs|csproj|proj|axaml|resx|props|targets)$|/packages\.lock\.json$|/(Locales|Localization)/.*\.json$' -and
                !$files.Contains($path)) {
                throw "Source is missing from Git: $path"
            }
        }
    }

    # Known credential formats and local Windows profile paths. Manually check unknown formats and pixels.
    $patterns = @(
        '[[:alpha:]]:[/\\]+(Users|Documents and Settings)[/\\]+[^/\\]+[/\\]'
        '-----BEGIN (RSA |OPENSSH |EC |DSA |ENCRYPTED )?PRIVATE KEY-----'
        '(gh[pousr]_[[:alnum:]]{30,}|github_pat_[[:alnum:]_]{45,}|AKIA[A-Z0-9]{16}|sk-(proj-)?[[:alnum:]_-]{32,})'
        'https?://[^[:space:]/]+:[^[:space:]/]+@'
    )
    foreach ($pattern in $patterns) {
        $findings = @(git grep --cached --name-only -I -E -e $pattern --)
        if ($LASTEXITCODE -gt 1) { throw 'Unable to inspect the Git index.' }
        if ($findings) { throw "Review potentially sensitive data in: $($findings -join ', ')" }
    }
    $null = git diff --cached --check
    if ($LASTEXITCODE -ne 0) { throw 'Review whitespace and conflict markers in staged changes.' }
    Write-Host "Checked $($files.Count) indexed files. Manual review is still required for private data and artwork."
}
finally {
    Pop-Location
}
