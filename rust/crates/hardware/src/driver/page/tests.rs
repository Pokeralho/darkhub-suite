use super::*;
use crate::driver::plan::tests::{card, package};
use crate::driver::search::{NO_NEWER, Wu};
use crate::testkit::{screen, wait};
use egui_kittest::{Harness, kittest::Queryable};

fn dev(class: &str, id: &str, name: &str, code: u32) -> Device {
    Device { version: "1.0.0.0".into(), inf: "oem1.inf".into(), ..Device::new(Raw { id: id.into(), name: name.into(), class: class.into(), code, ids: vec![id.into()], ..Default::default() }) }
}
/// A PC with NVIDIA's card up to date, a network with something newer and a device that nobody knows.
fn pc() -> Search {
    let nv = Device { version: "32.0.16.2147".into(), date: "2026-12-01".into(), inf: "oem10.inf".into(), vram: 8 << 30, ..Device::new(card("10DE", "2D05", "nvlddmkm", "NVIDIA GeForce RTX 5060")) };
    let mut s = Search::default();
    let p = Package { version: "621.47".into(), ..package(Vendor::Nvidia, &[&nv], "621.47") };
    let up = updates(&serde_json::json!([{ "id": "11111111-1111-1111-1111-111111111111", "title": "Intel - net - 19.51.50.2", "hardwareId": r"PCI\NET", "date": "2026-08-04", "size": 13 << 20 }]));
    s.take(News::Devices(vec![nv, dev("Net", r"PCI\NET", "Wi-Fi 7265", 0), dev("MEDIA", r"HDAUDIO\A", "Realtek Audio", 0), dev("", r"PCI\ODD&CC_0C0500", "Controlador SM", 28)], search::Pc::default(), false));
    s.take(News::Maker(Vendor::Nvidia, vec![p], vec![]));
    s.take(News::Maker(Vendor::Amd, vec![], vec![]));
    s.take(News::Updates(up, Wu::Ok));
    s.take(News::Looking(1, 1));
    s.take(News::Catalog(vec![], None));
    s
}
/// The same with a newer driver for the sound too.
fn two() -> Search {
    let mut s = pc();
    let mut u = s.updates[0].clone();
    (u.id, u.hardware, u.version) = ("wu2".into(), r"hdaudio\a".into(), "6.0.9514.1".into());
    s.take(News::Updates(vec![s.updates[0].clone(), u], Wu::Ok));
    s
}
/// Never searches by itself.
fn page(tab: Tab, s: Search) -> Page {
    Page { began: true, tab, s, camera: cam::Camera::with(camera::State { cameras: vec![("Cam".into(), 10)], issues: vec![camera::Issue::Device("Cam".into(), 10), camera::Issue::Denied], repaired: true, darkos: true }), ..Default::default() }
}
fn has(h: &Harness<'static, Page>, text: &str) -> bool {
    h.query_all_by_label_contains(text).next().is_some()
}
#[track_caller]
fn all(h: &Harness<'static, Page>, l: &[&str]) {
    for text in l {
        assert!(has(h, text), "{text}");
    }
}

#[test]
fn my_pc_on_screen() {
    for lang in [Lang::Pt, Lang::En] {
        let w = |pt: &'static str, en: &'static str| if lang == Lang::Pt { pt } else { en };
        let mut h = screen(page(Tab::Pc, pc()), lang);
        wait(&mut h, "RTX 5060");
        all(&h, &["621.47", w("Em dia", "Up to date"), w("Rede", "Network"), w("1 driver mais novo", "1 newer driver"), w("Nada mais novo no Windows Update", "Nothing newer on Windows Update"), w("1 precisa de driver", "1 needs a driver")]);
        assert!(!has(&h, w("Reinstalar", "Reinstall")), "on a healthy PC the menu has it");
        // one part, and a device of it
        h.get_by_label_contains(w("Rede", "Network")).click();
        h.run_steps(4);
        h.get_by_label("Wi-Fi 7265").click();
        h.run_steps(4);
        all(&h, &["oem1.inf", w("Atualizar para 19.51.50.2", "Update to 19.51.50.2"), w("Outras versões", "Other versions")]);
        h.get_by_label(w("Voltar", "Back")).click();
        h.run_steps(4);
        assert!(!has(&h, "oem1.inf"));
        assert!(!h.state().work.running());
    }
}

