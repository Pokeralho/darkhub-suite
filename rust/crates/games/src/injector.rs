//! Loads a DLL the user chose into a program the user chose, the documented way (LoadLibraryW on a remote thread), for mods.
//! Windows' own processes, anti-cheat and games that use one are refused. Nothing is hidden: the DLL shows up in the
//! program's module list like any other.
use crate::fsx::{self, Fail, Handle, Res, fail};
use crate::library::Game;
use crate::say::{fill, settle};
use crate::{art, covers, upscale};
use dh_core::i18n::I18n;
use dh_core::theme::P;
use dh_core::ui::{self, Ask, Job};
use dh_core::{Cx, activity, settings};
use eframe::egui::{self, Align, Color32, Layout, Rect, RichText, Sense, Ui, vec2};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::Duration;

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
    let path = fsx::process_path(pid).ok_or_else(|| fail("Sem acesso a este processo. Ele pode ter fechado ou ser protegido:", "No access to this process. It may have closed or be protected:").with(name))?;
    // the id may have been given to another program since the list was made
    if !path.file_name().is_some_and(|n| n.to_string_lossy().eq_ignore_ascii_case(name)) {
        return Err(fail("Este processo fechou. Escolha-o de novo na lista.", "This process closed. Choose it from the list again."));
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
        "identity_mismatch" | "exited" => return Err(fail("Este processo fechou. Escolha-o de novo na lista.", "This process closed. Choose it from the list again.")),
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

/// A program that could take a DLL.
#[derive(Clone, PartialEq, Debug, Default)]
struct Prog {
    pid: u32,
    name: String,
    file: PathBuf,
    /// Title of its window; empty: it shows none.
    title: String,
    /// The game it is, for its cover.
    game: Option<Game>,
}
/// A program and a DLL that went together.
#[derive(Serialize, Deserialize, Clone, PartialEq, Debug, Default)]
#[serde(default)]
struct Pair {
    program: String,
    dll: PathBuf,
}
/// The program, while it is open, and the DLL.
type Chosen = (Option<(u32, String)>, Option<PathBuf>);

#[derive(Default)]
pub struct Page {
    list: Option<Vec<Prog>>,
    load: Job<Vec<Prog>>,
    next: f64,
    /// The mouse is over the list.
    over: bool,
    query: String,
    /// The chosen program, which may be closed by now, and its id while it is open.
    name: String,
    pid: Option<u32>,
    dll: Option<PathBuf>,
    file: Ask<PathBuf>,
    judge: Job<(Chosen, Option<Fail>)>,
    judged: Option<(Chosen, Option<Fail>)>,
    work: Job<Res<()>>,
    /// What `work` is about: another program or DLL may be chosen meanwhile.
    sent: Pair,
    ask: bool,
    said: Option<(Color32, String)>,
    /// What went together before, the last one first.
    pairs: Option<Vec<Pair>>,
    read: Job<Vec<Pair>>,
}

/// The programs that are open and may be chosen: games first, then what has a window.
fn programs() -> Vec<Prog> {
    let win = PathBuf::from(std::env::var("windir").unwrap_or(r"C:\Windows".into()));
    let (titles, games) = (titles(), upscale::load());
    let mut v: Vec<_> = fsx::processes().into_iter().filter(|p| refused(&p.2).is_none() && p.0 != std::process::id()).filter_map(|p| {
        let file = fsx::process_path(p.0).filter(|f| !fsx::inside(f, &win))?;
        let title = titles.get(&p.0).cloned().unwrap_or_default();
        // the helpers of a game show no window
        let game = games.games.iter().find(|l| !title.is_empty() && fsx::inside(&file, &l.dir)).map(|l| l.game());
        Some(Prog { pid: p.0, name: p.2, file, title, game })
    }).collect();
    v.sort_by_key(|p| (p.title.is_empty(), p.game.is_none(), p.name.to_lowercase(), p.pid));
    v
}
/// Title of the window of each program that shows one.
fn titles() -> HashMap<u32, String> {
    use windows::Win32::Foundation::{HWND, LPARAM};
    use windows::Win32::UI::WindowsAndMessaging::*;
    unsafe extern "system" fn each(h: HWND, l: LPARAM) -> windows::core::BOOL {
        unsafe {
            let (mut text, mut pid) = ([0u16; 200], 0);
            let tool = GetWindowLongPtrW(h, GWL_EXSTYLE) as u32 & WS_EX_TOOLWINDOW.0 != 0;
            if IsWindowVisible(h).as_bool() && !tool && GetWindowTextW(h, &mut text) > 0 {
                GetWindowThreadProcessId(h, Some(&mut pid));
                // the one in front comes first
                (*(l.0 as *mut HashMap<u32, String>)).entry(pid).or_insert_with(|| upscale::legible(&fsx::wide(&text)));
            }
        }
        true.into()
    }
    let mut v = HashMap::new();
    let _ = unsafe { EnumWindows(Some(each), LPARAM(&raw mut v as isize)) };
    v
}
/// The new list in the order of the old one, what was opened since at the end: nothing moves under the mouse.
fn still(old: &[Prog], mut new: Vec<Prog>) -> Vec<Prog> {
    new.sort_by_key(|p| old.iter().position(|o| o.pid == p.pid).unwrap_or(usize::MAX));
    new
}
/// What is wrong with the choice so far. `inject` looks at all of it again.
fn judge((program, dll): &Chosen) -> Option<Fail> {
    match (program.as_ref().map(|(pid, name)| check(*pid, name)).transpose(), dll.as_deref().map(check_dll).transpose()) {
        (Err(e), _) | (_, Err(e)) => Some(e),
        (Ok(Some(p)), Ok(Some(kind))) => fsx::pe_machine(&p).map_err(Fail::from).and_then(|m| small(m, kind)).err(),
        _ => None,
    }
}
/// The person's own list stays out of the tests.
fn remember(pairs: &Vec<Pair>) {
    if !cfg!(test) {
        settings::save_later("injector", pairs);
    }
}
fn file_of(d: &Path) -> String {
    d.file_name().unwrap_or_default().to_string_lossy().into()
}
fn goes(t: &I18n, dll: &Path, program: &str) -> String {
    format!("{} {} {program}", file_of(dll), t.tx("em", "in"))
}

impl dh_core::Page for Page {
    fn show(&mut self, ui: &mut Ui, cx: &mut Cx) {
        let t = cx.t;
        self.arrived(ui, t);
        ui::head(ui, t, |_| {});
        ui::grid(ui, 280.0, 3, |ui, n| {
            let (icon, color, text) = [
                ("ShieldCheck", P.ok, t.tx("Recusa jogos com anti-cheat e processos do Windows.", "Refuses games with an anti-cheat and Windows processes.")),
                ("AlertTriangle", P.warn, t.tx("Só offline: em um jogo online, uma DLL pode banir a sua conta.", "Offline only: in an online game, a DLL can get your account banned.")),
                ("Unlock", P.warn, t.tx("A DLL pode tudo o que o programa pode. Use só arquivos em que você confia.", "The DLL can do all that the program can. Only use files you trust.")),
            ][n];
            ui.horizontal_top(|ui| {
                ui::icon(ui, icon, 18.0, color);
                ui.add(egui::Label::new(RichText::new(text).size(12.5).color(P.soft)).wrap());
            });
        });
        ui.add_space(6.0);
        // the height of the window, however far the page is scrolled
        let tall = (ui.clip_rect().height() - (ui.cursor().top() - ui.max_rect().top()) - 188.0).clamp(404.0, 580.0);
        ui::grid(ui, 400.0, 2, |ui, n| {
            ui::card(ui, |ui| {
                ui.set_min_height(tall);
                if n == 0 { self.choose_program(ui, t, tall - 84.0) } else { self.choose_dll(ui, t) }
            });
        });
        self.question(ui, t);
        self.dock(ui, t);
    }
}

impl Page {
    fn chosen(&self) -> Chosen {
        (self.pid.map(|p| (p, self.name.clone())), self.dll.clone())
    }
    fn arrived(&mut self, ui: &Ui, t: &I18n) {
        let (ctx, time) = (ui.ctx(), ui.input(|i| i.time));
        if let Some(r) = self.load.poll() {
            let new = r.unwrap_or_default();
            self.list = Some(match &self.list {
                Some(old) if self.over => still(old, new),
                _ => new,
            });
            self.find();
        }
        if time >= self.next && !self.load.running() {
            self.next = time + 3.0;
            self.load.start(ctx, programs);
        }
        ctx.request_repaint_after(Duration::from_secs(3));
        if self.pairs.is_none() && !self.read.running() {
            self.read.start(ctx, || settings::load("injector"));
        }
        if let Some(r) = self.read.poll() {
            self.pairs = Some(r.unwrap_or_default());
        }
        let dropped = ui.input(|i| i.raw.dropped_files.first().map(|f| f.path().to_path_buf()));
        if let Some(d) = self.file.poll().or(dropped) {
            (self.dll, self.said) = (Some(d), None);
        }
        if let Some(Ok(j)) = self.judge.poll() {
            self.judged = Some(j);
        }
        let now = self.chosen();
        if now != (None, None) && !self.judge.running() && self.judged.as_ref().is_none_or(|j| j.0 != now) {
            self.judge.start(ctx, move || {
                let bad = judge(&now);
                (now, bad)
            });
        }
        if let Some(r) = self.work.poll() {
            self.said = Some(match settle(r) {
                Ok(()) => {
                    let (new, done) = (self.sent.clone(), t.tx("DLL carregada", "DLL loaded"));
                    let text = goes(t, &new.dll, &new.program);
                    if !cfg!(test) {
                        activity::add("dll-injector", done, &text);
                    }
                    let v = self.pairs.get_or_insert_default();
                    v.retain(|p| *p != new);
                    v.insert(0, new);
                    v.truncate(8);
                    remember(v);
                    (P.ok, format!("{done}: {text}"))
                }
                Err(e) => (P.bad, e.text(t)),
            });
        }
    }
    /// The chosen program in the list, also after it was closed and opened again.
    fn find(&mut self) {
        let list = self.list.as_deref().unwrap_or_default();
        if !self.name.is_empty() && !list.iter().any(|p| Some(p.pid) == self.pid && p.name == self.name) {
            self.pid = list.iter().find(|p| p.name.eq_ignore_ascii_case(&self.name)).map(|p| p.pid);
        }
    }

    fn choose_program(&mut self, ui: &mut Ui, t: &I18n, tall: f32) {
        step(ui, 1, t.tx("Programa aberto", "Open program"));
        ui::search(ui, &mut self.query, t.tx("Procurar pelo nome ou pela janela", "Find by name or window"), ui.available_width());
        ui.add_space(2.0);
        let Some(list) = &self.list else {
            (0..6).for_each(|_| _ = ui::skeleton(ui, vec2(ui.available_width(), 44.0)));
            return;
        };
        let q = self.query.trim().to_lowercase();
        let (seen, rest): (Vec<_>, Vec<_>) = list.iter().filter(|p| p.name.to_lowercase().contains(&q) || p.title.to_lowercase().contains(&q)).partition(|p| !p.title.is_empty());
        let mut new = None;
        let mut line = |ui: &mut Ui, p: &Prog| {
            let on = self.pid == Some(p.pid);
            let id = p.pid.to_string();
            let (name, about) = if p.title.is_empty() { (&p.name, &id) } else { (&p.title, &p.name) };
            if ui::row(ui, p.pid, &format!("{name}. {about}"), on, 44.0, |ui| {
                let (r, _) = ui.allocate_exact_size(vec2(26.0, 38.0), Sense::hover());
                if let Some(g) = &p.game {
                    covers::paint(ui, r, g, 4.0);
                } else {
                    // the icon that the program has in its own file
                    match art::get(ui.ctx(), &Game { exe_path: p.file.display().to_string(), ..Default::default() }, art::Kind::Icon) {
                        art::Look::Pic(i) => egui::Image::new(&i.tex).paint_at(ui, Rect::from_center_size(r.center(), vec2(24.0, 24.0))),
                        art::Look::None => ui::icon_at(ui, "AppWindow", r.center(), 18.0, P.muted),
                        art::Look::Wait { .. } => {}
                    }
                }
                ui.add_space(4.0);
                ui::lines(ui, name, about);
            }).clicked() {
                new = Some(p.clone());
            }
        };
        let area = egui::ScrollArea::vertical().id_salt("targets").max_height(tall).auto_shrink([false, true]).show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 2.0;
            seen.iter().for_each(|p| line(ui, p));
            if seen.is_empty() && rest.is_empty() {
                ui::help(ui, t.tx("Nenhum programa aberto com este nome. Quando ele abrir, aparece aqui.", "No open program with this name. When it opens, it shows up here."));
            } else if !q.is_empty() {
                rest.iter().for_each(|p| line(ui, p));
            } else if !rest.is_empty() {
                ui::fold(RichText::new(format!("{} ({})", t.tx("Sem janela", "Without a window"), rest.len())).color(P.soft)).id_salt("no-window").show(ui, |ui| rest.iter().for_each(|p| line(ui, p)));
            }
        });
        self.over = ui.rect_contains_pointer(area.inner_rect);
        if let Some(p) = new {
            (self.name, self.pid, self.said) = (p.name, Some(p.pid), None);
        }
    }

    fn choose_dll(&mut self, ui: &mut Ui, t: &I18n) {
        step(ui, 2, t.tx("Arquivo da DLL", "DLL file"));
        let mut open = false;
        if let Some(d) = &self.dll {
            open = ui::row(ui, "dll", &format!("{}. {}", file_of(d), t.tx("Trocar", "Change")), true, 56.0, |ui| {
                ui::icon(ui, "FileCode", 22.0, P.violet);
                ui.add_space(6.0);
                ui::lines(ui, &file_of(d), &d.parent().unwrap_or(d).display().to_string());
            }).on_hover_text(t.tx("Clique para trocar", "Click to change")).clicked();
        } else {
            open |= ui::drop_zone(ui, "FileCode", t.tx("Escolher a DLL", "Choose the DLL"), t.tx("Solte aqui o arquivo .dll do mod, ou clique para escolher", "Drop the .dll file of the mod here, or click to choose")).clicked();
        }
        if open {
            let from = self.dll.as_ref().and_then(|d| d.parent().map(PathBuf::from));
            self.file.open(ui.ctx(), move |d| from.into_iter().fold(d, |d, f| d.set_directory(f)).add_filter(".dll", &["dll"]).pick_file());
        }
        let Some(pairs) = &mut self.pairs else { return };
        ui.add_space(8.0);
        ui::section(ui, t.tx("Usados antes", "Used before"));
        if pairs.is_empty() {
            ui::help(ui, t.tx("O programa e a DLL que você usar ficam aqui, para repetir com um clique.", "The program and the DLL that you use stay here, to do it again with one click."));
        }
        let (mut again, mut forget) = (None, None);
        for (n, p) in pairs.iter().enumerate() {
            let (dll, on) = (file_of(&p.dll), p.program == self.name && self.dll.as_ref() == Some(&p.dll));
            if ui::row(ui, n, &format!("{dll}. {}", p.program), on, 44.0, |ui| {
                ui::at_right(ui, |ui| if ui::icon_button(ui, "X", t.tx("Tirar da lista", "Remove from the list")).clicked() {
                    forget = Some(n);
                });
                ui::icon(ui, "History", 17.0, P.muted);
                ui.add_space(4.0);
                ui::lines(ui, &dll, &format!("{} {}", t.tx("em", "in"), p.program));
            }).clicked() {
                again = Some(p.clone());
            }
        }
        if let Some(n) = forget {
            pairs.remove(n);
            remember(pairs);
        } else if let Some(p) = again {
            (self.name, self.pid, self.dll, self.said) = (p.program, None, Some(p.dll), None);
            self.find();
        }
    }

    fn question(&mut self, ui: &Ui, t: &I18n) {
        let (true, (Some((pid, name)), Some(dll))) = (self.ask, self.chosen()) else {
            self.ask = false; // the program closed meanwhile
            return;
        };
        let text = fill(t.tx("{d}\n\nserá carregada em {p}. O programa pode travar, e isso só se desfaz fechando ele.", "{d}\n\nwill be loaded into {p}. The program may crash, and this is only undone by closing it."), &[("d", &dll.display().to_string()), ("p", &name)]);
        if let Some(yes) = ui::confirm(ui.ctx(), t, "inject", t.tx("Carregar esta DLL?", "Load this DLL?"), &text, t.t("dllinjector.inject")) {
            self.ask = false;
            if yes {
                (self.said, self.sent) = (None, Pair { program: name.clone(), dll: dll.clone() });
                self.work.start(ui.ctx(), move || inject(pid, &name, &dll));
            }
        }
    }

    /// What is missing, what is wrong or what goes where, and the button.
    fn dock(&mut self, ui: &mut Ui, t: &I18n) {
        let (now, busy) = (self.chosen(), self.work.running());
        let judged = self.judged.as_ref().filter(|j| j.0 == now).map(|j| &j.1);
        let ready = !busy && matches!(judged, Some(None)) && matches!(now, (Some(_), Some(_)));
        let (icon, color, text) = match (&self.said, judged, &self.name[..], self.pid, &self.dll) {
            _ if busy => ("Crosshair", P.violet, goes(t, &self.sent.dll, &self.sent.program)),
            (Some((c, s)), ..) => (if *c == P.ok { "CheckCircle2" } else { "AlertTriangle" }, *c, s.clone()),
            (_, Some(Some(e)), ..) => ("Ban", P.bad, e.text(t)),
            (.., "", _, None) => ("Crosshair", P.muted, t.tx("Escolha um programa aberto e a DLL.", "Choose an open program and the DLL.").into()),
            (.., "", _, Some(_)) => ("Crosshair", P.muted, t.tx("Agora escolha o programa na lista.", "Now choose the program from the list.").into()),
            (.., n, None, _) => ("Clock", P.warn, fill(t.tx("{p} está fechado. Abra-o, e ele é escolhido sozinho.", "{p} is closed. Open it, and it is chosen by itself."), &[("p", n)])),
            (.., None) => ("Crosshair", P.muted, t.tx("Agora escolha o arquivo da DLL.", "Now choose the DLL file.").into()),
            (.., n, _, Some(d)) => ("Crosshair", P.violet, goes(t, d, n)),
        };
        ui::dock(ui, "inject", |ui| {
            if busy { ui::spinner(ui) } else { ui::icon(ui, icon, 18.0, color) };
            ui.add_space(4.0);
            ui::at_right(ui, |ui| {
                if ui::go(ui, "Crosshair", t.t(if busy { "dllinjector.injecting" } else { "dllinjector.inject" }), ready).clicked() {
                    self.ask = true;
                }
                ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                    ui.add(egui::Label::new(RichText::new(&text).color(P.text)).truncate()).on_hover_text(&text);
                });
            });
        });
    }
}
/// The title of one of the steps.
fn step(ui: &mut Ui, n: usize, text: &str) {
    ui.horizontal(|ui| {
        crate::upscale_page::number(ui, n);
        ui::section(ui, text);
    });
    ui.add_space(4.0);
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
    fn the_list_stays_still_and_the_choice_is_found_again() {
        let p = |pid, name: &str| Prog { pid, name: name.into(), title: "w".into(), ..Default::default() };
        let old = [p(3, "b.exe"), p(1, "a.exe"), p(2, "c.exe")];
        assert_eq!(still(&old, vec![p(9, "0.exe"), p(1, "a.exe"), p(3, "b.exe")]).iter().map(|p| p.pid).collect::<Vec<_>>(), [3, 1, 9]);
        let mut page = Page { list: Some(old.into()), name: "a.exe".into(), pid: Some(1), ..Default::default() };
        page.find();
        assert_eq!(page.pid, Some(1));
        page.list = Some(vec![p(2, "c.exe")]);
        page.find();
        assert!(page.pid.is_none() && page.chosen() == (None, None));
        page.list = Some(vec![p(2, "c.exe"), p(7, "A.EXE")]);
        page.find();
        assert_eq!(page.pid, Some(7));
        // the choice is looked at as a whole
        let dll = Some(PathBuf::from(r"C:\Windows\System32\version.dll"));
        assert!(judge(&(None, dll.clone())).is_none() && judge(&(None, Some("x.dll".into()))).is_some());
        assert!(judge(&(Some((std::process::id(), "lsass.exe".into())), dll)).is_some());
    }
    #[test]
    fn the_page_says_what_is_missing() {
        use egui_kittest::kittest::Queryable;
        // none of these programs is running: nothing is read again in this test
        let game = Prog { pid: u32::MAX - 4, name: "game.exe".into(), title: "My game".into(), file: r"C:\nowhere\game.exe".into(), ..Default::default() };
        let helper = Prog { pid: u32::MAX - 8, name: "helper.exe".into(), file: r"C:\nowhere\helper.exe".into(), ..Default::default() };
        let pairs = vec![Pair { program: "game.exe".into(), dll: r"C:\nowhere\mod.dll".into() }];
        let mut h = crate::testing::harness(Page { list: Some(vec![game, helper]), next: f64::MAX, pairs: Some(pairs), ..Default::default() });
        h.run_steps(2);
        h.get_by_label("Escolha um programa aberto e a DLL.");
        h.get_by_label("Sem janela (1)");
        h.get_by_role_and_label(egui::Role::Button, "My game. game.exe").click();
        h.run_steps(2);
        assert_eq!(h.state().pid, Some(u32::MAX - 4));
        // what was used before brings both back, and both are looked at again
        h.state_mut().pid = None;
        h.state_mut().name.clear();
        h.get_by_label("mod.dll. game.exe").click();
        for _ in 0..300 {
            h.step();
            if h.state().judged.as_ref().is_some_and(|j| j.0 == h.state().chosen()) {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(h.state().judged.as_ref().unwrap().1.is_some() && h.state().dll.is_some());
        h.run_steps(2);
        h.get_by_label("Injetar DLL").click();
        h.run_steps(2);
        assert!(!h.state().ask && !h.state().work.running());
        h.get_by_label("Tirar da lista").click();
        h.run_steps(2);
        assert!(h.state().pairs.as_ref().unwrap().is_empty());
    }
    #[test]
    fn the_programs_answer_to_the_mouse() {
        use egui_kittest::kittest::Queryable;
        let p = Prog { pid: u32::MAX - 4, name: "game.exe".into(), title: "My game".into(), ..Default::default() };
        let mut h = crate::testing::harness(Page { list: Some(vec![p]), next: f64::MAX, pairs: Some(vec![]), ..Default::default() });
        h.run_steps(3);
        let r = h.get_by_role_and_label(egui::Role::Button, "My game. game.exe").rect();
        // what is painted under the whole line
        let ground = |h: &egui_kittest::Harness<'_, Page>| h.output().shapes.iter().map(|s| s.shape.clone()).filter(|s| matches!(s, egui::Shape::Rect(x) if x.rect == r)).collect::<Vec<_>>();
        let rest = ground(&h);
        h.hover_at(r.center());
        h.run_steps(3);
        assert_ne!(ground(&h), rest);
        h.remove_cursor();
        h.run_steps(30);
        assert_eq!(ground(&h), rest);
    }
    #[test]
    fn what_was_loaded_is_told_and_not_what_was_chosen_since() {
        use egui_kittest::kittest::Queryable;
        let sent = Pair { program: "one.exe".into(), dll: r"C:\nowhere\one.dll".into() };
        let mut h = crate::testing::harness(Page { list: Some(vec![]), next: f64::MAX, pairs: Some(vec![]), sent: sent.clone(), name: "two.exe".into(), dll: Some(r"C:\nowhere\two.dll".into()), ..Default::default() });
        let (go, wait) = std::sync::mpsc::channel::<()>();
        let ctx = h.ctx.clone();
        h.state_mut().work.start(&ctx, move || {
            let _ = wait.recv();
            Ok(())
        });
        h.run_steps(2);
        h.get_by_label("one.dll em one.exe");
        go.send(()).unwrap();
        while h.state().work.running() {
            h.step();
        }
        h.run_steps(2);
        h.get_by_label("DLL carregada: one.dll em one.exe");
        assert_eq!(h.state().pairs, Some(vec![sent]));
    }
    #[test]
    fn a_dll_let_go_on_the_page_is_taken() {
        use egui_kittest::kittest::Queryable;
        #[derive(Debug)]
        struct File;
        impl egui::DroppedFile for File {
            fn path(&self) -> &Path {
                Path::new(r"C:\nowhere\mod.dll")
            }
            fn bytes(&self) -> Result<Vec<u8>, String> {
                Err(String::new())
            }
        }
        let mut h = crate::testing::harness(Page { list: Some(vec![]), next: f64::MAX, pairs: Some(vec![]), ..Default::default() });
        h.run_steps(2);
        h.input_mut().dropped_files.push(std::sync::Arc::new(File));
        h.run_steps(2);
        h.get_by_label("mod.dll. Trocar");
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
        let mut c = std::process::Command::new(&exe).arg("120").spawn().unwrap();
        std::thread::sleep(std::time::Duration::from_secs(2));
        assert!(programs().iter().any(|p| p.pid == c.id()));
        inject(c.id(), "dhinject.exe", dll).map_err(|e| format!("{e:?}")).unwrap();
        let said = std::fs::read_to_string(r"C:\dh\injected.txt").unwrap();
        assert!(said.starts_with(&c.id().to_string()) && said.ends_with("dhinject.exe"), "{said}");
        let modules = dh_core::proc::ps(&format!("(Get-Process -Id {}).Modules.ModuleName", c.id()), std::time::Duration::from_secs(90)).unwrap();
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
