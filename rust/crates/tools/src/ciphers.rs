//! Encodings, classical ciphers, password ciphers and hashes. Same results as the Electron edition (cipherTools.ts).
use crate::devtools::{b64_decode, hex, url_decode, url_encode};
use aes_gcm::aead::Aead;
use aes_gcm::{Aes256Gcm, KeyInit};
use base64::Engine;
use base64::engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD};
use cbc::cipher::block_padding::Pkcs7;
use cbc::cipher::{BlockDecryptMut, BlockEncryptMut, KeyIvInit};
use hmac::{Mac, SimpleHmac};
use sha2::Digest;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};

#[derive(Debug, PartialEq, Clone)]
pub enum Bad {
    Key,
    Format,
    /// Decoded, but what is inside is not text: here in hex.
    Binary(String),
}
type R<T> = Result<T, Bad>;

fn text(b: Vec<u8>) -> R<String> {
    String::from_utf8(b).map_err(|_| Bad::Format)
}

fn decoded(b: Vec<u8>) -> R<String> {
    String::from_utf8(b).map_err(|e| Bad::Binary(hex(e.as_bytes())))
}

const B32: &[u8; 32] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZ234567";
fn base32_encode(b: &[u8]) -> String {
    let (mut bits, mut v, mut out) = (0, 0u32, String::new());
    for x in b {
        v = v << 8 | u32::from(*x);
        bits += 8;
        while bits >= 5 {
            bits -= 5;
            out.push(B32[(v >> bits & 31) as usize] as char);
        }
    }
    if bits > 0 {
        out.push(B32[(v << (5 - bits) & 31) as usize] as char);
    }
    while out.len() % 8 != 0 {
        out.push('=');
    }
    out
}
pub fn base32_decode(s: &str) -> R<Vec<u8>> {
    let (mut bits, mut v, mut out) = (0, 0u32, vec![]);
    for c in s.bytes().filter(|c| !c.is_ascii_whitespace() && *c != b'=') {
        let i = B32.iter().position(|x| *x == c.to_ascii_uppercase()).ok_or(Bad::Format)?;
        v = v << 5 | i as u32;
        bits += 5;
        if bits >= 8 {
            bits -= 8;
            out.push((v >> bits) as u8);
        }
    }
    Ok(out)
}

const B58: &[u8; 58] = b"123456789ABCDEFGHJKLMNPQRSTUVWXYZabcdefghijkmnopqrstuvwxyz";
// shortcut: quadratic, so long texts are refused; base58 is meant for keys and addresses
const B58_MAX: usize = 20_000;
/// Digits in base `from` to base `to`, most significant first.
pub fn rebase(digits: impl Iterator<Item = u32>, from: u32, to: u32) -> Vec<u8> {
    let mut out: Vec<u8> = vec![];
    for mut carry in digits {
        for x in &mut out {
            carry += u32::from(*x) * from;
            *x = (carry % to) as u8;
            carry /= to;
        }
        while carry > 0 {
            out.push((carry % to) as u8);
            carry /= to;
        }
    }
    out.reverse();
    out
}
fn base58_encode(b: &[u8]) -> R<String> {
    if b.len() > B58_MAX {
        return Err(Bad::Format);
    }
    let zeros = b.iter().take_while(|x| **x == 0).count();
    Ok("1".repeat(zeros) + &rebase(b.iter().map(|x| u32::from(*x)), 256, 58).iter().map(|d| B58[*d as usize] as char).collect::<String>())
}
fn base58_decode(s: &str) -> R<Vec<u8>> {
    let s = s.trim();
    let d = s.bytes().map(|c| B58.iter().position(|x| *x == c).map(|i| i as u32)).collect::<Option<Vec<_>>>().filter(|d| d.len() <= B58_MAX).ok_or(Bad::Format)?;
    let mut out = vec![0; s.bytes().take_while(|c| *c == b'1').count()];
    out.extend(rebase(d.into_iter(), 58, 256));
    Ok(out)
}

const MORSE: &[(char, &str)] = &[
    ('A', ".-"), ('B', "-..."), ('C', "-.-."), ('D', "-.."), ('E', "."), ('F', "..-."), ('G', "--."), ('H', "...."), ('I', ".."), ('J', ".---"), ('K', "-.-"), ('L', ".-.."), ('M', "--"),
    ('N', "-."), ('O', "---"), ('P', ".--."), ('Q', "--.-"), ('R', ".-."), ('S', "..."), ('T', "-"), ('U', "..-"), ('V', "...-"), ('W', ".--"), ('X', "-..-"), ('Y', "-.--"), ('Z', "--.."),
    ('0', "-----"), ('1', ".----"), ('2', "..---"), ('3', "...--"), ('4', "....-"), ('5', "....."), ('6', "-...."), ('7', "--..."), ('8', "---.."), ('9', "----."),
    ('.', ".-.-.-"), (',', "--..--"), ('?', "..--.."), ('\'', ".----."), ('!', "-.-.--"), ('/', "-..-."), ('(', "-.--."), (')', "-.--.-"), ('&', ".-..."), (':', "---..."), (';', "-.-.-."),
    ('=', "-...-"), ('+', ".-.-."), ('-', "-....-"), ('_', "..--.-"), ('"', ".-..-."), ('$', "...-..-"), ('@', ".--.-."),
];
/// Morse has no accents: "ação" goes as ACAO.
fn morse_text(s: &str) -> String {
    dh_core::nav::plain(s).to_uppercase()
}
fn morse_of(c: char) -> Option<&'static str> {
    MORSE.iter().find(|x| x.0 == c).map(|x| x.1)
}
/// Characters that have no Morse code and are left out.
pub fn morse_lost(s: &str) -> String {
    let mut out = String::new();
    for c in morse_text(s).chars() {
        if !c.is_whitespace() && morse_of(c).is_none() && !out.contains(c) {
            out.push(c);
        }
    }
    out
}

