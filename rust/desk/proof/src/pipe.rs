//! DarkHub is administrator and the desktop is not. They talk through a pipe that only takes harmless words.
use crate::*;
use std::io::Read;
use std::time::{Duration, Instant};
use windows::Win32::Security::Authorization::*;
use windows::Win32::Security::*;
use windows::Win32::Storage::FileSystem::*;
use windows::Win32::System::Pipes::*;
use windows::Win32::System::Threading::*;

const NAME: &str = r"\\.\pipe\DarkHubDeskProof";

fn token() -> Result<HANDLE> {
    let mut t = HANDLE::default();
    unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_ALL_ACCESS, &mut t)? };
    Ok(t)
}
fn sid_text(s: PSID) -> String {
    let mut p = PWSTR::null();
    unsafe { ConvertSidToStringSidW(s, &mut p).map(|_| p.to_string().unwrap_or_default()).unwrap_or_default() }
}
fn about<T>(t: HANDLE, what: TOKEN_INFORMATION_CLASS, f: impl FnOnce(*const u8) -> T) -> T {
    let mut b = vec![0u64; 64];
    let mut n = 0;
    unsafe { GetTokenInformation(t, what, Some(b.as_mut_ptr().cast()), 512, &mut n) }.expect("token");
    f(b.as_ptr().cast())
}
fn me() -> Result<(String, String)> {
    let t = token()?;
    let user = about(t, TokenUser, |p| sid_text(unsafe { (*p.cast::<TOKEN_USER>()).User.Sid }));
    let level = about(t, TokenIntegrityLevel, |p| sid_text(unsafe { (*p.cast::<TOKEN_MANDATORY_LABEL>()).Label.Sid }));
    let level = match level.as_str() { "S-1-16-4096" => "low", "S-1-16-8192" => "medium", "S-1-16-12288" => "high", _ => "other" };
    Ok((user, level.into()))
}

/// Everything the desktop may ask. Anything else is not a question: there is no path and no command here.
fn answer(q: &str) -> &'static str {
    match q.split_once(' ').unwrap_or((q, "")) {
        ("sensors", "") => "ok cpu=12",
        ("page", id) if ["library", "clips", "optimizer"].contains(&id) => "ok",
        ("game", id) if !id.is_empty() && id.bytes().all(|b| b.is_ascii_alphanumeric()) => "ok",
        _ => "refused",
    }
}

pub fn serve(secs: f64) -> Result<()> {
    let (user, level) = me()?;
    // only this account and Windows, not from the network; the medium label lets the desktop write to who is above it
    let text = format!("D:P(A;;GA;;;SY)(A;;GRGW;;;{user})S:(ML;;NW;;;ME)");
    let mut sd = PSECURITY_DESCRIPTOR::default();
    unsafe { ConvertStringSecurityDescriptorToSecurityDescriptorW(&HSTRING::from(text), SDDL_REVISION_1, &mut sd, None)? };
    let sa = SECURITY_ATTRIBUTES { nLength: size_of::<SECURITY_ATTRIBUTES>() as u32, lpSecurityDescriptor: sd.0, bInheritHandle: false.into() };
    let new = |first: bool| unsafe {
        let mode = PIPE_ACCESS_DUPLEX | if first { FILE_FLAG_FIRST_PIPE_INSTANCE } else { Default::default() };
        let h = CreateNamedPipeW(&HSTRING::from(NAME), mode, PIPE_TYPE_MESSAGE | PIPE_READMODE_MESSAGE | PIPE_REJECT_REMOTE_CLIENTS | PIPE_NOWAIT, 4, 512, 512, 0, Some(&sa));
        if h.is_invalid() { Err(Error::from_thread()) } else { Ok(h) }
    };
    let h = new(true)?;
    say!("serve: integrity {level}; a second owner of the name is refused={}", new(true).is_err());
    let from = Instant::now();
    while from.elapsed().as_secs_f64() < secs {
        let _ = unsafe { ConnectNamedPipe(h, None) };
        let (mut b, mut n) = ([0u8; 512], 0);
        if unsafe { ReadFile(h, Some(&mut b), Some(&mut n), None) }.is_ok() && n > 0 {
            let q = String::from_utf8_lossy(&b[..n as usize]).into_owned();
            let a = answer(&q);
            say!("serve: '{q}' -> {a}");
            let _ = unsafe { WriteFile(h, Some(a.as_bytes()), None, None) };
        } else if unsafe { GetLastError() } == ERROR_BROKEN_PIPE {
            let _ = unsafe { DisconnectNamedPipe(h) };
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    Ok(())
}
pub fn ask() -> Result<()> {
    let (_, level) = me()?;
    let r = std::fs::OpenOptions::new().read(true).write(true).open(NAME);
    let mut f = match r {
        Ok(f) => f,
        Err(e) => {
            say!("ask: integrity {level}, not let in: {e}");
            return Ok(());
        }
    };
    say!("ask: integrity {level}, let in");
    for q in ["sensors", "page library", "game 730", r"game C:\x.exe", "run cmd.exe", "page ../x"] {
        let t = Instant::now();
        f.write_all(q.as_bytes()).map_err(|e| Error::new(E_FAIL, e.to_string()))?;
        let mut b = [0; 64];
        let n = f.read(&mut b).map_err(|e| Error::new(E_FAIL, e.to_string()))?;
        say!("ask: '{q}' -> {} in {:?}", String::from_utf8_lossy(&b[..n]), t.elapsed());
    }
    Ok(())
}
/// The same question from a program with fewer rights than the person, as the pages of a browser have.
pub fn ask_low() -> Result<()> {
    unsafe {
        let mut low = HANDLE::default();
        DuplicateTokenEx(token()?, TOKEN_ALL_ACCESS, None, SecurityImpersonation, TokenPrimary, &mut low)?;
        let mut sid = PSID::default();
        ConvertStringSidToSidW(w!("S-1-16-4096"), &mut sid)?;
        let l = TOKEN_MANDATORY_LABEL { Label: SID_AND_ATTRIBUTES { Sid: sid, Attributes: 0x20 } };
        SetTokenInformation(low, TokenIntegrityLevel, (&raw const l).cast(), size_of_val(&l) as u32 + GetLengthSid(sid))?;
        let mut line: Vec<u16> = format!("\"{}\" ask\0", std::env::current_exe().unwrap().display()).encode_utf16().collect();
        let mut p = PROCESS_INFORMATION::default();
        let mut si = STARTUPINFOW { cb: size_of::<STARTUPINFOW>() as u32, dwFlags: STARTF_USESTDHANDLES, ..Default::default() };
        use windows::Win32::System::Console::*;
        let out = GetStdHandle(STD_OUTPUT_HANDLE)?;
        SetHandleInformation(out, HANDLE_FLAG_INHERIT.0, HANDLE_FLAG_INHERIT)?;
        (si.hStdOutput, si.hStdError) = (out, out);
        CreateProcessAsUserW(Some(low), None, Some(PWSTR(line.as_mut_ptr())), None, None, true, CREATE_NO_WINDOW, None, None, &si, &mut p)?;
        WaitForSingleObject(p.hProcess, 10_000);
    }
    Ok(())
}
