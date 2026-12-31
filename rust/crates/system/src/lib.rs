//! Dashboard, DarkOS, maintenance, real time, security, post-install and PowerShell tools. See rust/PORTING.md.
mod acl;
mod clam;
mod crashes;
mod crashes_page;
mod crashes_words;
mod darkos;
mod darkos_page;
mod dashboard;
mod feeds;
mod hardening;
mod hosts;
mod links;
mod maintenance;
mod media;
mod memory;
mod ours;
mod pieces;
mod net;
mod power;
mod pulse;
mod powershell;
mod procscan;
mod pstools;
mod quarantine;
mod realtime;
mod realtime_page;
mod restore;
mod score;
mod security;
mod setup;
mod setup_page;
mod stage;
mod temp;
mod turnoff;
#[cfg(test)]
mod vm;
mod wifi;
mod winget;

use dh_core::{Page, proc};
use dh_core::theme::P;
use dh_core::ui;
use serde_json::Value;
use std::collections::{HashMap, VecDeque};
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, LazyLock, Mutex};
use std::time::Duration;

/// Menu id and page. Ids come from `dh_core::nav`.
pub fn pages() -> Vec<(&'static str, Box<dyn Page>)> {
    _ = dh_optimizer::maint::SPARED.set(realtime::keeps_memory);
    _ = dh_optimizer::maint::COVERING.set(memory::covering);
    vec![
        ("dashboard", Box::new(dashboard::Page::default())),
        ("darkos", Box::new(darkos_page::Page::default())),
        ("maintenance", Box::new(maintenance::Page::default())),
        ("crashes", Box::new(crashes_page::Page::default())),
        ("realtime", Box::new(realtime_page::Page::default())),
        ("security", Box::new(security::Page::default())),
        ("setuphub", Box::new(setup_page::Page::default())),
        ("powershell", Box::new(powershell::Page::default())),
    ]
}

static SCRIPTS: LazyLock<HashMap<&str, String>> = LazyLock::new(|| {
    include_str!("../assets/scripts.ps1").split("\n#@ ").skip(1).filter_map(|s| s.split_once('\n')).map(|(n, b)| (n.trim(), b.to_string())).collect()
});

/// A value as a PowerShell literal; text is never expanded.
fn literal(v: &Value) -> String {
    match v {
        Value::Null => "$null".into(),
        Value::Bool(b) => format!("${b}"),
        Value::Number(n) => n.to_string(),
        Value::String(s) => proc::ps_quote(s),
        Value::Array(a) => format!("@({})", a.iter().map(literal).collect::<Vec<_>>().join(",")),
        Value::Object(_) => "$null".into(),
    }
}

/// Sections of assets/scripts.ps1 with their variables in front.
fn script(names: &[&str], vars: &Value) -> String {
    let mut s = String::new();
    for (k, v) in vars.as_object().into_iter().flatten() {
        s += &format!("${k} = {}\n", literal(v));
    }
    for n in names {
        s += &SCRIPTS[n];
        s.push('\n');
    }
    s
}

fn ps(names: &[&str], vars: &Value, seconds: u64) -> Result<String, String> {
    proc::ps(&script(names, vars), Duration::from_secs(seconds))
}

fn ps_json(names: &[&str], vars: &Value, seconds: u64) -> Result<Value, String> {
    let out = ps(names, vars, seconds)?;
    if out.trim().is_empty() {
        return Ok(Value::Null);
    }
    serde_json::from_str(out.trim_start_matches('\u{feff}')).map_err(|e| format!("{e}: {}", out.chars().take(200).collect::<String>()))
}

/// PowerShell turns a list of one into the item itself.
fn list(v: &Value) -> Vec<Value> {
    match v {
        Value::Array(a) => a.clone(),
        Value::Null => vec![],
        o => vec![o.clone()],
    }
}