fn rot(c: char, k: i64) -> char {
    let k = k.rem_euclid(26) as u8;
    match c {
        'a'..='z' => ((c as u8 - b'a' + k) % 26 + b'a') as char,
        'A'..='Z' => ((c as u8 - b'A' + k) % 26 + b'A') as char,
        c => c,
    }
}
fn shift(s: &str, k: i64) -> String {
    s.chars().map(|c| rot(c, k)).collect()
}
pub fn caesar_all(s: &str) -> Vec<(i64, String)> {
    (1..26).map(|k| (k, shift(s, -k))).collect()
}

fn html_encode(s: &str) -> String {
    s.chars().map(|c| match c {
        '&' => "&amp;".into(),
        '<' => "&lt;".into(),
        '>' => "&gt;".into(),
        '"' => "&quot;".into(),
        '\'' => "&#39;".into(),
        ' '..='~' | '\n' | '\r' | '\t' => c.to_string(),
        c => format!("&#{};", c as u32),
    }).collect()
}
/// The names of the letters from U+00A0 to U+00FF, in order.
const LATIN: [&str; 96] = [
    "nbsp", "iexcl", "cent", "pound", "curren", "yen", "brvbar", "sect", "uml", "copy", "ordf", "laquo", "not", "shy", "reg", "macr",
    "deg", "plusmn", "sup2", "sup3", "acute", "micro", "para", "middot", "cedil", "sup1", "ordm", "raquo", "frac14", "frac12", "frac34", "iquest",
    "Agrave", "Aacute", "Acirc", "Atilde", "Auml", "Aring", "AElig", "Ccedil", "Egrave", "Eacute", "Ecirc", "Euml", "Igrave", "Iacute", "Icirc", "Iuml",
    "ETH", "Ntilde", "Ograve", "Oacute", "Ocirc", "Otilde", "Ouml", "times", "Oslash", "Ugrave", "Uacute", "Ucirc", "Uuml", "Yacute", "THORN", "szlig",
    "agrave", "aacute", "acirc", "atilde", "auml", "aring", "aelig", "ccedil", "egrave", "eacute", "ecirc", "euml", "igrave", "iacute", "icirc", "iuml",
    "eth", "ntilde", "ograve", "oacute", "ocirc", "otilde", "ouml", "divide", "oslash", "ugrave", "uacute", "ucirc", "uuml", "yacute", "thorn", "yuml",
];
const SIGNS: [(&str, char); 39] = [
    ("OElig", '\u{152}'), ("oelig", '\u{153}'), ("Scaron", '\u{160}'), ("scaron", '\u{161}'), ("Yuml", '\u{178}'), ("fnof", '\u{192}'), ("circ", '\u{2c6}'), ("tilde", '\u{2dc}'),
    ("ensp", '\u{2002}'), ("emsp", '\u{2003}'), ("thinsp", '\u{2009}'), ("zwnj", '\u{200c}'), ("zwj", '\u{200d}'), ("ndash", '\u{2013}'), ("mdash", '\u{2014}'), ("lsquo", '\u{2018}'),
    ("rsquo", '\u{2019}'), ("sbquo", '\u{201a}'), ("ldquo", '\u{201c}'), ("rdquo", '\u{201d}'), ("bdquo", '\u{201e}'), ("dagger", '\u{2020}'), ("Dagger", '\u{2021}'), ("bull", '\u{2022}'),
    ("hellip", '\u{2026}'), ("permil", '\u{2030}'), ("lsaquo", '\u{2039}'), ("rsaquo", '\u{203a}'), ("euro", '\u{20ac}'), ("trade", '\u{2122}'), ("larr", '\u{2190}'), ("uarr", '\u{2191}'),
    ("rarr", '\u{2192}'), ("darr", '\u{2193}'), ("minus", '\u{2212}'), ("infin", '\u{221e}'), ("ne", '\u{2260}'), ("le", '\u{2264}'), ("ge", '\u{2265}'),
];
/// What is not a known entity stays as it is.
fn html_decode(s: &str) -> String {
    let entity = |n: &str| -> Option<char> {
        // `&Eacute;` and `&eacute;` are two letters
        if let Some(c) = LATIN.iter().position(|x| *x == n).and_then(|i| char::from_u32(160 + i as u32)).or_else(|| SIGNS.iter().find(|x| x.0 == n).map(|x| x.1)) {
            return Some(c);
        }
        Some(match n.to_ascii_lowercase().as_str() {
            "amp" => '&',
            "lt" => '<',
            "gt" => '>',
            "quot" => '"',
            "apos" => '\'',
            n => {
                let d = n.strip_prefix('#')?;
                char::from_u32(d.strip_prefix('x').map_or_else(|| d.parse(), |h| u32::from_str_radix(h, 16)).ok()?)?
            }
        })
    };
    let (mut out, mut rest) = (String::with_capacity(s.len()), s);
    while let Some(i) = rest.find('&') {
        out.push_str(&rest[..i]);
        rest = &rest[i + 1..];
        match rest.split_once(';').and_then(|(n, after)| Some((entity(n)?, after))) {
            Some((c, after)) => {
                out.push(c);
                rest = after;
            }
            None => out.push('&'),
        }
    }
    out + rest
}

