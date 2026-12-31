//! The tweaks as the page shows them: the area each one is in, its icon, a short name and what it gives. The long texts of
//! the catalogue (written from the old edition) open under the row.
use crate::catalog::{Item, Risk, catalog};
use dh_core::i18n::I18n;
use dh_core::theme::P;
use eframe::egui::Color32;
use std::collections::HashMap;
use std::sync::LazyLock;

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Area {
    Games,
    Performance,
    Network,
    Graphics,
    Energy,
    Privacy,
    Visual,
    System,
    Services,
    Storage,
}
use Area::*;

impl Area {
    pub const ALL: [Area; 10] = [Games, Performance, Network, Graphics, Energy, Privacy, Visual, System, Services, Storage];
    /// For links from other pages.
    pub fn id(self) -> &'static str {
        match self {
            Games => "games",
            Performance => "performance",
            Network => "network",
            Graphics => "gpu",
            Energy => "energy",
            Privacy => "privacy",
            Visual => "visual",
            System => "system",
            Services => "services",
            Storage => "cleanup",
        }
    }
    pub fn name(self, t: &I18n) -> &'static str {
        match self {
            Games => t.tx("Jogos", "Games"),
            Performance => t.tx("Desempenho", "Performance"),
            Network => t.tx("Rede", "Network"),
            Graphics => t.tx("Placa de vídeo", "Graphics card"),
            Energy => t.tx("Energia", "Power"),
            Privacy => t.tx("Privacidade", "Privacy"),
            Visual => t.tx("Visual", "Look"),
            System => t.tx("Sistema", "System"),
            Services => t.tx("Serviços", "Services"),
            Storage => t.tx("Espaço", "Space"),
        }
    }
    pub fn line(self, t: &I18n) -> &'static str {
        match self {
            Games => t.tx("O jogo na frente de tudo", "The game before everything else"),
            Performance => t.tx("Programas que respondem na hora", "Programs that answer at once"),
            Network => t.tx("Menos espera em cada pacote", "Less waiting on each packet"),
            Graphics => t.tx("O driver sem economia, para PC que engasga", "The driver without power saving, for PCs that stutter"),
            Energy => t.tx("Plano, suspensão e o que pode dormir", "Plan, sleep and what may rest"),
            Privacy => t.tx("O que o Windows deixa de contar sobre você", "What Windows no longer tells about you"),
            Visual => t.tx("Menus, barra de tarefas e Explorador do seu jeito", "Menus, taskbar and Explorer your way"),
            System => t.tx("Como o Windows liga, avisa e se protege", "How Windows starts, warns and protects itself"),
            Services => t.tx("O que fica rodando sem você ver", "What keeps running out of sight"),
            Storage => t.tx("Gigabytes de volta no disco do Windows", "Gigabytes back on the Windows drive"),
        }
    }
    pub fn icon(self) -> &'static str {
        match self {
            Games => "Gamepad2",
            Performance => "Gauge",
            Network => "Network",
            Graphics => "Gpu",
            Energy => "Plug",
            Privacy => "EyeOff",
            Visual => "Palette",
            System => "AppWindow",
            Services => "Layers",
            Storage => "HardDrive",
        }
    }
    /// The hue of the part of the PC it is about.
    pub fn tint(self) -> Color32 {
        match self {
            Games | Graphics => P.violet,
            Performance | Services => P.sky,
            Network => P.lime,
            Energy | Visual => P.peach,
            Privacy => P.rose,
            System | Storage => P.teal,
        }
    }
    /// Words people type for it, in both languages.
    pub fn words(self) -> &'static str {
        match self {
            Games => "jogo jogos game games gaming gamer fps input lag stutter travada travadas engasgo mouse teclado",
            Performance => "desempenho performance rapido lento lentidao velocidade speed fast cpu ram memoria memory",
            Network => "rede network internet ping latencia latency wifi wi-fi dns conexao connection download",
            Graphics => "video gpu placa nvidia amd radeon geforce intel driver tela piscando flicker graphics card hags",
            Energy => "energia power bateria battery plano plan suspender sleep notebook laptop",
            Privacy => "privacidade privacy telemetria telemetry rastreamento tracking espionagem spy anuncio anuncios ads copilot recall ia ai cortana",
            Visual => "visual aparencia appearance look menu barra taskbar explorer explorador tema theme animacao animacoes animation transparencia",
            System => "sistema system seguranca security update boot inicializacao",
            Services => "servico servicos service services segundo plano background",
            Storage => "limpeza limpar clean cleanup disco disk espaco space temp temporarios lixo junk cache",
        }
    }
}

#[derive(Clone, Copy)]
pub struct About {
    pub area: Area,
    pub icon: &'static str,
    /// Portuguese and English.
    pub name: [&'static str; 2],
    pub gain: [&'static str; 2],
}
impl About {
    pub fn name(&self, t: &I18n) -> &'static str {
        t.tx(self.name[0], self.name[1])
    }
    pub fn gain(&self, t: &I18n) -> &'static str {
        t.tx(self.gain[0], self.gain[1])
    }
}

