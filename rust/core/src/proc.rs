//! Other programs: hidden, with a time limit, cancellable, and never left behind.
use crate::user::Kid;
use std::io::{BufRead, BufReader, Read, Write};
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::mpsc::{RecvTimeoutError, Sender, channel};
use std::time::{Duration, Instant};
use windows::Win32::Foundation::{CloseHandle, HANDLE};
use windows::Win32::System::JobObjects::*;
use windows::Win32::System::Threading::CreateMutexW;

/// A command without a console window.
pub fn hidden(exe: impl AsRef<Path>) -> Command {
    use std::os::windows::process::CommandExt;
    let mut c = Command::new(exe.as_ref());
    c.creation_flags(0x0800_0000).stdin(Stdio::null());
    c
}

const FOR_USER: &str = "DARKHUB_FOR_USER";
const GENTLE: &str = "DARKHUB_GENTLE";
/// Leaves the PC usable while it works: below normal priority.
pub fn gentle(cmd: &mut Command) -> &mut Command {
    cmd.env(GENTLE, "1")
}
/// The same, for a program that must not have DarkHub's administrator rights: it comes from a folder of the person, or
/// it runs what they wrote. Start it with `run` or `start`.
pub fn for_user(exe: impl AsRef<Path>) -> Command {
    let mut c = hidden(exe);
    c.env(FOR_USER, "1");
    c
}
/// Starts with input and output in pipes, as the command was made: `hidden` or `for_user`.
pub fn start(cmd: &mut Command) -> std::io::Result<Kid> {
    use std::os::windows::process::CommandExt;
    use windows::Win32::System::Threading::{BELOW_NORMAL_PRIORITY_CLASS, CREATE_NO_WINDOW, PROCESS_CREATION_FLAGS};
    let has = |k: &str| cmd.get_envs().any(|(x, v)| x == k && v.is_some());
    let (user, more) = (has(FOR_USER), if has(GENTLE) { BELOW_NORMAL_PRIORITY_CLASS } else { PROCESS_CREATION_FLAGS(0) });
    cmd.env_remove(FOR_USER).env_remove(GENTLE);
    if user && crate::sys::elevated() {
        return crate::user::spawn(cmd, true, true, more);
    }
    if more.0 != 0 {
        cmd.creation_flags((CREATE_NO_WINDOW | more).0);
    }
    Ok(cmd.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn()?.into())
}

type Work = (u64, &'static str, &'static str);
/// The work, and a named object that lives while there is any: the installer looks for it and does not close DarkHub,
/// also the one of another person who is signed in, which it would close too.
static BUSY: std::sync::Mutex<(Vec<Work>, isize)> = std::sync::Mutex::new((vec![], 0));

