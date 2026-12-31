//! Our Start menu: every program of this PC, the most used first, and a search that also knows the settings of Windows.
//! The list is asked from Windows itself (`shell:AppsFolder`, what its own menu shows). Nothing that is typed leaves the PC
//! unless the person chooses to look for it on the web.
use super::apps::Memory;
use super::{Act, Lang, tx};
use desk_model::shell::{plain, score};
use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::time::{Duration, Instant};
use windows::Win32::Foundation::*;
use windows::Win32::Storage::EnhancedStorage::PKEY_Link_TargetParsingPath;
use windows::Win32::System::Com::*;
use windows::Win32::System::Threading::{GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_HIGHEST};
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::*;
use winreg::RegKey;
use winreg::enums::HKEY_CURRENT_USER;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct App {
    /// Its name inside `shell:AppsFolder`.
    pub id: String,
    pub name: String,
    /// In small letters without accents, for the search.
    pub plain: String,
    /// What its file is called, or Windows calls it: `notepad` finds it in any language.
    pub other: String,
    /// The program of its shortcut, when it has one.
    pub exe: String,
    /// How many times Windows saw it opened.
    pub used: u32,
}
impl App {
    pub fn new(id: &str, name: &str, exe: &str, used: u32) -> Self {
        let other = if exe.is_empty() { id.split('_').next().and_then(|i| i.rsplit(['.', '\\']).next()) } else { exe.rsplit('\\').next().and_then(|e| e.rsplit_once('.')).map(|e| e.0) };
        let other = plain(other.unwrap_or_default());
        Self { id: id.into(), name: name.into(), plain: plain(name), other: other.strip_prefix("windows").unwrap_or(&other).into(), exe: exe.into(), used }
    }
    pub fn key(&self) -> String {
        self.id.to_lowercase()
    }
    /// Of its small picture, apart from the larger one of the dock.
    pub fn face(&self) -> String {
        format!("s:{}", self.key())
    }
    pub fn target(&self) -> String {
        format!(r"shell:AppsFolder\{}", self.id)
    }
}
/// What is typed, whether the whole list is asked for, and how many lines of it are above.
#[derive(Clone, Debug, Default)]
pub struct Typed {
    pub query: String,
    pub all: bool,
    pub skip: usize,
}
/// One line of the search.
#[derive(Clone, Debug)]
pub struct Found {
    /// The place in the list of programs, or a drawing.
    pub app: Option<usize>,
    pub icon: &'static str,
    pub name: String,
    pub kind: &'static str,
    pub act: Act,
}

