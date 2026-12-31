//! Pictures: opens any supported format as pixels in sRGB, upright, and writes it with the program or library that knows the output.
use crate::heif::{self, Codec, Plane, Turn};
use crate::tool::{self, ext};
use image::{AnimationDecoder, DynamicImage, ImageDecoder, RgbaImage};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::AtomicBool;
use std::time::Duration;

type R<T> = Result<T, String>;
const MINUTES: Duration = Duration::from_secs(300);

pub const NATIVE: &[&str] = &["jpg", "jpeg", "jpe", "jfif", "png", "webp", "tif", "tiff", "gif", "bmp", "dib", "ico", "cur"];
pub const RAW: &[&str] = &["cr2", "cr3", "crw", "nef", "nrw", "arw", "srf", "sr2", "dng", "orf", "rw2", "raf", "pef", "srw", "x3f", "3fr", "erf", "kdc", "mrw", "mos", "iiq", "rwl", "dcr", "raw"];
/// Everything else, minus what only ffmpeg reads.
pub const OTHER: &[&str] = &["avif", "heic", "heif", "hif", "jxl", "svg", "svgz", "dds", "tga", "icb", "vda", "vst", "psd", "exr", "hdr", "pic", "pcx", "sgi", "rgb", "rgba", "bw", "qoi", "jp2", "j2k", "jpx", "j2c", "pbm", "pgm", "ppm", "pnm", "pam", "pfm", "xbm", "xwd", "ras", "sun", "dpx"];
pub const OUTPUTS: &[&str] = &["png", "jpg", "webp", "avif", "jxl", "tiff", "gif", "bmp", "ico", "cur", "dds", "tga", "exr", "hdr", "qoi", "jp2", "ppm", "pcx"];
/// The ones that have a place for the metadata.
pub const TAGGED: &[&str] = &["png", "jpg", "webp", "avif", "tiff", "gif", "jxl"];
pub const DDS: &[&str] = &["BC7", "BC1", "BC3", "BC4", "BC5", "BC6H", "RGBA"];

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize, PartialEq)]
#[serde(default)]
pub struct Options {
    pub quality: u8,
    pub lossless: bool,
    /// 0 = not limited. The picture fits inside, keeping its proportions.
    pub width: u32,
    pub height: u32,
    pub keep_metadata: bool,
    pub dds: String,
    pub srgb: bool,
    pub mipmaps: bool,
}
impl Default for Options {
    fn default() -> Self {
        Self { quality: 85, lossless: false, width: 0, height: 0, keep_metadata: false, dds: "BC7".into(), srgb: true, mipmaps: true }
    }
}

fn ff() -> R<Command> {
    let mut c = tool::gentle(&tool::ffmpeg().ok_or("ffmpeg?")?);
    c.args(["-hide_banner", "-loglevel", "error"]);
    Ok(c)
}
fn png(c: Command, input: Vec<u8>, cancel: &AtomicBool) -> R<DynamicImage> {
    let o = tool::run(c, input, MINUTES, cancel)?;
    if !o.ok() || o.stdout.is_empty() {
        return Err(o.why());
    }
    load(&o.stdout)
}

/// Pixels of a file in memory, upright and in sRGB. The content decides the format, not the name.
fn load(b: &[u8]) -> R<DynamicImage> {
    let s = |e: image::ImageError| e.to_string();
    let mut r = image::ImageReader::new(std::io::Cursor::new(b)).with_guessed_format().map_err(|e| e.to_string())?;
    let mut limits = image::Limits::default();
    limits.max_alloc = Some(3 << 30);
    r.limits(limits);
    let mut d = r.into_decoder().map_err(s)?;
    let (icc, turn) = (d.icc_profile().ok().flatten(), d.orientation());
    let mut i = DynamicImage::from_decoder(d).map_err(s)?;
    if let Ok(t) = turn {
        i.apply_orientation(t);
    }
    Ok(match icc {
        Some(p) => to_srgb(i, &p),
        None => i,
    })
}

/// Wide-gamut photos (Display P3, Adobe RGB) keep their look in every output format, including those that cannot carry a profile.
fn to_srgb(i: DynamicImage, icc: &[u8]) -> DynamicImage {
    use moxcms::{ColorProfile, DataColorSpace, Layout, TransformOptions};
    if icc.windows(4).any(|w| w == b"sRGB") || icc.windows(8).any(|w| w == b"\0s\0R\0G\0B") {
        return i;
    }
    let Ok(p) = ColorProfile::new_from_slice(icc) else { return i };
    if p.color_space != DataColorSpace::Rgb || !i.color().has_color() {
        return i;
    }
    let to = ColorProfile::new_srgb();
    if i.color().bytes_per_pixel() / i.color().channel_count() == 1 {
        let mut px = i.to_rgba8();
        if let Ok(t) = p.create_transform_8bit(Layout::Rgba, &to, Layout::Rgba, TransformOptions::default()) {
            let src = px.clone();
            if t.transform(&src, &mut px).is_ok() {
                return px.into();
            }
        }
    } else {
        let mut px = i.to_rgba16();
        if let Ok(t) = p.create_transform_16bit(Layout::Rgba, &to, Layout::Rgba, TransformOptions::default()) {
            let src = px.clone();
            if t.transform(&src, &mut px).is_ok() {
                return px.into();
            }
        }
    }
    i
}

