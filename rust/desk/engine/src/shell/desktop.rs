//! The right button on the desktop opens a menu of ours, with what the one of Windows has: how the icons are seen and sorted,
//! new files, and what other programs add. Nothing is changed in Windows and nothing goes into Explorer: the button is heard
//! before it, the icons are asked for by the way that Windows gives to programs, and the menus of other programs are read by a
//! program of its own (`programs`), so that one that falls does not take the bars with it. With Shift, and on an icon, the
//! menu is the one of Windows.
use super::key::OURS;
use super::{apps, swap};
use crate::win;
use crate::{Home, R};
use desk_model::files;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::io::{BufRead, BufReader, Read, Write};
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::time::{Duration, Instant};
use windows::Win32::Foundation::*;
use windows::Win32::System::Com::*;
use windows::Win32::System::Ole::{CF_HDROP, OleInitialize};
use windows::Win32::System::Threading::*;
use windows::Win32::System::Variant::VARIANT;
use windows::Win32::UI::Accessibility::AccessibleObjectFromPoint;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::Shell::Common::ITEMIDLIST;
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::*;

/// What a line of the menu does to the desktop.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Do {
    /// The size of the icons.
    Size(i32),
    Auto,
    Grid,
    Icons,
    Widgets,
    Sort(usize),
    Down,
    Refresh,
    Paste,
    Undo,
    /// A folder or a text file, while the list of Windows does not come.
    New(bool),
    Theirs,
    /// One of `Entry`.
    Program(u32),
}
/// How the icons of the desktop are.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Look {
    pub size: i32,
    pub auto: bool,
    pub grid: bool,
    pub none: bool,
    /// One of `KEYS`.
    pub sort: Option<usize>,
    pub down: bool,
}
pub const SIZES: [i32; 3] = [96, 48, 32];
const NAMES: u128 = 0xB725F130_47EF_101A_A5F1_02608C9EEBAC;
/// Name, size, type and date.
const KEYS: [u32; 4] = [10, 12, 4, 14];
fn key(n: usize) -> PROPERTYKEY {
    PROPERTYKEY { fmtid: GUID::from_u128(NAMES), pid: KEYS[n] }
}

