//! Everything here runs in throwaway folders and, for the registry, under HKCU\Software\DarkHubCleanerTest-*.
use crate::files::{self, Opts, Watch};
use crate::safety::Env;
use crate::util::wild_match;
use crate::winapp2::{self, parse};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, SystemTime};

static N: AtomicU32 = AtomicU32::new(0);

fn tmp(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("dh-cleaner-{tag}-{}-{}", std::process::id(), N.fetch_add(1, Ordering::Relaxed)));
    let _ = fs::remove_dir_all(&d);
    fs::create_dir_all(&d).unwrap();
    d
}

fn put(p: &Path, bytes: usize) {
    fs::create_dir_all(p.parent().unwrap()).unwrap();
    fs::write(p, vec![7u8; bytes]).unwrap();
}

fn opts(apply: bool, shred: u32) -> Opts<'static> {
    Opts { apply, shred, sample: 10, at: SystemTime::now(), watch: Box::leak(Box::default()) }
}

/// Created and changed `hours` ago.
#[cfg(windows)]
fn age(p: &Path, hours: u64) {
    use std::os::windows::fs::{FileTimesExt, OpenOptionsExt};
    let t = SystemTime::now() - Duration::from_secs(hours * 3600);
    // 0x02000000: folders too
    fs::OpenOptions::new().write(true).custom_flags(0x0200_0000).open(p).unwrap().set_times(fs::FileTimes::new().set_created(t).set_modified(t)).unwrap();
}

fn no_reg(_: &str) -> bool {
    false
}

#[test]
fn wildcard_matching() {
    assert!(wild_match("*.*", "noext"));
    assert!(wild_match("*.log", "A.LOG"));
    assert!(wild_match("thumbcache_*.db", "thumbcache_256.db"));
    assert!(wild_match("f?le.txt", "file.txt"));
    assert!(!wild_match("*.log", "a.log.txt"));
    assert!(!wild_match("a*b", "ac"));
}

#[test]
fn rules_outside_expected_folders_are_refused() {
    let base = tmp("safety");
    let env = Env::rooted(&base);
    let local = base.join("Users\\me\\AppData\\Local");
    let any = vec!["*.*".to_string()];
    assert!(env.check_rule(&local.join("App\\Cache"), &any, true).is_ok());
    assert!(env.check_rule(&local, &["*.log".into()], false).is_err(), "root itself");
    assert!(env.check_rule(&local.join("App"), &any, true).is_err(), "whole program folder");
    assert!(env.check_rule(&local.join("App"), &["*.log".into()], true).is_ok(), "logs of a program are fine");
    assert!(env.check_rule(&local.join("Temp"), &any, true).is_ok(), "temp may be emptied");
    assert!(env.check_rule(&base.join("Users\\me\\Documents\\x"), &any, true).is_err());
    assert!(env.check_rule(&base.join("Program Files\\App\\logs"), &any, true).is_err());
    assert!(env.check_rule(&local.join("App\\..\\..\\x"), &any, true).is_err());
    assert!(env.check_rule(&local.join("App\\Cache"), &["..\\*".into()], true).is_err());
    assert!(env.check_rule(&local.join("NVIDIA\\DXCache"), &any, true).is_err(), "shader cache kept");
    assert!(env.check_rule(&base.join("ProgramData\\Microsoft\\Crypto\\x"), &any, true).is_err());
    assert!(env.check_rule(&base.join("ProgramData\\Microsoft\\Windows\\WER\\ReportQueue"), &any, true).is_ok());
    assert!(env.check_rule(Path::new("\\\\server\\share\\x"), &any, true).is_err());
    // a TEMP that points into Windows or a program is not a Temp
    for (dir, ok) in [("Windows\\System32", false), ("Program Files\\App", false), ("Windows\\Temp", true), ("Other\\Temp", true)] {
        let mut env = env.clone();
        env.vars.insert("temp".into(), vec![base.join(dir)]);
        assert_eq!(env.check_rule(&base.join(dir), &any, true).is_ok(), ok, "{dir}");
    }
    let _ = fs::remove_dir_all(&base);
}

