//! Real round trips, only in the test VM: what Windows' own tools say before, after and once undone.
//! `DH_STEP` picks a part of a test, or items by parts of their names.
use crate::{Live, clam, darkos, darkos_page, feeds, hardening, hosts, maintenance, power, pstools, quarantine, realtime, restore, security, winget};
use dh_core::{proc, settings, sys};
use serde_json::json;
use std::sync::atomic::AtomicBool;
use std::time::{Duration, Instant};

fn ps(s: &str) -> String {
    proc::ps(s, Duration::from_secs(300)).unwrap_or_else(|e| format!("ERROR {e}")).trim().to_string()
}
fn step() -> String {
    std::env::var("DH_STEP").unwrap_or_default()
}
fn picked(id: &str) -> bool {
    step().is_empty() || step().split(',').any(|p| id.contains(p))
}
fn live() -> Live {
    Live { ctx: eframe::egui::Context::default(), text: Default::default(), stop: Default::default() }
}

#[test]
#[ignore = "changes Windows: only in the test VM"]
fn vm_hosts() {
    sys::only_in_vm();
    let before = std::fs::read(hosts::path()).unwrap_or_default();
    println!("lists {:?}", feeds::update_enabled(Some("hosts")));
    let t = Instant::now();
    println!("names {:?} in {:?}", feeds::apply_hosts(), t.elapsed());
    let text = hosts::read().unwrap().text;
    let name = hosts::entries(&text).last().unwrap().1[0].to_string();
    println!("{name} -> {} ; microsoft.com -> {}", ps(&format!("(Resolve-DnsName {name} -EA 0 | select -First 1).IPAddress")), ps("(Resolve-DnsName microsoft.com -Type A | select -First 1).IPAddress"));
    hosts::change(|h| hosts::block_trackers(&h.text, &["ads.example".into()])).unwrap();
    assert!(hosts::tracking(&hosts::read().unwrap()));
    hosts::change(|h| hosts::strip(&h.text, hosts::TRACK)).unwrap();
    feeds::remove_hosts().unwrap();
    assert!(std::fs::read(hosts::path()).unwrap_or_default() == before, "the hosts file is not byte for byte the same");
    println!("defender on hosts: {}", ps("(Get-MpThreatDetection | ? {$_.Resources -match 'hosts'} | measure).Count"));
}

#[test]
#[ignore = "changes Windows: only in the test VM"]
fn vm_firewall_and_dns() {
    sys::only_in_vm();
    let rules = || ps("(Get-NetFirewallRule | measure).Count");
    let a = rules();
    println!("lists {:?}", feeds::update_enabled(Some("ip")));
    let t = Instant::now();
    println!("addresses {:?} in {:?}; rules {a} -> {}; status {:?}", feeds::apply_firewall(), t.elapsed(), rules(), feeds::firewall());
    println!("{}", ps("Get-NetFirewallRule | ? DisplayName -like '*DarkHub*' | select -First 3 | % {$_.DisplayName+' '+$_.Direction+' '+$_.Action+' '+$_.Enabled+' '+@(($_|Get-NetFirewallAddressFilter).RemoteAddress).Count}"));
    feeds::remove_firewall().unwrap();
    assert_eq!(rules(), a);
    let dns = || ps("Get-DnsClientServerAddress | % {$_.InterfaceAlias+$_.AddressFamily+'='+($_.ServerAddresses -join ',')}; gci HKLM:/SYSTEM/CurrentControlSet/Services/Tcpip/Parameters/Interfaces,HKLM:/SYSTEM/CurrentControlSet/Services/Tcpip6/Parameters/Interfaces | % {'['+$_.GetValue('NameServer')+']'}");
    let a = dns();
    println!("dns {:?} -> {}", security::dns_use(Some(["9.9.9.9", "149.112.112.112"])), dns());
    println!("again {:?}", security::dns_use(Some(["1.1.1.2", "1.0.0.2"])));
    println!("back {:?}", security::dns_use(None));
    assert_eq!(dns(), a);
}