// ------------------------------------------------------------- the desktop that is open
fn live() -> Result<(IShellView, IFolderView2)> {
    unsafe {
        let all: IShellWindows = CoCreateInstance(&ShellWindows, None, CLSCTX_ALL)?;
        let (none, mut h) = (VARIANT::default(), 0);
        let d = all.FindWindowSW(&VARIANT::from(CSIDL_DESKTOP as i32), &none, SWC_DESKTOP, &mut h, SWFO_NEEDDISPATCH)?;
        let b: IShellBrowser = d.cast::<IServiceProvider>()?.QueryService(&SID_STopLevelBrowser)?;
        let v = b.QueryActiveShellView()?;
        let f = v.cast()?;
        Ok((v, f))
    }
}
pub fn look() -> Option<Look> {
    unsafe {
        let (_, f) = live().ok()?;
        let (mut mode, mut size) = (FOLDERVIEWMODE(0), 0);
        f.GetViewModeAndIconSize(&mut mode, &mut size).ok()?;
        let flags = f.GetCurrentFolderFlags().unwrap_or_default();
        let mut s = [SORTCOLUMN::default()];
        let sorted = f.GetSortColumns(&mut s).is_ok();
        let has = |x: FOLDERFLAGS| flags & x.0 as u32 != 0;
        Some(Look { size, auto: has(FWF_AUTOARRANGE), grid: has(FWF_SNAPTOGRID), none: has(FWF_NOICONS), sort: (0..KEYS.len()).find(|n| sorted && key(*n) == s[0].propkey), down: s[0].direction == SORT_DESCENDING })
    }
}
fn change(a: Do) -> Result<()> {
    unsafe {
        let (v, f) = live()?;
        let flip = |x: FOLDERFLAGS| {
            let now = f.GetCurrentFolderFlags()?;
            f.SetCurrentFolderFlags(x.0 as u32, !now & x.0 as u32)
        };
        let sort = |k: PROPERTYKEY, down| f.SetSortColumns(&[SORTCOLUMN { propkey: k, direction: if down { SORT_DESCENDING } else { SORT_ASCENDING } }]);
        match a {
            Do::Size(s) => f.SetViewModeAndIconSize(FVM_ICON, s),
            Do::Auto => flip(FWF_AUTOARRANGE),
            Do::Grid => flip(FWF_SNAPTOGRID),
            Do::Icons => flip(FWF_NOICONS),
            // by date and by size what matters is at the other end
            Do::Sort(n) => sort(key(n), n % 2 == 1),
            Do::Down => {
                let now = look().unwrap_or_default();
                sort(key(now.sort.unwrap_or(0)), !now.down)
            }
            Do::Refresh => v.Refresh(),
            // the same that Ctrl+V and Ctrl+Z ask of it: Windows shows its own progress and its own questions
            Do::Paste | Do::Undo => PostMessageW(Some(v.GetWindow()?), WM_COMMAND, WPARAM(if a == Do::Paste { 0x701A } else { 0x701B }), LPARAM(0)),
            _ => Ok(()),
        }
    }
}
/// On a thread of its own: Explorer may take its time.
pub fn go(a: Do) {
    std::thread::spawn(move || {
        let _ = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
        let _ = change(a);
    });
}
pub fn can_paste() -> bool {
    unsafe { windows::Win32::System::DataExchange::IsClipboardFormatAvailable(u32::from(CF_HDROP.0)) }.is_ok()
}
pub fn folder() -> Option<PathBuf> {
    unsafe {
        let p = SHGetKnownFolderPath(&FOLDERID_Desktop, KF_FLAG_DEFAULT, None).ok()?;
        let s = p.to_string().ok();
        CoTaskMemFree(Some(p.0.cast()));
        s.map(PathBuf::from)
    }
}
/// Something new is there: chosen on the desktop, with its name ready to be typed. With no icons to see it, a folder shows it.
fn show(new: &Path, seen: bool, swap: Option<&swap::Swap>) {
    if !seen {
        let what = format!("\"/select,{}\"", new.display());
        return match (swap, apps::folders()) {
            (Some(s), Some(exe)) => s.open(&exe, what),
            _ => apps::open("explorer.exe", &format!("/select,\"{}\"", new.display())),
        };
    }
    // the desktop hears of the file a moment later
    std::thread::sleep(Duration::from_millis(250));
    unsafe {
        let id = ILCreateFromPathW(&HSTRING::from(new.as_os_str()));
        if !id.is_null() {
            if let Ok((v, _)) = live() {
                let _ = v.SelectItem(ILFindLastID(id).cast_const().cast::<ITEMIDLIST>(), (SVSI_SELECT.0 | SVSI_EDIT.0 | SVSI_DESELECTOTHERS.0 | SVSI_ENSUREVISIBLE.0 | SVSI_FOCUSED.0) as u32);
            }
            ILFree(Some(id));
        }
    }
}
/// The first name that is free: `name`, `name (2)`, `name (3)`…
fn free(dir: &Path, name: &str, end: &str) -> PathBuf {
    (1..).map(|n| dir.join(if n == 1 { format!("{name}{end}") } else { format!("{name} ({n}){end}") })).find(|p| !p.exists()).expect("some name is free")
}
pub fn make(text: bool, name: &'static str, seen: bool, swap: Option<swap::Swap>) {
    std::thread::spawn(move || {
        let _ = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
        let Some(dir) = folder() else { return };
        let p = free(&dir, name, if text { ".txt" } else { "" });
        let done = if text { std::fs::File::create_new(&p).map(drop) } else { std::fs::create_dir(&p) };
        if done.is_ok() {
            show(&p, seen, swap.as_ref());
        }
    });
}

