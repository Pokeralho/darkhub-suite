//! The programs of the dock: which windows are open, what is pinned, and the name and icon of each.
use crate::{Home, win};
use desk_model::{files, sections};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Sender, channel};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Dwm::{DWMWA_CLOAKED, DwmGetWindowAttribute};
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::Storage::EnhancedStorage::{PKEY_AppUserModel_ID, PKEY_FileDescription};
use windows::Win32::System::Com::*;
use windows::Win32::System::Diagnostics::ToolHelp::*;
use windows::Win32::System::Threading::{OpenProcess, PROCESS_TERMINATE, TerminateProcess};
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::Shell::PropertiesSystem::{IPropertyStore, SHGetPropertyStoreForWindow};
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::*;

#[derive(Clone, Debug, PartialEq)]
pub struct Win {
    pub h: isize,
    /// The same for all the windows of one program: what Windows calls it, or its file.
    pub key: String,
    pub exe: String,
    pub title: String,
}
/// Something on the dock that stays there with nothing open.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Pin {
    pub key: String,
    /// A shortcut, a program or `shell:AppsFolder\...`.
    pub target: String,
    /// The program of a shortcut, when it has one.
    pub exe: String,
}
/// What the shell itself remembers.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Memory {
    pub pins: Option<Vec<Pin>>,
    pub profile: String,
    /// `None`: not asked yet. The name of the song goes to lrclib.net only with a yes.
    pub lyrics: Option<bool>,
    /// Of our Start menu: what is pinned there, and how many times each program was opened from it.
    pub start: Vec<String>,
    pub used: HashMap<String, u32>,
    /// The rule of the sections that holds, and the section of before it.
    pub turn: sections::Turn,
}
impl Memory {
    fn file(home: &Home) -> PathBuf {
        home.dir().join("shell.json")
    }
    pub fn load(home: &Home) -> Self {
        files::load(&Self::file(home)).unwrap_or_default()
    }
    pub fn save(&self, home: &Home) {
        let _ = files::save(&Self::file(home), self);
    }
    /// A rule of the sections takes the desktop to one of them, or gives back the one of before. `now`: the one that is
    /// seen. True: there is something to write down.
    pub fn follow(&mut self, due: Option<&str>, now: &str) -> bool {
        let was = self.turn.clone();
        match self.turn.step(due, now) {
            Some(id) => {
                self.profile = id;
                true
            }
            None => self.turn != was,
        }
    }
}
/// The files of the programs that have a window, in small letters, each once. Explorer is always there and says nothing.
pub fn exes(open: &[Win]) -> Vec<String> {
    let mut l: Vec<String> = open.iter().filter_map(|w| w.exe.rsplit('\\').next()).map(str::to_lowercase).filter(|e| !e.is_empty() && e != "explorer.exe").collect();
    l.sort();
    l.dedup();
    l
}

