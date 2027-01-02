//! What DarkHub opens for the person: games, pages, folders, their own code. DarkHub is always administrator, and those
//! must not be, so they start as children of the desktop (Explorer), exactly as with a double click there. A program that
//! itself asks for administrator is opened by Explorer: Windows asks the person, and never gets the rights of DarkHub.
use crate::{i18n::I18n, settings};
use std::ffi::OsString;
use std::fs::File;
use std::io;
use std::os::windows::ffi::OsStrExt;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle, RawHandle};
use std::process::{Child, Command};
use windows::Win32::Foundation::*;
use windows::Win32::Security::*;
use windows::Win32::System::Pipes::CreatePipe;
use windows::Win32::System::Threading::*;
use windows::Win32::UI::WindowsAndMessaging::{AllowSetForegroundWindow, GetShellWindow, GetWindowThreadProcessId};
use windows::core::PWSTR;

/// A running program, however it was started.
pub struct Kid {
    process: OwnedHandle,
    pub id: u32,
    pub stdin: Option<File>,
    pub stdout: Option<File>,
    pub stderr: Option<File>,
}
impl AsRawHandle for Kid {
    fn as_raw_handle(&self) -> RawHandle {
        self.process.as_raw_handle()
    }
}
impl From<Child> for Kid {
    fn from(mut c: Child) -> Self {
        fn file(h: Option<impl Into<OwnedHandle>>) -> Option<File> {
            h.map(|h| File::from(h.into()))
        }
        Self { id: c.id(), stdin: file(c.stdin.take()), stdout: file(c.stdout.take()), stderr: file(c.stderr.take()), process: c.into() }
    }
}
impl Kid {
    /// The exit code, once it ended.
    pub fn try_wait(&self) -> io::Result<Option<i32>> {
        self.ended(0)
    }
    pub fn wait(&self) -> io::Result<i32> {
        Ok(self.ended(INFINITE)?.unwrap_or(-1))
    }
    fn ended(&self, ms: u32) -> io::Result<Option<i32>> {
        let h = HANDLE(self.as_raw_handle());
        match unsafe { WaitForSingleObject(h, ms) } {
            WAIT_TIMEOUT => Ok(None),
            WAIT_OBJECT_0 => {
                let mut code = 0;
                unsafe { GetExitCodeProcess(h, &mut code)? };
                Ok(Some(code as i32))
            }
            _ => Err(io::Error::last_os_error()),
        }
    }
    pub fn kill(&self) {
        let _ = unsafe { TerminateProcess(HANDLE(self.as_raw_handle()), 1) };
    }
}

/// One argument the way Windows programs read it back.
fn quote(line: &mut Vec<u16>, arg: &std::ffi::OsStr) {
    let w: Vec<u16> = arg.encode_wide().collect();
    let plain = !w.is_empty() && !w.iter().any(|c| matches!(*c, 0x20 | 0x09 | 0x22));
    if plain {
        return line.extend(w);
    }
    line.push(b'"'.into());
    let mut slashes = 0;
    for c in w {
        match c {
            0x5C => slashes += 1,
            // slashes before a quote count double, and the quote needs one more
            0x22 => {
                line.extend(std::iter::repeat_n(0x5C, slashes + 1));
                slashes = 0;
            }
            _ => slashes = 0,
        }
        line.push(c);
    }
    line.extend(std::iter::repeat_n(0x5C, slashes));
    line.push(b'"'.into());
}

/// The command line without the program.
fn arguments(cmd: &Command) -> Vec<u16> {
    let mut line = vec![];
    for a in cmd.get_args() {
        if !line.is_empty() {
            line.push(b' '.into());
        }
        quote(&mut line, a);
    }
    line
}

fn no_desktop() -> String {
    I18n::new(settings::lang()).tx("O Explorer do Windows não está aberto. Sem ele isto só abriria como administrador, e o DarkHub não faz isso. Abra o Explorer e tente de novo.", "Windows Explorer is not running. Without it this would only open as administrator, and DarkHub does not do that. Start Explorer and try again.").into()
}
/// Is there a desktop to start programs of the person from?
pub fn desktop() -> bool {
    unsafe { !GetShellWindow().is_invalid() }
}

