//! Metadata of any file: reads everything ExifTool knows and writes with the program that is safe for the format.
//! Every write goes to a new file, is read back and compared, and only then takes the place of the original.
use crate::kind::{self, Family, Kind};
use crate::tool::{self, Out};
use chrono::{DateTime, Local, TimeZone, Utc};
use serde_json::Value;
use std::collections::BTreeMap;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::LazyLock;
use std::sync::atomic::AtomicBool;
use std::time::Duration;

type R<T> = Result<T, String>;
pub type Tags = Vec<(String, String)>;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Shape {
    Text,
    Long,
    List,
    Date,
    Year,
    Number,
}
use Shape::*;

/// `read`: ExifTool tags, the first with a value wins. `write`: the tags written. `ff`: the ffmpeg name; then `read` are tag names in any group.
#[derive(Clone, Copy)]
pub struct Field {
    pub key: &'static str,
    pub shape: Shape,
    read: &'static [&'static str],
    write: &'static [&'static str],
    ff: &'static str,
}
const fn f(key: &'static str, shape: Shape, read: &'static [&'static str], write: &'static [&'static str]) -> Field {
    Field { key, shape, read, write, ff: "" }
}
const fn both(key: &'static str, shape: Shape, tags: &'static [&'static str]) -> Field {
    f(key, shape, tags, tags)
}
const fn ff(key: &'static str, shape: Shape, ff: &'static str, read: &'static [&'static str]) -> Field {
    Field { key, shape, read, write: &[], ff }
}

const IMAGE: &[Field] = &[
    f("title", Text, &["XMP-dc:Title", "IPTC:ObjectName"], &["XMP-dc:Title"]),
    f("description", Long, &["IFD0:ImageDescription", "XMP-dc:Description", "IPTC:Caption-Abstract"], &["IFD0:ImageDescription", "XMP-dc:Description"]),
    f("artist", Text, &["IFD0:Artist", "XMP-dc:Creator", "IPTC:By-line"], &["IFD0:Artist", "XMP-dc:Creator"]),
    f("copyright", Text, &["IFD0:Copyright", "XMP-dc:Rights", "IPTC:CopyrightNotice"], &["IFD0:Copyright", "XMP-dc:Rights"]),
    f("keywords", List, &["XMP-dc:Subject", "IPTC:Keywords"], &["XMP-dc:Subject"]),
    f("creationDate", Date, &["ExifIFD:DateTimeOriginal", "ExifIFD:CreateDate", "XMP-xmp:CreateDate", "XMP-exif:DateTimeOriginal"], &["ExifIFD:DateTimeOriginal", "ExifIFD:CreateDate", "XMP-xmp:CreateDate"]),
    f("software", Text, &["IFD0:Software", "XMP-xmp:CreatorTool"], &["IFD0:Software", "XMP-xmp:CreatorTool"]),
];
const GIF: &[Field] = &[
    both("title", Text, &["XMP-dc:Title"]),
    both("description", Long, &["XMP-dc:Description"]),
    both("artist", Text, &["XMP-dc:Creator"]),
    both("copyright", Text, &["XMP-dc:Rights"]),
    both("keywords", List, &["XMP-dc:Subject"]),
    both("creationDate", Date, &["XMP-xmp:CreateDate"]),
    both("software", Text, &["XMP-xmp:CreatorTool"]),
];
const PDF: &[Field] = &[
    both("title", Text, &["PDF:Title", "XMP-dc:Title"]),
    both("author", Text, &["PDF:Author", "XMP-dc:Creator"]),
    both("subject", Long, &["PDF:Subject", "XMP-dc:Description"]),
    both("keywords", Text, &["PDF:Keywords", "XMP-pdf:Keywords"]),
    both("creator", Text, &["PDF:Creator", "XMP-xmp:CreatorTool"]),
    both("producer", Text, &["PDF:Producer", "XMP-pdf:Producer"]),
    both("creationDate", Date, &["PDF:CreateDate", "XMP-xmp:CreateDate"]),
    both("modifyDate", Date, &["PDF:ModifyDate", "XMP-xmp:ModifyDate"]),
];
const AUDIO: &[Field] = &[
    ff("title", Text, "title", &["Title"]),
    ff("artist", Text, "artist", &["Artist"]),
    ff("album", Text, "album", &["Album", "Product"]),
    ff("albumArtist", Text, "album_artist", &["Band", "AlbumArtist", "Albumartist", "Album_artist"]),
    ff("year", Year, "date", &["Year", "Date", "RecordingTime", "ContentCreateDate", "DateTimeOriginal", "DateCreated"]),
    ff("track", Number, "track", &["Track", "TrackNumber"]),
    ff("genre", Text, "genre", &["Genre"]),
    ff("composer", Text, "composer", &["Composer"]),
    ff("comment", Long, "comment", &["Comment", "Description"]),
];
// what the format has a place for, in the writer and in the reader
const WAV: &[Field] = &[AUDIO[0], AUDIO[1], AUDIO[2], AUDIO[4], AUDIO[6], AUDIO[8]];
const MOV: &[Field] = &[VIDEO[0], VIDEO[1], VIDEO[3], VIDEO[4]];
const AVI: &[Field] = &[VIDEO[0], VIDEO[1], VIDEO[3]];
const VIDEO: &[Field] = &[
    ff("title", Text, "title", &["Title"]),
    ff("artist", Text, "artist", &["Artist"]),
    ff("description", Long, "description", &["Description"]),
    ff("comment", Long, "comment", &["Comment"]),
    ff("creationDate", Date, "creation_time", &["CreateDate", "DateTimeOriginal", "CreationTime", "DateUTC"]),
];
// `read` is [part, element]
const OFFICE: &[Field] = &[
    both("title", Text, &["core", "dc:title"]),
    both("subject", Text, &["core", "dc:subject"]),
    both("author", Text, &["core", "dc:creator"]),
    both("keywords", Text, &["core", "cp:keywords"]),
    both("description", Long, &["core", "dc:description"]),
    both("lastModifiedBy", Text, &["core", "cp:lastModifiedBy"]),
    both("category", Text, &["core", "cp:category"]),
    both("company", Text, &["app", "Company"]),
    both("manager", Text, &["app", "Manager"]),
    both("creationDate", Date, &["core", "dcterms:created"]),
    both("modifiedDate", Date, &["core", "dcterms:modified"]),
];
const PE: &[&str] = &["FileDescription", "CompanyName", "ProductName", "FileVersion", "ProductVersion", "OriginalFileName", "InternalName", "LegalCopyright", "LegalTrademarks", "Comments", "MachineType", "TimeStamp", "Subsystem", "PEType", "LinkerVersion", "OSVersion"];

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Writer {
    None,
    Exiftool,
    Ffmpeg,
    Office,
}
#[derive(Clone, Copy)]
pub struct Plan {
    pub writer: Writer,
    pub fields: &'static [Field],
    /// Groups whose tags can be edited one by one.
    raw: Option<&'static str>,
    pub gps: bool,
    pub cover: bool,
}
pub fn plan(k: &Kind) -> Plan {
    let p = |writer, fields, raw, gps, cover| Plan { writer, fields, raw, gps, cover };
    match k.ty.id {
        "gif" => p(Writer::Exiftool, GIF, Some(r"^(XMP-[\w-]+|GIF)$"), false, false),
        "jpeg" | "png" | "webp" | "tiff" | "raw" | "heic" | "avif" | "jxl" => p(Writer::Exiftool, IMAGE, Some(r"^(IFD0|IFD1|ExifIFD|GPS|InteropIFD|IPTC|XMP-[\w-]+|Photoshop|PNG)$"), true, false),
        "pdf" => p(Writer::Exiftool, PDF, Some(r"^(PDF|XMP-[\w-]+)$"), false, false),
        "mp3" | "flac" | "m4a" => p(Writer::Ffmpeg, AUDIO, None, false, true),
        "ogg" => p(Writer::Ffmpeg, AUDIO, None, false, false),
        "wav" => p(Writer::Ffmpeg, WAV, None, false, false),
        "avi" => p(Writer::Ffmpeg, AVI, None, true, false),
        "mov" => p(Writer::Ffmpeg, MOV, None, true, false),
        "mp4" | "mkv" | "webm" => p(Writer::Ffmpeg, VIDEO, None, true, false),
        _ if k.ty.family == Family::Office => p(Writer::Office, OFFICE, None, false, false),
        _ => p(Writer::None, &[], None, false, false),
    }
}

fn re(s: &str) -> regex::Regex {
    regex::Regex::new(s).expect("fixed pattern")
}

/// Arguments go through standard input: no shell, no length limit, any character in names and values.
pub fn exiftool(exe: &Path, args: &[&str], cancel: &AtomicBool) -> R<Out> {
    let mut s = String::from("-charset\nfilename=utf8\n-charset\nutf8\n-api\nLargeFileSupport=1\n-api\nQuickTimeUTC=1\n-api\nStructFormat=JSONQ\n");
    for a in args {
        if a.starts_with(['#', ' ', '\t']) || a.contains(['\n', '\r', '\t', '\0']) || a.contains("= ") || a.ends_with(' ') {
            s += "#[CSTR]";
            s += &a.replace('\\', "\\\\").replace('\n', "\\n").replace('\r', "\\r").replace('\t', "\\t").replace('\0', "");
        } else {
            s += a;
        }
        s.push('\n');
    }
    let mut c = tool::gentle(exe);
    // without the settings file that could be beside it or in the folder of the person: it is a program, and it would run
    c.args(["-config", "", "-@", "-"]);
    tool::run(c, s.into_bytes(), Duration::from_secs(300), cancel)
}

pub fn read_tags(file: &Path) -> R<Tags> {
    let exe = tool::exiftool().ok_or("ExifTool?")?;
    let o = exiftool(&exe, &["-json", "-G1", "-a", &file.display().to_string()], &AtomicBool::new(false))?;
    let v: Value = serde_json::from_slice(&o.stdout).map_err(|_| o.why())?;
    let m = v.get(0).and_then(Value::as_object).ok_or_else(|| o.why())?;
    fn text(v: &Value) -> String {
        match v {
            Value::String(s) => s.clone(),
            Value::Array(a) => a.iter().map(text).collect::<Vec<_>>().join(", "),
            v => v.to_string(),
        }
    }
    Ok(m.iter().filter(|(k, _)| *k != "SourceFile").map(|(k, v)| (k.clone(), if k.starts_with("RIFF:") { riff(text(v)) } else { text(v) })).collect())
}
/// WAV and AVI do not say their encoding and ExifTool assumes Latin: text that reads as UTF-8 is UTF-8.
fn riff(s: String) -> String {
    let (b, _, lost) = encoding_rs::WINDOWS_1252.encode(&s);
    if lost { s } else { String::from_utf8(b.into_owned()).unwrap_or(s) }
}

fn split(key: &str) -> (&str, &str) {
    key.split_once(':').unwrap_or(("", key))
}
/// "0000:00:00 00:00:00" is how an unset date is printed.
fn empty(v: &str) -> bool {
    v.trim().is_empty() || (v.contains(':') && v.chars().all(|c| "0: .+-".contains(c)))
}
fn outside(group: &str) -> bool {
    ["File", "System", "Composite", "ExifTool"].contains(&group)
}
fn by_name<'a>(tags: &'a Tags, names: &[&str]) -> Option<&'a str> {
    names.iter().find_map(|n| tags.iter().find(|(k, v)| split(k).1 == *n && !outside(split(k).0) && !empty(v))).map(|t| t.1.as_str())
}
fn by_key<'a>(tags: &'a Tags, key: &str) -> Option<&'a str> {
    tags.iter().find(|(k, v)| k == key && !empty(v)).map(|t| t.1.as_str())
}
fn gps_tags(tags: &Tags) -> Vec<&str> {
    static GPS: LazyLock<regex::Regex> = LazyLock::new(|| re(r"(?i)^GPS|^Location(Information)?$|ISO6709|GPSCoordinates"));
    tags.iter().map(|t| t.0.as_str()).filter(|k| !outside(split(k).0) && split(k).1 != "GPSVersionID" && (split(k).0 == "GPS" || GPS.is_match(split(k).1))).collect()
}
fn cover_tag(tags: &Tags) -> Option<&str> {
    tags.iter().map(|t| t.0.as_str()).find(|k| ["Picture", "CoverArt"].contains(&split(k).1))
}

