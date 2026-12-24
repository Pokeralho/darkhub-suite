//! DarkOS Center. On DarkOS: see, undo and recover what it changed. On another Windows: the same changes, one by one.
use crate::darkos::{self, App, Env, Row, Summary};
use crate::media::{self, Drive, Release};
use crate::{Msg, Task, activity, power, winget};
use dh_core::i18n::{I18n, Lang};
use dh_core::nav::plain;
use dh_core::theme::{self, P};
use dh_core::ui::{self, Job};
use dh_core::{Cx, sys, web};
use eframe::egui::{self, Context, RichText, Ui};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering::Relaxed;
use std::time::Duration;

#[derive(Clone, Copy, PartialEq, Default, Debug)]
enum Tab {
    #[default]
    Overview,
    System,
    Changes,
    Profiles,
    Recovery,
    Snapshots,
    Failures,
    Diagnostics,
}

const PROFILES: [&str; 3] = ["darkosDefault", "competitive", "maxPerformance"];
const CATEGORIES: [&str; 10] = ["gaming", "power", "network", "services", "privacy", "ui", "tasks", "appx", "debloat", "other"];
const EDGE_ITEMS: [&str; 6] = ["edge.noDesktopShortcut", "svc.lean.edgeupdate", "svc.lean.edgeupdatem", "svc.lean.microsoftedgeelevationservice", "task.edge.updatecore.disabled", "task.edge.updateua.disabled"];

struct State {
    env: Env,
    english: bool,
    rows: Vec<Row>,
    apps: Vec<App>,
    snapshots: Vec<Value>,
    failures: Vec<Value>,
    reboot: bool,
    version: String,
    build: String,
    profile: String,
    plan: String,
    /// There is a power plan to go back to.
    old_plan: bool,
    /// A read that failed does not hide the others.
    problems: Vec<String>,
}

fn read(english: bool) -> Result<State, String> {
    let env = darkos::env()?;
    // each call starts a PowerShell: together they take as long as the slowest
    let [cat, man, stat, apps, snaps, fails, boot] = std::thread::scope(|s| {
        [("Get-DarkOSCatalog", 2), ("Get-DarkOSManifest", 2), ("Get-DarkOSStatus", 5), ("Get-DarkOSRemovedApps", 2), ("Get-DarkOSSnapshot", 2), ("Get-DarkOSFailures", 2), ("Get-DarkOSRebootPending", 1)]
            .map(|(c, m)| {
                let env = &env;
                s.spawn(move || darkos::call(env, c, &json!({}), m, |_, _| {}).map_err(|e| format!("{c}: {e}")))
            })
            .map(|h| h.join().unwrap_or_else(|_| Err("panic".into())))
    });
    let catalog = cat?;
    let mut problems = vec![];
    let mut get = |r: Result<Value, String>| r.unwrap_or_else(|e| {
        problems.push(e);
        Value::Null
    });
    let (man, stat, apps, snaps, fails, boot) = (get(man), get(stat), get(apps), get(snaps), get(fails), get(boot));
    Ok(State {
        rows: {
            let mut r = darkos::rows(&catalog, &man, &stat);
            // "[...]" marks what a newer change replaced: only worth showing while it is applied
            r.retain(|r| r.on() || !r.text.starts_with('['));
            darkos::translate(&mut r, english);
            // without administrator part of the system cannot be read, and the module calls that "not in effect"
            if !sys::elevated() {
                r.iter_mut().filter(|r| r.live == Some(false)).for_each(|r| r.live = None);
            }
            r
        },
        english,
        apps: darkos::apps(&apps),
        snapshots: crate::list(&snaps),
        failures: crate::list(&fails),
        reboot: boot["rebootPending"] == true,
        version: crate::text(&man, "darkosVersion").into(),
        build: media::build().unwrap_or_default(),
        profile: crate::text(&man, "activeProfile").into(),
        plan: power::active().and_then(|g| power::name(&g)).unwrap_or_default(),
        old_plan: power::previous().is_some(),
        env,
        problems,
    })
}

/// What the confirmation will run.
#[derive(Clone)]
enum Act {
    Change(Vec<String>, bool),
    Profile(String),
    Original,
    Apps(Vec<String>),
    Snapshot(String),
    Edge,
    Usb(Drive, PathBuf),
}

struct Ask {
    title: String,
    text: String,
    button: String,
    /// Names of the changes that weaken Windows' protection: need the box ticked.
    risky: Vec<String>,
    accept: bool,
    act: Act,
}

enum Done {
    Changes(Result<Summary, String>),
    Text(Result<String, String>),
    Hash(PathBuf, Result<bool, String>),
}

#[derive(Default)]
pub struct Page {
    tab: Tab,
    state: Option<Result<State, String>>,
    /// Something changed: read again, with the old answer still on screen.
    stale: bool,
    job: Job<Result<State, String>>,
    work: Task<Done>,
    ask: Option<Ask>,
    search: String,
    preview: &'static str,
    snap_name: String,
    release: Option<Result<Release, String>>,
    release_job: Job<Result<Release, String>>,
    download: Task<Result<PathBuf, String>>,
    drives: Option<Result<Vec<Drive>, String>>,
    drives_job: Job<(Result<Vec<Drive>, String>, Vec<PathBuf>)>,
    isos: Vec<PathBuf>,
    iso: Option<PathBuf>,
    official: Option<(PathBuf, bool)>,
    drive: Option<Drive>,
    erase: bool,
    tamper: bool,
    msg: Msg,
}

fn profile_name(t: &I18n, env: &Env, id: &str) -> String {
    if matches!(id, "" | "none") {
        return t.t("darkos.profile.none").into();
    }
    let k = if env.darkos { format!("darkos.profile.{id}") } else { format!("darkos.win.profile.{id}") };
    let n = t.t(&k);
    if n == k { id.into() } else { n.into() }
}

pub fn change(env: &Env, ids: &[String], apply: bool, security: bool, l: &crate::Live) -> Result<Value, String> {
    if ids.is_empty() || ids.len() > 500 || ids.iter().any(|i| i.len() > 160 || !i.bytes().all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))) {
        return Err("invalid id".into());
    }
    darkos::call(env, "Invoke-DarkOSChange", &json!({ "Id": ids, "Action": if apply { "Apply" } else { "Revert" }, "Source": "darkhub", "ConfirmSecurity": security }), 15, |f, m| {
        l.part(Some(f));
        l.line(m);
    })
}

