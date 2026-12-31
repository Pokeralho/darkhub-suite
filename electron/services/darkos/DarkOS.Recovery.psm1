# DarkOS.Recovery.psm1 - DarkOS change catalog / manifest / recovery engine
# ModuleVersion: 14  (bump on every behaviour change: DarkHub runs the newest of installed vs bundled)
# Windows PowerShell 5.1, ASCII only. Shared by first-boot provisioning and DarkHub Suite.
# Every system interaction goes through a backend table ($script:DK.Backend). The "Real" backend
# touches the system; the "Fake" backend (DryRun) keeps an in-memory state persisted to
# <Root>\dryrun-state.json and never touches the system. Tests only use DryRun.

# Version 1.0: catch uninitialized variables but allow reading optional keys from hashtables /
# ordered dictionaries that were re-hydrated from JSON (missing keys return $null, not an error).
Set-StrictMode -Version 1.0

# Read cache, active only while Get-DarkOSStatus or Get-DarkOSRemovedApps runs (see Invoke-Dk). Declared here because of StrictMode.
$script:DkReadCache = $null
$script:DK = @{
    Root            = (Join-Path $env:ProgramData 'DarkOS')
    DryRun          = $false
    MutexName       = 'Global\DarkOSManifest'
    Backend         = $null
    BackendName     = 'Real'
    Version         = '1.1.0'
    LockDepth       = 0
    Mutex           = $null
    HiveMount       = $null
    HiveDepth       = 0
    SaveEvery       = 5000
    ProgressHandler = $null
    ProgressRange   = @(0, 100)
    Mode            = 'DarkOS'
    CatalogPath     = $null
    Catalog         = $null
    Shared          = $null
    Person          = $null
    UltimateGuid    = 'e9a42b02-d5df-448d-aa00-03f14749eb61'
    HighPerfGuid    = '8c5e7fda-e8bf-4a96-9a85-cf2db1f4b5a0'
    DarkOSPlanGuid  = '3f0c4c5e-6d8b-4a3a-9f2e-0da7c0de0001'
}

$script:DkWindowsExcluded = @('ui.start.pins', 'onedrive.preventSetup.defaultUser')
$script:Profiles = @('darkosDefault', 'competitive', 'maxPerformance')

# ---------------------------------------------------------------- paths / environment
function Get-DkPath {
    param([ValidateSet('Root', 'Recovery', 'Manifest', 'Catalog', 'Policy', 'AppPackages', 'AppIndex', 'Snapshots', 'Logs', 'Files', 'FakeState')][string]$Name)
    $r = $script:DK.Root
    switch ($Name) {
        'Root'        { return $r }
        'Recovery'    { return (Join-Path $r 'Recovery') }
        'Manifest'    { return (Join-Path $r 'Recovery\manifest.json') }
        'Policy'      { return (Join-Path $r 'Recovery\policy') }
        'Catalog'     { if ($script:DK.CatalogPath) { return $script:DK.CatalogPath }; return (Join-Path $r 'Recovery\policy\catalog.json') }
        'AppPackages' { return (Join-Path $r 'Recovery\AppPackages') }
        'AppIndex'    { return (Join-Path $r 'Recovery\AppPackages\index.json') }
        'Snapshots'   { return (Join-Path $r 'Recovery\Snapshots') }
        'Files'       { return (Join-Path $r 'Recovery\Files') }
        'Logs'        { return (Join-Path $r 'Logs') }
        'FakeState'   { return (Join-Path $r 'dryrun-state.json') }
    }
}

function Set-DarkOSEnvironment {
    <# Configures root / dry-run / progress callback. -DryRun selects the fake backend (no system access). #>
    [CmdletBinding()]
    param([string]$Root, [switch]$DryRun, [scriptblock]$ProgressHandler, [hashtable]$FakeState,
        [ValidateSet('DarkOS', 'Windows')][string]$Mode, [string]$CatalogPath, [string]$Person)
    if ($Root) { $script:DK.Root = $Root }
    # Windows mode: DarkOS tweaks applied one by one on a stock Windows, with their own state folder and the
    # catalog shipped with DarkHub. "defaultUser" items target the current user instead of the Default hive.
    if ($Mode) { $script:DK.Mode = $Mode }
    if ($CatalogPath) { $script:DK.CatalogPath = $CatalogPath }
    if ($PSBoundParameters.ContainsKey('ProgressHandler')) { $script:DK.ProgressHandler = $ProgressHandler }
    if ($DryRun) {
        $script:DK.DryRun = $true
        $script:DK.BackendName = 'Fake'
        $script:DK.MutexName = 'Local\DarkOSManifestDryRun'
        $script:DK.Backend = New-DkFakeBackend
        if ($FakeState) { Save-DkFakeState $FakeState }
    }
    $script:DK.Catalog = $null; $script:DK.Shared = $null
    # the SID of a person (local, domain or Entra), signed in now. Windows mode already works in the account in use.
    if ($PSBoundParameters.ContainsKey('Person')) {
        $script:DK.Person = $null
        if ($script:DK.Mode -eq 'DarkOS' -and $Person -match '^S-1-(5-21|12-1)(-\d+)+$' -and (Invoke-Dk 'AccountHere' @($Person))) { $script:DK.Person = $Person }
    }
    return [pscustomobject]@{ root = $script:DK.Root; dryRun = $script:DK.DryRun; backend = $script:DK.BackendName }
}

function Get-DkBackend {
    if (-not $script:DK.Backend) { $script:DK.Backend = New-DkRealBackend; $script:DK.BackendName = 'Real' }
    return $script:DK.Backend
}

function Invoke-Dk {
    param([string]$Op, [object[]]$ArgList = @())
    $b = Get-DkBackend
    if (-not $b.ContainsKey($Op)) { throw "Backend sem operacao: $Op" }
    # Read cache (only while Get-DarkOSStatus runs): the Appx enumerations cost ~0.5 s each and ran once per item.
    if ($null -ne $script:DkReadCache) {
        if ($Op -eq 'AppxProvisionedList') {
            if (-not $script:DkReadCache.ContainsKey('prov')) { $v = (& $b[$Op]); $script:DkReadCache['prov'] = @($v) }
            return $script:DkReadCache['prov']
        }
        if ($Op -eq 'AppxInstalledList') {
            if (-not $script:DkReadCache.ContainsKey('inst')) { $v = (& $b[$Op] '*'); $script:DkReadCache['inst'] = @($v) }
            $like = [string]$ArgList[0]
            return @($script:DkReadCache['inst'] | Where-Object { $_.name -like $like })
        }
        if ($Op -eq 'SvcGet' -and $b.ContainsKey('SvcGetAll')) {
            if (-not $script:DkReadCache.ContainsKey('svc')) { $script:DkReadCache['svc'] = (& $b['SvcGetAll']) }
            $k = ([string]$ArgList[0]).ToLowerInvariant()
            if ($script:DkReadCache['svc'].ContainsKey($k)) { return $script:DkReadCache['svc'][$k] }
            return $null
        }
        if ($Op -eq 'TaskGet' -and $b.ContainsKey('TaskGetAll')) {
            if (-not $script:DkReadCache.ContainsKey('task')) { $script:DkReadCache['task'] = (& $b['TaskGetAll']) }
            $k = ("$($ArgList[0])|$($ArgList[1])").ToLowerInvariant()
            if ($script:DkReadCache['task'].ContainsKey($k)) { return $script:DkReadCache['task'][$k] }
            return @{ state = 'Missing'; exists = $false }
        }
    }
    return (& $b[$Op] @ArgList)
}

function Write-DkProgress {
    param([int]$Percent, [string]$Message)
    # a command made of several others gives each its share of the bar
    $lo = $script:DK.ProgressRange[0]; $hi = $script:DK.ProgressRange[1]
    if ($script:DK.ProgressHandler) { try { & $script:DK.ProgressHandler ([int]($lo + $Percent * ($hi - $lo) / 100)) $Message } catch { } }
}

function Get-DkTimestamp { return (Get-Date).ToUniversalTime().ToString('yyyy-MM-ddTHH:mm:ssZ') }

# DWord helpers: catalog stores unsigned values (e.g. 0xFFF6823B); the registry provider returns Int32.
function ConvertTo-DkSignedDword {
    param($Value)
    $u = [uint32]([int64]$Value -band 0xFFFFFFFFL)
    return [BitConverter]::ToInt32([BitConverter]::GetBytes($u), 0)
}
function ConvertTo-DkUInt32 {
    param($Value)
    return [uint32]([int64]$Value -band 0xFFFFFFFFL)
}
function Test-DkRegValueEqual {
    param($Type, $Actual, $Expected)
    if ($Type -eq 'DWord') {
        try { return ((ConvertTo-DkUInt32 $Actual) -eq (ConvertTo-DkUInt32 $Expected)) } catch { return $false }
    }
    return ([string]$Actual -eq [string]$Expected)
}

function Write-DkLog {
    param([string]$Message, [string]$Level = 'INFO')
    try {
        $dir = Get-DkPath Logs
        if (-not (Test-Path -LiteralPath $dir)) { New-Item -ItemType Directory -Path $dir -Force | Out-Null }
        $clean = $Message -replace '(?i)(password|senha)\s*[:=]\s*\S+', '$1=***'
        $line = '{0} [{1}] {2}' -f (Get-DkTimestamp), $Level, $clean
        [System.IO.File]::AppendAllText((Join-Path $dir 'recovery.log'), $line + [Environment]::NewLine)
    } catch { }
}

# ---------------------------------------------------------------- JSON helpers
function ConvertTo-DkHashtable {
    param($InputObject)
    if ($null -eq $InputObject) { return $null }
    if ($InputObject -is [System.Collections.IDictionary]) {
        $h = [ordered]@{}
        foreach ($k in @($InputObject.Keys)) { $h[[string]$k] = ConvertTo-DkHashtable $InputObject[$k] }
        return $h
    }
    if ($InputObject -is [System.Management.Automation.PSCustomObject]) {
        $h = [ordered]@{}
        foreach ($p in $InputObject.PSObject.Properties) { $h[$p.Name] = ConvertTo-DkHashtable $p.Value }
        return $h
    }
    if (($InputObject -is [System.Collections.IEnumerable]) -and -not ($InputObject -is [string])) {
        $list = New-Object System.Collections.ArrayList
        foreach ($i in $InputObject) { [void]$list.Add((ConvertTo-DkHashtable $i)) }
        return , ($list.ToArray())
    }
    return $InputObject
}

function Test-DkFileBusy {
    param($ErrorRecord)
    $e = $ErrorRecord.Exception.GetBaseException()
    return ($e -is [System.IO.IOException] -or $e -is [System.UnauthorizedAccessException])
}

# An antivirus, a backup or another DarkHub holds a file for a moment: worth waiting for. Any other error goes up at once.
function Invoke-DkFile {
    param([scriptblock]$Do)
    for ($i = 1; ; $i++) {
        try { return (& $Do) }
        catch { if ($i -ge 30 -or -not (Test-DkFileBusy $_)) { throw }; Start-Sleep -Milliseconds 100 }
    }
}

function Read-DkJsonFile {
    param([string]$Path)
    if (-not (Test-Path -LiteralPath $Path)) { return $null }
    $text = Invoke-DkFile {
        $f = New-Object System.IO.FileStream($Path, 'Open', 'Read', ([System.IO.FileShare]'ReadWrite, Delete'))
        try { (New-Object System.IO.StreamReader($f, $true)).ReadToEnd() } finally { $f.Dispose() }
    }
    if ([string]::IsNullOrWhiteSpace($text)) { return $null }
    $obj = ConvertFrom-Json -InputObject $text
    return (ConvertTo-DkHashtable $obj)
}

function Write-DkJsonFileAtomic {
    param([string]$Path, $Object)
    $dir = Split-Path -Parent $Path
    if (-not (Test-Path -LiteralPath $dir)) { New-Item -ItemType Directory -Path $dir -Force | Out-Null }
    $json = ConvertTo-Json -InputObject $Object -Depth 25
    $tmp = $Path + '.tmp'
    $bytes = (New-Object System.Text.UTF8Encoding($false)).GetBytes($json)
    # on the disk itself before it takes the place of the good one: a power cut left an empty file under the final name
    Invoke-DkFile {
        $f = [System.IO.File]::Create($tmp)
        try { $f.Write($bytes, 0, $bytes.Length); $f.Flush($true) } finally { $f.Dispose() }
    }
    # validate before replace
    $null = ConvertFrom-Json -InputObject ([System.IO.File]::ReadAllText($tmp))
    Invoke-DkFile {
        if (Test-Path -LiteralPath $Path) { [System.IO.File]::Replace($tmp, $Path, ($Path + '.bak')) }
        else { [System.IO.File]::Move($tmp, $Path) }
    }
}

# ---------------------------------------------------------------- manifest lock / IO
function Enter-DkLock {
    if ($script:DK.LockDepth -gt 0) { $script:DK.LockDepth++; return }
    $m = New-Object System.Threading.Mutex($false, $script:DK.MutexName)
    $acquired = $false
    try { $acquired = $m.WaitOne([TimeSpan]::FromMinutes(10)) }
    catch [System.Threading.AbandonedMutexException] { $acquired = $true }
    if (-not $acquired) { $m.Dispose(); throw 'Manifesto DarkOS ocupado (timeout do mutex).' }
    $script:DK.Mutex = $m
    $script:DK.LockDepth = 1
}

function Exit-DkLock {
    if ($script:DK.LockDepth -le 0) { return }
    $script:DK.LockDepth--
    if ($script:DK.LockDepth -eq 0 -and $script:DK.Mutex) {
        try { $script:DK.Mutex.ReleaseMutex() } catch { }
        $script:DK.Mutex.Dispose()
        $script:DK.Mutex = $null
    }
}

function New-DkManifest {
    return [ordered]@{
        schemaVersion = 1
        darkosVersion = $script:DK.Version
        osBuild       = [string](Invoke-Dk 'OsBuild')
        activeProfile = 'none'
        createdAt     = (Get-DkTimestamp)
        changes       = @()
        snapshots     = @()
        history       = @()
    }
}

function Read-DkManifest {
    # Without the record nothing can be undone. A power cut can leave it empty or cut in half: the one from before the last
    # change, which every save keeps, is worth much more than a new empty one. Only for damage: a file that is there and
    # cannot be opened goes up as an error, or the next save would put the older one over it.
    $path = Get-DkPath Manifest
    $m = $null; $bad = $null
    foreach ($f in $path, ($path + '.bak')) {
        try { $m = Read-DkJsonFile $f } catch { if (Test-DkFileBusy $_) { throw }; $m = $null; $bad = $_.Exception.Message }
        if ($m -is [System.Collections.IDictionary] -and $m.Contains('changes')) { break }
        if ($null -ne $m) { $bad = 'sem a lista de alteracoes' }
        $m = $null
    }
    if (-not $m) {
        # empty and with no copy: saved only once, so there was nothing in it yet
        if (-not $bad -and (Test-Path -LiteralPath $path) -and (Test-Path -LiteralPath ($path + '.bak'))) { $bad = 'vazio' }
        if ($bad) { throw ('Registro do DarkOS danificado: ' + $path + '. ' + $bad) }
        return $null
    }
    if ($f -ne $path) { Write-DkLog 'manifest.json ausente ou danificado: usando manifest.json.bak' 'WARN' }
    foreach ($k in 'changes', 'snapshots', 'history') { if (-not $m.Contains($k) -or $null -eq $m[$k]) { $m[$k] = @() } else { $m[$k] = @($m[$k]) } }
    return $m
}

function Save-DkManifest { param($Manifest) Write-DkJsonFileAtomic -Path (Get-DkPath Manifest) -Object $Manifest }

function Get-DkManifestOrInit {
    $m = Read-DkManifest
    if ($m) { return $m }
    # DarkHub asks several things at once on the first visit: only one of them makes the record
    Enter-DkLock
    try {
        $m = Read-DkManifest
        if (-not $m) { $m = New-DkManifest; Save-DkManifest $m }
    } finally { Exit-DkLock }
    return $m
}

function Get-DkEntry {
    param($Manifest, [string]$Id)
    foreach ($c in @($Manifest.changes)) { if ($c -and $c.id -eq $Id) { return $c } }
    return $null
}

function Set-DkEntry {
    param($Manifest, $Entry)
    $list = New-Object System.Collections.ArrayList
    $found = $false
    foreach ($c in @($Manifest.changes)) {
        if ($null -eq $c) { continue }
        if ($c.id -eq $Entry.id) { [void]$list.Add($Entry); $found = $true } else { [void]$list.Add($c) }
    }
    if (-not $found) { [void]$list.Add($Entry) }
    $Manifest.changes = $list.ToArray()
}

function Add-DkHistory {
    param($Manifest, [string]$Action, [string[]]$Ids, [bool]$Ok)
    $h = @($Manifest.history) + @([ordered]@{ ts = (Get-DkTimestamp); action = $Action; ids = @($Ids); ok = $Ok })
    if ($h.Count -gt 500) { $h = $h[($h.Count - 500)..($h.Count - 1)] }
    $Manifest.history = $h
}