// ---------------------------------------------------------------- the button of the mouse
fn is_desk(at: POINT) -> bool {
    unsafe {
        let h = WindowFromPoint(at);
        // the name of an icon being typed has a menu of its own
        !h.is_invalid() && win::is_desktop(GetAncestor(h, GA_ROOT)) && win::class_of(h) != "Edit"
    }
}
/// Is the mouse where the desktop may be? Over a full screen nothing listens: a game would wait for the answer to each movement.
/// With a game on one monitor, the desktop of the other one still has our menu.
fn near() -> bool {
    let mut p = POINT::default();
    let _ = unsafe { GetCursorPos(&mut p) };
    let h = unsafe { GetAncestor(WindowFromPoint(p), GA_ROOT) };
    win::is_desktop(h) || !win::fills(h, win::monitors())
}
/// The right button, as if the person had pressed it.
fn press(down: bool, up: bool) {
    unsafe {
        // Windows turns them around for who uses the mouse with the left hand
        let l = if GetSystemMetrics(SM_SWAPBUTTON) != 0 { [MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP] } else { [MOUSEEVENTF_RIGHTDOWN, MOUSEEVENTF_RIGHTUP] };
        let all: Vec<INPUT> = l.into_iter().zip([down, up]).filter(|x| x.1).map(|x| INPUT { r#type: INPUT_MOUSE, Anonymous: INPUT_0 { mi: MOUSEINPUT { dwFlags: x.0, dwExtraInfo: OURS, ..Default::default() } } }).collect();
        SendInput(&all, size_of::<INPUT>() as i32);
    }
}
/// The menu of Windows, where the first click was.
pub fn theirs(at: [i32; 2]) {
    // ours has to be gone, or it would take the click
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(160));
        let _ = unsafe { SetCursorPos(at[0], at[1]) };
        press(true, true);
    });
}
/// Hears the right button while the desktop can be seen: `message` comes to `to` with the place. During a full screen
/// nothing listens at all.
pub fn watch(on: Arc<AtomicBool>, to: isize, message: u32) {
    use std::cell::Cell;
    thread_local! {
        static HELD: Cell<Option<POINT>> = const { Cell::new(None) };
        static ON: std::cell::OnceCell<Arc<AtomicBool>> = const { std::cell::OnceCell::new() };
        static TO: Cell<(isize, u32)> = const { Cell::new((0, 0)) };
    }
    unsafe extern "system" fn heard(code: i32, w: WPARAM, l: LPARAM) -> LRESULT {
        if code >= 0 {
            let m = unsafe { &*(l.0 as *const MSLLHOOKSTRUCT) };
            match w.0 as u32 {
                _ if m.dwExtraInfo == OURS => {}
                WM_MOUSEMOVE => {
                    // carried with the right button: that is for Windows
                    if let Some(p) = HELD.get() && ((m.pt.x - p.x).abs() > 6 || (m.pt.y - p.y).abs() > 6) {
                        HELD.set(None);
                        press(true, false);
                    }
                }
                WM_RBUTTONDOWN if ON.with(|o| o.get().is_some_and(|o| o.load(Relaxed))) && unsafe { GetAsyncKeyState(i32::from(VK_SHIFT.0)) } >= 0 && is_desk(m.pt) => {
                    HELD.set(Some(m.pt));
                    return LRESULT(1);
                }
                WM_RBUTTONUP => {
                    if let Some(p) = HELD.take() {
                        let (h, n) = TO.get();
                        let _ = unsafe { PostMessageW(Some(HWND(h as _)), n, WPARAM(0), LPARAM((p.y as u16 as isize) << 16 | p.x as u16 as isize)) };
                        return LRESULT(1);
                    }
                }
                _ => {}
            }
        }
        unsafe { CallNextHookEx(None, code, w, l) }
    }
    std::thread::spawn(move || unsafe {
        // the pointer waits for the answer
        let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_HIGHEST);
        TO.set((to, message));
        ON.with(|o| _ = o.set(on.clone()));
        loop {
            let wanted = on.load(Relaxed);
            if !wanted || !near() {
                // with a game in front nobody asks for the menu: it is not looked for so many times
                std::thread::sleep(Duration::from_millis(if wanted { 80 } else { 300 }));
                continue;
            }
            let Ok(h) = SetWindowsHookExW(WH_MOUSE_LL, Some(heard), None, 0) else { return };
            HELD.set(None);
            let (born, mut looked) = (Instant::now(), Instant::now());
            while on.load(Relaxed) || HELD.get().is_some() {
                MsgWaitForMultipleObjectsEx(None, 250, QS_ALLINPUT, MWMO_INPUTAVAILABLE);
                win::pump();
                if HELD.get().is_none() && looked.elapsed() > Duration::from_millis(200) {
                    looked = Instant::now();
                    // Windows forgets the ones that were late once, and does not say it
                    if !near() || born.elapsed() > Duration::from_secs(30) {
                        break;
                    }
                }
            }
            let _ = UnhookWindowsHookEx(h);
        }
    });
}
/// Is there an icon under this place? Then the click goes on to Windows. If not, how the desktop is comes to `then`.
pub fn ask(at: [i32; 2], icons: bool, then: impl FnOnce(Look) + Send + 'static) {
    std::thread::spawn(move || {
        let _ = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
        if icons && on_icon(at) {
            return press(true, true);
        }
        then(look().unwrap_or_default());
    });
}
fn on_icon(at: [i32; 2]) -> bool {
    unsafe {
        let (mut a, mut kid) = (None, VARIANT::default());
        // the list answers with the number of the icon, and with 0 for itself
        AccessibleObjectFromPoint(POINT { x: at[0], y: at[1] }, &mut a, &mut kid).is_ok() && a.is_some() && i32::try_from(&kid).is_ok_and(|n| n > 0)
    }
}

