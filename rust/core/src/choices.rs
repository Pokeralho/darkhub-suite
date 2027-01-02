//! What the installer asks before the first opening: the language and what works in the background. It leaves the answers in a
//! folder where only administrators write, one for the whole PC, and DarkHub reads them at the first opening of each person who
//! has nothing of DarkHub yet. Who already has something never gains or loses a function by it.
use crate::guide::Text;
use crate::{settings, sys};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::Path;

/// Named like the one of `I18n`: the template of the translations finds the texts by it.
const fn tx(pt: &'static str, en: &'static str) -> Text {
    Text(pt, en)
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Group {
    /// Works with nothing else, and changes nothing that matters.
    Ready,
    /// Records, or changes something of Windows: off until the person turns it on, with the reason beside it.
    Sensitive,
    /// Needs an account or a choice that only the tool itself can ask for: explained, with no switch.
    Later,
}
impl Group {
    pub const ALL: [Self; 3] = [Self::Ready, Self::Sensitive, Self::Later];
    pub fn icon(self) -> &'static str {
        match self {
            Self::Ready => "Zap",
            Self::Sensitive => "ShieldAlert",
            Self::Later => "Settings",
        }
    }
    pub fn name(self) -> Text {
        match self {
            Self::Ready => tx("Prontas para usar", "Ready to use"),
            Self::Sensitive => tx("Gravam ou mudam algo no Windows", "Record or change something in Windows"),
            Self::Later => tx("Precisam de uma escolha sua lá dentro", "Need a choice of yours inside"),
        }
    }
    pub fn about(self) -> Text {
        match self {
            Self::Ready => tx("Já vêm ligadas. Cada uma desliga aqui ou depois, em Opções.", "They come turned on. Each one turns off here or later, in Settings."),
            Self::Sensitive => tx("Vêm desligadas. Leia o aviso antes de ligar.", "They come turned off. Read the warning before you turn one on."),
            Self::Later => tx("Não ligam daqui. Abra a ferramenta no DarkHub e configure.", "They do not turn on from here. Open the tool in DarkHub and set it up."),
        }
    }
}

/// How much it asks of the PC while it is on, in words: what a number would be depends on the PC.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Weight {
    /// Waits for a key or a time.
    Nothing,
    /// Looks at something from time to time.
    Light,
    /// Draws or records all the time.
    Some,
}
impl Weight {
    pub fn text(self) -> Text {
        match self {
            Self::Nothing => tx("Parada até ser usada", "Idle until used"),
            Self::Light => tx("Leve", "Light"),
            Self::Some => tx("Usa um pouco da placa de vídeo", "Uses a little of the graphics card"),
        }
    }
}

pub struct Feature {
    /// The one of the menu, or `DRIVER`.
    pub id: &'static str,
    pub icon: &'static str,
    pub name: Text,
    pub what: Text,
    pub weight: Weight,
    /// What the person has to know before turning it on.
    pub warning: Option<Text>,
    pub group: Group,
}
/// Not a page: the driver that reads the motherboard, for the sensors and the fans.
pub const DRIVER: &str = "pawnio";
/// The installation of `DRIVER` that was asked for ended, well or badly (then it was said). Until then the choice stays, so
/// that DarkHub closed in the middle brings it at the next start.
pub static BROUGHT: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
/// Needs `DRIVER` to do anything.
pub const FANS: &str = "fans";