/// A date typed or stored in any of the usual spellings. Without a zone it is local time.
pub fn when(s: &str) -> Option<DateTime<Utc>> {
    static D: LazyLock<regex::Regex> = LazyLock::new(|| re(r"^\s*(\d{4})[-:/.](\d{1,2})[-:/.](\d{1,2})(?:[ T](\d{1,2}):(\d{2})(?::(\d{2})(?:\.\d+)?)?)?\s*(Z|[+-]\d{2}:?\d{2})?\s*$"));
    let c = D.captures(s)?;
    let n = |i: usize| c.get(i).map_or(Some(0), |m| m.as_str().parse::<u32>().ok());
    let d = chrono::NaiveDate::from_ymd_opt(n(1)? as i32, n(2)?, n(3)?)?.and_hms_opt(n(4)?, n(5)?, n(6)?)?;
    match c.get(7).map(|z| z.as_str()) {
        None => Some(Local.from_local_datetime(&d).earliest()?.to_utc()),
        Some("Z") => Some(d.and_utc()),
        Some(z) => {
            let m: i64 = z[1..].replace(':', "").parse().ok()?;
            let m = m / 100 * 60 + m % 100;
            Some((d - chrono::Duration::minutes(if z.starts_with('-') { -m } else { m })).and_utc())
        }
    }
}
/// Local time, as it is typed.
pub fn show_date(d: DateTime<Utc>) -> String {
    d.with_timezone(&Local).format("%Y-%m-%d %H:%M:%S").to_string()
}

