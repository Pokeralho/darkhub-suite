//! Connections: login, host keys, jump hosts, terminal sessions, serial ports and tunnels.
use super::term::{Events, Strip};
use super::vault::*;
use crate::{Say, lock, say};
use dh_core::proc::Busy;
use russh::client::{self, AuthResult, Handle, KeyboardInteractiveAuthResponse as Kbd};
use russh::keys::{PrivateKeyWithHashAlg, PublicKeyOrCertificate, agent::AgentIdentity, agent::client::AgentClient};
use russh::{Channel, ChannelMsg, MethodKind, client::Msg};
use std::borrow::Cow;
use std::io::{Read, Write};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering::Relaxed};
use std::sync::{Arc, LazyLock, Mutex};
use std::time::Duration;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{mpsc, oneshot};

pub static RT: LazyLock<tokio::runtime::Runtime> = LazyLock::new(|| tokio::runtime::Builder::new_multi_thread().worker_threads(2).enable_all().build().expect("the connection threads start"));

pub fn text(e: impl std::fmt::Display) -> Say {
    e.to_string().into()
}

/// Why the two did not get to talk, before any password.
fn greeting(e: russh::Error) -> Say {
    use russh::Error::*;
    match e {
        // a site or a game server at that port hangs up as soon as it reads something that it does not know
        Version | Disconnect | HUP | SendError => say!("O servidor fechou a conexão antes do login. Confira a porta. Se ela está certa, ele pode ter bloqueado este PC por um tempo ou estar com conexões demais.", "The server closed the connection before the login. Check the port. If it is right, the server may have blocked this PC for a while or have too many connections."),
        NoCommonAlgo { theirs, .. } => say!("Este servidor só aceita uma criptografia que o DarkHub não usa: {}. Atualize o SSH do servidor.", "This server only accepts an encryption that DarkHub does not use: {}. Update the SSH of the server.", theirs.join(", ")),
        ConnectionTimeout | KeepaliveTimeout | InactivityTimeout => say!("O servidor parou de responder.", "The server stopped answering."),
        IO(e) => say!("A conexão caiu antes do login: {}", "The connection dropped before the login: {}", crate::downloads::words(&e)),
        e => text(e),
    }
}

/// A question for the person, asked by a connection that waits for the answer.
pub struct Ask {
    pub id: u64,
    pub kind: AskKind,
    pub reply: oneshot::Sender<Option<Vec<String>>>,
}
#[derive(Clone, Debug)]
pub enum AskKind {
    /// `old`: the fingerprint trusted before, when the key changed.
    HostKey { host: String, kind: String, fingerprint: String, old: Option<String> },
    /// `wrong`: the one just typed was refused. `keep`: it can be saved with the server; a second answer says yes to that.
    Password { host: String, wrong: bool, keep: bool },
    /// Login questions from the server (2FA codes...). The flag says if the answer may be shown.
    Form { host: String, text: String, fields: Vec<(String, bool)> },
}

/// What a connection needs from the page.
#[derive(Clone)]
pub struct Env {
    pub store: Arc<Store>,
    pub asks: Arc<Mutex<Vec<Ask>>>,
    pub wake: Arc<dyn Fn() + Send + Sync>,
    pub logs: PathBuf,
    /// False: nobody is there to answer, so an unknown server is refused.
    pub interactive: bool,
}

/// While a connection is up, DarkHub asks before it closes, if the person wants that question.
#[derive(Clone)]
pub struct Keep(Arc<Mutex<(bool, Option<Busy>)>>, fn() -> Busy);
impl Keep {
    fn new(on: bool, what: fn() -> Busy) -> Self {
        let k = Self(Arc::new(Mutex::new((true, None))), what);
        k.set(on);
        k
    }
    /// The setting changed.
    pub fn set(&self, on: bool) {
        let mut k = lock(&self.0);
        k.1 = (k.0 && on).then(self.1);
    }
    fn end(&self) {
        *lock(&self.0) = (false, None);
    }
}

impl Env {
    pub fn vault(&self) -> Arc<Vault> {
        self.store.vault()
    }
    async fn ask(&self, kind: AskKind, limit: Duration) -> Option<Vec<String>> {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        if !self.interactive {
            return None;
        }
        let (tx, rx) = oneshot::channel();
        let id = NEXT.fetch_add(1, Relaxed);
        lock(&self.asks).push(Ask { id, kind, reply: tx });
        (self.wake)();
        let r = tokio::time::timeout(limit, rx).await;
        lock(&self.asks).retain(|a| a.id != id);
        (self.wake)();
        r.ok()?.ok()?
    }
    /// Gives up after `secs` of silence from the server; the time a person takes to answer does not count.
    async fn limited<T>(&self, secs: u64, what: impl Future<Output = Result<T, Say>>) -> Result<T, Say> {
        tokio::pin!(what);
        let mut left = secs * 4;
        loop {
            tokio::select! {
                r = &mut what => return r,
                _ = tokio::time::sleep(Duration::from_millis(250)) => if lock(&self.asks).is_empty() { left -= 1; }
            }
            if left == 0 {
                return Err(say!("O servidor não respondeu em {} s.", "The server did not answer in {} s.", secs));
            }
        }
    }
}

pub struct Client {
    env: Env,
    host: String,
    port: u16,
    refused: Arc<Mutex<Option<Say>>>,
    remote: Option<Arc<Flow>>,
    agent: bool,
    /// What the server calls itself.
    said: Arc<Mutex<String>>,
}

const AGENT: &str = r"\\.\pipe\openssh-ssh-agent";

impl client::Handler for Client {
    type Error = russh::Error;