const fn f(id: &'static str, icon: &'static str, group: Group, weight: Weight, name: Text, what: Text, warning: Option<Text>) -> Feature {
    Feature { id, icon, name, what, weight, warning, group }
}
pub static FEATURES: [Feature; 18] = {
    use Group::{Later, Ready, Sensitive};
    use Weight::{Light, Nothing, Some as Draws};
    [
        f("desk", "Palette", Ready, Draws, tx("Área de trabalho", "Desktop"), tx("Barra, dock, widgets e papel de parede do DarkHub no lugar dos do Windows. Some durante os jogos.", "Bar, dock, widgets and wallpaper of DarkHub instead of the ones of Windows. It leaves during games."), None),
        f("overlay", "Overlay", Ready, Light, tx("FPS por cima do jogo", "FPS over the game"), tx("FPS e temperaturas aparecem sozinhos quando um jogo abre. Ctrl+Shift+F9 esconde.", "FPS and temperatures show up by themselves when a game opens. Ctrl+Shift+F9 hides them."), None),
        f("monitor", "Thermometer", Ready, Light, tx("Alertas de temperatura", "Temperature alerts"), tx("Avisa quando o processador, a placa de vídeo ou um disco esquenta demais.", "Warns when the processor, the graphics card or a drive gets too hot."), None),
        f("savebackup", "Archive", Ready, Nothing, tx("Cópia dos saves", "Backup of saves"), tx("Guarda o progresso quando um jogo aberto pela Biblioteca fecha.", "Keeps the progress when a game opened from the Library closes."), None),
        f("networktools", "Network", Ready, Light, tx("Diário da internet", "Internet diary"), tx("Anota quando a internet cai e se foi na sua casa ou no provedor.", "Writes down when the internet drops and whether it was in your home or at the provider."), None),
        f("share", "UploadCloud", Ready, Nothing, tx("Captura da tela", "Screen capture"), tx("Print Screen e atalhos próprios recortam a tela em qualquer programa.", "Print Screen and hotkeys of its own cut the screen in any program."), None),
        f("maintenance", "Clock", Ready, Nothing, tx("Limpeza semanal", "Weekly cleaning"), tx("Apaga arquivos temporários uma vez por semana, com o PC livre.", "Deletes temporary files once a week, when the PC is free."), None),
        f("autoclicker", "MousePointerClick", Ready, Nothing, tx("Atalho do clicker", "Hotkey of the clicker"), tx("Ctrl+Shift+F6 liga e desliga os cliques automáticos. Sem o atalho, nada clica.", "Ctrl+Shift+F6 turns the automatic clicks on and off. Without the hotkey nothing clicks."), None),
        f("clips", "Record", Sensitive, Draws, tx("Replay instantâneo", "Instant replay"), tx("Guarda os últimos 30 segundos de jogo com Ctrl+Shift+F8.", "Keeps the last 30 seconds of the game with Ctrl+Shift+F8."), Some(tx("Grava a tela o tempo todo enquanto está ligado, só neste PC. Nada vira arquivo sem o atalho.", "It records the screen all the time while it is on, only on this PC. Nothing becomes a file without the hotkey."))),
        f("realtime", "ShieldCheck", Sensitive, Light, tx("Proteção em tempo real", "Real-time protection"), tx("Confere os arquivos que chegam nas pastas vigiadas.", "Checks the files that arrive in the watched folders."), Some(tx("Baixa listas públicas de arquivos perigosos, usa mais memória e isola o arquivo que reconhecer. O Windows Defender continua como está.", "It downloads public lists of dangerous files, uses more memory and isolates a file that it recognizes. Windows Defender stays as it is."))),
        f("sound", "Mic", Sensitive, Nothing, tx("Atalho do microfone", "Hotkey of the microphone"), tx("Ctrl+Alt+M silencia e reativa o microfone em qualquer programa.", "Ctrl+Alt+M mutes and unmutes the microphone in any program."), Some(tx("Apertado sem querer, deixa você mudo na chamada.", "Pressed by accident, it leaves you muted in the call."))),
        f(DRIVER, "Chip", Sensitive, Nothing, tx("Driver dos sensores (PawnIO)", "Driver of the sensors (PawnIO)"), tx("Abre as leituras da placa-mãe e do processador e o controle das ventoinhas.", "Opens the readings of the motherboard and of the processor, and the control of the fans."), Some(tx("É um driver assinado e de código aberto, mas alguns anti-cheats não aceitam drivers deste tipo. Se você joga online com anti-cheat, deixe desligado. Para tirar depois, remova o PawnIO nos aplicativos do Windows.", "It is a signed, open source driver, but some anti-cheats do not accept drivers of this kind. If you play online with an anti-cheat, leave it off. To take it out later, remove PawnIO in the apps of Windows."))),
        f(FANS, "Fan", Sensitive, Light, tx("Ventoinhas", "Fans"), tx("Gira as ventoinhas do gabinete e do processador por uma curva equilibrada de temperatura.", "Turns the fans of the case and of the processor by a balanced curve of temperature."), Some(tx("Toma da placa-mãe o controle enquanto o DarkHub está aberto e precisa do driver dos sensores. Nem toda placa deixa.", "It takes the control from the motherboard while DarkHub is open and needs the driver of the sensors. Not every board lets it."))),
        f("ultra-latency", "Flame", Later, Light, tx("Ultra Low Latency", "Ultra Low Latency"), tx("Prepara o Windows para um jogo e depois desfaz. Falta escolher o jogo.", "Readies Windows for a game, then undoes it. The game is still to be chosen."), None),
        f("tuning", "Tune", Later, Nothing, tx("Ajuste por jogo", "Tuning by game"), tx("Cada jogo com os núcleos que você escolher.", "Each game with the cores that you choose."), None),
        f("darkpacer", "Activity", Later, Light, tx("DarkPacer", "DarkPacer"), tx("Limita o FPS. Falta escolher o limite.", "Limits the FPS. The limit is still to be chosen."), None),
        f("ssh", "Server", Later, Light, tx("Túneis SSH", "SSH tunnels"), tx("Ligam com o DarkHub depois que você cadastra um servidor.", "They start with DarkHub once you add a server."), None),
        f("kakugan", "Mask", Later, Nothing, tx("Kakugan", "Kakugan"), tx("Pausa o farm enquanto você joga. Precisa da sua conta.", "Pauses the farm while you play. It needs your account."), None),
    ]
};
pub fn feature(id: &str) -> Option<&'static Feature> {
    FEATURES.iter().find(|f| f.id == id)
}
/// The ones with a switch.
pub fn switches() -> impl Iterator<Item = &'static Feature> {
    FEATURES.iter().filter(|f| f.group != Group::Later)
}