/// Opens any supported picture. `want` is the size it will be shown at, used by vector files.
pub fn open(file: &Path, want: (u32, u32), cancel: &AtomicBool) -> R<DynamicImage> {
    let e = ext(file);
    let read = || std::fs::read(file).map_err(|x| x.to_string());
    match e.as_str() {
        "svg" | "svgz" => svg(&read()?, file, want),
        "heic" | "heif" | "hif" | "avif" => {
            let b = read()?;
            // a renamed JPEG is common: phones do it
            if let Ok(i) = load(&b) {
                return Ok(i);
            }
            match heif::parse(&b) {
                Some(h) => heic(h, cancel),
                None => by_ffmpeg(file, &e, cancel),
            }
        }
        "jxl" => {
            let d = jxl_oxide::integration::JxlDecoder::new(std::io::Cursor::new(read()?)).map_err(|x| x.to_string())?;
            let mut d = d;
            let icc = d.icc_profile().ok().flatten();
            let i = DynamicImage::from_decoder(d).map_err(|x| x.to_string())?;
            let i = if matches!(i, DynamicImage::ImageRgb32F(_) | DynamicImage::ImageRgba32F(_)) { i.to_rgba16().into() } else { i };
            Ok(icc.map(|p| to_srgb(i.clone(), &p)).unwrap_or(i))
        }
        "cur" => {
            // the same container as .ico; the hotspot sits where icons keep planes and depth
            let mut b = read()?;
            if b.len() > 6 && b[..4] == [0, 0, 2, 0] {
                b[2] = 1;
                for i in 0..usize::from(u16::from_le_bytes([b[4], b[5]])) {
                    if let Some(h) = b.get_mut(6 + i * 16 + 4..6 + i * 16 + 8) {
                        h.copy_from_slice(&[1, 0, 32, 0]);
                    }
                }
            }
            load(&b)
        }
        "dds" => dds_read(file, cancel).or_else(|_| by_ffmpeg(file, &e, cancel)),
        x if RAW.contains(&x) => raw(file, cancel),
        x if OTHER.contains(&x) => by_ffmpeg(file, &e, cancel),
        _ => {
            let b = read()?;
            load(&b).or_else(|first| by_ffmpeg(file, &e, cancel).map_err(|_| first))
        }
    }
}

fn by_ffmpeg(file: &Path, ext: &str, cancel: &AtomicBool) -> R<DynamicImage> {
    // "photo%03d.tga" would be a series of files for it
    if file.to_string_lossy().contains('%') {
        let t = tool::Temp::new()?;
        let f = t.0.join(format!("i.{ext}"));
        std::fs::copy(file, &f).map_err(|e| e.to_string())?;
        return by_ffmpeg(&f, ext, cancel);
    }
    let mut c = ff()?;
    c.arg("-nostdin");
    // linear light needs its curve back to look right in 8 bits
    if ext == "exr" {
        c.args(["-apply_trc", "iec61966_2_1"]);
    }
    c.arg("-i").arg(file).args(["-frames:v", "1"]);
    if ext == "hdr" || ext == "pfm" {
        c.args(["-vf", "zscale=tin=linear:t=iec61966-2-1:npl=100,format=gbrap"]);
    }
    c.args(["-f", "image2pipe", "-c:v", "png", "-pix_fmt", "rgba", "pipe:1"]);
    png(c, vec![], cancel)
}

fn plane(p: &Plane, yuv: Option<(u16, bool)>, grey: bool, cancel: &AtomicBool) -> R<DynamicImage> {
    let mut c = ff()?;
    match p.codec {
        Codec::Hevc => c.args(["-f", "hevc"]),
        Codec::Av1 => c.args(["-c:v", "libaom-av1", "-f", "obu"]),
    };
    let mut f = vec![];
    if let Some((m, full)) = yuv {
        let m = match m {
            1 => ":colorspace=bt709",
            5 | 6 => ":colorspace=smpte170m",
            9 => ":colorspace=bt2020nc",
            _ => "",
        };
        f.push(format!("setparams=range={}{m}", if full { "pc" } else { "tv" }));
    }
    if p.cols * p.rows > 1 {
        f.push(format!("tile={}x{}:nb_frames={}", p.cols, p.rows, p.cols * p.rows));
    }
    c.args(["-i", "pipe:0"]);
    if !f.is_empty() {
        c.args(["-vf", &f.join(",")]);
    }
    c.args(["-frames:v", "1", "-f", "image2pipe", "-c:v", "png", "-pix_fmt", if grey { "gray" } else { "rgb24" }, "pipe:1"]);
    let i = png(c, p.stream.clone(), cancel)?;
    Ok(i.crop_imm(0, 0, p.width, p.height))
}

fn heic(h: heif::Heif, cancel: &AtomicBool) -> R<DynamicImage> {
    let mut i = plane(&h.main, h.yuv, false, cancel)?;
    if let Some(p) = &h.icc {
        i = to_srgb(i, p);
    }
    if let Some(a) = h.alpha {
        let a = plane(&a, None, true, cancel)?.resize_exact(i.width(), i.height(), image::imageops::Triangle).to_luma8();
        let mut px = i.to_rgba8();
        for (p, a) in px.pixels_mut().zip(a.pixels()) {
            p.0[3] = a.0[0];
        }
        i = px.into();
    }
    for t in h.turns {
        i = match t {
            Turn::Rotate(1) => i.rotate270(),
            Turn::Rotate(2) => i.rotate180(),
            Turn::Rotate(3) => i.rotate90(),
            Turn::Rotate(_) => i,
            Turn::TopBottom => i.flipv(),
            Turn::LeftRight => i.fliph(),
        };
    }
    Ok(i)
}

