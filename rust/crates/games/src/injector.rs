//! Loads a DLL the user chose into a program the user chose, the documented way (LoadLibraryW on a remote thread), for mods.
//! Windows' own processes, anti-cheat and games that use one are refused. Nothing is hidden: the DLL shows up in the
//! program's module list like any other.
use crate::fsx::{self, Handle, Res, fail};
use crate::say::{Say, fill, settle};
use dh_core::Cx;
use dh_core::theme::{self, P};
use dh_core::ui::{self, Job};
use eframe::egui::{self, RichText, Ui};
use std::path::{Path, PathBuf};

const REFUSED: [&str; 40] = [
    "system", "idle", "registry", "memory compression", "secure system", "smss", "csrss", "wininit", "winlogon", "services", "lsass", "lsaiso", "svchost", "fontdrvhost", "dwm", "msmpeng", "nissrv",
    "securityhealthservice", "easyanticheat", "easyanticheat_eos", "eaanticheat.gameservice", "beservice", "beservice_x64", "battleye", "vgc", "vgtray", "vgk", "faceit", "faceitclient", "faceitservice", "faceit_ac", "esportal", "ricochet",
    "gameguard", "xigncode", "nprotect", "mhyprot2", "[system process]", "explorer", "sihost",
];

/// Why a process may not be a target, from its name alone.
pub fn refused(name: &str) -> Option<fsx::Fail> {
    let n = name.trim().to_lowercase();
    let n = n.strip_suffix(".exe").unwrap_or(&n);
    if n.is_empty() || n.len() > 260 || n.chars().any(|c| c.is_control() || r#"\/:*?"<>|"#.contains(c)) {
        return Some(fail("Nome de processo inválido.", "Invalid process name."));
    }
    if REFUSED.contains(&n) || n.contains("anticheat") || n.contains("anti-cheat") || n.contains("anti cheat") || n.contains("anti_cheat") || n.starts_with("eac") || n.starts_with("ace-") {
        return Some(fail("Recusado: é um processo protegido do Windows ou de anti-cheat:", "Refused: it is a protected Windows or anti-cheat process:").with(name));
    }
    None
}

/// Name, program file and what lives next to it.
fn check(pid: u32, name: &str) -> Res<PathBuf> {
    if let Some(e) = refused(name) {
        return Err(e);
    }
    let path = fsx::process_path(pid).ok_or_else(|| fail("Sem acesso a este processo. Ele pode ter fechado ou rodar como administrador:", "No access to this process. It may have closed or run as administrator:").with(name))?;
    // the id may have been given to another program since the list was made
    if !path.file_name().is_some_and(|n| n.to_string_lossy().eq_ignore_ascii_case(name)) {
        return Err(fail("Este processo fechou. Atualize a lista.", "This process closed. Refresh the list."));
    }
    if pid == std::process::id() || fsx::inside(&path, Path::new(&std::env::var("windir").unwrap_or(r"C:\Windows".into()))) {
        return Err(fail("Recusado: é um processo do Windows ou do próprio DarkHub:", "Refused: it belongs to Windows or to DarkHub itself:").with(name));
    }
    if let Some(a) = path.parent().and_then(fsx::anticheat_near) {
        return Err(fail("Recusado: este jogo usa anti-cheat e sua conta pode ser banida:", "Refused: this game uses an anti-cheat and your account can be banned:").with(a));
    }
    Ok(path)
}

fn check_dll(dll: &Path) -> Res<u16> {
    if !dll.is_absolute() || !dll.extension().is_some_and(|e| e.eq_ignore_ascii_case("dll")) || !dll.is_file() {
        return Err(fail("Escolha um arquivo .dll que exista.", "Choose a .dll file that exists."));
    }
    fsx::pe_machine(dll)?.ok_or_else(|| fail("Este arquivo não é uma DLL do Windows.", "This file is not a Windows DLL."))
}

const X64: u16 = 0x8664;
const X86: u16 = 0x14c;