/// Authenticode of each file: (status, certificate subject). A file that could not be checked is missing.
fn signatures(files: &[String]) -> Result<HashMap<String, (String, String)>, String> {
    let v = ps_json(&["signatures"], &serde_json::json!({ "paths": files }), 300)?;
    Ok(list(&v).iter().map(|r| (text(r, "path").to_string(), (text(r, "status").to_string(), text(r, "signer").to_string()))).collect())
}

fn text<'a>(v: &'a Value, k: &str) -> &'a str {
    v[k].as_str().unwrap_or("")
}

fn now() -> i64 {
    chrono::Utc::now().timestamp_millis()
}

/// Local date and time, short.
fn when(t: &dh_core::i18n::I18n, ms: i64) -> String {
    use chrono::TimeZone;
    chrono::Local.timestamp_millis_opt(ms).single().map_or("--".into(), |d| d.format(t.tx("%d/%m/%Y %H:%M", "%Y-%m-%d %H:%M")).to_string())
}

fn random_hex<const N: usize>() -> std::io::Result<String> {
    let mut b = [0u8; N];
    getrandom::fill(&mut b).map_err(|e| std::io::Error::other(e.to_string()))?;
    Ok(hex(&b))
}

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

/// What a long job tells while it works.
#[derive(Clone)]
struct Live {
    ctx: eframe::egui::Context,
    text: Arc<Mutex<(Option<f32>, VecDeque<String>)>>,
    stop: Arc<AtomicBool>,
}
impl Live {
    fn line(&self, s: impl Into<String>) {
        let mut t = self.text.lock().unwrap_or_else(|p| p.into_inner());
        t.1.push_back(s.into());
        while t.1.len() > 4000 {
            t.1.pop_front();
        }
        self.ctx.request_repaint_of(eframe::egui::ViewportId::ROOT);
    }
    fn last_line(&self) -> String {
        self.text.lock().unwrap_or_else(|p| p.into_inner()).1.back().cloned().unwrap_or_default()
    }
    fn part(&self, f: Option<f32>) {
        self.text.lock().unwrap_or_else(|p| p.into_inner()).0 = f;
        self.ctx.request_repaint_of(eframe::egui::ViewportId::ROOT);
    }
}

/// A job with progress, a log and a way to stop it.
struct Task<T> {
    job: ui::Job<T>,
    live: Option<Live>,
}
impl<T> Default for Task<T> {
    fn default() -> Self {
        Self { job: ui::Job::default(), live: None }
    }
}
impl<T: Send + 'static> Task<T> {
    fn start(&mut self, ctx: &eframe::egui::Context, f: impl FnOnce(&Live) -> T + Send + 'static) {
        if self.job.running() {
            return;
        }
        let l = Live { ctx: ctx.clone(), text: Arc::default(), stop: Arc::default() };
        self.live = Some(l.clone());
        self.job.start(ctx, move || f(&l));
    }
    fn running(&self) -> bool {
        self.job.running()
    }
    fn poll(&mut self) -> Option<Result<T, ()>> {
        self.job.poll()
    }
    fn stop(&self) {
        if let Some(l) = &self.live {
            l.stop.store(true, std::sync::atomic::Ordering::Relaxed);
        }
    }
    fn last(&self) -> String {
        self.live.as_ref().and_then(|l| l.text.lock().ok()?.1.back().cloned()).unwrap_or_default()
    }
    fn part(&self) -> Option<f32> {
        self.live.as_ref()?.text.lock().ok()?.0
    }
    /// Everything it said, newest at the bottom.
    fn log(&self, ui: &mut eframe::egui::Ui, id: &str, height: f32) {
        use eframe::egui::{Label, RichText, ScrollArea};
        let Some(l) = &self.live else { return };
        let t = l.text.lock().unwrap_or_else(|p| p.into_inner());
        let row = ui.text_style_height(&eframe::egui::TextStyle::Body);
        ScrollArea::both().id_salt(id).max_height(height).auto_shrink([false, true]).stick_to_bottom(true).show_rows(ui, row, t.1.len(), |ui, r| {
            for i in r {
                ui.add(Label::new(RichText::new(&t.1[i]).font(dh_core::theme::mono(12.0)).color(P.soft)).extend());
            }
        });
    }
    /// Spinner, what is happening and a bar when the size is known.
    fn progress(&self, ui: &mut eframe::egui::Ui, what: &str) {
        ui.horizontal(|ui| {
            dh_core::ui::spinner(ui);
            ui.label(what);
            if let Some(f) = self.part() {
                ui::bar(ui, f, P.corona, 160.0);
            }
        });
        let l = self.last();
        if !l.is_empty() {
            ui.add(eframe::egui::Label::new(eframe::egui::RichText::new(l).font(dh_core::theme::mono(12.0)).color(P.muted)).truncate());
        }
    }
}