/// Undoes the DarkOS blocks, installs Edge, and only says yes when msedge.exe is there.
fn edge(env: &Env, known: &[String], l: &crate::Live) -> Result<String, String> {
    use winreg::{RegKey, enums::*};
    let ids: Vec<String> = EDGE_ITEMS.iter().filter(|i| known.iter().any(|k| k == *i)).map(|s| s.to_string()).collect();
    if !ids.is_empty() {
        let s = darkos::summary(&change(env, &ids, false, false, l)?);
        if !s.failed.is_empty() {
            return Err(s.failed.iter().map(|f| format!("{}: {}", f.0, f.1)).collect::<Vec<_>>().join("; "));
        }
    }
    let hklm = RegKey::predef(HKEY_LOCAL_MACHINE);
    let drop = |key: &str, value: &str| match hklm.open_subkey_with_flags(key, KEY_SET_VALUE | KEY_WOW64_64KEY).and_then(|k| k.delete_value(value)) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e.to_string()),
        _ => Ok(()),
    };
    drop(r"SOFTWARE\Microsoft\EdgeUpdateDev", "AllowUninstall")?;
    let o = winget::install("Microsoft.Edge", &l.stop, &mut |s| l.line(s));
    let exe = ["ProgramFiles(x86)", "ProgramFiles"].iter().filter_map(std::env::var_os).map(|p| PathBuf::from(p).join(r"Microsoft\Edge\Application\msedge.exe")).find(|p| p.is_file());
    match exe {
        Some(p) => {
            drop(r"SOFTWARE\DarkOS", "EdgeRemoved")?;
            Ok(p.display().to_string())
        }
        None => Err(format!("{o:?}")),
    }
}

fn steps(t: &I18n) -> Vec<(&'static str, String)> {
    ["prepare", "mount", "copy", "split", "verify"].iter().map(|s| (*s, t.t(&format!("darkos.usb.step.{s}")).to_string())).collect()
}

/// The file only gets its final name once all of it matched its SHA-256.
fn fetch(r: &Release, l: &crate::Live) -> Result<PathBuf, String> {
    let to = media::downloads().join(&r.iso);
    if to.is_file() && web::sha256_file(&to).map_err(|e| e.to_string())? == r.sha256 {
        return Ok(to);
    }
    let mut shown = -1;
    web::download_long(&r.url, &to, &r.sha256, 12 << 30, &l.stop, |n, all| {
        let f = all.filter(|a| *a > 0).map(|a| n as f32 / a as f32);
        let pct = f.map_or(0, |f| (f * 100.0) as i32);
        if pct != shown {
            shown = pct;
            l.part(f);
        }
    })?;
    Ok(to)
}

fn category(r: &Row) -> &str {
    if CATEGORIES.contains(&r.category.as_str()) { &r.category } else { "other" }
}

impl Page {
    fn state(&self) -> Option<&State> {
        self.state.as_ref()?.as_ref().ok()
    }
    fn env(&self) -> Option<Env> {
        self.state().map(|s| s.env.clone())
    }
    /// Can something be changed now?
    fn ready(&self) -> bool {
        !self.work.running() && !self.job.running() && sys::elevated() && self.state().is_some()
    }

    fn ask_change(&mut self, t: &I18n, ids: Vec<String>, apply: bool) {
        let Some(s) = self.state() else { return };
        let of: Vec<&Row> = s.rows.iter().filter(|r| ids.contains(&r.id)).collect();
        let risky: Vec<String> = of.iter().filter(|r| r.security && apply).map(|r| r.text.clone()).collect();
        let mut text = if of.len() <= 14 {
            of.iter().map(|r| r.text.clone()).collect::<Vec<_>>().join("\n")
        } else {
            CATEGORIES.iter().map(|c| (c, of.iter().filter(|r| category(r) == *c).count())).filter(|x| x.1 > 0).map(|(c, n)| format!("{}: {n}", t.t(&format!("darkos.cat.{c}")))).collect::<Vec<_>>().join("\n")
        };
        let apps = of.iter().filter(|r| r.category == "appx").count();
        if apply && apps > 0 {
            text += &format!("\n\n{}", t.tx("{n} aplicativos do Windows serão removidos. Dá para trazê-los de volta em Recuperação.", "{n} Windows apps will be removed. You can bring them back in Recovery.").replace("{n}", &apps.to_string()));
        }
        if of.iter().any(|r| r.reboot) {
            text += &format!("\n\n{}", t.tx("Parte disso só vale depois de reiniciar.", "Some of this only takes effect after a restart."));
        }
        let button = if apply { t.tx("Aplicar", "Apply") } else { t.t("darkos.change.undo") };
        self.ask = Some(Ask { title: format!("{button} ({})", of.len()), text, button: button.into(), risky, accept: false, act: Act::Change(ids, apply) });
    }

    fn run(&mut self, ctx: &Context, t: &I18n, act: Act, security: bool) {
        let Some(env) = self.env() else { return };
        self.msg = None;
        self.tamper = false;
        let known: Vec<String> = self.state().map(|s| s.rows.iter().map(|r| r.id.clone()).collect()).unwrap_or_default();
        let steps = steps(t);
        self.work.start(ctx, move |l| {
            let say = |f: f32, m: &str| {
                l.part(Some(f));
                l.line(m);
            };
            let call = |c, a: Value| Done::Changes(darkos::call(&env, c, &a, 30, say).map(|v| darkos::summary(&v)));
            match act {
                Act::Change(ids, apply) => Done::Changes(change(&env, &ids, apply, security, l).map(|v| darkos::summary(&v))),
                Act::Profile(p) => call("Set-DarkOSProfile", json!({ "Profile": p, "ConfirmSecurity": security })),
                Act::Original => call("Restore-DarkOSProfile", json!({})),
                Act::Apps(a) => call("Restore-DarkOSAppx", json!({ "PackageName": a })),
                Act::Snapshot(id) => call("Restore-DarkOSSnapshot", json!({ "Id": id })),
                Act::Edge => Done::Text(edge(&env, &known, l)),
                Act::Usb(d, iso) => Done::Text(media::write(&d, &iso, |s, f| {
                    if let Some(x) = steps.iter().find(|x| x.0 == s) {
                        l.line(x.1.clone());
                    }
                    l.part(f);
                })),
            }
        });
    }

