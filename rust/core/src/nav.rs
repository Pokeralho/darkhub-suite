//! The menu: sections, tools and search words.
use crate::i18n::{I18n, Lang};
use crate::theme::P;
use eframe::egui::Color32;
use std::sync::{Mutex, OnceLock, RwLock};

pub struct Item {
    pub id: &'static str,
    pub key: &'static str,
    pub icon: &'static str,
    pub words: &'static str,
}
pub struct Section {
    pub id: &'static str,
    pub icon: &'static str,
    pub items: &'static [Item],
}
impl Section {
    /// What opens from the menu: the tool itself when the section is only that one.
    pub fn front(&self) -> &'static str {
        match self.items {
            [one] => one.id,
            _ if self.id == "overview" => "home",
            _ => self.id,
        }
    }
    /// Short: it goes under the icon in the menu.
    pub fn name<'a>(&self, t: &'a I18n) -> &'a str {
        match self.id {
            "overview" => t.tx("Início", "Home"),
            "eclipse" => "DarkOS",
            "boost" => t.tx("Otimização", "Boost"),
            "gaming" => t.tx("Jogos", "Games"),
            "hardware" => t.tx("Hardware", "Hardware"),
            "system" => t.tx("Sistema", "System"),
            "utilities" => t.tx("Ferramentas", "Tools"),
            _ => t.tx("Online", "Online"),
        }
    }
    pub fn about<'a>(&self, t: &'a I18n) -> &'a str {
        match self.id {
            "eclipse" => about(t, "darkos"),
            "boost" => t.tx("Tudo o que dá mais FPS e menos atraso", "Everything for more FPS and less lag"),
            "gaming" => t.tx("Biblioteca, overlay, clipes e saves", "Library, overlay, clips and saves"),
            "hardware" => t.tx("Sensores, discos, tela, som, controles", "Sensors, drives, display, sound, input"),
            "system" => t.tx("Proteção, reparos e programas", "Protection, repairs and programs"),
            "utilities" => t.tx("Arquivos, vídeo, imagem e texto", "Files, video, pictures and text"),
            _ => t.tx("Rede, servidores e nossos serviços", "Network, servers and our services"),
        }
    }
    pub fn tint(&self) -> Color32 {
        match self.id {
            "boost" => P.lime,
            "gaming" => P.violet,
            "hardware" => P.sky,
            "system" => P.teal,
            "utilities" => P.peach,
            "services" => P.rose,
            _ => P.corona,
        }
    }
}

const fn i(id: &'static str, key: &'static str, icon: &'static str, words: &'static str) -> Item {
    Item { id, key, icon, words }
}