/// Work that closing DarkHub would cut: while this value lives, closing asks first. Works with any page on screen.
pub struct Busy(u64, #[allow(dead_code, reason = "it works by being there")] Option<Awake>);
impl Busy {
    /// The same for what may take long with nobody at the PC: it does not go to sleep in the middle.
    pub fn long(pt: &'static str, en: &'static str) -> Self {
        Self(Self::new(pt, en).keep(), Awake::new())
    }
    /// Its number, without ending it.
    fn keep(self) -> u64 {
        std::mem::ManuallyDrop::new(self).0
    }
    /// What would be lost, as the end of "closing now": "a instalação de um driver".
    pub fn new(pt: &'static str, en: &'static str) -> Self {
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let n = NEXT.fetch_add(1, Relaxed);
        let mut b = BUSY.lock().unwrap_or_else(|e| e.into_inner());
        b.0.push((n, pt, en));
        if b.1 == 0 {
            b.1 = unsafe { CreateMutexW(None, false, windows::core::w!("Global\\DarkHubNative.Busy")) }.map_or(0, |h| h.0 as isize);
        }
        Self(n, None)
    }
}
/// The PC does not go to sleep by itself while this lives; the screen still goes off. `powercfg /requests` shows it.
struct Awake(isize);
impl Awake {
    fn new() -> Option<Self> {
        use windows::Win32::System::Power::{PowerCreateRequest, PowerRequestSystemRequired, PowerSetRequest};
        use windows::Win32::System::Threading::{POWER_REQUEST_CONTEXT_SIMPLE_STRING, REASON_CONTEXT, REASON_CONTEXT_0};
        let mut why: Vec<u16> = "DarkHub\0".encode_utf16().collect();
        let c = REASON_CONTEXT { Version: 0, Flags: POWER_REQUEST_CONTEXT_SIMPLE_STRING, Reason: REASON_CONTEXT_0 { SimpleReasonString: windows::core::PWSTR(why.as_mut_ptr()) } };
        unsafe {
            let h = Self(PowerCreateRequest(&c).ok()?.0 as isize);
            PowerSetRequest(HANDLE(h.0 as *mut _), PowerRequestSystemRequired).ok()?;
            Some(h)
        }
    }
}
impl Drop for Awake {
    fn drop(&mut self) {
        unsafe {
            let _ = CloseHandle(HANDLE(self.0 as *mut _));
        }
    }
}
impl Drop for Busy {
    fn drop(&mut self) {
        let mut b = BUSY.lock().unwrap_or_else(|e| e.into_inner());
        b.0.retain(|w| w.0 != self.0);
        if b.0.is_empty() && b.1 != 0 {
            unsafe {
                let _ = CloseHandle(HANDLE(b.1 as *mut _));
            }
            b.1 = 0;
        }
    }
}
/// The work in progress, each kind once.
pub fn busy() -> Vec<(&'static str, &'static str)> {
    let mut v: Vec<_> = BUSY.lock().unwrap_or_else(|e| e.into_inner()).0.iter().map(|b| (b.1, b.2)).collect();
    v.sort();
    v.dedup();
    v
}

/// Everything the program starts ends with this value, also when DarkHub itself dies.
pub struct Group(HANDLE);
unsafe impl Send for Group {}
impl Group {
    pub fn new(child: &impl std::os::windows::io::AsRawHandle) -> Option<Self> {
        unsafe {
            let g = Group(CreateJobObjectW(None, None).ok()?);
            g.limit(JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE).ok()?;
            AssignProcessToJobObject(g.0, HANDLE(child.as_raw_handle())).ok()?;
            Some(g)
        }
    }
    fn limit(&self, flags: JOB_OBJECT_LIMIT) -> windows::core::Result<()> {
        let mut i = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
        i.BasicLimitInformation.LimitFlags = flags;
        unsafe { SetInformationJobObject(self.0, JobObjectExtendedLimitInformation, (&raw const i).cast(), size_of_val(&i) as u32) }
    }
    /// The program ended well: what it left open (an app started by its installer) goes on.
    pub fn release(self) {
        let _ = self.limit(JOB_OBJECT_LIMIT(0));
    }
}
impl Drop for Group {
    fn drop(&mut self) {
        unsafe {
            let _ = CloseHandle(self.0);
        }
    }
}

#[derive(Debug, PartialEq)]
pub enum Stop {
    Cancelled,
    /// No output for too long; holds the last error line.
    Silent(String),
    NotStarted(String),
}
impl std::fmt::Display for Stop {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        match self {
            Stop::Cancelled => f.write_str("cancelled"),
            Stop::Silent(s) => write!(f, "timeout {s}"),
            Stop::NotStarted(s) => f.write_str(s),
        }
    }
}

pub struct Ran {
    pub code: Option<i32>,
    pub stderr: String,
}

/// Runs to the end, handing over each stdout line. Stops on `cancel` or after `silence` without output.
pub fn run(mut cmd: Command, input: Option<Vec<u8>>, silence: Duration, cancel: &AtomicBool, mut line: impl FnMut(String)) -> Result<Ran, Stop> {
    let mut child = start(&mut cmd).map_err(|e| Stop::NotStarted(e.to_string()))?;
    let group = Group::new(&child);
    // without input it is closed here: the program reads an end, not a wait
    if let (Some(mut i), Some(b)) = (child.stdin.take(), input) {
        std::thread::spawn(move || i.write_all(&b)); // a program that exits early closes the pipe: not an error here
    }
    let (tx, rx) = channel();
    pump(child.stdout.take().expect("piped"), true, tx.clone());
    pump(child.stderr.take().expect("piped"), false, tx);
    let mut stderr = String::new();
    let mut last = Instant::now();
    let why = loop {
        match rx.recv_timeout(Duration::from_millis(100)) {
            Ok((out, l)) => {
                last = Instant::now();
                let Some(l) = l else { continue };
                if out {
                    line(l);
                } else if stderr.len() < 200_000 {
                    stderr += &l;
                    stderr.push('\n');
                }
            }
            Err(RecvTimeoutError::Disconnected) => {
                let code = child.wait().ok();
                if let Some(g) = group {
                    g.release();
                }
                return Ok(Ran { code, stderr });
            }
            Err(RecvTimeoutError::Timeout) => {}
        }
        if cancel.load(Relaxed) {
            break Stop::Cancelled;
        }
        if last.elapsed() > silence {
            break Stop::Silent(stderr.lines().last().unwrap_or("").into());
        }
    };
    drop(group);
    child.kill();
    let _ = child.wait();
    Err(why)
}

