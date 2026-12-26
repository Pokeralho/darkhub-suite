//! Real time screen: the check of the files that arrive, the optimizer, the quarantine and what happened.
use crate::quarantine::{self, Item};
use crate::realtime::{Config, ENGINE, Event, Guard, Optimizer, Problem, Protection, Rule, defender, rule_name};
use crate::security::look::{self, Known};
use crate::{Msg, Task, clam};
use dh_core::i18n::I18n;
use dh_core::theme::P;
use dh_core::ui::{self, Ask, Job};
use dh_core::{Background, Cx, nav, sys};
use eframe::egui::{self, Color32, DragValue, Margin, RichText, TextEdit, Ui};
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering::Relaxed;

#[derive(Clone, Copy, PartialEq, Default, Debug)]
enum Tab {
    #[default]
    Protection,
    Optimizer,
    Quarantine,
    Activity,
}

#[derive(Default)]
struct Facts {
    defender: Option<bool>,
    clam: bool,
    database: Option<i64>,
    /// Known bad files in the lists that are on.
    hashes: usize,
    items: Vec<Item>,
}
fn facts() -> Facts {
    Facts { defender: defender(), clam: clam::installed(), database: clam::database(), hashes: ENGINE.look(), items: quarantine::all() }
}

/// Waiting for a yes.
enum Question {
    Clam,
    /// A rule that closes this program.
    Close(String),
    Delete(Item),
    /// `true`: to a folder that is chosen after the yes.
    Restore(Item, bool),
}

#[derive(Default)]
pub struct Page {
    tab: Tab,
    facts: Known<Facts>,
    read_at: f64,
    clam: Task<Result<(), String>>,
    installing: bool,
    /// Turning the protection on, which may download the lists.
    turning: Job<Result<(), String>>,
    ask: Option<Question>,
    files: Ask<Vec<PathBuf>>,
    folder: Ask<PathBuf>,
    /// Where to restore a file.
    place: Ask<(Item, PathBuf)>,
    file: Job<Result<Option<PathBuf>, String>>,
    rule: String,
    /// The options of the optimizer still being dragged or typed.
    draft: Option<Optimizer>,
    msg: Msg,
}

fn put(rules: &mut Vec<Rule>, name: String, action: &str) {
    match rules.iter_mut().find(|r| r.name.eq_ignore_ascii_case(&name)) {
        Some(r) => r.action = action.into(),
        None => rules.push(Rule { name, action: action.into() }),
    }
}

/// The icon, its color, the name and the rest of something that happened.
fn words(t: &I18n, e: &Event) -> (&'static str, Color32, String, String) {
    let v = |k: &str| e.vars.iter().find(|v| v.0 == k).map_or("", |v| v.1.as_str());
    let (icon, c, name) = match e.kind.as_str() {
        "trim" => return ("MemoryStick", P.sky, format!("{} {}", t.bytes(v("mb").parse::<f64>().unwrap_or(0.0) * 1048576.0), t.tx("de memória liberados", "of memory freed")), format!("{} {}, {} {}%", t.tx("De", "From"), if v("n") == "1" { t.tx("1 programa", "1 program").into() } else { format!("{} {}", v("n"), t.tx("programas", "programs")) }, t.tx("quando a memória livre estava em", "when the free memory was at"), v("pct"))),
        "lowered" => return ("TrendingDown", P.lime, format!("{} {}", v("name"), t.tx("perdeu prioridade", "got a lower priority")), t.tx("Continua aberto, sem disputar o processador com o jogo", "Still open, without competing with the game for the processor").into()),
        "closed" => return ("XCircle", P.peach, format!("{} {}", v("name"), t.tx("foi fechado", "was closed")), t.tx("Por uma regra", "By a rule").into()),
        "clamFail" => return ("AlertTriangle", P.warn, t.tx("O ClamAV não foi instalado", "ClamAV was not installed").into(), crate::explain(t, v("e"))),
        "clamStale" => return ("AlertTriangle", P.warn, t.tx("As assinaturas do ClamAV não foram atualizadas", "The signatures of ClamAV were not updated").into(), crate::explain(t, v("e"))),
        "quarantined" => ("Lock", P.ok, format!("{} {}", t.tx("Isolado:", "Isolated:"), v("d"))),
        "detected" => ("ShieldAlert", P.bad, format!("{} {}", t.tx("Ameaça ainda na pasta:", "Threat still in its folder:"), v("d"))),
        "scanTrusted" => ("Check", P.muted, t.tx("Você marcou como confiável", "You marked it as trusted").into()),
        "scanClean" => ("CheckCircle2", P.ok, t.tx("Nada encontrado pelas listas e pelo ClamAV", "Nothing found by the lists and by ClamAV").into()),
        "scanHashOnly" => ("CheckCircle2", P.teal, t.tx("Fora das listas de ameaças. O ClamAV não conferiu", "Not on the threat lists. ClamAV did not check it").into()),
        "scanUnread" => ("HelpCircle", P.warn, t.tx("Não conferido: o arquivo não pôde ser lido", "Not checked: the file could not be read").into()),
        "scanNoLists" => ("HelpCircle", P.warn, t.tx("Não conferido: faltam as listas ou o ClamAV", "Not checked: the lists or ClamAV are missing").into()),
        _ => ("Minus", P.warn, format!("{} {} MB", t.tx("Não conferido: maior que", "Not checked: larger than"), v("mb"))),
    };
    (icon, c, name, v("f").into())
}

