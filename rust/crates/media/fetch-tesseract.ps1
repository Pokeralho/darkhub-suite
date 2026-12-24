# Puts the Tesseract text recognizer in vendor\tesseract, shipped as resources\tesseract. Build time only: users never download it.
#   powershell -ExecutionPolicy Bypass -File rust\crates\media\fetch-tesseract.ps1 [-Setup <installer already downloaded>] [-Vendor <folder>]
# https://github.com/tesseract-ocr/tesseract/releases/tag/5.5.3 (Apache-2.0). The installer is only unpacked with 7-Zip, never run.
# src\tesseract.sha256 names the files that are shipped; the app checks the same list before running them.
param([string]$Setup, [string]$Vendor)
$ErrorActionPreference = 'Stop'
$Url = 'https://github.com/tesseract-ocr/tesseract/releases/download/5.5.3/tesseract-ocr-w64-setup-5.5.3.20260724.exe'
$Sha256 = 'BEE9E3434BD94FD65387D9BE28CD467A41F61B1275383B55B0F59A1331270AE4'
$root = Split-Path -Parent (Split-Path -Parent (Split-Path -Parent $PSScriptRoot))
if (-not $Vendor) { $Vendor = Join-Path $root 'vendor' }
$dest = Join-Path $Vendor 'tesseract'
$zip = "$env:ProgramFiles\7-Zip\7z.exe"
if (-not (Test-Path $zip)) { throw '7-Zip nao encontrado: instale para desempacotar o Tesseract.' }
$work = Join-Path ([IO.Path]::GetTempPath()) ('dh-tesseract-' + [guid]::NewGuid().ToString('N'))
New-Item -ItemType Directory -Force $work | Out-Null
try {
  if (-not $Setup) {
    [Net.ServicePointManager]::SecurityProtocol = [Net.SecurityProtocolType]::Tls12
    $ProgressPreference = 'SilentlyContinue'
    $Setup = Join-Path $work 'setup.exe'
    Write-Host "Baixando $Url"
    Invoke-WebRequest -Uri $Url -OutFile $Setup -UseBasicParsing
  }
  $h = (Get-FileHash $Setup -Algorithm SHA256).Hash
  if ($h -ne $Sha256) { throw "SHA-256 inesperado para o Tesseract ($h). Arquivo recusado." }
  $x = Join-Path $work 'x'
  & $zip x $Setup "-o$x" -y | Out-Null
  if ($LASTEXITCODE -ne 0) { throw "7-Zip falhou ($LASTEXITCODE)." }
  if (Test-Path $dest) { Remove-Item $dest -Recurse -Force }
  New-Item -ItemType Directory -Force $dest | Out-Null
  foreach ($l in Get-Content (Join-Path $PSScriptRoot 'src\tesseract.sha256')) {
    $want, $name = $l -split '\s+', 2
    $f = Join-Path $x $name
    if ((Get-FileHash $f -Algorithm SHA256).Hash -ne $want) { throw "SHA-256 inesperado: $name" }
    Copy-Item $f $dest
  }
  Copy-Item (Join-Path $x 'doc\LICENSE') (Join-Path $dest 'LICENSE.txt')
  Write-Host "Tesseract pronto em $dest"
} finally {
  Remove-Item $work -Recurse -Force -ErrorAction SilentlyContinue
}
