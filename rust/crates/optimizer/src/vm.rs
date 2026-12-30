//! Real round trips, only in the test VM: what Windows' own tools say before, after and once undone.
//! `DH_ITEMS` picks items by parts of their names, separated by commas; `DH_STEP` a stage that spans a restart.
use crate::apps::{self, Program};
use crate::catalog::catalog;
use crate::engine::{Engine, Setting, Val};
use crate::win::{Win, slow};
use crate::work::{Act, Note, run};
use crate::{defender, maint, wintools};
use dh_core::{proc, sys};
use std::time::Duration;

pub const PLACE: &str = r"C:\dh\vm-journal";

pub fn engine() -> Engine {
    std::fs::create_dir_all(PLACE).unwrap();
    let e = Engine::new(catalog(), Box::new(Win), std::path::Path::new(PLACE).join("j.json"));
    assert!(e.sys.elevated() && !e.broken);
    e
}

fn say(exe: &str, args: &[&str]) -> String {
    let mut c = proc::hidden(exe);
    c.args(args);
    let o = c.output().unwrap();
    String::from_utf8_lossy(&o.stdout).into_owned()
}

fn lines(s: &str, keep: impl Fn(&str) -> bool) -> String {
    s.lines().map(str::trim).filter(|l| !l.is_empty() && keep(l)).collect::<Vec<_>>().join(" / ")
}

/// The setting as another program sees it. Registry values come with the deepest key that exists above them.
pub fn outside(on: &Setting) -> String {
    let ps = |s: &str| proc::ps(s, Duration::from_secs(120)).unwrap_or_else(|e| e).split_whitespace().collect::<Vec<_>>().join(" ");
    match on {
        Setting::Reg { key, name } => {
            let mut args = vec!["query", key];
            if name.is_empty() { args.push("/ve") } else { args.extend(["/v", name]) }
            let v = lines(&say("reg.exe", &args), |l| l.contains(" REG_"));
            let mut k = key.as_str();
            while !proc::hidden("reg.exe").args(["query", k]).output().unwrap().status.success() {
                k = k.rsplit_once('\\').unwrap().0;
            }
            format!("{} [{k}]", v.split_once(" REG_").map_or("-".into(), |v| format!("REG_{}", v.1)))
        }
        Setting::Piece(p) => {
            let (kind, rest) = p.split_once(':').unwrap_or((p, ""));
            match kind {
                "power" => say("powercfg.exe", &["/getactivescheme"]).trim().into(),
                "cpu" => lines(&say("powercfg.exe", &["/qh", "SCHEME_CURRENT", "SUB_PROCESSOR", rest.split_once(':').unwrap().1]), |l| l.contains(": 0x")),
                "service" => {
                    let t = std::time::Instant::now();
                    while say("sc.exe", &["query", rest]).contains("PENDING") && t.elapsed().as_secs() < 30 { std::thread::sleep(Duration::from_millis(500)) }
                    format!("{} {}", lines(&say("sc.exe", &["qc", rest]), |l| l.contains("START_TYPE") || l.contains("AUTO_START") || l.contains("DEMAND") || l.contains("DISABLED")), lines(&say("sc.exe", &["query", rest]), |l| l.contains("RUNNING") || l.contains("STOPPED")))
                }
                "task" => lines(&say("schtasks.exe", &["/query", "/tn", rest, "/xml"]), |l| l.starts_with("<Enabled>")),
                "bcd" => say("bcdedit.exe", &["/enum", "{current}"]),
                "lastaccess" => say("fsutil.exe", &["behavior", "query", "disablelastaccess"]).trim().into(),
                "hibernate" => format!("{} {}", std::path::Path::new(r"C:\hiberfil.sys").exists(), ps("(gp HKLM:/SYSTEM/CurrentControlSet/Control/Power).HibernateEnabled")),
                "deny" | "denydir" => say("icacls.exe", &[&crate::win::expand(rest)]),
                "dns" => ps("Get-DnsClientServerAddress | % {$_.InterfaceAlias+$_.AddressFamily+'='+($_.ServerAddresses -join ',')}"),
                "tcp" => say("netsh.exe", &["int", "tcp", "show", "global"]),
                "qos" => ps("Get-NetQosPolicy | % {$_.Name+' '+$_.AppPathName+' '+$_.DSCPAction}"),
                "nic" => ps("Get-NetAdapterAdvancedProperty -AllProperties | ? RegistryKeyword -match 'EEE|Green' | % {$_.RegistryKeyword+'='+$_.RegistryValue}"),
                "eee" => ps("Get-NetAdapterAdvancedProperty -AllProperties | ? RegistryKeyword -like '*EEE*' | % {$_.RegistryKeyword+'='+$_.RegistryValue}"),
                "reservedstorage" => lines(&say("dism.exe", &["/online", "/english", "/get-reservedstoragestate"]), |l| l.contains("torage")),
                "feature" => lines(&say("dism.exe", &["/online", "/english", "/get-featureinfo", &format!("/featurename:{rest}")]), |l| l.starts_with("State")),
                "capability" => ps(&format!("Get-WindowsCapability -Online -Name '{rest}*' | % {{$_.Name+'='+$_.State}}")),
                _ => "?".into(),
            }
        }
    }
}