fn unhex(s: &str) -> R<Vec<u8>> {
    let h: String = s.to_ascii_lowercase().replace("0x", "").split_whitespace().collect();
    if h.len() % 2 != 0 || !h.bytes().all(|c| c.is_ascii_hexdigit()) {
        return Err(Bad::Format);
    }
    Ok((0..h.len()).step_by(2).filter_map(|i| u8::from_str_radix(&h[i..i + 2], 16).ok()).collect())
}

/// Text encodings and classical ciphers. `key`: the shift for Caesar, the keyword for Vigenere, the key for XOR.
pub fn transform(mode: &str, s: &str, enc: bool, key: &str) -> R<String> {
    Ok(match (mode, enc) {
        ("base64", true) => STANDARD.encode(s),
        ("base64url", true) => URL_SAFE_NO_PAD.encode(s),
        ("base64" | "base64url", false) => decoded(b64_decode(s).map_err(|_| Bad::Format)?)?,
        ("base32", true) => base32_encode(s.as_bytes()),
        ("base32", false) => decoded(base32_decode(s)?)?,
        ("base58", true) => base58_encode(s.as_bytes())?,
        ("base58", false) => decoded(base58_decode(s)?)?,
        ("hex", true) => hex(s.as_bytes()),
        ("hex", false) => decoded(unhex(s)?)?,
        ("binary", true) => s.bytes().map(|b| format!("{b:08b}")).collect::<Vec<_>>().join(" "),
        ("binary", false) => {
            let b: Vec<u8> = s.bytes().filter(|c| !c.is_ascii_whitespace()).collect();
            if b.is_empty() || b.len() % 8 != 0 || b.iter().any(|c| !b"01".contains(c)) {
                return Err(Bad::Format);
            }
            decoded(b.chunks(8).map(|c| c.iter().fold(0, |a, x| a << 1 | (x - b'0'))).collect())?
        }
        ("url", true) => url_encode(s),
        ("url", false) => url_decode(&s.replace('+', " ")).map_err(|_| Bad::Format)?,
        ("html", true) => html_encode(s),
        ("html", false) => html_decode(s),
        ("morse", true) => morse_text(s).split_whitespace().map(|w| w.chars().filter_map(morse_of).collect::<Vec<_>>().join(" ")).filter(|w| !w.is_empty()).collect::<Vec<_>>().join(" / "),
        ("morse", false) => {
            let word = |w: &str| w.split_whitespace().map(|c| MORSE.iter().find(|x| x.1 == c).map_or('\u{fffd}', |x| x.0)).collect::<String>();
            s.split('/').flat_map(|p| p.split("   ")).map(word).filter(|w| !w.is_empty()).collect::<Vec<_>>().join(" ")
        }
        ("rot13", _) => shift(s, 13),
        ("rot47", _) => s.chars().map(|c| if c.is_ascii_graphic() { ((c as u8 - 33 + 47) % 94 + 33) as char } else { c }).collect(),
        ("atbash", _) => s.chars().map(|c| match c {
            'a'..='z' => (b'a' + (b'z' - c as u8)) as char,
            'A'..='Z' => (b'A' + (b'Z' - c as u8)) as char,
            c => c,
        }).collect(),
        ("caesar", _) => {
            let k = key.trim().parse::<i64>().map_err(|_| Bad::Key)? % 26;
            shift(s, if enc { k } else { -k })
        }
        ("vigenere", _) => {
            let k: Vec<i64> = key.bytes().filter(u8::is_ascii_alphabetic).map(|c| i64::from(c.to_ascii_lowercase() - b'a')).collect();
            if k.is_empty() {
                return Err(Bad::Key);
            }
            let mut at = 0;
            s.chars().map(|c| {
                if !c.is_ascii_alphabetic() {
                    return c;
                }
                at += 1;
                let n = k[(at - 1) % k.len()];
                rot(c, if enc { n } else { -n })
            }).collect()
        }
        ("xor", _) => {
            if key.is_empty() {
                return Err(Bad::Key);
            }
            let x = |b: Vec<u8>| -> Vec<u8> { b.iter().zip(key.bytes().cycle()).map(|(a, b)| a ^ b).collect() };
            if enc { hex(&x(s.into())) } else { text(x(unhex(s)?))? }
        }
        _ => return Err(Bad::Format),
    })
}