fn svg(b: &[u8], file: &Path, want: (u32, u32)) -> R<DynamicImage> {
    use resvg::{tiny_skia, usvg};
    let mut o = usvg::Options::default();
    // no other file is read: a drawing from the internet could point anywhere, including network folders
    o.image_href_resolver.resolve_string = Box::new(|_, _| None);
    o.fontdb_mut().load_system_fonts();
    let t = usvg::Tree::from_data(b, &o).map_err(|e| format!("{}: {e}", tool::name(file)))?;
    let s = t.size();
    let k = match want {
        (0, 0) => 1.0,
        (w, 0) => w as f32 / s.width(),
        (0, h) => h as f32 / s.height(),
        (w, h) => (w as f32 / s.width()).min(h as f32 / s.height()),
    }.min(16383.0 / s.width().max(s.height()));
    let (w, h) = ((s.width() * k).round().max(1.0) as u32, (s.height() * k).round().max(1.0) as u32);
    let mut p = tiny_skia::Pixmap::new(w, h).ok_or("size")?;
    resvg::render(&t, tiny_skia::Transform::from_scale(k, k), &mut p.as_mut());
    let px = p.pixels().iter().flat_map(|p| {
        let c = p.demultiply();
        [c.red(), c.green(), c.blue(), c.alpha()]
    }).collect();
    Ok(RgbaImage::from_raw(w, h, px).ok_or("size")?.into())
}

fn dds_read(file: &Path, cancel: &AtomicBool) -> R<DynamicImage> {
    let t = tool::Temp::new()?;
    let mut c = tool::gentle(&tool::texconv().ok_or("texconv?")?);
    c.args(["-nologo", "-y", "-ft", "png", "-o"]).arg(&t.0).arg("--").arg(file);
    let o = tool::run(c, vec![], MINUTES, cancel)?;
    let made = t.0.join(format!("{}.png", tool::stem(file)));
    std::fs::read(made).map_err(|_| o.why()).and_then(|b| load(&b))
}

fn raw(file: &Path, cancel: &AtomicBool) -> R<DynamicImage> {
    let mut why = String::from("dcraw_emu?");
    if let Some(exe) = tool::dcraw() {
        let mut c = tool::gentle(&exe);
        // camera white balance, sRGB, AHD, TIFF to stdout
        c.args(["-w", "-o", "1", "-q", "3", "-T", "-Z", "-"]);
        // it cannot open names outside the code page of Windows, and the small picture inside would be taken for the photo
        let t;
        if file.to_string_lossy().is_ascii() {
            c.arg(file);
        } else {
            t = tool::Temp::new()?;
            let f = t.0.join(format!("i.{}", ext(file)));
            std::fs::hard_link(file, &f).or_else(|_| std::fs::copy(file, &f).map(drop)).map_err(|e| e.to_string())?;
            c.current_dir(&t.0).arg(tool::name(&f));
        }
        let o = tool::run(c, vec![], MINUTES, cancel)?;
        match load(&o.stdout) {
            Ok(i) if o.ok() => return Ok(i),
            _ => why = o.why(),
        }
    }
    // the full-size JPEG that most cameras store inside
    let exe = tool::exiftool().ok_or(why.clone())?;
    for tag in ["-JpgFromRaw", "-PreviewImage"] {
        let o = crate::meta::exiftool(&exe, &["-b", tag, &file.display().to_string()], cancel)?;
        if let Ok(i) = load(&o.stdout) {
            return Ok(i);
        }
    }
    Err(why)
}

/// For a list: a picture of at most `side` points, and the size of the whole one when it is known.
pub fn small(file: &Path, side: u32, cancel: &AtomicBool) -> R<(DynamicImage, Option<(u32, u32)>)> {
    let cut = |i: DynamicImage| if i.width().max(i.height()) > side { fit(i, (side, side)) } else { Ok(i) };
    let e = ext(file);
    if let (true, Some(exe)) = (RAW.contains(&e.as_str()), tool::exiftool()) {
        // what the camera keeps inside for this: the photo itself takes seconds
        for tag in ["-PreviewImage", "-JpgFromRaw", "-ThumbnailImage"] {
            if let Ok(i) = crate::meta::exiftool(&exe, &["-b", tag, &file.display().to_string()], cancel).and_then(|o| load(&o.stdout)) {
                return Ok((cut(i)?, None));
            }
        }
    }
    let i = open(file, (side, side), cancel)?;
    let all = (!e.starts_with("svg")).then_some((i.width(), i.height())); // a drawing has no pixels of its own
    Ok((cut(i)?, all))
}

pub fn fit(i: DynamicImage, (w, h): (u32, u32)) -> R<DynamicImage> {
    if (w, h) == (0, 0) {
        return Ok(i);
    }
    let (iw, ih) = (f64::from(i.width()), f64::from(i.height()));
    let k = |a: u32, b: f64| if a == 0 { f64::MAX } else { f64::from(a) / b };
    let k = k(w, iw).min(k(h, ih));
    exact(&i, ((iw * k).round().max(1.0) as u32, (ih * k).round().max(1.0) as u32))
}
/// The largest that it may be: a smaller picture stays as it is.
fn within(i: DynamicImage, (w, h): (u32, u32)) -> R<DynamicImage> {
    if (w == 0 || i.width() <= w) && (h == 0 || i.height() <= h) { Ok(i) } else { fit(i, (w, h)) }
}
fn exact(i: &DynamicImage, (w, h): (u32, u32)) -> R<DynamicImage> {
    if w > 16383 || h > 16383 {
        return Err("> 16383 px".into());
    }
    // transparent edges need premultiplied alpha, or dark fringes appear: this resizer does it
    let mut o = DynamicImage::new(w, h, i.color());
    fast_image_resize::Resizer::new().resize(i, &mut o, None).map_err(|e| e.to_string())?;
    Ok(o)
}

