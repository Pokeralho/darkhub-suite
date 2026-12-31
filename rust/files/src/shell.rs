//! What Windows does for the explorer: copying, moving and deleting (only its question about the
//! administrator opens; the rest is in `task.rs`), the clipboard, dragging, thumbnails, and the menu that other programs add to.
use crate::loose;
use crate::swift;
use crate::task::{self, Step, Talk, What, key};
use eframe::egui::ColorImage;
use std::collections::HashSet;
use std::ffi::OsString;
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::Com::*;
use windows::Win32::System::DataExchange::*;
use windows::Win32::System::Memory::{GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalUnlock};
use windows::Win32::System::Ole::*;
use windows::Win32::System::SystemServices::{MK_CONTROL, MK_SHIFT, MODIFIERKEYS_FLAGS};
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::*;

fn item(p: &Path) -> Result<IShellItem> {
    unsafe { SHCreateItemFromParsingName(&HSTRING::from(p.as_os_str()), None) }
}
fn path_of(i: &IShellItem) -> Option<PathBuf> {
    unsafe {
        let p = i.GetDisplayName(SIGDN_FILESYSPATH).ok()?;
        let s = OsString::from_wide(p.as_wide());
        CoTaskMemFree(Some(p.0.cast()));
        Some(s.into())
    }
}
fn list(l: &[PathBuf]) -> Result<IShellItemArray> {
    unsafe {
        let ids: Vec<_> = l.iter().map(|p| ILCreateFromPathW(&HSTRING::from(p.as_os_str()))).filter(|i| !i.is_null()).collect();
        let r = if ids.is_empty() { Err(ERROR_FILE_NOT_FOUND.into()) } else { SHCreateShellItemArrayFromIDLists(&ids.iter().map(|i| i.cast_const()).collect::<Vec<_>>()) };
        ids.iter().for_each(|i| ILFree(Some(*i)));
        r
    }
}

/// Runs what may open windows of Windows on a thread of its own, and stays while they are open.
pub fn aside(f: impl FnOnce(HWND) + Send + 'static) {
    std::thread::spawn(move || unsafe {
        let _ = OleInitialize(None);
        if let Ok(h) = owner() {
            f(h);
            let (mut quiet, mut m) = (0, MSG::default());
            while quiet < 20 {
                MsgWaitForMultipleObjectsEx(None, 100, QS_ALLINPUT, MWMO_INPUTAVAILABLE);
                while PeekMessageW(&mut m, None, 0, 0, PM_REMOVE).as_bool() {
                    let _ = TranslateMessage(&m);
                    DispatchMessageW(&m);
                }
                let mut seen = false;
                let _ = EnumThreadWindows(windows::Win32::System::Threading::GetCurrentThreadId(), Some(any), LPARAM(&raw mut seen as isize));
                quiet = if seen { 0 } else { quiet + 1 };
            }
            let _ = DestroyWindow(h);
        }
        OleUninitialize();
    });
    unsafe extern "system" fn any(h: HWND, l: LPARAM) -> BOOL {
        unsafe {
            *(l.0 as *mut bool) |= IsWindowVisible(h).as_bool() && class(h) != OWNER;
        }
        true.into()
    }
    fn class(h: HWND) -> String {
        let mut n = [0; 64];
        let len = unsafe { GetClassNameW(h, &mut n) } as usize;
        String::from_utf16_lossy(&n[..len])
    }
}
const OWNER: &str = "DarkHubFilesOwner";
thread_local! {
    /// The menu that is open draws some of its lines itself.
    static MENU: std::cell::RefCell<Option<IContextMenu2>> = const { std::cell::RefCell::new(None) };
}
fn owner() -> Result<HWND> {
    unsafe extern "system" fn heard(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
        unsafe {
            if [WM_INITMENUPOPUP, WM_DRAWITEM, WM_MEASUREITEM, WM_MENUCHAR].contains(&m) && let Some(c) = MENU.with_borrow(Clone::clone) {
                let mut r = LRESULT(0);
                if let Ok(c) = c.cast::<IContextMenu3>() {
                    if c.HandleMenuMsg2(m, w, l, Some(&mut r)).is_ok() {
                        return r;
                    }
                } else if c.HandleMenuMsg(m, w, l).is_ok() {
                    return LRESULT(isize::from(m != WM_INITMENUPOPUP));
                }
            }
            DefWindowProcW(h, m, w, l)
        }
    }
    unsafe {
        let name = HSTRING::from(OWNER);
        RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(heard), lpszClassName: PCWSTR(name.as_ptr()), ..Default::default() });
        let mut at = POINT::default();
        let _ = GetCursorPos(&mut at);
        CreateWindowExW(WS_EX_TOOLWINDOW | WS_EX_TOPMOST, &name, w!(""), WS_POPUP, at.x, at.y, 1, 1, None, None, None, None)
    }
}

fn run(p: &Path, verb: Option<PCWSTR>, args: &str) {
    let (file, dir, args) = (HSTRING::from(p.as_os_str()), p.parent().map(|d| HSTRING::from(d.as_os_str())), HSTRING::from(args));
    let mut i = SHELLEXECUTEINFOW {
        cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_INVOKEIDLIST | SEE_MASK_NOASYNC,
        lpVerb: verb.unwrap_or(PCWSTR::null()),
        lpFile: PCWSTR(file.as_ptr()),
        lpParameters: PCWSTR(args.as_ptr()),
        lpDirectory: dir.as_ref().map_or(PCWSTR::null(), |d| PCWSTR(d.as_ptr())),
        nShow: SW_SHOWNORMAL.0,
        ..Default::default()
    };
    let _ = unsafe { ShellExecuteExW(&mut i) }; // Windows itself says what went wrong
}
/// As a double click does.
pub fn open(l: Vec<PathBuf>) {
    aside(move |_| l.iter().for_each(|p| run(p, None, "")));
}
/// A shortcut to a folder is a way into it, here in this window. It may ask another computer.
pub fn leads(p: &Path) -> Option<PathBuf> {
    let com = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE) };
    let to = item(p).and_then(|i| unsafe { i.BindToHandler::<_, IShellItem>(None, &BHID_LinkTargetItem) }).ok().and_then(|i| path_of(&i)).filter(|d| d.is_dir());
    if com.is_ok() {
        unsafe { CoUninitialize() };
    }
    to
}
pub fn as_administrator(p: PathBuf) {
    aside(move |_| run(&p, Some(w!("runas")), ""));
}
pub fn open_with(p: PathBuf) {
    aside(move |_| run(&p, Some(w!("openas")), ""));
}
/// A program with a folder as the place where it begins.
pub fn start(program: PathBuf, args: String, dir: PathBuf) {
    aside(move |_| unsafe {
        ShellExecuteW(None, None, &HSTRING::from(program.as_os_str()), &HSTRING::from(args), &HSTRING::from(dir.as_os_str()), SW_SHOWNORMAL);
    });
}
pub fn properties(l: Vec<PathBuf>) {
    aside(move |h| {
        let _ = verb(h, &l, s!("properties"));
    });
}
fn context(l: &[PathBuf]) -> Result<IContextMenu> {
    unsafe { list(l)?.BindToHandler(None, &BHID_SFUIObject) }
}
fn verb(h: HWND, l: &[PathBuf], v: PCSTR) -> Result<()> {
    let i = CMINVOKECOMMANDINFO { cbSize: size_of::<CMINVOKECOMMANDINFO>() as u32, hwnd: h, lpVerb: v, nShow: SW_SHOWNORMAL.0, ..Default::default() };
    unsafe {
        let (c, m) = (context(l)?, CreatePopupMenu()?);
        let r = c.QueryContextMenu(m, 0, 1, 0x7FFF, CMF_NORMAL).ok().and_then(|()| c.InvokeCommand(&i));
        let _ = DestroyMenu(m);
        r
    }
}
/// The menu of Windows for these files, with what other programs put in it, where the mouse is.
pub fn menu(l: Vec<PathBuf>, done: impl FnOnce() + Send + 'static) {
    aside(move |h| unsafe {
        let shown = || -> Result<()> {
            let (c, m) = (context(&l)?, CreatePopupMenu()?);
            c.QueryContextMenu(m, 0, 1, 0x7FFF, CMF_NORMAL | CMF_EXTENDEDVERBS).ok()?;
            MENU.set(c.cast().ok());
            let mut at = POINT::default();
            GetCursorPos(&mut at)?;
            let _ = ShowWindow(h, SW_SHOWNA);
            let _ = SetForegroundWindow(h); // or it would not close with a click elsewhere
            let n = TrackPopupMenuEx(m, (TPM_RETURNCMD | TPM_RIGHTBUTTON).0, at.x, at.y, h, None).0;
            MENU.set(None);
            let _ = ShowWindow(h, SW_HIDE);
            if n > 0 {
                let i = CMINVOKECOMMANDINFO { cbSize: size_of::<CMINVOKECOMMANDINFO>() as u32, hwnd: h, lpVerb: PCSTR((n - 1) as usize as *const u8), nShow: SW_SHOWNORMAL.0, ..Default::default() };
                let _ = c.InvokeCommand(&i);
            }
            let _ = DestroyMenu(m);
            Ok(())
        };
        let _ = shown();
        done();
    });
}

/// Something that changes files.
#[derive(Clone, Debug)]
pub enum Do {
    Copy(Vec<PathBuf>, PathBuf),
    Move(Vec<PathBuf>, PathBuf),
    Bin(Vec<PathBuf>),
    /// Not to the Recycle Bin: the person was asked.
    Delete(Vec<PathBuf>),
    /// New names, in the same folder.
    Rename(Vec<(PathBuf, String)>),
    /// The same new name for all, each with its number.
    Number(Vec<PathBuf>, String),
    /// Where, and the name: with a number when there is one already.
    Folder(PathBuf, String),
    File(PathBuf, String),
    Undo(Vec<Back>),
    /// What is on no disk (`loose.rs`), to this folder: what another program let go here, or what the clipboard has.
    Loose(PathBuf, Option<loose::Held>),
    /// What an earlier one could not do, once more. True: they are moved.
    Again(Vec<Step>, bool),
}
impl Do {
    fn what(&self) -> What {
        match self {
            Do::Copy(..) | Do::Loose(..) | Do::Again(_, false) => What::Copy,
            Do::Move(..) | Do::Again(_, true) => What::Move,
            Do::Bin(_) => What::Bin,
            Do::Delete(_) => What::Delete,
            Do::Undo(_) => What::Undo,
            _ => What::Other,
        }
    }
}
/// What takes one of them back.
#[derive(Clone, Debug, PartialEq)]
pub enum Back {
    /// From here to this folder, with this name.
    Move(PathBuf, PathBuf, String),
    /// Something that did not exist before.
    Bin(PathBuf),
    /// A folder that was left empty and went away: it comes first, for what goes back into it.
    Dir(PathBuf),
}
#[derive(Default, Debug)]
pub struct Done {
    pub error: Option<String>,
    /// What there is now.
    pub new: Vec<PathBuf>,
    pub back: Vec<Back>,
    /// The person gave up, or something was left as it was.
    pub stopped: bool,
    /// Of an undo: what did not go back and still can.
    pub left: Vec<Back>,
    /// Of an undo: how many were not there any more, or had no folder to go back to.
    pub gone: usize,
    /// Folders that took in the ones that came.
    pub joined: Vec<PathBuf>,
    /// What could not be done, and why.
    pub failed: Vec<(PathBuf, String)>,
    /// The same for those alone.
    pub again: Option<Do>,
}

