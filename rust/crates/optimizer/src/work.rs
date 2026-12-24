//! What the Optimizer page can ask for. One batch at a time, on its own thread, each step with its own result.
use crate::apps::{Left, Program};
use crate::engine::{Engine, Outcome};
use crate::{apps, defender, dns, maint, oldtcp, win, wintools};
use dh_core::i18n::I18n;
use windows::Win32::System::Threading::PROCESS_CREATION_FLAGS;

#[derive(Clone, Debug, PartialEq)]
pub enum Act {
    /// Applies an item, or runs it when it has no state.
    Item(String),
    Undo(String),
    /// Values of a standard Windows, for what was on before DarkHub.
    Reset(String),
    RestorePoint,
    Explorer,
    Dns(String, String),
    Defender(bool),
    DefenderImage,
    RemoveApps(Vec<&'static str>),
    Feature(&'static str, bool),
    Tool(&'static str),
    Uninstall(Program),
    Leftovers(Vec<Left>),
    Priority(u32, String, PROCESS_CREATION_FLAGS),
    Gpu(String, u32),
    GpuClear(String),
    /// Removes what the first versions left in the global TCP key, or puts it back.
    OldTcp(bool),
}

#[derive(Clone, Debug, PartialEq)]
pub enum Note {
    Done,
    /// Something only shows after signing in again.
    Relogin,
    Restart,
    Freed(u64),
    /// Memory: programs trimmed and bytes that became free.
    Ram(usize, u64),
    Text(String),
    /// Applied, but these settings were refused by Windows.
    Partly(Vec<(String, String)>),
    Left(Vec<Left>, bool),
}

pub const DEFENDER: &str = "group:defenderPolicy";
const PLANS: [&str; 3] = ["optimizer:powerPlanHighPerformance", "optimizer:powerPlanUltimate", "optimizer:powerPlanBalanced"];

fn note(e: &Engine, id: &str, o: Outcome) -> Note {
    if !o.failed.is_empty() {
        Note::Partly(o.failed)
    } else if o.later && id == "tweak:ntpPool" {
        Note::Partly(vec![("W32Time".into(), "time service is off".into())])
    } else if e.cat.get(id).is_some_and(|i| i.reboot) {
        Note::Restart
    } else if o.later {
        Note::Relogin
    } else {
        Note::Done
    }
}

/// Going back to Windows' network settings also takes what the first versions left behind.
fn with_old_tcp(e: &Engine, id: &str, mut o: Outcome) -> Outcome {
    if id == oldtcp::ITEM && let Err(why) = oldtcp::remove(e) {
        o.failed.push(("TCP".into(), why));
    }
    o
}

pub fn run(e: &Engine, act: Act) -> Result<Note, String> {
    let done = |()| Note::Done;
    let restart = |r: bool| if r { Note::Restart } else { Note::Done };
    match act {
        Act::Item(id) => match id.as_str() {
            "optimizer:optimizeRAM" => {
                let r = maint::trim_ram(0, &[]);
                Ok(Note::Ram(r.done, r.after.saturating_sub(r.before)))
            }
            "optimizer:cleanTemp" => Ok(Note::Freed(maint::clean_temp().bytes)),
            "optimizer:flushDns" => maint::flush_dns().map(done),
            "optimizer:optimizeAudioLatency" => maint::audio().map(|_| Note::Done),
            "optimizer:deepCleanOneDrive" => maint::remove_onedrive().map(|_| Note::Done),
            "optimizer:powerPlanRestore" => {
                let id = PLANS.into_iter().find(|p| e.holds(p)).ok_or("nothing recorded")?;
                e.undo(id).map(|o| note(e, id, o))
            }
            _ => e.apply(&id).map(|o| note(e, &id, o)),
        },
        Act::Undo(id) if id == DEFENDER => defender::set(e, true).map(done),
        Act::Undo(id) => e.undo(&id).map(|o| note(e, &id, with_old_tcp(e, &id, o))),
        Act::Reset(id) => e.reset(&id).map(|o| note(e, &id, with_old_tcp(e, &id, o))),
        Act::OldTcp(true) => oldtcp::remove(e).map(|()| Note::Restart),
        Act::OldTcp(false) => oldtcp::put_back(e).map(|()| Note::Restart),
        Act::RestorePoint => maint::restore_point().map(|n| Note::Text(format!("#{n}"))),
        Act::Explorer => win::restart_explorer().map(done),
        Act::Dns(p, s) => dns::apply(e, &p, &s).map(|o| note(e, "", o)),
        Act::Defender(on) => defender::set(e, on).map(done),
        Act::DefenderImage => defender::restore_image().map(|()| Note::Restart),
        Act::RemoveApps(ids) => {
            let left = apps::remove_apps(&ids)?;
            if left.is_empty() {
                Ok(Note::Done)
            } else {
                let name = |id: &str| e.cat.bloatware.iter().find(|b| b.0 == id).map_or(id.to_string(), |b| b.1.clone());
                Err(format!("still there: {}", left.iter().map(|l| name(l)).collect::<Vec<_>>().join(", ")))
            }
        }
        Act::Feature(id, on) => wintools::set_feature(id, on).map(restart),
        Act::Tool(id) => {
            let out = wintools::run(e, id)?;
            Ok(match out.parse::<u64>() {
                Ok(b) if id == "cleanupComponentStore" => Note::Freed(b),
                _ if out.is_empty() => Note::Done,
                _ => Note::Text(out),
            })
        }
        Act::Uninstall(p) => apps::uninstall(&p).map(|g| if g.left.is_empty() { restart(g.restart) } else { Note::Left(g.left, g.restart) }),
        Act::Leftovers(l) => {
            let (freed, failed) = apps::delete_leftovers(&l);
            if failed.is_empty() { Ok(Note::Freed(freed)) } else { Err(failed.join("; ")) }
        }
        Act::Priority(pid, name, to) => apps::set_priority(pid, &name, to).map(|_| Note::Done),
        Act::Gpu(exe, p) => apps::set_gpu(e, &exe, p).map(done),
        Act::GpuClear(exe) => apps::clear_gpu(e, &exe).map(done),
    }
}

/// The recorded owner in words.
pub fn owner_name(e: &Engine, id: &str, t: &I18n) -> String {
    if let Some(i) = e.cat.get(id).filter(|i| !i.group) {
        i.title(t)
    } else if let Some(exe) = id.strip_prefix("gpu:") {
        format!("{}: {exe}", t.tx("Placa de vídeo do programa", "Graphics card of the program"))
    } else {
        match id {
            dns::OWNER => t.tx("Servidores DNS", "DNS servers").into(),
            DEFENDER => t.tx("Proteção em tempo real do Defender", "Defender real-time protection").into(),
            wintools::AUTOLOGON => t.t("wintools.action.autologon").into(),
            "group:hags" | "group:hags-off" => t.t("optimizer.audit.hags.statusLabel").trim_end_matches(':').into(),
            _ => id.into(),
        }
    }
}

impl Act {
    pub fn name(&self, e: &Engine, t: &I18n) -> String {
        match self {
            Act::Item(id) => match id.as_str() {
                "group:hags" => t.t("optimizer.hags.enableBtn").into(),
                "group:hags-off" => t.t("optimizer.hags.disableBtn").into(),
                _ => owner_name(e, id, t),
            },
            Act::Undo(id) => format!("{}: {}", t.tx("Desfazer", "Undo"), owner_name(e, id, t)),
            Act::Reset(id) => format!("{}: {}", t.tx("Padrão do Windows", "Windows default"), owner_name(e, id, t)),
            Act::RestorePoint => t.t("optimizer.audit.restorePointBtn").into(),
            Act::Explorer => t.tx("Reiniciar o Explorador", "Restart Explorer").into(),
            Act::Dns(p, s) => format!("DNS {p} / {s}"),
            Act::Defender(on) => format!("{}: {}", t.t("optimizer.audit.defender.rtTitle"), if *on { t.t("wintools.enable") } else { t.t("wintools.disable") }),
            Act::DefenderImage => t.tx("Restaurar o Microsoft Defender", "Restore Microsoft Defender").into(),
            Act::RemoveApps(ids) => format!("{} ({})", t.tx("Remover aplicativos", "Remove apps"), ids.len()),
            Act::Feature(id, on) => format!("{}: {}", t.t(&format!("wintools.feature.{id}")), if *on { t.t("wintools.enable") } else { t.t("wintools.disable") }),
            Act::Tool(id) => t.t(&format!("wintools.action.{id}")).into(),
            Act::Uninstall(p) => format!("{} {}", t.t("optimizer.audit.prog.confirmBtn"), p.name),
            Act::Leftovers(_) => t.tx("Apagar o que o programa deixou", "Delete what the program left").into(),
            Act::Priority(_, name, to) => format!("{name}: {}", apps::PRIORITIES.iter().find(|p| p.1 == *to).map_or("", |p| t.t(p.0))),
            Act::OldTcp(true) => t.tx("Remover valores TCP antigos do DarkHub", "Remove old DarkHub TCP values").into(),
            Act::OldTcp(false) => t.tx("Devolver valores TCP antigos", "Put back old TCP values").into(),
            Act::Gpu(exe, _) | Act::GpuClear(exe) => format!("{}: {exe}", t.tx("Placa de vídeo", "Graphics card")),
        }
    }
    pub fn admin(&self, e: &Engine) -> bool {
        match self {
            Act::Item(id) | Act::Reset(id) => e.cat.get(id).is_some_and(|i| i.admin),
            Act::Undo(id) => e.records(id).iter().any(|r| crate::engine::needs_admin(&r.0)),
            Act::Priority(..) | Act::Gpu(..) | Act::GpuClear(_) | Act::Uninstall(_) | Act::Leftovers(_) | Act::Explorer | Act::Tool("repairWinget") => false,
            _ => true,
        }
    }
}

/// Reasons the engine gives, in the user's words; anything else is Windows speaking.
pub fn why(t: &I18n, e: &str) -> String {
    match e {
        "administrator" => t.tx("precisa do DarkHub aberto como administrador", "needs DarkHub open as administrator"),
        "not on this PC" => t.tx("não se aplica a este PC", "does not apply to this PC"),
        "nothing recorded" => t.tx("não há nada guardado para desfazer", "there is nothing recorded to undo"),
        "in use by another item" => t.tx("outro ajuste aplicado usa a mesma configuração; desfaça-o primeiro", "another applied tweak uses the same setting; undo that one first"),
        "another DarkHub window is open" => t.tx("outra janela do DarkHub está aberta; feche-a primeiro", "another DarkHub window is open; close it first"),
        "tamper" => t.t("optimizer.audit.defender.tamperHelp"),
        "critical" => t.t("optimizer.audit.proc.critical"),
        "audiodg.exe is not running" => t.tx("o Windows só liga este processo enquanto há som tocando", "Windows only runs this process while sound is playing"),
        "no network adapter in use" => t.tx("nenhuma placa de rede em uso", "no network adapter in use"),
        "invalid server" => t.tx("endereço de servidor inválido", "invalid server address"),
        "not a program" => t.tx("escolha um arquivo .exe que exista", "choose an .exe file that exists"),
        "not installed on this PC" => t.tx("isto não existe neste PC, então não há o que mudar", "this is not on this PC, so there is nothing to change"),
        "Defender still says it is off" => t.tx("o Defender continua desligado; outro antivírus pode estar no comando. Confira na Segurança do Windows", "Defender is still off; another antivirus may be in charge. Check Windows Security"),
        "Defender kept the protection on" => t.tx("o Defender manteve a proteção ligada, e nada mudou", "Defender kept the protection on, and nothing changed"),
        "time service is off" => t.tx("o servidor foi trocado, mas o serviço Horário do Windows não respondeu; o relógio só acerta quando ele voltar", "the server was changed, but the Windows Time service did not answer; the clock is only set once it is back"),
        "the program is no longer listed by Windows" => t.tx("o Windows não lista mais este programa; ele já saiu", "Windows no longer lists this program; it is already gone"),
        "the uninstall command could not be understood" => t.tx("este programa gravou um comando de desinstalação inválido; tente por Configurações do Windows > Aplicativos", "this program recorded an invalid uninstall command; try Windows Settings > Apps"),
        "the uninstaller is still open" => t.tx("o desinstalador continua aberto; termine por ele e volte a esta lista", "the uninstaller is still open; finish there and come back to this list"),
        "no-game" => t.tx("escolha o jogo primeiro", "choose the game first"),
        _ if e.starts_with("timeout") => return format!("{} {}", t.tx("o Windows demorou demais para responder; tente de novo.", "Windows took too long to answer; try again."), e[7..].trim()).trim().into(),
        _ if e.starts_with("still installed") => t.tx("o programa continua instalado; o desinstalador foi cancelado ou não terminou", "the program is still installed; its uninstaller was cancelled or did not finish"),
        _ if e.starts_with("still there: ") => return format!("{} {}", t.tx("o Windows não removeu:", "Windows did not remove:"), &e[13..]),
        _ if e.contains("did not create the restore point") => t.tx("o Windows não criou o ponto de restauração; a Proteção do Sistema está desligada ou bloqueada. Ligue-a em Painel de Controle > Sistema > Proteção do Sistema", "Windows did not create the restore point; System Protection is off or blocked. Turn it on in Control Panel > System > System Protection"),
        _ if e.contains("winget not found") || e.contains("winget.exe is still missing") => t.tx("o winget não está neste Windows. Use \"Reparar o winget\" ou instale o Instalador de Aplicativo pela Microsoft Store", "winget is not on this Windows. Use \"Repair winget\" or install App Installer from the Microsoft Store"),
        _ if e.contains("no other browser") => t.tx("o Edge é o único navegador deste PC. Instale outro antes de removê-lo", "Edge is the only browser on this PC. Install another one before removing it"),
        _ if e.to_lowercase().contains("0x800f0975") => t.tx("o Windows está usando esse espaço para uma atualização. Conclua as atualizações, reinicie e tente de novo.", "Windows is using that space for an update. Finish the updates, restart and try again."),
        // an administrator refused by the registry: Windows' own driver (UCPD) guards the widgets and the default apps
        _ if e.contains("(win32 5)") && dh_core::sys::elevated() => return format!("{} {e}", t.tx("o Windows protege esta configuração e não deixa programas mudarem; este valor ficou como estava.", "Windows protects this setting and does not let programs change it; this value stayed as it was.")),
        _ => return e.into(),
    }.into()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::tests::{Dir, Fake};
    use dh_core::i18n::Lang;

    #[test]
    fn power_plan_restore_undoes_the_plan() {
        let dir = Dir::new("work");
        let f = Fake::new(26100);
        let e = dir.engine(&f);
        assert_eq!(run(&e, Act::Item("optimizer:powerPlanRestore".into())), Err("nothing recorded".into()));
        f.w.lock().unwrap().pieces.insert("power".into(), "381b4222-f694-41f0-9685-ff5bb260df2e".into());
        let before = f.w.lock().unwrap().clone();
        run(&e, Act::Item("optimizer:powerPlanHighPerformance".into())).unwrap();
        assert_ne!(*f.w.lock().unwrap(), before);
        run(&e, Act::Item("optimizer:powerPlanRestore".into())).unwrap();
        assert_eq!(*f.w.lock().unwrap(), before);
    }

    #[test]
    fn every_name_is_translated() {
        let dir = Dir::new("work-names");
        let e = dir.engine(&Fake::new(26100));
        for lang in [Lang::Pt, Lang::En] {
            let t = I18n::new(lang);
            let mut acts = vec![Act::Item("group:hags".into()), Act::Item("group:hags-off".into()), Act::Undo(DEFENDER.into()), Act::Undo("dns".into()), Act::RestorePoint, Act::Defender(true), Act::Priority(9, "x".into(), apps::PRIORITIES[1].1)];
            acts.extend(wintools::REPAIRS.iter().chain(&wintools::ADVANCED).map(|i| Act::Tool(i)));
            acts.extend(e.cat.features.iter().map(|f| Act::Feature(&f.0, true)));
            for a in acts {
                let n = a.name(&e, &t);
                assert!(!n.contains("wintools.") && !n.contains("optimizer.") && !n.contains("group:"), "{n}");
            }
        }
    }
}