/// Uninstallers, manuals and pages of the web that installers leave among the programs.
fn worth(name: &str, exe: &str) -> bool {
    let (n, e) = (plain(name), exe.to_lowercase());
    !name.trim().is_empty()
        && !["uninstall", "desinstal", "readme", "leia-me", "release notes", "website", "web site", "documentation", "user guide", "user manual"].iter().any(|w| n.contains(w))
        && ![".txt", ".chm", ".html", ".htm", ".pdf", ".url", ".rtf", ".md"].iter().any(|x| e.ends_with(x))
        && !e.starts_with("http")
}
/// Asks Windows; a tenth of a second or two, on a thread of its own.
pub fn apps() -> Vec<App> {
    let used = usage();
    let own = |p: Result<PWSTR>| p.ok().and_then(|p| unsafe {
        let s = p.to_string().ok();
        CoTaskMemFree(Some(p.0.cast()));
        s
    });
    let read = || -> Result<Vec<App>> {
        let mut l = vec![];
        unsafe {
            let all: IShellItem = SHCreateItemFromParsingName(w!("shell:AppsFolder"), None)?;
            let e: IEnumShellItems = all.BindToHandler(None, &BHID_EnumItems)?;
            loop {
                let mut one = [None];
                let mut n = 0;
                if e.Next(&mut one, Some(&mut n)).is_err() || n == 0 {
                    return Ok(l);
                }
                let [Some(i)] = one else { return Ok(l) };
                let (Some(id), Some(name)) = (own(i.GetDisplayName(SIGDN_PARENTRELATIVEPARSING)), own(i.GetDisplayName(SIGDN_NORMALDISPLAY))) else { continue };
                let exe = i.cast::<IShellItem2>().ok().and_then(|i| own(i.GetString(&PKEY_Link_TargetParsingPath))).unwrap_or_default();
                if worth(&name, &exe) {
                    let used = used.get(&id.to_lowercase()).copied().unwrap_or(0);
                    l.push(App::new(&id, &name, &exe, used));
                }
            }
        }
    };
    let mut l = read().unwrap_or_default();
    l.sort_by(|a, b| a.plain.cmp(&b.plain));
    l
}
/// How often each program was opened, as Windows counts it for its own Start menu. Its names are written with ROT13.
fn usage() -> HashMap<String, u32> {
    let k = RegKey::predef(HKEY_CURRENT_USER).open_subkey(r"Software\Microsoft\Windows\CurrentVersion\Explorer\UserAssist\{CEBFF5CD-ACE2-4F4F-9178-9926F41749EA}\Count");
    k.map(|k| k.enum_values().flatten().filter_map(|(n, v)| Some((rot13(&n).to_lowercase(), u32::from_le_bytes(v.bytes.get(4..8)?.try_into().ok()?)))).collect()).unwrap_or_default()
}
fn rot13(s: &str) -> String {
    let turn = |c: char, a: u8| char::from((c as u8 - a + 13) % 26 + a);
    s.chars().map(|c| match c {
        'a'..='z' => turn(c, b'a'),
        'A'..='Z' => turn(c, b'A'),
        c => c,
    }).collect()
}
/// What the person pinned, and then the most used: places in `apps`.
pub fn first(apps: &[App], m: &Memory, n: usize) -> Vec<usize> {
    let pinned: Vec<usize> = m.start.iter().filter_map(|p| apps.iter().position(|a| a.key() == *p)).collect();
    let mut rest: Vec<usize> = (0..apps.len()).filter(|i| !pinned.contains(i)).collect();
    let times = |a: &App| a.used + m.used.get(&a.key()).copied().unwrap_or(0);
    rest.sort_by_key(|i| std::cmp::Reverse(times(&apps[*i])));
    pinned.into_iter().chain(rest).take(n).collect()
}

