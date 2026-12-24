//! OptiScaler in game folders. Same file names and records as the Electron edition, so either can undo the other's work.
//! Every replaced file is copied and checked first; a failed install is rolled back.
use crate::fsx::{self, Fail, Res, fail};
use dh_core::{settings, web};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::AtomicBool;

pub const LOADERS: [&str; 8] = ["dxgi.dll", "winmm.dll", "version.dll", "dbghelp.dll", "d3d12.dll", "wininet.dll", "winhttp.dll", "OptiScaler.asi"];
const RELEASE: &str = "https://api.github.com/repos/optiscaler/OptiScaler/releases/latest";
const FSR4_RELEASE: &str = "https://api.github.com/repos/the3rdparty1917/fsr4xyz/releases/tags/4.1.1b";
const FSR4_PACKAGE: &str = "FSR_4.1.1b_INT8_with_RDNA2_fix.7z";
const FSR4_DLL: &str = "amd_fidelityfx_upscaler_dx12.dll";
const RECORD: &str = "DarkHubOptiScaler.json";
const BACKUPS: &str = "OptiScaler_Backups";
/// One change of game files at a time.
static BUSY: Mutex<()> = Mutex::new(());

#[derive(Clone, Debug, PartialEq)]
pub struct Choice {
    pub loader: String,
    pub upscaler: String,
    pub input: String,
    pub frame_gen: String,
    pub agility: bool,
}
impl Default for Choice {
    fn default() -> Self {
        Self { loader: "auto".into(), upscaler: "auto".into(), input: "auto".into(), frame_gen: "off".into(), agility: false }
    }
}

impl From<&crate::library::Opti> for Choice {
    fn from(o: &crate::library::Opti) -> Self {
        Self { loader: o.loader.clone(), upscaler: o.upscaler.clone(), input: o.input_api.clone(), frame_gen: o.frame_gen.clone(), agility: o.include_agility_sdk }
    }
}
impl Choice {
    pub fn store(self, o: &mut crate::library::Opti) {
        (o.loader, o.upscaler, o.input_api, o.frame_gen, o.include_agility_sdk) = (self.loader, self.upscaler, self.input, self.frame_gen, self.agility);
    }
}

#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub enum Gpu {
    /// RTX: the only ones that run DLSS.
    Nvidia,
    Gtx,
    Rdna(u8),
    Amd,
    Intel,
    #[default]
    Unknown,
}
/// Graphics card family from its name.
pub fn gpu(name: &str) -> Gpu {
    let n = name.to_lowercase();
    if n.contains("nvidia") || n.contains("geforce") || n.contains("rtx") {
        return if n.contains("rtx") { Gpu::Nvidia } else { Gpu::Gtx };
    }
    if n.contains("intel") {
        return Gpu::Intel;
    }
    if !(n.contains("radeon") || n.contains("amd")) {
        return Gpu::Unknown;
    }
    let num = |s: &str| s.trim_start().chars().take_while(char::is_ascii_digit).collect::<String>();
    if let Some(m) = n.split("rx").nth(1).map(num).filter(|m| m.len() == 4) {
        return match m.as_bytes()[0] {
            b'9' => Gpu::Rdna(4),
            b'7' => Gpu::Rdna(3),
            b'6' => Gpu::Rdna(2),
            _ => Gpu::Amd,
        };
    }
    match n.split_whitespace().filter_map(|w| w.strip_suffix('m')?.parse::<u32>().ok()).next() {
        Some(610 | 660 | 680) => Gpu::Rdna(2),
        Some(740 | 760 | 780 | 840 | 860 | 880 | 890) => Gpu::Rdna(3),
        _ => Gpu::Amd,
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Detected {
    pub files: Vec<(&'static str, PathBuf)>,
    pub dlss: bool,
    pub dlss_fg: bool,
    pub fsr: bool,
    pub fsr_fg: bool,
    pub xess: bool,
    pub vulkan: bool,
    pub d3d12: bool,
}
pub fn detect(files: &[PathBuf]) -> Detected {
    let mut d = Detected::default();
    for f in files {
        let n = f.file_name().map(|n| n.to_string_lossy().to_lowercase()).unwrap_or_default();
        let kind = match n.as_str() {
            "nvngx_dlss.dll" => "DLSS",
            "nvngx_dlssg.dll" | "sl.dlss_g.dll" => "DLSS Frame Generation",
            "sl.dlss.dll" | "sl.interposer.dll" => "Streamline",
            "libxess.dll" | "libxess_dx11.dll" | "libxess_fg.dll" => "XeSS",
            "vulkan-1.dll" => { d.vulkan = true; continue }
            "d3d12.dll" | "d3d12core.dll" => { d.d3d12 = true; continue }
            _ if n.ends_with(".dll") && (n.contains("fsr2") || n.contains("fsr3") || n.starts_with("amd_fidelityfx_")) => "FSR",
            _ => continue,
        };
        d.dlss |= matches!(kind, "DLSS" | "DLSS Frame Generation" | "Streamline");
        d.dlss_fg |= kind == "DLSS Frame Generation";
        d.xess |= kind == "XeSS";
        d.fsr |= kind == "FSR";
        d.fsr_fg |= n.contains("framegeneration") || n.contains("frameinterpolation");
        d.files.push((kind, f.clone()));
    }
    d
}

#[derive(Clone, Debug, Default)]
pub struct Analysis {
    pub exe: PathBuf,
    pub target: PathBuf,
    pub found: Detected,
    /// Loader DLLs present in the folder; true when it is OptiScaler.
    pub loaders: Vec<(String, bool)>,
    pub loader: String,
    pub input: String,
    pub fg_input: String,
    pub agility: bool,
    pub installed: Option<Record>,
    pub notes: Vec<Fail>,
    pub anticheat: Option<String>,
    /// An install that stopped midway left files here.
    pub broken: bool,
}
impl Analysis {
    pub fn active(&self) -> bool {
        self.loaders.iter().any(|l| l.1)
    }
}

/// Files kept or added by an install. Field names are the Electron edition's.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(default, rename_all = "camelCase")]
pub struct Record {
    pub created_at: Value,
    pub backup_dir: String,
    pub is_manual: bool,
    pub backed_up: Vec<Kept>,
    pub copied: Vec<Added>,
    pub optiscaler: Installed,
    /// The game went back to the original after this copy was made: it no longer says what the original is.
    pub retired: bool,
    /// The install did not reach its end.
    pub partial: bool,
}
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(default, rename_all = "camelCase")]
pub struct Kept {
    pub path: String,
    pub backup_path: String,
    #[serde(rename = "type")]
    pub kind: String,
    pub sha256: String,
}
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(default)]
pub struct Added {
    pub path: String,
    /// Empty in old records, for folders and for files the user edits.
    pub sha256: String,
}
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(default, rename_all = "camelCase")]
pub struct Installed {
    pub source_version: Option<String>,
    pub loader: String,
    pub upscaler: String,
    pub input_api: String,
    pub include_agility_sdk: bool,
    pub frame_gen: String,
    pub fg_input: String,
}

fn read_record(f: &Path) -> Option<Record> {
    serde_json::from_slice(&std::fs::read(f).ok()?).ok()
}

