//! The decisions of the desktop, without the desktop: what to show, who covers it, when to give up.
use crate::files::{Config, Mode, Show, Why};
use crate::theme::Theme;

/// How the PC is now.
#[derive(Clone, Copy, Debug, Default)]
pub struct Now {
    pub game: bool,
    pub away: bool,
    pub battery: bool,
    pub contrast: bool,
    pub remote: bool,
    pub calm: bool,
    /// The card draws without being felt (`Power::takes`).
    pub fits: bool,
    /// No driver of a graphics card: the processor would draw everything.
    pub soft: bool,
    /// A place behind the icons.
    pub place: bool,
    /// The video to play is on the disk.
    pub video: bool,
}
pub fn show(c: &Config, t: &Theme, n: Now) -> Show {
    let still = |yes: bool, w| yes.then_some(Show::Still(w));
    let stop = still(n.game, Why::Game)
        .or(still(n.away, Why::Away))
        .or(still(!n.place, Why::NoPlace))
        .or(still(n.contrast && t.still_when("highContrast"), Why::Contrast))
        .or(still(n.remote && t.still_when("remoteSession"), Why::Remote))
        .or(still(n.battery && !c.battery && t.still_when("battery"), Why::Battery))
        // what the person chose here by hand is worth more than what they told Windows in general
        .or(still(n.calm && c.mode == Mode::Auto && c.video.is_none(), Why::Calm))
        .or(still(n.soft && c.mode == Mode::Auto && c.video.is_none(), Why::NoCard))
        .or(still(c.mode == Mode::Still, Why::Asked))
        .or(still(!n.fits && c.mode == Mode::Auto && c.video.is_none(), Why::Slow));
    stop.unwrap_or(match wants_video(c) {
        true if n.video => Show::Video,
        true => Show::Still(Why::Baking),
        false => Show::Live,
    })
}
/// Is it a video that plays, and not the drawing itself? Only when the person asks: a video is drawn over the whole screen, and
/// takes three times the card and twice the memory of a drawing of which a part moves.
pub fn wants_video(c: &Config) -> bool {
    c.video.is_some() || c.mode == Mode::Baked
}