    fn overview(&mut self, ui: &mut Ui, t: &I18n) {
        let mut undo = vec![];
        if let Some(s) = self.state() {
            let n = |st: &str| s.rows.iter().filter(|r| r.status == st).count();
            let applied = s.rows.iter().filter(|r| r.on()).count();
            let custom = applied > 0 && !PROFILES.contains(&s.profile.as_str());
            let profile = if custom { t.tx("Personalizado", "Custom").into() } else { profile_name(t, &s.env, &s.profile) };
            ui::card(ui, |ui| ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing.x = 30.0;
                if s.env.darkos {
                    ui::stat(ui, t.t("darkos.ov.version"), if s.version.is_empty() { "--" } else { &s.version }, P.strong);
                }
                ui::stat(ui, t.t("darkos.ov.build"), if s.build.is_empty() { "--" } else { &s.build }, P.strong);
                ui::stat(ui, t.t("darkos.ov.profile"), &profile, P.strong);
                ui::stat(ui, t.t("darkos.ov.applied"), &applied.to_string(), P.strong);
                ui::stat(ui, t.t("darkos.ov.reverted"), &n("reverted").to_string(), P.strong);
                let f = s.failures.len();
                ui::stat(ui, t.t("darkos.ov.failed"), &f.to_string(), if f > 0 { P.bad } else { P.strong });
                ui::stat(ui, t.t("darkos.ov.removedApps"), &s.apps.iter().filter(|a| !a.installed).count().to_string(), P.strong);
            }));
            // applied by us, but the system says otherwise: an update or another program put it back
            undo = s.rows.iter().filter(|r| r.status == "applied" && r.live == Some(false) && !r.absent && !r.security).map(|r| r.id.clone()).collect();
        }
        if !undo.is_empty() {
            ui.add_space(6.0);
            ui::card(ui, |ui| {
                let text = t.tx("Uma atualização do Windows ou outro programa pode ter trocado o valor. Aplique de novo se quiser manter.", "A Windows update or another program may have changed the value. Apply again if you want to keep them.");
                crate::row(ui, &format!("{} {}", undo.len(), t.tx("ajustes aplicados não estão mais valendo", "applied changes are no longer in effect")), text, |ui| {
                    if ui::button(ui, t.t("darkos.change.reapply"), self.ready()).clicked() {
                        self.ask_change(t, undo.clone(), true);
                    }
                });
            });
        }
        if !self.state().is_some_and(|s| s.env.darkos) {
            ui.add_space(6.0);
            ui::help(ui, t.t("darkos.win.intro"));
        }
        self.media(ui, t);
        dh_core::ui::fold(t.tx("Detalhes técnicos", "Technical details")).show(ui, |ui| if let Some(s) = self.state() {
            ui::facts(ui, "dk-tech", &[
                (t.t("darkos.ov.module").into(), format!("v{}  {}", s.env.version, s.env.cli.display())),
                (t.t("darkos.ov.root").into(), s.env.root.display().to_string()),
            ]);
        });
    }

    /// The published ISO and the USB installer.
    fn media(&mut self, ui: &mut Ui, t: &I18n) {
        if self.release.is_none() && !self.release_job.running() {
            self.release_job.start(ui.ctx(), media::latest);
        }
        if let Some(r) = self.release_job.poll() {
            self.release = Some(r.unwrap_or_else(|()| Err(String::new())));
        }
        if let Some(r) = self.download.poll() {
            match r.unwrap_or_else(|()| Err(String::new())) {
                Ok(p) => {
                    self.msg = Some((true, format!("{} {}", t.tx("ISO baixada e conferida:", "ISO downloaded and checked:"), p.display())));
                    self.official = Some((p.clone(), true));
                    self.iso = Some(p);
                    self.drives = None;
                }
                Err(e) => self.msg = Some((false, crate::explain(t, &e))),
            }
        }
        let here = self.state().is_some_and(|s| s.env.darkos);
        ui::section(ui, t.t(if here { "darkos.rel.titleOn" } else { "darkos.rel.titleGet" }));
        ui::card(ui, |ui| match &self.release {
            None => {
                ui.horizontal(|ui| {
                    dh_core::ui::spinner(ui);
                    ui.label(t.t("darkos.rel.loading"));
                });
            }
            Some(Err(e)) => {
                ui::notice(ui, P.warn, &format!("{} {}", t.tx("Não foi possível consultar a versão publicada.", "The published version could not be read."), crate::explain(t, e)));
                if ui::button(ui, t.t("darkos.refresh"), true).clicked() {
                    self.release = None;
                }
            }
            Some(Ok(r)) => {
                let r = r.clone();
                let mut d = vec![];
                for (k, v) in [("darkos.rel.version", &r.version), ("darkos.rel.build", &r.build), ("darkos.rel.date", &r.date)] {
                    if !v.is_empty() {
                        d.push(format!("{} {v}", t.t(k)));
                    }
                }
                let newer = self.state().filter(|s| s.env.darkos).map(|s| media::newer(&r.build, &s.build));
                let head = match newer {
                    Some(true) => t.t("darkos.rel.update"),
                    Some(false) => t.t("darkos.rel.current"),
                    None => t.t("darkos.rel.bodyGet"),
                };
                crate::row(ui, head, &d.join(" · "), |ui| {
                    if ui::button(ui, t.t("darkos.rel.download"), !self.download.running()).clicked() {
                        self.msg = None;
                        let r = r.clone();
                        self.download.start(ui.ctx(), move |l| fetch(&r, l));
                    }
                    if ui.link(t.t("darkos.rel.notes")).clicked() {
                        sys::open_url(media::PAGE);
                    }
                });
                if self.download.running() {
                    self.download.progress(ui, t.tx("Baixando a ISO", "Downloading the ISO"));
                    if ui::button(ui, t.t("darkos.confirm.cancel"), true).clicked() {
                        self.download.stop();
                    }
                }
                ui::help(ui, t.t("darkos.rel.verify"));
            }
        });
        dh_core::ui::fold(RichText::new(t.t("darkos.usb.title")).font(theme::medium(13.5))).show(ui, |ui| self.usb(ui, t));
    }

    fn usb(&mut self, ui: &mut Ui, t: &I18n) {
        if self.drives.is_none() && !self.drives_job.running() && !self.work.running() {
            self.drives_job.start(ui.ctx(), || (media::drives(), media::isos()));
        }
        if let Some(Ok((d, i))) = self.drives_job.poll() {
            // the chosen drive was unplugged or is another one now
            let gone = |c: &Drive| !d.as_ref().is_ok_and(|l| l.iter().any(|x| x.number == c.number && x.size == c.size && x.name == c.name));
            if self.drive.as_ref().is_some_and(gone) {
                (self.drive, self.erase) = (None, false);
            }
            self.drives = Some(d);
            if self.iso.is_none() {
                self.iso = i.first().cloned();
            }
            self.isos = i;
        }
        ui::help(ui, t.t("darkos.usb.body"));
        ui::admin_gate(ui, t, "darkos");
        let name = |p: &Path| p.file_name().unwrap_or_default().to_string_lossy().to_string();
        ui.horizontal(|ui| {
            ui.label(t.t("darkos.usb.iso"));
            let cur = self.iso.as_deref().map_or("--".into(), name);
            let combo = dh_core::ui::combo("usb-iso").width(340.0).selected_text(cur).show_ui(ui, |ui| for i in &self.isos {
                dh_core::ui::choice(ui, &mut self.iso, Some(i.clone()), name(i));
            });
crate::named(&combo.response, t.t("darkos.usb.iso"));
            if ui::button(ui, t.t("darkos.usb.pickIso"), true).clicked() {
                if let Some(p) = rfd::FileDialog::new().add_filter("ISO", &["iso"]).pick_file() {
                    self.iso = Some(p);
                }
            }
            let sha = self.release.as_ref().and_then(|r| r.as_ref().ok()).map(|r| r.sha256.clone());
            if let (Some(p), Some(sha)) = (self.iso.clone(), sha) {
                if ui::button(ui, t.t("darkos.usb.verify"), !self.work.running()).clicked() {
                    self.work.start(ui.ctx(), move |_| {
                        let r = web::sha256_file(&p).map(|h| h == sha).map_err(|e| e.to_string());
                        Done::Hash(p, r)
                    });
                }
            }
        });
        match (&self.iso, &self.official) {
            (None, _) if self.drives.is_some() => { ui::help(ui, t.t("darkos.usb.noIso")); }
            (Some(i), Some((p, ok))) if i == p => ui::notice(ui, if *ok { P.ok } else { P.warn }, t.t(if *ok { "darkos.usb.official" } else { "darkos.usb.notOfficial" })),
            _ => {}
        }
        ui.horizontal(|ui| {
            ui.label(t.t("darkos.usb.drive"));
            let show = |d: &Drive| format!("{}  {}  {}", d.name, t.bytes(d.size as f64), d.letters);
            let old = self.drive.clone();
            let combo = dh_core::ui::combo("usb-drive").width(340.0).selected_text(old.as_ref().map_or("--".into(), show)).show_ui(ui, |ui| if let Some(Ok(l)) = &self.drives {
                for d in l {
                    if dh_core::ui::pick(ui, old.as_ref().is_some_and(|o| o.number == d.number), show(d)).clicked() {
                        (self.drive, self.erase) = (Some(d.clone()), false);
                    }
                }
            });
crate::named(&combo.response, t.t("darkos.usb.drive"));
            if ui::button(ui, t.t("darkos.usb.refresh"), !self.drives_job.running() && !self.work.running()).clicked() {
                self.drives = None;
            }
        });
        match &self.drives {
            None => { ui::help(ui, t.t("darkos.usb.searching")); }
            Some(Err(e)) => ui::notice(ui, P.bad, &crate::explain(t, e)),
            Some(Ok(l)) if l.is_empty() => { ui::help(ui, t.t("darkos.usb.noDisk")); }
            _ => {}
        }
        if let Some(d) = self.drive.clone() {
            let q = t.t("darkos.usb.confirm").replace("{d}", &format!("{} {}", d.name, d.letters)).replace("{s}", &t.bytes(d.size as f64));
            dh_core::ui::check(ui, &mut self.erase, q.clone());
            let ok = self.erase && self.iso.is_some() && sys::elevated() && !self.work.running();
            if ui::danger(ui, t.t("darkos.usb.write"), ok).clicked() {
                if let Some(iso) = self.iso.clone() {
                    let checked = self.official.as_ref().filter(|o| o.0 == iso).map(|o| o.1);
                    let warn = match checked {
                        Some(true) => String::new(),
                        Some(false) => format!("\n\n{}", t.t("darkos.usb.notOfficial")),
                        None => format!("\n\n{}", t.tx("Esta ISO ainda não foi conferida com o site. Para ter certeza de que é a original, cancele e use \"Conferir com o site\".", "This ISO was not compared with the site yet. To be sure it is the original, cancel and use \"Check with the site\".")),
                    };
                    let text = format!("{} {}\nISO: {}{warn}\n\n{}", d.name, t.bytes(d.size as f64), name(&iso), t.tx("Tudo o que está nele se perde e não pode ser recuperado.", "Everything on it is lost and cannot be recovered."));
                    self.ask = Some(Ask { title: t.t("darkos.usb.write").into(), text, button: t.t("darkos.usb.write").into(), risky: vec![], accept: false, act: Act::Usb(d, iso) });
                }
            }
        }
        ui::help(ui, t.t("darkos.usb.howBoot"));
    }

    fn system(&mut self, ui: &mut Ui, cx: &mut Cx) {
        let t = cx.t;
        let s = cx.sensors.snapshot();
        let pct = |v: Option<f32>| v.map_or("--".into(), |v| format!("{}%", t.num(f64::from(v), 0)));
        ui::section(ui, t.t("darkos.sys.live.title"));
        ui::card(ui, |ui| ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 30.0;
            ui::stat(ui, t.t("darkos.sys.live.cpu"), &pct(s.cpu_load), P.strong);
            ui::stat(ui, t.t("darkos.sys.live.mem"), &pct(s.ram_pct()), P.strong);
            ui::stat(ui, t.t("darkos.sys.live.processes"), &if s.procs.is_empty() { "--".into() } else { s.procs.len().to_string() }, P.strong);
            ui::stat(ui, t.t("darkos.sys.live.uptime"), &format!("{}h {:02}min", s.uptime / 3600, s.uptime / 60 % 60), P.strong);
        }));
        ui::section(ui, t.t("darkos.sys.hw.title"));
        ui::card(ui, |ui| {
            for g in &s.gpus {
                crate::row(ui, &g.name, &format!("driver {}", if g.driver.is_empty() { "--" } else { &g.driver }), |_| {});
            }
            crate::row(ui, &s.cpu_name, "", |_| {});
            let (plan, old) = self.state().map(|s| (s.plan.clone(), s.old_plan)).unwrap_or_default();
            ui.horizontal_wrapped(|ui| {
                ui.label(format!("{}: {}", t.t("darkos.sys.hw.power"), if plan.is_empty() { "--" } else { &plan }));
                let mut set = |ui: &mut Ui, k: &str, on: bool, f: Box<dyn FnOnce() -> Result<(), String> + Send>| if ui::button(ui, t.t(k), on && !self.work.running()).clicked() {
                    let ok = t.t("darkos.sys.hw.powerApplied").to_string();
                    self.work.start(ui.ctx(), move |_| Done::Text(f().map(|()| ok)));
                };
                set(ui, "darkos.sys.hw.ultimate", true, Box::new(|| power::set(power::ULTIMATE)));
                set(ui, "darkos.sys.hw.high", true, Box::new(|| power::set(power::HIGH)));
                set(ui, "darkos.sys.hw.balanced", true, Box::new(|| power::set(power::BALANCED)));
                set(ui, "darkos.sys.hw.restore", old, Box::new(power::restore));
            });
            ui.horizontal_wrapped(|ui| for (text, id) in [(t.tx("Abrir Monitor do Sistema", "Open System Monitor"), "monitor"), (t.tx("Abrir Otimizador do Sistema", "Open System Optimizer"), "optimizer"), (t.t("darkos.sys.hw.openDrivers"), "driver")] {
                if ui.link(text).clicked() {
                    *cx.go = Some(id);
                }
            });
        });
        if self.state().is_some_and(|s| s.env.darkos) {
            ui::section(ui, t.t("darkos.sys.edge.title"));
            ui::card(ui, |ui| crate::row(ui, t.t("darkos.sys.edge.do"), t.t("darkos.sys.edge.desc"), |ui| {
                if ui::button(ui, t.t("darkos.sys.edge.do"), self.ready()).clicked() {
                    self.ask = Some(Ask { title: t.t("darkos.sys.edge.title").into(), text: t.t("darkos.sys.edge.confirm").into(), button: t.t("darkos.sys.edge.do").into(), risky: vec![], accept: false, act: Act::Edge });
                }
            }));
        }
    }

    fn changes(&mut self, ui: &mut Ui, t: &I18n) {
        let Some(s) = self.state() else { return };
        let rows = s.rows.clone();
        let q = plain(self.search.trim());
        let found = |r: &Row| q.is_empty() || r.id.to_lowercase().contains(&q) || plain(&r.text).contains(&q);
        ui.horizontal(|ui| {
            ui.add(egui::TextEdit::singleline(&mut self.search).hint_text(t.tx("Procurar um ajuste", "Find a change")).desired_width(300.0));
            // the ones that weaken security are only applied one by one
            let all: Vec<String> = rows.iter().filter(|r| !r.on() && !r.absent && !r.security && !r.profiles.is_empty() && found(r)).map(|r| r.id.clone()).collect();
            if ui::button(ui, &format!("{} ({})", if q.is_empty() { t.tx("Aplicar todos", "Apply all") } else { t.tx("Aplicar os encontrados", "Apply the ones found") }, all.len()), self.ready() && !all.is_empty()).clicked() {
                self.ask_change(t, all, true);
            }
        });
        if !rows.iter().any(found) {
            ui::help(ui, t.t("darkos.change.none"));
        }
        for c in CATEGORIES {
            let l: Vec<&Row> = rows.iter().filter(|r| category(r) == c && found(r)).collect();
            if l.is_empty() {
                continue;
            }
            let head = format!("{}  {}/{}", t.t(&format!("darkos.cat.{c}")), l.iter().filter(|r| r.on()).count(), l.len());
            dh_core::ui::fold(RichText::new(head).font(theme::medium(13.5)).color(P.strong)).id_salt(c).open((!q.is_empty()).then_some(true)).show(ui, |ui| {
                for r in l {
                    let (k, color) = if r.absent && !r.on() {
                        ("absent", P.faint)
                    } else if r.on() {
                        (r.status.as_str(), if r.status == "applied" { P.ok } else { P.warn })
                    } else if r.live == Some(true) {
                        ("live", P.ok)
                    } else {
                        (r.status.as_str(), if r.status == "failed" { P.bad } else { P.muted })
                    };
                    let mut d = r.id.clone();
                    if r.security {
                        d += &format!("  ·  {}", t.t("darkos.change.security"));
                    }
                    if r.reboot {
                        d += &format!("  ·  {}", t.t("darkos.change.reboot"));
                    }
                    if r.on() && r.live == Some(false) && !r.absent {
                        d += &format!("  ·  {}", t.tx("não está valendo agora", "not in effect now"));
                    }
                    if !r.error.is_empty() {
                        d += &format!("\n{}", r.error);
                    }
                    crate::row(ui, &r.text, &d, |ui| {
                        ui.push_id(&r.id, |ui| {
                            if r.on() {
                                if ui::button(ui, t.t("darkos.change.undo"), self.ready() && r.reversible).on_disabled_hover_text(t.tx("Precisa de administrador, ou este ajuste não pode ser desfeito.", "Needs administrator, or this change cannot be undone.")).clicked() {
                                    self.ask_change(t, vec![r.id.clone()], false);
                                }
                            } else if !r.absent {
                                let k = if r.status == "reverted" { t.t("darkos.change.reapply") } else { t.tx("Aplicar", "Apply") };
                                if ui::button(ui, k, self.ready()).clicked() {
                                    self.ask_change(t, vec![r.id.clone()], true);
                                }
                            }
                            ui.label(RichText::new(t.t(&format!("darkos.status.{k}"))).size(12.0).color(color));
                        });
                    });
                    ui.add_space(4.0);
                }
            });
        }
    }

    fn profiles(&mut self, ui: &mut Ui, t: &I18n) {
        let Some(s) = self.state() else { return };
        let (rows, env, active) = (s.rows.clone(), s.env.clone(), s.profile.clone());
        for p in PROFILES {
            ui::card(ui, |ui| {
                let k = if env.darkos { format!("darkos.profile.{p}.desc") } else { format!("darkos.win.profile.{p}.desc") };
                crate::row(ui, &profile_name(t, &env, p), t.t(&k), |ui| {
                    ui.push_id(p, |ui| {
                        if ui::button(ui, t.t("darkos.profile.diffTitle"), true).clicked() {
                            self.preview = if self.preview == p { "" } else { p };
                        }
                        if active == p {
                            ui.label(RichText::new(t.t("darkos.profile.active")).color(P.ok));
                        }
                    });
                });
                if self.preview != p {
                    return;
                }
                let (add, undo) = darkos::diff(&rows, p);
                if add.is_empty() && undo.is_empty() {
                    ui::help(ui, t.t("darkos.profile.noDiff"));
                    return;
                }
                for (k, l) in [("darkos.profile.willApply", &add), ("darkos.profile.willRevert", &undo)] {
                    if !l.is_empty() {
                        dh_core::ui::fold(format!("{} ({})", t.t(k), l.len())).id_salt((p, k)).show(ui, |ui| for r in l.iter() {
                            ui.label(RichText::new(&r.text).size(12.5).color(if r.security { P.warn } else { P.soft }));
                        });
                    }
                }
                if ui::primary(ui, t.t("darkos.profile.switch"), self.ready()).clicked() {
                    let risky = add.iter().filter(|r| r.security).map(|r| r.text.clone()).collect();
                    let text = format!("{}: {}\n{}: {}\n\n{}", t.t("darkos.profile.willApply"), add.len(), t.t("darkos.profile.willRevert"), undo.len(), t.tx("Leva alguns minutos. Você pode voltar em Recuperação.", "Takes a few minutes. You can go back in Recovery."));
                    self.ask = Some(Ask { title: profile_name(t, &env, p), text, button: t.t("darkos.profile.confirm").into(), risky, accept: false, act: Act::Profile(p.into()) });
                }
            });
            ui.add_space(6.0);
        }
    }

    fn recovery(&mut self, ui: &mut Ui, t: &I18n) {
        let Some(s) = self.state() else { return };
        let apps = s.apps.clone();
        ui::card(ui, |ui| crate::row(ui, t.t("darkos.recovery.allTitle"), t.tx("Desfaz todos os ajustes reversíveis do DarkOS e volta o Windows ao estado anterior a eles. Os apps removidos pelos ajustes são reinstalados pela cópia guardada ou pela Microsoft Store: pode levar vários minutos.", "Undoes every reversible DarkOS change and returns Windows to the state before them. Apps removed by the changes are reinstalled from the saved copy or the Microsoft Store: it may take several minutes."), |ui| {
            if ui::danger(ui, t.t("darkos.recovery.allButton"), self.ready()).clicked() {
                self.ask = Some(Ask { title: t.t("darkos.recovery.allTitle").into(), text: t.t("darkos.recovery.allConfirm").into(), button: t.t("darkos.recovery.allButton").into(), risky: vec![], accept: false, act: Act::Original });
            }
        }));
        ui::section(ui, t.t("darkos.recovery.appsTitle"));
        ui::help(ui, t.t("darkos.recovery.appsHint"));
        let mut back = |t: &I18n, l: Vec<String>| {
            self.ask = Some(Ask { title: format!("{} ({})", t.t("darkos.recovery.restore"), l.len()), text: l.join("\n"), button: t.t("darkos.recovery.restore").into(), risky: vec![], accept: false, act: Act::Apps(l) });
        };
        let ready = !self.work.running() && sys::elevated();
        let can: Vec<String> = apps.iter().filter(|a| a.restorable && !a.installed).map(|a| a.name.clone()).collect();
        if can.len() > 1 && ui::button(ui, &format!("{} ({})", t.tx("Restaurar todos", "Restore all"), can.len()), ready).clicked() {
            back(t, can);
        }
        if apps.is_empty() {
            ui::help(ui, t.t("darkos.recovery.noApps"));
        }
        for a in &apps {
            crate::row(ui, &a.name, "", |ui| {
                if a.installed {
                    ui.label(RichText::new(t.t("darkos.recovery.installed")).size(12.0).color(P.ok));
                } else if !a.restorable {
                    ui.label(RichText::new(t.t("darkos.recovery.noPayload")).size(12.0).color(P.muted));
                } else if ui.push_id(&a.name, |ui| ui::button(ui, t.t("darkos.recovery.restore"), ready)).inner.clicked() {
                    back(t, vec![a.name.clone()]);
                }
            });
            ui.add_space(3.0);
        }
    }

    fn snapshots(&mut self, ui: &mut Ui, t: &I18n) {
        ui::help(ui, t.t("darkos.snap.hint"));
        let label = darkos::label(&self.snap_name);
        ui.horizontal(|ui| {
            ui.add(egui::TextEdit::singleline(&mut self.snap_name).hint_text(t.t("darkos.snap.labelPlaceholder")).desired_width(380.0).char_limit(80));
            if ui::primary(ui, t.t("darkos.snap.create"), label.is_some() && self.ready()).clicked() {
                if let (Some(label), Some(env)) = (label, self.env()) {
                    self.snap_name.clear();
                    let ok = t.t("darkos.result.ok").to_string();
                    self.work.start(ui.ctx(), move |l| Done::Text(darkos::call(&env, "New-DarkOSSnapshot", &json!({ "Label": label }), 10, |f, m| {
                        l.part(Some(f));
                        l.line(m);
                    }).and_then(|v| if v["id"].is_string() { Ok(ok) } else { Err(String::new()) })));
                }
            }
        });
        let l = self.state().map(|s| s.snapshots.clone()).unwrap_or_default();
        if l.is_empty() {
            ui::help(ui, t.t("darkos.snap.none"));
        }
        for s in l.iter().rev() {
            let id = crate::text(s, "id").to_string();
            crate::row(ui, crate::text(s, "label"), &stamp(crate::text(s, "ts")), |ui| {
                if ui.push_id(&id, |ui| ui::button(ui, t.t("darkos.snap.restore"), self.ready())).inner.clicked() {
                    self.ask = Some(Ask { title: crate::text(s, "label").into(), text: t.t("darkos.snap.restoreConfirm").into(), button: t.t("darkos.snap.restore").into(), risky: vec![], accept: false, act: Act::Snapshot(id.clone()) });
                }
            });
            ui.add_space(3.0);
        }
    }

    fn failures(&mut self, ui: &mut Ui, t: &I18n) {
        let Some(s) = self.state() else { return };
        if s.failures.is_empty() {
            ui::notice(ui, P.ok, t.t("darkos.fail.none"));
        }
        let (l, names) = (s.failures.clone(), s.rows.clone());
        for f in &l {
            let id = crate::text(f, "id");
            let row = names.iter().find(|r| r.id == id);
            crate::row(ui, row.map_or(id, |r| &r.text), &format!("{}\n{}", crate::text(f, "error"), stamp(crate::text(f, "ts"))), |ui| {
                if row.is_some_and(|r| !r.profiles.is_empty()) && ui.push_id(id, |ui| ui::button(ui, t.tx("Tentar de novo", "Try again"), self.ready())).inner.clicked() {
                    self.ask_change(t, vec![id.into()], true);
                }
            });
            ui.add_space(4.0);
        }
    }

    fn diagnostics(&mut self, ui: &mut Ui, t: &I18n) {
        ui::help(ui, t.t("darkos.diag.body"));
        ui::help(ui, t.tx("O arquivo fica neste PC: nada é enviado. Ele traz o nome do computador e do usuário, então confira antes de compartilhar.", "The file stays on this PC: nothing is sent. It holds the computer and user names, so look at it before sharing."));
        if ui::primary(ui, t.t("darkos.diag.export"), self.ready()).clicked() {
            let name = format!("darkos-diagnostico-{}.zip", chrono::Local::now().format("%Y%m%d-%H%M"));
            if let (Some(p), Some(env)) = (rfd::FileDialog::new().add_filter("ZIP", &["zip"]).set_file_name(name).save_file(), self.env()) {
                let ok = t.t("darkos.diag.saved").to_string();
                self.work.start(ui.ctx(), move |_| Done::Text((|| {
                    let s = p.display().to_string();
                    if s.chars().count() > 259 || !s.to_lowercase().ends_with(".zip") {
                        return Err("invalid path".into());
                    }
                    let start = std::time::SystemTime::now() - Duration::from_secs(2);
                    darkos::call(&env, "Export-DarkOSDiagnostics", &json!({ "Destination": s }), 10, |_, _| {})?;
                    // an old file with this name does not count
                    let fresh = std::fs::metadata(&p).and_then(|m| m.modified()).is_ok_and(|m| m >= start);
                    if !fresh {
                        return Err(String::new());
                    }
                    sys::show_in_folder(&p);
                    Ok(format!("{ok} {s}"))
                })()));
            }
        }
    }

    fn finished(&mut self, t: &I18n, d: Done) {
        self.msg = Some(match d {
            Done::Changes(Ok(s)) => {
                self.tamper = s.tamper;
                let mut l = vec![];
                if s.ok > 0 {
                    l.push(format!("{} {}", s.ok, t.tx("concluídos e verificados.", "done and verified.")));
                }
                if s.pending > 0 {
                    l.push(format!("{} {}", s.pending, t.tx("só podem ser confirmados depois de reiniciar.", "can only be confirmed after a restart.")));
                }
                if s.skipped > 0 {
                    l.push(format!("{} {}", s.skipped, t.tx("de segurança foram ignorados.", "security ones were skipped.")));
                }
                if !s.failed.is_empty() {
                    l.push(format!("{} {} {}", s.failed.len(), t.tx("falharam:", "failed:"), s.failed.iter().take(4).map(|f| format!("{} ({})", f.0, f.1)).collect::<Vec<_>>().join("; ")));
                }
                if s.ok + s.pending > 0 {
                    activity::add("DarkOS", &l.join(" "));
                }
                (s.failed.is_empty() && !l.is_empty(), if l.is_empty() { t.t("darkos.result.fail").into() } else { l.join(" ") })
            }
            Done::Text(Ok(s)) => {
                activity::add("DarkOS", &s);
                (true, s)
            }
            Done::Changes(Err(e)) => (false, crate::explain(t, &e)),
            Done::Text(Err(e)) => {
                let (code, more) = e.split_once('|').unwrap_or((&e, ""));
                let k = match code {
                    "admin" => "admin",
                    "not-usb" => "notUsb",
                    "changed" => "changed",
                    "iso-missing" => "iso",
                    "busy" => "busy",
                    "failed" => "failed",
                    _ => "",
                };
                (false, if k.is_empty() { crate::explain(t, &e) } else { format!("{} {more}", t.t(&format!("darkos.usb.err.{k}"))) })
            }
            Done::Hash(p, r) => match r {
                Ok(ok) => {
                    self.official = Some((p, ok));
                    return;
                }
                Err(e) => (false, e),
            },
        });
        self.drives = None;
        self.stale = true;
    }

    fn question(&mut self, ctx: &Context, t: &I18n) {
        let Some(mut a) = self.ask.take() else { return };
        if !a.risky.is_empty() {
            // a box to tick, which `ui::confirm` does not have
            let mut answer = None;
            let modal = ui::modal(ctx, egui::Id::unique("dk-risk")).show(ctx, |ui| {
                ui.set_width(460.0);
                ui.label(RichText::new(t.t("darkos.security.title")).font(theme::semibold(16.0)).color(P.warn));
                let only = matches!(&a.act, Act::Change(ids, _) if ids.len() == a.risky.len());
                if !only {
                    ui.label(RichText::new(&a.title).font(theme::medium(13.5)).color(P.strong));
                    ui.label(&a.text);
                    ui.add_space(6.0);
                }
                ui.label(t.t("darkos.security.body"));
                egui::ScrollArea::vertical().max_height(180.0).show(ui, |ui| for r in &a.risky {
                    ui.label(RichText::new(r).size(12.5).color(P.soft));
                });
                dh_core::ui::check(ui, &mut a.accept, t.t("darkos.security.accept"));
                if !a.accept && !only {
                    ui::help(ui, t.t("darkos.security.skip"));
                }
                ui.horizontal(|ui| {
                    if ui::danger(ui, &a.button, a.accept || !only).clicked() {
                        answer = Some(true);
                    }
                    if ui::button(ui, t.t("darkos.confirm.cancel"), true).clicked() {
                        answer = Some(false);
                    }
                });
            });
            if modal.should_close() {
                answer = answer.or(Some(false));
            }
            match answer {
                None => self.ask = Some(a),
                Some(true) => self.run(ctx, t, a.act, a.accept),
                Some(false) => {}
            }
            return;
        }
        match ui::confirm(ctx, t, "dk-ask", &a.title, &a.text, &a.button) {
            None => self.ask = Some(a),
            Some(true) => self.run(ctx, t, a.act, false),
            Some(false) => {}
        }
    }
}