/// The account a program runs as.
fn account(process: HANDLE) -> windows::core::Result<String> {
    use windows::Win32::Security::Authorization::ConvertSidToStringSidW;
    unsafe {
        let mut t = HANDLE::default();
        OpenProcessToken(process, TOKEN_QUERY, &mut t)?;
        let _t = OwnedHandle::from_raw_handle(t.0);
        let mut b = [0usize; 32]; // a SID has 68 bytes at most
        GetTokenInformation(t, TokenUser, Some(b.as_mut_ptr().cast()), size_of_val(&b) as u32, &mut 0)?;
        let mut s = PWSTR::null();
        ConvertSidToStringSidW((*b.as_ptr().cast::<TOKEN_USER>()).User.Sid, &mut s)?;
        let text = s.to_string().unwrap_or_default();
        let _ = LocalFree(Some(HLOCAL(s.0.cast())));
        Ok(text)
    }
}
/// The account DarkHub runs as (`S-1-5-21-...`).
pub fn me() -> Option<String> {
    account(unsafe { GetCurrentProcess() }).ok()
}
/// The account that signed in to Windows and sees this desktop. `None` without a desktop.
pub fn at_desktop() -> Option<String> {
    unsafe {
        let mut pid = 0;
        GetWindowThreadProcessId(GetShellWindow(), Some(&mut pid));
        let p = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let _p = OwnedHandle::from_raw_handle(p.0);
        account(p).ok()
    }
}
/// Is it the one DarkHub runs as? Not when somebody opened DarkHub with the password of another account.
pub fn is_at_desktop() -> bool {
    // without a desktop to compare with there is no other account to speak of
    at_desktop().is_none_or(|t| me().is_some_and(|m| m == t))
}