/// The check of files as it really is: the word, the line and the color. `out`: a folder that cannot be watched.
fn guard_words(t: &I18n, g: Option<Guard>, p: &Protection, out: Option<&str>) -> (String, String, Color32) {
    let n = |c: &std::sync::atomic::AtomicU64| c.load(Relaxed);
    match g {
        None => (t.tx("Conferindo...", "Checking...").into(), String::new(), P.muted),
        Some(Guard::Off) => (t.tx("Proteção desligada", "Protection off").into(), t.tx("Nenhum arquivo novo é conferido. Ligar baixa listas de vírus conhecidos; nada seu é enviado.", "No new file is checked. Turning it on downloads lists of known viruses; nothing of yours is sent.").into(), P.muted),
        Some(Guard::Blind) => (t.tx("Ligada, mas sem listas", "On, but without lists").into(), t.tx("Não há com o que comparar os arquivos: assim ela não reconhece vírus.", "There is nothing to compare the files with: like this it recognises no virus.").into(), P.warn),
        Some(Guard::Nowhere) => (t.tx("Ligada, mas sem pastas", "On, but without folders").into(), t.tx("Escolha abaixo ao menos uma pasta para vigiar.", "Choose at least one folder to watch below.").into(), P.warn),
        Some(Guard::On) => {
            let (seen, bad) = (n(&ENGINE.count.scanned), n(&ENGINE.count.detections));
            if let Some(dir) = out {
                return (t.tx("Uma pasta ficou de fora", "One folder is left out").into(), format!("{} {dir}", t.tx("Não dá para vigiar", "Cannot watch")), P.warn);
            }
            let title = match p.folders.len() {
                1 => t.tx("Vigiando 1 pasta", "Watching 1 folder").into(),
                n => format!("{} {n} {}", t.tx("Vigiando", "Watching"), t.tx("pastas", "folders")),
            };
            let line = if seen == 0 { t.tx("Nenhum arquivo novo desde que o DarkHub abriu.", "No new files since DarkHub opened.").into() } else { format!("{} {}, {bad} {}", t.num(seen as f64, 0), t.tx("arquivos conferidos", "files checked"), t.tx("ameaças desde que o DarkHub abriu.", "threats since DarkHub opened.")) };
            (title, line, if bad > 0 { P.warn } else { P.ok })
        }
    }
}

/// A folder that cannot be watched now.
fn left_out() -> Option<String> {
    match &*ENGINE.problem.lock().ok()? {
        Some(Problem::Folder(dir, _)) => Some(dir.clone()),
        _ => None,
    }
}

const SUGGESTED: [&str; 6] = ["OneDrive.exe", "ms-teams.exe", "Spotify.exe", "EpicGamesLauncher.exe", "PhoneExperienceHost.exe", "Widgets.exe"];

impl Page {
    /// On may download the lists first.
    fn protect(&mut self, ctx: &egui::Context, on: bool) {
        self.msg = None;
        if on {
            self.turning.start(ctx, || ENGINE.turn_on());
        } else {
            ENGINE.set(|c| c.protection.enabled = false);
        }
    }

    /// The two switches, above every part.
    fn both(&mut self, ui: &mut Ui, t: &I18n, c: &Config) {
        let ctx = ui.ctx().clone();
        let turning = self.turning.running();
        ui::grid(ui, 330.0, 2, |ui, n| {
            if n == 0 {
                let (word, line, color) = guard_words(t, ENGINE.guard(), &c.protection, left_out().as_deref());
                let line = if turning { t.tx("Baixando as listas de vírus conhecidos...", "Downloading the lists of known viruses...") } else { &line };
                let icon = if color == P.ok { "ShieldCheck" } else { "Shield" };
                look::state(ui, color, look::sign(icon, if c.protection.enabled { color } else { P.teal }), &word, line, |ui| {
                    let mut on = c.protection.enabled;
                    if turning {
                        ui::spinner(ui);
                    } else if ui::switch(ui, &mut on, t.t("rt.prot.title")).changed() {
                        self.protect(&ctx, on);
                    }
                });
                return;
            }
            let (o, k) = (&c.optimizer, &ENGINE.count);
            let (freed, rules) = (k.freed.load(Relaxed), k.rules.load(Relaxed));
            let line = match () {
                () if !o.enabled => t.tx("Libera memória quando ela falta e segura programas de fundo.", "Frees memory when it runs short and holds back background programs.").into(),
                () if freed == 0 && rules == 0 => t.tx("Nada precisou de ajuste desde que o DarkHub abriu.", "Nothing needed adjusting since DarkHub opened.").into(),
                () => format!("{} {}, {rules} {}", t.bytes(freed as f64), t.tx("liberados", "freed"), t.tx("programas segurados desde que o DarkHub abriu.", "programs held back since DarkHub opened.")),
            };
            look::state(ui, if o.enabled { P.ok } else { P.muted }, look::sign("Zap", if o.enabled { P.ok } else { P.lime }), if o.enabled { t.tx("Otimizador ligado", "Optimizer on") } else { t.tx("Otimizador desligado", "Optimizer off") }, &line, |ui| {
                let mut on = o.enabled;
                if ui::switch(ui, &mut on, t.t("rt.opt.title")).changed() {
                    ENGINE.set(|c| c.optimizer.enabled = on);
                }
            });
        });
        ui::help(ui, t.tx("Os dois só trabalham com o DarkHub aberto, inclusive minimizado perto do relógio.", "Both only work while DarkHub is open, including minimized near the clock."));
        ui.add_space(4.0);
    }

