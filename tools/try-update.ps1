# Installs an old version of the program and lets it update itself to the latest
# release on GitHub.
#
# Only for GitHub's servers, because it changes the computer it runs on.
#
# Usage: tools/try-update.ps1 path\to\old\gcc-lite.exe

param([Parameter(Mandatory)][string]$Program)

$ErrorActionPreference = 'Stop'
if ($env:GITHUB_ACTIONS -ne 'true') { throw 'This changes the computer, so it only runs on GitHub.' }

$folder = "$env:ProgramFiles\GCC LITE"
$exe = "$folder\gcc-lite.exe"
$entry = 'HKLM:\SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\GCC LITE'
# The number the program gives an unexpected answer of the server
$refused = 0x20000002

$script:failed = 0
function Confirm-That([string]$What, $Ok, [string]$More = '') {
    $mark = if ($Ok) { 'ok    ' } else { 'FAILED' }
    Write-Host "  $mark $What $More"
    if (-not $Ok) { $script:failed++ }
}

function Invoke-Program([string]$File, [string]$Arguments) {
    $p = Start-Process $File $Arguments -PassThru
    $null = $p.Handle
    if (-not $p.WaitForExit(90000)) { throw "$File $Arguments does not end." }
    $p.ExitCode
}

$release = gh api "repos/$env:GITHUB_REPOSITORY/releases/latest" | ConvertFrom-Json
$setup = $release.assets | Where-Object name -eq 'GCC-LITE-Setup.exe'
$wanted = $release.tag_name.TrimStart('v')

Write-Host 'Install the old version'
Confirm-That 'installed' ((Invoke-Program (Resolve-Path $Program) '--install --start=tray --desktop') -eq 0)
$old = (Get-ItemProperty $entry).DisplayVersion
Confirm-That 'it is older' ([version]$old -lt [version]$wanted) "($old, the latest is $wanted)"

Write-Host 'Update it'
# Many jobs share one address here, and GitHub answers each address only so often.
foreach ($try in 1..4) {
    $code = Invoke-Program $exe '--update'
    if ($code -ne $refused) { break }
    Start-Sleep -Seconds 20
}
if ($code -eq $refused) {
    Write-Host '::warning::GitHub refused to answer this server, so the update was not tried.'
    exit 0
}
Confirm-That 'the update has ended without an error' ($code -eq 0) "($code)"
$hash = 'sha256:' + (Get-FileHash $exe -Algorithm SHA256).Hash.ToLower()
Confirm-That 'the program is the released one' ($hash -eq $setup.digest) $hash
Confirm-That "Windows lists version $wanted" ((Get-ItemProperty $entry).DisplayVersion -eq $wanted)
Confirm-That 'nothing is left of the download' (-not (Test-Path "$folder\update.exe"))
Confirm-That 'it still starts with Windows' ((Get-ScheduledTask 'GCC LITE').Actions[0].Execute -eq $exe)
Confirm-That 'the shortcut is still on the desktop' (Test-Path "$env:PUBLIC\Desktop\GCC LITE.lnk")
Start-Sleep -Seconds 3
$copies = @(Get-Process gcc-lite, update -ErrorAction SilentlyContinue)
Confirm-That 'the new version is open' ($copies.Count -eq 1 -and $copies[0].Path -eq $exe) "($($copies.Count))"

Write-Host 'Update it again: nothing happens'
if ([version]$wanted -ge [version]'1.1.0') {
    $code = Invoke-Program $exe '--update'
    Confirm-That 'it is up to date' ($code -in 0, $refused) "($code)"
    Confirm-That 'it was left alone' ((Get-Process gcc-lite).Id -contains $copies[0].Id)
}

if ($script:failed) { throw "$($script:failed) checks failed" }
Write-Host 'Everything is as it should be.'