/// Starts `cmd` (program, arguments, folder and variables) as the person at the desktop.
/// `pipes`: its input and output go through the returned value; without them it has none.
/// `more`: other creation flags, as `BELOW_NORMAL_PRIORITY_CLASS`.
pub fn spawn(cmd: &Command, pipes: bool, hidden: bool, more: PROCESS_CREATION_FLAGS) -> io::Result<Kid> {
    let mut line = vec![];
    quote(&mut line, cmd.get_program());
    for a in cmd.get_args() {
        line.push(b' '.into());
        quote(&mut line, a);
    }
    line.push(0);
    let program: Vec<u16> = cmd.get_program().encode_wide().chain([0]).collect();
    let dir: Option<Vec<u16>> = cmd.get_current_dir().map(|d| d.as_os_str().encode_wide().chain([0]).collect());
    // names of variables have no case, and Windows wants them in order
    let key = |k: &std::ffi::OsStr| k.to_string_lossy().to_uppercase();
    let mut vars: std::collections::BTreeMap<String, (OsString, OsString)> = std::env::vars_os().map(|(k, v)| (key(&k), (k, v))).collect();
    for (k, v) in cmd.get_envs() {
        match v {
            Some(v) => _ = vars.insert(key(k), (k.into(), v.into())),
            None => _ = vars.remove(&key(k)),
        }
    }
    let mut env: Vec<u16> = vec![];
    for (k, v) in vars.values() {
        env.extend(k.encode_wide().chain([b'='.into()]).chain(v.encode_wide()).chain([0]));
    }
    env.push(0);

    let own = |h: HANDLE| unsafe { OwnedHandle::from_raw_handle(h.0) };
    unsafe {
        let mut pid = 0;
        GetWindowThreadProcessId(GetShellWindow(), Some(&mut pid));
        if pid == 0 {
            return Err(io::Error::new(io::ErrorKind::Unsupported, no_desktop()));
        }
        let desktop = own(OpenProcess(PROCESS_CREATE_PROCESS | PROCESS_DUP_HANDLE | PROCESS_READ_CONTROL, false, pid)?);
        let desk = HANDLE(desktop.as_raw_handle());
        // with the defaults of an administrator, OBS, Discord or an overlay of the person could not reach the game
        let (what, mut need) = ((DACL_SECURITY_INFORMATION | LABEL_SECURITY_INFORMATION).0, 0);
        let _ = GetKernelObjectSecurity(desk, what, None, 0, &mut need);
        let mut sd = vec![0usize; (need as usize).div_ceil(size_of::<usize>())];
        GetKernelObjectSecurity(desk, what, Some(PSECURITY_DESCRIPTOR(sd.as_mut_ptr().cast())), need, &mut need)?;
        let sa = SECURITY_ATTRIBUTES { nLength: size_of::<SECURITY_ATTRIBUTES>() as u32, lpSecurityDescriptor: sd.as_mut_ptr().cast(), bInheritHandle: false.into() };
        // the ends of the program must be handles of its parent, which here is the desktop
        let mut theirs = Theirs(desk, vec![]);
        let mut ours = [None, None, None];
        if pipes {
            for (n, mine) in ours.iter_mut().enumerate() {
                let (mut r, mut w) = (HANDLE::default(), HANDLE::default());
                CreatePipe(&mut r, &mut w, None::<*const SECURITY_ATTRIBUTES>, 0)?;
                let (r, w) = (own(r), own(w));
                let (keep, give) = if n == 0 { (w, r) } else { (r, w) };
                let mut there = HANDLE::default();
                DuplicateHandle(GetCurrentProcess(), HANDLE(give.as_raw_handle()), desk, &mut there, 0, true, DUPLICATE_SAME_ACCESS)?;
                theirs.1.push(there);
                *mine = Some(File::from(keep));
            }
        }
        let mut size = 0;
        let _ = InitializeProcThreadAttributeList(None, 2, None, &mut size);
        let mut list = vec![0usize; size.div_ceil(size_of::<usize>())];
        let attrs = LPPROC_THREAD_ATTRIBUTE_LIST(list.as_mut_ptr().cast());
        InitializeProcThreadAttributeList(Some(attrs), 2, None, &mut size)?;
        let _free = Attributes(attrs);
        UpdateProcThreadAttribute(attrs, 0, PROC_THREAD_ATTRIBUTE_PARENT_PROCESS as usize, Some((&raw const desk).cast()), size_of::<HANDLE>(), None, None)?;
        let mut info = STARTUPINFOEXW { lpAttributeList: attrs, ..Default::default() };
        info.StartupInfo.cb = size_of::<STARTUPINFOEXW>() as u32;
        if pipes {
            // nothing else of the desktop goes along
            UpdateProcThreadAttribute(attrs, 0, PROC_THREAD_ATTRIBUTE_HANDLE_LIST as usize, Some(theirs.1.as_ptr().cast()), size_of_val(&*theirs.1), None, None)?;
            info.StartupInfo.dwFlags = STARTF_USESTDHANDLES;
            (info.StartupInfo.hStdInput, info.StartupInfo.hStdOutput, info.StartupInfo.hStdError) = (theirs.1[0], theirs.1[1], theirs.1[2]);
        }
        let mut flags = EXTENDED_STARTUPINFO_PRESENT | CREATE_UNICODE_ENVIRONMENT | more;
        if hidden {
            flags |= CREATE_NO_WINDOW;
        }
        let mut p = PROCESS_INFORMATION::default();
        let dir = dir.as_ref().map_or(windows::core::PCWSTR::null(), |d| windows::core::PCWSTR(d.as_ptr()));
        CreateProcessW(windows::core::PCWSTR(program.as_ptr()), Some(PWSTR(line.as_mut_ptr())), Some(&sa), Some(&sa), pipes, flags, Some(env.as_ptr().cast()), dir, &info.StartupInfo, &mut p).map_err(|e| io::Error::from_raw_os_error(e.code().0 & 0xFFFF))?;
        drop(own(p.hThread));
        let _ = AllowSetForegroundWindow(p.dwProcessId); // its parent is Explorer, not the window that was clicked
        let [stdin, stdout, stderr] = ours;
        Ok(Kid { process: own(p.hProcess), id: p.dwProcessId, stdin, stdout, stderr })
    }
}
/// Opens a program of the person with their rights. `None`: the program itself asks for administrator, so Windows is
/// asking them now, and there is nothing to follow it by.
pub fn launch(cmd: &mut Command) -> io::Result<Option<Kid>> {
    const NEEDS_ADMIN: Option<i32> = Some(ERROR_ELEVATION_REQUIRED.0 as i32);
    use std::process::Stdio;
    let r = if crate::sys::elevated() { spawn(cmd, false, false, Default::default()) } else { cmd.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn().map(Kid::from) };
    match r {
        Err(e) if e.raw_os_error() == NEEDS_ADMIN => {
            let program = std::path::Path::new(cmd.get_program());
            let dir = cmd.get_current_dir().or(program.parent());
            open(&program.display().to_string(), &String::from_utf16_lossy(&arguments(cmd)), dir).map(|()| None).map_err(io::Error::other)
        }
        r => r.map(Some),
    }
}