#[derive(Default)]
struct Seen {
    done: Done,
    /// What was in the folder before: joined or replaced, it cannot simply go back.
    was: HashSet<String>,
    /// Only what is right in these folders is told, and not what is inside a folder that went whole.
    to: HashSet<String>,
    /// The person was asked about all that was there: anything else that shows up is not replaced.
    asked: bool,
    failed: Vec<(Step, HRESULT)>,
    undo: bool,
    /// Of an undo: from where something went back.
    went: HashSet<String>,
}
#[implement(IFileOperationProgressSink)]
struct Sink(Arc<Mutex<Seen>>);
impl Sink {
    /// Before one goes to that folder: a file that came there meanwhile was not in any question.
    fn free(&self, i: Option<&IShellItem>, to: Option<&IShellItem>, name: &PCWSTR) -> Result<()> {
        let s = self.0.lock().unwrap_or_else(|e| e.into_inner());
        if s.asked && let (Some(from), Some(to)) = (i.and_then(path_of), to.and_then(path_of)) {
            let to = Step { from, to, name: text(name) }.dest();
            if !s.was.contains(&key(&to)) && std::fs::symlink_metadata(&to).is_ok_and(|m| !m.is_dir()) {
                return Err(COPYENGINE_E_USER_CANCELLED.into());
            }
        }
        Ok(())
    }
    fn fail(&self, i: Option<&IShellItem>, to: Option<&IShellItem>, name: Option<&PCWSTR>, how: HRESULT) {
        let Some(from) = i.and_then(path_of) else { return };
        if how.is_ok() {
            // as administrator Windows tells first that it could not, and then that it did
            self.0.lock().unwrap_or_else(|e| e.into_inner()).failed.retain(|f| f.0.from != from);
        } else if !gave_up(&how.into()) {
            let to = to.and_then(path_of).or_else(|| from.parent().map(Path::to_path_buf)).unwrap_or_default();
            self.0.lock().unwrap_or_else(|e| e.into_inner()).failed.push((Step { from, to, name: name.and_then(text) }, how));
        }
    }
    /// `from`: where it was, when it can go back there.
    fn note(&self, new: Option<&IShellItem>, from: Option<PathBuf>, how: HRESULT) {
        let Some(new) = new.filter(|_| how.is_ok()).and_then(path_of) else { return };
        let mut s = self.0.lock().unwrap_or_else(|e| e.into_inner());
        if s.undo && let Some(f) = &from {
            s.went.insert(key(f));
        }
        if !s.to.is_empty() && !new.parent().is_some_and(|d| s.to.contains(&key(d))) {
            return;
        }
        // the second with the same name took the place of the first, which cannot come back
        let twice = !s.undo && s.done.new.contains(&new);
        if twice {
            s.done.back.retain(|b| !matches!(b, Back::Move(p, ..) | Back::Bin(p) if *p == new));
        }
        if !s.undo && !s.was.contains(&key(&new)) {
            s.done.back.push(match &from {
                Some(f) => match (f.parent(), f.file_name()) {
                    (Some(d), Some(n)) => Back::Move(new.clone(), d.into(), n.to_string_lossy().into_owned()),
                    _ => return,
                },
                None => Back::Bin(new.clone()),
            });
        }
        if !twice {
            s.done.new.push(new);
        }
    }
}
#[allow(non_snake_case)]
impl IFileOperationProgressSink_Impl for Sink_Impl {
    fn StartOperations(&self) -> Result<()> { Ok(()) }
    fn FinishOperations(&self, _: HRESULT) -> Result<()> { Ok(()) }
    fn PreRenameItem(&self, _: u32, _: Ref<IShellItem>, _: &PCWSTR) -> Result<()> { Ok(()) }
    fn PostRenameItem(&self, _: u32, i: Ref<IShellItem>, _: &PCWSTR, how: HRESULT, new: Ref<IShellItem>) -> Result<()> {
        self.fail(i.as_ref(), None, None, how);
        self.note(new.as_ref(), i.as_ref().and_then(path_of), how);
        Ok(())
    }
    fn PreMoveItem(&self, _: u32, i: Ref<IShellItem>, to: Ref<IShellItem>, name: &PCWSTR) -> Result<()> { self.free(i.as_ref(), to.as_ref(), name) }
    fn PostMoveItem(&self, _: u32, i: Ref<IShellItem>, to: Ref<IShellItem>, name: &PCWSTR, how: HRESULT, new: Ref<IShellItem>) -> Result<()> {
        self.fail(i.as_ref(), to.as_ref(), Some(name), how);
        self.note(new.as_ref(), i.as_ref().and_then(path_of), how);
        Ok(())
    }
    fn PreCopyItem(&self, _: u32, i: Ref<IShellItem>, to: Ref<IShellItem>, name: &PCWSTR) -> Result<()> { self.free(i.as_ref(), to.as_ref(), name) }
    fn PostCopyItem(&self, _: u32, i: Ref<IShellItem>, to: Ref<IShellItem>, name: &PCWSTR, how: HRESULT, new: Ref<IShellItem>) -> Result<()> {
        self.fail(i.as_ref(), to.as_ref(), Some(name), how);
        self.note(new.as_ref(), None, how);
        Ok(())
    }
    fn PreDeleteItem(&self, _: u32, _: Ref<IShellItem>) -> Result<()> { Ok(()) }
    fn PostDeleteItem(&self, _: u32, i: Ref<IShellItem>, how: HRESULT, new: Ref<IShellItem>) -> Result<()> {
        self.fail(i.as_ref(), None, None, how);
        if how.is_ok() && let Some(from) = i.as_ref().and_then(path_of) {
            let mut s = self.0.lock().unwrap_or_else(|e| e.into_inner());
            if s.undo {
                s.went.insert(key(&from));
            }
        }
        // `new` is what it became inside the Recycle Bin
        if let (Some(from), Some(new)) = (i.as_ref().and_then(path_of), new.as_ref().and_then(path_of)) && how.is_ok() {
            let mut s = self.0.lock().unwrap_or_else(|e| e.into_inner());
            if !s.undo && let (Some(d), Some(n)) = (from.parent(), from.file_name()) {
                s.done.back.push(Back::Move(new, d.into(), n.to_string_lossy().into_owned()));
            }
        }
        Ok(())
    }
    fn PreNewItem(&self, _: u32, _: Ref<IShellItem>, _: &PCWSTR) -> Result<()> { Ok(()) }
    fn PostNewItem(&self, _: u32, to: Ref<IShellItem>, name: &PCWSTR, _: &PCWSTR, _: u32, how: HRESULT, new: Ref<IShellItem>) -> Result<()> {
        if let (Some(to), Some(name)) = (to.as_ref().and_then(path_of), text(name)) {
            let from = to.join(&name);
            self.0.lock().unwrap_or_else(|e| e.into_inner()).failed.retain(|f| f.0.from != from);
        }
        if how.is_err() && !gave_up(&how.into()) && let (Some(to), Some(name)) = (to.as_ref().and_then(path_of), text(name)) {
            self.0.lock().unwrap_or_else(|e| e.into_inner()).failed.push((Step { from: to.join(name), to, name: None }, how));
        }
        self.note(new.as_ref(), None, how);
        Ok(())
    }
    fn UpdateProgress(&self, _: u32, _: u32) -> Result<()> { Ok(()) }
    fn ResetTimer(&self) -> Result<()> { Ok(()) }
    fn PauseTimer(&self) -> Result<()> { Ok(()) }
    fn ResumeTimer(&self) -> Result<()> { Ok(()) }
}

/// `Nova pasta`, or `Nova pasta 2` when there is one.
fn free_name(dir: &Path, name: &str) -> String {
    let (a, end) = crate::disk::split(name);
    (1..).map(|n| if n == 1 { name.into() } else { format!("{a} {n}{end}") }).find(|n: &String| std::fs::symlink_metadata(dir.join(n)).is_err()).unwrap_or_default()
}
/// `foto (1).jpg`, `foto (2).png`: each keeps its own end, and no one that is there is replaced.
pub fn numbered(l: &[PathBuf], name: &str, there: impl Fn(&Path) -> bool) -> Vec<(PathBuf, String)> {
    let ends = |p: &Path| crate::disk::split(&crate::app::named(p)).1.to_string();
    // written with the end of one of them, or without any
    let base = l.iter().map(|p| ends(p)).find_map(|e| name.strip_suffix(&*e).filter(|b| !e.is_empty() && !b.is_empty())).unwrap_or(name).trim_end();
    let mut n = 0;
    l.iter().map(|p| loop {
        n += 1;
        let new = format!("{base} ({n}){}", if p.is_dir() { String::new() } else { ends(p) });
        let to = p.with_file_name(&new);
        if to == *p || !there(&to) {
            return (p.clone(), new);
        }
    }).filter(|(p, new)| crate::app::named(p) != *new).collect()
}
/// The person closed a window of Windows: nothing went wrong.
fn gave_up(e: &Error) -> bool {
    let c = e.code();
    c == HRESULT::from_win32(ERROR_CANCELLED.0) || c == E_ABORT || c == COPYENGINE_E_USER_CANCELLED || c == COPYENGINE_E_CANCELLED
}
fn said(e: &Error) -> String {
    let m = e.message();
    // the ones of its copies have no words
    if m.trim().is_empty() { format!("Windows: 0x{:08X}", e.code().0) } else { m }
}
fn text(p: &PCWSTR) -> Option<String> {
    if p.is_null() { return None }
    unsafe { p.to_string() }.ok().filter(|s| !s.is_empty())
}
/// How far Windows is, told to the window of DarkHub: its own never opens.
#[implement(IOperationsProgressDialog)]
struct Far(Arc<Talk>);
#[allow(non_snake_case)]
impl IOperationsProgressDialog_Impl for Far_Impl {
    fn StartProgressDialog(&self, _: HWND, _: u32) -> Result<()> { Ok(()) }
    fn StopProgressDialog(&self) -> Result<()> { Ok(()) }
    fn SetOperation(&self, _: SPACTION) -> Result<()> { Ok(()) }
    fn SetMode(&self, _: u32) -> Result<()> { Ok(()) }
    fn UpdateProgress(&self, points: u64, all: u64, size: u64, sizes: u64, items: u64, many: u64) -> Result<()> {
        self.0.progress(points as f32 / all.max(1) as f32, (size, sizes), (items, many));
        Ok(())
    }
    fn UpdateLocations(&self, _: Ref<IShellItem>, _: Ref<IShellItem>, i: Ref<IShellItem>) -> Result<()> {
        if let Some(p) = i.as_ref().and_then(path_of) {
            self.0.item(crate::app::named(&p));
        }
        Ok(())
    }
    fn ResetTimer(&self) -> Result<()> { Ok(()) }
    fn PauseTimer(&self) -> Result<()> { Ok(()) }
    fn ResumeTimer(&self) -> Result<()> { Ok(()) }
    fn GetMilliseconds(&self, a: *mut u64, b: *mut u64) -> Result<()> {
        for p in [a, b] {
            if !p.is_null() {
                unsafe { p.write(0) };
            }
        }
        Ok(())
    }
    fn GetOperationStatus(&self) -> Result<PropertiesSystem::PDOPSTATUS> {
        Ok(if self.0.stopped() { PropertiesSystem::PDOPS_CANCELLED } else { PropertiesSystem::PDOPS_RUNNING })
    }
}