fn gcm(password: &str, salt: &[u8]) -> Aes256Gcm {
    let mut k = zeroize::Zeroizing::new([0u8; 32]);
    pbkdf2::pbkdf2_hmac::<sha2::Sha256>(password.as_bytes(), salt, 310_000, &mut *k);
    Aes256Gcm::new_from_slice(&*k).expect("32 bytes")
}

/// Key and IV as CryptoJS and the old OpenSSL derive them (MD5), or OpenSSL since 1.1.0 (SHA-256).
fn evp<D: Digest>(password: &str, salt: &[u8], n: usize) -> Vec<u8> {
    let (mut out, mut last) = (vec![], vec![]);
    while out.len() < n {
        last = D::new().chain_update(&last).chain_update(password).chain_update(salt).finalize().to_vec();
        out.extend(&last);
    }
    out.truncate(n);
    out
}
/// The ways a password became the key: nothing in the data says which. The last one is `openssl enc -pbkdf2`.
fn keys(way: usize, password: &str, salt: &[u8], n: usize) -> Vec<u8> {
    match way {
        0 => evp::<md5::Md5>(password, salt, n),
        1 => evp::<sha2::Sha256>(password, salt, n),
        _ => {
            let mut k = vec![0; n];
            pbkdf2::pbkdf2_hmac::<sha2::Sha256>(password.as_bytes(), salt, 10_000, &mut k);
            k
        }
    }
}

fn rc4(key: &[u8], data: &mut [u8]) {
    let mut s: [u8; 256] = std::array::from_fn(|i| i as u8);
    let mut j = 0u8;
    for i in 0..256 {
        j = j.wrapping_add(s[i]).wrapping_add(key[i % key.len()]);
        s.swap(i, j as usize);
    }
    let (mut i, mut j) = (0u8, 0u8);
    for b in data {
        i = i.wrapping_add(1);
        j = j.wrapping_add(s[i as usize]);
        s.swap(i as usize, j as usize);
        *b ^= s[s[i as usize].wrapping_add(s[j as usize]) as usize];
    }
}

/// Rabbit (RFC 4503).
struct Rabbit {
    x: [u32; 8],
    c: [u32; 8],
    carry: u32,
}
impl Rabbit {
    fn new(key: &[u8], iv: &[u8]) -> Self {
        let w = |b: &[u8], i: usize| u32::from_le_bytes(b[i * 4..i * 4 + 4].try_into().expect("four bytes"));
        let k: [u32; 4] = std::array::from_fn(|i| w(key, i));
        let (hi, lo) = (0xffff_0000, 0xffff);
        let mut r = Self {
            x: [k[0], k[3] << 16 | k[2] >> 16, k[1], k[0] << 16 | k[3] >> 16, k[2], k[1] << 16 | k[0] >> 16, k[3], k[2] << 16 | k[1] >> 16],
            c: [k[2].rotate_left(16), k[0] & hi | k[1] & lo, k[3].rotate_left(16), k[1] & hi | k[2] & lo, k[0].rotate_left(16), k[2] & hi | k[3] & lo, k[1].rotate_left(16), k[3] & hi | k[0] & lo],
            carry: 0,
        };
        (0..4).for_each(|_| r.step());
        for i in 0..8 {
            r.c[i] ^= r.x[(i + 4) & 7];
        }
        let (a, b) = (w(iv, 0), w(iv, 1));
        let v = [a, a >> 16 | b & hi, b, b << 16 | a & lo];
        for i in 0..8 {
            r.c[i] ^= v[i % 4];
        }
        (0..4).for_each(|_| r.step());
        r
    }
    fn step(&mut self) {
        const A: [u32; 3] = [0x4d34_d34d, 0xd34d_34d3, 0x34d3_4d34];
        for i in 0..8 {
            let n = u64::from(self.c[i]) + u64::from(A[i % 3]) + u64::from(self.carry);
            self.c[i] = n as u32;
            self.carry = (n >> 32) as u32;
        }
        let g: [u32; 8] = std::array::from_fn(|i| {
            let n = u64::from(self.x[i].wrapping_add(self.c[i]));
            (n * n) as u32 ^ (n * n >> 32) as u32
        });
        self.x = std::array::from_fn(|i| {
            let (a, b) = (g[(i + 7) % 8], g[(i + 6) % 8]);
            g[i].wrapping_add(if i % 2 == 0 { a.rotate_left(16).wrapping_add(b.rotate_left(16)) } else { a.rotate_left(8).wrapping_add(b) })
        });
    }
    fn apply(&mut self, data: &mut [u8]) {
        for block in data.chunks_mut(16) {
            self.step();
            let x = &self.x;
            let s = [x[0] ^ x[5] >> 16 ^ x[3] << 16, x[2] ^ x[7] >> 16 ^ x[5] << 16, x[4] ^ x[1] >> 16 ^ x[7] << 16, x[6] ^ x[3] >> 16 ^ x[1] << 16];
            for (b, k) in block.iter_mut().zip(s.iter().flat_map(|w| w.to_le_bytes())) {
                *b ^= k;
            }
        }
    }
}

