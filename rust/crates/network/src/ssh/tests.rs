//! An SSH server inside the test, on 127.0.0.1 and a random port, alive only while the test runs.
//! Every file is inside a temporary folder of the test, on both sides.
use super::conn::*;
use super::sftp::*;
use super::vault::*;
use crate::lock;
use russh::keys::{Algorithm, PrivateKey};
use russh::server::{self, Auth, Msg, Session as Srv};
use russh::{Channel, ChannelId, MethodKind, MethodSet};
use russh_sftp::protocol::{Attrs, Data, File, FileAttributes, Handle, Name, OpenFlags, SftpHandle, Status as St, StatusCode, Version};
use std::collections::HashMap;
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering::Relaxed;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

#[derive(Clone)]
struct Serve {
    root: PathBuf,
    authorized: Option<String>,
    /// Asks for a code after the password.
    code: bool,
    seen: Arc<Mutex<Vec<String>>>,
    passed: bool,
    all: Arc<Mutex<Vec<server::Handle>>>,
}
struct Client {
    s: Serve,
    ch: HashMap<ChannelId, Channel<Msg>>,
}

impl server::Handler for Client {
    type Error = russh::Error;
    async fn auth_none(&mut self, _: &str) -> Result<Auth, Self::Error> {
        Ok(Auth::Reject { proceed_with_methods: Some(MethodSet::from(&[MethodKind::Password, MethodKind::PublicKey][..])), partial_success: false })
    }
    async fn auth_password(&mut self, u: &str, p: &str) -> Result<Auth, Self::Error> {
        self.s.passed = u == "eu" && p == "hunter2";
        Ok(match (self.s.passed, self.s.code) {
            (true, false) => Auth::Accept,
            (ok, _) => Auth::Reject { proceed_with_methods: Some(MethodSet::from(&[if ok { MethodKind::KeyboardInteractive } else { MethodKind::Password }][..])), partial_success: ok },
        })
    }
    async fn auth_publickey(&mut self, _: &str, k: server::VerifiedPublicKey<'_>) -> Result<Auth, Self::Error> {
        Ok(if self.s.authorized.as_ref() == Some(&fingerprint(k.public_key)) { Auth::Accept } else { Auth::reject() })
    }
    async fn auth_keyboard_interactive<'a>(&'a mut self, _: &str, _: &str, r: Option<server::Response<'a>>) -> Result<Auth, Self::Error> {
        let Some(mut r) = r else { return Ok(Auth::Partial { name: "2FA".into(), instructions: "".into(), prompts: vec![("Code: ".into(), false)].into() }) };
        Ok(if self.s.passed && r.next().is_some_and(|b| &b[..] == b"123456") { Auth::Accept } else { Auth::reject() })
    }
    async fn auth_succeeded(&mut self, s: &mut Srv) -> Result<(), Self::Error> {
        lock(&self.s.all).push(s.handle());
        Ok(())
    }
    async fn channel_open_session(&mut self, c: Channel<Msg>, r: server::ChannelOpenHandle, _: &mut Srv) -> Result<(), Self::Error> {
        self.ch.insert(c.id(), c);
        r.accept().await;
        Ok(())
    }
    async fn channel_open_direct_tcpip(&mut self, c: Channel<Msg>, host: &str, port: u32, _: &str, _: u32, r: server::ChannelOpenHandle, _: &mut Srv) -> Result<(), Self::Error> {
        lock(&self.s.seen).push(format!("open {host}"));
        if let Ok(mut s) = TcpStream::connect(("127.0.0.1", port as u16)).await {
            r.accept().await;
            tokio::spawn(async move { tokio::io::copy_bidirectional(&mut c.into_stream(), &mut s).await });
        }
        Ok(())
    }
    async fn tcpip_forward(&mut self, _: &str, port: &mut u32, s: &mut Srv) -> Result<bool, Self::Error> {
        let (h, p) = (s.handle(), *port);
        tokio::spawn(async move {
            // as if somebody on the server had connected
            tokio::time::sleep(Duration::from_millis(100)).await;
            let mut c = h.channel_open_forwarded_tcpip("127.0.0.1", p, "127.0.0.1", 1).await.unwrap().into_stream();
            c.write_all(b"from the server").await.unwrap();
            c.flush().await.unwrap();
            tokio::time::sleep(Duration::from_secs(5)).await;
        });
        Ok(true)
    }
    async fn pty_request(&mut self, _: ChannelId, term: &str, w: u32, h: u32, _: u32, _: u32, _: &[(russh::Pty, u32)], _: &mut Srv) -> Result<(), Self::Error> {
        lock(&self.s.seen).push(format!("{term} {w}x{h}"));
        Ok(())
    }
    async fn window_change_request(&mut self, _: ChannelId, w: u32, h: u32, _: u32, _: u32, _: &mut Srv) -> Result<(), Self::Error> {
        lock(&self.s.seen).push(format!("size {w}x{h}"));
        Ok(())
    }
    async fn shell_request(&mut self, id: ChannelId, s: &mut Srv) -> Result<(), Self::Error> {
        s.channel_success(id)?;
        let mut c = self.ch.remove(&id).unwrap().into_stream();
        tokio::spawn(async move {
            c.write_all("\x1b[31mol\u{e1}\x1b[0m\r\n$ ".as_bytes()).await.unwrap();
            let (mut line, mut b) = (vec![], [0; 256]);
            while let Ok(n @ 1..) = c.read(&mut b).await {
                c.write_all(&b[..n]).await.unwrap();
                line.extend_from_slice(&b[..n]);
                if line.ends_with(b"exit\r") {
                    break;
                }
            }
            let _ = c.shutdown().await;
        });
        Ok(())
    }
    /// Only fixed answers, nothing is executed: plays a Linux where sudo wants the password.
    async fn exec_request(&mut self, id: ChannelId, cmd: &[u8], s: &mut Srv) -> Result<(), Self::Error> {
        s.channel_success(id)?;
        let (cmd, h, root) = (String::from_utf8_lossy(cmd).into_owned(), s.handle(), self.s.root.clone());
        lock(&self.s.seen).push(cmd.clone());
        let mut c = self.ch.remove(&id).unwrap().into_stream();
        tokio::spawn(async move {
            let mut pw = String::new();
            if cmd.starts_with("sudo -S") {
                while let Ok(b) = c.read_u8().await {
                    if b == b'\n' {
                        break;
                    }
                    pw.push(b.into());
                }
            }
            let (code, out, err) = match cmd.as_str() {
                x if x.starts_with("for p in") => (0, "/usr/lib/sftp-server\n", ""),
                "sudo -n true" => (1, "", "sudo: a password is required"),
                "sudo -S -k -p '' true" if pw == "rootpw" => (0, "", ""),
                "sudo -S -k -p '' -- '/usr/lib/sftp-server'" if pw == "rootpw" => return russh_sftp::server::run(c, Files::new(root)).await,
                x if x.starts_with("sudo -S") => (1, "", "Sorry, try again."),
                _ => (127, "", "not here"),
            };
            let _ = h.data(id, out.as_bytes().to_vec()).await;
            let _ = h.extended_data(id, 1, err.as_bytes().to_vec()).await;
            let _ = h.exit_status_request(id, code).await;
            let _ = h.close(id).await;
        });
        Ok(())
    }
    async fn subsystem_request(&mut self, id: ChannelId, _: &str, s: &mut Srv) -> Result<(), Self::Error> {
        s.channel_success(id)?;
        russh_sftp::server::run(self.ch.remove(&id).unwrap().into_stream(), Files::new(self.s.root.clone())).await;
        Ok(())
    }
}