# ---------------------------------------------------------------- catalog
function Get-DkCatalogRaw {
    if ($script:DK.Catalog) { return $script:DK.Catalog }
    $path = Get-DkPath Catalog
    $c = Read-DkJsonFile $path
    if ($null -eq $c) { throw "Catalogo nao encontrado: $path" }
    if ($c -is [System.Collections.IDictionary] -and $c.Contains('changes')) { $c = $c.changes }
    $list = @()
    foreach ($e in @($c)) {
        foreach ($d in @{ profiles = @(); dependsOn = @(); payload = @(); securityRelated = $false; requiresConfirmation = $false; rebootRequired = $false; explorerRestart = $false; scope = 'machine'; reversible = 'reversible'; validation = @{} }.GetEnumerator()) {
            if (-not $e.Contains($d.Key) -or $null -eq $e[$d.Key]) { $e[$d.Key] = $d.Value }
        }
        $e.profiles = @($e.profiles); $e.dependsOn = @($e.dependsOn); $e.payload = @($e.payload)
        $list += , $e
    }
    if ($script:DK.Mode -eq 'Windows') {
        # Not offered on a stock Windows: retired items (no profile), image-only steps and DarkOS-branded pins. What an older
        # version applied stays until it is undone.
        $on = @()
        try { $m = Read-DkManifest; if ($m) { $on = @($m.changes | Where-Object { @('applied', 'pending-reboot', 'failed') -contains $_.status } | ForEach-Object { $_.id }) } } catch { }
        $list = @($list | Where-Object { (@($_.profiles).Count -gt 0 -or $on -contains $_.id) -and $_.component -ne 'defaultassoc' -and $script:DkWindowsExcluded -notcontains $_.id })
    }
    $script:DK.Catalog = $list
    return $list
}

# ================================================================ BACKENDS
# A backend is a hashtable of op-name -> scriptblock. The Real backend touches the system;
# the Fake backend keeps state in <Root>\dryrun-state.json so dry-run "plans" are deterministic
# and verifiable without ever changing the host.

# ---- fake state persistence
function Load-DkFakeState {
    $p = Get-DkPath FakeState
    $s = Read-DkJsonFile $p
    if (-not $s) {
        $s = [ordered]@{ registry = @{}; services = @{}; tasks = @{}; appx = @{}; appxProvisioned = @{}; powerActive = '381b4222-f694-41f0-9685-ff5bb260df2e'; powerSchemes = @(); files = @{}; hiveLoaded = @{} }
    }
    return $s
}
function Save-DkFakeState { param($State) Write-DkJsonFileAtomic -Path (Get-DkPath FakeState) -Object $State }

function New-DkFakeBackend {
    $b = @{}
    $b['Hardware'] = { $s = Load-DkFakeState; if ($s.Contains('hardware')) { return $s.hardware }; return @{ battery = $false; cpu = 'Test CPU' } }
    $b['Hibernate'] = { param($On) $s = Load-DkFakeState; $s.hibernate = [bool]$On; Save-DkFakeState $s }
    $b['ThemeApply'] = { param($Theme) $s = Load-DkFakeState; $s.theme = $Theme; Save-DkFakeState $s }
    $b['WebViewUpdater'] = { return $true }
    $b['OsBuild'] = { '26100.9457' }
    $b['IsAdmin'] = { $true }
    $b['RebootPending'] = { $false }
    $b['AccountHere'] = { param($Sid) return (@((Load-DkFakeState).users) -contains $Sid) }

    $b['RegGet'] = {
        param($Hive, $Path, $Name)
        $s = Load-DkFakeState
        $key = "$Hive\$Path`::$Name"
        if ($s.registry.Contains($key)) { $v = $s.registry[$key]; return @{ value = $v.value; kind = $v.type; raw = $v.value } }
        return $null
    }
    $b['RegSet'] = {
        param($Hive, $Path, $Name, $Type, $Value)
        $s = Load-DkFakeState
        $s.registry["$Hive\$Path`::$Name"] = @{ type = $Type; value = $Value }
        Save-DkFakeState $s
    }
    $b['RegRemove'] = {
        param($Hive, $Path, $Name)
        $s = Load-DkFakeState
        $key = "$Hive\$Path`::$Name"
        if ($s.registry.Contains($key)) { $s.registry.Remove($key) | Out-Null; Save-DkFakeState $s }
    }
    $b['SvcGet'] = {
        param($Name)
        $s = Load-DkFakeState
        if ($s.services.Contains($Name)) { return $s.services[$Name] }
        return @{ startType = 'Automatic'; status = 'Running' }
    }
    $b['SvcSet'] = {
        param($Name, $StartType, $Stop)
        $s = Load-DkFakeState
        $cur = if ($s.services.Contains($Name)) { $s.services[$Name] } else { @{ startType = 'Automatic'; status = 'Running' } }
        $cur.startType = $StartType
        if ($Stop) { $cur.status = 'Stopped' }
        $s.services[$Name] = $cur
        Save-DkFakeState $s
    }
    $b['SvcStart'] = {
        param($Name)
        $s = Load-DkFakeState
        $cur = if ($s.services.Contains($Name)) { $s.services[$Name] } else { @{ startType = 'Automatic'; status = 'Running' } }
        $cur.status = 'Running'
        $s.services[$Name] = $cur
        Save-DkFakeState $s
    }
    $b['TaskGet'] = {
        param($Path, $Name)
        $s = Load-DkFakeState
        $k = "$Path$Name"
        if ($s.tasks.Contains($k)) { return $s.tasks[$k] }
        return @{ state = 'Ready'; exists = $true }
    }
    $b['TaskSet'] = {
        param($Path, $Name, $State)
        $s = Load-DkFakeState
        $s.tasks["$Path$Name"] = @{ state = $State; exists = $true }
        Save-DkFakeState $s
    }
    $b['AppxProvisionedList'] = {
        $s = Load-DkFakeState
        $out = @()
        foreach ($k in $s.appxProvisioned.Keys) { $out += $s.appxProvisioned[$k] }
        return , $out
    }
    $b['AppxInstalledList'] = {
        param($NameLike)
        $s = Load-DkFakeState
        $out = @()
        foreach ($k in $s.appx.Keys) { if ($s.appx[$k].name -like $NameLike) { $out += $s.appx[$k] } }
        return , $out
    }
    $b['AppxRemoveProvisioned'] = {
        param($PackageName)
        $s = Load-DkFakeState
        $hit = @($s.appxProvisioned.Keys | Where-Object { $s.appxProvisioned[$_].displayName -eq $PackageName })
        foreach ($k in $hit) { $s.appxProvisioned.Remove($k) | Out-Null }
        Save-DkFakeState $s
        return ($hit.Count -gt 0)
    }
    $b['AppxRemoveInstalled'] = {
        param($PackageFullName)
        $s = Load-DkFakeState
        if ($s.appx.Contains($PackageFullName)) { $s.appx.Remove($PackageFullName) | Out-Null; Save-DkFakeState $s; return $true }
        return $false
    }
    $b['AppxRegister'] = {
        param($ManifestPath, $PackageFullName, $DisplayName)
        $s = Load-DkFakeState
        $s.appx[$PackageFullName] = @{ name = $DisplayName; fullName = $PackageFullName }
        Save-DkFakeState $s
        return $true
    }
    $b['AppxAddProvisioned'] = {
        param($PackagePath, $PackageFullName, $DisplayName)
        $s = Load-DkFakeState
        $s.appxProvisioned["$DisplayName"] = @{ displayName = $DisplayName; packageName = $PackageFullName }
        Save-DkFakeState $s
        return $true
    }
    $b['PowerActiveGuid'] = { $s = Load-DkFakeState; return $s.powerActive }
    $b['PowerDuplicate'] = {
        param($SourceGuid, $TargetGuid)
        $s = Load-DkFakeState
        if ($s.powerSchemes -notcontains $TargetGuid) { $s.powerSchemes = @($s.powerSchemes) + $TargetGuid; Save-DkFakeState $s }
        return $TargetGuid
    }
    $b['PowerSetActive'] = { param($Guid) $s = Load-DkFakeState; $s.powerActive = $Guid; Save-DkFakeState $s }
    $b['PowerSchemeExists'] = { param($Guid) $s = Load-DkFakeState; return (@($s.powerSchemes) -contains $Guid) }
    $b['FileCopy'] = { param($Src, $Dst) $s = Load-DkFakeState; $s.files[$Dst] = $Src; Save-DkFakeState $s; return $true }
    $b['AppxFixAcl'] = { param($Path) return $true }
    $b['StoreInstall'] = {
        param($StoreId, $ShortName)
        $s = Load-DkFakeState
        $s.appx["$ShortName.msstore"] = @{ name = $ShortName; fullName = "$ShortName.msstore"; storeId = $StoreId }
        Save-DkFakeState $s
        return $true
    }
    $b['AppxPackageFolders'] = {
        param($ShortName)
        $s = Load-DkFakeState
        $out = @()
        foreach ($k in $s.appx.Keys) { if ($s.appx[$k].name -eq $ShortName -and $s.appx[$k].installLocation) { $out += $s.appx[$k].installLocation } }
        return , $out
    }
    $b['FileExists'] = { param($Path) $s = Load-DkFakeState; return ($s.files.Contains($Path)) }
    $b['HiveLoad'] = {
        param($KeyName, $HivePath)
        $s = Load-DkFakeState; $s.hiveLoaded[$KeyName] = $HivePath; Save-DkFakeState $s; return $true
    }
    $b['HiveUnload'] = { param($KeyName) $s = Load-DkFakeState; if ($s.hiveLoaded.Contains($KeyName)) { $s.hiveLoaded.Remove($KeyName) | Out-Null; Save-DkFakeState $s }; return $true }
    $b['DefaultUserRoot'] = { 'HKLM:\DARKOS_DEFUSER' }
    $b['DismImportAssoc'] = { param($XmlPath) return $true }
    $b['DismRemoveAssoc'] = { return $true }
    # Defender as the effect check sees it. Tests seed $state.defender = @{ present; running; realtime; tamper }.
    $b['DefenderState'] = {
        $s = Load-DkFakeState
        if ($s.Contains('defender') -and $s.defender) { $d = $s.defender; return @{ present = [bool]$d.present; running = [bool]$d.running; realtime = [bool]$d.realtime; tamper = [bool]$d.tamper; mode = [string]$d.mode } }
        return @{ present = $false; running = $false; realtime = $false; tamper = $false; mode = 'absent' }
    }
    $b['DefenderSetRealtime'] = {
        param($Disable)
        $s = Load-DkFakeState
        if ($s.Contains('defender') -and $s.defender -and -not [bool]$s.defender.tamper -and -not [bool]$s.defender.managed) { $s.defender.realtime = -not [bool]$Disable; Save-DkFakeState $s }
    }
    return $b
}

# ---- REAL backend (executes only inside the target OS / VM, never on the Claude host)
# Users = HKEY_USERS: the account at the desktop, also when DarkHub runs with the password of another one.
function Get-DkRegPath {
    param([string]$Hive, [string]$Path)
    switch ($Hive) { 'CurrentUser' { return "HKCU:\$Path" } 'Users' { return "Registry::HKEY_USERS\$Path" } default { return "HKLM:\$Path" } }
}