/// Whether the file stops before the end of its picture. The programs that open these three paint what is missing in gray and say
/// nothing; the others refuse the file.
pub fn cut(file: &Path, cancel: &AtomicBool) -> bool {
    let Ok(b) = std::fs::read(file) else { return false };
    if b.starts_with(b"qoif") {
        return !b.ends_with(&[0, 0, 0, 0, 0, 0, 0, 1]);
    }
    if ext(file) == "jxl" {
        return jxl_oxide::JxlImage::builder().read(&b[..]).is_ok_and(|i| !i.is_loading_done());
    }
    // some cameras forget the mark of the end with the picture whole: then ffmpeg tells whether there was enough for it
    b.starts_with(&[0xFF, 0xD8, 0xFF]) && !ends(&b) && ff().and_then(|mut c| {
        c.args(["-f", "mjpeg", "-i", "pipe:0", "-frames:v", "1", "-f", "null", "-"]);
        tool::run(c, b, MINUTES, cancel)
    }).is_ok_and(|o| !o.stderr.trim().is_empty())
}
/// Whether a JPEG has the mark of its end, and not only the one of a small picture inside it.
fn ends(b: &[u8]) -> bool {
    let mut p = 2;
    while let Some(i) = b.get(p..).and_then(|r| r.windows(2).position(|w| w[0] == 0xFF && !matches!(w[1], 0 | 1 | 0xFF | 0xD0..=0xD8))) {
        p += i + 2;
        if b[p - 1] == 0xD9 {
            return true;
        }
        let Some(n) = b.get(p..p + 2) else { return false };
        p += usize::from(u16::from_be_bytes([n[0], n[1]]));
    }
    false
}

/// More than one picture, one after the other.
pub fn moves(file: &Path) -> bool {
    let Ok(b) = std::fs::read(file) else { return false };
    let c = std::io::Cursor::new(&b);
    match image::guess_format(&b) {
        Ok(image::ImageFormat::Gif) => image::codecs::gif::GifDecoder::new(c).is_ok_and(|d| d.into_frames().take(2).filter(|f| f.is_ok()).count() == 2),
        Ok(image::ImageFormat::WebP) => image::codecs::webp::WebPDecoder::new(c).is_ok_and(|d| d.has_animation()),
        Ok(image::ImageFormat::Png) => image::codecs::png::PngDecoder::new(c).is_ok_and(|d| d.is_apng().unwrap_or(false)),
        _ => false,
    }
}
/// Frames of an animated GIF, WebP or PNG with their time in milliseconds; empty for a still picture.
fn frames(file: &Path) -> R<Vec<(DynamicImage, u32)>> {
    let b = std::fs::read(file).map_err(|e| e.to_string())?;
    let e = |e: image::ImageError| e.to_string();
    let c = std::io::Cursor::new(&b);
    let list = match image::guess_format(&b) {
        Ok(image::ImageFormat::Gif) => image::codecs::gif::GifDecoder::new(c).map_err(e)?.into_frames(),
        Ok(image::ImageFormat::WebP) => {
            let d = image::codecs::webp::WebPDecoder::new(c).map_err(e)?;
            if !d.has_animation() {
                return Ok(vec![]);
            }
            d.into_frames()
        }
        Ok(image::ImageFormat::Png) => {
            let d = image::codecs::png::PngDecoder::new(c).map_err(e)?;
            if !d.is_apng().map_err(e)? {
                return Ok(vec![]);
            }
            d.apng().map_err(e)?.into_frames()
        }
        _ => return Ok(vec![]),
    };
    let (mut v, mut bytes) = (vec![], 0u64);
    for f in list {
        let f = f.map_err(e)?;
        let (n, d) = f.delay().numer_denom_ms();
        let px = f.into_buffer();
        bytes += px.len() as u64;
        if bytes > 3 << 30 {
            return Err("> 3 GB".into());
        }
        v.push((px.into(), (n / d.max(1)).max(10)));
    }
    if v.len() < 2 {
        v.clear();
    }
    Ok(v)
}

/// A number of a TIFF, which says itself in which order its bytes are.
fn number(b: &[u8], at: u64, len: usize) -> Option<u64> {
    let v = b.get(usize::try_from(at).ok()?..)?.get(..len)?;
    let add = |a: u64, x: &u8| a << 8 | u64::from(*x);
    Some(if b.starts_with(b"II") { v.iter().rev().fold(0, add) } else { v.iter().fold(0, add) })
}
/// Where each page of a TIFF begins. A small copy of the picture and a mask are in the same list, and are not pages.
fn pages(b: &[u8]) -> Vec<u64> {
    let (word, count, entry) = match (b.get(..2), number(b, 2, 2)) {
        (Some(b"II" | b"MM"), Some(42)) => (4, 2, 12),
        (Some(b"II" | b"MM"), Some(43)) => (8, 8, 20),
        _ => return vec![],
    };
    let (mut v, mut seen, mut first) = (vec![], vec![], 0);
    let mut next = number(b, word, word as usize);
    // a damaged file may go around in circles
    while let Some(p) = next.filter(|p| *p != 0 && seen.len() < 10_000 && !seen.contains(p)) {
        seen.push(p);
        let Some(n) = number(b, p, count as usize) else { break };
        let list = p.saturating_add(count);
        let tag = |want: u64| {
            let e = (0..n.min(1000)).map(|i| list.saturating_add(i * entry)).find(|e| number(b, *e, 2) == Some(want))?;
            number(b, e + 4 + word, match number(b, e + 2, 2)? { 3 => 2, 4 => 4, _ => return None })
        };
        let wide = tag(256).unwrap_or(0);
        if tag(254).unwrap_or(0) & 5 == 0 && wide * 4 > first {
            first = first.max(if v.is_empty() { wide } else { 0 });
            v.push(p);
        }
        next = number(b, list.saturating_add(n.saturating_mul(entry)), word as usize);
    }
    v
}
/// A TIFF of several pages: what is in the file, and where each page begins.
pub fn scanned(file: &Path) -> Option<(Vec<u8>, Vec<u64>)> {
    if !matches!(ext(file).as_str(), "tif" | "tiff") {
        return None;
    }
    let b = std::fs::read(file).ok()?;
    let all = pages(&b);
    (all.len() > 1).then_some((b, all))
}
/// The page that begins at `at`, read as if it were the first.
pub fn page(b: &mut [u8], at: u64, cancel: &AtomicBool) -> R<DynamicImage> {
    let word = if number(b, 2, 2) == Some(43) { 8 } else { 4 };
    let little = b.starts_with(b"II");
    for (i, x) in b[word..word * 2].iter_mut().enumerate() {
        *x = (at >> (8 * if little { i } else { word - 1 - i })) as u8;
    }
    load(b).or_else(|first| {
        let t = tool::Temp::new()?;
        let f = t.0.join("page.tif");
        std::fs::write(&f, &*b).map_err(|e| e.to_string())?;
        by_ffmpeg(&f, "tif", cancel).map_err(|_| first)
    })
}
fn each_page(file: &Path, mut b: Vec<u8>, all: &[u64], out: &Path, o: &Options, cancel: &AtomicBool) -> R<Vec<PathBuf>> {
    let (to, mut made) = (ext(out), vec![]);
    for (n, at) in all.iter().enumerate() {
        if cancel.load(std::sync::atomic::Ordering::Relaxed) {
            return Err("cancelled".into());
        }
        let i = page(&mut b, *at, cancel).map_err(|e| format!("p{}: {e}", n + 1))?;
        let p = out.with_file_name(format!("{}-p{:03}.{to}", tool::stem(out), n + 1));
        encode(&within(i, (o.width, o.height))?, &p, &to, o, cancel)?;
        metadata(file, &p, o, cancel)?;
        made.push(p);
    }
    Ok(made)
}