pub fn of(id: &str) -> Option<&'static About> {
    static ALL: LazyLock<HashMap<&str, About>> = LazyLock::new(|| {
        let mut all: HashMap<&str, About> = TABLE.iter().map(|&(id, area, icon, name, gain)| (id, About { area, icon, name, gain })).collect();
        // what is listed only as the whole of another tweak goes by the name of that one
        for i in &catalog().items {
            if let Some(only) = i.is_only() && !all.contains_key(only) && let Some(a) = all.get(i.id.as_str()).copied() {
                all.insert(only, a);
            }
        }
        all
    });
    ALL.get(id)
}

/// How a tweak is offered.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub enum Kind {
    /// Runs once.
    Once,
    /// Safe, for any PC, and nobody misses what it takes away: "turn on the missing ones" is about these.
    Essential,
    /// A matter of taste, or only for some PCs.
    Taste,
    /// Less security, or something may stop working: always asks.
    Careful,
}

pub fn kind(i: &Item, t: &I18n) -> Kind {
    if i.asks(t) {
        Kind::Careful
    } else if i.action {
        Kind::Once
    } else if i.risk != Risk::Safe || TASTE.contains(&i.id.as_str()) {
        Kind::Taste
    } else {
        Kind::Essential
    }
}

/// Safe, and still not for everybody: they change a habit, fix one problem or cost something.
const TASTE: &[&str] = &[
    "optimizer:disableMouseAcceleration", "tweak:globalTimer", "tweak:fastKeyboardRepeat", "optimizer:disableVisualEffects", "tweak:svchostGrouping",
    "tweak:disableStorageSense", "tweak:disableReservedStorage", "tweak:disableMpo", "tweak:overlayMinFps", "tweak:preferIPv4", "tweak:standbyNetworkOff", "tweak:telemetryExtended", "tweak:usbNoPowerDrainRecovery",
    "tweak:disablePowerThrottling", "tweak:disableNotifications", "tweak:keepClassicOutlook", "tweak:braveDebloat", "tweak:disableFastStartup", "tweak:verboseLogon",
    "tweak:legacyBootMenu", "tweak:ntpPool", "tweak:webdavLargeFiles", "optimizer:classicContextMenu", "optimizer:taskbarTweaks", "optimizer:explorerTweaks",
    "optimizer:darkModeAndColors", "tweak:disableWidgets", "tweak:taskbarAlignLeft", "tweak:hideSearchBox", "tweak:hideTaskViewButton", "tweak:showSecondsInClock",
    "tweak:explorerOpenThisPC", "tweak:showHiddenFiles", "tweak:explorerCompactMode", "tweak:addCopyMoveToContextMenu", "tweak:desktopIcons", "tweak:disableAeroShake",
    "tweak:disableLockscreenBlur", "tweak:hideHomeGallery", "tweak:classicStartMenu", "tweak:disableLockScreen", "tweak:hideSettingsHome", "tweak:batteryPercentage",
    "tweak:scrollbarsAlwaysVisible", "tweak:disableWindowSnapping", "tweak:numLockOnStartup", "tweak:hideStartRecommended",
    // who has a Razer or Logitech mouse, or the anti-theft of a laptop, may want them
    "tweak:blockPeripheralBloat", "tweak:disableWpbt",
];

/// The deep ones that count in games: they cost something or reach below the programs, down to what Windows does at startup.
pub fn advanced(i: &Item) -> bool {
    !i.action && (i.risk != Risk::Safe || i.reboot) && !crate::state::is_plan(&i.id) && of(&i.id).is_some_and(|a| ADVANCED.contains(&a.area))
}
/// The areas they are in, in the order of the page.
pub const ADVANCED: [Area; 5] = [Games, Graphics, Performance, Network, Energy];

/// The looks are many: the matters of taste go by where on the screen they show, first the one that does the whole place.
pub const PLACES: [([&str; 2], &[&str]); 4] = [
    (tx("Barra de tarefas", "Taskbar"), &["optimizer:taskbarTweaks", "tweak:taskbarAlignLeft", "tweak:hideSearchBox", "tweak:hideTaskViewButton", "tweak:disableWidgets", "tweak:showSecondsInClock", "tweak:batteryPercentage"]),
    (tx("Explorador de Arquivos", "File Explorer"), &["optimizer:explorerTweaks", "tweak:explorerOpenThisPC", "tweak:explorerCompactMode", "tweak:showHiddenFiles", "tweak:hideHomeGallery", "optimizer:classicContextMenu", "tweak:addCopyMoveToContextMenu"]),
    (tx("Cores e janelas", "Colours and windows"), &["optimizer:darkModeAndColors", "tweak:desktopIcons", "tweak:scrollbarsAlwaysVisible", "tweak:disableWindowSnapping", "tweak:disableAeroShake"]),
    (tx("Iniciar e login", "Start and sign-in"), &["tweak:classicStartMenu", "tweak:hideStartRecommended", "tweak:hideSettingsHome", "tweak:disableLockScreen", "tweak:disableLockscreenBlur", "tweak:numLockOnStartup"]),
];

/// A text in both languages, written like `I18n::tx` so that the list of texts for translators finds it too.
pub const fn tx(pt: &'static str, en: &'static str) -> [&'static str; 2] {
    [pt, en]
}