/// Longer than what a Windows as it was installed takes (`LongPathsEnabled` off): it only says that nothing is there.
fn too_long(p: &Path) -> bool {
    #[link(name = "ntdll", kind = "raw-dylib")]
    unsafe extern "system" {
        fn RtlAreLongPathsEnabled() -> u8;
    }
    // SAFETY: a question without arguments, there since Windows 10 1607
    p.as_os_str().encode_wide().count() > 247 && unsafe { RtlAreLongPathsEnabled() } == 0
}
fn long_words() -> String {
    dh_core::i18n::I18n::new(dh_core::settings::lang()).tx("Caminho longo demais para este Windows. No Otimizador do DarkHub, ligue \"Permitir caminhos de arquivo com mais de 260 caracteres\" e abra o explorador de novo", "This path is too long for this Windows. In the Optimizer of DarkHub, turn on \"Allow file paths longer than 260 characters\" and open the explorer again").into()
}
/// Why one of them could not be done, in the words of a person.
fn why(c: HRESULT, p: &Path) -> String {
    let t = dh_core::i18n::I18n::new(dh_core::settings::lang());
    let w = |e: WIN32_ERROR| c == HRESULT::from_win32(e.0);
    if w(ERROR_SHARING_VIOLATION) || w(ERROR_LOCK_VIOLATION) || c == COPYENGINE_E_SHARING_VIOLATION_SRC || c == COPYENGINE_E_SHARING_VIOLATION_DEST {
        let l = task::holders(p);
        return if l.is_empty() { t.tx("Está aberto em outro programa", "It is open in another program").into() } else { format!("{} {}", t.tx("Está aberto em:", "It is open in:"), l.join(", ")) };
    }
    if denied(c) {
        return t.tx("Você não tem permissão para mexer aqui", "You have no permission to change this").into();
    }
    if w(ERROR_DISK_FULL) || w(ERROR_HANDLE_DISK_FULL) || [COPYENGINE_E_DISK_FULL, COPYENGINE_E_DISK_FULL_CLEAN, COPYENGINE_E_REMOVABLE_FULL].contains(&c) {
        return t.tx("Não cabe: o disco ficou sem espaço", "It does not fit: the disk has no room").into();
    }
    if c == COPYENGINE_E_FILE_TOO_LARGE || w(ERROR_FILE_TOO_LARGE) {
        return t.tx("Grande demais para este disco. Em FAT32, um arquivo só vai até 4 GB", "Too large for this disk. In FAT32 a file goes only up to 4 GB").into();
    }
    if w(ERROR_FILE_NOT_FOUND) || w(ERROR_PATH_NOT_FOUND) || [COPYENGINE_E_PATH_NOT_FOUND_SRC, COPYENGINE_E_PATH_NOT_FOUND_DEST].contains(&c) {
        return t.tx("Não está mais lá", "It is not there any more").into();
    }
    if [COPYENGINE_E_DEST_SUBTREE, COPYENGINE_E_DEST_SAME_TREE].contains(&c) {
        return t.tx("Uma pasta não pode ir para dentro dela mesma", "A folder cannot go into itself").into();
    }
    if [COPYENGINE_E_RECYCLE_FORCE_NUKE, COPYENGINE_E_RECYCLE_SIZE_TOO_BIG, COPYENGINE_E_RECYCLE_PATH_TOO_LONG, COPYENGINE_E_RECYCLE_BIN_NOT_FOUND].contains(&c) {
        return t.tx("Não cabe na Lixeira. Shift+Delete apaga de vez", "It does not fit in the Recycle Bin. Shift+Delete deletes it for good").into();
    }
    if [COPYENGINE_E_NET_DISCONNECT_SRC, COPYENGINE_E_NET_DISCONNECT_DEST, COPYENGINE_E_CANT_REACH_SOURCE].contains(&c) {
        return t.tx("A rede ou o disco parou de responder", "The network or the disk stopped answering").into();
    }
    if w(ERROR_CRC) || w(ERROR_IO_DEVICE) {
        return t.tx("O disco não consegue ler este arquivo. Ele pode estar com defeito", "The disk cannot read this file. It may be failing").into();
    }
    said(&c.into())
}
/// Whether what is deleted there is gone for good: a stick, a card and a folder of the network have no Recycle Bin.
pub fn binless(p: &Path) -> bool {
    use windows::Win32::Storage::FileSystem::GetDriveTypeW;
    let s = p.to_string_lossy();
    s.starts_with(r"\\") && !s.starts_with(r"\\?\") || p.components().next().is_some_and(|c| {
        let root = format!("{}\\", c.as_os_str().to_string_lossy());
        matches!(unsafe { GetDriveTypeW(&HSTRING::from(root)) }, 2 | 4) // removable, remote
    })
}