function New-DkRealBackend {
    $b = @{}
    # What the first logon and the update need to know about the PC (the image was made in a virtual machine).
    $b['Hardware'] = {
        $battery = (@(Get-CimInstance Win32_Battery -ErrorAction SilentlyContinue).Count -gt 0)
        $cpu = [string](Get-ItemProperty 'HKLM:\HARDWARE\DESCRIPTION\System\CentralProcessor\0' -ErrorAction SilentlyContinue).ProcessorNameString
        # a UPS on USB also shows up as a battery
        $laptop = $false
        try { $laptop = (@((Get-CimInstance Win32_SystemEnclosure -ErrorAction Stop).ChassisTypes | Where-Object { @(8, 9, 10, 11, 12, 14, 18, 21, 30, 31, 32) -contains [int]$_ }).Count -gt 0) } catch { }
        $pc = Get-CimInstance Win32_ComputerSystem -ErrorAction SilentlyContinue
        $cores = [int](@(Get-CimInstance Win32_Processor -ErrorAction SilentlyContinue) | Measure-Object NumberOfCores -Sum).Sum
        return @{ battery = ($battery -and $laptop); cpu = $cpu; ram = [math]::Round([double]$pc.TotalPhysicalMemory / 1GB, 1); cores = $cores }
    }
    $b['Hibernate'] = {
        param($On)
        $ErrorActionPreference = 'Continue'
        $null = powercfg.exe /hibernate $(if ($On) { 'on' } else { 'off' }) 2>&1
    }
    # Opening the .theme is what makes Windows build the whole accent palette; it also opens Settings, which is closed.
    $b['ThemeApply'] = {
        param($Theme)
        $open = @(Get-Process -Name SystemSettings -ErrorAction SilentlyContinue | ForEach-Object { $_.Id })
        Start-Process -FilePath $Theme
        Start-Sleep -Seconds 6
        Get-Process -Name SystemSettings -ErrorAction SilentlyContinue | Where-Object { $open -notcontains $_.Id } | Stop-Process -Force -ErrorAction SilentlyContinue
        $dir = Split-Path -Parent $Theme
        # right after the first logon the theme sometimes leaves the old wallpaper
        if (-not ('DarkOS.Desk' -as [type])) { Add-Type -Namespace DarkOS -Name Desk -MemberDefinition '[DllImport("user32.dll", CharSet = CharSet.Unicode)] public static extern int SystemParametersInfo(int a, int b, string c, int d);' }
        [void][DarkOS.Desk]::SystemParametersInfo(20, 0, (Join-Path $dir 'wallpaper.jpg'), 3)
        # the lock screen, the way Settings does it: the person can change it afterwards (a policy would lock it)
        try {
            Add-Type -AssemblyName System.Runtime.WindowsRuntime
            $null = [Windows.Storage.StorageFile, Windows.Storage, ContentType = WindowsRuntime]
            $null = [Windows.System.UserProfile.LockScreen, Windows.System.UserProfile, ContentType = WindowsRuntime]
            $as = [System.WindowsRuntimeSystemExtensions].GetMethods() | Where-Object { $_.Name -eq 'AsTask' -and $_.GetParameters().Count -eq 1 }
            $of = ($as | Where-Object { $_.GetParameters()[0].ParameterType.Name -eq 'IAsyncOperation`1' } | Select-Object -First 1).MakeGenericMethod([Windows.Storage.StorageFile])
            $do = $as | Where-Object { $_.GetParameters()[0].ParameterType.Name -eq 'IAsyncAction' } | Select-Object -First 1
            $file = $of.Invoke($null, @([Windows.Storage.StorageFile]::GetFileFromPathAsync((Join-Path $dir 'lockscreen.jpg'))))
            if ($file.Wait(8000)) { [void]($do.Invoke($null, @([Windows.System.UserProfile.LockScreen]::SetImageFileAsync($file.Result)))).Wait(8000) }
        } catch { Write-DkLog ('tela de bloqueio: ' + $_.Exception.Message) 'WARN' }
    }
    # DarkOS 1.0 had no EdgeUpdate, and without it WebView2 never gets its security updates.
    $b['WebViewUpdater'] = {
        $exe = Join-Path ${env:ProgramFiles(x86)} 'Microsoft\EdgeUpdate\MicrosoftEdgeUpdate.exe'
        if (Test-Path -LiteralPath $exe) { return $true }
        $ErrorActionPreference = 'Continue'
        $wg = (Get-Command winget.exe -ErrorAction SilentlyContinue).Source
        if (-not $wg) { $wg = Join-Path $env:LOCALAPPDATA 'Microsoft\WindowsApps\winget.exe' }
        if (-not (Test-Path -LiteralPath $wg)) { return $false }
        $null = & $wg install --id Microsoft.EdgeWebView2Runtime --exact --source winget --force --silent --accept-package-agreements --accept-source-agreements --disable-interactivity 2>&1
        return (Test-Path -LiteralPath $exe)
    }
    $b['OsBuild'] = {
        try {
            $cv = Get-ItemProperty 'HKLM:\SOFTWARE\Microsoft\Windows NT\CurrentVersion'
            return ('{0}.{1}' -f $cv.CurrentBuildNumber, $cv.UBR)
        } catch { return '0.0' }
    }
    $b['IsAdmin'] = {
        $id = [System.Security.Principal.WindowsIdentity]::GetCurrent()
        $p = New-Object System.Security.Principal.WindowsPrincipal($id)
        return $p.IsInRole([System.Security.Principal.WindowsBuiltInRole]::Administrator)
    }
    $b['RebootPending'] = {
        $keys = @(
            'HKLM:\SOFTWARE\Microsoft\Windows\CurrentVersion\Component Based Servicing\RebootPending',
            'HKLM:\SOFTWARE\Microsoft\Windows\CurrentVersion\WindowsUpdate\Auto Update\RebootRequired'
        )
        foreach ($k in $keys) { if (Test-Path -LiteralPath $k) { return $true } }
        $pfro = Get-ItemProperty 'HKLM:\SYSTEM\CurrentControlSet\Control\Session Manager' -Name PendingFileRenameOperations -ErrorAction SilentlyContinue
        if ($pfro -and $pfro.PendingFileRenameOperations) { return $true }
        return $false
    }
    $b['AccountHere'] = { param($Sid) return (Test-Path -LiteralPath (Get-DkRegPath 'Users' $Sid)) }
    # Hive token (LocalMachine|CurrentUser|Users) -> PS path; DWord values > Int32.MaxValue are written as
    # their signed two's-complement equivalent (registry stores the same 32 bits).
    $b['RegGet'] = {
        param($Hive, $Path, $Name)
        $full = Get-DkRegPath $Hive $Path
        if (-not (Test-Path -LiteralPath $full)) { return $null }
        $item = Get-ItemProperty -LiteralPath $full -Name $Name -ErrorAction SilentlyContinue
        if ($null -eq $item) { return $null }
        $prop = $item.PSObject.Properties[$Name]
        if (-not $prop) { return $null }
        # kind = the value's real registry type, so a revert recreates it as it was (not with the catalog type);
        # raw = the unexpanded text of an ExpandString (Get-ItemProperty returns it already expanded).
        $kind = $null; $raw = $prop.Value
        $rk = $null
        try {
            $rk = Get-Item -LiteralPath $full -ErrorAction Stop
            $kind = [string]$rk.GetValueKind($Name)
            if ($kind -eq 'ExpandString') { $raw = $rk.GetValue($Name, $null, [Microsoft.Win32.RegistryValueOptions]::DoNotExpandEnvironmentNames) }
        } catch { $kind = $null; $raw = $prop.Value }
        finally {
            # an open RegistryKey handle into the loaded Default-user hive makes 'reg.exe unload' fail
            if ($null -ne $rk) { try { $rk.Dispose() } catch { } }
        }
        return @{ value = $prop.Value; kind = $kind; raw = $raw }
    }
    $b['RegSet'] = {
        param($Hive, $Path, $Name, $Type, $Value)
        $full = Get-DkRegPath $Hive $Path
        if (-not (Test-Path -LiteralPath $full)) { New-Item -Path $full -Force | Out-Null }
        if ($Type -eq 'DWord') { $Value = ConvertTo-DkSignedDword $Value }
        New-ItemProperty -LiteralPath $full -Name $Name -PropertyType $Type -Value $Value -Force | Out-Null
    }
    $b['RegRemove'] = {
        param($Hive, $Path, $Name)
        $full = Get-DkRegPath $Hive $Path
        if (-not (Test-Path -LiteralPath $full)) { return }
        if ($Name -ne '(default)') { Remove-ItemProperty -LiteralPath $full -Name $Name -ErrorAction SilentlyContinue; return }
        # Remove-ItemProperty never finds the value without a name
        $root = switch ($Hive) { 'CurrentUser' { [Microsoft.Win32.Registry]::CurrentUser } 'Users' { [Microsoft.Win32.Registry]::Users } default { [Microsoft.Win32.Registry]::LocalMachine } }
        $rk = $root.OpenSubKey($Path, $true)
        if ($rk) { try { $rk.DeleteValue('', $false) } finally { $rk.Dispose() } }
    }
    $b['SvcGet'] = {
        param($Name)
        $svc = Get-Service -Name $Name -ErrorAction SilentlyContinue
        if (-not $svc) { return $null }
        $wmi = Get-CimInstance Win32_Service -Filter "Name='$Name'" -ErrorAction SilentlyContinue
        $start = if ($wmi) { $wmi.StartMode } else { 'Unknown' }
        $delayed = $false
        $r = Get-ItemProperty "HKLM:\SYSTEM\CurrentControlSet\Services\$Name" -Name DelayedAutostart -ErrorAction SilentlyContinue
        if ($r -and $r.DelayedAutostart -eq 1) { $delayed = $true }
        $norm = switch ($start) { 'Auto' { if ($delayed) { 'AutomaticDelayed' } else { 'Automatic' } } 'Manual' { 'Manual' } 'Disabled' { 'Disabled' } default { $start } }
        return @{ startType = $norm; status = [string]$svc.Status }
    }
    $b['SvcSet'] = {
        param($Name, $StartType, $Stop)
        $map = @{ 'Automatic' = 'Automatic'; 'AutomaticDelayed' = 'Automatic'; 'Manual' = 'Manual'; 'Disabled' = 'Disabled' }
        if ($Stop) { try { Stop-Service -Name $Name -Force -ErrorAction SilentlyContinue } catch { } }
        try { Set-Service -Name $Name -StartupType $map[$StartType] -ErrorAction Stop }
        catch {
            # Protected services (e.g. DoSvc) refuse SCM config changes even for admins; Start in the registry is
            # what SCM reads at boot. If this write is denied too, the error stands and the caller rolls back.
            $startVal = @{ 'Automatic' = 2; 'AutomaticDelayed' = 2; 'Manual' = 3; 'Disabled' = 4 }[$StartType]
            Set-ItemProperty -LiteralPath "HKLM:\SYSTEM\CurrentControlSet\Services\$Name" -Name Start -Value $startVal -Type DWord -ErrorAction Stop
        }
        # Delayed start: only touched when it differs, and through the SCM first. Many service keys (TrkWks, DPS...)
        # are read-only for Administrators, so writing DelayedAutostart there failed a revert that had already worked.
        if ($StartType -eq 'AutomaticDelayed' -or $StartType -eq 'Automatic') {
            $want = [int]($StartType -eq 'AutomaticDelayed')
            $key = "HKLM:\SYSTEM\CurrentControlSet\Services\$Name"
            $cur = (Get-ItemProperty -LiteralPath $key -Name DelayedAutostart -ErrorAction SilentlyContinue).DelayedAutostart
            if ([int]$cur -ne $want) {
                $mode = 'auto'; if ($want -eq 1) { $mode = 'delayed-auto' }
                $null = & sc.exe config $Name start= $mode 2>&1
                $cur = (Get-ItemProperty -LiteralPath $key -Name DelayedAutostart -ErrorAction SilentlyContinue).DelayedAutostart
                if ([int]$cur -ne $want) { New-ItemProperty $key -Name DelayedAutostart -PropertyType DWord -Value $want -Force -ErrorAction Stop | Out-Null }
            }
        }
    }
    # Bulk reads used only by the status cache (one enumeration instead of one query per catalog item).
    $b['SvcStart'] = {
        param($Name)
        # best effort: the start type is what the revert guarantees; a service that refuses to start stays stopped
        try { Start-Service -Name $Name -ErrorAction Stop } catch { }
    }
    $b['SvcGetAll'] = {
        $map = @{}
        $wmi = @{}
        foreach ($w in @(Get-CimInstance Win32_Service -ErrorAction SilentlyContinue)) { $wmi[$w.Name.ToLowerInvariant()] = $w.StartMode }
        foreach ($svc in @(Get-Service -ErrorAction SilentlyContinue)) {
            $n = $svc.Name
            $start = if ($wmi.ContainsKey($n.ToLowerInvariant())) { $wmi[$n.ToLowerInvariant()] } else { 'Unknown' }
            $delayed = $false
            if ($start -eq 'Auto') {
                $r = Get-ItemProperty "HKLM:\SYSTEM\CurrentControlSet\Services\$n" -Name DelayedAutostart -ErrorAction SilentlyContinue
                if ($r -and $r.DelayedAutostart -eq 1) { $delayed = $true }
            }
            $norm = switch ($start) { 'Auto' { if ($delayed) { 'AutomaticDelayed' } else { 'Automatic' } } 'Manual' { 'Manual' } 'Disabled' { 'Disabled' } default { $start } }
            $map[$n.ToLowerInvariant()] = @{ startType = $norm; status = [string]$svc.Status }
        }
        return , $map
    }
    $b['TaskGetAll'] = {
        $map = @{}
        foreach ($t in @(Get-ScheduledTask -ErrorAction SilentlyContinue)) { $map[("$($t.TaskPath)|$($t.TaskName)").ToLowerInvariant()] = @{ state = [string]$t.State; exists = $true } }
        return , $map
    }
    $b['TaskGet'] = {
        param($Path, $Name)
        # the service itself: Get-ScheduledTask takes almost a second each time, and a change asks up to four times
        $svc = New-Object -ComObject Schedule.Service; $svc.Connect()
        $dir = $Path.TrimEnd('\'); if (-not $dir) { $dir = '\' }
        try { $t = $svc.GetFolder($dir).GetTask($Name) } catch { return @{ state = 'Missing'; exists = $false } }
        return @{ state = @('Unknown', 'Disabled', 'Queued', 'Ready', 'Running')[[int]$t.State]; exists = $true }
    }
    $b['TaskSet'] = {
        param($Path, $Name, $State)
        $t = Get-ScheduledTask -TaskPath $Path -TaskName $Name -ErrorAction SilentlyContinue
        if (-not $t) { throw "Tarefa nao encontrada: $Path$Name" }
        if ($State -eq 'Disabled') { Disable-ScheduledTask -TaskPath $Path -TaskName $Name -ErrorAction Stop | Out-Null }
        else { Enable-ScheduledTask -TaskPath $Path -TaskName $Name -ErrorAction Stop | Out-Null }
    }
    $b['AppxProvisionedList'] = {
        $out = @()
        foreach ($p in (Get-AppxProvisionedPackage -Online -ErrorAction SilentlyContinue)) {
            $out += @{ displayName = $p.DisplayName; packageName = $p.PackageName }
        }
        return , $out
    }
    $b['AppxInstalledList'] = {
        param($NameLike)
        $out = @()
        # -AllUsers needs elevation ("Access denied" otherwise); unelevated, the current user's packages are what counts.
        $admin = ([Security.Principal.WindowsPrincipal][Security.Principal.WindowsIdentity]::GetCurrent()).IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)
        $pkgs = @()
        try {
            if ($admin) { $pkgs = @(Get-AppxPackage -AllUsers -Name $NameLike -ErrorAction Stop) }
            else { $pkgs = @(Get-AppxPackage -Name $NameLike -ErrorAction Stop) }
        } catch { $pkgs = @(Get-AppxPackage -Name $NameLike -ErrorAction SilentlyContinue) }
        foreach ($p in $pkgs) {
            $out += @{ name = $p.Name; fullName = $p.PackageFullName; installLocation = $p.InstallLocation; dependencies = @($p.Dependencies | ForEach-Object { $_.PackageFullName }) }
        }
        return , $out
    }
    $b['AppxRemoveProvisioned'] = {
        param($PackageName)
        $hit = Get-AppxProvisionedPackage -Online | Where-Object { $_.DisplayName -eq $PackageName }
        $any = $false
        foreach ($h in $hit) { Remove-AppxProvisionedPackage -Online -PackageName $h.PackageName -ErrorAction Stop | Out-Null; $any = $true }
        return $any
    }
    $b['AppxRemoveInstalled'] = {
        param($PackageFullName)
        Remove-AppxPackage -Package $PackageFullName -AllUsers -ErrorAction Stop
        return $true
    }
    $b['AppxRegister'] = {
        param($ManifestPath, $PackageFullName, $DisplayName)
        Add-AppxPackage -Register $ManifestPath -DisableDevelopmentMode -ErrorAction Stop
        return $true
    }
    $b['AppxAddProvisioned'] = {
        param($PackagePath, $PackageFullName, $DisplayName)
        if (Test-Path -LiteralPath $PackagePath -PathType Container) {
            Add-AppxProvisionedPackage -Online -FolderPath $PackagePath -SkipLicense -ErrorAction Stop | Out-Null
        } else {
            Add-AppxProvisionedPackage -Online -PackagePath $PackagePath -SkipLicense -ErrorAction Stop | Out-Null
        }
        return $true
    }
    $b['StoreInstall'] = {
        param($StoreId, $ShortName)
        # VM test 16/10: Store installs via winget work with DoSvc disabled (no DO needed); DoSvc is NOT touched here.
        # (Even SYSTEM gets "Acesso negado" from the SCM on DoSvc; its Start value is restored via the registry backup.)
        # PS 5.1: with the caller's EAP=Stop, any native stderr line redirected by 2>&1 becomes a terminating
        # error, so winget warnings would abort the install. Native exit codes are checked explicitly instead.
        $ErrorActionPreference = 'Continue'
        $wg = (Get-Command winget.exe -ErrorAction SilentlyContinue).Source
        if (-not $wg) { $wg = Join-Path $env:LOCALAPPDATA 'Microsoft\WindowsApps\winget.exe' }
        if (-not (Test-Path -LiteralPath $wg)) { throw 'winget nao encontrado (App Installer ausente).' }
        $out = & $wg install --id $StoreId --source msstore --accept-package-agreements --accept-source-agreements --disable-interactivity --silent 2>&1 | Out-String
        $rc = $LASTEXITCODE
        # 0 = installed; 0x8A15002B (-1978335189) = no applicable update; 0x8A150061 (-1978335135) = already installed
        if ($rc -ne 0 -and $rc -ne -1978335189 -and $rc -ne -1978335135) {
            throw ('winget msstore {0} exit {1}: {2}' -f $StoreId, $rc, (($out.Trim() -split "`n") | Select-Object -Last 1))
        }
        # registration for the user can lag a few seconds behind winget's exit; an "XP" product is a setup program that
        # still downloads the app after winget is done (Teams: more than a minute)
        $tries = if ($StoreId -like 'XP*') { 120 } else { 15 }
        for ($i = 0; $i -lt $tries; $i++) { if (@(Get-AppxPackage -Name $ShortName -ErrorAction SilentlyContinue).Count) { break }; Start-Sleep -Seconds 2 }
        return $true
    }
    # powercfg/dism: local EAP=Continue so a stderr line under the caller's EAP=Stop does not throw (PS 5.1).
    $b['PowerActiveGuid'] = {
        $ErrorActionPreference = 'Continue'
        $line = (powercfg /getactivescheme) 2>$null
        if ($line -match '([0-9a-fA-F-]{36})') { return $Matches[1] }
        return $null
    }
    $b['PowerDuplicate'] = {
        param($SourceGuid, $TargetGuid)
        $ErrorActionPreference = 'Continue'
        $out = (powercfg /duplicatescheme $SourceGuid $TargetGuid) 2>$null
        if ($out -match '([0-9a-fA-F-]{36})') { return $Matches[1] }
        return $null
    }
    $b['PowerSetActive'] = { param($Guid) $ErrorActionPreference = 'Continue'; powercfg /setactive $Guid 2>$null | Out-Null }
    $b['PowerSchemeExists'] = {
        param($Guid)
        $ErrorActionPreference = 'Continue'
        $all = (powercfg /list) 2>$null
        return ($all -match [regex]::Escape($Guid)).Count -gt 0
    }
    $b['FileCopy'] = {
        param($Src, $Dst)
        # Directories: full tree with backup semantics (/B) so WindowsApps ACLs do not block SYSTEM/admin.
        if (Test-Path -LiteralPath $Src -PathType Container) {
            $null = robocopy $Src $Dst /E /B /COPY:DAT /R:1 /W:1 /NFL /NDL /NJH /NJS /NP /XJ
            return ($LASTEXITCODE -lt 8)
        }
        $dir = Split-Path -Parent $Dst
        if (-not (Test-Path -LiteralPath $dir)) { New-Item -ItemType Directory -Path $dir -Force | Out-Null }
        $null = robocopy (Split-Path -Parent $Src) $dir (Split-Path -Leaf $Src) /B /NJH /NJS /NP /R:1 /W:1
        return ($LASTEXITCODE -lt 8)
    }
    # A payload copied back into WindowsApps only inherits the WindowsApps root ACEs (no BUILTIN\Users read),
    # so Add-AppxPackage -Register fails with 0x80073D04/0x80070005 (VM run 2, confirmed in-guest). Grant
    # Users and ALL APPLICATION PACKAGES read+execute, as on installed package folders.
    $b['AppxFixAcl'] = {
        param($Path)
        $null = icacls $Path /grant '*S-1-5-32-545:(OI)(CI)(RX)' '*S-1-15-2-1:(OI)(CI)(RX)' /C /Q
        return ($LASTEXITCODE -eq 0)
    }
    $b['AppxPackageFolders'] = {
        param($ShortName)
        $root = Join-Path $env:ProgramW6432 'WindowsApps'
        $out = @()
        try { $out = @(Get-ChildItem -LiteralPath $root -Directory -Filter ($ShortName + '_*') -ErrorAction Stop | ForEach-Object { $_.FullName }) } catch { }
        return , $out
    }
    $b['FileExists'] = { param($Path) return (Test-Path -LiteralPath $Path) }
    $b['HiveLoad'] = {
        param($KeyName, $HivePath)
        $p = Start-Process -FilePath reg.exe -ArgumentList @('load', "HKLM\$KeyName", $HivePath) -Wait -PassThru -WindowStyle Hidden
        return ($p.ExitCode -eq 0)
    }
    $b['HiveUnload'] = {
        param($KeyName)
        [gc]::Collect(); [gc]::WaitForPendingFinalizers()
        $p = Start-Process -FilePath reg.exe -ArgumentList @('unload', "HKLM\$KeyName") -Wait -PassThru -WindowStyle Hidden
        return ($p.ExitCode -eq 0)
    }
    $b['DefaultUserRoot'] = { 'HKLM:\DARKOS_DEFUSER' }
    # the image was made from files of a disc, and dism refuses (5) to touch a read-only file
    $b['DismImportAssoc'] = {
        param($XmlPath)
        $ErrorActionPreference = 'Continue'
        Set-ItemProperty -LiteralPath "$env:SystemRoot\System32\OEMDefaultAssociations.xml" -Name IsReadOnly -Value $false -ErrorAction SilentlyContinue
        $out = dism.exe /Online /Import-DefaultAppAssociations:$XmlPath 2>&1
        return ($LASTEXITCODE -eq 0)
    }
    $b['DismRemoveAssoc'] = {
        $ErrorActionPreference = 'Continue'
        Set-ItemProperty -LiteralPath "$env:SystemRoot\System32\OEMDefaultAssociations.xml" -Name IsReadOnly -Value $false -ErrorAction SilentlyContinue
        $out = dism.exe /Online /Remove-DefaultAppAssociations 2>&1
        return ($LASTEXITCODE -eq 0)
    }
    # What Microsoft Defender is really doing (the registry policy alone proves nothing: with Tamper Protection on,
    # Windows keeps the values but ignores them). present = WinDefend exists; running = the service runs.
    $b['DefenderState'] = {
        $svc = Get-Service -Name 'WinDefend' -ErrorAction SilentlyContinue
        if (-not $svc) { return @{ present = $false; running = $false; realtime = $false; tamper = $false; mode = 'absent' } }
        $running = ([string]$svc.Status -eq 'Running')
        $st = $null
        if ($running) { try { $st = Get-CimInstance -Namespace 'Root\Microsoft\Windows\Defender' -ClassName 'MSFT_MpComputerStatus' -ErrorAction Stop } catch { $st = $null } }
        $tamper = $false
        if ($st -and $null -ne $st.IsTamperProtected) { $tamper = [bool]$st.IsTamperProtected }
        else {
            $tp = (Get-ItemProperty -Path 'HKLM:\SOFTWARE\Microsoft\Windows Defender\Features' -Name 'TamperProtection' -ErrorAction SilentlyContinue).TamperProtection
            if ($running -and $null -ne $tp) { $tamper = (($tp -eq 5) -or (($tp -band 1) -eq 1)) }
        }
        $rt = $false
        if ($st -and $null -ne $st.RealTimeProtectionEnabled) { $rt = [bool]$st.RealTimeProtectionEnabled } elseif ($running) { $rt = $true }
        $mode = 'unknown'; if ($st -and $st.AMRunningMode) { $mode = [string]$st.AMRunningMode } elseif (-not $running) { $mode = 'Not running' }
        return @{ present = $true; running = $running; realtime = $rt; tamper = $tamper; mode = $mode }
    }
    $b['DefenderSetRealtime'] = {
        param($Disable)
        try { Set-MpPreference -DisableRealtimeMonitoring ([bool]$Disable) -ErrorAction Stop } catch { }
    }
    return $b
}