/// Each protection by itself, with the keys it touches before and after.
#[test]
#[ignore = "changes Windows: only in the test VM"]
fn vm_hardening() {
    sys::only_in_vm();
    let look = || ps(r"$p=Get-MpPreference; 'asr '+(@($p.AttackSurfaceReductionRules_Ids) -join ',')+' '+(@($p.AttackSurfaceReductionRules_Actions) -join ',')+' pua '+$p.PUAProtection+' cfa '+$p.EnableControlledFolderAccess+' smb '+(Get-SmbServerConfiguration).EnableSMB1Protocol
foreach($k in 'SOFTWARE\Policies\Microsoft\Windows\System','SOFTWARE\Policies\Microsoft\Edge','SOFTWARE\Policies\Microsoft\Windows\PowerShell','SOFTWARE\Policies\Microsoft\Windows NT\DNSClient','SYSTEM\CurrentControlSet\Services\NetBT\Parameters\Interfaces'){ if(Test-Path ('HKLM:\'+$k)){ reg query ('HKLM\'+$k) /s }else{ 'none '+$k } }
(gp 'HKLM:\SYSTEM\CurrentControlSet\Control\Terminal Server').fDenyTSConnections");
    for i in hardening::ITEMS.iter().filter(|i| picked(i.id)) {
        let a = look();
        for block in [false, true] {
            if block && i.id != "asr" { continue }
            println!("{} {:?}", i.id, hardening::apply(i.id, block).map(|s| (s.on[i.id], s.asr)));
        }
        let b = look();
        println!("   changed: {:?}", b.lines().filter(|l| !a.contains(l.trim())).take(6).collect::<Vec<_>>());
        if let Err(e) = hardening::restore(i.id) { println!("   restore: {e}") }
        let c = look();
        if c != a { println!("NOT BACK {}: {:?} instead of {:?}", i.id, c.lines().filter(|l| !a.lines().any(|x| x == *l)).collect::<Vec<_>>(), a.lines().filter(|l| !c.lines().any(|x| x == *l)).collect::<Vec<_>>()) }
    }
}

/// A watched folder, a file on the user's own list, and with `DH_STEP=clam` the harmless EICAR file for ClamAV.
#[test]
#[ignore = "changes Windows: only in the test VM"]
fn vm_realtime() {
    sys::only_in_vm();
    let d = std::path::PathBuf::from(r"C:\dh\watched");
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    let e = &*realtime::ENGINE;
    let with_clam = step() == "clam";
    let body: Vec<u8> = if with_clam {
        // written apart, so that this program is not taken for the test file
        [r"X5O!P%@AP[4\PZX54(P^)7CC)7}$EICAR-", "STANDARD-ANTIVIRUS-TEST-FILE!$H+H*"].concat().into()
    } else {
        b"darkhub test sample".into()
    };
    if with_clam {
        let stop = AtomicBool::new(false);
        if !clam::installed() { println!("install {:?}", clam::install(&stop, &mut |l| println!("  {l}"))) }
        if clam::database().is_none() { println!("database {:?}", clam::update(&stop, |l| println!("  {l}"))) }
    } else {
        std::fs::write(d.join("a.txt"), &body).unwrap();
        let h = dh_core::web::sha256_file(&d.join("a.txt")).unwrap();
        let mut r = feeds::rules();
        r.file_hashes = serde_json::from_value(json!([{ "sha256": h, "name": "DarkHub.Test" }])).unwrap();
        settings::save("security-rules", &r).unwrap();
    }
    e.start(&eframe::egui::Context::default());
    e.set(|c| { c.protection.enabled = true; c.protection.clamav = with_clam; c.protection.auto_quarantine = true; c.protection.folders = vec![d.display().to_string()] });
    std::thread::sleep(Duration::from_secs(2));
    let f = d.join("bad.exe");
    std::fs::write(&f, &body).unwrap();
    std::fs::write(d.join("good.exe"), "nothing").unwrap();
    let t = Instant::now();
    while f.exists() && t.elapsed() < Duration::from_secs(90) { std::thread::sleep(Duration::from_millis(300)) }
    std::thread::sleep(Duration::from_secs(1));
    println!("gone after {:?}; events {:?}; problem {:?}", t.elapsed(), e.log.lock().unwrap().iter().map(|x| (x.kind.clone(), x.vars.clone())).collect::<Vec<_>>(), e.problem.lock().unwrap());
    e.set(|c| c.protection.enabled = false);
    assert!(d.join("good.exe").exists());
    let l = quarantine::all();
    let it = l.iter().find(|i| i.original_path.ends_with("bad.exe")).expect("not in quarantine");
    println!("back {:?}, same {}", quarantine::restore(it, None), std::fs::read(&f).is_ok_and(|b| b == body));
    let _ = std::fs::remove_dir_all(&d);
}

/// Programs that take all of the processor and most of the memory, started by nobody that is still there.
#[test]
#[ignore = "changes Windows: only in the test VM"]
fn vm_optimizer() {
    use crate::{memory, pulse};
    sys::only_in_vm();
    let busy = std::path::Path::new(r"C:\dh\dh-busy.exe");
    // left by a run that failed
    let _ = std::process::Command::new("taskkill").args(["/f", "/im", "dh-busy.exe"]).output();
    std::thread::sleep(Duration::from_secs(1));
    std::fs::copy(r"C:\Windows\System32\WindowsPowerShell\v1.0\powershell.exe", busy).unwrap();
    // the agent of the machine is a scheduled task: what it opens comes with low priority already
    let open = |script: &str| {
        std::process::Command::new("cmd").args(["/c", "start", "/b", "/normal", busy.to_str().unwrap(), "-NoProfile", "-Command", script]).status().unwrap();
    };
    let close = || drop(std::process::Command::new("taskkill").args(["/f", "/im", "dh-busy.exe"]).output());
    let mine = || pulse::look(&mut vec![]).unwrap().procs.into_iter().filter(|p| p.name == "dh-busy.exe").collect::<Vec<_>>();
    let e = &*realtime::ENGINE;
    let said = |kind: &str| e.log.lock().unwrap().iter().filter(|x| x.kind == kind && x.at > crate::now() - 300_000).map(|x| format!("{:?}", x.vars)).collect::<Vec<_>>();
    let wait = |what: &str, secs: u64, ok: &dyn Fn() -> bool| {
        let t = Instant::now();
        while !ok() && t.elapsed() < Duration::from_secs(secs) { std::thread::sleep(Duration::from_millis(500)) }
        println!("{what}: {} after {:?}", ok(), t.elapsed());
        assert!(ok(), "{what}");
    };
    println!("{:?} {:?} {:?} {:?}", memory::available(), memory::lists(), memory::promised(), memory::front());
    assert!(memory::lists().is_some(), "an administrator may read the lists");
    e.start(&eframe::egui::Context::default());
    e.set(|c| { c.optimizer = Default::default(); c.optimizer.enabled = true; c.optimizer.memory_threshold_pct = 40 });
    let class = |p: &pulse::Seen| ps(&format!("(Get-Process -Id {}).PriorityClass", p.pid));
    // the processor
    (0..std::thread::available_parallelism().unwrap().get()).for_each(|_| open("while(1){}"));
    for _ in 0..5 {
        e.follow();
        std::thread::sleep(Duration::from_secs(4));
        let l = e.live.lock().unwrap().as_ref().map(|l| (l.cpu, l.held, l.playing, l.heavy.iter().map(|h| format!("{} {:?}", h.name, h.state)).collect::<Vec<_>>()));
        println!("{:?} {:?} {:?}", mine().iter().map(|p| (p.pid, p.parent, p.time)).collect::<Vec<_>>(), memory::front(), l);
    }
    wait("held", 60, &|| !said("hog").is_empty());
    println!("{:?} {:?}", said("hog"), mine().iter().map(class).collect::<Vec<_>>());
    let l = mine();
    std::process::Command::new("taskkill").args(["/f", "/pid", &l[0].pid.to_string()]).output().unwrap();
    l[1..].iter().for_each(|p| drop(ps(&format!("(Get-Process -Id {}).ProcessorAffinity = 1", p.pid)))); // room for all
    e.follow();
    // others may still be held by the rules that come with DarkHub, like OneDrive
    wait("let go when it eases", 90, &|| { e.follow(); e.live.lock().unwrap().as_ref().is_some_and(|l| l.heavy.iter().any(|h| h.name == "dh-busy.exe") && !l.heavy.iter().any(|h| h.name == "dh-busy.exe" && h.state == pulse::State::Held)) });
    println!("{:?}", mine().iter().map(class).collect::<Vec<_>>());
    close();
    // the memory
    let (free, all) = memory::available().unwrap();
    let each = ((free.saturating_sub(all * 3 / 10) >> 20) / 2).max(300); // smaller ones are not touched
    (0..2).for_each(|_| open(&format!("$a = New-Object byte[] {each}MB; for ($i = 0; $i -lt $a.Length; $i += 4096) {{ $a[$i] = 1 }}; Start-Sleep 900")));
    wait("freed", 240, &|| !said("trim").is_empty());
    println!("{:?} {:?} -> {:?}", said("trim"), free, memory::available());
    close();
    println!("cache {:?} -> {:?} {:?}", memory::lists(), memory::empty_cache(u64::MAX), memory::lists());
    // a program with a rule, and all of it back at the end
    e.set(|c| c.optimizer.rules = vec![realtime::Rule { name: "dh-busy.exe".into(), action: "lower".into() }]);
    open("Start-Sleep 900");
    wait("by a rule", 20, &|| !said("lowered").is_empty());
    println!("{:?}", mine().iter().map(class).collect::<Vec<_>>());
    e.end();
    println!("{:?}", mine().iter().map(class).collect::<Vec<_>>());
    assert!(mine().iter().all(|p| format!("{:?}", class(p)).contains("Normal") && !format!("{:?}", class(p)).contains("Below")));
    close();
    e.set(|c| c.optimizer = Default::default());
}

#[test]
#[ignore = "changes Windows: only in the test VM"]
fn vm_maintenance_and_power() {
    sys::only_in_vm();
    for id in ["cleanTemp", "securityLists", "clamav", "wingetUpdates"].into_iter().filter(|i| picked(i)) {
        let t = Instant::now();
        println!("{id} {:?} {:?}", maintenance::work(id, &Default::default()), t.elapsed());
    }
    let look = || ps("powercfg /list");
    let a = look();
    for g in [power::ULTIMATE, power::HIGH, power::BALANCED, power::ULTIMATE] {
        println!("{:?} active {:?}", power::set(g), power::active().and_then(|g| power::name(&g)));
    }
    println!("{:?}", power::restore());
    println!("plans same {}: {}", look() == a, look());
}

/// `DH_STEP=<winget id>`; `updates` lists what is waiting.
#[test]
#[ignore = "changes Windows: only in the test VM"]
fn vm_winget() {
    sys::only_in_vm();
    println!("{:?}", winget::exe());
    if step() == "updates" { return println!("{:?}", winget::updates()) }
    println!("{:?}", winget::install(&step(), &AtomicBool::new(false), &mut |l| println!("  {l}")));
    println!("again {:?}", winget::install(&step(), &AtomicBool::new(false), &mut |_| {}));
}

/// Every tool of the PowerShell page as it opens.
#[test]
#[ignore = "changes Windows: only in the test VM"]
fn vm_tools() {
    sys::only_in_vm();
    let old = std::env::temp_dir().join("dh-old.txt");
    std::fs::write(&old, "x").unwrap();
    std::fs::File::options().write(true).open(&old).unwrap().set_modified(std::time::SystemTime::now() - Duration::from_secs(30 * 86400)).unwrap();
    for x in pstools::TOOLS.iter().filter(|x| if step().is_empty() { !["sfc", "dism", "wingetUpgrade", "hosts"].contains(&x.id.as_str()) } else { picked(&x.id) }) {
        let mut v = x.defaults();
        if v.contains_key("folder") && x.id != "cleanOldFiles" { v.insert("folder".into(), json!(r"C:\Users")); v.insert("minSizeMB".into(), json!(1)); }
        if v.contains_key("outputPath") { v.insert("outputPath".into(), json!(r"C:\dh\report.html")); }
        if v.contains_key("duration") { v.insert("duration".into(), json!(10)); }
        if x.id == "cleanOldFiles" { v.insert("dryRun".into(), json!(false)); }
        let t = Instant::now();
        let l = live();
        let r = match pstools::run(x, &v, &l) {
            Ok(pstools::Out::Table(r)) => format!("{} rows {}", r.len(), r.first().map_or(String::new(), |r| serde_json::to_string(r).unwrap().chars().take(230).collect())),
            Ok(pstools::Out::File(f)) => format!("file {}", f.metadata().unwrap().len()),
            Ok(pstools::Out::Text) => format!("text ... {}", l.last_line()),
            Err(e) => format!("FAILED {e}"),
        };
        println!("{} {:.1}s: {r}", x.id, t.elapsed().as_secs_f32());
    }
    println!("old file deleted {}", !old.exists());
    println!("custom {:?}", pstools::custom("1+1; Write-Error 'x'; exit 3", None, true, &live()));
}

#[test]
#[ignore = "changes Windows: only in the test VM"]
fn vm_components() {
    sys::only_in_vm();
    println!("{:?}", restore::detect());
    for p in restore::parts().iter().filter(|p| !step().is_empty() && picked(&p.id)) {
        println!("{} {:?}", p.id, restore::install(p, None, &live()));
    }
    if !step().is_empty() { println!("{:?}", restore::detect().map(|m| m.into_iter().filter(|x| picked(x.0)).collect::<Vec<_>>())) }
}

/// A component restore cut in the middle: Windows Update is left on, and the next start puts everything back.
#[test]
#[ignore = "changes Windows: only in the test VM"]
fn vm_wu_back() {
    sys::only_in_vm();
    let look = || ps(r"'wuauserv','bits','dosvc','cryptsvc','trustedinstaller' | % { $_ + '=' + (Get-ItemProperty ('HKLM:\SYSTEM\CurrentControlSet\Services\' + $_)).Start }
foreach ($k in 'HKLM:\SOFTWARE\Policies\Microsoft\Windows\WindowsUpdate','HKLM:\SOFTWARE\Microsoft\Windows\CurrentVersion\Policies\Servicing') { $k + ' ' + (Test-Path $k); $p = Get-ItemProperty $k -EA 0; foreach ($n in 'ExcludeWUDriversInQualityUpdate','DoNotConnectToWindowsUpdateInternetLocations','RepairContentServerSource','UseWindowsUpdate') { $n + '=' + $p.$n } }");
    ps(r"Stop-Service wuauserv -Force; sc.exe config wuauserv start= disabled; $k='HKLM:\SOFTWARE\Policies\Microsoft\Windows\WindowsUpdate'; if(-not(Test-Path $k)){New-Item $k -Force}; Set-ItemProperty $k ExcludeWUDriversInQualityUpdate 1 -Type DWord");
    let before = look();
    println!("BEFORE\n{before}");
    for _ in 0..2 {
        // twice: a second restore over the leftovers of the first must not record the changed values as the original
        crate::ps(&["wu"], &json!({}), 60).unwrap();
        let cut = crate::script(&["wu"], &json!({})) + "Unlock-DhWu;$p='HKLM:\\SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\Policies\\Servicing';Set-DhPolicy $p 'RepairContentServerSource' 2;Set-DhPolicy $p 'UseWindowsUpdate' $null";
        dh_core::proc::ps(&cut, Duration::from_secs(120)).unwrap();
    }
    assert!(restore::wu_left() && look() != before);
    restore::wu_back().unwrap();
    assert_eq!(look(), before);
    assert!(!restore::wu_left());
}

/// The module's own word before, after and undone. `DH_STEP`: parts of ids, or `profile:<id>`.
#[test]
#[ignore = "changes Windows: only in the test VM"]
fn vm_darkos() {
    sys::only_in_vm();
    let env = darkos::env().unwrap();
    let call = |c: &str, a| darkos::call(&env, c, &a, 15, |_, _| {});
    let live_now = || darkos::rows(&call("Get-DarkOSCatalog", json!({})).unwrap(), &call("Get-DarkOSManifest", json!({})).unwrap(), &call("Get-DarkOSStatus", json!({})).unwrap());
    let brief = |r: &darkos::Row| (r.live, r.absent);
    let a = live_now();
    let count = |r: &[darkos::Row]| (r.len(), r.iter().filter(|r| r.on()).count(), r.iter().filter(|r| r.live == Some(true)).count());
    println!("changes, applied, in force: {:?}", count(&a));
    let show = |what: &str, r: Result<serde_json::Value, String>| println!("{what}: {}", r.map_or_else(|e| format!("FAILED {e}"), |v| format!("{:?}", darkos::summary(&v))));
    if let Some(p) = step().strip_prefix("profile:") {
        println!("snapshot {:?}", call("New-DarkOSSnapshot", json!({ "Label": "vm" })).map(|v| v.to_string().chars().take(200).collect::<String>()));
        show("profile", call("Set-DarkOSProfile", json!({ "Profile": p, "ConfirmSecurity": false })));
        println!("{:?}", count(&live_now()));
        show("original", call("Restore-DarkOSProfile", json!({})));
    } else {
        let ids: Vec<String> = a.iter().filter(|r| picked(&r.id) && !r.on() && !r.absent && r.live != Some(true) && !r.text.starts_with('[') && r.reversible).map(|r| r.id.clone()).collect();
        println!("{} to apply", ids.len());
        for part in ids.chunks(40) {
            show("apply", darkos_page::change(&env, part, true, true, &live()));
            let b = live_now();
            println!("not in force: {:?}", b.iter().filter(|r| part.contains(&r.id) && r.live != Some(true)).map(|r| (&r.id, &r.status, &r.error)).collect::<Vec<_>>());
            show("undo", darkos_page::change(&env, part, false, true, &live()));
        }
    }
    let c = live_now();
    println!("{:?}", count(&c));
    println!("NOT BACK {:?}", c.iter().filter(|r| r.on() || a.iter().find(|x| x.id == r.id).is_some_and(|x| brief(x) != brief(r))).map(|r| (&r.id, &r.status, r.live)).collect::<Vec<_>>());
}

/// What belongs to an account reaches the one at the desktop, both ways, on a DarkOS as it was installed.
#[test]
#[ignore = "changes Windows: only in the test VM"]
fn vm_darkos_account() {
    sys::only_in_vm();
    let env = darkos::env().unwrap();
    assert!(env.darkos && env.version >= 14 && dh_core::user::at_desktop().is_some(), "run it with somebody at the desktop");
    let call = |c: &str, a| darkos::call(&env, c, &a, 15, |_, _| {}).unwrap();
    let rows = || darkos::rows(&call("Get-DarkOSCatalog", json!({})), &call("Get-DarkOSManifest", json!({})), &call("Get-DarkOSStatus", json!({})));
    let taskbar = || winreg::RegKey::predef(winreg::enums::HKEY_USERS).open_subkey(format!(r"{}\Software\Microsoft\Windows\CurrentVersion\Explorer\Advanced", dh_core::user::at_desktop().unwrap())).unwrap().get_value::<u32, _>("TaskbarAl").ok();
    let ids: Vec<String> = rows().into_iter().filter(|r| r.fresh && r.on() && r.mine == Some(true)).map(|r| r.id).collect();
    println!("{} in the account: {ids:?}", ids.len());
    assert!(ids.len() > 10 && taskbar() == Some(0), "the image writes them there");
    let change = |a: &str| darkos::summary(&call("Invoke-DarkOSChange", json!({ "Id": ids, "Action": a })));
    let undo = change("Revert");
    assert!(undo.failed.is_empty(), "{undo:?}");
    assert_ne!(taskbar(), Some(0));
    println!("the same before DarkOS: {:?}", rows().iter().filter(|r| ids.contains(&r.id) && r.mine == Some(true)).map(|r| &r.id).collect::<Vec<_>>());
    let again = change("Apply");
    assert!(again.failed.is_empty(), "{again:?}");
    let off: Vec<_> = rows().into_iter().filter(|r| ids.contains(&r.id) && !(r.in_use() && r.mine == Some(true))).map(|r| r.id).collect();
    assert!(off.is_empty() && taskbar() == Some(0), "{off:?}");
}