/// Handles given to the desktop, taken back when the program has its own copies.
struct Theirs(HANDLE, Vec<HANDLE>);
impl Drop for Theirs {
    fn drop(&mut self) {
        for h in &self.1 {
            let _ = unsafe { DuplicateHandle(self.0, *h, HANDLE::default(), std::ptr::null_mut(), 0, false, DUPLICATE_CLOSE_SOURCE) };
        }
    }
}
struct Attributes(LPPROC_THREAD_ATTRIBUTE_LIST);
impl Drop for Attributes {
    fn drop(&mut self) {
        unsafe { DeleteProcThreadAttributeList(self.0) };
    }
}

/// The automation object of the desktop itself: Explorer does what it is asked, as the person.
fn shell() -> windows::core::Result<windows::Win32::UI::Shell::IShellDispatch2> {
    use windows::Win32::System::Com::*;
    use windows::Win32::System::Variant::VARIANT;
    use windows::Win32::UI::Shell::*;
    use windows::Win32::UI::WindowsAndMessaging::ASFW_ANY;
    use windows::core::Interface;
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE);
        let _ = AllowSetForegroundWindow(ASFW_ANY); // the window it opens comes to the front
        let all: IShellWindows = CoCreateInstance(&ShellWindows, None, CLSCTX_LOCAL_SERVER)?;
        let mut w = 0;
        let desk = all.FindWindowSW(&VARIANT::from(0i32), &VARIANT::default(), SWC_DESKTOP, &mut w, SWFO_NEEDDISPATCH)?;
        let browser: IShellBrowser = desk.cast::<IServiceProvider>()?.QueryService(&SID_STopLevelBrowser)?;
        let back: IDispatch = browser.QueryActiveShellView()?.GetItemObject(SVGIO_BACKGROUND)?;
        back.cast::<IShellFolderViewDual>()?.Application()?.cast()
    }
}

/// Asks the desktop to open a page, a file or a folder, as a double click there does. `args` as the program reads them.
pub fn open(what: &str, args: &str, dir: Option<&std::path::Path>) -> windows::core::Result<()> {
    use windows::Win32::System::Variant::VARIANT;
    use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
    use windows::core::BSTR;
    let shell = shell()?;
    unsafe { shell.ShellExecute(&BSTR::from(what), &VARIANT::from(args), &dir.map_or_else(VARIANT::default, |d| VARIANT::from(&*d.display().to_string())), &VARIANT::from("open"), &VARIANT::from(SW_SHOWNORMAL.0)) }
}

