//! The list of passwords that a browser or another manager exports as CSV.
use crate::vault::{self, Draft, Secret};
use std::borrow::Cow;

pub const MAX_FILE: u64 = 16 << 20;

/// What Windows-1252 has where ISO 8859-1 has control codes, from 0x80. The five that mean nothing stay as they are.
const HIGH: [char; 32] = [
    '€', '\u{81}', '‚', 'ƒ', '„', '…', '†', '‡', 'ˆ', '‰', 'Š', '‹', 'Œ', '\u{8d}', 'Ž', '\u{8f}',
    '\u{90}', '\u{2018}', '\u{2019}', '\u{201c}', '\u{201d}', '•', '\u{2013}', '\u{2014}', '˜', '™', 'š', '›', 'œ', '\u{9d}', 'ž', 'Ÿ',
];
/// The file as text: UTF-8 as the browsers write it, UTF-16 of PowerShell, or the Windows-1252 that Excel leaves when somebody
/// opens the list there and saves it. Without the last one a single accent made the whole list be refused.
pub fn text(b: &[u8]) -> Secret {
    // sized ahead: a text that grows leaves its old copy, with passwords, in memory
    let mut out = Secret::new(String::with_capacity(b.len() * 3));
    if let Ok(s) = std::str::from_utf8(b) {
        out.push_str(s);
    } else if let Some(b) = b.strip_prefix(&[0xff, 0xfe]) {
        char::decode_utf16(b.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]]))).for_each(|c| out.push(c.unwrap_or('\u{fffd}')));
    } else {
        b.iter().for_each(|c| out.push(if (0x80..0xa0).contains(c) { HIGH[usize::from(c - 0x80)] } else { char::from(*c) }));
    }
    out
}

/// A field in quotes may hold separators, line breaks and quotes: doubled or, with `slash`, after a `\`. None: a quote never closes.
fn rows(text: &str, sep: u8, slash: bool) -> Option<Vec<Vec<Cow<'_, str>>>> {
    let b = text.as_bytes();
    let (mut all, mut row, mut at) = (vec![], vec![], 0);
    loop {
        let quoted = b.get(at) == Some(&b'"');
        at += usize::from(quoted);
        let from = at;
        while quoted {
            at += match *b.get(at)? {
                b'\\' if slash => 2,
                b'"' if !slash && b.get(at + 1) == Some(&b'"') => 2,
                b'"' => break,
                _ => 1,
            };
        }
        let closed = at;
        at += b[at..].iter().position(|c| *c == sep || matches!(c, b'\r' | b'\n')).unwrap_or(b.len() - at);
        row.push(match &text[from..if quoted { closed } else { at }] {
            s if quoted && slash && s.contains('\\') => s.replace("\\\"", "\"").replace("\\\\", "\\").into(),
            s if quoted && !slash && s.contains('"') => s.replace("\"\"", "\"").into(),
            s => Cow::Borrowed(s),
        });
        if b.get(at) == Some(&sep) {
            at += 1;
            continue;
        }
        let r = std::mem::take(&mut row);
        if r.len() > 1 || !r[0].is_empty() {
            all.push(r);
        }
        at += if b[at..].starts_with(b"\r\n") { 2 } else { 1 };
        if at >= b.len() {
            return Some(all);
        }
    }
}

