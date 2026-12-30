//! The self-test: on each new Windows, each part is tried once before it is left on. And what a drawing costs, measured.
use crate::draw::{Gpu, Program};
use crate::scene::{Pane, What};
use crate::video::Video;
use crate::{Home, R, bake, picture, win};
use desk_model::files::{Check, Power};
use desk_model::rules::{self, MARK, Moment};
use std::path::Path;
use std::time::{Duration, Instant};
use windows::Win32::Graphics::Direct3D11::*;
use windows::core::w;

/// What the lines of the wallpaper hear, for four seconds: the highest line in each half. Nothing is kept.
pub fn ear() -> R<()> {
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || crate::ear::listen(desk_model::rules::BANDS, || true, move |b| _ = tx.send(b.iter().copied().fold(0.0f32, f32::max))));
    for _ in 0..8 {
        std::thread::sleep(Duration::from_millis(500));
        let l: Vec<f32> = rx.try_iter().collect();
        println!("{} pictures, highest {:.2}", l.len(), l.iter().copied().fold(0.0, f32::max));
    }
    Ok(())
}
/// Writes the checks as JSON: a fall of the test itself is a result too, and who called sees it.
pub fn run(home: &Home) -> R<()> {
    let mut all: Vec<(Check, bool, String)> = vec![];
    let mut add = |c, r: R<String>| {
        let (ok, text) = r.map_or_else(|e| (false, e.0), |t| (true, t));
        all.push((c, ok, text));
        ok
    };
    let theme = home.themed(&home.config()).or_else(|_| home.theme("pokeralho.eclipse"))?;
    let lit = |b: Vec<u8>| b.chunks_exact(4).any(|p| p[..3].iter().any(|x| *x > 120));
    let mut kit = None;
    add(Check::Draw, (|| {
        let g = Gpu::new(false)?;
        let p = Program::wgsl(&g, &theme.shader)?;
        let (size, t) = ([640, 360], g.canvas([640, 360])?);
        p.draw(&g, &g.view(&t)?, size, &rules::uniform(&theme.t, size, MARK));
        if !lit(g.read(&t, size)?) {
            return Err("the drawing came out black".into());
        }
        let text = format!("soft={}", g.soft);
        kit = Some((g, p));
        Ok(text)
    })());
    let place = win::place();
    let text = place.as_ref().map(|p| format!("{} layered={}", win::class_of(p.parent), p.layered)).map_err(|e| crate::Fail(e.0.clone()));
    add(Check::Place, text);
    if let (Ok(place), Some((g, p))) = (&place, kit) {
        let main = win::monitors().into_iter().find(|m| m.main);
        add(Check::Behind, (|| {
            let pane = Pane::new(&g, place, main.ok_or("no monitor")?)?;
            let mut what = What::Shader(p, Box::new(theme.t.clone()));
            what.show(&g, &pane, 0, MARK)?;
            // the other of its two pictures: this one is not shown, and can be read
            what.draw_to(&g, &g.view(&pane.back)?, pane.at.size(), 0, MARK, None);
            let drawn = lit(g.read(&pane.back, pane.at.size())?);
            std::thread::sleep(Duration::from_millis(400));
            win::pump();
            match (drawn, place.holds(pane.window)) {
                (true, true) => Ok(format!("{:?}", pane.at.size())),
                (false, _) => Err("the drawing came out black".into()),
                _ => Err("the window did not stay behind the icons".into()),
            }
        })());
        place.left();
        std::thread::sleep(Duration::from_millis(100));
        win::pump();
        add(Check::Back, match win::find(Some(place.parent), None, w!("DarkHubDeskScene")) {
            None => Ok(String::new()),
            Some(_) => Err("our window is still there".into()),
        });
    }
    add(Check::Video, (|| {
        let f = std::env::temp_dir().join(format!("darkhub-desk-{}.mp4", std::process::id()));
        let r = bake::bake(&theme, [640, 360], 0.5, &f).and_then(|()| {
            let g = Gpu::new(true)?;
            Video::open(&g, &f, false).map(|v| format!("{:?} card={}", v.size, g.video))
        });
        let _ = std::fs::remove_file(f);
        r
    })());
    add(Check::Picture, picture::check().map(|n| n.to_string()));
    add(Check::Bars, (|| {
        let n = crate::taskbar::theirs().len();
        if n == 0 {
            return Err("the bar of Windows was not found".into());
        }
        crate::shell::check(&theme.t)?;
        Ok(n.to_string())
    })());
    // the progress of the small video went through the same place: the last line is the answer
    println!("{}", serde_json::to_string(&all).map_err(|e| e.to_string())?);
    Ok(())
}