#[test]
fn winapp2_parsing_detection_and_validation() {
    let base = tmp("w2");
    let env = Env::rooted(&base);
    let local = base.join("Users\\me\\AppData\\Local");
    put(&local.join("Foo\\Cache\\a.tmp"), 10);
    put(&local.join("Foo\\Profiles\\p1\\cache2\\b.bin"), 20);
    put(&local.join("Foo\\Profiles\\p2\\cache2\\c.bin"), 30);
    put(&local.join("Foo\\Cache\\keep.dat"), 5);
    put(&local.join("Foo\\Cache\\a.ini"), 5);
    put(&local.join("Foo\\Cache\\b.cfg"), 5);
    fs::create_dir_all(base.join("Users\\me\\Documents\\Foo")).unwrap();
    fs::create_dir_all(base.join("Program Files\\Foo\\logs")).unwrap();
    let ini = r#"; Version: test
[Foo *]
LangSecRef=3021
DetectFile=%LocalAppData%\Foo
Warning=cuidado
FileKey1=%LocalAppData%\Foo\Cache|*.*
FileKey2=%LocalAppData%\Foo\Profiles\*\cache2|*.*|RECURSE
FileKey3=%Documents%\Foo|*.*|RECURSE
FileKey4=%ProgramFiles%\Foo\logs|*.log
FileKey5=%LocalAppData%\Foo|*.*|RECURSE
FileKey6=%Bogus%\x|*.*
RegKey1=HKCU\Software\Foo
ExcludeKey1=FILE|%LocalAppData%\Foo\Cache\keep.dat
ExcludeKey2=PATH|%LocalAppData%\Foo\Cache\|*.ini; *.cfg

[Not Installed]
DetectFile=%LocalAppData%\Nope
FileKey1=%LocalAppData%\Nope\Cache|*.*

[Registry Detect]
Detect=HKCU\Software\Nope
FileKey1=%LocalAppData%\Foo\Cache|*.*
"#;
    let secs = parse(ini);
    assert_eq!(secs.len(), 3);
    let (targets, stats) = winapp2::load_all(&env, Some(ini), &no_reg);
    assert_eq!(stats["winapp2_sections"], 3);
    let foo = targets.iter().find(|t| t.id == "w2:Foo *").expect("Foo detected");
    assert_eq!(foo.name, "Foo");
    assert_eq!(foo.category, "Aplicativos");
    assert_eq!(foo.warning.as_deref(), Some("cuidado"));
    assert_eq!(foo.rules.len(), 3, "Cache + two profiles");
    assert_eq!(foo.ignored_registry, 1);
    // Documents, Program Files, whole program folder, unknown variable
    assert_eq!(foo.rejected.len(), 4, "{:?}", foo.rejected);
    assert!(!targets.iter().any(|t| t.id == "w2:Not Installed"));
    assert!(!targets.iter().any(|t| t.id == "w2:Registry Detect"));

    // dry-run counts but deletes nothing; the excluded file is kept on apply
    let r = files::run(&env, &[foo], &opts(false, 0));
    assert_eq!(r["total"]["files"], 3);
    assert_eq!(r["total"]["bytes"], 60);
    assert!(local.join("Foo\\Cache\\a.tmp").exists());
    let r = files::run(&env, &[foo], &opts(true, 0));
    assert_eq!(r["total"]["files"], 3);
    assert!(!local.join("Foo\\Cache\\a.tmp").exists());
    assert!(!local.join("Foo\\Profiles\\p1\\cache2\\b.bin").exists());
    assert!(["keep.dat", "a.ini", "b.cfg"].iter().all(|f| local.join("Foo\\Cache").join(f).exists()));
    let _ = fs::remove_dir_all(&base);
}

#[test]
fn protected_files_survive_and_shred_unlinks() {
    let base = tmp("shred");
    let env = Env::rooted(&base);
    let cache = base.join("Users\\me\\AppData\\Local\\App\\Cache");
    put(&cache.join("x.bin"), 3 << 20);
    put(&cache.join("Login Data"), 10);
    put(&cache.join("vault.kdbx"), 10);
    let ini = "[App]\nFileKey1=%LocalAppData%\\App\\Cache|*.*|RECURSE\n";
    let (targets, _) = winapp2::load_all(&env, Some(ini), &no_reg);
    let t = targets.iter().find(|t| t.id == "w2:App").unwrap();
    let r = files::run(&env, &[t], &opts(true, 3));
    assert_eq!(r["total"]["files"], 1);
    assert_eq!(r["total"]["protected"], 2);
    assert!(!cache.join("x.bin").exists());
    assert!(cache.join("Login Data").exists());
    let left: Vec<_> = fs::read_dir(&cache).unwrap().flatten().map(|e| e.file_name().to_string_lossy().to_string()).collect();
    assert!(!left.iter().any(|n| n.ends_with(".dhs")), "no renamed leftovers: {left:?}");
    let _ = fs::remove_dir_all(&base);
}

/// The list comes from the internet: no way of writing the name of a folder may reach what DarkHub keeps, passwords above all.
#[test]
fn what_darkhub_keeps_is_never_reached() {
    let base = tmp("own");
    let env = Env::rooted(&base);
    let ours = base.join("Users\\me\\AppData\\Roaming\\DarkHub Native");
    let other = base.join("Users\\me\\AppData\\Roaming\\App\\data");
    for f in ["vault.dhv", "vault.dhv.bak-1", "settings.json", "clips\\a.json"] {
        put(&ours.join(f), 10);
    }
    put(&other.join("cofre.dhv"), 10);
    put(&other.join("x.json"), 10);
    let any = "|*.json;*.dhv;*.bak*|RECURSE";
    for dir in ["DarkHub Native", "DarkHub Native.", "DarkHub Native ", "DARKHU~1", "DarkHub Native\\clips", "Dark* Native", "*", "App\\data"] {
        let ini = format!("[App]\nFileKey1=%AppData%\\{dir}{any}\n");
        let (targets, _) = winapp2::load_all(&env, Some(&ini), &no_reg);
        let Some(t) = targets.iter().find(|t| t.id == "w2:App") else { continue };
        files::run(&env, &[t], &opts(true, 0));
        assert_eq!(fs::read_dir(&ours).unwrap().count(), 4, "{dir}");
        assert!(ours.join("clips\\a.json").exists(), "{dir}");
        assert!(!dir.ends_with(['.', ' ', '1']) || t.rules.is_empty(), "{dir}");
    }
    assert!(other.join("cofre.dhv").exists() && !other.join("x.json").exists());
    // a folder of a program that has such a name is said to be refused, and not another folder in its place
    assert!(env.check_rule(&base.join("Users\\me\\AppData\\Local\\App ~ x\\Cache"), &["*.*".into()], true).is_ok());
    let _ = fs::remove_dir_all(&base);
}