    /// A changed key is never accepted without a clear yes from the person, and never when nobody is there.
    async fn check_server_key(&mut self, key: &PublicKeyOrCertificate) -> Result<bool, Self::Error> {
        let key = key.public_key();
        let (fp, kind) = (fingerprint(&key), key.algorithm().to_string());
        let old = self.env.vault().known(&self.host, self.port).cloned();
        let host = format!("{}:{}", self.host, self.port);
        let same = old.as_ref().is_some_and(|k| k.fingerprint_sha256 == fp);
        if !same {
            let q = AskKind::HostKey { host, kind: kind.clone(), fingerprint: fp.clone(), old: old.as_ref().map(|k| k.fingerprint_sha256.clone()) };
            if self.env.ask(q, Duration::from_secs(60)).await.is_none() {
                *lock(&self.refused) = Some(if old.is_some() { say!("A chave deste servidor mudou e não foi aceita: conexão cancelada.", "This server's key changed and was not accepted: connection cancelled.") } else { say!("Chave do servidor não confiada: conexão cancelada.", "Server key not trusted: connection cancelled.") });
                return Ok(false);
            }
        }
        let trusted_at = old.filter(|_| same).map_or_else(now, |k| k.trusted_at);
        let k = Known { hostname: self.host.clone(), port: self.port, key_type: kind, fingerprint_sha256: fp, trusted_at, last_seen_at: now() };
        let saved = self.env.store.change(|v| {
            v.trust(k);
            Ok(())
        });
        // a key that could not be remembered would be asked again with no way to notice a change
        if let (false, Err(e)) = (same, saved) {
            *lock(&self.refused) = Some(e);
            return Ok(false);
        }
        Ok(true)
    }

    async fn kex_done(&mut self, _: Option<&[u8]>, _: &russh::Names, s: &mut client::Session) -> Result<(), Self::Error> {
        *lock(&self.said) = String::from_utf8_lossy(s.remote_sshid()).into_owned();
        Ok(())
    }

    async fn server_channel_open_forwarded_tcpip(&mut self, channel: Channel<Msg>, _: &str, _: u32, _: &str, _: u32, reply: client::ChannelOpenHandle, _: &mut client::Session) -> Result<(), Self::Error> {
        // Only a remote tunnel that is running may open connections on this PC.
        let Some(f) = self.remote.clone() else {
            reply.reject(russh::ChannelOpenFailure::AdministrativelyProhibited).await;
            return Ok(());
        };
        tokio::spawn(async move {
            match TcpStream::connect((bare(&f.target.0), f.target.1)).await {
                Ok(s) => {
                    reply.accept().await;
                    f.pipe(s, channel.into_stream()).await;
                }
                Err(e) => {
                    f.fail(say!("Nada atendeu em {}:{} neste PC: {}", "Nothing answered at {}:{} on this PC: {}", f.target.0, f.target.1, e));
                    reply.reject(russh::ChannelOpenFailure::ConnectFailed).await
                }
            }
        });
        Ok(())
    }

    async fn server_channel_open_agent_forward(&mut self, channel: Channel<Msg>, reply: client::ChannelOpenHandle, _: &mut client::Session) -> Result<(), Self::Error> {
        let pipe = if self.agent { tokio::net::windows::named_pipe::ClientOptions::new().open(AGENT).ok() } else { None };
        let Some(mut pipe) = pipe else {
            reply.reject(russh::ChannelOpenFailure::AdministrativelyProhibited).await;
            return Ok(());
        };
        reply.accept().await;
        tokio::spawn(async move { tokio::io::copy_bidirectional(&mut channel.into_stream(), &mut pipe).await });
        Ok(())
    }
}

pub fn bare(h: &str) -> &str {
    h.trim_start_matches('[').trim_end_matches(']')
}

/// An authenticated connection. Dropping it closes the server and the jump hosts before it.
pub struct Link {
    pub h: Handle<Client>,
    jumps: Vec<Handle<Client>>,
    pub host: Host,
    /// The password that worked, only in memory: sudo may need it.
    pub password: Option<String>,
}
impl Link {
    pub fn closed(&self) -> bool {
        self.h.is_closed() || self.jumps.iter().any(|j| j.is_closed())
    }
    /// Runs a command, optionally writing to it. Returns the exit code, the output and the errors.
    pub async fn exec(&self, cmd: &str, input: &[u8]) -> Result<(u32, Vec<u8>, String), Say> {
        let mut c = self.h.channel_open_session().await.map_err(text)?;
        c.exec(true, cmd).await.map_err(text)?;
        if !input.is_empty() {
            c.data_bytes(input.to_vec()).await.map_err(text)?;
        }
        c.eof().await.map_err(text)?;
        let (mut code, mut out, mut err) = (None, vec![], vec![]);
        while let Some(m) = c.wait().await {
            match m {
                ChannelMsg::Data { data } if out.len() < 8 << 20 => out.extend_from_slice(&data),
                ChannelMsg::ExtendedData { data, .. } if err.len() < 1 << 20 => err.extend_from_slice(&data),
                ChannelMsg::ExitStatus { exit_status } => code = Some(exit_status),
                ChannelMsg::Failure => return Err(say!("O servidor recusou executar o comando.", "The server refused to run the command.")),
                _ => {}
            }
        }
        Ok((code.unwrap_or(255), out, String::from_utf8_lossy(&err).trim().to_string()))
    }
}

