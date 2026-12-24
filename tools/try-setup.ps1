# Installs, updates and removes the program the way a person does, opens every
# page, and checks what is on the computer after each step.
#
# Only for GitHub's servers, because it changes the computer it runs on.
#
# Usage: tools/try-setup.ps1 path\to\gcc-lite.exe folder-for-the-pictures

param([Parameter(Mandatory)][string]$Program, [Parameter(Mandatory)][string]$Pictures)

$ErrorActionPreference = 'Stop'
if ($env:GITHUB_ACTIONS -ne 'true') { throw 'This changes the computer, so it only runs on GitHub.' }

Add-Type -AssemblyName System.Drawing
Add-Type @'
using System;
using System.Runtime.InteropServices;
public static class Native {
    public struct Rect { public int Left, Top, Right, Bottom; }
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] static extern IntPtr FindWindow(string name, string title);
    // PowerShell would turn the missing title into an empty one.
    public static IntPtr Find(string name) { return FindWindow(name, null); }
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] public static extern uint RegisterWindowMessage(string name);
    [DllImport("user32.dll")] public static extern bool PostMessage(IntPtr window, uint message, IntPtr w, IntPtr l);
    [DllImport("user32.dll")] public static extern IntPtr SendMessageTimeout(IntPtr window, uint message, IntPtr w, IntPtr l, uint flags, uint ms, out IntPtr result);
    [DllImport("user32.dll")] public static extern bool IsWindowVisible(IntPtr window);
    [DllImport("user32.dll")] public static extern bool GetClientRect(IntPtr window, out Rect r);
    [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr window, out Rect r);
    [DllImport("user32.dll")] public static extern bool PrintWindow(IntPtr window, IntPtr dc, uint flags);
}
'@

$folder = "$env:ProgramFiles\GCC LITE"
$exe = "$folder\gcc-lite.exe"
$entry = 'HKLM:\SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\GCC LITE'
$menu = "$env:ProgramData\Microsoft\Windows\Start Menu\Programs\GCC LITE.lnk"
$desktop = "$env:PUBLIC\Desktop\GCC LITE.lnk"
$settings = "$env:APPDATA\GCC LITE"
$version = (Select-String "$PSScriptRoot\..\Cargo.toml" -Pattern '^version = "(.+)"').Matches[0].Groups[1].Value

$setup = "$env:RUNNER_TEMP\GCC-LITE-Setup.exe"
Copy-Item $Program $setup
New-Item -ItemType Directory -Force $Pictures | Out-Null

# ---------------------------------------------------------------- tools

$script:failed = 0
function Confirm-That([string]$What, $Ok, [string]$More = '') {
    $mark = if ($Ok) { 'ok    ' } else { 'FAILED' }
    Write-Host "  $mark $What $More"
    if (-not $Ok) { $script:failed++ }
}

function Wait-Until([scriptblock]$Condition, [int]$Seconds = 20) {
    $end = (Get-Date).AddSeconds($Seconds)
    while (-not (& $Condition)) {
        if ((Get-Date) -gt $end) { return $false }
        Start-Sleep -Milliseconds 200
    }
    $true
}

# `Start-Process -Wait` would also wait for the program the setup starts.
function Invoke-Quietly([string]$File, [string]$Arguments) {
    # It does not accept an empty text as arguments.
    $p = if ($Arguments) { Start-Process $File $Arguments -PassThru } else { Start-Process $File -PassThru }
    $null = $p.Handle
    if (-not $p.WaitForExit(40000)) { return 'still running' }
    $p.ExitCode
}

function Get-Copies { @(Get-Process gcc-lite -ErrorAction SilentlyContinue) }

function Get-Window([string]$Class, [int]$Seconds = 20) {
    $null = Wait-Until { [Native]::IsWindowVisible([Native]::Find($Class)) } $Seconds
    $window = [Native]::Find($Class)
    if ($window -eq [IntPtr]::Zero) { throw "There is no window of the class $Class." }
    $window
}

function Send-Click([IntPtr]$Window, [int]$X, [int]$Y) {
    $at = [IntPtr](($Y -shl 16) -bor $X)
    foreach ($message in 0x200, 0x201, 0x202) {
        $null = [Native]::PostMessage($Window, $message, [IntPtr][int]($message -eq 0x201), $at)
        Start-Sleep -Milliseconds 60
    }
}

