//! The DarkOS catalogue items that switch off what the camera and the screen capture need, taken back through the DarkOS
//! module, which recorded what was there before.
use crate::re;
use dh_core::{proc, sys};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::time::Duration;

const CAMERA: [&str; 5] = ["svc.lean.user.captureservice", "svc.lean.user.devicesflowusersvc", "svc.stisvc.manual", "perf.backgroundApps.off", "perf.backgroundApps.policyOff"];

/// `# ModuleVersion: N` of the module in this folder.
fn version(dir: &Path) -> Option<u32> {
    let b = std::fs::read(dir.join("DarkOS.Recovery.psm1")).ok().filter(|_| dir.join("DarkOS.Cli.ps1").is_file())?;
    super::plan::cap(re!(r"(?m)^# ModuleVersion:\s*(\d+)"), &String::from_utf8_lossy(&b[..b.len().min(4000)])).parse().ok()
}

/// Can only Windows and administrators write to the module and its folder? No answer counts as no.
fn trusted(dir: &Path) -> bool {
    let q = |p: PathBuf| proc::ps_quote(&p.display().to_string());
    let files = [q(dir.into()), q(dir.join("DarkOS.Cli.ps1")), q(dir.join("DarkOS.Recovery.psm1"))].join(",");
    // write, append, delete, change permissions or owner, generic write and all; an entry only for what is inside does not count
    proc::ps(&format!("$ErrorActionPreference = 'Stop'
$ok = 'S-1-5-18', 'S-1-5-32-544', 'S-1-5-80-956008885-3418522649-1831038044-1853292631-2271478464'
$sid = [Security.Principal.SecurityIdentifier]
foreach ($p in @({files})) {{
  $a = Get-Acl -LiteralPath $p
  if ($ok -notcontains $a.GetOwner($sid).Value) {{ 'no'; return }}
  foreach ($r in $a.GetAccessRules($true, $true, $sid)) {{
    if ([string]$r.AccessControlType -eq 'Allow' -and -not ([int]$r.PropagationFlags -band 2) -and ([int64]$r.FileSystemRights -band 0x500D0156) -and $ok -notcontains $r.IdentityReference.Value) {{ 'no'; return }}
  }}
}}
'yes'"), Duration::from_secs(60)).is_ok_and(|s| s.trim() == "yes")
}

/// The newest of the installed module and ours, like the DarkOS page. This runs as administrator, so an installed one
/// that others can change is never used.
fn cli() -> Result<PathBuf, String> {
    let ours = sys::bundled("electron/services/darkos/DarkOS.Cli.ps1").and_then(|p| Some(p.parent()?.to_path_buf()));
    let installed = PathBuf::from(std::env::var_os("ProgramData").ok_or("ProgramData")?).join(r"DarkOS\bin");
    let newer = version(&installed) > ours.as_deref().and_then(version);
    let dir = if newer && trusted(&installed) { Some(installed) } else { ours };
    dir.filter(|d| version(d).is_some()).map(|d| d.join("DarkOS.Cli.ps1")).ok_or("DarkOS.Recovery.psm1".into())
}

pub fn revert_camera() -> Result<(), String> {
    // a DarkOS that lost its catalogue uses ours, like the DarkOS page
    let kept = std::env::var_os("ProgramData").is_some_and(|d| Path::new(&d).join(r"DarkOS\Recovery\policy\catalog.json").is_file());
    let ours = sys::bundled("electron/services/darkos/policy/catalog.json").filter(|_| !kept).map(|p| p.display().to_string());
    let more: Vec<&str> = ours.iter().flat_map(|p| ["-CatalogPath", p]).collect();
    revert(&cli()?, &more)
}

/// An item that is not applied counts as done.
fn revert(cli: &Path, more: &[&str]) -> Result<(), String> {
    let mut c = proc::powershell();
    c.arg("-File").arg(cli).args(["-Command", "Invoke-DarkOSChange", "-ArgsJson"]).arg(json!({ "Id": CAMERA, "Action": "Revert", "Source": "darkhub" }).to_string()).args(more);
    let mut lines = vec![];
    // the module waits up to 10 minutes for another change to finish
    let r = proc::run(c, None, Duration::from_secs(720), &AtomicBool::new(false), |l| lines.push(l)).map_err(|e| e.to_string())?;
    answer(&lines).map_err(|e| if e.is_empty() { format!("{:?} {}", r.code, r.stderr.trim()) } else { e })
}

/// Good only when the module finished and checked every item.
fn answer(lines: &[String]) -> Result<(), String> {
    if let Some(e) = lines.iter().find_map(|l| l.strip_prefix("DHFAIL|")) {
        return Err(e.into());
    }
    let data: Value = lines.iter().find_map(|l| serde_json::from_str(l.strip_prefix("DKJSON:")?).ok()).unwrap_or_default();
    let list = data.as_array().filter(|l| l.len() == CAMERA.len() && lines.iter().any(|l| l == "DHDONE")).ok_or(String::new())?;
    let bad: Vec<String> = list.iter().filter(|i| i["ok"] != true).map(|i| format!("{}: {}", i["id"].as_str().unwrap_or("?"), i["error"].as_str().unwrap_or("--"))).collect();
    if bad.is_empty() { Ok(()) } else { Err(bad.join("; ")) }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn answers() {
        let l = |s: &str| s.lines().map(String::from).collect::<Vec<_>>();
        let good = format!("DKPROG:20|x\nDKJSON:[{}]\nDHDONE", [r#"{"id":"a","ok":true}"#; 5].join(","));
        assert_eq!(answer(&l(&good)), Ok(()));
        assert_eq!(answer(&l(&good.replacen("true", r#"false,"error":"no""#, 1))), Err("a: no".into()));
        for bad in [good.replace("DHDONE", ""), "DHDONE".into(), "DKJSON:[]\nDHDONE".into(), String::new()] {
            assert_eq!(answer(&l(&bad)), Err(String::new()));
        }
        assert_eq!(answer(&l("DHFAIL|x")), Err("x".into()));
    }
    /// The real module with its fake Windows (`-DryRun`) and a folder of ours: nothing on this PC changes.
    #[test]
    fn the_module_knows_the_items() {
        let root = std::env::temp_dir().join(format!("dh-darkos-{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        let ours = sys::bundled("electron/services/darkos/DarkOS.Cli.ps1").unwrap();
        let catalog = ours.with_file_name("policy").join("catalog.json").display().to_string();
        let r = revert(&ours, &["-DryRun", "-Root", &root.display().to_string(), "-CatalogPath", &catalog]);
        std::fs::remove_dir_all(&root).unwrap();
        assert_eq!(r, Ok(()));
        assert!(version(ours.parent().unwrap()) > Some(0));
        assert!(!trusted(&std::env::temp_dir()), "a folder of the user");
    }

    /// The module is put where DarkOS has it, applies the five items for real and the repair takes them back.
    #[test]
    #[ignore = "changes Windows: only in the test VM"]
    fn vm_darkos_items() {
        dh_core::sys::only_in_vm();
        let ask = |s: &str| proc::ps(s, Duration::from_secs(120)).unwrap_or_else(|e| format!("ERR {e}")).trim().to_string();
        let look = || ask(r"$s='HKLM:\SYSTEM\CurrentControlSet\Services\'; @((gp ($s+'CaptureService')).Start, (gp ($s+'DevicesFlowUserSvc')).Start, (gp ($s+'stisvc')).Start, (gp HKLM:\SOFTWARE\Policies\Microsoft\Windows\AppPrivacy -EA 0).LetAppsRunInBackground) -join ','");
        let ours = sys::bundled("electron/services/darkos/DarkOS.Cli.ps1").unwrap();
        let q = |p: &Path| proc::ps_quote(&p.display().to_string());
        assert!(!sys::is_darkos(), "an ordinary Windows is expected here");
        ask("Set-Service stisvc -StartupType Automatic");
        let before = look();
        println!("{}", ask(&format!(r"$b=$env:ProgramData+'\DarkOS\bin'; md $b -Force | Out-Null; copy ({}+'\*') $b -Recurse -Force; md ($env:ProgramData+'\DarkOS\Recovery') -Force | Out-Null; copy ($b+'\policy') ($env:ProgramData+'\DarkOS\Recovery\policy') -Recurse -Force; icacls ($env:ProgramData+'\DarkOS') /inheritance:r /grant '*S-1-5-18:(OI)(CI)F' '*S-1-5-32-544:(OI)(CI)F' '*S-1-5-32-545:(OI)(CI)RX' /setowner '*S-1-5-32-544' /T", q(ours.parent().unwrap()))));
        let ids = CAMERA.map(|c| format!("'{c}'")).join(",");
        println!("{}", ask(&format!("& {} -Command Invoke-DarkOSChange -ArgsJson (@{{Id=@({ids});Action='Apply';Source='darkhub'}} | ConvertTo-Json -Compress)", q(&ours))));
        let applied = look();
        let r = super::super::camera::repair();
        let after = look();
        ask(r"Remove-Item ($env:ProgramData+'\DarkOS') -Recurse -Force");
        println!("before {before} applied {applied} after {after} {r:?}");
        assert_eq!((applied.as_str(), after, r.map(drop)), ("4,4,3,2", before, Ok(())));
    }
}