pub static SECTIONS: &[Section] = &[
    Section { id: "overview", icon: "Home", items: &[
        i("home", "nav.home", "Home", "dashboard painel resumo status saude lixo health summary junk"),
        i("guide", "nav.guide", "Grimoire", "ajuda como usar funcoes manual tutorial help how to functions"),
        i("presets", "nav.presets", "Puzzle", "extensoes plugins tema extensions"),
    ] },
    Section { id: "eclipse", icon: "Lily", items: &[
        i("darkos", "nav.darkos", "Lily", "recuperacao recovery mods iso pendrive perfil profile eclipse sistema system"),
    ] },
    Section { id: "boost", icon: "Zap", items: &[
        i("optimizer", "nav.optimizer", "Zap", "otimizar tweaks ajustes privacidade telemetria telemetry debloat registro registry privacy windows defender desinstalar uninstall ponto de restauracao restore point energia power plan plano"),
        i("maxfps", "nav.maxfps", "Overdrive", "fps maximo overclock oc undervolt bios uefi xmp docp expo resizable bar sam pbo curve gargalo desempenho reiniciar na bios bottleneck max performance restart into bios"),
        i("gpuoc", "nav.gpuoc", "GpuTune", "overclock placa de video gpu msi afterburner clock tensao voltagem voltage undervolt ventoinha fan curve curva power limit nvidia amd radeon intel arc graphics card"),
        i("tuning", "nav.tuning", "Tune", "ajuste fino avancado nucleos afinidade affinity cpu sets p-core e-core ccd v-cache x3d smt msi irq interrupcoes interrupts plano de energia parking epp nvidia profile inspector prioridade alta avancadas advanced cores"),
        i("ultra-latency", "nav.ultralatency", "Flame", "latencia timer input lag baixa latency"),
        i("darkpacer", "nav.darkpacer", "Activity", "limitar fps cap limiter frame pacing"),
        i("optiscaler", "nav.optiscaler", "Expand", "upscale upscaling manager fsr xess dlss dlss5 nvidia frame generation gerar quadros"),
        i("realtime", "nav.realtime", "ShieldCheck", "protecao antivirus virus prioridade regras otimizador memoria ram liberar cache vazamento protection rules optimizer memory leak"),
        i("driver", "nav.driver", "Board", "placa de video nvidia amd intel atualizar update chipset rede wifi audio bluetooth webcam camera backup restaurar versao antiga ddu graphics network"),
        i("startup", "nav.startup", "Rocket", "inicializacao iniciar boot servicos services tarefas tasks"),
    ] },
    Section { id: "gaming", icon: "Gamepad2", items: &[
        i("library", "nav.library", "LibraryBig", "jogos biblioteca games steam"),
        i("overlay", "nav.overlay", "Overlay", "fps na tela contador osd counter"),
        i("clips", "nav.clips", "Record", "gravar tela gravacao video clipe replay ultimos segundos obs shadowplay record screen recording clip"),
        i("benchmark", "nav.benchmark", "Scale", "comparar fps teste compare test"),
        i("savebackup", "nav.savebackup", "Archive", "salvar jogos progresso saves"),
        i("dll-injector", "nav.dllinjector", "Crosshair", "injetar dll"),
    ] },
    Section { id: "hardware", icon: "Chip", items: &[
        i("monitor", "nav.monitor", "Thermometer", "sensores temperatura cpu gpu ram memoria memory ventoinha hardware processos sensors temperature fan"),
        i("fans", "nav.fans", "Fan", "ventoinha fan cooler curva pwm rpm cpu gabinete bomba aio pump case barulho noise fancontrol"),
        i("rgb", "nav.rgb", "Lightbulb", "argb luz luzes led fita cor cores iluminacao aura mystic light fusion openrgb arco-iris lighting strip"),
        i("gpubench", "nav.gpubench", "Gpu", "placa de video teste graphics card stress"),
        i("disk-rescue", "nav.diskrescue", "HardDrive", "disco saude health particao recuperar arquivos apagados formatar clonar ssd hd smart partition recover deleted files clone"),
        i("spacesniffer", "nav.diskmap", "Treemap", "espaco em disco pastas grandes space folders"),
        i("usb", "nav.usb", "Usb", "pendrive portas flash drive"),
        i("display", "nav.display", "Monitor", "monitor hz taxa de atualizacao resolucao hdr brilho pixel morto screen refresh rate resolution dead pixel"),
        i("sound", "nav.sound", "Volume", "audio volume microfone mudo fone caixa de som mixer microphone mute headset speakers"),
        i("inputs", "nav.inputs", "Joystick", "gamepad joystick xbox playstation teclado mouse testar analogico drift polling hz clique duplo controller keyboard tester double click"),
    ] },
    Section { id: "system", icon: "AppWindow", items: &[
        i("setuphub", "nav.setuphub", "Package", "instalar programas programs apps winget formatar install"),
        i("cleaner", "nav.cleaner", "Eraser", "limpar lixo lixeira temporarios cache clean junk recycle bin"),
        i("crashes", "nav.crashes", "Shatter", "tela azul bsod erro travou fechou sozinho reiniciou minidump blue screen crash freeze"),
        i("security", "nav.security", "ShieldAlert", "virus antivirus firewall malware scan verificar"),
        i("maintenance", "nav.maintenance", "Clock", "agendar limpeza automatica schedule"),
        i("powershell", "nav.powershell", "Terminal", "terminal script comandos commands reparar repair"),
        i("desk", "nav.desk", "Palette", "barra de tarefas dock widgets taskbar tray relogio player letra lyrics visualizer papel de parede animado video gif wallpaper engine tema theme cursor ponteiro som cor de destaque modo escuro personalizar area de trabalho janela borda cantos titulo estilo macos gnome kde anel transparencia cor da luz style colour ring window border corners explorador de arquivos pasta file explorer folder desktop animated live accent dark mode sounds botao direito menu de contexto right click context menu"),
    ] },
    Section { id: "utilities", icon: "Wrench", items: &[
        i("converter", "nav.converter", "ArrowRightLeft", "converter imagem video audio pdf convert"),
        i("passwords", "nav.passwords", "Lock", "senhas cofre vault"),
        i("ocr", "nav.ocr", "ScanText", "texto da imagem text"),
        i("metadata", "nav.metadata", "Tag", "exif foto metadados photo"),
        i("texteditor", "nav.texteditor", "Edit3", "codigo bloco de notas code notes"),
        i("summarizer", "nav.summarizer", "FileText", "resumir texto summary"),
        i("autoclicker", "nav.autoclicker", "MousePointerClick", "clique macro mouse click"),
        i("devtools", "nav.devtools", "Code", "json regex cor programador color hash base64 jwt uuid"),
        i("decryption", "nav.decryption", "Hash", "cifra hash base64 cipher"),
    ] },
    Section { id: "services", icon: "Globe", items: &[
        i("networktools", "nav.networktools", "Network", "internet ping dns wifi velocidade speed ip"),
        i("downloads", "nav.downloads", "Download", "baixar arquivos files"),
        i("youtube", "nav.youtube", "PlaySquare", "baixar video musica mp3 playlist youtube music"),
        i("ssh", "nav.ssh", "Server", "servidor terminal remoto sftp server remote"),
        i("share", "nav.share", "UploadCloud", "enviar compartilhar print captura upload screenshot printscreen win shift s captura de tela recorte snipping tool substituir"),
        i("kakugan", "nav.kakugan", "Mask", "steam farm horas cartas asf hours cards idle"),
        i("anteiku", "nav.anteiku", "Coffee", "bot discord hospedagem hosting servidor nodejs python"),
        i("luluflix", "nav.luluflix", "Film", "filmes series movies"),
        i("juuzou", "nav.juuzou", "Clips", "baixar download torrent magnet jogos games"),
    ] },
];