# ================================================================ DEFAULT-USER HIVE SCOPE
# For scope=defaultUser, the Default profile NTUSER.DAT is loaded under a unique HKLM key inside the
# target and ALWAYS unloaded in finally (after gc). Nested/reentrant uses are reference-counted.
function Enter-DkDefaultUser {
    if ($script:DK.HiveDepth -gt 0) { $script:DK.HiveDepth++; return $script:DK.HiveMount }
    $keyName = 'DARKOS_DEFUSER_' + ([guid]::NewGuid().ToString('N'))
    $hive = Join-Path $env:SystemDrive 'Users\Default\NTUSER.DAT'
    # one name in a dry run, which keeps what was written there for the next command
    if ($script:DK.DryRun) { $keyName = 'DARKOS_DEFUSER_DRYRUN'; $hive = '(dryrun)\Users\Default\NTUSER.DAT' }
    if (-not (Invoke-Dk 'HiveLoad' @($keyName, $hive))) { throw 'Falha ao carregar NTUSER.DAT do usuario Default.' }
    $script:DK.HiveMount = $keyName
    $script:DK.HiveDepth = 1
    return $keyName
}

function Exit-DkDefaultUser {
    if ($script:DK.HiveDepth -le 0) { return }
    $script:DK.HiveDepth--
    if ($script:DK.HiveDepth -eq 0 -and $script:DK.HiveMount) {
        $kn = $script:DK.HiveMount
        $script:DK.HiveMount = $null
        [void](Invoke-Dk 'HiveUnload' @($kn))
    }
}