fn stamp(s: &str) -> String {
    chrono::DateTime::parse_from_rfc3339(s).map_or(s.to_string(), |d| crate::when(d.timestamp_millis()))
}

impl dh_core::Page for Page {
    fn open_tab(&mut self, t: &str) {
        self.tab = match t {
            "system" => Tab::System,
            "changes" => Tab::Changes,
            "profiles" => Tab::Profiles,
            "recovery" => Tab::Recovery,
            "snapshots" => Tab::Snapshots,
            "failures" => Tab::Failures,
            "diagnostics" => Tab::Diagnostics,
            _ => Tab::Overview,
        };
    }

    fn hidden(&mut self, cx: &mut Cx) {
        cx.sensors.want_procs.store(false, Relaxed);
    }

    fn show(&mut self, ui: &mut Ui, cx: &mut Cx) {
        let t = cx.t;
        cx.sensors.want_procs.store(self.tab == Tab::System, Relaxed);
        if let Some(r) = self.work.poll() {
            self.finished(t, r.unwrap_or_else(|()| Done::Text(Err(String::new()))));
        }
        let english = t.lang == Lang::En;
        if self.state().is_some_and(|s| s.english != english) {
            self.state = None;
        }
        if (self.state.is_none() || self.stale) && !self.job.running() {
            self.stale = false;
            self.job.start(ui.ctx(), move || read(english));
        }
        if let Some(r) = self.job.poll() {
            self.state = Some(r.unwrap_or_else(|()| Err(String::new())));
        }
        let on = self.state().map_or_else(sys::is_darkos, |s| s.env.darkos);
        ui::title(ui, t.t(if on { "darkos.title" } else { "darkos.win.title" }), t.t(if on { "darkos.subtitle" } else { "darkos.win.subtitle" }));
        match &self.state {
            None => {
                ui.horizontal(|ui| {
                    dh_core::ui::spinner(ui);
                    ui.label(t.t("darkos.loading"));
                });
                return;
            }
            Some(Err(e)) => {
                ui::notice(ui, P.bad, &crate::explain(t, e));
                if ui::button(ui, t.t("darkos.refresh"), true).clicked() {
                    self.state = None;
                }
                return;
            }
            Some(Ok(s)) => {
                for p in &s.problems {
                    ui::notice(ui, P.warn, p);
                }
                if s.reboot {
                    ui::notice(ui, P.warn, &format!("{}. {}", t.t("darkos.reboot.title"), t.t("darkos.reboot.body")));
                }
            }
        }
        let tab = |k: &str| t.t(&format!("darkos.tab.{k}")).to_string();
        let fails = self.state().map_or(0, |s| s.failures.len());
        let failures = if fails > 0 { format!("{} ({fails})", tab("failures")) } else { tab("failures") };
        ui::tabs(ui, &mut self.tab, &[
            (Tab::Overview, &tab("overview")), (Tab::Changes, &if on { tab("changes") } else { t.t("darkos.win.tab").into() }), (Tab::Profiles, &tab("profiles")), (Tab::Recovery, &tab("recovery")), (Tab::System, t.tx("Sistema", "System")),
            (Tab::Snapshots, &tab("snapshots")), (Tab::Failures, &failures), (Tab::Diagnostics, &tab("diagnostics")),
        ]);
        if !matches!(self.tab, Tab::Overview) {
            ui::admin_gate(ui, t, "darkos");
        }
        if self.work.running() {
            self.work.progress(ui, t.t("darkos.busy"));
        } else if self.job.running() {
            ui.horizontal(|ui| {
                dh_core::ui::spinner(ui);
                ui.label(t.t("darkos.loading"));
            });
        }
        crate::message(ui, &self.msg);
        if self.tamper {
            ui::notice(ui, P.warn, t.t("darkos.tamper.step"));
            if ui::button(ui, t.t("darkos.tamper.open"), true).clicked() {
                sys::open_settings("windowsdefender://threatsettings");
            }
        }
        match self.tab {
            Tab::Overview => self.overview(ui, t),
            Tab::System => self.system(ui, cx),
            Tab::Changes => self.changes(ui, t),
            Tab::Profiles => self.profiles(ui, t),
            Tab::Recovery => self.recovery(ui, t),
            Tab::Snapshots => self.snapshots(ui, t),
            Tab::Failures => self.failures(ui, t),
            Tab::Diagnostics => self.diagnostics(ui, t),
        }
        self.question(ui.ctx(), t);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn results_in_words() {
        let t = I18n::new(Lang::Pt);
        let mut p = Page::default();
        p.finished(&t, Done::Changes(Ok(Summary { failed: vec![("a.b".into(), "negado".into())], tamper: true, ..Default::default() })));
        assert!(p.tamper && p.msg.as_ref().is_some_and(|m| !m.0 && m.1.contains("a.b (negado)")));
        p.finished(&t, Done::Changes(Ok(Summary::default())));
        assert!(p.msg.as_ref().is_some_and(|m| !m.0), "nothing done is not success");
        p.finished(&t, Done::Text(Err("changed".into())));
        assert_eq!(p.msg.unwrap().1.trim(), t.t("darkos.usb.err.changed"));
    }
    #[test]
    fn a_change_that_weakens_security_needs_the_box() {
        let t = I18n::new(Lang::Pt);
        let mut p = Page::default();
        let row = |id: &str, security| Row { id: id.into(), text: id.into(), security, status: "notApplied".into(), ..Default::default() };
        let env = Env { darkos: true, root: PathBuf::new(), cli: PathBuf::new(), version: 1 };
        p.state = Some(Ok(State { env, english: false, rows: vec![row("a", false), row("b", true)], apps: vec![], snapshots: vec![], failures: vec![], reboot: false, version: String::new(), build: String::new(), profile: String::new(), plan: String::new(), old_plan: false, problems: vec![] }));
        p.ask_change(&t, vec!["a".into(), "b".into()], true);
        assert_eq!(p.ask.as_ref().map(|a| (a.risky.len(), a.accept)), Some((1, false)));
        p.ask_change(&t, vec!["b".into()], false);
        assert_eq!(p.ask.as_ref().map(|a| a.risky.len()), Some(0));
        // many at once: how many of each kind, and that apps go away
        if let Some(Ok(s)) = &mut p.state {
            s.rows = (0..20).map(|n| Row { category: if n < 5 { "appx" } else { "power" }.into(), ..row(&format!("r{n}"), false) }).collect();
        }
        p.ask_change(&t, (0..20).map(|n| format!("r{n}")).collect(), true);
        assert!(p.ask.is_some_and(|a| a.text.contains("Energia: 15") && a.text.contains("5 aplicativos")));
    }
    #[test]
    fn ids_are_checked_before_powershell() {
        let env = Env { darkos: true, root: PathBuf::new(), cli: PathBuf::new(), version: 1 };
        let l = crate::Live { ctx: Context::default(), text: Default::default(), stop: Default::default() };
        for bad in ["a b", "a;b", ""] {
            let ids: Vec<String> = if bad.is_empty() { vec![] } else { vec![bad.into()] };
            assert_eq!(change(&env, &ids, true, false, &l).unwrap_err(), "invalid id");
        }
    }
}