// ---------------------------------------------------------------- what other programs add
/// A line of the menu of Windows.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Entry {
    /// None between two groups.
    pub text: String,
    pub id: u32,
    pub on: bool,
    pub off: bool,
    pub verb: String,
    pub kids: Vec<Entry>,
    /// Its picture: side and points.
    pub px: Option<(Vec<u8>, [u32; 2])>,
}
/// `&` marks the letter of the keyboard, and what comes after a tab is the shortcut.
fn plain(s: &str) -> String {
    let s = s.split('\t').next().unwrap_or_default().replace("&&", "\u{1}");
    // in some languages the letter comes at the end: "Novo (&N)"
    let s = s.rfind("(&").filter(|n| s[*n..].chars().count() == 4 && s.ends_with(')')).map_or(s.as_str(), |n| s[..n].trim_end()).replace('&', "");
    s.replace('\u{1}', "&").trim().chars().take(80).collect()
}
/// No group is empty, none begins or ends with a line.
fn tidy(l: Vec<Entry>) -> Vec<Entry> {
    let mut r: Vec<Entry> = vec![];
    for e in l {
        if !e.text.is_empty() || r.last().is_some_and(|x| !x.text.is_empty()) {
            r.push(e);
        }
    }
    if r.last().is_some_and(|x| x.text.is_empty()) {
        r.pop();
    }
    r
}
/// (what Windows makes new, what programs add). What our menu has already is left out.
pub fn split(l: Vec<Entry>) -> (Vec<Entry>, Vec<Entry>) {
    let is = |e: &Entry, v: &[&str]| v.iter().any(|v| e.verb.eq_ignore_ascii_case(v));
    let (mut new, mut rest) = (vec![], vec![]);
    for e in l {
        if e.kids.iter().any(|k| is(k, &["NewFolder"])) {
            new = e.kids;
        } else if !is(&e, &["paste", "pastelink", "undo", "redo", "refresh", "display", "personalize", "properties"]) {
            rest.push(e);
        }
    }
    (tidy(new), tidy(rest))
}
/// The menu that was asked for: it ends when this is dropped, unless something of it was chosen.
pub struct Programs(Option<ChildStdin>, Arc<Mutex<Child>>);
impl Drop for Programs {
    fn drop(&mut self) {
        if self.0.is_some() && let Ok(mut k) = self.1.lock() {
            let _ = k.kill();
        }
    }
}
impl Programs {
    pub fn start(home: &Home, then: impl FnOnce(Vec<Entry>) + Send + 'static, seen: bool, swap: Option<swap::Swap>) -> R<Self> {
        let mut k = Command::new(std::env::current_exe()?).arg("programs").arg("--data").arg(&home.data).creation_flags(CREATE_NO_WINDOW.0).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn()?;
        // the windows of what is chosen come to the front
        let _ = unsafe { AllowSetForegroundWindow(k.id()) };
        let (to, from) = (k.stdin.take().ok_or("no way in")?, k.stdout.take().ok_or("no way out")?);
        let k = Arc::new(Mutex::new(k));
        let mine = k.clone();
        std::thread::spawn(move || {
            let _ = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
            let mut l = BufReader::new(from).lines().map_while(std::result::Result::ok);
            then(l.next().and_then(|l| serde_json::from_str(&l).ok()).unwrap_or_default());
            for new in l {
                show(Path::new(&new), seen, swap.as_ref());
            }
            if let Ok(mut k) = mine.lock() {
                let _ = k.wait();
            }
        });
        Ok(Self(Some(to), k))
    }
    pub fn choose(mut self, id: u32) {
        if let Some(mut to) = self.0.take() {
            let _ = writeln!(to, "{id}");
        }
    }
}