/// What the person does not want to hear about is not announced in "My PC", and the card does not say that it is up to date.
#[test]
fn an_ignored_driver_is_quiet_everywhere() {
    for lang in [Lang::Pt, Lang::En] {
        let w = |pt: &'static str, en: &'static str| if lang == Lang::Pt { pt } else { en };
        let mut s = pc();
        let nv = s.devices[0].clone();
        s.take(News::Maker(Vendor::Nvidia, vec![Package { version: "630.10".into(), installed: "621.47".into(), ..package(Vendor::Nvidia, &[&nv], "630.10") }], vec![]));
        s.take(News::Updates(s.updates.clone(), Wu::Ok));
        let mut p = page(Tab::Pc, s);
        p.choices.ignored = p.s.items.iter().map(Choices::key).collect();
        assert_eq!(p.choices.ignored.len(), 2);
        let mut h = screen(p, lang);
        wait(&mut h, "RTX 5060");
        all(&h, &[w("ignorar a versão 630.10", "ignore version 630.10")]);
        assert!(!has(&h, w("driver mais novo", "newer driver")) && !has(&h, w("Em dia", "Up to date")));
        h.get_by_label_contains(w("Rede", "Network")).click();
        h.run_steps(4);
        assert!(has(&h, "Wi-Fi 7265") && !has(&h, w("Nova:", "New:")));
        h.state_mut().tab = Tab::Updates;
        h.state_mut().s.devices.retain(|d| !d.needs());
        h.run_steps(3);
        all(&h, &[w("Nada além do que você ignorou", "Nothing besides what you ignored"), w("drivers ignorados", "ignored drivers")]);
    }
}

#[test]
fn updates_on_screen() {
    for lang in [Lang::Pt, Lang::En] {
        let w = |pt: &'static str, en: &'static str| if lang == Lang::Pt { pt } else { en };
        let mut h = screen(page(Tab::Updates, pc()), lang);
        wait(&mut h, "Wi-Fi 7265");
        all(&h, &["1.0.0.0 → 19.51.50.2", w("nada novo", "nothing new"), w("1 novo", "1 new"), "Controlador SM", w("Nenhuma fonte tem driver", "No source has a driver")]);
        assert!(!has(&h, w("marcado", "chosen")), "one alone needs no choice");
        h.state_mut().s = two();
        h.run_steps(3);
        all(&h, &[w("Instalar tudo (2)", "Install all (2)"), w("2 drivers marcados", "2 drivers chosen")]);
        // the row turns it off, and what is chosen is what the window shows
        h.get_by_role_and_label(egui::accesskit::Role::Button, "Realtek Audio").click();
        h.run_steps(3);
        all(&h, &[w("1 driver marcado", "1 driver chosen")]);
        h.get_by_label(w("Instalar", "Install")).click();
        h.run_steps(4);
        assert!(matches!(&h.state().window, Some(Window::Install(l)) if l.len() == 1 && l[0].device == "Wi-Fi 7265"));
        all(&h, &[w("Instalar agora", "Install now"), w("Criar um ponto de restauração antes", "Make a restore point first")]);
        assert!(!h.state().work.running(), "nothing starts before the button of the window");
        h.get_by_label(w("Cancelar", "Cancel")).click();
        h.run_steps(4);
        assert!(h.state().window.is_none());

        // Windows Update turned off, and what a maker could not answer
        let mut s = pc();
        (s.wu, s.catalog_error, s.errors) = (Some(Wu::Blocked(vec![Blocker::Service])), Some("timeout".into()), vec![(Vendor::Nvidia, "x".into())]);
        h.state_mut().s = s;
        h.run_steps(3);
        all(&h, &[w("O Windows Update está desligado", "Windows Update is turned off"), w("Ligar temporariamente e procurar", "Turn on temporarily and search"), w("não respondeu", "no answer"), w("Nenhuma fonte respondeu por ele", "No source answered for it")]);
        // only one of the two that know devices answered: nothing is said for the other
        h.state_mut().s.wu = Some(Wu::Ok);
        h.run_steps(3);
        assert!(has(&h, w("O Windows Update não tem driver para ele", "Windows Update has no driver for it")));
        // nobody answered at all: that is not "nothing newer"
        let mut s = pc();
        s.devices.retain(|d| !d.needs());
        (s.packages, s.errors, s.catalog_error) = (vec![], vec![(Vendor::Nvidia, "x".into())], Some("x".into()));
        s.take(News::Updates(vec![], Wu::Offline));
        h.state_mut().s = s;
        h.run_steps(3);
        assert!(!has(&h, w("Nenhum driver mais novo", "No newer driver")));
    }
}

