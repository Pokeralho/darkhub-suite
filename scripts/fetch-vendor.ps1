# Everything of vendor\ that the installer ships and the tests run: LibreOffice, Real-ESRGAN, texconv, LibRaw, Tesseract
# and 7-Zip. Pinned downloads; each script checks the SHA-256 of its own.
#   powershell -ExecutionPolicy Bypass -File scripts\fetch-vendor.ps1
$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
foreach ($s in 'scripts\fetch-imagetools.ps1', 'scripts\fetch-libreoffice.ps1', 'scripts\fetch-realesrgan.ps1', 'rust\files\fetch-7zip.ps1', 'rust\crates\media\fetch-tesseract.ps1') {
  powershell -NoProfile -ExecutionPolicy Bypass -File (Join-Path $root $s)
  if ($LASTEXITCODE) { throw "$s failed" }
}