    /// At most one, the worst.
    fn warning(&mut self, ui: &mut Ui, cx: &mut Cx, p: &Protection) {
        let t = cx.t;
        let problem = ENGINE.problem.lock().map(|p| p.clone()).unwrap_or_default().filter(|_| p.enabled);
        match problem {
            Some(Problem::File(path, why)) => {
                let name = Path::new(&path).file_name().unwrap_or_default().to_string_lossy().into_owned();
                if look::warn(ui, &format!("{name} {}", t.tx("é uma ameaça e não pôde ser isolado", "is a threat and could not be isolated")), &format!("{path}. {}", crate::explain(t, &why)), Some(("Lock", t.tx("Tentar isolar", "Try to isolate"), !self.file.running()))) {
                    self.isolate(ui.ctx(), path, "DarkHub".into(), String::new());
                }
            }
            _ if ENGINE.guard() == Some(Guard::Blind) => {
                if look::warn(ui, t.tx("A proteção está ligada, mas não reconhece nenhum vírus", "The protection is on, but recognises no virus"), t.tx("Baixe as listas públicas de arquivos perigosos. Nada do seu PC é enviado", "Download the public lists of dangerous files. Nothing from your PC is sent"), Some(("Download", t.tx("Ativar as listas de ameaças", "Turn on the threat lists"), !self.turning.running()))) {
                    self.protect(ui.ctx(), true);
                }
            }
            Some(Problem::Folder(dir, why)) => {
                if look::warn(ui, &format!("{} {dir}", t.tx("Não dá para vigiar", "Cannot watch")), &crate::explain(t, &why), Some(("X", t.tx("Tirar da lista", "Take off the list"), true))) {
                    ENGINE.set(|c| c.protection.folders.retain(|f| *f != dir));
                }
            }
            Some(Problem::Clam(why)) => {
                let free = !self.clam.running() && !ENGINE.setup.load(Relaxed);
                if look::warn(ui, t.tx("O ClamAV não conferiu os últimos arquivos", "ClamAV did not check the last files"), &crate::explain(t, &why), Some(("RefreshCw", t.t("rt.clam.update"), free))) {
                    self.setup_clam(ui.ctx(), t, false);
                }
            }
            None if self.tab == Tab::Protection && self.facts.get().is_some_and(|f| f.defender == Some(false)) => {
                let on = matches!(ENGINE.guard(), Some(Guard::On));
                if look::warn(ui, t.tx("O Microsoft Defender não está ativo", "Microsoft Defender is not active"), if on { t.tx("O DarkHub só confere as pastas vigiadas: isso não substitui um antivírus", "DarkHub only checks the watched folders: this does not replace an antivirus") } else { t.tx("Sem outro antivírus, nada confere os arquivos que chegam a este PC", "Without another antivirus, nothing checks the files that reach this PC") }, Some(("ArrowRight", t.tx("Ver o Defender", "See Defender"), true))) {
                    nav::go_to(cx, "optimizer", "defender");
                }
            }
            None => return,
        }
        ui.add_space(6.0);
    }

