# DarkOS installation media: lists USB drives, or writes a Windows/DarkOS ISO to one (GPT, FAT32, UEFI boot).
# PowerShell 5.1, ASCII only. Every line for the app starts with "DKUSB|".
#   -Action list
#   -Action write -DiskNumber N -ExpectedSize BYTES -IsoPath FILE [-Label DARKOS] [-AllowVirtual]
param(
  [Parameter(Mandatory = $true)][ValidateSet('list', 'write')][string]$Action,
  [int]$DiskNumber = -1,
  [UInt64]$ExpectedSize = 0,
  [string]$IsoPath = '',
  [string]$Label = 'DARKOS',
  [switch]$AllowVirtual
)
$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'
[Console]::OutputEncoding = New-Object System.Text.UTF8Encoding($false)

function Say([string]$kind, [string]$a = '', [string]$b = '') { [Console]::Out.WriteLine("DKUSB|$kind|$a|$b"); [Console]::Out.Flush() }

function Test-Target($disk) {
  $bus = [string]$disk.BusType
  $okBus = ($bus -eq 'USB') -or ($AllowVirtual -and $bus -eq 'File Backed Virtual')
  return $okBus -and -not $disk.IsBoot -and -not $disk.IsSystem
}

if ($Action -eq 'list') {
  foreach ($d in @(Get-Disk)) {
    if (-not (Test-Target $d)) { continue }
    $letters = @()
    try { $letters = @(Get-Partition -DiskNumber $d.Number -ErrorAction SilentlyContinue | Where-Object { $_.DriveLetter } | ForEach-Object { [string]$_.DriveLetter }) } catch {}
    $o = [ordered]@{ number = [int]$d.Number; name = [string]$d.FriendlyName; size = [UInt64]$d.Size; bus = [string]$d.BusType; style = [string]$d.PartitionStyle; letters = ($letters -join ',') }
    Say 'disk' ($o | ConvertTo-Json -Compress)
  }
  Say 'done'
  exit 0
}

$principal = New-Object Security.Principal.WindowsPrincipal([Security.Principal.WindowsIdentity]::GetCurrent())
if (-not $principal.IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)) { Say 'error' 'admin'; exit 2 }
if (-not (Test-Path -LiteralPath $IsoPath)) { Say 'error' 'iso-missing'; exit 2 }

$disk = Get-Disk -Number $DiskNumber
# the drive must still be the one the user confirmed: a USB drive (not the system), with the same size
if (-not (Test-Target $disk)) { Say 'error' 'not-usb'; exit 2 }
if ([UInt64]$disk.Size -ne $ExpectedSize) { Say 'error' 'changed'; exit 2 }