/// `reg query` text of a value.
fn as_reg(v: &Val) -> String {
    let Val::Reg { kind, data } = v else { return String::new() };
    let text = || String::from_utf16_lossy(&data.as_chunks::<2>().0.iter().map(|c| u16::from_le_bytes(*c)).collect::<Vec<_>>()).trim_end_matches('\0').replace('\0', r"\0");
    match kind {
        4 => format!("REG_DWORD    0x{:x}", u32::from_le_bytes(data[..].try_into().unwrap())),
        11 => format!("REG_QWORD    0x{:x}", u64::from_le_bytes(data[..].try_into().unwrap())),
        1 => format!("REG_SZ    {}", text()),
        2 => format!("REG_EXPAND_SZ    {}", text()),
        7 => format!("REG_MULTI_SZ    {}", text()),
        _ => format!("REG_BINARY    {}", data.iter().map(|b| format!("{b:02X}")).collect::<String>()),
    }
}

fn picked(id: &str) -> bool {
    std::env::var("DH_ITEMS").is_ok_and(|v| v.split(',').any(|p| id.contains(p)))
}

/// Applies and undoes each item by itself. Those that need the slow tools of Windows only run when picked.
#[test]
#[ignore = "changes Windows: only in the test VM"]
fn vm_every_item() {
    sys::only_in_vm();
    let e = engine();
    assert!(e.applied().is_empty(), "left from another run: {:?}", e.applied());
    let (mut good, mut bad, mut absent) = (0, 0, vec![]);
    for item in catalog().items.iter().filter(|i| !i.action) {
        let id = &item.id;
        let on: Vec<Setting> = catalog().wants(item, &e.sys.facts(), &*e.sys).into_iter().map(|w| w.on).collect();
        let all = std::env::var("DH_ITEMS").is_ok();
        if all && !picked(id) || !all && (on.iter().any(slow) || id == "tweak:servicesManual") {
            continue;
        }
        let look = || on.iter().map(outside).collect::<Vec<_>>();
        let before = look();
        let out = match e.apply(id) {
            Err(why) if why == "not on this PC" => { absent.push(id.as_str()); continue }
            // UCPD, a driver of Windows, guards the widgets from every program: nothing may be left half done
            Err(why) if why.contains("(win32 5)") && e.records(id).is_empty() && look() == before => { println!("GUARDED {id}: {why}"); continue }
            Err(why) => { bad += 1; println!("REFUSED {id}: {why}; same as before: {}", look() == before); continue }
            Ok(o) => o,
        };
        let after = look();
        let mut wrong = vec![];
        for (n, (s, prev, want)) in e.records(id).into_iter().enumerate() {
            let Some(i) = on.iter().position(|x| *x == s) else { continue };
            if matches!(s, Setting::Reg { .. }) {
                if !after[i].to_lowercase().starts_with(as_reg(&want).to_lowercase().trim_end()) { wrong.push(format!("{s}: asked {} got {}", as_reg(&want), after[i])) }
            } else if n < 3 && !matches!(s, Setting::Piece(ref p) if p.starts_with("task:") || p.starts_with("service:")) && before[i] == after[i] && prev.as_ref() != Some(&want) && want != Val::Text("balanced".into()) {
                wrong.push(format!("{s}: {prev:?} -> {want:?}, nothing changed for other tools: {}", after[i].chars().take(200).collect::<String>()));
            }
        }
        if !out.failed.is_empty() { println!("PARTLY {id}: {:?}", out.failed) }
        let undone = e.undo(id);
        let last = look();
        for (i, s) in on.iter().enumerate().filter(|(i, _)| last[*i] != before[*i]) {
            wrong.push(format!("NOT BACK {s}: {} -> {}", before[i], last[i]));
        }
        if !undone.as_ref().is_ok_and(|o| o.failed.is_empty()) { wrong.push(format!("undo {undone:?}")) }
        if wrong.is_empty() { good += 1 } else { bad += 1; println!("BAD {id}\n   {}", wrong.join("\n   ")) }
    }
    println!("good {good}, bad {bad}, not on this PC: {}", absent.join(" "));
    assert!(e.applied().is_empty());
}

