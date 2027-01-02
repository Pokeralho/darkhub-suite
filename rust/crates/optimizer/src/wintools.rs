//! Windows components, repairs and classic panels, plus the diagnosis of a Windows Update that does not download.
use crate::catalog::{PASSWORDLESS, Want, catalog};
use crate::engine::{Engine, Setting, Val};
use crate::win;
use dh_core::proc;
use serde_json::Value;
use std::collections::HashMap;
use std::net::IpAddr;
use std::time::Duration;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Feature {
    On,
    Off,
    /// This edition of Windows does not have it.
    Missing,
}

/// Reads all of them without administrator (the DISM commands would need it).
pub fn features() -> Result<HashMap<&'static str, Feature>, String> {
    let out = proc::ps("$ErrorActionPreference='Stop';Get-CimInstance Win32_OptionalFeature | ForEach-Object {$_.Name+'|'+$_.InstallState}", Duration::from_secs(120))?;
    let ssh = win::text(r"HKLM\SYSTEM\CurrentControlSet\Services\sshd", "ImagePath").is_some();
    Ok(states(&out, ssh))
}

fn states(out: &str, ssh: bool) -> HashMap<&'static str, Feature> {
    let all: HashMap<&str, &str> = out.lines().filter_map(|l| l.trim().split_once('|')).collect();
    catalog().features.iter().map(|(id, kind, names)| {
        let s = if kind == "capability" {
            if ssh { Feature::On } else { Feature::Off }
        } else {
            let got: Vec<&str> = names.iter().filter_map(|n| all.get(n.as_str()).copied()).collect();
            // 1 on, 2 off, 3 not there
            if got.contains(&"1") { Feature::On } else if got.contains(&"2") { Feature::Off } else { Feature::Missing }
        };
        (id.as_str(), s)
    }).collect()
}

/// Turns a component on or off. True when Windows only finishes after a restart.
pub fn set_feature(id: &str, on: bool) -> Result<bool, String> {
    let (_, kind, names) = catalog().features.iter().find(|f| f.0 == id).ok_or("unknown component")?;
    let list = names.iter().map(|n| proc::ps_quote(n)).collect::<Vec<_>>().join(",");
    let script = if kind == "capability" {
        let what = format!("Get-WindowsCapability -Online | Where-Object {{($_.Name -split '~')[0] -eq {list}}}");
        if on {
            format!("$c={what} | Select-Object -First 1;if(-not $c){{throw 'not available in this edition of Windows'}};if($c.State -ne 'Installed'){{Add-WindowsCapability -Online -Name $c.Name | Out-Null}};Set-Service sshd -StartupType Automatic;Start-Service sshd;if(({what}).State -ne 'Installed'){{throw 'Windows did not install it'}}")
        } else {
            format!("Stop-Service sshd -Force -ErrorAction SilentlyContinue;foreach($c in @({what} | Where-Object State -eq 'Installed')){{if((Remove-WindowsCapability -Online -Name $c.Name).RestartNeeded){{'DH|restart'}}}}")
        }
    } else {
        let (verb, good) = if on { ("Enable-WindowsOptionalFeature -All", "^Enable") } else { ("Disable-WindowsOptionalFeature", "^Disable") };
        format!("$any=$false;foreach($n in {list}){{$f=Get-WindowsOptionalFeature -Online -FeatureName $n -ErrorAction SilentlyContinue;if(-not $f){{continue}};$any=$true;if($f.State -notmatch '{good}'){{if(({verb} -Online -NoRestart -FeatureName $n).RestartNeeded){{'DH|restart'}}}};$s=(Get-WindowsOptionalFeature -Online -FeatureName $n).State;if($s -notmatch '{good}'){{throw \"$n is still $s\"}};if($s -match 'Pending'){{'DH|restart'}}}};if(-not $any){{throw 'not available in this edition of Windows'}}")
    };
    Ok(proc::ps(&format!("$ErrorActionPreference='Stop';{script}"), Duration::from_secs(1800))?.contains("DH|restart"))
}