fn same(shape: Shape, want: &str, got: &str) -> bool {
    let nl = |s: &str| s.replace("\r\n", "\n").replace('\r', "\n").trim().to_string();
    let digits = |s: &str| s.chars().filter(char::is_ascii_digit).collect::<String>();
    match shape {
        List => list(want) == list(got),
        Date => when(want).is_some() && when(want) == when(got),
        // ID3v2.3 keeps the year alone
        Year => digits(got).len() >= 4 && (digits(want).starts_with(&digits(got)) || digits(got).starts_with(&digits(want))),
        Number => {
            let n = |s: &str| s.split(|c: char| !c.is_ascii_digit()).next().and_then(|s| s.parse::<u32>().ok());
            n(want).is_some() && n(want) == n(got)
        }
        _ => nl(want) == nl(got),
    }
}
fn list(s: &str) -> Vec<&str> {
    s.split([',', ';']).map(str::trim).filter(|s| !s.is_empty()).collect()
}

pub struct Tag {
    pub key: String,
    pub value: String,
    pub writable: bool,
}
pub struct Info {
    pub path: PathBuf,
    pub kind: Kind,
    pub plan: Plan,
    /// The values of `plan.fields`, in the same order.
    pub values: Vec<String>,
    pub extra: Vec<(String, String)>,
    pub groups: Vec<(String, Vec<Tag>)>,
    pub gps: usize,
    /// The bytes and whether they can be shown.
    pub cover: Option<(Vec<u8>, bool)>,
    pub disk: Disk,
    pub warning: Option<String>,
}

fn value(f: &Field, tags: &Tags, parts: &Parts) -> Option<String> {
    let v = if f.read[0] == "core" || f.read[0] == "app" {
        element(parts.get(f.read[0]), f.read[1]).filter(|v| !v.is_empty())
    } else if f.ff.is_empty() {
        f.read.iter().find_map(|k| by_key(tags, k)).map(Into::into)
    } else {
        by_name(tags, f.read).map(Into::into)
    }?;
    Some(if f.shape == Date { when(&v).map_or(v, show_date) } else { v })
}

pub fn read(path: &Path) -> R<Info> {
    let disk = disk(path).map_err(|e| e.to_string())?;
    let kind = kind::probe(path).map_err(|e| e.to_string())?;
    let plan = plan(&kind);
    let (tags, mut warning) = match read_tags(path) {
        Ok(t) => (t, None),
        Err(e) => (vec![], Some(e)),
    };
    let mut parts = Parts::default();
    if plan.writer == Writer::Office {
        match office_parts(path) {
            Ok(p) => parts = p,
            Err(e) => warning = Some(e),
        }
    }
    let mut extra = vec![];
    for q in ["Application", "AppVersion", "Template", "TotalTime", "Pages", "Words", "Slides"] {
        extra.extend(element(&parts.app, q).map(|v| (q.to_string(), v)));
    }
    for q in ["cp:revision", "cp:lastPrinted"] {
        extra.extend(element(&parts.core, q).map(|v| (q[3..].to_string(), v)));
    }
    if kind.ty.family == Family::Pe {
        extra.extend(PE.iter().filter_map(|n| Some((n.to_string(), by_name(&tags, &[n])?.to_string()))));
    }
    let cover = cover_tag(&tags).and_then(|k| {
        let o = exiftool(&tool::exiftool()?, &["-b", &format!("-{k}"), &path.display().to_string()], &AtomicBool::new(false)).ok()?;
        let shown = o.stdout.len() <= 8 << 20 && image::guess_format(&o.stdout).is_ok();
        (!o.stdout.is_empty()).then_some((o.stdout, shown))
    });
    let raw = plan.raw.map(re);
    let mut groups: Vec<(String, Vec<Tag>)> = vec![];
    for (k, v) in &tags {
        let g = split(k).0;
        if g == "ExifTool" || g == "System" {
            continue;
        }
        // what describes the pixels of a PNG is not metadata, and ExifTool refuses to write it
        let pixels = g == "PNG" && ["ImageWidth", "ImageHeight", "BitDepth", "ColorType", "Compression", "Filter", "Interlace"].contains(&split(k).1);
        let writable = !pixels && raw.as_ref().is_some_and(|r| r.is_match(g)) && !v.starts_with("(Binary data ") && v.len() <= 4000;
        let value = if v.len() > 4000 { v.chars().take(4000).chain(['…']).collect() } else { v.clone() };
        let tag = Tag { key: k.clone(), value, writable };
        match groups.iter_mut().find(|x| x.0 == g) {
            Some(x) => x.1.push(tag),
            None => groups.push((g.into(), vec![tag])),
        }
    }
    Ok(Info { path: path.into(), values: plan.fields.iter().map(|f| value(f, &tags, &parts).unwrap_or_default()).collect(), extra, groups, gps: gps_tags(&tags).len(), cover, disk, warning, kind, plan })
}

#[derive(Clone, Debug, Default, PartialEq)]
pub enum Cover {
    #[default]
    Keep,
    Remove,
    New(PathBuf),
}
/// An empty value removes the field.
#[derive(Clone, Debug, Default)]
pub struct Edit {
    pub fields: BTreeMap<String, String>,
    pub raw: BTreeMap<String, String>,
    pub strip: bool,
    pub no_gps: bool,
    pub cover: Cover,
    /// `None` changes the file itself.
    pub out: Option<PathBuf>,
    pub backup: bool,
    pub keep_dates: bool,
}
impl Edit {
    pub fn changes(&self) -> usize {
        self.fields.len() + self.raw.len() + usize::from(self.strip) + usize::from(self.no_gps) + usize::from(self.cover != Cover::Keep)
    }
}
#[derive(Clone, Debug, PartialEq)]
pub struct Check {
    pub field: String,
    pub want: String,
    pub got: String,
    pub ok: bool,
}
#[derive(Debug)]
pub struct Saved {
    pub path: PathBuf,
    pub backup: Option<PathBuf>,
    pub checks: Vec<Check>,
    /// Asked for, but this format has no place for it.
    pub skipped: Vec<String>,
    /// The file was written, but its dates could not be put back.
    pub dates: Option<String>,
}
#[derive(Debug, PartialEq)]
pub enum Fail {
    Cancelled,
    /// Written: only the dates could not be put back.
    Dates(String),
    /// This format is read-only here.
    ReadOnly,
    Date(String),
    Track(String),
    CoverType,
    /// Read back different: the original was not touched.
    Differs(Vec<Check>),
    Other(String),
}
impl<T: ToString> From<T> for Fail {
    fn from(e: T) -> Self {
        match e.to_string() {
            e if e == "cancelled" => Self::Cancelled, // as `tool::run` says it
            e => Self::Other(e),
        }
    }
}