pub type On = BTreeMap<String, bool>;
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Preset {
    Recommended,
    All,
    Minimal,
}
impl Preset {
    pub const ALL: [Self; 3] = [Self::Recommended, Self::All, Self::Minimal];
    pub fn name(self) -> Text {
        match self {
            Self::Recommended => tx("Recomendado", "Recommended"),
            Self::All => tx("Tudo", "All"),
            Self::Minimal => tx("Mínimo", "Minimal"),
        }
    }
    pub fn about(self) -> Text {
        match self {
            Self::Recommended => tx("O que ajuda todo mundo, sem gravar nada e sem driver", "What helps everybody, with no recording and no driver"),
            Self::All => tx("Liga também as que gravam ou mudam algo. O driver e as ventoinhas ficam para você decidir", "Also turns on the ones that record or change something. The driver and the fans are left for you to decide"),
            Self::Minimal => tx("Nada em segundo plano. Ligue depois o que quiser", "Nothing in the background. Turn on later what you want"),
        }
    }
    /// Every switch, on or off. On Windows 10 the desktop is experimental: it is for who asks for it.
    pub fn on(self, eleven: bool) -> On {
        switches().map(|f| (f.id.into(), match self {
            Self::Recommended => f.group == Group::Ready && (eleven || f.id != "desk"),
            Self::All => ![DRIVER, FANS].contains(&f.id) && (eleven || f.id != "desk"),
            Self::Minimal => false,
        })).collect()
    }
    /// The one that these switches are.
    pub fn of(on: &On, eleven: bool) -> Option<Self> {
        Self::ALL.into_iter().find(|p| p.on(eleven) == *on)
    }
}
/// Changes one, and what depends on it: the fans do nothing without the driver.
pub fn flip(on: &mut On, id: &str, to: bool) {
    if let Some(x) = on.get_mut(id) {
        *x = to;
    }
    let other = match (id, to) {
        (FANS, true) => DRIVER,
        (DRIVER, false) => FANS,
        _ => return,
    };
    if let Some(x) = on.get_mut(other) {
        *x = to;
    }
}
/// `--functions=` of the silent install: `recommended`, `all`, `minimal`, or the ids that stay on, with commas. None: it has a name
/// that is not known.
pub fn parse(text: &str, eleven: bool) -> Option<On> {
    let text = text.trim().to_ascii_lowercase();
    match &*text {
        "recommended" => return Some(Preset::Recommended.on(eleven)),
        "all" => return Some(Preset::All.on(eleven)),
        "minimal" => return Some(Preset::Minimal.on(eleven)),
        _ => {}
    }
    let mut on = Preset::Minimal.on(eleven);
    for id in text.split(',').map(str::trim) {
        if !on.contains_key(id) {
            return None;
        }
        flip(&mut on, id, true);
    }
    Some(on)
}

pub const LANGUAGES: [&str; 2] = ["pt-BR", "en-US"];
pub fn language(text: &str) -> Option<&'static str> {
    LANGUAGES.into_iter().find(|l| l.eq_ignore_ascii_case(text.trim()))
}

/// What the installer hands over.
#[derive(Serialize, Deserialize, Clone, Default, PartialEq, Debug)]
#[serde(default)]
pub struct Choices {
    /// One of `LANGUAGES`, or none: the one of Windows.
    pub language: Option<String>,
    pub on: On,
}
impl Choices {
    /// Only what this version knows, whoever wrote it.
    fn clean(mut self) -> Self {
        self.language = self.language.as_deref().and_then(language).map(Into::into);
        self.on.retain(|id, _| switches().any(|f| f.id == id));
        self
    }
}

