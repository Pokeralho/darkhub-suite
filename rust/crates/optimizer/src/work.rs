//! What the Optimizer page can ask for, and the queue that does it: one task after the other on a thread of its own, each with
//! its own result, while the page goes on.
use crate::apps::{Left, Program};
use crate::catalog::catalog;
use crate::engine::{Engine, Outcome, TEMPORARY};
use crate::state::All;
use crate::{about, apps, defender, dns, maint, oldtcp, win, wintools};
use dh_core::i18n::I18n;
use dh_core::proc;
use eframe::egui::{Context, ViewportId};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Arc;
use std::sync::atomic::{AtomicU8, AtomicU64, Ordering::Relaxed};
use std::sync::mpsc::{Receiver, Sender, channel};
use windows::Win32::System::Threading::PROCESS_CREATION_FLAGS;

#[derive(Clone, Debug, PartialEq)]
pub enum Act {
    /// Applies an item, or runs it when it has no state.
    Item(String),
    Undo(String),
    /// Values of a standard Windows, for what was on before DarkHub.
    Reset(String),
    /// Only reads its state again.
    Check(String),
    RestorePoint,
    Explorer,
    Dns(String, String),
    Defender(bool),
    /// Its services and rules as Windows ships them, or (false) as they were before that.
    DefenderImage(bool),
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
    /// A restore point was created.
    Point,
    /// Applied, but these settings were refused by Windows.
    Partly(Vec<(String, String)>),
    Left(Vec<Left>, bool),
}

pub const DEFENDER: &str = "group:defenderPolicy";
/// One choice among three, not three switches.
pub const PLANS: [&str; 3] = ["optimizer:powerPlanHighPerformance", "optimizer:powerPlanUltimate", "optimizer:powerPlanBalanced"];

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
            "optimizer:cleanShaderCache" => maint::clean_shaders().map(|c| Note::Freed(c.bytes)),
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
        Act::Check(_) => Ok(Note::Done),
        Act::OldTcp(true) => oldtcp::remove(e).map(|()| Note::Restart),
        Act::OldTcp(false) => oldtcp::put_back(e).map(|()| Note::Restart),
        Act::RestorePoint => maint::restore_point().map(|_| Note::Point),
        Act::Explorer => win::restart_explorer().map(done),
        Act::Dns(p, s) => dns::apply(e, &p, &s).map(|o| note(e, "", o)),
        Act::Defender(on) => defender::set(e, on).map(done),
        Act::DefenderImage(true) => defender::restore_image().map(|()| Note::Restart),
        Act::DefenderImage(false) => defender::undo().map(|()| Note::Restart),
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
                _ if out == "restart" => Note::Restart,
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

/// What it takes for everything that was done to show, the heaviest last.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub enum Need {
    Nothing,
    /// Explorer, started again.
    Explorer,
    /// Signing out and in.
    SignIn,
    Restart,
}

fn need(e: &Engine, act: &Act, r: &Result<Note, String>) -> Need {
    match (act, r) {
        (_, Ok(Note::Restart | Note::Left(_, true))) => Need::Restart,
        (_, Ok(Note::Relogin)) => Need::SignIn,
        (Act::Item(id) | Act::Undo(id) | Act::Reset(id), Ok(n)) => match e.cat.get(id) {
            Some(i) if i.reboot && matches!(n, Note::Partly(_)) => Need::Restart,
            _ if e.wants_explorer(id) => Need::Explorer,
            _ => Need::Nothing,
        },
        _ => Need::Nothing,
    }
}

/// How things are after a task.
#[derive(Default)]
pub struct Fresh {
    /// Only of what the task may have changed.
    pub states: All,
    /// What DarkHub has to undo, newest first.
    pub applied: Option<Vec<String>>,
}

fn after(e: &Engine, act: &Act) -> Fresh {
    let applied = Some(changes(e));
    let Some(id) = act.item() else { return Fresh { applied, ..Default::default() } };
    let mut ids = vec![id];
    ids.extend(e.cat.get(id).into_iter().flat_map(|i| &i.conflicts).map(String::as_str));
    if id == "optimizer:powerPlanRestore" {
        ids.extend(PLANS);
    }
    let facts = e.sys.facts();
    Fresh { states: e.status_for(&e.near(&ids, &facts), &facts, false), applied }
}