type Line = (&'static str, Area, &'static str, [&'static str; 2], [&'static str; 2]);

const TABLE: &[Line] = &[
    ("tweak:disableStickyKeys", Games, "Keyboard", tx("Shift 5 vezes sem aviso", "No prompt on Shift 5x"), tx("As Teclas de Aderência não abrem no meio do jogo", "Sticky Keys no longer pop up mid-game")),
    ("tweak:disableAccessibilityHotkeys", Games, "Keyboard", tx("Num Lock e Shift direito sem aviso", "No prompt on Num Lock and right Shift"), tx("Segurar a tecla não abre mais janela no jogo", "Holding the key no longer opens a window in game")),
    ("optimizer:disableMouseAcceleration", Games, "Mouse", tx("Mouse sem aceleração", "No mouse acceleration"), tx("O ponteiro anda exatamente o que a mão anda", "The pointer moves exactly as your hand does")),
    ("optimizer:disableGameBar", Games, "Video", tx("Sem gravação em segundo plano", "No background recording"), tx("A Game Bar para de gravar, também com Win+Alt+R", "The Game Bar stops recording, with Win+Alt+R too")),
    ("tweak:globalTimer", Games, "Timer", tx("Timer global", "Global timer"), tx("O timer rápido pedido por um programa vale para todos", "A fast timer asked by one program works for all")),
    ("optimizer:optimizeGameRoute", Games, "Gamepad2", tx("Prioridade para jogos", "Priority for games"), tx("Só para os jogos que pedem isso ao Windows", "Only for games that ask Windows for it")),
    ("tweak:fastKeyboardRepeat", Games, "Type", tx("Teclado mais rápido", "Faster keyboard"), tx("Segurar uma tecla repete na hora, no ritmo máximo", "Holding a key repeats at once, at full speed")),
    ("optimizer:timerTuning", Games, "Clock", tx("Timer constante", "Constant timer"), tx("Menos variação entre os quadros em alguns PCs", "Less variation between frames on some PCs")),
    ("optimizer:optimizeAudioLatency", Games, "Headphones", tx("Áudio com prioridade alta", "High priority audio"), tx("Vale até o som do Windows reiniciar", "Lasts until Windows audio restarts")),
    ("tweak:windowedGames", Games, "AppWindow", tx("Jogos em janela sem atraso", "Windowed games without delay"), tx("DirectX 10 e 11 sem borda como em tela cheia; vale o G-Sync", "Borderless DirectX 10 and 11 as in full screen; G-Sync too")),
    ("tweak:forcedClock", Games, "Clock", tx("Tirar o relógio forçado (HPET)", "Remove the forced clock (HPET)"), tx("Um guia antigo deixou este PC lendo a hora devagar", "An old guide left this PC reading the time slowly")),
    ("tweak:disableFth", Games, "Bug", tx("Sem memória lenta após falhas", "No slow memory after crashes"), tx("Para jogo que perdeu FPS após fechar sozinho", "For a game that lost FPS after crashing")),
    ("tweak:disableVBS", Games, "ShieldAlert", tx("Sem isolamento de núcleo", "No core isolation"), tx("Até 10% mais FPS, com menos proteção", "Up to 10% more FPS, with less protection")),
    ("tweak:hypervisorOff", Games, "Rocket", tx("Sem VBS e sem hipervisor", "No VBS and no hypervisor"), tx("Uns 5% mais FPS; sem WSL 2 e Hyper-V", "About 5% more FPS; WSL 2 and Hyper-V stop")),
    ("tweak:cpuMitigations", Games, "ShieldAlert", tx("Sem correção de Meltdown", "No Meltdown fix"), tx("1% a 2% em CPU antiga; abre uma falha", "1% to 2% on old processors; opens a flaw")),
    ("optimizer:optimizeRAM", Performance, "MemoryStick", tx("Liberar memória", "Free up memory"), tx("Efeito de alguns minutos", "Lasts a few minutes")),
    ("tweak:fasterMenus", Performance, "MousePointerClick", tx("Menus sem atraso", "Menus without delay"), tx("Abrem na hora, e o que inicia com o Windows também", "They open at once, and so does what starts with Windows")),
    ("optimizer:disableVisualEffects", Performance, "Sparkles", tx("Menos animações", "Fewer animations"), tx("Janelas abrem e fecham sem efeito", "Windows open and close without effects")),
    ("optimizer:edgeOptimizations", Performance, "AppWindow", tx("Edge fechado de verdade", "Edge really closed"), tx("Ele não fica mais rodando em segundo plano", "It no longer keeps running in the background")),
    ("tweak:disableFolderDiscovery", Performance, "Folder", tx("Pastas grandes mais rápidas", "Faster large folders"), tx("O Explorador não analisa cada arquivo antes de abrir", "Explorer does not scan every file before opening")),
    ("optimizer:kernelExtreme", Performance, "Cpu", tx("Programa em uso primeiro", "The program in use first"), tx("Ganho pequeno, e em muitos PCs nenhum", "A small gain, and none on many PCs")),
    ("optimizer:disableCoreIsolation", Performance, "ShieldAlert", tx("Modo hardcore", "Hardcore mode"), tx("Sem VBS nem hibernação; menos proteção", "VBS and hibernation off; less protection")),
    ("optimizer:flushDns", Network, "RefreshCw", tx("Limpar cache de DNS", "Flush the DNS cache"), tx("Para um site que não abre depois de mudar de endereço", "For a site that does not open after moving")),
    ("optimizer:networkExtreme", Network, "Send", tx("Pacotes sem espera (RSC)", "Packets without waiting (RSC)"), tx("Entrega cada pacote na hora; usa um pouco mais de CPU", "Delivers each packet at once; uses a little more CPU")),
    ("optimizer:advancedNetwork", Network, "Network", tx("Resposta rápida do TCP", "Fast TCP replies"), tx("Só para jogos em TCP; a maioria usa UDP", "Only for games on TCP; most use UDP")),
    ("tweak:preferIPv4", Network, "Globe", tx("Preferir IPv4", "Prefer IPv4"), tx("Evita espera quando o IPv6 da rede é ruim", "Avoids waits when the network's IPv6 is bad")),
    ("tweak:disableTeredo", Network, "Route", tx("Sem túnel Teredo", "No Teredo tunnel"), tx("Tira uma rede extra que confunde alguns jogos", "Removes an extra network that confuses some games")),
    ("tweak:nicGreen", Network, "Plug", tx("Placa de rede sem economia", "Network card without power saving"), tx("Para queda ou pico de ping na rede com fio", "For drops or ping spikes on a wired network")),
    ("tweak:disableIPv6", Network, "Ban", tx("Sem IPv6", "No IPv6"), tx("Só se o provedor tiver problema com ele", "Only if your provider has trouble with it")),
    ("tweak:disableMpo", Graphics, "Layers", tx("Corrigir tela piscando (MPO)", "Fix flickering (MPO)"), tx("Só se a tela pisca ou engasga em janela sem borda", "Only if borderless windows flicker or hitch")),
    ("tweak:overlayMinFps", Graphics, "Monitor", tx("Corrigir travadinhas em janelas", "Fix hitches in windows"), tx("Discord ou vídeo na outra tela travam o jogo; tente antes", "Discord or video beside the game makes it hitch; try first")),
    ("optimizer:cleanShaderCache", Graphics, "Eraser", tx("Limpar cache de shaders", "Clear the shader cache"), tx("Depois de trocar o driver; engasga nos primeiros minutos", "After a new driver; stutters in the first minutes")),
    ("tweak:nvidiaDisableDynamicPstate", Graphics, "Gauge", tx("NVIDIA no máximo o tempo todo", "NVIDIA always at full speed"), tx("Menos quedas de FPS; esquenta e gasta mais", "Fewer FPS dips; runs hotter and uses more power")),
    ("tweak:nvidiaDisableAsyncPstates", Graphics, "Activity", tx("NVIDIA: núcleo e memória juntos", "NVIDIA: core and memory together"), tx("Sem documentação; desfaça se nada mudar", "Undocumented; undo if nothing changes")),
    ("tweak:amdDisableUlps", Graphics, "Power", tx("AMD sempre acordada", "AMD always awake"), tx("Corrige tela preta ao voltar da suspensão", "Fixes black screens after sleep")),
    ("tweak:amdDisablePowerGating", Graphics, "Zap", tx("AMD com energia constante", "AMD with steady power"), tx("Sem documentação; desfaça se nada mudar", "Undocumented; undo if nothing changes")),
    ("tweak:amdDisableClockGating", Graphics, "Video", tx("AMD: gravação sem engasgo", "AMD: recording without stutter"), tx("Só até a RX Vega; nas RX 5000+ nada muda", "Only up to RX Vega; no change on RX 5000+")),
    ("tweak:amdDisableAspm", Graphics, "Route", tx("AMD: PCIe sem economia", "AMD: PCIe without power saving"), tx("A placa não espera o barramento acordar", "The card does not wait for the bus to wake")),
    ("tweak:intelDisableAsyncFlips", Graphics, "Monitor", tx("Intel: quadros em ordem", "Intel: frames in order"), tx("Para imagem cortada ou cintilando em jogos", "For tearing or flicker in games")),
    ("tweak:intelDisableAdaptiveVsync", Graphics, "RefreshCw", tx("Intel: V-Sync só pelo jogo", "Intel: V-Sync left to the game"), tx("O driver não liga e desliga sozinho", "The driver no longer toggles it by itself")),
    ("optimizer:msiMode", Graphics, "Cpu", tx("Interrupções modernas (MSI)", "Modern interrupts (MSI)"), tx("Ganho pequeno; muitas placas já usam", "A small gain; many cards already use them")),
    ("optimizer:powerPlanBalanced", Energy, "Scale", tx("Plano Equilibrado", "Balanced plan"), tx("O padrão do Windows", "The Windows default")),
    ("optimizer:powerPlanHighPerformance", Energy, "Zap", tx("Plano Alto desempenho", "High performance plan"), tx("Processador mais rápido; gasta mais energia", "A faster processor; uses more power")),
    ("optimizer:powerPlanUltimate", Energy, "Flame", tx("Plano Desempenho máximo", "Ultimate performance plan"), tx("Sem nenhuma economia; para PC de mesa", "No power saving at all; for desktops")),
    ("optimizer:powerPlanRestore", Energy, "RotateCcw", tx("Voltar ao plano anterior", "Back to the previous plan"), tx("O que estava ativo antes do DarkHub trocar", "The one in use before DarkHub changed it")),
    ("tweak:disablePowerThrottling", Energy, "Layers", tx("Segundo plano sem freio", "No brake on background apps"), tx("Para gravar, renderizar ou transmitir jogando", "For recording, rendering or streaming while you play")),
    ("tweak:standbyNetworkOff", Energy, "Wifi", tx("Sem internet com o notebook dormindo", "No internet while the laptop sleeps"), tx("Bateria dura mais e ele não esquenta na mochila", "Battery lasts longer and it stays cool in the bag")),
    ("optimizer:cpuUnpark", Energy, "Cpu", tx("Todos os núcleos acordados", "All cores awake"), tx("Vale no plano atual, na tomada; ganho pequeno", "For the current plan, plugged in; a small gain")),
    ("tweak:usbNoPowerDrainRecovery", Energy, "Usb", tx("USB ligado com a tela apagada", "USB stays on with the screen off"), tx("Para fone ou controle que cai quando a tela apaga", "For a headset or controller that drops when the screen is off")),
    ("tweak:s3Sleep", Energy, "Moon", tx("Suspensão clássica (S3)", "Classic sleep (S3)"), tx("O PC dorme de verdade; só em placas que ainda têm", "The PC really sleeps; only on boards that have it")),
    ("optimizer:blockAdsAndSuggestions", Privacy, "Ban", tx("Sem anúncios do Windows", "No Windows ads"), tx("Tira sugestões do Iniciar e da tela de bloqueio", "Removes suggestions from Start and the lock screen")),
    ("tweak:disableSettingsAccountAds", Privacy, "Tag", tx("Configurações sem propaganda", "Settings without ads"), tx("Sem ofertas de Microsoft 365, OneDrive e Game Pass", "No Microsoft 365, OneDrive or Game Pass offers")),
    ("tweak:disableStoreSearchResults", Privacy, "Search", tx("Pesquisa sem apps da loja", "Search without store apps"), tx("O Iniciar só mostra o que está instalado", "Start only shows what is installed")),
    ("optimizer:disableActivityHistory", Privacy, "History", tx("Sem histórico de atividades", "No activity history"), tx("O que você faz não é guardado nem enviado", "What you do is neither kept nor sent")),
    ("tweak:telemetryExtended", Privacy, "FileSearch", tx("Sem inventário nem pedidos de opinião", "No inventory, no feedback prompts"), tx("Também para a digitação por voz e a lista Mais usados", "Voice typing and the Most used list stop too")),
    ("tweak:disableTelemetryTasks", Privacy, "Calendar", tx("Sem tarefas de coleta", "No collection tasks"), tx("Desliga as tarefas agendadas que enviam dados", "Turns off the scheduled tasks that send data")),
    ("tweak:disableAutoLoggers", Privacy, "FileText", tx("Sem diagnóstico no boot", "No diagnostics at boot"), tx("Menos escrita no disco a cada vez que liga", "Fewer disk writes each time it starts")),
    ("tweak:disableErrorReporting", Privacy, "Bug", tx("Sem relatório de erros", "No error reports"), tx("Falhas não são enviadas à Microsoft", "Crashes are not sent to Microsoft")),
    ("tweak:disableDeliveryOptimization", Privacy, "UploadCloud", tx("Não repassar atualizações", "Do not share updates"), tx("Sua internet não envia atualizações a outros PCs", "Your internet does not send updates to other PCs")),
    ("tweak:disableClickToDo", Privacy, "MousePointerClick", tx("Sem Click to Do", "No Click to Do"), tx("A IA não analisa o que está na tela", "The AI does not look at your screen")),
    ("optimizer:disableCortana", Privacy, "Mic", tx("Sem Cortana", "No Cortana"), tx("Para versões antigas do Windows 10", "For old versions of Windows 10")),
    ("tweak:blockDeviceMetadata", Privacy, "Printer", tx("Sem app do fabricante", "No vendor apps"), tx("Nada é baixado ao ligar monitor ou impressora", "Nothing is downloaded when you plug in a device")),
    ("tweak:blockPeripheralBloat", Privacy, "Mouse", tx("Sem Synapse e Logi automáticos", "No automatic Synapse or Logi"), tx("O Windows Update não instala sozinho", "Windows Update does not install them by itself")),
    ("tweak:disableWpbt", Privacy, "Chip", tx("Placa-mãe não instala programas", "The motherboard installs nothing"), tx("Bloqueia utilitários que o firmware põe no Windows", "Blocks tools the firmware puts into Windows")),
    ("optimizer:disableAiAndAds", Privacy, "Bot", tx("Sem Recall, Copilot e Bing", "No Recall, Copilot or Bing"), tx("A pesquisa do Iniciar só mostra o que é seu", "Start search only shows what is yours")),
    ("tweak:disableNotifications", Privacy, "Bell", tx("Sem notificações", "No notifications"), tx("Nada aparece no canto, nem mensagens", "Nothing pops up in the corner, messages included")),
    ("tweak:keepClassicOutlook", Privacy, "Send", tx("Manter o Outlook clássico", "Keep classic Outlook"), tx("Sem o convite e sem a troca para o novo", "No prompt and no move to the new one")),
    ("tweak:braveDebloat", Privacy, "Shield", tx("Brave sem extras", "Brave without extras"), tx("Esconde Rewards, carteira, VPN e IA", "Hides Rewards, wallet, VPN and AI")),
    ("optimizer:disableTelemetry", Privacy, "EyeOff", tx("Telemetria no mínimo", "Minimum telemetry"), tx("O menor envio que a sua edição do Windows permite", "The least your edition of Windows allows")),
    ("optimizer:disableLocation", Privacy, "Target", tx("Sem localização", "No location"), tx("Nenhum app sabe onde o PC está", "No app knows where the PC is")),
    ("tweak:disableFindMyDevice", Privacy, "Laptop", tx("Sem Localizar meu dispositivo", "No Find my device"), tx("O PC não envia mais a posição dele", "The PC no longer sends its position")),
    ("optimizer:classicContextMenu", Visual, "MousePointer", tx("Menu completo no clique direito", "Full right-click menu"), tx("Sem precisar de Mostrar mais opções", "No need for Show more options")),
    ("optimizer:taskbarTweaks", Visual, "PanelLeft", tx("Barra de tarefas limpa", "A clean taskbar"), tx("À esquerda, sem pesquisa e sem visão de tarefas", "On the left, no search and no task view")),
    ("optimizer:taskbarEndTask", Visual, "XCircle", tx("Finalizar tarefa na barra", "End task on the taskbar"), tx("Fecha um programa travado com o clique direito", "Closes a frozen program with a right click")),
    ("optimizer:explorerTweaks", Visual, "FolderOpen", tx("Explorador direto ao ponto", "Explorer to the point"), tx("Abre em Este Computador, com extensões e compacto", "Opens on This PC, with extensions and compact")),
    ("tweak:showFileExtensions", Visual, "FileText", tx("Mostrar extensões", "Show extensions"), tx("Um .exe disfarçado de foto fica à vista", "An .exe posing as a photo is in plain sight")),
    ("optimizer:darkModeAndColors", Visual, "Moon", tx("Modo escuro", "Dark mode"), tx("No Windows e nos aplicativos", "In Windows and in apps")),
    ("tweak:disableWidgets", Visual, "LayoutGrid", tx("Sem widgets", "No widgets"), tx("O painel não abre nem roda em segundo plano", "The board neither opens nor runs in the background")),
    ("tweak:hideCopilotButton", Visual, "Bot", tx("Sem botão do Copilot", "No Copilot button"), tx("Mais espaço na barra", "More room on the taskbar")),
    ("tweak:hideMeetNow", Visual, "Video", tx("Sem Reunir agora", "No Meet now"), tx("Tira o ícone do Skype da barra", "Takes the Skype icon off the taskbar")),
    ("tweak:taskbarAlignLeft", Visual, "PanelLeft", tx("Barra à esquerda", "Taskbar on the left"), tx("Como no Windows 10", "As in Windows 10")),
    ("tweak:hideSearchBox", Visual, "Search", tx("Sem caixa de pesquisa", "No search box"), tx("A pesquisa continua no Iniciar", "Search stays in Start")),
    ("tweak:hideTaskViewButton", Visual, "Layers", tx("Sem botão Visão de tarefas", "No Task view button"), tx("Win + Tab continua abrindo", "Win + Tab still opens it")),
    ("tweak:showSecondsInClock", Visual, "Timer", tx("Segundos no relógio", "Seconds on the clock"), tx("Ao lado da hora, na barra", "Next to the time, on the taskbar")),
    ("tweak:batteryPercentage", Visual, "Battery", tx("Porcentagem da bateria", "Battery percentage"), tx("O número ao lado do ícone", "The number next to the icon")),
    ("tweak:explorerOpenThisPC", Visual, "HardDrive", tx("Abrir em Este Computador", "Open on This PC"), tx("O Explorador começa pelos discos", "Explorer starts with the drives")),
    ("tweak:explorerCompactMode", Visual, "List", tx("Listas mais juntas", "Tighter lists"), tx("Cabem mais arquivos na tela", "More files fit on the screen")),
    ("tweak:showHiddenFiles", Visual, "Eye", tx("Mostrar arquivos ocultos", "Show hidden files"), tx("Inclusive os do sistema; cuidado ao apagar", "System ones too; be careful when deleting")),
    ("tweak:addCopyMoveToContextMenu", Visual, "Copy", tx("Copiar para e Mover para", "Copy to and Move to"), tx("Dois atalhos no clique direito", "Two shortcuts on the right click")),
    ("tweak:hideHomeGallery", Visual, "Home", tx("Sem Início e Galeria", "No Home and Gallery"), tx("O painel do Explorador fica mais curto", "The side of Explorer gets shorter")),
    ("tweak:desktopIcons", Visual, "Monitor", tx("Ícones na área de trabalho", "Icons on the desktop"), tx("Este Computador, Painel de Controle, sua pasta e Rede", "This PC, Control Panel, your folder and Network")),
    ("tweak:classicStartMenu", Visual, "LayoutGrid", tx("Menu Iniciar anterior", "The previous Start menu"), tx("Nos Windows que receberam o novo aos poucos", "On Windows that got the new one gradually")),
    ("tweak:hideStartRecommended", Visual, "Star", tx("Iniciar sem Recomendados", "Start without Recommended"), tx("Algumas edições do Windows ignoram este", "Some editions of Windows ignore this one")),
    ("tweak:hideSettingsHome", Visual, "Settings", tx("Configurações sem página Início", "Settings without a Home page"), tx("Abre direto em Sistema", "Opens straight on System")),
    ("tweak:disableLockScreen", Visual, "Lock", tx("Direto para a senha", "Straight to the password"), tx("Sem a tela de imagem e relógio", "Without the picture and clock screen")),
    ("tweak:disableLockscreenBlur", Visual, "Image", tx("Tela de login sem desfoque", "Sign-in screen without blur"), tx("A imagem de fundo aparece nítida", "The background picture is sharp")),
    ("tweak:disableAeroShake", Visual, "Move", tx("Sacudir janela não minimiza", "Shaking a window does nothing"), tx("As outras janelas ficam onde estão", "The other windows stay where they are")),
    ("tweak:disableWindowSnapping", Visual, "LayoutTemplate", tx("Janelas não se encaixam sozinhas", "Windows do not snap"), tx("Arrastar até a borda não muda o tamanho", "Dragging to an edge does not resize")),
    ("tweak:scrollbarsAlwaysVisible", Visual, "ArrowDownUp", tx("Barras de rolagem à vista", "Scrollbars in sight"), tx("Elas não somem quando o mouse sai", "They do not hide when the mouse leaves")),
    ("tweak:numLockOnStartup", Visual, "Hash", tx("Num Lock ligado ao iniciar", "Num Lock on at startup"), tx("Para digitar o PIN no teclado numérico", "To type the PIN on the keypad")),
    ("tweak:longPaths", System, "FolderOpen", tx("Caminhos longos", "Long paths"), tx("Acaba o erro de caminho muito longo", "No more path too long errors")),
    ("tweak:registryBackup", System, "Archive", tx("Cópia automática do registro", "Automatic registry copy"), tx("Ajuda a recuperar um Windows que não liga", "Helps recover a Windows that does not start")),
    ("tweak:detailedBsod", System, "AlertTriangle", tx("Tela azul com detalhes", "Blue screen with details"), tx("Mostra qual erro e driver causaram a falha", "Shows which error and driver caused the crash")),
    ("tweak:disableFastStartup", System, "Power", tx("Desligamento completo", "A real shutdown"), tx("Resolve drivers que não voltam; liga um pouco mais devagar", "Fixes drivers that do not reset; starts a little slower")),
    ("tweak:verboseLogon", System, "List", tx("Ver o que o boot está fazendo", "See what the boot is doing"), tx("Mostra cada etapa ao ligar e desligar", "Shows each step at startup and shutdown")),
    ("tweak:legacyBootMenu", System, "Keyboard", tx("F8 no boot", "F8 at boot"), tx("Abre o Modo de Segurança como no Windows 7", "Opens Safe Mode as in Windows 7")),
    ("tweak:ntpPool", System, "Globe", tx("Relógio certo (pool.ntp.org)", "Right clock (pool.ntp.org)"), tx("Para relógio que vive atrasando", "For a clock that keeps drifting")),
    ("tweak:webdavLargeFiles", System, "Server", tx("Arquivos grandes em pasta de rede", "Large files on network folders"), tx("Sobe o limite do WebDAV de 50 MB para 4 GB", "Raises the WebDAV limit from 50 MB to 4 GB")),
    ("tweak:setUtcTime", System, "Clock", tx("Hora certa com Linux", "Right time with Linux"), tx("Só para quem usa Linux e Windows no mesmo PC", "Only with Linux and Windows on the same PC")),
    ("tweak:rdpUnsignedNoWarning", System, "Monitor", tx("Arquivos .rdp com o aviso antigo", ".rdp files with the old warning"), tx("Só se você abre os seus com frequência", "Only if you open your own ones often")),
    ("tweak:longerUpdatePause", System, "PauseCircle", tx("Pausar atualizações por mais tempo", "Pause updates for longer"), tx("Só aumenta o limite; nada é pausado agora", "Only raises the limit; nothing is paused now")),
    ("optimizer:preventAutoBitLocker", System, "Unlock", tx("Sem criptografia automática", "No automatic encryption"), tx("O Windows não liga o BitLocker por conta própria", "Windows does not turn BitLocker on by itself")),
    ("optimizer:removeCapabilities", System, "Trash2", tx("Remover recursos antigos", "Remove old features"), tx("Tira WordPad, Assistência Rápida, Hello Face e Recall", "Takes out WordPad, Quick Assist, Hello Face and Recall")),
    ("tweak:svchostGrouping", Services, "Layers", tx("Menos processos do Windows", "Fewer Windows processes"), tx("Junta os serviços e poupa um pouco de memória", "Groups the services and saves a little memory")),
    ("tweak:disableBackgroundApps", Services, "AppWindow", tx("Apps da loja só quando abertos", "Store apps only when open"), tx("Param de rodar e de avisar quando fechados", "They stop running and notifying when closed")),
    ("tweak:servicesManual", Services, "Settings2", tx("Serviços só quando precisar", "Services only when needed"), tx("Cerca de 160 deixam de abrir com o Windows", "About 160 no longer open with Windows")),
    ("optimizer:disableServices", Services, "XSquare", tx("Sem pesquisa nem rastreio", "No indexing or tracking"), tx("Menos trabalho do disco; buscar arquivos fica lento", "Less disk work; file search gets slow")),
    ("optimizer:cleanTemp", Storage, "Eraser", tx("Limpar temporários", "Clean temporary files"), tx("Apaga o que tem mais de 24 horas", "Deletes what is over 24 hours old")),
    ("optimizer:disableHibernation", Storage, "Moon", tx("Sem hibernação", "No hibernation"), tx("Devolve vários GB; notebooks deixam de hibernar", "Gives back several GB; laptops stop hibernating")),
    ("tweak:disableReservedStorage", Storage, "Archive", tx("Liberar espaço reservado", "Free reserved space"), tx("Cerca de 7 GB que o Windows guarda para atualizações", "About 7 GB Windows keeps for updates")),
    ("tweak:disableStorageSense", Storage, "HardDrive", tx("Windows não apaga sozinho", "Windows deletes nothing by itself"), tx("Lixeira e Downloads só são limpos por você", "Only you empty the Recycle Bin and Downloads")),
    ("optimizer:deepCleanOneDrive", Storage, "Cloud", tx("Desinstalar o OneDrive", "Uninstall OneDrive"), tx("Os arquivos que já estão no PC ficam", "Files already on the PC stay")),
];

