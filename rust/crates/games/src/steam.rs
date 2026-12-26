//! What Steam keeps on this PC: its libraries, how long each game was played, its pictures and which game is open.
//! Read only. The numbers of the accounts never leave this file.
use crate::fsx;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use winreg::RegKey;
use winreg::enums::*;

/// A text file of Valve (`"key" "value"`, `"key" { … }`) as a tree. The same id is in several of its blocks, so the way
/// to a value matters.
#[derive(Default, Debug)]
pub struct Node {
    pub text: String,
    pub kids: Vec<(String, Node)>,
}
impl Node {
    /// What was understood, also of a file cut in the middle.
    pub fn parse(s: &str) -> Self {
        let mut open = vec![(String::new(), Self::default())];
        let mut key: Option<String> = None;
        let mut c = s.chars().peekable();
        while let Some(x) = c.next() {
            match x {
                '"' => {
                    let mut t = String::new();
                    while let Some(x) = c.next() {
                        match x {
                            '"' => break,
                            '\\' if matches!(c.peek(), Some('\\' | '"')) => t.extend(c.next()),
                            x => t.push(x),
                        }
                    }
                    match key.take() {
                        None => key = Some(t),
                        Some(k) => open.last_mut().expect("the root stays").1.kids.push((k, Self { text: t, kids: vec![] })),
                    }
                }
                '{' if open.len() < 64 => open.push((key.take().unwrap_or_default(), Self::default())),
                '}' if open.len() > 1 => {
                    let done = open.pop().expect("checked");
                    open.last_mut().expect("the root stays").1.kids.push(done);
                    key = None;
                }
                '/' if c.peek() == Some(&'/') => while c.next().is_some_and(|x| x != '\n') {},
                _ => {}
            }
        }
        while open.len() > 1 {
            let done = open.pop().expect("checked");
            open.last_mut().expect("the root stays").1.kids.push(done);
        }
        open.pop().expect("the root stays").1
    }
    /// Upper and lower case do not matter to Steam: the same file has `apps` on one account and `Apps` on another.
    pub fn at(&self, way: &[&str]) -> Option<&Self> {
        way.iter().try_fold(self, |n, k| n.kids.iter().find(|x| x.0.eq_ignore_ascii_case(k)).map(|x| &x.1))
    }
    pub fn text(&self, key: &str) -> &str {
        self.at(&[key]).map_or("", |n| &n.text)
    }
    pub fn num(&self, key: &str) -> u64 {
        self.text(key).trim().parse().unwrap_or(0)
    }
}

fn reg<T: winreg::types::FromRegValue>(root: winreg::HKEY, key: &str, name: &str) -> Option<T> {
    RegKey::predef(root).open_subkey(key).ok()?.get_value(name).ok()
}
const KEY: &str = r"Software\Valve\Steam";