    fn protection(&mut self, ui: &mut Ui, cx: &mut Cx, p: &Protection) {
        let t = cx.t;
        ui.horizontal(|ui| {
            ui::section(ui, t.t("rt.prot.folders"));
            ui::tip(ui, &format!("{}\n\n{}", t.t("rt.prot.desc"), t.tx("As pastas dentro delas também contam.", "The folders inside them count too.")));
        });
        look::chips(ui, |ui| {
            for d in &p.folders {
                let short = Path::new(d).file_name().map_or_else(|| d.clone(), |n| n.to_string_lossy().into_owned());
                let (r, out) = ui.push_id(d, |ui| look::chip(ui, "Folder", &short, d, t.t("rt.remove"))).inner;
                if out {
                    ENGINE.set(|c| c.protection.folders.retain(|f| f != d));
                } else if r.clicked() {
                    sys::open_folder(Path::new(d));
                }
            }
            if ui::act(ui, "FolderPlus", t.t("rt.prot.addFolder"), p.folders.len() < 12 && !self.folder.running()).clicked() {
                self.folder.open(ui.ctx(), |d| d.pick_folder());
            }
        });
        ui.add_space(10.0);
        ui::section(ui, t.tx("Como confere", "How it checks"));
        let tint = ui::here(ui.ctx()).tint;
        let f = self.facts.get();
        let (hashes, have, db, defender) = f.map_or((None, None, None, None), |f| (Some(f.hashes), Some(f.clam), f.database, f.defender));
        let busy = self.clam.running() || ENGINE.setup.load(Relaxed);
        look::group(ui, |ui| {
            let line = match hashes {
                None => t.tx("Lendo...", "Reading...").into(),
                Some(0) => t.tx("Nenhuma lista em uso", "No list in use").into(),
                Some(n) => format!("{} {}", look::many(t, n), t.tx("arquivos perigosos conhecidos", "known dangerous files")),
            };
            look::line(ui, "List", if hashes.is_some_and(|n| n > 0) { tint } else { P.faint }, t.tx("Listas de ameaças", "Threat lists"), &line, |ui| {
                if ui::more(ui, t.tx("Escolher as listas", "Choose the lists")).clicked() {
                    nav::go_to(cx, "security", "files");
                }
            });
            let mut on = p.clamav;
            let line = match (have, db) {
                _ if self.clam.running() => self.clam.last(),
                (None, _) => t.tx("Lendo...", "Reading...").into(),
                (Some(false), _) => t.tx("Um antivírus livre, para conferir também o que as listas não conhecem. Não está instalado", "A free antivirus, to also check what the lists do not know. Not installed").into(),
                (_, None) => t.tx("Instalado, falta baixar as assinaturas", "Installed, its signatures are missing").into(),
                (_, Some(d)) => format!("{} {}", t.tx("Assinaturas baixadas", "Signatures downloaded"), look::ago(t, d)),
            };
            look::line(ui, "ShieldCheck", if p.clamav && db.is_some() { tint } else { P.faint }, "ClamAV", &line, |ui| {
                if self.clam.running() {
                    if ui::icon_button(ui, "X", t.tx("Cancelar", "Cancel")).clicked() {
                        self.clam.stop();
                    }
                    ui::spinner(ui);
                } else if have == Some(false) {
                    if ui::act(ui, "Download", t.t("rt.clam.install"), !busy).clicked() {
                        self.ask = Some(Question::Clam);
                    }
                } else if have.is_some() {
                    if db.is_some() && ui::switch(ui, &mut on, t.tx("Usar o ClamAV", "Use ClamAV")).changed() {
                        ENGINE.set(|c| c.protection.clamav = on);
                        self.facts.again();
                    }
                    ui.add_space(4.0);
                    if db.is_none() && ui::act(ui, "Download", t.tx("Baixar assinaturas", "Download signatures"), !busy).clicked() || db.is_some() && ui.add_enabled_ui(!busy, |ui| ui::icon_button(ui, "RefreshCw", t.t("rt.clam.update"))).inner.clicked() {
                        self.setup_clam(ui.ctx(), t, false);
                    }
                }
                ui::tip(ui, t.t("rt.clam.notInstalled"));
            });
            let mut auto = p.auto_quarantine;
            let line = if auto { t.tx("O arquivo sai da pasta na hora e pode ser restaurado", "The file leaves its folder at once and can be restored") } else { t.tx("Só avisa: o arquivo fica na pasta até você decidir", "Only warns: the file stays in its folder until you decide") };
            look::line(ui, "Lock", if auto { tint } else { P.faint }, t.tx("Isolar ameaças sozinho", "Isolate threats by itself"), line, |ui| {
                if ui::switch(ui, &mut auto, t.t("rt.prot.autoQuarantine")).changed() {
                    ENGINE.set(|c| c.protection.auto_quarantine = auto);
                }
            });
            let mut max = p.max_file_mb;
            look::line(ui, "File", tint, t.tx("Tamanho máximo", "Largest size"), t.tx("Um arquivo maior que isto não é conferido", "A file larger than this is not checked"), |ui| {
                let r = ui.add(DragValue::new(&mut max).range(10..=2048).suffix(" MB"));
                r.ctx.accesskit_node_builder(r.id, |n| n.set_label(t.tx("Tamanho máximo", "Largest size")));
                if max != p.max_file_mb {
                    ENGINE.set(|c| c.protection.max_file_mb = max);
                }
            });
        });
        if defender == Some(true) {
            ui.add_space(4.0);
            ui::help(ui, t.tx("O Microsoft Defender está ativo. O DarkHub confere junto com ele, não no lugar dele.", "Microsoft Defender is active. DarkHub checks along with it, not in its place."));
        }
    }

    fn setup_clam(&mut self, ctx: &egui::Context, t: &I18n, install: bool) {
        if ENGINE.setup.swap(true, Relaxed) {
            return;
        }
        self.msg = None;
        self.installing = install;
        let t = t.clone();
        self.clam.start(ctx, move |l| {
            let r = (|| {
                if install {
                    let o = clam::install(&l.stop, &mut |s| l.line(s))?;
                    if !o.good() {
                        return Err(crate::setup_page::result_text(&t, &o).0);
                    }
                }
                clam::update(&l.stop, |s| l.line(s))
            })();
            ENGINE.setup.store(false, Relaxed);
            r
        });
    }

    /// `hash`: of the file that was recognised, when it is known. Since then another one may have got its name.
    fn isolate(&mut self, ctx: &egui::Context, path: String, detection: String, hash: String) {
        self.file.start(ctx, move || {
            if !hash.is_empty() && dh_core::web::sha256_file(Path::new(&path)).map_err(|e| e.to_string())? != hash {
                return Err("other-file".into());
            }
            quarantine::add(Path::new(&path), "DarkHub", &detection)?;
            ENGINE.isolated(&path);
            if let Ok(mut p) = ENGINE.problem.lock() {
                p.take_if(|p| matches!(p, Problem::File(f, _) if *f == path));
            }
            Ok(None)
        });
    }

    /// Options of the optimizer that were still being typed count when the person goes somewhere else.
    fn keep(&mut self) {
        if let Some(n) = self.draft.take() {
            ENGINE.set(|c| c.options(n));
        }
    }