fn text(p: &IPropertyStore, k: &PROPERTYKEY) -> Option<String> {
    let v = unsafe { p.GetValue(k) }.ok()?;
    Some(v.to_string()).filter(|s| !s.is_empty() && !v.is_empty())
}
fn exe_of(h: HWND) -> String {
    whole_program(win::program(h).unwrap_or_default())
}
/// The windows of Steam are of a helper, some folders below the program that a person knows and opens.
fn whole_program(exe: String) -> String {
    if !exe.to_lowercase().ends_with(r"\steamwebhelper.exe") {
        return exe;
    }
    Path::new(&exe).ancestors().skip(2).take(4).map(|d| d.join("steam.exe")).find(|p| p.is_file()).map_or(exe, |p| p.to_string_lossy().into_owned())
}
/// The windows that a taskbar shows, from the front to the back.
#[derive(Default)]
pub struct Open(HashMap<isize, (u32, String, String)>);
impl Open {
    pub fn look(&mut self) -> Vec<Win> {
        unsafe extern "system" fn each(h: HWND, l: LPARAM) -> BOOL {
            unsafe { (*(l.0 as *mut Vec<HWND>)).push(h) };
            true.into()
        }
        let mut all: Vec<HWND> = vec![];
        let _ = unsafe { EnumWindows(Some(each), LPARAM(&raw mut all as isize)) };
        let mut l = vec![];
        for h in all.into_iter().filter(|h| on_a_taskbar(*h)) {
            let mut b = [0u16; 256];
            let n = unsafe { GetWindowTextW(h, &mut b) } as usize;
            let mut pid = 0;
            unsafe { GetWindowThreadProcessId(h, Some(&mut pid)) };
            // the same number may be another window later
            let known = self.0.get(&(h.0 as isize)).filter(|x| x.0 == pid).cloned();
            let (_, key, exe) = known.unwrap_or_else(|| {
                let exe = exe_of(h);
                let id = unsafe { SHGetPropertyStoreForWindow::<IPropertyStore>(h) }.ok().and_then(|p| text(&p, &PKEY_AppUserModel_ID));
                // the frame of the ones of the Store is there before it is known whose it is: asked again the next time
                let sure = id.is_some() || !exe.to_lowercase().ends_with(r"\applicationframehost.exe");
                let x = (pid, id.map_or_else(|| exe.to_lowercase(), |i| i.to_lowercase()), exe);
                if sure {
                    self.0.insert(h.0 as isize, x.clone());
                }
                x
            });
            l.push(Win { h: h.0 as isize, key, exe, title: String::from_utf16_lossy(&b[..n]) });
        }
        if self.0.len() > 400 {
            self.0.retain(|h, _| l.iter().any(|w| w.h == *h));
        }
        l
    }
}
fn on_a_taskbar(h: HWND) -> bool {
    unsafe {
        if !IsWindowVisible(h).as_bool() || GetWindowTextLengthW(h) == 0 {
            return false;
        }
        let ex = WINDOW_EX_STYLE(GetWindowLongPtrW(h, GWL_EXSTYLE) as u32);
        let owned = GetWindow(h, GW_OWNER).is_ok_and(|o| !o.is_invalid());
        if !ex.contains(WS_EX_APPWINDOW) && (owned || ex.contains(WS_EX_TOOLWINDOW) || ex.contains(WS_EX_NOACTIVATE)) {
            return false;
        }
        let mut cloaked = 0u32;
        let _ = DwmGetWindowAttribute(h, DWMWA_CLOAKED, (&raw mut cloaked).cast(), 4);
        cloaked == 0 && !["Progman", "WorkerW", "Windows.UI.Core.CoreWindow"].contains(&win::class_of(h).as_str())
    }
}