/// Does it and waits, on a thread that is not the window's. `over`: the window that the question of Windows about the
/// administrator opens over. All the others are asked and told through `talk`.
pub fn work(what: Do, over: isize, talk: &Arc<Talk>) -> Done {
    use windows::Win32::System::Power::{ES_CONTINUOUS, ES_SYSTEM_REQUIRED, SetThreadExecutionState};
    let com = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE) };
    unsafe { SetThreadExecutionState(ES_CONTINUOUS | ES_SYSTEM_REQUIRED) }; // the PC does not sleep in the middle
    let long = match &what {
        Do::Copy(l, to) | Do::Move(l, to) => too_long(to) || l.iter().any(|p| too_long(p)),
        Do::Bin(l) | Do::Delete(l) | Do::Number(l, _) => l.iter().any(|p| too_long(p)),
        Do::Rename(l) => l.iter().any(|(p, _)| too_long(p)),
        Do::Folder(p, _) | Do::File(p, _) | Do::Loose(p, _) => too_long(p),
        Do::Undo(_) | Do::Again(..) => false,
    };
    let r = work_in(what, over, talk);
    unsafe { SetThreadExecutionState(ES_CONTINUOUS) };
    if com.is_ok() {
        unsafe { CoUninitialize() };
    }
    let mut d = r.unwrap_or_else(|e| Done { error: (!gave_up(&e)).then(|| said(&e)), stopped: true, ..Default::default() });
    if long && d.error.is_some() {
        d.error = Some(long_words());
    }
    d
}
fn work_in(what: Do, over: isize, talk: &Arc<Talk>) -> Result<Done> {
    let what = if let Do::Loose(to, held) = what {
        talk.begin(What::Copy, Some(to.clone()));
        Do::Copy(held.map_or_else(|| loose::paste(talk), |h| h.take(talk))?, to)
    } else {
        what
    };
    if let Do::Copy(l, _) = &what && let Some(ours) = loose::home(l) {
        let r = work_at(what, over, talk);
        loose::leave(&ours);
        // they are not there any more to be tried again
        return r.map(|d| Done { again: None, ..d });
    }
    work_at(what, over, talk)
}
fn work_at(what: Do, over: isize, talk: &Arc<Talk>) -> Result<Done> {
    let what = if let Do::Number(l, name) = what { Do::Rename(numbered(&l, &name, |p| std::fs::symlink_metadata(p).is_ok())) } else { what };
    let (mut d, locked) = once(&what, over, talk, None)?;
    let Some((more, over_those, paths)) = locked else { return Ok(d) };
    // Windows would ask about the administrator with a window of its own before the one of the shield
    if cfg!(test) || dh_core::sys::elevated() || talk.stopped() {
        return Ok(d);
    }
    // who refuses, here or at the shield, knows that they were not done
    d.failed.retain(|f| !paths.contains(&f.0));
    // in the Recycle Bin they have other names
    let first = match &more {
        Do::Undo(l) => l.iter().find_map(|b| if let Back::Move(_, to, name) = b { Some(to.join(name)) } else { None }),
        _ => None,
    }.unwrap_or_else(|| paths[0].clone());
    let more = talk.admin(first, paths.len()).then(|| once(&more, over, talk, Some(over_those)));
    let Some(Ok((mut e, _))) = more else {
        (d.error, d.stopped) = (None, true);
        return Ok(d);
    };
    d.new.append(&mut e.new);
    d.back.append(&mut e.back);
    d.failed.append(&mut e.failed);
    d.again = match (d.again, e.again) {
        (Some(Do::Again(l, m)), b) => {
            let mut l: Vec<Step> = l.into_iter().filter(|s| !paths.contains(&s.from)).collect();
            if let Some(Do::Again(b, _)) = b {
                l.extend(b);
            }
            (!l.is_empty()).then_some(Do::Again(l, m))
        }
        (a, b) => b.or(a).filter(|_| !d.failed.is_empty()),
    };
    if matches!(what, Do::Undo(_)) {
        (d.left, d.gone) = (e.left, d.gone + e.gone);
    }
    d.error = e.error;
    d.stopped = e.stopped || !d.failed.is_empty();
    Ok(d)
}
/// What only an administrator can do, the ones of it that take the place of others, and which they are.
type Locked = (Do, HashSet<String>, Vec<PathBuf>);
fn denied(c: HRESULT) -> bool {
    c == E_ACCESSDENIED || [COPYENGINE_E_ACCESS_DENIED_SRC, COPYENGINE_E_ACCESS_DENIED_DEST, COPYENGINE_E_REQUIRES_ELEVATION, COPYENGINE_E_ACCESSDENIED_READONLY].contains(&c)
}
/// `admin`: as administrator, and what was already agreed to be replaced.
fn once(what: &Do, over: isize, talk: &Arc<Talk>, admin: Option<HashSet<String>>) -> Result<(Done, Option<Locked>)> {
    let none = |d: Done| Ok((d, None));
    talk.begin(what.what(), match what {
        Do::Copy(_, to) | Do::Move(_, to) => Some(to.clone()),
        Do::Again(l, _) => l.first().map(|s| s.to.clone()),
        _ => None,
    });
    let mut seen = Seen { undo: matches!(what, Do::Undo(_)), ..Default::default() };
    // what goes to another folder: whole, or one by one where there is something with the same name
    let gone = || Done { stopped: true, ..Default::default() };
    let steps = |l: &[PathBuf], to: &Path| l.iter().map(|p| Step { from: p.clone(), to: to.into(), name: None }).collect::<Vec<_>>();
    let mut plan = None;
    match what {
        // all beside themselves: Windows gives them another name
        Do::Copy(l, to) if l.iter().all(|p| p.parent().map(key) == Some(key(to))) => {
            seen.to.insert(key(to));
            seen.was = std::fs::read_dir(to).into_iter().flatten().flatten().map(|e| key(&e.path())).collect();
        }
        Do::Copy(l, to) => plan = Some(steps(l, to)),
        Do::Move(l, to) => plan = Some(steps(l, to).into_iter().filter(|s| s.from.parent().map(key) != Some(key(to))).collect()),
        Do::Again(l, _) => plan = Some(l.clone()),
        _ => {}
    }
    let mut plan = match plan {
        Some(l) if l.is_empty() => return none(Done::default()),
        // the person already said it
        Some(steps) if admin.is_some() => Some(task::Plan { steps, over: admin.clone().unwrap_or_default(), ..Default::default() }),
        Some(l) => match task::plan(l, talk) {
            None => return none(gone()),
            Some(p) => Some(p),
        },
        None => None,
    };
    if let Some(p) = &plan {
        if p.steps.is_empty() && p.husks.is_empty() {
            return none(gone()); // all of them stay
        }
        seen.asked = true;
        seen.was = p.over.clone();
        seen.to = p.steps.iter().map(|s| key(&s.to)).collect();
    }
    // by ourselves it is ten times faster; Windows does the rest of them
    let mut first = swift::Went::default();
    if let Some(p) = plan.as_mut().filter(|_| admin.is_none()) {
        first = swift::run(std::mem::take(&mut p.steps), what.what() == What::Move, &p.over, talk);
        p.steps = if talk.stopped() { vec![] } else { std::mem::take(&mut first.left) };
        p.husks.append(&mut first.husks);
    }
    let seen = Arc::new(Mutex::new(seen));
    let mut bins = vec![];
    unsafe {
        let op: IFileOperation = CoCreateInstance(&FileOperation, None, CLSCTX_ALL)?;
        // nothing of Windows opens, but its shield
        let mut how = FOF_ALLOWUNDO | FOF_NOCONFIRMMKDIR | FOFX_ADDUNDORECORD | FOF_NOCONFIRMATION | FOF_NOERRORUI;
        if admin.is_some() {
            how |= FOFX_REQUIREELEVATION | FOFX_SHOWELEVATIONPROMPT;
        }
        if over != 0 {
            op.SetOwnerWindow(HWND(over as _))?;
        }
        op.SetProgressDialog(&IOperationsProgressDialog::from(Far(talk.clone())))?;
        op.Advise(&IFileOperationProgressSink::from(Sink(seen.clone())))?;
        // one that is gone does not stop the others
        let all = |l: &[PathBuf]| -> Result<Vec<IShellItem>> {
            let i: Vec<Result<IShellItem>> = l.iter().map(|p| item(p)).collect();
            if i.iter().all(Result::is_err) { i.into_iter().next().unwrap_or(Err(E_INVALIDARG.into())).map(|i| vec![i]) } else { Ok(i.into_iter().flatten().collect()) }
        };
        match what {
            Do::Copy(l, to) if plan.is_none() => {
                how |= FOF_RENAMEONCOLLISION;
                let d = item(to)?;
                for i in all(l)? {
                    op.CopyItem(&i, &d, None, None)?;
                }
            }
            Do::Copy(..) | Do::Move(..) | Do::Again(..) => {
                let moving = what.what() == What::Move;
                let (mut last, mut bad, mut some) = (None::<(PathBuf, IShellItem)>, None, !first.new.is_empty());
                for s in plan.iter().flat_map(|p| &p.steps) {
                    if last.as_ref().is_none_or(|l| l.0 != s.to) {
                        last = item(&s.to).ok().map(|d| (s.to.clone(), d));
                    }
                    let d = last.as_ref().map_or_else(|| item(&s.to), |l| Ok(l.1.clone()));
                    match item(&s.from).and_then(|i| Ok((i, d?))) {
                        Ok((i, d)) => {
                            some = true;
                            let name = s.name.as_ref().map(HSTRING::from);
                            let name = name.as_ref().map_or(PCWSTR::null(), |n| PCWSTR(n.as_ptr()));
                            if moving { op.MoveItem(&i, &d, name, None)? } else { op.CopyItem(&i, &d, name, None)? }
                        }
                        Err(e) => {
                            seen.lock().unwrap_or_else(|e| e.into_inner()).failed.push((s.clone(), e.code()));
                            bad = bad.or(Some(e));
                        }
                    }
                }
                if let Some(e) = bad.filter(|_| !some) {
                    return Err(e);
                }
            }
            Do::Bin(l) => {
                how |= FOFX_RECYCLEONDELETE | FOF_WANTNUKEWARNING;
                for i in all(l)? {
                    op.DeleteItem(&i, None)?;
                }
            }
            Do::Delete(l) => {
                how &= !(FOF_ALLOWUNDO | FOFX_ADDUNDORECORD);
                for i in all(l)? {
                    op.DeleteItem(&i, None)?;
                }
            }
            Do::Number(..) | Do::Loose(..) => {} // became others above
            Do::Rename(l) if l.is_empty() => return none(Done::default()), // they have those names already
            Do::Rename(l) => {
                let to = l.first().and_then(|x| x.0.parent()).ok_or(E_INVALIDARG)?;
                // `a` that becomes `A` is still the same one, and goes back
                let own: HashSet<String> = l.iter().map(|x| key(&x.0)).collect();
                {
                    let mut s = seen.lock().unwrap_or_else(|e| e.into_inner());
                    s.to.insert(key(to));
                    s.was = std::fs::read_dir(to).into_iter().flatten().flatten().map(|e| key(&e.path())).filter(|k| !own.contains(k)).collect();
                    // a name is never taken from another file
                    if let Some(n) = l.iter().map(|x| x.0.with_file_name(&x.1)).find(|n| s.was.contains(&key(n))) {
                        let t = dh_core::i18n::I18n::new(dh_core::settings::lang());
                        return none(Done { stopped: true, error: Some(format!("{} \u{201c}{}\u{201d}", t.tx("Já existe aqui um item com o nome", "There is an item here already with the name"), crate::app::named(&n))), ..Default::default() });
                    }
                }
                for (p, name) in l {
                    op.RenameItem(&item(p)?, &HSTRING::from(name), None)?;
                }
            }
            Do::Folder(d, name) | Do::File(d, name) => {
                let a = if matches!(what, Do::Folder(..)) { windows::Win32::Storage::FileSystem::FILE_ATTRIBUTE_DIRECTORY } else { windows::Win32::Storage::FileSystem::FILE_ATTRIBUTE_NORMAL };
                op.NewItem(&item(d)?, a.0, &HSTRING::from(free_name(d, name)), None, None)?;
            }
            Do::Undo(l) => {
                let mut some = false;
                for b in l {
                    seen.lock().unwrap_or_else(|e| e.into_inner()).done.gone += usize::from(match b {
                        Back::Dir(p) => {
                            let _ = std::fs::create_dir_all(p);
                            false
                        }
                        Back::Move(from, to, _) => item(from).is_err() || item(to).is_err(),
                        Back::Bin(p) => item(p).is_err(),
                    });
                    match b {
                        Back::Dir(_) => {}
                        Back::Move(from, to, name) => if let (Ok(i), Ok(d)) = (item(from), item(to)) {
                            some = true;
                            op.MoveItem(&i, &d, &HSTRING::from(name), None)?;
                            bins.push(from.clone());
                        },
                        Back::Bin(p) => if let Ok(i) = item(p) {
                            some = true;
                            op.DeleteItem(&i, None)?;
                        },
                    }
                }
                how |= FOFX_RECYCLEONDELETE | FOF_WANTNUKEWARNING;
                if !some {
                    return Err(ERROR_FILE_NOT_FOUND.into());
                }
            }
        }
        op.SetOperationFlags(how)?;
        let none = plan.as_ref().is_some_and(|p| p.steps.is_empty()); // only empty folders that joined others
        let r = if none { Ok(()) } else { op.PerformOperations() };
        // the bin keeps a note beside each thing: without what it tells about, it is an empty line there
        for f in bins {
            let name = f.file_name().unwrap_or_default().to_string_lossy();
            if let Some(n) = name.strip_prefix("$R") && f.components().any(|c| c.as_os_str().eq_ignore_ascii_case("$Recycle.Bin")) && !f.exists() {
                let _ = std::fs::remove_file(f.with_file_name(format!("$I{n}")));
            }
        }
        let (mut done, went, mut failed) = {
            let mut s = seen.lock().unwrap_or_else(|e| e.into_inner());
            (std::mem::take(&mut s.done), std::mem::take(&mut s.went), std::mem::take(&mut s.failed))
        };
        done.new.splice(0..0, first.new);
        done.back.splice(0..0, first.back);
        let mut those = HashSet::new();
        if let Some(p) = plan {
            those = p.over;
            if matches!(what.what(), What::Move) {
                // from the inside out; one that still has something in it stays
                let mut gone: Vec<Back> = p.husks.into_iter().rev().filter(|d| std::fs::remove_dir(d).is_ok()).map(Back::Dir).collect();
                if !done.back.is_empty() {
                    gone.reverse();
                    done.back.splice(0..0, gone);
                }
            }
            done.joined = p.joined;
        }
        if let Do::Undo(l) = what {
            let there = |p: &Path| std::fs::symlink_metadata(p).is_ok();
            done.left = l.iter().filter(|b| match b {
                Back::Dir(_) => false,
                Back::Move(p, to, _) => !went.contains(&key(p)) && there(p) && there(to),
                Back::Bin(p) => !went.contains(&key(p)) && there(p),
            }).cloned().collect();
        }
        // what was already done counts, whatever happened after
        done.stopped = r.is_err() || talk.stopped() || op.GetAnyOperationsAborted().is_ok_and(|x| x.as_bool());
        // a folder failed because of what is in it: that is the one to tell about
        let whole: HashSet<PathBuf> = failed.iter().flat_map(|f| f.0.from.ancestors().skip(1).map(Path::to_path_buf).collect::<Vec<_>>()).collect();
        let mut once = HashSet::new();
        failed.retain(|f| !whole.contains(&f.0.from) && once.insert(f.0.from.clone()));
        let shut: Vec<Step> = failed.iter().filter(|f| denied(f.1)).map(|f| f.0.clone()).collect();
        // of what is deleted, the whole folder and not only the file in it that stayed
        let from = |l: &[Step], all: &[PathBuf]| all.iter().filter(|p| l.iter().any(|s| s.from.starts_with(p)) && std::fs::symlink_metadata(p).is_ok()).cloned().collect::<Vec<_>>();
        let locked = (!shut.is_empty() && !talk.stopped() && admin.is_none()).then(|| {
            let paths = shut.iter().map(|s| s.from.clone()).collect();
            let more = match what {
                Do::Copy(..) | Do::Again(_, false) => Do::Again(shut, false),
                Do::Move(..) | Do::Again(_, true) => Do::Again(shut, true),
                Do::Bin(l) => Do::Bin(from(&shut, l)),
                Do::Delete(l) => Do::Delete(from(&shut, l)),
                Do::Undo(_) => Do::Undo(done.left.clone()),
                Do::Rename(l) => Do::Rename(l.iter().filter(|x| shut.iter().any(|s| s.from == x.0)).cloned().collect()),
                Do::Folder(d, n) => Do::Folder(d.clone(), n.clone()),
                Do::File(d, n) => Do::File(d.clone(), n.clone()),
                Do::Number(..) | Do::Loose(..) => Do::Rename(vec![]),
            };
            (more, those, paths)
        });
        if !failed.is_empty() && !talk.stopped() && !matches!(what, Do::Undo(_)) {
            done.stopped = true;
            done.failed = failed.iter().enumerate().map(|(n, (s, c))| (s.from.clone(), if too_long(&s.from) || too_long(&s.to.join(s.name.as_deref().map_or(s.from.file_name().unwrap_or_default(), std::ffi::OsStr::new))) { long_words() } else if n < 40 { why(*c, &s.from) } else { String::new() })).collect();
            let l: Vec<Step> = failed.into_iter().map(|f| f.0).collect();
            done.again = match what {
                Do::Copy(..) | Do::Again(_, false) => Some(Do::Again(l, false)),
                Do::Move(..) | Do::Again(_, true) => Some(Do::Again(l, true)),
                Do::Bin(all) => Some(Do::Bin(from(&l, all))),
                Do::Delete(all) => Some(Do::Delete(from(&l, all))),
                _ => None,
            };
        } else if let Err(e) = r && !gave_up(&e) {
            done.error = Some(said(&e));
        }
        Ok((done, locked))
    }
}