/// Gives what it made: `out`, or one file beside it for each page of a TIFF that has several.
pub fn convert(file: &Path, out: &Path, o: &Options, cancel: &AtomicBool) -> R<Vec<PathBuf>> {
    if let Some((b, all)) = scanned(file) {
        return each_page(file, b, &all, out, o, cancel);
    }
    one(file, out, o, cancel).map(|()| vec![out.to_path_buf()])
}
fn one(file: &Path, out: &Path, o: &Options, cancel: &AtomicBool) -> R<()> {
    let size = (o.width, o.height);
    let to = ext(out);
    if to == "gif" || to == "webp" {
        let f = frames(file)?;
        if !f.is_empty() {
            return animated(f, out, &to, o, cancel).and_then(|()| metadata(file, out, o, cancel));
        }
    }
    let i = open(file, size, cancel)?;
    let i = if matches!(ext(file).as_str(), "svg" | "svgz") { i } else { within(i, size)? };
    encode(&i, out, &to, o, cancel)?;
    metadata(file, out, o, cancel)
}

/// Copies EXIF, IPTC and XMP. The pixels are already upright and in sRGB, so rotation and colour profile stay out.
fn metadata(file: &Path, out: &Path, o: &Options, cancel: &AtomicBool) -> R<()> {
    if !o.keep_metadata || !TAGGED.contains(&ext(out).as_str()) {
        return Ok(());
    }
    let r = crate::meta::exiftool(&tool::exiftool().ok_or("exiftool?")?, &["-overwrite_original", "-tagsfromfile", &file.display().to_string(), "-all:all", "--Orientation", "--ICC_Profile:all", "--ThumbnailImage", &out.display().to_string()], cancel)?;
    if r.code == Some(0) { Ok(()) } else { Err(format!("metadata: {}", r.why())) }
}

fn write_png(i: &DynamicImage, fast: bool) -> R<Vec<u8>> {
    use image::codecs::png::{CompressionType, FilterType, PngEncoder};
    let mut b = vec![];
    i.write_with_encoder(PngEncoder::new_with_quality(&mut b, if fast { CompressionType::Fast } else { CompressionType::Default }, FilterType::Adaptive)).map_err(|e| e.to_string())?;
    Ok(b)
}

fn on_white(i: &DynamicImage) -> image::RgbImage {
    let mut o = image::RgbImage::new(i.width(), i.height());
    for (d, s) in o.pixels_mut().zip(i.to_rgba8().pixels()) {
        let a = u32::from(s.0[3]);
        for c in 0..3 {
            d.0[c] = ((u32::from(s.0[c]) * a + 255 * (255 - a) + 127) / 255) as u8;
        }
    }
    o
}