fn config(h: &Host, known: Option<&Known>) -> client::Config {
    let mut p = russh::Preferred::DEFAULT.clone();
    // The trusted key's type first: a server with several keys must not look like one whose key changed.
    if let Some(k) = known {
        let rsa = k.key_type.contains("rsa");
        p.key.to_mut().sort_by_key(|a| !(a.to_string() == k.key_type || rsa && a.to_string().contains("rsa")));
    }
    // Old routers and switches only know these; they come after every modern option.
    use russh::{cipher::*, kex::*, mac::*};
    p.kex.to_mut().extend([DH_G14_SHA1, DH_GEX_SHA1, DH_G1_SHA1].iter().filter(|k| !russh::Preferred::DEFAULT.kex.contains(k)));
    p.cipher.to_mut().extend([AES_256_CBC, AES_128_CBC].iter().filter(|k| !russh::Preferred::DEFAULT.cipher.contains(k)));
    p.mac.to_mut().extend([HMAC_SHA1_ETM, HMAC_SHA1].iter().filter(|k| !russh::Preferred::DEFAULT.mac.contains(k)));
    client::Config {
        client_id: russh::SshId::Standard(Cow::Borrowed("SSH-2.0-DarkHub")),
        preferred: p,
        keepalive_interval: (h.keepalive_interval_ms > 0).then(|| Duration::from_millis(h.keepalive_interval_ms.max(1000).into())),
        keepalive_max: 3,
        nodelay: true,
        ..Default::default()
    }
}

pub async fn connect(env: &Env, host: &Host, remote: Option<Arc<Flow>>) -> Result<Link, Say> {
    let v = env.vault();
    let route = v.route(host)?;
    let mut done: Vec<Handle<Client>> = vec![];
    let mut password = None;
    let said = Arc::new(Mutex::new(String::new()));
    let last = route.len() - 1;
    for (i, h) in route.iter().enumerate() {
        let refused = Arc::new(Mutex::new(None));
        let c = Client { env: env.clone(), host: h.hostname.clone(), port: h.port, refused: refused.clone(), remote: remote.clone().filter(|_| i == last), agent: i == last && h.agent_forward, said: said.clone() };
        let cfg = Arc::new(config(h, v.known(&h.hostname, h.port)));
        let r = match done.last() {
            None => {
                let s = env.limited(20, async { TcpStream::connect((bare(&h.hostname), h.port)).await.map_err(|e| say!("Não foi possível alcançar {}:{}: {}", "Could not reach {}:{}: {}", h.hostname, h.port, crate::downloads::words(&e))) }).await?;
                let _ = s.set_nodelay(true);
                env.limited(25, async { client::connect_stream(cfg, s, c).await.map_err(greeting) }).await
            }
            Some(j) => {
                env.limited(25, async {
                    let s = j.channel_open_direct_tcpip(bare(&h.hostname), h.port.into(), "127.0.0.1", 0).await;
                    let s = s.map_err(|e| say!("O jump host não alcançou {}:{}: {}", "The jump host could not reach {}:{}: {}", h.hostname, h.port, e))?;
                    client::connect_stream(cfg, s.into_stream(), c).await.map_err(greeting)
                })
                .await
            }
        };
        let mut handle = r.map_err(|e| lock(&refused).take().unwrap_or(e))?;
        password = env.limited(25, login(env, &v, h, &mut handle)).await?;
        done.push(handle);
    }
    let h = done.pop().expect("the route has at least the host");
    if v.host(&host.id).is_some() {
        // only the date in the list; the connection does not depend on it
        let os = super::look::system(&lock(&said));
        let _ = env.store.change(|v| {
            for x in v.hosts.iter_mut().filter(|x| x.id == host.id) {
                x.last_connected_at = now();
                if let Some(os) = os.filter(|_| super::look::vague(&x.os_icon)) {
                    x.os_icon = os.into();
                }
            }
            Ok(())
        });
    }
    Ok(Link { h, jumps: done, host: host.clone(), password })
}

/// The signature for RSA keys that this server accepts.
async fn rsa(c: &Handle<Client>) -> Option<russh::keys::HashAlg> {
    c.best_supported_rsa_hash().await.ok().flatten().flatten()
}