/// Everything at once: `DH_STEP=apply` (profiles and recommended items), restart, `DH_STEP=undo`. The caller compares registry exports.
#[test]
#[ignore = "changes Windows: only in the test VM"]
fn vm_all_together() {
    sys::only_in_vm();
    let e = engine();
    let c = catalog();
    let ids: Vec<&str> = if std::env::var("DH_ITEMS").is_ok() {
        c.items.iter().filter(|i| !i.action && picked(&i.id)).map(|i| i.id.as_str()).collect()
    } else {
        c.recommended().into_iter().chain(c.profiles.iter().flat_map(|p| &p.items).map(String::as_str)).filter(|i| !c.get(i).unwrap().action).collect()
    };
    match std::env::var("DH_STEP").as_deref() {
        Ok("apply") => for id in ids {
            if e.holds(id) { continue }
            match e.apply(id) {
                Ok(o) if o.failed.is_empty() => println!("on {id} {}", o.changed),
                r => println!("PROBLEM {id}: {r:?}"),
            }
        },
        Ok("check") => {
            let s = e.status(false);
            for id in e.applied() { if s[&id].state != crate::engine::State::On { println!("NOT ON {id}: {:?}", s[&id].state) } }
        }
        // `DH_ITEMS` leaves out what downloads from Microsoft
        Ok("undo") => for id in e.applied().into_iter().filter(|id| !picked(id)) {
            match e.undo(&id) {
                Ok(o) if o.failed.is_empty() => {}
                r => println!("PROBLEM undo {id}: {r:?}"),
            }
        },
        _ => panic!("DH_STEP=apply, check or undo"),
    }
    println!("recorded now: {}", e.applied().len());
}

/// Actions without a way back, one at a time: `DH_STEP` names it.
#[test]
#[ignore = "changes Windows: only in the test VM"]
fn vm_action() {
    sys::only_in_vm();
    let e = engine();
    let step = std::env::var("DH_STEP").unwrap();
    let (what, arg) = step.split_once(':').unwrap_or((&step, ""));
    let r = match what {
        "item" => run(&e, Act::Item(format!("optimizer:{arg}"))),
        "point" => maint::restore_point().map(|n| Note::Text(n.to_string())),
        "explorer" => run(&e, Act::Explorer),
        "defender" => {
            let r = run(&e, Act::Defender(arg == "on"));
            println!("{:?}", defender::status());
            r
        }
        "apps" => {
            println!("installed: {:?}", apps::installed_apps());
            let ids: Vec<&str> = catalog().bloatware.iter().map(|b| b.0.as_str()).filter(|b| arg.split(',').any(|a| a == "all" || a == *b)).collect();
            let r = run(&e, Act::RemoveApps(ids));
            println!("left: {:?}", apps::installed_apps());
            r
        }
        "feature" => { let (id, on) = arg.split_once('=').unwrap(); println!("{:?}", wintools::features()); wintools::set_feature(id, on == "on").map(|r| Note::Text(format!("restart {r} {:?}", wintools::features()))) }
        "tool" => wintools::run(&e, arg).map(Note::Text),
        "diagnose" => wintools::diagnose_update().map(|f| Note::Text(format!("{f:?}"))),
        "programs" => { apps::programs().iter().for_each(|p| println!("{} | {} | {}", p.name, p.version, p.location)); Ok(Note::Done) }
        "uninstall" => {
            let p: Program = apps::programs().into_iter().find(|p| p.name.contains(arg)).expect("not listed");
            run(&e, Act::Uninstall(p))
        }
        "dns" => {
            println!("{:?}", crate::dns::benchmark());
            let on = crate::win::primary_nic().unwrap().0;
            let look = || outside(&Setting::Piece(format!("dns:{on}")));
            let a = look();
            let r = run(&e, Act::Dns("1.1.1.1".into(), "1.0.0.1".into()));
            println!("{a} -> {} {r:?}", look());
            let r = run(&e, Act::Undo(crate::dns::OWNER.into()));
            println!("back {} same {}", look(), look() == a);
            r
        }
        _ => panic!("unknown {step}"),
    };
    println!("RESULT {step}: {r:?}");
}

