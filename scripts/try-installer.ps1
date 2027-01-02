# Installs the real setup on a machine of GitHub, opens the real DarkHub as administrator and checks what the installer asks:
# the silent arguments, the first opening, what it costs in the tray and the update from the published 1.2.7. It installs and
# removes programs and writes in the data folder of DarkHub, so it refuses to run anywhere else. Nothing here installs a driver.
#   powershell -File scripts\try-installer.ps1 <DarkHub-Setup-x.y.z.exe> <folder for the results>
param([Parameter(Mandatory)][string]$Setup, [Parameter(Mandatory)][string]$Out)
$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue' # with the bar, a download takes many times longer
if ($env:GITHUB_ACTIONS -ne 'true') { throw 'only for the machines of GitHub: it installs and removes DarkHub and its data' }
$Setup = (Resolve-Path $Setup).Path
$Out = (New-Item -ItemType Directory -Force $Out).FullName

$install = Join-Path $env:ProgramFiles 'DarkHub'
$exe = Join-Path $install 'DarkHub.exe'
$data = Join-Path $env:APPDATA 'DarkHub Native'
$choicesDir = Join-Path $env:ProgramData 'DarkHub-Choices'
$choices = Join-Path $choicesDir 'choices.json'
$key = 'HKLM:\SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\DarkHubNative'
$old = 'https://github.com/Pokeralho/darkhub-suite/releases/download/v1.2.7/DarkHub-Setup-1.2.7.exe'
$oldHash = 'e9ad2f1fcf39c5e3515f95d73820765106aa167f80c3eabf4b3b24dd1de805d0' # docs/darkos/INTEGRATION.md
# desk is recommended only on Windows 11 (server 2025 counts)
$eleven = [Environment]::OSVersion.Version.Build -ge 22000
$ready = 'desk', 'overlay', 'monitor', 'savebackup', 'networktools', 'share', 'maintenance', 'autoclicker'
$sensitive = 'clips', 'realtime', 'sound', 'pawnio', 'fans'
$measures = @()
$script:failed = 0

function Say([string]$line) { Write-Host $line; Add-Content -LiteralPath "$Out\results.txt" -Value $line -Encoding UTF8 }
function Show-Crash {
  if (Test-Path -LiteralPath "$data\crash.log") {
    Say '--- crash.log ---'
    Get-Content -LiteralPath "$data\crash.log" -Tail 40 | ForEach-Object { Say $_ }
    Say '-----------------'
  }
}
function Check([string]$what, [bool]$ok, [string]$detail = '') {
  if ($ok) { Say "PASS  $what" } else { Say "FAIL  $what  $detail"; $script:failed++; Show-Crash }
}
function Warn([string]$what) { Say "WARN  $what"; Write-Host "::warning::$what" }