pub fn open_panel(id: &str) -> Result<(), String> {
    let (_, exe, args) = catalog().panels.iter().find(|p| p.0 == id).ok_or("unknown panel")?;
    // in its own folder: a panel left open in the one of DarkHub would stop an update
    std::process::Command::new(win::system32(exe)).args(args).current_dir(win::system32("")).spawn().map(drop).map_err(|e| e.to_string())
}

/// `$w`: winget itself. The shortcut in the folder of the person, or one from PATH, must not run with the rights of DarkHub: any
/// program could have put another one there. Under Program Files only Windows writes.
const WINGET: &str = r#"$w=@(Get-AppxPackage Microsoft.DesktopAppInstaller|Where-Object InstallLocation|Sort-Object {[version]$_.Version}|ForEach-Object{Join-Path $_.InstallLocation 'winget.exe'}|Where-Object{$_.StartsWith("$env:ProgramFiles\WindowsApps\",'OrdinalIgnoreCase') -and (Test-Path -LiteralPath $_)})|Select-Object -Last 1"#;

/// Id, script, limit in seconds. A `DH|` line carries the result, and `<winget>` stands for the above.
const ACTIONS: [(&str, &str, u64); 6] = [
    // whatever fails, the services it stopped start again. Windows only hears that one is not off any more from `sc`: written
    // in the registry it is known after a restart, and then the answer says so (dosvc does not take it from `sc`). One that lets
    // nobody change it does not keep the others stopped. The signatures (catroot2) are in use now and then, and matter less
    ("resetWindowsUpdate", r#"try{foreach($s in 'wuauserv','bits','cryptsvc','msiserver','usosvc'){Stop-Service $s -Force -ErrorAction SilentlyContinue}
$olds=@()
foreach($d in "$env:SystemRoot\SoftwareDistribution","$env:SystemRoot\System32\catroot2"){
  $o="$d.dh-old"
  Remove-Item -Path "$o*" -Recurse -Force -ErrorAction SilentlyContinue
  if(Test-Path -LiteralPath $o){$o+=$PID}
  if(Test-Path -LiteralPath $d){for($n=0;;$n++){
    try{Rename-Item -LiteralPath $d -NewName (Split-Path $o -Leaf);$olds+=$o;break}catch{
      if($n -ge 19){if($d -like '*catroot2'){break};throw};Start-Sleep -Milliseconds 500}}}}
}finally{
$usual=@{wuauserv=3;bits=3;cryptsvc=2;dosvc=2;usosvc=2;trustedinstaller=3}
foreach($n in $usual.Keys){$k="HKLM:\SYSTEM\CurrentControlSet\Services\$n"
  if((Get-ItemProperty -LiteralPath $k -ErrorAction SilentlyContinue).Start -eq 4){
    $null=& "$env:SystemRoot\System32\sc.exe" config $n start= $(if($n -eq 'cryptsvc'){'auto'}elseif($usual[$n] -eq 2){'delayed-auto'}else{'demand'})
    if($LASTEXITCODE -ne 0){try{Set-ItemProperty -LiteralPath $k -Name Start -Value $usual[$n] -Type DWord -Force;'DH|restart'}catch{}}}}
foreach($s in 'cryptsvc','bits','wuauserv','usosvc'){Start-Service $s -ErrorAction SilentlyContinue}}
Start-Sleep 2
if((Get-Service wuauserv).Status -ne 'Running'){Start-Service wuauserv}
if((Get-Service wuauserv).Status -ne 'Running'){throw 'wuauserv did not start'}
foreach($o in $olds){Remove-Item -LiteralPath $o -Recurse -Force -ErrorAction SilentlyContinue}"#, 300),
    ("repairWinget", r"Add-AppxPackage -RegisterByFamilyName -MainPackage Microsoft.DesktopAppInstaller_8wekyb3d8bbwe
<winget>
if(-not $w){throw 'winget.exe is still missing'}
$v=& $w --version;if($LASTEXITCODE -ne 0){throw 'winget does not answer'};'DH|'+$v", 300),
    ("cleanupComponentStore", r"$d=$env:SystemDrive.TrimEnd(':');$b=(Get-PSDrive $d).Free
$o=& (Join-Path $env:SystemRoot 'System32\dism.exe') /Online /Cleanup-Image /StartComponentCleanup /NoRestart;if($LASTEXITCODE -notin 0,3010){throw ('DISM '+$LASTEXITCODE+': '+(@($o | Where-Object {$_}) | Select-Object -Last 1))}
'DH|'+[math]::Max(0,(Get-PSDrive $d).Free-$b)", 3600),
    ("removeEdge", r#"$app="${env:ProgramFiles(x86)}\Microsoft\Edge\Application"
$setup=@(Resolve-Path "$app\*\Installer\setup.exe" -ErrorAction SilentlyContinue)|Select-Object -Last 1
if(-not $setup){throw 'Microsoft Edge is not installed'}
$others=@('HKLM:','HKCU:'|ForEach-Object{Get-ChildItem "$_\SOFTWARE\Clients\StartMenuInternet" -ErrorAction SilentlyContinue}|Where-Object{$_.PSChildName -notmatch 'Edge|IEXPLORE'})
if(-not $others){throw 'no other browser'}
$stub="$env:SystemRoot\SystemApps\Microsoft.MicrosoftEdge_8wekyb3d8bbwe\MicrosoftEdge.exe";$made=-not (Test-Path -LiteralPath $stub)
if($made){New-Item -ItemType File -Path $stub -Force|Out-Null}
try{Start-Process $setup.Path -ArgumentList '--uninstall --system-level --force-uninstall' -Wait}
finally{if($made){Remove-Item -LiteralPath $stub -Force -ErrorAction SilentlyContinue}}
if(Test-Path -LiteralPath "$app\msedge.exe"){throw 'msedge.exe is still there'}"#, 600),
    ("installEdge", r#"<winget>
if(-not $w){throw 'winget not found'}
& $w install --id Microsoft.Edge -e --silent --scope machine --accept-package-agreements --accept-source-agreements|Out-Null
if(-not (Test-Path -LiteralPath "${env:ProgramFiles(x86)}\Microsoft\Edge\Application\msedge.exe")){throw 'msedge.exe did not appear'}"#, 900),
    ("decryptSystemDrive", r"$v=Get-BitLockerVolume -MountPoint $env:SystemDrive
if($v.VolumeStatus -ne 'FullyDecrypted'){Disable-BitLocker -MountPoint $env:SystemDrive|Out-Null;$v=Get-BitLockerVolume -MountPoint $env:SystemDrive}
if($v.VolumeStatus -notmatch 'Decrypt'){throw ('BitLocker: '+$v.VolumeStatus)};'DH|'+$v.VolumeStatus", 180),
];

/// For a reset that ended without its own end: over the time limit PowerShell is closed, and what it had stopped stays stopped.
/// `sc` only asks, and does not wait for a service that is stuck.
const UPDATE_AGAIN: &str = r#"foreach($s in 'cryptsvc','bits','wuauserv','usosvc'){$null=& "$env:SystemRoot\System32\sc.exe" start $s}"#;

/// Everyday repairs first, then what is harder to go back from.
pub const REPAIRS: [&str; 3] = ["resetWindowsUpdate", "repairWinget", "cleanupComponentStore"];
pub const ADVANCED: [&str; 4] = ["autologon", "removeEdge", "installEdge", "decryptSystemDrive"];
pub const AUTOLOGON: &str = "wintools:autologon";

/// What the action answered; empty when it has nothing to say.
pub fn run(e: &Engine, id: &str) -> Result<String, String> {
    if id == "autologon" {
        // Windows 11 hides the option of its own dialog while only Windows Hello may sign in
        if win::dword(PASSWORDLESS, "DevicePasswordLessBuildVersion").is_some_and(|v| v != 0) {
            let on = Setting::Reg { key: PASSWORDLESS.into(), name: "DevicePasswordLessBuildVersion".into() };
            e.apply_as(AUTOLOGON, vec![Want { on, to: Val::Reg { kind: 4, data: vec![0; 4] }, usual: None }])?;
        }
        return std::process::Command::new(win::system32("netplwiz.exe")).current_dir(win::system32("")).spawn().map(|_| String::new()).map_err(|e| e.to_string());
    }
    let (_, script, limit) = ACTIONS.iter().find(|a| a.0 == id).ok_or("unknown action")?;
    let script = script.replace("<winget>", WINGET);
    let out = proc::ps(&format!("$ErrorActionPreference='Stop';$ProgressPreference='SilentlyContinue'\n{script}"), Duration::from_secs(*limit)).inspect_err(|_| match id {
        "repairWinget" => _ = dh_core::sys::open_address("ms-windows-store://pdp/?productid=9NBLGGH4NNS1"),
        "resetWindowsUpdate" => _ = proc::ps(UPDATE_AGAIN, Duration::from_secs(60)),
        _ => {}
    })?;
    Ok(out.lines().filter_map(|l| l.trim().strip_prefix("DH|")).next_back().unwrap_or_default().into())
}

// ---- Windows Update

#[derive(Debug, PartialEq, Clone)]
pub struct Finding {
    pub id: &'static str,
    pub bad: bool,
    pub data: Vec<(&'static str, String)>,
}

/// Is the address inside a firewall range ("1.2.3.4", "1.2.3.0/24", "1.2.3.0/255.255.255.0", "1.2.3.4-1.2.3.9")?
fn in_range(ip: &str, range: &str) -> bool {
    let v4 = |s: &str| s.trim().parse::<std::net::Ipv4Addr>().ok().map(u32::from);
    let Some(x) = v4(ip) else { return false };
    if let Some((a, b)) = range.split_once('-') {
        return v4(a).zip(v4(b)).is_some_and(|(a, b)| (a..=b).contains(&x));
    }
    let (base, mask) = range.split_once('/').unwrap_or((range, "32"));
    let Some(m) = v4(mask).or_else(|| mask.trim().parse::<u32>().ok().filter(|n| *n <= 32).map(|n| u32::MAX.checked_shl(32 - n).unwrap_or(0))) else { return false };
    v4(base).is_some_and(|b| x & m == b & m)
}

/// Problems in the answer of the script, the most likely cause first.
pub fn findings(raw: &Value) -> Vec<Finding> {
    const NEEDED: [&str; 3] = ["wuauserv", "bits", "cryptsvc"];
    let mut out = vec![];
    let mut add = |id, bad, data: Vec<(&'static str, String)>| out.push(Finding { id, bad, data });
    // PowerShell writes a list of one as the item itself
    let list = |v: &Value| -> Vec<Value> { match v { Value::Array(a) => a.clone(), Value::Null => vec![], v => vec![v.clone()] } };
    let texts = |v: &Value| -> Vec<String> { list(v).iter().map(|x| x.as_str().map_or(x.to_string(), String::from)).collect() };
    let svc = &raw["services"];
    let off: Vec<_> = NEEDED.iter().chain(&["dosvc", "usosvc", "trustedinstaller"]).filter(|n| svc[**n]["exists"] == true && svc[**n]["start"] == 4).copied().collect();
    if !off.is_empty() {
        add("servicesDisabled", true, vec![("services", off.join(", "))]);
    }
    let gone: Vec<_> = NEEDED.into_iter().filter(|n| svc[*n]["exists"] == false).collect();
    if !gone.is_empty() {
        add("servicesMissing", true, vec![("services", gone.join(", "))]);
    }
    let pol = &raw["policies"];
    if pol["disableAccess"] == 1 {
        add("policyAccess", true, vec![]);
    }
    if pol["noInternet"] == 1 {
        add("policyInternet", true, vec![]);
    }
    if pol["wsus"] == true {
        add("wsus", false, vec![("server", pol["wsusServer"].as_str().unwrap_or_default().into())]);
    }
    let hosts = texts(&raw["hosts"]);
    if !hosts.is_empty() {
        add("hosts", true, vec![("lines", hosts[..hosts.len().min(5)].join(" | "))]);
    }
    let net = list(&raw["net"]);
    let name = |n: &Value| n["host"].as_str().unwrap_or_default().to_string();
    let blocked = |n: &Value| n["dns"] == true && texts(&n["ips"]).iter().any(|i| i.parse::<IpAddr>().is_ok_and(|i| i.is_unspecified() || i.is_loopback()));
    let sink: Vec<_> = net.iter().filter(|n| blocked(n)).map(name).collect();
    let no_dns: Vec<_> = net.iter().filter(|n| n["dns"] != true).map(name).collect();
    let no_tcp: Vec<_> = net.iter().filter(|n| n["dns"] == true && !blocked(n) && n["tcp"] != true).map(|n| format!("{}:{}", name(n), n["port"])).collect();
    if !sink.is_empty() {
        add("dnsBlocked", true, vec![("hosts", sink.join(", "))]);
    }
    if !net.is_empty() && no_dns.len() == net.len() {
        add("noDns", true, vec![]);
    } else if !no_dns.is_empty() {
        add("dnsPartial", true, vec![("hosts", no_dns.join(", "))]);
    }
    if !no_tcp.is_empty() {
        add("blockedPorts", true, vec![("targets", no_tcp.join(", "))]);
    }
    if let Some(p) = raw["proxy"].as_str().filter(|p| !p.is_empty()) {
        add("proxy", false, vec![("proxy", p.into())]);
    }
    if let Some(m) = raw["clockSkewMin"].as_i64().filter(|m| m.abs() >= 5) {
        add("clock", true, vec![("minutes", m.to_string())]);
    }
    if let Some(g) = raw["freeGb"].as_f64().filter(|g| *g < 8.0) {
        add("space", g < 3.0, vec![("gb", g.to_string())]);
    }
    let fw = texts(&raw["firewallBlocks"]);
    if !fw.is_empty() {
        add("firewall", false, vec![("rules", fw[..fw.len().min(5)].join(", "))]);
    }
    if raw["cache"].is_object() && (raw["cache"]["softwareDistribution"] != true || raw["cache"]["catroot2"] != true) {
        add("cache", false, vec![]);
    }
    // DarkHub's own IP block list catching a Microsoft server: the one cause that can be named exactly
    let ours = texts(&raw["darkhubBlocklist"]);
    let caught: Vec<_> = net.iter().filter(|n| texts(&n["ips"]).iter().any(|i| ours.iter().any(|r| in_range(i, r)))).map(name).collect();
    if !caught.is_empty() {
        out.insert(0, Finding { id: "darkhubBlocklist", bad: true, data: vec![("hosts", caught.join(", "))] });
    }
    out
}

/// Read-only, no administrator.
pub fn diagnose_update() -> Result<Vec<Finding>, String> {
    let out = proc::ps(include_str!("../../../../electron/services/optimizer/wu-diagnose.ps1"), Duration::from_secs(120))?;
    let raw: Value = serde_json::from_str(out.trim().lines().next_back().unwrap_or_default()).map_err(|e| e.to_string())?;
    Ok(findings(&raw))
}

#[cfg(test)]
mod tests {
    use super::*;
    use dh_core::i18n::{I18n, Lang};
    use serde_json::json;

    #[test]
    fn component_states() {
        let s = states("Microsoft-Hyper-V-All|2\r\nDirectPlay|1\r\nMediaPlayback|2\r\nNetFx3|3\r\n", true);
        assert_eq!((s["hyperv"], s["legacymedia"], s["netfx3"], s["wsl"], s["openssh"]), (Feature::Off, Feature::On, Feature::Missing, Feature::Missing, Feature::On));
        assert_eq!(s.len(), 8);
    }

    #[test]
    fn firewall_ranges() {
        for (ip, r, yes) in [("1.2.3.4", "1.2.3.4", true), ("1.2.3.9", "1.2.3.0/24", true), ("1.2.4.9", "1.2.3.0/255.255.255.0", false), ("1.2.3.5", "1.2.3.4-1.2.3.9", true), ("9.9.9.9", "0.0.0.0/0", true), ("1.2.3.4", "x/99", false), ("::1", "1.2.3.4", false)] {
            assert_eq!(in_range(ip, r), yes, "{ip} {r}");
        }
    }

    #[test]
    fn update_findings_have_texts() {
        let ok = json!({"services": {"wuauserv": {"exists": true, "start": 3}, "bits": {"exists": true, "start": 3}, "cryptsvc": {"exists": true, "start": 2}}, "policies": {"disableAccess": 0, "wsus": false}, "hosts": [], "net": [{"host": "a", "port": 443, "dns": true, "ips": "13.1.1.1", "tcp": true}], "proxy": "", "freeGb": 100.5, "cache": {"softwareDistribution": true, "catroot2": true}});
        assert_eq!(findings(&ok), []);
        let bad = json!({"services": {"wuauserv": {"exists": true, "start": 4}, "bits": {"exists": false}}, "policies": {"disableAccess": 1, "noInternet": 1, "wsus": true, "wsusServer": "http://x"}, "hosts": "0.0.0.0 update.microsoft.com",
            "net": [{"host": "a", "port": 443, "dns": true, "ips": ["0.0.0.0"], "tcp": false}, {"host": "b", "port": 80, "dns": false}, {"host": "c", "port": 80, "dns": true, "ips": ["5.5.5.5"], "tcp": false}],
            "proxy": "p:1", "clockSkewMin": -9, "freeGb": 2.5, "firewallBlocks": ["r"], "darkhubBlocklist": ["5.5.5.0/24"], "cache": {"softwareDistribution": false, "catroot2": true}});
        let f = findings(&bad);
        assert_eq!(f.iter().map(|f| f.id).collect::<Vec<_>>(), ["darkhubBlocklist", "servicesDisabled", "servicesMissing", "policyAccess", "policyInternet", "wsus", "hosts", "dnsBlocked", "dnsPartial", "blockedPorts", "proxy", "clock", "space", "firewall", "cache"]);
        let t = I18n::new(Lang::Pt);
        for x in &f {
            for k in [format!("wudiag.{}", x.id), format!("wudiag.{}.fix", x.id)] {
                assert_ne!(t.t(&k), k);
            }
        }
        for id in REPAIRS.iter().chain(&ADVANCED) {
            let k = format!("wintools.action.{id}");
            assert_ne!(t.t(&k), k);
            assert!(*id == "autologon" || ACTIONS.iter().any(|a| a.0 == *id));
        }
        assert!(ACTIONS.iter().all(|a| !a.1.contains("winget.exe'") && !a.1.contains("Get-Command")), "winget only by its real place");
        assert!(catalog().panels.iter().all(|p| t.t(&format!("wintools.panel.{}", p.0)) != format!("wintools.panel.{}", p.0) && (win::system32(&p.1).is_file() || p.1 == "rstrui.exe" && win::server())), "a server has no System Restore");
    }

    /// A folder in use must not leave the PC without Windows Update. Every command that would touch Windows is a fake one.
    #[test]
    fn a_failed_reset_starts_the_services_again() {
        let script = ACTIONS[0].1;
        let fake = r"$ErrorActionPreference='Stop';$env:SystemRoot='X:\none'
function Stop-Service{'stop '+$args[0]};function Start-Service{'start '+$args[0]};function Test-Path{$args[-1] -notlike '*.dh-old'}
function Remove-Item{};function Set-ItemProperty{};function Get-ItemProperty{@{Start=3}};function Start-Sleep{};function Get-Service{@{Status='Running'}}
function Rename-Item{throw 'in use'}
";
        for word in script.split(|c: char| !c.is_ascii_alphanumeric() && c != '-').filter(|w| w.contains('-') && w.starts_with(|c: char| c.is_ascii_uppercase())) {
            assert!(word == "Split-Path" || fake.contains(&format!("function {word}{{")), "{word} would be real");
        }
        let out = proc::ps(&format!("{fake}try{{{script}}}catch{{'failed '+$_.Exception.Message}}"), Duration::from_secs(60)).unwrap();
        let l: Vec<&str> = out.lines().map(str::trim).collect();
        for s in ["wuauserv", "bits", "cryptsvc", "usosvc"] {
            let at = |what: &str| l.iter().position(|x| *x == format!("{what} {s}"));
            assert!(at("stop").is_some() && at("start") > at("stop"), "{s}: {out}");
        }
        assert_eq!(l.last(), Some(&"failed in use"), "and it says what happened");
    }

    /// Services that somebody turned off, of which one lets nobody change it: Windows hears of the others at once, and all start.
    #[test]
    fn a_reset_turns_the_services_on_for_windows_and_not_only_in_the_registry() {
        let sc = r#"& "$env:SystemRoot\System32\sc.exe""#;
        assert!(ACTIONS[0].1.contains(sc));
        let fake = r"$ErrorActionPreference='Stop';$env:SystemRoot='X:\none'
function Stop-Service{};function Start-Service{'start '+$args[0]};function Test-Path{$true};function Rename-Item{}
function Remove-Item{'remove '+$args[1]};function Get-ItemProperty{@{Start=4}};function Start-Sleep{};function Get-Service{@{Status='Running'}}
function Set-ItemProperty{Write-Host ('registry '+$args[1]);if($args[1] -like '*trustedinstaller'){throw 'denied'}}
function FakeSc{Write-Host ('sc '+($args -join ' '));$global:LASTEXITCODE=if($args[1] -in 'trustedinstaller','dosvc'){5}else{0}}
";
        let out = proc::ps(&format!("{fake}try{{{}}}catch{{'failed '+$_.Exception.Message}}", ACTIONS[0].1.replace(sc, "FakeSc")), Duration::from_secs(60)).unwrap();
        let l: Vec<&str> = out.lines().map(str::trim).collect();
        for (s, how) in [("wuauserv", "demand"), ("bits", "demand"), ("cryptsvc", "auto"), ("dosvc", "delayed-auto"), ("usosvc", "delayed-auto"), ("trustedinstaller", "demand")] {
            assert!(l.contains(&&*format!("sc config {s} start= {how}")), "{out}");
        }
        let mut written: Vec<_> = l.iter().filter_map(|x| x.strip_prefix(r"registry HKLM:\SYSTEM\CurrentControlSet\Services\")).collect();
        written.sort_unstable();
        assert_eq!(written, ["dosvc", "trustedinstaller"], "only the ones that Windows refused: {out}");
        assert_eq!(l.iter().filter(|x| **x == "DH|restart").count(), 1, "dosvc is on after a restart, and the person is told: {out}");
        for s in ["wuauserv", "bits", "cryptsvc", "usosvc"] {
            assert!(l.contains(&&*format!("start {s}")), "{out}");
        }
        assert!(!l.iter().any(|x| x.starts_with("failed")), "{out}");
        assert!(l.contains(&r"remove X:\none\SoftwareDistribution.dh-old*"), "also the ones of a reset that found the first name taken: {out}");
    }
    #[test]
    fn a_reset_over_its_time_leaves_the_end_to_somebody_else() {
        let f = std::env::temp_dir().join(format!("dh-reset-{}", std::process::id()));
        let script = format!("try{{Start-Sleep 60}}finally{{[IO.File]::WriteAllText({},'x')}}", proc::ps_quote(&f.display().to_string()));
        assert!(proc::ps(&script, Duration::from_secs(4)).is_err() && !f.exists(), "PowerShell is closed before its finally");
        let sc = r#"& "$env:SystemRoot\System32\sc.exe""#;
        assert!(UPDATE_AGAIN.contains(sc));
        let out = proc::ps(&format!("function FakeSc{{Write-Host ('sc '+($args -join ' '))}};{}", UPDATE_AGAIN.replace(sc, "FakeSc")), Duration::from_secs(60)).unwrap();
        assert_eq!(out.lines().map(str::trim).collect::<Vec<_>>(), ["sc start cryptsvc", "sc start bits", "sc start wuauserv", "sc start usosvc"]);
    }

    /// Reads this PC (nothing is changed).
    #[test]
    fn reads_components_for_real() {
        let f = features().unwrap();
        println!("{f:?}");
        assert!(f.values().any(|s| *s != Feature::Missing));
        let w = proc::ps(&format!("$ErrorActionPreference='Stop';{WINGET};$w"), Duration::from_secs(60)).unwrap();
        println!("{w}");
        assert!(w.is_empty() || w.to_lowercase().contains(r"\windowsapps\microsoft.desktopappinstaller_") && w.ends_with("winget.exe") && !w.to_lowercase().contains("appdata"), "{w}");
        println!("{:?}", diagnose_update().unwrap());
    }
}
