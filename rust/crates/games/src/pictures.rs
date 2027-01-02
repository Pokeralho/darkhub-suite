//! The picture of each game, found once by DarkHub and written to `game-pictures.json` for the desktop to read.
use crate::art::Kind;
use crate::library::{self, Game, Library};
use crate::{covers, launch};
use desk_model::games::{PICTURES, Picture, Pictures};
use dh_core::{settings, work};
use std::collections::VecDeque;
use std::path::Path;
use std::sync::{Arc, Once};
use std::time::{Duration, Instant};

/// The files of this PC that show a game: its cover, and the icon that stands for it without one.
fn of(g: &Game) -> Picture {
    let file = |k| covers::local(g, k).map(|p| p.display().to_string()).unwrap_or_default();
    Picture { cover: file(Kind::Cover), icon: file(Kind::Icon) }
}
/// Of the games that can be on a screen.
fn resolve(l: &Library) -> Pictures {
    Pictures { games: l.games.iter().filter(|g| !g.hidden && !g.shop.gone).map(|g| (g.id.clone(), of(g))).collect() }
}
/// Only when it says something else than `last`, what the file holds.
fn write(file: &Path, p: &Pictures, last: &mut Vec<u8>) {
    let Ok(b) = serde_json::to_vec(p) else { return };
    if b != *last && settings::write_atomic(file, &b).is_ok() {
        *last = b;
    }
}

/// Starts looking, once, for as long as DarkHub runs. Not in a test: it would go to the store.
pub fn start() {
    static ONCE: Once = Once::new();
    if !settings::testing() {
        ONCE.call_once(|| _ = std::thread::spawn(run));
    }
}
/// Only what is in the library: the stores of this PC are read by the library page.
fn run() {
    work::quiet();
    let file = settings::data_dir().join(PICTURES);
    let mut written = std::fs::read(&file).unwrap_or_default();
    // held, so that another library never comes at the same address
    let mut seen: Option<(Arc<Library>, Instant)> = None;
    let mut found = Pictures::default();
    let mut coverless: VecDeque<String> = VecDeque::new();
    let mut rest = Instant::now();
    loop {
        // now and then also without a change: Steam may have brought art, a disk may be back
        if let Ok(l) = library::get()
            && !seen.as_ref().is_some_and(|(was, at)| Arc::ptr_eq(was, &l) && at.elapsed() < Duration::from_secs(600))
        {
            found = resolve(&l);
            write(&file, &found, &mut written);
            coverless = found.games.iter().filter(|(_, p)| p.cover.is_empty()).map(|(id, _)| id.clone()).collect();
            seen = Some((l, Instant::now()));
        }
        let free = rest <= Instant::now() && launch::now().is_none();
        if free && let Some((l, _)) = &seen && let Some(id) = coverless.pop_front() && let Some(g) = l.get(&id) {
            // the library page may have brought it meanwhile
            let cover = covers::local(g, Kind::Cover).or_else(|| covers::may_be_online(g, Kind::Cover).then(|| covers::fetch(g, Kind::Cover)).flatten());
            match cover {
                Some(f) => {
                    found.games.entry(id).or_default().cover = f.display().to_string();
                    write(&file, &found, &mut written);
                }
                // no answer was kept: nobody is there, so nothing is asked for a while
                None if covers::may_be_online(g, Kind::Cover) => {
                    coverless.push_back(id);
                    rest = Instant::now() + Duration::from_secs(900);
                }
                None => {}
            }
        }
        let busy = !coverless.is_empty() && rest <= Instant::now();
        std::thread::sleep(Duration::from_secs(if busy { 2 } else { 6 }));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fsx::temp;
    use crate::library::Shop;

    fn game(dir: &Path, name: &str, store: &str) -> Game {
        let exe = dir.join(format!("{name}.exe"));
        std::fs::write(&exe, b"x").unwrap();
        Game { id: name.into(), store: store.into(), ..Game::from_exe(name, &exe) }
    }
    #[test]
    fn a_game_of_any_store_without_a_cover_has_its_icon() {
        let d = temp("pictures-icon");
        for store in ["Steam", "Epic", "GOG", "Xbox", "Riot", "Ubisoft", "EA", "Battle.net", ""] {
            let g = game(&d, &format!("No cover anywhere {store}"), store);
            let p = of(&g);
            assert_eq!((p.cover.as_str(), p.icon.as_str()), ("", g.exe_path.as_str()), "{store}");
        }
        // the icon that the store left comes before the one of the program
        let ico = d.join("riot.ico");
        std::fs::write(&ico, b"x").unwrap();
        let mut g = game(&d, "No cover anywhere with an ico", "Riot");
        g.shop.icon = ico.display().to_string();
        assert_eq!(of(&g).icon, g.shop.icon);
        // nothing is invented for files that are not there
        g.shop.icon = d.join("gone.ico").display().to_string();
        g.exe_path = d.join("gone.exe").display().to_string();
        assert_eq!(of(&g), Picture::default());
        let _ = std::fs::remove_dir_all(d);
    }
    #[test]
    fn a_cover_wins_and_games_out_of_sight_are_skipped() {
        let d = temp("pictures-cover");
        let art = d.join("art.png");
        std::fs::write(&art, b"x").unwrap();
        let mut with = game(&d, "With a cover of the person", "GOG");
        with.cover_path = art.display().to_string();
        let mut hidden = game(&d, "Hidden one", "Epic");
        hidden.hidden = true;
        let mut gone = game(&d, "Gone one", "Xbox");
        gone.shop = Shop { gone: true, ..Default::default() };
        let l = Library { games: vec![with.clone(), hidden, gone], ..Default::default() };
        let p = resolve(&l);
        assert_eq!(p.games.keys().collect::<Vec<_>>(), [&with.id]);
        assert_eq!((p.games[&with.id].cover.as_str(), p.games[&with.id].icon.as_str()), (with.cover_path.as_str(), with.exe_path.as_str()));
        let (file, mut last) = (d.join(PICTURES), vec![]);
        write(&file, &p, &mut last);
        assert_eq!(serde_json::from_slice::<Pictures>(&std::fs::read(&file).unwrap()).unwrap(), p);
        // the same again does not touch the file
        std::fs::remove_file(&file).unwrap();
        write(&file, &p, &mut last);
        assert!(!file.exists());
        let _ = std::fs::remove_dir_all(d);
    }
}