/// What can be undone here; Ultra Low Latency gives its own back by itself.
pub fn changes(e: &Engine) -> Vec<String> {
    e.applied().into_iter().filter(|o| !o.starts_with(TEMPORARY)).collect()
}

/// What became of a task, by its number.
pub enum News {
    Started(u64),
    /// Stopped before its turn: nothing was done.
    Skipped(u64),
    Done(u64, Result<Note, String>, Fresh),
}

#[derive(Default)]
struct Counts {
    /// Tasks up to this number that have not begun are left out.
    stop: AtomicU64,
    left: AtomicU64,
    total: AtomicU64,
    need: AtomicU8,
}

/// It goes on while another page is on screen, and closing DarkHub in the middle asks first.
pub struct Queue {
    tx: Sender<(u64, Act)>,
    rx: Receiver<News>,
    count: Arc<Counts>,
    last: u64,
}

/// What a task needs to tell how it went.
#[derive(Clone)]
struct Desk {
    source: fn() -> &'static Engine,
    count: Arc<Counts>,
    news: Sender<News>,
    ctx: Context,
}

impl Desk {
    fn one(&self, n: u64, act: Act) {
        let c = &self.count;
        if n <= c.stop.load(Relaxed) {
            let _ = self.news.send(News::Skipped(n));
        } else {
            let _busy = proc::Busy::new("os ajustes do Windows", "the Windows tweaks");
            let _ = self.news.send(News::Started(n));
            self.ctx.request_repaint_of(ViewportId::ROOT);
            // a mistake in one task does not take the others with it
            let (r, fresh) = catch_unwind(AssertUnwindSafe(|| {
                let e = (self.source)();
                let r = run(e, act.clone());
                c.need.fetch_max(need(e, &act, &r) as u8, Relaxed);
                if act == Act::Explorer && r.is_ok() {
                    let _ = c.need.compare_exchange(Need::Explorer as u8, Need::Nothing as u8, Relaxed, Relaxed);
                }
                (r, after(e, &act))
            })).unwrap_or_else(|_| (Err("DarkHub failed".into()), Fresh::default()));
            let _ = self.news.send(News::Done(n, r, fresh));
        }
        c.left.fetch_sub(1, Relaxed);
        self.ctx.request_repaint_of(ViewportId::ROOT);
    }
}

impl Queue {
    pub fn new(ctx: &Context, source: fn() -> &'static Engine) -> Self {
        let (tx, tasks) = channel::<(u64, Act)>();
        let (news, rx) = channel();
        let desk = Desk { source, count: Arc::default(), news, ctx: ctx.clone() };
        let count = desk.count.clone();
        std::thread::spawn(move || {
            for (n, act) in tasks {
                if matches!(act, Act::Uninstall(_)) {
                    // open for as long as the person takes, and it touches none of the settings: the others do not wait for it
                    let desk = desk.clone();
                    std::thread::spawn(move || desk.one(n, act));
                } else {
                    desk.one(n, act);
                }
            }
        });
        Self { tx, rx, count, last: 0 }
    }

    /// Gives its number.
    pub fn push(&mut self, act: Act) -> u64 {
        self.last += 1;
        if self.count.left.fetch_add(1, Relaxed) == 0 {
            self.count.total.store(0, Relaxed);
        }
        self.count.total.fetch_add(1, Relaxed);
        let _ = self.tx.send((self.last, act));
        self.last
    }

    pub fn poll(&self) -> Vec<News> {
        self.rx.try_iter().collect()
    }

    /// How many are done, of how many; None when there is nothing to do.
    pub fn progress(&self) -> Option<(u64, u64)> {
        let (left, total) = (self.count.left.load(Relaxed), self.count.total.load(Relaxed));
        (left > 0).then(|| (total.saturating_sub(left), total))
    }

    /// The one that runs now ends; the others do not begin.
    pub fn stop(&self) {
        self.count.stop.store(self.last, Relaxed);
    }

