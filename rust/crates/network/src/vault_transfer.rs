//! The password vault to another PC through Susuya, wire compatible with `electron/services/vaultTransfer`. The file is
//! already encrypted with the master password; for the trip it is encrypted again with a random key that is only in the
//! code the user carries. Everything here blocks: call it from a thread.
use crate::share::{Client, reveal};
use crate::{Say, say};
use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD as B64};
use ring::aead::{AES_256_GCM, Aad, LessSafeKey, Nonce, UnboundKey};
use std::io::Read;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};

const MAGIC: &[u8; 5] = b"DHVT1";
const HEAD: usize = 5 + 12;
const MAX: u64 = 64 << 20;

/// A vault waiting at Susuya. It goes away by itself after one hour.
#[derive(Clone)]
pub struct Sent {
    /// What the user types on the other PC. It holds the key: never write it to disk or to a log.
    pub code: String,
    /// Milliseconds since 1970.
    pub expires_at: i64,
    id: String,
    token: String,
}

/// Without the code: whoever prints one of these must not print the key of the vault.
impl std::fmt::Debug for Sent {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Sent").field("expires_at", &self.expires_at).finish_non_exhaustive()
    }
}

fn invalid() -> Say {
    say!("Código inválido ou arquivo corrompido.", "Invalid code or damaged file.")
}
fn cipher(key: &[u8]) -> Result<LessSafeKey, Say> {
    Ok(LessSafeKey::new(UnboundKey::new(&AES_256_GCM, key).map_err(|_| invalid())?))
}
fn seal(bytes: &[u8], key: &[u8; 32]) -> Result<Vec<u8>, Say> {
    let mut iv = [0; 12];
    getrandom::fill(&mut iv).map_err(|e| e.to_string())?;
    let mut d = bytes.to_vec();
    cipher(key)?.seal_in_place_append_tag(Nonce::assume_unique_for_key(iv), Aad::from(MAGIC), &mut d).map_err(|_| invalid())?;
    Ok([&MAGIC[..], &iv, &d].concat())
}
fn open(blob: &[u8], key: &[u8; 32]) -> Result<Vec<u8>, Say> {
    if blob.len() <= HEAD + 16 || !blob.starts_with(MAGIC) {
        return Err(invalid());
    }
    let mut d = blob[HEAD..].to_vec();
    let iv = Nonce::try_assume_unique_for_key(&blob[5..HEAD]).map_err(|_| invalid())?;
    let n = cipher(key)?.open_in_place(iv, Aad::from(MAGIC), &mut d).map_err(|_| invalid())?.len();
    d.truncate(n);
    Ok(d)
}
fn id_ok(id: &str) -> bool {
    (4..=64).contains(&id.len()) && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}
fn parse(code: &str) -> Result<(&str, [u8; 32]), Say> {
    let mut p = code.trim().split('.');
    let (Some("dhv1"), Some(id), Some(key), None) = (p.next(), p.next(), p.next(), p.next()) else { return Err(invalid()) };
    let key = B64.decode(key).ok().and_then(|k| k.try_into().ok()).filter(|_| id_ok(id)).ok_or_else(invalid)?;
    Ok((id, key))
}