/// Asks the desktop for the Properties window of a file or folder: what is changed there is changed by the person, not by DarkHub.
pub fn properties(p: &std::path::Path) -> windows::core::Result<()> {
    use windows::Win32::System::Variant::VARIANT;
    use windows::core::BSTR;
    let (Some(dir), Some(name)) = (p.parent(), p.file_name()) else { return Err(E_INVALIDARG.into()) };
    let shell = shell()?;
    unsafe { shell.NameSpace(&VARIANT::from(&*dir.display().to_string()))?.ParseName(&BSTR::from(&*name.to_string_lossy()))?.InvokeVerb(&VARIANT::from("properties")) }
}

/// The desktop itself runs with the rights of an administrator: User Account Control is off, as on the machines of GitHub,
/// and nobody there has fewer rights to go down to.
#[doc(hidden)]
pub fn desktop_is_admin() -> bool {
    let go = || unsafe {
        let own = |h: HANDLE| OwnedHandle::from_raw_handle(h.0);
        let (mut pid, mut token) = (0, HANDLE::default());
        GetWindowThreadProcessId(GetShellWindow(), Some(&mut pid));
        let desktop = own(OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?);
        OpenProcessToken(HANDLE(desktop.as_raw_handle()), TOKEN_QUERY, &mut token).ok()?;
        let token = own(token);
        let (mut e, mut n) = (TOKEN_ELEVATION::default(), 0);
        GetTokenInformation(HANDLE(token.as_raw_handle()), TokenElevation, Some((&raw mut e).cast()), size_of::<TOKEN_ELEVATION>() as u32, &mut n).ok()?;
        Some(e.TokenIsElevated != 0)
    };
    go() == Some(true)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};
    #[test]
    fn arguments_arrive_as_they_were() {
        let q = |a: &str| {
            let mut v = vec![];
            quote(&mut v, a.as_ref());
            String::from_utf16(&v).unwrap()
        };
        assert_eq!([q("a"), q("a b"), q(""), q(r#"a"b"#), q(r"c:\x y\"), q(r"c:\x\")], ["a", "\"a b\"", "\"\"", r#""a\"b""#, r#""c:\x y\\""#, r"c:\x\"].map(String::from));
    }
    #[test]
    fn a_program_runs_as_a_child_of_the_desktop() {
        let ps = std::path::PathBuf::from(std::env::var_os("SystemRoot").unwrap()).join(r"System32\WindowsPowerShell\v1.0\powershell.exe");
        let mut c = Command::new(ps);
        c.args(["-NoProfile", "-NonInteractive", "-Command", "$i=[Console]::In.ReadLine();$p=(Get-CimInstance Win32_Process -Filter \"ProcessId=$PID\").ParentProcessId;\"$i|$env:DH_USER_TEST|$((Get-Process -Id $p).Name)|$((Get-Location).Path)|$([Security.Principal.WindowsPrincipal]::new([Security.Principal.WindowsIdentity]::GetCurrent()).IsInRole('Administrators'))\";exit 7"]);
        c.env("DH_USER_TEST", "a b").current_dir(r"C:\Windows");
        let mut k = spawn(&c, true, true, BELOW_NORMAL_PRIORITY_CLASS).unwrap();
        assert_eq!(unsafe { GetPriorityClass(HANDLE(k.as_raw_handle())) }, BELOW_NORMAL_PRIORITY_CLASS.0);
        assert_eq!(k.try_wait().unwrap(), None);
        writeln!(k.stdin.take().unwrap(), "oi").unwrap();
        let mut s = String::new();
        k.stdout.take().unwrap().read_to_string(&mut s).unwrap();
        assert_eq!((s.trim(), k.wait().unwrap()), (if desktop_is_admin() { r"oi|a b|explorer|C:\Windows|True" } else { r"oi|a b|explorer|C:\Windows|False" }, 7));
    }
    #[test]
    fn who_is_at_the_desktop() {
        assert!(me().is_some_and(|m| m.starts_with("S-1-5-")) && is_at_desktop());
    }
    #[test]
    fn a_program_that_is_not_there_is_an_error() {
        assert_eq!(spawn(&Command::new(r"C:\dh-none\x.exe"), false, true, Default::default()).err().map(|e| e.kind()), Some(io::ErrorKind::NotFound));
    }
}