    fn optimizer(&mut self, ui: &mut Ui, cx: &Cx, o: &Optimizer) {
        let t = cx.t;
        let mut n = self.draft.take().unwrap_or_else(|| o.clone());
        let tint = ui::here(ui.ctx()).tint;
        let free = cx.sensors.snapshot().ram_pct().map(|p| 100.0 - f64::from(p));
        ui.horizontal(|ui| {
            ui::section(ui, t.tx("O que ele faz", "What it does"));
            ui::tip(ui, t.t("rt.opt.desc"));
        });
        look::group(ui, |ui| {
            let now = free.map_or(String::new(), |p| format!(". {} {}%", t.tx("Agora há", "Now there is"), t.num(p, 0)));
            let line = format!("{} {}% {}{now}", t.tx("Age com menos de", "Acts with less than"), n.memory_threshold_pct, t.tx("de memória livre", "of free memory"));
            look::line(ui, "MemoryStick", if n.memory { tint } else { P.faint }, t.tx("Liberar memória quando ela falta", "Free memory when it runs short"), &line, |ui| drop(ui::switch(ui, &mut n.memory, t.t("rt.opt.memory"))));
            if n.memory {
                let number = |ui: &mut Ui, name: &str, about: &str, v: &mut u32, range: std::ops::RangeInclusive<u32>, unit: &str| {
                    ui.horizontal(|ui| {
                        ui.set_height(30.0);
                        ui.add_space(16.0);
                        ui::at_right(ui, |ui| {
                            let r = ui.add(DragValue::new(v).range(range).suffix(unit));
                            r.ctx.accesskit_node_builder(r.id, |n| n.set_label(name));
                            ui::tip(ui, about);
                        });
                        ui.add_space(36.0);
                        ui.label(RichText::new(name).size(12.5).color(P.soft));
                    });
                };
                number(ui, t.tx("Memória livre abaixo de", "Free memory below"), t.tx("Só age quando falta memória de verdade: liberar sem precisar deixa os programas mais lentos.", "It only acts when memory is really short: freeing it without need makes programs slower."), &mut n.memory_threshold_pct, 5..=40, "%");
                number(ui, t.tx("Só programas acima de", "Only programs above"), t.tx("Programas menores não são tocados. O programa em primeiro plano também não.", "Smaller programs are not touched. Neither is the program in front."), &mut n.min_process_mb, 50..=2000, " MB");
                number(ui, t.tx("Esperar entre uma vez e outra", "Wait between one time and the next"), t.tx("Se liberar pouco, ele espera cada vez mais.", "If it frees little, it waits longer and longer."), &mut n.cooldown_min, 2..=120, " min");
                ui.add_space(4.0);
            }
            look::line(ui, "TrendingDown", if n.smart { tint } else { P.faint }, t.tx("Segurar os programas de fundo comuns", "Hold back the usual background programs"), t.tx("Atualizadores, OneDrive, Widgets e barra de jogos perdem prioridade", "Updaters, OneDrive, Widgets and game bar get a lower priority"), |ui| {
                ui::switch(ui, &mut n.smart, t.t("rt.opt.smart"));
                ui::tip(ui, t.t("rt.opt.smartHelp"));
            });
        });
        ui.add_space(10.0);
        ui.horizontal(|ui| {
            ui::section(ui, t.tx("Regras por programa", "Rules by program"));
            ui::tip(ui, t.t("rt.rules.desc"));
        });
        if !o.enabled && !n.rules.is_empty() {
            ui::help(ui, t.tx("Só valem com o otimizador ligado.", "They only count with the optimizer on."));
        }
        let (mut gone, mut add) = (None, false);
        let ok = rule_name(&self.rule);
        look::group(ui, |ui| {
            for (i, r) in n.rules.iter_mut().enumerate() {
                let close = r.action == "close";
                let line = if close { t.tx("Fechado sempre que abrir, sem salvar nada", "Closed whenever it opens, without saving") } else { t.tx("Fica aberto com prioridade baixa", "Stays open with a low priority") };
                let mut want = close;
                look::line(ui, if close { "XCircle" } else { "TrendingDown" }, if close { P.peach } else { tint }, &r.name, line, |ui| {
                    if ui::icon_button(ui, "X", &format!("{} {}", t.t("rt.remove"), r.name)).clicked() {
                        gone = Some(i);
                    }
                    ui::choice(ui, &mut want, true, t.t("rt.rules.close"));
                    ui::choice(ui, &mut want, false, t.tx("Segurar", "Hold back"));
                });
                if want && !close {
                    self.ask = Some(Question::Close(r.name.clone()));
                } else if !want {
                    r.action = "lower".into();
                }
            }
            ui.horizontal(|ui| {
                ui.set_height(48.0);
                ui.add_space(6.0);
                ui::at_right(ui, |ui| add = ui::act(ui, "Plus", t.t("rt.add"), ok.is_some() && n.rules.len() < 64).clicked());
                let r = ui.add(TextEdit::singleline(&mut self.rule).hint_text(t.tx("Nome do programa, como OneDrive.exe", "Name of the program, like OneDrive.exe")).desired_width(ui.available_width() - 8.0).margin(Margin::symmetric(12, 8)));
                r.ctx.accesskit_node_builder(r.id, |n| n.set_label(t.t("rt.rules.placeholder")));
                add |= r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            });
        });
        if let Some(name) = ok.clone().filter(|_| add && n.rules.len() < 64) {
            put(&mut n.rules, name, "lower");
            self.rule.clear();
        }
        if let Some(i) = gone {
            n.rules.remove(i);
        }
        if !self.rule.trim().is_empty() && ok.is_none() {
            ui::help(ui, t.tx("Este nome não pode ser usado: é parte do Windows, do DarkHub ou tem caracteres inválidos.", "This name cannot be used: it is part of Windows, of DarkHub, or has invalid characters."));
        }
        ui.horizontal_wrapped(|ui| {
            for s in SUGGESTED.into_iter().filter(|s| !o.rules.iter().any(|r| r.name.eq_ignore_ascii_case(s))) {
                if ui::small(ui, &format!("+ {}", s.trim_end_matches(".exe"))).clicked() && n.rules.len() < 64 {
                    put(&mut n.rules, s.into(), "lower");
                }
            }
        });
        // while a number is dragged or typed, wait until it is let go
        if serde_json::to_value(&n).ok() != serde_json::to_value(o).ok() {
            if ui.input(|i| i.pointer.any_down()) || ui.ctx().egui_wants_keyboard_input() {
                self.draft = Some(n);
            } else {
                ENGINE.set(|c| c.options(n));
            }
        }
    }

