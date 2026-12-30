//! An extension on the screen: a page of ours with the extension in a sandboxed frame, and the messages between both.
use super::{Hub, ext};
use crate::lock;
use crate::web::{Go, Web};
use dh_core::i18n::Lang;
use eframe::egui;
use serde_json::{Value, json};
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};
use std::sync::{Arc, Mutex};

const HOME: &str = "http://darkhub-ext.localhost/";

#[derive(Default)]
pub struct Said {
    /// JSON for the page.
    out: Vec<String>,
    pub toast: Option<String>,
    pub go: Option<String>,
    /// What a card asks for, in points.
    pub height: Option<f32>,
}
pub struct Frame {
    pub pkg: Value,
    pub web: Web,
    pub said: Arc<Mutex<Said>>,
}

/// `key` marks what our page relays: the extension cannot know it, so it cannot speak to the app by another way.
fn shell(key: &str) -> String {
    format!(r#"<!doctype html><meta charset="utf-8"><style>html,body,iframe{{margin:0;width:100%;height:100%;border:0;display:block;background:#0a0b09;overflow:hidden}}</style><iframe id="f" title="extension" sandbox="allow-scripts allow-forms allow-modals"></iframe><script>
const f=document.getElementById("f");
addEventListener("message",e=>{{if(e.source===f.contentWindow&&e.data&&e.data.__dh===1)window.ipc.postMessage("{key}"+JSON.stringify(e.data))}});
window.dhPost=m=>{{m.__dh=1;f.contentWindow.postMessage(m,"*")}};
f.src="{HOME}page";</script>"#)
}

impl Frame {
    pub fn open(ctx: &egui::Context, hub: &Arc<Hub>, id: &str, kind: &str, n: usize, lang: Lang) -> Result<Self, String> {
        let pkg = hub.record(id).filter(|r| r.is_ext()).ok_or("not installed")?.pkg;
        let entry = pkg["contributes"][kind][n]["entry"].as_str().ok_or("no such page")?;
        let html = ext::page(&pkg, entry, lang);
        let mut b = [0u8; 16];
        getrandom::fill(&mut b).map_err(|e| e.to_string())?;
        let key: String = b.iter().map(|b| format!("{b:02x}")).collect();
        let own = shell(&key);
        let said: Arc<Mutex<Said>> = Arc::default();
        let busy = Arc::new(AtomicUsize::new(0));
        let (h, s, c, me) = (hub.clone(), said.clone(), ctx.clone(), id.to_string());
        let heard = move |r: wry::http::Request<String>| {
            let Some(m) = r.body().strip_prefix(&key).and_then(|m| serde_json::from_str::<Value>(m).ok()) else { return };
            match m["type"].as_str() {
                Some("log") => h.log(&me, m["level"].as_str().unwrap_or_default(), &m["args"].as_array().into_iter().flatten().take(20).filter_map(Value::as_str).collect::<Vec<_>>().join(" ")),
                Some("toast") => lock(&s).toast = m["text"].as_str().map(|t| t.chars().take(300).collect()),
                Some("navigate") => lock(&s).go = m["page"].as_str().map(String::from),
                Some("height") => lock(&s).height = m["value"].as_f64().map(|v| (v as f32).clamp(60.0, 600.0)),
                Some("call") => {
                    let (h, s, c, me, busy) = (h.clone(), s.clone(), c.clone(), me.clone(), busy.clone());
                    let many = busy.fetch_add(1, Relaxed) >= 32;
                    let work = move || {
                        let r = if many { Err("pedidos demais ao mesmo tempo".to_string()) } else { h.call(&me, m["method"].as_str().unwrap_or_default(), &m["params"]) };
                        busy.fetch_sub(1, Relaxed);
                        let r = match r {
                            Ok(v) => json!({ "type": "result", "id": m["id"], "ok": true, "value": v }),
                            Err(e) => json!({ "type": "result", "id": m["id"], "ok": false, "error": e }),
                        };
                        lock(&s).out.push(r.to_string());
                        c.request_repaint();
                    };
                    if many { work() } else { _ = std::thread::spawn(work) }
                }
                _ => {}
            }
            c.request_repaint();
        };
        let serve = move |_: wry::WebViewId, r: wry::http::Request<Vec<u8>>| {
            let (body, csp) = match r.uri().path() {
                "/page" => (html.clone(), ext::CSP.to_string()),
                _ => (own.clone(), format!("default-src 'none'; script-src 'unsafe-inline'; style-src 'unsafe-inline'; frame-src {HOME}")),
            };
            wry::http::Response::builder().header("content-type", "text/html; charset=utf-8").header("content-security-policy", csp).header("cache-control", "no-store").header("x-content-type-options", "nosniff").body(body.into_bytes().into()).expect("fixed headers")
        };
        let stay = |u: &str| if u.starts_with(HOME) || u.starts_with("darkhub-ext://") || u == "about:blank" { Go::Stay } else { Go::Drop };
        let web = Web::open(ctx, "extensions", stay, |b| b.with_custom_protocol("darkhub-ext".into(), serve).with_ipc_handler(heard).with_download_started_handler(|_, _| false).with_url("darkhub-ext://localhost/"))?;
        Ok(Self { pkg, web, said })
    }
    /// Does this extension read the sensors?
    pub fn sensors(&self) -> bool {
        self.pkg["permissions"].as_array().is_some_and(|p| p.iter().any(|p| p == "sensors"))
    }
    /// A notification or another page, when the extension asked for one.
    pub fn wishes(&self, cx: &mut dh_core::Cx) {
        let (toast, go) = {
            let mut s = lock(&self.said);
            (s.toast.take(), s.go.take())
        };
        if let Some(m) = toast
            && super::ext::may_tell(self.pkg["id"].as_str().unwrap_or_default(), std::time::Instant::now())
        {
            crate::notify(&super::model::text(&self.pkg["name"], cx.t.lang), &m);
        }
        if let Some(p) = go {
            *cx.go = dh_core::nav::id(&p);
        }
    }
    /// Answers and events that threads left for the page.
    pub fn deliver(&self) {
        let all = std::mem::take(&mut lock(&self.said).out);
        for m in all {
            _ = self.web.view.evaluate_script(&format!("dhPost({m})")); // a page that is gone needs no answer
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const TRY: &str = r#"<!doctype html><script>
const no = async (n, f) => { try { await f(); console.error("OPEN " + n) } catch (e) { console.log("closed " + n) } };
(async () => {
  const i = await darkhub.app.info(); console.log("id " + i.id);
  await darkhub.storage.set("a", {b: "é"}); console.log("kept " + (await darkhub.storage.get("a")).b);
  await no("sensors", () => darkhub.sensors.read());
  await no("parent", () => parent.document.title);
  await no("fetch", () => fetch("https://example.invalid/"));
  await no("cookies", () => document.cookie);
  try { window.ipc.postMessage(JSON.stringify({__dh: 1, type: "log", level: "error", args: ["OPEN ipc"]})) } catch (e) {}
  try { top.location = "https://example.invalid/" } catch (e) {}
  setTimeout(() => console.log("end"), 500);
})();
</script>"#;

    /// `cargo test -p dh_network hub::frame -- --ignored`: opens a window for a few seconds. The extension reaches what
    /// it asked for, and nothing else.
    #[test]
    #[ignore]
    fn an_extension_in_the_real_browser() {
        use winit::platform::windows::EventLoopBuilderExtWindows;
        struct Viewer(Arc<Hub>, Option<Frame>, bool);
        impl eframe::App for Viewer {
            fn ui(&mut self, ui: &mut egui::Ui, _: &mut eframe::Frame) {
                let ctx = ui.ctx().clone();
                ctx.request_repaint_after(std::time::Duration::from_millis(30));
                let time = ctx.input(|i| i.time);
                if time < 0.5 {
                    return; // the window shows first
                }
                let f = self.1.get_or_insert_with(|| Frame::open(&ctx, &self.0, "eu.prova", "pages", 0, Lang::Pt).unwrap());
                f.deliver();
                f.web.place(&ctx, ctx.content_rect());
                let end = lock(&self.0.logs).get("eu.prova").is_some_and(|l| l.iter().any(|l| l.1 == "end"));
                if (end || time > 20.0) && !self.2 {
                    self.2 = true;
                    ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                }
            }
        }
        let (h, _) = super::super::test_hub("frame");
        let p = json!({ "schemaVersion": 1, "type": "extension", "id": "eu.prova", "version": "1.0.0", "name": "Prova", "author": { "github": "eu" }, "permissions": ["storage"], "contributes": { "pages": [{ "id": "main", "title": "Prova", "entry": "index.html" }] }, "files": { "index.html": TRY } });
        h.install(&p, false, Value::Null, false).unwrap_or_else(|e| panic!("{e:?}"));
        let o = eframe::NativeOptions { viewport: egui::ViewportBuilder::default().with_inner_size([600.0, 300.0]), event_loop_builder: Some(Box::new(|b| _ = b.with_any_thread(true))), ..Default::default() };
        let v = Viewer(h.clone(), None, false);
        eframe::run_native("DarkHub test", o, Box::new(move |_| Ok(Box::new(v)))).unwrap();
        let logs: Vec<String> = lock(&h.logs).get("eu.prova").into_iter().flatten().map(|l| l.1.clone()).collect();
        for want in ["id eu.prova", "kept é", "closed sensors", "closed parent", "closed fetch", "closed cookies", "end"] {
            assert!(logs.iter().any(|l| l == want), "{want}: {logs:#?}");
        }
        assert!(!logs.iter().any(|l| l.contains("OPEN")), "{logs:#?}");
        std::fs::remove_dir_all(&h.dir).unwrap();
    }
}