/// Key or agent first, then password, then the server's own questions, as far as the server asks (2FA).
async fn login(env: &Env, v: &Vault, h: &Host, c: &mut Handle<Client>) -> Result<Option<String>, Say> {
    let denied = || say!("Falha de autenticação: confira usuário, senha ou chave.", "Authentication failed: check the user, password or key.");
    // with nobody to ask, no answer is the lack of a password
    let unanswered = || if env.interactive { say!("Conexão cancelada: a senha ou o código não foi informado.", "Connection cancelled: the password or code was not given.") } else { denied() };
    let cred = v.credential(&h.credential_id);
    let user = cred.map(|c| c.username.clone()).filter(|u| !u.is_empty()).unwrap_or(h.username.clone());
    let name = format!("{user}@{}", h.hostname);
    let mut left = match c.authenticate_none(&user).await.map_err(text)? {
        AuthResult::Success => return Ok(None),
        AuthResult::Failure { remaining_methods, .. } => remaining_methods,
    };
    macro_rules! next {
        ($r:expr) => {
            match $r {
                AuthResult::Success => return Ok(None),
                AuthResult::Failure { remaining_methods, partial_success } => {
                    left = remaining_methods;
                    partial_success
                }
            }
        };
    }
    match cred.map(|c| c.kind.as_str()) {
        Some("ssh_key") => {
            let cr = cred.expect("matched");
            let k = Arc::new(read_key(&unseal(&cr.secret)?, &unseal(&cr.passphrase)?)?);
            let hash = if k.algorithm().is_rsa() { rsa(c).await } else { None };
            next!(c.authenticate_publickey(&user, PrivateKeyWithHashAlg::new(k, hash)).await.map_err(text)?);
        }
        Some("agent") => {
            let e = |e| say!("O agente SSH do Windows (ssh-agent) não respondeu: {}", "The Windows SSH agent (ssh-agent) did not answer: {}", e);
            let mut a = AgentClient::connect_named_pipe(AGENT).await.map_err(e)?;
            let keys = a.request_identities().await.map_err(e)?;
            if keys.is_empty() {
                return Err(say!("O agente SSH não tem nenhuma chave carregada (ssh-add).", "The SSH agent has no key loaded (ssh-add)."));
            }
            for k in keys {
                let AgentIdentity::PublicKey { key, .. } = k else { continue };
                let hash = if key.algorithm().is_rsa() { rsa(c).await } else { None };
                if next!(c.authenticate_publickey_with(&user, key, hash, &mut a).await.map_err(|e| Say::from(format!("{e:?}")))?) {
                    break;
                }
            }
        }
        _ => {}
    }
    let mut saved = match cred {
        Some(c) if c.kind == "password" => Some(unseal(&c.secret)?),
        _ => None,
    };
    let had = saved.is_some();
    let (mut used, mut keep) = (None, false);
    if left.contains(&MethodKind::Password) {
        for _ in 0..3 {
            let p = match saved.take() {
                Some(p) => p,
                None if had && used.is_some() => break, // the saved one is wrong: say so instead of trying others
                None => {
                    let can = v.host(&h.id).is_some_and(|h| h.credential_id.is_empty());
                    let mut a = env.ask(AskKind::Password { host: name.clone(), wrong: used.is_some(), keep: can }, Duration::from_secs(120)).await.ok_or_else(unanswered)?;
                    keep = can && a.len() > 1;
                    a.truncate(1);
                    a.pop().ok_or_else(unanswered)?
                }
            };
            used = Some(p.clone());
            match c.authenticate_password(&user, p.clone()).await.map_err(text)? {
                AuthResult::Success => {
                    if keep {
                        // if it cannot be saved, it is only asked again the next time
                        let _ = env.store.change(|v| v.remember(&h.id, &p));
                    }
                    return Ok(used);
                }
                AuthResult::Failure { remaining_methods, partial_success } => {
                    left = remaining_methods;
                    if partial_success || !left.contains(&MethodKind::Password) {
                        break;
                    }
                }
            }
        }
    }
    let pass = saved.clone().or(used);
    let mut auto = saved; // already used as a password: then the server's question is about something else
    if left.contains(&MethodKind::KeyboardInteractive) {
        let mut r = c.authenticate_keyboard_interactive_start(&user, None::<String>).await.map_err(text)?;
        loop {
            r = match r {
                Kbd::Success => return Ok(pass),
                Kbd::Failure { .. } => return Err(denied()),
                Kbd::InfoRequest { name: title, instructions, prompts } => {
                    let a = if prompts.is_empty() {
                        vec![]
                    } else if let (1, false, Some(p)) = (prompts.len(), prompts[0].echo, auto.take()) {
                        vec![p] // one hidden question is the password, once; the next one is a code
                    } else {
                        let fields = prompts.into_iter().map(|p| (p.prompt, p.echo)).collect();
                        env.ask(AskKind::Form { host: name.clone(), text: format!("{title}\n{instructions}").trim().into(), fields }, Duration::from_secs(120)).await.ok_or_else(unanswered)?
                    };
                    c.authenticate_keyboard_interactive_respond(a).await.map_err(text)?
                }
            };
        }
    }
    Err(denied())
}

// Terminal sessions

pub enum Cmd {
    Data(Vec<u8>),
    Size(u16, u16),
    Break,
    Close,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Status {
    Connecting,
    Open,
    Closed(Option<Say>),
}

pub struct State {
    pub p: vt100::Parser<Events>,
    pub status: Status,
    pub log: Option<PathBuf>,
    /// Lines that left the screen upwards since the start, so that a view of the history can stay on its line.
    pub scrolled: usize,
}
impl State {
    pub fn print(&mut self, b: &[u8]) {
        let s = self.p.screen_mut();
        // the parser moves an offset that is not zero along with the lines, also when the history is full
        s.set_scrollback(1);
        let (from, had) = (s.scrollback(), s.scrollback_len());
        self.p.process(b);
        let s = self.p.screen_mut();
        self.scrolled += if from == 1 { s.scrollback().saturating_sub(1) } else { s.scrollback_len().saturating_sub(had) };
        s.set_scrollback(0);
    }
}

/// A terminal: a remote shell or a serial port.
pub struct Session {
    pub title: String,
    pub host: Option<Host>,
    pub serial: Option<Serial>,
    pub s: Arc<Mutex<State>>,
    tx: mpsc::UnboundedSender<Cmd>,
    pub link: Arc<Mutex<Option<Arc<Link>>>>,
    pub keep: Keep,
}

impl Drop for Session {
    fn drop(&mut self) {
        let _ = self.tx.send(Cmd::Close);
        self.keep.end();
    }
}

struct Out {
    env: Env,
    s: Arc<Mutex<State>>,
    tx: mpsc::UnboundedSender<Cmd>,
    dec: encoding_rs::Decoder,
    log: Option<(std::fs::File, Strip)>,
}
impl Out {
    fn feed(&mut self, b: &[u8]) {
        let mut t = String::with_capacity(b.len() * 3 + 16);
        let _ = self.dec.decode_to_string(b, &mut t, false);
        let reply = {
            let mut s = lock(&self.s);
            s.print(t.as_bytes());
            std::mem::take(&mut s.p.callbacks_mut().reply)
        };
        if !reply.is_empty() {
            let _ = self.tx.send(Cmd::Data(reply));
        }
        if let Some((f, strip)) = &mut self.log
            && let Err(e) = f.write_all(strip.run(&t).as_bytes())
        {
            self.note(&text(format!("log: {e}")));
            self.log = None;
        }
        (self.env.wake)();
    }
    fn note(&self, t: &Say) {
        let t = if crate::lang() == dh_core::i18n::Lang::Pt { &t.pt } else { &t.en };
        lock(&self.s).print(format!("\r\n\x1b[33m{t}\x1b[0m\r\n").as_bytes());
    }
}

impl Session {
    fn new(title: String, set: &TermSettings) -> (Self, mpsc::UnboundedReceiver<Cmd>) {
        let (tx, rx) = mpsc::unbounded_channel();
        let p = vt100::Parser::new_with_callbacks(24.try_into().expect("not zero"), 80.try_into().expect("not zero"), set.scrollback.clamp(500, 200_000), Events::default());
        (Self { title, host: None, serial: None, s: Arc::new(Mutex::new(State { p, status: Status::Connecting, log: None, scrolled: 0 })), tx, link: Default::default(), keep: Keep::new(set.confirm_close, || Busy::new("sessões de terminal abertas", "open terminal sessions")) }, rx)
    }