    fn quarantine(&mut self, ui: &mut Ui, t: &I18n, p: &Protection) {
        let Some(items) = self.facts.get().map(|f| &f.items) else {
            ui::waiting(ui, t, None, 3, 50.0);
            return;
        };
        let busy = self.file.running() || self.place.running();
        if items.is_empty() {
            ui::empty(ui, "Lock", t.tx("Nada isolado", "Nothing isolated"), t.tx("Uma ameaça encontrada sai da pasta dela e fica aqui embaralhada: nada consegue abri-la.", "A threat that is found leaves its folder and stays here scrambled: nothing can open it."), |_| {});
        } else {
            ui::help(ui, t.tx("Estes arquivos estão embaralhados: nada consegue abri-los.", "These files are scrambled: nothing can open them."));
            look::group(ui, |ui| for i in items {
                let away = i.needs_another_folder();
                ui.push_id(&i.id, |ui| look::line(ui, "Lock", P.peach, &i.detection, &format!("{} · {} · {} · {}", i.original_path, look::ago(t, i.at), t.bytes(i.size as f64), if i.engine == "hash" { t.tx("listas de ameaças", "threat lists") } else { &i.engine }), |ui| {
                    if ui.add_enabled_ui(!busy, |ui| ui::icon_button(ui, "Trash2", t.tx("Excluir de vez", "Delete for good"))).inner.clicked() {
                        self.ask = Some(Question::Delete(i.clone()));
                    }
                    if ui.add_enabled_ui(!busy, |ui| ui::icon_button(ui, "FolderOpen", t.tx("Restaurar em outra pasta...", "Restore to another folder..."))).inner.clicked() {
                        self.ask = Some(Question::Restore(i.clone(), true));
                    }
                    ui.add_space(4.0);
                    if ui::act(ui, "Undo2", if away { t.tx("Restaurar em...", "Restore to...") } else { t.t("rt.q.restore") }, !busy).clicked() {
                        self.ask = Some(Question::Restore(i.clone(), away));
                    }
                }));
            });
        }
        if p.allow_hashes.is_empty() {
            return;
        }
        ui.add_space(12.0);
        ui::section(ui, t.tx("Arquivos confiáveis", "Trusted files"));
        ui::help(ui, t.tx("Nunca são isolados. Remova um para que volte a ser conferido.", "They are never isolated. Remove one to have it checked again."));
        look::group(ui, |ui| for h in &p.allow_hashes {
            let path = p.trusted_names.get(h).map_or(h.as_str(), String::as_str);
            let name = Path::new(path).file_name().unwrap_or_default().to_string_lossy().into_owned();
            ui.push_id(h, |ui| look::line(ui, "File", P.muted, &name, &format!("{path} · SHA-256 {h}"), |ui| {
                if ui::icon_button(ui, "X", &format!("{} {name}", t.t("rt.remove"))).clicked() {
                    ENGINE.distrust(h);
                }
            }));
        });
    }

    fn activity(&mut self, ui: &mut Ui, t: &I18n) {
        let l: Vec<Event> = ENGINE.log.lock().map(|l| l.iter().cloned().collect()).unwrap_or_default();
        if l.is_empty() {
            ui::empty(ui, "History", t.tx("Nada aconteceu ainda", "Nothing happened yet"), t.tx("Ameaças, arquivos conferidos a seu pedido e o que o otimizador fizer aparecem aqui.", "Threats, files checked at your request and what the optimizer does show up here."), |_| {});
            return;
        }
        let free = !self.file.running();
        let mut out = None;
        look::timeline(ui, t, &l, |e| e.at, |e| words(t, e), |ui, e| {
            let v = |k: &str| e.vars.iter().find(|v| v.0 == k).map(|v| v.1.clone()).unwrap_or_default();
            if e.kind == "detected" {
                if ui::act(ui, "Lock", t.tx("Isolar", "Isolate"), free).clicked() {
                    out = Some((v("f"), v("d"), v("h")));
                }
                if ui::icon_button(ui, "FolderOpen", t.tx("Mostrar o arquivo", "Show the file")).clicked() {
                    sys::show_in_folder(Path::new(&v("f")));
                }
            }
        });
        if let Some((f, d, h)) = out {
            self.isolate(ui.ctx(), f, d, h);
        }
    }

    fn restore(&mut self, ctx: &egui::Context, i: Item, folder: Option<PathBuf>) {
        self.file.start(ctx, move || {
            // trusted first, or the watcher would isolate it again
            let new = ENGINE.trust(&i.sha256, &i.original_path);
            let r = quarantine::restore(&i, folder.as_deref()).map(Some);
            if r.is_err() && new {
                ENGINE.distrust(&i.sha256);
            }
            r
        });
    }