# Resolve an abstract scope+path to a concrete (Hive,SubPath). defaultUser rewrites HKCU/HKEY_CURRENT_USER
# to the loaded Default hive key.
function Resolve-DkRegTarget {
    param([string]$Scope, [string]$RawPath)
    $p = $RawPath -replace '^Registry::', ''
    $p = $p -replace '^HKEY_LOCAL_MACHINE\\', 'HKLM:\' -replace '^HKEY_CURRENT_USER\\', 'HKCU:\'
    if ($Scope -eq 'defaultUser' -and $script:DK.Mode -eq 'Windows') { $p = $p -replace '^HKLM:\\', 'HKCU:\' }
    elseif ($Scope -eq 'account') {
        $sub = $script:DK.Person + '\' + ($p -replace '^HKCU:\\', '')
        return @{ Hive = 'Users'; Full = "Registry::HKEY_USERS\$sub"; HiveToken = 'Users'; Sub = $sub }
    }
    elseif ($Scope -eq 'defaultUser') {
        $mount = $script:DK.HiveMount
        $sub = $p -replace '^HKCU:\\', '' -replace '^HKLM:\\', ''
        # defaultUser entries are authored as HKCU paths
        return @{ Hive = 'LocalMachine'; Full = "HKLM:\$mount\$sub"; HiveToken = 'LocalMachine'; Sub = "$mount\$sub" }
    }
    if ($p -match '^HKLM:\\(.*)$') { return @{ HiveToken = 'LocalMachine'; Sub = $Matches[1]; Full = $p } }
    if ($p -match '^HKCU:\\(.*)$') { return @{ HiveToken = 'CurrentUser'; Sub = $Matches[1]; Full = $p } }
    throw "Caminho de registro nao suportado: $RawPath"
}

# ================================================================ COMPONENT HANDLERS
# Each handler returns a hashtable via a uniform contract:
#   Capture  -> original state object (component specific)
#   Apply    -> performs change
#   Verify   -> $true when live state matches the desired 'apply' spec
#   Revert   -> restores to captured original state
#   IsApplied-> $true when live state already matches desired (for idempotency/status)

function Get-DkRegEntries { param($Change) return @($Change.apply.entries) }

function Invoke-DkRegistryCapture {
    param($Change)
    $entries = @()
    foreach ($e in (Get-DkRegEntries $Change)) {
        $t = Resolve-DkRegTarget $Change.scope $e.path
        $cur = Invoke-Dk 'RegGet' @($t.HiveToken, $t.Sub, $e.name)
        $existed = ($null -ne $cur)
        $val = $null; $type = $e.type
        if ($existed) {
            $val = $cur.value
            # keep the ORIGINAL kind (e.g. a String the catalog writes as DWord) so the revert restores it exactly
            if ($cur.kind -and (@('String', 'ExpandString', 'Binary', 'DWord', 'MultiString', 'QWord') -contains [string]$cur.kind)) {
                $type = [string]$cur.kind
                if ($null -ne $cur.raw) { $val = $cur.raw }
            }
        }
        $entries += @{ path = $e.path; name = $e.name; existed = $existed; value = $val; type = $type }
    }
    return @{ entries = $entries }
}

function Invoke-DkRegistryApply {
    param($Change)
    foreach ($e in (Get-DkRegEntries $Change)) {
        $t = Resolve-DkRegTarget $Change.scope $e.path
        if ($e.Contains('delete') -and $e.delete) {
            Invoke-Dk 'RegRemove' @($t.HiveToken, $t.Sub, $e.name)
        } else {
            Invoke-Dk 'RegSet' @($t.HiveToken, $t.Sub, $e.name, $e.type, $e.value)
        }
    }
}

function Invoke-DkRegistryVerify {
    param($Change)
    foreach ($e in (Get-DkRegEntries $Change)) {
        $t = Resolve-DkRegTarget $Change.scope $e.path
        $cur = Invoke-Dk 'RegGet' @($t.HiveToken, $t.Sub, $e.name)
        if ($e.Contains('delete') -and $e.delete) {
            if ($null -ne $cur) { return $false }
        } else {
            if ($null -eq $cur) { return $false }
            if (-not (Test-DkRegValueEqual $e.type $cur.value $e.value)) { return $false }
        }
    }
    return $true
}

# The image was recorded with some changes already in it: going back to that would do nothing. For those the catalog
# says what "off" is (entry.off), used only when every value on record is the one the change writes.
# Only on DarkOS: on another Windows whoever had it that way before gets it back that way.
function Get-DkRevertState {
    param($Change, $Original)
    if ($Change.component -ne 'registry' -or -not $Original -or $script:DK.Mode -eq 'Windows') { return $Original }
    $new = @()
    foreach ($e in (Get-DkRegEntries $Change)) {
        $o = @($Original.entries | Where-Object { $_.path -eq $e.path -and $_.name -eq $e.name })[0]
        if (-not $e.Contains('off') -or -not $o -or -not $o.existed -or -not (Test-DkRegValueEqual $e.type $o.value $e.value)) { return $Original }
        $new += @{ path = $e.path; name = $e.name; existed = $true; value = $e.off; type = $e.type }
    }
    return @{ entries = $new }
}

function Invoke-DkRegistryRevert {
    param($Change, $Original)
    if (-not $Original -or -not $Original.entries) { return }
    foreach ($e in @($Original.entries)) {
        $t = Resolve-DkRegTarget $Change.scope $e.path
        if ($e.existed) { Invoke-Dk 'RegSet' @($t.HiveToken, $t.Sub, $e.name, $e.type, $e.value) }
        else { Invoke-Dk 'RegRemove' @($t.HiveToken, $t.Sub, $e.name) }
    }
}

# ---------------------------------------------------------------- values that two changes write
function Find-DkValue { param($List, $E) foreach ($x in @($List)) { if ($x -and $x.path -eq $E.path -and $x.name -eq $E.name) { return $x } } }

# Is this state exactly what the entry of the catalog writes?
function Test-DkSame {
    param($E, $State)
    if ($E.Contains('delete') -and $E.delete) { return (-not $State.existed) }
    return ([bool]$State.existed -and [string]$State.type -eq [string]$E.type -and (Test-DkRegValueEqual $E.type $State.value $E.value))
}

# The other changes that write the same value (the Start menu and the web search policy, for example).
function Get-DkOthers {
    param($Change, $E)
    $key = { param($Scope, $V) ("{0}|{1}|{2}" -f $Scope, $V.path, $V.name).ToLowerInvariant() }
    if ($null -eq $script:DK.Shared) {
        $all = @{}
        foreach ($c in (Get-DkCatalogRaw)) {
            if ($c.component -ne 'registry') { continue }
            foreach ($v in (Get-DkRegEntries $c)) {
                $k = & $key $c.scope $v
                if (-not $all.ContainsKey($k)) { $all[$k] = New-Object System.Collections.ArrayList }
                [void]$all[$k].Add(@{ change = $c; entry = $v })
            }
        }
        $script:DK.Shared = $all
    }
    $scope = if ($Change.scope -eq 'account') { 'defaultUser' } else { $Change.scope }
    foreach ($o in @($script:DK.Shared[(& $key $scope $E)])) { if ($o -and $o.change.id -ne $Change.id) { $o } }
}

function Test-DkOn { param($Entry) return ($Entry -and ($Entry.status -eq 'applied' -or $Entry.status -eq 'pending-reboot')) }

# Where an undo leaves each value: as it was, or as another change that is still in use needs it.
function Get-DkWayBack {
    param($Change, $Manifest, $Original)
    if ($Change.component -ne 'registry' -or -not $Original) { return $Original }
    $new = @()
    foreach ($o in @($Original.entries)) {
        if (-not $o) { continue }
        $to = $o
        foreach ($x in (Get-DkOthers $Change $o)) {
            $rec = Get-DkEntry $Manifest $x.change.id
            if (-not (Test-DkOn $rec)) { continue }
            if ($Change.scope -eq 'account') {
                # the person had another value here with that change in use already: it never got to this account
                $mine = Find-DkValue (Get-DkAccountRecord (Get-DkEntry $Manifest $Change.id) $script:DK.Person) $o
                if ($mine -and -not (Test-DkSame $x.entry $mine) -and -not (Find-DkValue (Get-DkAccountRecord $rec $script:DK.Person) $o)) { continue }
            }
            $to = @{ path = $o.path; name = $o.name; existed = (-not ($x.entry.Contains('delete') -and $x.entry.delete)); value = $x.entry.value; type = $x.entry.type }
        }
        $new += $to
    }
    return @{ entries = $new }
}

# The second of two changes recorded what the first one wrote. When the first is undone, what it had recorded goes on to the
# other: the last to be undone finds what was there before both.
function Move-DkBefore {
    param($Change, $Entry, $Manifest)
    if ($Change.component -ne 'registry') { return }
    $copy = { param($From, $To) foreach ($k in 'existed', 'value', 'type') { $To[$k] = $From[$k] } }
    foreach ($e in (Get-DkRegEntries $Change)) {
        foreach ($x in (Get-DkOthers $Change $e)) {
            $rec = Get-DkEntry $Manifest $x.change.id
            if (-not $rec -or -not $rec.originalState) { continue }
            $my = Find-DkValue $Entry.originalState.entries $e
            $his = Find-DkValue $rec.originalState.entries $e
            if (-not $my -or -not $his) { continue }
            if ((Test-DkSame $e $his) -and -not (Test-DkSame $x.entry $my)) { & $copy $my $his }
            # the first one was undone by a module up to version 13, which did not pass it on
            elseif ((Test-DkSame $x.entry $my) -and -not (Test-DkSame $e $his) -and $rec.status -eq 'reverted' -and [string]$rec.lastResult.ts -ge [string]$Entry.lastResult.ts) { & $copy $his $my }
            foreach ($sid in @(@($Entry.accounts.Keys) + @($rec.accounts.Keys) | Where-Object { $_ } | Select-Object -Unique)) {
                $ma = Find-DkValue (Get-DkAccountRecord $Entry $sid) $e
                $ha = Find-DkValue (Get-DkAccountRecord $rec $sid) $e
                $from = if ($ma) { $ma } else { $my }
                if (Test-DkSame $x.entry $from) { continue }
                if ($ha -and (Test-DkSame $e $ha)) { & $copy $from $ha }
            }
        }
    }
}

# ---------------------------------------------------------------- the account at the desktop
# What is kept in the profile of new accounts reaches this one too. DarkHub says which it is (-Person); the module never looks
# for one, and never opens the hive of who is not signed in. entry.accounts[SID].entries: what was there before our own apply;
# empty once undone there. The image wrote the same values in the first account and recorded nothing, so without a record the
# value goes back to what the profile had.
function Get-DkAccount {
    param($Change)
    if (-not $script:DK.Person -or -not (Test-DkNeedsHive $Change)) { return $null }
    return @{ id = $Change.id; component = 'registry'; scope = 'account'; apply = $Change.apply }
}

function Get-DkAccountRecord {
    param($Entry, [string]$Sid)
    if ($Entry.accounts -and $Entry.accounts.Contains($Sid)) { return @($Entry.accounts[$Sid].entries) }
}

function Set-DkAccountRecord {
    param($Entry, [string]$Sid, $List)
    if (-not $Entry.accounts) { $Entry.accounts = @{} }
    $Entry.accounts[$Sid] = @{ entries = @(@($List) | Where-Object { $_ }) }
}

# Undone on this PC and never in this account: before version 14 nothing was, and who undid it may have been someone else.
function Test-DkLeft {
    param($Change, $Entry)
    if (-not (Get-DkAccount $Change) -or -not $Entry -or $Entry.status -ne 'reverted' -or -not $Entry.originalState) { return $false }
    $rec = @(Get-DkAccountRecord $Entry $script:DK.Person)
    if ($rec.Count -gt 0) { return $true }
    # what is only deleted has nothing to give back
    return (-not ($Entry.accounts -and $Entry.accounts.Contains($script:DK.Person)) -and @(Get-DkRegEntries $Change | Where-Object { -not ($_.Contains('delete') -and $_.delete) }).Count -gt 0)
}

# What to record before writing in the account. $Now: how it is.
function Get-DkAccountBefore {
    param($Account, $Entry, $Now, [bool]$New)
    $old = Get-DkAccountRecord $Entry $script:DK.Person
    $known = $New -or ($Entry.accounts -and $Entry.accounts.Contains($script:DK.Person))
    foreach ($e in (Get-DkRegEntries $Account)) {
        $n = Find-DkValue $Now.entries $e
        if (-not (Test-DkSame $e $n)) { $n; continue }
        # already ours: written by us before, by the image (nothing to record), or the choice of the person all along
        $o = Find-DkValue $old $e
        if ($o) { $o } elseif ($known -and -not (Test-DkOn $Entry)) { $n }
    }
}

# Only what is exactly as DarkOS writes it goes back: anything else is a choice of the person.
function Invoke-DkAccountRevert {
    param($Account, $Entry, $Manifest)
    $before = Get-DkAccountRecord $Entry $script:DK.Person
    $from = @()
    foreach ($e in (Get-DkRegEntries $Account)) {
        $o = Find-DkValue $before $e
        # a value that is not there says nothing about who deleted it
        if (-not $o -and -not ($e.Contains('delete') -and $e.delete)) { $o = Find-DkValue $Entry.originalState.entries $e }
        if ($o) { $from += $o }
    }
    $now = Invoke-DkRegistryCapture $Account
    $back = Get-DkWayBack $Account $Manifest (Get-DkRevertState $Account @{ entries = $from })
    $back = @{ entries = @(@($back.entries) | Where-Object { $_ -and (Test-DkSame (Find-DkValue (Get-DkRegEntries $Account) $_) (Find-DkValue $now.entries $_)) }) }
    Invoke-DkRegistryRevert $Account $back
    if (-not (Test-DkOriginal $Account $back)) { throw 'A conta em uso nao voltou ao valor anterior.' }
    Set-DkAccountRecord $Entry $script:DK.Person @()
}

function Invoke-DkServiceCapture {
    param($Change)
    $cur = Invoke-Dk 'SvcGet' @($Change.apply.name)
    if ($null -eq $cur) { return @{ missing = $true } }
    return @{ startType = $cur.startType; status = $cur.status }
}
function Invoke-DkServiceApply {
    param($Change)
    $stop = $false; if ($Change.apply.Contains('stop')) { $stop = [bool]$Change.apply.stop }
    Invoke-Dk 'SvcSet' @($Change.apply.name, $Change.apply.startType, $stop)
}
function Invoke-DkServiceVerify {
    param($Change)
    $cur = Invoke-Dk 'SvcGet' @($Change.apply.name)
    if ($null -eq $cur) { return $false }
    return ($cur.startType -eq $Change.apply.startType)
}
function Invoke-DkServiceRevert {
    param($Change, $Original)
    if (-not $Original -or $Original.missing) { return }
    Invoke-Dk 'SvcSet' @($Change.apply.name, $Original.startType, $false)
    # the apply may have stopped it: a service that was running before is started again
    if ([string]$Original.status -eq 'Running' -and [string]$Original.startType -ne 'Disabled') { Invoke-Dk 'SvcStart' @($Change.apply.name) }
}

function Invoke-DkTaskCapture {
    param($Change)
    $cur = Invoke-Dk 'TaskGet' @($Change.apply.path, $Change.apply.name)
    return @{ state = $cur.state; exists = $cur.exists }
}
function Invoke-DkTaskApply { param($Change) Invoke-Dk 'TaskSet' @($Change.apply.path, $Change.apply.name, $Change.apply.state) }
function Invoke-DkTaskVerify {
    param($Change)
    $cur = Invoke-Dk 'TaskGet' @($Change.apply.path, $Change.apply.name)
    if (-not $cur.exists) { return $false }
    if ($Change.apply.state -eq 'Disabled') { return ($cur.state -eq 'Disabled') }
    return ($cur.state -ne 'Disabled')
}
function Invoke-DkTaskRevert {
    param($Change, $Original)
    if (-not $Original -or -not $Original.exists) { return }
    $state = if ($Original.state -eq 'Disabled') { 'Disabled' } else { 'Enabled' }
    Invoke-Dk 'TaskSet' @($Change.apply.path, $Change.apply.name, $state)
}

function Invoke-DkPowercfgCapture { param($Change) return @{ activeGuid = (Invoke-Dk 'PowerActiveGuid' @()) } }
function Invoke-DkPowercfgApply {
    param($Change)
    $target = $null
    if ($Change.apply.scheme -eq 'ultimate') {
        $plan = $script:DK.DarkOSPlanGuid
        if (Invoke-Dk 'PowerSchemeExists' @($plan)) { $target = $plan }
        else {
            $new = Invoke-Dk 'PowerDuplicate' @($script:DK.UltimateGuid, $plan)
            if ($new) { $target = $new }
        }
        if (-not $target) {
            if (Invoke-Dk 'PowerSchemeExists' @($script:DK.HighPerfGuid)) { $target = $script:DK.HighPerfGuid }
            else { $target = Invoke-Dk 'PowerDuplicate' @($script:DK.HighPerfGuid, $script:DK.HighPerfGuid) }
        }
        if (-not $target) { throw 'Nem Desempenho Maximo nem Alto Desempenho disponiveis.' }
    } else { $target = $Change.apply.guid }
    Invoke-Dk 'PowerSetActive' @($target)
}
function Invoke-DkPowercfgVerify {
    param($Change)
    $active = [string](Invoke-Dk 'PowerActiveGuid' @())
    if ($Change.apply.scheme -eq 'ultimate') {
        return (@($script:DK.DarkOSPlanGuid, $script:DK.UltimateGuid, $script:DK.HighPerfGuid) -contains $active.ToLowerInvariant())
    }
    return ($active -eq $Change.apply.guid)
}
function Invoke-DkPowercfgRevert { param($Change, $Original) if ($Original -and $Original.activeGuid) { Invoke-Dk 'PowerSetActive' @($Original.activeGuid) } }

function Invoke-DkDefaultAssocCapture { param($Change) return @{ note = 'import-only' } }
function Invoke-DkDefaultAssocApply { param($Change) if (-not (Invoke-Dk 'DismImportAssoc' @((Resolve-DkPayloadPath $Change.apply.xml)))) { throw 'dism /Import-DefaultAppAssociations' } }
function Invoke-DkDefaultAssocVerify { param($Change) return $true } # applies to NEW users only; cannot be read back for current
# who already uses this PC chooses the browser in Settings; new users get the default of Windows again
function Invoke-DkDefaultAssocRevert { param($Change, $Original) if (-not (Invoke-Dk 'DismRemoveAssoc' @())) { throw 'dism /Remove-DefaultAppAssociations' } }

function Resolve-DkPayloadPath {
    param([string]$Rel)
    if ([System.IO.Path]::IsPathRooted($Rel)) { return $Rel }
    # Payload paths (index.json preservedPath 'AppPackages\<PFN>', catalog 'policy\...') are relative to
    # the Recovery folder, not the DarkOS root (VM run 1: appx restore looked in DarkOS\AppPackages).
    return (Join-Path (Get-DkPath Recovery) $Rel)
}

# ================================================================ APPX HANDLER (payload-preserving)
# Removal order: (1) preserve payload for the main package plus bundle/resource packages that would
# also be deleted (never shared frameworks still used), writing index.json; (2) remove installed for
# all users; (3) remove provisioned. Restore: copy payload back into WindowsApps if missing (robocopy
# /B as SYSTEM/admin) then Add-AppxPackage -Register, and re-provision when a package file exists.

function Get-DkAppxShortName { param($Change) return $Change.apply.packageName }

function Get-DkWindowsAppsRoot {
    if ($script:DK.DryRun) { return 'C:\Program Files\WindowsApps' }
    return (Join-Path $env:ProgramW6432 'WindowsApps')
}

# Package folders to preserve: main installed package(s) for the family + resource/bundle siblings.
function Get-DkAppxKind {
    param([string]$FolderName)
    if ($FolderName -like '*_~_*') { return 'bundle' }
    if ($FolderName -like '*_split.*') { return 'resource' }
    return 'main'
}

function Get-DkAppxPreserveSet {
    param([string]$ShortName)
    $installed = Invoke-Dk 'AppxInstalledList' @("$ShortName")
    $set = @(); $seen = @{}; $deps = @()
    foreach ($p in @($installed)) {
        if ($p.Contains('dependencies')) { $deps += @($p.dependencies) }
        if ($p.installLocation -and -not $seen.ContainsKey($p.fullName)) {
            $seen[$p.fullName] = $true
            $set += @{ fullName = $p.fullName; installLocation = $p.installLocation; name = $p.name }
        }
    }
    foreach ($f in @(Invoke-Dk 'AppxPackageFolders' @("$ShortName"))) {
        if (-not $f) { continue }
        $pfn = Split-Path -Leaf $f
        if ($seen.ContainsKey($pfn)) { continue }
        $seen[$pfn] = $true
        $set += @{ fullName = $pfn; installLocation = $f; name = $ShortName }
    }
    return @{ packages = $set; dependencies = @($deps | Select-Object -Unique) }
}

function Invoke-DkAppxCapture {
    param($Change)
    $short = Get-DkAppxShortName $Change
    $prov = @(Invoke-Dk 'AppxProvisionedList' @() | Where-Object { $_.displayName -eq $short })
    $pre = Get-DkAppxPreserveSet $short
    return @{
        packageName      = $short
        wasProvisioned   = ($prov.Count -gt 0)
        provisionedNames = @($prov | ForEach-Object { $_.packageName })
        installed        = $pre.packages
        dependencies     = $pre.dependencies
    }
}

# Preserve payload folders into Recovery\AppPackages\<PFN>\ and append to index.json.
function Save-DkAppxPayload {
    param($Change, $Captured)
    $short = $Captured.packageName
    $root = Get-DkPath AppPackages
    if (-not (Invoke-Dk 'FileExists' @($root))) {
        if (-not $script:DK.DryRun) { New-Item -ItemType Directory -Path $root -Force | Out-Null }
    }
    $winapps = Get-DkWindowsAppsRoot
    $indexEntries = @()
    foreach ($pkg in @($Captured.installed)) {
        $pfn = $pkg.fullName
        if (-not $pfn) { continue }
        $src = $pkg.installLocation
        if (-not $src) { $src = Join-Path $winapps $pfn }
        $dst = Join-Path $root $pfn
        # Never remove a package whose payload could not be preserved, unless the Store can reinstall it.
        if (-not (Invoke-Dk 'FileCopy' @($src, $dst)) -and -not $Change.apply.storeId) {
            throw ("Falha ao preservar o payload de {0}; remocao cancelada." -f $pfn)
        }
        $indexEntries += @{
            packageFullName = $pfn
            kind            = (Get-DkAppxKind $pfn)
            displayName     = $short
            source          = $src
            preservedPath   = "AppPackages\$pfn"
            manifest        = "AppPackages\$pfn\AppxManifest.xml"
            dependencies    = @($Captured.dependencies)
            provisioned     = $Captured.wasProvisioned
            ts              = (Get-DkTimestamp)
        }
    }
    # merge into index.json
    $idxPath = Get-DkPath AppIndex
    $idx = Read-DkJsonFile $idxPath
    if (-not $idx) { $idx = @{ packages = @() } }
    $existing = @($idx.packages)
    foreach ($ie in $indexEntries) {
        $existing = @($existing | Where-Object { $_.packageFullName -ne $ie.packageFullName })
        $existing += $ie
    }
    $idx.packages = $existing
    Write-DkJsonFileAtomic -Path $idxPath -Object $idx
    return $indexEntries
}

function Invoke-DkAppxApply {
    param($Change, $Captured)
    # 1. preserve payload first (never remove before preserving)
    [void](Save-DkAppxPayload $Change $Captured)
    $short = $Captured.packageName
    # 2. remove installed for all users
    if ($Change.apply.removeInstalled -ne $false) {
        foreach ($pkg in @(Invoke-Dk 'AppxInstalledList' @("$short"))) {
            if ($pkg.fullName) { [void](Invoke-Dk 'AppxRemoveInstalled' @($pkg.fullName)) }
        }
    }
    # 3. remove provisioned
    if ($Change.apply.removeProvisioned -ne $false -and $Captured.wasProvisioned) {
        [void](Invoke-Dk 'AppxRemoveProvisioned' @($short))
    }
}

function Invoke-DkAppxVerify {
    param($Change)
    $short = Get-DkAppxShortName $Change
    $installed = @(Invoke-Dk 'AppxInstalledList' @("$short"))
    if ($installed.Count -gt 0) { return $false }
    if ($Change.apply.removeProvisioned -ne $false) {
        $prov = @(Invoke-Dk 'AppxProvisionedList' @() | Where-Object { $_.displayName -eq $short })
        if ($prov.Count -gt 0) { return $false }
    }
    return $true
}

# Restore a single package family from preserved payload. Returns result detail.
function Restore-DkAppxPackage {
    param([string]$ShortName)
    $idx = Read-DkJsonFile (Get-DkPath AppIndex)
    $entries = @()
    # Exact family match only: a bare prefix ("Microsoft.Xbox*") would also pick up other families.
    if ($idx -and $idx.packages) { $entries = @($idx.packages | Where-Object { $_.displayName -eq $ShortName -or $_.packageFullName -eq $ShortName -or $_.packageFullName -like "${ShortName}_*" }) }
    $sid = @(Get-DkCatalogRaw | Where-Object { $_.component -eq 'appx' -and $_.apply.packageName -eq $ShortName -and $_.apply.storeId } | ForEach-Object { [string]$_.apply.storeId } | Select-Object -First 1)
    if ($entries.Count -eq 0) {
        # No local payload (the golden image keeps only apps that are not in the Microsoft Store):
        # reinstall from the Store via winget when the catalog entry has a storeId.
        if ($sid.Count -eq 0) { return @{ packageName = $ShortName; ok = $false; verified = $false; error = 'Sem payload preservado no index.json.'; pathUsed = $null } }
        return (Restore-DkAppxFromStore $ShortName $sid[0] @())
    }
    $winapps = Get-DkWindowsAppsRoot
    $registered = $false
    $pathUsed = @()
    $reprovisioned = $false
    $errors = @()
    foreach ($e in $entries) {
        $pfn = $e.packageFullName
        $target = Join-Path $winapps $pfn
        $preserved = Resolve-DkPayloadPath $e.preservedPath
        if (-not (Invoke-Dk 'FileExists' @($target))) {
            if (Invoke-Dk 'FileCopy' @($preserved, $target)) { $pathUsed += "copyback:$pfn" } else { $errors += "copy falhou: $pfn" }
        } else { $pathUsed += "present:$pfn" }
        if (Invoke-Dk 'FileExists' @($target)) {
            if (-not (Invoke-Dk 'AppxFixAcl' @($target))) { $errors += "acl falhou: $pfn" }
        }
    }
    foreach ($e in @($entries | Where-Object { -not $_.kind -or $_.kind -eq 'main' })) {
        $pfn = $e.packageFullName
        $manifest = Join-Path (Join-Path $winapps $pfn) 'AppxManifest.xml'
        try { if (Invoke-Dk 'AppxRegister' @($manifest, $pfn, $ShortName)) { $registered = $true; $pathUsed += "register:$pfn" } }
        catch { $errors += ("register {0}: {1}" -f $pfn, $_.Exception.Message) }
        if ($e.provisioned) {
            try { if (Invoke-Dk 'AppxAddProvisioned' @((Join-Path $winapps $pfn), $pfn, $ShortName)) { $reprovisioned = $true; $pathUsed += "reprovision:$pfn" } }
            catch { $errors += ("reprovision {0}: {1}" -f $pfn, $_.Exception.Message) }
        }
    }
    $installed = @(Invoke-Dk 'AppxInstalledList' @("$ShortName"))
    $verified = ($installed.Count -gt 0)
    # Preserved payload unusable (copy/ACL/register failed): fall back to the Store when the catalog allows it.
    if (-not $verified -and $sid.Count -gt 0) {
        return (Restore-DkAppxFromStore $ShortName $sid[0] @($errors))
    }
    $err = $null
    if (-not $verified) { $err = 'Registro nao confirmado por leitura. ' + ($errors -join ' | ') }
    return @{ packageName = $ShortName; ok = $registered; verified = $verified; reprovisioned = $reprovisioned; pathUsed = ($pathUsed -join '; '); error = $err; warnings = @($errors) }
}

# Reinstall a package family from the Microsoft Store (winget msstore). Verified by read-back only.
function Restore-DkAppxFromStore {
    param([string]$ShortName, [string]$StoreId, [string[]]$Warnings = @())
    $err = $null
    try { [void](Invoke-Dk 'StoreInstall' @($StoreId, $ShortName)) } catch { $err = $_.Exception.Message }
    $verified = (@(Invoke-Dk 'AppxInstalledList' @("$ShortName")).Count -gt 0)
    if (-not $verified -and -not $err) { $err = 'Instalacao pela Microsoft Store nao confirmada.' }
    if ($verified) { $err = $null }
    return @{ packageName = $ShortName; ok = $verified; verified = $verified; reprovisioned = $false; pathUsed = ('msstore:' + $StoreId); error = $err; warnings = @($Warnings) }
}

function Test-DkAppxOriginallyPresent {
    param($Original)
    if (-not $Original) { return $true }   # unknown original: assume present (restore if payload exists)
    return ([bool]$Original.wasProvisioned -or @($Original.installed).Count -gt 0)
}

function Invoke-DkAppxRevert {
    param($Change, $Original)
    if (-not (Test-DkAppxOriginallyPresent $Original)) { return }   # was never present: nothing to restore
    $short = Get-DkAppxShortName $Change
    $r = Restore-DkAppxPackage $short
    if (-not $r.verified) { throw ("Falha ao restaurar Appx {0}: {1}" -f $short, $r.error) }
}

# ================================================================ TRANSACTION ENGINE
# Per change: capture originalState (first time only) -> precheck -> apply -> verify (read-back) ->
# record to manifest -> on failure rollback to originalState and record. Idempotent.

function Invoke-DkCapture {
    param($Change)
    switch ($Change.component) {
        'registry'     { return (Invoke-DkRegistryCapture $Change) }
        'service'      { return (Invoke-DkServiceCapture $Change) }
        'task'         { return (Invoke-DkTaskCapture $Change) }
        'appx'         { return (Invoke-DkAppxCapture $Change) }
        'powercfg'     { return (Invoke-DkPowercfgCapture $Change) }
        'defaultassoc' { return (Invoke-DkDefaultAssocCapture $Change) }
        default        { return @{} }
    }
}

function Test-DkApplied {
    param($Change)
    switch ($Change.component) {
        'registry'     { return (Invoke-DkRegistryVerify $Change) }
        'service'      { return (Invoke-DkServiceVerify $Change) }
        'task'         { return (Invoke-DkTaskVerify $Change) }
        'appx'         { return (Invoke-DkAppxVerify $Change) }
        'powercfg'     { return (Invoke-DkPowercfgVerify $Change) }
        'defaultassoc' { return (Invoke-DkDefaultAssocVerify $Change) }
        default        { return $false }
    }
}

function Test-DkOriginal {
    param($Change, $Original)
    switch ($Change.component) {
        'registry' {
            foreach ($e in @($Original.entries)) {
                $t = Resolve-DkRegTarget $Change.scope $e.path
                $cur = Invoke-Dk 'RegGet' @($t.HiveToken, $t.Sub, $e.name)
                if ($e.existed) {
                    if ($null -eq $cur) { return $false }
                    $curVal = $cur.value
                    if ($e.type -eq 'ExpandString' -and $null -ne $cur.raw) { $curVal = $cur.raw }
                    if (-not (Test-DkRegValueEqual $e.type $curVal $e.value)) { return $false }
                } elseif ($null -ne $cur) { return $false }
            }
            return $true
        }
        'service' {
            if ($Original.missing) { return $true }
            $cur = Invoke-Dk 'SvcGet' @($Change.apply.name)
            return ($null -ne $cur -and $cur.startType -eq $Original.startType)
        }
        'task' {
            if (-not $Original.exists) { return $true }
            $cur = Invoke-Dk 'TaskGet' @($Change.apply.path, $Change.apply.name)
            return ([bool]$cur.exists -and (($cur.state -eq 'Disabled') -eq ($Original.state -eq 'Disabled')))
        }
        'powercfg' { return ([string](Invoke-Dk 'PowerActiveGuid' @()) -eq [string]$Original.activeGuid) }
        'appx' {
            if (-not (Test-DkAppxOriginallyPresent $Original)) { return $true }
            $short = Get-DkAppxShortName $Change
            $inst = @(Invoke-Dk 'AppxInstalledList' @("$short"))
            $prov = @(Invoke-Dk 'AppxProvisionedList' @() | Where-Object { $_.displayName -eq $short })
            return ($inst.Count -gt 0 -or $prov.Count -gt 0)
        }
        default { return $true }
    }
}

function Invoke-DkApply {
    param($Change, $Captured)
    switch ($Change.component) {
        'registry'     { Invoke-DkRegistryApply $Change }
        'service'      { Invoke-DkServiceApply $Change }
        'task'         { Invoke-DkTaskApply $Change }
        'appx'         { Invoke-DkAppxApply $Change $Captured }
        'powercfg'     { Invoke-DkPowercfgApply $Change }
        'defaultassoc' { Invoke-DkDefaultAssocApply $Change }
    }
}

function Invoke-DkRevert {
    param($Change, $Original)
    switch ($Change.component) {
        'registry'     { Invoke-DkRegistryRevert $Change $Original }
        'service'      { Invoke-DkServiceRevert $Change $Original }
        'task'         { Invoke-DkTaskRevert $Change $Original }
        'appx'         { Invoke-DkAppxRevert $Change $Original }
        'powercfg'     { Invoke-DkPowercfgRevert $Change $Original }
        'defaultassoc' { Invoke-DkDefaultAssocRevert $Change $Original }
    }
}

# Does a change need the Default-user hive mounted?
function Test-DkNeedsHive { param($Change) return ($script:DK.Mode -ne 'Windows' -and $Change.scope -eq 'defaultUser' -and $Change.component -eq 'registry') }

function Test-DkDependencies {
    param($Change, $Manifest)
    $missing = @()
    foreach ($dep in @($Change.dependsOn)) {
        $e = Get-DkEntry $Manifest $dep
        if (-not $e -or $e.status -ne 'applied') { $missing += $dep }
    }
    return $missing
}

# Core per-change apply, assumes lock held and (if needed) hive mounted.
# ================================================================ EFFECT CHECKS
# Some catalog items are only policies: the registry read-back can succeed while Windows ignores them. For those
# the module also checks the real effect and never reports "applied" when nothing changed.
function Get-DkEffectKind {
    param($Change)
    if ($Change.validation -and $Change.validation.Contains('effect') -and $Change.validation.effect) { return [string]$Change.validation.effect }
    if ([string]$Change.id -like 'sec.defender.*') { return 'defenderRealtimeOff' }
    return $null
}

$script:DkTamperHelp = 'A Protecao contra Violacoes (Tamper Protection) do Microsoft Defender esta LIGADA: o Windows ignora esta alteracao. Desligue-a a mao em Seguranca do Windows > Protecao contra virus e ameacas > Gerenciar configuracoes > Protecao contra Violacoes e tente de novo.'
$script:DkDefenderOnHelp = 'O Windows aceitou a politica, mas o Microsoft Defender continua com a protecao em tempo real LIGADA (Protecao contra Violacoes, antivirus gerenciado pela empresa ou politica de TI). Nada foi mantido.'

# $null = may proceed; otherwise a result hashtable explaining why the change cannot work on this PC.
function Test-DkEffectPrecheck {
    param($Change)
    $kind = Get-DkEffectKind $Change
    if ($kind -ne 'defenderRealtimeOff') { return $null }
    $d = Invoke-Dk 'DefenderState' @()
    if ($d.present -and $d.running -and $d.tamper) { return @{ reason = 'tamperProtection'; error = $script:DkTamperHelp } }
    return $null
}

# $true when the live effect matches the applied change (always $true for items without an effect check).
function Test-DkEffect {
    param($Change)
    $kind = Get-DkEffectKind $Change
    if ($kind -ne 'defenderRealtimeOff') { return $true }
    $d = Invoke-Dk 'DefenderState' @()
    if (-not $d.present -or -not $d.running) { return $true }
    return (-not [bool]$d.realtime)
}

# Push the effect (the policy alone takes a while to be noticed) and wait for it, up to ~15 s.
function Invoke-DkEffectApply {
    param($Change)
    $kind = Get-DkEffectKind $Change
    if ($kind -ne 'defenderRealtimeOff') { return $true }
    Invoke-Dk 'DefenderSetRealtime' @($true)
    for ($i = 0; $i -lt 6; $i++) {
        if (Test-DkEffect $Change) { return $true }
        if (-not $script:DK.DryRun) { Start-Sleep -Milliseconds 2500 }
    }
    return (Test-DkEffect $Change)
}

function Invoke-DkEffectRevert {
    param($Change)
    if ((Get-DkEffectKind $Change) -eq 'defenderRealtimeOff') { Invoke-Dk 'DefenderSetRealtime' @($false) }
}

# The registry value alone does not make or delete hiberfil.sys, and the one recorded in the image is of the PC that made it.
function Set-DkHibernation {
    param($Change, [bool]$On)
    if ([string]$Change.id -eq 'power.hibernate.off') { Invoke-Dk 'Hibernate' @($On) }
}

function Invoke-DkChangeApplyOne {
    param($Change, $Manifest, [string]$Source, [bool]$KeepChoices)
    $id = $Change.id
    $entry = Get-DkEntry $Manifest $id
    if (-not $entry) {
        $entry = [ordered]@{ id = $id; status = 'notApplied'; originalState = $null; appliedState = $null; lastResult = $null }
    }
    # precheck: dependencies
    $missing = Test-DkDependencies $Change $Manifest
    if ($missing.Count -gt 0) {
        $entry.lastResult = @{ ts = (Get-DkTimestamp); action = 'apply'; ok = $false; verified = $false; error = ("Dependencias nao aplicadas: {0}" -f ($missing -join ',')); source = $Source }
        Set-DkEntry $Manifest $entry
        return @{ id = $id; ok = $false; verified = $false; rebootRequired = $false; error = $entry.lastResult.error }
    }
    # precheck: admin
    if (-not (Invoke-Dk 'IsAdmin' @())) {
        $entry.lastResult = @{ ts = (Get-DkTimestamp); action = 'apply'; ok = $false; verified = $false; error = 'Requer privilegios de administrador.'; source = $Source }
        Set-DkEntry $Manifest $entry
        return @{ id = $id; ok = $false; verified = $false; rebootRequired = $false; error = $entry.lastResult.error }
    }
    # not present on this build (service/task absent): skip, never fail
    $present = $true
    if ($Change.component -eq 'service') { $present = ($null -ne (Invoke-Dk 'SvcGet' @($Change.apply.name))) }
    elseif ($Change.component -eq 'task') { $present = [bool]((Invoke-Dk 'TaskGet' @($Change.apply.path, $Change.apply.name)).exists) }
    if (-not $present) {
        $entry.status = 'notApplied'
        $entry.lastResult = @{ ts = (Get-DkTimestamp); action = 'apply'; ok = $true; verified = $true; error = $null; source = $Source; note = 'notPresent' }
        Set-DkEntry $Manifest $entry
        return @{ id = $id; ok = $true; verified = $true; rebootRequired = $false; error = $null; skipped = $true; reason = 'notPresent' }
    }
    # in use, and the account has another value: only who asks for this very change wants it back there
    $account = Get-DkAccount $Change
    if ($KeepChoices -and (Test-DkOn $entry)) { $account = $null }
    # idempotency: already applied and verified?
    try {
        if ((Test-DkApplied $Change) -and (-not $account -or (Test-DkApplied $account)) -and (Test-DkEffect $Change) -and $entry.status -eq 'applied') {
            $entry.lastResult = @{ ts = (Get-DkTimestamp); action = 'apply'; ok = $true; verified = $true; error = $null; source = $Source }
            Set-DkEntry $Manifest $entry
            return @{ id = $id; ok = $true; verified = $true; rebootRequired = [bool]$Change.rebootRequired; error = $null; noop = $true }
        }
    } catch { }

    # the change cannot have any effect on this PC (e.g. Defender with Tamper Protection on): write nothing
    $pre = $null
    try { $pre = Test-DkEffectPrecheck $Change } catch { $pre = $null }
    if ($pre) {
        $entry.lastResult = @{ ts = (Get-DkTimestamp); action = 'apply'; ok = $false; verified = $false; error = $pre.error; reason = $pre.reason; source = $Source }
        Set-DkEntry $Manifest $entry
        return @{ id = $id; ok = $false; verified = $false; rebootRequired = $false; error = $pre.error; reason = $pre.reason }
    }

    # capture original (only first time, never overwrite)
    $new = ($null -eq $entry.originalState); $was = $null
    # undone before: what is here now is of the person, who may have changed it since. On DarkOS the record of the image stays.
    if ($script:DK.Mode -eq 'Windows' -and $entry.status -eq 'reverted') { $new = $true }
    # a change that did not work leaves no trace
    $undo = {
        Invoke-DkRevert $Change (Get-DkWayBack $Change $Manifest $entry.originalState)
        if ($was) { Invoke-DkRegistryRevert $account $was }
    }
    if ($new -or $account) {
        try {
            if ($new) { $entry.originalState = Invoke-DkCapture $Change }
            if ($account) {
                $was = Invoke-DkRegistryCapture $account
                $before = @(Get-DkAccountBefore $account $entry $was $new)
                # an empty record means undone here, and that is not what happened
                if ($before.Count -gt 0) { Set-DkAccountRecord $entry $script:DK.Person $before }
            }
        }
        catch {
            $entry.lastResult = @{ ts = (Get-DkTimestamp); action = 'apply'; ok = $false; verified = $false; error = ("Falha na captura: {0}" -f $_.Exception.Message); source = $Source }
            Set-DkEntry $Manifest $entry
            return @{ id = $id; ok = $false; verified = $false; rebootRequired = $false; error = $entry.lastResult.error }
        }
    }

    try {
        Invoke-DkApply $Change $entry.originalState
        if ($account) { Invoke-DkRegistryApply $account }
    } catch {
        $applyErr = $_.Exception.Message
        # attempt rollback to original
        $rolled = $true
        try { & $undo } catch { $rolled = $false }
        $entry.status = 'failed'
        $entry.lastResult = @{ ts = (Get-DkTimestamp); action = 'apply'; ok = $false; verified = $false; error = ("Falha ao aplicar: {0} (rollback={1})" -f $applyErr, $rolled); source = $Source }
        Set-DkEntry $Manifest $entry
        return @{ id = $id; ok = $false; verified = $false; rebootRequired = $false; error = $entry.lastResult.error }
    }

    # verify by read-back
    $verified = $false
    try { $verified = [bool](Test-DkApplied $Change) -and (-not $account -or [bool](Test-DkApplied $account)) } catch { $verified = $false }
    if (-not $verified -and $Change.rebootRequired) {
        $entry.status = 'pending-reboot'
        $entry.appliedState = $Change.apply
        $entry.lastResult = @{ ts = (Get-DkTimestamp); action = 'apply'; ok = $true; verified = $false; error = $null; source = $Source; note = 'pending-reboot' }
        Set-DkEntry $Manifest $entry
        return @{ id = $id; ok = $true; verified = $false; rebootRequired = $true; error = $null }
    }
    if (-not $verified) {
        $rolled = $true
        try { & $undo } catch { $rolled = $false }
        $entry.status = 'failed'
        $entry.lastResult = @{ ts = (Get-DkTimestamp); action = 'apply'; ok = $false; verified = $false; error = ("Verificacao falhou apos aplicar (rollback={0})" -f $rolled); source = $Source }
        Set-DkEntry $Manifest $entry
        return @{ id = $id; ok = $false; verified = $false; rebootRequired = $false; error = $entry.lastResult.error }
    }
    # registry read-back is not enough for policy-only items: the effect itself must be there
    $effect = $true
    try { $effect = [bool](Invoke-DkEffectApply $Change) } catch { $effect = $false }
    if (-not $effect) {
        $rolled = $true
        try { & $undo; Invoke-DkEffectRevert $Change } catch { $rolled = $false }
        $pre = $null; try { $pre = Test-DkEffectPrecheck $Change } catch { $pre = $null }
        $reason = 'noEffect'; $msg = $script:DkDefenderOnHelp
        if ($pre) { $reason = $pre.reason; $msg = $pre.error }
        $entry.status = 'failed'
        $entry.lastResult = @{ ts = (Get-DkTimestamp); action = 'apply'; ok = $false; verified = $false; error = ("{0} (rollback={1})" -f $msg, $rolled); reason = $reason; source = $Source }
        Set-DkEntry $Manifest $entry
        return @{ id = $id; ok = $false; verified = $false; rebootRequired = $false; error = $entry.lastResult.error; reason = $reason }
    }
    Set-DkHibernation $Change $false
    $entry.status = 'applied'
    $entry.appliedState = $Change.apply
    $entry.lastResult = @{ ts = (Get-DkTimestamp); action = 'apply'; ok = $true; verified = $true; error = $null; source = $Source }
    Set-DkEntry $Manifest $entry
    return @{ id = $id; ok = $true; verified = $true; rebootRequired = [bool]$Change.rebootRequired; error = $null }
}

function Invoke-DkChangeRevertOne {
    param($Change, $Manifest, [string]$Source)
    $id = $Change.id
    $entry = Get-DkEntry $Manifest $id
    $account = Get-DkAccount $Change
    $left = Test-DkLeft $Change $entry
    if (-not $left -and (-not $entry -or $entry.status -eq 'reverted' -or $entry.status -eq 'notApplied' -or $null -eq $entry.originalState)) {
        # nothing applied to revert (idempotent)
        if ($entry) { $entry.status = 'reverted'; Set-DkEntry $Manifest $entry }
        return @{ id = $id; ok = $true; verified = $true; rebootRequired = $false; error = $null; noop = $true }
    }
    if (-not (Invoke-Dk 'IsAdmin' @())) {
        return @{ id = $id; ok = $false; verified = $false; rebootRequired = $false; error = 'Requer privilegios de administrador.' }
    }
    $back = $null
    try {
        Move-DkBefore $Change $entry $Manifest
        if (-not $left) {
            $back = Get-DkWayBack $Change $Manifest (Get-DkRevertState $Change $entry.originalState)
            Invoke-DkRevert $Change $back
            Invoke-DkEffectRevert $Change
        }
        if ($account) { Invoke-DkAccountRevert $account $entry $Manifest }
    } catch {
        $entry.lastResult = @{ ts = (Get-DkTimestamp); action = 'revert'; ok = $false; verified = $false; error = ("Falha ao reverter: {0}" -f $_.Exception.Message); source = $Source }
        Set-DkEntry $Manifest $entry
        return @{ id = $id; ok = $false; verified = $false; rebootRequired = $false; error = $entry.lastResult.error }
    }
    # verify revert by read-back: live state must equal what was asked for
    $verified = $false
    try { $verified = $left -or [bool](Test-DkOriginal $Change $back) } catch { $verified = $false }
    if ($verified) { Set-DkHibernation $Change $true }
    $entry.status = if ($verified) { 'reverted' } else { 'failed' }
    $entry.lastResult = @{ ts = (Get-DkTimestamp); action = 'revert'; ok = $verified; verified = $verified; error = $(if ($verified) { $null } else { 'Verificacao de reversao falhou.' }); source = $Source }
    Set-DkEntry $Manifest $entry
    return @{ id = $id; ok = $verified; verified = $verified; rebootRequired = [bool]$Change.rebootRequired; error = $entry.lastResult.error }
}

# ================================================================ PUBLIC API
function Get-DarkOSCatalog {
    [CmdletBinding()] param([ValidateSet('darkosDefault', 'competitive', 'maxPerformance')][string]$Profile)
    $cat = Get-DkCatalogRaw
    if ($Profile) { $cat = @($cat | Where-Object { $_.profiles -contains $Profile }) }
    return @($cat)
}

function Get-DarkOSManifest { [CmdletBinding()] param() return (Get-DkManifestOrInit) }

function Get-DarkOSStatus {
    [CmdletBinding()] param([string[]]$Id)
    $manifest = Get-DkManifestOrInit
    $cat = Get-DkCatalogRaw
    if ($Id) { $cat = @($cat | Where-Object { $Id -contains $_.id }) }
    $rebootPending = [bool](Invoke-Dk 'RebootPending' @())
    $unfit = @((Get-DkUnfit (Invoke-Dk 'Hardware' @())).ids)
    $out = @()
    $hive = (@($cat | Where-Object { Test-DkNeedsHive $_ }).Count -gt 0) -and [bool](Invoke-Dk 'IsAdmin' @())
    if ($hive) { [void](Enter-DkDefaultUser) }
    $script:DkReadCache = @{}
    try {
    foreach ($c in @($cat)) {
        $entry = Get-DkEntry $manifest $c.id
        $status = if ($entry) { $entry.status } else { 'notApplied' }
        $live = $false
        try { $live = [bool](Test-DkApplied $c) -and [bool](Test-DkEffect $c) } catch { $live = $false }
        # the same change in the account at the desktop; $null = not of that kind, or nobody there
        $mine = $null; $account = Get-DkAccount $c
        if ($account) { try { $mine = [bool](Test-DkApplied $account) } catch { $mine = $false } }
        if ($live -and $status -eq 'pending-reboot') { $status = 'applied' }   # the restart it waited for has happened
        $appliedStatus = ($status -eq 'applied')
        # Services/tasks missing on this build are skipped by Apply; report it so the UI does not offer them.
        $present = $true
        try {
            if ($c.component -eq 'service') { $present = ($null -ne (Invoke-Dk 'SvcGet' @($c.apply.name))) }
            elseif ($c.component -eq 'task') { $present = [bool]((Invoke-Dk 'TaskGet' @($c.apply.path, $c.apply.name)).exists) }
        } catch { $present = $true }
        $out += [ordered]@{
            id             = $c.id
            status         = $status
            live           = $live
            present        = $present
            unfit          = ($unfit -contains $c.id)
            account        = $mine
            left           = ($mine -and -not $live -and (Test-DkLeft $c $entry))
            matchesApplied = ($live -eq $appliedStatus)
            rebootPending  = ($rebootPending -or $status -eq 'pending-reboot')
        }
    }
    } finally { $script:DkReadCache = $null; if ($hive) { Exit-DkDefaultUser } }
    return @($out)
}

# Run a batch of change ids through apply/revert with lock + optional hive, honoring dependsOn order.
function Invoke-DarkOSChange {
    [CmdletBinding()] param(
        [Parameter(Mandatory)][string[]]$Id,
        [Parameter(Mandatory)][ValidateSet('Apply', 'Revert')][string]$Action,
        [ValidateSet('provisioning', 'darkhub')][string]$Source = 'darkhub',
        [switch]$ConfirmSecurity,
        # what is in use already is not written again in the account at the desktop, where the person may have another choice
        [switch]$KeepChoices
    )
    $cat = Get-DkCatalogRaw
    $found = @()
    $missing = @()
    foreach ($i in $Id) {
        $c = $cat | Where-Object { $_.id -eq $i } | Select-Object -First 1
        if (-not $c) { $missing += $i; continue }
        $found += $c
    }
    # order by dependency for Apply, reverse for Revert
    $ordered = Sort-DkByDependency @($found)
    if ($Action -eq 'Revert') { [array]::Reverse($ordered) }

    $results = @()
    Enter-DkLock
    $hiveNeeded = @($ordered | Where-Object { Test-DkNeedsHive $_ }).Count -gt 0
    $manifest = $null; $whole = $false
    try {
        $manifest = Get-DkManifestOrInit
        if ($hiveNeeded) { [void](Enter-DkDefaultUser) }
        $saved = [System.Diagnostics.Stopwatch]::StartNew()
        try {
            # report missing first
            foreach ($mid in $missing) {
                $results += @{ id = $mid; ok = $false; verified = $false; rebootRequired = $false; error = 'Alteracao inexistente no catalogo.' }
            }
            $n = [Math]::Max(1, $ordered.Count); $i = 0
            foreach ($c in $ordered) {
                $i++
                Write-DkProgress ([int](100 * $i / $n)) ("{0}: {1}" -f $Action, $c.id)
                # Security gate applies to Apply only; reverting restores the (safer) original state.
                if ($c.securityRelated -and $Action -eq 'Apply' -and -not $ConfirmSecurity) {
                    $results += @{ id = $c.id; ok = $false; verified = $false; rebootRequired = $false; error = 'Alteracao de seguranca requer confirmacao explicita (ConfirmSecurity).' }
                    continue
                }
                if ($Action -eq 'Apply') { $results += (Invoke-DkChangeApplyOne $c $manifest $Source ([bool]$KeepChoices)) }
                else { $results += (Invoke-DkChangeRevertOne $c $manifest $Source) }
                # a whole profile takes minutes: a power cut in the middle must not forget what the first ones were like
                if ($saved.ElapsedMilliseconds -gt $script:DK.SaveEvery) { Save-DkManifest $manifest; $saved.Restart() }
            }
            $whole = $true
        } finally { if ($hiveNeeded) { Exit-DkDefaultUser } }
    } finally {
        # also when it stopped halfway: what was changed until there has to be on record
        try {
            if ($manifest) {
                Add-DkHistory $manifest $Action @($Id) ($whole -and @($results | Where-Object { -not $_.ok }).Count -eq 0)
                Save-DkManifest $manifest
            }
        } finally { Exit-DkLock }
    }
    return @($results)
}

# Append result objects to a flat list. Accepts a single result, an array, or nested arrays.
function Add-DkResults {
    param([System.Collections.ArrayList]$List, $Items)
    foreach ($it in @($Items)) {
        if ($null -eq $it) { continue }
        if (($it -is [System.Array]) -or ($it -is [System.Collections.ArrayList])) { Add-DkResults $List $it }
        else { [void]$List.Add($it) }
    }
}

function Sort-DkByDependency {
    param($Changes)
    $byId = @{}; foreach ($c in $Changes) { $byId[$c.id] = $c }
    $visited = @{}; $order = New-Object System.Collections.ArrayList
    $visit = {
        param($id)
        if ($visited.ContainsKey($id)) { return }
        $visited[$id] = $true
        $c = $byId[$id]
        if ($c) {
            foreach ($d in @($c.dependsOn)) { if ($byId.ContainsKey($d)) { & $visit $d } }
            [void]$order.Add($c)
        }
    }
    foreach ($c in $Changes) { & $visit $c.id }
    return , @($order.ToArray())
}

# What is in use, also when it only counts from the next restart on.
function Get-DkOnIds { param($Record) return @($Record.changes | Where-Object { Test-DkOn $_ } | ForEach-Object { $_.id }) }

function Set-DarkOSProfile {
    [CmdletBinding()] param(
        [Parameter(Mandatory)][ValidateSet('darkosDefault', 'competitive', 'maxPerformance')][string]$Profile,
        [switch]$ConfirmSecurity
    )
    $cat = Get-DkCatalogRaw
    # what the first logon took out of a laptop does not come back with a profile
    $unfit = @((Get-DkUnfit (Invoke-Dk 'Hardware' @())).ids)
    $target = @($cat | Where-Object { $_.profiles -contains $Profile -and $unfit -notcontains $_.id })
    $targetIds = @($target | ForEach-Object { $_.id })
    # Items to apply = in target profile. Items to revert = currently applied but NOT in target.
    $manifest = Get-DkManifestOrInit
    $appliedIds = @(Get-DkOnIds $manifest)
    # what is of no profile is a choice of its own (light look, default browser) and stays, as DarkHub says before the change
    $free = @($cat | Where-Object { @($_.profiles).Count -eq 0 } | ForEach-Object { $_.id })
    $toRevert = @($appliedIds | Where-Object { $targetIds -notcontains $_ -and $free -notcontains $_ })

    # Security items without confirmation are SKIPPED (not failures, never recorded in the manifest).
    $results = New-Object System.Collections.ArrayList
    $applyable = @()
    foreach ($c in $target) {
        if ($c.securityRelated -and -not $ConfirmSecurity) {
            [void]$results.Add([ordered]@{ id = $c.id; ok = $false; verified = $false; skipped = $true; reason = 'requiresConfirmation'; error = $null; rebootRequired = $false })
        } else { $applyable += $c.id }
    }
    if ($toRevert.Count -gt 0) { Add-DkResults $results (Invoke-DarkOSChange -Id $toRevert -Action Revert -Source darkhub) }
    if ($applyable.Count -gt 0) { Add-DkResults $results (Invoke-DarkOSChange -Id $applyable -Action Apply -Source darkhub -ConfirmSecurity:$ConfirmSecurity -KeepChoices) }

    # read-modify-write under the lock so a concurrent writer is never overwritten with a stale copy
    Enter-DkLock; try { $manifest = Get-DkManifestOrInit; $manifest.activeProfile = $Profile; Save-DkManifest $manifest } finally { Exit-DkLock }
    $flat = @($results.ToArray())
    $failed = @($flat | Where-Object { -not $_.ok -and -not $_.skipped })
    return [ordered]@{ profile = $Profile; results = $flat; ok = ($failed.Count -eq 0); skipped = @($flat | Where-Object { $_.skipped } | ForEach-Object { $_.id }) }
}

function Restore-DarkOSProfile {
    [CmdletBinding()] param([switch]$ConfirmSecurity)
    $manifest = Get-DkManifestOrInit
    $appliedIds = @($manifest.changes | Where-Object { $_.status -eq 'applied' -or $_.status -eq 'pending-reboot' -or $_.status -eq 'failed' } | ForEach-Object { $_.id })
    $appliedIds += @(Get-DkCatalogRaw | Where-Object { Test-DkLeft $_ (Get-DkEntry $manifest $_.id) } | ForEach-Object { $_.id })
    $results = New-Object System.Collections.ArrayList
    if ($appliedIds.Count -gt 0) { Add-DkResults $results (Invoke-DarkOSChange -Id $appliedIds -Action Revert -Source darkhub -ConfirmSecurity:$ConfirmSecurity) }
    Enter-DkLock; try { $manifest = Get-DkManifestOrInit; $manifest.activeProfile = 'none'; Save-DkManifest $manifest } finally { Exit-DkLock }
    $flat = @($results.ToArray())
    return [ordered]@{ ok = (@($flat | Where-Object { -not $_.ok -and -not $_.skipped }).Count -eq 0); results = $flat }
}

function Get-DarkOSRemovedApps {
    [CmdletBinding()] param()
    $idx = Read-DkJsonFile (Get-DkPath AppIndex)
    $out = @()
    $script:DkReadCache = @{}
    try {
    if ($idx -and $idx.packages) {
        $seen = @{}
        foreach ($p in @($idx.packages)) {
            $dn = $p.displayName
            if ($seen.ContainsKey($dn)) { continue }
            $seen[$dn] = $true
            $installed = @(Invoke-Dk 'AppxInstalledList' @("$dn"))
            $out += [ordered]@{ packageName = $dn; preserved = $true; restorable = $true; currentlyInstalled = ($installed.Count -gt 0); preservedPath = $p.preservedPath }
        }
    }
    # the image keeps no copy of what the Microsoft Store gives back, and those left the PC all the same
    $manifest = Get-DkManifestOrInit
    foreach ($c in @(Get-DkCatalogRaw | Where-Object { $_.component -eq 'appx' -and $_.apply.storeId })) {
        $dn = [string]$c.apply.packageName
        $e = Get-DkEntry $manifest $c.id
        if (-not $e -or $e.status -eq 'notApplied' -or @($out | Where-Object { $_.packageName -eq $dn }).Count) { continue }
        if (-not $e.originalState -or -not (Test-DkAppxOriginallyPresent $e.originalState)) { continue }
        $installed = @(Invoke-Dk 'AppxInstalledList' @("$dn"))
        $out += [ordered]@{ packageName = $dn; preserved = $false; restorable = $true; currentlyInstalled = ($installed.Count -gt 0); preservedPath = $null; storeId = [string]$c.apply.storeId }
    }
    } finally { $script:DkReadCache = $null }
    return @($out)
}

function Restore-DarkOSAppx {
    [CmdletBinding()] param([Parameter(Mandatory)][string[]]$PackageName)
    if (-not (Invoke-Dk 'IsAdmin' @())) { return @(@{ id = 'appx'; ok = $false; verified = $false; error = 'Requer administrador.' }) }
    $results = @()
    Enter-DkLock
    try {
        $manifest = Get-DkManifestOrInit
        $n = [Math]::Max(1, $PackageName.Count); $i = 0
        foreach ($pn in $PackageName) {
            $i++; Write-DkProgress ([int](100 * $i / $n)) ("Restaurar {0}" -f $pn)
            $r = Restore-DkAppxPackage $pn
            # update manifest entry for the matching appx change(s)
            foreach ($c in (Get-DkCatalogRaw | Where-Object { $_.component -eq 'appx' -and $_.apply.packageName -eq $pn })) {
                $e = Get-DkEntry $manifest $c.id
                # Only a verified restore marks the change reverted; a failed one stays visible in Get-DarkOSFailures.
                if ($e) { $e.status = $(if ($r.verified) { 'reverted' } else { 'failed' }); $e.lastResult = @{ ts = (Get-DkTimestamp); action = 'revert'; ok = $r.verified; verified = $r.verified; error = $r.error; source = 'darkhub' }; Set-DkEntry $manifest $e }
            }
            $results += @{ id = $pn; ok = $r.ok; verified = $r.verified; rebootRequired = $false; error = $r.error; pathUsed = $r.pathUsed }
        }
        Add-DkHistory $manifest 'restore-appx' @($PackageName) (@($results | Where-Object { -not $_.verified }).Count -eq 0)
        Save-DkManifest $manifest
    } finally { Exit-DkLock }
    return @($results)
}

# ---- snapshots
function New-DarkOSSnapshot {
    [CmdletBinding()] param([Parameter(Mandatory)][string]$Label)
    $id = (Get-Date).ToUniversalTime().ToString('yyyyMMddHHmmss') + '-' + ([guid]::NewGuid().ToString('N').Substring(0, 8))
    $snapDir = Get-DkPath Snapshots
    if (-not (Test-Path -LiteralPath $snapDir)) { New-Item -ItemType Directory -Path $snapDir -Force | Out-Null }
    $relPath = "Snapshots\$id.json"
    Enter-DkLock
    try {
        # the snapshot content and the manifest update come from the same locked read
        $manifest = Get-DkManifestOrInit
        $snapObj = [ordered]@{ id = $id; ts = (Get-DkTimestamp); label = $Label; activeProfile = $manifest.activeProfile; changes = @($manifest.changes) }
        Write-DkJsonFileAtomic -Path (Join-Path (Get-DkPath Recovery) $relPath) -Object $snapObj
        $manifest.snapshots = @($manifest.snapshots) + @([ordered]@{ id = $id; ts = $snapObj.ts; label = $Label; path = $relPath })
        Save-DkManifest $manifest
    } finally { Exit-DkLock }
    return [ordered]@{ id = $id; label = $Label; path = $relPath; ts = $snapObj.ts }
}

function Get-DarkOSSnapshot {
    [CmdletBinding()] param()
    $manifest = Get-DkManifestOrInit
    return @($manifest.snapshots)
}

function Restore-DarkOSSnapshot {
    [CmdletBinding()] param([Parameter(Mandatory)][string]$Id, [switch]$ConfirmSecurity)
    $manifest = Get-DkManifestOrInit
    $meta = @($manifest.snapshots | Where-Object { $_.id -eq $Id }) | Select-Object -First 1
    if (-not $meta) { return [ordered]@{ ok = $false; error = "Snapshot nao encontrado: $Id" } }
    $snap = Read-DkJsonFile (Join-Path (Get-DkPath Recovery) $meta.path)
    if (-not $snap) { return [ordered]@{ ok = $false; error = 'Arquivo de snapshot ausente ou invalido.' } }
    $cat = Get-DkCatalogRaw
    # desired = what was in use in the snapshot
    $desiredApplied = @(Get-DkOnIds $snap)
    $nowApplied = @(Get-DkOnIds $manifest)
    $toApply = @($desiredApplied | Where-Object { $nowApplied -notcontains $_ })
    $toRevert = @($nowApplied | Where-Object { $desiredApplied -notcontains $_ })
    $results = New-Object System.Collections.ArrayList
    if ($toRevert.Count -gt 0) { Add-DkResults $results (Invoke-DarkOSChange -Id $toRevert -Action Revert -Source darkhub -ConfirmSecurity:$ConfirmSecurity) }
    if ($toApply.Count -gt 0) { Add-DkResults $results (Invoke-DarkOSChange -Id $toApply -Action Apply -Source darkhub -ConfirmSecurity:$ConfirmSecurity) }
    if ($snap.activeProfile) { Enter-DkLock; try { $manifest = Get-DkManifestOrInit; $manifest.activeProfile = [string]$snap.activeProfile; Save-DkManifest $manifest } finally { Exit-DkLock } }
    $flat = @($results.ToArray())
    return [ordered]@{ ok = (@($flat | Where-Object { -not $_.ok -and -not $_.skipped }).Count -eq 0); id = $Id; results = $flat }
}

function Get-DarkOSFailures {
    [CmdletBinding()] param()
    $manifest = Get-DkManifestOrInit
    $out = @()
    foreach ($c in @($manifest.changes)) {
        if ($c.status -eq 'failed' -or ($c.lastResult -and $c.lastResult.ok -eq $false)) {
            $out += [ordered]@{ id = $c.id; status = $c.status; error = $(if ($c.lastResult) { $c.lastResult.error } else { $null }); ts = $(if ($c.lastResult) { $c.lastResult.ts } else { $null }) }
        }
    }
    return @($out)
}

function Get-DarkOSRebootPending {
    [CmdletBinding()] param()
    $manifest = Get-DkManifestOrInit
    # what waited for a restart and is in effect now waits no more
    $waiting = @($manifest.changes | Where-Object { $_.status -eq 'pending-reboot' } | ForEach-Object { $_.id })
    if ($waiting.Count -gt 0) { $waiting = @(Get-DarkOSStatus -Id $waiting | Where-Object { $_.status -eq 'pending-reboot' } | ForEach-Object { $_.id }) }
    $pendingIds = @($waiting)
    return [ordered]@{ rebootPending = ([bool](Invoke-Dk 'RebootPending' @()) -or $pendingIds.Count -gt 0); pendingChanges = @($pendingIds) }
}

function Export-DarkOSDiagnostics {
    [CmdletBinding()] param([Parameter(Mandatory)][string]$Destination)
    $tmp = Join-Path $env:TEMP ('darkos-diag-' + ([guid]::NewGuid().ToString('N')))
    New-Item -ItemType Directory -Path $tmp -Force | Out-Null
    try {
        # manifest (strip nothing secret - manifest has no secrets by design), catalog, logs, status
        $man = Get-DkManifestOrInit
        Write-DkJsonFileAtomic -Path (Join-Path $tmp 'manifest.json') -Object $man
        try { Copy-Item -LiteralPath (Get-DkPath Catalog) -Destination (Join-Path $tmp 'catalog.json') -ErrorAction SilentlyContinue } catch { }
        try { Copy-Item -LiteralPath (Get-DkPath AppIndex) -Destination (Join-Path $tmp 'appindex.json') -ErrorAction SilentlyContinue } catch { }
        $logDir = Get-DkPath Logs
        if (Test-Path -LiteralPath $logDir) {
            $dl = Join-Path $tmp 'Logs'; New-Item -ItemType Directory -Path $dl -Force | Out-Null
            Get-ChildItem -LiteralPath $logDir -Filter *.log -ErrorAction SilentlyContinue | ForEach-Object { Copy-Item $_.FullName -Destination $dl -ErrorAction SilentlyContinue }
            Get-ChildItem -LiteralPath $logDir -Filter *.txt -ErrorAction SilentlyContinue | ForEach-Object { Copy-Item $_.FullName -Destination $dl -ErrorAction SilentlyContinue }
        }
        $status = Get-DarkOSStatus
        Write-DkJsonFileAtomic -Path (Join-Path $tmp 'status.json') -Object @($status)
        $envInfo = [ordered]@{ osBuild = [string](Invoke-Dk 'OsBuild'); ts = (Get-DkTimestamp); darkosVersion = $script:DK.Version; activeProfile = $man.activeProfile }
        Write-DkJsonFileAtomic -Path (Join-Path $tmp 'environment.json') -Object $envInfo
        if (Test-Path -LiteralPath $Destination) { Remove-Item -LiteralPath $Destination -Force -ErrorAction SilentlyContinue }
        if (-not $script:DK.DryRun) {
            Add-Type -AssemblyName System.IO.Compression.FileSystem
            [System.IO.Compression.ZipFile]::CreateFromDirectory($tmp, $Destination)
        } else {
            # dry-run: emit a placeholder file so callers can see the path
            Set-Content -LiteralPath $Destination -Value 'dryrun-diagnostics' -Encoding ASCII
        }
        return [ordered]@{ ok = $true; path = $Destination }
    } finally {
        try { Remove-Item -LiteralPath $tmp -Recurse -Force -ErrorAction SilentlyContinue } catch { }
    }
}

# Provisioning helper: initialize recovery repo + register manifest (idempotent).
function Initialize-DarkOSRecovery {
    [CmdletBinding()] param([string]$Profile = 'darkosDefault')
    foreach ($d in (Get-DkPath Recovery), (Get-DkPath Policy), (Get-DkPath AppPackages), (Get-DkPath Snapshots), (Get-DkPath Logs), (Get-DkPath Files)) {
        if (-not (Test-Path -LiteralPath $d)) { New-Item -ItemType Directory -Path $d -Force | Out-Null }
    }
    Enter-DkLock
    try {
        $manifest = Read-DkManifest
        if (-not $manifest) { $manifest = New-DkManifest }
        $manifest.osBuild = [string](Invoke-Dk 'OsBuild')
        Save-DkManifest $manifest
    } finally { Exit-DkLock }
    return [ordered]@{ ok = $true; root = (Get-DkPath Root); manifest = (Get-DkPath Manifest) }
}

# ---------------------------------------------------------------- hardware and updates
# The image is the same for every PC. This is what depends on the one it is running on. Only undoes DarkOS changes, and
# only while they are applied, so running it again changes nothing.
# What does not fit this PC, and why.
function Get-DkUnfit {
    param($Hw)
    $undo = @(); $why = @()
    # two dies, one of them resting during a game (3D cache, and all of the 9000 series): Windows only does that in Balanced
    if ([string]$Hw.cpu -match '\b(7900X3D|7950X3D|7945HX3D|9900X|9950X|9900X3D|9950X3D|9950X3D2|9850HX|9955HX|9955HX3D)\b') { $undo += 'power.ultimate.active'; $why += 'x3d' }
    if ($Hw.battery) { $undo += @('power.ultimate.active', 'perf.powerThrottling.off', 'power.hibernate.off'); $why += 'battery' }
    return @{ ids = @($undo | Select-Object -Unique); why = $why }
}

function Optimize-DarkOSHardware {
    [CmdletBinding()] param()
    $hw = Invoke-Dk 'Hardware' @()
    $unfit = Get-DkUnfit $hw
    $undo = $unfit.ids; $why = $unfit.why
    $manifest = Get-DkManifestOrInit
    $ids = @($undo | Select-Object -Unique | Where-Object { (Get-DkOnIds $manifest) -contains $_ })
    $results = @()
    # little memory or a modest processor: the look costs what the programs need. Who already chose in DarkHub keeps the choice.
    # part of the memory of a 6 GB PC goes to the graphics, so it reads as less
    $weak = ($hw.ram -gt 0 -and $hw.ram -le 6) -or ($hw.cores -gt 0 -and $hw.cores -le 2) -or ([string]$hw.cpu -match '\b(Celeron|Pentium|Atom|Athlon|Sempron|N95|N97|N100|N200)\b|\b(A4|A6|E1|E2)-')
    if ($weak) {
        $why += 'light'
        if (-not (Get-DkEntry $manifest 'ui.light')) { $results += @(Invoke-DarkOSChange -Id 'ui.light' -Action Apply -Source provisioning) }
    }
    if ($ids.Count -gt 0) {
        $results += @(Invoke-DarkOSChange -Id $ids -Action Revert -Source provisioning)
    }
    return [ordered]@{ ok = (@($results | Where-Object { -not $_.ok }).Count -eq 0); reason = @($why); results = @($results) }
}

# The look of DarkOS for who is logged on: theme, wallpaper and lock screen. Never locked by a policy.
function Set-DarkOSTheme {
    [CmdletBinding()] param()
    Invoke-Dk 'ThemeApply' @((Join-Path (Get-DkPath Root) 'Branding\DarkOS.theme'))
}

function Test-DkOlder {
    param([string]$A, [string]$B)
    try { return ([version]$A -lt [version]$B) } catch { return $false }
}

function Get-DkUpdatePlan {
    param([string]$Package)
    $u = Read-DkJsonFile (Join-Path $Package 'update.json')
    if (-not $u) { throw "Pacote de atualizacao ausente: $Package" }
    $manifest = Get-DkManifestOrInit
    $on = @(Get-DkOnIds $manifest)
    # what the person switched on one by one in DarkHub is a choice of theirs. A profile writes its name in activeProfile.
    $mine = {
        param($Id)
        $e = Get-DkEntry $manifest $Id
        if ($on -notcontains $Id) { return $false }
        return ([string]$manifest.activeProfile -ne 'none' -or -not $e.lastResult -or [string]$e.lastResult.source -ne 'darkhub')
    }
    return @{
        from  = [string]$manifest.darkosVersion
        to    = [string]$u.version
        newer = (Test-DkOlder ([string]$manifest.darkosVersion) ([string]$u.version))
        undo  = @(@($u.retire) | Where-Object { & $mine $_ })
        add   = @(@($u.add) | Where-Object { $e = Get-DkEntry $manifest $_; -not $e -or $e.status -ne 'applied' }) + @(@($u.reapply) | Where-Object { & $mine $_ })
        theme = @{ undo = @(@($u.theme.retire) | Where-Object { $on -contains $_ }); add = @($u.theme.add) }
    }
}

function Get-DarkOSUpdate {
    <# What the update package that comes with DarkHub would do on this DarkOS. Changes nothing. #>
    [CmdletBinding()] param([Parameter(Mandatory)][string]$Package)
    $p = Get-DkUpdatePlan $Package
    $dosvc = $false
    $s = Invoke-Dk 'RegGet' @('LocalMachine', 'SYSTEM\CurrentControlSet\Services\DoSvc', 'Start')
    if ($s) { $dosvc = ([int]$s.value -eq 4) }
    return [ordered]@{ available = $p.newer; from = $p.from; to = $p.to; undo = @($p.undo); add = @($p.add); windowsUpdate = $dosvc }
}

# The files of the old version are kept once, before the first copy over them.
function Copy-DkUpdateFile {
    param([string]$From, [string]$Rel, [string]$Keep)
    if (-not (Test-Path -LiteralPath $From)) { throw "Arquivo ausente no pacote: $From" }
    $to = Join-Path (Get-DkPath Root) $Rel
    $old = Join-Path $Keep $Rel
    foreach ($f in $to, $old) { $d = Split-Path -Parent $f; if (-not (Test-Path -LiteralPath $d)) { New-Item -ItemType Directory -Path $d -Force | Out-Null } }
    if ((Test-Path -LiteralPath $to) -and -not (Test-Path -LiteralPath $old)) { Copy-Item -LiteralPath $to -Destination $old }
    if (Test-Path -LiteralPath $to) { Set-ItemProperty -LiteralPath $to -Name IsReadOnly -Value $false }
    Copy-Item -LiteralPath $From -Destination $to -Force
}

function Update-DarkOS {
    <# Takes an installed DarkOS to the version of the package: a snapshot first, then the files, then the changes. #>
    [CmdletBinding()] param([Parameter(Mandatory)][string]$Package, [switch]$Theme)
    if ($script:DK.Mode -ne 'DarkOS') { throw 'Somente no DarkOS.' }
    if (-not (Invoke-Dk 'IsAdmin' @())) { throw 'Requer privilegios de administrador.' }
    $p = Get-DkUpdatePlan $Package
    if (-not $p.newer) { return [ordered]@{ ok = $true; from = $p.from; to = $p.to; noop = $true; results = @() } }
    $results = New-Object System.Collections.ArrayList
    Write-DkLog ("Atualizacao {0} -> {1}: desfazer {2}; aplicar {3}" -f $p.from, $p.to, ($p.undo -join ','), ($p.add -join ','))
    Write-DkProgress 3 'Ponto de retorno'
    # an update that stopped halfway goes on with the snapshot it already made
    $label = 'Antes do DarkOS ' + $p.to
    if (@(Get-DarkOSSnapshot | Where-Object { $_.label -eq $label }).Count -eq 0) { [void](New-DarkOSSnapshot -Label $label) }

    Write-DkProgress 6 'Arquivos'
    $here = Split-Path -Parent $Package
    $keep = Join-Path (Get-DkPath Files) ('DarkOS-' + $p.from)
    Copy-DkUpdateFile (Join-Path $here 'policy\catalog.json') 'Recovery\policy\catalog.json' $keep
    foreach ($f in 'DarkOS.Recovery.psm1', 'DarkOS.Cli.ps1') { Copy-DkUpdateFile (Join-Path $here $f) ('bin\' + $f) $keep }
    $dirs = @('Guides'); if ($Theme) { $dirs += 'Branding' }
    foreach ($d in $dirs) {
        foreach ($f in @(Get-ChildItem -LiteralPath (Join-Path $Package $d) -File -ErrorAction SilentlyContinue)) { Copy-DkUpdateFile $f.FullName ($d + '\' + $f.Name) $keep }
    }
    $script:DK.Catalog = $null; $script:DK.Shared = $null

    $undo = @($p.undo); $add = @($p.add)
    if ($Theme) { $undo += @($p.theme.undo); $add += @($p.theme.add) }
    try {
        $script:DK.ProgressRange = @(10, 70)
        if ($undo.Count -gt 0) { Add-DkResults $results (Invoke-DarkOSChange -Id $undo -Action Revert -Source provisioning) }
        $script:DK.ProgressRange = @(70, 80)
        if ($add.Count -gt 0) { Add-DkResults $results (Invoke-DarkOSChange -Id $add -Action Apply -Source provisioning -KeepChoices) }
        $script:DK.ProgressRange = @(80, 84)
        Add-DkResults $results (Optimize-DarkOSHardware).results
    } finally { $script:DK.ProgressRange = @(0, 100) }

    # switched off in the image itself, so the manifest has nothing to go back to: without DoSvc no Windows Update downloads,
    # not even a driver, and without EdgeUpdate no WebView2 does. The SCM refuses DoSvc; Start counts from the next restart on
    Write-DkProgress 84 'Windows Update'
    $svc = 'SYSTEM\CurrentControlSet\Services\'
    [void](Invoke-Dk 'WebViewUpdater' @())
    foreach ($s in @(@('DoSvc', 3), @('edgeupdate', 2), @('edgeupdatem', 3))) {
        $cur = Invoke-Dk 'RegGet' @('LocalMachine', ($svc + $s[0]), 'Start')
        if (-not $cur -or [int]$cur.value -ne 4) { continue }
        $err = $null
        try { Invoke-Dk 'RegSet' @('LocalMachine', ($svc + $s[0]), 'Start', 'DWord', $s[1]) } catch { $err = $_.Exception.Message }
        [void]$results.Add(@{ id = ('svc.' + $s[0]); ok = (-not $err); verified = (-not $err); rebootRequired = $true; error = $err })
    }

    if ($Theme) {
        Write-DkProgress 90 'Tema'
        try { Set-DarkOSTheme } catch { Write-DkLog ('tema: ' + $_.Exception.Message) 'WARN' }
    }
    Enter-DkLock
    try {
        $m = Get-DkManifestOrInit
        $m.darkosVersion = $p.to
        $m.osBuild = [string](Invoke-Dk 'OsBuild')
        Add-DkHistory $m ('update ' + $p.from + ' -> ' + $p.to) @($undo + $add) $true
        Save-DkManifest $m
    } finally { Exit-DkLock }
    try { Invoke-Dk 'RegSet' @('LocalMachine', 'SOFTWARE\DarkOS', 'Version', 'String', $p.to) } catch { Write-DkLog $_.Exception.Message 'WARN' }
    Write-DkProgress 100 'Pronto'
    $flat = @($results.ToArray())
    return [ordered]@{ ok = (@($flat | Where-Object { -not $_.ok }).Count -eq 0); from = $p.from; to = $p.to; rebootRequired = $true; results = $flat }
}

Export-ModuleMember -Function @(
    'Optimize-DarkOSHardware', 'Set-DarkOSTheme', 'Get-DarkOSUpdate', 'Update-DarkOS',
    'Set-DarkOSEnvironment', 'Initialize-DarkOSRecovery',
    'Get-DarkOSCatalog', 'Get-DarkOSManifest', 'Get-DarkOSStatus',
    'Invoke-DarkOSChange', 'Set-DarkOSProfile', 'Restore-DarkOSProfile',
    'Restore-DarkOSAppx', 'Get-DarkOSRemovedApps',
    'New-DarkOSSnapshot', 'Get-DarkOSSnapshot', 'Restore-DarkOSSnapshot',
    'Get-DarkOSFailures', 'Get-DarkOSRebootPending', 'Export-DarkOSDiagnostics'
)