const SETTINGS: [(&str, &str, &str, &str); 34] = [
    ("display", "Tela", "Display", "resolucao monitor escala hdr brilho resolution scale brightness"),
    ("display-advanced", "Taxa de atualização da tela", "Refresh rate", "hz hertz 144 240 monitor"),
    ("display-advancedgraphics", "Elementos gráficos", "Graphics settings", "hags gpu agendamento placa de video"),
    ("sound", "Som", "Sound", "audio volume microfone fone microphone headset"),
    ("apps-volume", "Mixer de volume", "Volume mixer", "som audio programas"),
    ("notifications", "Notificações", "Notifications", "avisos nao perturbe do not disturb"),
    ("powersleep", "Energia e suspensão", "Power and sleep", "bateria battery desligar tela"),
    ("storagesense", "Armazenamento", "Storage", "disco espaco limpeza disk space"),
    ("multitasking", "Multitarefas", "Multitasking", "alt tab encaixe snap"),
    ("about", "Sobre este PC", "About this PC", "sistema versao system version ram processador"),
    ("bluetooth", "Bluetooth e dispositivos", "Bluetooth and devices", "fone controle mouse headset controller"),
    ("printers", "Impressoras e scanners", "Printers and scanners", "imprimir print"),
    ("mousetouchpad", "Mouse", "Mouse", "ponteiro velocidade pointer speed"),
    ("typing", "Digitação", "Typing", "teclado corretor keyboard"),
    ("usb", "USB", "USB", "dispositivos devices"),
    ("network-status", "Rede e internet", "Network and internet", "conexao ip connection"),
    ("network-wifi", "Wi-Fi", "Wi-Fi", "rede sem fio wireless"),
    ("network-ethernet", "Ethernet", "Ethernet", "cabo dns ip cable"),
    ("network-vpn", "VPN", "VPN", "rede network"),
    ("network-proxy", "Proxy", "Proxy", "rede network"),
    ("personalization", "Personalização", "Personalization", "tema cores theme colours"),
    ("personalization-background", "Tela de fundo", "Background", "papel de parede wallpaper"),
    ("personalization-colors", "Cores", "Colours", "modo escuro destaque dark accent"),
    ("lockscreen", "Tela de bloqueio", "Lock screen", "bloquear lock"),
    ("taskbar", "Barra de tarefas", "Taskbar", "personalizacao"),
    ("appsfeatures", "Aplicativos instalados", "Installed apps", "desinstalar remover uninstall programas programs"),
    ("defaultapps", "Aplicativos padrão", "Default apps", "navegador abrir com browser"),
    ("startupapps", "Aplicativos de inicialização", "Startup apps", "iniciar com o windows boot"),
    ("yourinfo", "Sua conta", "Your account", "usuario foto user picture"),
    ("signinoptions", "Opções de entrada", "Sign-in options", "senha pin digital password hello"),
    ("dateandtime", "Data e hora", "Date and time", "relogio fuso clock timezone"),
    ("regionlanguage", "Idioma e região", "Language and region", "teclado portugues ingles keyboard"),
    ("gaming-gamemode", "Modo de Jogo", "Game Mode", "xbox game bar jogos"),
    ("windowsupdate", "Windows Update", "Windows Update", "atualizacao atualizar update"),
];
/// The answers, best first. A program opened every day comes before one that only has the better name.
pub fn search(apps: &[App], m: &Memory, query: &str, l: Lang, max: usize) -> Vec<Found> {
    let q = plain(query.trim());
    if q.is_empty() {
        return vec![];
    }
    let mut all: Vec<(u32, Found)> = vec![];
    for (n, a) in apps.iter().enumerate() {
        let s = score(&a.plain, &q).max(score(&a.other, &q) / 2);
        if s > 0 {
            let often = (a.used + m.used.get(&a.key()).copied().unwrap_or(0) * 3).min(150);
            all.push((s + 60 + often, Found { app: Some(n), icon: "AppWindow", name: a.name.clone(), kind: tx(l, "Programa", "Program"), act: Act::Launch(a.id.clone()) }));
        }
    }
    for (page, pt, en, words) in SETTINGS {
        let name = tx(l, pt, en);
        let s = score(&plain(name), &q).max(words.split(' ').map(|w| score(w, &q) / 3).max().unwrap_or(0));
        if s > 0 {
            all.push((s, Found { app: None, icon: "Settings", name: name.into(), kind: tx(l, "Configurações", "Settings"), act: Act::Open(format!("ms-settings:{page}"), String::new()) }));
        }
    }
    for (icon, pt, en, act) in [("Lock", "Bloquear", "Lock", Act::Lock), ("Moon", "Suspender", "Sleep", Act::Sleep), ("LogOut", "Sair da conta", "Sign out", Act::Power("/l")), ("RotateCcw", "Reiniciar", "Restart", Act::Power("/r")), ("Power", "Desligar", "Shut down", Act::Power("/s"))] {
        let name = tx(l, pt, en);
        // only by its beginning, and whole enough: nobody turns the PC off with two letters
        if q.len() >= 4 && plain(name).starts_with(&q) {
            all.push((500, Found { app: None, icon, name: name.into(), kind: tx(l, "Este PC", "This PC"), act }));
        }
    }
    all.sort_by_key(|x| std::cmp::Reverse(x.0));
    let mut l2: Vec<Found> = all.into_iter().map(|x| x.1).take(max.saturating_sub(2)).collect();
    let typed = query.trim();
    if let Some((program, args)) = command(typed) {
        let f = Found { app: None, icon: "Terminal", name: typed.into(), kind: tx(l, "Executar", "Run"), act: Act::Open(program, args) };
        // a path is meant as it is; a word that is also a command comes after the programs
        l2.insert(if typed.contains(['\\', ':']) { 0 } else { l2.len().min(1) }, f);
        l2.truncate(max.saturating_sub(2));
    }
    l2.push(Found { app: None, icon: "FileSearch", name: tx(l, "Procurar arquivos com “{q}”", "Look for files with “{q}”").replace("{q}", typed), kind: tx(l, "Explorador", "Explorer"), act: Act::Open(format!("search-ms:query={}&crumb=location:{}", percent(typed), percent(&std::env::var("USERPROFILE").unwrap_or_default())), String::new()) });
    l2.push(Found { app: None, icon: "Globe", name: tx(l, "Pesquisar “{q}” na web", "Search the web for “{q}”").replace("{q}", typed), kind: "Google", act: Act::Open(format!("https://www.google.com/search?q={}", percent(typed)), String::new()) });
    l2
}
/// Something that runs as it was typed: a folder, a file, or a program that Windows finds by its name.
fn command(typed: &str) -> Option<(String, String)> {
    if typed.contains(['\\', '/']) && std::path::Path::new(typed).is_absolute() && (far(typed) || std::path::Path::new(typed).exists()) {
        return Some((typed.into(), String::new()));
    }
    let (name, args) = typed.split_once(' ').unwrap_or((typed, ""));
    if name.len() < 2 || !name.bytes().all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b)) {
        return None;
    }
    let path = std::env::var_os("PATH")?;
    let there = std::env::split_paths(&path).any(|d| ["", ".exe", ".msc", ".cmd", ".cpl"].iter().any(|x| (x.is_empty() == name.contains('.')) && d.join(format!("{name}{x}")).is_file()));
    there.then(|| (if name.contains('.') { name.into() } else { std::env::split_paths(&path).flat_map(|d| [".exe", ".msc", ".cmd", ".cpl"].map(|x| d.join(format!("{name}{x}")))).find(|f| f.is_file()).map_or(name.into(), |f| f.to_string_lossy().into_owned()) }, args.into()))
}
/// In another computer. One that is off takes many seconds to say that it is not there, and this is asked at each letter by who
/// draws the bars: the guard would end them for not answering.
fn far(typed: &str) -> bool {
    use windows::Win32::Storage::FileSystem::GetDriveTypeW;
    // 4: a letter of the network, by what Windows remembers of it
    typed.starts_with(r"\\") || typed.get(..2).is_some_and(|d| d.ends_with(':') && unsafe { GetDriveTypeW(&HSTRING::from(format!("{d}\\"))) } == 4)
}
fn percent(s: &str) -> String {
    s.bytes().map(|b| if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) { char::from(b).to_string() } else { format!("%{b:02X}") }).collect()
}

