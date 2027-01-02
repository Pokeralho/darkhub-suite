# Builds the Rust edition and puts everything it needs in rust\dist\DarkHub, then makes the installer.
#   powershell -ExecutionPolicy Bypass -File rust\package.ps1 [-Vendor <folder>] [-NoInstaller]
# Vendor: where imagetools, libreoffice and realesrgan are (the fetch scripts in scripts\ put them in vendor\).
param([string]$Vendor, [switch]$NoInstaller)
$ErrorActionPreference = 'Stop'
$root = Split-Path $PSScriptRoot
if (-not $Vendor) { $Vendor = Join-Path $root 'vendor' }
Push-Location $PSScriptRoot
try {
  cargo build --release -p darkhub -p darkhub_setup -p desk_engine -p dh_files -p dh_pointer --target-dir target # whatever CARGO_TARGET_DIR says: the exe is taken from here
  if ($LASTEXITCODE) { throw 'cargo build failed' }
  $version = [regex]::Match((Get-Content Cargo.toml -Raw), '(?m)^version = "([\w.-]+)"').Groups[1].Value
  $stage = Join-Path $PSScriptRoot 'dist\DarkHub'
  if (Test-Path $stage) { Remove-Item $stage -Recurse -Force }
  $res = New-Item -ItemType Directory -Force (Join-Path $stage 'resources')
  Copy-Item target\release\DarkHub.exe, target\release\DarkHubDesk.exe, target\release\DarkHubFiles.exe, target\release\DarkHubPointer.dll $stage
  Copy-Item target\release\DarkHub-Setup.exe (Join-Path $stage 'Remove.exe') # the window of the uninstaller
  Copy-Item angle\*.dll, angle\ANGLE-LICENSE.txt $stage # drawing where Windows has no OpenGL 2 (no graphics driver, virtual machine)
  Copy-Item (Join-Path $root 'LICENSE'), (Join-Path $root 'NOTICE') $stage
  function Add-Item2([string]$from, [string]$rel) {
    if (-not (Test-Path $from)) { throw "missing: $from" }
    $to = Join-Path $res $rel
    $null = New-Item -ItemType Directory -Force (Split-Path $to)
    Copy-Item $from $to -Recurse
  }
  # what the program opens at run time; the rest of the Electron services is compiled in
  $files = 'browser-extension', 'node_modules\ffmpeg-static\ffmpeg.exe', 'node_modules\ffmpeg-static\ffmpeg.exe.LICENSE', 'node_modules\exiftool-vendored.exe\bin', 'node_modules\exiftool-vendored.exe\LICENSE'
  $files += Get-ChildItem (Join-Path $PSScriptRoot 'desk\themes') -Directory | ForEach-Object { "rust\desk\themes\$($_.Name)" }
  $files += 'integrity.json', 'darkos', 'hwsensors', 'lowlatency' | ForEach-Object { "electron\services\$_" }
  $files += 'FrameLimiter.exe', 'PacerHook.x64.dll', 'PacerHook.x86.dll', 'PacerInject.x86.exe', 'GpuBench.exe', 'HotkeyWatch.exe', 'Mcp.exe', 'SysOps.exe', 'VaultBridgeHost.exe' | ForEach-Object { "electron\services\DarkHub.$_" }
  foreach ($f in $files) { Add-Item2 (Join-Path $root $f) $f }
  foreach ($v in 'imagetools', 'libreoffice', 'realesrgan') { Add-Item2 (Join-Path $Vendor $v) $v }
  Add-Item2 (Join-Path $root 'vendor\tesseract') 'tesseract' # crates\media\fetch-tesseract.ps1 puts it there
  Add-Item2 (Join-Path $root 'vendor\7zip') '7zip' # files\fetch-7zip.ps1 puts it there
  # texconv and LibRaw need the Visual C++ runtime, which a new Windows does not have; LibreOffice brings it
  foreach ($d in 'msvcp140', 'vcruntime140', 'vcruntime140_1') { Copy-Item (Join-Path $res "libreoffice\program\$d.dll") (Join-Path $res 'imagetools') }
  # texconv also needs OpenMP, which only comes with Visual Studio
  $omp = Get-ChildItem "${env:ProgramFiles(x86)}\Microsoft Visual Studio\*\*\VC\Redist\MSVC\*\x64\*OpenMP\vcomp140.dll", "$env:ProgramFiles\Microsoft Visual Studio\*\*\VC\Redist\MSVC\*\x64\*OpenMP\vcomp140.dll" -ErrorAction SilentlyContinue | Select-Object -Last 1
  if (-not $omp) { throw 'vcomp140.dll not found: install the C++ build tools of Visual Studio' }
  Copy-Item $omp (Join-Path $res 'imagetools')
  $bytes = (Get-ChildItem $stage -Recurse -File | Measure-Object Length -Sum).Sum
  '{0}: {1:N0} MB' -f $stage, ($bytes / 1MB)
  if ($NoInstaller) { return }
  $nsis = Get-ChildItem "$env:LOCALAPPDATA\electron-builder\Cache" -Recurse -Filter makensis.exe -ErrorAction SilentlyContinue | Where-Object { $_.Directory.Name -eq 'Bin' } | Select-Object -First 1
  if (-not $nsis) { throw 'makensis not found: run "npx electron-builder --win nsis" once, it downloads it' }
  $env:NSISDIR = Split-Path $nsis.DirectoryName
  $out = Join-Path $PSScriptRoot "dist\DarkHub-Setup-$version.exe"
  $inner = Join-Path $PSScriptRoot 'dist\engine.exe'
  & $nsis.FullName /V2 /INPUTCHARSET UTF8 "/DVERSION=$version" "/DSTAGE=$stage" "/DOUT=$inner" installer.nsi
  if ($LASTEXITCODE) { throw 'makensis failed' }
  # the window (setup\) with that setup at its end; setup\src\engine.rs reads these last bytes
  $sha = [Security.Cryptography.SHA256]::Create()
  $to = [IO.File]::Create($out)
  try {
    foreach ($f in 'target\release\DarkHub-Setup.exe', $inner) {
      $from = [IO.File]::OpenRead((Resolve-Path $f))
      try { $from.CopyTo($to); $from.Position = 0; $digest = $sha.ComputeHash($from); $size = $from.Length } finally { $from.Dispose() }
    }
    foreach ($b in [Text.Encoding]::ASCII.GetBytes('DHSETUP1'), [BitConverter]::GetBytes([uint64]$size), [BitConverter]::GetBytes([uint64]$bytes), $digest) { $to.Write($b, 0, $b.Length) }
  } finally { $to.Dispose(); $sha.Dispose() }
  Remove-Item $inner
  # what the updater of the Electron edition and install.ps1 read from the release: these files go together
  $name = Split-Path $out -Leaf
  $sha = [Security.Cryptography.SHA512]::Create()
  $fs = [IO.File]::OpenRead($out)
  try { $sha512 = [Convert]::ToBase64String($sha.ComputeHash($fs)) } finally { $fs.Dispose(); $sha.Dispose() }
  $yml = "version: $version`nfiles:`n  - url: $name`n    sha512: $sha512`n    size: $((Get-Item $out).Length)`npath: $name`nsha512: $sha512`nreleaseDate: '$((Get-Date).ToUniversalTime().ToString('yyyy-MM-ddTHH:mm:ss.fffZ'))'`n"
  [IO.File]::WriteAllText((Join-Path $PSScriptRoot 'dist\latest.yml'), $yml)
  $hash = Get-FileHash $out -Algorithm SHA256
  [IO.File]::WriteAllText((Join-Path $PSScriptRoot 'dist\SHA256SUMS.txt'), "$($hash.Hash.ToLower())  $name`n")
  $hash | Format-List
} finally { Pop-Location }
