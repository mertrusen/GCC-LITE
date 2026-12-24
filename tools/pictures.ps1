# Turns pages drawn by the test `pictures` into the pictures in docs/.
#
# Usage: tools/pictures.ps1 folder-with-the-drawn-pages

param([Parameter(Mandatory)][string]$From)

$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName System.Drawing

$from = (Resolve-Path $From).Path
$docs = [IO.Path]::GetFullPath("$PSScriptRoot\..\docs")

# Name in docs/ and name of the drawn page
$pages = [ordered]@{
    home     = 'home'
    system   = 'system-dpi'
    history  = 'history-long'
    fans     = 'fans-stop'
    lighting = 'lighting'
    drives   = 'drives'
    processor = 'processor'
    updates  = 'updates'
    checkup  = 'checkup'
    radar    = 'wifi-radar'
    speed    = 'wifi-speed'
    devices  = 'wifi-devices'
    guest    = 'wifi-guest'
    latency  = 'wifi-latency'
    compass  = 'wifi'
}

foreach ($kind in 'en-dark', 'en-light', 'tr-dark') {
    $language, $theme = $kind -split '-'
    New-Item -ItemType Directory -Force "$docs\$language" | Out-Null
    foreach ($page in $pages.Keys) {
        $picture = New-Object System.Drawing.Bitmap "$from\$($pages[$page])-$theme-$language.bmp"
        $picture.Save("$docs\$language\$page-$theme.png", [System.Drawing.Imaging.ImageFormat]::Png)
        $picture.Dispose()
    }
}