/// `no`: stops before the original is touched.
pub fn write(src: &Path, e: &Edit, no: &AtomicBool) -> Result<Saved, Fail> {
    let k = kind::probe(src)?;
    let p = plan(&k);
    let id = k.ty.id;
    if p.writer == Writer::None {
        return Err(Fail::ReadOnly);
    }
    let mut skipped: Vec<String> = e.fields.keys().filter(|k| !p.fields.iter().any(|f| f.key == **k)).cloned().collect();
    if e.cover != Cover::Keep && !p.cover {
        skipped.push("cover".into());
    }
    if e.no_gps && !p.gps && !e.strip {
        skipped.push("gps".into());
    }
    let mut set: Vec<(&Field, String)> = vec![];
    for f in p.fields {
        let Some(v) = e.fields.get(f.key) else { continue };
        let v = v.replace("\r\n", "\n").trim().to_string();
        if !v.is_empty() && f.shape == Date && when(&v).is_none() {
            return Err(Fail::Date(v));
        }
        if !v.is_empty() && f.shape == Number && !re(r"^\d+(/\d+)?$").is_match(&v) {
            return Err(Fail::Track(v));
        }
        set.push((f, v));
    }
    let raw = p.raw.map(re);
    let mut tags: Vec<(&str, &str)> = vec![];
    for (key, v) in &e.raw {
        if raw.as_ref().is_some_and(|r| r.is_match(split(key).0)) && re(r"^[\w-]+:[\w-]+$").is_match(key) {
            tags.push((key, v.trim()));
        } else {
            skipped.push(key.clone());
        }
    }
    let no_gps = e.strip || (e.no_gps && p.gps);
    let cover = if p.cover { e.cover.clone() } else { Cover::Keep };
    if set.is_empty() && tags.is_empty() && !no_gps && cover == Cover::Keep {
        return Ok(Saved { path: src.into(), backup: None, checks: vec![], skipped, dates: None });
    }

    let target = e.out.as_deref().unwrap_or(src);
    let dir = target.parent().ok_or("path")?;
    let mut r = [0; 6];
    getrandom::fill(&mut r)?;
    let hex: String = r.iter().map(|b| format!("{b:02x}")).collect();
    // beside the target: taking its place is then a rename
    let new = Gone(dir.join(format!(".dhmeta-{hex}.{}", if k.ext.is_empty() { id } else { &k.ext })), src.into());
    match p.writer {
        Writer::Exiftool => {
            let mut a: Vec<String> = vec![];
            if e.strip {
                a.push(if id == "pdf" { "-all:all=" } else { "-all=" }.into());
                if id != "pdf" {
                    // without these the picture would turn or change colour
                    a.extend(["-tagsfromfile", "@", "-EXIF:Orientation", "-ICC_Profile"].map(Into::into));
                }
                if id == "tiff" || id == "raw" {
                    // IFD0 is the picture itself and survives "-all="
                    let camera: &[&str] = if id == "tiff" { &["Make", "Model"] } else { &[] };
                    a.extend(["Artist", "ImageDescription", "Copyright", "Software", "DateTime", "HostComputer", "DocumentName", "PageName", "XPTitle", "XPComment", "XPAuthor", "XPKeywords", "XPSubject"].iter().chain(camera).map(|t| format!("-IFD0:{t}=")));
                }
            } else if no_gps {
                a.extend(["-GPS:all=", "-XMP-exif:GPS*="].map(Into::into));
            }
            for (f, v) in &set {
                if v.is_empty() {
                    a.extend(f.read.iter().map(|t| format!("-{t}=")));
                    continue;
                }
                let v = match when(v) {
                    Some(d) if f.shape == Date => d.with_timezone(&Local).format("%Y:%m:%d %H:%M:%S").to_string(),
                    _ => v.clone(),
                };
                for t in f.write {
                    if f.shape == List {
                        a.push(format!("-{t}="));
                        a.extend(list(&v).iter().map(|i| format!("-{t}={i}")));
                    } else {
                        a.push(format!("-{t}={v}"));
                    }
                }
            }
            a.extend(tags.iter().map(|(k, v)| format!("-{k}={v}")));
            a.extend(["-o".into(), new.0.display().to_string(), src.display().to_string()]);
            let a: Vec<&str> = a.iter().map(String::as_str).collect();
            let o = exiftool(&tool::exiftool().ok_or("ExifTool?")?, &a, no)?;
            if !new.0.exists() {
                if String::from_utf8_lossy(&o.stdout).contains("unchanged") && !o.stderr.contains("Error") {
                    std::fs::copy(src, &new.0)?;
                } else {
                    return Err(Fail::Other(o.why()));
                }
            }
        }
        Writer::Ffmpeg => {
            let mut c = tool::gentle(&tool::ffmpeg().ok_or("ffmpeg?")?);
            c.args(["-hide_banner", "-nostdin", "-loglevel", "error", "-n", "-i"]).arg(src);
            let audio = k.ty.family == Family::Audio;
            if let Cover::New(f) = &cover {
                if !["jpeg", "png"].contains(&kind::probe(f)?.ty.id) {
                    return Err(Fail::CoverType);
                }
                c.arg("-i").arg(f).args(["-map", "0:a", "-map", "1:0", "-disposition:v:0", "attached_pic"]);
                if id == "mp3" {
                    c.args(["-metadata:s:v:0", "title=Album cover", "-metadata:s:v:0", "comment=Cover (front)"]);
                }
            } else {
                c.args(["-map", if audio && (cover == Cover::Remove || e.strip || !p.cover) { "0:a" } else { "0" }]);
            }
            c.args(["-c", "copy", "-copy_unknown"]);
            if e.strip {
                c.args(["-map_metadata", "-1", "-map_chapters", "-1", "-fflags", "+bitexact"]);
            } else {
                c.args(["-map_metadata", "0"]);
                if no_gps {
                    for k in ["location", "location-eng", "com.apple.quicktime.location.ISO6709"] {
                        c.args(["-metadata", &format!("{k}=")]);
                    }
                }
            }
            for (f, v) in &set {
                let v = match when(v) {
                    Some(d) if f.shape == Date => d.format("%Y-%m-%dT%H:%M:%SZ").to_string(),
                    _ => v.clone(),
                };
                c.args(["-metadata", &format!("{}={v}", f.ff)]);
                if id == "ogg" {
                    c.args(["-metadata:s:a:0", &format!("{}={v}", f.ff)]); // Ogg keeps them on the stream
                }
            }
            if id == "mp3" {
                let v1 = !e.strip && read_tags(src)?.iter().any(|t| split(&t.0).0 == "ID3v1");
                c.args(["-id3v2_version", "3", "-write_id3v1", if v1 { "1" } else { "0" }]);
            }
            c.arg(&new.0);
            let o = tool::run(c, vec![], Duration::from_secs(3600), no)?;
            if !o.ok() {
                return Err(Fail::Other(o.why()));
            }
        }
        _ => office_write(src, &new.0, &set, e.strip)?,
    }

    // read back
    let found = read_tags(&new.0)?;
    let parts = if p.writer == Writer::Office { office_parts(&new.0)? } else { Parts::default() };
    let mut checks = vec![];
    for (f, v) in &set {
        let every: Vec<String> = if v.is_empty() || p.writer != Writer::Exiftool { value(f, &found, &parts).into_iter().collect() } else { f.write.iter().map(|t| by_key(&found, t).unwrap_or("").to_string()).collect() };
        let ok = if v.is_empty() { every.is_empty() } else { !every.is_empty() && every.iter().all(|g| same(f.shape, v, g)) };
        let got = every.iter().find(|g| !same(f.shape, v, g)).or(every.first()).cloned().unwrap_or_default();
        checks.push(Check { field: f.key.into(), want: v.clone(), got, ok });
    }
    for (key, v) in tags {
        // ExifTool prints "Rotate 90 CW" for 6: present is enough
        let got = by_key(&found, key).unwrap_or("").to_string();
        checks.push(Check { field: key.into(), want: v.into(), ok: got.is_empty() == v.is_empty(), got });
    }
    if e.strip {
        for f in p.fields.iter().filter(|f| !e.fields.contains_key(f.key)) {
            let got = value(f, &found, &parts).unwrap_or_default();
            checks.push(Check { field: f.key.into(), want: String::new(), ok: got.is_empty(), got });
        }
    }
    if no_gps {
        let got = gps_tags(&found).join(", ");
        checks.push(Check { field: "gps".into(), want: String::new(), ok: got.is_empty(), got });
    }
    if cover != Cover::Keep || (e.strip && p.cover) {
        let has = cover_tag(&found).unwrap_or("").to_string();
        let want = matches!(cover, Cover::New(_));
        checks.push(Check { field: "cover".into(), want: if want { "ok".into() } else { String::new() }, ok: want != has.is_empty(), got: has });
    }
    let now = kind::probe(&new.0)?.ty;
    if now.id != id && !(["mp4", "m4a"].contains(&id) && ["mp4", "m4a"].contains(&now.id)) {
        return Err(Fail::Other(format!("{} -> {}", k.ty.label, now.label)));
    }
    if checks.iter().any(|c| !c.ok) {
        return Err(Fail::Differs(checks));
    }

    if no.load(std::sync::atomic::Ordering::Relaxed) {
        return Err(Fail::Cancelled);
    }

    let old = disk(src)?;
    let mut backup = None;
    if e.out.is_some() && !std::path::absolute(target)?.as_os_str().eq_ignore_ascii_case(std::path::absolute(src)?) {
        std::fs::rename(&new.0, target)?;
    } else {
        backup = e.backup.then(|| {
            let n = tool::name(src);
            let plain = dir.join(format!("{n}.bak"));
            if plain.exists() { tool::free_name(dir, &format!("{n}.{}", Local::now().format("%Y%m%d-%H%M%S")), "bak", &mut vec![]) } else { plain }
        });
        swap(src, &new.0, backup.as_deref(), &old)?;
    }
    // the file is already in place: from here on nothing is "not saved"
    let dates = if e.keep_dates { set_disk(target, Some(old.created), Some(old.modified), None, None, None).err() } else { None };
    Ok(Saved { path: target.into(), backup, checks, skipped, dates })
}