/// Folders where Steam itself may be, best first, with the capitals they have on the disk: the registry has none.
fn roots() -> Vec<PathBuf> {
    let main = [reg::<String>(HKEY_CURRENT_USER, KEY, "SteamPath"), reg(HKEY_LOCAL_MACHINE, r"SOFTWARE\WOW6432Node\Valve\Steam", "InstallPath"), Some(r"C:\Program Files (x86)\Steam".into())];
    main.into_iter().flatten().map(|m| as_on_disk(m.replace('/', "\\").into())).collect()
}
fn as_on_disk(p: PathBuf) -> PathBuf {
    let real = std::fs::canonicalize(&p).ok().and_then(|r| Some(PathBuf::from(r.to_str()?.strip_prefix(r"\\?\")?)));
    real.filter(|r| fsx::key(r) == fsx::key(&p)).unwrap_or(p) // not where a link leads
}
/// Where Steam is installed.
pub fn root() -> Option<PathBuf> {
    roots().into_iter().find(|r| r.is_absolute() && r.is_dir())
}
pub fn exe() -> Option<PathBuf> {
    root().map(|r| r.join("steam.exe")).filter(|e| e.is_file())
}

pub fn libraries() -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = vec![];
    let mut add = |p: PathBuf| {
        if p.is_absolute() && p.join("steamapps").is_dir() && !v.iter().any(|x| fsx::key(x) == fsx::key(&p)) {
            v.push(p);
        }
    };
    for m in roots() {
        let f = Node::parse(&std::fs::read_to_string(m.join(r"steamapps\libraryfolders.vdf")).unwrap_or_default());
        add(m);
        for (_, l) in f.kids.first().map_or(&[][..], |f| &f.1.kids) {
            // before 2021 the folder itself was the value
            let p = if l.kids.is_empty() { &l.text } else { l.text("path") };
            add(p.into());
        }
    }
    v
}

/// How long a game was played, as Steam counts it.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Played {
    pub seconds: u64,
    /// Milliseconds since 1970.
    pub last: i64,
    /// By another account that uses Steam on this PC, not the one that is in now.
    pub other: bool,
}

/// Hours of one account, by game id.
fn hours(localconfig: &str) -> HashMap<String, (u64, i64)> {
    let f = Node::parse(localconfig);
    let Some(apps) = f.at(&["UserLocalConfigStore", "Software", "Valve", "Steam", "apps"]) else { return HashMap::new() };
    apps.kids.iter().map(|(id, n)| (id.clone(), (n.num("Playtime") * 60, n.num("LastPlayed") as i64 * 1000))).filter(|x| x.1.0 > 0 || x.1.1 > 0).collect()
}
/// One line for each game: of the account that played it last. The hours of two people are never added.
fn merge(accounts: Vec<(bool, HashMap<String, (u64, i64)>)>) -> HashMap<String, Played> {
    let mut all: HashMap<String, Played> = HashMap::new();
    for (mine, games) in accounts {
        for (id, (seconds, last)) in games {
            let p = Played { seconds, last, other: !mine };
            let was = all.entry(id).or_insert(p);
            if (p.last, p.seconds) > (was.last, was.seconds) {
                *was = p;
            }
        }
    }
    all
}
/// Folder in `userdata` of the account in use now, or of the last one when Steam is closed.
fn account(root: &Path) -> Option<String> {
    if let Some(a) = reg::<u32>(HKEY_CURRENT_USER, r"Software\Valve\Steam\ActiveProcess", "ActiveUser").filter(|a| *a > 0) {
        return Some(a.to_string());
    }
    last_account(&std::fs::read_to_string(root.join(r"config\loginusers.vdf")).ok()?)
}
fn last_account(loginusers: &str) -> Option<String> {
    let f = Node::parse(loginusers);
    let (id, _) = f.at(&["users"])?.kids.iter().find(|u| u.1.num("MostRecent") == 1)?;
    // the long id of an account is this number plus the short one, which names the folder
    Some(id.parse::<u64>().ok()?.checked_sub(76_561_197_960_265_728)?.to_string())
}
pub fn played() -> HashMap<String, Played> {
    let Some(root) = root() else { return HashMap::new() };
    let mine = account(&root);
    let Ok(d) = std::fs::read_dir(root.join("userdata")) else { return HashMap::new() };
    merge(d.flatten().filter_map(|e| {
        let text = std::fs::read(e.path().join(r"config\localconfig.vdf")).ok()?;
        Some((mine.is_none() || mine.as_deref() == e.file_name().to_str(), hours(&String::from_utf8_lossy(&text))))
    }).collect())
}

/// Is this game open? Steam says so itself, also while the game's own launcher is on the screen.
pub fn running(id: &str) -> bool {
    reg::<u32>(HKEY_CURRENT_USER, KEY, "RunningAppID").is_some_and(|n| n > 0 && n.to_string() == id) || reg::<u32>(HKEY_CURRENT_USER, &format!(r"{KEY}\Apps\{id}"), "Running") == Some(1)
}

/// A picture Steam keeps of the game, by its exact names, best first: in the game's folder or in one more, whose name
/// says what it holds. Older Steam put the number of the game before the name.
pub fn picture(root: &Path, id: &str, names: &[&str]) -> Option<PathBuf> {
    if id.is_empty() || !id.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let all = root.join(r"appcache\librarycache");
    let dir = all.join(id);
    let mut dirs = vec![dir.clone()];
    dirs.extend(std::fs::read_dir(&dir).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| p.is_dir()));
    let when = |f: &PathBuf| std::fs::metadata(f).and_then(|m| m.modified()).ok();
    // a game that changed its art leaves the old one beside the new
    names.iter().find_map(|n| dirs.iter().map(|d| d.join(n)).chain([all.join(format!("{id}_{n}"))]).filter(|f| f.is_file()).max_by_key(when))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fsx::temp;

    #[test]
    fn a_nested_file_is_a_tree() {
        let f = Node::parse("// made by hand\n\"libraryfolders\"\n{\n\t\"0\"\n\t{\n\t\t\"path\"\t\t\"D:\\\\Steam \\\"x\\\"\"\n\t\t\"apps\"\n\t\t{\n\t\t\t\"620\"\t\t\"1\"\n\t\t}\n\t}\n\t\"contentstatsid\"\t\t\"-5\"\n}");
        assert_eq!(f.at(&["LibraryFolders", "0"]).unwrap().text("path"), "D:\\Steam \"x\"");
        assert_eq!(f.at(&["libraryfolders", "0", "apps", "620"]).unwrap().text, "1");
        assert!(f.at(&["libraryfolders", "1"]).is_none());
        // a single slash is part of the text, as Steam reads it
        assert_eq!(Node::parse(r#""p" "C:\new""#).text("p"), r"C:\new");
    }
    #[test]
    fn a_cut_or_broken_file_keeps_what_was_read() {
        let f = Node::parse("\"a\"\n{\n\"b\" \"1\"\n\"c\"\n{\n\"d\" \"2");
        assert_eq!((f.at(&["a"]).unwrap().num("b"), f.at(&["a", "c", "d"]).unwrap().text.as_str()), (1, "2"));
        assert!(Node::parse("}}}\"x\"").kids.is_empty());
        Node::parse(&"{".repeat(1_000_000));
    }
    const ONE: &str = r#""UserLocalConfigStore"
{
	"Software"
	{
		"Valve"
		{
			"Steam"
			{
				"apps"
				{
					"1091500"
					{
						"LastPlayed"		"1797090844"
						"Playtime"		"6006"
						"cloud"
						{
							"last_sync_state"		"synchronized"
						}
						"Playtime2wks"		"104"
					}
					"620"
					{
						"LastPlayed"		"10"
						"Playtime"		"5"
					}
					"7"
					{
						"cloud"
						{
						}
					}
				}
			}
		}
	}
	"apptickets"
	{
		"1091500"		"0a00"
	}
}"#;
    #[test]
    fn hours_are_of_the_account_that_played_last() {
        let one = hours(ONE);
        assert_eq!((one.len(), one["1091500"]), (2, (360_360, 1_797_090_844_000)));
        let two = hours(&ONE.replace("\"apps\"", "\"Apps\"").replace("1797090844", "1").replace("\"10\"", "\"20\""));
        let all = merge(vec![(false, one), (true, two)]);
        assert_eq!(all["1091500"], Played { seconds: 360_360, last: 1_797_090_844_000, other: true });
        assert_eq!(all["620"], Played { seconds: 300, last: 20_000, other: false });
        assert_eq!(last_account("\"users\"\n{\n\"76561197960265730\"\n{\n\"MostRecent\" \"0\"\n}\n\"76561197960265799\"\n{\n\"mostrecent\" \"1\"\n}\n}").as_deref(), Some("71"));
    }
    #[test]
    fn pictures_by_their_names_also_one_folder_deeper() {
        let d = temp("steam-art");
        assert_eq!([r"c:\windows", r"c:\nOne"].map(|p| as_on_disk(p.into()).display().to_string()), [r"C:\Windows", r"c:\nOne"]);
        let c = d.join(r"appcache\librarycache");
        std::fs::create_dir_all(c.join(r"620\abc")).unwrap();
        std::fs::write(c.join(r"620\abc\library_hero.jpg"), b"x").unwrap();
        std::fs::write(c.join(r"620\logo.png"), b"x").unwrap();
        std::fs::write(c.join(r"620\0123456789.jpg"), b"x").unwrap();
        std::fs::write(c.join("7_library_600x900.jpg"), b"x").unwrap();
        let get = |id: &str, n: &[&str]| picture(&d, id, n);
        assert_eq!(get("620", &["library_hero.jpg"]).unwrap(), c.join(r"620\abc\library_hero.jpg"));
        assert_eq!(get("620", &["nope.jpg", "logo.png"]).unwrap(), c.join(r"620\logo.png"));
        assert_eq!(get("7", &["library_600x900.jpg"]).unwrap(), c.join("7_library_600x900.jpg"));
        assert!(get("620", &["library_capsule.jpg"]).is_none() && get("", &["logo.png"]).is_none() && get(r"..\620", &["logo.png"]).is_none());
        std::fs::remove_dir_all(d).unwrap();
    }
}