/// Files up to `depth` folders down, without following links.
pub fn walk(root: &Path, depth: usize, max: usize) -> Vec<PathBuf> {
    const SKIP: [&str; 14] = [".git", "node_modules", "content", "movies", "sound", "audio", "localization", "datas", "levels", "videos", "optiscaler_backups", "dlss5_backups", "shadercache", "logs"];
    let (mut v, mut todo) = (vec![], vec![(root.to_path_buf(), 0)]);
    while let Some((d, n)) = todo.pop() {
        for e in std::fs::read_dir(&d).into_iter().flatten().flatten() {
            let Ok(m) = e.metadata() else { continue };
            if m.is_file() {
                if v.len() >= max {
                    return v;
                }
                v.push(e.path());
            } else if m.is_dir() && n < depth && !fsx::is_link(&m) && !SKIP.contains(&e.file_name().to_string_lossy().to_lowercase().as_str()) {
                todo.push((e.path(), n + 1));
            }
        }
    }
    v
}

/// OptiScaler names itself inside its file, whatever the file is called.
pub fn is_opti(f: &Path) -> bool {
    use std::io::Read;
    let Ok(file) = std::fs::File::open(f) else { return false };
    let mut b = vec![];
    if file.take(96 << 20).read_to_end(&mut b).is_err() {
        return false;
    }
    let w: Vec<u8> = "OptiScaler".encode_utf16().flat_map(u16::to_le_bytes).collect();
    let has = |p: &[u8]| b.windows(p.len()).any(|x| x[0] == p[0] && x == p);
    has(b"OptiScaler") || has(&w)
}

fn release_dir() -> PathBuf {
    let ours = settings::data_dir().join(r"OptiScaler\Official");
    if ours.join("OptiScaler.dll").is_file() {
        return ours;
    }
    // the copy the Electron edition downloaded serves too; it is only read
    Some(settings::electron_dir().join(r"OptiScaler\Official")).filter(|d| d.join("OptiScaler.dll").is_file()).unwrap_or(ours)
}
pub fn version() -> Option<String> {
    let d = release_dir();
    std::fs::read_to_string(d.join("version.txt")).ok().map(|s| s.trim().to_string()).filter(|s| !s.is_empty() && d.join("OptiScaler.dll").is_file())
}
pub fn latest() -> Res<fsx::Asset> {
    fsx::release(RELEASE, |n| n.to_lowercase().ends_with(".7z") || n.to_lowercase().ends_with(".zip"))
}

fn download(a: &fsx::Asset, max: u64) -> Res<PathBuf> {
    let mut salt = [0u8; 8];
    getrandom::fill(&mut salt).map_err(|e| e.to_string())?;
    let dir = std::env::temp_dir().join(format!("dh-opti-{:016x}", u64::from_le_bytes(salt)));
    let f = dir.join(if a.name.to_lowercase().ends_with(".7z") { "p.7z" } else { "p.zip" });
    let r = web::download(&a.url, &f, Some(&a.sha256), max, &AtomicBool::new(false), |_, _| {}).map_err(|e| fail("O download falhou:", "The download failed:").with(e)).and_then(|()| fsx::unpack(&f, &dir.join("x")));
    if let Err(e) = r {
        let _ = std::fs::remove_dir_all(&dir);
        return Err(e);
    }
    Ok(dir)
}

/// Downloads the official release, checked against GitHub's SHA-256.
pub fn update() -> Res<String> {
    let a = latest()?;
    let tmp = download(&a, 300 << 20)?;
    let r = (|| {
        let dll = walk(&tmp.join("x"), 2, 5000).into_iter().find(|f| f.file_name().is_some_and(|n| n.eq_ignore_ascii_case("OptiScaler.dll"))).ok_or_else(|| fail("O pacote não tem o OptiScaler.dll.", "The package has no OptiScaler.dll."))?;
        let dest = settings::data_dir().join(r"OptiScaler\Official");
        let new = dest.with_extension("new");
        let _ = std::fs::remove_dir_all(&new);
        fsx::copy_tree(dll.parent().expect("a file has a folder"), &new)?;
        std::fs::write(new.join("version.txt"), &a.tag)?;
        if dest.exists() {
            std::fs::remove_dir_all(&dest)?;
        }
        std::fs::rename(new, dest)?;
        Ok(a.tag.clone())
    })();
    let _ = std::fs::remove_dir_all(tmp);
    r
}

fn fsr4_dll() -> Res<PathBuf> {
    let f = settings::data_dir().join(r"OptiScaler\FSR4_RDNA2").join(FSR4_DLL);
    if f.is_file() {
        return Ok(f);
    }
    let a = fsx::release(FSR4_RELEASE, |n| n == FSR4_PACKAGE)?;
    let tmp = download(&a, 200 << 20)?;
    let r = (|| {
        let dll = walk(&tmp.join("x"), 4, 5000).into_iter().find(|f| f.file_name().is_some_and(|n| n.eq_ignore_ascii_case(FSR4_DLL))).ok_or_else(|| fail("O pacote do FSR 4 não tem a DLL esperada.", "The FSR 4 package does not have the expected DLL."))?;
        std::fs::create_dir_all(f.parent().expect("a file has a folder"))?;
        std::fs::copy(dll, &f)?;
        Ok(f.clone())
    })();
    let _ = std::fs::remove_dir_all(tmp);
    r
}

