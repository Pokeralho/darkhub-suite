//! Working sets: hands memory that background programs are not using back to Windows. The effect is temporary:
//! each program reads back what it needs.
use sysinfo::{ProcessRefreshKind, ProcessesToUpdate, System};
use windows::Win32::Foundation::CloseHandle;
use windows::Win32::System::ProcessStatus::EmptyWorkingSet;
use windows::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
use windows::Win32::System::Threading::{OpenProcess, PROCESS_QUERY_INFORMATION, PROCESS_SET_QUOTA};
use windows::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, GetWindowThreadProcessId};
use crate::pulse;

const CRITICAL: [&str; 25] = [
    "system", "system idle process", "idle", "registry", "memory compression", "secure system", "smss", "csrss", "wininit", "winlogon", "services", "lsass", "lsaiso", "dwm", "fontdrvhost", "svchost", "audiodg", "msmpeng",
    "securityhealthservice", "sihost", "ctfmon", "taskhostw", "explorer", "conhost", "logonui",
];

/// Parts of Windows that no rule and no cleaning may touch.
pub fn critical(name: &str) -> bool {
    let n = name.trim().to_lowercase();
    CRITICAL.contains(&n.strip_suffix(".exe").unwrap_or(&n))
}

/// (available, total) in bytes.
pub fn available() -> Option<(u64, u64)> {
    status().map(|m| (m.ullAvailPhys, m.ullTotalPhys))
}
fn status() -> Option<MEMORYSTATUSEX> {
    let mut m = MEMORYSTATUSEX { dwLength: size_of::<MEMORYSTATUSEX>() as u32, ..Default::default() };
    unsafe { GlobalMemoryStatusEx(&mut m).ok()? };
    Some(m)
}
/// How much of all that Windows can promise (RAM and page file) is promised, 0 to 100. Near the end programs close by themselves.
pub fn promised() -> Option<u32> {
    status().filter(|m| m.ullTotalPageFile > 0).map(|m| 100 - (m.ullAvailPageFile * 100 / m.ullTotalPageFile) as u32)
}

/// The program in use.
#[derive(Clone, Copy, Default, Debug)]
pub struct Front {
    pub pid: u32,
    /// Its window takes a whole screen: a game, almost always.
    pub whole: bool,
}
pub fn front() -> Front {
    use windows::Win32::Foundation::{HWND, LPARAM};
    use windows::Win32::Graphics::Gdi::{GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromWindow};
    use windows::Win32::UI::WindowsAndMessaging::{EnumChildWindows, GetClassNameW, GetShellWindow, GetWindowRect};
    use windows::core::BOOL;
    let of = |w: HWND| {
        let mut pid = 0;
        unsafe { GetWindowThreadProcessId(w, Some(&mut pid)) };
        pid
    };
    unsafe {
        let w = GetForegroundWindow();
        if w.is_invalid() {
            return Front::default();
        }
        let mut pid = of(w);
        let mut class = [0u16; 40];
        let n = GetClassNameW(w, &mut class) as usize;
        if String::from_utf16_lossy(&class[..n]) == "ApplicationFrameWindow" {
            // an app of the Store: the frame is of Windows, and the app is a window inside it
            struct Find(u32, u32);
            unsafe extern "system" fn each(w: HWND, p: LPARAM) -> BOOL {
                let f = unsafe { &mut *(p.0 as *mut Find) };
                let mut pid = 0;
                unsafe { GetWindowThreadProcessId(w, Some(&mut pid)) };
                if pid != f.0 {
                    f.1 = pid;
                }
                BOOL(i32::from(pid == f.0))
            }
            let mut f = Find(pid, pid);
            let _ = EnumChildWindows(Some(w), Some(each), LPARAM(&raw mut f as isize));
            pid = f.1;
        }
        let (mut r, mut m) = (Default::default(), MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() });
        // the desktop also fills the screen
        let whole = pid != of(GetShellWindow()) && GetWindowRect(w, &mut r).is_ok() && GetMonitorInfoW(MonitorFromWindow(w, MONITOR_DEFAULTTONEAREST), &mut m).as_bool()
            && r.left <= m.rcMonitor.left && r.top <= m.rcMonitor.top && r.right >= m.rcMonitor.right && r.bottom >= m.rcMonitor.bottom;
        Front { pid, whole }
    }
}