/// Four sources and the button do not fit on one line of the smallest window: they go on below, never one over the other.
#[test]
fn the_sources_in_a_small_window() {
    let mut s = pc();
    s.devices.push(Device::new(card("8086", "4680", "igfx", "Intel(R) UHD Graphics 770")));
    (s.wu, s.catalog_error) = (Some(Wu::Blocked(vec![Blocker::Service])), Some("timeout".into()));
    let mut h = screen(page(Tab::Updates, s), Lang::Pt);
    h.set_size(egui::vec2(820.0, 1000.0));
    wait(&mut h, "Catálogo da Microsoft");
    let l = ["NVIDIA", "Windows Update", "Intel", "Catálogo da Microsoft", "O Windows Update não funciona?"].map(|x| h.get_by_label(x).rect());
    assert!(l.iter().all(|r| r.right() <= 820.0) && l[3].top() > l[0].bottom(), "{l:?}");
    assert!((0..5).all(|a| (0..a).all(|b| !l[a].intersects(l[b]))), "{l:?}");
}

/// Only NVIDIA had answered when the search was stopped: the rest is neither "nothing new" nor "no answer".
#[test]
fn a_search_that_was_stopped() {
    for lang in [Lang::Pt, Lang::En] {
        let w = |pt: &'static str, en: &'static str| if lang == Lang::Pt { pt } else { en };
        let whole = pc();
        let mut s = Search::default();
        s.take(News::Devices(whole.devices.clone(), search::Pc::default(), false));
        s.take(News::Maker(Vendor::Nvidia, whole.packages.clone(), vec![]));
        s.end();
        let mut h = screen(page(Tab::Updates, s), lang);
        wait(&mut h, w("Busca interrompida", "Search stopped"));
        all(&h, &[w("nada novo", "nothing new"), w("não terminou", "not finished"), w("A busca parou antes de achar", "The search stopped before it found")]);
        assert!(!has(&h, w("Nenhuma fonte tem", "No source has")) && !has(&h, w("não respondeu", "no answer")));
        h.state_mut().s.devices.retain(|d| !d.needs());
        h.run_steps(3);
        all(&h, &[w("Ainda faltava ouvir parte das fontes", "Some of the sources had not answered yet"), w("Procurar de novo", "Look again")]);
        assert!(!has(&h, w("Nenhum driver mais novo", "No newer driver")));
        h.state_mut().tab = Tab::Pc;
        h.run_steps(3);
        all(&h, &[w("Em dia", "Up to date")]);
        assert!(!has(&h, w("Nada mais novo", "Nothing newer")));
    }
}
#[test]
fn a_change_does_not_wait_for_the_search() {
    let mut p = page(Tab::Pc, Search::default());
    p.pause();
    assert!(!p.resume && !p.s.incomplete(), "there was no search");
    p.look.start(&egui::Context::default(), |out| while !out.stopped() {
        std::thread::sleep(Duration::from_millis(5));
    });
    p.pause();
    assert!(p.resume && p.s.incomplete() && !p.look.running(), "and it starts again afterwards");
}

#[test]
fn an_installation_on_screen() {
    let mut p = page(Tab::Updates, pc());
    p.items = p.s.items.clone();
    p.installing = true;
    let id = p.items[0].id.clone();
    let live = p.live.clone();
    let put = |k: &str, s: Status, d: &str| live.lock().unwrap().items.insert(k.into(), (s, d.into()));
    put(&id, Status::Downloading(3 << 20, Some(13 << 20)), "");
    let mut h = screen(p, Lang::Pt);
    wait(&mut h, "Instalando 1 driver");
    all(&h, &["3,0 MB de 13,0 MB · 23%", "Cancelar"]);
    put(BEGUN, Status::Installing, "");
    put("restore", Status::Done, "12");
    put(&id, Status::Downloading(0, None), "");
    h.run_steps(3);
    assert!(has(&h, "baixando"), "Windows Update does not say how much");
    assert!(!has(&h, "Cancelar"), "stopping halfway would be worse");
    put(&id, Status::Failed, "80004002 x");
    h.state_mut().installing = false;
    h.state_mut().outcome = Some(Ok(Outcome { failed: 1, restore: Some(12), ..Default::default() }));
    h.run_steps(3);
    all(&h, &["Nada foi instalado", "80004002", "Voltar para a lista", "Descobrir o motivo"]);
    assert!(!has(&h, "Desfazer"), "nothing changed, so there is nothing to undo");
    // the restore point failed first: nothing is left in a queue
    put(&id, Status::Queued, "");
    h.state_mut().outcome = Some(Err(format!("{NO_POINT}x")));
    h.run_steps(3);
    assert!(has(&h, "não instalado") && !has(&h, "na fila"));
    // cancelled halfway: that is what was asked for, not a failure
    put(&id, Status::Failed, CANCELLED);
    h.state_mut().outcome = Some(Err(CANCELLED.into()));
    h.run_steps(3);
    assert!(has(&h, "não instalado") && !has(&h, "Descobrir o motivo"));
    h.get_by_label("Voltar para a lista").click();
    h.run_steps(4);
    assert!(has(&h, "nada novo"));
}