# The button in the lower right corner of the setup window
function Send-Go([IntPtr]$Window) {
    $r = New-Object Native+Rect
    $null = [Native]::GetClientRect($Window, [ref]$r)
    $scale = $r.Right / 540
    Send-Click $Window ($r.Right - 80 * $scale) ($r.Bottom - 42 * $scale)
}

function Save-Picture([IntPtr]$Window, [string]$Name) {
    $r = New-Object Native+Rect
    $null = [Native]::GetWindowRect($Window, [ref]$r)
    $picture = New-Object System.Drawing.Bitmap ($r.Right - $r.Left), ($r.Bottom - $r.Top)
    $g = [System.Drawing.Graphics]::FromImage($picture)
    $dc = $g.GetHdc()
    $null = [Native]::PrintWindow($Window, $dc, 2)
    $g.ReleaseHdc($dc)
    $g.Dispose()
    $picture.Save("$Pictures\$Name.png", [System.Drawing.Imaging.ImageFormat]::Png)
    $picture.Dispose()
}

function Test-Answers([IntPtr]$Window) {
    $result = [IntPtr]::Zero
    [Native]::SendMessageTimeout($Window, 0, [IntPtr]::Zero, [IntPtr]::Zero, 2, 5000, [ref]$result) -ne [IntPtr]::Zero
}

function Confirm-Installed([string]$Arguments) {
    Confirm-That 'the program is in Program Files' ((Test-Path $exe) -and (Get-FileHash $exe).Hash -eq (Get-FileHash $setup).Hash)
    $names = (Get-ChildItem $folder -Force | Sort-Object Name).Name -join ' '
    Confirm-That 'only its license is next to it' ($names -eq 'gcc-lite.exe LICENSE.txt') $names
    Confirm-That "Windows lists version $version" ((Get-ItemProperty $entry).DisplayVersion -eq $version)
    $link = (New-Object -ComObject WScript.Shell).CreateShortcut($menu)
    Confirm-That 'the Start menu leads to it' ((Test-Path $menu) -and $link.TargetPath -eq $exe) $link.TargetPath
    $task = Get-ScheduledTask 'GCC LITE' -ErrorAction SilentlyContinue
    if ($Arguments) {
        $action = $task.Actions[0]
        Confirm-That 'it starts with Windows' ($action.Execute -eq $exe -and $action.Arguments -eq $Arguments) "$($action.Execute) $($action.Arguments)"
        Confirm-That 'with administrator rights, at logon' ($task.Principal.RunLevel -eq 'Highest' -and $task.Triggers[0].CimClass.CimClassName -eq 'MSFT_TaskLogonTrigger')
    } else {
        Confirm-That 'it does not start with Windows' (-not $task)
    }
}

function Confirm-Removed([bool]$KeepsSettings) {
    Confirm-That 'the program has ended' (Wait-Until { (Get-Copies).Count -eq 0 })
    Confirm-That 'its folder is gone' (-not (Test-Path $folder))
    Confirm-That 'its shortcuts are gone' (-not (Test-Path $menu) -and -not (Test-Path $desktop))
    Confirm-That 'Windows does not list it any more' (-not (Test-Path $entry))
    Confirm-That 'it does not start with Windows any more' (-not (Get-ScheduledTask 'GCC LITE' -ErrorAction SilentlyContinue))
    if ($KeepsSettings) {
        Confirm-That 'the settings are still there' (Test-Path "$settings\gcc-lite.ini")
    } else {
        Confirm-That 'the settings are gone' (-not (Test-Path $settings))
    }
}

# ---------------------------------------------------------------- steps

Write-Host 'Install it with the setup window'
$p = Start-Process $setup -PassThru
$null = $p.Handle
$window = Get-Window 'GccLite.Setup'
Start-Sleep -Milliseconds 500
Save-Picture $window '01-setup'
Send-Go $window
Confirm-That 'the setup has ended without an error' ($p.WaitForExit(40000) -and $p.ExitCode -eq 0)
$main = Get-Window 'GccLite.Window'
Confirm-That 'the program has opened' ([Native]::IsWindowVisible($main))
Confirm-That 'it is the installed one' ((Get-Copies).Count -eq 1 -and (Get-Copies)[0].Path -eq $exe)
Confirm-Installed '--tray'