/// Removes the unfinished file, whatever happens.
/// The new content on its way to the file of the second field. It goes away at the end, but never when it is the only copy left.
struct Gone(PathBuf, PathBuf);
impl Drop for Gone {
    fn drop(&mut self) {
        if self.1.exists() {
            let _ = std::fs::remove_file(&self.0);
        }
    }
}

/// Windows' own replace keeps permissions, creation date and alternate streams of the original.
fn swap(file: &Path, new: &Path, backup: Option<&Path>, old: &Disk) -> R<()> {
    use windows::Win32::Storage::FileSystem::{REPLACEFILE_IGNORE_MERGE_ERRORS, ReplaceFileW};
    use windows::core::{HSTRING, PCWSTR};
    if old.read_only {
        attributes(file, Some(false), None)?;
    }
    let b = backup.map(HSTRING::from);
    let mut r = unsafe { ReplaceFileW(&HSTRING::from(file), &HSTRING::from(new), b.as_ref().map_or(PCWSTR::null(), |b| PCWSTR(b.as_ptr())), REPLACEFILE_IGNORE_MERGE_ERRORS, None, None) }.map_err(|e| e.message());
    if r.is_err() && !file.exists() {
        // the step between the two renames failed: put the original back, or the new content where there is no other
        if let Some(b) = backup.filter(|b| b.exists()) {
            tool::place(b, file)?;
        } else {
            r = (0..20).find_map(|_| tool::place(new, file).inspect_err(|_| std::thread::sleep(std::time::Duration::from_millis(100))).ok()).ok_or_else(|| format!("{}: {}", new.display(), r.unwrap_err()));
            if r.is_err() {
                return r;
            }
        }
    }
    if old.read_only || old.hidden {
        attributes(file, Some(old.read_only), Some(old.hidden))?;
    }
    r
}

/// New content for a file that exists, keeping everything else about it. A read-only file is refused.
pub fn replace(file: &Path, b: &[u8]) -> R<()> {
    let s = |e: std::io::Error| e.to_string();
    let old = disk(file).map_err(s)?;
    if old.read_only {
        return Err(std::io::Error::from_raw_os_error(5).to_string());
    }
    let new = Gone(file.with_added_extension("dh-new"), file.into());
    std::fs::File::create(&new.0).and_then(|mut f| f.write_all(b).and_then(|()| f.sync_all())).map_err(s)?;
    swap(file, &new.0, None, &old)
}

// ---- Office