/// SFTP over a folder of the test; `/` is that folder.
struct Files {
    root: PathBuf,
    open: HashMap<String, std::fs::File>,
    lists: HashMap<String, Vec<File>>,
    n: u32,
    modes: HashMap<String, u32>,
}
fn code(e: std::io::Error) -> StatusCode {
    match e.kind() {
        std::io::ErrorKind::NotFound => StatusCode::NoSuchFile,
        std::io::ErrorKind::PermissionDenied => StatusCode::PermissionDenied,
        _ => StatusCode::Failure,
    }
}
fn ok(id: u32) -> St {
    St { id, status_code: StatusCode::Ok, error_message: "".into(), language_tag: "".into() }
}
fn key(h: &SftpHandle) -> String {
    String::from_utf8_lossy(h.as_ref()).into_owned()
}
impl Files {
    fn new(root: PathBuf) -> Self {
        Self { root, open: HashMap::new(), lists: HashMap::new(), n: 0, modes: HashMap::new() }
    }
    /// Never outside the test folder.
    fn at(&self, p: &str) -> Result<PathBuf, StatusCode> {
        if p.split('/').any(|x| x == "..") || p.contains([':', '\\']) { Err(StatusCode::Failure) } else { Ok(self.root.join(p.trim_matches('/'))) }
    }
    fn attrs(&self, p: &str) -> Result<FileAttributes, StatusCode> {
        let m = std::fs::metadata(self.at(p)?).map_err(code)?;
        let t = m.modified().unwrap().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs() as u32;
        let mode = self.modes.get(p).copied().unwrap_or(0o644);
        Ok(FileAttributes { size: Some(m.len()), uid: Some(0), gid: Some(0), permissions: Some(mode | if m.is_dir() { 0x4000 } else { 0x8000 }), mtime: Some(t), atime: Some(t), ..FileAttributes::empty() })
    }
}
impl russh_sftp::server::Handler for Files {
    type Error = StatusCode;
    fn unimplemented(&self) -> StatusCode {
        StatusCode::OpUnsupported
    }
    async fn init(&mut self, _: u32, _: HashMap<String, String>) -> Result<Version, StatusCode> {
        Ok(Version::new())
    }
    async fn open(&mut self, id: u32, f: String, flags: OpenFlags, _: FileAttributes) -> Result<Handle, StatusCode> {
        if f.contains("denied") {
            return Err(StatusCode::PermissionDenied);
        }
        if f.ends_with(".part") && f.contains("/full/") {
            return Err(StatusCode::Failure); // a full disk
        }
        if f.ends_with(".part") && f.contains("/mine/") {
            return Err(StatusCode::PermissionDenied);
        }
        let o: std::fs::OpenOptions = flags.into();
        self.n += 1;
        self.open.insert(self.n.to_string(), o.open(self.at(&f)?).map_err(code)?);
        Ok(Handle { id, handle: self.n.to_string().into() })
    }
    async fn close(&mut self, id: u32, h: SftpHandle) -> Result<St, StatusCode> {
        self.open.remove(&key(&h));
        self.lists.remove(&key(&h));
        Ok(ok(id))
    }
    async fn read(&mut self, id: u32, h: SftpHandle, off: u64, len: u32) -> Result<Data, StatusCode> {
        let f = self.open.get_mut(&key(&h)).ok_or(StatusCode::Failure)?;
        f.seek(SeekFrom::Start(off)).map_err(code)?;
        let mut b = vec![0; len.min(32768) as usize];
        let n = f.read(&mut b).map_err(code)?;
        b.truncate(n);
        if n == 0 { Err(StatusCode::Eof) } else { Ok(Data { id, data: b }) }
    }
    async fn write(&mut self, id: u32, h: SftpHandle, off: u64, d: Vec<u8>) -> Result<St, StatusCode> {
        let f = self.open.get_mut(&key(&h)).ok_or(StatusCode::Failure)?;
        f.seek(SeekFrom::Start(off)).map_err(code)?;
        f.write_all(&d).map_err(code)?;
        Ok(ok(id))
    }
    async fn lstat(&mut self, id: u32, p: String) -> Result<Attrs, StatusCode> {
        Ok(Attrs { id, attrs: self.attrs(&p)? })
    }
    async fn stat(&mut self, id: u32, p: String) -> Result<Attrs, StatusCode> {
        Ok(Attrs { id, attrs: self.attrs(&p)? })
    }
    async fn setstat(&mut self, id: u32, p: String, a: FileAttributes) -> Result<St, StatusCode> {
        self.attrs(&p)?;
        if let Some(m) = a.permissions {
            self.modes.insert(p, m & 0o7777);
        }
        Ok(ok(id))
    }
    async fn opendir(&mut self, id: u32, p: String) -> Result<Handle, StatusCode> {
        let mut v = vec![File::new(".", FileAttributes::dummy())];
        for e in std::fs::read_dir(self.at(&p)?).map_err(code)? {
            let n = e.map_err(code)?.file_name().to_string_lossy().into_owned();
            if n == "twin" {
                v.push(File::new("TWIN", self.attrs(&join(&p, &n))?)); // Linux has both
            }
            // the lookalike character stands for a backslash, which Windows cannot store in a name
            v.push(File::new(n.replace('\u{2215}', "\\"), self.attrs(&join(&p, &n))?));
        }
        self.n += 1;
        self.lists.insert(self.n.to_string(), v);
        Ok(Handle { id, handle: self.n.to_string().into() })
    }
    async fn readdir(&mut self, id: u32, h: SftpHandle) -> Result<Name, StatusCode> {
        let files = std::mem::take(self.lists.get_mut(&key(&h)).ok_or(StatusCode::Failure)?);
        if files.is_empty() { Err(StatusCode::Eof) } else { Ok(Name { id, files }) }
    }
    async fn remove(&mut self, id: u32, p: String) -> Result<St, StatusCode> {
        std::fs::remove_file(self.at(&p)?).map(|_| ok(id)).map_err(code)
    }
    async fn mkdir(&mut self, id: u32, p: String, _: FileAttributes) -> Result<St, StatusCode> {
        std::fs::create_dir(self.at(&p)?).map(|_| ok(id)).map_err(code)
    }
    async fn rmdir(&mut self, id: u32, p: String) -> Result<St, StatusCode> {
        std::fs::remove_dir(self.at(&p)?).map(|_| ok(id)).map_err(code)
    }
    async fn realpath(&mut self, id: u32, p: String) -> Result<Name, StatusCode> {
        Ok(Name { id, files: vec![File::dummy(if p == "." { "/home".into() } else { p })] })
    }
    async fn rename(&mut self, id: u32, a: String, b: String) -> Result<St, StatusCode> {
        if self.at(&b)?.exists() || b.contains("stuck") {
            return Err(StatusCode::Failure);
        }
        std::fs::rename(self.at(&a)?, self.at(&b)?).map(|_| ok(id)).map_err(code)
    }
}