/// Sends the encrypted vault file. `sent` counts bytes (a little more than `bytes.len()` in all); `cancel` stops it.
pub fn send(bytes: &[u8], sent: &AtomicU64, cancel: &AtomicBool) -> Result<Sent, Say> {
    send_by(&Client::new(), bytes, sent, cancel)
}
fn send_by(c: &Client, bytes: &[u8], sent: &AtomicU64, cancel: &AtomicBool) -> Result<Sent, Say> {
    if bytes.is_empty() || bytes.len() as u64 > MAX - 64 {
        return Err(say!("O cofre está vazio ou é grande demais para enviar.", "The vault is empty or too large to send."));
    }
    let (mut key, mut name) = ([0; 32], [0; 8]);
    getrandom::fill(&mut key).and_then(|()| getrandom::fill(&mut name)).map_err(|e| e.to_string())?;
    let dir = std::env::temp_dir().join(format!("darkhub-vault-{}", B64.encode(name)));
    std::fs::create_dir(&dir)?;
    // the server sees this name
    let file = dir.join("vault-transfer.bin");
    let r = seal(bytes, &key).and_then(|b| Ok(std::fs::write(&file, b)?)).and_then(|()| c.send(&file, 3600, sent, cancel));
    _ = std::fs::remove_dir_all(&dir); // encrypted: worthless without the code
    let l = r?;
    let s = Sent { code: format!("dhv1.{}.{}", l.id, B64.encode(key)), expires_at: l.expires_at, id: l.id, token: l.token };
    if !id_ok(&s.id) {
        _ = remove_by(c, &s);
        return Err(say!("O Susuya não devolveu o link.", "Susuya did not return the link."));
    }
    Ok(s)
}

/// Deletes the copy at Susuya now. Already gone counts as done.
pub fn remove(s: &Sent) -> Result<(), Say> {
    remove_by(&Client::new(), s)
}
fn remove_by(c: &Client, s: &Sent) -> Result<(), Say> {
    let token = reveal(&s.token).ok_or_else(|| say!("A chave para apagar este arquivo não pôde ser aberta.", "The key to delete this file could not be opened."))?;
    c.delete(&s.id, &token)
}