#[derive(Default)]
struct Parts {
    core: String,
    app: String,
}
impl Parts {
    fn get(&self, part: &str) -> &str {
        if part == "core" { &self.core } else { &self.app }
    }
}
const CORE: &str = "docProps/core.xml";
const APP: &str = "docProps/app.xml";
const CUSTOM: &str = "docProps/custom.xml";

type Zip = zip::ZipArchive<std::io::BufReader<std::fs::File>>;
fn open_zip(f: &Path) -> R<Zip> {
    zip::ZipArchive::new(std::io::BufReader::new(std::fs::File::open(f).map_err(|e| e.to_string())?)).map_err(|e| e.to_string())
}
fn part(z: &mut Zip, name: &str) -> R<Option<String>> {
    let mut s = String::new();
    match z.by_name(name) {
        Ok(f) => f.take(8 << 20).read_to_string(&mut s).map_err(|e| e.to_string())?,
        Err(zip::result::ZipError::FileNotFound) => return Ok(None),
        Err(e) => return Err(e.to_string()),
    };
    Ok(Some(s))
}
/// Reads the two parts; the whole archive is checked against its CRCs on the way.
fn office_parts(f: &Path) -> R<Parts> {
    let mut z = open_zip(f)?;
    for i in 0..z.len() {
        std::io::copy(&mut z.by_index(i).map_err(|e| e.to_string())?, &mut std::io::sink()).map_err(|e| e.to_string())?;
    }
    Ok(Parts { core: part(&mut z, CORE)?.unwrap_or_default(), app: part(&mut z, APP)?.unwrap_or_default() })
}

fn element_re(q: &str) -> regex::Regex {
    re(&format!(r"<{q}(\s[^>]*?)?(?:/>|>([\s\S]*?)</{q}>)"))
}
fn element(xml: &str, q: &str) -> Option<String> {
    let v = element_re(q).captures(xml)?.get(2).map_or("", |m| m.as_str()).to_string();
    let v = re(r"&#(x?)([0-9A-Fa-f]+);").replace_all(&v, |c: &regex::Captures| u32::from_str_radix(&c[2], if c[1].is_empty() { 10 } else { 16 }).ok().and_then(char::from_u32).map(String::from).unwrap_or_default()).into_owned();
    Some(v.replace("&lt;", "<").replace("&gt;", ">").replace("&quot;", "\"").replace("&apos;", "'").replace("&amp;", "&"))
}
fn set_element(xml: &str, q: &str, v: &str, root: &str) -> R<String> {
    let r = element_re(q);
    if v.is_empty() {
        return Ok(r.replace(xml, "").into_owned());
    }
    let v = v.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;");
    let kind = if q.starts_with("dcterms:") { " xsi:type=\"dcterms:W3CDTF\"" } else { "" };
    if r.is_match(xml) {
        return Ok(r.replace(xml, |c: &regex::Captures| format!("<{q}{}>{v}</{q}>", c.get(1).map_or(kind, |a| a.as_str()))).into_owned());
    }
    let at = xml.rfind(root).ok_or_else(|| format!("{root}?"))?;
    Ok(format!("{}<{q}{kind}>{v}</{q}>{}", &xml[..at], &xml[at..]))
}

