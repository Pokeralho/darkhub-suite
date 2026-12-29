//! The first logon of the new system: the same eclipse covers the screen while the theme is applied and the desktop loads,
//! and then lets it be seen.
use crate::{host, install};
use dh_core::i18n::{I18n, Lang};
use dh_core::theme::P;
use dh_core::{eclipse, motion, ui};
use eframe::egui::{Id, Ui};
use std::os::windows::process::CommandExt as _;
use std::time::{Duration, Instant};
use windows::Win32::System::StationsAndDesktops::{CloseDesktop, DESKTOP_READOBJECTS, OpenInputDesktop};
use windows::Win32::UI::WindowsAndMessaging::{FindWindowW, IsWindowVisible};
use windows::core::w;

const SCRIPT: &str = r"C:\ProgramData\DarkOS\Provisioning\First-Logon.ps1";
/// However long the first logon takes, nobody is left in front of a cover.
const MOST: Duration = Duration::from_secs(150);
/// And it does not come only to blink.
const LEAST: Duration = Duration::from_millis(3500);
const FADE: f32 = 1.1;

/// Windows waits for the command of the first logon before it shows the desktop: this one ends at once and leaves another.
pub fn start(args: &[String]) {
    if !args.iter().any(|a| a == "--stay") {
        if let Ok(me) = std::env::current_exe() {
            let _ = std::process::Command::new(me).args(["--welcome", "--stay"]).spawn();
        }
        return std::thread::sleep(Duration::from_millis(900));
    }
    install::free_lock_screen();
    let script = std::process::Command::new("powershell.exe").args(["-NoProfile", "-WindowStyle", "Hidden", "-ExecutionPolicy", "Bypass", "-File", SCRIPT]).creation_flags(0x0800_0000).spawn().ok();
    let mut w = Welcome { script, ..Welcome::still() };
    if let Err(e) = host::run(&mut w) {
        install::log(&format!("window: {e}"));
    }
    // it goes on without the cover
    if let Some(mut s) = w.script {
        let _ = s.wait();
    }
    install::tidy();
}

pub struct Welcome {
    script: Option<std::process::Child>,
    begin: Instant,
    /// Since when it is what the person sees. Windows begins the first logon behind a screen of its own.
    seen: Option<Instant>,
    /// Since when the desktop can be seen.
    ready: Option<Instant>,
}
impl Welcome {
    pub fn still() -> Self {
        Self { script: None, begin: Instant::now(), seen: None, ready: None }
    }
    /// Refused while the screen of the logon is there: that is of the system.
    fn faces() -> bool {
        unsafe { OpenInputDesktop(Default::default(), false, DESKTOP_READOBJECTS).map(|d| CloseDesktop(d)) }.is_ok()
    }
    fn desktop() -> bool {
        unsafe { FindWindowW(w!("Shell_TrayWnd"), None).is_ok_and(|h| IsWindowVisible(h).as_bool()) }
    }
}

impl host::App for Welcome {
    fn done(&self) -> bool {
        self.alpha() <= 0.0
    }
    fn alpha(&self) -> f32 {
        self.ready.map_or(1.0, |r| {
            // a moment more for the icons and the taskbar to settle behind it
            let k = ((r.elapsed().as_secs_f32() - 1.2) / FADE).clamp(0.0, 1.0);
            1.0 - k * k * (3.0 - 2.0 * k)
        })
    }
    fn works(&self) -> bool {
        self.ready.is_none()
    }
    fn ui(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx().clone();
        ui::set_words(&ctx, &I18n::new(Lang::Pt));
        let r = ctx.content_rect();
        ui.painter().rect_filled(r, 0.0, P.bg);
        if self.seen.is_none() {
            if !Self::faces() && self.begin.elapsed() < MOST {
                return ctx.request_repaint_after(Duration::from_millis(50));
            }
            self.seen = Some(Instant::now());
        }
        let over = self.script.as_mut().is_none_or(|s| !matches!(s.try_wait(), Ok(None)));
        let shown = self.seen.map_or(Duration::ZERO, |s| s.elapsed());
        if self.ready.is_none() && (over && shown > LEAST && Self::desktop() || shown > MOST) {
            self.ready = Some(Instant::now());
        }
        let id = |s: &str| Id::unique(("welcome", s));
        let (_, y) = eclipse::stage_at_work(ui, r, 1.0, motion::grow(&ctx, id("open"), 1.6), motion::on(&ctx, id("woke"), self.ready.is_some(), 0.7), self.ready.is_none());
        let e = motion::enter(&ctx, id("words"), 0.9);
        motion::arriving(ui, e, 12.0, |ui| eclipse::words(ui, r, y, "Bem-vindo ao DarkOS", if self.ready.is_some() { "Tudo pronto" } else { "Preparando a sua área de trabalho" }));
        ctx.request_repaint_after(Duration::from_millis(if self.ready.is_some() { 0 } else { 100 }));
    }
}
