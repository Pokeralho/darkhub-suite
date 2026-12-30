# Puts 7-Zip in vendor\7zip, from where package.ps1 takes it: DarkHub Files extracts and compresses with it, also on a PC
# where nobody installed 7-Zip. Fetched here, at build time only. LGPL 2.1 with the unRAR restriction: License.txt goes along.
#   powershell -ExecutionPolicy Bypass -File rust\files\fetch-7zip.ps1 [-Vendor <folder>] [-Setup <file already downloaded>]
param([string]$Vendor, [string]$Setup)
$ErrorActionPreference = 'Stop'
$Url = 'https://github.com/ip7z/7zip/releases/download/26.06/7z2606-x64.exe'
$Sha256 = '9B697F65ECC2D9B0152F5EE96D72DDE522A7827690349D9307935DACF40F42EC' # the one that the release itself tells
if (-not $Vendor) { $Vendor = Join-Path (Split-Path (Split-Path $PSScriptRoot)) 'vendor' }
$dest = Join-Path $Vendor '7zip'
$zip = "$env:ProgramFiles\7-Zip\7z.exe"
if (-not (Test-Path $zip)) { throw '7-Zip nao encontrado: instale para desempacotar o proprio 7-Zip.' }
$work = Join-Path ([IO.Path]::GetTempPath()) ('dh-7zip-' + [guid]::NewGuid().ToString('N'))
$null = New-Item -ItemType Directory -Force $work
try {
  if (-not $Setup) {
    [Net.ServicePointManager]::SecurityProtocol = [Net.SecurityProtocolType]::Tls12
    $ProgressPreference = 'SilentlyContinue'
    $Setup = Join-Path $work 'setup.exe'
    Write-Host "Baixando $Url"
    Invoke-WebRequest -Uri $Url -OutFile $Setup -UseBasicParsing
  }
  $h = (Get-FileHash $Setup -Algorithm SHA256).Hash
  if ($h -ne $Sha256) { throw "SHA-256 inesperado para o 7-Zip ($h). Arquivo recusado." }
  # only unpacked: nothing is installed
  & $zip x -y -bso0 -bsp0 "-o$work\x" $Setup
  if ($LASTEXITCODE) { throw "7z: $LASTEXITCODE" }
  if (Test-Path $dest) { Remove-Item $dest -Recurse -Force }
  $null = New-Item -ItemType Directory -Force $dest
  foreach ($f in '7z.exe', '7z.dll', 'License.txt') {
    $src = Get-ChildItem "$work\x" -Recurse -File -Filter $f | Select-Object -First 1
    if (-not $src) { throw "missing: $f" }
    Copy-Item $src.FullName $dest
  }
  Get-ChildItem $dest | Get-FileHash -Algorithm SHA256 | Format-Table Hash, Path -AutoSize
} finally { Remove-Item $work -Recurse -Force -ErrorAction SilentlyContinue }
