//! Files on the server and on this PC: listing, transfers, changes, text editing and root mode.
use super::conn::{Link, text};
use super::vault::{new_id, quote};
use crate::{Say, lock, say};
use russh_sftp::client::{SftpSession, error::Error};
use russh_sftp::protocol::{FileAttributes, OpenFlags, StatusCode};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};
use std::sync::{Arc, Mutex};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

/// A list longer than this was cut, and the screen says so.
pub const MAX_LIST: usize = 20_000;
const MAX_TREE: usize = 100_000;
const MAX_DELETE: usize = 10_000;
pub const MAX_TEXT: u64 = 10 << 20;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Entry {
    pub name: String,
    /// A folder, or a link that leads to one.
    pub dir: bool,
    pub link: bool,
    pub size: u64,
    pub mtime: i64,
    pub mode: Option<u32>,
    pub owner: String,
}

/// A failure of the server, in words.
fn fail(e: Error) -> Say {
    match &e {
        Error::Status(s) if s.status_code == StatusCode::PermissionDenied => say!("Sem permissão para isto com este usuário.", "This user has no permission for this."),
        Error::Status(s) if s.status_code == StatusCode::NoSuchFile => say!("O item não existe mais no servidor.", "The item no longer exists on the server."),
        // what the OpenSSH of Windows answers when the folder is protected
        Error::Status(s) if s.status_code == StatusCode::BadMessage => say!("O servidor recusou este pedido. Em servidores Windows, quase sempre é falta de permissão deste usuário.", "The server refused this request. On Windows servers it is almost always this user lacking permission."),
        _ => text(e),
    }
}
/// Why a file was not replaced. `Barred`: this user may not swap it, but may be able to write in it.
#[derive(Debug)]
enum Swap {
    Barred(Say),
    Other(Say),
}
impl<T: Into<Say>> From<T> for Swap {
    fn from(e: T) -> Self {
        Self::Other(e.into())
    }
}
impl Swap {
    fn say(self) -> Say {
        let (Self::Barred(e) | Self::Other(e)) = self;
        e
    }
}
fn barred(e: Error) -> Swap {
    let no = matches!(&e, Error::Status(s) if matches!(s.status_code, StatusCode::PermissionDenied | StatusCode::BadMessage));
    if no { Swap::Barred(fail(e)) } else { Swap::Other(fail(e)) }
}
fn missing(e: &Error) -> bool {
    matches!(e, Error::Status(s) if s.status_code == StatusCode::NoSuchFile)
}

pub fn join(dir: &str, name: &str) -> String {
    format!("{}/{name}", dir.trim_end_matches('/'))
}
pub fn parent(p: &str) -> String {
    match p.trim_end_matches('/').rsplit_once('/') {
        Some(("", _)) | None => "/".into(),
        Some((d, _)) => d.into(),
    }
}
pub fn base(p: &str) -> &str {
    p.trim_end_matches('/').rsplit('/').next().unwrap_or_default()
}
/// A name typed by the person or sent by the server, safe to put after a remote folder.
fn remote_name(n: &str) -> Result<&str, Say> {
    if n.is_empty() || n == "." || n == ".." || n.contains(['/', '\0']) || n.len() > 255 { Err(say!("Nome inválido.", "Invalid name.")) } else { Ok(n) }
}
/// A name that Windows accepts and that stays inside the folder.
pub fn local_name(n: &str) -> bool {
    let stem = n.split('.').next().unwrap_or_default().trim_end().to_ascii_uppercase();
    let reserved = ["CON", "PRN", "AUX", "NUL", "CONIN$", "CONOUT$"].contains(&stem.as_str()) || (stem.starts_with("COM") || stem.starts_with("LPT")) && stem.chars().count() == 4 && stem.ends_with(|c: char| c.is_ascii_digit() || "¹²³".contains(c));
    !n.is_empty() && !n.ends_with(['.', ' ']) && !n.contains(['/', '\\', ':', '*', '?', '"', '<', '>', '|']) && !n.contains(|c: char| c.is_control()) && !reserved && n.encode_utf16().count() < 255
}