const FOLDER: &str = "Choices";
const FILE: &str = "choices.json";
/// From the installer, as administrator.
pub fn write(c: &Choices) -> Result<(), String> {
    write_in(&sys::admin_dir(FOLDER)?, c)
}
fn write_in(dir: &Path, c: &Choices) -> Result<(), String> {
    let b = serde_json::to_vec_pretty(&c.clone().clean()).map_err(|e| e.to_string())?;
    settings::write_atomic(&dir.join(FILE), &b).map_err(|e| e.to_string())
}
/// None: nobody was asked, or somebody who is not an administrator could have written it.
pub fn read() -> Option<Choices> {
    let dir = sys::known_admin_dir(FOLDER)?;
    read_in(&dir)
}
fn read_in(dir: &Path) -> Option<Choices> {
    let b = settings::read(&dir.join(FILE)).ok()??;
    serde_json::from_slice::<Choices>(settings::no_bom(&b)).ok().map(Choices::clean)
}

/// Whoever opens DarkHub now has nothing of it, of this edition or of the Electron one.
pub fn newcomer() -> bool {
    !settings::data_dir().join("settings.json").exists() && !settings::electron_dir().join("config.json").exists()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{nav, ui};

    #[test]
    fn every_function_is_a_page_with_an_icon() {
        let mut ids: Vec<_> = FEATURES.iter().map(|f| f.id).collect();
        for f in &FEATURES {
            assert!(f.id == DRIVER || nav::find(f.id).is_some(), "{}", f.id);
            assert!(ui::has_icon(f.icon), "{}", f.icon);
            assert_eq!(f.warning.is_some(), f.group == Group::Sensitive, "{}", f.id);
        }
        assert!(Group::ALL.iter().all(|g| ui::has_icon(g.icon())));
        ids.sort_unstable();
        ids.dedup();
        assert_eq!(ids.len(), FEATURES.len());
    }
    #[test]
    fn nothing_sensitive_comes_on_by_itself() {
        let on = Preset::Recommended.on(true);
        assert!(FEATURES.iter().all(|f| on.get(f.id).copied().unwrap_or_default() == (f.group == Group::Ready)));
        assert!(!Preset::Recommended.on(false)["desk"] && !Preset::All.on(false)["desk"]);
        let all = Preset::All.on(true);
        assert!(all["clips"] && !all[DRIVER] && !all[FANS]);
        assert!(Preset::Minimal.on(true).values().all(|x| !x));
        for eleven in [true, false] {
            assert!(Preset::ALL.into_iter().all(|p| Preset::of(&p.on(eleven), eleven) == Some(p)));
        }
    }
    #[test]
    fn the_fans_bring_their_driver() {
        let mut on = Preset::Recommended.on(true);
        flip(&mut on, FANS, true);
        assert!(on[FANS] && on[DRIVER] && Preset::of(&on, true).is_none());
        flip(&mut on, DRIVER, false);
        assert!(!on[FANS] && !on[DRIVER]);
        flip(&mut on, "kakugan", true); // it has no switch
        assert_eq!(Preset::of(&on, true), Some(Preset::Recommended));
    }
    #[test]
    fn what_the_command_line_takes() {
        assert_eq!(parse("Recommended", true), Some(Preset::Recommended.on(true)));
        let on = parse("desk, overlay", true).unwrap();
        assert!(on["desk"] && on["overlay"] && on.values().filter(|x| **x).count() == 2);
        assert!(parse("desk,kakugan", true).is_none() && parse("", true).is_none() && parse("desk,,share", true).is_none());
        assert_eq!((language("PT-br"), language("fr")), (Some("pt-BR"), None));
    }
    #[test]
    fn only_what_is_known_comes_out() {
        let d = std::env::temp_dir().join(format!("dh-choices-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        assert_eq!(read_in(&d), None);
        let c = Choices { language: Some("en-US".into()), on: Preset::Recommended.on(true) };
        write_in(&d, &c).unwrap();
        assert_eq!(read_in(&d), Some(c));
        std::fs::write(d.join(FILE), r#"{"language":"xx","on":{"desk":true,"kakugan":true,"what":true},"more":1}"#).unwrap();
        assert_eq!(read_in(&d), Some(Choices { language: None, on: [("desk".to_string(), true)].into() }));
        std::fs::write(d.join(FILE), "{").unwrap();
        assert_eq!(read_in(&d), None);
        std::fs::remove_dir_all(d).unwrap();
    }
}