/// What SQLite had not joined to the database yet has the newest passwords and bookmarks.
#[test]
fn what_is_beside_a_protected_database_stays() {
    use crate::safety::is_protected_file;
    for n in ["places.sqlite-wal", "Key4.db-journal", "Login Data-shm", "Login Data For Account-journal", "logins.json"] {
        assert!(is_protected_file(n), "{n}");
    }
    assert!(!is_protected_file("favicons.sqlite-wal") && !is_protected_file("data-journal"));
}

#[test]
fn shred_overwrites_before_unlink() {
    let d = tmp("ow");
    let p = d.join("secret.txt");
    fs::write(&p, b"TOP-SECRET-TOP-SECRET").unwrap();
    // A handle opened before (std shares delete) still sees the file data: it must hold no trace of the old content.
    let mut held = fs::File::open(&p).unwrap();
    files::shred_file(&p, 2).unwrap();
    assert!(!p.exists());
    let mut after = Vec::new();
    std::io::Read::read_to_end(&mut held, &mut after).unwrap();
    assert!(after.is_empty(), "truncated after overwrite");
    drop(held);
    let _ = fs::remove_dir_all(&d);
}

#[test]
fn shred_never_overwrites_through_hard_links() {
    let d = tmp("hl");
    let p = d.join("cache.bin");
    let other = d.join("elsewhere.bin");
    fs::write(&other, b"PRECIOUS").unwrap();
    // A cache entry hard-linked to a file outside the cleaned folder: only the cache name may go away.
    fs::hard_link(&other, &p).unwrap();
    files::shred_file(&p, 3).unwrap();
    assert!(!p.exists());
    assert_eq!(fs::read(&other).unwrap(), b"PRECIOUS");
    let _ = fs::remove_dir_all(&d);
}

#[test]
fn builtin_targets_parse() {
    let secs = parse(winapp2::BUILTIN);
    assert!(secs.len() >= 8);
    for s in &secs {
        assert!(s.keys.iter().any(|(k, _)| k.starts_with("FileKey")), "{}", s.name);
    }
}

fn make_db(path: &Path) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    let c = rusqlite::Connection::open(path).unwrap();
    c.execute_batch("PRAGMA journal_mode=DELETE; CREATE TABLE t(x BLOB);").unwrap();
    for _ in 0..200 {
        c.execute("INSERT INTO t VALUES (zeroblob(4000))", []).unwrap();
    }
    c.execute("DELETE FROM t WHERE rowid % 4 != 0", []).unwrap();
}

#[test]
fn browser_vacuum_shrinks_and_keeps_rows() {
    let base = tmp("vac");
    let env = Env::rooted(&base);
    put(&base.join("Chrome\\Default\\Preferences"), 2);
    make_db(&base.join("Chrome\\Default\\History"));
    make_db(&base.join("Firefox\\abc.default\\places.sqlite"));
    put(&base.join("Edge\\Default\\Preferences"), 2);
    fs::write(base.join("Edge\\Default\\History"), b"not a database").unwrap();

    let dry = crate::browsers::vacuum(&env, &[], Some(&base), false);
    assert_eq!(dry["total"]["count"], 2, "{dry}");
    assert!(dry["total"]["reclaimable"].as_u64().unwrap() > 100_000);
    let before = fs::metadata(base.join("Chrome\\Default\\History")).unwrap().len();
    let r = crate::browsers::vacuum(&env, &["chrome".into()], Some(&base), true);
    assert_eq!(r["databases"][0]["status"], "vacuumed", "{r}");
    let after = fs::metadata(base.join("Chrome\\Default\\History")).unwrap().len();
    assert!(after < before);
    let c = rusqlite::Connection::open(base.join("Chrome\\Default\\History")).unwrap();
    let n: i64 = c.query_row("SELECT count(*) FROM t", [], |r| r.get(0)).unwrap();
    assert_eq!(n, 50);
    drop(c);

    // an open database (another process holding it) is skipped
    let held = fs::OpenOptions::new().read(true).open(base.join("Firefox\\abc.default\\places.sqlite")).unwrap();
    let r = crate::browsers::vacuum(&env, &["firefox".into()], Some(&base), true);
    assert_eq!(r["databases"][0]["status"], "in_use", "{r}");
    drop(held);
    let _ = fs::remove_dir_all(&base);
}

#[cfg(windows)]
mod reg {
    use super::*;
    use crate::registry::{self, command_target, sz, Sources};

    fn values_of(path: &str) -> Vec<(String, u32, Vec<u8>)> {
        let mut v: Vec<_> = registry::open("HKCU", path, false).unwrap().values().into_iter().map(|v| (v.name, v.kind, v.data)).collect();
        v.sort();
        v
    }