#[test]
fn camera_and_backup_on_screen() {
    for lang in [Lang::Pt, Lang::En] {
        let w = |pt: &'static str, en: &'static str| if lang == Lang::Pt { pt } else { en };
        let mut h = screen(page(Tab::Camera, pc()), lang);
        wait(&mut h, w("2 coisas impedem", "2 things stop"));
        all(&h, &[w("código 10", "code 10"), w("Reparar", "Repair"), w("Desfazer o reparo", "Undo the repair"), w("Sem bloqueio", "Nothing in the way")]);
        h.state_mut().said = Some((Tab::Camera, Ok(Did::Camera(vec![camera::Issue::SnippingTool, camera::Issue::Service("FrameServer".into()), camera::Issue::Service("camsvc".into())]))));
        h.run_steps(3);
        assert!(has(&h, w("Resolvido: Serviços do Windows · Captura de tela", "Solved: Windows services · Screen capture")));
        let change = Entry { at: 0, device: "Wi-Fi 7265".into(), from: "1.0".into(), to: "2.0".into(), result: Status::Done, detail: String::new() };
        let mut h = screen(Page { saved: saved::Saved::with(vec![("610.00".into(), 1 << 30)], vec![change]), ..page(Tab::Saved, pc()) }, lang);
        wait(&mut h, w("Salvar os drivers deste PC", "Save the drivers of this PC"));
        all(&h, &["NVIDIA 610.00", w("Voltar para esta", "Go back to this one"), "1.0 → 2.0"]);
    }
}

#[test]
fn who_made_it() {
    let mut s = pc();
    s.devices.push(Device { maker: "Controlador SATA".into(), provider: "Microsoft".into(), ..dev("HDC", r"PCI\SATA", "Controlador SATA", 0) });
    let mut h = screen(Page { area: Some(Kind::Storage), ..page(Tab::Pc, s) }, Lang::Pt);
    wait(&mut h, "Controlador SATA");
    assert!(has(&h, "Microsoft · 1.0.0.0"), "Windows wrote the name of the device as its maker");
}

/// A fault in the thread must not leave the page busy for ever.
#[test]
fn a_thread_that_dies_is_said() {
    let mut h = screen(page(Tab::Updates, pc()), Lang::Pt);
    let ctx = h.ctx.clone();
    h.state_mut().installing = true;
    h.state_mut().work.start(&ctx, || panic!("on purpose"));
    wait(&mut h, "A instalação parou no meio");
    assert!(!h.state().busy() && !h.state().installing);
    // a copy is not an installation
    let mut h = screen(page(Tab::Saved, pc()), Lang::Pt);
    let ctx = h.ctx.clone();
    h.state_mut().work.start(&ctx, || panic!("on purpose"));
    wait(&mut h, "Não deu certo, e o Windows não disse o motivo.");
    assert!(h.state().outcome.is_none());
}

#[test]
fn how_an_installation_ended() {
    let t = I18n::new(Lang::Pt);
    let v = |o: Outcome| updates::verdict(&t, &Ok(o));
    let good = v(Outcome { installed: 2, reboot: true, restore: Some(3), ..Default::default() });
    assert_eq!((good.title.as_str(), good.color, good.lines.concat().as_str()), ("2 drivers instalados", P.ok, "Reinicie o PC para terminar."));
    let some = v(Outcome { installed: 1, failed: 1, kept: 1, ..Default::default() });
    assert_eq!((some.title.as_str(), some.color), ("1 de 3 drivers instalados", P.warn));
    assert_eq!((v(Outcome { failed: 1, ..Default::default() }).title.as_str(), v(Outcome { kept: 1, ..Default::default() }).title.as_str()), ("Nada foi instalado", "O Windows manteve o driver atual"));
    assert_eq!((v(Outcome { gone: 1, ..Default::default() }).title.as_str(), v(Outcome { opened: 1, installed: 1, ..Default::default() }).color), ("O Windows Update não oferece mais este item", P.warn));
    let e = |s: &str| updates::verdict(&t, &Err(s.into()));
    assert_eq!((e(CANCELLED).title.as_str(), e(&format!("{NO_ROOM}{}", 2u64 << 30)).lines.concat()), ("Cancelado", "Falta espaço no disco. É preciso ter 2,0 GB livres.".into()));
    assert!(e(&format!("{NO_POINT}Acesso negado.")).lines.concat().starts_with("O ponto de restauração não pôde ser criado: Acesso negado. Para instalar sem ele"));
    let left = v(Outcome { installed: 1, devices: vec![dev("", "A", "SM", 28), dev("Net", "B", "Wi-Fi", 0)], ..Default::default() });
    assert_eq!((left.color, left.lines.concat().as_str()), (P.ok, "Ainda há 1 dispositivo sem driver."));
}

