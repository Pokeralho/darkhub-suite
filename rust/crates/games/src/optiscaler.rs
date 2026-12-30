//! OptiScaler in game folders. Same file names and records as the Electron edition, so either can undo the other's work.
//! Every replaced file is copied and checked first; a failed install is rolled back.
use crate::fsx::{self, Fail, Res, fail};
use crate::upscale::{self, Get, Want, name_of};
use dh_core::{settings, sys, web};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::AtomicBool;

pub const LOADERS: [&str; 8] = ["dxgi.dll", "winmm.dll", "version.dll", "dbghelp.dll", "d3d12.dll", "wininet.dll", "winhttp.dll", "OptiScaler.asi"];
const RELEASE: &str = "https://api.github.com/repos/optiscaler/OptiScaler/releases/latest";
pub const RECORD: &str = "DarkHubOptiScaler.json";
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
/// FSR 4 had a choice for each generation of Radeon until OptiScaler learned to tell them apart.
fn modern(upscaler: &str) -> String {
    if upscaler.starts_with("fsr4") { "fsr4".into() } else { upscaler.into() }
}
impl From<&crate::library::Opti> for Choice {
    fn from(o: &crate::library::Opti) -> Self {
        Self { loader: o.loader.clone(), upscaler: modern(&o.upscaler), input: o.input_api.clone(), frame_gen: o.frame_gen.clone(), agility: o.include_agility_sdk }
    }
}
impl From<&Installed> for Choice {
    /// To install the same again. What was found by itself is looked for again.
    fn from(i: &Installed) -> Self {
        let or = |s: &str, d: &str| if s.is_empty() { d.to_string() } else { s.to_string() };
        Self { loader: or(&i.loader, "auto"), upscaler: modern(&or(&i.upscaler, "auto")), input: or(&i.input_choice, "auto"), frame_gen: or(&i.frame_gen, "off"), agility: i.include_agility_sdk }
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

/// What the game itself brings, from the names of its files.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Detected {
    pub dlss: bool,
    /// NVIDIA's file itself, which OptiScaler needs for DLSS.
    pub ngx: bool,
    pub dlss_fg: bool,
    pub fsr: bool,
    pub fsr_fg: bool,
    pub xess: bool,
    pub vulkan: bool,
    pub d3d12: bool,
}
impl Detected {
    /// Learns from the lower-case name of a file. False: it says nothing.
    fn see(&mut self, n: &str) -> bool {
        match n {
            "nvngx_dlss.dll" => (self.dlss, self.ngx) = (true, true),
            "nvngx_dlssg.dll" | "sl.dlss_g.dll" => (self.dlss, self.dlss_fg) = (true, true),
            "sl.dlss.dll" | "sl.interposer.dll" => self.dlss = true,
            "libxess.dll" | "libxess_dx11.dll" | "libxess_fg.dll" => self.xess = true,
            "vulkan-1.dll" => self.vulkan = true,
            "d3d12.dll" | "d3d12core.dll" => self.d3d12 = true,
            _ if n.ends_with(".dll") && (n.contains("fsr2") || n.contains("fsr3") || n.starts_with("amd_fidelityfx_")) => {
                self.fsr = true;
                self.fsr_fg |= n.contains("framegeneration") || n.contains("frameinterpolation");
            }
            _ => return false,
        }
        true
    }
}

/// What is in the game's folder (`read`), and what a choice means there (`choose`).
#[derive(Clone, Debug, Default)]
pub struct Analysis {
    pub target: PathBuf,
    pub found: Detected,
    /// Loader DLLs present in the folder; true when it is OptiScaler.
    pub loaders: Vec<(String, bool)>,
    pub installed: Option<Record>,
    pub anticheat: Option<String>,
    /// An install that stopped midway left files here.
    pub broken: bool,
    /// The game ships the Agility SDK.
    own_agility: bool,
    /// File of the Visual C++ runtime that this Windows does not have.
    runtime: Option<&'static str>,
    pub loader: String,
    pub input: String,
    pub fg_input: String,
    pub agility: bool,
    pub notes: Vec<Fail>,
}
impl Analysis {
    pub fn active(&self) -> bool {
        self.loaders.iter().any(|l| l.1)
    }
    /// Something of OptiScaler is in the folder.
    pub fn there(&self) -> bool {
        self.active() || self.installed.is_some() || self.broken
    }
    /// Reads nothing: a choice can change on every click.
    pub fn choose(&mut self, c: &Choice, gpu: Gpu) {
        let (f, was) = (self.found, self.installed.as_ref().map(|r| r.optiscaler.clone()).unwrap_or_default());
        self.loader = LOADERS.iter().find(|l| l.eq_ignore_ascii_case(&c.loader)).map_or_else(|| pick_loader(self), |l| l.to_string());
        let has = [("dlss", f.dlss), ("fsr", f.fsr), ("xess", f.xess)];
        // files of an OptiScaler that DarkHub did not install have the names of a game's
        let guess = if self.active() && self.installed.is_none() && !f.dlss { "auto" } else { has.iter().find(|h| h.1 && h.0 == was.input_api).or(has.iter().find(|h| h.1)).map_or("auto", |h| h.0) };
        self.input = if c.input == "auto" { guess.into() } else { c.input.clone() };
        self.fg_input = if f.dlss_fg { "dlssg" } else if f.fsr_fg { "fsrfg" } else { "upscaler" }.into();
        self.agility = c.agility && !self.own_agility;
        let mut n = vec![];
        if c.agility && self.own_agility {
            n.push(fail("O jogo já traz o Agility SDK: o do OptiScaler fica de fora para não haver conflito (erro 0xc0000142).", "The game already ships the Agility SDK: OptiScaler's is left out to avoid a conflict (error 0xc0000142)."));
        }
        if !(f.dlss || f.fsr || f.xess) {
            n.push(fail("Nenhum arquivo de DLSS, FSR ou XeSS neste jogo. Se ele tem essas opções, a pasta pode estar errada.", "No DLSS, FSR or XeSS file in this game. If it has those options, the folder may be wrong."));
        }
        match c.upscaler.as_str() {
            "fsr4" if !matches!(gpu, Gpu::Rdna(_)) => n.push(fail("O FSR 4 é para placas Radeon RX 6000 ou mais novas: pode não funcionar aqui.", "FSR 4 is for Radeon RX 6000 cards or newer: it may not work here.")),
            "dlss" if gpu != Gpu::Nvidia => n.push(fail("DLSS precisa de placa NVIDIA RTX.", "DLSS needs an NVIDIA RTX card.")),
            _ => {}
        }
        if self.loaders.iter().any(|l| l.0 == self.loader && !l.1) {
            n.push(fail("Já existe um arquivo com este nome, de outro programa. Ele será guardado antes de ser trocado:", "A file with this name, from another program, already exists. It will be kept before being replaced:").with(&self.loader));
        }
        // a new Windows does not have it, and the game would close with "DLL not found" before drawing anything
        if let Some(d) = self.runtime {
            n.push(fail("O OptiScaler precisa do Microsoft Visual C++ 2015-2022 (x64), e este Windows não o tem: o jogo não vai abrir até ele ser instalado. Falta:", "OptiScaler needs Microsoft Visual C++ 2015-2022 (x64), and this Windows does not have it: the game will not open until it is installed. Missing:").with(d));
        }
        if c.frame_gen != "off" && self.fg_input == "upscaler" {
            n.push(fail("O jogo não tem geração de quadros própria: a interface pode piscar em alguns jogos.", "The game has no frame generation of its own: the on-screen interface may flicker in some games."));
        }
        self.notes = n;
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
    /// The input in use, and the one asked for ("auto", or empty in old records: it was found by itself).
    pub input_api: String,
    pub input_choice: String,
    pub include_agility_sdk: bool,
    pub frame_gen: String,
    pub fg_input: String,
}

fn read_record(f: &Path, target: &Path) -> Option<Record> {
    let mut r: Record = serde_json::from_slice(&std::fs::read(f).ok()?).ok()?;
    // the game was moved, or its disk has another letter: the files are where the record is now
    let root = Path::new(&r.backup_dir).parent().filter(|b| b.file_name().is_some_and(|n| n.eq_ignore_ascii_case(BACKUPS))).and_then(Path::parent).map(PathBuf::from);
    if let Some(old) = root.filter(|old| fsx::key(old) != fsx::key(target)) {
        let there = |p: &mut String| {
            if fsx::inside(Path::new(p.as_str()), &old) {
                *p = target.join(Path::new(p.as_str()).components().skip(old.components().count()).collect::<PathBuf>()).display().to_string();
            }
        };
        there(&mut r.backup_dir);
        r.backed_up.iter_mut().for_each(|k| [&mut k.path, &mut k.backup_path].into_iter().for_each(there));
        r.copied.iter_mut().for_each(|c| there(&mut c.path));
    }
    Some(r)
}

/// The names OptiScaler can have in a game.
fn is_loader(f: &Path) -> bool {
    LOADERS.iter().chain(&["OptiScaler.dll"]).any(|l| f.file_name().is_some_and(|n| n.eq_ignore_ascii_case(l)))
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

// ------------------------------------------------------------------ packages
/// Version of an unpacked release.
fn tag_of(dir: &Path) -> Option<String> {
    let tag = std::fs::read_to_string(dir.join("version.txt")).ok()?.trim().to_string();
    (!tag.is_empty() && dir.join("OptiScaler.dll").is_file()).then_some(tag)
}
/// The releases on this PC: the newest and the one before it. Only administrators can write there: games load these files.
pub fn packs() -> [Option<String>; 2] {
    let d = upscale::admin_dir("OptiScaler");
    ["Official", "Previous"].map(|n| tag_of(&d.as_ref()?.join(n)))
}
/// Folder of the release with this version; None: of the newest one here.
pub fn pack(version: Option<&str>) -> Option<PathBuf> {
    let d = upscale::admin_dir("OptiScaler")?;
    ["Official", "Previous"].map(|n| d.join(n)).into_iter().find(|d| tag_of(d).is_some_and(|t| version.is_none_or(|v| v == t)))
}
pub fn latest() -> Res<fsx::Asset> {
    fsx::release(RELEASE, |n| n.to_lowercase().ends_with(".7z") || n.to_lowercase().ends_with(".zip"))
}
/// Whether DarkHub knows how to use a release, from the INI it was published with. None: it cannot be told before the download.
pub fn knows(tag: &str) -> Res<Option<bool>> {
    if !tag.bytes().all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b)) {
        return Ok(None);
    }
    match web::get_text(&format!("https://raw.githubusercontent.com/optiscaler/OptiScaler/{tag}/OptiScaler.ini")) {
        Ok(ini) => Ok(Some(lacks(&ini).is_none())),
        Err(e) if e.contains("404") => Ok(None),
        Err(e) => Err(fail("O GitHub não respondeu:", "GitHub did not answer:").with(e)),
    }
}

/// Downloads the newest official release, checked against GitHub's SHA-256. The one that was here becomes the previous one.
pub fn download(cancel: &AtomicBool, mut say: impl FnMut(u64, u64)) -> Res<PathBuf> {
    let a = latest()?;
    let home = sys::admin_dir("OptiScaler")?;
    let work = home.join("work");
    let _ = std::fs::remove_dir_all(&work);
    let f = work.join(if a.name.to_lowercase().ends_with(".7z") { "p.7z" } else { "p.zip" });
    let r = web::download(&a.url, &f, Some(&a.sha256), 300 << 20, cancel, |n, all| say(n, all.unwrap_or(0))).map_err(|e| fail("O download falhou:", "The download failed:").with(e)).and_then(|()| {
        fsx::unpack(&f, &work.join("x"))?;
        let dll = upscale::find(&work.join("x"), |n| n == "optiscaler.dll").into_iter().next().ok_or_else(|| fail("O pacote não tem o OptiScaler.dll.", "The package has no OptiScaler.dll."))?;
        shelve(&home, dll.parent().expect("a file has a folder"), &a.tag)
    });
    let _ = std::fs::remove_dir_all(work);
    // the copy of the versions before this one, where any program could write
    let _ = std::fs::remove_dir_all(settings::data_dir().join("OptiScaler"));
    r
}
/// Puts an unpacked release in its place, when DarkHub knows how to use it.
fn shelve(home: &Path, new: &Path, tag: &str) -> Res<PathBuf> {
    if let Some(what) = lacks(&std::fs::read_to_string(new.join("OptiScaler.ini"))?) {
        upscale::change(|s| s.known.beyond = tag.into());
        return Err(fail("Esta versão do OptiScaler mudou demais para este DarkHub, e a que você tem ficou. Falta nela:", "This version of OptiScaler changed too much for this DarkHub, and the one you have stayed. It lacks:").with(what));
    }
    std::fs::write(new.join("version.txt"), tag)?;
    let (now, before) = (home.join("Official"), home.join("Previous"));
    if tag_of(&now).is_some_and(|t| t != tag) {
        remove(&before)?;
        std::fs::rename(&now, &before)?;
    }
    remove(&now)?;
    std::fs::rename(new, &now)?;
    Ok(now)
}

// -------------------------------------------------------------------- reading
/// Unreal games start from a small program at the top; the DLL belongs next to the real one. Gives the program and that folder.
pub fn real(exe: &Path) -> (PathBuf, PathBuf) {
    let dir = exe.parent().map(PathBuf::from).unwrap_or_default();
    if dir.join("Engine").is_dir() {
        let ship = upscale::find(&dir, |n| n.ends_with("-win64-shipping.exe") || n.ends_with("-wingdk-shipping.exe")).into_iter().find(|f| !fsx::inside(f, &dir.join("Engine")));
        if let Some(f) = ship {
            let d = f.parent().map(PathBuf::from).unwrap_or_default();
            return (f, d);
        }
    }
    (exe.into(), dir)
}
/// The top folder of the game that a program is in: Unreal keeps DLSS under Engine\Plugins, far from Game\Binaries\Win64.
pub fn root_of(dir: &Path) -> PathBuf {
    let up = dir.parent().filter(|b| b.file_name().is_some_and(|n| n.eq_ignore_ascii_case("binaries"))).and_then(|b| b.parent()?.parent());
    up.filter(|r| r.join("Engine").is_dir()).unwrap_or(dir).to_path_buf()
}
pub fn loaders(target: &Path) -> Vec<(String, bool)> {
    LOADERS.iter().map(|l| (l.to_string(), target.join(l))).filter(|l| l.1.is_file()).map(|l| (l.0, is_opti(&l.1))).collect()
}

/// What DarkHub did in a folder, from its records.
pub struct Past {
    pub record: Option<Record>,
    /// Installs that count, oldest first.
    installs: Vec<Record>,
    /// Files of the game that were replaced, and where their copies are.
    pub originals: BTreeMap<String, Kept>,
    ours: BTreeMap<String, Ours>,
}
/// What DarkHub put at one place, by every install that counts: one that was cut leaves the file of the one before.
#[derive(Default)]
struct Ours {
    path: String,
    hashes: Vec<String>,
}
impl Ours {
    /// Without a hash there is no telling.
    fn may_be(&self, sha256: &str) -> bool {
        sha256.is_empty() || self.hashes.last().is_none_or(|h| h.is_empty()) || self.hashes.iter().any(|h| h == sha256)
    }
}
impl Past {
    pub fn broken(&self) -> bool {
        self.installs.iter().any(|r| r.partial)
    }
    /// We put this file there: it says nothing about the game.
    pub fn placed(&self, f: &Path) -> bool {
        self.ours.contains_key(&fsx::key(f)) || self.ours.values().any(|o| fsx::inside(f, Path::new(&o.path)))
    }
}
pub fn past(target: &Path) -> Past {
    let record = read_record(&target.join(RECORD), target);
    let mut installs: Vec<Record> = backups(target).iter().rev().filter_map(|b| b.live().cloned()).collect();
    // the folder of copies may have been deleted by hand: the record still says what was the game's
    installs.extend(record.iter().filter(|c| !installs.iter().any(|r| fsx::key(&r.backup_dir) == fsx::key(&c.backup_dir))).cloned().collect::<Vec<_>>());
    let (originals, ours) = originals(&installs, target);
    Past { record, installs, originals, ours }
}

/// Reads the game's folder. `dir`: where OptiScaler goes; None: beside the program.
pub fn read(exe: &Path, dir: Option<&Path>) -> Res<Analysis> {
    if !exe.is_file() {
        return Err(fail("O executável não existe:", "The program does not exist:").with(exe.display()));
    }
    let (exe, target) = dir.map_or_else(|| real(exe), |d| (exe.into(), d.into()));
    if !fsx::maybe_x64(&exe) {
        return Err(fail("O OptiScaler só funciona em jogos de 64 bits.", "OptiScaler only works in 64-bit games."));
    }
    // OptiScaler's own FSR and XeSS files have the names of a game's: only what was there without it counts
    let (past, mut found) = (past(&target), Detected::default());
    for f in upscale::find(&root_of(&target), |n| Detected::default().see(n)).iter().filter(|f| !past.placed(f)) {
        found.see(&name_of(f));
    }
    for k in past.originals.values() {
        found.see(&name_of(Path::new(&k.path)));
    }
    let system = std::env::var_os("SystemRoot").map(|r| Path::new(&r).join("System32")).unwrap_or_default();
    Ok(Analysis {
        found,
        loaders: loaders(&target),
        anticheat: fsx::anticheat_near(&target),
        broken: past.broken(),
        installed: past.record,
        own_agility: target.join("D3D12").is_dir() || target.join("D3D12Core.dll").is_file(),
        runtime: ["msvcp140.dll", "vcruntime140.dll", "vcruntime140_1.dll"].into_iter().find(|d| !system.join(d).is_file() && !target.join(d).is_file()),
        target,
        ..Default::default()
    })
}
/// What is in the game's folder and what would be used there. Only reads.
pub fn analyze(exe: &Path, dir: Option<&Path>, c: &Choice, gpu: Gpu) -> Res<Analysis> {
    let mut a = read(exe, dir)?;
    a.choose(c, gpu);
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

// ------------------------------------------------------------------- settings
/// Keys that only some releases have; without them there is nothing to write.
const OPTIONAL: [&str; 2] = ["Fsr4Update", "Fsr4ForceEnableInt8"];

/// Lines to change in OptiScaler.ini (keys and values of OptiScaler 0.9; `term` puts the values in the words of others).
pub fn ini_patch(c: &Choice, input: &str, fg_input: &str, agility: bool, gpu: Gpu) -> Vec<(&'static str, &'static str, String)> {
    let mut v: Vec<(&'static str, &'static str, String)> = vec![];
    let mut put = |s: &'static str, list: &[(&'static str, &str)]| v.extend(list.iter().map(|(k, x)| (s, *k, x.to_string())));
    let ups = |a: &'static str, b: &'static str, c: &'static str| [("Dx11Upscaler", a), ("Dx12Upscaler", b), ("VulkanUpscaler", c)];
    if c.frame_gen == "off" {
        put("FrameGen", &[("Enabled", "false"), ("FGOutput", "nofg")]);
    } else {
        put("FrameGen", &[("Enabled", "true"), ("FGInput", fg_input), ("FGOutput", &c.frame_gen)]);
    }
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
            put("FSR", &[("UpscalerIndex", "0"), ("Fsr4Update", "true"), ("FsrAgilitySDKUpgrade", if agility { "true" } else { "false" })]);
            if c.upscaler == "fsr4_rdna2" {
                // no longer a choice: only to take back what it wrote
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

/// Names of the same upscaler in other releases.
fn aka(value: &str) -> &'static [&'static str] {
    match value {
        "fsr31" => &["fsr31", "ffx"],
        "fsr31_12" => &["fsr31_12", "ffx_12"],
        "ffx" => &["ffx", "fsr31"],
        "ffx_12" => &["ffx_12", "fsr31_12"],
        _ => &[],
    }
}
/// The words in the comment above a key: the values it takes.
fn offers<'a>(ini: &'a str, section: &str, key: &str) -> Vec<&'a str> {
    let (mut here, mut said) = (false, vec![]);
    for l in ini.lines().map(str::trim) {
        if let Some(c) = l.strip_prefix(';') {
            said.extend(c.split(|c: char| !(c.is_ascii_alphanumeric() || c == '_')).filter(|w| !w.is_empty()));
            continue;
        }
        if let Some(h) = l.strip_prefix('[').and_then(|l| l.strip_suffix(']')) {
            here = h.eq_ignore_ascii_case(section);
        } else if here && l.split_once('=').is_some_and(|(k, _)| k.trim().eq_ignore_ascii_case(key)) {
            return said;
        }
        said.clear();
    }
    said
}
/// How this release says it. None: it does not have the key any more, and does without it.
fn term(fresh: &str, section: &str, key: &str, value: &str) -> Option<String> {
    if OPTIONAL.contains(&key) && get_ini(fresh, section, key).is_none() {
        return None;
    }
    let known = offers(fresh, section, key);
    Some(aka(value).iter().find(|n| known.contains(n)).unwrap_or(&value).to_string())
}
/// The first thing that DarkHub writes and this INI does not know. None: DarkHub can use this release.
fn lacks(ini: &str) -> Option<String> {
    let mut all = BTreeSet::new();
    for upscaler in ["fsr22", "fsr31", "fsr4", "xess", "dlss"] {
        for (input, frame_gen, gpu) in [("dlss", "off", Gpu::Intel), ("fsr", "fsrfg", Gpu::Amd), ("xess", "xefg", Gpu::Amd)] {
            for fg_input in ["dlssg", "fsrfg", "upscaler"] {
                all.extend(ini_patch(&Choice { upscaler: upscaler.into(), frame_gen: frame_gen.into(), ..Default::default() }, input, fg_input, false, gpu));
            }
        }
    }
    all.into_iter().find_map(|(s, k, v)| {
        if get_ini(ini, s, k).is_none() {
            return (!OPTIONAL.contains(&k)).then(|| format!("[{s}] {k}"));
        }
        let listed = (k.ends_with("Upscaler") || k.starts_with("FG")).then(|| offers(ini, s, k));
        listed.filter(|l| !l.contains(&v.as_str()) && !aka(&v).iter().any(|n| l.contains(n))).map(|_| format!("{k}={v}"))
    })
}
/// Every value of an INI: section, key, value.
fn values(text: &str) -> Vec<(String, String, String)> {
    let mut section = String::new();
    text.lines().map(str::trim).filter(|l| !l.starts_with(';')).filter_map(|l| {
        if let Some(h) = l.strip_prefix('[').and_then(|l| l.strip_suffix(']')) {
            section = h.into();
        }
        l.split_once('=').map(|(k, v)| (section.clone(), k.trim().to_string(), v.trim().to_string()))
    }).collect()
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
        fsx::place(p, &to)?;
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
    write(&dir.join("manifest.json"), r)
}
/// The same beside the game.
fn record(target: &Path, r: &Record) -> Res<()> {
    write(&target.join(RECORD), r)
}
fn write(file: &Path, r: &Record) -> Res<()> {
    fsx::step();
    Ok(settings::write_atomic(file, &serde_json::to_vec_pretty(r).map_err(|e| e.to_string())?)?)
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

/// The same choices are already in the folder, and it is whole. With a `version`, that one too.
pub fn same(a: &Analysis, c: &Choice, version: Option<&str>) -> bool {
    let Some(o) = a.installed.as_ref().map(|r| &r.optiscaler) else { return false };
    let is = Choice::from(o);
    version.is_none_or(|v| o.source_version.as_deref() == Some(v)) && (c.loader == "auto" || c.loader.eq_ignore_ascii_case(&o.loader)) && (c.input == is.input || c.input == o.input_api) && (&c.upscaler, &c.frame_gen, a.agility) == (&is.upscaler, &is.frame_gen, is.agility) && a.active() && a.target.join("OptiScaler.ini").is_file()
}

/// Installs, or does nothing when the same is already there and `only_if_needed`. True when files were changed. A game with
/// anti-cheat only when `force`.
pub fn apply(exe: &Path, dir: Option<&Path>, c: &Choice, gpu: Gpu, only_if_needed: bool, force: bool) -> Res<(bool, Analysis)> {
    let mut version = None;
    if only_if_needed {
        let a = analyze(exe, dir, c, gpu)?;
        // whatever its version: a newer one comes from the Upscale page, and going back to the one before must last
        if same(&a, c, None) {
            return Ok((false, a));
        }
        // an update of the game took it out
        version = a.installed.and_then(|r| r.optiscaler.source_version).filter(|v| pack(Some(v)).is_some());
    }
    let get = |w: &Want| upscale::supply(w, &AtomicBool::new(false), &|_, _| {});
    put(exe, dir, c, gpu, force, version.as_deref(), &get).map(|a| (true, a))
}
/// The same with one version, and files that come from `get`.
pub fn put(exe: &Path, dir: Option<&Path>, c: &Choice, gpu: Gpu, force: bool, version: Option<&str>, get: Get) -> Res<Analysis> {
    let _one = BUSY.lock().unwrap_or_else(|e| e.into_inner());
    let a = analyze(exe, dir, c, gpu)?;
    if let (Some(ac), false) = (&a.anticheat, force) {
        return Err(fail("Este jogo tem anti-cheat, que pode tratar arquivos trocados como trapaça:", "This game has an anti-cheat, which may treat replaced files as cheating:").with(ac));
    }
    if a.target.join(crate::dlss::OLD_RECORD).exists() {
        return Err(fail("Este jogo tem uma instalação antiga do DLSS 5 do DarkHub. Remova-a antes, na página Upscale.", "This game has an old DarkHub DLSS 5 install. Remove it first, on the Upscale page."));
    }
    check_target(&a.target)?;
    let source = get(&Want::Opti(version.map(String::from)))?;
    let extra = if c.upscaler == "dlss" && !a.found.ngx { Some(get(&Want::Dlss("nvngx_dlss.dll".into()))?) } else { None };
    check_target(&a.target)?; // a download takes its time
    install(&a, c, gpu, &source, extra.as_deref())?;
    Ok(a)
}

/// `extra`: NVIDIA's file, for a game that has none.
fn install(a: &Analysis, c: &Choice, gpu: Gpu, source: &Path, extra: Option<&Path>) -> Res<()> {
    let t = &a.target;
    fsx::sweep(t);
    // a clean folder: what older copies call the original is from before some update
    if !t.join(RECORD).exists() && !a.active() && !a.broken {
        retire(t)?;
    }
    let ours = past(t).ours;
    let backup = new_backup(t, "")?;
    let mine = t.join("OptiScaler.ini");
    // also when an update of the game took the loader out
    let settings = if a.active() || a.installed.is_some() { std::fs::read_to_string(&mine).ok() } else { None };
    let before = a.installed.as_ref().map(|r| r.optiscaler.clone());
    let mut r = Record {
        created_at: chrono::Utc::now().to_rfc3339().into(),
        backup_dir: backup.display().to_string(),
        partial: true,
        optiscaler: Installed { source_version: tag_of(source), loader: a.loader.clone(), upscaler: c.upscaler.clone(), input_api: a.input.clone(), input_choice: c.input.clone(), include_agility_sdk: a.agility, frame_gen: c.frame_gen.clone(), fg_input: a.fg_input.clone() },
        ..Default::default()
    };
    let done = (|| -> Res<()> {
        // another copy of OptiScaler under another name would load twice
        for l in LOADERS.iter().chain(&["OptiScaler.dll"]) {
            let p = t.join(l);
            if !l.eq_ignore_ascii_case(&a.loader) && p.is_file() && is_opti(&p) {
                keep(&p, &backup, &mut r)?;
                fsx::wipe(&p)?;
            }
        }
        if !a.agility && t.join("D3D12_Optiscaler").is_dir() {
            keep(&t.join("D3D12_Optiscaler"), &backup, &mut r)?;
            fsx::wipe(&t.join("D3D12_Optiscaler"))?;
        }
        let mut put = |from: &Path, name: &str| -> Res<()> {
            let to = t.join(name);
            keep(&to, &backup, &mut r)?;
            let sha256 = if from.is_file() && !name.eq_ignore_ascii_case("OptiScaler.ini") { web::sha256_file(from)? } else { String::new() };
            r.copied.push(Added { path: to.display().to_string(), sha256 }); // before copying: a half-copied file must be rolled back too
            note(&backup, &r)?;
            if from.is_dir() { fsx::copy_tree(from, &to)? } else { fsx::place(from, &to)? }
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
        // the releases after 0.9 keep what is not loaded by the game in a folder of their own
        for (d, on) in [("Licenses", true), ("OptiScaler", true), ("D3D12_Optiscaler", a.agility)] {
            if on && source.join(d).is_dir() {
                put(&source.join(d), d)?;
            }
        }
        if let Some(x) = extra {
            put(x, "nvngx_dlss.dll")?;
        }
        let fresh = std::fs::read_to_string(&mine)?;
        // what the person changed with the Insert key comes along, but not what our last choice wrote
        let last = before.map(|o| ini_patch(&Choice { upscaler: o.upscaler, frame_gen: o.frame_gen, ..Default::default() }, &o.input_api, &o.fg_input, o.include_agility_sdk, gpu)).unwrap_or_default();
        let ours = |s: &str, k: &str, v: &str| last.iter().any(|l| l.0.eq_ignore_ascii_case(s) && l.1.eq_ignore_ascii_case(k) && (l.2 == v || aka(&l.2).contains(&v)));
        let own = settings.iter().flat_map(|s| values(s)).filter(|(s, k, v)| !v.eq_ignore_ascii_case("auto") && !ours(s, k, v)).filter_map(|(s, k, v)| Some((term(&fresh, &s, &k, &v)?, s, k)));
        let base = own.fold(fresh.clone(), |t, (v, s, k)| set_ini(&t, &s, &k, &v));
        let text = ini_patch(c, &a.input, &a.fg_input, a.agility, gpu).iter().filter_map(|(s, k, v)| Some((s, k, term(&fresh, s, k, v)?))).fold(base, |t, (s, k, v)| set_ini(&t, s, k, &v));
        fsx::step();
        settings::write_atomic(&mine, text.as_bytes())?;
        r.partial = false;
        note(&backup, &r)?;
        record(t, &r)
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
    // our own files of the last time need no copy: 60 MB for each update of each game. When in doubt it stays.
    // shortcut: folders are not compared, ask for their hashes when a release keeps big files in one
    let all = r.backed_up.len();
    r.backed_up.retain(|k| k.sha256.is_empty() || ours.get(&fsx::key(&k.path)).is_none_or(|o| !o.hashes.contains(&k.sha256)) || fsx::wipe(Path::new(&k.backup_path)).is_err());
    if r.backed_up.len() < all && note(&backup, &r).is_ok() {
        let _ = record(t, &r);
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
    fsx::step();
    fsx::wipe(p)
}
fn put_back(b: &Kept) -> Res<()> {
    let (from, to) = (Path::new(&b.backup_path), Path::new(&b.path));
    if from.is_dir() {
        remove(to)?;
        fsx::copy_tree(from, to)?;
    } else {
        // it never changed, or it is back already: a file in use is no problem then
        if to.is_file() && web::sha256_file(from)? == web::sha256_file(to)? {
            return Ok(());
        }
        fsx::place(from, to)?;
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
    /// Left by an install that is out. `there`: something of OptiScaler is in the folder, and may need the others.
    pub fn spare(&self, there: bool) -> bool {
        !self.manual && (!there || self.record.as_ref().is_some_and(|r| r.retired))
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
        let record = read_record(&e.path().join("manifest.json"), target).or_else(|| read_record(&e.path().join("manifest.failed.json"), target));
        Backup { id: e.file_name().to_string_lossy().into(), dir: e.path(), manual: record.as_ref().is_some_and(|r| r.is_manual), files: record.as_ref().map_or(0, |r| r.backed_up.len()), record }
    }).collect();
    v.sort_by_key(|b| std::cmp::Reverse(b.id.trim_start_matches("manual_").to_string()));
    v
}

/// The copy is there and both ends are inside this game: the record is plain data on disk.
fn usable(k: &Kept, target: &Path) -> bool {
    fsx::inside(Path::new(&k.path), target) && fsx::inside(Path::new(&k.backup_path), &target.join(BACKUPS)) && Path::new(&k.backup_path).exists()
}

/// The game's own files as they were before the first install, or as its last update left them.
/// Also what we put in the folder: path and hash.
fn originals(records: &[Record], target: &Path) -> (BTreeMap<String, Kept>, BTreeMap<String, Ours>) {
    let (mut orig, mut ours): (BTreeMap<String, Kept>, BTreeMap<String, Ours>) = Default::default();
    for r in records {
        for k in r.backed_up.iter().filter(|k| fsx::inside(Path::new(&k.path), target)) {
            let id = fsx::key(&k.path);
            // without a hash there is no telling a game update from our own file: the first copy counts
            let game = ours.get(&id).is_none_or(|a| !a.may_be(&k.sha256));
            if game && !(is_loader(Path::new(&k.path)) && is_opti(Path::new(&k.backup_path))) {
                orig.insert(id, k.clone());
            }
        }
        for c in r.copied.iter().filter(|c| Path::new(&c.path).parent().is_some_and(|d| fsx::key(d) == fsx::key(target))) {
            let o = ours.entry(fsx::key(&c.path)).or_default();
            o.path.clone_from(&c.path);
            o.hashes.push(c.sha256.clone());
        }
    }
    (orig, ours)
}

/// Puts the game's own files back and takes OptiScaler out. With the id of a manual copy, its files go on top.
/// Answers with the files of the game that were replaced and have no copy any more.
pub fn restore(target: &Path, id: Option<&str>) -> Res<Vec<String>> {
    let _one = BUSY.lock().unwrap_or_else(|e| e.into_inner());
    check_target(target)?;
    let all = backups(target);
    let manual = match id {
        Some(i) => all.iter().find(|b| b.id == i).ok_or_else(|| fail("Esta cópia de segurança não existe mais.", "This backup no longer exists."))?.record.as_ref().filter(|r| r.is_manual),
        None => None,
    };
    let mut records: Vec<Record> = all.iter().rev().filter_map(|b| b.live().cloned()).collect();
    if let Some(c) = read_record(&target.join(RECORD), target) {
        // the folder of copies may have been deleted by hand: the record still says what was the game's
        if !records.iter().any(|r| fsx::key(&r.backup_dir) == fsx::key(&c.backup_dir)) {
            records.push(c);
        }
    } else if manual.is_none() && !records.iter().any(|r| r.partial) && !LOADERS.iter().any(|l| is_opti(&target.join(l))) {
        return Err(fail("Não há nada do OptiScaler nesta pasta.", "There is nothing from OptiScaler in this folder."));
    }
    fsx::sweep(target);
    // decide everything first
    let (mut orig, ours) = originals(&records, target);
    // a file that is no longer the one we put there came with an update of the game: it is the original now
    let newer = |p: &Path| p.is_file() && ours.get(&fsx::key(p)).is_some_and(|a| web::sha256_file(p).is_ok_and(|h| !a.may_be(&h)));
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
    for p in out.iter().filter(|p| p.exists() && !stay.contains(&fsx::key(p))) {
        // a loader name installed by us may by now hold a file from another program
        if is_loader(p) && !is_opti(p) {
            continue;
        }
        if remove(p).is_err() {
            failed.push(p.display().to_string());
        }
    }
    failed.extend(back.iter().filter(|k| put_back(k).is_err()).map(|k| k.path.clone()));
    if !failed.is_empty() {
        // the record stays, so trying again still knows what was installed
        return Err(fail("Restauração parcial. Feche o jogo e tente de novo. Não foi possível alterar:", "Partial restore. Close the game and try again. Could not change:").with(failed.join(", ")));
    }
    retire(target)?;
    remove(&target.join(RECORD))?;
    Ok(gone.iter().filter_map(|k| Some(Path::new(&k.path).file_name()?.to_string_lossy().into_owned())).collect())
}

/// Files in a game's folder that OptiScaler could replace: what a copy by hand keeps.
pub fn loose(target: &Path) -> Vec<&'static str> {
    LOADERS.into_iter().chain(["OptiScaler.ini", "nvngx.dll", "nvapi64.dll"]).filter(|n| target.join(n).is_file()).collect()
}
/// Copy of the loader files as they are now.
pub fn snapshot(target: &Path) -> Res<usize> {
    let _one = BUSY.lock().unwrap_or_else(|e| e.into_inner());
    if !target.is_dir() {
        return Err(fail("Pasta do jogo inválida:", "Invalid game folder:").with(target.display()));
    }
    let names = loose(target);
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
    let p = past(target);
    let there = p.record.is_some() || p.broken() || loaders(target).iter().any(|l| l.1);
    if !b.manual && !b.spare(there) {
        return Err(fail("Esta cópia guarda os arquivos originais do jogo. Restaure o jogo antes de apagá-la.", "This backup holds the game's original files. Restore the game before deleting it."));
    }
    Ok(fsx::wipe(&b.dir)?)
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
        assert!(delete_backup(&game, &b[1].id).is_err() && !b.iter().any(|b| b.spare(true))); // hold the originals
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
        assert!(r.is_empty());
        assert_eq!(std::fs::read(game.join("extra.dll")).unwrap(), b"game");
        std::fs::remove_file(game.join("extra.dll")).unwrap();
        assert_eq!(listing(&game), before);
        assert!(!game.join("Licenses").exists() && restore(&game, None).is_err());
        // what the installs kept is no longer needed, and can go
        let b = backups(&game);
        assert!(b.len() == 3 && b.iter().all(|b| b.spare(true)) && delete_backup(&game, &b[0].id).is_ok() && backups(&game).len() == 2);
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
        // the game went to another folder with OptiScaler in it: its own files come back there too
        install(&a, &c3, Gpu::Nvidia, &src, None).unwrap();
        assert!(std::fs::read(game.join("libxess.dll")).unwrap() != b"newer still");
        let away = d.join("Moved");
        std::fs::rename(&game, &away).unwrap();
        assert!(restore(&away, None).unwrap().is_empty() && !is_opti(&away.join("version.dll")));
        assert_eq!(std::fs::read(away.join("libxess.dll")).unwrap(), b"newer still");
        std::fs::rename(&away, &game).unwrap();
        // the copies were deleted by hand: the game keeps a file to load, and the user is told
        let a = analyze(&exe, None, &c3, Gpu::Nvidia).unwrap();
        install(&a, &c3, Gpu::Nvidia, &src, None).unwrap();
        std::fs::remove_dir_all(game.join(BACKUPS)).unwrap();
        let r = restore(&game, None).unwrap();
        assert!(game.join("libxess.dll").exists() && r == ["libxess.dll"], "{r:?}");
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

    /// The PC goes off at every step of an install, of a second one with another release, and of the way back.
    #[test]
    fn cut_at_any_moment_the_game_gets_its_own_files_back() {
        let (d, src, game) = setup("opti-cut");
        std::fs::create_dir_all(game.join("Licenses")).unwrap();
        std::fs::write(game.join(r"Licenses\game.txt"), b"of the game").unwrap();
        let v2 = d.join("v2");
        fsx::copy_tree(&src, &v2).unwrap();
        std::fs::write(v2.join("libxess.dll"), b"newest xess").unwrap();
        std::fs::write(v2.join("version.txt"), "v2").unwrap();
        let (clean, exe) = (d.join("clean"), game.join("game.exe"));
        std::fs::rename(&game, &clean).unwrap();
        let before = listing(&clean);
        let c = Choice { loader: "dxgi.dll".into(), ..Default::default() };
        let go = |src: &Path| put(&exe, None, &c, Gpu::Nvidia, false, None, &|_| Ok(src.into())).map(|_| ()).map_err(|e| format!("{e:?}"));
        let same = |what: &str, n: usize| {
            assert_eq!(listing(&game), before, "{what} {n}");
            let l = std::fs::read_dir(game.join("Licenses")).unwrap().flatten().map(|e| e.file_name()).collect::<Vec<_>>();
            assert_eq!(l, ["game.txt"], "{what} {n}");
            std::fs::remove_dir_all(&game).unwrap();
        };
        let back = || if past(&game).record.is_some() || past(&game).broken() || loaders(&game).iter().any(|l| l.1) { restore(&game, None).unwrap(); };
        for (what, first, then) in [("install", None, Some(&src)), ("update", Some(&src), Some(&v2)), ("restore", Some(&src), None)] {
            for n in 0.. {
                fsx::copy_tree(&clean, &game).unwrap();
                first.iter().for_each(|s| go(s).unwrap());
                let cut = fsx::cut::at(n, || match then {
                    Some(s) => go(s).unwrap(),
                    None => _ = restore(&game, None).unwrap(),
                });
                if n % 2 == 0 {
                    back();
                    same(what, n);
                } else {
                    // or the person installs again first
                    go(&v2).unwrap();
                    restore(&game, None).unwrap();
                    same(&format!("{what}, again"), n);
                }
                if !cut {
                    assert!(n > 5);
                    break;
                }
            }
        }
        std::fs::remove_dir_all(d).unwrap();
    }
    /// A file of the game that another program has open, and read-only ones.
    #[test]
    fn a_file_in_use_changes_nothing_and_read_only_ones_come_back_so() {
        use std::os::windows::fs::OpenOptionsExt;
        let (d, src, game) = setup("opti-use");
        let ro = |f: &str| std::fs::metadata(game.join(f)).unwrap().permissions().readonly();
        let mut p = std::fs::metadata(game.join("libxess.dll")).unwrap().permissions();
        p.set_readonly(true);
        std::fs::set_permissions(game.join("libxess.dll"), p).unwrap();
        let before = listing(&game);
        let c = Choice { loader: "dxgi.dll".into(), ..Default::default() };
        let go = || put(&game.join("game.exe"), None, &c, Gpu::Nvidia, false, None, &|_| Ok(src.clone())).map(|_| ());
        // read, but not changed, while it is open
        let open = |f: &str| std::fs::OpenOptions::new().read(true).share_mode(1).open(game.join(f)).unwrap();
        for f in ["dxgi.dll", "libxess.dll"] {
            let hold = open(f);
            let e = go().unwrap_err();
            assert!(!e.detail.contains('['), "nothing is left to put back: {e:?}");
            drop(hold);
            assert!(listing(&game) == before && ro("libxess.dll") && past(&game).record.is_none() && !past(&game).broken());
        }
        go().unwrap();
        assert_eq!(std::fs::read(game.join("libxess.dll")).unwrap(), b"new xess");
        // the way back meets one in use: it says so, and the second time it ends
        let hold = open("libxess.dll");
        assert!(restore(&game, None).unwrap_err().detail.contains("libxess.dll"));
        drop(hold);
        assert!(restore(&game, None).unwrap().is_empty());
        assert!(listing(&game) == before && ro("libxess.dll") && !ro("dxgi.dll"));
        // the copies of a read-only file can be deleted too
        let ids: Vec<String> = backups(&game).into_iter().map(|b| b.id).collect();
        ids.iter().for_each(|i| delete_backup(&game, i).unwrap());
        assert!(backups(&game).is_empty());
        std::fs::remove_dir_all(d).unwrap();
    }

    /// The INI of a release, `new` for the ones after 0.9: other names for FSR and no switch for FSR 4.
    fn ini(new: bool) -> String {
        let of = |old: &str, now: &str| if new { now.to_string() } else { old.to_string() };
        let ups = [("Dx11", of("fsr22, fsr31, xess, xess_12, fsr31_12, dlss", "fsr22, fsr31, xess, xess_12, ffx_12, dlss")), ("Dx12", of("xess, fsr22, fsr31 (also for FSR4), dlss", "xess, fsr22, ffx, dlss")), ("Vulkan", of("fsr22, fsr31, xess, fsr31_12, dlss", "fsr22, ffx, xess, ffx_12, dlss"))];
        let ups: String = ups.iter().map(|(k, v)| format!("; one of\r\n; {v}. Default (auto) is xess\r\n{k}Upscaler=auto\r\n\r\n")).collect();
        let inputs = ["EnableDlssInputs", "EnableXeSSInputs", "EnableFsr2Inputs", "UseFsr2Inputs", "EnableFsr3Inputs", "UseFsr3Inputs", "EnableFfxInputs", "UseFfxInputs"].map(|k| format!("{k}=auto\r\n")).concat();
        format!("[Upscalers]\r\n{ups}[FrameGen]\r\nEnabled=auto\r\n; dlssg, fsrfg, upscaler\r\nFGInput=auto\r\n; nofg, fsrfg, xefg\r\nFGOutput=auto\r\n\r\n[FSR]\r\nUpscalerIndex=auto\r\nFsrAgilitySDKUpgrade=auto\r\n{}\r\n[Inputs]\r\n{inputs}\r\n[Spoofing]\r\nDxgi=auto\r\n\r\n[Menu]\r\nScale=auto\r\n", of("Fsr4Update=auto\r\n", ""))
    }
    #[test]
    fn both_generations_of_the_ini_are_understood() {
        assert_eq!((lacks(&ini(false)), lacks(&ini(true))), (None, None));
        let say = |new, k: &str, v: &str| term(&ini(new), "Upscalers", k, v);
        assert_eq!((say(false, "Dx12Upscaler", "fsr31").as_deref(), say(true, "Dx12Upscaler", "fsr31").as_deref()), (Some("fsr31"), Some("ffx")));
        assert_eq!((say(true, "Dx11Upscaler", "fsr31").as_deref(), say(true, "Dx11Upscaler", "fsr31_12").as_deref(), say(false, "Dx12Upscaler", "ffx").as_deref()), (Some("fsr31"), Some("ffx_12"), Some("fsr31")));
        assert_eq!((term(&ini(true), "FSR", "Fsr4Update", "true"), term(&ini(false), "FSR", "Fsr4Update", "true").as_deref()), (None, Some("true")));
        // one that says things in another way is not used
        assert_eq!(lacks(&ini(true).replace("Dxgi=", "Gpu=")).as_deref(), Some("[Spoofing] Dxgi"));
        assert!(lacks(&ini(true).replace("ffx,", "amd,")).is_some_and(|l| l.starts_with("Dx12Upscaler=") || l.starts_with("VulkanUpscaler=")));
    }

    #[test]
    fn a_newer_layout_goes_in_with_what_the_person_changed_and_comes_out() {
        let (d, src, game) = setup("opti-new");
        let exe = game.join("game.exe");
        std::fs::write(src.join("OptiScaler.ini"), ini(false)).unwrap();
        let before = listing(&game);
        let c = Choice { loader: "winmm.dll".into(), upscaler: "fsr4".into(), ..Default::default() };
        put(&exe, None, &c, Gpu::Rdna(4), false, None, &|_| Ok(src.clone())).unwrap();
        let mine = |k: (&str, &str)| get_ini(&std::fs::read_to_string(game.join("OptiScaler.ini")).unwrap(), k.0, k.1).unwrap();
        assert_eq!((mine(("Upscalers", "Dx12Upscaler")), mine(("FSR", "Fsr4Update"))), ("fsr31".into(), "true".into()));
        // with the Insert key: another size of the menu, and another upscaler for DX11
        let t = std::fs::read_to_string(game.join("OptiScaler.ini")).unwrap();
        std::fs::write(game.join("OptiScaler.ini"), set_ini(&set_ini(&t, "Menu", "Scale", "1.5"), "Inputs", "EnableXeSSInputs", "false")).unwrap();
        // the release after it: a folder of its own, and FSR 4 under another name
        let new = d.join("new");
        fsx::copy_tree(&src, &new).unwrap();
        std::fs::create_dir_all(new.join(r"OptiScaler\D3D12_Optiscaler")).unwrap();
        std::fs::write(new.join(r"OptiScaler\D3D12_Optiscaler\D3D12Core.dll"), b"sdk").unwrap();
        std::fs::write(new.join("OptiScaler.ini"), ini(true)).unwrap();
        std::fs::write(new.join("version.txt"), "v2").unwrap();
        let was = read(&exe, None).unwrap().installed.unwrap();
        put(&exe, None, &Choice::from(&was.optiscaler), Gpu::Rdna(4), false, None, &|_| Ok(new.clone())).unwrap();
        assert_eq!((mine(("Upscalers", "Dx12Upscaler")), mine(("Upscalers", "Dx11Upscaler"))), ("ffx".into(), "ffx_12".into()));
        assert_eq!((mine(("Menu", "Scale")), mine(("Inputs", "EnableXeSSInputs"))), ("1.5".into(), "auto".into())); // the last one is of the choice
        assert!(!std::fs::read_to_string(game.join("OptiScaler.ini")).unwrap().contains("Fsr4Update"));
        assert!(game.join(r"OptiScaler\D3D12_Optiscaler\D3D12Core.dll").is_file());
        // the second install kept the person's settings, and no copy of files that were ours
        let kept: Vec<String> = backups(&game)[0].record.iter().flat_map(|r| &r.backed_up).map(|k| name_of(Path::new(&k.path))).collect();
        assert_eq!(kept, ["optiscaler.ini", "licenses"]);
        restore(&game, None).unwrap();
        assert_eq!(listing(&game), before);
        assert!(!game.join("OptiScaler").exists());
        std::fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn a_game_with_anti_cheat_is_asked_about_first() {
        let (d, src, game) = setup("opti-ac");
        std::fs::create_dir(game.join("EasyAntiCheat")).unwrap();
        let before = listing(&game);
        let go = |force| put(&game.join("game.exe"), None, &Choice::default(), Gpu::Nvidia, force, None, &|_| Ok(src.clone()));
        assert_eq!(go(false).unwrap_err().detail, "EasyAntiCheat");
        assert_eq!(listing(&game), before);
        assert!(go(true).unwrap().found.dlss && is_opti(&game.join("winmm.dll")));
        std::fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn the_shelf_keeps_one_release_before() {
        let _one = upscale::alone(Default::default());
        let d = temp("shelf");
        let made = |tag: &str, text: &str| {
            let p = d.join("work").join(tag);
            std::fs::create_dir_all(&p).unwrap();
            std::fs::write(p.join("OptiScaler.dll"), tag).unwrap();
            std::fs::write(p.join("OptiScaler.ini"), text).unwrap();
            p
        };
        let there = || ["Official", "Previous"].map(|n| tag_of(&d.join(n)));
        let both = |a: &str, b: Option<&str>| [Some(a.to_string()), b.map(String::from)];
        shelve(&d, &made("v1", &ini(false)), "v1").unwrap();
        assert_eq!(there(), both("v1", None));
        shelve(&d, &made("v2", &ini(true)), "v2").unwrap();
        assert_eq!(there(), both("v2", Some("v1")));
        shelve(&d, &made("v2", &ini(true)), "v2").unwrap(); // the same again
        assert_eq!(there(), both("v2", Some("v1")));
        // one that DarkHub does not understand stays out, and is not offered again
        assert!(shelve(&d, &made("v3", "[Upscalers]\r\nDx12=auto\r\n"), "v3").is_err());
        assert_eq!((there(), upscale::load().known.beyond.as_str()), (both("v2", Some("v1")), "v3"));
        shelve(&d, &made("v4", &ini(true)), "v4").unwrap();
        assert_eq!(there(), both("v4", Some("v2")));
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
        println!("release {:?}", download(&AtomicBool::new(false), |_, _| {}).map_err(|e| format!("{e:?}")).unwrap());
        for c in [Choice { loader: "dxgi.dll".into(), agility: true, ..Default::default() }, Choice { frame_gen: "fsrfg".into(), ..Default::default() }] {
            let (did, a) = apply(&exe, None, &c, Gpu::Nvidia, false, false).map_err(|e| format!("{e:?}")).unwrap();
            let a2 = analyze(&exe, None, &c, Gpu::Nvidia).unwrap();
            println!("{did} {} files={} notes={:?}", a.loader, listing(&game).len(), a2.notes);
            assert!(did && a2.active() && same(&a2, &c, packs()[0].as_deref()) && !apply(&exe, None, &c, Gpu::Nvidia, true, false).unwrap().0);
        }
        // the game opens with it: Windows accepts the loader
        let mut p = std::process::Command::new(&exe).arg("4").current_dir(&game).spawn().unwrap();
        println!("game with OptiScaler ended: {:?}", p.wait().unwrap());
        // the same with the Visual C++ runtime beside it
        let vc = ["msvcp140.dll", "vcruntime140.dll", "vcruntime140_1.dll"];
        vc.iter().for_each(|d| _ = std::fs::copy(dh_core::sys::bundled("libreoffice/program").unwrap().join(d), game.join(d)).unwrap());
        // without a graphics card OptiScaler itself does not go on, but it must be loaded
        let mut p = std::process::Command::new(&exe).arg("90").current_dir(&game).spawn().unwrap();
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
        assert!(restore(&game, None).map_err(|e| format!("{e:?}")).unwrap().is_empty());
        assert_eq!(listing(&game), before);
        let left: Vec<_> = std::fs::read_dir(&game).unwrap().flatten().filter(|e| e.path().is_dir()).map(|e| e.file_name()).collect();
        println!("folders left {left:?}");
        std::fs::remove_dir_all(game).unwrap();
    }
}