    pub fn ssh(env: &Env, host: Host) -> Self {
        let v = env.vault();
        let set = &v.settings.terminal;
        let (mut me, mut rx) = Self::new(host.label.clone(), set);
        me.host = Some(host.clone());
        let (env, s, tx, slot, keep, log_all) = (env.clone(), me.s.clone(), me.tx.clone(), me.link.clone(), me.keep.clone(), set.log_by_default);
        RT.spawn(async move {
            // closing the tab while it connects must cancel the connection
            let mut early = vec![];
            let link = {
                let c = connect(&env, &host, None);
                tokio::pin!(c);
                loop {
                    tokio::select! {
                        r = &mut c => break Some(r),
                        m = rx.recv() => match m { None | Some(Cmd::Close) => break None, Some(m) => early.push(m) },
                    }
                }
            };
            let Some(link) = link else { return };
            let started = now();
            let log = (host.log_session || log_all).then(|| open_log(&env.logs, &host.label));
            let r = match link {
                Err(e) => Err(e),
                Ok(l) => {
                    let l = Arc::new(l);
                    *lock(&slot) = Some(l.clone());
                    let enc = encoding_rs::Encoding::for_label(host.charset.as_bytes()).unwrap_or(encoding_rs::UTF_8);
                    let mut out = Out { env: env.clone(), s: s.clone(), tx: tx.clone(), dec: enc.new_decoder_without_bom_handling(), log: None };
                    match &log {
                        Some(Ok((p, f))) => {
                            lock(&s).log = Some(p.clone());
                            out.log = f.try_clone().ok().map(|f| (f, Strip::default()));
                        }
                        Some(Err(e)) => out.note(&text(format!("log: {e}"))),
                        None => {}
                    }
                    let v = env.vault();
                    for x in v.snippets.iter().filter(|x| x.run_on_connect || x.id == host.startup_snippet_id) {
                        // nobody is there to fill it in: `rm -rf {{folder}}/*` must never run with nothing in it
                        let empty = x.unset();
                        match render(x, &[]) {
                            _ if !empty.is_empty() => out.note(&say!("O comando salvo \"{}\" não foi executado: falta o valor padrão de {}.", "The saved command \"{}\" did not run: {} has no default value.", x.name, empty.join(", "))),
                            Ok(b) => early.push(Cmd::Data(b)),
                            Err(e) => out.note(&e),
                        }
                    }
                    let r = shell(&l, &mut out, &mut rx, early, enc).await;
                    *lock(&slot) = None;
                    r
                }
            };
            let entry = Log {
                host: format!("{}@{}:{}", host.username, host.hostname, host.port),
                started_at: started,
                ended_at: now(),
                error: r.as_ref().err().map(|e| if crate::lang() == dh_core::i18n::Lang::Pt { e.pt.clone() } else { e.en.clone() }).unwrap_or_default(),
                log_file_path: lock(&s).log.as_ref().map(|p| p.display().to_string()).unwrap_or_default(),
            };
            let _ = env.store.change(|v| {
                v.session_logs.insert(0, entry);
                v.session_logs.truncate(500);
                Ok(())
            });
            lock(&s).status = Status::Closed(r.err());
            keep.end();
            (env.wake)();
        });
        me
    }

    pub fn serial(env: &Env, cfg: Serial) -> Self {
        let (mut me, mut rx) = Self::new(cfg.port.clone(), &env.vault().settings.terminal);
        me.serial = Some(cfg.clone());
        let (env, s, tx, keep) = (env.clone(), me.s.clone(), me.tx.clone(), me.keep.clone());
        std::thread::spawn(move || {
            let mut go = || -> Result<(), Say> {
                let mut port = cfg.open()?;
                lock(&s).status = Status::Open;
                (env.wake)();
                let mut out = Out { env: env.clone(), s: s.clone(), tx: tx.clone(), dec: encoding_rs::UTF_8.new_decoder_without_bom_handling(), log: None };
                let mut b = [0; 4096];
                let mut waiting = vec![];
                loop {
                    loop {
                        match rx.try_recv() {
                            Ok(Cmd::Data(d)) => {
                                let d = cfg.outgoing(&d);
                                if cfg.echo {
                                    out.feed(&d);
                                }
                                waiting.extend(d);
                            }
                            Ok(Cmd::Break) => {
                                use serialport::SerialPort;
                                port.set_break().map_err(text)?;
                                std::thread::sleep(Duration::from_millis(250));
                                port.clear_break().map_err(text)?;
                            }
                            Ok(Cmd::Size(..)) => {}
                            Err(mpsc::error::TryRecvError::Empty) => break,
                            Ok(Cmd::Close) | Err(_) => return Ok(()),
                        }
                    }
                    push(&mut port, &mut waiting)?;
                    match port.read(&mut b) {
                        Ok(0) => {}
                        Ok(n) => out.feed(&b[..n]),
                        Err(e) if matches!(e.kind(), std::io::ErrorKind::TimedOut | std::io::ErrorKind::WouldBlock) => {}
                        Err(e) => return Err(e.into()),
                    }
                }
            };
            let r = go();
            lock(&s).status = Status::Closed(r.err());
            keep.end();
            (env.wake)();
        });
        me
    }