struct Lab {
    dir: PathBuf,
    port: u16,
    env: Env,
    seen: Arc<Mutex<Vec<String>>>,
    server: tokio::task::JoinHandle<()>,
    again: (PrivateKey, Serve),
}
impl Drop for Lab {
    fn drop(&mut self) {
        self.server.abort();
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

async fn serve(l: TcpListener, key: PrivateKey, h: Serve) {
    let cfg = Arc::new(server::Config { keys: vec![key], auth_rejection_time: Duration::from_millis(1), auth_rejection_time_initial: Some(Duration::ZERO), ..Default::default() });
    let mut all = tokio::task::JoinSet::new();
    while let Ok((s, _)) = l.accept().await {
        let (cfg, h) = (cfg.clone(), Client { s: h.clone(), ch: HashMap::new() });
        all.spawn(async move {
            if let Ok(s) = server::run_stream(cfg, s, h).await {
                let _ = s.await;
            }
        });
    }
}

async fn lab(name: &str, code: bool, authorized: Option<String>) -> Lab {
    let dir = std::env::temp_dir().join(format!("dh-ssh-{}-{name}", std::process::id()));
    std::fs::create_dir_all(dir.join("srv/home")).unwrap();
    let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = l.local_addr().unwrap().port();
    let seen = Arc::new(Mutex::new(vec![]));
    let h = Serve { root: dir.join("srv"), authorized, code, seen: seen.clone(), passed: false, all: Default::default() };
    let key = PrivateKey::random(&mut russh::keys::key::safe_rng(), Algorithm::Ed25519).unwrap();
    let again = (key.clone(), h.clone());
    let server = tokio::spawn(serve(l, key, h));
    let env = Env { store: Arc::new(Store::open(dir.join("vault.json"))), asks: Default::default(), wake: Arc::new(|| {}), logs: dir.join("logs"), interactive: true };
    Lab { dir, port, env, seen, server, again }
}
impl Lab {
    fn host(&self) -> Host {
        Host { id: "h".into(), label: "lab".into(), hostname: "127.0.0.1".into(), port: self.port, username: "eu".into(), ..Default::default() }
    }
    /// Answers the questions like a person, and tells which ones were asked.
    fn person(&self, password: &'static str) -> Arc<Mutex<Vec<AskKind>>> {
        let (asks, seen) = (self.env.asks.clone(), Arc::new(Mutex::new(vec![])));
        let s = seen.clone();
        tokio::spawn(async move {
            loop {
                tokio::time::sleep(Duration::from_millis(5)).await;
                let Some(a) = lock(&asks).pop() else { continue };
                let r = match &a.kind {
                    AskKind::HostKey { .. } => vec![],
                    AskKind::Password { .. } => vec![password.into()],
                    AskKind::Form { .. } => vec!["123456".into()],
                };
                lock(&s).push(a.kind);
                let _ = a.reply.send(Some(r));
            }
        });
        seen
    }
}
async fn until(what: &str, f: impl Fn() -> bool) {
    for _ in 0..400 {
        if f() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    panic!("never happened: {what}");
}

#[tokio::test(flavor = "multi_thread")]
async fn host_keys_are_never_accepted_silently() {
    let l = lab("hostkey", false, None).await;
    let quiet = Env { interactive: false, ..l.env.clone() };
    assert!(connect(&quiet, &l.host(), None).await.is_err(), "nobody to ask: refused");
    let asked = l.person("hunter2");
    connect(&l.env, &l.host(), None).await.unwrap();
    assert!(matches!(&lock(&asked)[0], AskKind::HostKey { old: None, .. }));
    let first = l.env.vault().known("127.0.0.1", l.port).unwrap().fingerprint_sha256.clone();
    lock(&asked).clear();
    connect(&l.env, &l.host(), None).await.unwrap();
    assert!(lock(&asked).iter().all(|a| matches!(a, AskKind::Password { .. })), "a known key is not asked again");
    // the same address now has another key
    l.env.store.change(|v| Ok(v.known_hosts[0].fingerprint_sha256 = "SHA256:outra".into())).unwrap();
    let e = connect(&quiet, &l.host(), None).await.err().unwrap();
    assert!(e.en.contains("changed"), "{e:?}");
    assert_eq!(l.env.vault().known_hosts[0].fingerprint_sha256, "SHA256:outra", "refusing changes nothing");
    lock(&asked).clear();
    connect(&l.env, &l.host(), None).await.unwrap();
    assert!(matches!(&lock(&asked)[0], AskKind::HostKey { old: Some(o), fingerprint, .. } if o == "SHA256:outra" && *fingerprint == first));
}

/// Another program answers at that port, or the server hangs up at once, as one that blocked this PC does.
#[tokio::test(flavor = "multi_thread")]
async fn what_is_not_ssh_is_told_in_words() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let l = lab("notssh", false, None).await;
    for answer in ["HTTP/1.1 400 Bad Request\r\nConnection: close\r\n\r\n<html></html>", ""] {
        let s = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = s.local_addr().unwrap().port();
        tokio::spawn(async move {
            let (mut c, _) = s.accept().await.unwrap();
            _ = c.read(&mut [0; 256]).await;
            _ = c.write_all(answer.as_bytes()).await;
            _ = c.shutdown().await;
        });
        let e = connect(&l.env, &Host { port, ..l.host() }, None).await.err().unwrap();
        assert!(e.en.contains("before the login") && e.pt.contains("antes do login"), "{answer:?}: {e:?}");
    }
    let e = connect(&l.env, &Host { port: 1, ..l.host() }, None).await.err().unwrap();
    assert!(e.en.starts_with("Could not reach 127.0.0.1:1: ") && !e.en.contains("os error"), "{e:?}");
}

#[tokio::test(flavor = "multi_thread")]
async fn logins() {
    let l = lab("login", false, None).await;
    let asked = l.person("wrong");
    let e = connect(&l.env, &l.host(), None).await.err().unwrap();
    assert!(e.en.contains("Authentication failed"), "{e:?}");
    let wrong: Vec<_> = lock(&asked).iter().filter_map(|a| if let AskKind::Password { wrong, .. } = a { Some(*wrong) } else { None }).collect();
    assert_eq!(wrong, [false, true, true], "the second question says that the first answer was refused");

    let l = lab("2fa", true, None).await;
    let asked = l.person("hunter2");
    let link = connect(&l.env, &l.host(), None).await.unwrap();
    assert_eq!(link.password.as_deref(), Some("hunter2"));
    assert!(lock(&asked).iter().any(|a| matches!(a, AskKind::Form { fields, .. } if fields[0] == ("Code: ".into(), false))));

    let k = new_key(false, "t", "frase").unwrap();
    let l = lab("key", false, Some(fingerprint(read_key(&k, "frase").unwrap().public_key()))).await;
    let asked = l.person("wrong");
    l.env.store.change(|v| v.put_credential(Credential { id: "k".into(), label: "k".into(), kind: "ssh_key".into(), ..Default::default() }, &k, "frase")).unwrap();
    connect(&l.env, &Host { credential_id: "k".into(), ..l.host() }, None).await.unwrap();
    assert_eq!(lock(&asked).len(), 1, "only the host key was asked");
}

#[tokio::test(flavor = "multi_thread")]
async fn jump_host_and_terminal() {
    let (a, b) = (lab("jump", false, None).await, lab("target", false, None).await);
    let env = &a.env;
    a.person("hunter2");
    env.store.change(|v| v.put_host(Host { id: "a".into(), ..a.host() })).unwrap();
    env.store.change(|v| v.put_snippet(Snippet { id: "s".into(), name: "s".into(), body: "uptime".into(), ..Default::default() })).unwrap();
    env.store.change(|v| v.put_snippet(Snippet { name: "limpa".into(), body: "rm -rf {{pasta}}/*".into(), run_on_connect: true, ..Default::default() })).unwrap();
    let s = Session::ssh(env, Host { jump_host_id: "a".into(), log_session: true, startup_snippet_id: "s".into(), ..b.host() });
    s.resize(30, 100);
    let screen = || lock(&s.s).p.screen().contents();
    until("the prompt", || screen().contains("$ uptime")).await;
    assert!(screen().contains("limpa") && screen().contains("pasta") && !screen().contains("rm -rf"), "nothing runs with an empty variable: {}", screen());
    assert_eq!(lock(&a.seen)[0], "open 127.0.0.1", "it went through the first server");
    assert!(lock(&b.seen).iter().any(|x| x.contains("100x30")));
    s.resize(20, 90);
    until("the new size", || lock(&b.seen).contains(&"size 90x20".to_string())).await;
    s.send("exit\r");
    until("the end", || s.status() == Status::Closed(None)).await;
    let log = lock(&s.s).log.clone().unwrap();
    assert!(std::fs::read_to_string(log).unwrap().contains("olá\n$ uptime"));
    assert_eq!(env.vault().session_logs.len(), 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn files() {
    let l = lab("sftp", false, None).await;
    l.person("hunter2");
    let link = Arc::new(connect(&l.env, &l.host(), None).await.unwrap());
    let r = Remote::open(link.clone()).await.unwrap();
    assert_eq!(r.home, "/home");
    // a folder goes up and comes back the same
    let src = l.dir.join("src");
    std::fs::create_dir_all(src.join("sub/vazia")).unwrap();
    let big: Vec<u8> = (0..3_000_000u32).map(|i| (i * 7 % 251) as u8).collect();
    std::fs::write(src.join("sub/big.bin"), &big).unwrap();
    std::fs::write(src.join("ção.txt"), "um").unwrap();
    let go = async |up, a: &Path, b: &str, p| {
        let t = Transfer::new(up, a.into(), b.into(), p);
        r.run(&t).await;
        t
    };
    let t = go(true, &src, "/home/up", Policy::Fail).await;
    assert_eq!((lock(&t.status).clone(), t.done.load(Relaxed)), (TStatus::Done, 3_000_002));
    let back = l.dir.join("back");
    assert_eq!(*lock(&go(false, &back, "/home/up", Policy::Fail).await.status), TStatus::Done);
    assert!(std::fs::read(back.join("sub/big.bin")).unwrap() == big && back.join("sub/vazia").is_dir());
    assert_eq!(r.measure("/home/up").await.unwrap(), (2, 3_000_002));
    // conflicts
    std::fs::write(src.join("ção.txt"), "dois").unwrap();
    let t = go(true, &src.join("ção.txt"), "/home/up/ção.txt", Policy::Fail).await;
    assert!(matches!(*lock(&t.status), TStatus::Failed(_)));
    let t = go(true, &src, "/home/up", Policy::Skip).await;
    assert_eq!(lock(&t.skipped).0, 2);
    assert_eq!(std::fs::read(l.dir.join("srv/home/up/ção.txt")).unwrap(), b"um");
    go(true, &src.join("ção.txt"), "/home/up/ção.txt", Policy::Overwrite).await;
    assert_eq!(std::fs::read(l.dir.join("srv/home/up/ção.txt")).unwrap(), b"dois");
    let t = Transfer::new(false, l.dir.join("no"), "/home/up".into(), Policy::Fail);
    t.cancel.store(true, Relaxed);
    r.run(&t).await;
    assert_eq!(*lock(&t.status), TStatus::Cancelled);
    // a server that sends "..\evil" as a file name cannot write outside the folder
    std::fs::create_dir(l.dir.join("srv/home/mal")).unwrap();
    std::fs::write(l.dir.join("srv/home/mal/..\u{2215}evil"), "x").unwrap();
    let t = go(false, &l.dir.join("mal"), "/home/mal", Policy::Fail).await;
    assert_eq!((lock(&t.skipped).1.clone(), l.dir.join("evil").exists()), (vec!["..\\evil".to_string()], false));
    // one bad file does not stop the others, and the file of the person called ".part" stays
    let mix = l.dir.join("srv/home/mix");
    std::fs::create_dir(&mix).unwrap();
    ["a.txt", "denied", "twin", "z.txt"].iter().for_each(|n| std::fs::write(mix.join(n), n).unwrap());
    let to = l.dir.join("mix");
    std::fs::create_dir(&to).unwrap();
    std::fs::write(to.join("a.txt.part"), "mine").unwrap();
    let t = go(false, &to, "/home/mix", Policy::Overwrite).await;
    let TStatus::Failed(e) = lock(&t.status).clone() else { panic!("a folder with a file missing is not done") };
    assert!(e.en.starts_with("2 items") && e.en.contains("denied") && e.en.to_lowercase().contains("twin"), "{e:?}");
    assert_eq!(["a.txt", "z.txt", "a.txt.part"].map(|n| std::fs::read_to_string(to.join(n)).unwrap()), ["a.txt", "z.txt", "mine"]);
    assert_eq!(std::fs::read_dir(&to).unwrap().count(), 4, "no leftovers");
    // saving: in the file itself only when this user may not swap it
    for (d, saved) in [("full", false), ("mine", true)] {
        std::fs::create_dir(l.dir.join("srv/home").join(d)).unwrap();
        let f = l.dir.join("srv/home").join(d).join("x.conf");
        std::fs::write(&f, "old").unwrap();
        let x = Text { text: "newer".into(), ..r.read_text(&format!("/home/{d}/x.conf")).await.unwrap() };
        assert_eq!(r.save_text(&x, false).await.is_ok(), saved, "{d}");
        assert_eq!(std::fs::read_to_string(&f).unwrap(), if saved { "newer" } else { "old" });
    }
    // the swap stopped halfway: the new contents stay and the message says where
    std::fs::create_dir(l.dir.join("srv/home/half")).unwrap();
    std::fs::write(l.dir.join("srv/home/half/stuck"), "old").unwrap();
    let x = Text { text: "new".into(), ..r.read_text("/home/half/stuck").await.unwrap() };
    let e = r.save_text(&x, false).await.unwrap_err();
    let left = std::fs::read_dir(l.dir.join("srv/home/half")).unwrap().next().unwrap().unwrap();
    assert!(e.en.contains(left.file_name().to_str().unwrap()) && std::fs::read_to_string(left.path()).unwrap() == "new", "{e:?}");
    // changes
    r.mkdir("/home/d").await.unwrap();
    assert!(r.mkdir("/home/d").await.is_err() && r.mkdir("/home/..").await.is_err());
    r.touch("/home/d/x").await.unwrap();
    r.chmod("/home/d/x", "600").await.unwrap();
    assert!(r.chmod("/home/d/x", "9").await.is_err());
    assert_eq!(r.list("/home/d").await.unwrap()[0].mode.unwrap() & 0o777, 0o600);
    assert!(r.rename("/home/d/x", "/home/up").await.is_err(), "never over something that exists");
    r.rename("/home/d/x", "/home/d/y").await.unwrap();
    r.delete("/home/up").await.unwrap();
    assert!(!r.exists("/home/up").await.unwrap() && r.exists("/home/d/y").await.unwrap());
    // text
    std::fs::write(l.dir.join("srv/home/t.conf"), "a\r\nb\r\n").unwrap();
    let mut t = r.read_text("/home/t.conf").await.unwrap();
    t.text.push_str("c\n");
    let Saved::Ok(t) = r.save_text(&t, false).await.unwrap() else { panic!() };
    assert_eq!(std::fs::read(l.dir.join("srv/home/t.conf")).unwrap(), b"a\r\nb\r\nc\r\n");
    std::fs::write(l.dir.join("srv/home/t.conf"), "someone else").unwrap();
    assert_eq!(r.save_text(&t, false).await.unwrap(), Saved::Changed);
    std::fs::remove_file(l.dir.join("srv/home/t.conf")).unwrap();
    assert_eq!(r.save_text(&t, false).await.unwrap(), Saved::Deleted);
    assert!(matches!(r.save_text(&t, true).await.unwrap(), Saved::Ok(_)));
    std::fs::write(l.dir.join("srv/home/denied"), "x").unwrap();
    assert!(r.read_text("/home/denied").await.unwrap_err().en.contains("permission"));
    // root mode against the scripted sudo
    assert!(matches!(Remote::open_root(link.clone(), None).await, Err(RootError::Password(false))), "the login password is not sudo's here");
    assert!(matches!(Remote::open_root(link.clone(), Some("no".into())).await, Err(RootError::Password(true))));
    let root = Remote::open_root(link, Some("rootpw".into())).await.unwrap();
    assert!(root.root && !root.list("/home").await.unwrap().is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn tunnels() {
    let l = lab("tunnel", false, None).await;
    l.person("hunter2");
    l.env.store.change(|v| v.put_host(l.host())).unwrap();
    let echo = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let to = echo.local_addr().unwrap().port();
    let got = Arc::new(Mutex::new(vec![]));
    let g = got.clone();
    tokio::spawn(async move {
        while let Ok((mut s, _)) = echo.accept().await {
            let g = g.clone();
            tokio::spawn(async move {
                let mut b = [0; 100];
                while let Ok(n @ 1..) = s.read(&mut b).await {
                    lock(&g).extend_from_slice(&b[..n]);
                    s.write_all(&b[..n]).await.unwrap();
                }
            });
        }
    });
    let free = || std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
    let rule = |kind: &str| Tunnel { host_id: "h".into(), kind: kind.into(), bind_port: free(), target_port: to, ..Default::default() };
    let on = |r: &Running| *lock(&r.status) == TunStatus::Active;

    let t = rule("local");
    let r = start_tunnel(&l.env, t.clone());
    until("the local tunnel", || on(&r)).await;
    let mut s = TcpStream::connect(("127.0.0.1", t.bind_port)).await.unwrap();
    s.write_all(b"ola").await.unwrap();
    let mut b = [0; 3];
    s.read_exact(&mut b).await.unwrap();
    assert_eq!((&b, r.flow.up.load(Relaxed)), (b"ola", 3));
    let busy = start_tunnel(&l.env, t.clone());
    until("the port is busy", || matches!(*lock(&busy.status), TunStatus::Failed(_))).await;
    drop(r);
    until("stopped", || std::net::TcpListener::bind(("127.0.0.1", t.bind_port)).is_ok()).await;

    let t = rule("dynamic");
    let r = start_tunnel(&l.env, t.clone());
    until("the socks tunnel", || on(&r)).await;
    let mut s = TcpStream::connect(("127.0.0.1", t.bind_port)).await.unwrap();
    s.write_all(&[5, 1, 0, 5, 1, 0, 3, 4]).await.unwrap();
    s.write_all(b"home").await.unwrap();
    s.write_all(&to.to_be_bytes()).await.unwrap();
    s.write_all(b"socks").await.unwrap();
    let mut b = [0; 17];
    s.read_exact(&mut b).await.unwrap();
    assert_eq!((&b[..4], &b[12..]), (&[5, 0, 5, 0][..], &b"socks"[..]));
    assert!(lock(&l.seen).contains(&"open home".to_string()), "the server resolves the name");
    let mut s = TcpStream::connect(("127.0.0.1", t.bind_port)).await.unwrap();
    s.write_all(&[5, 1, 2]).await.unwrap();
    let mut b = [0; 2];
    s.read_exact(&mut b).await.unwrap();
    assert_eq!(b, [5, 0xff]);

    let r = start_tunnel(&l.env, rule("remote"));
    until("the remote tunnel", || on(&r)).await;
    until("the data from the server", || lock(&got).ends_with(b"from the server")).await;

    // a target that does not answer is told
    let t = Tunnel { target_port: free(), ..rule("local") };
    let r = start_tunnel(&l.env, t.clone());
    until("the tunnel to nothing", || on(&r)).await;
    let _s = TcpStream::connect(("127.0.0.1", t.bind_port)).await.unwrap();
    until("the reason", || lock(&r.flow.last).as_ref().is_some_and(|e| e.en.contains("could not reach"))).await;
    drop(r);

    // the server goes away and comes back: so does the tunnel, with the saved password and no questions
    l.env.store.change(|v| {
        v.put_credential(Credential { id: "c".into(), label: "c".into(), ..Default::default() }, "hunter2", "")?;
        v.put_host(Host { credential_id: "c".into(), ..l.host() })
    }).unwrap();
    let r = start_tunnel(&l.env, rule("local"));
    until("the tunnel before the drop", || on(&r)).await;
    l.server.abort();
    let all = std::mem::take(&mut *lock(&l.again.1.all));
    for h in all {
        let _ = h.disconnect(russh::Disconnect::ByApplication, "bye".into(), "".into()).await;
    }
    until("the drop", || !on(&r)).await;
    assert!(*lock(&r.status) == TunStatus::Starting && lock(&r.flow.last).is_some());
    let port = TcpListener::bind(("127.0.0.1", l.port)).await.unwrap();
    let again = tokio::spawn(serve(port, l.again.0.clone(), l.again.1.clone()));
    until("the tunnel again", || on(&r)).await;
    again.abort();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_copy_open_outside_does_not_go_over_the_change_of_someone_else() {
    let l = lab("watch", false, None).await;
    l.person("hunter2");
    let link = Arc::new(connect(&l.env, &l.host(), None).await.unwrap());
    let r = Arc::new(Remote::open(link).await.unwrap());
    let there = l.dir.join("srv/home/x.conf");
    std::fs::write(&there, "one").unwrap();
    let copy = |n: &str| {
        let d = l.dir.join(n);
        std::fs::create_dir(&d).unwrap();
        std::fs::write(d.join("x.txt"), "one").unwrap();
        d.join("x.txt")
    };
    let known = r.stamp("/home/x.conf").await.unwrap();
    let f = copy("a");
    let w = super::files::watch(r.clone(), "/home/x.conf".into(), f.clone(), known, || {});
    std::fs::write(&f, "mine 1").unwrap();
    until("the first save", || std::fs::read_to_string(&there).is_ok_and(|t| t == "mine 1")).await;
    until("the time of it", || matches!(lock(&w.state).last, Ok(Some(_)))).await;
    std::fs::write(&there, "someone else").unwrap();
    std::fs::write(&f, "mine two").unwrap();
    until("the warning", || lock(&w.state).clash).await;
    assert_eq!(std::fs::read_to_string(&there).unwrap(), "someone else");
    lock(&w.state).again = true;
    until("sent anyway", || std::fs::read_to_string(&there).is_ok_and(|t| t == "mine two")).await;
    until("the end of it", || !lock(&w.state).clash).await;
    drop(w);
    assert!(!f.exists(), "a copy that is on the server is not left behind");
    let f = copy("b");
    let w = super::files::watch(r, "/home/x.conf".into(), f.clone(), None, || {});
    std::fs::write(&f, "not sent").unwrap();
    drop(w);
    assert!(f.exists(), "what did not go is never deleted");
}

/// The real screen, clicked through: host key, password, terminal, SFTP, editor.
#[tokio::test(flavor = "multi_thread")]
async fn screen() {
    use dh_core::i18n::{I18n, Lang};
    use dh_core::{Cx, Page, sensors::Sensors, theme};
    use eframe::egui::{Key, Modifiers, vec2};
    use egui_kittest::{Harness, kittest::{NodeT, Queryable}};
    let l = lab("screen", false, None).await;
    std::fs::write(l.dir.join("srv/home/notas.txt"), "um\ndois\n").unwrap();
    let file = l.dir.join("ui.json");
    Store::open(file.clone()).change(|v| v.put_host(l.host())).unwrap();
    let page = super::page::Ssh::at(file, l.dir.join("no-electron"));
    let (t, sensors) = (I18n::new(Lang::Pt), Sensors::start(|| {}));
    let mut h = Harness::builder().with_size(vec2(1100.0, 760.0)).build_ui_state(
        |ui, (page, ready): &mut (super::page::Ssh, bool)| {
            if !std::mem::replace(ready, true) {
                egui_extras::install_image_loaders(ui.ctx());
                theme::install(ui.ctx());
                return;
            }
            page.show(ui, &mut Cx { t: &t, sensors: &sensors, go: &mut None });
        },
        (page, false),
    );
    let wait = |h: &mut Harness<_>, what: &str| {
        for _ in 0..400 {
            h.step();
            if h.query_all_by_label_contains(what).next().is_some() {
                return h.run_steps(3);
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        let seen: Vec<_> = h.root().children_recursive().filter_map(|n| n.accesskit_node().label()).collect();
        panic!("never on screen: {what}; there is {seen:?}");
    };
    wait(&mut h, "Conectar");
    h.get_by_label("Conectar").click();
    wait(&mut h, t.t("ssh.hk.unknownTitle"));
    assert!(l.env.vault().known_hosts.is_empty(), "not trusted before the click");
    h.get_by_label(t.t("ssh.hk.trust")).click();
    wait(&mut h, t.t("ssh.key.password"));
    h.event(eframe::egui::Event::Text("hunter2".into())); // goes to whatever has the keyboard, as with a person
    h.run_steps(2);
    let field = h.get_by_role(eframe::egui::accesskit::Role::PasswordInput);
    assert!(field.is_focused(), "{:?}", h.ctx.memory(|m| m.focused()));
    h.get_by_label(t.t("ssh.next")).click();
    wait(&mut h, "Arquivos");
    h.run_steps(5);
    h.event(eframe::egui::Event::Text("exit".into()));
    h.run_steps(3);
    std::thread::sleep(Duration::from_millis(200));
    h.run_steps(3);
    h.get_by_label("Arquivos").click();
    wait(&mut h, "notas.txt");
    h.get_by_label("notas.txt").click();
    h.run_steps(2);
    h.key_press_modifiers(Modifiers::NONE, Key::F4);
    wait(&mut h, t.t("ssh.ed.reload"));
    let asks = || dh_core::proc::busy().iter().any(|b| b.1.contains("unsaved text"));
    assert!(!asks(), "nothing was written yet");
    h.run_steps(3);
    h.get_by_role(eframe::egui::accesskit::Role::MultilineTextInput).focus();
    h.run_steps(2);
    h.event(eframe::egui::Event::Text("tres".into()));
    h.run_steps(2);
    assert!(asks(), "DarkHub asks before closing");
    h.get_by_label(t.t("ssh.save")).click();
    for _ in 0..200 {
        h.step();
        if !asks() {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(!asks() && std::fs::read_to_string(l.dir.join("srv/home/notas.txt")).unwrap().contains("tres"));
}

/// A password or a key that is typed, and then another kind is chosen: neither is shown, and neither is saved as the other.
#[test]
fn a_secret_does_not_change_its_kind() {
    use dh_core::i18n::{I18n, Lang};
    use dh_core::{Cx, Page, sensors::Sensors, theme};
    use eframe::egui::{accesskit::Role, vec2};
    use egui_kittest::{Harness, kittest::{NodeT, Queryable}};
    let d = std::env::temp_dir().join(format!("dh-ssh-kind-{}", std::process::id()));
    std::fs::create_dir_all(&d).unwrap();
    for lang in [Lang::Pt, Lang::En] {
        let mut page = super::page::Ssh::at(d.join("kind.json"), d.join("no-electron"));
        page.open_form(super::forms::Form::Key(Credential { kind: "password".into(), ..Default::default() }, String::new(), String::new()));
        let (t, sensors) = (I18n::new(lang), Sensors::start(|| {}));
        let words = t.clone();
        let mut h = Harness::builder().with_size(vec2(960.0, 600.0)).build_ui_state(
            move |ui, (page, ready): &mut (super::page::Ssh, bool)| {
                if !std::mem::replace(ready, true) {
                    egui_extras::install_image_loaders(ui.ctx());
                    theme::install(ui.ctx());
                    return;
                }
                page.show(ui, &mut Cx { t: &words, sensors: &sensors, go: &mut None });
            },
            (page, false),
        );
        for _ in 0..400 {
            h.step();
            if h.query_by_role(Role::PasswordInput).is_some() {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        h.run_steps(5);
        let has = |h: &Harness<_>, x: &str| h.root().children_recursive().any(|n| n.accesskit_node().value().is_some_and(|v| v.contains(x)));
        let to = |h: &mut Harness<_>, what: &str| {
            h.get_by_label(t.t(what)).click();
            h.run_steps(4);
        };
        h.get_by_role(Role::PasswordInput).focus();
        h.run_steps(2);
        h.event(eframe::egui::Event::Text("hunter2".into()));
        h.run_steps(2);
        to(&mut h, "ssh.key.kind.key");
        assert!(h.query_by_role(Role::MultilineTextInput).is_some() && !has(&h, "hunter2"), "the password can be read");
        h.get_by_role(Role::MultilineTextInput).focus();
        h.run_steps(2);
        h.event(eframe::egui::Event::Text("-----BEGIN".into()));
        h.run_steps(2);
        assert!(has(&h, "-----BEGIN"));
        to(&mut h, "ssh.key.kind.password");
        to(&mut h, "ssh.key.kind.key");
        assert!(!has(&h, "-----BEGIN"), "the key was in the field of the password");
    }
    std::fs::remove_dir_all(d).unwrap();
}

/// A server to look at the screen with: `DH_VAULT=<file>` gets a vault that leads to it, and it stays for `DH_SECS`.
/// `cargo test -p dh_network a_server_for_pictures -- --ignored`, then `DarkHub --shot ssh`.
#[tokio::test(flavor = "multi_thread")]
#[ignore]
async fn a_server_for_pictures() {
    let file = PathBuf::from(std::env::var_os("DH_VAULT").expect("where the vault goes"));
    let l = lab("pictures", false, None).await;
    l.person("hunter2");
    let home = l.dir.join("srv/home");
    for d in ["backups", "site", "logs"] {
        std::fs::create_dir(home.join(d)).unwrap();
    }
    for (n, size) in [("notas.txt", 0), ("deploy.sh", 812), ("backup-2026-12.tar.gz", 7_300_000), ("nginx.conf", 2_400), ("capa.png", 184_000), (".bashrc", 3_100)] {
        std::fs::write(home.join(n), if size == 0 { b"um\ndois\n".to_vec() } else { vec![b'a'; size] }).unwrap();
    }
    connect(&l.env, &l.host(), None).await.unwrap(); // its key is known from here on
    let known = l.env.vault().known_hosts.clone();
    _ = std::fs::remove_file(&file);
    Store::open(file.clone()).change(|v| {
        v.imported = true;
        v.known_hosts = known;
        v.groups = vec![Group { id: "g".into(), name: "Produção".into(), ..Default::default() }];
        v.put_host(Host { label: "Web".into(), os_icon: "ubuntu".into(), group_id: "g".into(), tags: vec!["nginx".into()], last_connected_at: (chrono::Utc::now() - chrono::Duration::hours(3)).to_rfc3339(), ..l.host() })?;
        v.remember("h", "hunter2")?;
        for (id, label, at, os, group, jump, days) in [("db", "Banco", "db.example.org", "debian", "g", "h", 2), ("nas", "NAS de casa", "192.0.2.20", "linux", "", "", 9), ("rt", "Roteador", "192.0.2.1", "network", "", "", 0), ("pi", "Raspberry da sala", "192.0.2.31", "raspberry", "", "", 40)] {
            let when = if days == 0 { String::new() } else { (chrono::Utc::now() - chrono::Duration::days(days)).to_rfc3339() };
            v.put_host(Host { id: id.into(), label: label.into(), hostname: at.into(), username: "eu".into(), os_icon: os.into(), group_id: group.into(), jump_host_id: jump.into(), last_connected_at: when, ..Default::default() })?;
        }
        v.put_credential(Credential { id: "k".into(), label: "Chave do notebook".into(), kind: "ssh_key".into(), ..Default::default() }, &new_key(false, "eu@notebook", "").unwrap(), "")?;
        v.put_credential(Credential { id: "p".into(), label: "Senha do NAS".into(), kind: "password".into(), username: "eu".into(), ..Default::default() }, "x", "")?;
        for (n, b, on) in [("Uso de disco", "df -h /", false), ("Atualizar pacotes", "sudo apt update\nsudo apt upgrade -y", false), ("Reiniciar serviço", "sudo systemctl restart {{servico}}", false), ("Espaço ao entrar", "free -h", true)] {
            v.put_snippet(Snippet { name: n.into(), body: b.into(), run_on_connect: on, ..Default::default() })?;
        }
        v.put_tunnel(Tunnel { label: "Postgres".into(), host_id: "h".into(), kind: "local".into(), bind_port: 45432, target_host: "127.0.0.1".into(), target_port: 5432, ..Default::default() })?;
        v.put_tunnel(Tunnel { label: "Navegar pela casa".into(), host_id: "nas".into(), kind: "dynamic".into(), bind_port: 45080, auto_start: false, ..Default::default() })
    }).unwrap();
    tokio::time::sleep(Duration::from_secs(std::env::var("DH_SECS").ok().and_then(|s| s.parse().ok()).unwrap_or(100))).await;
    _ = std::fs::remove_file(file);
}

/// Against the OpenSSH server of Windows: `DH_SSH_PASS` is the password of the local user `dhssh`.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "changes Windows: only in the test VM"]
async fn vm_windows_sshd() {
    dh_core::sys::only_in_vm();
    let pass: &'static str = std::env::var("DH_SSH_PASS").unwrap().leak();
    let l = lab("real", false, None).await; // only for its folder and vault
    let asked = l.person(pass);
    let host = Host { id: "w".into(), label: "win".into(), hostname: "127.0.0.1".into(), port: 22, username: "dhssh".into(), ..Default::default() };
    l.env.store.change(|v| v.put_host(host.clone())).unwrap();
    let link = Arc::new(connect(&l.env, &host, None).await.unwrap());
    println!("asked {:?}", lock(&asked).iter().map(|a| format!("{a:?}")).collect::<Vec<_>>());
    let (code, out, _) = link.exec("whoami", &[]).await.unwrap();
    println!("exec {code} {}", String::from_utf8_lossy(&out).trim());
    // files, both ways
    let r = Remote::open(link.clone()).await.unwrap();
    println!("home {}", r.home);
    let src = l.dir.join("src");
    std::fs::create_dir_all(src.join("sub/vazia")).unwrap();
    let big: Vec<u8> = (0..20_000_000u32).map(|i| (i * 7 % 251) as u8).collect();
    std::fs::write(src.join("sub/big.bin"), &big).unwrap();
    std::fs::write(src.join("ação.txt"), "um").unwrap();
    let there = join(&r.home, "up");
    if r.exists(&there).await.unwrap() { r.delete(&there).await.unwrap() }
    for (up, a, b) in [(true, src.clone(), there.clone()), (false, l.dir.join("back"), there.clone())] {
        let (t, at) = (Transfer::new(up, a, b, Policy::Fail), std::time::Instant::now());
        r.run(&t).await;
        println!("up={up} {:?} {:?}", lock(&t.status), at.elapsed());
        assert_eq!(*lock(&t.status), TStatus::Done);
    }
    assert!(std::fs::read(l.dir.join("back/sub/big.bin")).unwrap() == big && l.dir.join("back/sub/vazia").is_dir());
    let f = join(&there, "ação.txt");
    println!("list {:?}", r.list(&there).await.unwrap().iter().map(|e| e.name.clone()).collect::<Vec<_>>());
    let t = Transfer::new(true, src.join("sub/big.bin"), f.clone(), Policy::Overwrite);
    r.run(&t).await;
    println!("overwrite {:?} exists-rename {:?}", lock(&t.status), r.rename(&f, &join(&there, "sub")).await);
    r.rename(&f, &join(&there, "novo nome.txt")).await.unwrap();
    println!("chmod {:?}", r.chmod(&join(&there, "novo nome.txt"), "600").await);
    println!("denied {:?}", r.list("/C:/Windows/System32/config").await.err());
    r.touch(&join(&there, "t.txt")).await.unwrap();
    let mut x = r.read_text(&join(&there, "t.txt")).await.unwrap();
    x.text = "olá\n".into();
    let Saved::Ok(x) = r.save_text(&x, false).await.unwrap() else { panic!() };
    assert_eq!(r.read_text(&x.path).await.unwrap().text, "olá\n");
    // a new key, installed as a person would, is enough from now on
    let k = new_key(false, "dh", "frase").unwrap();
    l.env.store.change(|v| v.put_credential(Credential { id: "k".into(), label: "k".into(), kind: "ssh_key".into(), ..Default::default() }, &k, "frase")).unwrap();
    let dot = join(&r.home, ".ssh");
    if !r.exists(&dot).await.unwrap() { r.mkdir(&dot).await.unwrap() }
    let auth = join(&dot, "authorized_keys");
    if !r.exists(&auth).await.unwrap() { r.touch(&auth).await.unwrap() }
    let mut a = r.read_text(&auth).await.unwrap();
    a.text = format!("{}\n", l.env.vault().credential("k").unwrap().public_key);
    r.save_text(&a, true).await.unwrap();
    r.delete(&there).await.unwrap();
    lock(&asked).clear();
    let by_key = Host { credential_id: "k".into(), ..host.clone() };
    connect(&l.env, &by_key, None).await.unwrap();
    assert!(lock(&asked).is_empty(), "the key was enough: {:?}", lock(&asked));
    // terminal: a real console, its size and its end
    let s = Session::ssh(&l.env, by_key.clone());
    s.resize(30, 100);
    let screen = || lock(&s.s).p.screen().contents();
    until("the prompt", || screen().contains('>')).await;
    s.send("mode con & echo a%OS%b\r");
    until("the answer", || screen().contains("aWindows_NTb")).await;
    println!("terminal:\n{}", screen().lines().filter(|l| !l.trim().is_empty()).collect::<Vec<_>>().join("\n"));
    s.send("exit\r");
    until("the end", || !s.live()).await;
    println!("closed {:?}", s.status());
    // tunnels: here -> server -> its own port 22, and back
    l.env.store.change(|v| v.put_host(by_key.clone())).unwrap();
    for (kind, port) in [("local", 45122), ("remote", 45222), ("dynamic", 45322)] {
        let r = start_tunnel(&l.env, Tunnel { host_id: "w".into(), kind: kind.into(), bind_port: port, target_host: "127.0.0.1".into(), target_port: 22, ..Default::default() });
        until(kind, || *lock(&r.status) != TunStatus::Starting).await;
        assert!(*lock(&r.status) == TunStatus::Active, "{kind} {:?}", lock(&r.status));
        let mut c = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
        if kind == "dynamic" {
            c.write_all(&[5, 1, 0, 5, 1, 0, 1, 127, 0, 0, 1, 0, 22]).await.unwrap();
            c.read_exact(&mut [0; 12]).await.unwrap();
        }
        let mut b = [0; 15];
        c.read_exact(&mut b).await.unwrap();
        println!("{kind}: {}", String::from_utf8_lossy(&b));
        assert!(b.starts_with(b"SSH-2.0-OpenSSH"));
    }
    // the server gets another key: refused when nobody answers, and a person is told what it was
    let new = dh_core::proc::ps(r"Stop-Service sshd; Remove-Item C:\ProgramData\ssh\ssh_host_*; Start-Service sshd; (Get-Service sshd).Status", Duration::from_secs(60)).unwrap();
    println!("sshd {}", new.trim());
    println!("changed key: {:?}", connect(&Env { interactive: false, ..l.env.clone() }, &by_key, None).await.err().unwrap());
    lock(&asked).clear();
    connect(&l.env, &by_key, None).await.unwrap();
    assert!(matches!(&lock(&asked)[0], AskKind::HostKey { old: Some(_), .. }));
    println!("{:?}", lock(&asked)[0]);
    println!("wrong user: {:?}", connect(&Env { interactive: false, ..l.env.clone() }, &Host { username: "ninguem".into(), credential_id: String::new(), ..host }, None).await.err());
}