fn encode(i: &DynamicImage, out: &Path, to: &str, o: &Options, cancel: &AtomicBool) -> R<()> {
    let q = o.quality.clamp(1, 100);
    let save = |b: Vec<u8>| std::fs::write(out, b).map_err(|e| e.to_string());
    let alpha = i.color().has_alpha() && i.to_rgba8().pixels().any(|p| p.0[3] != 255);
    match to {
        "png" => save(write_png(i, false)?),
        "jpg" => {
            let (w, h) = (u16::try_from(i.width()), u16::try_from(i.height()));
            let (Ok(w), Ok(h)) = (w, h) else { return Err("> 65535 px".into()) };
            let mut b = vec![];
            let mut e = jpeg_encoder::Encoder::new(&mut b, q);
            e.set_progressive(true);
            e.set_optimized_huffman_tables(true);
            e.encode(&on_white(i), w, h, jpeg_encoder::ColorType::Rgb).map_err(|e| e.to_string())?;
            save(b)
        }
        "bmp" => {
            let mut b = std::io::Cursor::new(vec![]);
            if alpha { DynamicImage::from(i.to_rgba8()) } else { i.to_rgb8().into() }.write_to(&mut b, image::ImageFormat::Bmp).map_err(|e| e.to_string())?;
            save(b.into_inner())
        }
        "ico" | "cur" => save(icon(i, to == "cur")?),
        "jxl" => {
            use zune_core::{bit_depth::BitDepth, colorspace::ColorSpace, options::EncoderOptions};
            let (px, cs) = if alpha { (i.to_rgba8().into_raw(), ColorSpace::RGBA) } else { (i.to_rgb8().into_raw(), ColorSpace::RGB) };
            let mut b = vec![];
            zune_jpegxl::JxlSimpleEncoder::new(&px, EncoderOptions::new(i.width() as usize, i.height() as usize, cs, BitDepth::Eight)).encode(&mut b).map_err(|e| format!("{e:?}"))?;
            save(b)
        }
        "dds" => {
            let t = tool::Temp::new()?;
            std::fs::write(t.0.join("i.png"), write_png(&i.to_rgba8().into(), true)?).map_err(|e| e.to_string())?;
            let (f, has_srgb) = match o.dds.as_str() {
                "BC1" => ("BC1_UNORM", true),
                "BC3" => ("BC3_UNORM", true),
                "BC4" => ("BC4_UNORM", false),
                "BC5" => ("BC5_UNORM", false),
                "BC6H" => ("BC6H_UF16", false),
                "RGBA" => ("R8G8B8A8_UNORM", true),
                _ => ("BC7_UNORM", true),
            };
            let srgb = o.srgb && has_srgb;
            let mut c = tool::gentle(&tool::texconv().ok_or("texconv?")?);
            c.args(["-nologo", "-y", "-ft", "dds", "-f", &format!("{f}{}", if srgb { "_SRGB" } else { "" }), "-m", if o.mipmaps { "0" } else { "1" }, "-o"]).arg(&t.0);
            if srgb {
                c.arg("-srgb"); // both sides are sRGB: the values are stored unchanged
            }
            c.arg(t.0.join("i.png"));
            let r = tool::run(c, vec![], MINUTES * 2, cancel)?;
            let made = t.0.join("i.dds");
            if !r.ok() || !made.exists() {
                return Err(r.why());
            }
            tool::place(&made, out)
        }
        _ => {
            let mut c = ff()?;
            c.args(["-n", "-f", "png_pipe", "-i", "pipe:0"]);
            let linear = "zscale=tin=iec61966-2-1:t=linear:npl=100";
            let deep = i.color().bytes_per_pixel() / i.color().channel_count() > 1;
            match to {
                "webp" if i.width().max(i.height()) > 16383 => return Err("Picture size is too large".into()),
                "webp" => c.args(["-c:v", "libwebp", "-quality", &q.to_string(), "-lossless", if o.lossless { "1" } else { "0" }, "-compression_level", "4", "-pix_fmt", if o.lossless { "bgra" } else if alpha { "yuva420p" } else { "yuv420p" }]),
                "avif" => {
                    // libaom goes from 0 (best) to 63; 85 on the screen lands on 25, about what a JPEG of 85 looks like
                    let crf = if o.lossless { 0 } else { ((100.0 - f32::from(q) * 0.7) * 0.63) as u32 };
                    let colour = if o.lossless { "format=gbrp" } else { "scale=out_color_matrix=bt709:out_range=full,format=yuv420p" };
                    if alpha {
                        c.args(["-filter_complex", &format!("[0:v]format=rgba,split[a][b];[a]{colour}[c];[b]alphaextract,format=gray[d]"), "-map", "[c]", "-map", "[d]"]);
                    } else {
                        c.args(["-vf", colour]);
                    }
                    if o.lossless {
                        c.args(["-aom-params", "lossless=1"]);
                    } else {
                        c.args(["-colorspace", "bt709"]);
                    }
                    c.args(["-c:v", "libaom-av1", "-still-picture", "1", "-crf", &crf.to_string(), "-b:v", "0", "-cpu-used", "6", "-row-mt", "1", "-color_primaries", "bt709", "-color_trc", "iec61966-2-1", "-color_range", "pc"])
                }
                "tiff" => c.args(["-c:v", "tiff", "-compression_algo", "lzw", "-pix_fmt", match (deep, alpha) { (true, true) => "rgba64le", (true, false) => "rgb48le", (false, true) => "rgba", _ => "rgb24" }]),
                "gif" => c.args(["-vf", PALETTE]),
                "tga" => c.args(["-c:v", "targa", "-pix_fmt", if alpha { "bgra" } else { "bgr24" }]),
                "exr" => c.args(["-vf", &format!("{linear},format=gbrapf32le"), "-c:v", "exr", "-compression", "zip16", "-format", "half"]),
                "hdr" => c.args(["-vf", &format!("{linear},format=gbrpf32le"), "-c:v", "hdr"]),
                "qoi" => c.args(["-c:v", "qoi", "-pix_fmt", if alpha { "rgba" } else { "rgb24" }]),
                "jp2" => c.args(["-c:v", "libopenjpeg", "-pix_fmt", if alpha { "rgba" } else { "rgb24" }]),
                "ppm" => c.args(["-c:v", "ppm", "-pix_fmt", "rgb24"]),
                "pcx" => c.args(["-c:v", "pcx", "-pix_fmt", "rgb24"]),
                _ => return Err(format!(".{to}?")),
            };
            // these three have no transparency: white, as in a JPEG, instead of whatever the hidden pixels hold
            let flat = alpha && matches!(to, "ppm" | "pcx" | "hdr");
            let src = if flat { write_png(&on_white(i).into(), true)? } else { write_png(i, true)? };
            if to != "avif" {
                c.args(["-frames:v", "1", "-update", "1"]);
            } else {
                c.args(["-frames:v", "1"]);
            }
            c.arg(out);
            let r = tool::run(c, src, MINUTES * 2, cancel)?;
            if r.ok() { Ok(()) } else { Err(r.why()) }
        }
    }
}

const PALETTE: &str = "split[a][b];[a]palettegen=stats_mode=diff[p];[b][p]paletteuse=dither=bayer:bayer_scale=5:diff_mode=rectangle";