#[test]
fn how_a_change_is_remembered() {
    let t = I18n::new(Lang::Pt);
    let e = |at, result| saved::how_it_went(&t, &Entry { at, device: "Wi-Fi".into(), from: "1.0".into(), to: "2.0".into(), result, detail: "80070005".into() }, 1000);
    assert_eq!((e(1500, Status::Reboot), e(500, Status::Reboot)), (("instalado, falta reiniciar".into(), "Clock", P.warn), ("instalado".into(), "CheckCircle2", P.ok)), "the PC restarted since then");
    assert_eq!((e(500, Status::Opened).2, e(500, Status::Failed).1), (P.muted, "AlertTriangle"));
    assert!(e(500, Status::Failed).0.ends_with("(80070005)"));
}

#[test]
fn words() {
    let (pt, en) = (I18n::new(Lang::Pt), I18n::new(Lang::En));
    assert_eq!((date(&pt, "2026-12-01"), date(&en, "2026-02-28"), date(&pt, "")), ("1 dez 2026".into(), "28 Feb 2026".into(), String::new()));
    assert!(when(&pt, chrono::Utc::now().timestamp_millis()).starts_with("hoje às"));
    assert_eq!((versions("1", "2"), versions("", "2"), versions("2", "2"), versions("1", "")), ("1 → 2".into(), "2".into(), "2".into(), "1".into()));
    assert!(why(&pt, "x 80072EE2 y").ends_with(". (80072EE2)") && why(&pt, "x") == "x");
    let i = |firmware, version: &str| brings(&Item { title: "Dell Inc. - Firmware - 1.2".into(), installed: "10.0".into(), version: version.into(), firmware, ..Default::default() });
    assert_eq!((i(false, "1.2"), i(true, "1.2"), i(false, "")), ("10.0 → 1.2".into(), "Dell Inc. - Firmware - 1.2".into(), "Dell Inc. - Firmware - 1.2".into()));
    // an old card is not an error of the network
    let mut s = pc();
    (s.packages, s.errors) = (vec![], vec![(Vendor::Nvidia, format!("NVIDIA GeForce RTX 5060: {NO_NEWER}"))]);
    let mut h = screen(page(Tab::Pc, s), Lang::Pt);
    wait(&mut h, "não faz mais drivers novos");
}

#[test]
fn the_first_logon() {
    // the card and the network, without a firmware or what a person has to finish
    let l = first_items(&pc());
    assert!(l.is_empty(), "nothing is missing that anybody has: {l:?}");
    let mut s = pc();
    let amd = Device::new(card("1002", "73BF", "BasicDisplay", "Radeon"));
    let up = updates(&serde_json::json!([{ "id": "22222222-2222-2222-2222-222222222222", "title": "AMD - Display - 32.0.1.2", "hardwareId": r"PCI\VEN_1002&DEV_73BF" }]));
    let mut d = s.devices.clone();
    d.push(amd);
    s.changed(d, false, []);
    s.take(News::Updates(s.updates.iter().cloned().chain(up).collect(), Wu::Ok));
    assert_eq!(first_items(&s).iter().map(|i| i.title.as_str()).collect::<Vec<_>>(), ["AMD - Display - 32.0.1.2"]);
    // without internet it waits, says so, and does not install
    for lang in [Lang::Pt, Lang::En] {
        let mut s = pc();
        (s.wu, s.items, s.updates, s.packages, s.catalog_error) = (Some(Wu::Offline), vec![], vec![], vec![], Some("x".into()));
        s.errors = vec![(Vendor::Nvidia, "x".into())];
        let mut h = screen(Page { setup: Some(Instant::now() + Duration::from_secs(600)), ..page(Tab::Updates, s) }, lang);
        wait(&mut h, if lang == Lang::Pt { "assim que houver conexão" } else { "as soon as there is a connection" });
        assert_eq!(h.query_all_by_label_contains("USB").count(), 1, "said once, by the list: the network here has its driver");
        assert!(h.state().setup.is_some() && !h.state().busy());
        h.get_by_label(if lang == Lang::Pt { "Prefiro escolher eu mesmo" } else { "I would rather choose myself" }).click();
        h.run_steps(2);
        assert!(h.state().setup.is_none());
    }
}