/// What we press ourselves carries this, and is not taken for the person.
pub const OURS: usize = 0xDA2C;
/// The Windows key pressed alone opens our menu. Windows opens its own only when no other key was pressed in between: right
/// before its end goes one that does not exist. With E it opens our explorer (`folders`). No key is written down or looked at
/// beyond these, and during a game nothing listens at all. `message` comes with 0 for the menu and 1 for the explorer.
pub fn watch(menu: Arc<AtomicBool>, folders: Arc<AtomicBool>, to: isize, message: u32) {
    use std::cell::Cell;
    thread_local! {
        static HELD: Cell<bool> = const { Cell::new(false) };
        static ALONE: Cell<bool> = const { Cell::new(false) };
        static TAKEN: Cell<bool> = const { Cell::new(false) };
        static ON: std::cell::OnceCell<[Arc<AtomicBool>; 2]> = const { std::cell::OnceCell::new() };
        static TO: Cell<(isize, u32)> = const { Cell::new((0, 0)) };
        static SINCE: Cell<u32> = const { Cell::new(0) };
    }
    unsafe extern "system" fn heard(code: i32, w: WPARAM, l: LPARAM) -> LRESULT {
        if code >= 0 {
            let k = unsafe { &*(l.0 as *const KBDLLHOOKSTRUCT) };
            let on = |n: usize| ON.with(|o| o.get().is_some_and(|o| o[n].load(Relaxed)));
            let tell = |what| {
                let (h, m) = TO.get();
                let _ = unsafe { PostMessageW(Some(HWND(h as _)), m, WPARAM(what), LPARAM(0)) };
            };
            if k.dwExtraInfo != OURS {
                let up = w.0 as u32 == WM_KEYUP || w.0 as u32 == WM_SYSKEYUP;
                if [u32::from(VK_LWIN.0), u32::from(VK_RWIN.0)].contains(&k.vkCode) {
                    if up {
                        if HELD.replace(false) && ALONE.get() && on(0) && send(Some(VIRTUAL_KEY(k.vkCode as u16))) {
                            tell(0);
                            return LRESULT(1); // ours takes the place of this one
                        }
                    } else if !HELD.replace(true) || k.time.wrapping_sub(SINCE.replace(k.time)) > 1200 {
                        SINCE.set(k.time);
                        // held keys repeat; one after a long time is a new one, whose end the lock screen kept
                        // with Ctrl, Alt or Shift it is a shortcut of something else
                        ALONE.set([VK_CONTROL, VK_MENU, VK_SHIFT].iter().all(|k| unsafe { GetAsyncKeyState(i32::from(k.0)) } >= 0));
                    }
                } else if k.vkCode == u32::from(b'E') && (TAKEN.get() || !up && HELD.get() && ALONE.get() && on(1) && send(None)) {
                    // the key that does not exist went in its place: to Windows, its own was not pressed alone
                    ALONE.set(false);
                    if !TAKEN.replace(!up) && !up {
                        tell(1); // once, however long it is held
                    }
                    return LRESULT(1);
                } else if !up {
                    ALONE.set(false);
                }
            }
        }
        unsafe { CallNextHookEx(None, code, w, l) }
    }
    /// The key that does not exist, and the end of the Windows key: in this order, whatever comes after. False: not sent.
    fn send(win: Option<VIRTUAL_KEY>) -> bool {
        let one = |k, up: bool, wide: bool| INPUT { r#type: INPUT_KEYBOARD, Anonymous: INPUT_0 { ki: KEYBDINPUT { wVk: k, dwExtraInfo: OURS, dwFlags: if up { KEYEVENTF_KEYUP } else { Default::default() } | if wide { KEYEVENTF_EXTENDEDKEY } else { Default::default() }, ..Default::default() } } };
        let none = VIRTUAL_KEY(0xE8);
        let mut all = vec![one(none, false, false), one(none, true, false)];
        all.extend(win.map(|w| one(w, true, true)));
        unsafe { SendInput(&all, size_of::<INPUT>() as i32) == all.len() as u32 }
    }
    std::thread::spawn(move || unsafe {
        // every key of the PC waits for the answer
        let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_HIGHEST);
        TO.set((to, message));
        let on = [menu, folders];
        ON.with(|o| _ = o.set(on.clone()));
        let on = || on.iter().any(|o| o.load(Relaxed));
        loop {
            if !on() {
                std::thread::sleep(Duration::from_millis(300));
                continue;
            }
            let Ok(h) = SetWindowsHookExW(WH_KEYBOARD_LL, Some(heard), None, 0) else { return };
            (HELD.set(false), ALONE.set(false), TAKEN.set(false));
            let born = Instant::now();
            // Windows forgets the ones that were late once, and does not say it
            while on() && (born.elapsed() < Duration::from_secs(30) || HELD.get() || TAKEN.get()) {
                MsgWaitForMultipleObjectsEx(None, 1000, QS_ALLINPUT, MWMO_INPUTAVAILABLE);
                crate::win::pump();
            }
            let _ = UnhookWindowsHookEx(h);
        }
    });
}