Write-Host 'Open every page'
$pages = 'home', 'system', 'fans', 'lighting', 'network', 'updates', 'checkup', 'settings'
for ($i = 0; $i -lt $pages.Count; $i++) {
    Send-Click $main 100 (104 + 44 * $i)
    Start-Sleep -Milliseconds 2500
    $answers = Test-Answers $main
    Save-Picture $main ('{0:00}-{1}' -f ($i + 2), $pages[$i])
    Confirm-That $pages[$i] $answers
}

Write-Host 'Close the window: it stays in the tray'
$null = [Native]::PostMessage($main, 0x10, [IntPtr]::Zero, [IntPtr]::Zero)
Confirm-That 'the window is hidden' (Wait-Until { -not [Native]::IsWindowVisible($main) })
Start-Sleep -Seconds 8
$before = (Get-Copies)[0]
$cpu = $before.TotalProcessorTime.TotalMilliseconds
Start-Sleep -Seconds 10
$after = (Get-Copies)[0]
$used = $after.TotalProcessorTime.TotalMilliseconds - $cpu
Confirm-That 'it is still running and calm' ($after.Id -eq $before.Id -and $used -lt 100) ('({0:0.0} MB of memory, {1:0} ms of processor time in 10 s)' -f ($after.WorkingSet64 / 1MB), $used)

Write-Host 'Start it again: the same window comes back'
$code = Invoke-Quietly $exe
Confirm-That 'the second copy has ended' ($code -eq 0) "($code)"
Confirm-That 'the window is back' (Wait-Until { [Native]::IsWindowVisible($main) })
Confirm-That 'one copy is running' ((Get-Copies).Count -eq 1)

Write-Host 'Install over the running program'
$code = Invoke-Quietly $setup '--install --start=tray --desktop'
Confirm-That 'the setup has ended without an error' ($code -eq 0) "($code)"
$null = Get-Window 'GccLite.Window'
Confirm-That 'one new copy is running' ((Get-Copies).Count -eq 1 -and (Get-Copies)[0].Id -ne $after.Id)
Confirm-That 'there is a shortcut on the desktop' (Test-Path $desktop)
Confirm-Installed '--tray'

Write-Host 'Start it the way Windows does'
$quit = [Native]::RegisterWindowMessage('GccLite.Quit')
$null = [Native]::PostMessage([Native]::Find('GccLite.Window'), $quit, [IntPtr]::Zero, [IntPtr]::Zero)
Confirm-That 'the program has ended' (Wait-Until { (Get-Copies).Count -eq 0 })
Start-ScheduledTask 'GCC LITE'
Confirm-That 'the task starts it' (Wait-Until { [Native]::Find('GccLite.Window') -ne [IntPtr]::Zero })
Start-Sleep -Seconds 2
Confirm-That 'without a window' (-not [Native]::IsWindowVisible([Native]::Find('GccLite.Window')))

Write-Host 'Remove it with the window Windows opens'
$command = (Get-ItemProperty $entry).UninstallString
Confirm-That 'the command is right' ($command -eq "`"$exe`" --uninstall") $command
$p = Start-Process $exe '--uninstall' -PassThru -WorkingDirectory "$env:SystemRoot\System32"
$null = $p.Handle
$window = Get-Window 'GccLite.Setup'
Start-Sleep -Milliseconds 500
Save-Picture $window '11-remove'
Send-Go $window
$null = Wait-Until { -not (Test-Path $entry) }
Start-Sleep -Seconds 1
Save-Picture $window '12-removed'
Send-Go $window
Confirm-That 'its window has closed' ($p.WaitForExit(10000) -and $p.ExitCode -eq 0)
Confirm-Removed $true

Write-Host 'Install and remove it without a window'
$code = Invoke-Quietly $setup '--install --start=off'
Confirm-That 'installed' ($code -eq 0) "($code)"
$null = Get-Window 'GccLite.Window'
Confirm-Installed ''
$code = Invoke-Quietly $exe '--uninstall --quiet --settings'
Confirm-That 'removed' ($code -eq 0) "($code)"
Confirm-Removed $false

if ($script:failed) { throw "$($script:failed) checks failed" }
Write-Host 'Everything is as it should be.'
