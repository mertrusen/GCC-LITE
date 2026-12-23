# Scans a file with Microsoft Defender and fails unless it is found clean.
#
# Usage: tools/scan.ps1 target/release/gcc-lite.exe

param([Parameter(Mandatory)][string]$File)

$ErrorActionPreference = 'Stop'
$path = (Resolve-Path $File).Path

$scanner = Get-ChildItem "$env:ProgramData\Microsoft\Windows Defender\Platform\[0-9]*\MpCmdRun.exe" -ErrorAction SilentlyContinue |
    Sort-Object { [version]($_.Directory.Name -replace '-.*') } |
    Select-Object -Last 1 -ExpandProperty FullName
if (-not $scanner) { $scanner = "$env:ProgramFiles\Windows Defender\MpCmdRun.exe" }

& $scanner -SignatureUpdate | Out-Host

# With -DisableRemediation excluded folders are scanned too, and nothing is deleted.
$answer = & $scanner -Scan -ScanType 3 -File $path -DisableRemediation | Out-String
Write-Host $answer
if ($answer -notmatch 'found no threats') { throw "Microsoft Defender did not find $File clean." }

$item = Get-Item $path
Write-Host "Signatures  $((Get-MpComputerStatus).AntivirusSignatureVersion)"
Write-Host "Size        $($item.Length) bytes"
Write-Host "SHA-256     $((Get-FileHash $path -Algorithm SHA256).Hash.ToLower())"
exit 0