    #[test]
    fn command_lines() {
        assert_eq!(command_target("\"C:\\A B\\app.exe\" --min"), Some(PathBuf::from("C:\\A B\\app.exe")));
        assert_eq!(command_target("C:\\Tools\\x.exe -s"), Some(PathBuf::from("C:\\Tools\\x.exe")));
        assert_eq!(command_target("rundll32.exe \"C:\\x\\a.dll\",Start"), Some(PathBuf::from("C:\\x\\a.dll")));
        assert_eq!(command_target("C:\\Apps\\my.community\\app.exe -s"), Some(PathBuf::from("C:\\Apps\\my.community\\app.exe")));
        assert_eq!(command_target("app.exe"), None, "relative paths are not judged");
        assert_eq!(command_target("something weird"), None);
    }

    #[test]
    fn wow_redirect_is_case_insensitive() {
        assert_eq!(registry::wow_path("C:\\WINDOWS\\SYSTEM32\\x.dll"), "C:\\WINDOWS\\SysWOW64\\x.dll");
        assert_eq!(registry::wow_path("C:\\Windows\\System32\\drivers\\y.sys"), "C:\\Windows\\SysWOW64\\drivers\\y.sys");
        assert_eq!(registry::wow_path("c:\\windows\\system32\\z.exe"), "c:\\windows\\SysWOW64\\z.exe");
        assert_eq!(registry::wow_path("C:\\Tools\\System32x\\a.exe"), "C:\\Tools\\System32x\\a.exe");
        assert_eq!(registry::wow_path("C:\\Pasta é\\SYSTEM32\\ü.dll"), "C:\\Pasta é\\SysWOW64\\ü.dll");
    }

    #[test]
    fn scan_backup_clean_and_restore() {
        let root = format!("{}-{}-{}", registry::TEST_PREFIX, std::process::id(), N.fetch_add(1, Ordering::Relaxed));
        let folder = tmp("startup");
        fs::write(folder.join("alive.lnk"), b"x").unwrap();
        let win = std::env::var("WINDIR").unwrap_or("C:\\Windows".into());
        let live = format!("{win}\\System32\\cmd.exe");
        let dead = format!("{win}\\DarkHubNoSuchDir\\gone.exe");

        let k = |sub: &str| registry::create("HKCU", &format!("{root}\\{sub}")).unwrap();
        let run = k("Run");
        run.set("Live", 1, &sz(&format!("\"{live}\" /c")));
        run.set("Dead", 1, &sz(&format!("\"{dead}\" --tray")));
        let shared = k("SharedDLLs");
        shared.set(&dead.replace(".exe", ".dll"), 4, &1u32.to_le_bytes());
        shared.set(&live, 4, &1u32.to_le_bytes());
        let ap = k("App Paths\\gone.exe");
        ap.set("", 1, &sz(&dead));
        ap.set("Path", 2, &sz("%WINDIR%\\DarkHubNoSuchDir"));
        ap.set("Multi", 7, &[sz("a"), sz("b\"q\\"), vec![0, 0]].concat());
        ap.set("Q", 11, &7u64.to_le_bytes());
        ap.set("Bin", 3, &(0u8..60).collect::<Vec<_>>());
        k("App Paths\\gone.exe\\Sub").set("Deep", 1, &sz("x"));
        k("App Paths\\cmd.exe").set("", 1, &sz(&live));
        // a program that is there does not become a dead one for having an argument after its name
        k("App Paths\\args.exe").set("", 1, &sz(&format!("{live} /c exit")));
        // Windows 11 brings this one with no file behind it
        k("App Paths\\package.exe").set("", 1, &sz(&format!("{win}\\SystemApps\\DarkHubNoSuch_x\\package.exe")));
        let appr = k("StartupApproved\\Run");
        appr.set("Live", 3, &[2, 0, 0, 0]);
        appr.set("Ghost", 3, &[3, 0, 0, 0]);
        let folder_key = k("StartupApproved\\StartupFolder");
        folder_key.set("alive.lnk", 3, &[2, 0, 0, 0]);
        folder_key.set("gone.lnk", 3, &[2, 0, 0, 0]);

        let src = Sources::test(&format!("HKCU\\{root}"), folder.clone()).unwrap();
        let found = registry::scan(&src);
        let mut kinds: Vec<_> = found.iter().map(|f| f.kind).collect();
        kinds.sort();
        assert_eq!(kinds, vec!["app_path", "run", "shared_dll", "startup_approved", "startup_folder"], "{:?}", found.iter().map(|f| f.id()).collect::<Vec<_>>());
        let ids: Vec<String> = found.iter().map(|f| f.id()).collect();

        let before_run = values_of(&format!("{root}\\Run"));
        let before_ap = values_of(&format!("{root}\\App Paths\\gone.exe"));
        let before_shared = values_of(&format!("{root}\\SharedDLLs"));

        // dry-run leaves everything as is
        let r = registry::clean(&src, &ids, None, false).unwrap();
        assert_eq!(r["removed"], 0);
        assert_eq!(registry::scan(&src).len(), 5);

        // apply without a backup path is refused before touching anything
        assert!(registry::clean(&src, &ids, None, true).is_err());
        assert_eq!(registry::scan(&src).len(), 5);

        // an id that is not a current finding is ignored (cannot name arbitrary keys)
        let mut forged = ids.clone();
        forged.push(format!("run|HKCU\\{root}\\Run|Live"));
        let backup = folder.join("restore.reg");
        let r = registry::clean(&src, &forged, Some(&backup), true).unwrap();
        assert_eq!(r["removed"], 5, "{r}");
        assert_eq!(r["stale"], 1);
        assert!(registry::scan(&src).is_empty());
        assert!(registry::open("HKCU", &format!("{root}\\App Paths\\gone.exe"), false).is_none());
        assert_eq!(values_of(&format!("{root}\\Run")).len(), 1, "Live stays");
        let bytes = fs::read(&backup).unwrap();
        assert_eq!(&bytes[..2], &[0xFF, 0xFE]);

        // the .reg brings everything back exactly
        let st = std::process::Command::new("reg").args(["import", &backup.to_string_lossy()]).output().unwrap();
        assert!(st.status.success(), "{}", String::from_utf8_lossy(&st.stderr));
        assert_eq!(values_of(&format!("{root}\\Run")), before_run);
        assert_eq!(values_of(&format!("{root}\\App Paths\\gone.exe")), before_ap);
        assert_eq!(values_of(&format!("{root}\\SharedDLLs")), before_shared);
        assert_eq!(values_of(&format!("{root}\\App Paths\\gone.exe\\Sub")).len(), 1);
        assert_eq!(registry::scan(&src).len(), 5);

        drop((run, shared, ap, appr, folder_key));
        registry::open("HKCU", "Software", true).unwrap().delete_tree(root.trim_start_matches("Software\\"));
        let _ = fs::remove_dir_all(&folder);
    }