fn office_write(src: &Path, out: &Path, set: &[(&Field, String)], strip: bool) -> R<()> {
    const STRIP_CORE: [&str; 15] = ["dc:title", "dc:subject", "dc:creator", "cp:keywords", "dc:description", "cp:lastModifiedBy", "cp:category", "cp:revision", "cp:contentStatus", "dc:identifier", "dc:language", "cp:lastPrinted", "dcterms:created", "dcterms:modified", "cp:version"];
    const STRIP_APP: [&str; 5] = ["Company", "Manager", "Template", "TotalTime", "HyperlinkBase"];
    let s = |e: zip::result::ZipError| e.to_string();
    let mut z = open_zip(src)?;
    let (mut core, mut app) = (part(&mut z, CORE)?, part(&mut z, APP)?);
    if strip {
        for (xml, list) in [(&mut core, &STRIP_CORE[..]), (&mut app, &STRIP_APP[..])] {
            if let Some(x) = xml {
                for q in list {
                    *x = set_element(x, q, "", "")?;
                }
            }
        }
    }
    for (f, v) in set {
        let (xml, root, name) = if f.read[0] == "core" { (&mut core, "</cp:coreProperties>", CORE) } else { (&mut app, "</Properties>", APP) };
        let v = match when(v) {
            Some(d) if f.shape == Date => d.format("%Y-%m-%dT%H:%M:%SZ").to_string(),
            _ => v.clone(),
        };
        match xml {
            Some(x) => *x = set_element(x, f.read[1], &v, root)?,
            None if v.is_empty() => {}
            None => return Err(format!("{name}?")),
        }
    }
    // every other part is copied as it is, still compressed
    let mut w = zip::ZipWriter::new(std::fs::File::create_new(out).map_err(|e| e.to_string())?);
    for i in 0..z.len() {
        let f = z.by_index_raw(i).map_err(s)?;
        if f.encrypted() {
            return Err("ZIP: encrypted".into());
        }
        let name = f.name().map_err(s)?.into_owned();
        let new = match name.as_str() {
            CORE => core.take(),
            APP => app.take(),
            CUSTOM if strip => Some(r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><Properties xmlns="http://schemas.openxmlformats.org/officeDocument/2006/custom-properties" xmlns:vt="http://schemas.openxmlformats.org/officeDocument/2006/docPropsVTypes"/>"#.into()),
            _ => None,
        };
        match new {
            Some(x) => {
                w.start_file(name, zip::write::SimpleFileOptions::default()).map_err(s)?;
                w.write_all(x.as_bytes()).map_err(|e| e.to_string())?;
            }
            None => w.raw_copy_file(f).map_err(s)?,
        }
    }
    w.finish().map_err(s)?.sync_all().map_err(|e| e.to_string())
}

// ---- the file on the disk

#[derive(Clone, Debug, PartialEq)]
pub struct Disk {
    pub created: DateTime<Utc>,
    pub modified: DateTime<Utc>,
    pub accessed: DateTime<Utc>,
    pub read_only: bool,
    pub hidden: bool,
    pub system: bool,
    /// Name and size; `None` when the volume has no streams.
    pub streams: Option<Vec<(String, u64)>>,
    /// The "downloaded from the internet" mark: zone, address, page.
    pub zone: Option<(u32, String, String)>,
}
pub fn disk(file: &Path) -> std::io::Result<Disk> {
    use std::os::windows::fs::MetadataExt;
    let m = std::fs::metadata(file)?;
    let a = m.file_attributes();
    let zone = std::fs::read(stream(file, "Zone.Identifier")).ok().map(|b| {
        let s = String::from_utf8_lossy(&b).into_owned();
        let get = |k: &str| s.lines().find_map(|l| l.trim().strip_prefix(k)?.trim_start().strip_prefix('=').map(|v| v.trim().to_string())).unwrap_or_default();
        (get("ZoneId").parse().unwrap_or(99), get("HostUrl"), get("ReferrerUrl"))
    });
    Ok(Disk { created: m.created()?.into(), modified: m.modified()?.into(), accessed: m.accessed()?.into(), read_only: a & 1 != 0, hidden: a & 2 != 0, system: a & 4 != 0, streams: streams(file), zone })
}
fn stream(file: &Path, name: &str) -> PathBuf {
    let mut s = file.as_os_str().to_owned();
    s.push(":");
    s.push(name);
    s.into()
}
fn streams(file: &Path) -> Option<Vec<(String, u64)>> {
    use windows::Win32::Storage::FileSystem::{FindClose, FindFirstStreamW, FindNextStreamW, FindStreamInfoStandard, WIN32_FIND_STREAM_DATA};
    let mut d = WIN32_FIND_STREAM_DATA::default();
    let mut v = vec![];
    unsafe {
        let h = FindFirstStreamW(&windows::core::HSTRING::from(file), FindStreamInfoStandard, (&raw mut d).cast(), None).ok()?;
        loop {
            let n = String::from_utf16_lossy(&d.cStreamName);
            let n = n.split('\0').next().unwrap_or("").trim_start_matches(':').trim_end_matches("$DATA").trim_end_matches(':');
            if !n.is_empty() {
                v.push((n.to_string(), d.StreamSize as u64));
            }
            d = Default::default();
            if FindNextStreamW(h, (&raw mut d).cast()).is_err() {
                break;
            }
        }
        let _ = FindClose(h);
    }
    Some(v)
}
pub fn remove_stream(file: &Path, name: &str) -> R<()> {
    // an empty name would be the file itself
    if name.is_empty() || name.contains([':', '\\', '/', '\0']) {
        return Err("name".into());
    }
    std::fs::remove_file(stream(file, name)).map_err(|e| e.to_string())
}
fn attributes(file: &Path, read_only: Option<bool>, hidden: Option<bool>) -> R<()> {
    use std::os::windows::fs::MetadataExt;
    use windows::Win32::Storage::FileSystem::{FILE_FLAGS_AND_ATTRIBUTES, SetFileAttributesW};
    let old = std::fs::metadata(file).map_err(|e| e.to_string())?.file_attributes();
    let bit = |a: u32, b: u32, v: Option<bool>| v.map_or(a, |v| if v { a | b } else { a & !b });
    let new = bit(bit(old, 1, read_only), 2, hidden);
    if new == old {
        return Ok(());
    }
    unsafe { SetFileAttributesW(&windows::core::HSTRING::from(file), FILE_FLAGS_AND_ATTRIBUTES(new)) }.map_err(|e| e.message())
}
pub fn set_disk(file: &Path, created: Option<DateTime<Utc>>, modified: Option<DateTime<Utc>>, accessed: Option<DateTime<Utc>>, read_only: Option<bool>, hidden: Option<bool>) -> R<()> {
    use std::os::windows::fs::{FileTimesExt, OpenOptionsExt};
    let s = |e: std::io::Error| e.to_string();
    attributes(file, read_only, hidden)?;
    let mut t = std::fs::FileTimes::new();
    if let Some(d) = created {
        t = t.set_created(d.into());
    }
    if let Some(d) = modified {
        t = t.set_modified(d.into());
    }
    if let Some(d) = accessed {
        t = t.set_accessed(d.into());
    }
    // the right to write attributes alone works on read-only files too
    std::fs::OpenOptions::new().access_mode(0x100).open(file).map_err(s)?.set_times(t).map_err(s)
}
/// Text typed by the user, when it is a date NTFS can hold.
pub fn disk_date(s: &str) -> Option<DateTime<Utc>> {
    when(s).filter(|d| d.timestamp() > -11_644_300_000)
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_only_copy_left_is_not_removed() {
        let t = tool::Temp::new().unwrap();
        let (file, new) = (t.0.join("a.txt"), t.0.join("a.txt.dh-new"));
        std::fs::write(&new, "1").unwrap();
        drop(Gone(new.clone(), file.clone()));
        assert!(new.exists());
        std::fs::write(&file, "0").unwrap();
        drop(Gone(new.clone(), file));
        assert!(!new.exists());
    }
    use super::*;
    fn write(f: &Path, e: &Edit) -> Result<Saved, Fail> {
        super::write(f, e, &AtomicBool::new(false))
    }
    use crate::tool::Temp;

    fn edit(f: &[(&str, &str)]) -> Edit {
        Edit { fields: f.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect(), backup: true, ..Default::default() }
    }
    fn field(i: &Info, k: &str) -> String {
        i.values[i.plan.fields.iter().position(|f| f.key == k).unwrap()].clone()
    }
    fn picture(p: &Path) {
        image::RgbImage::from_fn(48, 32, |x, y| image::Rgb([x as u8 * 5, y as u8 * 7, 90])).save(p).unwrap();
    }

    #[test]
    fn dates() {
        assert_eq!(when("2024:05:01 10:00:00-03:00"), when("2024-05-01T13:00:00.123Z"));
        assert_eq!(show_date(when("2024-5-1 7:05").unwrap()), "2024-05-01 07:05:00");
        assert!(when("2024-13-01").is_none() && when("ontem").is_none() && when("2024").is_none());
        assert!(disk_date("1500-01-01").is_none() && disk_date("1999-01-01").is_some());
        assert!(same(Year, "2024-05-01", "2024") && !same(Year, "2023", "2024") && same(Number, "3/12", "3 of 12") && !same(Text, "a", "A"));
        assert!(empty("0000:00:00 00:00:00") && !empty("0") && empty(""));
    }

    #[test]
    fn picture_in_place() {
        let t = Temp::new().unwrap();
        let f = t.0.join("férias $1.jpg");
        picture(&f);
        std::fs::write(stream(&f, "Zone.Identifier"), "[ZoneTransfer]\r\nZoneId=3\r\nHostUrl=https://example.com/a\r\n").unwrap();
        attributes(&f, Some(true), None).unwrap();
        let mut e = edit(&[("title", "Olá \"mundo\" $x @y \\n"), ("description", "duas\nlinhas"), ("keywords", "praia, sol"), ("creationDate", "2024-05-01 10:20:30"), ("artist", "True")]);
        e.raw.insert("GPS:GPSLatitude".into(), "10".into());
        e.raw.insert("GPS:GPSLatitudeRef".into(), "S".into());
        let s = write(&f, &e).unwrap();
        assert_eq!(s.backup.as_deref(), Some(t.0.join("férias $1.jpg.bak").as_path()));
        let i = read(&f).unwrap();
        assert_eq!((field(&i, "title").as_str(), field(&i, "description").as_str(), field(&i, "keywords").as_str(), field(&i, "creationDate").as_str(), field(&i, "artist").as_str()), ("Olá \"mundo\" $x @y \\n", "duas\nlinhas", "praia, sol", "2024-05-01 10:20:30", "True"));
        assert!(i.gps >= 2 && i.disk.read_only && i.disk.zone.as_ref().unwrap().0 == 3 && i.disk.streams.as_ref().unwrap().len() == 1, "{:?}", i.disk);
        // remove everything, original dates kept
        let old = disk(&f).unwrap();
        let s = write(&f, &Edit { strip: true, backup: false, keep_dates: true, ..Default::default() }).unwrap();
        assert!(s.backup.is_none() && s.checks.iter().all(|c| c.ok));
        let i = read(&f).unwrap();
        assert!(i.values.iter().all(String::is_empty) && i.gps == 0);
        assert_eq!((i.disk.modified, i.disk.created), (old.modified, old.created));
        remove_stream(&f, "Zone.Identifier").unwrap();
        assert!(disk(&f).unwrap().zone.is_none() && remove_stream(&f, "").is_err());
        assert_eq!(write(&f, &edit(&[("creationDate", "ontem")])).unwrap_err(), Fail::Date("ontem".into()));
        for f in [&f, &t.0.join("férias $1.jpg.bak")] {
            attributes(f, Some(false), None).unwrap();
        }
        assert!(!std::fs::read_dir(&t.0).unwrap().any(|e| e.unwrap().file_name().to_string_lossy().starts_with(".dhmeta")));
    }

    fn sample(f: &Path, args: &[&str]) {
        let mut c = dh_core::proc::hidden(tool::ffmpeg().unwrap());
        c.args(["-loglevel", "error", "-f", "lavfi", "-i"]).args(args).arg(f);
        let o = tool::run(c, vec![], Duration::from_secs(60), &AtomicBool::new(false)).unwrap();
        assert!(o.ok(), "{}", o.why());
    }

    /// Whatever the screen offers must really be stored.
    fn every_field(f: &Path) -> Edit {
        let p = plan(&kind::probe(f).unwrap());
        let v = p.fields.iter().map(|f| (f.key, match f.shape {
            Date => "2024-05-01 10:00:00".to_string(),
            Year => "2021".into(),
            Number => "3".into(),
            _ => format!("Canção {}", f.key),
        })).collect::<Vec<_>>();
        edit(&v.iter().map(|(k, v)| (*k, v.as_str())).collect::<Vec<_>>())
    }

    #[test]
    fn sound() {
        let t = Temp::new().unwrap();
        let cover = t.0.join("c.png");
        picture(&cover);
        for (ext, codec) in [("mp3", "libmp3lame"), ("flac", "flac"), ("m4a", "aac"), ("ogg", "libvorbis"), ("wav", "pcm_s16le")] {
            let f = t.0.join(format!("a.{ext}"));
            sample(&f, &["sine=d=0.3", "-c:a", codec]);
            let covered = plan(&kind::probe(&f).unwrap()).cover;
            let mut e = every_field(&f);
            if covered {
                e.cover = Cover::New(cover.clone());
            }
            e.out = Some(t.0.join(format!("b.{ext}")));
            let s = write(&f, &e).unwrap_or_else(|x| panic!("{ext}: {x:?}"));
            let i = read(&s.path).unwrap();
            assert_eq!((field(&i, "title"), i.cover.is_some()), ("Canção title".into(), covered), "{ext}");
            let s = write(&s.path, &Edit { strip: true, out: Some(t.0.join(format!("c.{ext}"))), ..Default::default() }).unwrap_or_else(|x| panic!("{ext}: {x:?}"));
            assert!(read(&s.path).unwrap().cover.is_none());
        }
    }

    #[test]
    fn video() {
        let t = Temp::new().unwrap();
        for ext in ["mp4", "mov", "mkv", "webm", "avi"] {
            let f = t.0.join(format!("v.{ext}"));
            sample(&f, &["testsrc=d=0.3:s=64x64:r=10", "-metadata", "location=-23.5-046.6/"]);
            let date = ext != "avi";
            let mut e = every_field(&f);
            e.no_gps = true;
            write(&f, &e).unwrap_or_else(|x| panic!("{ext}: {x:?}"));
            let i = read(&f).unwrap();
            assert_eq!((field(&i, "title").as_str(), i.gps), ("Canção title", 0));
            assert!(!date || field(&i, "creationDate") == "2024-05-01 10:00:00", "{ext} {}", field(&i, "creationDate"));
        }
    }

    #[test]
    fn office() {
        let t = Temp::new().unwrap();
        let f = t.0.join("a.docx");
        let mut w = zip::ZipWriter::new(std::fs::File::create(&f).unwrap());
        for (n, b) in [("[Content_Types].xml", "<Types/>"), ("word/document.xml", "<w/>"), (CORE, r#"<cp:coreProperties><dc:creator>Zé &amp; Cia</dc:creator><dc:title/></cp:coreProperties>"#), (APP, "<Properties><Company>X</Company></Properties>"), (CUSTOM, "<Properties><property name=\"segredo\"/></Properties>")] {
            w.start_file(n, zip::write::SimpleFileOptions::default()).unwrap();
            w.write_all(b.as_bytes()).unwrap();
        }
        w.finish().unwrap();
        assert_eq!(field(&read(&f).unwrap(), "author"), "Zé & Cia");
        write(&f, &edit(&[("title", "A <b> $1"), ("company", ""), ("creationDate", "2020-01-02 03:04:05")])).unwrap();
        let i = read(&f).unwrap();
        assert_eq!((field(&i, "title").as_str(), field(&i, "company").as_str(), field(&i, "creationDate").as_str(), field(&i, "author").as_str()), ("A <b> $1", "", "2020-01-02 03:04:05", "Zé & Cia"));
        write(&f, &Edit { strip: true, backup: true, ..Default::default() }).unwrap();
        assert!(read(&f).unwrap().values.iter().all(String::is_empty));
        assert!(!part(&mut open_zip(&f).unwrap(), CUSTOM).unwrap().unwrap().contains("segredo"));
        assert_eq!(std::fs::read_dir(&t.0).unwrap().count(), 3);
        std::fs::write(t.0.join("x.bin"), b"\0\x01\x02").unwrap();
        assert_eq!(write(&t.0.join("x.bin"), &edit(&[("title", "a")])).unwrap_err(), Fail::ReadOnly);
    }
}