/// Folders of Windows, of programs and of DarkHub, and where `p` really is. In small letters, with the links resolved.
fn places(p: &Path) -> Result<(Vec<String>, String), Say> {
    let e = |k: &str| std::env::var_os(k);
    let mut roots: Vec<PathBuf> = ["SystemRoot", "ProgramFiles", "ProgramFiles(x86)", "ProgramW6432"].iter().filter_map(|k| e(k)).map(PathBuf::from).collect();
    roots.extend(e("ProgramData").map(|d| PathBuf::from(d).join("Microsoft")));
    roots.extend([dh_core::settings::data_dir(), dh_core::settings::electron_dir()]);
    roots.extend(std::env::current_exe().ok().and_then(|x| Some(x.parent()?.to_path_buf())));
    let mut real = p;
    let real = loop {
        match (real.canonicalize(), real.parent()) {
            (Ok(r), _) => break r,
            (_, Some(d)) => real = d,
            _ => return Err(say!("O caminho {} não existe.", "The path {} does not exist.", p.display())),
        }
    };
    let low = |p: &Path| p.to_string_lossy().trim_start_matches(r"\\?\").to_lowercase();
    Ok((roots.iter().map(|r| low(&r.canonicalize().unwrap_or(r.clone()))).collect(), low(&real)))
}
fn inside(p: &str, dir: &str) -> bool {
    p.strip_prefix(dir).is_some_and(|x| x.is_empty() || x.starts_with('\\'))
}
/// Refuses to change folders of Windows, of programs and of DarkHub.
pub fn writable(p: &Path) -> Result<(), Say> {
    let (roots, real) = places(p)?;
    if roots.iter().any(|r| inside(&real, r)) { Err(say!("Pastas do Windows, de programas e do DarkHub não podem ser alteradas por aqui.", "Folders of Windows, of programs and of DarkHub cannot be changed here.")) } else { Ok(()) }
}

pub fn local_list(dir: &Path) -> Result<Vec<Entry>, Say> {
    if dir.as_os_str().is_empty() {
        // the drives
        return Ok(('A'..='Z').map(|c| format!("{c}:\\")).filter(|d| Path::new(d).is_dir()).map(|name| Entry { name, dir: true, ..Default::default() }).collect());
    }
    let read = std::fs::read_dir(dir).map_err(|e| say!("{}: {}", "{}: {}", dir.display(), e))?;
    let l = read.take(MAX_LIST + 1).filter_map(|e| e.ok()).map(|e| {
        let link = e.file_type().is_ok_and(|t| t.is_symlink());
        let m = std::fs::metadata(e.path()).or_else(|_| e.metadata());
        Entry {
            name: e.file_name().to_string_lossy().into(),
            dir: m.as_ref().is_ok_and(|m| m.is_dir()),
            link,
            size: m.as_ref().map_or(0, |m| m.len()),
            mtime: m.ok().and_then(|m| m.modified().ok()).and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map_or(0, |d| d.as_secs() as i64),
            ..Default::default()
        }
    });
    Ok(l.collect())
}

/// May it leave its place, deleted or with another name? Only answers.
pub fn deletable(p: &Path) -> Result<(), Say> {
    if p.parent().is_none() {
        return Err(say!("Uma unidade inteira não pode ser apagada.", "A whole drive cannot be deleted."));
    }
    let (roots, real) = places(p)?;
    // what is above one of them takes it along: C:\Users, C:\ProgramData, AppData
    if let Some(r) = roots.iter().find(|r| inside(r, &real) && **r != real) {
        return Err(say!("Esta pasta não pode ser apagada nem renomeada por aqui: dentro dela está {}.", "This folder cannot be deleted or renamed here: {} is inside it.", r));
    }
    writable(p)
}

/// To the Recycle Bin. An item that would be erased for good instead is refused by Windows' own question.
pub fn local_delete(items: &[PathBuf]) -> Result<(), Say> {
    use windows::Win32::UI::Shell::*;
    items.iter().try_for_each(|p| deletable(p))?;
    let list: Vec<u16> = items.iter().flat_map(|p| std::os::windows::ffi::OsStrExt::encode_wide(p.as_os_str()).chain([0])).chain([0]).collect();
    let flags = (FOF_ALLOWUNDO | FOF_NOCONFIRMATION | FOF_WANTNUKEWARNING | FOF_NOERRORUI | FOF_SILENT).0 as u16;
    let mut op = SHFILEOPSTRUCTW { wFunc: FO_DELETE, pFrom: windows::core::PCWSTR(list.as_ptr()), fFlags: flags, ..Default::default() };
    let r = unsafe { SHFileOperationW(&mut op) };
    if r != 0 || op.fAnyOperationsAborted.as_bool() { Err(say!("O Windows não moveu tudo para a Lixeira (código {}).", "Windows did not move everything to the Recycle Bin (code {}).", r)) } else { Ok(()) }
}

pub struct Remote {
    pub s: SftpSession,
    pub link: Arc<Link>,
    pub root: bool,
    sudo: Option<String>,
    pub home: String,
}

#[derive(Debug)]
pub enum RootError {
    /// sudo asks for a password; true when one was given and refused.
    Password(bool),
    Other(Say),
}
impl<T: Into<Say>> From<T> for RootError {
    fn from(e: T) -> Self {
        Self::Other(e.into())
    }
}

const FIND_SERVER: &str = "for p in /usr/lib/openssh/sftp-server /usr/libexec/openssh/sftp-server /usr/lib/ssh/sftp-server /usr/libexec/sftp-server /usr/lib/sftp-server /usr/local/libexec/sftp-server /usr/sbin/sftp-server; do [ -x \"$p\" ] && { echo \"$p\"; exit 0; }; done; command -v sftp-server || exit 1";

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Policy {
    Fail,
    Overwrite,
    Skip,
}

#[derive(Clone, Debug, PartialEq)]
pub enum TStatus {
    Waiting,
    Running,
    Done,
    Cancelled,
    Failed(Say),
}

/// One item in the transfer queue.
pub struct Transfer {
    pub up: bool,
    pub local: PathBuf,
    pub remote: String,
    pub policy: Policy,
    pub total: AtomicU64,
    pub done: AtomicU64,
    pub cancel: AtomicBool,
    pub status: Mutex<TStatus>,
    /// Kept what was there / names that Windows cannot have.
    pub skipped: Mutex<(usize, Vec<String>)>,
    /// Files of a folder that did not go, and why. The others go on.
    bad: Mutex<Vec<(String, Say)>>,
    /// How fast, measured by the screen.
    pub speed: Mutex<Option<(std::time::Instant, u64, f64)>>,
}
impl Transfer {
    pub fn new(up: bool, local: PathBuf, remote: String, policy: Policy) -> Arc<Self> {
        Arc::new(Self { up, local, remote, policy, total: 0.into(), done: 0.into(), cancel: false.into(), status: Mutex::new(TStatus::Waiting), skipped: Default::default(), bad: Default::default(), speed: Default::default() })
    }
    pub fn name(&self) -> String {
        base(&self.remote).into()
    }
    fn go_on(&self) -> Result<(), Say> {
        if self.cancel.load(Relaxed) { Err(cancelled()) } else { Ok(()) }
    }
    /// Notes what failed with one item of a folder, so the others go on. An error here ends the whole transfer.
    fn one(&self, link: &Link, name: &str, r: Result<(), Say>) -> Result<(), Say> {
        match r {
            Err(e) if self.cancel.load(Relaxed) || link.closed() => Err(e),
            Err(e) => {
                lock(&self.bad).push((name.into(), e));
                Ok(())
            }
            ok => ok,
        }
    }
    /// A folder with files missing is not a finished one.
    fn all(&self) -> Result<(), Say> {
        let bad = lock(&self.bad);
        if bad.is_empty() {
            return Ok(());
        }
        let list = |f: fn(&Say) -> &str| bad.iter().take(5).map(|(n, e)| format!("{n} ({})", f(e))).collect::<Vec<_>>().join("; ") + if bad.len() > 5 { "; ..." } else { "" };
        Err(Say::new(format!("{} itens não foram copiados: {}", bad.len(), list(|e| &e.pt)), format!("{} items were not copied: {}", bad.len(), list(|e| &e.en))))
    }
    pub fn finished(&self) -> bool {
        !matches!(*lock(&self.status), TStatus::Waiting | TStatus::Running)
    }
}
fn cancelled() -> Say {
    say!("Cancelado.", "Cancelled.")
}

/// What a text file was like, to write it back the same way.
#[derive(Clone, Debug, PartialEq)]
pub struct Text {
    pub path: String,
    pub text: String,
    pub crlf: bool,
    pub bom: bool,
    pub latin1: bool,
    pub binary: bool,
    pub size: u64,
    pub mtime: u32,
}
#[derive(Debug, PartialEq)]
pub enum Saved {
    Ok(Text),
    Changed,
    Deleted,
}

impl Text {
    fn decode(path: &str, b: Vec<u8>, a: &FileAttributes) -> Self {
        let bom = b.starts_with(b"\xef\xbb\xbf");
        let binary = b.iter().take(8192).any(|b| *b == 0);
        let body = if bom { &b[3..] } else { &b[..] };
        let (text, latin1) = match std::str::from_utf8(body) {
            Ok(t) => (t.to_string(), false),
            Err(_) => (body.iter().map(|b| *b as char).collect(), true),
        };
        let crlf = text.contains("\r\n");
        // the editor works with \n; a file with both kinds becomes the kind it already has somewhere
        Self { path: path.into(), text: text.replace("\r\n", "\n"), crlf, bom, latin1, binary, size: a.size.unwrap_or(0), mtime: a.mtime.unwrap_or(0) }
    }
    fn encode(&self) -> Result<Vec<u8>, Say> {
        let t = if self.crlf { self.text.replace('\n', "\r\n") } else { self.text.clone() };
        let mut b = if self.latin1 {
            t.chars().map(|c| u8::try_from(u32::from(c))).collect::<Result<Vec<_>, _>>().map_err(|_| say!("O arquivo está em Latin-1 e o texto tem caracteres que não cabem nessa codificação.", "The file is in Latin-1 and the text has characters that do not fit that encoding."))?
        } else {
            t.into_bytes()
        };
        if self.bom {
            b.splice(0..0, *b"\xef\xbb\xbf");
        }
        Ok(b)
    }
}

impl Remote {
    pub async fn open(link: Arc<Link>) -> Result<Self, Say> {
        let c = link.h.channel_open_session().await.map_err(text)?;
        c.request_subsystem(true, "sftp").await.map_err(text)?;
        let s = SftpSession::new(c.into_stream()).await.map_err(|e| say!("O servidor não abriu o SFTP: {}", "The server did not open SFTP: {}", e))?;
        Self::ready(s, link, false, None).await
    }
    async fn ready(s: SftpSession, link: Arc<Link>, root: bool, sudo: Option<String>) -> Result<Self, Say> {
        s.set_timeout(30);
        let home = s.canonicalize(".").await.map_err(fail)?;
        Ok(Self { s, link, root, sudo, home })
    }
    /// The server's own sftp-server, started with sudo, as WinSCP does.
    pub async fn open_root(link: Arc<Link>, password: Option<String>) -> Result<Self, RootError> {
        let (code, out, _) = link.exec(FIND_SERVER, b"").await?;
        let server = String::from_utf8_lossy(&out).trim().to_string();
        if code != 0 || !server.starts_with('/') {
            return Err(say!("O programa sftp-server não foi encontrado neste servidor.", "The sftp-server program was not found on this server.").into());
        }
        let blocked = |e: &str| -> Option<RootError> {
            let e = e.to_lowercase();
            if e.contains("sudoers") || e.contains("may not run sudo") {
                Some(say!("Este usuário não tem permissão de usar sudo neste servidor.", "This user may not use sudo on this server.").into())
            } else if e.contains("must have a tty") {
                Some(say!("O sudo deste servidor exige um terminal (opção requiretty). Desative-a no sudoers para usar o modo root.", "This server's sudo needs a terminal (requiretty option). Turn it off in sudoers to use root mode.").into())
            } else {
                None
            }
        };
        let (code, _, err) = link.exec("sudo -n true", b"").await?;
        let (cmd, sudo) = if code == 0 {
            (format!("sudo -n -- {}", quote(&server)), None)
        } else {
            if let Some(e) = blocked(&err) {
                return Err(e);
            }
            let given = password.is_some();
            let Some(p) = password.or(link.password.clone()) else { return Err(RootError::Password(false)) };
            let (code, _, err) = link.exec("sudo -S -k -p '' true", format!("{p}\n").as_bytes()).await?;
            if code != 0 {
                return Err(blocked(&err).unwrap_or(RootError::Password(given)));
            }
            (format!("sudo -S -k -p '' -- {}", quote(&server)), Some(p))
        };
        let c = link.h.channel_open_session().await.map_err(text)?;
        c.exec(true, cmd).await.map_err(text)?;
        if let Some(p) = &sudo {
            c.data_bytes(format!("{p}\n").into_bytes()).await.map_err(text)?;
        }
        let s = SftpSession::new(c.into_stream()).await.map_err(|e| say!("O sftp-server não respondeu pelo sudo: {}", "sftp-server did not answer through sudo: {}", e))?;
        Ok(Self::ready(s, link, true, sudo).await?)
    }

    pub async fn list(&self, dir: &str) -> Result<Vec<Entry>, Say> {
        let mut v = vec![];
        for e in self.s.read_dir(dir).await.map_err(fail)?.take(MAX_LIST + 1) {
            let (m, name) = (e.metadata(), e.file_name());
            let link = e.file_type().is_symlink();
            let to = if link { self.s.metadata(join(dir, &name)).await.ok() } else { None };
            let who = |n: &Option<String>, id: Option<u32>| n.clone().or(id.map(|i| i.to_string())).unwrap_or_default();
            v.push(Entry {
                dir: e.file_type().is_dir() || to.as_ref().is_some_and(|t| t.is_dir()),
                link,
                size: to.as_ref().unwrap_or(&m).size.unwrap_or(0),
                mtime: m.mtime.unwrap_or(0).into(),
                mode: m.permissions,
                owner: format!("{}:{}", who(&m.user, m.uid), who(&m.group, m.gid)),
                name,
            });
        }
        Ok(v)
    }
    pub async fn exists(&self, p: &str) -> Result<bool, Say> {
        match self.s.symlink_metadata(p).await {
            Ok(_) => Ok(true),
            Err(e) if missing(&e) => Ok(false),
            Err(e) => Err(fail(e)),
        }
    }
    async fn free(&self, p: &str) -> Result<(), Say> {
        remote_name(base(p))?;
        if self.exists(p).await? { Err(say!("Já existe um item com esse nome.", "An item with that name already exists.")) } else { Ok(()) }
    }
    pub async fn mkdir(&self, p: &str) -> Result<(), Say> {
        self.free(p).await?;
        self.s.create_dir(p).await.map_err(fail)
    }
    pub async fn touch(&self, p: &str) -> Result<(), Say> {
        self.free(p).await?;
        let f = self.s.open_with_flags(p, OpenFlags::CREATE | OpenFlags::EXCLUDE | OpenFlags::WRITE).await.map_err(fail)?;
        f.close().await.map_err(text)
    }
    pub async fn rename(&self, a: &str, b: &str) -> Result<(), Say> {
        self.free(b).await?;
        self.s.rename(a, b).await.map_err(fail)
    }
    pub async fn symlink(&self, link: &str, target: &str) -> Result<(), Say> {
        self.free(link).await?;
        // OpenSSH swapped the two arguments of the standard, and every server followed
        self.s.symlink(target, link).await.map_err(fail)
    }
    pub async fn chmod(&self, p: &str, octal: &str) -> Result<(), Say> {
        let bad = || say!("Use 3 ou 4 números de 0 a 7, como 644.", "Use 3 or 4 digits from 0 to 7, like 644.");
        if !(3..=4).contains(&octal.len()) {
            return Err(bad());
        }
        let m = u32::from_str_radix(octal, 8).map_err(|_| bad())?;
        self.s.set_metadata(p, FileAttributes { permissions: Some(m), ..FileAttributes::empty() }).await.map_err(fail)
    }
    /// Copies on the server itself.
    pub async fn copy(&self, a: &str, b: &str) -> Result<(), Say> {
        self.free(b).await?;
        let cp = format!("cp -a -- {} {}", quote(a), quote(b));
        let (code, _, err) = match (&self.sudo, self.root) {
            (Some(p), _) => self.link.exec(&format!("sudo -S -k -p '' -- {cp}"), format!("{p}\n").as_bytes()).await?,
            (None, true) => self.link.exec(&format!("sudo -n -- {cp}"), b"").await?,
            _ => self.link.exec(&cp, b"").await?,
        };
        if code == 0 { Ok(()) } else { Err(say!("A cópia no servidor falhou: {}", "The copy on the server failed: {}", err)) }
    }

    /// Everything under a folder, folders before their contents. Links are listed, never followed.
    async fn walk(&self, root: &str, max: usize, go_on: impl Fn() -> Result<(), Say>) -> Result<Vec<(String, bool, bool, FileAttributes)>, Say> {
        let (mut out, mut todo) = (vec![], vec![String::new()]);
        while let Some(rel) = todo.pop() {
            go_on()?;
            for e in self.s.read_dir(join(root, &rel).trim_end_matches('/').to_string() + "/").await.map_err(fail)? {
                let name = e.file_name();
                remote_name(&name)?;
                let r = if rel.is_empty() { name } else { join(&rel, &name) };
                let t = e.file_type();
                if t.is_dir() {
                    todo.push(r.clone());
                }
                out.push((r, t.is_dir(), t.is_symlink(), e.metadata()));
                if out.len() > max {
                    return Err(say!("A pasta tem mais de {} itens.", "The folder has more than {} items.", max));
                }
            }
        }
        Ok(out)
    }
    /// Files and bytes inside a folder.
    pub async fn measure(&self, p: &str) -> Result<(usize, u64), Say> {
        let l = self.walk(p, MAX_TREE, || Ok(())).await?;
        Ok((l.iter().filter(|e| !e.1).count(), l.iter().filter(|e| !e.1).map(|e| e.3.size.unwrap_or(0)).sum()))
    }
    pub async fn delete(&self, p: &str) -> Result<(), Say> {
        remote_name(base(p)).map_err(|_| say!("A raiz do servidor não pode ser apagada.", "The server's root cannot be deleted."))?;
        if !self.s.symlink_metadata(p).await.map_err(fail)?.is_dir() {
            return self.s.remove_file(p).await.map_err(fail);
        }
        // counted before the first file is touched
        let l = self.walk(p, MAX_DELETE, || Ok(())).await?;
        for (r, ..) in l.iter().filter(|e| !e.1) {
            self.s.remove_file(join(p, r)).await.map_err(fail)?;
        }
        for (r, ..) in l.iter().filter(|e| e.1).rev() {
            self.s.remove_dir(join(p, r)).await.map_err(fail)?;
        }
        self.s.remove_dir(p).await.map_err(fail)
    }

    // Transfers

    pub async fn run(&self, t: &Transfer) {
        *lock(&t.status) = TStatus::Running;
        let r = if t.up { self.upload(t).await } else { self.download(t).await };
        *lock(&t.status) = match r {
            Ok(()) => TStatus::Done,
            Err(_) if t.cancel.load(Relaxed) => TStatus::Cancelled,
            Err(e) => TStatus::Failed(e),
        };
    }

    async fn download(&self, t: &Transfer) -> Result<(), Say> {
        writable(&t.local)?;
        let m = self.s.metadata(t.remote.as_str()).await.map_err(fail)?;
        if !m.is_dir() {
            t.total.store(m.size.unwrap_or(0), Relaxed);
            return self.get(t, &t.remote, &t.local, &m).await;
        }
        let l = self.walk(&t.remote, MAX_TREE, || t.go_on()).await?;
        t.total.store(l.iter().filter(|e| !e.1).map(|e| e.3.size.unwrap_or(0)).sum(), Relaxed);
        std::fs::create_dir_all(&t.local)?;
        let mut seen = std::collections::HashSet::new();
        for (rel, dir, link, m) in l {
            t.go_on()?;
            // names come from the server: one that is not a plain name could write outside the folder
            if !rel.split('/').all(local_name) {
                lock(&t.skipped).1.push(rel);
                continue;
            }
            let to = t.local.join(rel.replace('/', "\\"));
            if dir {
                t.one(&self.link, &rel, std::fs::create_dir_all(to).map_err(Say::from))?;
            } else if !seen.insert(rel.to_lowercase()) {
                // for Windows it is the same file: the second would replace the first
                t.one(&self.link, &rel, Err(say!("outro arquivo tem o mesmo nome, só muda maiúscula e minúscula", "another file has the same name, only the case differs")))?;
            } else {
                let from = join(&t.remote, &rel);
                if link && self.s.metadata(from.as_str()).await.is_ok_and(|m| m.is_dir()) {
                    lock(&t.skipped).0 += 1; // a link to a folder may lead back here
                    continue;
                }
                t.one(&self.link, &rel, self.get(t, &from, &to, &m).await)?;
            }
        }
        t.all()
    }
    async fn get(&self, t: &Transfer, from: &str, to: &Path, m: &FileAttributes) -> Result<(), Say> {
        if to.symlink_metadata().is_ok() {
            match t.policy {
                Policy::Skip => {
                    lock(&t.skipped).0 += 1;
                    t.done.fetch_add(m.size.unwrap_or(0), Relaxed);
                    return Ok(());
                }
                Policy::Fail => return Err(say!("Já existe um item com esse nome.", "An item with that name already exists.")),
                Policy::Overwrite if to.is_dir() => return Err(say!("{} é uma pasta neste PC.", "{} is a folder on this PC.", to.display())),
                Policy::Overwrite => {}
            }
        }
        // a name of its own: "x.part" may be a file of the person
        let name = to.file_name().unwrap_or_default().to_string_lossy();
        let part = to.with_file_name(format!("{}.{}.part", name.chars().take(100).collect::<String>(), &new_id()[..8]));
        let go = async {
            let mut f = self.s.open(from).await.map_err(fail)?;
            let mut o = std::fs::File::create_new(&part)?;
            let mut b = vec![0; 1 << 17];
            loop {
                t.go_on()?;
                let n = f.read(&mut b).await.map_err(text)?;
                if n == 0 {
                    break;
                }
                std::io::Write::write_all(&mut o, &b[..n])?;
                t.done.fetch_add(n as u64, Relaxed);
            }
            if let Some(d) = m.mtime {
                let _ = o.set_modified(std::time::UNIX_EPOCH + std::time::Duration::from_secs(d.into())); // only the date shown
            }
            o.sync_all()?;
            drop(o);
            std::fs::rename(&part, to)?;
            Ok(())
        };
        let r: Result<(), Say> = go.await;
        if r.is_err() {
            let _ = std::fs::remove_file(&part);
        }
        r
    }

    async fn upload(&self, t: &Transfer) -> Result<(), Say> {
        remote_name(base(&t.remote))?;
        if !std::fs::metadata(&t.local)?.is_dir() {
            t.total.store(std::fs::metadata(&t.local)?.len(), Relaxed);
            return self.put(t, &t.local, &t.remote).await;
        }
        let (mut list, mut todo, mut total) = (vec![], vec![PathBuf::new()], 0);
        while let Some(rel) = todo.pop() {
            t.go_on()?;
            for e in std::fs::read_dir(t.local.join(&rel))? {
                let e = e?;
                let (ty, r) = (e.file_type()?, rel.join(e.file_name()));
                if ty.is_symlink() {
                    lock(&t.skipped).0 += 1;
                    continue;
                }
                if ty.is_dir() {
                    todo.push(r.clone());
                } else {
                    total += e.metadata()?.len();
                }
                list.push((r, ty.is_dir()));
                if list.len() > MAX_TREE {
                    return Err(say!("A pasta tem mais de {} itens.", "The folder has more than {} items.", MAX_TREE));
                }
            }
        }
        t.total.store(total, Relaxed);
        let mkdir = async |p: &str| match self.s.create_dir(p).await {
            Err(e) if !self.s.metadata(p).await.is_ok_and(|m| m.is_dir()) => Err(fail(e)),
            _ => Ok(()),
        };
        mkdir(&t.remote).await?;
        for (rel, dir) in list {
            t.go_on()?;
            let Some(r) = rel.to_str() else {
                lock(&t.skipped).1.push(rel.to_string_lossy().into());
                continue;
            };
            let to = join(&t.remote, &r.replace('\\', "/"));
            let done = if dir { mkdir(&to).await } else { self.put(t, &t.local.join(&rel), &to).await };
            t.one(&self.link, r, done)?;
        }
        t.all()
    }
    async fn put(&self, t: &Transfer, from: &Path, to: &str) -> Result<(), Say> {
        let old = match self.s.metadata(to).await {
            Ok(m) => Some(m),
            Err(e) if missing(&e) => None,
            Err(e) => return Err(fail(e)),
        };
        match (&old, t.policy) {
            (None, _) => {}
            (Some(_), Policy::Skip) => {
                lock(&t.skipped).0 += 1;
                t.done.fetch_add(from.metadata()?.len(), Relaxed);
                return Ok(());
            }
            (Some(_), Policy::Fail) => return Err(say!("Já existe um item com esse nome.", "An item with that name already exists.")),
            (Some(m), _) if m.is_dir() => return Err(say!("{} é uma pasta no servidor.", "{} is a folder on the server.", to)),
            _ => {}
        }
        let mut f = std::fs::File::open(from)?;
        let mut read = |b: &mut [u8]| -> Result<usize, Say> {
            t.go_on()?;
            let n = std::io::Read::read(&mut f, b)?;
            t.done.fetch_add(n as u64, Relaxed);
            Ok(n)
        };
        self.replace(to, old.as_ref(), &mut read).await.map_err(Swap::say)
    }

    /// Writes beside the file and swaps, so a dropped connection never leaves half a file in place.
    async fn replace(&self, to: &str, old: Option<&FileAttributes>, read: &mut impl FnMut(&mut [u8]) -> Result<usize, Say>) -> Result<(), Swap> {
        // a link keeps pointing to the file, whose contents change
        let real = if old.is_some() { self.s.canonicalize(to).await.map_err(fail)? } else { to.into() };
        let part = join(&parent(&real), &format!(".{}.{}.part", base(&real).chars().take(200).collect::<String>(), &new_id()[..6]));
        let mut f = self.s.open_with_flags(part.as_str(), OpenFlags::CREATE | OpenFlags::EXCLUDE | OpenFlags::WRITE).await.map_err(barred)?;
        let mut gone = false;
        let go = async {
            let mut b = vec![0; 1 << 17];
            loop {
                let n = read(&mut b)?;
                if n == 0 {
                    break;
                }
                f.write_all(&b[..n]).await.map_err(text)?;
            }
            f.close().await.map_err(text)?;
            if let Some(o) = old {
                let m = FileAttributes { permissions: o.permissions.map(|p| p & 0o7777), ..FileAttributes::empty() };
                self.s.set_metadata(part.as_str(), m).await.map_err(barred)?;
                let new = self.s.metadata(part.as_str()).await.map_err(fail)?;
                if (new.uid, new.gid) != (o.uid, o.gid) {
                    // someone else's file: only root can keep the owner
                    let own = FileAttributes { uid: o.uid, gid: o.gid, ..FileAttributes::empty() };
                    self.s.set_metadata(part.as_str(), own).await.map_err(|_| Swap::Barred(say!("O arquivo é de outro dono, e este usuário não pode manter o dono ao substituí-lo.", "The file belongs to someone else, and this user cannot keep the owner when replacing it.")))?;
                }
            }
            if !self.s.posix_rename(part.as_str(), real.as_str()).await.map_err(barred)? {
                // no atomic replace in this server: the old one leaves only after the new one is complete
                if old.is_some() {
                    self.s.remove_file(real.as_str()).await.map_err(barred)?;
                    gone = true;
                }
                self.s.rename(part.as_str(), real.as_str()).await.map_err(|e| match gone {
                    true => say!("O servidor não terminou a troca ({}). O arquivo novo está inteiro em {}: renomeie-o para {}.", "The server did not finish the swap ({}). The new file is whole in {}: rename it to {}.", e, part, base(&real)),
                    false => fail(e),
                })?;
            }
            Ok(())
        };
        let r = go.await;
        // once the old file left, the new one is the only copy
        if r.is_err() && !gone {
            let _ = self.s.remove_file(part.as_str()).await;
        }
        r
    }

    // Text editor

    pub async fn read_text(&self, p: &str) -> Result<Text, Say> {
        let m = self.s.metadata(p).await.map_err(fail)?;
        if m.size.unwrap_or(0) > MAX_TEXT {
            return Err(say!("Arquivo grande demais para o editor (limite 10 MB). Use \"Editar no app do Windows\" ou baixe o arquivo.", "File too large for the editor (10 MB limit). Use \"Edit in the Windows app\" or download it."));
        }
        let mut b = vec![];
        // the size may lie (files in /proc say 0)
        self.s.open(p).await.map_err(fail)?.take(MAX_TEXT + 1).read_to_end(&mut b).await.map_err(text)?;
        if b.len() as u64 > MAX_TEXT {
            return Err(say!("Arquivo grande demais para o editor (limite 10 MB).", "File too large for the editor (10 MB limit)."));
        }
        Ok(Text::decode(p, b, &m))
    }
    /// Size and date of a file, to notice when someone else changes it. `None`: it is gone.
    pub async fn stamp(&self, p: &str) -> Result<Option<(u64, u32)>, Say> {
        match self.s.metadata(p).await {
            Ok(m) => Ok(Some((m.size.unwrap_or(0), m.mtime.unwrap_or(0)))),
            Err(e) if missing(&e) => Ok(None),
            Err(e) => Err(fail(e)),
        }
    }
    /// `force` writes over what changed on the server since it was opened.
    pub async fn save_text(&self, t: &Text, force: bool) -> Result<Saved, Say> {
        let old = match self.s.metadata(t.path.as_str()).await {
            Ok(m) => Some(m),
            Err(e) if missing(&e) => None,
            Err(e) => return Err(fail(e)),
        };
        if !force {
            match &old {
                None => return Ok(Saved::Deleted),
                Some(m) if (m.size.unwrap_or(0), m.mtime.unwrap_or(0)) != (t.size, t.mtime) => return Ok(Saved::Changed),
                _ => {}
            }
        }
        let b = t.encode()?;
        let mut left = &b[..];
        let swap = self.replace(&t.path, old.as_ref(), &mut |o| Ok(std::io::Read::read(&mut left, o)?)).await;
        if let (Err(Swap::Barred(_)), true) = (&swap, old.is_some()) {
            // No right to create a file in this folder, or another owner: write in the file itself.
            // Any other failure (full disk, dropped connection) would leave the file empty.
            let mut f = self.s.open_with_flags(t.path.as_str(), OpenFlags::WRITE | OpenFlags::TRUNCATE).await.map_err(fail)?;
            f.write_all(&b).await.map_err(text)?;
            f.close().await.map_err(text)?;
        } else {
            swap.map_err(Swap::say)?;
        }
        let m = self.s.metadata(t.path.as_str()).await.map_err(fail)?;
        if m.size.is_some_and(|s| s != b.len() as u64) {
            return Err(say!("O servidor ficou com um tamanho diferente do que foi enviado. Salve de novo.", "The server has a different size from what was sent. Save again."));
        }
        Ok(Saved::Ok(Text { size: m.size.unwrap_or(0), mtime: m.mtime.unwrap_or(0), ..t.clone() }))
    }
}

/// Name for the copy opened in a Windows program. What Windows could run becomes `.txt`.
pub fn view_name(n: &str) -> String {
    const SAFE: [&str; 14] = ["txt", "log", "md", "markdown", "json", "jsonc", "yaml", "yml", "toml", "ini", "conf", "cfg", "cnf", "properties"];
    let n: String = n.chars().map(|c| if local_name(&c.to_string()) || c == '.' { c } else { '_' }).collect();
    let ok = n.rsplit_once('.').is_some_and(|(s, e)| !s.is_empty() && SAFE.contains(&e.to_lowercase().as_str())) && local_name(&n);
    if ok { n } else { format!("_{n}.txt").trim_start_matches(if local_name(&format!("{n}.txt")) { "_" } else { "" }).into() }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_and_protected_folders() {
        for ok in ["a.txt", "ção", ".bashrc", "console.log", "COM10"] {
            assert!(local_name(ok), "{ok}");
        }
        for bad in ["", ".", "..", "a/b", "a\\b", "C:x", "nul", "CON.txt", "com1", "a.", "a ", "x\n", "a*"] {
            assert!(!local_name(bad), "{bad}");
        }
        assert_eq!((view_name("nginx.conf"), view_name("run.bat"), view_name(".bashrc"), view_name("con")), ("nginx.conf".into(), "run.bat.txt".into(), ".bashrc.txt".into(), "_con.txt".into()));
        let win = PathBuf::from(std::env::var_os("SystemRoot").unwrap());
        assert!(writable(&win).is_err() && writable(&win.join(r"System32\new\file")).is_err() && writable(&win.join(r"..\Windows\x")).is_err());
        writable(&std::env::temp_dir().join("x")).unwrap();
        assert_eq!((parent("/a/b/"), parent("/a"), join("/", "x")), ("/a".into(), "/".into(), "/x".into()));
        assert!(deletable(Path::new("C:\\")).is_err() && deletable(&win).is_err());
        let data = PathBuf::from(std::env::var_os("ProgramData").unwrap());
        assert!(writable(&data.join("x")).is_ok() && deletable(&std::env::current_exe().unwrap().with_file_name("deps")).is_err());
        let mine = std::env::temp_dir().join(format!("dh-sftp-mine-{}", std::process::id()));
        std::fs::create_dir_all(&mine).unwrap();
        deletable(&mine).unwrap_or_else(|e| panic!("{}", e.en));
        std::fs::remove_dir(&mine).unwrap();
        assert!(deletable(&data).unwrap_err().pt.contains("microsoft") && deletable(dh_core::settings::data_dir().parent().unwrap()).is_err(), "what is above them");
    }

    #[test]
    fn text_keeps_its_format() {
        for b in [&b"a\r\nb\r\n"[..], b"\xef\xbb\xbfol\xc3\xa1\n", b"ol\xe1\n", b""] {
            let t = Text::decode("/x", b.to_vec(), &FileAttributes::empty());
            assert!(!t.text.contains('\r'));
            assert_eq!(t.encode().unwrap(), b);
        }
        let t = Text { text: "€".into(), ..Text::decode("/x", b"\xe1".to_vec(), &FileAttributes::empty()) };
        assert!(t.encode().is_err());
        assert!(Text::decode("/x", b"a\0b".to_vec(), &FileAttributes::empty()).binary);
    }
}