fn animated(f: Vec<(DynamicImage, u32)>, out: &Path, to: &str, o: &Options, cancel: &AtomicBool) -> R<()> {
    let t = tool::Temp::new()?;
    let mut list = String::from("ffconcat version 1.0\n");
    for (n, (i, ms)) in f.into_iter().enumerate() {
        if cancel.load(std::sync::atomic::Ordering::Relaxed) {
            return Err("cancelled".into());
        }
        std::fs::write(t.0.join(format!("{n}.png")), write_png(&within(i, (o.width, o.height))?, true)?).map_err(|e| e.to_string())?;
        list += &format!("file {n}.png\noption framerate 1000\nduration {}\n", f64::from(ms) / 1000.0);
    }
    let l = t.0.join("list.txt");
    std::fs::write(&l, list).map_err(|e| e.to_string())?;
    let mut c = ff()?;
    c.args(["-nostdin", "-n", "-f", "concat", "-safe", "0", "-i"]).arg(&l).args(["-fps_mode", "passthrough", "-loop", "0"]);
    if to == "gif" {
        c.args(["-vf", PALETTE]);
    } else {
        c.args(["-c:v", "libwebp_anim", "-quality", &o.quality.to_string(), "-lossless", if o.lossless { "1" } else { "0" }, "-pix_fmt", if o.lossless { "bgra" } else { "yuva420p" }]);
    }
    c.arg(out);
    let r = tool::run(c, vec![], MINUTES * 4, cancel)?;
    if r.ok() { Ok(()) } else { Err(r.why()) }
}

