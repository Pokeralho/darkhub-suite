//! Who opens a folder opens the explorer of DarkHub: the desktop, "show in folder" of a browser, Win+E over a window of an
//! administrator, whose keys nobody else sees. Nothing is changed in Windows: its window is heard as it opens, read, and closed
//! only when ours is on the screen. What only Windows shows (Recycle Bin, Control Panel) stays with it.
use super::apps;
use crate::win;
use std::collections::HashMap;
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use windows::Win32::Foundation::*;
use windows::Win32::System::Com::*;
use windows::Win32::System::Variant::VARIANT;
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::*;

/// Our explorer says that the next window of Windows was asked for.
pub const THEIRS: PCWSTR = w!("DarkHubDeskTheirs");
const CLASS: &str = "CabinetWClass";
/// The end of its title: the folder comes before.
const OURS: &str = "DarkHub Files";

#[derive(Clone, Copy, PartialEq)]
enum Is {
    /// Open since before us.
    Old,
    /// Being read, out of sight.
    Read,
    /// The person wants it, or only Windows shows what is in it.
    Kept,
    /// It could not be read: another try when it comes to the front again.
    Lost(Instant),
}
#[derive(Default)]
struct Known {
    /// Each one with how many tabs it has.
    all: HashMap<isize, (Is, usize)>,
    /// The one in front, and since when.
    front: Option<(isize, Instant)>,
    asked: Option<Instant>,
    /// Ours did not open: for a while Windows does it.
    broken: Option<Instant>,
}
impl Known {
    fn broken(&self) -> bool {
        self.broken.is_some_and(|t| t.elapsed() < Duration::from_secs(120))
    }
}
#[derive(Clone, Default)]
pub struct Swap(Arc<Mutex<Known>>);
impl Swap {
    pub fn new() -> Self {
        let s = Self::default();
        s.know().all = windows().into_iter().map(|h| (h, (Is::Old, tabs(h).len()))).collect();
        s
    }
    fn know(&self) -> std::sync::MutexGuard<'_, Known> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }
    pub fn asked(&self) {
        self.know().asked = Some(Instant::now());
    }
    /// Does a click on the dock show this one, or open ours?
    pub fn kept(&self, h: isize) -> bool {
        let k = self.know();
        k.broken() || !matches!(k.all.get(&h), Some((Is::Old | Is::Read, _)))
    }
    /// Once a second: a window that nobody told about, as the ones of another Explorer and the ones that open behind.
    pub fn sweep(&self, front: HWND) {
        for h in windows().into_iter().map(|h| HWND(h as _)) {
            let known = self.know().all.contains_key(&(h.0 as isize));
            if h == front || !known && unsafe { IsWindowVisible(h) }.as_bool() {
                self.seen(h, false);
            }
        }
    }
    /// A window appeared or came to the front.
    pub fn seen(&self, h: HWND, front: bool) {
        if win::class_of(h) != CLASS {
            return;
        }
        let mut k = self.know();
        k.all.retain(|h, _| unsafe { IsWindow(Some(HWND(*h as _))) }.as_bool());
        if k.broken() {
            return;
        }
        let (id, n) = (h.0 as isize, tabs(h.0 as isize).len());
        if front {
            k.front = Some((id, Instant::now()));
        }
        let had = k.all.get(&id).copied();
        match had {
            Some((Is::Read, _)) => return,
            Some((Is::Old, _)) if front && n <= 1 => {}
            Some((Is::Lost(t), _)) if front && t.elapsed() > Duration::from_secs(5) => {}
            // Windows may open what others ask for in a tab of a window that is already there
            Some((is, was)) if n > was => {
                k.all.insert(id, (is, n));
                if k.front.is_some_and(|f| f.0 == id && f.1.elapsed() < Duration::from_secs(3)) && k.asked.is_none_or(|t| t.elapsed() > Duration::from_secs(10)) {
                    let me = self.clone();
                    std::thread::spawn(move || {
                        let _ = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
                        me.tab(id);
                    });
                }
                return;
            }
            Some((is, _)) => {
                k.all.insert(id, (is, n));
                return;
            }
            None if k.asked.take().is_some_and(|t| t.elapsed() < Duration::from_secs(10)) => {
                k.all.insert(id, (Is::Kept, n));
                return;
            }
            None => {}
        }
        k.all.insert(id, (Is::Read, n));
        veil(h, true);
        let me = self.clone();
        std::thread::spawn(move || {
            // whatever happens, nobody loses a window
            let mut back = Back(me, id, Some(Is::Lost(Instant::now())));
            let _ = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
            back.2 = back.0.swap(id);
        });
    }
    /// Only the tab leaves: the others are of the person.
    fn tab(&self, h: isize) {
        let Some(exe) = apps::folders() else { return };
        if let Ok((w, what)) = read(h) && !what.is_empty() && ours(&exe, &what) {
            let _ = unsafe { w.Quit() };
        }
    }
    /// Asked from the dock, the menus or the keyboard. If ours does not come, the one of Windows does.
    pub fn open(&self, exe: &Path, what: String) {
        let (me, exe) = (self.clone(), exe.to_path_buf());
        std::thread::spawn(move || {
            let late = me.know().broken();
            if late || !ours(&exe, &what) {
                if !late {
                    me.know().broken = Some(Instant::now());
                }
                apps::open("explorer.exe", &what);
            }
        });
    }
    /// None: ours took its place. If not, what it is now.
    fn swap(&self, h: isize) -> Option<Is> {
        let Some(exe) = apps::folders() else { return Some(Is::Kept) };
        let (w, what) = match read(h) {
            Ok(x) => x,
            Err(is) => return Some(is),
        };
        if !ours(&exe, &what) {
            self.know().broken = Some(Instant::now());
            return Some(Is::Lost(Instant::now()));
        }
        let _ = unsafe { w.Quit() };
        None
    }
}
struct Back(Swap, isize, Option<Is>);
impl Drop for Back {
    fn drop(&mut self) {
        if let Some(is) = self.2 {
            self.0.know().all.insert(self.1, (is, tabs(self.1).len()));
            veil(HWND(self.1 as _), false);
        }
    }
}
/// Out of sight, and still the window in front: hidden, the place would go to the one behind, and with an administrator there
/// nobody gets it back.
fn veil(h: HWND, on: bool) {
    unsafe {
        let ex = GetWindowLongPtrW(h, GWL_EXSTYLE);
        let layered = WS_EX_LAYERED.0 as isize;
        if on {
            SetWindowLongPtrW(h, GWL_EXSTYLE, ex | layered);
            let _ = SetLayeredWindowAttributes(h, COLORREF(0), 0, LWA_ALPHA);
        } else {
            let _ = SetLayeredWindowAttributes(h, COLORREF(0), 255, LWA_ALPHA);
            SetWindowLongPtrW(h, GWL_EXSTYLE, ex & !layered);
        }
    }
}
/// Windows gives the place in front to who typed last.
fn front(h: HWND) -> bool {
    unsafe {
        if GetForegroundWindow() == h {
            return true;
        }
        if IsIconic(h).as_bool() {
            let _ = ShowWindowAsync(h, SW_RESTORE);
        }
        apps::nudge();
        if !SetForegroundWindow(h).as_bool() {
            SwitchToThisWindow(h, true);
        }
        GetForegroundWindow() == h
    }
}
/// Ours, with this in it and in front. False: it did not come.
fn ours(exe: &Path, what: &str) -> bool {
    apps::open(&exe.to_string_lossy(), what);
    let start = Instant::now();
    let to = loop {
        if let Some(o) = our_window() {
            break HWND(o as _);
        }
        if start.elapsed() > Duration::from_secs(12) {
            return false;
        }
        std::thread::sleep(Duration::from_millis(20));
    };
    // one that was open already takes a moment to hear
    for _ in 0..10 {
        if front(to) {
            break;
        }
        std::thread::sleep(Duration::from_millis(40));
    }
    true
}