/// Whole lines, and `None` for part of one: a progress line redrawn with a return for an hour is a sign of life.
fn pump(r: impl Read + Send + 'static, out: bool, tx: Sender<(bool, Option<String>)>) {
    std::thread::spawn(move || {
        let mut r = BufReader::new(r);
        let mut b = vec![];
        loop {
            let (n, whole) = match r.fill_buf() {
                Ok(c) => {
                    let end = c.iter().position(|x| *x == b'\n');
                    let n = end.map_or(c.len(), |i| i + 1);
                    b.extend_from_slice(&c[..n]);
                    (n, end.is_some())
                }
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                Err(_) => (0, false),
            };
            r.consume(n);
            let line = (whole || n == 0 && !b.is_empty()).then(|| {
                let l = String::from_utf8_lossy(&b).trim_end_matches(['\r', '\n']).into();
                b.clear();
                l
            });
            if n == 0 && line.is_none() || tx.send((out, line)).is_err() || n == 0 {
                return;
            }
        }
    });
}

/// Whole stdout of a command; the error carries stderr.
pub fn output(cmd: Command, limit: Duration) -> Result<String, String> {
    let mut out = String::new();
    let r = run(cmd, None, limit, &AtomicBool::new(false), |l| out += &(l + "\n")).map_err(|e| e.to_string())?;
    if r.code == Some(0) { Ok(out) } else { Err(if r.stderr.trim().is_empty() { out } else { r.stderr }) }
}

/// Windows PowerShell 5.1 for DarkHub's own scripts. The folder of Windows comes first in the list of modules on purpose:
/// with any other order PowerShell puts Documents, where every program of the person can leave a module, in front again.
pub fn powershell() -> Command {
    let var = |k: &str, or: &str| std::env::var(k).unwrap_or_else(|_| or.into());
    let (root, files) = (var("SystemRoot", r"C:\Windows"), var("ProgramFiles", r"C:\Program Files"));
    let mut c = hidden(format!(r"{root}\System32\WindowsPowerShell\v1.0\powershell.exe"));
    c.env("PSModulePath", format!(r"{root}\System32\WindowsPowerShell\v1.0\Modules;{files}\WindowsPowerShell\Modules"));
    c.args(["-NoLogo", "-NoProfile", "-NonInteractive", "-ExecutionPolicy", "Bypass"]);
    c
}
/// Reads the script from its input, so there is no temporary file that another program could change.
fn script() -> Command {
    let mut c = powershell();
    c.args(["-Command", "$ProgressPreference='SilentlyContinue';[Console]::OutputEncoding=New-Object Text.UTF8Encoding $false;$r=New-Object IO.StreamReader([Console]::OpenStandardInput(),[Text.Encoding]::UTF8);$s=$r.ReadToEnd();try{& ([ScriptBlock]::Create($s))}catch{[Console]::Error.WriteLine($_.Exception.Message);exit 1}"]);
    c
}

/// A Windows PowerShell 5.1 script. It travels through stdin: no temporary file that another program could change.
/// Values go in with `ps_quote`. Fails when the script throws. Prefer Win32 or the registry when they do the job.
pub fn ps(script: &str, limit: Duration) -> Result<String, String> {
    let mut out = String::new();
    let r = run(self::script(), Some(script.into()), limit, &AtomicBool::new(false), |l| out += &(l + "\n")).map_err(|e| e.to_string())?;
    if r.code == Some(0) { Ok(out.trim_end().into()) } else { Err(r.stderr.trim().into()) }
}