/// The section a tool is in.
pub fn section(id: &str) -> Option<&'static Section> {
    SECTIONS.iter().find(|s| s.id == id || s.items.iter().any(|i| i.id == id))
}

/// What a tool is called everywhere: menu, tile and header. Short, so that the menu shows it whole.
pub fn name<'a>(t: &'a I18n, id: &str) -> &'a str {
    match id {
        "presets" => t.tx("Presets e extensões", "Presets and extensions"),
        "darkpacer" => "DarkPacer",
        "optiscaler" => "Upscale",
        "maxfps" => t.tx("FPS máximo", "Max FPS"),
        "fans" => t.tx("Ventoinhas", "Fans"),
        "rgb" => t.tx("Iluminação RGB", "RGB lighting"),
        "gpuoc" => t.tx("Overclock e undervolt", "Overclock & undervolt"),
        "tuning" => t.tx("Ajuste fino", "Fine tuning"),
        "ultra-latency" => "Ultra Low Latency",
        "benchmark" => t.tx("Antes e depois", "Before and after"),
        "clips" => t.tx("Clipes e gravação", "Clips and recording"),
        "desk" => t.tx("Área de trabalho", "Desktop"),
        "display" => t.tx("Tela", "Display"),
        "sound" => t.tx("Som", "Sound"),
        "inputs" => t.tx("Controles e teclado", "Controllers and keys"),
        "crashes" => t.tx("Travamentos", "Crashes"),
        "dll-injector" => t.tx("Injetor de DLL", "DLL injector"),
        "monitor" => "Monitor",
        "driver" => t.tx("Central de drivers", "Driver center"),
        "disk-rescue" => "Disk Studio",
        "optimizer" => t.tx("Otimizador", "Optimizer"),
        "cleaner" => t.tx("Limpeza", "Cleaner"),
        "startup" => t.tx("Inicialização", "Startup"),
        "security" => t.tx("Segurança", "Security"),
        "realtime" => t.tx("Tempo real", "Real-time"),
        "maintenance" => t.tx("Manutenção", "Maintenance"),
        "powershell" => "PowerShell",
        "converter" => t.tx("Conversor", "Converter"),
        "passwords" => t.tx("Senhas", "Passwords"),
        "ocr" => t.tx("Texto de imagem", "Text from pictures"),
        "metadata" => t.tx("Metadados", "Metadata"),
        "decryption" => t.tx("Cifras e hashes", "Ciphers and hashes"),
        "networktools" => t.tx("Rede", "Network"),
        "downloads" => "Downloads",
        "youtube" => t.tx("Vídeos e músicas", "Videos and music"),
        "ssh" => "SSH",
        "settings" => t.tx("Opções", "Settings"),
        _ => find(id).map(|i| t.t(i.key)).or_else(|| section(id).map(|s| s.name(t))).unwrap_or_default(),
    }
}

