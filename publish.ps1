# Publishes a new version of Control Deck. Everyone who has the app is then offered the update.
#
#   powershell -ExecutionPolicy Bypass -File publish.ps1 0.2.0
#
# It tests the app, sends the version to GitHub, waits while GitHub builds the Windows app (about
# 10 minutes), signs it and announces it. If it stops halfway, run it again.
param([Parameter(Mandatory)][ValidatePattern('^\d+\.\d+\.\d+$')][string]$Version)

$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue' # downloads are many times slower with it
Set-Location $PSScriptRoot
$page = 'https://github.com/Inderdeep-Singh02/control-deck/releases'

function Invoke-Step([string]$What, [scriptblock]$Step) {
    Write-Host $What
    & $Step
    if ($LASTEXITCODE) { throw "Stopped at: $What" }
}

function Test-Tag { [bool](git tag --list "v$Version") }

if ((git branch --show-current) -ne 'main') { throw 'Switch to the main branch first.' }
if (git status --porcelain) { throw 'Commit your changes first.' }
try { Invoke-WebRequest ($page -replace '/releases$') -UseBasicParsing | Out-Null } catch {
    throw 'Nobody can get updates from a private repository. Make it public first: Settings > General > Danger Zone.'
}

if (-not (Test-Tag)) {
    $toml = [IO.File]::ReadAllText("$PSScriptRoot\Cargo.toml")
    $before = [regex]::Match($toml, '(?m)^version = "(.+?)"').Groups[1].Value
    if ([version]$Version -lt [version]$before) { throw "This is already version $before." }
    if ($Version -ne $before) {
        $toml = ([regex]'(?m)^version = ".+?"').Replace($toml, "version = `"$Version`"", 1)
        [IO.File]::WriteAllText("$PSScriptRoot\Cargo.toml", $toml)
    }
    Invoke-Step 'Testing' { cargo test --quiet }
    if (git status --porcelain) {
        Invoke-Step "Saving version $Version" { git commit --quiet --all --message "Version $Version" }
    }
    Invoke-Step 'Marking it' { git tag "v$Version" }
}
Invoke-Step 'Sending it to GitHub' { git push --quiet origin main "v$Version" }

$folder = Join-Path ([IO.Path]::GetTempPath()) "control-deck-$Version"
New-Item -ItemType Directory -Force $folder | Out-Null
$files = @('ControlDeck.exe') # the Mac app is not part of it for now, see release.yml
Write-Host "Waiting for GitHub to build it. You can watch at $($page -replace 'releases$', 'actions')"
$end = (Get-Date).AddMinutes(45)
foreach ($file in $files) {
    while ($true) {
        try {
            Invoke-WebRequest "$page/download/v$Version/$file" -OutFile "$folder\$file" -UseBasicParsing
            break
        } catch {
            if ((Get-Date) -gt $end) { throw "GitHub has no $file yet. See why on the page above, then run this again." }
            Start-Sleep 20
        }
    }
}

Invoke-Step 'Signing' { cargo run --quiet --example publish -- sign $Version ($files | ForEach-Object { "$folder\$_" }) }
if (git status --porcelain) {
    Invoke-Step 'Announcing it' { git add update.txt; git commit --quiet --message "Announce $Version" }
}
Invoke-Step 'Telling every Control Deck' { git push --quiet origin main }
Remove-Item -Recurse -Force $folder
Write-Host "Done. Control Deck $Version is out: $page"