    #[test]
    fn test_root_is_confined() {
        assert!(Sources::test("HKCU\\Software\\Microsoft", PathBuf::new()).is_err());
        assert!(Sources::test("HKCU\\Software\\DarkHubCleanerTest\\..\\Microsoft", PathBuf::new()).is_err());
    }
}

#[test]
fn rules_aimed_at_passwords_are_refused() {
    let base = tmp("pw");
    let env = Env::rooted(&base);
    put(&base.join(r"Users\me\AppData\Roaming\Br\Profiles\p\key4.db"), 4);
    put(&base.join(r"Users\me\AppData\Roaming\Br\Profiles\p\Login Data"), 4);
    let ini = "[Br Passwords]\nFileKey1=%AppData%\\Br\\Profiles\\*|key4.db;logins.json\nFileKey2=%AppData%\\Br\\Profiles\\*|Login Data*\n";
    let (targets, _) = winapp2::load_all(&env, Some(ini), &no_reg);
    let t = targets.iter().find(|t| t.id == "w2:Br Passwords").unwrap();
    assert!(t.rules.is_empty());
    assert_eq!(t.rejected.len(), 2);
    assert!(crate::safety::is_protected_pattern("Login Data*"));
    assert!(!crate::safety::is_protected_pattern("*.db"));
    let _ = fs::remove_dir_all(&base);
}

#[test]
fn recycle_bin_is_never_touched_in_test_mode() {
    let argv: Vec<String> = ["recycle-bin", "--apply", "--test-root", "C:\nope"].iter().map(|s| s.to_string()).collect();
    let r = crate::run(&crate::Args::parse(&argv), &Watch::default());
    assert!(matches!(r, Err(ref f) if f.code == "bad_args"));
    let base = tmp("rbt");
    let argv: Vec<String> = vec!["targets".into(), "--test-root".into(), base.to_string_lossy().into()];
    let v = crate::run(&crate::Args::parse(&argv), &Watch::default()).unwrap();
    assert!(!v["targets"].as_array().unwrap().iter().any(|t| t["id"] == "dh:recycle-bin"));
    let _ = fs::remove_dir_all(&base);
}

#[cfg(windows)]
fn junction(link: &Path, target: &Path) {
    fs::create_dir_all(link.parent().unwrap()).unwrap();
    let ok = std::process::Command::new("cmd").args(["/c", "mklink", "/J"]).arg(link).arg(target).output().unwrap().status.success();
    assert!(ok, "mklink /J {} {}", link.display(), target.display());
}

#[cfg(windows)]
#[test]
fn literal_segments_through_junctions_are_refused() {
    let base = tmp("junc");
    let env = Env::rooted(&base);
    let outside = base.join("Elsewhere");
    put(&outside.join("Cache\\precious.bin"), 10);
    let local = base.join("Users\\me\\AppData\\Local");
    // %LocalAppData%\Foo is a junction to a folder outside the allowed roots.
    junction(&local.join("Foo"), &outside);
    let ini = "[Foo]\nFileKey1=%LocalAppData%\\Foo\\Cache|*.*\n";
    let (targets, _) = winapp2::load_all(&env, Some(ini), &no_reg);
    let t = targets.iter().find(|t| t.id == "w2:Foo").expect("listed with the refused rule");
    assert!(t.rules.is_empty());
    assert_eq!(t.rejected.len(), 1, "{:?}", t.rejected);
    // A rule that slipped through (built before the link appeared) is refused again at clean time.
    let forged = winapp2::Target {
        id: t.id.clone(),
        name: t.name.clone(),
        category: t.category.clone(),
        source: t.source,
        warning: None,
        rules: vec![winapp2::Rule { dir: local.join("Foo\\Cache"), patterns: vec!["*.*".into()], recurse: false, remove_self: false }],
        excludes: vec![],
        rejected: vec![],
        ignored_registry: 0,
    };
    let r = files::run(&env, &[&forged], &opts(true, 0));
    assert_eq!(r["targets"][0]["refused"].as_array().unwrap().len(), 1);
    assert!(outside.join("Cache\\precious.bin").exists());

    // The temp root itself may be a junction (RAM disk): still cleaned.
    let ram = base.join("RamDisk");
    put(&ram.join("junk.tmp"), 7);
    age(&ram.join("junk.tmp"), 30);
    junction(&local.join("Temp"), &ram);
    let ini = "[Temp]\nFileKey1=%Temp%|*.*\n";
    let (targets, _) = winapp2::load_all(&env, Some(ini), &no_reg);
    let t = targets.iter().find(|t| t.id == "w2:Temp").unwrap();
    assert_eq!(t.rules.len(), 1, "{:?}", t.rejected);
    let r = files::run(&env, &[t], &opts(true, 0));
    assert_eq!(r["total"]["files"], 1);
    assert!(!ram.join("junk.tmp").exists());
    let _ = fs::remove_dir_all(&base);
}