/// Asked once: this text is drawn on every frame, and the answer is on the disk.
static DARKOS: std::sync::LazyLock<bool> = std::sync::LazyLock::new(crate::sys::is_darkos);
/// `sys::is_darkos` for what is drawn.
pub fn on_darkos() -> bool {
    pretend().map_or(*DARKOS, |p| p != "invite")
}
/// Development builds only: `DARKHUB_DARKOS=fine|lost|update|invite` draws DarkOS as if it were so, without asking this PC.
pub fn pretend() -> Option<&'static str> {
    static P: std::sync::LazyLock<Option<String>> = std::sync::LazyLock::new(|| std::env::var("DARKHUB_DARKOS").ok());
    if cfg!(debug_assertions) { P.as_deref() } else { None }
}

/// What a tool is for, in a few words: its tile in the section and the line under its name.
pub fn about<'a>(t: &'a I18n, id: &str) -> &'a str {
    match id {
        "home" => t.tx("Tudo do seu PC, em um lugar só", "Everything about your PC, in one place"),
        "guide" => t.tx("O que cada ferramenta faz, função por função", "What each tool does, function by function"),
        "presets" => t.tx("Perfis prontos e extensões", "Ready profiles and extensions"),
        "library" => t.tx("Seus jogos de todas as lojas, com capas", "Your games from every store, with covers"),
        "overlay" => t.tx("FPS, temperaturas e uso por cima do jogo", "FPS, temperatures and usage over the game"),
        "darkpacer" => t.tx("Trava o FPS e deixa os quadros estáveis", "Locks the FPS and evens out the frames"),
        "optiscaler" => t.tx("DLSS, FSR e XeSS em dia em cada jogo", "DLSS, FSR and XeSS up to date in each game"),
        "maxfps" => t.tx("O que falta ligar, overclock e BIOS do seu PC", "What is still off, overclock and BIOS of your PC"),
        "fans" => t.tx("CPU, gabinete e bomba, pela temperatura", "CPU, case and pump, by the temperature"),
        "rgb" => t.tx("Cores da placa-mãe, memórias, fitas e teclado", "Colours of the board, memory, strips and more"),
        "gpuoc" => t.tx("Clock, tensão, energia e ventoinhas da placa", "Clock, voltage, power and fans of the card"),
        "tuning" => t.tx("Núcleos por jogo, interrupções, energia e NVIDIA", "Cores per game, interrupts, power and NVIDIA"),
        "ultra-latency" => t.tx("Prepara o Windows para o jogo e depois desfaz", "Readies Windows for the game, then undoes it"),
        "gpubench" => t.tx("Testa a placa de vídeo com uma cena 3D", "Tests the graphics card with a 3D scene"),
        "benchmark" => t.tx("Mede CPU, memória e disco, antes e depois", "Measures CPU, memory and disk, before and after"),
        "savebackup" => t.tx("Cópias dos saves, de volta quando precisar", "Copies of your saves, back when you need them"),
        "clips" => t.tx("Grava o jogo e guarda o que acabou de acontecer", "Records the game and keeps what just happened"),
        "desk" => t.tx("Barra, dock, widgets e papel de parede vivo", "Bar, dock, widgets and live wallpaper"),
        "display" => t.tx("Hz, resolução, HDR e testes do monitor", "Hz, resolution, HDR and tests of the monitor"),
        "sound" => t.tx("Volume de cada programa, fones e microfone", "Volume of each program, headset and microphone"),
        "inputs" => t.tx("Testa controle, teclado e mouse", "Tests the controller, keyboard and mouse"),
        "crashes" => t.tx("Por que o PC ou o jogo travou, e o que fazer", "Why the PC or the game crashed, and what to do"),
        "dll-injector" => t.tx("Carrega DLLs em programas seus", "Loads DLLs into your own programs"),
        "monitor" => t.tx("Sensores ao vivo de cada peça do PC", "Live sensors of every part of the PC"),
        "driver" => t.tx("Placa de vídeo e todos os drivers do PC", "The graphics card and every driver of the PC"),
        "disk-rescue" => t.tx("Saúde, partições e arquivos apagados", "Health, partitions and deleted files"),
        "spacesniffer" => t.tx("Veja em blocos o que ocupa o disco", "See in blocks what takes up the disk"),
        "usb" => t.tx("O que está em cada porta, e regras de pendrive", "What is in each port, and flash drive rules"),
        "optimizer" => t.tx("Ajustes do Windows, conferidos um a um", "Windows tweaks, each one checked"),
        "cleaner" => t.tx("Acha o lixo e só apaga com o seu sim", "Finds the junk and deletes only with your yes"),
        "startup" => t.tx("O que abre com o Windows e quanto pesa", "What opens with Windows, and how heavy it is"),
        "setuphub" => t.tx("Instala os seus programas de uma vez", "Installs your programs in one go"),
        "security" => t.tx("Blinda o Windows e confere links e programas", "Hardens Windows and checks links and programs"),
        "realtime" => t.tx("Vigia arquivos, processador e memória", "Watches files, processor and memory"),
        "maintenance" => t.tx("Limpeza e cuidados em dia marcado", "Cleaning and care on a schedule"),
        "darkos" if *DARKOS => t.tx("Recuperação e recursos do DarkOS", "Recovery and features of DarkOS"),
        "darkos" => t.tx("Ajustes do DarkOS, um a um, no seu Windows", "DarkOS tweaks for your Windows, one by one"),
        "converter" => t.tx("Imagem, vídeo, áudio, PDF e documentos", "Picture, video, audio, PDF and documents"),
        "downloads" => t.tx("Baixa em partes e retoma de onde parou", "Downloads in parts and resumes where it stopped"),
        "youtube" => t.tx("Vídeos, músicas e playlists", "Videos, music and playlists"),
        "passwords" => t.tx("Cofre criptografado, com senha mestra", "An encrypted vault, with a master password"),
        "ocr" => t.tx("Tira o texto de imagens e da tela", "Takes the text out of pictures and the screen"),
        "metadata" => t.tx("Dados escondidos de fotos, músicas, PDF e Office", "Hidden data in photos, music, PDF and Office"),
        "texteditor" => t.tx("Código e notas, em abas", "Code and notes, in tabs"),
        "summarizer" => t.tx("Resume textos longos no próprio PC", "Sums up long texts on the PC itself"),
        "autoclicker" => t.tx("Cliques e macros no seu ritmo", "Clicks and macros at your pace"),
        "devtools" => t.tx("JSON, regex, JWT, cores, hashes e mais", "JSON, regex, JWT, colours, hashes and more"),
        "decryption" => t.tx("Cifras, hashes e codificações", "Ciphers, hashes and encodings"),
        "powershell" => t.tx("Relatórios, scripts e reparos prontos", "Ready reports, scripts and repairs"),
        "networktools" => t.tx("Ping, DNS, velocidade e rota da internet", "Ping, DNS, speed and route of the internet"),
        "ssh" => t.tx("Terminal e arquivos dos seus servidores", "Terminal and files of your servers"),
        "share" => t.tx("Envie arquivos e capturas por link", "Send files and captures with a link"),
        "kakugan" => t.tx("Horas e cartas da Steam, no automático", "Steam hours and cards, by themselves"),
        "anteiku" => t.tx("Seu bot do Discord no ar 24 horas por dia", "Your Discord bot online around the clock"),
        "luluflix" => t.tx("Filmes e séries", "Movies and series"),
        "juuzou" => t.tx("Busca torrents de jogos e programas", "Finds torrents of games and programs"),
        "settings" => t.tx("Idioma, início com o Windows e atualizações", "Language, start with Windows and updates"),
        _ => section(id).filter(|s| s.id == id).map_or("", |s| s.about(t)),
    }
}

