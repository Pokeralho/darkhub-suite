//! The windows of other programs in the tone of the theme: the corners, the line around them and the title bar. It is Windows
//! that draws them, with the values that it lets anybody ask for (Windows 11). Nothing goes into the other programs, and
//! nothing is looked at again and again: Windows tells when a window shows up or comes to the front.
use crate::look::Debt;
use crate::{Home, R, Theme, win};
use desk_model::colour::{abgr, mix};
use desk_model::files::{Border, Corners, Frames};
use desk_model::{ELEVEN, rules};
use std::collections::HashMap;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Dwm::*;
use windows::Win32::Graphics::Gdi::ClientToScreen;
use windows::Win32::UI::Accessibility::{HWINEVENTHOOK, SetWinEventHook, UnhookWinEvent};
use windows::Win32::UI::WindowsAndMessaging::*;

/// What Windows does by itself.
const PLAIN: u32 = DWMWA_COLOR_DEFAULT;

/// What each window gets. A colour as Windows writes it.
#[derive(Clone, Debug, PartialEq)]
struct Cloth {
    corner: i32,
    /// Of the window in use, and of the others.
    line: [u32; 2],
    /// Title bar and its letters.
    title: Option<[u32; 2]>,
    except: Vec<String>,
}
fn cloth(t: &Theme, f: &Frames, dark: bool) -> Cloth {
    let c = |n: &str| t.t.colour(n).map(|c| c.srgb());
    let paint = |c: Option<[u8; 3]>| c.map_or(PLAIN, |c| abgr(c) & 0x00FF_FFFF);
    let (line, ground) = (c("line"), c("ground").unwrap_or_default());
    Cloth {
        corner: match f.corners {
            Corners::Windows => DWMWCP_DEFAULT,
            Corners::Round => DWMWCP_ROUND,
            Corners::Small => DWMWCP_ROUNDSMALL,
            Corners::Square => DWMWCP_DONOTROUND,
        }.0,
        line: match f.border {
            Border::Windows => [PLAIN; 2],
            Border::Hidden => [DWMWA_COLOR_NONE; 2],
            Border::Quiet => [paint(line); 2],
            // the light of the theme, not all of it: a white line around a window is a mistake to who sees it
            Border::Lit => [paint(c("corona").map(|c| mix(ground, c, 0.5))), paint(line)],
        },
        // over letters that Windows writes for a light title bar it would not be readable
        title: (f.title && dark).then(|| [paint(c("panel")), paint(c("text"))]),
        except: f.except.iter().map(|e| e.to_lowercase()).collect(),
    }
}

#[derive(Default)]
pub struct Dress {
    cloth: Option<Cloth>,
    /// The ones that have it: whose they are, and whether each was the one in use.
    on: HashMap<isize, (u32, bool)>,
    front: isize,
    hooks: Vec<HWINEVENTHOOK>,
}
impl Dress {
    /// As the person chose, now. `rest`: a game is open, and nothing is heard meanwhile.
    pub fn sync(&mut self, home: &Home, t: Option<&Theme>, f: &Frames, dark: bool, rest: bool, heard: unsafe extern "system" fn(HWINEVENTHOOK, u32, HWND, i32, i32, u32, u32)) -> R<()> {
        let want = t.filter(|_| f.on && win::build() >= ELEVEN && !win::high_contrast()).map(|t| cloth(t, f, dark));
        if want.is_some() && !rest {
            if self.hooks.is_empty() {
                for e in [EVENT_OBJECT_SHOW, EVENT_OBJECT_UNCLOAKED, EVENT_SYSTEM_FOREGROUND] {
                    self.hooks.push(unsafe { SetWinEventHook(e, e, None, Some(heard), 0, 0, WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS) });
                }
                self.all(); // what opened meanwhile
            }
        } else {
            self.deaf();
        }
        if want == self.cloth {
            return Ok(());
        }
        let mut debt = Debt::load(home);
        if want.is_some() && !debt.frames {
            debt.frames = true;
            debt.save(home)?;
        }
        // what one of the choices no longer asks for goes back first
        self.undress();
        self.cloth = want;
        if self.cloth.is_some() {
            self.all();
        } else if debt.frames {
            debt.frames = false;
            debt.save(home)?;
        }
        Ok(())
    }
    fn deaf(&mut self) {
        for h in self.hooks.drain(..) {
            let _ = unsafe { UnhookWinEvent(h) };
        }
    }
    fn all(&mut self) {
        self.on.retain(|h, _| unsafe { IsWindow(Some(HWND(*h as _))) }.as_bool());
        self.front = unsafe { GetForegroundWindow() }.0 as isize;
        for h in windows() {
            self.one(h);
        }
    }
    /// Something happened to a window.
    pub fn heard(&mut self, e: u32, h: HWND, object: i32) {
        if object != OBJID_WINDOW.0 || self.cloth.is_none() || unsafe { GetAncestor(h, GA_ROOT) } != h {
            return;
        }
        if e == EVENT_SYSTEM_FOREGROUND {
            let was = std::mem::replace(&mut self.front, h.0 as isize);
            if was != self.front {
                self.one(HWND(was as _));
            }
        }
        self.one(h);
    }
    fn one(&mut self, h: HWND) {
        let Some(c) = &self.cloth else { return };
        let (mut pid, front) = (0, self.front == h.0 as isize);
        unsafe { GetWindowThreadProcessId(h, Some(&mut pid)) };
        if self.on.get(&(h.0 as isize)) == Some(&(pid, front)) || pid == 0 || !framed(h) {
            return;
        }
        let exe = win::program_of(pid).unwrap_or_default().to_lowercase();
        // a game is never touched, in a window or not
        if rules::in_game_folder(&exe) || c.except.iter().any(|e| exe.rsplit('\\').next() == Some(e)) {
            return;
        }
        if put(h, c.corner, c.line[usize::from(!front)], c.title.filter(|_| titled(h)).unwrap_or([PLAIN; 2])) {
            if self.on.len() > 500 {
                self.on.retain(|h, _| unsafe { IsWindow(Some(HWND(*h as _))) }.as_bool());
            }
            self.on.insert(h.0 as isize, (pid, front));
        }
    }
    fn undress(&mut self) {
        for (h, _) in self.on.drain() {
            plain(HWND(h as _));
        }
    }
    /// Every window as it was: the program is ending.
    pub fn end(&mut self) {
        self.deaf();
        self.undress();
        self.cloth = None;
    }
}
/// For the ones that a guard that fell left dressed.
pub fn back(home: &Home) -> R<()> {
    let mut debt = Debt::load(home);
    if !debt.frames {
        return Ok(());
    }
    windows().into_iter().filter(|h| framed(*h)).for_each(plain);
    debt.frames = false;
    debt.save(home)
}