/// PowerShell: DNS of the adapter `$a` (from Get-NetAdapter) back to automatic. The reset also clears IPv6 servers typed
/// by the user, so they are put back.
pub const DNS_AUTO: &str = r"$v6=[string](Get-ItemProperty -LiteralPath ('HKLM:\SYSTEM\CurrentControlSet\Services\Tcpip6\Parameters\Interfaces\'+$a.InterfaceGuid) -ErrorAction SilentlyContinue).NameServer;Set-DnsClientServerAddress -InterfaceIndex $a.ifIndex -ResetServerAddresses;if($v6){Set-DnsClientServerAddress -InterfaceIndex $a.ifIndex -ServerAddresses ($v6 -split '[, ]+')}";

/// Text as a PowerShell literal: nothing inside it is ever expanded.
pub fn ps_quote(s: &str) -> String {
    // PowerShell also ends a string at the typographic quotes
    let mut o = String::from("'");
    for c in s.chars() {
        o.push(c);
        if matches!(c, '\'' | '\u{2018}' | '\u{2019}' | '\u{201a}' | '\u{201b}') {
            o.push(c);
        }
    }
    o + "'"
}

/// Like `ps`, for long work: each output line is handed over as it comes. Stops on `cancel` or after `silence` without output.
pub fn ps_lines(script: &str, silence: Duration, cancel: &AtomicBool, line: impl FnMut(String)) -> Result<(), String> {
    let r = run(self::script(), Some(script.into()), silence, cancel, line).map_err(|e| e.to_string())?;
    if r.code == Some(0) { Ok(()) } else { Err(r.stderr.trim().into()) }
}

#[cfg(test)]
mod tests {
    use super::*;
    const T: Duration = Duration::from_secs(20);
    #[test]
    fn busy_lives_as_long_as_the_work() {
        assert!(super::Awake::new().is_some(), "long work keeps the PC awake");
        let a = Busy::new("teste a", "test a");
        let b = Busy::new("teste a", "test a");
        let n = || busy().iter().filter(|b| b.1 == "test a").count();
        assert_eq!(n(), 1);
        drop(a);
        assert_eq!(n(), 1);
        drop(b);
        assert_eq!(n(), 0);
    }
    #[test]
    fn powershell() {
        let odd = "ação 'x' $env:PATH `n ’ \"";
        assert_eq!(ps(&format!("Write-Output {}", ps_quote(odd)), T).unwrap(), odd);
        assert!(ps("throw 'boom'", T).unwrap_err().contains("boom"));
    }
    #[test]
    fn modules_of_the_person_are_not_found() {
        let p = ps("$env:PSModulePath", T).unwrap().to_lowercase();
        assert!(!p.contains("documents") && !p.contains(r"\users\") && p.contains(r"system32\windowspowershell"), "{p}");
    }
    #[test]
    fn a_line_being_redrawn_is_a_sign_of_life() {
        let script = "1..12|%{[Console]::Error.Write(\"at $_`r\");Start-Sleep -Milliseconds 500};[Console]::Error.Write(\"`r`nERROR: x`r`nlast\")";
        let mut c = hidden("powershell.exe");
        c.args(["-NoProfile", "-Command", script]);
        let r = run(c, None, Duration::from_millis(5000), &AtomicBool::new(false), |_| {});
        let e = r.unwrap_or_else(|e| panic!("{e}")).stderr;
        assert_eq!(e.lines().skip(1).collect::<Vec<_>>(), ["ERROR: x", "last"], "{e:?}");
    }
    #[test]
    fn limits() {
        let ping = || {
            let mut c = hidden("ping.exe");
            c.args(["-n", "30", "-w", "1000", "192.0.2.1"]);
            c
        };
        let t = Instant::now();
        assert_eq!(run(ping(), None, T, &AtomicBool::new(true), |_| {}).err(), Some(Stop::Cancelled));
        assert!(matches!(output(ping(), Duration::from_millis(300)), Err(e) if e.contains("timeout")));
        assert!(t.elapsed() < Duration::from_secs(10));
        assert!(output(hidden("no-such-program.exe"), T).is_err());
    }
}