/// Whether the DLL goes through the 32-bit helper. Both have to be of the same kind.
fn small(program: Option<u16>, dll: u16) -> Res<bool> {
    match (program, dll) {
        (Some(X64), X64) => Ok(false),
        (Some(X86), X86) => Ok(true),
        (Some(X86), X64) => Err(fail("O programa é de 32 bits e a DLL é de 64 bits. Use a versão de 32 bits (x86) da DLL.", "The program is 32-bit and the DLL is 64-bit. Use the 32-bit (x86) version of the DLL.")),
        (Some(X64), X86) => Err(fail("O programa é de 64 bits e a DLL é de 32 bits. Use a versão de 64 bits (x64) da DLL.", "The program is 64-bit and the DLL is 32-bit. Use the 64-bit (x64) version of the DLL.")),
        _ => Err(fail("Só programas e DLLs x86 e x64 são aceitos.", "Only x86 and x64 programs and DLLs are accepted.")),
    }
}

fn inject(pid: u32, name: &str, dll: &Path) -> Res<()> {
    let kind = check_dll(dll)?;
    let path = check(pid, name)?;
    if small(fsx::pe_machine(&path)?, kind)? { inject_x86(&fsx::shipped(&["DarkHub.PacerInject.x86.exe"])?, pid, dll) } else { inject_x64(pid, dll) }
}

/// LoadLibraryW of a 32-bit program is only known to another one: a small helper of DarkHub does the same steps there.
/// It checks by itself that the program is the same, of this user and session, and not protected.
fn inject_x86(helper: &Path, pid: u32, dll: &Path) -> Res<()> {
    use windows::Win32::Foundation::FILETIME;
    use windows::Win32::System::Threading::*;
    let denied = |e: windows::core::Error| fail("O Windows negou o acesso ao processo:", "Windows denied access to the process:").with(e);
    // open until the end: the id cannot be given to another program meanwhile
    let p = Handle(unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) }.map_err(denied)?);
    let (mut born, mut x) = (FILETIME::default(), [FILETIME::default(); 3]);
    let [a, b, c] = &mut x;
    unsafe { GetProcessTimes(p.0, &mut born, a, b, c) }.map_err(denied)?;
    let mut cmd = dh_core::proc::hidden(helper);
    cmd.arg(pid.to_string()).arg((u64::from(born.dwHighDateTime) << 32 | u64::from(born.dwLowDateTime)).to_string()).arg(dll);
    let mut said = String::new();
    let _ = dh_core::proc::run(cmd, None, std::time::Duration::from_secs(10), &std::sync::atomic::AtomicBool::new(false), |l| if l.trim_start().starts_with('{') { said = l });
    answer(&said)
}
/// `{"ok":false,"code":"timeout","message":"..."}`
fn answer(line: &str) -> Res<()> {
    let v: serde_json::Value = serde_json::from_str(line).unwrap_or_default();
    if v["ok"] == true {
        return Ok(());
    }
    let e = match v["code"].as_str().unwrap_or("") {
        "timeout" => return Err(fail("A DLL não terminou de carregar em 5 segundos. O programa pode estar travado.", "The DLL did not finish loading in 5 seconds. The program may be stuck.")),
        "loadlibrary_failed" => return Err(fail("O programa não conseguiu carregar a DLL. Pode faltar uma dependência dela.", "The program could not load the DLL. One of its dependencies may be missing.")),
        "identity_mismatch" | "exited" => return Err(fail("Este processo fechou. Atualize a lista.", "This process closed. Refresh the list.")),
        "protected_process" | "other_session" | "other_user" => return Err(fail("Recusado: o programa é protegido, de outro usuário ou de outra sessão.", "Refused: the program is protected, or belongs to another user or session.")),
        "wrong_bitness" | "dll_wrong_bitness" => return Err(fail("O programa e a DLL precisam ser do mesmo tipo (32 ou 64 bits).", "The program and the DLL must be of the same kind (32 or 64-bit).")),
        "open_failed" => fail("O Windows negou o acesso ao processo:", "Windows denied access to the process:"),
        _ => fail("O auxiliar de 32 bits não conseguiu carregar a DLL:", "The 32-bit helper could not load the DLL:"),
    };
    Err(e.with(v["message"].as_str().filter(|m| !m.is_empty()).unwrap_or("--")))
}

