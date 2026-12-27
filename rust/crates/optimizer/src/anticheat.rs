//! Is there an anti-cheat in the game of this folder? Then nothing touches its process from outside: a changed priority may pass
//! for tampering. The same rules as in the library of games, which this crate does not know.
use std::path::Path;

fn folder(name: &str) -> bool {
    let n = name.to_lowercase();
    ["easyanticheat", "easyanticheat_eos", "battleye", "eac", "vanguard", "xigncode", "xigncode3", "nprotect", "gameguard", "anticheatexpert", "ricochet", "faceit", "punkbuster", "equ8"].contains(&n.as_str()) || n.contains("anticheat") || n.contains("anti-cheat")
}
/// Folders that hold many games: what is beside them says nothing about this one.
fn shelf(p: &Path) -> bool {
    let n = p.file_name().map(|n| n.to_string_lossy().to_lowercase()).unwrap_or_default();
    n.is_empty() || n.starts_with("program files") || n.contains("library") || ["common", "steamapps", "epic games", "gog games", "gog galaxy", "xboxgames", "games", "jogos", "users", "desktop", "downloads", "documents", "temp"].contains(&n.as_str()) || p.join("steamapps").is_dir()
}
/// These leave nothing in the folder of the game: the ones on VAC and, under Vanguard, all of Riot.
const KNOWN: [&str; 12] = ["counter-strike global offensive", "counter-strike 2", "dota 2 beta", "team fortress 2", "left 4 dead 2", "left 4 dead", "counter-strike source", "half-life", "half-life 2 deathmatch", "riot games", "valorant", "league of legends"];

fn look(dir: &Path, depth: u8, left: &mut u32) -> bool {
    let mut sub = vec![];
    for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let Some(n) = left.checked_sub(1) else { return false };
        *left = n;
        let (Ok(kind), n) = (e.file_type(), e.file_name().to_string_lossy().to_lowercase()) else { continue };
        if kind.is_dir() {
            if folder(&n) {
                return true;
            }
            sub.push(e.path());
        } else if n.starts_with("easyanticheat") || n == "start_protected_game.exe" {
            return true;
        }
    }
    depth > 0 && sub.iter().any(|s| look(s, depth - 1, left))
}

/// Reads up to twenty thousand names: not from a page.
pub fn near(dir: &Path) -> bool {
    let mut left = 20_000;
    if dir.ancestors().filter_map(Path::file_name).any(|n| KNOWN.contains(&n.to_string_lossy().to_lowercase().as_str())) || look(dir, 3, &mut left) {
        return true;
    }
    // `Game\Project\Binaries\Win64\game.exe`: the anti-cheat is in `Game`
    let up = dir.ancestors().find(|p| p.file_name().is_some_and(|n| n.eq_ignore_ascii_case("binaries"))).and_then(|b| b.parent()?.parent());
    up.is_some_and(|u| !shelf(u) && look(u, 2, &mut left)) || dir.ancestors().take(6).take_while(|p| !shelf(p)).any(|p| look(p, 0, &mut left))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn found_beside_the_game_and_not_beside_other_games() {
        let top = std::env::temp_dir().join(format!("dh-anticheat-{}", std::process::id()));
        let common = top.join(r"steamapps\common");
        let bin = common.join(r"Shooter\Shooter\Binaries\Win64");
        for d in [&bin, &common.join(r"Shooter\EasyAntiCheat"), &common.join(r"Quiet\bin"), &common.join(r"Counter-Strike Global Offensive\game\bin\win64")] {
            std::fs::create_dir_all(d).unwrap();
        }
        let found = [&bin, &common.join("Shooter"), &common.join(r"Quiet\bin"), &common.join(r"Counter-Strike Global Offensive\game\bin\win64")].map(|d| near(d));
        std::fs::write(common.join(r"Quiet\start_protected_game.exe"), b"").unwrap();
        let file = near(&common.join(r"Quiet\bin"));
        std::fs::remove_dir_all(&top).unwrap();
        assert_eq!((found, file), ([true, true, false, true], true));
        assert!(near(Path::new(r"D:\Riot Games\VALORANT\live\ShooterGame\Binaries\Win64")) && !near(Path::new(r"Z:\no\such\game")));
    }
}