/// To the front. A window of an administrator does not listen to us, but Windows itself does it as Alt+Tab would.
pub fn show(h: isize) {
    let h = HWND(h as _);
    unsafe {
        // a question that the window is asking is what answers
        let h = Some(GetLastActivePopup(h)).filter(|p| IsWindowVisible(*p).as_bool()).unwrap_or(h);
        if IsIconic(h).as_bool() {
            let _ = ShowWindowAsync(h, SW_RESTORE);
        }
        if !SetForegroundWindow(h).as_bool() || IsIconic(h).as_bool() {
            SwitchToThisWindow(h, true);
        }
    }
}
pub fn minimize(h: isize) {
    let _ = unsafe { ShowWindowAsync(HWND(h as _), SW_MINIMIZE) };
}
pub fn close(h: isize) {
    let _ = unsafe { PostMessageW(Some(HWND(h as _)), WM_SYSCOMMAND, WPARAM(SC_CLOSE as usize), LPARAM(0)) };
}
/// Ends the programs of these windows at once, without asking them, as the Task Manager does. `exe`: the program itself, when
/// the windows are of a helper that it opened.
pub fn end(windows: Vec<isize>, exe: String) {
    std::thread::spawn(move || {
        let all = processes();
        let (pids, me) = (windows.iter().map(|w| owner(HWND(*w as _))), std::process::id());
        let mut l: Vec<u32> = vec![];
        for p in pids.flat_map(|p| chain(p, &all, |p| win::program_of(p).is_some_and(|e| e.eq_ignore_ascii_case(&exe)))) {
            if p > 4 && p != me && !l.contains(&p) && !win::program_of(p).is_some_and(|e| theirs(&e)) {
                l.push(p);
            }
        }
        l.retain(|p| unsafe {
            let Ok(h) = OpenProcess(PROCESS_TERMINATE, false, *p) else { return true };
            let done = TerminateProcess(h, 1).is_ok();
            let _ = CloseHandle(h);
            !done
        });
        // the ones of an administrator only listen to one: Windows asks the person
        let left: Vec<String> = l.iter().filter(|p| win::alive(**p)).map(|p| format!("/PID {p}")).collect();
        if !left.is_empty() {
            run("taskkill.exe", &format!("/F {}", left.join(" ")), Some("runas"));
        }
    });
}
/// Whose window it is. The ones of the Store live inside a frame of Windows.
fn owner(h: HWND) -> u32 {
    let of = |h| {
        let mut pid = 0;
        unsafe { GetWindowThreadProcessId(h, Some(&mut pid)) };
        pid
    };
    win::find(Some(h), None, w!("Windows.UI.Core.CoreWindow")).map_or_else(|| of(h), of)
}
/// Every process and who opened it.
fn processes() -> HashMap<u32, u32> {
    let mut all = HashMap::new();
    unsafe {
        let Ok(s) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else { return all };
        let mut e = PROCESSENTRY32W { dwSize: size_of::<PROCESSENTRY32W>() as u32, ..Default::default() };
        let mut more = Process32FirstW(s, &mut e).is_ok();
        while more {
            all.insert(e.th32ProcessID, e.th32ParentProcessID);
            more = Process32NextW(s, &mut e).is_ok();
        }
        let _ = CloseHandle(s);
    }
    all
}
/// A process, and over it who opened it while that is the same program: the first one comes first, or it would open the others again.
fn chain(pid: u32, all: &HashMap<u32, u32>, same: impl Fn(u32) -> bool) -> Vec<u32> {
    let mut l = vec![pid];
    while let Some(p) = all.get(&l[l.len() - 1]).filter(|p| l.len() < 6 && !l.contains(p) && same(**p)) {
        l.push(*p);
    }
    l.reverse();
    l
}
pub fn open(target: &str, args: &str) {
    run(target, args, None);
}
/// Windows asks the person before it lets it.
pub fn open_as_admin(target: &str) {
    run(target, "", Some("runas"));
}
fn run(target: &str, args: &str, how: Option<&'static str>) {
    let (t, a) = (HSTRING::from(target), HSTRING::from(args));
    // the shell may take its time, and the bar has to go on
    std::thread::spawn(move || unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let how = how.map(HSTRING::from);
        ShellExecuteW(None, how.as_ref().map_or(PCWSTR::null(), |h| PCWSTR(h.as_ptr())), &t, &a, None, SW_SHOWNORMAL);
    });
}
/// The keys that open the panels of Windows, as if pressed: there is no other way that Microsoft documents.
pub fn press(me: HWND, keys: &[VIRTUAL_KEY]) {
    // Windows drops the keys of who is not an administrator while a window of one is in front, as DarkHub itself is
    if unsafe { GetForegroundWindow() } != me {
        if !unsafe { SetForegroundWindow(me) }.as_bool() {
            nudge();
            let _ = unsafe { SetForegroundWindow(me) };
        }
        // a game that keeps the shortcuts of Windows quiet does so until it is really behind
        std::thread::sleep(std::time::Duration::from_millis(120));
    }
    press_with(keys);
}
/// A key that does not exist, from here: who typed last may put a window in front.
pub fn nudge() {
    press_with(&[VIRTUAL_KEY(0xE8)]);
}
/// Marked as ours, so that our Start menu does not take them for the person.
pub fn press_with(keys: &[VIRTUAL_KEY]) {
    let one = |k: VIRTUAL_KEY, up: bool| INPUT { r#type: INPUT_KEYBOARD, Anonymous: INPUT_0 { ki: KEYBDINPUT { wVk: k, dwExtraInfo: super::key::OURS, dwFlags: if up { KEYEVENTF_KEYUP } else { Default::default() }, ..Default::default() } } };
    let all: Vec<INPUT> = keys.iter().map(|k| one(*k, false)).chain(keys.iter().rev().map(|k| one(*k, true))).collect();
    unsafe { SendInput(&all, size_of::<INPUT>() as i32) };
}

/// The shortcuts that the person pinned to the taskbar of Windows, in the order they were made.
fn pinned() -> Vec<Pin> {
    let Some(dir) = std::env::var_os("APPDATA").map(|a| PathBuf::from(a).join(r"Microsoft\Internet Explorer\Quick Launch\User Pinned\TaskBar")) else { return vec![] };
    let mut l: Vec<_> = std::fs::read_dir(dir).into_iter().flatten().flatten().filter_map(|e| Some((e.metadata().ok()?.created().ok()?, e.path()))).filter(|x| x.1.extension().is_some_and(|x| x.eq_ignore_ascii_case("lnk"))).collect();
    l.sort();
    let mut all: Vec<(Pin, String)> = vec![];
    for (p, args) in l.into_iter().filter_map(|x| pin(&x.1)) {
        // Windows leaves shortcuts of programs that are gone, and second ones of the same program
        let gone = !p.exe.is_empty() && !Path::new(&p.exe).is_file();
        let twice = all.iter().any(|(o, a)| o.key == p.key || !p.exe.is_empty() && o.exe.eq_ignore_ascii_case(&p.exe) && *a == args);
        if !gone && !twice {
            all.push((p, args));
        }
    }
    all.into_iter().map(|x| x.0).collect()
}
/// The program of a shortcut, and what it is started with.
fn pin(lnk: &Path) -> Option<(Pin, String)> {
    unsafe {
        let l: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).ok()?;
        l.cast::<IPersistFile>().ok()?.Load(&HSTRING::from(lnk), STGM_READ).ok()?;
        let mut b = [0u16; 1024];
        let _ = l.GetPath(&mut b, std::ptr::null_mut(), 0);
        let mut exe = String::from_utf16_lossy(&b).trim_end_matches('\0').to_string();
        let id = l.cast::<IPropertyStore>().ok().and_then(|p| text(&p, &PKEY_AppUserModel_ID)).unwrap_or_default().to_lowercase();
        let name = lnk.file_stem()?.to_string_lossy().to_lowercase();
        if id == "microsoft.windows.explorer" || exe.is_empty() && name.contains("explorer") {
            return Some((explorer(), String::new()));
        }
        if exe.is_empty() && id.is_empty() {
            return None;
        }
        if exe.contains('%') {
            exe = String::new();
        }
        let mut b = [0u16; 1024];
        let _ = l.GetArguments(&mut b);
        let args = String::from_utf16_lossy(&b).trim_end_matches('\0').to_string();
        Some((Pin { key: if id.is_empty() { exe.to_lowercase() } else { id }, target: lnk.to_string_lossy().into_owned(), exe }, args))
    }
}
fn explorer() -> Pin {
    let exe = PathBuf::from(std::env::var_os("SystemRoot").unwrap_or_else(|| r"C:\Windows".into())).join("explorer.exe").to_string_lossy().into_owned();
    Pin { key: exe.to_lowercase(), target: exe.clone(), exe }
}
/// The first time: what is on the taskbar of Windows, and DarkHub.
pub fn first_pins() -> Vec<Pin> {
    let mut l = pinned();
    if !l.iter().any(|p| p.exe.to_lowercase().ends_with(r"\explorer.exe")) {
        l.insert(0, explorer());
    }
    if let Some(hub) = hub() && !l.iter().any(|p| p.exe.to_lowercase().ends_with(r"\darkhub.exe")) {
        let exe = hub.to_string_lossy().into_owned();
        l.push(Pin { key: exe.to_lowercase(), target: exe.clone(), exe });
    }
    l
}
/// DarkHub itself, beside this program.
pub fn hub() -> Option<PathBuf> {
    std::env::current_exe().ok().map(|e| e.with_file_name("DarkHub.exe")).filter(|e| e.is_file())
}
/// The explorer of DarkHub, beside this program.
pub fn folders() -> Option<PathBuf> {
    std::env::current_exe().ok().map(|e| e.with_file_name("DarkHubFiles.exe")).filter(|e| e.is_file())
}
fn theirs(exe: &str) -> bool {
    let e = exe.to_lowercase();
    e == "explorer.exe" || e.ends_with(r"\explorer.exe") || e == r"shell:appsfolder\microsoft.windows.explorer"
}
/// What our explorer opens in the place of the one of Windows: itself, and the folders of the person.
pub fn for_ours(target: &str, args: &str) -> Option<String> {
    if theirs(target) && args.is_empty() {
        return Some(String::new());
    }
    let is = |s: &&str| target.get(..6).is_some_and(|b| b.eq_ignore_ascii_case("shell:")) && target[6..].eq_ignore_ascii_case(s);
    ["Personal", "Downloads", "Desktop", "My Pictures", "My Music", "My Video", "Profile"].iter().any(|s| is(&s)).then(|| format!("\"{target}\""))
}
impl Pin {
    pub fn is(&self, w: &Win) -> bool {
        // one place on the dock for the folders, whoever shows them
        if theirs(&self.exe) && w.exe.to_lowercase().ends_with(r"\darkhubfiles.exe") {
            return true;
        }
        let same = !self.exe.is_empty() && self.exe.eq_ignore_ascii_case(&w.exe) && !w.exe.to_lowercase().ends_with("applicationframehost.exe");
        // two names given by the program itself are two programs: a page installed by the browser is not the browser
        self.key == w.key || same && (self.key.eq_ignore_ascii_case(&self.exe) || w.key.eq_ignore_ascii_case(&w.exe))
    }
}
/// Programs that DarkHub has a drawing for.
pub fn drawing(exe: &str) -> Option<&'static str> {
    let name = exe.rsplit('\\').next()?.to_lowercase();
    Some(match name.trim_end_matches(".exe") {
        "explorer" | "darkhubfiles" => "Folder",
        "darkhub" => "DarkHubMark",
        "windowsterminal" | "cmd" | "powershell" | "pwsh" | "wt" => "Terminal",
        "code" | "code - insiders" | "cursor" | "vscodium" | "zed" => "Code",
        "taskmgr" => "Activity",
        "systemsettings" => "Settings",
        "calculatorapp" => "Calculator",
        "notepad" => "FileText",
        "discord" => "Discord",
        "spotify" | "rizetune" => "Music",
        "githubdesktop" => "Github",
        _ => return None,
    })
}

