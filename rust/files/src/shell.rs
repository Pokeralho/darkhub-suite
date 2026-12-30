//! What Windows does for the explorer: copying, moving and deleting (with its own windows for progress, conflicts and
//! administrator), the clipboard, dragging, thumbnails, and the menu that other programs add to.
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
    Rename(PathBuf, String),
    Folder(PathBuf, String),
    File(PathBuf, String),
    Undo(Vec<Back>),
}
/// What takes one of them back.
#[derive(Clone, Debug, PartialEq)]
pub enum Back {
    /// From here to this folder, with this name.
    Move(PathBuf, PathBuf, String),
    /// Something that did not exist before.
    Bin(PathBuf),
}
#[derive(Default, Debug)]
pub struct Done {
    pub error: Option<String>,
    /// What there is now.
    pub new: Vec<PathBuf>,
    pub back: Vec<Back>,
}

#[derive(Default)]
struct Seen {
    done: Done,
    /// What was in the folder before: joined or replaced, it cannot simply go back.
    was: HashSet<String>,
    to: Option<PathBuf>,
    undo: bool,
}
fn key(p: &Path) -> String {
    p.to_string_lossy().to_lowercase()
}
#[implement(IFileOperationProgressSink)]
struct Sink(Arc<Mutex<Seen>>);
impl Sink {
    /// `from`: where it was, when it can go back there.
    fn note(&self, new: Option<&IShellItem>, from: Option<PathBuf>, how: HRESULT) {
        let Some(new) = new.filter(|_| how.is_ok()).and_then(path_of) else { return };
        let mut s = self.0.lock().unwrap_or_else(|e| e.into_inner());
        // not what is inside a folder that went whole
        if s.to.as_ref().is_some_and(|t| new.parent().map(key) != Some(key(t))) {
            return;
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
        s.done.new.push(new);
    }
}
#[allow(non_snake_case)]
impl IFileOperationProgressSink_Impl for Sink_Impl {
    fn StartOperations(&self) -> Result<()> { Ok(()) }
    fn FinishOperations(&self, _: HRESULT) -> Result<()> { Ok(()) }
    fn PreRenameItem(&self, _: u32, _: Ref<IShellItem>, _: &PCWSTR) -> Result<()> { Ok(()) }
    fn PostRenameItem(&self, _: u32, i: Ref<IShellItem>, _: &PCWSTR, how: HRESULT, new: Ref<IShellItem>) -> Result<()> {
        self.note(new.as_ref(), i.as_ref().and_then(path_of), how);
        Ok(())
    }
    fn PreMoveItem(&self, _: u32, _: Ref<IShellItem>, _: Ref<IShellItem>, _: &PCWSTR) -> Result<()> { Ok(()) }
    fn PostMoveItem(&self, _: u32, i: Ref<IShellItem>, _: Ref<IShellItem>, _: &PCWSTR, how: HRESULT, new: Ref<IShellItem>) -> Result<()> {
        self.note(new.as_ref(), i.as_ref().and_then(path_of), how);
        Ok(())
    }
    fn PreCopyItem(&self, _: u32, _: Ref<IShellItem>, _: Ref<IShellItem>, _: &PCWSTR) -> Result<()> { Ok(()) }
    fn PostCopyItem(&self, _: u32, _: Ref<IShellItem>, _: Ref<IShellItem>, _: &PCWSTR, how: HRESULT, new: Ref<IShellItem>) -> Result<()> {
        self.note(new.as_ref(), None, how);
        Ok(())
    }
    fn PreDeleteItem(&self, _: u32, _: Ref<IShellItem>) -> Result<()> { Ok(()) }
    fn PostDeleteItem(&self, _: u32, i: Ref<IShellItem>, how: HRESULT, new: Ref<IShellItem>) -> Result<()> {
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
    fn PostNewItem(&self, _: u32, _: Ref<IShellItem>, _: &PCWSTR, _: &PCWSTR, _: u32, how: HRESULT, new: Ref<IShellItem>) -> Result<()> {
        self.note(new.as_ref(), None, how);
        Ok(())
    }
    fn UpdateProgress(&self, _: u32, _: u32) -> Result<()> { Ok(()) }
    fn ResetTimer(&self) -> Result<()> { Ok(()) }
    fn PauseTimer(&self) -> Result<()> { Ok(()) }
    fn ResumeTimer(&self) -> Result<()> { Ok(()) }
}

/// Does it and waits, on a thread that is not the window's. `over`: the window that those of Windows open over. `quiet`: with
/// none of them (tests).
pub fn work(what: Do, over: isize, quiet: bool) -> Done {
    let com = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE) };
    let r = work_in(what, over, quiet);
    if com.is_ok() {
        unsafe { CoUninitialize() };
    }
    r.unwrap_or_else(|e| Done { error: (e.code() != HRESULT::from_win32(ERROR_CANCELLED.0) && e.code() != E_ABORT).then(|| e.message()), ..Default::default() })
}
fn work_in(what: Do, over: isize, quiet: bool) -> Result<Done> {
    let seen = Arc::new(Mutex::new(Seen { undo: matches!(what, Do::Undo(_)), ..Default::default() }));
    let mut bins = vec![];
    unsafe {
        let op: IFileOperation = CoCreateInstance(&FileOperation, None, CLSCTX_ALL)?;
        let mut how = FOF_ALLOWUNDO | FOF_NOCONFIRMMKDIR | FOFX_ADDUNDORECORD | FOFX_SHOWELEVATIONPROMPT;
        if over != 0 {
            op.SetOwnerWindow(HWND(over as _))?;
        }
        op.Advise(&IFileOperationProgressSink::from(Sink(seen.clone())))?;
        let into = |to: &Path| {
            let mut s = seen.lock().unwrap_or_else(|e| e.into_inner());
            s.was = std::fs::read_dir(to).into_iter().flatten().flatten().map(|e| key(&e.path())).collect();
            s.to = Some(to.into());
        };
        // one that is gone does not stop the others
        let all = |l: &[PathBuf]| -> Result<Vec<IShellItem>> {
            let i: Vec<Result<IShellItem>> = l.iter().map(|p| item(p)).collect();
            if i.iter().all(Result::is_err) { i.into_iter().next().unwrap_or(Err(E_INVALIDARG.into())).map(|i| vec![i]) } else { Ok(i.into_iter().flatten().collect()) }
        };
        match &what {
            Do::Copy(l, to) => {
                into(to);
                // beside itself: Windows gives it another name
                if l.iter().any(|p| p.parent().map(key) == Some(key(to))) {
                    how |= FOF_RENAMEONCOLLISION;
                }
                let d = item(to)?;
                for i in all(l)? {
                    op.CopyItem(&i, &d, None, None)?;
                }
            }
            Do::Move(l, to) => {
                into(to);
                let l: Vec<PathBuf> = l.iter().filter(|p| p.parent().map(key) != Some(key(to))).cloned().collect();
                if l.is_empty() {
                    return Ok(Done::default());
                }
                let d = item(to)?;
                for i in all(&l)? {
                    op.MoveItem(&i, &d, None, None)?;
                }
            }
            Do::Bin(l) => {
                how |= FOFX_RECYCLEONDELETE | FOF_NOCONFIRMATION | FOF_WANTNUKEWARNING;
                for i in all(l)? {
                    op.DeleteItem(&i, None)?;
                }
            }
            Do::Delete(l) => {
                how = FOF_NOCONFIRMATION | FOFX_SHOWELEVATIONPROMPT;
                for i in all(l)? {
                    op.DeleteItem(&i, None)?;
                }
            }
            Do::Rename(p, name) => {
                into(p.parent().unwrap_or(p));
                op.RenameItem(&item(p)?, &HSTRING::from(name), None)?;
            }
            Do::Folder(d, name) | Do::File(d, name) => {
                into(d);
                let a = if matches!(what, Do::Folder(..)) { windows::Win32::Storage::FileSystem::FILE_ATTRIBUTE_DIRECTORY } else { windows::Win32::Storage::FileSystem::FILE_ATTRIBUTE_NORMAL };
                op.NewItem(&item(d)?, a.0, &HSTRING::from(name), None, None)?;
            }
            Do::Undo(l) => {
                let mut some = false;
                for b in l {
                    match b {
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
        if quiet {
            how |= FOF_SILENT | FOF_NOERRORUI | FOF_NOCONFIRMATION;
        }
        op.SetOperationFlags(how)?;
        let r = op.PerformOperations();
        // the bin keeps a note beside each thing: without what it tells about, it is an empty line there
        for f in bins {
            let name = f.file_name().unwrap_or_default().to_string_lossy();
            if let Some(n) = name.strip_prefix("$R") && f.components().any(|c| c.as_os_str().eq_ignore_ascii_case("$Recycle.Bin")) && !f.exists() {
                let _ = std::fs::remove_file(f.with_file_name(format!("$I{n}")));
            }
        }
        let mut done = std::mem::take(&mut seen.lock().unwrap_or_else(|e| e.into_inner()).done);
        // what was already done counts, whatever happened after
        if let Err(e) = r && e.code() != HRESULT::from_win32(ERROR_CANCELLED.0) && e.code() != E_ABORT {
            done.error = Some(e.message());
        }
        Ok(done)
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
    unsafe { IsClipboardFormatAvailable(u32::from(CF_HDROP.0)) }.is_ok()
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

/// Takes files out of the window. Returns when they were dropped.
pub fn drag(h: isize, l: &[PathBuf]) {
    unsafe {
        if let Ok(d) = list(l).and_then(|l| l.BindToHandler::<_, IDataObject>(None, &BHID_DataObject)) {
            let _ = SHDoDragDrop(Some(HWND(h as _)), &d, None, DROPEFFECT_COPY | DROPEFFECT_MOVE | DROPEFFECT_LINK);
        }
    }
}
/// Files of another window over this one, or let go here.
#[derive(Default)]
pub struct Guest {
    pub files: Vec<PathBuf>,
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
        *self.state.lock().unwrap_or_else(|e| e.into_inner()) = Guest { files: l.unwrap_or_default(), ..Default::default() };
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
            let mut s = self.state.lock().unwrap_or_else(|e| e.into_inner());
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

pub fn hide(window: isize) {
    let _ = unsafe { ShowWindow(HWND(window as _), SW_HIDE) };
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
    /// Another folder: what was not made yet is not needed.
    pub fn forget(&self) -> Vec<(PathBuf, i32)> {
        std::mem::take(&mut *self.0.0.lock().unwrap_or_else(|e| e.into_inner())).into_iter().map(|(p, s, _)| (p, s)).collect()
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
        ShellExecuteW(None, None, w!("explorer.exe"), &HSTRING::from(what), None, SW_SHOWNORMAL);
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::disk::tests::Temp;

    /// The Recycle Bin of the person keeps nothing of a test, not even of one that failed.
    struct Sweep;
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
    fn files_are_copied_moved_named_binned_and_all_goes_back() {
        let _sweep = Sweep;
        let t = Temp::new("work").with(&["a.txt", "sub/", "sub/b.txt", "to/"]);
        let at = |s: &str| t.0.join(s);
        let go = |d: Do| {
            let r = work(d, 0, true);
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
        assert!(at("to/sub/new.txt").exists() && join.back.is_empty(), "{join:?}");
        // a new name, and back
        let n = go(Do::Rename(at("a.txt"), "é novo.txt".into()));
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
        assert!(work(Do::Rename(at("a.txt"), "b".into()), 0, true).error.is_some());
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