#[cfg(windows)]
#[test]
fn recycle_orphans_found_and_removed_without_following_junctions() {
    use crate::recycle;
    let bin = tmp("bin");
    let outside = tmp("outside");
    put(&outside.join("keep.bin"), 64);
    // a normal item ($R + $I) and an orphan ($R alone) holding a junction to a folder outside the bin
    put(&bin.join("$RKEEP01.txt"), 10);
    put(&bin.join("$IKEEP01.txt"), 40);
    put(&bin.join("$RORPH01").join("romfs").join("a.bin"), 3000);
    put(&bin.join("$RORPH02.dat"), 500);
    let j = bin.join("$RORPH01").join("link");
    let st = std::process::Command::new("cmd").args(["/c", "mklink", "/J"]).arg(&j).arg(&outside).output().unwrap();
    assert!(st.status.success(), "mklink /J failed");
    // what comes in after the analysis is a new record; the content keeps the dates it had
    let record = fs::metadata(bin.join("$IKEEP01.txt")).unwrap().created().unwrap();
    assert!(recycle::newer_in(&bin, record - std::time::Duration::from_millis(1)) && !recycle::newer_in(&bin, record));
    let mut found = recycle::orphans_in(&bin);
    found.sort_by(|a, b| a.path.cmp(&b.path));
    let names: Vec<String> = found.iter().map(|o| o.path.file_name().unwrap().to_string_lossy().into_owned()).collect();
    assert_eq!(names, vec!["$RORPH01", "$RORPH02.dat"]);
    assert_eq!(found[0].bytes, 3000, "the junction target is not counted");
    assert_eq!(found[1].bytes, 500);
    for o in &found {
        assert!(recycle::remove_orphan(o));
    }
    assert!(recycle::orphans_in(&bin).is_empty());
    assert!(bin.join("$RKEEP01.txt").exists() && bin.join("$IKEEP01.txt").exists(), "items with a record stay");
    assert!(outside.join("keep.bin").exists(), "the junction target is untouched");
    let _ = fs::remove_dir_all(&bin);
    let _ = fs::remove_dir_all(&outside);
}

#[cfg(windows)]
#[test]
fn new_files_stay() {
    let base = tmp("age");
    let env = Env::rooted(&base);
    let local = base.join("Users\\me\\AppData\\Local");
    let temp = local.join("Temp");
    for (f, hours) in [("old.tmp", 30), ("setup\\new.tmp", 2), ("gone\\a.tmp", 30)] {
        put(&temp.join(f), 10);
        age(&temp.join(f), hours);
    }
    age(&temp.join("gone"), 30);
    // unpacked now, with the old date of change of the package
    put(&temp.join("unpacked.dll"), 10);
    fs::OpenOptions::new().write(true).open(temp.join("unpacked.dll")).unwrap().set_modified(SystemTime::now() - Duration::from_secs(90 * 86400)).unwrap();
    put(&local.join("App\\Cache\\seen.bin"), 10);
    let ini = "[T]\nFileKey1=%Temp%|*.*|RECURSE\n[C]\nFileKey1=%LocalAppData%\\App\\Cache|*.*|RECURSE\n";
    let (targets, _) = winapp2::load_all(&env, Some(ini), &no_reg);
    let own: Vec<_> = targets.iter().filter(|t| t.source == "winapp2").collect();
    let plan = opts(false, 0);
    let r = files::run(&env, &own, &plan);
    assert_eq!((r["total"]["files"].as_u64(), r["total"]["recent"].as_u64()), (Some(3), Some(2)), "{r}");
    // a cache file written after the analysis was not in it
    std::thread::sleep(Duration::from_millis(30));
    put(&local.join("App\\Cache\\later.bin"), 10);
    let r = files::run(&env, &own, &Opts { apply: true, at: plan.at, ..opts(true, 0) });
    assert_eq!((r["total"]["files"].as_u64(), r["total"]["recent"].as_u64()), (Some(3), Some(3)), "{r}");
    assert!(temp.join("setup\\new.tmp").exists() && temp.join("unpacked.dll").exists() && local.join("App\\Cache\\later.bin").exists());
    assert!(!temp.join("old.tmp").exists() && !temp.join("gone").exists() && !local.join("App\\Cache\\seen.bin").exists());
    // a stopped run deletes nothing more and says so
    let o = opts(true, 0);
    o.watch.cancel.store(true, Ordering::Relaxed);
    let r = files::run(&env, &own, &o);
    assert!(r["cancelled"] == true && r["total"]["files"] == 0 && local.join("App\\Cache\\later.bin").exists());
    let _ = fs::remove_dir_all(&base);
}