/// What is in the game's folder and what would be used there. Only reads.
pub fn analyze(exe: &Path, dir: Option<&Path>, c: &Choice, gpu: Gpu) -> Res<Analysis> {
    if !exe.is_file() {
        return Err(fail("O executável não existe:", "The program does not exist:").with(exe.display()));
    }
    let mut a = Analysis { exe: exe.into(), target: dir.map_or_else(|| exe.parent().map(PathBuf::from).unwrap_or_default(), PathBuf::from), ..Default::default() };
    // Unreal games start from a small program at the top; the DLL belongs next to the real one
    if dir.is_none() && a.target.join("Engine").is_dir() {
        let real = walk(&a.target, 5, 6000).into_iter().find(|f| {
            let n = f.to_string_lossy().to_lowercase();
            (n.ends_with("-win64-shipping.exe") || n.ends_with("-wingdk-shipping.exe")) && !fsx::inside(f, &a.target.join("Engine"))
        });
        if let Some(r) = real {
            a.target = r.parent().map(PathBuf::from).unwrap_or_default();
            a.exe = r;
            a.notes.push(fail("Jogo Unreal: usando a pasta do executável principal.", "Unreal game: using the folder of the main program."));
        }
    }
    if !fsx::is_x64(&a.exe) {
        return Err(fail("O OptiScaler só funciona em jogos de 64 bits.", "OptiScaler only works in 64-bit games."));
    }
    a.found = detect(&walk(&a.target, 4, 6000));
    a.loaders = LOADERS.iter().filter(|l| a.target.join(l).is_file()).map(|l| (l.to_string(), is_opti(&a.target.join(l)))).collect();
    a.installed = read_record(&a.target.join(RECORD));
    a.anticheat = fsx::anticheat_near(&a.target);
    a.broken = backups(&a.target).iter().any(|b| b.live().is_some_and(|r| r.partial));
    let was = a.installed.as_ref().map(|r| r.optiscaler.clone()).unwrap_or_default();
    a.loader = if c.loader == "auto" { pick_loader(&a) } else { LOADERS.iter().find(|l| l.eq_ignore_ascii_case(&c.loader)).map_or_else(|| pick_loader(&a), |l| l.to_string()) };
    // once installed, OptiScaler's own FSR and XeSS files look like the game's: what was found before counts
    let guess = if a.found.dlss { "dlss" } else if a.found.fsr { "fsr" } else if a.found.xess { "xess" } else { "auto" };
    a.input = if c.input != "auto" { c.input.clone() } else if ["dlss", "fsr", "xess"].contains(&was.input_api.as_str()) { was.input_api } else { guess.into() };
    a.fg_input = if a.found.dlss_fg { "dlssg".into() } else if ["dlssg", "fsrfg", "upscaler"].contains(&was.fg_input.as_str()) { was.fg_input } else if a.found.fsr_fg { "fsrfg".into() } else { "upscaler".into() };
    let own_agility = a.target.join("D3D12").is_dir() || a.target.join("D3D12Core.dll").is_file();
    a.agility = c.agility && !own_agility;
    let mut note = |pt, en| a.notes.push(fail(pt, en));
    if c.agility && own_agility {
        note("O jogo já traz o Agility SDK: o do OptiScaler fica de fora para não haver conflito (erro 0xc0000142).", "The game already ships the Agility SDK: OptiScaler's is left out to avoid a conflict (error 0xc0000142).");
    }
    if !(a.found.dlss || a.found.fsr || a.found.xess) {
        note("Nenhum arquivo de DLSS, FSR ou XeSS nesta pasta. Se o jogo tem essas opções, a pasta pode estar errada.", "No DLSS, FSR or XeSS file in this folder. If the game has those options, the folder may be wrong.");
    }
    match (c.upscaler.as_str(), gpu) {
        ("fsr4_rdna2", Gpu::Rdna(2)) | ("fsr4_rdna3", Gpu::Rdna(3)) | ("fsr4", Gpu::Rdna(4)) => {}
        (u, _) if u.starts_with("fsr4") => note("Este modo do FSR 4 é para outra geração de placa Radeon: pode não funcionar aqui.", "This FSR 4 mode is for another Radeon generation: it may not work here."),
        ("dlss", g) if g != Gpu::Nvidia => note("DLSS precisa de placa NVIDIA RTX.", "DLSS needs an NVIDIA RTX card."),
        _ => {}
    }
    if a.loaders.iter().any(|l| l.0 == a.loader && !l.1) {
        a.notes.push(fail("Já existe um arquivo com este nome, de outro programa. Ele será guardado antes de ser trocado:", "A file with this name, from another program, already exists. It will be kept before being replaced:").with(&a.loader));
    }
    // a new Windows does not have it, and the game would close with "DLL not found" before drawing anything
    let system = std::env::var_os("SystemRoot").map(|r| Path::new(&r).join("System32")).unwrap_or_default();
    if let Some(d) = ["msvcp140.dll", "vcruntime140.dll", "vcruntime140_1.dll"].iter().find(|d| !system.join(d).is_file() && !a.target.join(d).is_file()) {
        a.notes.push(fail("O OptiScaler precisa do Microsoft Visual C++ 2015-2022 (x64), e este Windows não o tem: o jogo não vai abrir até ele ser instalado. Falta:", "OptiScaler needs Microsoft Visual C++ 2015-2022 (x64), and this Windows does not have it: the game will not open until it is installed. Missing:").with(d));
    }
    if c.frame_gen != "off" && a.fg_input == "upscaler" {
        a.notes.push(fail("O jogo não tem geração de quadros própria: a imagem da interface pode piscar em alguns jogos.", "The game has no frame generation of its own: the on-screen interface may flicker in some games."));
    }
    Ok(a)
}

fn pick_loader(a: &Analysis) -> String {
    if let Some(l) = a.loaders.iter().find(|l| l.1) {
        return l.0.clone();
    }
    let p = fsx::key(&a.target);
    let order: [&str; 7] = if p.contains("wingdk") || p.contains("windowsapps") {
        ["winmm.dll", "version.dll", "dxgi.dll", "d3d12.dll", "dbghelp.dll", "wininet.dll", "winhttp.dll"]
    } else if a.found.vulkan && !a.found.d3d12 {
        ["winmm.dll", "dxgi.dll", "version.dll", "d3d12.dll", "dbghelp.dll", "wininet.dll", "winhttp.dll"]
    } else {
        ["dxgi.dll", "winmm.dll", "version.dll", "d3d12.dll", "dbghelp.dll", "wininet.dll", "winhttp.dll"]
    };
    order.iter().find(|l| !a.loaders.iter().any(|x| x.0 == **l)).unwrap_or(&"dxgi.dll").to_string()
}

/// Lines to change in OptiScaler.ini (keys of OptiScaler 0.9).
pub fn ini_patch(c: &Choice, input: &str, fg_input: &str, agility: bool, gpu: Gpu) -> Vec<(&'static str, &'static str, String)> {
    let mut v: Vec<(&'static str, &'static str, String)> = vec![];
    let mut put = |s: &'static str, list: &[(&'static str, &str)]| v.extend(list.iter().map(|(k, x)| (s, *k, x.to_string())));
    let ups = |a: &'static str, b: &'static str, c: &'static str| [("Dx11Upscaler", a), ("Dx12Upscaler", b), ("VulkanUpscaler", c)];
    if c.frame_gen == "off" {
        put("FrameGen", &[("Enabled", "false"), ("FGOutput", "nofg")]);
    } else {
        put("FrameGen", &[("Enabled", "true"), ("FGInput", fg_input), ("FGOutput", &c.frame_gen)]);
    }
    let sdk = if agility { "true" } else { "false" };
    match c.upscaler.as_str() {
        "fsr22" => {
            put("Upscalers", &ups("fsr22", "fsr22", "fsr22"));
            put("FSR", &[("UpscalerIndex", "2"), ("Fsr4Update", "false")]);
        }
        "fsr31" => {
            put("Upscalers", &ups("fsr31", "fsr31", "fsr31"));
            put("FSR", &[("UpscalerIndex", "1"), ("Fsr4Update", "false")]);
        }
        "fsr4" | "fsr4_rdna3" | "fsr4_rdna2" => {
            put("Upscalers", &ups("fsr31_12", "fsr31", "fsr31_12"));
            put("FSR", &[("UpscalerIndex", "0"), ("Fsr4Update", "true"), ("FsrAgilitySDKUpgrade", sdk)]);
            if c.upscaler == "fsr4_rdna2" {
                put("FSR", &[("Fsr4ForceEnableInt8", "true"), ("Fsr4DoNotLoadAmdxc64", "false"), ("FsrNonLinearColorSpace", "true")]);
            }
        }
        "xess" => put("Upscalers", &ups(if gpu == Gpu::Intel { "xess" } else { "xess_12" }, "xess", "xess")),
        "dlss" => put("Upscalers", &ups("dlss", "dlss", "dlss")),
        _ => {}
    }
    match input {
        "dlss" => {
            put("Inputs", &[("EnableDlssInputs", "true"), ("EnableXeSSInputs", "auto"), ("EnableFsr2Inputs", "auto"), ("EnableFsr3Inputs", "auto")]);
            put("Spoofing", &[("Dxgi", "auto")]);
        }
        "xess" => {
            put("Inputs", &[("EnableXeSSInputs", "true"), ("EnableDlssInputs", "false")]);
            put("Spoofing", &[("Dxgi", "false")]);
        }
        "fsr" => {
            put("Inputs", &[("EnableFsr2Inputs", "true"), ("UseFsr2Inputs", "true"), ("EnableFsr3Inputs", "true"), ("UseFsr3Inputs", "true"), ("EnableFfxInputs", "true"), ("UseFfxInputs", "true"), ("EnableDlssInputs", "false")]);
            put("Spoofing", &[("Dxgi", "false")]);
        }
        _ => {}
    }
    v
}