fn effect() -> u32 {
    unsafe { RegisterClipboardFormatW(w!("Preferred DropEffect")) }
}
fn global(b: &[u8]) -> Result<HGLOBAL> {
    unsafe {
        let g = GlobalAlloc(GMEM_MOVEABLE, b.len())?;
        std::ptr::copy_nonoverlapping(b.as_ptr(), GlobalLock(g).cast(), b.len());
        let _ = GlobalUnlock(g);
        Ok(g)
    }
}
/// As the explorer of Windows writes them, so that each can paste what the other copied.
fn dropped(l: &[PathBuf]) -> Vec<u8> {
    let mut b = [20u32, 0, 0, 0, 1].iter().flat_map(|n| n.to_le_bytes()).collect::<Vec<u8>>();
    for p in l {
        b.extend(p.as_os_str().encode_wide().chain([0]).flat_map(u16::to_le_bytes));
    }
    b.extend([0, 0]);
    b
}
struct Clip;
impl Clip {
    fn open(h: isize) -> Option<Self> {
        // another program may be looking at it
        (0..10).any(|n| {
            if n > 0 { std::thread::sleep(std::time::Duration::from_millis(15)) }
            unsafe { OpenClipboard(Some(HWND(h as _))) }.is_ok()
        }).then_some(Self)
    }
}
impl Drop for Clip {
    fn drop(&mut self) {
        let _ = unsafe { CloseClipboard() };
    }
}
/// The number of what the clipboard has now, for who cut it.
pub fn copy(h: isize, l: &[PathBuf], cut: bool) -> Option<u32> {
    let c = Clip::open(h)?;
    unsafe {
        EmptyClipboard().ok()?;
        SetClipboardData(u32::from(CF_HDROP.0), Some(HANDLE(global(&dropped(l)).ok()?.0))).ok()?;
        let e = if cut { DROPEFFECT_MOVE } else { DROPEFFECT_COPY | DROPEFFECT_LINK };
        SetClipboardData(effect(), Some(HANDLE(global(&e.0.to_le_bytes()).ok()?.0))).ok()?;
        drop(c);
        Some(GetClipboardSequenceNumber())
    }
}
pub fn clip_number() -> u32 {
    unsafe { GetClipboardSequenceNumber() }
}
pub fn has_files() -> bool {
    unsafe { IsClipboardFormatAvailable(u32::from(CF_HDROP.0)) }.is_ok() || loose::on_clipboard()
}
fn names(d: HDROP) -> Vec<PathBuf> {
    unsafe {
        (0..DragQueryFileW(d, u32::MAX, None)).map(|n| {
            let mut b = vec![0; DragQueryFileW(d, n, None) as usize + 1];
            let len = DragQueryFileW(d, n, Some(&mut b)) as usize;
            OsString::from_wide(&b[..len]).into()
        }).collect()
    }
}
/// The files, and whether they were cut.
pub fn paste(h: isize) -> Option<(Vec<PathBuf>, bool)> {
    let _c = Clip::open(h)?;
    unsafe {
        let l = names(HDROP(GetClipboardData(u32::from(CF_HDROP.0)).ok()?.0));
        let cut = GetClipboardData(effect()).is_ok_and(|g| {
            let p = GlobalLock(HGLOBAL(g.0)).cast::<u32>();
            let e = if p.is_null() { 0 } else { p.read_unaligned() };
            let _ = GlobalUnlock(HGLOBAL(g.0));
            e & DROPEFFECT_MOVE.0 != 0
        });
        (!l.is_empty()).then_some((l, cut))
    }
}
/// What was cut arrived: pasting it again would find nothing.
pub fn clear(h: isize) {
    if let Some(_c) = Clip::open(h) {
        let _ = unsafe { EmptyClipboard() };
    }
}

/// Whether the mouse is over this window, and not over one that is in front of it.
pub fn under(window: isize) -> bool {
    let mut p = POINT::default();
    window == 0 || unsafe { GetCursorPos(&mut p).is_err() || GetAncestor(WindowFromPoint(p), GA_ROOT) == HWND(window as _) }
}
/// What goes with the mouse, in points: a sheet or a folder on a dark card, with another one behind when they are many.
/// Blue, green, red and how much is seen, already mixed.
fn picture(dir: bool, many: bool, k: f32) -> (i32, Vec<u8>) {
    let side = (60.0 * k).round() as i32;
    // how far outside of a box with round corners
    let round = |x: f32, y: f32, [l, t, r, b]: [f32; 4], c: f32| {
        let (dx, dy) = (((l + r) / 2.0 - x).abs() - (r - l) / 2.0 + c, ((t + b) / 2.0 - y).abs() - (b - t) / 2.0 + c);
        dx.max(0.0).hypot(dy.max(0.0)) + dx.max(dy).min(0.0) - c
    };
    let of = |c: eframe::egui::Color32| [c.b(), c.g(), c.r()].map(f32::from);
    let (card, line, ink) = (of(dh_core::theme::P.raised), of(dh_core::theme::P.line_strong), of(dh_core::theme::P.corona));
    let mut v = Vec::with_capacity((side * side * 4) as usize);
    for n in 0..side * side {
        let (x, y) = (((n % side) as f32 + 0.5) / k, ((n / side) as f32 + 0.5) / k);
        let mut p = [0.0f32; 4];
        let mut put = |c: [f32; 3], far: f32| {
            let a = (0.5 - far * k).clamp(0.0, 1.0);
            (0..3).for_each(|i| p[i] = p[i] * (1.0 - a) + c[i] * a);
            p[3] = p[3] * (1.0 - a) + 255.0 * a;
        };
        for b in [[8.0, 0.0, 60.0, 52.0], [0.0, 8.0, 52.0, 60.0]].into_iter().skip(usize::from(!many)) {
            put(line, round(x, y, b, 12.0));
            put(card, round(x, y, [b[0] + 1.0, b[1] + 1.0, b[2] - 1.0, b[3] - 1.0], 11.0));
        }
        if dir {
            put(ink, round(x, y, [13.0, 23.0, 26.0, 34.0], 2.5).min(round(x, y, [13.0, 26.0, 39.0, 45.0], 3.0)));
        } else {
            // the corner is folded
            put(ink, round(x, y, [16.0, 20.0, 36.0, 48.0], 3.0).max((x - y - 11.0) * 0.707));
            put(card, round(x, y, [21.0, 34.0, 31.0, 36.0], 1.0));
            put(card, round(x, y, [21.0, 39.0, 31.0, 41.0], 1.0));
        }
        v.extend(p.map(|c| c.round() as u8));
    }
    (side, v)
}
/// Takes files out of the window. Returns when they were dropped.
pub fn drag(h: isize, l: &[PathBuf]) {
    unsafe {
        if let Ok(d) = list(l).and_then(|l| l.BindToHandler::<_, IDataObject>(None, &BHID_DataObject)) {
            let k = windows::Win32::UI::HiDpi::GetDpiForWindow(HWND(h as _)).max(96) as f32 / 96.0;
            let (side, v) = picture(l[0].is_dir(), l.len() > 1, k);
            let helper: Result<IDragSourceHelper> = CoCreateInstance(&CLSID_DragDropHelper, None, CLSCTX_ALL);
            if let Ok(helper) = helper {
                let b = CreateBitmap(side, side, 1, 32, Some(v.as_ptr().cast()));
                let i = SHDRAGIMAGE { sizeDragImage: SIZE { cx: side, cy: side }, ptOffset: POINT { x: side / 2, y: side - (6.0 * k) as i32 }, hbmpDragImage: b, crColorKey: COLORREF(0xFFFF_FFFF) };
                if helper.InitializeFromBitmap(&i, &d).is_err() {
                    let _ = DeleteObject(b.into());
                }
            }
            let _ = SHDoDragDrop(Some(HWND(h as _)), &d, None, DROPEFFECT_COPY | DROPEFFECT_MOVE | DROPEFFECT_LINK);
        }
    }
}
/// Files of another window over this one, or let go here.
#[derive(Default)]
pub struct Guest {
    pub files: Vec<PathBuf>,
    /// They are on no disk yet: written when they are let go.
    pub loose: bool,
    /// Let go, and still to be taken from the other program.
    pub held: Option<loose::Held>,
    /// Why the other program did not hand them over.
    pub wrong: Option<String>,
    /// In pixels of the window.
    pub at: Option<[i32; 2]>,
    /// The folder under them, written by who draws.
    pub to: Option<PathBuf>,
    /// They were let go: true moves them.
    pub drop: Option<bool>,
}
pub type Guests = Arc<Mutex<Guest>>;
#[implement(IDropTarget)]
struct Target {
    window: isize,
    state: Guests,
    tell: Box<dyn Fn()>,
    help: Option<IDropTargetHelper>,
}
/// Inside a disk things move; to another they are copied. Ctrl and Shift say otherwise.
pub fn moves(from: &Path, to: &Path, ctrl: bool, shift: bool) -> bool {
    let disk = |p: &Path| p.components().next().map(|c| c.as_os_str().to_ascii_lowercase());
    if ctrl { false } else { shift || disk(from) == disk(to) }
}
impl Target {
    fn over(&self, keys: MODIFIERKEYS_FLAGS, pt: &POINTL) -> DROPEFFECT {
        let mut p = POINT { x: pt.x, y: pt.y };
        let _ = unsafe { ScreenToClient(HWND(self.window as _), &mut p) };
        let mut s = self.state.lock().unwrap_or_else(|e| e.into_inner());
        s.at = Some([p.x, p.y]);
        let e = match (s.files.first(), &s.to) {
            (Some(f), Some(to)) => if moves(f, to, keys.contains(MK_CONTROL), keys.contains(MK_SHIFT)) { DROPEFFECT_MOVE } else { DROPEFFECT_COPY },
            (None, Some(_)) if s.loose => DROPEFFECT_COPY,
            _ => DROPEFFECT_NONE,
        };
        drop(s);
        (self.tell)();
        e
    }
}
#[allow(non_snake_case)]
impl IDropTarget_Impl for Target_Impl {
    fn DragEnter(&self, d: Ref<IDataObject>, keys: MODIFIERKEYS_FLAGS, pt: &POINTL, e: *mut DROPEFFECT) -> Result<()> {
        let f = FORMATETC { cfFormat: CF_HDROP.0, dwAspect: DVASPECT_CONTENT.0, lindex: -1, tymed: TYMED_HGLOBAL.0 as u32, ..Default::default() };
        let l = d.as_ref().and_then(|d| unsafe {
            let mut m = d.GetData(&f).ok()?;
            let l = names(HDROP(m.u.hGlobal.0));
            ReleaseStgMedium(&mut m);
            Some(l)
        });
        *self.state.lock().unwrap_or_else(|e| e.into_inner()) = Guest { loose: l.is_none() && d.as_ref().is_some_and(loose::has), files: l.unwrap_or_default(), ..Default::default() };
        unsafe {
            *e = self.over(keys, pt);
            if let Some(h) = &self.help {
                let _ = h.DragEnter(HWND(self.window as _), d.as_ref(), &POINT { x: pt.x, y: pt.y }, *e);
            }
        }
        Ok(())
    }
    fn DragOver(&self, keys: MODIFIERKEYS_FLAGS, pt: &POINTL, e: *mut DROPEFFECT) -> Result<()> {
        unsafe {
            *e = self.over(keys, pt);
            if let Some(h) = &self.help {
                let _ = h.DragOver(&POINT { x: pt.x, y: pt.y }, *e);
            }
        }
        Ok(())
    }
    fn DragLeave(&self) -> Result<()> {
        *self.state.lock().unwrap_or_else(|e| e.into_inner()) = Guest::default();
        if let Some(h) = &self.help {
            let _ = unsafe { h.DragLeave() };
        }
        (self.tell)();
        Ok(())
    }
    fn Drop(&self, d: Ref<IDataObject>, keys: MODIFIERKEYS_FLAGS, pt: &POINTL, e: *mut DROPEFFECT) -> Result<()> {
        unsafe {
            let how = self.over(keys, pt);
            if let Some(h) = &self.help {
                let _ = h.Drop(d.as_ref(), &POINT { x: pt.x, y: pt.y }, how);
            }
            let loose = how != DROPEFFECT_NONE && self.state.lock().unwrap_or_else(|e| e.into_inner()).loose;
            let d = d.as_ref().filter(|_| loose);
            let held = d.and_then(loose::Held::new);
            // now, when whoever has them lets go of them after this
            let l = d.filter(|_| held.is_none()).map(|d| loose::pour(d, &Talk::new(|| {})));
            let mut s = self.state.lock().unwrap_or_else(|e| e.into_inner());
            s.held = held;
            match l {
                Some(Ok(l)) => s.files = l,
                Some(Err(e)) => s.wrong = Some(said(&e)),
                None => {}
            }
            if how == DROPEFFECT_NONE { *s = Guest::default() } else { s.drop = Some(how == DROPEFFECT_MOVE) }
            // told that they moved, the other program would delete what this one is still moving
            *e = if how == DROPEFFECT_MOVE { DROPEFFECT_NONE } else { how };
        }
        (self.tell)();
        Ok(())
    }
}
/// From the thread of the window.
pub fn receive(window: isize, state: Guests, tell: impl Fn() + 'static) {
    unsafe {
        let _ = OleInitialize(None);
        let help = CoCreateInstance(&CLSID_DragDropHelper, None, CLSCTX_INPROC_SERVER).ok();
        let _ = RegisterDragDrop(HWND(window as _), &IDropTarget::from(Target { window, state, tell: Box::new(tell), help }));
    }
}