    fn question(&mut self, ctx: &egui::Context, t: &I18n) {
        let Some(q) = &self.ask else { return };
        let (title, text, button) = match q {
            Question::Clam => (t.t("rt.clam.install").into(), t.tx("O DarkHub baixa o ClamAV 1.5.4 (cerca de 120 MB) do GitHub oficial da Cisco Talos, confere o SHA-256, instala e baixa as assinaturas.", "DarkHub downloads ClamAV 1.5.4 (about 120 MB) from Cisco Talos' official GitHub, checks its SHA-256, installs it and downloads the signatures.").to_string(), t.tx("Instalar", "Install")),
            Question::Close(name) => (format!("{} {name}?", t.t("rt.rules.close")), t.tx("O DarkHub vai encerrar este programa sempre que ele estiver aberto, sem salvar nada. Trabalho não salvo se perde.", "DarkHub will end this program whenever it is open, without saving anything. Unsaved work is lost.").into(), t.t("rt.rules.close")),
            Question::Delete(i) => (t.tx("Excluir de vez?", "Delete for good?").into(), format!("{}\n\n{}", i.original_path, t.tx("O arquivo não vai para a Lixeira.", "The file does not go to the Recycle Bin.")), t.t("rt.q.delete")),
            Question::Restore(i, away) => {
                let place = match (away, i.needs_another_folder()) {
                    (_, true) => t.tx("Ele era de uma pasta do Windows, onde o DarkHub não escreve: escolha outra pasta.", "It was in a folder of Windows, where DarkHub does not write: choose another folder."),
                    (true, _) => t.tx("Você escolhe a pasta a seguir.", "You choose the folder next."),
                    _ => t.tx("Ele volta para a pasta de origem.", "It goes back to its folder."),
                };
                let text = format!("{}\n\n{} {}. {} {place}", i.original_path, t.tx("Foi reconhecido como", "It was recognised as"), i.detection, t.tx("Restaure só se tiver certeza de que é seguro: ele não será mais isolado.", "Restore it only if you are sure it is safe: it will not be isolated again."));
                (t.tx("Restaurar este arquivo?", "Restore this file?").into(), text, if *away { t.tx("Escolher pasta...", "Choose folder...") } else { t.t("rt.q.restore") })
            }
        };
        let Some(yes) = ui::confirm(ctx, t, "rt-ask", &title, &text, button) else { return };
        match self.ask.take().filter(|_| yes) {
            Some(Question::Clam) => self.setup_clam(ctx, t, true),
            Some(Question::Close(name)) => {
                self.draft = None;
                ENGINE.set(|c| put(&mut c.optimizer.rules, name, "close"));
            }
            Some(Question::Delete(i)) => self.file.start(ctx, move || quarantine::delete(&i).map(|()| None)),
            Some(Question::Restore(i, false)) => self.restore(ctx, i, None),
            Some(Question::Restore(i, true)) => self.place.open(ctx, |d| d.pick_folder().map(|p| (i, p))),
            None => {}
        }
    }

    /// What ended since the last frame.
    fn finish(&mut self, ctx: &egui::Context, t: &I18n) {
        let failed = |e: &str| Some((false, format!("{} {}", t.t("rt.failed"), crate::explain(t, e))));
        if let Some(r) = self.turning.poll() {
            self.facts.again();
            if let Err(e) = r.unwrap_or_else(|()| Err(String::new())) {
                self.msg = Some((false, format!("{} {}", t.tx("As listas não foram baixadas, e sem elas não há o que comparar.", "The lists were not downloaded, and without them there is nothing to compare with."), crate::explain(t, &e))));
            }
        }
        if let Some(r) = self.file.poll() {
            self.facts.again();
            self.msg = match r {
                Ok(Ok(Some(p))) => Some((true, format!("{} {}", t.t("rt.q.restored"), p.display()))),
                Ok(Ok(None)) => Some((true, t.tx("Pronto.", "Done.").into())),
                Ok(Err(e)) => failed(&e),
                Err(()) => Some((false, t.t("rt.failed").into())),
            };
        }
        if let Some(r) = self.clam.poll() {
            self.facts.again();
            self.msg = Some(match r {
                Ok(Ok(())) if self.installing => {
                    ENGINE.set(|c| c.protection.clamav = true);
                    (true, t.t("rt.clam.installed").into())
                }
                Ok(Ok(())) => {
                    if let Ok(mut p) = ENGINE.problem.lock() {
                        p.take_if(|p| matches!(p, Problem::Clam(_)));
                    }
                    (true, t.t("rt.clam.updated").into())
                }
                Ok(Err(e)) => (false, t.t(if self.installing { "rt.ev.clamFail" } else { "rt.ev.clamStale" }).replace("{e}", &crate::explain(t, &e))),
                Err(()) => {
                    ENGINE.setup.store(false, Relaxed);
                    (false, t.t("rt.failed").into())
                }
            });
        }
        if let Some(l) = self.files.poll() {
            ENGINE.check(l);
            self.msg = Some((true, t.tx("Conferindo. O resultado aparece aqui embaixo em alguns segundos.", "Checking. The result shows up below in some seconds.").into()));
            self.tab = Tab::Activity;
        }
        if let Some(d) = self.folder.poll().map(|d| d.display().to_string()) {
            ENGINE.set(|c| if !c.protection.folders.iter().any(|f| f.eq_ignore_ascii_case(&d)) { c.protection.folders.push(d) });
        }
        if let Some((i, p)) = self.place.poll() {
            self.restore(ctx, i, Some(p));
        }
    }
}

impl dh_core::Page for Page {
    fn start(&mut self, ctx: &egui::Context) {
        ENGINE.start(ctx);
    }

    /// Nothing is left with a lower priority.
    fn close(&mut self) -> Option<Box<dyn FnOnce() + Send>> {
        self.keep();
        Some(Box::new(|| ENGINE.give_back()))
    }

    fn hidden(&mut self, _: &mut Cx) {
        self.keep();
    }

