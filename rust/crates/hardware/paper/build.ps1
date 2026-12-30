# Builds the drivers of paper and says how to run the tests over them. Needs the C++ build tools of Visual Studio.
#   powershell -ExecutionPolicy Bypass -File crates\hardware\paper\build.ps1 -Out <folder>
param([Parameter(Mandatory)][string]$Out)
$ErrorActionPreference = 'Stop'
New-Item -ItemType Directory -Force $Out | Out-Null
$Out = (Resolve-Path $Out).Path
$adlx = 'https://raw.githubusercontent.com/GPUOpen-LibrariesAndSDKs/ADLX/main/SDK/Include'
foreach ($f in 'ADLX', 'ADLXDefines', 'ADLXStructures', 'ADLXVersion', 'ISystem', 'IChangedEvent', 'IGPUTuning', 'ICollections', 'IGPUManualGFXTuning', 'IGPUManualVRAMTuning', 'IGPUManualPowerTuning', 'IGPUManualFanTuning') {
    if (-not (Test-Path "$Out\$f.h")) { Invoke-WebRequest -UseBasicParsing "$adlx/$f.h" -OutFile "$Out\$f.h" }
}
if (-not (Test-Path "$Out\igcl_api.h")) { Invoke-WebRequest -UseBasicParsing 'https://raw.githubusercontent.com/intel/drivers.gpu.control-library/master/include/igcl_api.h' -OutFile "$Out\igcl_api.h" }
$vs = & "${env:ProgramFiles(x86)}\Microsoft Visual Studio\Installer\vswhere.exe" -latest -products * -property installationPath
$bat = "@call `"$vs\VC\Auxiliary\Build\vcvars64.bat`" >nul`r`n" + (@(@('amd', 'amdadlx64'), @('intel', 'ControlLib'), @('adl', 'atiadlxx'), @('nvapi', 'nvapi64')) | ForEach-Object { "@cl /nologo /LD /W1 /MT /I `"$Out`" `"$PSScriptRoot\$($_[0]).c`" /Fo`"$Out\\`" /Fe`"$Out\$($_[1]).dll`" || exit /b 1`r`n" })
Set-Content -Encoding ascii "$Out\build.cmd" $bat
& cmd /c "$Out\build.cmd"
if ($LASTEXITCODE) { throw 'the C compiler refused' }
Write-Host "`$env:DH_PAPER_DRIVERS = '$Out'; cargo test -p dh_hardware paper"