/// The window, once it knows where it is, and how ours is asked for the same. If not: only Windows shows it, or it did not say.
fn read(h: isize) -> std::result::Result<(IWebBrowser2, String), Is> {
    let start = Instant::now();
    let mut known: Option<(Instant, String)> = None;
    while start.elapsed() < Duration::from_secs(5) {
        if let Some((w, path, chosen)) = look(h) {
            if known.as_ref().is_none_or(|k| k.1 != path) {
                known = Some((Instant::now(), path.clone()));
            }
            let what = ask(&path, chosen.as_deref(), shows).ok_or(Is::Kept)?;
            // "show in folder" chooses the file a moment after the folder opens
            if chosen.is_some() || path.starts_with("::") || known.as_ref().is_some_and(|k| k.0.elapsed() > Duration::from_millis(250)) {
                return Ok((w, what));
            }
        }
        std::thread::sleep(Duration::from_millis(25));
    }
    Err(Is::Lost(Instant::now()))
}
/// Where the window is, and the first thing chosen in it.
fn look(h: isize) -> Option<(IWebBrowser2, String, Option<String>)> {
    unsafe {
        let all: IShellWindows = CoCreateInstance(&ShellWindows, None, CLSCTX_ALL).ok()?;
        // each tab is one of these: the one that is seen is the first of the window
        let of: Vec<IWebBrowser2> = (0..all.Count().ok()?).filter_map(|n| all.Item(&VARIANT::from(n)).ok()?.cast::<IWebBrowser2>().ok().filter(|w| w.HWND().is_ok_and(|x| x.0 as isize == h))).collect();
        let seen = tabs(h).first().copied();
        let tab = |w: &IWebBrowser2| Some(w.cast::<IServiceProvider>().ok()?.QueryService::<IShellBrowser>(&SID_STopLevelBrowser).ok()?.GetWindow().ok()?.0 as isize);
        let w = if of.len() > 1 { of.iter().find(|w| tab(w) == seen) } else { None }.or(of.first())?.clone();
        let v = w.Document().ok()?.cast::<IShellFolderViewDual>().ok()?;
        let path = v.Folder().ok()?.cast::<Folder2>().ok()?.Self_().ok()?.Path().ok()?.to_string();
        let chosen = v.SelectedItems().and_then(|l| l.Item(&VARIANT::from(0))).and_then(|i| i.Path()).ok().map(|p| p.to_string());
        Some((w, path, chosen.filter(|p| !p.is_empty())))
    }
}
/// A folder, or one of the archives that Windows opens as if it was one.
fn shows(p: &str) -> bool {
    let p = Path::new(p);
    p.is_dir() || p.extension().is_some_and(|e| ["zip", "7z", "rar", "tar", "gz", "tgz", "bz2", "tbz2", "xz", "txz", "zst"].iter().any(|x| e.eq_ignore_ascii_case(x))) && p.is_file()
}
fn ask(path: &str, chosen: Option<&str>, is_dir: impl Fn(&str) -> bool) -> Option<String> {
    // Home, the quick access of before and This PC: our own first page
    const HOME: [&str; 3] = ["{f874310e-b6b7-47dc-bc84-b9e6b38f5903}", "{679f85cb-0220-4080-b29b-5540cc05aab6}", "{20d04fe0-3aea-1069-a2d8-08002b30309d}"];
    if let Some(id) = path.strip_prefix("::") {
        return HOME.contains(&id.to_lowercase().as_str()).then(String::new);
    }
    if !is_dir(path) {
        return None;
    }
    // the \ before the last quote would take it with it
    let quote = |s: String| format!("\"{s}{}\"", if s.ends_with('\\') { "\\" } else { "" });
    Some(quote(chosen.map_or_else(|| path.to_string(), |c| format!("/select,{c}"))))
}

