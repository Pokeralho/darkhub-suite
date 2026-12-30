//! What a file really is, by its first bytes.
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Family {
    Image,
    Audio,
    Video,
    Pdf,
    Office,
    Pe,
    Other,
}
use Family::*;

pub struct Type {
    pub id: &'static str,
    pub family: Family,
    pub label: &'static str,
    pub mime: &'static str,
    exts: &'static [&'static str],
}
const fn ty(id: &'static str, family: Family, label: &'static str, mime: &'static str, exts: &'static [&'static str]) -> Type {
    Type { id, family, label, mime, exts }
}
const TYPES: &[Type] = &[
    ty("unknown", Other, "?", "application/octet-stream", &[]),
    ty("jpeg", Image, "JPEG", "image/jpeg", &["jpg", "jpeg", "jpe", "jfif"]),
    ty("png", Image, "PNG", "image/png", &["png"]),
    ty("webp", Image, "WebP", "image/webp", &["webp"]),
    ty("tiff", Image, "TIFF", "image/tiff", &["tif", "tiff"]),
    ty("raw", Image, "RAW (TIFF)", "image/x-raw", &[]),
    ty("heic", Image, "HEIC/HEIF", "image/heic", &["heic", "heif", "hif"]),
    ty("avif", Image, "AVIF", "image/avif", &["avif"]),
    ty("jxl", Image, "JPEG XL", "image/jxl", &["jxl"]),
    ty("gif", Image, "GIF", "image/gif", &["gif"]),
    ty("bmp", Image, "BMP", "image/bmp", &["bmp", "dib"]),
    ty("ico", Image, "ICO", "image/x-icon", &["ico"]),
    ty("svg", Image, "SVG", "image/svg+xml", &["svg"]),
    ty("mp3", Audio, "MP3", "audio/mpeg", &["mp3"]),
    ty("flac", Audio, "FLAC", "audio/flac", &["flac"]),
    ty("ogg", Audio, "Ogg (Vorbis/Opus)", "audio/ogg", &["ogg", "oga", "opus"]),
    ty("m4a", Audio, "M4A/AAC (MP4)", "audio/mp4", &["m4a", "m4b", "m4p"]),
    ty("aac", Audio, "AAC (ADTS)", "audio/aac", &["aac"]),
    ty("wav", Audio, "WAV", "audio/wav", &["wav"]),
    ty("mp4", Video, "MP4", "video/mp4", &["mp4", "m4v", "3gp", "3g2"]),
    ty("mov", Video, "QuickTime MOV", "video/quicktime", &["mov", "qt"]),
    ty("mkv", Video, "Matroska", "video/x-matroska", &["mkv", "mka", "mks"]),
    ty("webm", Video, "WebM", "video/webm", &["webm"]),
    ty("avi", Video, "AVI", "video/x-msvideo", &["avi"]),
    ty("pdf", Pdf, "PDF", "application/pdf", &["pdf"]),
    ty("docx", Office, "Word (OOXML)", "application/vnd.openxmlformats-officedocument.wordprocessingml.document", &["docx", "docm", "dotx"]),
    ty("xlsx", Office, "Excel (OOXML)", "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet", &["xlsx", "xlsm", "xltx"]),
    ty("pptx", Office, "PowerPoint (OOXML)", "application/vnd.openxmlformats-officedocument.presentationml.presentation", &["pptx", "pptm", "potx"]),
    ty("epub", Other, "EPUB", "application/epub+zip", &["epub"]),
    ty("zip", Other, "ZIP", "application/zip", &["zip", "jar", "apk", "nupkg", "vsix", "odt", "ods", "odp"]),
    ty("ole", Other, "OLE2 (doc/xls/msi)", "application/x-ole-storage", &["doc", "xls", "ppt", "msi", "msg"]),
    ty("pe", Pe, "Windows PE (exe/dll)", "application/vnd.microsoft.portable-executable", &["exe", "dll", "sys", "ocx", "cpl", "scr", "drv", "efi", "mui", "node"]),
    ty("elf", Other, "ELF", "application/x-elf", &["elf", "so", "o"]),
    ty("rar", Other, "RAR", "application/vnd.rar", &["rar"]),
    ty("7z", Other, "7-Zip", "application/x-7z-compressed", &["7z"]),
    ty("gzip", Other, "GZIP", "application/gzip", &["gz", "tgz", "svgz"]),
    ty("font", Other, "TTF/OTF", "font/sfnt", &["ttf", "otf", "ttc"]),
    ty("text", Other, "TXT", "text/plain", &[]),
];

const RAW_EXT: [&str; 9] = ["dng", "cr2", "nef", "arw", "orf", "rw2", "pef", "srw", "raf"];

pub struct Kind {
    pub ty: &'static Type,
    pub ext: String,
    pub size: u64,
    pub head: Vec<u8>,
}
impl Kind {
    /// The name says one thing and the content another.
    pub fn wrong_ext(&self) -> bool {
        !self.ext.is_empty() && !self.ty.exts.is_empty() && !self.ty.exts.contains(&self.ext.as_str())
    }
}

fn has(b: &[u8], what: &str) -> bool {
    b.windows(what.len()).any(|w| w == what.as_bytes())
}

pub fn detect(b: &[u8], ext: &str, tail: &[u8]) -> &'static Type {
    let at = |i: usize, s: &[u8]| b.get(i..i + s.len()) == Some(s);
    let find = |s: &str| has(b, s) || has(tail, s);
    let id = if at(0, b"\xff\xd8\xff") {
        "jpeg"
    } else if at(0, b"\x89PNG\r\n\x1a\n") {
        "png"
    } else if at(0, b"\xff\x0a") || at(0, b"\0\0\0\x0cJXL ") {
        "jxl"
    } else if at(0, b"RIFF") && at(8, b"WEBP") {
        "webp"
    } else if at(0, b"RIFF") && at(8, b"WAVE") {
        "wav"
    } else if at(0, b"RIFF") && at(8, b"AVI ") {
        "avi"
    } else if at(0, b"II*\0") || at(0, b"MM\0*") || at(0, b"II+\0") || at(0, b"MM\0+") {
        if RAW_EXT.contains(&ext) { "raw" } else { "tiff" }
    } else if at(0, b"IIRO") || at(0, b"IIRS") || at(0, b"MMOR") || at(0, b"IIU\0") || at(0, b"FUJIFILMCCD-RAW") || at(4, b"ftypcrx ") {
        "raw" // Olympus, Panasonic, Fujifilm and the newest of Canon, which is no video
    } else if at(4, b"ftyp") {
        let end = u32::from_be_bytes([b[0], b[1], b[2], b[3]]) as usize;
        let brands = b.get(8..end.clamp(16, 256).min(b.len())).unwrap_or(b"");
        match brands.get(..4).unwrap_or(b"") {
            b"heic" | b"heix" | b"hevc" | b"heim" | b"heis" | b"mif1" | b"msf1" => if has(brands, "avif") { "avif" } else { "heic" },
            b"avif" | b"avis" => "avif",
            b"M4A " | b"M4B " | b"M4P " => "m4a",
            b"qt  " => "mov",
            _ => match ext {
                "m4a" | "m4b" => "m4a",
                "mov" => "mov",
                _ => "mp4",
            },
        }
    } else if at(0, b"ID3") || (b.len() > 1 && b[0] == 0xff && b[1] & 0xe0 == 0xe0 && b[1] & 6 != 0 && b[1] != 0xfe) {
        "mp3"
    } else if b.len() > 1 && b[0] == 0xff && b[1] & 0xf6 == 0xf0 {
        "aac"
    } else if at(0, b"fLaC") {
        "flac"
    } else if at(0, b"OggS") {
        "ogg"
    } else if at(0, b"\x1a\x45\xdf\xa3") {
        if has(b, "webm") { "webm" } else { "mkv" }
    } else if at(0, b"%PDF-") {
        "pdf"
    } else if at(0, b"PK\x03\x04") {
        if at(30, b"mimetype") && find("application/epub+zip") {
            "epub"
        } else if find("[Content_Types].xml") {
            if find("word/") { "docx" } else if find("xl/") { "xlsx" } else if find("ppt/") { "pptx" } else { "zip" }
        } else {
            "zip"
        }
    } else if at(0, b"MZ") {
        "pe"
    } else if at(0, b"\x7fELF") {
        "elf"
    } else if at(0, b"GIF8") {
        "gif"
    } else if at(0, b"BM") && at(6, &[0; 4]) {
        "bmp"
    } else if at(0, b"\0\0\x01\0") {
        "ico"
    } else if at(0, b"\xd0\xcf\x11\xe0\xa1\xb1\x1a\xe1") {
        "ole"
    } else if at(0, b"Rar!") {
        "rar"
    } else if at(0, b"7z\xbc\xaf\x27\x1c") {
        "7z"
    } else if at(0, b"\x1f\x8b") {
        "gzip"
    } else if at(0, b"\0\x01\0\0") || at(0, b"OTTO") || at(0, b"ttcf") {
        "font"
    } else {
        let text = String::from_utf8_lossy(b).trim_start_matches('\u{feff}').trim_start().to_lowercase();
        if text.starts_with("<svg") || (text.starts_with('<') && (text.contains("<svg") || ext == "svg")) {
            "svg"
        } else if (!b.is_empty() && !b.contains(&0)) || (at(0, b"\xff\xfe") || at(0, b"\xfe\xff")) && String::from_utf16(&b[2..].chunks_exact(2).map(|c| if b[0] == 0xff { u16::from_le_bytes([c[0], c[1]]) } else { u16::from_be_bytes([c[0], c[1]]) }).filter(|c| !(0xd800..0xe000).contains(c)).collect::<Vec<_>>()).is_ok_and(|s| !s.contains('\0')) {
            "text"
        } else {
            "unknown"
        }
    };
    TYPES.iter().find(|t| t.id == id).unwrap_or(&TYPES[0])
}