/// Icon or cursor with every usual size up to the picture's own.
fn icon(i: &DynamicImage, cursor: bool) -> R<Vec<u8>> {
    let side = i.width().max(i.height());
    let all: &[u32] = if cursor { &[32, 48, 64, 128, 256] } else { &[16, 24, 32, 48, 64, 128, 256] };
    let mut pngs = vec![];
    for s in all.iter().filter(|s| **s <= side.max(all[0])) {
        let small = fit(i.to_rgba8().into(), (*s, *s))?;
        let mut c = RgbaImage::new(*s, *s);
        image::imageops::overlay(&mut c, &small, i64::from((s - small.width()) / 2), i64::from((s - small.height()) / 2));
        pngs.push((*s, write_png(&c.into(), false)?));
    }
    let mut b = vec![0, 0, if cursor { 2 } else { 1 }, 0, pngs.len() as u8, 0];
    let mut at = 6 + 16 * pngs.len();
    for (s, p) in &pngs {
        let d = if *s >= 256 { 0 } else { *s as u8 };
        b.extend([d, d, 0, 0]);
        b.extend(if cursor { [0; 4] } else { [1, 0, 32, 0] }); // cursor: the hotspot is the top left corner
        b.extend((p.len() as u32).to_le_bytes());
        b.extend((at as u32).to_le_bytes());
        at += p.len();
    }
    pngs.into_iter().for_each(|p| b.extend(p.1));
    Ok(b)
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use crate::tool::Temp;
    use image::Rgba;

    fn no() -> AtomicBool {
        AtomicBool::new(false)
    }
    /// Left half red, right half blue; the lower half of the blue is see-through.
    fn sample(alpha: bool) -> DynamicImage {
        RgbaImage::from_fn(96, 64, |x, y| if x < 48 { Rgba([220, 40, 30, 255]) } else { Rgba([20, 60, 200, if alpha && y >= 32 { 0 } else { 255 }]) }).into()
    }
    fn near(i: &DynamicImage, x: u32, y: u32, want: [u8; 3], tol: i32) {
        let p = i.to_rgba8().get_pixel(x, y).0;
        assert!((0..3).all(|c| (i32::from(p[c]) - i32::from(want[c])).abs() <= tol), "{p:?} instead of {want:?}");
    }

    #[test]
    fn every_output_opens_again() {
        let t = Temp::new().unwrap();
        for alpha in [false, true] {
            let src = t.0.join(format!("a{alpha}.png"));
            sample(alpha).save(&src).unwrap();
            for to in OUTPUTS {
                let out = t.0.join(format!("{alpha}.{to}"));
                convert(&src, &out, &Options::default(), &no()).unwrap_or_else(|e| panic!("{to}: {e}"));
                let i = open(&out, (0, 0), &no()).unwrap_or_else(|e| panic!("open {to}: {e}"));
                if matches!(*to, "ico" | "cur") {
                    assert_eq!((i.width(), i.height()), (64, 64), "{to}");
                    continue;
                }
                assert_eq!((i.width(), i.height()), (96, 64), "{to}");
                println!("{to} {alpha}");
                near(&i, 20, 20, [220, 40, 30], 14);
                near(&i, 70, 10, [20, 60, 200], 14);
                if alpha && !matches!(*to, "jpg" | "ppm" | "pcx" | "hdr" | "bmp" | "exr") {
                    assert!(i.to_rgba8().get_pixel(75, 55).0[3] < 20, "{to}: transparency");
                }
                if alpha && matches!(*to, "jpg" | "ppm" | "pcx" | "hdr") {
                    near(&i, 75, 55, [255; 3], 6);
                }
            }
        }
        for d in DDS {
            let out = t.0.join(format!("{d}.dds"));
            convert(&t.0.join("afalse.png"), &out, &Options { dds: d.to_string(), ..Default::default() }, &no()).unwrap_or_else(|e| panic!("{d}: {e}"));
            assert_eq!(open(&out, (0, 0), &no()).unwrap().width(), 96, "{d}");
        }
        for to in ["webp", "avif"] {
            let out = t.0.join(format!("l.{to}"));
            convert(&t.0.join("afalse.png"), &out, &Options { lossless: true, ..Default::default() }, &no()).unwrap();
            near(&open(&out, (0, 0), &no()).unwrap(), 47, 63, [220, 40, 30], 1);
        }
    }

    #[test]
    fn sizes_rotation_svg_animation() {
        let t = Temp::new().unwrap();
        assert_eq!(fit(sample(true), (48, 0)).unwrap().height(), 32);
        assert_eq!(fit(sample(true), (1000, 32)).unwrap().width(), 48);
        // no dark fringe between blue and nothing
        near(&fit(sample(true), (48, 32)).unwrap(), 36, 15, [20, 60, 200], 4);
        let svg = t.0.join("a.svg");
        std::fs::write(&svg, r##"<svg xmlns="http://www.w3.org/2000/svg" width="10" height="20"><rect width="10" height="20" fill="#0f0"/><image href="C:/x.png" width="5" height="5"/></svg>"##).unwrap();
        let out = t.0.join("s.png");
        convert(&svg, &out, &Options { width: 300, ..Default::default() }, &no()).unwrap();
        let i = open(&out, (0, 0), &no()).unwrap();
        assert_eq!((i.width(), i.height()), (300, 600));
        // upright: a phone photo with orientation 6, metadata kept
        let jpg = t.0.join("p.jpg");
        on_white(&sample(false)).save(&jpg).unwrap();
        let exe = tool::exiftool().unwrap();
        assert!(crate::meta::exiftool(&exe, &["-overwrite_original", "-n", "-Orientation=6", "-Artist=Ana", &jpg.display().to_string()], &no()).unwrap().ok());
        for to in ["webp", "avif", "jpg", "png", "tiff"] {
            let out = t.0.join(format!("r.{to}"));
            convert(&jpg, &out, &Options { keep_metadata: true, ..Default::default() }, &no()).unwrap();
            let i = open(&out, (0, 0), &no()).unwrap();
            assert_eq!((i.width(), i.height()), (64, 96), "{to}");
            assert!(crate::meta::read_tags(&out).unwrap().iter().any(|x| x.0 == "IFD0:Artist" && x.1 == "Ana"), "{to}");
        }
        // animation keeps frames and times, both ways
        let gif = t.0.join("a.gif");
        let mut c = ff().unwrap();
        c.args(["-f", "lavfi", "-i", "testsrc=d=1:s=64x48:r=5"]).arg(&gif);
        assert!(tool::run(c, vec![], MINUTES, &no()).unwrap().ok());
        let webp = t.0.join("a.webp");
        convert(&gif, &webp, &Options { width: 32, ..Default::default() }, &no()).unwrap();
        let back = t.0.join("b.gif");
        convert(&webp, &back, &Options::default(), &no()).unwrap();
        let f = frames(&back).unwrap();
        assert_eq!((f.len(), f[0].0.width(), f.iter().map(|x| x.1).sum::<u32>()), (5, 32, 1000));
    }

    /// Pages of 40 x 30 in one grey each, with what a scanner writes; `kind` 1 is a small copy.
    pub fn scan(pages: &[(u8, u32, u32)], little: bool) -> Vec<u8> {
        let n = |v: u32, len: usize| { let b = v.to_be_bytes()[4 - len..].to_vec(); if little { b.into_iter().rev().collect() } else { b } };
        let mut b = [if little { b"II".to_vec() } else { b"MM".to_vec() }, n(42, 2), n(8, 4)].concat();
        for (i, (grey, wide, kind)) in pages.iter().enumerate() {
            let tags = [(254, *kind), (256, *wide), (257, 30), (258, 8), (259, 1), (262, 1), (273, b.len() as u32 + 2 + 10 * 12 + 4), (277, 1), (278, 30), (279, wide * 30)];
            b.extend(n(10, 2));
            for (t, v) in tags {
                b.extend([n(t, 2), n(4, 2), n(1, 4), n(v, 4)].concat());
            }
            let end = b.len() as u32 + 4 + wide * 30;
            b.extend(n(if i + 1 < pages.len() { end } else { 0 }, 4));
            b.extend(vec![*grey; (wide * 30) as usize]);
        }
        b
    }
    #[test]
    fn every_page_of_a_scan() {
        let t = Temp::new().unwrap();
        for little in [true, false] {
            let f = t.0.join(format!("scan {little}.tif"));
            std::fs::write(&f, scan(&[(10, 40, 0), (90, 8, 1), (200, 40, 0), (90, 8, 0), (120, 44, 2)], little)).unwrap();
            let made = convert(&f, &t.0.join(format!("0{little}.png")), &Options::default(), &no()).unwrap();
            assert_eq!(made.len(), 3, "the small copies are not pages: {made:?}");
            for (p, grey) in made.iter().zip([10, 200, 120]) {
                near(&open(p, (0, 0), &no()).unwrap(), 20, 15, [grey; 3], 1);
            }
            std::fs::write(&f, scan(&[(10, 40, 0), (90, 8, 1)], little)).unwrap();
            let out = t.0.join(format!("1{little}.webp"));
            assert_eq!(convert(&f, &out, &Options::default(), &no()).unwrap(), std::slice::from_ref(&out));
        }
        // damaged: in circles, cut short, or something else
        let mut b = scan(&[(10, 40, 0)], true);
        b[8 + 2 + 120] = 8;
        assert_eq!(pages(&b), [8]);
        assert!(pages(&b[..9]).is_empty() && pages(b"II*").is_empty() && pages(b"\x89PNG").is_empty() && pages(&[]).is_empty());
    }

    /// Photos that cannot be generated here: DARKHUB_SAMPLES is a folder with sample.heic, sample.nef...
    #[test]
    fn camera_samples() {
        let Some(d) = std::env::var_os("DARKHUB_SAMPLES").map(std::path::PathBuf::from) else { return };
        let t = Temp::new().unwrap();
        for f in std::fs::read_dir(d).unwrap().flatten().filter(|f| f.path().is_file()) {
            let s = std::time::Instant::now();
            let r = open(&f.path(), (0, 0), &no()).map(|i| {
                let _ = fit(i.to_rgba8().into(), (400, 0)).unwrap().save(std::env::temp_dir().join(format!("dhs-{}.png", tool::name(&f.path()))));
                (i.width(), i.height(), i.color())
            });
            println!("{:?} {r:?} {:?}", f.file_name(), s.elapsed());
        }
        drop(t);
    }
}