    /// Nothing more begins, and it waits for the one that is running, for as long as a page has when DarkHub closes.
    pub fn end(self) {
        self.stop();
        apps::GIVE_UP.store(true, Relaxed); // an uninstaller goes on without DarkHub
        for _ in 0..170 {
            if self.count.left.load(Relaxed) == 0 {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
    }

    pub fn need(&self) -> Need {
        match self.count.need.load(Relaxed) {
            0 => Need::Nothing,
            1 => Need::Explorer,
            2 => Need::SignIn,
            _ => Need::Restart,
        }
    }
}

/// Who set something, in words: a tweak or one of the tools.
pub fn owner_name(id: &str, t: &I18n) -> String {
    if let Some(a) = about::of(id) {
        a.name(t).into()
    } else if let Some(i) = catalog().get(id).filter(|i| !i.group) {
        i.title(t)
    } else if let Some(exe) = id.strip_prefix("gpu:") {
        format!("{} {}", t.tx("Placa de vídeo de", "Graphics card of"), exe.rsplit('\\').next().unwrap_or(exe))
    } else if id.starts_with(TEMPORARY) {
        "Ultra Low Latency".into()
    } else {
        match id {
            dns::OWNER => t.tx("Servidores DNS", "DNS servers").into(),
            DEFENDER => t.tx("Proteção em tempo real do Defender", "Defender real-time protection").into(),
            "fps:windowed" => t.tx("Jogos em janela mais rápidos", "Faster windowed games").into(),
            "fps:gamemode" => t.tx("Modo de Jogo do Windows", "Windows Game Mode").into(),
            wintools::AUTOLOGON => t.t("wintools.action.autologon").into(),
            "group:hags" | "group:hags-off" => t.t("optimizer.audit.hags.statusLabel").trim_end_matches(':').into(),
            _ => id.into(),
        }
    }
}

impl Act {
    /// The tweak it is about.
    pub fn item(&self) -> Option<&str> {
        match self {
            Act::Item(id) | Act::Undo(id) | Act::Reset(id) | Act::Check(id) => Some(id),
            _ => None,
        }
    }
    pub fn name(&self, t: &I18n) -> String {
        match self {
            Act::Item(id) => match id.as_str() {
                "group:hags" => t.t("optimizer.hags.enableBtn").into(),
                "group:hags-off" => t.t("optimizer.hags.disableBtn").into(),
                _ => owner_name(id, t),
            },
            Act::Undo(id) => format!("{}: {}", t.tx("Desfazer", "Undo"), owner_name(id, t)),
            Act::Reset(id) => format!("{}: {}", t.tx("Padrão do Windows", "Windows default"), owner_name(id, t)),
            Act::Check(id) => owner_name(id, t),
            Act::RestorePoint => t.t("optimizer.audit.restorePointBtn").into(),
            Act::Explorer => t.tx("Reiniciar o Explorador", "Restart Explorer").into(),
            Act::Dns(p, s) => format!("DNS {p} / {s}"),
            Act::Defender(on) => format!("{}: {}", t.t("optimizer.audit.defender.rtTitle"), if *on { t.t("wintools.enable") } else { t.t("wintools.disable") }),
            Act::DefenderImage(true) => t.tx("Restaurar o Microsoft Defender", "Restore Microsoft Defender").into(),
            Act::DefenderImage(false) => format!("{}: Microsoft Defender", t.tx("Desfazer", "Undo")),
            Act::RemoveApps(ids) => format!("{} ({})", t.tx("Remover aplicativos", "Remove apps"), ids.len()),
            Act::Feature(id, on) => format!("{}: {}", t.t(&format!("wintools.feature.{id}")), if *on { t.t("wintools.enable") } else { t.t("wintools.disable") }),
            Act::Tool(id) => t.t(&format!("wintools.action.{id}")).into(),
            Act::Uninstall(p) => format!("{} {}", t.t("optimizer.audit.prog.confirmBtn"), p.name),
            Act::Leftovers(_) => t.tx("Apagar o que o programa deixou", "Delete what the program left").into(),
            Act::Priority(_, name, to) => format!("{name}: {}", apps::PRIORITIES.iter().find(|p| p.1 == *to).map_or("", |p| t.tx(p.0[0], p.0[1]))),
            Act::OldTcp(true) => t.tx("Remover valores TCP antigos do DarkHub", "Remove old DarkHub TCP values").into(),
            Act::OldTcp(false) => t.tx("Devolver valores TCP antigos", "Put back old TCP values").into(),
            Act::Gpu(exe, _) | Act::GpuClear(exe) => owner_name(&format!("gpu:{exe}"), t),
        }
    }
}

/// `why` as a sentence of its own.
pub fn reason(t: &I18n, e: &str) -> String {
    let s = why(t, e);
    let mut c = s.chars();
    c.next().map_or(String::new(), |first| first.to_uppercase().chain(c).collect())
}

/// Reasons the engine gives, in the user's words; anything else is Windows speaking.
pub fn why(t: &I18n, e: &str) -> String {
    match e {
        "administrator" => t.tx("o Windows não deu ao DarkHub os direitos de administrador", "Windows did not give DarkHub the rights of an administrator"),
        "DarkHub failed" => t.tx("o DarkHub falhou nesta parte; confira o estado e tente de novo", "DarkHub failed at this part; check the state and try again"),
        "not on this PC" => t.tx("não se aplica a este PC", "does not apply to this PC"),
        "nothing recorded" => t.tx("não há nada guardado para desfazer", "there is nothing recorded to undo"),
        "in use by another item" => t.tx("outro ajuste aplicado usa a mesma configuração; desfaça-o primeiro", "another applied tweak uses the same setting; undo that one first"),
        "another DarkHub window is open" => t.tx("outra janela do DarkHub está aberta; feche-a primeiro", "another DarkHub window is open; close it first"),
        "the journal could not be read" => t.tx("o DarkHub não conseguiu ler o que guardou para desfazer, então não mexe em nada; feche e abra o DarkHub", "DarkHub could not read what it keeps for undoing, so it changes nothing; close and open DarkHub"),
        "tamper" => t.t("optimizer.audit.defender.tamperHelp"),
        "critical" => t.t("optimizer.audit.proc.critical"),
        "audiodg.exe is not running" => t.tx("o Windows só liga este processo enquanto há som tocando", "Windows only runs this process while sound is playing"),
        "the shader cache is in use" => t.tx("um jogo ou programa está usando o cache; feche os jogos e tente de novo", "a game or program is using the cache; close the games and try again"),
        "no network adapter in use" => t.tx("nenhuma placa de rede em uso", "no network adapter in use"),
        "the server does not answer" => t.tx("este servidor não respondeu daqui, então nada mudou. Ele pode ter fechado, ou o seu provedor só aceita o próprio DNS", "this server did not answer from here, so nothing changed. It may have closed, or your provider only accepts its own DNS"),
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
        "Explorer is not running" => t.tx("o Explorador do Windows não está aberto", "Windows Explorer is not open"),
        "Explorer did not come back" => t.tx("o Explorador não voltou sozinho. Aperte Ctrl + Shift + Esc, escolha Executar nova tarefa e digite explorer", "Explorer did not come back by itself. Press Ctrl + Shift + Esc, choose Run new task and type explorer"),
        _ if e.starts_with("timeout") => return format!("{} {}", t.tx("o Windows demorou demais para responder; tente de novo.", "Windows took too long to answer; try again."), e[7..].trim()).trim().into(),
        _ if e.starts_with("still installed") => t.tx("o programa continua instalado; o desinstalador foi cancelado ou não terminou", "the program is still installed; its uninstaller was cancelled or did not finish"),
        _ if e.starts_with("still there: ") => return format!("{} {}", t.tx("o Windows não removeu:", "Windows did not remove:"), &e[13..]),
        _ if e.contains("did not create the restore point") => t.tx("o Windows não criou o ponto de restauração; a Proteção do Sistema está desligada ou bloqueada. Ligue-a em Painel de Controle > Sistema > Proteção do Sistema", "Windows did not create the restore point; System Protection is off or blocked. Turn it on in Control Panel > System > System Protection"),
        _ if e.contains("winget not found") || e.contains("winget.exe is still missing") => t.tx("o winget não está neste Windows. Use \"Reparar o winget\" ou instale o Instalador de Aplicativo pela Microsoft Store", "winget is not on this Windows. Use \"Repair winget\" or install App Installer from the Microsoft Store"),
        _ if e.contains("no other browser") => t.tx("o Edge é o único navegador deste PC. Instale outro antes de removê-lo", "Edge is the only browser on this PC. Install another one before removing it"),
        _ if e.to_lowercase().contains("0x800f0975") => t.tx("o Windows está usando esse espaço para uma atualização. Conclua as atualizações, reinicie e tente de novo.", "Windows is using that space for an update. Finish the updates, restart and try again."),
        // Windows' own driver (UCPD) guards the widgets and the default apps, also from an administrator
        _ if e.contains("(win32 5)") => return format!("{} {e}", t.tx("o Windows protege esta configuração e não deixa programas mudarem; este valor ficou como estava.", "Windows protects this setting and does not let programs change it; this value stayed as it was.")),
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

    /// One after the other, each with its result and the states that go with it; the ones after a stop do not begin.
    #[test]
    fn the_queue_goes_on_and_can_be_stopped() {
        static E: std::sync::OnceLock<Engine> = std::sync::OnceLock::new();
        let dir = Dir::new("queue");
        let f = Fake::new(26100);
        assert!(E.set(dir.engine(&f)).is_ok());
        let ctx = Context::default();
        let mut q = Queue::new(&ctx, || E.get().unwrap());
        assert!(q.progress().is_none() && q.need() == Need::Nothing);
        let wait = |q: &Queue| {
            let (mut l, t) = (vec![], std::time::Instant::now());
            while q.progress().is_some() {
                assert!(t.elapsed().as_secs() < 20);
                l.extend(q.poll());
                std::thread::sleep(std::time::Duration::from_millis(2));
            }
            l.extend(q.poll());
            l
        };
        let item = |id: &str| Act::Item(id.into());
        // files, taskbar (needs Explorer), then one that waits for a restart; the unknown one fails alone
        for a in [item("tweak:longPaths"), item("nothing"), item("tweak:taskbarEndTask")] {
            q.push(a);
        }
        let l = wait(&q);
        let ends: Vec<(u64, bool, Vec<String>)> = l.into_iter().filter_map(|n| match n { News::Done(n, r, s) => Some((n, r.is_ok(), { let mut k: Vec<_> = s.states.into_keys().collect(); k.sort(); k })), _ => None }).collect();
        assert_eq!(ends, [(1, true, vec!["tweak:longPaths".to_string()]), (2, false, vec![]), (3, true, ["optimizer:taskbarEndTask", "optimizer:taskbarTweaks", "tweak:taskbarEndTask"].map(String::from).to_vec())]);
        assert_eq!(q.need(), Need::Explorer);
        q.push(item("tweak:disableWpbt"));
        wait(&q);
        assert_eq!(q.need(), Need::Restart);
        // held in the first task while the stop arrives
        let hold = f.w.lock().unwrap();
        for a in [item("tweak:fasterMenus"), item("tweak:showFileExtensions"), item("tweak:hideMeetNow")] {
            q.push(a);
        }
        while !q.poll().iter().any(|n| matches!(n, News::Started(5))) {
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
        assert_eq!(q.progress(), Some((0, 3)));
        q.stop();
        drop(hold);
        let l = wait(&q);
        assert_eq!(l.iter().filter(|n| matches!(n, News::Skipped(6 | 7))).count(), 2);
        assert!(E.get().unwrap().holds("tweak:fasterMenus") && !E.get().unwrap().holds("tweak:showFileExtensions"));
        q.push(Act::Undo("tweak:longPaths".into()));
        assert!(wait(&q).iter().any(|n| matches!(n, News::Done(8, Ok(_), _))), "a stop is not for what comes later");
    }

    #[test]
    fn every_name_is_translated() {
        let dir = Dir::new("work-names");
        let e = dir.engine(&Fake::new(26100));
        for lang in [Lang::Pt, Lang::En] {
            let t = I18n::new(lang);
            let mut acts = vec![Act::Item("group:hags".into()), Act::Item("group:hags-off".into()), Act::Undo(DEFENDER.into()), Act::Undo("dns".into()), Act::RestorePoint, Act::Defender(true), Act::Priority(9, "x".into(), apps::PRIORITIES[4].1)];
            acts.extend(wintools::REPAIRS.iter().chain(&wintools::ADVANCED).map(|i| Act::Tool(i)));
            acts.extend(e.cat.features.iter().map(|f| Act::Feature(&f.0, true)));
            for a in acts {
                let n = a.name(&t);
                assert!(!n.contains("wintools.") && !n.contains("optimizer.") && !n.contains("group:"), "{n}");
            }
        }
    }
}