/// Programs of nobody, for the pictures.
pub fn sample() -> Vec<App> {
    let l = [("Bloco de Notas", 3), ("Blender", 9), ("Calculadora", 4), ("Captura de Tela", 0), ("DarkHub", 60), ("Discord", 50), ("Docker Desktop", 12), ("Explorador de Arquivos", 45), ("Figma", 8), ("Firefox", 40), ("Git Bash", 7), ("GitHub Desktop", 20), ("Hades", 11), ("Hardware Monitor", 0), ("Notion", 6), ("OBS Studio", 14), ("Paint", 1), ("PostgreSQL", 2), ("Spotify", 35), ("Steam", 30), ("Terminal", 42), ("Visual Studio Code", 55), ("Xbox", 5)];
    let exe = |n: &str| match n {
        "DarkHub" | "Discord" | "Spotify" => format!(r"C:\{n}.exe"),
        "Visual Studio Code" => r"C:\code.exe".into(),
        "Explorador de Arquivos" => r"C:\explorer.exe".into(),
        "Terminal" => r"C:\wt.exe".into(),
        "GitHub Desktop" => r"C:\githubdesktop.exe".into(),
        "Bloco de Notas" => r"C:\notepad.exe".into(),
        "Calculadora" => r"C:\calculatorapp.exe".into(),
        _ => String::new(),
    };
    l.map(|(n, u)| App::new(&plain(n).replace(' ', ""), n, &exe(n), u)).into()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn the_best_answer_comes_first() {
        let (a, m) = (sample(), Memory::default());
        let top = |q: &str| search(&a, &m, q, Lang::Pt, 8).into_iter().map(|f| f.name).collect::<Vec<_>>();
        assert_eq!((top("vsc")[0].as_str(), top("disc")[0].as_str(), top("explorador")[0].as_str()), ("Visual Studio Code", "Discord", "Explorador de Arquivos"));
        assert_eq!((top("resolução")[0].as_str(), top("notificacoes")[0].as_str(), top("deslig")[0].as_str()), ("Tela", "Notificações", "Desligar"));
        let p = App::new("Microsoft.WindowsNotepad_8wekyb3d8bbwe!App", "Bloco de notas", "", 0);
        assert_eq!((p.other.as_str(), search(&[p.clone()], &m, "note", Lang::Pt, 8)[0].name.as_str()), ("notepad", "Bloco de notas"));
        // two letters never turn the PC off, and there is always a way on
        assert!(!top("de").contains(&"Desligar".to_string()) && top("zzqx").len() == 2 && top(" ").is_empty() && top("a").len() <= 8);
        let mut m = Memory { start: vec!["paint".into()], ..Default::default() };
        m.used.insert("figma".into(), 99);
        assert_eq!(first(&a, &m, 3).iter().map(|n| a[*n].name.as_str()).collect::<Vec<_>>(), ["Paint", "Figma", "DarkHub"]);
        assert_eq!((rot13("Zvpebfbsg.Jvaqbjf"), percent("a b&ç")), ("Microsoft.Windows".into(), "a%20b%26%C3%A7".into()));
    }
    #[test]
    fn what_is_typed_may_be_a_command() {
        let c = command("cmd /k dir").unwrap();
        assert!(c.0.to_lowercase().ends_with("cmd.exe") && c.1 == "/k dir");
        assert!(command(r"C:\Windows").is_some() && command(r"C:\nothing at all").is_none() && command("nothing-like-this").is_none() && command("a|b").is_none());
        // an address that nobody has: it is offered as it was typed, without waiting for it
        let from = Instant::now();
        assert!(command(r"\\192.0.2.1\filmes").is_some() && from.elapsed() < Duration::from_millis(300), "{:?}", from.elapsed());
        assert!(!worth("Uninstall Git", "") && !worth("Manual", "C:/a.chm") && !worth("Site", "https://a") && worth("Git", "C:/git.exe"));
    }
    /// Only looks at the programs of this PC.
    #[test]
    fn windows_says_which_programs_there_are() {
        let _ = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
        let l = apps();
        assert!(l.len() > 5 && l.iter().all(|a| !a.id.is_empty() && !a.name.is_empty()) && l.is_sorted_by(|a, b| a.plain <= b.plain), "{}", l.len());
    }
}