fn every(ok: impl Fn(HWND) -> bool) -> Vec<isize> {
    unsafe extern "system" fn each(h: HWND, l: LPARAM) -> BOOL {
        unsafe { &mut *(l.0 as *mut Vec<isize>) }.push(h.0 as isize);
        true.into()
    }
    let mut l: Vec<isize> = vec![];
    let _ = unsafe { EnumWindows(Some(each), LPARAM(&raw mut l as isize)) };
    l.retain(|h| ok(HWND(*h as _)));
    l
}
/// The tabs of a window, the one that is seen first.
fn tabs(h: isize) -> Vec<isize> {
    let mut l = vec![];
    let mut last = None;
    while let Some(t) = win::find(Some(HWND(h as _)), last, w!("ShellTabWindowClass")) {
        l.push(t.0 as isize);
        last = Some(t);
    }
    l
}
fn windows() -> Vec<isize> {
    every(|h| win::class_of(h) == CLASS)
}
fn our_window() -> Option<isize> {
    every(|h| {
        let mut b = [0; 256];
        let n = unsafe { GetWindowTextW(h, &mut b) } as usize;
        String::from_utf16_lossy(&b[..n]).ends_with(OURS) && unsafe { IsWindowVisible(h) }.as_bool() && win::program(h).is_some_and(|e| e.to_lowercase().ends_with(r"\darkhubfiles.exe"))
    }).first().copied()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn archives_come_too() {
        let d = std::env::temp_dir().join(format!("darkhub-swap-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        for n in ["a.ZIP", "b.txt"] {
            std::fs::write(d.join(n), "").unwrap();
        }
        let ok = ["", "a.ZIP", "b.txt", "c.zip"].map(|n| shows(&d.join(n).to_string_lossy()));
        std::fs::remove_dir_all(&d).unwrap();
        assert_eq!(ok, [true, true, false, false]);
    }
    #[test]
    fn folders_come_to_ours_and_the_rest_stays() {
        let dir = |p: &str| !p.ends_with(".zip") && !p.contains("search-ms");
        assert_eq!(ask("::{20D04FE0-3AEA-1069-A2D8-08002B30309D}", None, dir).as_deref(), Some(""));
        assert_eq!(ask("::{F874310E-B6B7-47DC-BC84-B9E6B38F5903}", Some("C:\\x"), dir).as_deref(), Some(""));
        assert_eq!(ask(r"C:\a b", None, dir).as_deref(), Some(r#""C:\a b""#));
        assert_eq!(ask(r"C:\", None, dir).as_deref(), Some(r#""C:\\""#));
        assert_eq!(ask(r"C:\a", Some(r"C:\a\b c.txt"), dir).as_deref(), Some(r#""/select,C:\a\b c.txt""#));
        for theirs in ["::{645FF040-5081-101B-9F08-00AA002F954E}", "::{26EE0668-A00A-44D7-9371-BEB064C98683}\\0", r"C:\a.zip", ""] {
            assert_eq!(ask(theirs, None, |p| !p.is_empty() && dir(p)), None, "{theirs}");
        }
    }
}