fn random<const N: usize>() -> [u8; N] {
    let mut b = [0; N];
    getrandom::fill(&mut b).expect("Windows provides random bytes");
    b
}

/// `aes-gcm` is the one to use; the others exist to open data from OpenSSL and CryptoJS (`Salted__`), and write as CryptoJS does (MD5).
pub fn cipher(mode: &str, s: &str, enc: bool, password: &str) -> R<String> {
    if password.is_empty() {
        return Err(Bad::Key);
    }
    if mode == "aes-gcm" {
        if enc {
            let (salt, iv) = (random::<16>(), random::<12>());
            let c = gcm(password, &salt).encrypt(&iv.into(), s.as_bytes()).map_err(|_| Bad::Format)?;
            return Ok(STANDARD.encode([b"DHG1", &salt[..], &iv, &c].concat()));
        }
        let b = b64_decode(s).ok().filter(|b| b.len() >= 48 && b.starts_with(b"DHG1")).ok_or(Bad::Format)?;
        return text(gcm(password, &b[4..20]).decrypt(b[20..32].into(), &b[32..]).map_err(|_| Bad::Key)?);
    }
    let (salt, mut data) = if enc {
        (random::<8>(), s.as_bytes().to_vec())
    } else {
        let b = b64_decode(s).ok().filter(|b| b.len() > 16 && b.starts_with(b"Salted__")).ok_or(Bad::Format)?;
        (b[8..16].try_into().expect("eight bytes"), b[16..].to_vec())
    };
    macro_rules! cbc {
        ($c:ty, $k:expr, $iv:expr) => {{
            if enc {
                let k = keys(0, password, &salt, $k + $iv);
                cbc::Encryptor::<$c>::new_from_slices(&k[..$k], &k[$k..]).expect("sizes match").encrypt_padded_vec_mut::<Pkcs7>(&data)
            } else {
                (0..3).find_map(|way| {
                    let k = keys(way, password, &salt, $k + $iv);
                    let out = cbc::Decryptor::<$c>::new_from_slices(&k[..$k], &k[$k..]).expect("sizes match").decrypt_padded_vec_mut::<Pkcs7>(&data).ok()?;
                    std::str::from_utf8(&out).is_ok_and(|s| !s.is_empty()).then_some(out) // with another key the padding may look right by chance
                }).ok_or(Bad::Key)?
            }
        }};
    }
    let out = match mode {
        "aes" => cbc!(aes::Aes256, 32, 16),
        "tripledes" => cbc!(des::TdesEde3, 24, 8),
        "rabbit" => {
            let k = keys(0, password, &salt, 24);
            Rabbit::new(&k[..16], &k[16..]).apply(&mut data);
            data
        }
        "rc4" => {
            rc4(&keys(0, password, &salt, 32), &mut data);
            data
        }
        _ => return Err(Bad::Format),
    };
    if enc { Ok(STANDARD.encode([b"Salted__", &salt[..], &out].concat())) } else { String::from_utf8(out).ok().filter(|s| !s.is_empty()).ok_or(Bad::Key) }
}

/// Every hash of the text, or every HMAC when there is a key.
pub fn hashes(s: &[u8], key: &[u8]) -> Vec<(&'static str, String)> {
    macro_rules! h {
        ($($n:literal $t:ty),*) => { vec![$(($n, if key.is_empty() { hex(&<$t>::digest(s)) } else {
            hex(&<SimpleHmac<$t> as Mac>::new_from_slice(key).expect("HMAC takes keys of any length").chain_update(s).finalize().into_bytes())
        })),*] };
    }
    h!["MD5" md5::Md5, "SHA-1" sha1::Sha1, "SHA-224" sha2::Sha224, "SHA-256" sha2::Sha256, "SHA-384" sha2::Sha384, "SHA-512" sha2::Sha512, "SHA3-256" sha3::Sha3_256, "SHA3-512" sha3::Sha3_512, "Keccak-256" sha3::Keccak256, "Keccak-512" sha3::Keccak512, "RIPEMD-160" ripemd::Ripemd160]
}