/// Sets one value, keeping comments, order and line endings.
pub fn set_ini(text: &str, section: &str, key: &str, value: &str) -> String {
    let eol = if text.contains("\r\n") { "\r\n" } else { "\n" };
    let mut l: Vec<String> = text.split('\n').map(|x| x.trim_end_matches('\r').to_string()).collect();
    let head = |x: &str| x.trim().strip_prefix('[').and_then(|x| x.strip_suffix(']')).map(str::to_string);
    let line = format!("{key}={value}");
    match l.iter().position(|x| head(x).is_some_and(|h| h.eq_ignore_ascii_case(section))) {
        None => l.extend([String::new(), format!("[{section}]"), line]),
        Some(s) => {
            let end = l[s + 1..].iter().position(|x| head(x).is_some()).map_or(l.len(), |i| s + 1 + i);
            match l[s + 1..end].iter().position(|x| x.split_once('=').is_some_and(|(k, _)| k.trim().eq_ignore_ascii_case(key))) {
                Some(i) => l[s + 1 + i] = line,
                None => l.insert(end, line),
            }
        }
    }
    l.join(eol)
}

fn get_ini(text: &str, section: &str, key: &str) -> Option<String> {
    let mut here = false;
    text.lines().map(str::trim).find_map(|l| {
        if let Some(h) = l.strip_prefix('[').and_then(|l| l.strip_suffix(']')) {
            here = h.eq_ignore_ascii_case(section);
        }
        l.split_once('=').filter(|(k, _)| here && k.trim().eq_ignore_ascii_case(key)).map(|(_, v)| v.trim().to_string())
    })
}

/// Copies a file or folder to the backup, once, and checks the copy.
fn keep(p: &Path, dir: &Path, r: &mut Record) -> Res<()> {
    if !p.exists() || r.backed_up.iter().any(|b| fsx::key(&b.path) == fsx::key(p)) {
        return Ok(()); // the first copy is the original: a second one would replace it with ours
    }
    let to = dir.join(p.file_name().unwrap_or_default());
    let mut k = Kept { path: p.display().to_string(), backup_path: to.display().to_string(), kind: "directory".into(), sha256: String::new() };
    if p.is_dir() {
        fsx::copy_tree(p, &to)?;
    } else {
        std::fs::copy(p, &to)?;
        (k.kind, k.sha256) = ("file".into(), web::sha256_file(p)?);
        if web::sha256_file(&to)? != k.sha256 {
            return Err(fail("A cópia de segurança não ficou igual ao original. Nada foi trocado:", "The backup did not match the original. Nothing was replaced:").with(p.display()));
        }
    }
    r.backed_up.push(k);
    note(dir, r)
}
/// Before each change: if the program dies in the middle, the backup still says what to put back.
fn note(dir: &Path, r: &Record) -> Res<()> {
    Ok(settings::write_atomic(&dir.join("manifest.json"), &serde_json::to_vec_pretty(r).map_err(|e| e.to_string())?)?)
}

fn new_backup(target: &Path, prefix: &str) -> Res<PathBuf> {
    let base = target.join(BACKUPS);
    let name = format!("{prefix}{}", fsx::stamp());
    let d = std::iter::once(base.join(&name)).chain((1..).map(|i| base.join(format!("{name}-{i}")))).find(|d| !d.exists()).expect("endless names");
    std::fs::create_dir_all(&d)?;
    Ok(d)
}

fn check_target(t: &Path) -> Res<()> {
    if !t.is_dir() || t.parent().is_none() {
        return Err(fail("Pasta do jogo inválida:", "Invalid game folder:").with(t.display()));
    }
    fsx::close_game(t)
}

/// Same release and choices already in the folder: nothing to do.
pub fn same(a: &Analysis, c: &Choice, version: Option<&str>) -> bool {
    let Some(o) = a.installed.as_ref().map(|r| &r.optiscaler) else { return false };
    version.is_some() && o.source_version.as_deref() == version && o.loader == a.loader && o.upscaler == c.upscaler && o.input_api == a.input && o.include_agility_sdk == a.agility && o.frame_gen == c.frame_gen && (c.frame_gen == "off" || o.fg_input == a.fg_input) && a.active() && a.target.join("OptiScaler.ini").is_file()
}

/// Installs, or does nothing when the same is already there and `only_if_needed`. True when files were changed.
pub fn apply(exe: &Path, dir: Option<&Path>, c: &Choice, gpu: Gpu, only_if_needed: bool) -> Res<(bool, Analysis)> {
    let _one = BUSY.lock().unwrap_or_else(|e| e.into_inner());
    let a = analyze(exe, dir, c, gpu)?;
    if a.target.join(crate::dlss::OLD_RECORD).exists() {
        return Err(fail("Este jogo tem uma instalação antiga do DLSS 5 do DarkHub. Remova-a na tela DLSS Manager antes.", "This game has an old DarkHub DLSS 5 install. Remove it on the DLSS Manager screen first."));
    }
    if version().is_none() {
        update()?;
    }
    if only_if_needed && same(&a, c, version().as_deref()) {
        return Ok((false, a));
    }
    let extra = if c.upscaler == "fsr4_rdna2" { Some(fsr4_dll()?) } else { None };
    check_target(&a.target)?;
    install(&a, c, gpu, &release_dir(), extra.as_deref())?;
    Ok((true, a))
}

