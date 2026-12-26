# Publishes a new version of Sidelap. Everyone who has the app is then offered the update.
#
#   powershell -ExecutionPolicy Bypass -File publish.ps1 0.2.0
#
# It tests the app, sends the version to GitHub, waits while GitHub builds the Windows app (about
# 10 minutes), signs it and announces it. If it stops halfway, run it again.
param([Parameter(Mandatory)][ValidatePattern('^\d+\.\d+\.\d+$')][string]$Version)

$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue' # downloads are many times slower with it
Set-Location $PSScriptRoot
$page = 'https://github.com/Inderdeep-Singh02/sidelap/releases'
$api = 'https://api.github.com/repos/Inderdeep-Singh02/sidelap'
$wait = 20 # seconds

function Invoke-Step([string]$What, [scriptblock]$Step) {
    Write-Host $What
    & $Step
    if ($LASTEXITCODE) { throw "Stopped at: $What" }
}

function Test-Tag { [bool](git tag --list "v$Version") }

# Whoever gets into the GitHub account could put another file on the download page. So it is only signed if
# GitHub itself made it, from exactly the code that was marked here.
function Test-Origin([string]$File) {
    $code = git rev-list -n 1 "v$Version"
    if ($LASTEXITCODE -or -not $code) { throw "There is no mark v$Version here." }
    $about = @{ UseBasicParsing = $true; Headers = @{ 'User-Agent' = 'publish' } }
    foreach ($try in 1..10) {
        $made = (Invoke-RestMethod "$api/actions/runs?head_sha=$code&event=push" @about).workflow_runs |
            Where-Object { $_.head_sha -eq $code -and $_.head_branch -eq "v$Version" -and $_.path -eq '.github/workflows/release.yml' -and $_.event -eq 'push' -and $_.conclusion -eq 'success' }
        if ($made) { break }
        Start-Sleep $wait # it needs a moment to finish after it has put the file there
    }
    $print = (Get-FileHash $File -Algorithm SHA256).Hash.ToLower()
    foreach ($run in $made) {
        $jobs = (Invoke-RestMethod "$api/actions/runs/$($run.id)/jobs" @about).jobs
        if ($jobs | Where-Object { $_.runner_group_name -ne 'GitHub Actions' }) { continue } # somebody else's computer
        $files = (Invoke-RestMethod "$api/actions/runs/$($run.id)/artifacts" @about).artifacts
        if ($files.name -contains "windows-$print") { return }
    }
    throw "The file on the download page is not what GitHub made from v$Version. Don't sign it, and look at who changed it: $page"
}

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

$folder = Join-Path ([IO.Path]::GetTempPath()) "sidelap-$Version"
New-Item -ItemType Directory -Force $folder | Out-Null
$files = @('Sidelap.exe') # the Mac app is not part of it for now, see release.yml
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

Write-Host 'Checking where the file comes from'
foreach ($file in $files) { Test-Origin "$folder\$file" }
Invoke-Step 'Signing' { cargo run --quiet --example publish -- sign $Version ($files | ForEach-Object { "$folder\$_" }) }
if (git status --porcelain) {
    Invoke-Step 'Announcing it' { git add update.txt; git commit --quiet --message "Announce $Version" }
}
Invoke-Step 'Telling every Sidelap' { git push --quiet origin main }
Remove-Item -Recurse -Force $folder
Write-Host "Done. Sidelap $Version is out: $page"