thread_local!(static MENU: std::cell::RefCell<Option<IContextMenu2>> = const { std::cell::RefCell::new(None) });
unsafe extern "system" fn owner(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    unsafe { DefWindowProcW(h, m, w, l) }
}
fn open_sub(m: HMENU, n: i32) {
    let Some(c) = MENU.with_borrow(Clone::clone) else { return };
    let (w, l) = (WPARAM(m.0 as usize), LPARAM(n as isize));
    unsafe {
        let mut r = LRESULT(0);
        let _ = match c.cast::<IContextMenu3>() {
            Ok(c) => c.HandleMenuMsg2(WM_INITMENUPOPUP, w, l, Some(&mut r)),
            Err(_) => c.HandleMenuMsg(WM_INITMENUPOPUP, w, l),
        };
    }
}
fn read(c: &IContextMenu, m: HMENU, deep: u32) -> Vec<Entry> {
    let mut all = vec![];
    for n in 0..unsafe { GetMenuItemCount(Some(m)) }.clamp(0, 200) {
        let mut t = [0u16; 260];
        let mut i = MENUITEMINFOW { cbSize: size_of::<MENUITEMINFOW>() as u32, fMask: MIIM_FTYPE | MIIM_STATE | MIIM_ID | MIIM_SUBMENU | MIIM_STRING | MIIM_BITMAP, dwTypeData: PWSTR(t.as_mut_ptr()), cch: t.len() as u32 - 1, ..Default::default() };
        if unsafe { GetMenuItemInfoW(m, n as u32, true, &mut i) }.is_err() {
            continue;
        }
        if i.fType.contains(MFT_SEPARATOR) {
            all.push(Entry::default());
            continue;
        }
        let text = plain(&String::from_utf16_lossy(&t[..t.iter().position(|c| *c == 0).unwrap_or(0)]));
        if text.is_empty() {
            continue; // drawn by its program: there is nothing to read
        }
        let mut e = Entry { text, id: i.wID, on: i.fState.contains(MFS_CHECKED), off: i.fState.0 & MFS_DISABLED.0 != 0, ..Default::default() };
        if i.hSubMenu.is_invalid() {
            let mut v = [0u16; 128];
            if (1..0x7FFF).contains(&i.wID) && unsafe { c.GetCommandString((i.wID - 1) as usize, GCS_VERBW, None, PSTR(v.as_mut_ptr().cast()), v.len() as u32 - 1) }.is_ok() {
                e.verb = String::from_utf16_lossy(&v[..v.iter().position(|c| *c == 0).unwrap_or(0)]);
            }
        } else if deep < 3 {
            open_sub(i.hSubMenu, n);
            e.kids = tidy(read(c, i.hSubMenu, deep + 1));
            e.off |= e.kids.is_empty();
        }
        // the first ones are not pictures: they are names of the ones that Windows draws
        if i.hbmpItem.0 as isize > 16 {
            e.px = apps::pixels(i.hbmpItem).filter(|p| p.1[0] <= 64);
        }
        all.push(e);
    }
    all
}
fn names(dir: &Path) -> HashSet<PathBuf> {
    std::fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.path()).collect()
}
/// `programs`: says what the menu of the desktop has, waits for what was chosen, does it, and says what it made.
pub fn programs() -> R<()> {
    let r = chosen();
    if let Err(e) = &r {
        eprintln!("{e}");
    }
    let _ = std::io::stdout().flush();
    // the pieces of other programs that came with the menu may never let an ordinary end finish, and each menu would leave one
    unsafe { TerminateProcess(GetCurrentProcess(), u32::from(r.is_err()))? };
    r
}
fn chosen() -> R<()> {
    // before any piece of another program: one that never answers would keep this one here after the menu, and the bars, are gone
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let mut l = String::new();
        let _ = BufReader::new(std::io::stdin().take(32)).read_line(&mut l);
        match l.trim().parse::<u32>() {
            Ok(id) => _ = tx.send(id),
            Err(_) => _ = unsafe { TerminateProcess(GetCurrentProcess(), 0) }, // closed with nothing chosen
        }
    });
    unsafe {
        OleInitialize(None)?;
        let h = win::window(w!("DarkHubDeskMenu"), WS_EX_TOOLWINDOW, WS_POPUP, [0; 4], Some(owner))?;
        let c: IContextMenu = SHGetDesktopFolder()?.CreateViewObject(h)?;
        let m = CreatePopupMenu()?;
        c.QueryContextMenu(m, 0, 1, 0x7FFF, CMF_NORMAL).ok()?;
        MENU.set(c.cast().ok());
        println!("{}", serde_json::to_string(&read(&c, m, 0)).map_err(|e| e.to_string())?);
        std::io::stdout().flush()?;
        // chosen, or closed. Meanwhile what the programs started here goes on
        let id = loop {
            if let Ok(id) = rx.try_recv() {
                break id;
            }
            MsgWaitForMultipleObjectsEx(None, 15, QS_ALLINPUT, MWMO_INPUTAVAILABLE);
            win::pump();
        };
        if !(1..0x7FFF).contains(&id) {
            return Ok(());
        }
        let dir = folder();
        let was = dir.as_deref().map(names).unwrap_or_default();
        let before = windows_of_mine();
        let i = CMINVOKECOMMANDINFO { cbSize: size_of::<CMINVOKECOMMANDINFO>() as u32, hwnd: h, lpVerb: PCSTR((id - 1) as usize as *const u8), nShow: SW_SHOWNORMAL.0, ..Default::default() };
        let _ = c.InvokeCommand(&i);
        let (start, mut quiet, mut told) = (Instant::now(), Instant::now(), false);
        // it stays while something of it has a window, and a moment more: some begin on a thread of their own
        while quiet.elapsed() < Duration::from_secs(3) {
            MsgWaitForMultipleObjectsEx(None, 100, QS_ALLINPUT, MWMO_INPUTAVAILABLE);
            win::pump();
            if !told && start.elapsed() < Duration::from_secs(3) && let Some(new) = dir.as_deref().and_then(|d| names(d).into_iter().find(|p| !was.contains(p))) {
                told = true;
                println!("{}", new.display());
                std::io::stdout().flush()?;
            }
            if windows_of_mine().iter().any(|w| !before.contains(w)) {
                quiet = Instant::now();
            }
        }
        let _ = DestroyMenu(m);
    }
    Ok(())
}
/// The ones that a person can see: some pieces of programs keep one without a size for as long as they live.
fn windows_of_mine() -> Vec<isize> {
    unsafe extern "system" fn each(h: HWND, l: LPARAM) -> BOOL {
        unsafe {
            let (mut pid, mut r) = (0, RECT::default());
            GetWindowThreadProcessId(h, Some(&mut pid));
            if pid == GetCurrentProcessId() && IsWindowVisible(h).as_bool() && GetWindowRect(h, &mut r).is_ok() && r.right > r.left && r.bottom > r.top {
                (*(l.0 as *mut Vec<isize>)).push(h.0 as isize);
            }
        }
        true.into()
    }
    let mut all: Vec<isize> = vec![];
    let _ = unsafe { EnumWindows(Some(each), LPARAM(&raw mut all as isize)) };
    all
}