/// Name and picture of a program, by its key.
pub struct Face {
    pub key: String,
    pub name: String,
    pub px: Option<(Vec<u8>, [u32; 2])>,
    /// Windows does not know the target: what is drawn and opened is the program itself.
    pub lost: bool,
}
/// Its key, its target and the program, for when Windows does not know the target.
pub type Ask = (String, String, String);
/// Asks Windows for them on a thread of its own: some take a second.
pub fn faces(told: impl Fn(Face) + Send + 'static) -> Sender<Ask> {
    let (tx, asked) = channel::<Ask>();
    std::thread::spawn(move || {
        let _ = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
        for (key, target, exe) in asked {
            // the ones of the Start menu are small and many
            let size = if key.starts_with("s:") { 64 } else { 128 };
            let (mut name, mut px) = face(&target, size);
            // a window may give itself a name that no shortcut has
            let lost = px.is_none() && target != exe && Path::new(&exe).is_file();
            if lost {
                (name, px) = face(&exe, size);
            }
            told(Face { key, name, px: px.map(|(p, s)| filled(p, s)), lost });
        }
    });
    tx
}
/// The icon of a program or of an `.ico` file, without the empty frame. COM must be started on the thread.
pub fn icon_of(file: &Path) -> Option<(Vec<u8>, [u32; 2])> {
    face(&file.to_string_lossy(), 128).1.map(|(p, s)| filled(p, s))
}
pub fn has_icon(file: &Path) -> bool {
    unsafe { ExtractIconExW(&HSTRING::from(file), -1, None, None, 0) > 0 }
}
fn face(target: &str, size: i32) -> (String, Option<(Vec<u8>, [u32; 2])>) {
    unsafe {
        let i: IShellItem2 = match SHCreateItemFromParsingName(&HSTRING::from(target), None) {
            Ok(i) => i,
            Err(_) => return (Path::new(target).file_stem().unwrap_or_default().to_string_lossy().into_owned(), None),
        };
        let own = |p: Result<PWSTR>| p.ok().and_then(|p| {
            let s = p.to_string().ok();
            CoTaskMemFree(Some(p.0.cast()));
            s.filter(|s| !s.trim().is_empty())
        });
        let shown = own(i.GetDisplayName(SIGDN_NORMALDISPLAY)).unwrap_or_default();
        let shown = shown.strip_suffix(".lnk").unwrap_or(&shown).to_string();
        let name = if target.to_lowercase().ends_with(".exe") { own(i.GetString(&PKEY_FileDescription)).unwrap_or(shown) } else { shown };
        let px = i.cast::<IShellItemImageFactory>().and_then(|f| f.GetImage(SIZE { cx: size, cy: size }, SIIGBF_ICONONLY | SIIGBF_BIGGERSIZEOK)).ok().and_then(|b| {
            let p = pixels(b);
            let _ = DeleteObject(b.into());
            p
        });
        (name.trim_end_matches(".exe").to_string(), px)
    }
}
pub fn pixels(b: HBITMAP) -> Option<(Vec<u8>, [u32; 2])> {
    unsafe {
        let mut m = BITMAP::default();
        GetObjectW(b.into(), size_of::<BITMAP>() as i32, Some((&raw mut m).cast()));
        let (w, h) = (m.bmWidth, m.bmHeight.abs());
        if !(1..=1024).contains(&w) || !(1..=1024).contains(&h) {
            return None;
        }
        let mut i = BITMAPINFO { bmiHeader: BITMAPINFOHEADER { biSize: size_of::<BITMAPINFOHEADER>() as u32, biWidth: w, biHeight: -h, biPlanes: 1, biBitCount: 32, ..Default::default() }, ..Default::default() };
        let mut px = vec![0u8; (w * h * 4) as usize];
        let dc = GetDC(None);
        let n = GetDIBits(dc, b, 0, h as u32, Some(px.as_mut_ptr().cast()), &mut i, DIB_RGB_COLORS);
        ReleaseDC(None, dc);
        if n == 0 {
            return None;
        }
        if px.chunks_exact(4).all(|p| p[3] == 0) {
            px.chunks_exact_mut(4).for_each(|p| p[3] = 255); // an old one, that says nothing of it
        }
        // some come with the colours whole and some already mixed with how solid they are: only the second is drawn right
        if px.chunks_exact(4).any(|p| p[..3].iter().any(|c| *c > p[3])) {
            for p in px.chunks_exact_mut(4) {
                for n in 0..3 {
                    p[n] = (u16::from(p[n]) * u16::from(p[3]) / 255) as u8;
                }
            }
        }
        Some((px, [w as u32, h as u32]))
    }
}
/// The icon of another program that is near the clock.
pub fn icon(h: HICON) -> Option<(Vec<u8>, [u32; 2])> {
    unsafe {
        let mut i = ICONINFO::default();
        GetIconInfo(h, &mut i).ok()?;
        let mut p = pixels(i.hbmColor);
        // where the mask says so, and the colours say nothing, the back is seen
        if let (Some((px, _)), Some((mask, _))) = (&mut p, pixels(i.hbmMask)) && px.chunks_exact(4).all(|p| p[3] == 255) {
            for (p, m) in px.chunks_exact_mut(4).zip(mask.chunks_exact(4)) {
                if m[0] > 127 {
                    p.fill(0);
                }
            }
        }
        for b in [i.hbmColor, i.hbmMask] {
            let _ = DeleteObject(b.into());
        }
        p
    }
}
/// A program with only small icons comes as a small one in the middle of an empty frame: what is left is the icon.
fn filled(px: Vec<u8>, [w, h]: [u32; 2]) -> (Vec<u8>, [u32; 2]) {
    let (mut a, mut b) = ([w, h], [0, 0]);
    // the frame is faint, and so are shadows
    for (n, _) in px.chunks_exact(4).enumerate().filter(|p| p.1[3] > 100) {
        let at = [n as u32 % w, n as u32 / w];
        for i in 0..2 {
            (a[i], b[i]) = (a[i].min(at[i]), b[i].max(at[i] + 1));
        }
    }
    let side = b[0].saturating_sub(a[0]).max(b[1].saturating_sub(a[1]));
    if side < 8 || side * 100 > w.min(h) * 84 {
        return (px, [w, h]);
    }
    let from = |i: usize, all: u32| ((a[i] + b[i]).saturating_sub(side) / 2).min(all - side);
    let (x, y) = (from(0, w), from(1, h));
    (px.chunks_exact(w as usize * 4).skip(y as usize).take(side as usize).flat_map(|l| &l[x as usize * 4..(x + side) as usize * 4]).copied().collect(), [side, side])
}
/// The same icon with one light: what was bright takes the colour whole, what was dark a part of it.
pub fn tint(px: &mut [u8], [r, g, b]: [f32; 3]) {
    let light = |p: &[u8]| (f32::from(p[0]) * 0.11 + f32::from(p[1]) * 0.59 + f32::from(p[2]) * 0.30) / f32::from(p[3].max(1));
    let (mut low, mut high) = (1.0f32, 0.0f32);
    for p in px.chunks_exact(4).filter(|p| p[3] > 230) {
        let l = light(p);
        (low, high) = (low.min(l), high.max(l));
    }
    let span = high - low; // less than nothing when no part of it is solid
    for p in px.chunks_exact_mut(4) {
        // an icon of one colour only is a shape: all of it lights up
        let k = if span < 0.12 { 1.0 } else { 0.22 + 0.78 * ((light(p) - low) / span).clamp(0.0, 1.0) };
        let a = f32::from(p[3]);
        (p[0], p[1], p[2]) = ((b * k * a) as u8, (g * k * a) as u8, (r * k * a) as u8);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn the_rules_see_the_programs_once() {
        let w = |exe: &str| Win { h: 1, key: String::new(), exe: exe.into(), title: "x".into() };
        assert_eq!(exes(&[w(r"C:\a\Code.exe"), w(r"C:\Windows\Explorer.EXE"), w(r"D:\code.exe"), w(""), w("game.exe")]), ["code.exe", "game.exe"]);
    }
    #[test]
    fn the_turn_of_the_rules_is_remembered() {
        // a file of before has no turn
        let mut m: Memory = serde_json::from_str(r#"{"profile":"calm"}"#).unwrap();
        assert!(!m.follow(None, "calm"));
        assert!(m.follow(Some("code"), "calm") && m.profile == "code");
        assert!(!m.follow(Some("code"), "code"));
        let mut again: Memory = serde_json::from_str(&serde_json::to_string(&m).unwrap()).unwrap();
        assert!(again == m && again.follow(None, "code") && again.profile == "calm");
    }
    #[test]
    fn programs_are_recognised() {
        let _ = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
        let e = explorer();
        let w = |key: &str, exe: &str| Win { h: 1, key: key.into(), exe: exe.into(), title: "x".into() };
        assert!(e.is(&w("c:\\windows\\explorer.exe", "C:\\WINDOWS\\Explorer.EXE")) && !e.is(&w("a", "C:\\a.exe")));
        assert!(e.is(&w(r"d:\x\darkhubfiles.exe", r"D:\x\DarkHubFiles.exe")) && drawing(r"D:\x\DarkHubFiles.exe") == Some("Folder"));
        assert_eq!(for_ours(&e.exe, ""), Some(String::new()));
        assert_eq!(for_ours("shell:Downloads", "").as_deref(), Some("\"shell:Downloads\""));
        for (t, a) in [(e.exe.as_str(), r"C:\x"), ("shell:RecycleBinFolder", ""), (r"C:\x\iexplorer.exe", ""), ("ms-settings:", "")] {
            assert_eq!(for_ours(t, a), None, "{t} {a}");
        }
        let browser = Pin { key: "browser".into(), exe: "C:\\b.exe".into(), ..Default::default() };
        assert!(browser.is(&w("c:\\b.exe", "C:\\b.exe")) && !browser.is(&w("browser.page", "C:\\b.exe")));
        assert_eq!((drawing(&e.exe), drawing(r"C:\x\a.exe")), (Some("Folder"), None));
        assert_eq!(whole_program(r"C:\x\a.exe".into()), r"C:\x\a.exe");
        let (name, px) = face(&e.target, 128);
        assert!(!name.is_empty() && px.as_ref().is_some_and(|p| p.1[0] >= 32), "{name}");
        let mut p = px.unwrap().0;
        tint(&mut p, [0.94, 0.91, 0.83]);
        assert!(p.chunks_exact(4).all(|p| p[0] <= p[3] && p[2] <= p[3]) && p.chunks_exact(4).any(|p| p[2] > 200));
        // the helper, who opened it and the first one; never the desktop that opened them all
        let who = HashMap::from([(9, 8), (8, 7), (7, 1), (1, 0)]);
        assert_eq!(chain(9, &who, |p| p >= 7), [7, 8, 9]);
        assert_eq!(chain(9, &who, |_| false), [9]);
        assert!(processes().contains_key(&std::process::id()));
        // a small icon in the middle of a faint frame fills the place; one that fills it already stays
        let draw = |from: usize, to: usize, frame: u8| (0..128 * 128).flat_map(|n| { let (x, y) = (n % 128, n / 128); [if (from..to).contains(&x) && (from..to).contains(&y) { 255 } else if x < 2 || y < 2 || x > 125 || y > 125 { frame } else { 0 }; 4] }).collect::<Vec<u8>>();
        let (p, size) = filled(draw(40, 88, 77), [128, 128]);
        assert!(size == [48, 48] && p.len() == 48 * 48 * 4 && p.iter().all(|c| *c == 255));
        assert_eq!(filled(draw(6, 122, 0), [128, 128]).1, [128, 128]);
        assert_eq!(filled(draw(0, 0, 77), [128, 128]).1, [128, 128]);
        // only looks: whatever is open on this PC
        assert!(Open::default().look().iter().all(|w| !w.key.is_empty() || w.exe.is_empty()));
    }
    /// What a day of use asks for again and again, on the programs of this PC. Only looks.
    #[test]
    fn asking_again_keeps_nothing() {
        // alone in a process: the other tests open theirs meanwhile
        if std::env::var_os("DESK_ALONE").is_none() {
            let o = std::process::Command::new(std::env::current_exe().unwrap()).args(["--exact", "shell::apps::tests::asking_again_keeps_nothing", "--nocapture"]).env("DESK_ALONE", "1").output().unwrap();
            let said = String::from_utf8_lossy(&o.stdout);
            assert!(o.status.success() && said.contains("1 passed"), "{said}{}", String::from_utf8_lossy(&o.stderr));
            return;
        }
        use windows::Win32::System::Threading::{GR_GDIOBJECTS, GR_USEROBJECTS, GetCurrentProcess, GetGuiResources, GetProcessHandleCount};
        let _ = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
        let exe = format!(r"{}\explorer.exe", std::env::var("SystemRoot").unwrap());
        let turn = || {
            assert!(face(&exe, 48).1.is_some());
            Open::default().look();
            super::super::desktop::look();
            win::monitors();
            win::program_of(std::process::id()).unwrap();
        };
        let count = || unsafe {
            let (me, mut n) = (GetCurrentProcess(), 0);
            GetProcessHandleCount(me, &mut n).unwrap();
            [n, GetGuiResources(me, GR_GDIOBJECTS), GetGuiResources(me, GR_USEROBJECTS)]
        };
        (0..20).for_each(|_| turn());
        let was = count();
        (0..300).for_each(|_| turn());
        let now = count();
        println!("handles, GDI, windows: {was:?} {now:?}");
        // one kept in each turn would be 300
        assert!(now.iter().zip(was).all(|(now, was)| *now < was + 50), "{was:?} {now:?}");
    }
}