/// Tells the windows of others that a folder is not as it was.
pub fn notify(dir: &Path) {
    let p = HSTRING::from(dir.as_os_str());
    unsafe { SHChangeNotify(SHCNE_UPDATEDIR, SHCNF_PATHW | SHCNF_FLUSHNOWAIT, Some(p.as_ptr().cast()), None) };
}
pub fn hide(window: isize) {
    let _ = unsafe { ShowWindow(HWND(window as _), SW_HIDE) };
}
/// Back from being hidden: only in the taskbar, or in front.
pub fn show(window: isize, small: bool) {
    unsafe {
        let h = HWND(window as _);
        let _ = ShowWindow(h, if small { SW_SHOWMINNOACTIVE } else if IsIconic(h).as_bool() { SW_RESTORE } else { SW_SHOW });
        if !small {
            let _ = SetForegroundWindow(h);
        }
    }
}

/// Makes thumbnails away from the window, the last ones asked first: they are the ones on the screen.
pub struct Thumbs(Arc<(Mutex<Vec<(PathBuf, i32, bool)>>, Condvar)>);
impl Thumbs {
    pub fn new(tell: impl Fn(PathBuf, i32, Option<ColorImage>) + Send + Sync + 'static) -> Self {
        let (q, tell) = (Arc::new((Mutex::new(Vec::<(PathBuf, i32, bool)>::new()), Condvar::new())), Arc::new(tell));
        for _ in 0..2 {
            let (q, tell) = (q.clone(), tell.clone());
            std::thread::spawn(move || {
                let _ = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE) };
                loop {
                    let mut l = q.0.lock().unwrap_or_else(|e| e.into_inner());
                    let (p, side, icon) = loop {
                        match l.pop() {
                            Some(x) => break x,
                            None => l = q.1.wait(l).unwrap_or_else(|e| e.into_inner()),
                        }
                    };
                    drop(l);
                    let i = thumb(&p, side, icon);
                    tell(p, side, i);
                }
            });
        }
        Self(q)
    }
    /// `icon`: the one that a program brings, and not a picture of what is inside.
    pub fn ask(&self, p: PathBuf, side: i32, icon: bool) {
        self.0.0.lock().unwrap_or_else(|e| e.into_inner()).push((p, side, icon));
        self.0.1.notify_one();
    }
    /// What was not made yet and is not needed any more.
    pub fn forget(&self, needed: impl Fn(&(PathBuf, i32)) -> bool) -> Vec<(PathBuf, i32)> {
        let mut l = self.0.0.lock().unwrap_or_else(|e| e.into_inner());
        let (stay, go): (Vec<_>, Vec<_>) = l.drain(..).map(|(p, s, i)| ((p, s), i)).partition(|x| needed(&x.0));
        l.extend(stay.into_iter().map(|((p, s), i)| (p, s, i)));
        go.into_iter().map(|x| x.0).collect()
    }
}
fn thumb(p: &Path, side: i32, icon: bool) -> Option<ColorImage> {
    unsafe {
        let f: IShellItemImageFactory = item(p).ok()?.cast().ok()?;
        let b = f.GetImage(SIZE { cx: side, cy: side }, if icon { SIIGBF_ICONONLY } else { SIIGBF_THUMBNAILONLY } | SIIGBF_BIGGERSIZEOK).ok()?;
        let mut i = BITMAP::default();
        let mut r = None;
        if GetObjectW(b.into(), size_of::<BITMAP>() as i32, Some((&raw mut i).cast())) != 0 && (1..=4096).contains(&i.bmWidth) && (1..=4096).contains(&i.bmHeight.abs()) {
            let (w, h) = (i.bmWidth, i.bmHeight.abs());
            let mut v = vec![0u8; (w * h * 4) as usize];
            let mut head = BITMAPINFO { bmiHeader: BITMAPINFOHEADER { biSize: size_of::<BITMAPINFOHEADER>() as u32, biWidth: w, biHeight: -h, biPlanes: 1, biBitCount: 32, ..Default::default() }, ..Default::default() };
            let dc = GetDC(None);
            if GetDIBits(dc, b, 0, h as u32, Some(v.as_mut_ptr().cast()), &mut head, DIB_RGB_COLORS) == h {
                let solid = v.chunks_exact(4).all(|p| p[3] == 0);
                for p in v.chunks_exact_mut(4) {
                    p.swap(0, 2);
                    if solid {
                        p[3] = 255;
                    }
                }
                r = Some(ColorImage::from_rgba_premultiplied([w as usize, h as usize], &v));
            }
            ReleaseDC(None, dc);
        }
        let _ = DeleteObject(b.into());
        r
    }
}

/// Windows asks first, and tells how many.
pub fn empty_bin() {
    aside(|h| {
        let _ = unsafe { SHEmptyRecycleBinW(Some(h), None, 0) };
    });
}

