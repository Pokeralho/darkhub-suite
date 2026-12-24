//! Running programs with signs that deserve a look: no signature, packed, started from a temporary folder, or using the
//! name of a part of Windows. Signs, not proof.
use std::collections::HashMap;
use std::path::Path;

#[derive(Debug, PartialEq, Clone, Copy)]
pub enum Sign {
    NotSigned,
    /// The file changed after it was signed, or the signature is not trusted.
    BadSignature,
    Temp,
    Downloads,
    Packed,
    /// Uses the name of a Windows program, from another folder.
    Impostor,
}

pub struct Found {
    pub pid: u32,
    pub name: String,
    pub path: String,
    pub mem: u64,
    pub score: u32,
    pub signs: Vec<Sign>,
}

/// Bits per byte of the start of a file: close to 8 means compressed or encrypted.
fn entropy(b: &[u8]) -> f64 {
    let mut n = [0u32; 256];
    b.iter().for_each(|x| n[*x as usize] += 1);
    n.iter().filter(|c| **c > 0).map(|c| f64::from(*c) / b.len() as f64).map(|p| -p * p.log2()).sum()
}

fn judge(path: &str, status: &str, entropy: f64, windows: &str) -> (u32, Vec<Sign>) {
    let low = path.to_lowercase();
    let w = windows.to_lowercase();
    let name = low.rsplit('\\').next().unwrap_or("");
    let mut l = vec![];
    let signed = status == "Valid";
    match status {
        "NotSigned" => l.push((35, Sign::NotSigned)),
        "HashMismatch" | "NotTrusted" => l.push((60, Sign::BadSignature)),
        _ => {} // unknown (Windows could not check) says nothing about the file
    }
    if low.contains(r"\appdata\local\temp\") || low.starts_with(&format!(r"{w}\temp\")) {
        l.push((if signed { 10 } else { 45 }, Sign::Temp));
    } else if low.contains(r"\downloads\") && !signed {
        l.push((30, Sign::Downloads));
    }
    if entropy > 7.2 && !signed {
        l.push((35, Sign::Packed));
    }
    let core = ["svchost.exe", "lsass.exe", "csrss.exe", "services.exe", "smss.exe", "winlogon.exe", "wininit.exe", "explorer.exe", "taskhostw.exe", "dwm.exe"];
    let home = [format!(r"{w}\system32\"), format!(r"{w}\syswow64\"), format!(r"{w}\winsxs\")];
    if core.contains(&name) && !home.iter().any(|h| low.starts_with(h)) && !(name == "explorer.exe" && low == format!(r"{w}\explorer.exe")) {
        l.push((90, Sign::Impostor));
    }
    (l.iter().map(|x| x.0).sum::<u32>().min(100), l.into_iter().map(|x| x.1).collect())
}

/// (suspicious ones, programs checked, processes Windows did not let us see).
pub fn scan() -> Result<(Vec<Found>, usize, usize), String> {
    use std::io::Read;
    use sysinfo::{ProcessRefreshKind, ProcessesToUpdate, System, UpdateKind};
    let mut s = System::new();
    s.refresh_processes_specifics(ProcessesToUpdate::All, true, ProcessRefreshKind::nothing().with_memory().with_exe(UpdateKind::Always));
    let mut files: Vec<String> = s.processes().values().filter_map(|p| p.exe()).map(|p| p.display().to_string()).filter(|p| Path::new(p).is_absolute()).collect();
    files.sort();
    files.dedup();
    let sig = crate::signatures(&files)?;
    let windows = std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".into());
    let seen: HashMap<&String, (u32, Vec<Sign>)> = files.iter().map(|f| {
        let mut b = vec![];
        let _ = std::fs::File::open(f).and_then(|h| h.take(512 << 10).read_to_end(&mut b)); // unreadable: judged without it
        let status = sig.get(f).map_or("Unknown", |s| s.0.as_str());
        (f, judge(f, status, if b.is_empty() { 0.0 } else { entropy(&b) }, &windows))
    }).collect();
    let mut out = vec![];
    let mut hidden = 0;
    for (id, p) in s.processes() {
        let Some(path) = p.exe().map(|e| e.display().to_string()) else {
            hidden += usize::from(id.as_u32() > 4);
            continue;
        };
        if let Some((score, signs)) = seen.get(&path).filter(|j| j.0 >= 40) {
            out.push(Found { pid: id.as_u32(), name: p.name().to_string_lossy().into(), path, mem: p.memory(), score: *score, signs: signs.clone() });
        }
    }
    out.sort_by(|a, b| b.score.cmp(&a.score).then(a.name.cmp(&b.name)));
    Ok((out, files.len(), hidden))
}

/// Ends one process, only while it is still the program that was shown.
pub fn end(pid: u32, path: &str) -> Result<(), String> {
    use sysinfo::{Pid, ProcessRefreshKind, ProcessesToUpdate, System, UpdateKind};
    let id = Pid::from_u32(pid);
    let mut s = System::new();
    s.refresh_processes_specifics(ProcessesToUpdate::Some(&[id]), true, ProcessRefreshKind::nothing().with_exe(UpdateKind::Always));
    let p = s.process(id).ok_or("closed")?;
    if pid == std::process::id() || p.exe().is_none_or(|e| e != Path::new(path)) {
        return Err("other-program".into());
    }
    if !p.kill() {
        return Err("kill-denied".into());
    }
    p.wait();
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    const W: &str = r"C:\Windows";
    #[test]
    fn judges() {
        assert_eq!(judge(r"C:\Windows\SysWOW64\svchost.exe", "Valid", 6.0, W).0, 0);
        assert_eq!(judge(r"C:\Windows\explorer.exe", "Valid", 6.0, W).0, 0);
        assert_eq!(judge(r"C:\Users\a\AppData\svchost.exe", "Valid", 6.0, W), (90, vec![Sign::Impostor]));
        assert_eq!(judge(r"C:\Program Files\x\a.exe", "Unknown", 7.9, W).0, 35);
        assert_eq!(judge(r"C:\Users\a\AppData\Local\Temp\a.exe", "NotSigned", 7.9, W).0, 100);
        assert!(judge(r"C:\Games\mod.exe", "NotSigned", 6.0, W).0 < 40);
        assert!(entropy(&[0; 100]) == 0.0 && entropy(&(0..=255).collect::<Vec<u8>>()) > 7.99);
    }
    #[test]
    fn ends_only_the_program_shown() {
        let mut c = std::process::Command::new(r"C:\Windows\System32\PING.EXE").args(["-n", "30", "127.0.0.1"]).stdout(std::process::Stdio::null()).spawn().unwrap();
        std::thread::sleep(std::time::Duration::from_millis(300));
        assert!(end(c.id(), r"C:\other.exe").is_err());
        assert!(c.try_wait().unwrap().is_none());
        let mut s = sysinfo::System::new();
        s.refresh_processes(sysinfo::ProcessesToUpdate::All, true);
        let path = s.process(sysinfo::Pid::from_u32(c.id())).unwrap().exe().unwrap().display().to_string();
        end(c.id(), &path).unwrap();
        assert!(c.wait().is_ok());
        assert!(end(std::process::id(), "x").is_err());
    }
}