#[derive(Debug, PartialEq, Clone)]
pub enum Guess {
    Mode(&'static str),
    Hash(&'static str),
    /// Name and the mode that opens it.
    Cipher(&'static str, &'static str),
}

/// What a text looks like, most likely first. A hint, not a proof.
pub fn identify(s: &str) -> Vec<Guess> {
    use Guess::*;
    let s = s.trim();
    if s.is_empty() {
        return vec![];
    }
    let is = |p: &str| regex::Regex::new(p).expect("fixed pattern").is_match(s);
    let hash = if is("^[0-9A-Fa-f]+$") {
        [(32, "MD5 / NTLM"), (40, "SHA-1 / RIPEMD-160"), (56, "SHA-224"), (64, "SHA-256 / SHA3-256 / Keccak-256"), (96, "SHA-384"), (128, "SHA-512 / SHA3-512 / Keccak-512")].iter().find(|x| x.0 == s.len()).map(|x| x.1)
    } else {
        None
    };
    let b64 = s.len() >= 4 && s.len() % 4 == 0 && is("^[A-Za-z0-9+/]+={0,2}$");
    [
        (is(r"^eyJ[\w-]+\.[\w-]+\.[\w-]*$"), Mode("jwt")),
        (is(r"^\$2[aby]\$\d\d\$[./A-Za-z0-9]{53}$"), Hash("bcrypt")),
        (is(r"^\$argon2(id|i|d)\$"), Hash("Argon2")),
        (s.starts_with("$6$"), Hash("sha512crypt")),
        (hash.is_some(), Hash(hash.unwrap_or(""))),
        (s.starts_with("U2FsdGVkX1"), Cipher("OpenSSL / CryptoJS (AES, 3DES, Rabbit, RC4)", "aes")),
        (s.len() >= 48 && b64_decode(s).is_ok_and(|b| b.starts_with(b"DHG1")), Cipher("DarkHub AES-256-GCM", "aes-gcm")),
        (is(r"^[01\s]+$") && s.chars().filter(|c| !c.is_whitespace()).count() % 8 == 0, Mode("binary")),
        (is(r"^[.\-/\s]+$"), Mode("morse")),
        (hash.is_none() && is(r"^(0x)?([0-9A-Fa-f]{2}\s?)+$"), Mode("hex")),
        (s.len() % 8 == 0 && is("^[A-Z2-7]+=*$"), Mode("base32")),
        (b64, Mode("base64")),
        (!b64 && s.len() >= 8 && is("^[A-Za-z0-9_-]+$"), Mode("base64url")),
        (is("%[0-9A-Fa-f]{2}"), Mode("url")),
        (is("(?i)&(#[0-9]+|#x[0-9a-f]+|[a-z][a-z0-9]*);"), Mode("html")),
    ].into_iter().filter(|x| x.0).map(|x| x.1).collect()
}

/// What a text is, the likeliest first, each with what comes out of it when no password is needed. What decodes to
/// something that can be read goes before what only decodes to bytes.
pub fn read(s: &str) -> Vec<(Guess, Option<R<String>>)> {
    let mut all: Vec<_> = identify(s).into_iter().map(|g| {
        let out = match g {
            Guess::Mode(m) if m != "jwt" => Some(transform(m, s.trim(), false, "")),
            _ => None,
        };
        (g, out)
    }).collect();
    all.retain(|x| x.1 != Some(Err(Bad::Format))); // it has the letters of that format and is not it
    if all.iter().any(|x| !matches!(x.1, Some(Err(_)))) {
        all.retain(|x| !matches!(x.1, Some(Err(_)))); // a sure one needs no weak ones beside it
    }
    all.sort_by_key(|x| match &x.1 {
        Some(Ok(s)) => s.chars().any(|c| c.is_control() && !c.is_whitespace()),
        o => o.is_some(),
    });
    all
}

/// The hashes that sites publish of their files. `done` counts the bytes; with `stop` it ends in an error.
pub fn file_hashes(file: &std::path::Path, done: &AtomicU64, stop: &AtomicBool) -> std::io::Result<Vec<(&'static str, String)>> {
    let mut f = std::fs::File::open(file)?;
    let (mut a, mut b, mut c, mut d) = (md5::Md5::new(), sha1::Sha1::new(), sha2::Sha256::new(), sha2::Sha512::new());
    let mut part = vec![0; 1 << 20];
    loop {
        let n = std::io::Read::read(&mut f, &mut part)?;
        if stop.load(Relaxed) {
            return Err(std::io::ErrorKind::Interrupted.into());
        }
        if n == 0 {
            return Ok(vec![("MD5", hex(&a.finalize())), ("SHA-1", hex(&b.finalize())), ("SHA-256", hex(&c.finalize())), ("SHA-512", hex(&d.finalize()))]);
        }
        let p = &part[..n];
        std::thread::scope(|s| {
            s.spawn(|| d.update(p));
            s.spawn(|| c.update(p));
            a.update(p);
            b.update(p);
        });
        done.fetch_add(n as u64, Relaxed);
    }
}

/// The hash inside what a site publishes ("sha256:9f86...", "9F86...  file.iso"): its longest run of hexadecimal.
pub fn published(s: &str) -> Option<String> {
    s.split(|c: char| !c.is_ascii_hexdigit()).filter(|w| w.len() >= 32).max_by_key(|w| w.len()).map(str::to_lowercase)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn html_names_are_read_as_written() {
        assert_eq!(html_decode("a&ccedil;&atilde;o &Eacute;&eacute;&nbsp;&AMP;&#X41; &yuml;&frac12; 5&euro;&hellip; &EACUTE;"), "ação Éé\u{a0}&A ÿ½ 5€… &EACUTE;");
        assert!(identify("1&frac12;").contains(&Guess::Mode("html")));
    }
    #[test]
    fn every_text_mode_goes_and_comes_back() {
        for m in ["base64", "base64url", "base32", "base58", "hex", "binary", "url", "html", "rot13", "rot47", "atbash", "caesar", "vigenere", "xor"] {
            for s in ["Olá, Mundo! <a href='x'>&~", "a", "ab", "abc", "abcd", "AZaz", "\u{1}\0x"] {
                let key = if m == "caesar" { "29" } else { "Chave é" };
                let e = transform(m, s, true, key).unwrap();
                let back = if matches!(m, "rot13" | "rot47" | "atbash") { transform(m, &e, true, key) } else { transform(m, &e, false, key) };
                assert_eq!(back.unwrap(), s, "{m}: {e}");
            }
        }
        for (m, k, a, b) in [("base32", "", "foobar", "MZXW6YTBOI======"), ("base32", "", "fooba", "MZXW6YTB"), ("base32", "", "f", "MY======"), ("base58", "", "Hello World!", "2NEpo7TZRRrLZSi2U"), ("vigenere", "LEMON", "ATTACKATDAWN", "LXFOPVEFRNHR"), ("caesar", "3", "xyz", "abc"), ("rot47", "", "Hello", "w6==@"), ("morse", "", "ação 1$", ".- -.-. .- --- / .---- ...-..-"), ("html", "", "é<", "&#233;&lt;")] {
            assert_eq!(transform(m, a, true, k).unwrap(), b);
        }
        assert_eq!(transform("morse", "... --- ... / .-.-.-.- -.-", false, "").unwrap(), "SOS \u{fffd}K");
        assert_eq!(morse_lost("a#b#%"), "#%");
        assert_eq!(caesar_all("def")[2], (3, "abc".into()));
        assert_eq!(transform("html", "&#xFFFFFFFF; &foo; &#65; & &", false, "").unwrap(), "&#xFFFFFFFF; &foo; A & &");
    }
    #[test]
    fn bad_input_is_an_error() {
        for (m, s) in [("base64", "é"), ("base32", "1"), ("base58", "0"), ("hex", "abc"), ("hex", "é1"), ("binary", "0102"), ("binary", ""), ("url", "%f")] {
            assert_eq!(transform(m, s, false, ""), Err(Bad::Format), "{m} {s}");
        }
        assert_eq!(transform("base64", "/w==", false, ""), Err(Bad::Binary("ff".into())), "valid, only not text");
        assert_eq!(transform("vigenere", "a", true, "12"), Err(Bad::Key));
        assert_eq!(cipher("aes", "x", true, ""), Err(Bad::Key));
        assert_eq!(cipher("aes", "eA==", false, "k"), Err(Bad::Format));
    }
    #[test]
    fn opens_what_cryptojs_encrypted() {
        let j: serde_json::Value = serde_json::from_str(include_str!("../tests/fixtures/js.json")).unwrap();
        for m in ["aes", "tripledes", "rabbit", "rc4"] {
            assert_eq!(cipher(m, j["legacy"][m].as_str().unwrap(), false, "chave").unwrap(), "ação secreta 123", "{m}");
            let long = "texto ".repeat(40);
            assert_eq!(cipher(m, &cipher(m, &long, true, "k").unwrap(), false, "k").unwrap(), long);
        }
        let g = cipher("aes-gcm", "oi", true, "k").unwrap();
        assert_eq!(cipher("aes-gcm", &g, false, "k").unwrap(), "oi");
        assert_eq!(cipher("aes-gcm", &g, false, "outra"), Err(Bad::Key));
        assert_eq!(identify(&g)[0], Guess::Cipher("DarkHub AES-256-GCM", "aes-gcm"));
    }
    /// Made by OpenSSL 4.1: as it does by itself, and with `-pbkdf2`.
    #[test]
    fn opens_what_openssl_encrypted() {
        for (m, s) in [("aes", "U2FsdGVkX19/a07hl0j2dD8SvJmCHZgfz8Bl9VMdT8E="), ("aes", "U2FsdGVkX18V2r71HHBc5qeidO/jkblGB//8lGMPinU="), ("tripledes", "U2FsdGVkX1/Xu+TlWBk2J4yllHZ8SF+RDeDQvzK3/nQ="), ("tripledes", "U2FsdGVkX19z1riE08OgHK7GtnIdrh0/01Ceskt57OU=")] {
            assert_eq!((cipher(m, s, false, "chave"), cipher(m, s, false, "outra")), (Ok("ação 123".into()), Err(Bad::Key)), "{m} {s}");
        }
    }
    #[test]
    fn known_hashes() {
        let get = |s: &str, k: &str, n| hashes(s.as_bytes(), k.as_bytes()).into_iter().find(|x| x.0 == n).unwrap().1;
        assert_eq!(get("", "", "MD5"), "d41d8cd98f00b204e9800998ecf8427e");
        assert_eq!(get("", "", "SHA3-256"), "a7ffc6f8bf1ed76651c14756a061d662f580ff4de43b49fa82d80a4b80f8434a");
        assert_eq!(get("", "", "Keccak-256"), "c5d2460186f7233c927e7db2dcc703c0e500b653ca82273b7bfad8045d85a470");
        assert_eq!(get("", "", "RIPEMD-160"), "9c1185a5c5e9fc54612808977ee8f548b2258d31");
        assert_eq!(get("The quick brown fox jumps over the lazy dog", "key", "SHA-256"), "f7bc83f430538424b13298e6aa6fb143ef4d59a14946175997479dbc2d1a3cd8");
    }
    /// Against Python's hashlib and hmac, with a key longer than any block.
    #[test]
    fn every_hash_against_another_program() {
        let key = "k".repeat(200);
        let (plain, keyed) = (hashes(b"abc", b""), hashes(b"abc", key.as_bytes()));
        for (n, h, m) in [
            ("MD5", "900150983cd24fb0d6963f7d28e17f72", "7ef8227eb2b17dfa84429313"),
            ("SHA-1", "a9993e364706816aba3e25717850c26c9cd0d89d", "825ab55bf90c797c40d1063e"),
            ("SHA-224", "23097d223405d8228642a477bda255b32aadbce4bda0b3f7e36c9da7", "295dc535ec918d600acea22c"),
            ("SHA-384", "cb00753f45a35e8bb5a03d699ac65007272c32ab0eded1631a8b605a43ff5bed8086072ba1e7cc2358baeca134c825a7", "88d48bad4ff0f4e74f8a79bf"),
            ("SHA-512", "ddaf35a193617abacc417349ae20413112e6fa4e89a97ea20a9eeee64b55d39a2192992a274fc1a836ba3c23a3feebbd454d4423643ce80e2a9ac94fa54ca49f", "600057e6cba9ce3e078c0ae3"),
            ("SHA3-512", "b751850b1a57168a5693cd924b6b096e08f621827444f70d884f5d0240d2712e10e116e9192af3c91a7ec57647e3934057340b4cf408d5a56592f8274eec53f0", "fe39336ae4e29b5cc9b5a1e3"),
            ("RIPEMD-160", "8eb208f7e05d987a9b044a8e98c6b087f15a0bfc", "0dc81cb8bb93b577792a4268"),
        ] {
            let get = |l: &[(&'static str, String)]| l.iter().find(|x| x.0 == n).unwrap().1.clone();
            assert!(get(&plain) == h && get(&keyed).starts_with(m), "{n}");
        }
    }
    #[test]
    fn guesses() {
        use Guess::*;
        assert_eq!(identify("eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiIxIn0.x"), [Mode("jwt")]);
        assert_eq!(identify("d41d8cd98f00b204e9800998ecf8427e")[0], Hash("MD5 / NTLM"));
        assert_eq!(identify("01000001"), [Mode("binary"), Mode("hex"), Mode("base64")]);
        assert_eq!(identify("a%20b &amp; c"), [Mode("url"), Mode("html")]);
        assert!(identify("  ").is_empty() && identify("olá mundo").is_empty());
    }
    #[test]
    fn what_can_be_read_comes_first() {
        use Guess::*;
        assert_eq!(read("T2zDoSwgbXVuZG8h"), [(Mode("base64"), Some(Ok("Olá, mundo!".into())))]);
        // "48656c6c6f212121" has the letters of base64 too, and only as hexadecimal is it a text
        let all = read("48656c6c6f212121");
        assert_eq!(all, [(Mode("hex"), Some(Ok("Hello!!!".into())))]);
        // a plain word is only a weak guess, and what is not of a format is not offered
        assert!(matches!(read("senha123")[0].1, Some(Err(Bad::Binary(_)))) && read("oi, tudo bem?").is_empty());
        assert_eq!(read("5f4dcc3b5aa765d61d8327deb882cf99")[0], (Hash("MD5 / NTLM"), None));
    }
    #[test]
    fn files_are_hashed_and_compared() {
        let d = crate::vault::tests::Dir::new("hashes");
        std::fs::create_dir_all(&d.0).unwrap();
        let (f, done) = (d.0.join("a.bin"), AtomicU64::new(0));
        std::fs::write(&f, vec![7u8; (1 << 20) + 5]).unwrap();
        let all = file_hashes(&f, &done, &AtomicBool::new(false)).unwrap();
        assert_eq!((done.into_inner(), &all[2].1), ((1 << 20) + 5, &dh_core::web::sha256_file(&f).unwrap()));
        assert!(all.iter().all(|(n, h)| hashes(&std::fs::read(&f).unwrap(), b"").contains(&(n, h.clone()))));
        assert!(file_hashes(&f, &AtomicU64::new(0), &AtomicBool::new(true)).is_err());
        let line = format!("SHA256: {}  a.bin", all[2].1.to_uppercase());
        assert_eq!((published(&line), published("abc")), (Some(all[2].1.clone()), None));
    }
}
