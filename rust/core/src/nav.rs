//! The menu: same sections, names and search words as the Electron edition.
use crate::i18n::{I18n, Lang};
use std::sync::{OnceLock, RwLock};

pub struct Item {
    pub id: &'static str,
    pub key: &'static str,
    pub icon: &'static str,
    pub words: &'static str,
}
pub struct Section {
    pub id: &'static str,
    pub key: &'static str,
    pub items: &'static [Item],
}

const fn i(id: &'static str, key: &'static str, icon: &'static str, words: &'static str) -> Item {
    Item { id, key, icon, words }
}

pub const SECTIONS: &[Section] = &[
    Section { id: "overview", key: "nav.cat.overview", items: &[
        i("home", "nav.home", "Home", ""),
        i("dashboard", "nav.dashboard", "LayoutGrid", "resumo status saude health summary"),
        i("presets", "nav.presets", "Package", "extensoes plugins tema extensions"),
        i("realtime", "nav.realtime", "Gauge", "protecao antivirus virus prioridade regras protection rules"),
        i("darkos", "nav.darkos", "LifeBuoy", "recuperacao recovery mods"),
    ] },
    Section { id: "gaming", key: "nav.cat.gaming", items: &[
        i("darkpacer", "nav.darkpacer", "Activity", "limitar fps cap limiter frame pacing"),
        i("optiscaler", "nav.optiscaler", "Cpu", "upscaling fsr xess dlss"),
        i("dlss5", "nav.dlss5", "Sparkles", "dlss nvidia upscaling frame generation"),
        i("optimizer", "nav.optimizer", "Zap", "otimizar tweaks ajustes privacidade telemetria debloat registro registry privacy services"),
        i("ultra-latency", "nav.ultralatency", "Flame", "latencia timer input lag baixa latency"),
        i("dll-injector", "nav.dllinjector", "Crosshair", "injetar dll"),
        i("benchmark", "nav.benchmark", "Gauge", "comparar fps teste compare test"),
        i("gpubench", "nav.gpubench", "Gauge", "placa de video teste graphics card stress"),
        i("overlay", "nav.overlay", "Layers", "fps na tela contador osd counter"),
        i("savebackup", "nav.savebackup", "Archive", "salvar jogos progresso saves"),
    ] },
    Section { id: "diagnostics", key: "nav.cat.diagnostics", items: &[
        i("monitor", "nav.monitor", "Monitor", "sensores temperatura cpu gpu ram ventoinha hardware processos sensors temperature fan"),
        i("driver", "nav.driver", "MonitorCog", "placa de video nvidia amd intel atualizar update"),
        i("networktools", "nav.networktools", "Network", "internet ping dns wifi velocidade speed ip"),
        i("ssh", "nav.ssh", "Terminal", "servidor terminal remoto sftp server remote"),
        i("setuphub", "nav.setuphub", "Zap", "instalar programas apps winget formatar install"),
        i("maintenance", "nav.maintenance", "History", "agendar limpeza automatica schedule"),
        i("usb", "nav.usb", "Usb", "pendrive portas flash drive"),
        i("startup", "nav.startup", "Rocket", "inicializacao iniciar boot"),
    ] },
    Section { id: "utilities", key: "nav.cat.utilities", items: &[
        i("spacesniffer", "nav.diskmap", "LayoutGrid", "espaco em disco pastas grandes space folders"),
        i("disk-rescue", "nav.diskrescue", "HardDrive", "particao recuperar arquivos formatar partition recover"),
        i("cleaner", "nav.cleaner", "Eraser", "limpar lixo temporarios cache clean junk"),
        i("library", "nav.library", "LibraryBig", "jogos biblioteca games steam"),
        i("security", "nav.security", "ShieldAlert", "virus malware scan verificar"),
        i("passwords", "nav.passwords", "Lock", "senhas cofre vault"),
        i("decryption", "nav.decryption", "Fingerprint", "cifra hash base64 cipher"),
        i("converter", "nav.converter", "FileText", "converter imagem video audio pdf convert"),
        i("downloads", "nav.downloads", "Download", "baixar arquivos files"),
        i("youtube", "nav.youtube", "PlaySquare", "baixar video musica mp3 playlist youtube music"),
        i("ocr", "nav.ocr", "ScanText", "texto da imagem text"),
        i("metadata", "nav.metadata", "Image", "exif foto metadados photo"),
        i("texteditor", "nav.texteditor", "Edit3", "codigo bloco de notas code notes"),
        i("summarizer", "nav.summarizer", "Sparkles", "resumir texto summary"),
        i("autoclicker", "nav.autoclicker", "MousePointerClick", "clique macro mouse click"),
        i("devtools", "nav.devtools", "Code", "json regex cor programador color hash base64 jwt uuid"),
        i("powershell", "nav.powershell", "Terminal", "terminal script comandos commands"),
    ] },
    Section { id: "services", key: "nav.cat.services", items: &[
        i("kakugan", "nav.kakugan", "Eye", "steam farm horas cartas asf hours cards idle"),
        i("share", "nav.share", "UploadCloud", "enviar compartilhar print captura upload screenshot"),
        i("luluflix", "nav.luluflix", "Film", "filmes series movies"),
        i("juuzou", "nav.juuzou", "Download", "baixar download torrent magnet jogos games"),
        i("anteiku", "nav.anteiku", "Server", "bot discord hospedagem hosting servidor nodejs python"),
    ] },
];