    fn open_tab(&mut self, t: &str) {
        self.tab = match t {
            "optimizer" => Tab::Optimizer,
            "quarantine" => Tab::Quarantine,
            "activity" => Tab::Activity,
            _ => Tab::Protection,
        };
    }

    fn badge(&self, t: &I18n) -> Option<(String, Color32)> {
        Some(match ENGINE.guard()? {
            Guard::Blind => (t.tx("Sem listas", "No lists").into(), P.warn),
            Guard::Nowhere => (t.tx("Sem pastas", "No folders").into(), P.warn),
            Guard::On if left_out().is_some() => (t.tx("Uma pasta de fora", "One folder left out").into(), P.warn),
            Guard::On => (t.tx("Vigiando", "Watching").into(), P.ok),
            Guard::Off if ENGINE.config().optimizer.enabled => (t.tx("Otimizando", "Optimizing").into(), P.ok),
            Guard::Off => return None,
        })
    }

    fn background(&self, t: &I18n) -> Option<Background> {
        let c = ENGINE.config();
        let (word, _, _) = guard_words(t, ENGINE.guard(), &c.protection, left_out().as_deref());
        Some(match (c.protection.enabled, c.optimizer.enabled) {
            (false, false) => Background { on: false, line: t.tx("Confere os arquivos que chegam nas pastas vigiadas e libera memória quando falta", "Checks the files that arrive in the watched folders and frees memory when it runs short").into() },
            (true, true) => Background { on: true, line: format!("{word}, {}", t.tx("otimizador ligado", "optimizer on")) },
            (true, false) => Background { on: true, line: word },
            (false, true) => Background { on: true, line: t.tx("Só o otimizador: nenhum arquivo é conferido", "Only the optimizer: no file is checked").into() },
        })
    }

    fn set_background(&mut self, on: bool, ctx: &egui::Context) {
        if on {
            self.turning.start(ctx, || ENGINE.turn_all(true));
        } else {
            drop(ENGINE.turn_all(false)); // off never fails
        }
    }

    fn show(&mut self, ui: &mut Ui, cx: &mut Cx) {
        let t = cx.t;
        let (ctx, now) = (ui.ctx().clone(), ui.input(|i| i.time));
        if now - self.read_at > 5.0 {
            self.read_at = now;
            self.facts.again();
        }
        self.facts.keep(&ctx, |out| {
            out.send(facts());
        });
        self.finish(&ctx, t);
        self.question(&ctx, t);
        let c = ENGINE.config();
        ui::head(ui, t, |ui| {
            if ui::act(ui, "FileSearch", t.tx("Analisar arquivos...", "Check files..."), !self.files.running()).clicked() {
                self.files.open(&ctx, |d| d.pick_files());
            }
        });
        look::said(ui, t, &mut self.msg);
        self.both(ui, t, &c);
        self.warning(ui, cx, &c.protection);
        let n = self.facts.get().map_or(0, |f| f.items.len());
        let q = if n > 0 { format!("{} ({n})", t.t("rt.q.title")) } else { t.t("rt.q.title").into() };
        ui::tabs_with(ui, &mut self.tab, &[(Tab::Protection, "ShieldCheck", t.tx("Proteção", "Protection")), (Tab::Optimizer, "Zap", t.tx("Otimizador", "Optimizer")), (Tab::Quarantine, "Lock", &q), (Tab::Activity, "History", t.t("rt.log.title"))]);
        if self.tab != Tab::Optimizer {
            self.keep();
        }
        match self.tab {
            Tab::Protection => self.protection(ui, cx, &c.protection),
            Tab::Optimizer => self.optimizer(ui, cx, &c.optimizer),
            Tab::Quarantine => self.quarantine(ui, t, &c.protection),
            Tab::Activity => self.activity(ui, t),
        }
        // the threads of the protection do not know this window
        ctx.request_repaint_after(std::time::Duration::from_secs(2));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dh_core::i18n::Lang;

    #[test]
    fn every_event_has_words() {
        for l in [Lang::Pt, Lang::En] {
            let t = I18n::new(l);
            for k in ["trim", "lowered", "closed", "quarantined", "detected", "clamFail", "clamStale", "scanNoLists", "scanUnread", "scanTrusted", "scanClean", "scanHashOnly", "scanSkipped"] {
                let e = Event { at: 0, kind: k.into(), vars: ["mb", "n", "pct", "name", "d", "f", "e"].map(|v| (v.to_string(), "7".to_string())).to_vec() };
                let (icon, _, name, about) = words(&t, &e);
                assert!(ui::has_icon(icon) && !name.is_empty() && !about.is_empty(), "{k}");
            }
        }
    }

    #[test]
    fn it_is_only_green_when_it_checks() {
        let t = I18n::new(Lang::Pt);
        let p = Protection { enabled: true, folders: vec!["C:\\a".into(), "C:\\b".into()], ..Default::default() };
        for (g, word, green) in [(None, "Conferindo...", false), (Some(Guard::Off), "Proteção desligada", false), (Some(Guard::Blind), "Ligada, mas sem listas", false), (Some(Guard::Nowhere), "Ligada, mas sem pastas", false), (Some(Guard::On), "Vigiando 2 pastas", true)] {
            let (w, _, c) = guard_words(&t, g, &p, None);
            assert_eq!((w.as_str(), c == P.ok), (word, green));
        }
        assert_eq!(guard_words(&t, Some(Guard::On), &p, Some("C:\\b")).2, P.warn);
    }
}