/// What the service manager says right after the item and right after undoing it, without a restart, is what the registry says.
#[test]
#[ignore = "changes Windows: only in the test VM"]
fn vm_services_are_told_at_once() {
    sys::only_in_vm();
    let (e, id) = (engine(), "tweak:servicesManual");
    let names: Vec<&String> = catalog().get(id).unwrap().services.iter().map(|s| &s.0).collect();
    let start = |n: &str| crate::win::dword(&format!(r"{}\{n}", crate::catalog::SERVICES), "Start");
    let late = |n: &str| crate::win::dword(&format!(r"{}\{n}", crate::catalog::SERVICES), "DelayedAutostart");
    let look = || names.iter().filter(|n| start(n).is_some()).map(|n| (n.to_string(), start(n), late(n))).collect::<Vec<_>>();
    let other = || look().into_iter().filter(|(n, s, _)| {
        let t = lines(&say("sc.exe", &["qc", n]), |l| l.contains("START") || l.contains("DISABLED"));
        !t.is_empty() && !t.contains(&format!(": {}", s.unwrap()))
    }).map(|x| x.0).collect::<Vec<_>>();
    let before = look();
    println!("services {}, already apart: {:?}", before.len(), other());
    let o = e.apply(id).unwrap();
    println!("changed {}, failed {:?}, only after a restart: {:?}", o.changed, o.failed, other());
    e.undo(id).unwrap();
    println!("after undoing, only after a restart: {:?}", other());
    assert_eq!(look(), before, "with the late start of each one");
}

/// The plan of before is deleted while the one of DarkHub is on: undoing gives Balanced and leaves nothing pending.
#[test]
#[ignore = "changes Windows: only in the test VM"]
fn vm_deleted_plan() {
    sys::only_in_vm();
    const MINE: &str = "11111111-2222-4333-8444-555555555555";
    let (e, id) = (engine(), "optimizer:powerPlanHighPerformance");
    let was = say("powercfg.exe", &["/getactivescheme"]);
    say("powercfg.exe", &["/duplicatescheme", "381b4222-f694-41f0-9685-ff5bb260df2e", MINE]);
    say("powercfg.exe", &["/setactive", MINE]);
    assert!(say("powercfg.exe", &["/getactivescheme"]).contains(MINE));
    e.apply(id).unwrap();
    say("powercfg.exe", &["/delete", MINE]);
    assert!(!say("powercfg.exe", &["/list"]).contains(MINE));
    let o = e.undo(id).unwrap();
    assert!(o.failed.is_empty() && !e.holds(id), "{o:?}");
    assert!(say("powercfg.exe", &["/getactivescheme"]).contains("381b4222-f694-41f0-9685-ff5bb260df2e"));
    println!("before the test: {was}");
}

/// What the first versions left in the global TCP/IP key: removed, put back, removed; a number that is not ours stays.
#[test]
#[ignore = "changes Windows: only in the test VM"]
fn vm_old_tcp_values() {
    sys::only_in_vm();
    const KEY: &str = r"HKLM\SYSTEM\CurrentControlSet\Services\Tcpip\Parameters";
    let e = engine();
    let query = |n: &str| lines(&say("reg.exe", &["query", KEY, "/v", n]), |l| l.contains(" REG_DWORD "));
    for (n, v) in [("TcpAckFrequency", "1"), ("MaxConnectionsPerServer", "16"), ("TcpMaxDataRetransmissions", "3"), ("DefaultTTL", "128")] {
        say("reg.exe", &["add", KEY, "/v", n, "/t", "REG_DWORD", "/d", v, "/f"]);
    }
    let gone = || ["TcpAckFrequency", "MaxConnectionsPerServer", "TcpMaxDataRetransmissions"].iter().all(|n| query(n).is_empty());
    run(&e, Act::OldTcp(true)).unwrap();
    assert!(gone() && query("DefaultTTL").contains("0x80"));
    run(&e, Act::OldTcp(false)).unwrap();
    assert!(query("MaxConnectionsPerServer").contains("0x10") && crate::oldtcp::removed().is_empty());
    // undoing the network item takes them too, as in the Electron edition
    run(&e, Act::Item(crate::oldtcp::ITEM.into())).unwrap();
    run(&e, Act::Undo(crate::oldtcp::ITEM.into())).unwrap();
    assert!(gone());
    say("reg.exe", &["delete", KEY, "/v", "DefaultTTL", "/f"]);
}