/// At the foot of the menu, outside the sections; the search finds it too.
pub const SETTINGS: Item = i("settings", "nav.settings", "Settings", "idioma lingua traducao iniciar com o windows inicializacao bandeja atualizar atualizacao versao administrador pasta de dados language translation startup tray update version administrator data folder");

/// A screen that an installed extension adds to the menu, below the sections above. Ids start with `ext__`.
#[derive(Clone, PartialEq, Debug)]
pub struct Extra {
    pub id: &'static str,
    pub icon: &'static str,
    /// Portuguese and English.
    pub title: [String; 2],
}
impl Extra {
    pub fn title(&self, t: &I18n) -> &str {
        &self.title[usize::from(t.lang == Lang::En)]
    }
}
static EXTRA: RwLock<Vec<Extra>> = RwLock::new(vec![]);

/// The id as the menu needs it: kept for as long as the app runs, once per name.
pub fn extra_id(id: &str) -> &'static str {
    static IDS: RwLock<Vec<&'static str>> = RwLock::new(vec![]);
    let mut l = IDS.write().unwrap_or_else(|e| e.into_inner());
    match l.iter().find(|x| **x == id) {
        Some(x) => x,
        None => {
            let x: &'static str = Box::leak(id.to_string().into_boxed_str());
            l.push(x);
            x
        }
    }
}
/// The extensions changed: these are all their screens now.
pub fn set_extra(all: Vec<Extra>) {
    *EXTRA.write().unwrap_or_else(|e| e.into_inner()) = all;
}
/// Screens of extensions that match what was typed in the menu; all of them when nothing was.
pub fn extra(t: &I18n, query: &str) -> Vec<Extra> {
    let l = EXTRA.read().unwrap_or_else(|e| e.into_inner());
    l.iter().filter(|x| {
        let hay = plain(&format!("{} {} {}", x.title(t), t.t("nav.cat.extensions"), x.id));
        plain(query).split_whitespace().all(|w| hay.contains(w))
    }).cloned().collect()
}
/// The page that draws a menu id: `presets` for the screens of extensions, which it takes as a tab.
pub fn host(id: &'static str) -> &'static str {
    if id.starts_with("ext__") { "presets" } else { id }
}
/// The id of a tool or of an extension screen that is in the menu.
pub fn id(name: &str) -> Option<&'static str> {
    find(name).map(|i| i.id).or_else(|| EXTRA.read().unwrap_or_else(|e| e.into_inner()).iter().find(|x| x.id == name).map(|x| x.id))
}

/// Cards of extensions for the dashboard. Set by the area that runs extensions, so that no area depends on another.
pub struct Widgets {
    pub show: fn(&mut eframe::egui::Ui, &mut crate::Cx),
    /// The dashboard is no longer on screen.
    pub hidden: fn(),
}
pub static WIDGETS: OnceLock<Widgets> = OnceLock::new();

pub fn find(id: &str) -> Option<&'static Item> {
    SECTIONS.iter().flat_map(|s| s.items).find(|i| i.id == id)
}

/// Lower case, without accents.
pub fn plain(s: &str) -> String {
    s.to_lowercase().chars().map(|c| match c {
        'á' | 'à' | 'â' | 'ã' | 'ä' => 'a',
        'é' | 'è' | 'ê' | 'ë' => 'e',
        'í' | 'ì' | 'î' | 'ï' => 'i',
        'ó' | 'ò' | 'ô' | 'õ' | 'ö' => 'o',
        'ú' | 'ù' | 'û' | 'ü' => 'u',
        'ç' => 'c',
        'ñ' => 'n',
        c => c,
    }).collect()
}

/// Every word of the query appears in the name, the section or the related words.
pub fn matches(query: &str, label: &str, section: &str, item: &Item) -> bool {
    let hay = plain(&format!("{label} {section} {} {}", item.id, item.words));
    plain(query).split_whitespace().all(|w| hay.contains(w))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::i18n::{I18n, Lang};
    #[test]
    fn names_and_icons_exist() {
        let t = I18n::new(Lang::Pt);
        for s in SECTIONS {
            assert_ne!(t.t(s.key), s.key);
            for i in s.items {
                assert_ne!(t.t(i.key), i.key, "{}", i.id);
                assert!(crate::ui::has_icon(i.icon), "{}", i.icon);
            }
        }
    }
    #[test]
    fn extensions_in_the_menu() {
        let t = I18n::new(Lang::En);
        set_extra(vec![Extra { id: extra_id("ext__eu_x__main"), icon: "Package", title: ["Relatório".into(), "Report".into()] }]);
        assert_eq!((extra(&t, "").len(), extra(&t, "repor").len(), extra(&t, "zzz").len()), (1, 1, 0));
        assert_eq!((id("ext__eu_x__main").map(host), id("ext__eu_x__other"), id("share").map(host)), (Some("presets"), None, Some("share")));
        assert!(std::ptr::eq(extra_id("ext__eu_x__main"), extra_id("ext__eu_x__main")));
        set_extra(vec![]);
    }
    #[test]
    fn search_ignores_accents() {
        assert!(matches("espaço disco", "Mapa de disco", "Utilitários", find("spacesniffer").unwrap()));
        assert!(matches("tradução", "Configurações", "", &SETTINGS) && matches("tray", "Settings", "", &SETTINGS));
        assert!(!matches("xyz", "Mapa de disco", "", find("spacesniffer").unwrap()));
    }
}