/// The logins, and how many rows have no password or no site. None: this is not a list of passwords, or it is cut short.
/// Knows the columns of Chrome, Edge, Firefox, Safari, Bitwarden, 1Password, LastPass and KeePass.
pub fn read(text: &str) -> Option<(Vec<Draft>, usize)> {
    let text = text.trim_start_matches(['\u{feff}', '\r', '\n']);
    let head = text.lines().next()?;
    let sep = [b',', b';'].into_iter().find(|s| head.contains(char::from(*s))).unwrap_or(b'\t'); // Excel saves with ";" in many countries
    let mut rows = rows(text, sep, head.contains("\"Login Name\"") && head.contains("\"Web Site\""))?.into_iter(); // only KeePass 1 has these, and it writes `\"`
    let head: Vec<String> = rows.next()?.iter().map(|h| h.trim().to_lowercase()).collect();
    let find = |names: &[&str]| names.iter().find_map(|n| head.iter().position(|h| h == n));
    let password = find(&["password", "login_password"])?;
    let (url, name) = (find(&["url", "login_uri", "website", "web site", "urls", "site"]), find(&["name", "title", "account"]));
    url.or(name)?;
    let (user, totp) = (find(&["username", "login_username", "login name", "user name", "user", "login"]), find(&["totp", "login_totp", "otpauth", "otp"]));
    let texts: Vec<usize> = (0..head.len()).filter(|n| ["note", "notes", "comments", "extra", "fields"].contains(&head[*n].as_str())).collect();
    let (mut all, mut bad) = (vec![], 0);
    for mut r in rows {
        let mut take = |n: Option<usize>| n.and_then(|n| r.get_mut(n)).map(std::mem::take).unwrap_or_default().into_owned();
        let password = Secret::from(take(Some(password)));
        let (url, name) = (take(url), take(name));
        let (url, name) = (url.split(",http").next().unwrap_or_default().trim(), name.trim()); // Bitwarden puts all the addresses together
        let site = if url.is_empty() { name } else { url };
        if password.is_empty() || site.is_empty() {
            bad += 1;
            continue;
        }
        let mut totp = Secret::from(take(totp));
        let mut notes = Secret::default();
        let mut note = |s: &str| if !s.trim().is_empty() {
            if !notes.is_empty() {
                notes.push('\n');
            }
            notes.push_str(s.trim());
        };
        // what has no place of its own here is not lost
        if !site.to_lowercase().contains(&name.to_lowercase()) {
            note(name);
        }
        texts.iter().for_each(|n| note(&Secret::from(take(Some(*n)))));
        if vault::totp(&totp, 0).is_none() {
            note(&std::mem::take(&mut totp));
        }
        all.push(Draft { site: site.into(), username: take(user).trim().into(), password, notes, totp });
    }
    Some((all, bad))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_each_program_exports() {
        let got = |s: &str| read(s).map(|(l, bad)| (l.iter().map(|d| [&d.site, &d.username, &*d.password, &*d.notes, &*d.totp].map(String::from)).collect::<Vec<_>>(), bad));
        for (text, want, refused) in [
            // Chrome and Edge, as they write it: BOM, CRLF, a comma, a quote and a line break inside
            ("\u{feff}name,url,username,password,note\r\nexemplo.com,https://exemplo.com/a,ana,\"a,\"\"b\"\"\r\nc\",\r\nx.com,https://x.com/,,,\r\n", ["https://exemplo.com/a", "ana", "a,\"b\"\r\nc", "", ""], 1),
            ("\"url\",\"username\",\"password\",\"httpRealm\",\"formActionOrigin\",\"guid\"\n\"https://a.com\",\"u\",\" p \",,\"\",\"{1}\"", ["https://a.com", "u", " p ", "", ""], 0),
            ("folder,favorite,type,name,notes,fields,reprompt,login_uri,login_username,login_password,login_totp\n,,login,Trabalho,oi,pin: 1,0,\"https://a.com,https://b.com\",u,p,JBSWY3DP\n,,note,Só texto,x,,0,,,,", ["https://a.com", "u", "p", "Trabalho\noi\npin: 1", "JBSWY3DP"], 1),
            ("Title,Url,Username,Password,OTPAuth,Favorite,Archived,Tags,Notes\nBanco,,u,p,steam://ABC,false,false,,", ["Banco", "u", "p", "steam://ABC", ""], 0),
            ("\"Account\",\"Login Name\",\"Password\",\"Web Site\",\"Comments\"\n\"A\",\"u\",\"c:\\\\x\\\"y\",\"a.com\",\"\"", ["a.com", "u", "c:\\x\"y", "", ""], 0),
            ("url;username;password\na.com;u;p,1\n\n", ["a.com", "u", "p,1", "", ""], 0),
        ] {
            assert_eq!(got(text), Some((vec![want.map(String::from)], refused)), "{text}");
        }
        // saved again by Excel, and by PowerShell
        let list = "url;username;password\na.com;joão;sen\u{2019}ã€\n";
        let ansi: Vec<u8> = list.chars().map(|c| match c { '€' => 0x80, '\u{2019}' => 0x92, c => c as u8 }).collect();
        let wide: Vec<u8> = list.encode_utf16().fold(vec![0xff, 0xfe], |mut v, c| { v.extend(c.to_le_bytes()); v });
        for b in [list.as_bytes(), &ansi, &wide] {
            assert_eq!(got(&text(b)), Some((vec![["a.com", "joão", "sen\u{2019}ã€", "", ""].map(String::from)], 0)));
        }
        assert!(read(&text(&[0x89, b'P', b'N', b'G', 0, 0xff, 0x0a, 0x81])).is_none());
        for s in ["", "a,b\n1,2", "url,username\na,b", "username,password\na,b", "url,password\na.com,\"cortado", "{\"version\": 1}"] {
            assert!(read(s).is_none(), "{s}");
        }
    }
}