/// The dashboard shows how much the same folders hold: the same names stay, and so does a whole folder made today.
#[cfg(windows)]
#[test]
fn a_temp_folder_follows_the_rules_of_the_dashboard() {
    let base = tmp("agree");
    let env = Env::rooted(&base);
    let temp = base.join("Users\\me\\AppData\\Local\\Temp");
    for (f, bytes) in [("a.tmp", 1), ("old\\b.tmp", 2), ("vault\\c.tmp", 4), ("NVIDIA Corporation\\d", 8), ("amd.log", 16), ("unpacked\\old.dll", 32), ("old\\DXCache\\e", 64)] {
        put(&temp.join(f), bytes);
        age(&temp.join(f), 90 * 24);
    }
    for d in ["old\\DXCache", "old", "vault", "NVIDIA Corporation"] {
        age(&temp.join(d), 48);
    }
    let (targets, _) = winapp2::load_all(&env, None, &no_reg);
    let t = targets.iter().find(|t| t.id == "dh:user-temp").unwrap();
    assert_eq!(t.rules.len(), 1, "TMP is the same folder as TEMP");
    for apply in [false, true] {
        let r = files::run(&env, &[t], &opts(apply, 0));
        let n = |k: &str| r["total"][k].as_u64().unwrap();
        assert_eq!((n("files"), n("bytes"), n("protected"), n("recent")), (3, 7, 3, 1), "{r}");
    }
    let there = |f: &str| temp.join(f).exists();
    assert!(!there("a.tmp") && !there("vault") && there("NVIDIA Corporation\\d") && there("amd.log") && there("unpacked\\old.dll") && there("old\\DXCache\\e"));
    let _ = fs::remove_dir_all(&base);
}

/// Between looking at a folder and deleting in it, nobody can put a link in its place, nor in the place of one above it.
#[cfg(windows)]
#[test]
fn a_folder_being_cleaned_cannot_be_swapped() {
    let base = tmp("swap");
    let env = Env::rooted(&base);
    let local = base.join("Users\\me\\AppData\\Local");
    let (app, cache) = (local.join("App"), local.join("App\\Cache"));
    put(&cache.join("a"), 1);
    let held = files::hold_way(&env, &cache).unwrap();
    assert!(fs::rename(&app, local.join("Other")).is_err() && fs::rename(&cache, app.join("Other")).is_err());
    fs::write(cache.join("b.tmp"), "x").unwrap(); // the program that owns the folder goes on working in it
    fs::rename(cache.join("b.tmp"), cache.join("b")).unwrap();
    drop(held);
    fs::rename(&app, local.join("Other")).unwrap();
    junction(&app, &local.join("Other"));
    assert!(files::hold_way(&env, &cache).is_none());
    let _ = fs::remove_dir_all(&base);
}

#[test]
fn cookies_history_and_sessions_are_pointed_out() {
    let base = tmp("pers");
    let env = Env::rooted(&base);
    let user = base.join("Users\\me\\AppData\\Local\\Br\\User Data\\Default");
    put(&user.join("Network\\Cookies"), 10);
    put(&user.join("Sessions\\Tabs_1"), 10);
    put(&user.join("Cache\\x"), 10);
    let k = "%LocalAppData%\\Br\\User Data\\Default";
    let ini = format!("[Named]\nFileKey1={k}\\Network|Cookies*\n[Folder]\nFileKey1={k}\\Sessions|*.*\n[Broad]\nFileKey1={k}|*.*|RECURSE\n[Cache]\nFileKey1={k}\\Cache|*.*|RECURSE\n");
    let (targets, _) = winapp2::load_all(&env, Some(&ini), &no_reg);
    for (id, by_rule, found) in [("w2:Named", true, 1), ("w2:Folder", true, 1), ("w2:Broad", false, 2), ("w2:Cache", false, 0)] {
        let t = targets.iter().find(|t| t.id == id).unwrap();
        let r = files::run(&env, &[t], &opts(false, 0));
        assert_eq!((t.personal(), r["targets"][0]["personal"].as_u64()), (by_rule, Some(found)), "{id}");
    }
    let _ = fs::remove_dir_all(&base);
}