/// What one picture of the wallpaper takes from the card, on all the monitors: in rows long enough to wake it up, for a third of
/// a second, on no screen. The best row counts, as the others had something else to do too.
pub fn power(home: &Home) -> R<Power> {
    let g = Gpu::new(false)?;
    if g.soft {
        return Ok(Power { soft: true, ms: 0.0 });
    }
    let theme = home.themed(&home.config()).or_else(|_| home.theme("pokeralho.eclipse"))?;
    let p = Program::kept(&g, &theme.shader, &home.dir().join(format!("cache/shader-{}.bin", theme.key)))?;
    let sizes: Vec<[u32; 2]> = win::monitors().iter().map(win::Monitor::size).collect();
    let mut views: Vec<([u32; 2], ID3D11RenderTargetView)> = vec![];
    for s in &sizes {
        if !views.iter().any(|v| v.0 == *s) {
            views.push((*s, g.view(&g.canvas(*s)?)?));
        }
    }
    let mut end = None;
    unsafe { g.d.CreateQuery(&D3D11_QUERY_DESC { Query: D3D11_QUERY_EVENT, MiscFlags: 0 }, Some(&mut end))? };
    let end = end.ok_or("no clock")?;
    let moment = Moment { woke: 1.0, ..MARK };
    let (from, mut row, mut best) = (Instant::now(), 1u32, f64::INFINITY);
    while from.elapsed() < Duration::from_millis(350) {
        let t = Instant::now();
        for _ in 0..row {
            for s in &sizes {
                let view = &views.iter().find(|v| v.0 == *s).expect("one for each").1;
                p.draw_part(&g, view, *s, &rules::uniform(&theme.t, *s, moment), rules::moving(&theme.t, *s));
            }
        }
        unsafe {
            g.c.End(&end);
            g.c.Flush();
            let mut done = windows::core::BOOL(0);
            while t.elapsed() < Duration::from_secs(2) && !(g.c.GetData(&end, Some((&raw mut done).cast()), 4, 0).is_ok() && done.as_bool()) {
                std::thread::yield_now();
            }
        }
        let took = t.elapsed().as_secs_f64() * 1000.0;
        best = best.min(took / f64::from(row));
        if took < 8.0 && row < 512 {
            row *= 2;
        }
    }
    Ok(Power { soft: false, ms: best as f32 })
}

/// `cost [video]`: what each frame takes from the card and from the processor, for ten seconds, on no screen.
pub fn cost(home: &Home, video: Option<&Path>) -> R<()> {
    let theme = home.theme("pokeralho.eclipse")?;
    let g = Gpu::new(video.is_some())?;
    let size = win::monitors().iter().find(|m| m.main).ok_or("no monitor")?.size();
    let mut what = match video {
        Some(f) => What::Videos(vec![(f.into(), Video::open(&g, f, true)?)]),
        None => What::Shader(Program::wgsl(&g, &theme.shader)?, Box::new(theme.t.clone())),
    };
    let fps = if video.is_some() { theme.t.wallpaper.baked.fps } else { theme.t.wallpaper.live.fps };
    let t = g.canvas(size)?;
    let view = g.view(&t)?;
    let q = |k| -> R<ID3D11Query> {
        let mut q = None;
        unsafe { g.d.CreateQuery(&D3D11_QUERY_DESC { Query: k, MiscFlags: 0 }, Some(&mut q))? };
        Ok(q.ok_or("no clock")?)
    };
    let (dis, a, b) = (q(D3D11_QUERY_TIMESTAMP_DISJOINT)?, q(D3D11_QUERY_TIMESTAMP)?, q(D3D11_QUERY_TIMESTAMP)?);
    let (from, busy, mut n, mut all) = (Instant::now(), win::used().0, 0u32, vec![]);
    while from.elapsed().as_secs() < 10 {
        unsafe {
            g.c.Begin(&dis);
            g.c.End(&a);
        }
        if let What::Videos(v) = &mut what {
            v[0].1.show(&g, from.elapsed().as_secs_f64())?;
        }
        what.draw_to(&g, &view, size, 0, Moment { time: from.elapsed().as_secs_f32(), ..MARK }, if n > 0 { rules::moving(&theme.t, size) } else { None });
        unsafe {
            g.c.End(&b);
            g.c.End(&dis);
            g.c.Flush();
        }
        n += 1;
        std::thread::sleep(Duration::from_secs_f64(f64::from(n) / f64::from(fps)).saturating_sub(from.elapsed()));
        let (mut j, mut x, mut y) = (D3D11_QUERY_DATA_TIMESTAMP_DISJOINT::default(), 0u64, 0u64);
        unsafe {
            let _ = g.c.GetData(&dis, Some((&raw mut j).cast()), size_of_val(&j) as u32, 0);
            let _ = g.c.GetData(&a, Some((&raw mut x).cast()), 8, 0);
            let _ = g.c.GetData(&b, Some((&raw mut y).cast()), 8, 0);
        }
        if !j.Disjoint.as_bool() && j.Frequency > 0 && y > x && x > 0 {
            all.push((y - x) as f64 / j.Frequency as f64 * 1000.0);
        }
    }
    all.sort_by(f64::total_cmp);
    let (cpu, mb) = win::used();
    let mid = all.get(all.len() / 2).copied().unwrap_or(f64::NAN);
    let cores = std::thread::available_parallelism().map_or(1, usize::from) as f64;
    println!("{size:?} {n} frames: card {mid:.3} ms each, {:.2}% of it; processor {:.3}% of all; {mb:.0} MB", mid * f64::from(fps) / 10.0, (cpu - busy) / from.elapsed().as_secs_f64() / cores * 100.0);
    Ok(())
}