fn inject_x64(pid: u32, dll: &Path) -> Res<()> {
    use windows::Win32::Foundation::WAIT_OBJECT_0;
    use windows::Win32::System::Diagnostics::Debug::WriteProcessMemory;
    use windows::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};
    use windows::Win32::System::Memory::{MEM_COMMIT, MEM_RELEASE, MEM_RESERVE, PAGE_READWRITE, VirtualAllocEx, VirtualFreeEx};
    use windows::Win32::System::Threading::*;
    use windows::core::w;
    unsafe {
        let p = Handle(OpenProcess(PROCESS_CREATE_THREAD | PROCESS_QUERY_INFORMATION | PROCESS_VM_OPERATION | PROCESS_VM_WRITE | PROCESS_VM_READ, false, pid).map_err(|e| fail("O Windows negou o acesso ao processo:", "Windows denied access to the process:").with(e))?);
        // it sits at the same address only in programs of our own kind
        let load = GetProcAddress(GetModuleHandleW(w!("kernel32.dll"))?, windows::core::s!("LoadLibraryW")).ok_or_else(|| fail("LoadLibraryW não encontrada.", "LoadLibraryW not found."))?;
        use std::os::windows::ffi::OsStrExt;
        let text: Vec<u16> = dll.as_os_str().encode_wide().chain([0]).collect();
        let size = text.len() * 2;
        let mem = VirtualAllocEx(p.0, None, size, MEM_COMMIT | MEM_RESERVE, PAGE_READWRITE);
        if mem.is_null() {
            return Err(windows::core::Error::from_thread().into());
        }
        let free = || {
            let _ = VirtualFreeEx(p.0, mem, 0, MEM_RELEASE);
        };
        if let Err(e) = WriteProcessMemory(p.0, mem, text.as_ptr().cast(), size, None) {
            free();
            return Err(e.into());
        }
        let th = match CreateRemoteThread(p.0, None, 0, Some(std::mem::transmute::<unsafe extern "system" fn() -> isize, unsafe extern "system" fn(*mut core::ffi::c_void) -> u32>(load)), Some(mem), 0, None) {
            Ok(h) => Handle(h),
            Err(e) => {
                free();
                return Err(e.into());
            }
        };
        if WaitForSingleObject(th.0, 5000) != WAIT_OBJECT_0 {
            // still reading the path: freeing it now would crash the program
            return Err(fail("A DLL não terminou de carregar em 5 segundos. O programa pode estar travado.", "The DLL did not finish loading in 5 seconds. The program may be stuck."));
        }
        free();
        let mut code = 0;
        GetExitCodeThread(th.0, &mut code)?;
        if code == 0 {
            return Err(fail("O programa não conseguiu carregar a DLL. Pode faltar uma dependência dela.", "The program could not load the DLL. One of its dependencies may be missing."));
        }
    }
    Ok(())
}

#[derive(Default)]
pub struct Page {
    list: Option<Vec<(u32, String)>>,
    load: Job<Vec<(u32, String)>>,
    query: String,
    target: Option<(u32, String)>,
    dll: Option<PathBuf>,
    file: Job<Option<PathBuf>>,
    verdict: Job<Res<()>>,
    allowed: Option<Res<()>>,
    work: Job<Res<()>>,
    ask: bool,
    say: Say,
}

fn programs() -> Vec<(u32, String)> {
    let win = PathBuf::from(std::env::var("windir").unwrap_or(r"C:\Windows".into()));
    let mut v: Vec<_> = fsx::processes().into_iter().filter(|p| refused(&p.2).is_none() && p.0 != std::process::id() && fsx::process_path(p.0).is_some_and(|x| !fsx::inside(&x, &win))).map(|p| (p.0, p.2)).collect();
    v.sort_by_key(|p| p.1.to_lowercase());
    v
}