/// Each rule that comes with DarkHub, one by one, in a made-up Windows: what goes is what the page counted, to the byte, and what a
/// person needs beside it stays.
#[cfg(windows)]
#[test]
fn every_builtin_rule_in_a_whole_tree() {
    let base = tmp("whole");
    let env = Env::rooted(&base);
    let l = "Users\\me\\AppData\\Local";
    let mut goes: Vec<(&str, Vec<String>)> = vec![
        ("user-temp", [r"Temp\a.tmp", r"Temp\ação 日本\b"].iter().map(|f| format!("{l}\\{f}")).collect()),
        ("windows-temp", vec![r"Windows\Temp\x\y.log".into()]),
        ("wu-download", vec![r"Windows\SoftwareDistribution\Download\abc\kb.cab".into()]),
        ("crash-dumps", vec![r"Windows\Minidump\1.dmp".into(), format!("{l}\\CrashDumps\\game.exe.1.dmp"), r"Windows\LiveKernelReports\WATCHDOG\2.dmp".into()]),
        ("wer", vec![r"ProgramData\Microsoft\Windows\WER\ReportArchive\r\Report.wer".into(), r"ProgramData\Microsoft\Windows\WER\ReportQueue\q\Report.wer".into(), format!("{l}\\Microsoft\\Windows\\WER\\ReportArchive\\u\\Report.wer")]),
        ("thumbcache", vec![format!("{l}\\Microsoft\\Windows\\Explorer\\thumbcache_256.db"), format!("{l}\\Microsoft\\Windows\\Explorer\\iconcache_16.db")]),
        ("windows-logs", vec![r"Windows\Logs\CBS\CBS.log".into(), r"Windows\Logs\CBS\old.cab".into(), r"Windows\Logs\DISM\dism.log".into(), r"Windows\Logs\MoSetup\BlueBox.log".into()]),
        ("firefox-cache", ["cache2\\entries\\A", "startupCache\\s.bin"].iter().map(|f| format!("{l}\\Mozilla\\Firefox\\Profiles\\x.default\\{f}")).collect()),
        ("zen-cache", vec![format!("{l}\\zen\\Profiles\\x.default\\cache2\\entries\\A"), format!("{l}\\zen\\Profiles\\x.default\\startupCache\\s.bin")]),
    ];
    let mut stays: Vec<String> = [
        r"Windows\Minidump\notes.txt", r"Windows\Logs\CBS\keep.txt", r"Windows\SoftwareDistribution\DataStore\DataStore.edb", r"Windows\System32\drivers\a.sys", r"Users\me\Documents\tcc.docx", r"Users\me\Downloads\a.tmp", r"Users\me\Desktop\thumbcache_1.db",
    ].map(String::from).into();
    stays.extend([r"Microsoft\Windows\Explorer\ExplorerStartupLog.etl", r"NVIDIA\DXCache\s.bin", r"D3DSCache\s.val", r"Mozilla\Firefox\Profiles\x.default\places.sqlite", r"Programs\App\a.tmp"].map(|f| format!("{l}\\{f}")));
    for (id, dir) in [("chrome-cache", r"Google\Chrome"), ("edge-cache", r"Microsoft\Edge"), ("brave-cache", r"BraveSoftware\Brave-Browser")] {
        let user = |f: &str| format!("{l}\\{dir}\\User Data\\{f}");
        goes.push((id, vec![user(r"Default\Cache\Cache_Data\f_1"), user(r"Profile 2\Code Cache\js\a"), user(r"Default\GPUCache\data_0")]));
        stays.extend([r"Default\Login Data", r"Default\History", r"Default\Bookmarks", r"Default\Network\Cookies", r"Default\Local Storage\leveldb\1.ldb", r"Profile 2\Extensions\x\1\a.js", r"Local State"].map(user));
    }
    for (n, f) in goes.iter().flat_map(|g| &g.1).chain(&stays).enumerate() {
        put(&base.join(f), 100 + n);
        age(&base.join(f), 48);
    }
    // a folder made today stays whole in a Temp, and in what Windows Update is bringing
    for d in [format!("{l}\\Temp\\ação 日本"), r"Windows\Temp\x\y.log".into(), r"Windows\Temp\x".into(), r"Windows\SoftwareDistribution\Download\abc".into()] {
        age(&base.join(d), 48);
    }
    let (targets, _) = winapp2::load_all(&env, None, &no_reg);
    assert!(targets.iter().all(|t| t.rejected.is_empty()));
    let known: Vec<&str> = targets.iter().map(|t| t.id.trim_start_matches("dh:")).collect();
    assert!(known.iter().all(|id| goes.iter().any(|g| g.0 == *id)) && known.len() == goes.len(), "{known:?}");
    for (id, files) in &goes {
        let t = targets.iter().find(|t| t.id == format!("dh:{id}")).unwrap();
        let bytes: u64 = files.iter().map(|f| fs::metadata(base.join(f)).unwrap().len()).sum();
        for apply in [false, true] {
            let r = files::run(&env, &[t], &opts(apply, 0));
            assert_eq!((r["total"]["files"].as_u64(), r["total"]["bytes"].as_u64()), (Some(files.len() as u64), Some(bytes)), "{id} {apply}: {r}");
            assert!(files.iter().all(|f| base.join(f).exists() != apply), "{id}");
        }
        assert_eq!(files::run(&env, &[t], &opts(false, 0))["total"]["files"], 0, "{id}: nothing more to clean");
        // the others are as they were
        assert!(goes.iter().skip_while(|g| g.0 != *id).skip(1).flat_map(|g| &g.1).all(|f| base.join(f).exists()), "{id}");
    }
    assert!(stays.iter().all(|f| base.join(f).exists()), "{:?}", stays.iter().find(|f| !base.join(f).exists()));
    let _ = fs::remove_dir_all(&base);
}