fn install(a: &Analysis, c: &Choice, gpu: Gpu, source: &Path, extra: Option<&Path>) -> Res<()> {
    let t = &a.target;
    let ver = std::fs::read_to_string(source.join("version.txt")).ok().map(|s| s.trim().to_string());
    // a clean folder: what older copies call the original is from before some update
    if !t.join(RECORD).exists() && !a.active() && !a.broken {
        retire(t)?;
    }
    let backup = new_backup(t, "")?;
    let mine = t.join("OptiScaler.ini");
    let settings = if a.active() { std::fs::read_to_string(&mine).ok() } else { None };
    let before = a.installed.as_ref().map(|r| r.optiscaler.clone());
    let mut r = Record {
        created_at: chrono::Utc::now().to_rfc3339().into(),
        backup_dir: backup.display().to_string(),
        partial: true,
        optiscaler: Installed { source_version: ver, loader: a.loader.clone(), upscaler: c.upscaler.clone(), input_api: a.input.clone(), include_agility_sdk: a.agility, frame_gen: c.frame_gen.clone(), fg_input: a.fg_input.clone() },
        ..Default::default()
    };
    let done = (|| -> Res<()> {
        // another copy of OptiScaler under another name would load twice
        for l in LOADERS.iter().chain(&["OptiScaler.dll"]) {
            let p = t.join(l);
            if !l.eq_ignore_ascii_case(&a.loader) && p.is_file() && is_opti(&p) {
                keep(&p, &backup, &mut r)?;
                std::fs::remove_file(p)?;
            }
        }
        if !a.agility && t.join("D3D12_Optiscaler").is_dir() {
            keep(&t.join("D3D12_Optiscaler"), &backup, &mut r)?;
            std::fs::remove_dir_all(t.join("D3D12_Optiscaler"))?;
        }
        let mut put = |from: &Path, name: &str| -> Res<()> {
            let to = t.join(name);
            keep(&to, &backup, &mut r)?;
            let sha256 = if from.is_file() && !name.eq_ignore_ascii_case("OptiScaler.ini") { web::sha256_file(from)? } else { String::new() };
            r.copied.push(Added { path: to.display().to_string(), sha256 }); // before copying: a half-copied file must be rolled back too
            note(&backup, &r)?;
            if from.is_dir() { fsx::copy_tree(from, &to)? } else { std::fs::copy(from, &to).map(|_| ())? }
            Ok(())
        };
        for e in std::fs::read_dir(source)?.flatten() {
            let n = e.file_name().to_string_lossy().into_owned();
            let l = n.to_lowercase();
            if e.path().is_file() && (l.ends_with(".dll") || l.ends_with(".ini")) && l != "optiscaler.dll" {
                put(&e.path(), &n)?;
            }
        }
        put(&source.join("OptiScaler.dll"), &a.loader)?;
        for (d, on) in [("Licenses", true), ("D3D12_Optiscaler", a.agility)] {
            if on && source.join(d).is_dir() {
                put(&source.join(d), d)?;
            }
        }
        if let Some(x) = extra {
            put(x, FSR4_DLL)?;
        }
        let ini = t.join("OptiScaler.ini");
        let fresh = std::fs::read_to_string(&ini)?;
        let base = match (settings, before) {
            // what the user changed with the Insert key stays; what our last choice wrote goes back to the default first
            (Some(own), Some(o)) => {
                let old = Choice { loader: o.loader, upscaler: o.upscaler, input: o.input_api.clone(), frame_gen: o.frame_gen, agility: o.include_agility_sdk };
                ini_patch(&old, &o.input_api, &o.fg_input, old.agility, gpu).iter().filter(|(s, k, v)| get_ini(&own, s, k).as_ref() == Some(v)).fold(own.clone(), |t, (s, k, _)| set_ini(&t, s, k, &get_ini(&fresh, s, k).unwrap_or("auto".into())))
            }
            _ => fresh,
        };
        let text = ini_patch(c, &a.input, &a.fg_input, a.agility, gpu).iter().fold(base, |s, (sec, k, v)| set_ini(&s, sec, k, v));
        std::fs::write(&ini, text)?;
        r.partial = false;
        let j = serde_json::to_vec_pretty(&r).map_err(|e| e.to_string())?;
        std::fs::write(backup.join("manifest.json"), &j)?;
        std::fs::write(t.join(RECORD), j)?;
        Ok(())
    })();
    if let Err(mut e) = done {
        let left = rollback(t, &r);
        if left.is_empty() {
            r.retired = true; // the folder is as it was: this copy has nothing to say
            let _ = note(&backup, &r);
        }
        let _ = std::fs::rename(backup.join("manifest.json"), backup.join("manifest.failed.json"));
        if !left.is_empty() {
            e.detail += &format!(" [{}]", left.join(", "));
        }
        return Err(e);
    }
    Ok(())
}

/// Puts the folder back as it was before a failed install. Returns what could not be put back.
fn rollback(target: &Path, r: &Record) -> Vec<String> {
    let mut left = vec![];
    let kept: BTreeSet<String> = r.backed_up.iter().map(|b| fsx::key(&b.path)).collect();
    for c in r.copied.iter().rev().map(|c| Path::new(&c.path)) {
        if !kept.contains(&fsx::key(c)) && fsx::inside(c, target) && remove(c).is_err() {
            left.push(c.display().to_string());
        }
    }
    for b in r.backed_up.iter().rev() {
        if put_back(b).is_err() {
            left.push(b.path.clone());
        }
    }
    left
}

fn remove(p: &Path) -> std::io::Result<()> {
    match if p.is_dir() { std::fs::remove_dir_all(p) } else { std::fs::remove_file(p) } {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
        _ => Ok(()),
    }
}
fn put_back(b: &Kept) -> Res<()> {
    let (from, to) = (Path::new(&b.backup_path), Path::new(&b.path));
    if from.is_dir() {
        remove(to)?;
        fsx::copy_tree(from, to)?;
    } else {
        std::fs::copy(from, to)?;
        if web::sha256_file(from)? != web::sha256_file(to)? {
            return Err(fail("O arquivo restaurado não ficou igual à cópia:", "The restored file does not match the copy:").with(&b.path));
        }
    }
    Ok(())
}

#[derive(Clone, Debug)]
pub struct Backup {
    pub id: String,
    pub dir: PathBuf,
    pub manual: bool,
    pub files: usize,
    pub record: Option<Record>,
}
impl Backup {
    /// Part of what is installed now.
    pub fn live(&self) -> Option<&Record> {
        self.record.as_ref().filter(|r| !r.is_manual && !r.retired)
    }
}
/// The game is on its own files again: the copies made so far stay on the disk, but no longer count as the original.
fn retire(target: &Path) -> Res<()> {
    for b in backups(target) {
        if let Some(r) = b.live() {
            note(&b.dir, &Record { retired: true, ..r.clone() })?;
        }
    }
    Ok(())
}
/// Newest first.
pub fn backups(target: &Path) -> Vec<Backup> {
    let mut v: Vec<Backup> = std::fs::read_dir(target.join(BACKUPS)).into_iter().flatten().flatten().filter(|e| e.path().is_dir()).map(|e| {
        let record = read_record(&e.path().join("manifest.json")).or_else(|| read_record(&e.path().join("manifest.failed.json")));
        Backup { id: e.file_name().to_string_lossy().into(), dir: e.path(), manual: record.as_ref().is_some_and(|r| r.is_manual), files: record.as_ref().map_or(0, |r| r.backed_up.len()), record }
    }).collect();
    v.sort_by_key(|b| std::cmp::Reverse(b.id.trim_start_matches("manual_").to_string()));
    v
}

/// The copy is there and both ends are inside this game: the record is plain data on disk.
fn usable(k: &Kept, target: &Path) -> bool {
    fsx::inside(Path::new(&k.path), target) && fsx::inside(Path::new(&k.backup_path), &target.join(BACKUPS)) && Path::new(&k.backup_path).exists()
}