/// What the memory that no program is using holds, in bytes.
#[derive(Clone, Copy, Default, Debug, PartialEq)]
pub struct Lists {
    /// Empty: a program gets it at once.
    pub free: u64,
    /// Files that Windows keeps at hand, given to a program when it asks.
    pub cache: u64,
}
const LISTS: u32 = 80;
/// Windows only answers an administrator, and only after asking for the privilege.
fn allowed() -> bool {
    static OK: std::sync::LazyLock<bool> = std::sync::LazyLock::new(|| {
        const PROFILE_SINGLE_PROCESS: u32 = 13;
        let mut was = 0;
        unsafe { pulse::RtlAdjustPrivilege(PROFILE_SINGLE_PROCESS, 1, 0, &mut was) == 0 }
    });
    *OK
}
pub fn lists() -> Option<Lists> {
    // empty, free, modified, modified without writing, bad, by priority (8), used again (8), modified for the page file
    let (mut v, mut need) = ([0usize; 22], 0);
    if !allowed() || unsafe { pulse::NtQuerySystemInformation(LISTS, v.as_mut_ptr().cast(), size_of_val(&v) as u32, &mut need) } != 0 {
        return None;
    }
    let pages = |n: usize| n as u64 * 4096;
    Some(Lists { free: pages(v[0] + v[1]), cache: pages(v[5..13].iter().sum()) })
}
/// Empties the files that Windows keeps at hand: the ones worth the least first, all when it is still short of `goal`.
/// How much became empty.
pub fn empty_cache(goal: u64) -> Option<u64> {
    let before = lists()?;
    for what in [5i32, 4] {
        if unsafe { pulse::NtSetSystemInformation(LISTS, (&raw const what).cast_mut().cast(), 4) } != 0 {
            return None;
        }
        let now = lists()?;
        if now.free >= goal || what == 4 {
            return Some(now.free.saturating_sub(before.free));
        }
    }
    None
}
/// Hands back what this program has in RAM. It reads again what it uses.
pub fn empty(pid: u32) -> bool {
    unsafe {
        OpenProcess(PROCESS_QUERY_INFORMATION | PROCESS_SET_QUOTA, false, pid).is_ok_and(|h| {
            let ok = EmptyWorkingSet(h).is_ok();
            let _ = CloseHandle(h);
            ok
        })
    }
}

pub fn processes() -> System {
    let mut s = System::new();
    s.refresh_processes_specifics(ProcessesToUpdate::All, true, ProcessRefreshKind::nothing().with_memory());
    s
}

/// Which processes would be trimmed: never Windows itself, DarkHub, the program in use or what `keep` protects.
fn plan(all: impl Iterator<Item = (u32, String)>, keep: impl Fn(&str) -> bool, front: u32, me: u32) -> Vec<u32> {
    all.filter(|(pid, name)| *pid > 4 && *pid != me && *pid != front && !critical(name) && !keep(name)).map(|p| p.0).collect()
}

pub struct Trim {
    pub processes: usize,
    /// Measured before and after: None when Windows did not answer.
    pub freed: Option<u64>,
}

pub fn trim(keep: impl Fn(&str) -> bool) -> Trim {
    let before = available();
    let sys = processes();
    let pids = plan(sys.processes().iter().map(|(id, p)| (id.as_u32(), p.name().to_string_lossy().into_owned())), keep, front().pid, std::process::id());
    let done = pids.into_iter().filter(|p| empty(*p)).count();
    std::thread::sleep(std::time::Duration::from_millis(1500));
    Trim { processes: done, freed: before.zip(available()).map(|(b, a)| a.0.saturating_sub(b.0)) }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn leaves_windows_and_the_program_in_use_alone() {
        let all = [(4, "System"), (10, "lsass.exe"), (11, "app.exe"), (12, "game.exe"), (13, "Render.exe"), (14, "darkhub.exe")];
        assert_eq!(plan(all.iter().map(|(a, b)| (*a, b.to_string())), |n| n == "Render.exe", 12, 14), [11]);
        assert!(critical("Explorer.EXE") && critical("svchost") && !critical("svchost2.exe"));
    }
    /// Only reads. Without administrator Windows does not say the lists.
    #[test]
    fn the_lists_fit_in_the_memory() {
        let (a, t) = available().unwrap();
        println!("{:?} {:?} {:?}", lists(), promised(), front());
        assert!(promised().unwrap() <= 100);
        if let Some(l) = lists() {
            assert!(l.free + l.cache <= t && (l.free + l.cache).abs_diff(a) < 2 << 30, "{l:?} {a}");
        }
    }
    #[test]
    fn memory_agrees_with_sysinfo() {
        let mut s = System::new();
        s.refresh_memory();
        let (a, t) = available().unwrap();
        assert_eq!(t, s.total_memory());
        assert!(a.abs_diff(s.available_memory()) < 2 << 30);
    }
}