#[cfg(test)]
mod tests {
    use super::*;
    use dh_core::{i18n::Lang, ui};
    use std::collections::HashSet;

    #[test]
    fn every_tweak_is_in_one_area_with_its_own_words() {
        let ids: HashSet<&str> = TABLE.iter().map(|l| l.0).collect();
        assert_eq!(ids.len(), TABLE.len(), "one line each");
        assert_eq!(of("tweak:taskbarEndTask").unwrap().name, of("optimizer:taskbarEndTask").unwrap().name, "the only part of another one");
        let listed: HashSet<&str> = catalog().listed().map(|i| i.id.as_str()).collect();
        assert_eq!(listed.symmetric_difference(&ids).collect::<Vec<_>>(), Vec::<&&str>::new());
        for l in TABLE {
            assert!(ui::has_icon(l.2), "{} has no icon {}", l.0, l.2);
            for (name, gain) in l.3.iter().zip(l.4) {
                assert!((3..=40).contains(&name.chars().count()) && (8..=62).contains(&gain.chars().count()), "{}: {name} | {gain}", l.0);
                assert!(!name.contains(['\u{2014}', '|']) && !gain.ends_with('.'), "{}", l.0);
            }
        }
        for n in [0, 1] {
            assert_eq!(TABLE.iter().map(|l| l.3[n]).collect::<HashSet<_>>().len(), TABLE.len(), "no two with the same name");
        }
        let t = I18n::new(Lang::Pt);
        let mut placed: Vec<&str> = PLACES.iter().flat_map(|p| p.1).copied().collect();
        let mut looks: Vec<&str> = catalog().listed().filter(|i| of(&i.id).unwrap().area == Area::Visual && kind(i, &t) == Kind::Taste).map(|i| i.id.as_str()).collect();
        (placed.sort_unstable(), looks.sort_unstable());
        assert_eq!(placed, looks);
        for a in Area::ALL {
            assert!(ui::has_icon(a.icon()) && TABLE.iter().any(|l| l.1 == a) && !a.line(&t).is_empty(), "{a:?}");
        }
    }

    /// What one click turns on in many places at once: nothing risky, nothing that asks, and the essentials are in it.
    #[test]
    fn only_what_is_good_for_any_pc_goes_in_bulk() {
        assert!(TASTE.iter().all(|id| catalog().get(id).is_some_and(|i| i.risk == Risk::Safe)), "the others are never in it anyway");
        for lang in [Lang::Pt, Lang::En] {
            let t = I18n::new(lang);
            let good: Vec<_> = catalog().listed().filter(|i| kind(i, &t) == Kind::Essential).collect();
            assert!(good.len() > 20 && good.iter().all(|i| i.risk == Risk::Safe && !i.asks(&t) && !i.action && i.conflicts.is_empty()), "{}", good.len());
            // a laptop that loses its battery asleep would lose the open work: never marked beforehand in a profile
            assert_eq!(kind(catalog().get("optimizer:disableHibernation").unwrap(), &t), Kind::Careful);
            assert!(catalog().recommended().iter().all(|id| kind(catalog().get(id).unwrap(), &t) == Kind::Essential));
            assert!(catalog().listed().filter(|i| i.security || i.risk == Risk::Advanced).all(|i| kind(i, &t) == Kind::Careful));
        }
    }
}