/// A line with its text on the left and what can be done with it on the right.
fn row(ui: &mut eframe::egui::Ui, name: &str, detail: &str, right: impl FnOnce(&mut eframe::egui::Ui)) {
    use eframe::egui::{Align, Label, Layout, RichText};
    ui.horizontal(|ui| {
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            right(ui);
            if detail.is_empty() {
                ui.with_layout(Layout::left_to_right(Align::Center), |ui| ui.add(Label::new(RichText::new(name).font(dh_core::theme::medium(13.0)).color(P.strong)).truncate()));
                return;
            }
            ui.with_layout(Layout::top_down(Align::Min), |ui| {
                ui.spacing_mut().item_spacing.y = 2.0;
                ui.add(Label::new(RichText::new(name).font(dh_core::theme::medium(13.0)).color(P.strong)).wrap());
                ui.add(Label::new(RichText::new(detail).size(12.0).color(P.muted)).wrap());
            });
        });
    });
}

/// Error codes of this crate in words; anything else is shown as Windows said it.
fn explain(t: &dh_core::i18n::I18n, e: &str) -> String {
    let mut p = e.split(':');
    match p.next().unwrap_or("") {
        "administrator" | "admin" => t.tx("Esta cópia do DarkHub não está como administrador.", "This copy of DarkHub is not running as administrator.").into(),
        "cancelled" => t.tx("Cancelado.", "Cancelled.").into(),
        "winget-missing" => t.tx("O winget não está neste Windows. Restaure o Instalador de Aplicativos em Pós-instalação, na aba Partes do Windows.", "winget is not on this Windows. Restore App Installer in Post-install, Parts of Windows tab.").into(),
        "too-many" => t.t("secx.err.tooMany").replace("{n}", p.next().unwrap_or("?")).replace("{max}", p.next().unwrap_or("?")),
        "no-entries" => t.t("secx.err.noEntries").into(),
        "defender-inactive" => t.t("secx.err.defenderInactive").into(),
        "not-effective" => t.t("secx.err.notEffective").into(),
        "no-snapshot" => t.t("secx.err.noSnapshot").into(),
        "dns-offline" => format!("{} {}", t.tx("O DNS das placas conectadas voltou. Conecte esta e desfaça de novo:", "The DNS of the connected adapters is back. Connect this one and undo again:"), p.next().unwrap_or("?")),
        "hosts-not-written" => t.t("secx.err.hostsNotWritten").into(),
        "unterminated-block" => t.t("secx.err.unterminated").into(),
        "rules-left" => t.t("secx.err.rulesLeft").into(),
        "no-folder" => t.tx("Essa pasta não existe.", "That folder does not exist.").into(),
        "system" => t.tx("Por segurança, esta pasta não pode ser limpa: ela é do Windows ou guarda os seus arquivos.", "For safety this folder cannot be cleaned: it belongs to Windows or holds your files.").into(),
        "onedrive" => t.tx("Esta pasta fica no OneDrive: apagar aqui apaga também na nuvem e nos seus outros PCs.", "This folder is in OneDrive: deleting here also deletes in the cloud and on your other PCs.").into(),
        "no-wifi" => t.tx("Este PC não tem Wi-Fi ou o serviço de Wi-Fi está desligado.", "This PC has no Wi-Fi, or the Wi-Fi service is off.").into(),
        "no-module" => t.t("darkos.noModule").into(),
        "NO_RESTORE_POINT" => t.tx("O Windows não criou o ponto de restauração. Confira se a Proteção do Sistema está ligada.", "Windows did not create the restore point. Check that System Protection is on.").into(),
        "system folder" => t.tx("Por segurança, este arquivo não volta sozinho para uma pasta do Windows ou de programas. Escolha outra pasta.", "For safety this file does not go back to a Windows or program folder by itself. Choose another folder.").into(),
        "iso-inside" => t.tx("A ISO está dentro do pendrive que seria apagado. Copie a ISO para o PC primeiro.", "The ISO is inside the USB drive that would be erased. Copy the ISO to the PC first.").into(),
        "linked" => t.tx("Este caminho é um atalho para uma pasta do Windows ou de programas. Por segurança, nada foi mudado lá.", "This path is a link to a Windows or program folder. For safety nothing was changed there.").into(),
        "other-file" => t.tx("O arquivo que está agora neste lugar não é o que foi reconhecido. Use Analisar arquivos para conferir este.", "The file that is now in this place is not the one that was recognized. Use Check files to check this one.").into(),
        "SHA-256" => t.tx("O arquivo não é igual ao original: ficou incompleto ou foi alterado. Tente de novo.", "The file is not the same as the original: it is incomplete or was changed. Try again.").into(),
        "nothing to restore" => t.tx("Não há plano de energia anterior para restaurar.", "There is no previous power plan to restore.").into(),
        "" => t.tx("Não funcionou, e o Windows não disse o motivo.", "It did not work, and Windows gave no reason.").into(),
        s if s.starts_with("timeout") => format!("{} {}", t.tx("O Windows demorou demais para responder. Tente de novo.", "Windows took too long to answer. Try again."), e[7..].trim()).trim().into(),
        _ => e.into(),
    }
}