pub struct Restored {
    pub back: usize,
    pub removed: usize,
    /// Files of the game that were replaced and have no copy any more.
    pub lost: Vec<String>,
}

/// The game's own files as they were before the first install, or as its last update left them.
/// Also what we put in the folder: path and hash.
fn originals(records: &[Record], target: &Path) -> (BTreeMap<String, Kept>, BTreeMap<String, Added>) {
    let (mut orig, mut ours): (BTreeMap<String, Kept>, BTreeMap<String, Added>) = Default::default();
    for r in records {
        for k in r.backed_up.iter().filter(|k| fsx::inside(Path::new(&k.path), target)) {
            let id = fsx::key(&k.path);
            // without a hash there is no telling a game update from our own file: the first copy counts
            let game = ours.get(&id).is_none_or(|a| !a.sha256.is_empty() && !k.sha256.is_empty() && a.sha256 != k.sha256);
            if game && !is_opti(Path::new(&k.backup_path)) {
                orig.insert(id, k.clone());
            }
        }
        for c in r.copied.iter().filter(|c| Path::new(&c.path).parent().is_some_and(|d| fsx::key(d) == fsx::key(target))) {
            ours.insert(fsx::key(&c.path), c.clone());
        }
    }
    (orig, ours)
}

/// Puts the game's own files back and takes OptiScaler out. With the id of a manual copy, its files go on top.
pub fn restore(target: &Path, id: Option<&str>) -> Res<Restored> {
    let _one = BUSY.lock().unwrap_or_else(|e| e.into_inner());
    check_target(target)?;
    let all = backups(target);
    let manual = match id {
        Some(i) => all.iter().find(|b| b.id == i).ok_or_else(|| fail("Esta cópia de segurança não existe mais.", "This backup no longer exists."))?.record.as_ref().filter(|r| r.is_manual),
        None => None,
    };
    let mut records: Vec<Record> = all.iter().rev().filter_map(|b| b.live().cloned()).collect();
    if let Some(c) = read_record(&target.join(RECORD)) {
        // the folder of copies may have been deleted by hand: the record still says what was the game's
        if !records.iter().any(|r| fsx::key(&r.backup_dir) == fsx::key(&c.backup_dir)) {
            records.push(c);
        }
    } else if manual.is_none() && !records.iter().any(|r| r.partial) && !LOADERS.iter().any(|l| is_opti(&target.join(l))) {
        return Err(fail("Não há nada do OptiScaler nesta pasta.", "There is nothing from OptiScaler in this folder."));
    }
    let is_loader = |p: &Path| LOADERS.iter().any(|l| fsx::key(target.join(l)) == fsx::key(p));
    // decide everything first
    let (mut orig, ours) = originals(&records, target);
    // a file that is no longer the one we put there came with an update of the game: it is the original now
    let newer = |p: &Path| p.is_file() && ours.get(&fsx::key(p)).is_some_and(|a| !a.sha256.is_empty() && web::sha256_file(p).is_ok_and(|h| h != a.sha256));
    orig.retain(|_, k| !newer(Path::new(&k.path)));
    let settings = fsx::key(target.join("OptiScaler.ini"));
    for k in manual.iter().flat_map(|r| &r.backed_up).filter(|k| usable(k, target) && fsx::key(&k.path) != settings && !is_opti(Path::new(&k.backup_path))) {
        orig.insert(fsx::key(&k.path), k.clone());
    }
    let (back, gone): (Vec<Kept>, Vec<Kept>) = orig.values().cloned().partition(|k| usable(k, target));
    for k in &back {
        if !k.sha256.is_empty() && web::sha256_file(Path::new(&k.backup_path))? != k.sha256 {
            return Err(fail("A cópia de segurança foi alterada depois de feita. Nada foi restaurado:", "The backup was changed after it was made. Nothing was restored:").with(&k.backup_path));
        }
    }
    let gone: Vec<Kept> = gone.into_iter().filter(|k| fsx::key(&k.path) != settings).collect();
    let mut out: BTreeSet<PathBuf> = ours.values().map(|c| PathBuf::from(&c.path)).filter(|p| !newer(p)).collect();
    out.extend(LOADERS.iter().map(|l| target.join(l)).filter(|p| is_opti(p)));
    out.extend(["OptiScaler.dll", "OptiScaler.ini", "OptiScaler.log", "fakenvapi.ini", "nvngx.ini", "D3D12_Optiscaler"].iter().map(|n| target.join(n)));
    // replaced below, or without a copy: ours works, nothing at all may not
    let stay: BTreeSet<String> = back.iter().chain(gone.iter().filter(|k| !is_opti(Path::new(&k.path)))).map(|k| fsx::key(&k.path)).collect();
    let mut failed: Vec<String> = vec![];
    let mut removed = 0;
    for p in out.iter().filter(|p| p.exists() && !stay.contains(&fsx::key(p))) {
        // a loader name installed by us may by now hold a file from another program
        if is_loader(p) && !is_opti(p) {
            continue;
        }
        match remove(p) {
            Ok(()) => removed += 1,
            Err(_) => failed.push(p.display().to_string()),
        }
    }
    let mut n = 0;
    for k in &back {
        match put_back(k) {
            Ok(()) => n += 1,
            Err(_) => failed.push(k.path.clone()),
        }
    }
    if !failed.is_empty() {
        // the record stays, so trying again still knows what was installed
        return Err(fail("Restauração parcial. Feche o jogo e tente de novo. Não foi possível alterar:", "Partial restore. Close the game and try again. Could not change:").with(failed.join(", ")));
    }
    retire(target)?;
    remove(&target.join(RECORD))?;
    Ok(Restored { back: n, removed, lost: gone.iter().filter_map(|k| Some(Path::new(&k.path).file_name()?.to_string_lossy().into_owned())).collect() })
}

/// Copy of the loader files as they are now.
pub fn snapshot(target: &Path) -> Res<usize> {
    let _one = BUSY.lock().unwrap_or_else(|e| e.into_inner());
    if !target.is_dir() {
        return Err(fail("Pasta do jogo inválida:", "Invalid game folder:").with(target.display()));
    }
    let names: Vec<&str> = LOADERS.into_iter().chain(["OptiScaler.ini", "nvngx.dll", "nvapi64.dll"]).filter(|n| target.join(n).is_file()).collect();
    if names.is_empty() {
        return Err(fail("Não há arquivos que o OptiScaler troque nesta pasta: nada para guardar.", "There are no files OptiScaler replaces in this folder: nothing to keep."));
    }
    let d = new_backup(target, "manual_")?;
    let mut r = Record { created_at: chrono::Utc::now().to_rfc3339().into(), is_manual: true, backup_dir: d.display().to_string(), ..Default::default() };
    for n in &names {
        keep(&target.join(n), &d, &mut r)?;
    }
    Ok(names.len())
}