impl dh_core::Page for Page {
    fn show(&mut self, ui: &mut Ui, cx: &mut Cx) {
        let t = cx.t;
        ui::title(ui, t.t("dllinjector.title"), t.tx("Carrega uma DLL de mod em um programa aberto. Só para jogos offline e programas seus.", "Loads a mod DLL into an open program. Only for offline games and your own programs."));
        if self.list.is_none() && !self.load.running() {
            self.load.start(ui.ctx(), programs);
        }
        if let Some(r) = self.load.poll() {
            self.list = Some(r.unwrap_or_default());
        }
        if let Some(Ok(Some(p))) = self.file.poll() {
            match check_dll(&p) {
                Ok(_) => {
                    self.dll = Some(p);
                    self.say.clear();
                }
                Err(e) => self.say.bad(t, &e),
            }
        }
        if let Some(r) = self.verdict.poll() {
            self.allowed = Some(settle(r));
        }
        if let Some(r) = self.work.poll() {
            match settle(r) {
                Ok(()) => self.say.ok(t.t("dllinjector.success")),
                Err(e) => self.say.bad(t, &e),
            }
        }
        self.say.show(ui);
        ui::notice(ui, P.warn, t.tx("Jogos com anti-cheat e processos do Windows são recusados. Uma DLL roda com os mesmos poderes do programa: use só arquivos em que você confia.", "Games with an anti-cheat and Windows processes are refused. A DLL runs with the same powers as the program: only use files you trust."));
        let busy = self.work.running();
        ui::card(ui, |ui| {
            ui.label(RichText::new(t.t("dllinjector.targetProcess")).font(theme::medium(13.0)));
            ui.horizontal(|ui| {
                ui.add(egui::TextEdit::singleline(&mut self.query).hint_text(t.tx("Filtrar", "Filter")).desired_width(240.0));
                if ui::button(ui, t.t("library.btn.refresh"), !self.load.running()).clicked() {
                    self.load.start(ui.ctx(), programs);
                }
            });
            let q = self.query.trim().to_lowercase();
            let mut new = None;
            egui::ScrollArea::vertical().id_salt("targets").max_height(200.0).auto_shrink([false, true]).show(ui, |ui| {
                let mut any = false;
                for p in self.list.iter().flatten().filter(|p| p.1.to_lowercase().contains(&q)) {
                    any = true;
                    if dh_core::ui::pick(ui, self.target.as_ref() == Some(p), format!("{}  ({})", p.1, p.0)).clicked() {
                        new = Some(p.clone());
                    }
                }
                if self.load.running() {
                    dh_core::ui::spinner(ui);
                } else if !any {
                    ui::help(ui, t.tx("Nenhum programa aberto com este nome. Abra o programa e atualize a lista.", "No open program with this name. Open the program and refresh the list."));
                }
            });
            if let Some(p) = new {
                self.allowed = None;
                self.target = Some(p.clone());
                self.verdict.start(ui.ctx(), move || check(p.0, &p.1).map(|_| ()));
            }
            if let Some(Err(e)) = &self.allowed {
                ui::notice(ui, P.bad, &e.text(t));
            }
        });
        ui::card(ui, |ui| {
            ui.label(RichText::new(t.t("dllinjector.dllPath")).font(theme::medium(13.0)));
            ui.horizontal(|ui| {
                if ui::button(ui, t.t("dllinjector.browse"), !self.file.running()).clicked() {
                    let title = t.t("dllinjector.selectDll").to_string();
                    self.file.start(ui.ctx(), move || rfd::FileDialog::new().set_title(title).add_filter(".dll", &["dll"]).pick_file());
                }
                ui.label(RichText::new(self.dll.as_ref().map_or("--".into(), |d| d.display().to_string())).font(theme::mono(12.0)));
            });
        });
        ui.horizontal(|ui| {
            if ui::primary(ui, t.t(if busy { "dllinjector.injecting" } else { "dllinjector.inject" }), !busy && self.dll.is_some() && matches!(self.allowed, Some(Ok(())))).clicked() {
                self.ask = true;
            }
            if busy {
                dh_core::ui::spinner(ui);
            }
        });
        let next = match (&self.target, &self.allowed, &self.dll) {
            (None, ..) => t.tx("Escolha o programa na lista.", "Choose the program from the list."),
            (_, None, _) => t.tx("Conferindo o programa...", "Checking the program..."),
            (_, Some(Ok(())), None) => t.tx("Agora escolha o arquivo da DLL.", "Now choose the DLL file."),
            _ => "",
        };
        if !next.is_empty() {
            ui::help(ui, next);
        }
        if let (true, Some((pid, name)), Some(dll)) = (self.ask, self.target.clone(), self.dll.clone()) {
            let text = fill(t.tx("{d}\n\nserá carregada em {p}. O programa pode travar, e isso só se desfaz fechando ele.", "{d}\n\nwill be loaded into {p}. The program may crash, and this is only undone by closing it."), &[("d", &dll.display().to_string()), ("p", &name)]);
            if let Some(yes) = ui::confirm(ui.ctx(), t, "inject", t.tx("Carregar esta DLL?", "Load this DLL?"), &text, t.t("dllinjector.inject")) {
                self.ask = false;
                if yes {
                    self.say.clear();
                    self.work.start(ui.ctx(), move || inject(pid, &name, &dll));
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    // `inject` itself is never called here: see rust/PORTING.md
    #[test]
    fn protected_targets_are_refused() {
        for n in ["lsass.exe", "CSRSS", "svchost.exe", "EasyAntiCheat_EOS.exe", "EACLauncher.exe", "MyAntiCheat.exe", "anti-cheat", "ACE-Guard.exe", "vgc.exe", "", "a\\b", "x:y"] {
            assert!(refused(n).is_some(), "{n}");
        }
        assert!(refused("hl2.exe").is_none() && refused("Peace.exe").is_none());
        // our own process, by name and by id
        let me = std::env::current_exe().unwrap().file_name().unwrap().to_string_lossy().into_owned();
        assert!(check(std::process::id(), &me).is_err());
        assert!(check(std::process::id(), "other.exe").is_err()); // the id belongs to someone else now
    }
    #[test]
    fn only_real_dlls() {
        assert_eq!(check_dll(Path::new(r"C:\Windows\System32\version.dll")).unwrap(), 0x8664);
        assert!(check_dll(Path::new(r"C:\Windows\System32\where.exe")).is_err() && check_dll(Path::new("version.dll")).is_err());
    }
    #[test]
    fn kinds_and_answers() {
        assert!(!small(Some(X64), X64).unwrap() && small(Some(X86), X86).unwrap());
        assert!([(Some(X64), X86), (Some(X86), X64), (Some(0xAA64), X64), (None, X86)].iter().all(|x| small(x.0, x.1).is_err()));
        assert!(answer(r#"{"ok":true,"code":"injected","message":""}"#).is_ok());
        assert!(["", "nope", "[]", r#"{"ok":"yes"}"#, r#"{"ok":false,"code":"timeout","message":"x"}"#].iter().all(|a| answer(a).is_err()));
        // the shipped helper starts and refuses a program that is not the one asked for (nothing is opened for writing)
        if let Ok(h) = fsx::shipped(&["DarkHub.PacerInject.x86.exe"]) {
            let e = inject_x86(&h, std::process::id(), Path::new(r"C:\Windows\SysWOW64\version.dll")).unwrap_err();
            assert_eq!(format!("{e:?}"), format!("{:?}", answer(r#"{"ok":false,"code":"wrong_bitness"}"#).unwrap_err()));
        }
    }
    /// 32-bit: the same refusals, and a DLL that Windows itself has loads into a copy of a Windows program.
    #[test]
    #[ignore = "changes Windows: only in the test VM"]
    fn vm_x86_dll() {
        dh_core::sys::only_in_vm();
        let dir = std::env::temp_dir().join("dh-inject-x86");
        std::fs::create_dir_all(&dir).unwrap();
        let exe = dir.join("dh32x.exe");
        std::fs::copy(r"C:\Windows\SysWOW64\PING.EXE", &exe).unwrap();
        let dll = Path::new(r"C:\Windows\SysWOW64\winmm.dll");
        let mut c = std::process::Command::new(&exe).args(["-n", "60", "127.0.0.1"]).spawn().unwrap();
        std::thread::sleep(std::time::Duration::from_secs(2));
        inject(c.id(), "dh32x.exe", dll).map_err(|e| format!("{e:?}")).unwrap();
        // tasklist does not list the modules of a 32-bit program; 32-bit PowerShell does
        let mut p = dh_core::proc::hidden(r"C:\Windows\SysWOW64\WindowsPowerShell\v1.0\powershell.exe");
        p.args(["-NoProfile", "-Command", &format!("(Get-Process -Id {}).Modules.ModuleName", c.id())]);
        let modules = dh_core::proc::output(p, std::time::Duration::from_secs(30)).unwrap().to_lowercase();
        assert!(modules.contains("winmm.dll") && c.try_wait().unwrap().is_none(), "{modules}");
        assert!(inject(c.id(), "dh32x.exe", Path::new(r"C:\Windows\System32\winmm.dll")).is_err());
        std::fs::create_dir_all(dir.join("EasyAntiCheat")).unwrap();
        assert!(inject(c.id(), "dh32x.exe", dll).is_err());
        let _ = (c.kill(), c.wait());
        std::fs::remove_dir_all(&dir).unwrap();
        assert!(inject(c.id(), "dh32x.exe", dll).is_err());
    }
    #[test]
    #[ignore = "changes Windows: only in the test VM"]
    fn vm_harmless_dll() {
        dh_core::sys::only_in_vm();
        let exe = crate::testing::test_game("dhinject");
        let dll = Path::new(r"C:\dh\harmless.dll");
        let _ = std::fs::remove_file(r"C:\dh\injected.txt");
        let mut c = std::process::Command::new(&exe).arg("20").spawn().unwrap();
        std::thread::sleep(std::time::Duration::from_secs(2));
        assert!(programs().iter().any(|p| p.0 == c.id()));
        inject(c.id(), "dhinject.exe", dll).map_err(|e| format!("{e:?}")).unwrap();
        let said = std::fs::read_to_string(r"C:\dh\injected.txt").unwrap();
        assert!(said.starts_with(&c.id().to_string()) && said.ends_with("dhinject.exe"), "{said}");
        let modules = dh_core::proc::ps(&format!("(Get-Process -Id {}).Modules.ModuleName", c.id()), std::time::Duration::from_secs(30)).unwrap();
        assert!(modules.contains("harmless.dll") && c.try_wait().unwrap().is_none());
        // a DLL that cannot load, a program beside an anti-cheat, a closed program, and one of Windows
        let bad = Path::new(r"C:\dh\broken.dll");
        std::fs::write(bad, &std::fs::read(dll).unwrap()[..4096]).unwrap();
        println!("broken: {:?}", inject(c.id(), "dhinject.exe", bad).unwrap_err());
        let ac = exe.parent().unwrap().join("EasyAntiCheat");
        std::fs::create_dir_all(&ac).unwrap();
        println!("anti-cheat: {:?}", inject(c.id(), "dhinject.exe", dll).unwrap_err());
        std::fs::remove_dir_all(ac).unwrap();
        let (pid, _) = (c.id(), (c.kill().unwrap(), c.wait().unwrap()));
        println!("closed: {:?}", inject(pid, "dhinject.exe", dll).unwrap_err());
        drop(c);
        let mut w = std::process::Command::new(r"C:\Windows\System32\PING.EXE").args(["-n", "5", "127.0.0.1"]).spawn().unwrap();
        println!("windows: {:?}", inject(w.id(), "PING.EXE", dll).unwrap_err());
        let _ = w.wait();
        let small = exe.with_file_name("dh32.exe");
        std::fs::copy(r"C:\Windows\SysWOW64\PING.EXE", &small).unwrap();
        let mut w = std::process::Command::new(&small).args(["-n", "5", "127.0.0.1"]).spawn().unwrap();
        println!("32-bit program, 64-bit DLL: {:?}", inject(w.id(), "dh32.exe", dll).unwrap_err());
        let _ = w.wait();
    }
}