/// Is this a transfer code? For enabling a button.
pub fn is_code(code: &str) -> bool {
    parse(code).is_ok()
}
/// The vault file of the other PC, exactly as it was there. The caller checks what is inside before replacing anything.
pub fn receive(code: &str, got: &AtomicU64, cancel: &AtomicBool) -> Result<Vec<u8>, Say> {
    receive_by(&Client::new(), code, got, cancel)
}
fn receive_by(c: &Client, code: &str, got: &AtomicU64, cancel: &AtomicBool) -> Result<Vec<u8>, Say> {
    let (id, key) = parse(code)?;
    let mut r = c.get(&format!("/d/{id}"))?;
    match r.status().as_u16() {
        200 => {}
        404 | 410 => return Err(say!("Esse código expirou ou já foi cancelado. Gere outro no PC de origem.", "That code expired or was cancelled. Create another one on the other PC.")),
        n => return Err(say!("O Susuya respondeu HTTP {}.", "Susuya answered HTTP {}.", n)),
    }
    let mut body = r.body_mut().with_config().limit(u64::MAX).reader();
    let (mut all, mut buf) = (vec![], vec![0; 64 << 10]);
    loop {
        if cancel.load(Relaxed) {
            return Err(say!("Recebimento cancelado.", "Receiving cancelled."));
        }
        let n = body.read(&mut buf)?;
        if n == 0 {
            return open(&all, &key);
        }
        all.extend_from_slice(&buf[..n]);
        got.store(all.len() as u64, Relaxed);
        if all.len() as u64 > MAX {
            return Err(invalid());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{BufRead, Write};
    use std::sync::{Arc, Mutex};

    /// Made by `sealVault` and `makeCode` of the Electron edition (Node), with the key 00 01 02 ... 1f.
    #[test]
    fn opens_what_electron_sealed() {
        let blob = base64::engine::general_purpose::STANDARD.decode("REhWVDF7AvSP/qsw2zWz6YRCkpsHxr4gFXFrezJgtLnxhA4x2hk+ezjIuPWlwzjAyygJwl8=").unwrap();
        let (id, key) = parse(" dhv1.abcd-1_Z.AAECAwQFBgcICQoLDA0ODxAREhMUFRYXGBkaGxwdHh8\n").unwrap();
        assert_eq!(id, "abcd-1_Z");
        assert_eq!(open(&blob, &key).unwrap(), "{\"version\":1,\"é\":2}".as_bytes());
        let mut bad = blob.clone();
        bad[20] ^= 1;
        assert!(open(&bad, &key).is_err() && open(&blob, &[9; 32]).is_err() && open(b"DHVT1", &key).is_err());
        for c in ["", "dhv1.abc.AAAA", "dhv2.abcd.AAECAwQFBgcICQoLDA0ODxAREhMUFRYXGBkaGxwdHh8", "dhv1.../x.AAECAwQFBgcICQoLDA0ODxAREhMUFRYXGBkaGxwdHh8", "dhv1.abcd.AAECAwQFBgcICQoLDA0ODxAREhMUFRYXGBkaGxwdHh8.x"] {
            assert!(!is_code(c), "{c}");
        }
    }

    /// There and back through a server inside the test, on 127.0.0.1.
    #[test]
    fn round_trip() {
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let site = format!("http://127.0.0.1:{}", l.local_addr().unwrap().port());
        let kept: Arc<Mutex<Option<Vec<u8>>>> = Default::default();
        let k = kept.clone();
        std::thread::spawn(move || {
            for c in l.incoming().flatten() {
                let k = k.clone();
                std::thread::spawn(move || {
                    let mut w = c.try_clone().unwrap();
                    let mut r = std::io::BufReader::new(c);
                    loop {
                        let mut head = String::new();
                        while !head.ends_with("\r\n\r\n") {
                            if r.read_line(&mut head).unwrap_or(0) == 0 {
                                return;
                            }
                        }
                        let n = head.to_lowercase().lines().find_map(|l| l.strip_prefix("content-length: ")).map_or(0, |n| n.trim().parse().unwrap());
                        let mut b = vec![0; n];
                        r.read_exact(&mut b).unwrap();
                        let mut k = crate::lock(&k);
                        let (code, a) = match head.lines().next().unwrap().trim_end_matches(" HTTP/1.1") {
                            "GET /api/config" => (200, br#"{"ttlOptions":[3600]}"#.to_vec()),
                            "POST /api/uploads" => {
                                let v: serde_json::Value = serde_json::from_slice(&b).unwrap();
                                assert_eq!((v["name"].as_str(), v["ttl"].as_u64()), (Some("vault-transfer.bin"), Some(3600)));
                                (200, br#"{"id":"up1","deleteToken":"tok","chunkSize":100000,"totalChunks":1}"#.to_vec())
                            }
                            "PUT /api/uploads/up1/chunks/0" => {
                                *k = Some(b);
                                (200, b"{}".to_vec())
                            }
                            "POST /api/uploads/up1/complete" => (200, br#"{"id":"file1","expiresAt":5}"#.to_vec()),
                            "GET /d/file1" => k.clone().map_or((404, vec![]), |b| (200, b)),
                            "DELETE /api/files/file1" => {
                                *k = None;
                                (200, b"{}".to_vec())
                            }
                            x => panic!("{x}"),
                        };
                        write!(w, "HTTP/1.1 {code} x\r\nContent-Length: {}\r\n\r\n", a.len()).unwrap();
                        w.write_all(&a).unwrap();
                    }
                });
            }
        });
        let c = Client::local(site);
        let (n, no) = (AtomicU64::new(0), AtomicBool::new(false));
        let vault = br#"{"version":1,"data":"cifrado"}"#;
        let s = send_by(&c, vault, &n, &no).unwrap();
        assert_eq!((s.expires_at, n.load(Relaxed)), (5, vault.len() as u64 + 33));
        assert_eq!(format!("{s:?}"), "Sent { expires_at: 5, .. }", "the code opens the vault: it is never printed");
        let there = crate::lock(&kept).clone().unwrap();
        assert!(there.starts_with(MAGIC) && !there.windows(7).any(|w| w == b"cifrado"));
        assert_eq!(receive_by(&c, &s.code, &n, &no).unwrap(), vault);
        no.store(true, Relaxed);
        assert!(receive_by(&c, &s.code, &n, &no).is_err());
        no.store(false, Relaxed);
        remove_by(&c, &s).unwrap();
        assert!(receive_by(&c, &s.code, &n, &no).unwrap_err().en.contains("expired"));
    }
}