pub type Rect = [i32; 4];
fn holds(a: Rect, b: Rect) -> bool {
    a[0] <= b[0] && a[1] <= b[1] && a[2] >= b[2] && a[3] >= b[3]
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Cover {
    #[default]
    Open,
    /// A maximised window: nothing of the picture is seen.
    Covered,
    /// A window over the whole monitor, the place of the taskbar too.
    Full,
}
/// Which of the `old` places each of the `new` ones takes: the same one, or else one of the same size. Each is taken once.
pub fn fit(old: &[Rect], new: &[Rect]) -> Vec<Option<usize>> {
    let size = |r: &Rect| (r[2] - r[0], r[3] - r[1]);
    let mut all: Vec<Option<usize>> = new.iter().map(|n| old.iter().position(|o| o == n)).collect();
    for (k, n) in new.iter().enumerate() {
        if all[k].is_none() {
            all[k] = (0..old.len()).find(|i| size(&old[*i]) == size(n) && !all.contains(&Some(*i)));
        }
    }
    all
}
/// A window as it is on the screen.
#[derive(Clone, Copy, Debug, Default)]
pub struct Seen {
    pub at: Rect,
    /// Its program: what a window opens over itself does not put it behind.
    pub of: u32,
    /// Stays over the others without being used: a counter, a call, a small video.
    pub loose: bool,
}
/// Who covers a monitor, and which of `windows` has all of it. They come from the front to the back, down to the desktop.
/// Only who is in front has the monitor: a game behind another window, or behind the desktop, does not take the bar away.
/// `screen`: the whole monitor and what the taskbar leaves of it.
pub fn cover(screen: Rect, work: Rect, windows: &[Seen]) -> (Cover, Option<usize>) {
    let (mut c, mut before) = (Cover::Open, vec![]);
    for (n, w) in windows.iter().enumerate() {
        if holds(w.at, screen) {
            return if before.iter().all(|p| *p == w.of) { (Cover::Full, Some(n)) } else { (Cover::Covered, None) };
        }
        if w.loose {
            continue;
        }
        if holds(w.at, work) {
            c = Cover::Covered;
        }
        // the edge of a window of the monitor beside is not on this one
        let on = |a: usize| w.at[a + 2].min(screen[a + 2]) - w.at[a].max(screen[a]);
        if on(0) >= 48 && on(1) >= 48 {
            before.push(w.of);
        }
    }
    (c, None)
}

/// What Windows shows while the person goes from one window to another (Alt+Tab, Win+Tab). It may take less than the whole monitor.
pub fn switching(class: &str) -> bool {
    ["XamlExplorerHostIslandWindow", "MultitaskingViewFrame", "TaskSwitcherWnd", "TaskSwitcherOverlayWnd", "ForegroundStaging"].contains(&class)
}
/// Of a window over all the others that has a whole monitor: is it there only for a moment? By its class and its program.
pub fn passing(class: &str, exe: &str) -> bool {
    let name = exe.rsplit(['\\', '/']).next().unwrap_or("").to_lowercase();
    class == "DarkHubShotArea" || switching(class)
        || ["explorer.exe", "snippingtool.exe", "screenclippinghost.exe", "sharex.exe", "lightshot.exe", "greenshot.exe", "flameshot.exe", "snipaste.exe", "powertoys.measuretoolui.exe", "powertoys.colorpickerui.exe", "powertoys.powerocr.exe"].contains(&name.as_str())
}

/// Folders where games live. Windows has a list of its own too, the one of its Game Bar, which the engine reads.
pub fn in_game_folder(exe: &str) -> bool {
    let low = exe.to_lowercase().replace('/', "\\");
    [r"\steamapps\common\", r"\epic games\", r"\xboxgames\", r"\riot games\", r"\gog galaxy\games\", r"\gog games\", r"\ubisoft game launcher\games\", r"\ea games\", r"\roblox\versions\"].iter().any(|d| low.contains(d))
        // programs that live there without being games
        && ![r"\wallpaper_engine\", r"\epic games\launcher\", r"\riot games\riot client\", r"\soundpad\", r"\obs studio\", r"\blender\"].iter().any(|d| low.contains(d))
}
/// Programs that fill a monitor and that the list of Windows sometimes takes for a game.
pub fn never_a_game(exe: &str) -> bool {
    let name = exe.rsplit(['\\', '/']).next().unwrap_or("").to_lowercase();
    ["chrome.exe", "msedge.exe", "firefox.exe", "brave.exe", "opera.exe", "vivaldi.exe", "vlc.exe", "mpv.exe", "mpc-hc64.exe", "mpc-be64.exe", "potplayermini64.exe", "discord.exe", "spotify.exe", "obs64.exe", "explorer.exe", "powerpnt.exe", "darkhub.exe"].contains(&name.as_str())
}

/// A game that flashes to the desktop and back must not start and stop the scene each time.
#[derive(Debug, Default)]
pub struct Steady {
    on: bool,
    away: u32,
}
impl Steady {
    /// On at once, off after `wait` looks in a row.
    pub fn see(&mut self, now: bool, wait: u32) -> bool {
        self.away = if now { 0 } else { self.away + 1 };
        self.on = now || self.on && self.away < wait;
        self.on
    }
}

/// Three falls in a minute: it is not going to work, and trying again for ever would be worse.
#[derive(Debug, Default)]
pub struct Falls(Vec<f64>);
impl Falls {
    /// `now` in seconds. True: give up.
    pub fn add(&mut self, now: f64) -> bool {
        self.0.retain(|t| now - t < 60.0);
        self.0.push(now);
        self.0.len() >= 3
    }
}

/// How the windows of the desktop are, after asking for the place behind the icons.
#[derive(Clone, Copy, Debug, Default)]
pub struct Shape {
    pub raised: bool,
    pub icons_in_desk: bool,
    pub worker_after_icons: bool,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Behind {
    /// Windows 11 24H2 and later: a layered window among the ones of the desktop, right under the icons.
    UnderIcons,
    /// Windows 10 and the first ones of 11: a plain window inside the WorkerW after the icons.
    InWorker,
    /// Not known: only the still picture, with the official function.
    Still,
}
/// By the shape and never by the number of the version: an update changes the first without a new second.
pub fn behind(s: Shape) -> Behind {
    match s {
        Shape { raised: true, icons_in_desk: true, .. } => Behind::UnderIcons,
        Shape { raised: false, worker_after_icons: true, .. } => Behind::InWorker,
        _ => Behind::Still,
    }
}

/// The numbers the shader reads (`struct Desk`), in its order.
#[derive(Clone, Copy, Debug)]
pub struct Moment {
    pub time: f32,
    pub hour: f32,
    pub woke: f32,
    pub bass: f32,
    pub treble: f32,
    /// How loud each part of the sound is, from low to high.
    pub bands: [f32; BANDS],
}
pub const BANDS: usize = 48;
impl Moment {
    pub fn heard(&mut self, bands: &[f32; BANDS]) {
        let mean = |b: &[f32]| b.iter().sum::<f32>() / b.len() as f32;
        (self.bass, self.treble, self.bands) = (mean(&bands[..8]), mean(&bands[28..]), *bands);
    }
}
/// How awake the drawing is with nothing playing.
pub const REST: f32 = 0.5;
/// The hour of the mark of DarkHub, for a drawing that cannot follow the clock: a video, a still picture.
pub const MARK: Moment = Moment { time: 0.0, hour: 10.15, woke: REST, bass: 0.0, treble: 0.0, bands: [0.0; BANDS] };
pub const UNIFORM: usize = 24 + BANDS;
pub fn uniform(t: &Theme, [w, h]: [u32; 2], m: Moment) -> [f32; UNIFORM] {
    let p = &t.wallpaper.place;
    let at = if w >= h { p.landscape } else { p.portrait };
    let period = t.wallpaper.live.period;
    let mut u = [0.0; UNIFORM];
    u[..12].copy_from_slice(&[w as f32, h as f32, at[0], at[1], m.time.rem_euclid(period), period, m.hour, m.woke, m.bass, m.treble, p.radius, 1.0]);
    for (to, name) in u[12..24].chunks_exact_mut(4).zip(["ground", "corona", "iris"]) {
        to[..3].copy_from_slice(&t.colour(name).map_or([0.0; 3], crate::colour::Colour::linear));
        to[3] = 1.0;
    }
    for (to, b) in u[24..].iter_mut().zip(m.bands) {
        *to = (b * t.wallpaper.live.lines).min(1.0);
    }
    u
}
/// The only part of the screen that changes, in pixels, when the theme says so.
pub fn moving(t: &Theme, [w, h]: [u32; 2]) -> Option<Rect> {
    let (p, reach) = (&t.wallpaper.place, t.wallpaper.live.reach);
    let at = if w >= h { p.landscape } else { p.portrait };
    let r = reach * w.min(h) as f32;
    let side = |c: f32, all: u32| (((c * all as f32 - r).floor() as i32).clamp(0, all as i32), ((c * all as f32 + r).ceil() as i32).clamp(0, all as i32));
    let ((l, rr), (t, b)) = (side(at[0], w), side(at[1], h));
    (reach > 0.0 && l < rr && t < b).then_some([l, t, rr, b])
}
/// The part of a video that fills a screen without bands and without stretching: how much of its width and height is seen.
pub fn fill(video: [u32; 2], screen: [u32; 2]) -> [f32; 2] {
    let shape = |[w, h]: [u32; 2]| w.max(1) as f32 / h.max(1) as f32;
    let k = shape(screen) / shape(video);
    if k < 1.0 { [k, 1.0] } else { [1.0, 1.0 / k] }
}
/// A name for what was made from these things: another drawing, colour or size is another file (FNV-1a).
pub fn key<'a>(parts: impl IntoIterator<Item = &'a [u8]>) -> String {
    let mut h = 0xcbf2_9ce4_8422_2325u64;
    for p in parts {
        for b in p.iter().chain(&[0xFF]) {
            h = (h ^ u64::from(*b)).wrapping_mul(0x0100_0000_01b3);
        }
    }
    format!("{h:016x}")
}
/// Sound of 0..1 as the drawing wants it: up at once, down slowly. `dt` in seconds.
pub fn follow(was: f32, now: f32, dt: f32, fall: f32) -> f32 {
    if now >= was { was + (now - was) * (dt * 18.0).min(1.0) } else { was + (now - was) * (dt / fall).min(1.0) }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn theme() -> Theme {
        Theme::read(include_str!("../../themes/pokeralho.eclipse/darkhub-theme.json")).unwrap()
    }
    #[test]
    fn a_layer_for_a_moment_is_not_a_full_screen() {
        assert!(passing("DarkHubShotArea", "") && passing("XamlExplorerHostIslandWindow", r"C:\Windows\explorer.exe") && passing("x", r"C:\Program Files\WindowsApps\a\SnippingTool\SnippingTool.exe"));
        assert!(switching("XamlExplorerHostIslandWindow") && !switching("CabinetWClass") && !switching("DarkHubShotArea"));
        assert!(!passing("UnityWndClass", r"D:\Games\game.exe") && !passing("Chrome_WidgetWin_1", r"C:\chrome.exe"));
    }
    #[test]
    fn what_is_shown() {
        let t = theme();
        let good = Now { fits: true, place: true, ..Default::default() };
        let c = Config::default();
        let s = |c: &Config, n| show(c, &t, n);
        assert_eq!(s(&c, good), Show::Live);
        // a card that cannot is left alone, unless the person asks
        assert_eq!(s(&c, Now { fits: false, video: true, ..good }), Show::Still(Why::Slow));
        assert_eq!(s(&Config { mode: Mode::Live, ..c.clone() }, Now { fits: false, ..good }), Show::Live);
        assert_eq!(s(&Config { mode: Mode::Baked, ..c.clone() }, Now { fits: false, ..good }), Show::Still(Why::Baking));
        assert_eq!(s(&Config { mode: Mode::Baked, ..c.clone() }, Now { video: true, ..good }), Show::Video);
        assert_eq!(s(&Config { video: Some("a.mp4".into()), mode: Mode::Live, ..c.clone() }, Now { video: true, ..good }), Show::Video);
        assert_eq!(s(&Config { mode: Mode::Still, ..c.clone() }, good), Show::Still(Why::Asked));
        for (n, w) in [
            (Now { battery: true, ..good }, Why::Battery), (Now { contrast: true, ..good }, Why::Contrast), (Now { remote: true, ..good }, Why::Remote),
            (Now { calm: true, ..good }, Why::Calm), (Now { soft: true, ..good }, Why::NoCard), (Now { away: true, ..good }, Why::Away), (Now { place: false, ..good }, Why::NoPlace),
            (Now { game: true, battery: true, away: true, ..good }, Why::Game),
        ] {
            assert_eq!(s(&c, n), Show::Still(w));
        }
        assert_eq!(s(&Config { mode: Mode::Live, ..c.clone() }, Now { calm: true, ..good }), Show::Live);
        assert_eq!(s(&Config { battery: true, ..c }, Now { battery: true, ..good }), Show::Live);
    }
    #[test]
    fn a_weak_card_draws_less() {
        use crate::files::Power;
        let p = |ms| Power { soft: false, ms };
        assert_eq!(p(0.05).takes((60, 15)), Some((60, 15)));
        assert_eq!(p(3.0).takes((60, 15)), Some((33, 11)));
        assert_eq!(p(8.0).takes((60, 15)), Some((12, 4)));
        assert_eq!((p(12.0).takes((60, 15)), Power { soft: true, ms: 0.0 }.takes((60, 15))), (None, None));
        assert!(p(1.0).weak() && !p(0.1).weak() && p(0.05).like(p(0.2)) && p(3.0).like(p(4.0)) && !p(3.0).like(p(6.0)) && !p(0.1).like(p(3.0)));
        // the state of a DarkHub before this one
        assert!(serde_json::from_str::<crate::files::State>(r#"{"card":[true,false]}"#).unwrap().power.is_none());
    }
    #[test]
    fn who_covers_a_monitor() {
        let (screen, work) = ([-1920, 0, 0, 1080], [-1920, 0, 0, 1040]);
        let w = |at, of| Seen { at, of, loose: false };
        let c = |l: &[Seen]| cover(screen, work, l).0;
        let (small, maximised, game) = (w([-1900, 10, -10, 1000], 1), w([-1928, -8, 8, 1048], 2), w(screen, 3));
        assert_eq!(c(&[]), Cover::Open);
        assert_eq!(c(&[small]), Cover::Open);
        // Windows lets a maximised window pass the edges a little
        assert_eq!(c(&[maximised]), Cover::Covered);
        assert_eq!(cover(screen, work, &[game, maximised]), (Cover::Full, Some(0)));
        assert_eq!(c(&[w([0, 0, 2560, 1440], 3)]), Cover::Open);
        // in front of the game the bar is there, and what is behind it all is not seen
        assert_eq!((c(&[small, game]), c(&[maximised, game])), (Cover::Covered, Cover::Covered));
        // a counter over the game, a window of the game itself and the edge of the monitor beside
        assert_eq!(c(&[Seen { loose: true, ..small }, Seen { of: 3, ..small }, w([-8, -8, 1928, 1048], 4), game]), Cover::Full);
    }
    #[test]
    fn games_and_what_only_looks_like_one() {
        for g in [r"D:\SteamLibrary\steamapps\common\Hades\Hades.exe", r"C:\XboxGames\Halo\Content\halo.exe", r"C:\Riot Games\VALORANT\live\VALORANT.exe"] {
            assert!(in_game_folder(g), "{g}");
        }
        for p in [r"C:\Program Files\Mozilla Firefox\firefox.exe", r"D:\Steam\steamapps\common\wallpaper_engine\wallpaper64.exe", r"C:\Program Files (x86)\Epic Games\Launcher\Portal\x.exe", ""] {
            assert!(!in_game_folder(p), "{p}");
        }
        assert!(never_a_game(r"C:\Program Files\Google\Chrome\Application\chrome.exe") && !never_a_game(r"D:\Games\Hades.exe"));
    }
    #[test]
    fn it_does_not_go_on_and_off_or_try_for_ever() {
        let mut s = Steady::default();
        assert_eq!([true, false, false, true, false, false, false, false].map(|x| s.see(x, 3)), [true, true, true, true, true, true, false, false]);
        let mut f = Falls::default();
        assert_eq!([0.0, 50.0, 70.0, 100.0].map(|t| f.add(t)), [false, false, false, true]);
    }
    #[test]
    fn the_place_comes_from_the_shape() {
        let s = |raised, icons_in_desk, worker_after_icons| behind(Shape { raised, icons_in_desk, worker_after_icons });
        assert_eq!(s(false, false, true), Behind::InWorker); // 10, and 11 until 23H2
        assert_eq!(s(true, true, false), Behind::UnderIcons); // 11 since 24H2
        assert_eq!(s(false, true, false), Behind::Still); // the desktop did not open the place
        assert_eq!(s(true, false, false), Behind::Still);
        assert_eq!(s(false, false, false), Behind::Still); // another shell
    }
    #[test]
    fn a_monitor_that_moved_keeps_its_picture() {
        let (a, b) = ([0, 0, 1920, 1080], [1920, 0, 3000, 1920]);
        assert_eq!(fit(&[a, b], &[a, b]), [Some(0), Some(1)]);
        // the other one is now on the left
        assert_eq!(fit(&[a, b], &[a, [-1080, 0, 0, 1920]]), [Some(0), Some(1)]);
        // a game changed the size of the first
        assert_eq!(fit(&[a, b], &[[0, 0, 1280, 720], b]), [None, Some(1)]);
        // two of the same size do not take the same one
        assert_eq!(fit(&[a], &[[0, 1080, 1920, 2160], a]), [None, Some(0)]);
    }
    #[test]
    fn numbers_for_the_shader() {
        let t = theme();
        let u = uniform(&t, [1080, 1920], Moment { time: 25.0, hour: 3.0, woke: 1.0, bass: 0.5, treble: 0.25, bands: std::array::from_fn(|n| n as f32 / 47.0) });
        assert_eq!((u[24], u[UNIFORM - 1]), (0.0, 1.0));
        let mut m = MARK;
        m.heard(&std::array::from_fn(|n| f32::from(u8::from(n < 8))));
        assert_eq!((m.bass, m.treble), (1.0, 0.0));
        let [l, top, r, b] = moving(&t, [2560, 1440]).unwrap();
        assert!(l > 600 && r < 1960 && top == 0 && b < 1440, "{l} {top} {r} {b}");
        assert_eq!(u[..12], [1080.0, 1920.0, 0.5, 0.3, 1.0, 24.0, 3.0, 1.0, 0.5, 0.25, 0.15, 1.0]);
        assert!(u[12] < 0.01 && u[16] > 0.8 && u[20] > u[21] * 10.0);
        assert_eq!(fill([1920, 1080], [1920, 1080]), [1.0, 1.0]);
        let [w, h] = fill([1920, 1080], [1080, 1920]);
        assert!(h == 1.0 && (w - 0.316).abs() < 0.001);
        assert_eq!(fill([1000, 1000], [2000, 1000]), [1.0, 0.5]);
        assert_ne!(key([&b"ab"[..], b"c"]), key([&b"a"[..], b"bc"]));
    }
}