function Wait-Until([int]$seconds, [scriptblock]$done) {
  $clock = [Diagnostics.Stopwatch]::StartNew()
  while ($clock.Elapsed.TotalSeconds -lt $seconds) {
    if (& $done) { return $true }
    Start-Sleep -Milliseconds 500
  }
  return [bool](& $done)
}
# the exit code, or 'timeout'
function Run([string]$file, [string]$arguments, [int]$seconds) {
  $p = Start-Process -FilePath $file -ArgumentList $arguments -WorkingDirectory $env:TEMP -PassThru
  $null = $p.Handle # Windows PowerShell loses the exit code without it
  if (-not $p.WaitForExit($seconds * 1000)) { try { $p.Kill() } catch { }; return 'timeout' }
  return $p.ExitCode
}
# DarkHub may start a second time by itself (ANGLE, where there is no OpenGL): it is found by where it runs from, never by
# the process that was started here
function Get-Ours {
  @(Get-Process | Where-Object { $_.Name -like 'DarkHub*' -and $_.Name -notlike 'DarkHub-Setup*' -or ($_.Path -and $_.Path.StartsWith("$install\", [StringComparison]::OrdinalIgnoreCase)) })
}
function Stop-Ours {
  Get-Ours | Stop-Process -Force -ErrorAction SilentlyContinue
  $null = Wait-Until 15 { @(Get-Ours).Count -eq 0 }
}
# true once the program listens to the order to close (app/src/shell.rs), which is also when it is up
function Send-Quit([switch]$only_ask) {
  $h = $null
  if (-not [Threading.EventWaitHandle]::TryOpenExisting('Local\DarkHubNative.Quit', [ref]$h)) { return $false }
  if (-not $only_ask) { $null = $h.Set() }
  $h.Dispose()
  return $true
}
function Open-Tray {
  $null = Start-Process -FilePath $exe -ArgumentList '--tray' -WorkingDirectory $env:TEMP
  # up to a minute of it is waiting for a taskbar, which this machine may not have
  Check 'DarkHub opens in the tray' (Wait-Until 120 { Send-Quit -only_ask })
}
# closed as the installer does it
function Close-DarkHub {
  $null = Send-Quit
  Check 'DarkHub closes when asked' (Wait-Until 30 { -not (Get-Process -Name DarkHub -ErrorAction SilentlyContinue) })
  Stop-Ours
}
function Read-Json([string]$file) {
  try { Get-Content -LiteralPath $file -Raw -Encoding UTF8 -ErrorAction Stop | ConvertFrom-Json } catch { $null }
}
function Write-Text([string]$file, [string]$text) { [IO.File]::WriteAllText($file, $text) } # no mark at the beginning
function Count-Pending {
  $s = Read-Json "$data\settings.json"
  if ($null -eq $s -or $null -eq $s.pending) { return -1 }
  return @($s.pending.PSObject.Properties).Count
}
# what a file of DarkHub says about one switch; without the file, what that function does out of the box
function Read-Switch([string]$file, [string[]]$path, [bool]$without) {
  $j = Read-Json "$data\$file"
  foreach ($k in $path) { if ($null -eq $j) { return $without }; $j = $j.$k }
  if ($null -eq $j) { return $without }
  return [bool]$j
}
function Get-State {
  $m = Read-Json "$data\maintenance.json"
  $tasks = $false
  if ($m -and $m.tasks) { $tasks = @($m.tasks.PSObject.Properties | Where-Object { $_.Value.enabled }).Count -gt 0 }
  # the page of the sound names its file with the extension, and saving adds another
  $sound = if (Test-Path -LiteralPath "$data\sound.json.json") { 'sound.json.json' } else { 'sound.json' }
  [ordered]@{
    desk = Read-Switch 'desk.json' @('on') $false
    overlay = Read-Switch 'overlay.json' @('settings', 'on') $false
    monitor = Read-Switch 'sensor-alerts.json' @('on') $false
    savebackup = Read-Switch 'saves.json' @('autoOnExit') $false
    networktools = Read-Switch 'network-drops.json' @('on') $false
    share = Read-Switch 'share.json' @('config', 'watch') $true
    maintenance = $tasks
    autoclicker = Read-Switch 'autoclicker.json' @('on') $true
    clips = Read-Switch 'clips.json' @('replay') $false
    realtime = Read-Switch 'realtime.json' @('protection', 'enabled') $false
    sound = Read-Switch $sound @('shortcut') $false
    pawnio = Test-Path 'HKLM:\SYSTEM\CurrentControlSet\Services\PawnIO'
    fans = Read-Switch 'fans.json' @('on') $false
  }
}
function Install([string]$file, [string]$arguments) {
  $code = Run $file $arguments 420
  Check "install $arguments ends with 0" ($code -eq 0) "code $code"
  Check 'DarkHub is in Program Files and in the list of Windows' ((Test-Path -LiteralPath $exe) -and (Test-Path $key))
}
function Uninstall {
  Stop-Ours
  $un = Join-Path $env:TEMP 'darkhub-try-un.exe'
  Copy-Item -LiteralPath "$install\Uninstall.exe" $un -Force
  # _?= last and without quotes: it works where it is, and its end is the end of the work (setup\src\engine.rs)
  $code = Run $un "/S _?=$install" 300
  Check 'silent uninstall ends with 0' ($code -eq 0) "code $code"
  Check 'nothing of the program stays' (-not (Test-Path -LiteralPath $exe) -and -not (Test-Path $key))
  Check 'the choices of the installer are gone' (-not (Test-Path -LiteralPath $choicesDir))
  Stop-Ours
  if (Test-Path -LiteralPath $data) { Remove-Item -LiteralPath $data -Recurse -Force }
}
# the first opening, the welcome seen (as its button leaves the file), and the opening that passes the choices on
function Open-AsNew([hashtable]$want) {
  Open-Tray
  Check 'the first opening keeps the choices to pass on' (Wait-Until 60 { (Count-Pending) -eq $want.Count }) "pending: $(Count-Pending), expected $($want.Count)"
  Start-Sleep 15
  $s = Read-Json "$data\settings.json"
  Check 'language is en-US, welcome not seen' ($s.language -eq 'en-US' -and -not $s.welcomed) "$($s.language) $($s.welcomed)"
  $wrong = @($want.Keys | Where-Object { $s.pending.$_ -ne $want[$_] })
  Check 'pending is what was chosen' ($wrong.Count -eq 0) "differs: $wrong"
  $state = Get-State
  # share and the clicker are on out of the box: they are not something that was applied
  $applied = @($state.Keys | Where-Object { $state[$_] -and $_ -notin 'share', 'autoclicker', 'pawnio' })
  Check 'nothing is applied before the welcome' ($applied.Count -eq 0) "on: $applied"
  Check 'the desktop does not run before the welcome' (-not (Get-Process -Name DarkHubDesk -ErrorAction SilentlyContinue))
  Close-DarkHub
  $text = [IO.File]::ReadAllText("$data\settings.json")
  Write-Text "$data\settings.json" ($text -replace '"welcomed":\s*false', '"welcomed": true')
  Open-Tray
  Check 'every choice reaches its page within 90 s' (Wait-Until 90 { (Count-Pending) -eq 0 }) "left: $((Read-Json "$data\settings.json").pending | ConvertTo-Json -Compress)"
  Start-Sleep 15
}
function Check-State([hashtable]$want) {
  $state = Get-State
  foreach ($id in $state.Keys) {
    Check "$id is $(if ($want[$id]) { 'on' } else { 'off' })" ($state[$id] -eq $want[$id]) "its file says $($state[$id])"
  }
}
# processor and private memory of all that DarkHub runs, over 30 s
function Measure-Ours([string]$label) {
  Start-Sleep 20
  $before = @{}
  foreach ($p in Get-Ours) { $before[$p.Id] = $p.TotalProcessorTime.TotalSeconds }
  $clock = [Diagnostics.Stopwatch]::StartNew()
  Start-Sleep 30
  $after = @(Get-Ours)
  $seconds = $clock.Elapsed.TotalSeconds
  $cpu = 0.0
  $memory = 0.0
  foreach ($p in $after) {
    $cpu += $p.TotalProcessorTime.TotalSeconds - [double]$before[$p.Id]
    $memory += $p.PrivateMemorySize64
  }
  $window = @($after | Where-Object { $_.MainWindowHandle -ne 0 -and $_.Name -eq 'DarkHub' }).Count -gt 0
  $names = ($after | ForEach-Object { $_.Name } | Sort-Object) -join ', '
  $row = '| {0} | {1:N1} | {2:N0} | {3} | {4} |' -f $label, (100 * $cpu / $seconds / [Environment]::ProcessorCount), ($memory / 1MB), $names, $(if ($window) { 'yes' } else { 'no' })
  Say "measured  $row"
  return $row
}
# a part that stops does not hide the others; it also leaves nothing running
function Part([string]$name, [scriptblock]$body) {
  Say ''
  Say "== $name"
  try { & $body } catch { Check "$name ran to its end" $false "$_ $($_.ScriptStackTrace)" }
  Stop-Ours
}

if (Test-Path -LiteralPath $install) { throw "there is already a DarkHub in $install" }
try {
  Part 'a. a name that is not known' {
    $code = Run $Setup '/S --functions=nothing-like-this' 120
    Check 'code 2' ($code -eq 2) "code $code"
    Check 'nothing installed' (-not (Test-Path -LiteralPath $install) -and -not (Test-Path $key) -and -not (Test-Path -LiteralPath $choicesDir))
  }

  Part 'b. /S alone is as before' {
    Install $Setup '/S'
    Check 'no choices folder' (-not (Test-Path -LiteralPath $choicesDir))
    Check 'no data of DarkHub' (-not (Test-Path -LiteralPath $data))
    Uninstall
  }

  $recommended = @{}
  foreach ($id in $ready) { $recommended[$id] = $id -ne 'desk' -or $eleven }
  foreach ($id in $sensitive) { $recommended[$id] = $false }
  $minimal = @{}
  foreach ($id in $ready + $sensitive) { $minimal[$id] = $false }

  Part 'c. new install with recommended in English' {
    Install $Setup '/S --functions=recommended --lang=en-US'
    $script:newHash = (Get-FileHash -LiteralPath $exe).Hash
    Check 'choices.json is there' (Test-Path -LiteralPath $choices)
    Copy-Item -LiteralPath $choices "$Out\choices.json"
    $listing = @(icacls $choicesDir) + @(icacls $choices)
    $listing | ForEach-Object { Say "      $_" }
    # by identifier: the names of the groups change with the language. Write, delete, change rights or owner, generic write or all
    $writes = 0x500D0156
    foreach ($path in $choicesDir, $choices) {
      $acl = Get-Acl -LiteralPath $path
      $others = @($acl.GetAccessRules($true, $true, [Security.Principal.SecurityIdentifier]) | Where-Object {
          $_.AccessControlType -eq 'Allow' -and ([int]$_.FileSystemRights -band $writes) -and $_.IdentityReference.Value -notin 'S-1-5-18', 'S-1-5-32-544' })
      $owner = $acl.GetOwner([Security.Principal.SecurityIdentifier]).Value
      Check "only administrators and SYSTEM write $path" ($others.Count -eq 0) "others: $($others.IdentityReference)"
      # of the folder also the owner, who could give the rights away; the file is of whichever administrator wrote it
      if ($path -eq $choicesDir) { Check "the folder belongs to the administrators" ($owner -in 'S-1-5-18', 'S-1-5-32-544') "owner: $owner" }
    }
    $c = Read-Json $choices
    $keys = @($c.on.PSObject.Properties | ForEach-Object Name)
    $wrong = @($recommended.Keys | Where-Object { $c.on.$_ -ne $recommended[$_] })
    Check 'choices.json says en-US and recommended' ($c.language -eq 'en-US' -and $keys.Count -eq $recommended.Count -and $wrong.Count -eq 0) "language $($c.language), keys $keys, differs $wrong"
    Check 'the installer makes no data of DarkHub' (-not (Test-Path -LiteralPath $data))

    Open-AsNew $recommended
    Check-State $recommended
    if ($recommended.desk -and -not (Get-Process -Name DarkHubDesk -ErrorAction SilentlyContinue)) {
      Warn 'the desktop is on in its file but DarkHubDesk is not running: a server with no graphics card cannot prove that it draws'
    } elseif ($recommended.desk) {
      Warn 'DarkHubDesk is running, but what it draws is not proven here: a server, no graphics card, maybe no Explorer'
    }
    $script:measures += Measure-Ours 'recommended'
    Close-DarkHub
    Copy-Item -LiteralPath "$data\settings.json" "$Out\settings-recommended.json"

    # the same first opening for the measure of "nothing": new data, and the file of the installer with everything off
    Stop-Ours
    Remove-Item -LiteralPath $data -Recurse -Force
    foreach ($id in @($c.on.PSObject.Properties | ForEach-Object Name)) { $c.on.$id = $false }
    Write-Text $choices (ConvertTo-Json $c -Depth 5)
    Say '      again as a new person, with every switch of choices.json off'
    Open-AsNew $minimal
    Check-State $minimal
    $script:measures += Measure-Ours 'minimal'
    Close-DarkHub
  }

  Part 'd. what it costs in the tray' {
    Check 'both measures were taken' ($script:measures.Count -eq 2)
    $taskbar = if (Get-Process -Name explorer -ErrorAction SilentlyContinue) { 'yes' } else { 'no' }
    $graphics = (Get-CimInstance Win32_VideoController | ForEach-Object Name) -join ', '
    $system = (Get-CimInstance Win32_OperatingSystem).Caption
    $table = @(
      '# DarkHub hidden in the tray, 30 s', '',
      "Machine of GitHub: $system, $([Environment]::ProcessorCount) logical processors, no graphics card ($graphics). Drawing is by software. Explorer running: $taskbar.",
      'Processor is the share of all cores; memory is private, of every process of DarkHub. Not what a PC with a graphics card shows.', '',
      '| Choices | CPU % | Memory MB | Processes | Window on screen |', '|---|---|---|---|---|') + $script:measures
    Set-Content -LiteralPath "$Out\measures.md" -Value $table -Encoding UTF8
    $table | ForEach-Object { Say $_ }
  }

  Part 'e. update from the published 1.2.7' {
    if (Test-Path -LiteralPath $exe) { Uninstall }
    if (Test-Path -LiteralPath $data) { Remove-Item -LiteralPath $data -Recurse -Force }
    $before = Join-Path $env:TEMP 'DarkHub-Setup-1.2.7.exe'
    Invoke-WebRequest -Uri $old -OutFile $before -UseBasicParsing -TimeoutSec 240
    $hash = (Get-FileHash -LiteralPath $before -Algorithm SHA256).Hash
    if ($hash -ne $oldHash) { throw "the 1.2.7 that was downloaded is not the published one: $hash" }
    Install $before '/S'
    $oldExe = (Get-FileHash -LiteralPath $exe).Hash
    Open-Tray
    Check '1.2.7 makes its settings' (Wait-Until 60 { Test-Path -LiteralPath "$data\settings.json" })
    Start-Sleep 10
    Close-DarkHub

    $s = Read-Json "$data\settings.json"
    $s.language = 'pt-BR'
    $s.welcomed = $true
    $s.pins = @('monitor')
    Write-Text "$data\settings.json" (ConvertTo-Json $s -Depth 10)
    $overlay = Read-Json "$data\overlay.json"
    if ($overlay -and $overlay.settings) { $overlay.settings.on = $true; Write-Text "$data\overlay.json" (ConvertTo-Json $overlay -Depth 20) }
    else { Write-Text "$data\overlay.json" '{"version":2,"settings":{"on":true}}' }
    $desk = Read-Json "$data\desk.json"
    if ($desk) { $desk.on = $false; Write-Text "$data\desk.json" (ConvertTo-Json $desk -Depth 20) }

    Install $Setup '/S --updated'
    $now = (Get-FileHash -LiteralPath $exe).Hash
    Check 'the new DarkHub.exe is there' ($now -ne $oldExe -and (-not $script:newHash -or $now -eq $script:newHash))
    Check 'the update writes no choices' (-not (Test-Path -LiteralPath $choicesDir))
    Open-Tray
    Start-Sleep 30
    Close-DarkHub
    $s = Read-Json "$data\settings.json"
    Copy-Item -LiteralPath "$data\settings.json" "$Out\settings-updated.json"
    Check 'language stays pt-BR' ($s.language -eq 'pt-BR') $s.language
    Check 'welcomed stays' ([bool]$s.welcomed)
    Check 'the pin stays' ((@($s.pins) -join ',') -eq 'monitor') "$($s.pins)"
    Check 'nothing is pending' ((Count-Pending) -eq 0) "$(Count-Pending)"
    $state = Get-State
    Check 'the overlay stays on' $state.overlay
    Check 'the desktop stays off' (-not $state.desk -and -not (Get-Process -Name DarkHubDesk -ErrorAction SilentlyContinue))
    Uninstall
  }
} finally {
  Stop-Ours
  Show-Crash
  Say ''
  Say $(if ($script:failed) { "$($script:failed) checks FAILED" } else { 'all checks passed' })
}
if ($script:failed) { exit 1 }
exit 0