pub fn probe(file: &Path) -> std::io::Result<Kind> {
    let mut f = std::fs::File::open(file)?;
    let size = f.metadata()?.len();
    let mut head = vec![];
    f.by_ref().take(256).read_to_end(&mut head)?;
    let mut tail = vec![];
    if head.starts_with(b"PK") {
        f.seek(SeekFrom::Start(size.saturating_sub(65536)))?;
        f.take(65536).read_to_end(&mut tail)?;
    }
    let ext = crate::tool::ext(file);
    Ok(Kind { ty: detect(&head, &ext, &tail), ext, size, head })
}

pub fn hex(b: &[u8]) -> String {
    b.chunks(16).enumerate().map(|(i, r)| {
        let h: Vec<String> = r.iter().map(|x| format!("{x:02x}")).collect();
        let a: String = r.iter().map(|x| if (0x20..0x7f).contains(x) { *x as char } else { '.' }).collect();
        format!("{:08x}  {:<47}  {a}", i * 16, h.join(" "))
    }).collect::<Vec<_>>().join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn detection() {
        for (b, e, id) in [
            (&b"\xff\xd8\xff\xe0"[..], "png", "jpeg"), (b"II*\0....", "nef", "raw"), (b"II*\0....", "tif", "tiff"),
            (b"\0\0\0\x18ftypmif1\0\0\0\0avifmiaf", "", "avif"), (b"\0\0\0\x14ftypisom\0\0\0\0", "mp4", "mp4"), (b"\0\0\0\x14ftyp", "", "mp4"),
            (b"PK\x03\x04", "docx", "zip"), (b"MZ\x90", "exe", "pe"), (b"<?xml version='1.0'?><svg>", "", "svg"), (b"ola", "txt", "text"), (b"", "", "unknown"),
            // a CR3 taken for a video would come out of ffmpeg without the photo
            (b"\0\0\0\x18ftypcrx \0\0\0\x01", "cr3", "raw"), (b"IIRO\x08\0", "orf", "raw"), (b"IIU\0\x18", "rw2", "raw"), (b"\xff\xf1\x50\x80", "aac", "aac"), (b"\xff\xfb\x90\0", "mp3", "mp3"),
            (b"\xff\xfeo\0l\0", "txt", "text"), (b"\xff\xfe\0\0\0\0", "", "unknown"),
        ] {
            assert_eq!(detect(b, e, b"").id, id, "{b:?}");
        }
        assert_eq!(detect(b"PK\x03\x04", "x", b"[Content_Types].xml xl/workbook.xml").id, "xlsx");
        assert!(hex(b"ab\0").starts_with("00000000  61 62 00 "));
    }
}
