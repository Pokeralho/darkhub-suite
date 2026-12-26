//! Text files read and written back in the same encoding, mark and line endings.
use std::path::Path;

#[derive(Clone, Copy, PartialEq, Debug, Default, serde::Serialize, serde::Deserialize)]
pub enum Encoding {
    #[default]
    Utf8,
    Utf8Bom,
    Utf16Le,
    Utf16Be,
    /// Windows-1252: the usual one of old files in Portuguese and English. Every byte survives the round trip.
    Ansi,
}
pub const ENCODINGS: [(Encoding, &str); 5] = [(Encoding::Utf8, "UTF-8"), (Encoding::Utf8Bom, "UTF-8 BOM"), (Encoding::Utf16Le, "UTF-16 LE"), (Encoding::Utf16Be, "UTF-16 BE"), (Encoding::Ansi, "Windows-1252")];

#[derive(Clone, Copy, PartialEq, Debug, Default, serde::Serialize, serde::Deserialize)]
pub enum Eol {
    #[default]
    CrLf,
    Lf,
    Cr,
}
pub const EOLS: [(Eol, &str); 3] = [(Eol::CrLf, "CRLF"), (Eol::Lf, "LF"), (Eol::Cr, "CR")];

#[derive(Debug, PartialEq, Clone)]
pub struct Text {
    /// With `\n` alone.
    pub text: String,
    pub encoding: Encoding,
    pub eol: Eol,
    /// The file mixed line endings: `eol` is the most used one.
    pub mixed: bool,
}

/// `None` when the bytes are not text.
pub fn decode(b: &[u8]) -> Option<Text> {
    let wide = |b: &[u8], big: bool| {
        (b.len() % 2 == 0).then(|| b.chunks(2).map(|c| if big { u16::from_be_bytes([c[0], c[1]]) } else { u16::from_le_bytes([c[0], c[1]]) }).collect::<Vec<_>>()).and_then(|u| String::from_utf16(&u).ok())
    };
    let (s, encoding) = if let Some(b) = b.strip_prefix(b"\xef\xbb\xbf") {
        (String::from_utf8(b.to_vec()).ok()?, Encoding::Utf8Bom)
    } else if let Some(b) = b.strip_prefix(b"\xff\xfe") {
        (wide(b, false)?, Encoding::Utf16Le)
    } else if let Some(b) = b.strip_prefix(b"\xfe\xff") {
        (wide(b, true)?, Encoding::Utf16Be)
    } else if b.contains(&0) {
        return None;
    } else {
        match std::str::from_utf8(b) {
            Ok(s) => (s.to_string(), Encoding::Utf8),
            Err(_) => (encoding_rs::WINDOWS_1252.decode_without_bom_handling(b).0.into_owned(), Encoding::Ansi),
        }
    };
    if s.contains('\0') {
        return None;
    }
    let crlf = s.matches("\r\n").count();
    let (cr, lf) = (s.matches('\r').count() - crlf, s.matches('\n').count() - crlf);
    let eol = if crlf + cr + lf == 0 { Eol::default() } else if lf >= crlf && lf >= cr { Eol::Lf } else if crlf >= cr { Eol::CrLf } else { Eol::Cr };
    let text = if crlf + cr > 0 { s.replace("\r\n", "\n").replace('\r', "\n") } else { s };
    Some(Text { text, encoding, eol, mixed: [crlf, cr, lf].iter().filter(|n| **n > 0).count() > 1 })
}

/// `None` when the encoding has no place for some character of the text.
pub fn encode(text: &str, encoding: Encoding, eol: Eol) -> Option<Vec<u8>> {
    let s = match eol {
        Eol::Lf => text.to_string(),
        Eol::CrLf => text.replace('\n', "\r\n"),
        Eol::Cr => text.replace('\n', "\r"),
    };
    Some(match encoding {
        Encoding::Utf8 => s.into_bytes(),
        Encoding::Utf8Bom => [b"\xef\xbb\xbf", s.as_bytes()].concat(),
        Encoding::Utf16Le => [0xfeff].into_iter().chain(s.encode_utf16()).flat_map(u16::to_le_bytes).collect(),
        Encoding::Utf16Be => [0xfeff].into_iter().chain(s.encode_utf16()).flat_map(u16::to_be_bytes).collect(),
        Encoding::Ansi => {
            let (b, _, lost) = encoding_rs::WINDOWS_1252.encode(&s);
            if lost {
                return None;
            }
            b.into_owned()
        }
    })
}

/// `Ok(None)`: not text. `max` guards the editor, which lays out the whole file.
pub fn read(file: &Path, max: u64) -> Result<Option<Text>, String> {
    let n = std::fs::metadata(file).map_err(|e| e.to_string())?.len();
    if n > max {
        let t = dh_core::i18n::I18n::new(dh_core::settings::lang());
        let s = t.tx("O arquivo tem {n} e o limite aqui é {max}.", "The file has {n} and the limit here is {max}.");
        return Err(s.replace("{n}", &t.bytes(n as f64)).replace("{max}", &t.bytes(max as f64)));
    }
    Ok(decode(&std::fs::read(file).map_err(|e| e.to_string())?))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn every_encoding_comes_back_the_same() {
        for b in [&b"a\xc3\xa7\r\nb\r\n"[..], b"\xef\xbb\xbfx\ny", b"\xff\xfea\0\r\0\n\0", b"\xfe\xff\0a\0\n", b"a\xe7\xe3o\x81\x8d\r\nfim", b"velho\rmac\r", b"", b"uma linha"] {
            let t = decode(b).unwrap();
            assert_eq!(encode(&t.text, t.encoding, t.eol).unwrap(), b, "{t:?}");
            assert!(!t.mixed && !t.text.contains('\r'));
        }
        assert_eq!(decode(b"a\xe7\xe3o").unwrap().text, "ação");
        let m = decode(b"a\r\nb\r\nc\nd").unwrap();
        assert!(m.mixed && m.eol == Eol::CrLf);
        assert!(decode(b"MZ\0\0").is_none() && decode(b"\xff\xfea").is_none());
        assert!(encode("日本", Encoding::Ansi, Eol::Lf).is_none());
    }
}