/// Deletes one backup. Copies made by an install, which hold the originals, cannot go while OptiScaler is installed.
pub fn delete_backup(target: &Path, id: &str) -> Res<()> {
    let _one = BUSY.lock().unwrap_or_else(|e| e.into_inner());
    let all = backups(target);
    let b = all.iter().find(|b| b.id == id).ok_or_else(|| fail("Esta cópia de segurança não existe mais.", "This backup no longer exists."))?;
    if b.live().is_some_and(|r| r.partial || target.join(RECORD).exists()) {
        return Err(fail("Esta cópia guarda os arquivos originais do jogo. Restaure o jogo antes de apagá-la.", "This backup holds the game's original files. Restore the game before deleting it."));
    }
    Ok(std::fs::remove_dir_all(&b.dir)?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fsx::temp;

    fn setup(name: &str) -> (PathBuf, PathBuf, PathBuf) {
        let d = temp(name);
        let (src, game) = (d.join("src"), d.join("game"));
        std::fs::create_dir_all(src.join("Licenses")).unwrap();
        std::fs::create_dir_all(&game).unwrap();
        std::fs::write(src.join("OptiScaler.dll"), b"xx OptiScaler xx").unwrap();
        std::fs::write(src.join("OptiScaler.ini"), "; c\r\n[Upscalers]\r\nDx12Upscaler=auto\r\n[FSR]\r\n").unwrap();
        std::fs::write(src.join("libxess.dll"), b"new xess").unwrap();
        std::fs::write(src.join("version.txt"), "v1").unwrap();
        std::fs::write(src.join("setup_windows.bat"), b"x").unwrap();
        std::fs::write(src.join(r"Licenses\a.txt"), b"x").unwrap();
        // any 64-bit program, never started
        std::fs::copy(r"C:\Windows\System32\where.exe", game.join("game.exe")).unwrap();
        std::fs::write(game.join("dxgi.dll"), b"reshade").unwrap();
        std::fs::write(game.join("libxess.dll"), b"old xess").unwrap();
        std::fs::write(game.join("nvngx_dlss.dll"), b"dlss").unwrap();
        (d, src, game)
    }
    fn listing(d: &Path) -> Vec<(String, Vec<u8>)> {
        let mut v: Vec<_> = std::fs::read_dir(d).unwrap().flatten().filter(|e| e.path().is_file()).map(|e| (e.file_name().to_string_lossy().into_owned(), std::fs::read(e.path()).unwrap())).collect();
        v.sort();
        v
    }

    #[test]
    fn install_twice_and_restore_gives_the_original_folder() {
        let (d, src, game) = setup("opti");
        let before = listing(&game);
        let c = Choice { loader: "dxgi.dll".into(), upscaler: "fsr31".into(), ..Default::default() };
        let exe = game.join("game.exe");
        let a = analyze(&exe, None, &c, Gpu::Nvidia).unwrap();
        assert!(a.found.dlss && a.input == "dlss" && !a.active() && a.notes.iter().any(|n| n.detail == "dxgi.dll"));
        assert_eq!(pick_loader(&a), "winmm.dll"); // dxgi belongs to another program
        install(&a, &c, Gpu::Nvidia, &src, None).unwrap();
        assert!(is_opti(&game.join("dxgi.dll")) && game.join(r"Licenses\a.txt").is_file() && !game.join("setup_windows.bat").exists());
        assert!(std::fs::read_to_string(game.join("OptiScaler.ini")).unwrap().contains("Dx12Upscaler=fsr31\r\n"));
        let a = analyze(&exe, None, &c, Gpu::Nvidia).unwrap();
        assert!(a.active() && same(&a, &c, Some("v1")) && !same(&a, &c, Some("v2")) && !same(&a, &Choice { frame_gen: "fsrfg".into(), ..c.clone() }, Some("v1")));
        // changing the loader takes the first one out
        let c2 = Choice { loader: "version.dll".into(), ..c };
        let a = analyze(&exe, None, &c2, Gpu::Nvidia).unwrap();
        install(&a, &c2, Gpu::Nvidia, &src, None).unwrap();
        assert!(!game.join("dxgi.dll").exists() && is_opti(&game.join("version.dll")));
        let b = backups(&game);
        assert_eq!(b.len(), 2);
        assert!(delete_backup(&game, &b[1].id).is_err()); // holds the originals
        // the file nobody replaced on the first install, but the second one does, is the game's too
        std::fs::write(src.join("extra.dll"), b"ours").unwrap();
        std::fs::write(game.join("extra.dll"), b"game").unwrap();
        // the user changed something in the game with the Insert key
        std::fs::write(game.join("OptiScaler.ini"), std::fs::read_to_string(game.join("OptiScaler.ini")).unwrap() + "[Menu]\r\nScale=2\r\n").unwrap();
        let c3 = Choice { upscaler: "auto".into(), ..c2 };
        let a = analyze(&exe, None, &c3, Gpu::Nvidia).unwrap();
        install(&a, &c3, Gpu::Nvidia, &src, None).unwrap();
        let ini = std::fs::read_to_string(game.join("OptiScaler.ini")).unwrap();
        assert!(ini.contains("Scale=2") && ini.contains("Dx12Upscaler=auto"), "{ini}");
        let r = restore(&game, None).unwrap();
        assert!(r.lost.is_empty());
        assert_eq!(std::fs::read(game.join("extra.dll")).unwrap(), b"game");
        std::fs::remove_file(game.join("extra.dll")).unwrap();
        assert_eq!(listing(&game), before);
        assert!(!game.join("Licenses").exists() && restore(&game, None).is_err());
        // the game was updated after that: the second time around, the original is the updated file
        std::fs::write(game.join("libxess.dll"), b"xess of the update").unwrap();
        let before = listing(&game);
        let a = analyze(&exe, None, &c3, Gpu::Nvidia).unwrap();
        install(&a, &c3, Gpu::Nvidia, &src, None).unwrap();
        restore(&game, None).unwrap();
        assert_eq!(listing(&game), before.iter().filter(|x| x.0 != "extra.dll").cloned().collect::<Vec<_>>());
        // updated while OptiScaler was in: the new file stays
        install(&a, &c3, Gpu::Nvidia, &src, None).unwrap();
        std::fs::write(game.join("libxess.dll"), b"newer still").unwrap();
        restore(&game, None).unwrap();
        assert_eq!(std::fs::read(game.join("libxess.dll")).unwrap(), b"newer still");
        // the copies were deleted by hand: the game keeps a file to load, and the user is told
        let a = analyze(&exe, None, &c3, Gpu::Nvidia).unwrap();
        install(&a, &c3, Gpu::Nvidia, &src, None).unwrap();
        std::fs::remove_dir_all(game.join(BACKUPS)).unwrap();
        let r = restore(&game, None).unwrap();
        assert!(game.join("libxess.dll").exists() && r.lost == ["libxess.dll"], "{:?}", r.lost);
        std::fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn failed_install_rolls_back_and_a_changed_backup_is_refused() {
        let (d, src, game) = setup("opti-fail");
        let before = listing(&game);
        // the program dies right after the first copy: the backup already says what it holds
        let b = new_backup(&game, "").unwrap();
        keep(&game.join("dxgi.dll"), &b, &mut Record::default()).unwrap();
        assert!(backups(&game)[0].record.iter().flat_map(|r| &r.backed_up).filter(|k| usable(k, &game)).count() == 1);
        std::fs::remove_dir_all(game.join(BACKUPS)).unwrap();
        let c = Choice { loader: "dxgi.dll".into(), ..Default::default() };
        let a = analyze(&game.join("game.exe"), None, &c, Gpu::Unknown).unwrap();
        assert!(install(&a, &c, Gpu::Unknown, &src, Some(Path::new("missing.dll"))).is_err());
        assert_eq!(listing(&game), before);
        install(&a, &c, Gpu::Unknown, &src, None).unwrap();
        let b = backups(&game).into_iter().find(|b| b.dir.join("manifest.json").exists()).unwrap();
        std::fs::write(b.dir.join("dxgi.dll"), b"tampered").unwrap();
        let e = restore(&game, Some(&b.id)).err().unwrap();
        assert!(e.en.contains("changed") && is_opti(&game.join("dxgi.dll")));
        std::fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn a_crafted_record_cannot_reach_outside() {
        let (d, src, game) = setup("opti-evil");
        let c = Choice::default();
        let a = analyze(&game.join("game.exe"), None, &c, Gpu::Unknown).unwrap();
        install(&a, &c, Gpu::Unknown, &src, None).unwrap();
        let victim = d.join("victim.txt");
        std::fs::write(&victim, b"keep").unwrap();
        let b = &backups(&game)[0];
        let mut r = b.record.clone().unwrap();
        r.backed_up.push(Kept { path: victim.display().to_string(), backup_path: b.dir.join("libxess.dll").display().to_string(), kind: "file".into(), sha256: String::new() });
        r.copied.push(Added { path: victim.display().to_string(), sha256: String::new() });
        std::fs::write(b.dir.join("manifest.json"), serde_json::to_vec(&r).unwrap()).unwrap();
        restore(&game, None).unwrap();
        assert_eq!(std::fs::read(&victim).unwrap(), b"keep");
        std::fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn ini_keeps_everything_else() {
        let s = "; note\n[A]\nx=1\n\n[B]\nY = 2 \n";
        assert_eq!(set_ini(s, "b", "y", "3"), "; note\n[A]\nx=1\n\n[B]\ny=3\n");
        assert_eq!(set_ini("[A]\nx=1\n[B]", "A", "z", "9"), "[A]\nx=1\nz=9\n[B]");
        assert!(set_ini(s, "C", "k", "v").ends_with("\n[C]\nk=v"));
        let p = ini_patch(&Choice { upscaler: "fsr4_rdna2".into(), frame_gen: "xefg".into(), ..Default::default() }, "fsr", "dlssg", false, Gpu::Rdna(2));
        for want in [("FSR", "Fsr4ForceEnableInt8", "true"), ("FrameGen", "FGInput", "dlssg"), ("FrameGen", "FGOutput", "xefg"), ("Inputs", "UseFfxInputs", "true"), ("Spoofing", "Dxgi", "false")] {
            assert!(p.iter().any(|x| (x.0, x.1, x.2.as_str()) == want), "{want:?}");
        }
    }

    #[test]
    fn cards() {
        assert_eq!(gpu("AMD Radeon RX 6700 XT"), Gpu::Rdna(2));
        assert_eq!(gpu("AMD Radeon RX 9070"), Gpu::Rdna(4));
        assert_eq!(gpu("AMD Radeon 780M Graphics"), Gpu::Rdna(3));
        assert_eq!(gpu("NVIDIA GeForce RTX 4070"), Gpu::Nvidia);
        assert_eq!(gpu("NVIDIA GeForce GTX 1080"), Gpu::Gtx);
        assert_eq!(gpu("Intel(R) Arc(TM) A770"), Gpu::Intel);
    }
    #[test]
    #[ignore = "changes Windows: only in the test VM"]
    fn vm_real_release_in_and_out() {
        dh_core::sys::only_in_vm();
        let exe = crate::testing::test_game("dhopti");
        let game = exe.parent().unwrap().to_path_buf();
        std::fs::write(game.join("nvngx_dlss.dll"), b"dlss").unwrap();
        std::fs::write(game.join("dxgi.dll"), b"reshade").unwrap();
        std::fs::write(game.join("libxess.dll"), b"old xess").unwrap();
        let before = listing(&game);
        println!("release {:?}", update().map_err(|e| format!("{e:?}")).unwrap());
        for c in [Choice { loader: "dxgi.dll".into(), agility: true, ..Default::default() }, Choice { frame_gen: "fsrfg".into(), ..Default::default() }] {
            let (did, a) = apply(&exe, None, &c, Gpu::Nvidia, false).map_err(|e| format!("{e:?}")).unwrap();
            let a2 = analyze(&exe, None, &c, Gpu::Nvidia).unwrap();
            println!("{did} {} files={} notes={:?}", a.loader, listing(&game).len(), a2.notes);
            assert!(did && a2.active() && same(&a2, &c, version().as_deref()) && !apply(&exe, None, &c, Gpu::Nvidia, true).unwrap().0);
        }
        // the game opens with it: Windows accepts the loader
        let mut p = std::process::Command::new(&exe).arg("4").current_dir(&game).spawn().unwrap();
        println!("game with OptiScaler ended: {:?}", p.wait().unwrap());
        // the same with the Visual C++ runtime beside it
        let vc = ["msvcp140.dll", "vcruntime140.dll", "vcruntime140_1.dll"];
        vc.iter().for_each(|d| _ = std::fs::copy(Path::new(r"C:\Program Files\DarkHub Native\resources\libreoffice\program").join(d), game.join(d)).unwrap());
        // without a graphics card OptiScaler itself does not go on, but it must be loaded
        let mut p = std::process::Command::new(&exe).arg("4").current_dir(&game).spawn().unwrap();
        std::thread::sleep(std::time::Duration::from_secs(4));
        let m = dh_core::proc::ps(&format!("(Get-Process -Id {}).Modules.FileName", p.id()), std::time::Duration::from_secs(60)).unwrap();
        assert!(m.contains(&game.join("dxgi.dll").display().to_string()), "{m}");
        let _ = (p.kill(), p.wait());
        vc.iter().for_each(|d| std::fs::remove_file(game.join(d)).unwrap());
        println!("its log: {:?}", std::fs::read_to_string(game.join("OptiScaler.log")).map(|s| s.lines().rev().take(4).map(String::from).collect::<Vec<_>>()));
        let other = game.join("dhother.exe");
        std::fs::copy(r"C:\Windows\System32\PING.EXE", &other).unwrap();
        let mut p = std::process::Command::new(&other).args(["-n", "6", "127.0.0.1"]).spawn().unwrap();
        println!("while running: {:?}", restore(&game, None).err());
        println!("{:?}", p.wait().unwrap());
        std::fs::remove_file(other).unwrap();
        println!("restored {:?}", restore(&game, None).map_err(|e| format!("{e:?}")).unwrap().back);
        assert_eq!(listing(&game), before);
        let left: Vec<_> = std::fs::read_dir(&game).unwrap().flatten().filter(|e| e.path().is_dir()).map(|e| e.file_name()).collect();
        println!("folders left {left:?}");
        std::fs::remove_dir_all(game).unwrap();
    }
}