    pub fn send(&self, d: impl Into<Vec<u8>>) {
        let _ = self.tx.send(Cmd::Data(d.into()));
    }
    pub fn send_break(&self) {
        let _ = self.tx.send(Cmd::Break);
    }
    pub fn resize(&self, rows: u16, cols: u16) {
        let mut s = lock(&self.s);
        if let (Ok(r), Ok(c)) = (rows.try_into(), cols.try_into())
            && s.p.screen().size() != (r, c)
        {
            s.p.set_size(r, c);
            let _ = self.tx.send(Cmd::Size(rows, cols));
        }
    }
    pub fn status(&self) -> Status {
        lock(&self.s).status.clone()
    }
    pub fn live(&self) -> bool {
        !matches!(self.status(), Status::Closed(_))
    }
}

fn open_log(dir: &std::path::Path, label: &str) -> std::io::Result<(PathBuf, std::fs::File)> {
    std::fs::create_dir_all(dir)?;
    let name: String = label.chars().map(|c| if c.is_alphanumeric() || "-_".contains(c) { c } else { '_' }).take(60).collect();
    let p = dir.join(format!("{}-{name}-{}.log", chrono::Local::now().format("%Y%m%d-%H%M%S"), &new_id()[..4]));
    Ok((p.clone(), std::fs::File::create_new(&p)?))
}

async fn shell(l: &Link, out: &mut Out, rx: &mut mpsc::UnboundedReceiver<Cmd>, early: Vec<Cmd>, enc: &'static encoding_rs::Encoding) -> Result<(), Say> {
    let ch = l.h.channel_open_session().await.map_err(text)?;
    if l.host.agent_forward {
        ch.agent_forward(false).await.map_err(text)?;
    }
    let (r, c) = lock(&out.s).p.screen().size();
    ch.request_pty(false, "xterm-256color", c.get().into(), r.get().into(), 0, 0, &[]).await.map_err(text)?;
    ch.request_shell(true).await.map_err(text)?;
    lock(&out.s).status = Status::Open;
    (out.env.wake)();
    let (mut r, w) = ch.split();
    // Writing waits for the server's window; reading must go on meanwhile or both sides would stop.
    let write = async {
        let mut early = early.into_iter();
        loop {
            let m = match early.next() {
                Some(m) => Some(m),
                None => rx.recv().await,
            };
            match m {
                Some(Cmd::Data(d)) if enc != encoding_rs::UTF_8 => w.data_bytes(enc.encode(&String::from_utf8_lossy(&d)).0.into_owned()).await.map_err(text)?,
                Some(Cmd::Data(d)) => w.data_bytes(d).await.map_err(text)?,
                Some(Cmd::Size(r, c)) => w.window_change(c.into(), r.into(), 0, 0).await.map_err(text)?,
                Some(Cmd::Break) => {}
                Some(Cmd::Close) | None => {
                    let _ = w.close().await;
                    return Ok::<_, Say>(());
                }
            }
        }
    };
    let read = async {
        let mut ended = false;
        while let Some(m) = r.wait().await {
            match m {
                ChannelMsg::Data { data } | ChannelMsg::ExtendedData { data, .. } => out.feed(&data),
                ChannelMsg::ExitStatus { .. } | ChannelMsg::ExitSignal { .. } | ChannelMsg::Eof => ended = true,
                ChannelMsg::Failure => return Err(say!("O servidor recusou abrir um terminal.", "The server refused to open a terminal.")),
                ChannelMsg::Close => return Ok(()),
                _ => {}
            }
        }
        if ended { Ok(()) } else { Err(say!("A conexão caiu.", "The connection dropped.")) }
    };
    tokio::select! { r = read => r, r = write => r }
}

// Serial ports

/// Writes what the device takes now. The rest waits: flow control may hold it for as long as the device wants.
fn push(w: &mut impl Write, waiting: &mut Vec<u8>) -> std::io::Result<()> {
    if waiting.is_empty() {
        return Ok(());
    }
    match w.write(&waiting[..waiting.len().min(1024)]) {
        Ok(n) => _ = waiting.drain(..n),
        Err(e) if matches!(e.kind(), std::io::ErrorKind::TimedOut | std::io::ErrorKind::WouldBlock) => {}
        Err(e) => return Err(e),
    }
    Ok(())
}

#[derive(Clone, Debug, PartialEq)]
pub struct Serial {
    pub port: String,
    pub baud: u32,
    pub data_bits: u8,
    /// none, odd, even, mark, space
    pub parity: u8,
    /// 1, 1.5, 2 as 0, 1, 2 (the values Windows uses)
    pub stop: u8,
    /// none, XON/XOFF, RTS/CTS
    pub flow: u8,
    pub newline: &'static str,
    pub echo: bool,
}
impl Default for Serial {
    fn default() -> Self {
        Self { port: String::new(), baud: 115200, data_bits: 8, parity: 0, stop: 0, flow: 0, newline: "\r", echo: false }
    }
}
impl Serial {
    fn outgoing(&self, d: &[u8]) -> Vec<u8> {
        if self.newline == "\r" { d.to_vec() } else { d.iter().flat_map(|b| if *b == b'\r' { self.newline.as_bytes().to_vec() } else { vec![*b] }).collect() }
    }
    fn open(&self) -> Result<serialport::COMPort, Say> {
        use serialport::FlowControl::*;
        use std::os::windows::io::AsRawHandle;
        use windows::Win32::{Devices::Communication::*, Foundation::HANDLE};
        let e = |e: &dyn std::fmt::Display| say!("A porta {} não abriu (está em uso por outro programa?): {}", "Port {} did not open (is another program using it?): {}", self.port, e);
        let b = serialport::new(&self.port, self.baud).flow_control([None, Software, Hardware][usize::from(self.flow).min(2)]).timeout(Duration::from_millis(20));
        let p = b.open_native().map_err(|x| e(&x))?;
        // straight to Windows: the crate has no mark/space parity nor 1.5 stop bits
        unsafe {
            let h = HANDLE(p.as_raw_handle());
            let mut d = DCB { DCBlength: size_of::<DCB>() as u32, ..Default::default() };
            GetCommState(h, &mut d).map_err(|x| e(&x))?;
            d.ByteSize = self.data_bits.clamp(5, 8);
            d.Parity = DCB_PARITY(self.parity);
            d.StopBits = DCB_STOP_BITS(self.stop);
            SetCommState(h, &d).map_err(|x| e(&x))?;
        }
        Ok(p)
    }
    /// COM ports and their names.
    pub fn ports() -> Vec<(String, String)> {
        let l = serialport::available_ports().unwrap_or_default();
        l.into_iter()
            .map(|p| {
                let n = match p.port_type {
                    serialport::SerialPortType::UsbPort(u) => u.product.unwrap_or("USB".into()),
                    serialport::SerialPortType::BluetoothPort => "Bluetooth".into(),
                    _ => String::new(),
                };
                (p.port_name, n)
            })
            .collect()
    }
}

// Tunnels

#[derive(Default)]
pub struct Flow {
    pub target: (String, u16),
    /// This PC to the server and back.
    pub up: AtomicU64,
    pub down: AtomicU64,
    pub open: AtomicUsize,
    /// Why the last connection through it did not work; gone when one works.
    pub last: Mutex<Option<Say>>,
}
impl Flow {
    fn fail(&self, e: Say) {
        *lock(&self.last) = Some(e);
    }
    /// Joins a program of this PC to the server until both sides end or one fails.
    async fn pipe(&self, a: impl AsyncRead + AsyncWrite + Unpin, b: impl AsyncRead + AsyncWrite + Unpin) {
        async fn one(mut r: impl AsyncRead + Unpin, mut w: impl AsyncWrite + Unpin, n: &AtomicU64) -> std::io::Result<()> {
            let mut b = vec![0; 1 << 15];
            loop {
                let k = r.read(&mut b).await?;
                if k == 0 {
                    return w.shutdown().await;
                }
                w.write_all(&b[..k]).await?;
                n.fetch_add(k as u64, Relaxed);
            }
        }
        struct Open<'a>(&'a AtomicUsize);
        impl Drop for Open<'_> {
            fn drop(&mut self) {
                self.0.fetch_sub(1, Relaxed);
            }
        }
        *lock(&self.last) = None;
        self.open.fetch_add(1, Relaxed);
        let _open = Open(&self.open);
        let ((ar, aw), (br, bw)) = (tokio::io::split(a), tokio::io::split(b));
        let _ = tokio::try_join!(one(ar, bw, &self.up), one(br, aw, &self.down));
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum TunStatus {
    Starting,
    Active,
    Failed(Say),
}

/// A tunnel that is on. Dropping it turns it off, with every connection inside.
pub struct Running {
    pub flow: Arc<Flow>,
    pub status: Arc<Mutex<TunStatus>>,
    pub keep: Keep,
    task: tokio::task::JoinHandle<()>,
}
impl Drop for Running {
    fn drop(&mut self) {
        self.task.abort();
        self.keep.end();
    }
}

/// Waits between the tries after a tunnel that worked drops, in seconds. Few: a server may block who insists.
const AGAIN: [u64; 5] = [2, 10, 30, 60, 60];

pub fn start_tunnel(env: &Env, t: Tunnel) -> Running {
    let flow = Arc::new(Flow { target: (t.target_host.clone(), t.target_port), ..Default::default() });
    let status = Arc::new(Mutex::new(TunStatus::Starting));
    let keep = Keep::new(env.vault().settings.terminal.confirm_close, || Busy::new("túneis SSH ligados", "SSH tunnels that are on"));
    let (mut e, f, s, k) = (env.clone(), flow.clone(), status.clone(), keep.clone());
    let task = RT.spawn(async move {
        let mut tries = AGAIN.len(); // the first start is not repeated: the person is looking
        loop {
            let r = tunnel(&e, &t, f.clone(), &s).await;
            let why = r.err().unwrap_or_else(|| say!("A conexão caiu.", "The connection dropped."));
            if *lock(&s) == TunStatus::Active {
                tries = 0;
                e.interactive = false; // by itself it only comes back with what is saved, never asking
            }
            let Some(wait) = AGAIN.get(tries) else {
                *lock(&s) = TunStatus::Failed(why);
                break;
            };
            tries += 1;
            f.fail(why);
            *lock(&s) = TunStatus::Starting;
            (e.wake)();
            tokio::time::sleep(Duration::from_secs(*wait)).await;
        }
        k.end();
        (e.wake)();
    });
    Running { flow, status, keep, task }
}

async fn tunnel(env: &Env, t: &Tunnel, flow: Arc<Flow>, status: &Mutex<TunStatus>) -> Result<(), Say> {
    let host = env.vault().host(&t.host_id).cloned().ok_or_else(|| say!("Escolha o servidor SSH.", "Choose the SSH server."))?;
    // the port first: no point in connecting and asking for a password if it is taken
    let listen = if t.kind == "remote" { None } else { Some(TcpListener::bind((bare(&t.bind_address), t.bind_port)).await.map_err(|e| say!("A porta {} não pôde ser aberta neste PC: {}", "Port {} could not be opened on this PC: {}", t.bind_port, e))?) };
    let link = Arc::new(connect(env, &host, (t.kind == "remote").then(|| flow.clone())).await?);
    if t.kind == "remote" {
        link.h.tcpip_forward(t.bind_address.clone(), t.bind_port.into()).await.map_err(|e| say!("O servidor recusou abrir {}:{}: {}", "The server refused to open {}:{}: {}", t.bind_address, t.bind_port, e))?;
    }
    *lock(&flow.last) = None;
    *lock(status) = TunStatus::Active;
    (env.wake)();
    let mut all = tokio::task::JoinSet::new();
    let mut tick = tokio::time::interval(Duration::from_secs(1));
    loop {
        tokio::select! {
            _ = tick.tick() => {
                if link.closed() { return Err(say!("A conexão SSH caiu.", "The SSH connection dropped.")); }
                while all.try_join_next().is_some() {}
                if flow.open.load(Relaxed) > 0 { (env.wake)(); }
            }
            s = async { match &listen { Some(l) => l.accept().await, None => std::future::pending().await } } => {
                let Ok((s, from)) = s else { continue };
                let (link, flow, socks) = (link.clone(), flow.clone(), t.kind == "dynamic");
                all.spawn(async move {
                    let mut s = s;
                    let (host, port) = if socks {
                        // a program that connects and says nothing must not stay forever
                        match tokio::time::timeout(Duration::from_secs(15), socks5(&mut s)).await {
                            Ok(Ok(t)) => t,
                            _ => return flow.fail(say!("Um programa se conectou sem usar SOCKS5 sem senha.", "A program connected without using SOCKS5 with no password.")),
                        }
                    } else { flow.target.clone() };
                    let c = link.h.channel_open_direct_tcpip(bare(&host), port.into(), from.ip().to_string(), from.port().into()).await;
                    if socks {
                        let _ = s.write_all(&[5, if c.is_ok() { 0 } else { 5 }, 0, 1, 0, 0, 0, 0, 0, 0]).await;
                    }
                    match c {
                        Ok(c) => flow.pipe(s, c.into_stream()).await,
                        Err(e) => flow.fail(say!("O servidor não chegou a {}:{}: {}", "The server could not reach {}:{}: {}", host, port, e)),
                    }
                });
            }
        }
    }
}

/// SOCKS5 greeting and request: CONNECT without password only. Returns the destination.
async fn socks5(s: &mut (impl AsyncRead + AsyncWrite + Unpin)) -> std::io::Result<(String, u16)> {
    let bad = || std::io::Error::from(std::io::ErrorKind::InvalidData);
    let mut h = [0; 2];
    s.read_exact(&mut h).await?;
    let mut m = vec![0; h[1].into()];
    s.read_exact(&mut m).await?;
    if h[0] != 5 || !m.contains(&0) {
        s.write_all(&[5, 0xff]).await?;
        return Err(bad());
    }
    s.write_all(&[5, 0]).await?;
    let mut r = [0; 4];
    s.read_exact(&mut r).await?;
    let host = match r[3] {
        1 => std::net::Ipv4Addr::from(s.read_u32().await?).to_string(),
        4 => std::net::Ipv6Addr::from(s.read_u128().await?).to_string(),
        3 => {
            let mut n = vec![0; s.read_u8().await?.into()];
            s.read_exact(&mut n).await?;
            String::from_utf8(n).map_err(|_| bad())?
        }
        _ => {
            s.write_all(&[5, 8, 0, 1, 0, 0, 0, 0, 0, 0]).await?;
            return Err(bad());
        }
    };
    let port = s.read_u16().await?;
    if r[0] != 5 || r[1] != 1 || !host_ok(&host) {
        s.write_all(&[5, 7, 0, 1, 0, 0, 0, 0, 0, 0]).await?;
        return Err(bad());
    }
    Ok((host, port))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_device_that_holds_the_data_ends_nothing() {
        struct Slow(Vec<u8>, bool);
        impl Write for Slow {
            fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
                self.1 = !self.1;
                let n = if self.1 { 0 } else { b.len().min(2) }; // as a COM port that times out
                self.0.extend(&b[..n]);
                Ok(n)
            }
            fn flush(&mut self) -> std::io::Result<()> {
                Ok(())
            }
        }
        let (mut w, mut q) = (Slow(vec![], false), b"abcde".to_vec());
        (0..6).for_each(|_| push(&mut w, &mut q).unwrap());
        assert_eq!((&w.0[..], q.len()), (&b"abcde"[..], 0));
    }

    #[test]
    fn lines_that_left_are_counted_also_with_the_history_full() {
        let p = vt100::Parser::new_with_callbacks(3.try_into().unwrap(), 10.try_into().unwrap(), 5, Events::default());
        let mut s = State { p, status: Status::Open, log: None, scrolled: 0 };
        s.print(b"1\r\n2\r\n3\r\n4\r\n"); // 5 lines in 3 rows
        assert_eq!(s.scrolled, 2);
        (0..10).for_each(|_| s.print(b"x\r\n"));
        assert_eq!((s.scrolled, s.p.screen().scrollback_len(), s.p.screen().scrollback()), (12, 5, 0));
    }
}
