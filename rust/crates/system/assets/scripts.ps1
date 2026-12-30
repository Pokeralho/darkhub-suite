# PowerShell 5.1 pieces, one per "#@ name" section. ASCII only. Values arrive as variables set by script() in lib.rs.
#@ prelude
$ErrorActionPreference = 'SilentlyContinue'
function DhOut($rows) { ConvertTo-Json -InputObject @($rows) -Depth 4 -Compress }
function DhHas([string]$text, [string]$needle) { if (-not $needle) { return $true }; return ($text -and $text.IndexOf($needle, [StringComparison]::OrdinalIgnoreCase) -ge 0) }
#@ scan
$inc = @($include -split '[;,]' | ForEach-Object { $_.Trim() } | Where-Object { $_ })
$exc = @($exclude -split '[;,]' | ForEach-Object { $_.Trim() } | Where-Object { $_ } | ForEach-Object { if ($_ -match '[*?]') { $_ } else { '*' + $_ + '*' } })
$gci = @{ LiteralPath = $folder; File = $true; Force = $true; ErrorAction = 'SilentlyContinue' }
if ($recurse) { $gci.Recurse = $true; $gci.Depth = if ($depth) { $depth } else { 32 } }
$files = Get-ChildItem @gci | Where-Object {
  $n = $_.Name; $f = $_.FullName
  (($inc.Count -eq 0) -or (@($inc | Where-Object { $n -like $_ }).Count -gt 0)) -and (@($exc | Where-Object { $f -like $_ }).Count -eq 0)
}
#@ sysinfo
$os = Get-CimInstance Win32_OperatingSystem
$cs = Get-CimInstance Win32_ComputerSystem
$bios = Get-CimInstance Win32_BIOS
$board = Get-CimInstance Win32_BaseBoard
$rows = New-Object System.Collections.ArrayList
function Add($k, $v) { [void]$rows.Add([pscustomobject]@{ Item = $k; Value = "$v" }) }
Add 'Computer' $env:COMPUTERNAME
Add 'User' "$env:USERDOMAIN\$env:USERNAME"
Add 'OS' $os.Caption
Add 'Version' "$($os.Version) (build $($os.BuildNumber))"
$dv = (Get-ItemProperty 'HKLM:\SOFTWARE\Microsoft\Windows NT\CurrentVersion').DisplayVersion
if ($dv) { Add 'Release' $dv }
Add 'Architecture' $os.OSArchitecture
Add 'Installed' $os.InstallDate.ToString('yyyy-MM-dd')
Add 'LastBoot' $os.LastBootUpTime.ToString('yyyy-MM-dd HH:mm')
$up = (Get-Date) - $os.LastBootUpTime
Add 'Uptime' ('{0}d {1}h {2}m' -f $up.Days, $up.Hours, $up.Minutes)
Add 'Manufacturer' $cs.Manufacturer
Add 'Model' $cs.Model
Add 'Motherboard' "$($board.Manufacturer) $($board.Product)"
Add 'BIOS' "$($bios.Manufacturer) $($bios.SMBIOSBIOSVersion) ($(if ($bios.ReleaseDate) { $bios.ReleaseDate.ToString('yyyy-MM-dd') }))"
foreach ($c in Get-CimInstance Win32_Processor) { Add 'CPU' "$($c.Name.Trim()) - $($c.NumberOfCores)C/$($c.NumberOfLogicalProcessors)T" }
Add 'RAM' ('{0:N1} GB' -f ($cs.TotalPhysicalMemory / 1GB))
Add 'RAMFree' ('{0:N1} GB' -f ($os.FreePhysicalMemory * 1KB / 1GB))
foreach ($g in Get-CimInstance Win32_VideoController) { Add 'GPU' "$($g.Name) (driver $($g.DriverVersion))" }
foreach ($d in Get-CimInstance Win32_LogicalDisk -Filter 'DriveType=3') { Add "Disk $($d.DeviceID)" ('{0:N1} GB free of {1:N1} GB ({2})' -f ($d.FreeSpace / 1GB), ($d.Size / 1GB), $d.FileSystem) }
DhOut $rows
#@ startupItems
$rows = Get-CimInstance Win32_StartupCommand | Where-Object { (DhHas $_.Name $filter) -or (DhHas $_.Command $filter) } | ForEach-Object {
  [pscustomobject]@{ Name = "$($_.Name)"; Command = "$($_.Command)"; Location = "$($_.Location)"; User = "$($_.User)" }
}
DhOut $rows
#@ scheduledTasks
$tasks = Get-ScheduledTask | Where-Object { (-not $hideMicrosoft -or $_.TaskPath -notlike '\Microsoft\*') -and ($state -eq 'All' -or "$($_.State)" -eq $state) }
$rows = $tasks | ForEach-Object {
  $act = ($_.Actions | ForEach-Object { ("$($_.Execute) $($_.Arguments)").Trim() }) -join '; '
  if ((DhHas $_.TaskName $filter) -or (DhHas $_.TaskPath $filter) -or (DhHas $act $filter)) {
    $i = $_ | Get-ScheduledTaskInfo -ErrorAction SilentlyContinue
    [pscustomobject]@{
      Name = $_.TaskName; Path = $_.TaskPath; State = "$($_.State)"; Author = "$($_.Author)"
      LastRun = if ($i -and $i.LastRunTime -and $i.LastRunTime.Year -gt 2000) { $i.LastRunTime.ToString('yyyy-MM-dd HH:mm') } else { '' }
      NextRun = if ($i -and $i.NextRunTime) { $i.NextRunTime.ToString('yyyy-MM-dd HH:mm') } else { '' }
      Action = $act
    }
  }
} | Select-Object -First 1000
DhOut $rows
#@ services
$rows = Get-CimInstance Win32_Service | Where-Object {
  ((DhHas $_.Name $filter) -or (DhHas $_.DisplayName $filter)) -and ($state -eq 'All' -or $_.State -eq $state) -and ($startMode -eq 'All' -or $_.StartMode -eq $startMode) -and (-not $hideWindows -or "$($_.PathName)" -notmatch '\\Windows\\')
} | Sort-Object DisplayName | ForEach-Object {
  [pscustomobject]@{ Name = $_.Name; DisplayName = $_.DisplayName; State = $_.State; StartMode = $_.StartMode; Account = "$($_.StartName)"; Path = "$($_.PathName)" }
}
DhOut $rows
#@ eventLog
$levels = switch ($level) { 'critical' { 1 } 'warning' { 1, 2, 3 } default { 1, 2 } }
$rows = Get-WinEvent -FilterHashtable @{ LogName = $log; Level = @($levels); StartTime = (Get-Date).AddHours(-$hours) } -MaxEvents $max -ErrorAction SilentlyContinue | ForEach-Object {
  $m = "$($_.Message)" -split "`r?`n" | Select-Object -First 1
  if ($m.Length -gt 300) { $m = $m.Substring(0, 300) + '...' }
  [pscustomobject]@{ Time = $_.TimeCreated.ToString('yyyy-MM-dd HH:mm:ss'); Level = "$($_.LevelDisplayName)"; Source = $_.ProviderName; EventId = $_.Id; Message = $m }
}
DhOut $rows
#@ envVars
$scopes = if ($scope -eq 'All') { 'User', 'Machine' } else { $scope }
$rows = foreach ($s in $scopes) {
  $vars = [Environment]::GetEnvironmentVariables([EnvironmentVariableTarget]$s)
  foreach ($k in ($vars.Keys | Sort-Object)) {
    $val = "$($vars[$k])"
    if ((DhHas $k $filter) -or (DhHas $val $filter)) { [pscustomobject]@{ Scope = $s; Name = "$k"; Value = $val } }
  }
}
DhOut $rows
#@ installedApps
$paths = @('HKLM:\Software\Microsoft\Windows\CurrentVersion\Uninstall\*', 'HKLM:\Software\WOW6432Node\Microsoft\Windows\CurrentVersion\Uninstall\*', 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\*')
$seen = @{}
$rows = Get-ItemProperty -Path $paths -ErrorAction SilentlyContinue | Where-Object {
  $_.DisplayName -and ($includeSystem -or (-not $_.SystemComponent -and -not $_.ParentKeyName -and "$($_.ReleaseType)" -notmatch 'Update|Hotfix')) -and ((DhHas $_.DisplayName $filter) -or (DhHas $_.Publisher $filter))
} | Sort-Object DisplayName | ForEach-Object {
  $key = "$($_.DisplayName)|$($_.DisplayVersion)"
  if (-not $seen.ContainsKey($key)) {
    $seen[$key] = 1
    [pscustomobject]@{
      Name = "$($_.DisplayName)"; Version = "$($_.DisplayVersion)"; Publisher = "$($_.Publisher)"; InstallDate = "$($_.InstallDate)"
      SizeMB = if ($_.EstimatedSize) { [math]::Round([double]$_.EstimatedSize / 1024, 1) } else { $null }
      Scope = if ($_.PSPath -like '*HKEY_CURRENT_USER*') { 'User' } else { 'Machine' }
    }
  }
}
DhOut $rows
#@ diskHealth
$rows = Get-PhysicalDisk | Sort-Object DeviceId | ForEach-Object {
  $r = $_ | Get-StorageReliabilityCounter -ErrorAction SilentlyContinue
  [pscustomobject]@{
    Disk = $_.FriendlyName; Media = "$($_.MediaType)"; Bus = "$($_.BusType)"; Health = "$($_.HealthStatus)"
    Status = ("$($_.OperationalStatus)"); SizeGB = [math]::Round($_.Size / 1GB, 1)
    TempC = $r.Temperature; WearPct = $r.Wear; PowerOnHours = $r.PowerOnHours; ReadErrors = $r.ReadErrorsTotal; WriteErrors = $r.WriteErrorsTotal
  }
}
DhOut $rows
#@ largeFiles
$min = [int64]$minSizeMB * 1MB
$cut = if ($olderThanDays -gt 0) { (Get-Date).AddDays(-$olderThanDays) } else { $null }
$rows = $files | Where-Object { $_.Length -ge $min -and (-not $cut -or $_.LastWriteTime -lt $cut) } | Sort-Object Length -Descending | Select-Object -First $top | ForEach-Object {
  [pscustomobject]@{ Path = $_.FullName; SizeMB = [math]::Round($_.Length / 1MB, 1); Modified = $_.LastWriteTime.ToString('yyyy-MM-dd HH:mm') }
}
DhOut $rows
#@ duplicates
$min = [int64]$minSizeKB * 1KB
# files that only exist in the cloud are left out: hashing them would download them
$cands = @($files | Where-Object { $_.Length -ge $min -and -not ([int]$_.Attributes -band 0x401000) } | Group-Object Length | Where-Object { $_.Count -gt 1 } | ForEach-Object { $_.Group }) | Select-Object -First $maxFiles
$rows = New-Object System.Collections.ArrayList
$g = 0
$cands | ForEach-Object {
  $h = Get-FileHash -LiteralPath $_.FullName -Algorithm SHA256 -ErrorAction SilentlyContinue
  if ($h) { [pscustomobject]@{ F = $_; H = $h.Hash } }
} | Group-Object H | Where-Object { $_.Count -gt 1 } | Sort-Object { $_.Group[0].F.Length * ($_.Count - 1) } -Descending | ForEach-Object {
  $g++
  foreach ($x in $_.Group) { [void]$rows.Add([pscustomobject]@{ Group = $g; Hash = $x.H.Substring(0, 16); SizeKB = [math]::Round($x.F.Length / 1KB, 1); Path = $x.F.FullName; Modified = $x.F.LastWriteTime.ToString('yyyy-MM-dd HH:mm') }) }
}
DhOut $rows
#@ cleanOldFiles
$cut = (Get-Date).AddDays(-$olderThanDays)
$start = (Get-Date).AddSeconds(-2)
if (-not $dryRun) { Add-Type -AssemblyName Microsoft.VisualBasic }
$links = @{}
# what is under a link is in another folder, maybe on a drive without a Recycle Bin
function DhLinked([string]$d) {
  while ($d.Length -gt $folder.Length) {
    if (-not $links.ContainsKey($d)) { $links[$d] = [bool]([int][IO.File]::GetAttributes($d) -band 1024) }
    if ($links[$d]) { return $true }
    $d = [IO.Path]::GetDirectoryName($d)
  }
  $false
}
$rows = @($files | Where-Object { $_.LastWriteTime -lt $cut } | Select-Object -First 5000 | ForEach-Object {
  $act = if ((DhLinked $_.DirectoryName) -or $_.Length -gt $binMax) { 'Skipped' } elseif ($dryRun) { 'Preview' } else { '' }
  if (-not $act) {
    try {
      # files in use are skipped: an error dialog from the recycle API would block this hidden process
      $s = [IO.File]::Open($_.FullName, 'Open', 'ReadWrite', 'None'); $s.Close()
      [Microsoft.VisualBasic.FileIO.FileSystem]::DeleteFile($_.FullName, 'OnlyErrorDialogs', 'SendToRecycleBin')
      $act = 'Recycled'
    } catch { $act = 'Skipped' }
  }
  [pscustomobject]@{ Path = $_.FullName; SizeKB = [math]::Round($_.Length / 1KB, 1); Modified = $_.LastWriteTime.ToString('yyyy-MM-dd HH:mm'); Action = $act }
})
# only what has its record in the bin was recycled
if (@($rows | Where-Object { $_.Action -eq 'Recycled' }).Count) {
  $bin = @{}
  $sid = [Security.Principal.WindowsIdentity]::GetCurrent().User.Value
  Get-ChildItem -LiteralPath ($binRoot + '$Recycle.Bin\' + $sid) -Filter '$I*' -File -Force | Where-Object { $_.LastWriteTime -ge $start } | ForEach-Object {
    $b = [IO.File]::ReadAllBytes($_.FullName)
    $at = if ($b[0] -eq 2) { 28 } else { 24 }
    if ($b.Length -gt $at) { $bin[[Text.Encoding]::Unicode.GetString($b, $at, $b.Length - $at).Split([char]0)[0]] = $true }
  }
  foreach ($r in $rows) { if ($r.Action -eq 'Recycled' -and -not $bin.ContainsKey($r.Path)) { $r.Action = 'Deleted' } }
}
DhOut $rows
#@ openPorts
$procs = @{}
Get-Process | ForEach-Object { $procs[[int]$_.Id] = $_.ProcessName }
$rows = New-Object System.Collections.ArrayList
if ($protocol -ne 'udp') {
  $tcp = if ($listenOnly) { Get-NetTCPConnection -State Listen -ErrorAction SilentlyContinue } else { Get-NetTCPConnection -ErrorAction SilentlyContinue }
  foreach ($c in $tcp) {
    $pn = $procs[[int]$c.OwningProcess]
    if (($port -eq 0 -or $c.LocalPort -eq $port -or $c.RemotePort -eq $port) -and (DhHas $pn $process)) {
      [void]$rows.Add([pscustomobject]@{ Protocol = 'TCP'; LocalAddress = $c.LocalAddress; LocalPort = $c.LocalPort; RemoteAddress = $c.RemoteAddress; RemotePort = $c.RemotePort; State = "$($c.State)"; PID = $c.OwningProcess; Process = $pn })
    }
  }
}
if ($protocol -ne 'tcp') {
  foreach ($u in (Get-NetUDPEndpoint -ErrorAction SilentlyContinue)) {
    $pn = $procs[[int]$u.OwningProcess]
    if (($port -eq 0 -or $u.LocalPort -eq $port) -and (DhHas $pn $process)) {
      [void]$rows.Add([pscustomobject]@{ Protocol = 'UDP'; LocalAddress = $u.LocalAddress; LocalPort = $u.LocalPort; RemoteAddress = ''; RemotePort = $null; State = ''; PID = $u.OwningProcess; Process = $pn })
    }
  }
}
DhOut ($rows | Sort-Object Protocol, LocalPort)
#@ updateHistory
$s = New-Object -ComObject Microsoft.Update.Session -ErrorAction Stop
$q = $s.CreateUpdateSearcher()
$n = $q.GetTotalHistoryCount()
$rows = @()
if ($n -gt 0) {
  $want = if ($hideDefender) { [math]::Min($count * 5, 5000) } else { $count }
  $rows = $q.QueryHistory(0, [math]::Min($n, $want)) | Where-Object { $_.Title -and (-not $hideDefender -or $_.Title -notmatch 'KB2267602|Security Intelligence|Defender Antivirus') } | Select-Object -First $count | ForEach-Object {
    [pscustomobject]@{
      Date = $_.Date.ToLocalTime().ToString('yyyy-MM-dd HH:mm'); Title = $_.Title; KB = ([regex]::Match($_.Title, 'KB\d+')).Value
      Operation = switch ($_.Operation) { 1 { 'Install' } 2 { 'Uninstall' } default { 'Other' } }
      Result = switch ($_.ResultCode) { 1 { 'InProgress' } 2 { 'Succeeded' } 3 { 'SucceededWithErrors' } 4 { 'Failed' } 5 { 'Aborted' } default { "$($_.ResultCode)" } }
    }
  }
}
DhOut $rows
#@ policies
Get-ExecutionPolicy -List | ForEach-Object { [pscustomobject]@{ scope = $_.Scope.ToString(); policy = $_.ExecutionPolicy.ToString() } } | ConvertTo-Json -Compress
#@ signatures
$rows = foreach ($p in $paths) {
  $sig = Get-AuthenticodeSignature -LiteralPath $p -ErrorAction SilentlyContinue
  [pscustomobject]@{ path = $p; status = if ($sig) { "$($sig.Status)" } else { 'Unknown' }; signer = if ($sig -and $sig.SignerCertificate) { "$($sig.SignerCertificate.Subject)" } else { '' } }
}
ConvertTo-Json -InputObject @($rows) -Compress
#@ writers
$ErrorActionPreference = 'SilentlyContinue'
$trusted = @('S-1-5-18', 'S-1-5-32-544', 'S-1-5-80-956008885-3418522649-1831038044-1853292631-2271478464')
$mask = 0x2 -bor 0x4 -bor 0x10 -bor 0x40 -bor 0x100 -bor 0x10000 -bor 0x40000 -bor 0x80000 -bor 0x10000000 -bor 0x40000000
foreach ($p in $paths) {
  if (-not (Test-Path -LiteralPath $p)) { Write-Output ('DHW|' + $p + '|(missing)'); continue }
  $acl = Get-Acl -LiteralPath $p
  if (-not $acl) { Write-Output ('DHW|' + $p + '|(unreadable)'); continue }
  $owner = try { $acl.GetOwner([Security.Principal.SecurityIdentifier]).Value } catch { '(unknown)' }
  if ($trusted -notcontains $owner) { Write-Output ('DHW|' + $p + '|' + $owner) }
  foreach ($r in $acl.Access) {
    if ([string]$r.AccessControlType -ne 'Allow') { continue }
    if (([int]$r.PropagationFlags -band 2) -ne 0) { continue }
    if (([int64]$r.FileSystemRights -band $mask) -eq 0) { continue }
    $sid = try { $r.IdentityReference.Translate([Security.Principal.SecurityIdentifier]).Value } catch { [string]$r.IdentityReference }
    if ($trusted -contains $sid) { continue }
    Write-Output ('DHW|' + $p + '|' + [string]$r.IdentityReference)
  }
}
Write-Output 'DHW-END'
#@ restorePoint
$k = 'HKLM:\SOFTWARE\Microsoft\Windows NT\CurrentVersion\SystemRestore'
$had = (Get-ItemProperty -Path $k -Name SystemRestorePointCreationFrequency -ErrorAction SilentlyContinue).SystemRestorePointCreationFrequency
Enable-ComputerRestore -Drive ($env:SystemDrive + '\') -ErrorAction SilentlyContinue
$before = Get-ComputerRestorePoint -ErrorAction SilentlyContinue | Sort-Object SequenceNumber | Select-Object -Last 1
$seqBefore = if ($before) { [int]$before.SequenceNumber } else { 0 }
try {
  Set-ItemProperty -Path $k -Name SystemRestorePointCreationFrequency -Value 0 -Type DWord -Force -ErrorAction Stop
  Checkpoint-Computer -Description 'DarkHub Checkpoint' -RestorePointType MODIFY_SETTINGS -ErrorAction Stop
} finally {
  if ($null -eq $had) { Remove-ItemProperty -Path $k -Name SystemRestorePointCreationFrequency -ErrorAction SilentlyContinue }
  else { Set-ItemProperty -Path $k -Name SystemRestorePointCreationFrequency -Value $had -Type DWord -Force -ErrorAction SilentlyContinue }
}
$after = Get-ComputerRestorePoint -ErrorAction SilentlyContinue | Sort-Object SequenceNumber | Select-Object -Last 1
if (-not $after -or [int]$after.SequenceNumber -le $seqBefore) { throw 'NO_RESTORE_POINT' }
Write-Output ('DHRP|' + $after.SequenceNumber)
#@ antivirus
$s = $null
try { $s = Get-MpComputerStatus -ErrorAction Stop } catch {}
$providers = @(); $read = $true
try { $providers = @(Get-CimInstance -Namespace root\SecurityCenter2 -ClassName AntiVirusProduct -ErrorAction Stop | Where-Object { $_.displayName } | Select-Object displayName, productState) } catch { $read = $false }
# productState bit 0x1000 = real-time scanning on; Defender's own state comes from Get-MpComputerStatus
$third = @($providers | Where-Object { $_.displayName -notmatch 'Windows Defender|Microsoft Defender' -and (([int64]$_.productState -band 0x1000) -ne 0) })
[pscustomobject]@{
  read = ($read -or $null -ne $s); names = @($providers | ForEach-Object { $_.displayName })
  antivirus = ([bool]$s.AntivirusEnabled -or $providers.Count -gt 0); realtime = ([bool]$s.RealTimeProtectionEnabled -or $third.Count -gt 0)
} | ConvertTo-Json -Compress
#@ hardware
$ErrorActionPreference = 'SilentlyContinue'
$b = Get-CimInstance Win32_BaseBoard | Select-Object -First 1
[pscustomobject]@{
  board = [pscustomobject]@{ name = $b.Product; maker = $b.Manufacturer }
  ram = @(Get-CimInstance Win32_PhysicalMemory | ForEach-Object { [pscustomobject]@{ maker = "$($_.Manufacturer)".Trim(); size = $_.Capacity; mhz = $_.ConfiguredClockSpeed; type = $_.SMBIOSMemoryType } })
  net = @(Get-NetAdapter -Physical | Where-Object { $_.InterfaceDescription -notmatch 'Bluetooth' } | Sort-Object { $_.Status -ne 'Up' } | ForEach-Object { [pscustomobject]@{ name = $_.InterfaceDescription; up = ($_.Status -eq 'Up'); speed = "$($_.LinkSpeed)"; media = "$($_.PhysicalMediaType)" } })
  audio = @(Get-CimInstance Win32_SoundDevice | ForEach-Object { [pscustomobject]@{ name = $_.Name; maker = $_.Manufacturer } })
} | ConvertTo-Json -Depth 4 -Compress
#@ components
$ErrorActionPreference = 'SilentlyContinue'
$caps = $null
try { $caps = @(Get-WindowsCapability -Online -ErrorAction Stop | ForEach-Object { [pscustomobject]@{ name = $_.Name; state = [string]$_.State } }) } catch { }
$feat = $null
try {
  $feat = @{}
  foreach ($f in $features) { $s = Get-WindowsOptionalFeature -Online -FeatureName $f -ErrorAction Stop; if ($s) { $feat[$f] = [string]$s.State } }
  # no answer at all, without an error: the servicing service (TrustedInstaller) is off
  if (-not $feat.Count) { $feat = $null }
} catch { $feat = $null }
$have = @()
# all users needs administrator, and stops the script instead of a plain error
try { $have = @(Get-AppxPackage -AllUsers -ErrorAction Stop | Where-Object { $_.Name -in $appx } | ForEach-Object { $_.Name } | Select-Object -Unique) } catch { }
if (-not $have.Count) { $have = @(Get-AppxPackage | Where-Object { $_.Name -in $appx } | ForEach-Object { $_.Name } | Select-Object -Unique) }
[pscustomobject]@{ capabilities = $caps; features = $feat; appx = @($have) } | ConvertTo-Json -Depth 4 -Compress
#@ capability
$full = $null
try {
  Unlock-DhWu
  $cap = Get-WindowsCapability -Online | Where-Object { $_.Name -like ($name + '~*') } | Select-Object -First 1
  if (-not $cap) { throw 'NOT_OFFERED' }
  $full = $cap.Name
  if ($cap.State -ne 'Installed') { Add-WindowsCapability -Online -Name $full -ErrorAction Stop | Out-Null }
} finally { Restore-DhWu }
$after = [string](Get-WindowsCapability -Online -Name $full).State
if ($after -notin 'Installed', 'InstallPending') { throw ('state: ' + $after) }
Write-Output ('DHOK|' + ($after -eq 'InstallPending'))
#@ feature
$src = if ($sxs) { @{ Source = $sxs; LimitAccess = $true } } else { @{} }
$pol = 'HKLM:\SOFTWARE\Microsoft\Windows\CurrentVersion\Policies\Servicing'
try {
  if (-not $sxs) {
    Unlock-DhWu
    # 2 = get repair files from Windows Update even when a policy points elsewhere; put back below
    Set-DhPolicy $pol 'RepairContentServerSource' 2
    Set-DhPolicy $pol 'UseWindowsUpdate' $null
  }
  if ($parent) { Enable-WindowsOptionalFeature -Online -FeatureName $parent -All -NoRestart @src -ErrorAction Stop | Out-Null }
  $res = Enable-WindowsOptionalFeature -Online -FeatureName $name -All -NoRestart @src -ErrorAction Stop
} finally { if (-not $sxs) { Restore-DhWu } }
$st = [string](Get-WindowsOptionalFeature -Online -FeatureName $name).State
if ($st -notmatch '^Enable') { throw ('state: ' + $st) }
Write-Output ('DHOK|' + ([bool]$res.RestartNeeded -or $st -eq 'EnablePending'))
#@ capabilityOff
$again = $false
foreach ($c in @(Get-WindowsCapability -Online | Where-Object { $_.Name -like ($name + '~*') -and $_.State -eq 'Installed' })) {
  $again = [bool](Remove-WindowsCapability -Online -Name $c.Name -ErrorAction Stop).RestartNeeded -or $again
}
$left = @(Get-WindowsCapability -Online | Where-Object { $_.Name -like ($name + '~*') -and $_.State -eq 'Installed' })
if ($left.Count) { throw ('state: ' + $left[0].State) }
Write-Output ('DHOK|' + $again)
#@ featureOff
# without -Remove: the files stay, and it comes back without the internet
$res = Disable-WindowsOptionalFeature -Online -FeatureName $name -NoRestart -ErrorAction Stop
$st = [string](Get-WindowsOptionalFeature -Online -FeatureName $name).State
if ($st -notmatch '^Disable') { throw ('state: ' + $st) }
Write-Output ('DHOK|' + ([bool]$res.RestartNeeded -or $st -eq 'DisablePending'))
#@ msstore
$pkg = Get-AppxPackage -AllUsers -Name Microsoft.WindowsStore | Select-Object -First 1
if ($pkg -and $pkg.InstallLocation -and (Test-Path (Join-Path $pkg.InstallLocation 'AppxManifest.xml'))) { Add-AppxPackage -DisableDevelopmentMode -Register (Join-Path $pkg.InstallLocation 'AppxManifest.xml') -ErrorAction SilentlyContinue }
if (-not (Get-AppxPackage -Name Microsoft.WindowsStore)) {
  Start-Process -FilePath "$env:SystemRoot\System32\wsreset.exe" -ArgumentList '-i' -WindowStyle Hidden
  for ($i = 0; $i -lt 60 -and -not (Get-AppxPackage -Name Microsoft.WindowsStore); $i++) { Start-Sleep -Seconds 5 }
}
if (-not (Get-AppxPackage -Name Microsoft.WindowsStore)) { throw 'NO_STORE' }
Write-Output 'DHOK|False'
#@ wingetSetup
$deps = @(Get-ChildItem -LiteralPath $dir -Recurse -Include *.appx, *.msix | Where-Object { $_.FullName -match '\\x64\\' } | ForEach-Object { $_.FullName })
Add-AppxPackage -Path $bundle -DependencyPath $deps -ForceApplicationShutdown -ErrorAction Stop
if (-not (Get-AppxPackage -Name Microsoft.DesktopAppInstaller)) { throw 'App Installer' }
Write-Output 'DHOK|False'
#@ hasAppx
Write-Output ('DHOK|' + (@(Get-AppxPackage -Name $name -ErrorAction SilentlyContinue).Count -gt 0))
#@ defender
$mp = $null; try { $mp = Get-MpPreference -ErrorAction Stop } catch {}
$ms = $null; try { $ms = Get-MpComputerStatus -ErrorAction Stop } catch {}
$srv = $null; try { $srv = [bool](Get-SmbServerConfiguration -ErrorAction Stop).EnableSMB1Protocol } catch {}
$feat = $null; try { $feat = [string](Get-WindowsOptionalFeature -Online -FeatureName SMB1Protocol -ErrorAction Stop).State } catch {}
[pscustomobject]@{
  available = ($null -ne $mp); mode = [string]$ms.AMRunningMode; antivirus = [bool]$ms.AntivirusEnabled
  ids = @($mp.AttackSurfaceReductionRules_Ids | Where-Object { $_ } | ForEach-Object { ([string]$_).ToLowerInvariant() }); actions = @($mp.AttackSurfaceReductionRules_Actions | Where-Object { $null -ne $_ } | ForEach-Object { [int]$_ })
  pua = if ($mp) { [int]$mp.PUAProtection } else { $null }; cfa = if ($mp) { [int]$mp.EnableControlledFolderAccess } else { $null }
  smbServer = $srv; smbFeature = $feat
} | ConvertTo-Json -Compress -Depth 4
#@ asrSet
if ($ids.Count) { Add-MpPreference -AttackSurfaceReductionRules_Ids ([string[]]$ids) -AttackSurfaceReductionRules_Actions $actions -ErrorAction Stop }
if ($remove.Count) { Remove-MpPreference -AttackSurfaceReductionRules_Ids ([string[]]$remove) -ErrorAction Stop }
#@ puaSet
Set-MpPreference -PUAProtection $value -ErrorAction Stop
#@ cfaSet
Set-MpPreference -EnableControlledFolderAccess $value -ErrorAction Stop
#@ smbSet
if ($null -ne $server) { Set-SmbServerConfiguration -EnableSMB1Protocol $server -Force -Confirm:$false -ErrorAction Stop }
if ($feature -eq $true) { Enable-WindowsOptionalFeature -Online -FeatureName SMB1Protocol -All -NoRestart -ErrorAction Stop | Out-Null }
if ($feature -eq $false) { Disable-WindowsOptionalFeature -Online -FeatureName SMB1Protocol -NoRestart -ErrorAction Stop | Out-Null }
#@ firewallStatus
$r = @(Get-NetFirewallRule -Group $group -ErrorAction SilentlyContinue)
Write-Output ('DHFW|' + $r.Count + '|' + @($r | Where-Object { [string]$_.Enabled -eq 'True' }).Count)
#@ firewallApply
# the old rules go once all the new ones are there: a failure in the middle takes no protection away
$old = @(Get-NetFirewallRule -Group $group -ErrorAction SilentlyContinue)
$new = @()
$run = [guid]::NewGuid().ToString('N').Substring(0, 8)
$i = 0
try { for ($at = 0; $at -lt $list.Count; $at += 1000) {
  $i++
  $part = [string[]]$list[$at..([math]::Min($at + 999, $list.Count - 1))]
  foreach ($dir in 'Outbound', 'Inbound') {
    $new += 'DarkHub-Blocklist-' + $dir + '-' + $i + '-' + $run
    New-NetFirewallRule -Name $new[-1] -DisplayName ('DarkHub blocklist ' + $dir + ' ' + $i) -Group $group -Direction $dir -Action Block -Profile Any -Enabled True -RemoteAddress $part -Description 'Managed by DarkHub: community IP blocklists' -ErrorAction Stop | Out-Null
  }
} } catch {
  foreach ($n in $new) { Remove-NetFirewallRule -Name $n -ErrorAction SilentlyContinue }
  throw
}
if ($old.Count) { $old | Remove-NetFirewallRule -ErrorAction Stop }
#@ dnsCurrent
$rows = Get-NetAdapter -Physical | Where-Object { $_.Status -eq 'Up' } | ForEach-Object { [pscustomobject]@{ index = $_.ifIndex; guid = "$($_.InterfaceGuid)"; name = $_.Name; servers = @((Get-DnsClientServerAddress -InterfaceIndex $_.ifIndex -AddressFamily IPv4).ServerAddresses); fixed = [string](Get-ItemProperty -LiteralPath ('HKLM:\SYSTEM\CurrentControlSet\Services\Tcpip\Parameters\Interfaces\' + $_.InterfaceGuid) -ErrorAction SilentlyContinue).NameServer
  v6 = [bool]($_ | Get-NetAdapterBinding -ComponentID ms_tcpip6 -ErrorAction SilentlyContinue).Enabled; servers6 = @((Get-DnsClientServerAddress -InterfaceIndex $_.ifIndex -AddressFamily IPv6 -ErrorAction SilentlyContinue).ServerAddresses); fixed6 = [string](Get-ItemProperty -LiteralPath ('HKLM:\SYSTEM\CurrentControlSet\Services\Tcpip6\Parameters\Interfaces\' + $_.InterfaceGuid) -ErrorAction SilentlyContinue).NameServer } }
ConvertTo-Json -InputObject @($rows) -Depth 3 -Compress
#@ dnsSet
# an empty list means automatic; $servers6 null leaves IPv6 as it is
if (-not $servers.Count -or ($null -ne $servers6 -and -not $servers6.Count)) {
  # the reset clears both families
  if ($null -eq $servers6) { $servers6 = @(([string](Get-ItemProperty -LiteralPath ('HKLM:\SYSTEM\CurrentControlSet\Services\Tcpip6\Parameters\Interfaces\' + $guid) -ErrorAction SilentlyContinue).NameServer) -split '[, ]+' | Where-Object { $_ }) }
  Set-DnsClientServerAddress -InterfaceIndex $index -ResetServerAddresses -ErrorAction Stop
}
$all = @(@($servers) + @($servers6) | Where-Object { $_ })
if ($all.Count) { Set-DnsClientServerAddress -InterfaceIndex $index -ServerAddresses $all -ErrorAction Stop }
Clear-DnsClientCache
#@ wu
# What was there before is written to HKLM (only administrators write there) before each change, and read back from there:
# a restore cut in the middle is finished by wuBack the next time DarkHub opens as administrator.
$DhSaved = 'HKLM:\SOFTWARE\DarkHub\WuRestore'
$DhServices = 'wuauserv', 'bits', 'dosvc', 'cryptsvc', 'trustedinstaller'
$DhPolicies = @{
  'HKLM:\SOFTWARE\Policies\Microsoft\Windows\WindowsUpdate' = 'ExcludeWUDriversInQualityUpdate', 'DoNotConnectToWindowsUpdateInternetLocations'
  'HKLM:\SOFTWARE\Microsoft\Windows\CurrentVersion\Policies\Servicing' = 'RepairContentServerSource', 'UseWindowsUpdate'
}
function Save-Dh([string]$n, $v) {
  if (-not (Test-Path -LiteralPath $DhSaved)) { New-Item -Path $DhSaved -Force -ErrorAction Stop | Out-Null }
  # a record already there is older: that is the original
  if ($null -eq (Get-ItemProperty -LiteralPath $DhSaved).$n) { New-ItemProperty -LiteralPath $DhSaved -Name $n -Value ([string]$v) -PropertyType String -ErrorAction Stop | Out-Null }
}
function Set-DhSvcStart([string]$n, [int]$v) {
  $map = @{ 2 = 'auto'; 3 = 'demand'; 4 = 'disabled' }
  & sc.exe config $n start= $map[$v] 2>&1 | Out-Null
  if ($LASTEXITCODE -ne 0) { Set-ItemProperty -LiteralPath ('HKLM:\SYSTEM\CurrentControlSet\Services\' + $n) -Name Start -Value $v -Type DWord -Force -ErrorAction SilentlyContinue }
}
function Set-DhPolicy([string]$key, [string]$name, $v) {
  $cur = (Get-ItemProperty -LiteralPath $key -ErrorAction SilentlyContinue).$name
  if ($cur -eq $v) { return }
  if (-not (Test-Path -LiteralPath $key)) { Save-Dh ('made|' + $key) 1; New-Item -Path $key -Force -ErrorAction Stop | Out-Null }
  Save-Dh ('policy|' + $key + '|' + $name) $(if ($null -eq $cur) { 'none' } else { $cur })
  if ($null -eq $v) { Remove-ItemProperty -LiteralPath $key -Name $name -ErrorAction Stop } else { Set-ItemProperty -LiteralPath $key -Name $name -Value $v -Type DWord -Force -ErrorAction Stop }
}
function Unlock-DhWu {
  # cryptsvc checks the signature of every download, trustedinstaller installs: stripped systems disable them too
  foreach ($n in $DhServices) {
    if ((Get-ItemProperty -LiteralPath ('HKLM:\SYSTEM\CurrentControlSet\Services\' + $n) -ErrorAction SilentlyContinue).Start -eq 4) { Save-Dh ('service|' + $n) 4; Set-DhSvcStart $n 3 }
  }
  $pk = 'HKLM:\SOFTWARE\Policies\Microsoft\Windows\WindowsUpdate'
  foreach ($name in $DhPolicies[$pk]) { if ((Get-ItemProperty -LiteralPath $pk -ErrorAction SilentlyContinue).$name -eq 1) { Set-DhPolicy $pk $name 0 } }
  Start-Service -Name wuauserv -ErrorAction Stop
}
# puts back what is recorded; each record goes away only once its value is confirmed
function Restore-DhWu {
  if (-not (Test-Path -LiteralPath $DhSaved)) { return }
  $all = Get-ItemProperty -LiteralPath $DhSaved
  foreach ($key in $DhPolicies.Keys) {
    foreach ($name in $DhPolicies[$key]) {
      $id = 'policy|' + $key + '|' + $name
      $v = $all.$id
      if ($null -eq $v) { continue }
      if ($v -eq 'none') { Remove-ItemProperty -LiteralPath $key -Name $name -ErrorAction SilentlyContinue } else { Set-ItemProperty -LiteralPath $key -Name $name -Value ([int]$v) -Type DWord -Force -ErrorAction SilentlyContinue }
      $now = (Get-ItemProperty -LiteralPath $key -ErrorAction SilentlyContinue).$name
      if (($v -eq 'none' -and $null -eq $now) -or [string]$now -eq $v) { Remove-ItemProperty -LiteralPath $DhSaved -Name $id }
    }
    if ($null -ne $all.('made|' + $key)) {
      $k = Get-Item -LiteralPath $key -ErrorAction SilentlyContinue
      if ($k -and -not $k.ValueCount -and -not $k.SubKeyCount) { Remove-Item -LiteralPath $key -Force -ErrorAction SilentlyContinue }
      Remove-ItemProperty -LiteralPath $DhSaved -Name ('made|' + $key)
    }
  }
  foreach ($n in $DhServices) {
    if ($null -eq $all.('service|' + $n)) { continue }
    Stop-Service -Name $n -Force -ErrorAction SilentlyContinue
    Set-DhSvcStart $n 4
    if ((Get-ItemProperty -LiteralPath ('HKLM:\SYSTEM\CurrentControlSet\Services\' + $n)).Start -eq 4) { Remove-ItemProperty -LiteralPath $DhSaved -Name ('service|' + $n) }
  }
  if (-not (Get-Item -LiteralPath $DhSaved).ValueCount) { Remove-Item -LiteralPath $DhSaved -Force }
}
#@ wuBack
Restore-DhWu
if (Test-Path -LiteralPath $DhSaved) { throw 'WU_LEFT' }
