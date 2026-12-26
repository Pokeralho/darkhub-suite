//! Start with Windows. The installer turns it on for a DarkHub that has not run yet, so `exe` says which one.
use crate::proc;
use std::path::Path;

const RUN: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
/// What the Task Manager writes when the user turns a program off there.
const APPROVED: &str = r"Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run";
const VALUE: &str = "DarkHub Native";
/// One for each account of the PC: `DarkHub Autostart S-1-5-21-...`. The installer removes the ones that begin like this.
/// The first alpha had a single one, with only these words.
const TASK: &str = "DarkHub Autostart";
fn my_task() -> Option<String> {
    Some(format!("{TASK} {}", crate::user::me()?))
}
/// Where Windows keeps a task, in lowercase. Asking the Task Scheduler for the same takes a good part of a second.
pub fn task(name: &str) -> Option<String> {
    let file = std::path::PathBuf::from(std::env::var_os("SystemRoot").unwrap_or_else(|| r"C:\Windows".into())).join(r"System32\Tasks").join(name);
    let b = std::fs::read(file).ok()?;
    Some(String::from_utf16_lossy(&b.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect::<Vec<_>>()).to_lowercase())
}
/// The task of the first alpha, when it is of this account. Windows writes who it is by number or by name.
fn old_task() -> Option<String> {
    let var = |n| std::env::var(n).unwrap_or_default();
    let who = [crate::user::me()?, format!(r"{}\{}", var("USERDOMAIN"), var("USERNAME"))];
    task(TASK).filter(|x| is_of(x, &who))
}
fn is_of(task: &str, who: &[String]) -> bool {
    who.iter().any(|w| task.contains(&format!("<userid>{}</userid>", w.to_lowercase())))
}
pub fn enabled(task: &str) -> bool {
    !task.contains("<enabled>false</enabled>")
}

fn run_line(exe: &Path) -> String {
    format!("\"{}\" --tray", exe.display())
}
fn schtasks() -> std::process::Command {
    proc::hidden(std::path::PathBuf::from(std::env::var_os("SystemRoot").unwrap_or_else(|| r"C:\Windows".into())).join(r"System32\schtasks.exe"))
}
/// The first byte is even when on, and there is nothing when the user never touched it.
fn approved(bytes: Option<&[u8]>) -> bool {
    bytes.and_then(|b| b.first()).is_none_or(|b| b % 2 == 0)
}
/// In the list of the user, and not turned off in Windows.
fn in_run_list(exe: &Path) -> bool {
    let hkcu = winreg::RegKey::predef(winreg::enums::HKEY_CURRENT_USER);
    hkcu.open_subkey(RUN).and_then(|k| k.get_value::<String, _>(VALUE)).is_ok_and(|v| v == run_line(exe))
        && approved(hkcu.open_subkey(APPROVED).and_then(|k| k.get_raw_value(VALUE)).ok().as_ref().map(|v| &*v.bytes))
}
/// The task that opens it as administrator with no question.
fn in_tasks() -> bool {
    [my_task().and_then(|n| task(&n)), old_task()].iter().flatten().any(|x| enabled(x))
}
/// None: DarkHub runs as another account, whose list is not the one of who is at the PC.
pub fn is_on(exe: &Path) -> Option<bool> {
    crate::user::is_at_desktop().then(|| in_run_list(exe) || in_tasks())
}
/// From the list of the user, where Windows would ask at every start of the PC, to the task that does not ask.
/// The installer and the previous versions write the list.
pub fn tidy(exe: std::path::PathBuf) {
    std::thread::spawn(move || {
        if may_start_as_admin(&exe) && (in_run_list(&exe) || old_task().is_some_and(|x| enabled(&x)) || other_copy_in_tasks(&exe)) {
            let _ = set(&exe, true); // the page of settings says how it is
        }
    });
}
/// The task is on and opens a copy that is not this one: the program moved to another folder.
fn other_copy_in_tasks(exe: &Path) -> bool {
    let Some(x) = my_task().and_then(|n| task(&n)) else { return false };
    enabled(&x) && !x.contains(&format!("<command>{}</command>", exe.display().to_string().to_lowercase()))
}
/// Only a program that nobody but administrators can replace may start as administrator with no question.
fn may_start_as_admin(exe: &Path) -> bool {
    // the folder may come in any case from a shortcut or a link
    let low = |p: &std::path::Path| std::path::PathBuf::from(p.to_string_lossy().to_lowercase());
    crate::sys::elevated() && std::env::var_os("ProgramFiles").is_some_and(|p| low(exe).starts_with(low(p.as_ref())))
}
pub fn set(exe: &Path, on: bool) -> Result<(), String> {
    let e = |e: std::io::Error| e.to_string();
    let limit = std::time::Duration::from_secs(60);
    let hkcu = winreg::RegKey::predef(winreg::enums::HKEY_CURRENT_USER);
    let run = hkcu.create_subkey(RUN).map_err(e)?.0;
    let name = my_task().ok_or("SID")?;
    let forget = |name: &str| {
        let mut c = schtasks();
        c.args(["/Delete", "/F", "/TN", name]);
        proc::output(c, limit)
    };
    if on && may_start_as_admin(exe) {
        // the defaults of a task would stop it on battery and after three days, and give it a low priority
        proc::ps(&format!("$ErrorActionPreference='Stop';$u=[Security.Principal.WindowsIdentity]::GetCurrent().Name;Register-ScheduledTask -Force -TaskName {} -Action (New-ScheduledTaskAction -Execute {} -Argument '--tray') -Trigger (New-ScheduledTaskTrigger -AtLogOn -User $u) -Principal (New-ScheduledTaskPrincipal -UserId $u -LogonType Interactive -RunLevel Highest) -Settings (New-ScheduledTaskSettingsSet -AllowStartIfOnBatteries -DontStopIfGoingOnBatteries -ExecutionTimeLimit ([TimeSpan]::Zero) -Priority 4)|Out-Null", proc::ps_quote(&name), proc::ps_quote(&exe.display().to_string())), limit)?;
    } else if task(&name).is_some() {
        forget(&name)?;
    }
    if old_task().is_some() {
        forget(TASK)?;
    }
    if !(on && may_start_as_admin(exe)) {
        if on {
            run.set_value(VALUE, &run_line(exe)).map_err(e)?;
            if let Ok(k) = hkcu.open_subkey_with_flags(APPROVED, winreg::enums::KEY_SET_VALUE) {
                let _ = k.delete_value(VALUE); // not there: never turned off
            }
            return Ok(());
        }
    }
    match run.delete_value(VALUE) {
        Err(x) if x.kind() != std::io::ErrorKind::NotFound => Err(e(x)),
        _ => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn whose_task_it_is() {
        let who = ["S-1-5-21-9-8-7-1000".to_string(), r"PC\Ana".into()];
        assert!(super::is_of("<principal><userid>s-1-5-21-9-8-7-1000</userid>", &who) && super::is_of(r"<userid>pc\ana</userid>", &who));
        assert!(!super::is_of(r"<userid>pc\anabel</userid>", &who) && !super::is_of("<userid>s-1-5-21-9-8-7-10001</userid>", &who));
    }
    #[test]
    fn turned_off_in_the_task_manager() {
        assert!(super::approved(None) && super::approved(Some(&[])) && super::approved(Some(&[2, 0, 0])) && super::approved(Some(&[6])));
        assert!(!super::approved(Some(&[3, 0, 0, 0, 1])) && !super::approved(Some(&[7])));
    }
}