/// A name for controls that have none of their own (egui's combo box without a label).
fn named(r: &eframe::egui::Response, name: &str) {
    r.widget_info(|| eframe::egui::WidgetInfo::labeled(eframe::egui::Role::ComboBox, true, name));
}

/// The result of the last action of a page: (worked, text).
type Msg = Option<(bool, String)>;

fn message(ui: &mut eframe::egui::Ui, m: &Msg) {
    if let Some((ok, s)) = m {
        ui::notice(ui, if *ok { P.ok } else { P.bad }, s);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn every_script_is_valid_powershell_and_only_ascii() {
        assert!(include_str!("../assets/scripts.ps1").is_ascii());
        // only parsed, never run
        for n in SCRIPTS.keys() {
            proc::ps(&format!("[void][ScriptBlock]::Create({})", proc::ps_quote(&SCRIPTS[n])), Duration::from_secs(30)).unwrap_or_else(|e| panic!("{n}: {e}"));
        }
        assert!(SCRIPTS.len() > 30);
    }
    #[test]
    fn values_cannot_leave_their_quotes() {
        let v = serde_json::json!({ "a": "x'; throw 'no", "b": ["1", 2, true, null] });
        let s = format!("{}ConvertTo-Json @($a, $b.Count, $b[2]) -Compress", script(&[], &v));
        assert_eq!(proc::ps(&s, Duration::from_secs(30)).unwrap(), r#"["x\u0027; throw \u0027no",4,true]"#);
    }

    // ---------- whole screens: they read this PC, and every question is answered with "cancel"
    use dh_core::{Cx, i18n::{I18n, Lang}, sensors::Sensors, theme};
    use egui_kittest::{Harness, kittest::Queryable};

    fn harness<P: Page + 'static>(p: P, tab: &str) -> Harness<'static, P> {
        let sensors = Sensors::start(|| {});
        let mut p = p;
        p.open_tab(tab);
        let mut first = true;
        Harness::builder().with_size(eframe::egui::vec2(1100.0, 900.0)).build_ui_state(
            move |ui, p: &mut P| {
                if std::mem::take(&mut first) {
                    egui_extras::install_image_loaders(ui.ctx());
                    theme::install(ui.ctx());
                }
                p.show(ui, &mut Cx { t: &I18n::new(Lang::Pt), sensors: &sensors, go: &mut None });
            },
            p,
        )
    }
    fn wait<P>(h: &mut Harness<'_, P>, what: &str) {
        for _ in 0..600 {
            h.step();
            if h.query_by_label_contains(what).is_some() {
                return;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        panic!("waited too long for {what}");
    }

    /// The harness itself refuses controls that a screen reader could not name.
    #[test]
    fn every_tab_draws_with_named_controls() {
        for (id, tabs) in [
            ("dashboard", &[""] as &[&str]),
            ("darkos", &["", "system", "changes", "profiles", "recovery", "snapshots", "failures", "diagnostics"]),
            ("maintenance", &["", "turnoff", "wingetUpdates", "history"]),
            ("crashes", &["pc", "programs", "files"]),
            ("realtime", &["", "optimizer", "quarantine", "activity"]),
            ("security", &["", "lists", "hardening", "processes", "links", "network", "tracking", "rules"]),
            ("setuphub", &["", "drivers", "components"]),
            ("powershell", &["", "system", "apps", "disk", "network", "maintenance", "custom", "hosts"]),
        ] {
            for tab in tabs {
                let page = pages().into_iter().find(|p| p.0 == id).unwrap().1;
                let mut h = harness(Boxed(page), tab);
                for _ in 0..100 {
                    h.step();
                    std::thread::sleep(Duration::from_millis(if id == "darkos" { 60 } else { 15 }));
                }
            }
        }
    }
    struct Boxed(Box<dyn Page>);
    impl Page for Boxed {
        fn show(&mut self, ui: &mut eframe::egui::Ui, cx: &mut Cx) {
            self.0.show(ui, cx);
        }
        fn open_tab(&mut self, t: &str) {
            self.0.open_tab(t);
        }
    }

    #[test]
    fn picking_programs_asks_before_installing() {
        let mut h = harness(setup_page::Page::default(), "");
        h.step();
        h.get_by_label("Buscar programa").focus();
        h.step();
        h.get_by_label("Buscar programa").type_text("blender");
        (0..4).for_each(|_| _ = h.step());
        h.get_by_label_contains("Blender. ").click(); // from the list, whatever this PC has already
        h.step();
        h.step();
        h.get_by_label("Instalar 1 programa").click();
        wait(&mut h, "Instalar este programa?");
        h.get_by_label("Cancelar").click();
        h.step();
        h.step();
        assert!(h.query_by_label("Instalar este programa?").is_none() && h.query_by_label("Instalar 1 programa").is_some());
    }

    #[test]
    fn a_scam_link_is_explained() {
        let mut h = harness(security::Page::default(), "links");
        h.step();
        h.get_by_label("Link para analisar").focus();
        h.step();
        h.get_by_label("Link para analisar").type_text("http://paypal.com@203.0.113.5/login");
        h.step();
        h.step();
        h.get_by_label("Analisar link").click();
        wait(&mut h, "Tem um @");
        assert!(h.query_by_label_contains("número IP").is_some());
    }

    #[test]
    fn own_script_runs_only_after_yes() {
        let mut h = harness(powershell::Page::default(), "custom");
        h.state_mut().type_code("Write-Output (40 + 2)");
        h.step();
        h.step();
        h.get_by_label("Executar").click();
        wait(&mut h, "Write-Output (40 + 2)");
        h.get_by_label("Cancelar").click();
        h.step();
        h.step();
        assert!(h.query_by_label("42").is_none());
        h.get_by_label("Executar").click();
        h.step();
        h.step();
        h.get_all_by_label("Executar").last().unwrap().click();
        wait(&mut h, "42");
    }
}