/// Opens another page, there on `tab` (a name that its `open_tab` knows).
pub fn go_to(cx: &mut crate::Cx, page: &'static str, tab: &str) {
    set_tab(page, tab);
    *cx.go = Some(page);
}
/// The same from any thread, with no page at hand (a notification, a shortcut, a window over a game): DarkHub comes to
/// the front there.
pub fn call(page: &'static str, tab: &str) {
    *CALLED.lock().unwrap_or_else(|e| e.into_inner()) = Some((page, tab.into()));
    if let Some(f) = ON_CALL.get() {
        f();
    }
}
/// Set by the app: shows the window.
pub static ON_CALL: OnceLock<Box<dyn Fn() + Send + Sync>> = OnceLock::new();
static CALLED: Mutex<Option<(&'static str, String)>> = Mutex::new(None);
/// The page that was called, once; its tab waits for it.
pub fn called() -> Option<&'static str> {
    let (page, tab) = CALLED.lock().unwrap_or_else(|e| e.into_inner()).take()?;
    *TAB.lock().unwrap_or_else(|e| e.into_inner()) = Some((page, tab));
    Some(page)
}
/// The tab that `page` shows when it opens next.
pub fn set_tab(page: &'static str, tab: &str) {
    *TAB.lock().unwrap_or_else(|e| e.into_inner()) = Some((page, tab.into()));
}
/// The tab that waits for this page, once.
pub fn take_tab(page: &str) -> Option<String> {
    TAB.lock().unwrap_or_else(|e| e.into_inner()).take().filter(|x| x.0 == page).map(|x| x.1)
}
static TAB: Mutex<Option<(&'static str, String)>> = Mutex::new(None);

type Switches = Vec<(&'static str, bool)>;
/// What the pages keep working in the background, as the app saw it in this frame, and what was asked of them.
static SWITCHES: Mutex<(Switches, Switches)> = Mutex::new((vec![], vec![]));
/// The switch of what another page keeps working (`Page::background`). None: it has none.
pub fn switch(page: &str) -> Option<bool> {
    SWITCHES.lock().unwrap_or_else(|e| e.into_inner()).0.iter().find(|s| s.0 == page).map(|s| s.1)
}
/// Turns it on or off, as on its own page.
pub fn set_switch(page: &'static str, on: bool) {
    SWITCHES.lock().unwrap_or_else(|e| e.into_inner()).1.push((page, on));
}
/// For the app, once per frame: says how they are and takes what was asked.
pub fn switches(now: Switches) -> Switches {
    let mut s = SWITCHES.lock().unwrap_or_else(|e| e.into_inner());
    s.0 = now;
    std::mem::take(&mut s.1)
}

/// Something that asks for the user, posted by any area at any time. The home page shows it; a click opens `page` on `tab`.
#[derive(Clone, PartialEq, Debug)]
pub struct Note {
    /// One of each: posting it again replaces the text.
    pub id: &'static str,
    pub icon: &'static str,
    /// Portuguese and English.
    pub text: [String; 2],
    pub page: &'static str,
    pub tab: String,
    /// Urgent: red instead of amber.
    pub bad: bool,
}
impl Note {
    pub fn text(&self, t: &I18n) -> &str {
        &self.text[usize::from(t.lang == Lang::En)]
    }
}
static NOTES: RwLock<Vec<Note>> = RwLock::new(vec![]);
pub fn note(n: Note) {
    let mut l = NOTES.write().unwrap_or_else(|e| e.into_inner());
    match l.iter_mut().find(|x| x.id == n.id) {
        Some(x) => *x = n,
        None => l.push(n),
    }
}
/// It was solved, or the user said that it is fine.
pub fn unnote(id: &str) {
    NOTES.write().unwrap_or_else(|e| e.into_inner()).retain(|x| x.id != id);
}
/// The urgent ones first.
pub fn notes() -> Vec<Note> {
    let mut l = NOTES.read().unwrap_or_else(|e| e.into_inner()).clone();
    l.sort_by_key(|n| !n.bad);
    l
}
/// What works at its limit now. It passes by itself, so it is no warning: the top of the home page only says it.
static BUSY: Mutex<Vec<Note>> = Mutex::new(vec![]);
pub fn busy() -> Vec<Note> {
    BUSY.lock().unwrap_or_else(|e| e.into_inner()).clone()
}
pub fn set_busy(l: Vec<Note>) {
    *BUSY.lock().unwrap_or_else(|e| e.into_inner()) = l;
}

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
/// The page that draws a menu id: `presets` for the screens of extensions, which it takes as a tab, and the one with the health of
/// the PC for the lower part of the home page.
pub fn host(id: &'static str) -> &'static str {
    match id {
        "home" => "dashboard",
        x if x.starts_with("ext__") => "presets",
        x => x,
    }
}
/// The id of a tool or of an extension screen that is in the menu.
pub fn id(name: &str) -> Option<&'static str> {
    // pages of their own until 1.0.0-alpha.1 and alpha.3
    let name = match name {
        "dlss5" => "optiscaler",
        "dashboard" => "home",
        x => x,
    };
    find(name).map(|i| i.id).or_else(|| EXTRA.read().unwrap_or_else(|e| e.into_inner()).iter().find(|x| x.id == name).map(|x| x.id))
}

/// Cards of extensions for the home page. Set by the area that runs extensions, so that no area depends on another.
pub struct Widgets {
    pub show: fn(&mut eframe::egui::Ui, &mut crate::Cx),
    /// The home page is no longer on screen.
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

/// The tools that answer to what was typed, the best one first; the settings are among them. The beginning of a word
/// wins over its middle ("ram" is not in "ferramentas"), and one wrong letter is forgiven when nothing else fits.
/// Of equals, the one that has it earlier among its words: they are written from the main one on.
pub fn find_tools(t: &I18n, query: &str) -> Vec<&'static str> {
    let query = plain(query);
    let typed: Vec<&str> = query.split_whitespace().collect();
    if typed.is_empty() {
        return vec![];
    }
    let words = |s: &str| s.split(|c: char| !c.is_alphanumeric()).map(String::from).collect::<Vec<_>>();
    let mut l: Vec<((u8, usize), &'static str)> = SECTIONS.iter().flat_map(|s| s.items.iter().map(move |i| (s.name(t), i))).chain([("", &SETTINGS)]).filter_map(|(section, i)| {
        let own = plain(&format!("{} {}", name(t, i.id), t.t(i.key))); // the longer name it had is still found
        let all = plain(&format!("{own} {section} {} {}", i.id, i.words));
        let (mine, any) = (words(&own), words(&all));
        let starts = |l: &[String], w: &str| l.iter().any(|k| k.starts_with(w));
        let rank = [typed.iter().all(|w| starts(&mine, w)), typed.iter().all(|w| starts(&any, w)), typed.iter().all(|w| all.contains(w)), typed.iter().all(|w| starts(&any, w) || any.iter().any(|k| one_off(k, w)))];
        Some(((rank.iter().position(|x| *x)? as u8, any.iter().position(|k| k.starts_with(typed[0]) || one_off(k, typed[0])).unwrap_or(any.len())), i.id))
    }).collect();
    l.sort_by_key(|x| x.0);
    let good = l.first().map_or(0, |x| x.0.0.max(1));
    l.into_iter().filter(|x| x.0.0 <= good).map(|x| x.1).collect()
}
/// `word` begins with what was typed but for one letter that is wrong, missing, too many or in the place of the next.
fn one_off(word: &str, typed: &str) -> bool {
    let (k, w): (Vec<char>, Vec<char>) = (word.chars().collect(), typed.chars().collect());
    if w.len() < 5 {
        return false; // too short: anything would do
    }
    (w.len() - 1..=w.len() + 1).filter_map(|n| k.get(..n)).any(|k| {
        let same = k.iter().zip(&w).take_while(|(a, b)| a == b).count();
        let (k, w) = (&k[same..], &w[same..]);
        k.get(1..) == w.get(1..) || k.get(1..) == Some(w) || Some(k) == w.get(1..) || matches!((k, w), ([a, b, x @ ..], [c, d, y @ ..]) if (a, b) == (d, c) && x == y)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::i18n::{I18n, Lang};
    #[test]
    fn names_and_icons_exist() {
        let mut icons = std::collections::HashSet::new();
        for t in [I18n::new(Lang::Pt), I18n::new(Lang::En)] {
            icons.clear();
            for s in SECTIONS {
                assert!(crate::ui::has_icon(s.icon), "{}", s.icon);
                assert!(s.items.len() <= 10, "{} is long", s.id);
                for i in s.items {
                    assert_ne!(t.t(i.key), i.key, "{}", i.id);
                    assert!((2..=22).contains(&name(&t, i.id).chars().count()), "{}", i.id);
                    assert!(crate::ui::has_icon(i.icon), "{}", i.icon);
                    assert!(icons.insert(i.icon), "{} is on two tools", i.icon);
                    assert!((5..=48).contains(&about(&t, i.id).chars().count()), "{}", i.id);
                    assert!(std::ptr::eq(section(i.id).unwrap(), s), "{} is in two places", i.id);
                }
            }
        }
    }
    #[test]
    fn darkos_has_its_own_place() {
        let s = section("darkos").unwrap();
        assert_eq!((s.id, s.front(), s.items.len()), ("eclipse", "darkos", 1));
        assert!(SECTIONS.iter().all(|s| s.front() == "home" || find(s.front()).is_some() || section(s.front()).is_some()));
        assert_eq!(SECTIONS[0].front(), "home");
    }
    #[test]
    fn notes_are_replaced_and_the_urgent_ones_come_first() {
        let n = |id, bad, text: &str| Note { id, icon: "Bell", text: [text.into(), text.into()], page: "driver", tab: String::new(), bad };
        note(n("test-a", false, "1"));
        note(n("test-b", true, "2"));
        note(n("test-a", false, "3"));
        let l: Vec<_> = notes().into_iter().filter(|n| n.id.starts_with("test-")).map(|n| (n.id, n.text[0].clone())).collect();
        assert_eq!(l, [("test-b", "2".to_string()), ("test-a", "3".to_string())]);
        unnote("test-a");
        unnote("test-b");
        assert!(!notes().iter().any(|n| n.id.starts_with("test-")));
    }
    #[test]
    fn a_tab_waits_only_for_its_page() {
        *TAB.lock().unwrap() = Some(("monitor", "gpu".into()));
        assert_eq!((take_tab("monitor").as_deref(), take_tab("monitor")), (Some("gpu"), None));
        *TAB.lock().unwrap() = Some(("monitor", "gpu".into()));
        assert_eq!((take_tab("driver"), take_tab("monitor")), (None, None));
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
        let t = I18n::new(Lang::Pt);
        let found = |q, id| find_tools(&t, q).contains(&id);
        assert!(found("espaço disco", "spacesniffer") && !found("xyz", "spacesniffer") && find_tools(&t, " ").is_empty());
        assert!(found("cofre", "passwords") && found("senhas", "passwords"), "the name it had is still found");
        assert!(found("disco", "disk-rescue") && found("lixeira", "cleaner") && found("antivirus", "security"), "what people call it");
        assert!(found("tradução", "settings") && found("configuracoes", "settings"));
    }
    #[test]
    fn enter_opens_what_was_meant() {
        let first = |lang, q| find_tools(&I18n::new(lang), q).first().copied();
        for (q, id) in [("ram", "monitor"), ("ip", "networktools"), ("tema", "presets"), ("pacer", "darkpacer"), ("disco", "spacesniffer"), ("defender", "optimizer"), ("memória", "monitor"), ("desinstalar", "optimizer"), ("ponto de restauração", "optimizer"), ("arquivos apagados", "disk-rescue"), ("otmizador", "optimizer"), ("limpesa", "cleaner"), ("afterburner", "gpuoc"), ("dirver", "driver"), ("bibliotecaa", "library")] {
            assert_eq!(first(Lang::Pt, q), Some(id), "{q}");
        }
        for (q, id) in [("ram", "monitor"), ("script", "powershell"), ("uninstall", "optimizer"), ("restore point", "optimizer"), ("power plan", "optimizer"), ("deleted files", "disk-rescue"), ("optmizer", "optimizer"), ("lib", "library")] {
            assert_eq!(first(Lang::En, q), Some(id), "{q}");
        }
    }
}