fn plain(h: HWND) {
    put(h, DWMWCP_DEFAULT.0, PLAIN, [PLAIN; 2]);
}
/// False: Windows does not let us, as with the window of an administrator.
fn put(h: HWND, corner: i32, line: u32, title: [u32; 2]) -> bool {
    let set = |what: DWMWINDOWATTRIBUTE, v: u32| unsafe { DwmSetWindowAttribute(h, what, (&raw const v).cast(), 4) }.is_ok();
    set(DWMWA_WINDOW_CORNER_PREFERENCE, corner as u32) & set(DWMWA_BORDER_COLOR, line) & set(DWMWA_CAPTION_COLOR, title[0]) & set(DWMWA_TEXT_COLOR, title[1])
}
fn windows() -> Vec<HWND> {
    unsafe extern "system" fn each(h: HWND, l: LPARAM) -> windows::core::BOOL {
        unsafe { (*(l.0 as *mut Vec<HWND>)).push(h) };
        true.into()
    }
    let mut all: Vec<HWND> = vec![];
    let _ = unsafe { EnumWindows(Some(each), LPARAM(&raw mut all as isize)) };
    all
}
/// A window of a program that a person moves around: not a menu, a tip, a layer or the desktop, and nothing that fills a screen.
fn framed(h: HWND) -> bool {
    unsafe {
        let (style, ex) = (WINDOW_STYLE(GetWindowLongPtrW(h, GWL_STYLE) as u32), WINDOW_EX_STYLE(GetWindowLongPtrW(h, GWL_EXSTYLE) as u32));
        IsWindowVisible(h).as_bool() && !style.contains(WS_CHILD) && (style.contains(WS_CAPTION) || style.contains(WS_THICKFRAME)) && !ex.contains(WS_EX_NOACTIVATE) && !ex.contains(WS_EX_TRANSPARENT)
            && !["Progman", "WorkerW", "Shell_TrayWnd", "Windows.UI.Core.CoreWindow", "DarkHubDeskPane"].contains(&win::class_of(h).as_str())
    }
}
/// Windows draws its title bar. Programs that draw their own have the colour that they want there, and some have more under it.
fn titled(h: HWND) -> bool {
    let (mut r, mut p) = (RECT::default(), POINT::default());
    unsafe { GetWindowRect(h, &mut r).is_ok() && ClientToScreen(h, &mut p).as_bool() && (IsIconic(h).as_bool() || p.y - r.top >= 20) && WINDOW_STYLE(GetWindowLongPtrW(h, GWL_STYLE) as u32).contains(WS_CAPTION) }
}

#[cfg(test)]
mod tests {
    use super::*;
    /// Only a window of this test, that nobody sees.
    #[test]
    fn a_window_gets_the_theme_and_a_layer_does_not() {
        unsafe extern "system" fn heard(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
            unsafe { DefWindowProcW(h, m, w, l) }
        }
        let make = |ex, style| win::window(windows::core::w!("DeskTestDress"), ex, style, [-30_000, -30_000, 400, 300], Some(heard)).unwrap();
        let (a, b, c) = (make(WS_EX_TOOLWINDOW, WS_OVERLAPPEDWINDOW), make(WS_EX_TOOLWINDOW, WS_POPUP), make(WS_EX_TOOLWINDOW, WS_POPUP | WS_THICKFRAME));
        for h in [a, b, c] {
            let _ = unsafe { ShowWindow(h, SW_SHOWNA) };
        }
        assert_eq!([a, b, c].map(framed), [true, false, true]);
        assert_eq!([a, c].map(titled), [true, false]);
        if win::build() >= ELEVEN {
            assert!(put(a, 2, 0x0022_2222, [0x000F_0F0F, 0x00DD_DDDD]));
            plain(a);
        }
        for h in [a, b, c] {
            unsafe { DestroyWindow(h).unwrap() };
        }
    }
    #[test]
    fn the_line_is_never_white() {
        let home = Home { data: std::env::temp_dir() };
        for tone in ["", "ivory"] {
            let mut t = home.theme("pokeralho.eclipse").unwrap();
            t.t.tone(tone);
            for border in [Border::Quiet, Border::Lit] {
                let c = cloth(&t, &Frames { border, ..Default::default() }, true);
                assert!(c.line.iter().all(|l| l.to_be_bytes()[1..].iter().all(|x| *x < 150)), "{border:?} {:x?}", c.line);
            }
            assert_eq!(cloth(&t, &Frames::default(), false).title, None);
        }
    }
}
