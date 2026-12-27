//! The priority that Windows itself gives to a program when it starts, by its name, also with DarkHub closed.
use crate::games;
use crate::reg::{self, Kept, Root, Want};

const BASE: &str = r"SOFTWARE\Microsoft\Windows NT\CurrentVersion\Image File Execution Options";
const FILE: &str = "tuning-priority";
/// 3 is "high". `IoPriority` stays out: nothing says that Windows takes a high one from here.
const VALUE: &str = "CpuPriorityClass";
const HIGH: u32 = 3;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Now {
    #[default]
    Off,
    /// Written here.
    On,
    /// It was so before DarkHub: a guide or another program did it.
    Theirs,
}

fn path(name: &str) -> String {
    format!(r"{BASE}\{name}\PerfOptions")
}
fn ours(k: &Kept) -> bool {
    let name = k.path.strip_prefix(BASE).and_then(|p| p.strip_prefix('\\')?.strip_suffix(r"\PerfOptions"));
    // the name alone: the folder does not matter to Windows here
    name.is_some_and(|n| !n.contains('\\') && games::refused(&format!(r"D:\{n}")).is_none()) && k.name == VALUE
}

pub fn read(root: &Root, exe: &str) -> Result<Now, String> {
    let p = path(games::file_name(exe));
    let high = root.get(&p, VALUE)?.as_ref().and_then(reg::number) == Some(u64::from(HIGH));
    let mine = reg::kept(FILE).iter().any(|k| k.path.eq_ignore_ascii_case(&p));
    Ok(match (high, mine) {
        (true, true) => Now::On,
        (true, false) => Now::Theirs,
        _ => Now::Off,
    })
}
/// Programs with the priority of DarkHub that are not in `games`: removed from the library, or in another folder.
pub fn left(root: &Root, games: &[games::Game]) -> Result<Vec<String>, String> {
    let mut l: Vec<String> = reg::kept(FILE).iter().filter(|k| ours(k)).filter_map(|k| k.path.rsplit('\\').nth(1).map(String::from)).filter(|n| !games.iter().any(|g| games::file_name(&g.exe).eq_ignore_ascii_case(n))).collect();
    l.sort();
    l.dedup();
    l.into_iter().filter_map(|n| match read(root, &n) { Ok(now) => (now == Now::On).then_some(Ok(n)), Err(e) => Some(Err(e)) }).collect()
}
/// The caller already asked about the anti-cheat; the name is checked here again.
pub fn set(root: &Root, exe: &str, on: bool) -> Result<(), String> {
    if games::refused(exe).is_some() {
        return Err("not a game".into());
    }
    let p = path(games::file_name(exe));
    if on {
        root.apply(FILE, &[Want { path: p, name: VALUE.into(), value: reg::dword(HIGH) }])
    } else {
        root.back(FILE, ours, |k| k.path.eq_ignore_ascii_case(&p))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn on_and_off_leaves_nothing_behind() {
        let _one = crate::testkit::alone();
        let root = Root::test("ifeo");
        let (game, held) = (r"D:\Games\My Game.exe", r"D:\Games\held.exe");
        assert_eq!(read(&root, game).unwrap(), Now::Off);
        set(&root, game, true).unwrap();
        assert_eq!(read(&root, r"E:\Other\my game.EXE").unwrap(), Now::On, "Windows goes by the name");
        assert_eq!(root.get(&path("My Game.exe"), VALUE).unwrap(), Some(reg::dword(3)));
        let there = games::Game { exe: r"E:\Other\my game.exe".into(), ..Default::default() };
        assert_eq!((left(&root, &[]).unwrap(), left(&root, &[there]).unwrap()), (vec!["My Game.exe".to_string()], vec![]));
        set(&root, game, false).unwrap();
        assert_eq!((read(&root, game).unwrap(), root.get(&path("My Game.exe"), VALUE).unwrap()), (Now::Off, None));
        assert!(reg::kept(FILE).is_empty());
        // a value of somebody else in the same key stays
        let other = "test-other";
        root.apply(other, &[Want { path: path("held.exe"), name: "PagePriority".into(), value: reg::dword(5) }]).unwrap();
        set(&root, held, true).unwrap();
        set(&root, held, false).unwrap();
        assert_eq!(root.get(&path("held.exe"), "PagePriority").unwrap(), Some(reg::dword(5)));
        assert!(set(&root, r"D:\x\csrss.exe", true).is_err() && set(&root, "game.exe", true).is_err());
        root.delete();
    }
    #[test]
    fn a_changed_file_cannot_point_elsewhere() {
        let k = |p: &str, n: &str| Kept { path: p.into(), name: n.into(), ..Default::default() };
        assert!(ours(&k(&path("game.exe"), VALUE)));
        for (p, n) in [(path("lsass.exe"), VALUE), (path(r"a.exe\b.exe"), VALUE), (path("game.exe"), "Debugger"), (r"SYSTEM\Setup".into(), VALUE)] {
            assert!(!ours(&k(&p, n)), "{p} {n}");
        }
    }
}