$iso = $null
$usb = $null
try {
  Say 'step' 'prepare'
  if ($disk.IsOffline) { Set-Disk -Number $DiskNumber -IsOffline $false }
  if ($disk.IsReadOnly) { Set-Disk -Number $DiskNumber -IsReadOnly $false }
  if ([string]$disk.PartitionStyle -ne 'RAW') { Clear-Disk -Number $DiskNumber -RemoveData -RemoveOEM -Confirm:$false }
  Initialize-Disk -Number $DiskNumber -PartitionStyle GPT
  # FAT32 so every UEFI firmware can boot it; Windows only formats FAT32 up to 32 GB, more than any ISO needs
  $size = [Math]::Min([UInt64]((Get-Disk -Number $DiskNumber).LargestFreeExtent), [UInt64]32GB)
  $part = New-Partition -DiskNumber $DiskNumber -Size $size -GptType '{ebd0a0a2-b9e5-4433-87c0-68b6b72699c7}' -AssignDriveLetter
  Start-Sleep -Milliseconds 800
  Format-Volume -Partition $part -FileSystem FAT32 -NewFileSystemLabel $Label -Confirm:$false -Force | Out-Null
  $part = Get-Partition -DiskNumber $DiskNumber -PartitionNumber $part.PartitionNumber
  if (-not $part.DriveLetter) { Add-PartitionAccessPath -DiskNumber $DiskNumber -PartitionNumber $part.PartitionNumber -AssignDriveLetter; $part = Get-Partition -DiskNumber $DiskNumber -PartitionNumber $part.PartitionNumber }
  $usb = "$($part.DriveLetter):\"

  Say 'step' 'mount'
  $iso = Mount-DiskImage -ImagePath $IsoPath -PassThru
  $isoLetter = ($iso | Get-Volume).DriveLetter
  if (-not $isoLetter) { throw 'iso-no-letter' }
  $src = "$($isoLetter):\"
  if (-not (Test-Path -LiteralPath (Join-Path $src 'efi\boot\bootx64.efi'))) { throw 'iso-not-uefi' }

  $files = @(Get-ChildItem -LiteralPath $src -Recurse -Force -File)
  $wim = $files | Where-Object { $_.FullName -ieq (Join-Path $src 'sources\install.wim') } | Select-Object -First 1
  $split = $wim -and $wim.Length -gt 4GB - 1
  $toCopy = @($files | Where-Object { -not ($split -and $_.FullName -ieq $wim.FullName) })
  $total = [double](($toCopy | Measure-Object -Property Length -Sum).Sum)
  if ($split) { $total += [double]$wim.Length }
  $done = [double]0
  $lastPct = -1
  $buffer = New-Object byte[] (4MB)

  Say 'step' 'copy'
  foreach ($f in $toCopy) {
    $rel = $f.FullName.Substring($src.Length)
    $dest = Join-Path $usb $rel
    $dir = Split-Path -Parent $dest
    if (-not (Test-Path -LiteralPath $dir)) { New-Item -ItemType Directory -Path $dir -Force | Out-Null }
    $in = [IO.File]::OpenRead($f.FullName)
    $out = [IO.File]::Create($dest)
    try {
      while (($n = $in.Read($buffer, 0, $buffer.Length)) -gt 0) {
        $out.Write($buffer, 0, $n)
        $done += $n
        $pct = [int][Math]::Floor($done * 100 / $total)
        if ($pct -ne $lastPct) { $lastPct = $pct; Say 'progress' $pct $rel }
      }
    } finally { $out.Dispose(); $in.Dispose() }
  }

  if ($split) {
    # FAT32 holds files up to 4 GB: Windows Setup reads install.swm parts the same way as install.wim
    Say 'step' 'split'
    $base = $done
    $swm = Join-Path $usb 'sources\install.swm'
    & dism.exe /English /Split-Image "/ImageFile:$($wim.FullName)" "/SWMFile:$swm" /FileSize:3800 | ForEach-Object {
      if ($_ -match '([0-9]+(\.[0-9]+)?)%') {
        $pct = [int][Math]::Floor(($base + [double]$wim.Length * [double]$Matches[1] / 100) * 100 / $total)
        if ($pct -ne $lastPct) { $lastPct = $pct; Say 'progress' $pct 'sources\install.swm' }
      }
    }
    if ($LASTEXITCODE -ne 0) { throw "dism-$LASTEXITCODE" }
  }

  Say 'step' 'verify'
  $need = @('efi\boot\bootx64.efi', 'sources\boot.wim', 'bootmgr.efi')
  foreach ($n in $need) { if (-not (Test-Path -LiteralPath (Join-Path $usb $n))) { throw "missing-$n" } }
  $image = @('sources\install.wim', 'sources\install.swm', 'sources\install.esd') | Where-Object { Test-Path -LiteralPath (Join-Path $usb $_) }
  if (-not $image) { throw 'missing-install-image' }
  Say 'ok' $usb
  exit 0
} catch {
  Say 'error' 'failed' ([string]$_.Exception.Message -replace '[\r\n|]', ' ')
  exit 1
} finally {
  if ($iso) { try { Dismount-DiskImage -ImagePath $IsoPath | Out-Null } catch {} }
}
