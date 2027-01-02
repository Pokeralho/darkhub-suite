    $b['RegSet'] = {
        param($Hive, $Path, $Name, $Type, $Value)
        $drive = if ($Hive -eq 'CurrentUser') { 'HKCU' } else { 'HKLM' }
        $full = "$drive`:\$Path"
        if (-not (Test-Path -LiteralPath $full)) { New-Item -Path $full -Force | Out-Null }
        if ($Type -eq 'DWord') { $Value = ConvertTo-DkSignedDword $Value }
        New-ItemProperty -LiteralPath $full -Name $Name -PropertyType $Type -Value $Value -Force | Out-Null
    }
    $b['RegRemove'] = {
        param($Hive, $Path, $Name)
        $drive = if ($Hive -eq 'CurrentUser') { 'HKCU' } else { 'HKLM' }
        $full = "$drive`:\$Path"
        if (Test-Path -LiteralPath $full) { Remove-ItemProperty -LiteralPath $full -Name $Name -ErrorAction SilentlyContinue }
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
        Set-Service -Name $Name -StartupType $map[$StartType] -ErrorAction Stop
        if ($StartType -eq 'AutomaticDelayed') {
            New-ItemProperty "HKLM:\SYSTEM\CurrentControlSet\Services\$Name" -Name DelayedAutostart -PropertyType DWord -Value 1 -Force | Out-Null
        } elseif ($StartType -eq 'Automatic') {
            New-ItemProperty "HKLM:\SYSTEM\CurrentControlSet\Services\$Name" -Name DelayedAutostart -PropertyType DWord -Value 0 -Force | Out-Null
        }
    }
    $b['TaskGet'] = {
        param($Path, $Name)
        $t = Get-ScheduledTask -TaskPath $Path -TaskName $Name -ErrorAction SilentlyContinue
        if (-not $t) { return @{ state = 'Missing'; exists = $false } }
        return @{ state = [string]$t.State; exists = $true }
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
        foreach ($p in (Get-AppxPackage -AllUsers -Name $NameLike -ErrorAction SilentlyContinue)) {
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