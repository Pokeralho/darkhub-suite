//! Working sets: hands memory that background programs are not using back to Windows. The effect is temporary:
//! each program reads back what it needs.
use sysinfo::{ProcessRefreshKind, ProcessesToUpdate, System};
use windows::Win32::Foundation::CloseHandle;
use windows::Win32::System::ProcessStatus::EmptyWorkingSet;
use windows::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
use windows::Win32::System::Threading::{OpenProcess, PROCESS_QUERY_INFORMATION, PROCESS_SET_QUOTA};
use windows::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, GetWindowThreadProcessId};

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
    let mut m = MEMORYSTATUSEX { dwLength: size_of::<MEMORYSTATUSEX>() as u32, ..Default::default() };
    unsafe { GlobalMemoryStatusEx(&mut m).ok()? };
    Some((m.ullAvailPhys, m.ullTotalPhys))
}

pub fn foreground() -> u32 {
    let mut pid = 0;
    unsafe { GetWindowThreadProcessId(GetForegroundWindow(), Some(&mut pid)) };
    pid
}

pub fn processes() -> System {
    let mut s = System::new();
    s.refresh_processes_specifics(ProcessesToUpdate::All, true, ProcessRefreshKind::nothing().with_memory());
    s
}

/// Which processes would be trimmed: never Windows itself, DarkHub or the program in use.
fn plan(all: impl Iterator<Item = (u32, String, u64)>, min: u64, front: u32, me: u32) -> Vec<u32> {
    all.filter(|(pid, name, mem)| *pid > 4 && *pid != me && *pid != front && *mem >= min && !critical(name)).map(|p| p.0).collect()
}

pub struct Trim {
    pub processes: usize,
    /// Measured before and after: None when Windows did not answer.
    pub freed: Option<u64>,
}

pub fn trim(min: u64) -> Trim {
    let before = available();
    let sys = processes();
    let pids = plan(sys.processes().iter().map(|(id, p)| (id.as_u32(), p.name().to_string_lossy().into_owned(), p.memory())), min, foreground(), std::process::id());
    let mut done = 0;
    for pid in pids {
        unsafe {
            if let Ok(h) = OpenProcess(PROCESS_QUERY_INFORMATION | PROCESS_SET_QUOTA, false, pid) {
                done += usize::from(EmptyWorkingSet(h).is_ok());
                let _ = CloseHandle(h);
            }
        }
    }
    std::thread::sleep(std::time::Duration::from_millis(1500));
    Trim { processes: done, freed: before.zip(available()).map(|(b, a)| a.0.saturating_sub(b.0)) }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn leaves_windows_and_the_program_in_use_alone() {
        let all = [(4, "System", 900), (10, "lsass.exe", 900), (11, "app.exe", 900), (12, "game.exe", 900), (13, "small.exe", 5), (14, "darkhub.exe", 900)];
        assert_eq!(plan(all.iter().map(|(a, b, c)| (*a, b.to_string(), *c)), 100, 12, 14), [11]);
        assert!(critical("Explorer.EXE") && critical("svchost") && !critical("svchost2.exe"));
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