/// The person chose it here: it stays, and the page of DarkHub sees it.
/// `now`: the one in use, for when the file cannot be read.
pub fn set(home: &Home, now: &files::Config, f: impl FnOnce(&mut files::Config)) {
    let from = home.read().unwrap_or_else(|| now.clone());
    let mut c = from.clone();
    f(&mut c);
    if files::change(&home.data, &from, &c).is_ok() {
        tell_guard();
    }
}
/// The file of the choices is another one.
pub fn tell_guard() {
    if let Some(g) = win::find(None, None, w!("DarkHubDeskGuard")) {
        let _ = unsafe { PostMessageW(Some(g), WM_APP + files::RELOAD, WPARAM(0), LPARAM(0)) };
    }
}
/// What Win+D does: the desktop comes over the windows, and the next time they come back. On a thread of its own: Explorer
/// may take its time.
pub fn show_desktop() -> std::thread::JoinHandle<()> {
    std::thread::spawn(|| unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        if let Ok(s) = CoCreateInstance::<_, IShellDispatch4>(&Shell, None, CLSCTX_ALL) {
            let _ = s.ToggleDesktop();
        }
    })
}
/// What DarkHub has on now; nothing when it is closed.
pub fn hub(home: &Home) -> Vec<String> {
    let h: files::Hub = std::fs::read(home.dir().join(files::HUB)).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
    if h.pid > 0 && win::program_of(h.pid).is_some_and(|p| p.to_lowercase().ends_with("darkhub.exe")) { h.on } else { vec![] }
}
/// The terminal of Windows, or PowerShell, in this folder.
pub fn terminal(dir: &Path) -> (String, String) {
    let wt = std::env::var_os("LOCALAPPDATA").map(|l| Path::new(&l).join(r"Microsoft\WindowsApps\wt.exe")).filter(|p| std::fs::symlink_metadata(p).is_ok());
    let d = dir.display();
    wt.map_or_else(|| ("powershell.exe".into(), format!("-NoExit -Command \"Set-Location -LiteralPath '{}'\"", d.to_string().replace('\'', "''"))), |w| (w.to_string_lossy().into_owned(), format!("-d \"{d}\"")))
}
/// Visual Studio Code, where its installer puts it.
pub fn code() -> Option<PathBuf> {
    [("LOCALAPPDATA", r"Programs\Microsoft VS Code\Code.exe"), ("ProgramFiles", r"Microsoft VS Code\Code.exe")].iter().find_map(|(v, p)| Some(Path::new(&std::env::var_os(v)?).join(p)).filter(|p| p.is_file()))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn the_menu_of_windows_is_read_and_put_in_order() {
        assert_eq!(["N&ovo", "Fish && chips", "Novo (&N)", "Colar\tCtrl+V", "(a)"].map(plain), ["Novo", "Fish & chips", "Novo", "Colar", "(a)"]);
        let e = |t: &str, v: &str| Entry { text: t.into(), verb: v.into(), ..Default::default() };
        let line = Entry::default;
        let new = Entry { kids: vec![e("Pasta", "NewFolder"), line(), e("Texto", ".txt"), line()], ..e("Novo", "") };
        let (n, r) = split(vec![e("Colar", "Paste"), line(), e("Placa de vídeo", "x"), line(), new, line(), e("Personalizar", "Personalize")]);
        assert_eq!(n.iter().map(|x| x.text.as_str()).collect::<Vec<_>>(), ["Pasta", "", "Texto"]);
        assert_eq!(r.iter().map(|x| x.text.as_str()).collect::<Vec<_>>(), ["Placa de vídeo"]);
    }
    #[test]
    fn a_new_file_never_takes_the_place_of_another() {
        let d = std::env::temp_dir().join(format!("dh-desk-new-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        assert_eq!(free(&d, "Nova pasta", ""), d.join("Nova pasta"));
        std::fs::create_dir(d.join("Nova pasta")).unwrap();
        std::fs::write(d.join("a.txt"), "").unwrap();
        assert_eq!((free(&d, "Nova pasta", ""), free(&d, "a", ".txt")), (d.join("Nova pasta (2)"), d.join("a (2).txt")));
        std::fs::remove_dir_all(&d).unwrap();
    }
    /// Only looks at the desktop of this PC.
    #[test]
    fn the_desktop_says_how_it_is() {
        let _ = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
        let l = look().unwrap();
        assert!((16..=256).contains(&l.size) && folder().is_some_and(|f| f.is_dir()), "{l:?}");
    }
}