/// The address of something that only Windows shows, as the Recycle Bin.
pub fn windows_shows(what: &str) {
    let what = what.to_string();
    // DarkHub Desk brings the folders of Windows here: not this one
    unsafe {
        if let Ok(h) = FindWindowW(w!("DarkHubDeskShell"), None) {
            let _ = PostMessageW(Some(h), RegisterWindowMessageW(w!("DarkHubDeskTheirs")), WPARAM(0), LPARAM(0));
        }
    }
    aside(move |_| unsafe {
        let exe = std::env::var_os("SystemRoot").map(PathBuf::from).unwrap_or_default().join("explorer.exe");
        ShellExecuteW(None, None, &HSTRING::from(exe.as_os_str()), &HSTRING::from(what), None, SW_SHOWNORMAL);
    });
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use crate::disk::tests::Temp;

    /// Nobody to ask: what is there is replaced.
    pub fn quiet() -> Arc<Talk> {
        Arc::new(Talk::answers(task::Answer::Replace))
    }
    /// The Recycle Bin of the person keeps nothing of a test, not even of one that failed. One at a time: what one of them has
    /// there would be swept by another.
    pub struct Sweep(#[allow(dead_code)] std::sync::MutexGuard<'static, ()>);
    pub fn sweep() -> Sweep {
        dh_core::sys::only_in_vm();
        static ONE: Mutex<()> = Mutex::new(());
        Sweep(ONE.lock().unwrap_or_else(|e| e.into_inner()))
    }
    impl Drop for Sweep {
        fn drop(&mut self) {
            let ours: Vec<u8> = "DarkHubFiles-work-".encode_utf16().flat_map(u16::to_le_bytes).collect();
            let disk = std::env::temp_dir().components().next().unwrap().as_os_str().to_string_lossy().into_owned();
            for e in std::fs::read_dir(format!("{disk}\\$Recycle.Bin")).into_iter().flatten().flatten().flat_map(|d| std::fs::read_dir(d.path()).into_iter().flatten().flatten()) {
                let name = e.file_name().to_string_lossy().into_owned();
                if let Some(n) = name.strip_prefix("$I") && std::fs::read(e.path()).is_ok_and(|b| b.windows(ours.len()).any(|w| w == ours)) {
                    let r = e.path().with_file_name(format!("$R{n}"));
                    let _ = if r.is_dir() { std::fs::remove_dir_all(&r) } else { std::fs::remove_file(&r) };
                    let _ = std::fs::remove_file(e.path());
                }
            }
        }
    }
    /// The real operations of Windows, in a folder of the test. What goes to the Recycle Bin comes back from it.
    #[test]
    #[ignore = "uses the Recycle Bin of Windows: only in the VM"]
    fn vm_files_are_copied_moved_named_binned_and_all_goes_back() {
        let _sweep = sweep();
        let t = Temp::new("work").with(&["a.txt", "sub/", "sub/b.txt", "to/"]);
        let at = |s: &str| t.0.join(s);
        let go = |d: Do| {
            let r = work(d, 0, &quiet());
            assert_eq!(r.error, None);
            r
        };
        // a copy with what is inside, and one beside itself
        let c = go(Do::Copy(vec![at("a.txt"), at("sub")], at("to")));
        assert!(at("to/a.txt").exists() && at("to/sub/b.txt").exists() && at("a.txt").exists());
        assert_eq!((c.new.len(), c.back.len()), (2, 2), "{c:?}");
        let again = go(Do::Copy(vec![at("a.txt")], t.0.clone()));
        assert!(again.new[0] != at("a.txt") && again.new[0].exists(), "{again:?}");
        go(Do::Undo(again.back));
        assert!(!again.new[0].exists() && at("a.txt").exists());
        // joining a folder that was there: going back would take what was inside it before
        std::fs::write(at("sub/new.txt"), "x").unwrap();
        let join = go(Do::Copy(vec![at("sub")], at("to")));
        assert!(at("to/sub/new.txt").exists() && join.back == [Back::Bin(at("to/sub/new.txt"))], "only what is new goes back: {join:?}");
        // a new name, and back
        let n = go(Do::Rename(vec![(at("a.txt"), "é novo.txt".into())]));
        assert!(at("é novo.txt").exists() && !at("a.txt").exists());
        go(Do::Undo(n.back));
        assert!(at("a.txt").exists());
        // moved, and back
        go(Do::Folder(t.0.clone(), "other".into()));
        let m = go(Do::Move(vec![at("a.txt"), at("sub")], at("other")));
        assert!(at("other/a.txt").exists() && at("other/sub/b.txt").exists() && !at("sub").exists());
        go(Do::Undo(m.back));
        assert!(at("a.txt").exists() && at("sub/b.txt").exists());
        assert!(go(Do::Move(vec![at("a.txt")], t.0.clone())).new.is_empty());
        // the bin, and back
        let b = go(Do::Bin(vec![at("a.txt")]));
        assert!(!at("a.txt").exists());
        let Some(Back::Move(bin, ..)) = b.back.first().cloned() else { panic!("{b:?}") };
        go(Do::Undo(b.back));
        assert_eq!(std::fs::read_to_string(at("a.txt")).unwrap(), "a.txt");
        assert!(!bin.exists() && !bin.with_file_name(bin.file_name().unwrap().to_string_lossy().replacen("$R", "$I", 1)).exists());
        go(Do::Delete(vec![at("a.txt")]));
        assert!(!at("a.txt").exists());
        assert!(work(Do::Rename(vec![(at("a.txt"), "b".into())]), 0, &quiet()).error.is_some());
    }
    fn exact(dir: &Path) -> Vec<String> {
        let mut l: Vec<String> = std::fs::read_dir(dir).unwrap().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
        l.sort();
        l
    }
    #[test]
    #[ignore = "uses the Recycle Bin of Windows: only in the VM"]
    fn vm_only_the_capitals_change_and_go_back_and_many_at_once() {
        let _sweep = sweep();
        let t = Temp::new("work-names").with(&["a.txt", "b.txt", "x/"]);
        let d = work(Do::Rename(vec![(t.0.join("a.txt"), "A.txt".into())]), 0, &quiet());
        assert_eq!(exact(&t.0), ["A.txt", "b.txt", "x"]);
        assert!(!d.stopped && work(Do::Undo(d.back), 0, &quiet()).error.is_none());
        assert_eq!(exact(&t.0), ["a.txt", "b.txt", "x"]);
        let d = work(Do::Rename(vec![(t.0.join("a.txt"), "f (1).txt".into()), (t.0.join("b.txt"), "f (2).txt".into())]), 0, &quiet());
        assert_eq!((exact(&t.0), d.back.len()), (vec!["f (1).txt".to_string(), "f (2).txt".into(), "x".into()], 2));
        work(Do::Undo(d.back), 0, &quiet());
        assert_eq!(exact(&t.0), ["a.txt", "b.txt", "x"]);
        // a name that is taken: another one, and nothing is replaced
        assert!(work(Do::Folder(t.0.clone(), "x".into()), 0, &quiet()).new[0].ends_with("x 2") && work(Do::File(t.0.clone(), "a.txt".into()), 0, &quiet()).new[0].ends_with("a 2.txt"));
        assert_eq!(std::fs::read_to_string(t.0.join("a.txt")).unwrap(), "a.txt");
    }
    /// The worst that an explorer could do: to follow a link while it deletes.
    #[test]
    #[ignore = "uses the Recycle Bin of Windows: only in the VM"]
    fn vm_deleting_a_link_never_touches_where_it_leads() {
        let _sweep = sweep();
        let t = Temp::new("work-link").with(&["real/", "real/keep.txt", "in/", "to/"]);
        let link = |p: &Path| assert!(dh_core::proc::hidden("cmd").args(["/c", "mklink", "/J"]).arg(p).arg(t.0.join("real")).status().unwrap().success());
        let kept = || std::fs::read_to_string(t.0.join("real/keep.txt")).is_ok();
        for what in 0..4 {
            let j = t.0.join("in").join("junc");
            link(&j);
            let d = work(match what {
                0 => Do::Delete(vec![j.clone()]),
                1 => Do::Delete(vec![t.0.join("in")]),
                2 => Do::Bin(vec![j.clone()]),
                _ => Do::Move(vec![j.clone()], t.0.join("to")),
            }, 0, &quiet());
            assert!(d.error.is_none() && std::fs::symlink_metadata(&j).is_err() && kept(), "{what} {d:?}");
            let _ = std::fs::create_dir(t.0.join("in"));
        }
    }
    #[test]
    fn long_places_and_files_in_use() {
        use std::os::windows::fs::OpenOptionsExt;
        let t = Temp::new("work-long").with(&["a.txt", "used.txt", "to/"]);
        let top = t.0.join("uma pasta com um nome bem comprido");
        let mut d = top.clone();
        while d.as_os_str().len() < 320 {
            d.push("uma pasta com um nome bem comprido");
        }
        std::fs::create_dir_all(&d).unwrap();
        let ok = |w: Do| {
            let r = work(w, 0, &quiet());
            assert!(r.error.is_none() && !r.stopped, "{r:?}");
            r
        };
        ok(Do::Copy(vec![t.0.join("a.txt")], d.clone()));
        if too_long(&d) {
            // a Windows as it was installed copies there and does not rename: it says why, and not that the file is not there
            let r = work(Do::Rename(vec![(d.join("a.txt"), "ç.txt".into())]), 0, &quiet());
            assert!(r.error.is_none() || r.error == Some(long_words()), "{r:?}");
        } else {
            let n = ok(Do::Rename(vec![(d.join("a.txt"), "ç.txt".into())]));
            ok(Do::Undo(n.back));
            ok(Do::Folder(d.clone(), "nova".into()));
            assert_eq!(crate::disk::read(&d, true).unwrap().len(), 2);
            ok(Do::Delete(vec![top.clone()]));
            assert!(!top.exists());
        }
        let f = std::fs::File::options().read(true).share_mode(0).open(t.0.join("used.txt")).unwrap();
        assert!(work(Do::Delete(vec![t.0.join("used.txt")]), 0, &quiet()).stopped);
        // the others go, and it says that it did not do everything
        let r = work(Do::Move(vec![t.0.join("used.txt"), t.0.join("a.txt")], t.0.join("to")), 0, &quiet());
        assert!(r.stopped && r.back.len() == 1 && t.0.join("to/a.txt").exists() && t.0.join("used.txt").exists(), "{r:?}");
        drop(f);
    }
    /// Of two with the same name none is lost: the second gets a number, and each goes back where it came from.
    #[test]
    #[ignore = "uses the Recycle Bin of Windows: only in the VM"]
    fn vm_two_with_the_same_name_do_not_change_places() {
        let _sweep = sweep();
        let t = Temp::new("work-same").with(&["x/", "y/", "x/a.txt", "y/a.txt", "to/"]);
        let read = |s: &str| std::fs::read_to_string(t.0.join(s)).ok();
        let d = work(Do::Move(vec![t.0.join("x").join("a.txt"), t.0.join("y").join("a.txt")], t.0.join("to")), 0, &quiet());
        assert_eq!((d.error.as_ref(), d.new.len(), read("to/a.txt").as_deref(), read("to/a (2).txt").as_deref()), (None, 2, Some("x/a.txt"), Some("y/a.txt")), "{d:?}");
        let u = work(Do::Undo(d.back), 0, &quiet());
        assert_eq!((read("x/a.txt").as_deref(), read("y/a.txt").as_deref(), read("to/a.txt")), (Some("x/a.txt"), Some("y/a.txt"), None), "{u:?}");
        assert!(u.error.is_none() && u.left.is_empty());
    }
    #[test]
    #[ignore = "uses the Recycle Bin of Windows: only in the VM"]
    fn vm_what_did_not_go_back_can_still_go_back() {
        use std::os::windows::fs::OpenOptionsExt;
        let _sweep = sweep();
        let t = Temp::new("work-left").with(&["a.txt", "b.txt", "c.txt", "to/"]);
        let at = |s: &str| t.0.join(s);
        let to = |s: &str| t.0.join("to").join(s);
        let d = work(Do::Move(vec![at("a.txt"), at("b.txt"), at("c.txt")], at("to")), 0, &quiet());
        let f = std::fs::File::options().read(true).share_mode(0).open(to("b.txt")).unwrap();
        std::fs::remove_file(to("c.txt")).unwrap(); // this one never comes back
        let u = work(Do::Undo(d.back), 0, &quiet());
        assert_eq!(u.gone, 1);
        assert_eq!((exact(&t.0), &u.left), (vec!["a.txt".into(), "to".into()], &vec![Back::Move(to("b.txt"), t.0.clone(), "b.txt".into())]), "{u:?}");
        drop(f);
        let u = work(Do::Undo(u.left), 0, &quiet());
        assert!(exact(&t.0) == ["a.txt", "b.txt", "to"] && u.left.is_empty() && u.error.is_none(), "{u:?}");
        // of the Recycle Bin, with one of them only by its capitals
        let d = work(Do::Bin(vec![at("a.txt"), at("b.txt")]), 0, &quiet());
        assert!(d.left.is_empty() && work(Do::Undo(d.back), 0, &quiet()).left.is_empty());
        let d = work(Do::Rename(vec![(at("a.txt"), "A.txt".into())]), 0, &quiet());
        assert!(work(Do::Undo(d.back), 0, &quiet()).left.is_empty() && exact(&t.0)[0] == "a.txt");
    }
    /// Only to read, into a folder that is there already, into itself, and where there is nothing.
    #[test]
    #[ignore = "uses the Recycle Bin of Windows: only in the VM"]
    fn vm_what_joins_a_folder_is_kept_and_nothing_goes_into_itself() {
        let _sweep = sweep();
        let t = Temp::new("work-ro").with(&["d/", "d/b.txt", "to/", "to/d/", "to/d/z.txt"]);
        let at = |s: &str| t.0.join(s.replace('/', "\\"));
        let mut m = std::fs::metadata(at("d/b.txt")).unwrap().permissions();
        m.set_readonly(true);
        std::fs::set_permissions(at("d/b.txt"), m).unwrap();
        let d = work(Do::Move(vec![at("d")], at("to")), 0, &quiet());
        assert!(d.error.is_none() && d.failed.is_empty() && d.joined == [at("to/d")], "{d:?}");
        assert_eq!((exact(&t.0), exact(&at("to/d"))), (vec!["to".to_string()], vec!["b.txt".into(), "z.txt".into()]));
        let d = work(Do::Bin(vec![at("to")]), 0, &quiet());
        work(Do::Undo(d.back), 0, &quiet());
        for (w, what) in [Do::Move(vec![at("to")], at("to/d")), Do::Copy(vec![at("to")], at("nope")), Do::Move(vec![at("to")], at("nope"))].into_iter().enumerate() {
            let d = work(what, 0, &quiet());
            assert!(d.stopped && d.new.is_empty(), "{w} {d:?}");
            assert_eq!((exact(&t.0), exact(&at("to/d"))), (vec!["to".to_string()], vec!["b.txt".into(), "z.txt".into()]), "{w}");
        }
    }
    #[test]
    #[ignore = "uses the Recycle Bin of Windows: only in the VM"]
    fn vm_a_folder_that_joined_another_goes_back_whole() {
        let _sweep = sweep();
        let t = Temp::new("work-join").with(&["d/", "d/a.txt", "d/in/", "d/in/b.txt", "to/", "to/d/", "to/d/in/", "to/d/in/z.txt"]);
        let at = |s: &str| t.0.join(s.replace('/', "\\"));
        let d = work(Do::Move(vec![at("d")], at("to")), 0, &quiet());
        assert!(d.error.is_none() && d.new.len() == 2 && !at("d").exists() && at("to/d/in/b.txt").exists(), "{d:?}");
        let u = work(Do::Undo(d.back), 0, &quiet());
        assert!(u.left.is_empty() && at("d/a.txt").exists() && at("d/in/b.txt").exists(), "{u:?}");
        assert_eq!((exact(&at("to/d")), exact(&at("to/d/in"))), (vec!["in".to_string()], vec!["z.txt".to_string()]));
    }
    /// A file that shows up there after the question was answered was not in it.
    #[test]
    fn what_came_meanwhile_is_not_replaced() {
        let t = Temp::new("work-late").with(&["a.txt", "b.txt", "to/", "to/a.txt"]);
        let talk = Arc::new(Talk::new(|| {}));
        let (k, l, to) = (talk.clone(), vec![t.0.join("a.txt"), t.0.join("b.txt")], t.0.join("to"));
        let h = std::thread::spawn(move || work(Do::Copy(l, to), 0, &k));
        while talk.asked().is_none() {
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        std::fs::write(t.0.join("to/b.txt"), "mine").unwrap();
        talk.answer(task::Answer::Skip, true);
        let d = h.join().unwrap();
        assert_eq!((std::fs::read_to_string(t.0.join("to/b.txt")).unwrap().as_str(), d.stopped), ("mine", true), "{d:?}");
    }
    /// It stands still while it is held, and one that is stopped leaves no half file.
    #[test]
    fn a_large_copy_waits_and_stops() {
        use std::sync::atomic::Ordering::Relaxed;
        use std::time::{Duration, Instant};
        let t = Temp::new("work-large").with(&["to/"]);
        let big = t.0.join("big.bin");
        let bytes: Vec<u8> = (0..1u32 << 20).flat_map(|n| n.wrapping_mul(2_654_435_761).to_le_bytes()).collect();
        let mut f = std::fs::File::create(&big).unwrap();
        (0..150).for_each(|_| std::io::Write::write_all(&mut f, &bytes).unwrap()); // 600 MB
        drop(f);
        let talk = Arc::new(Talk::new(|| {}));
        let (k, b, to) = (talk.clone(), big.clone(), t.0.join("to"));
        talk.hold.store(true, Relaxed);
        let h = std::thread::spawn(move || work(Do::Copy(vec![b], to), 0, &k));
        let at = Instant::now();
        while talk.now().size.0 == 0 && at.elapsed() < Duration::from_secs(5) && !h.is_finished() {
            talk.hold.store(false, Relaxed);
            std::thread::sleep(Duration::from_millis(5));
        }
        talk.hold.store(true, Relaxed);
        std::thread::sleep(Duration::from_millis(300));
        let a = talk.now();
        std::thread::sleep(Duration::from_millis(400));
        let b = talk.now();
        println!("{} of {} after {:?}, item {:?}", a.size.0, a.size.1, at.elapsed(), a.item);
        assert!(!h.is_finished() && a.size.0 == b.size.0 && a.size.0 < a.size.1 && a.size.1 >= 600 << 20, "{a:?} {b:?}");
        talk.stop.store(true, Relaxed);
        let d = h.join().unwrap();
        assert!(d.stopped && d.failed.is_empty() && d.error.is_none() && !t.0.join("to/big.bin").exists() && big.exists(), "{d:?}");
    }
    /// What an engine has to keep: the dates, what comes with a file, the attributes, empty folders, long names.
    #[test]
    fn a_copy_is_the_same_as_the_first() {
        use std::os::windows::fs::MetadataExt;
        let t = Temp::new("work-same-as").with(&["d/", "d/in/", "d/empty/", "d/a.txt", "to/"]);
        let d = t.0.join("d");
        std::fs::write(format!("{}:Zone.Identifier", d.join("a.txt").display()), "[ZoneTransfer]\r\nZoneId=3").unwrap();
        let old = std::time::SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1_000_000_000);
        std::fs::File::options().write(true).open(d.join("a.txt")).unwrap().set_modified(old).unwrap();
        let hide = |p: &Path, a: u32| unsafe { windows::Win32::Storage::FileSystem::SetFileAttributesW(&HSTRING::from(p.as_os_str()), windows::Win32::Storage::FileSystem::FILE_FLAGS_AND_ATTRIBUTES(a)) }.unwrap();
        hide(&d.join("a.txt"), 0x3); // hidden, read-only
        hide(&d.join("in"), 0x2);
        let deep = (0..6).fold(d.join("in"), |p, _| p.join("x".repeat(60)));
        std::fs::create_dir_all(&deep).unwrap();
        std::fs::write(deep.join("far.txt"), "far").unwrap();
        let r = work(Do::Copy(vec![d.clone()], t.0.join("to")), 0, &quiet());
        let to = t.0.join("to").join("d");
        assert!(r.failed.is_empty() && r.error.is_none() && r.new == [to.clone()] && r.back == [Back::Bin(to.clone())], "{r:?}");
        let m = std::fs::metadata(to.join("a.txt")).unwrap();
        assert_eq!((m.modified().unwrap(), m.file_attributes() & 3, std::fs::metadata(to.join("in")).unwrap().file_attributes() & 2), (old, 3, 2));
        assert!(to.join("empty").is_dir() && std::fs::read_to_string(format!("{}:Zone.Identifier", to.join("a.txt").display())).unwrap().contains("ZoneId=3"));
        assert_eq!(std::fs::read_to_string(PathBuf::from(deep.to_string_lossy().replacen(r"\d\in", r"\to\d\in", 1)).join("far.txt")).unwrap(), "far");
        [d.join("a.txt"), to.join("a.txt")].iter().for_each(|p| hide(p, 0x80));
    }
    /// One in use inside a folder: the rest arrives, that one is told, and trying again takes it to its place.
    #[test]
    fn one_in_use_inside_a_folder() {
        use std::os::windows::fs::OpenOptionsExt;
        let t = Temp::new("work-inside").with(&["d/", "d/in/", "d/in/a.txt", "d/b.txt", "to/"]);
        let f = std::fs::File::options().read(true).share_mode(0).open(t.0.join("d").join("in").join("a.txt")).unwrap();
        let r = work(Do::Copy(vec![t.0.join("d")], t.0.join("to")), 0, &quiet());
        assert!(r.failed.len() == 1 && r.new.len() == 1 && t.0.join("to/d/b.txt").exists() && !t.0.join("to/d/in/a.txt").exists(), "{r:?}");
        drop(f);
        let r = work(r.again.unwrap(), 0, &quiet());
        assert!(r.failed.is_empty() && t.0.join("to/d/in/a.txt").exists(), "{r:?}");
    }
    /// To the disk of the project from the one of the temporary files, where they are two.
    #[test]
    #[ignore = "uses the Recycle Bin of Windows: only in the VM"]
    fn vm_moving_to_another_disk() {
        let _sweep = sweep();
        let t = Temp::new("work-disk").with(&["d/", "d/in/", "d/in/a.txt", "d/b.txt"]);
        let far = Path::new(env!("CARGO_MANIFEST_DIR")).join("..").join("target").canonicalize().unwrap().join(format!("w-disk-{}", std::process::id()));
        let far = PathBuf::from(far.to_string_lossy().trim_start_matches(r"\\?\"));
        std::fs::create_dir_all(&far).unwrap();
        let r = work(Do::Move(vec![t.0.join("d")], far.clone()), 0, &quiet());
        let came = far.join("d").join("in").join("a.txt").exists() && !t.0.join("d").exists();
        let u = work(Do::Undo(r.back.clone()), 0, &quiet());
        let back = t.0.join("d/in/a.txt").exists() && !far.join("d").exists();
        std::fs::remove_dir_all(&far).unwrap();
        assert!(came && back && r.failed.is_empty() && u.left.is_empty(), "{r:?} {u:?}");
    }
    /// Half of a folder went to another disk: each file is whole in one of the two, and undoing brings all of them together.
    #[test]
    #[ignore = "uses the Recycle Bin of Windows: only in the VM"]
    fn vm_stopped_on_the_way_to_another_disk() {
        use std::os::windows::fs::OpenOptionsExt;
        let _sweep = sweep();
        let t = Temp::new("work-half").with(&["d/", "d/in/", "d/in/a.txt", "d/b.txt", "d/c.txt"]);
        let far = Path::new(env!("CARGO_MANIFEST_DIR")).join("..").join("target").canonicalize().unwrap().join(format!("w-half-{}", std::process::id()));
        let far = PathBuf::from(far.to_string_lossy().trim_start_matches(r"\\?\"));
        std::fs::create_dir_all(&far).unwrap();
        let f = std::fs::File::options().read(true).share_mode(0).open(t.0.join("d").join("c.txt")).unwrap();
        let r = work(Do::Move(vec![t.0.join("d")], far.clone()), 0, &quiet());
        drop(f);
        let one = ["in/a.txt", "b.txt", "c.txt"].map(|n| (t.0.join("d").join(n).exists(), far.join("d").join(n).exists()));
        let u = work(Do::Undo(r.back.clone()), 0, &quiet());
        let all = ["in/a.txt", "b.txt", "c.txt"].map(|n| t.0.join("d").join(n).exists());
        std::fs::remove_dir_all(&far).unwrap();
        assert!(one == [(false, true), (false, true), (true, false)] && r.failed.len() == 1 && all == [true; 3], "{one:?} {all:?} {r:?} {u:?}");
    }
    /// `cargo test -p dh_files many_small -- --ignored --nocapture`
    #[test]
    #[ignore = "measures"]
    fn many_small_files() {
        let t = Temp::new("work-many").with(&["d/", "to/", "raw/"]);
        (0..4000).for_each(|n| std::fs::write(t.0.join(format!("d/{n}.dat")), [7u8; 3000]).unwrap());
        for _ in 0..2 {
            let at = std::time::Instant::now();
            (0..4000).for_each(|n| _ = std::fs::copy(t.0.join(format!("d/{n}.dat")), t.0.join(format!("raw/{n}.dat"))).unwrap());
            let raw = at.elapsed();
            let at = std::time::Instant::now();
            let d = work(Do::Copy(vec![t.0.join("d")], t.0.join("to")), 0, &quiet());
            println!("one by one {raw:?}, ours {:?}, {:?}", at.elapsed(), d.error);
        }
    }
    #[test]
    fn a_shortcut_to_a_folder_leads_there() {
        let t = Temp::new("lnk").with(&["dir/", "a.txt"]);
        let _ = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
        for (name, to) in [("d.lnk", "dir"), ("f.lnk", "a.txt")] {
            unsafe {
                let l: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).unwrap();
                l.SetPath(&HSTRING::from(t.0.join(to).as_os_str())).unwrap();
                l.cast::<IPersistFile>().unwrap().Save(&HSTRING::from(t.0.join(name).as_os_str()), true).unwrap();
            }
        }
        assert_eq!((leads(&t.0.join("d.lnk")), leads(&t.0.join("f.lnk")), leads(&t.0.join("a.txt"))), (Some(t.0.join("dir")), None, None));
    }
    #[test]
    fn what_windows_says_without_words() {
        assert!(!said(&Error::from_hresult(COPYENGINE_E_USER_CANCELLED)).trim().is_empty() && gave_up(&Error::from_hresult(COPYENGINE_E_USER_CANCELLED)) && !gave_up(&E_ACCESSDENIED.into()));
    }
    #[test]
    fn the_same_disk_moves() {
        let (a, b, c) = (Path::new(r"C:\x"), Path::new(r"c:\y"), Path::new(r"D:\"));
        assert!(moves(a, b, false, false) && !moves(a, c, false, false) && moves(a, c, false, true) && !moves(a, b, true, false));
    }
    #[test]
    fn a_list_of_files_as_windows_reads_it() {
        let l = vec![PathBuf::from(r"C:\a.txt"), PathBuf::from(r"D:\é\b")];
        let g = global(&dropped(&l)).unwrap();
        assert_eq!(names(HDROP(g.0)), l);
        let _ = unsafe { GlobalFree(Some(g)) };
    }
    #[test]
    fn a_picture_and_the_icon_of_a_program() {
        let t = Temp::new("thumb");
        let p = t.0.join("red.png");
        image::RgbaImage::from_pixel(64, 32, image::Rgba([200, 10, 10, 255])).save(&p).unwrap();
        let _ = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
        let i = thumb(&p, 48, false).unwrap();
        assert!(i.resolution()[0] > i.resolution()[1] && i.pixels()[i.pixels().len() / 2].r() > 150);
        let exe = PathBuf::from(std::env::var("SystemRoot").unwrap()).join("explorer.exe");
        assert!(thumb(&exe, 48, true).unwrap().pixels().iter().any(|p| p.a() > 0));
    }
}
