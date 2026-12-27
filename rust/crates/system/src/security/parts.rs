//! What opens from the first view: the four layers in detail and the tools.
use super::*;
use crate::links::{self, Flag};
use crate::procscan::{Found, Sign};
use dh_core::{nav, theme};
use eframe::egui::{RichText, TextEdit};
use std::net::IpAddr;
use std::path::{Path, PathBuf};

/// Name and line of a Windows protection. The long explanation is `secx.hd.<id>.desc`.
pub(super) fn hard_words(t: &I18n, id: &str) -> (&'static str, &'static str) {
    match id {
        "asr" => (t.tx("Barrar truques de invasão", "Block intrusion tricks"), t.tx("14 regras do Defender contra roubo de senhas, macros e scripts escondidos", "14 Defender rules against password theft, macros and hidden scripts")),
        "pua" => (t.tx("Barrar programas indesejados", "Block unwanted programs"), t.tx("O Defender recusa propaganda, mineradores e instaladores com brindes", "Defender refuses adware, miners and installers with extras")),
        "cfa" => (t.tx("Fechar as pastas pessoais", "Lock the personal folders"), t.tx("Só programas confiáveis mudam Documentos e Imagens. Pode barrar jogos que salvam ali", "Only trusted programs change Documents and Pictures. It may block games that save there")),
        "smartscreen" => (t.tx("Avisar sobre downloads perigosos", "Warn about dangerous downloads"), t.tx("O SmartScreen do Windows e do Edge avisa sempre, e outro programa não o desliga", "The SmartScreen of Windows and Edge always warns, and no other program turns it off")),
        "smb1" => (t.tx("Desligar o SMB antigo", "Turn the old SMB off"), t.tx("O compartilhamento de arquivos que o WannaCry usou para se espalhar. Pede reiniciar", "The file sharing that WannaCry used to spread. Needs a restart")),
        "llmnrNetbios" => (t.tx("Desligar LLMNR e NetBIOS", "Turn LLMNR and NetBIOS off"), t.tx("Fecha um jeito de roubar senhas dentro da rede local", "Closes a way of stealing passwords inside the local network")),
        "psLogging" => (t.tx("Registrar scripts do PowerShell", "Record PowerShell scripts"), t.tx("Guarda o código executado para investigar depois. Não barra nada", "Keeps the code that ran, to investigate later. It blocks nothing")),
        _ => (t.tx("Desligar a Área de Trabalho Remota", "Turn Remote Desktop off"), t.tx("Ninguém acessa este PC por RDP, nem você", "Nobody reaches this PC through RDP, not even you")),
    }
}
fn hard_icon(id: &str) -> &'static str {
    match id {
        "asr" => "Ban",
        "pua" => "Package",
        "cfa" => "Folder",
        "smartscreen" => "Download",
        "smb1" => "Server",
        "llmnrNetbios" => "Network",
        "psLogging" => "Terminal",
        _ => "Monitor",
    }
}

fn unit(t: &I18n, kind: &str) -> &'static str {
    match kind {
        "hosts" => t.tx("sites", "sites"),
        "ip" => t.tx("endereços", "addresses"),
        _ => t.tx("arquivos", "files"),
    }
}

/// What the check of a link found, in one word, and what to do about it.
fn judged(t: &I18n, v: &Verdict, lists: bool) -> (&'static str, &'static str, Color32, &'static str) {
    match v.score {
        70.. => ("ShieldAlert", t.tx("Não abra", "Do not open it"), P.bad, t.tx("Tem sinais fortes de golpe ou vírus. Não digite senha nem baixe nada dali.", "It has strong signs of a scam or a virus. Do not type a password or download anything there.")),
        35.. => ("AlertTriangle", t.tx("Desconfie", "Be careful"), P.warn, t.tx("Tem sinais que golpes costumam ter. Confira o endereço com quem mandou.", "It has signs that scams usually have. Check the address with who sent it.")),
        _ if !lists => ("HelpCircle", t.tx("Não dá para dizer", "Cannot tell"), P.soft, t.tx("O nome não tem truques comuns, mas nenhuma lista de golpes foi baixada para comparar.", "The name has no common tricks, but no list of scams was downloaded to compare with.")),
        _ => ("CheckCircle2", t.tx("Nada contra ele", "Nothing against it"), P.ok, t.tx("Fora das listas de golpes e sem truques no nome. Isso não garante que o site seja seguro.", "Not on the lists of scams and no tricks in its name. This does not guarantee the site is safe.")),
    }
}
fn reason(t: &I18n, f: &Flag) -> (&'static str, String) {
    match f {
        Flag::Ip => ("Hash", t.tx("Usa um número IP no lugar de um nome", "Uses an IP number instead of a name").into()),
        Flag::Punycode => ("Languages", t.tx("Usa letras de outros alfabetos, que imitam as comuns", "Uses letters of other alphabets that imitate the usual ones").into()),
        Flag::Tld(x) => ("Globe", format!("{} .{x}", t.tx("Terminação muito usada em golpes:", "Ending often used in scams:"))),
        Flag::Brand(x) => ("Mask", format!("{} {x}", t.tx("O nome imita", "The name imitates"))),
        Flag::Lure(x) => ("Magnet", format!("{} \"{x}\"", t.tx("Tem uma isca comum:", "Has a common lure:"))),
        Flag::Http => ("Unlock", t.tx("Não usa HTTPS: o que você digitar pode ser lido no caminho", "Does not use HTTPS: what you type can be read on the way").into()),
        Flag::User => ("User", t.tx("Tem um @: o site de verdade é o que vem depois dele", "Has an @: the real site is what comes after it").into()),
        Flag::Listed(x) if x == "JSON" => ("List", t.tx("Está nas suas regras", "It is in your rules").into()),
        Flag::Listed(x) => ("List", format!("{} {x}", t.tx("Está na lista de golpes conhecidos:", "It is on a list of known scams:"))),
    }
}

fn sign(t: &I18n, s: Sign) -> &'static str {
    match s {
        Sign::NotSigned => t.tx("Sem assinatura digital", "No digital signature"),
        Sign::BadSignature => t.tx("Assinatura inválida: o arquivo mudou", "Invalid signature: the file changed"),
        Sign::Temp => t.tx("Roda de uma pasta temporária", "Runs from a temporary folder"),
        Sign::Downloads => t.tx("Roda da pasta Downloads", "Runs from the Downloads folder"),
        Sign::Packed => t.tx("Conteúdo comprimido ou cifrado", "Compressed or encrypted contents"),
        Sign::Impostor => t.tx("Usa o nome de um programa do Windows", "Uses the name of a Windows program"),
    }
}

/// `ESTABLISHED` in words.
fn state_word(t: &I18n, s: &str) -> &'static str {
    match s {
        "ESTABLISHED" => t.tx("conectado", "connected"),
        "LISTENING" => t.tx("esperando", "waiting"),
        "SYN_SENT" | "SYN_RCVD" => t.tx("conectando", "connecting"),
        _ => t.tx("encerrando", "closing"),
    }
}
fn address(a: &(IpAddr, u16)) -> String {
    if a.0.is_ipv6() { format!("[{}]:{}", a.0, a.1) } else { format!("{}:{}", a.0, a.1) }
}

/// The connections that the filter lets through, by program: those on a list first, then those on odd ports.
fn by_program<'a>(l: &'a [Conn], filter: &str, listening: bool) -> Vec<(&'a str, Vec<&'a Conn>)> {
    let q = filter.trim().to_lowercase();
    let mut out: Vec<(&str, Vec<&Conn>)> = vec![];
    for c in l.iter().filter(|c| (c.c.state == "LISTENING") == listening) {
        if !q.is_empty() && !format!("{} {} {} {}", c.program, c.c.pid, address(&c.c.local), address(&c.c.remote)).to_lowercase().contains(&q) {
            continue;
        }
        match out.iter_mut().find(|o| o.0 == c.program) {
            Some(o) => o.1.push(c),
            None => out.push((&c.program, vec![c])),
        }
    }
    out.sort_by_key(|(name, c)| (name.is_empty(), c.iter().all(|c| c.listed.is_empty()), !c.iter().any(|c| net::odd_port(&c.c)), name.to_lowercase()));
    out
}

/// What each list has, for who does not know its name.
fn what<'a>(t: &'a I18n, id: &str) -> Option<&'a str> {
    Some(match id {
        "stevenblack-unified" => t.tx("Anúncios e vírus", "Ads and viruses"),
        "stevenblack-fakenews" => t.tx("Anúncios, vírus e notícias falsas", "Ads, viruses and fake news"),
        "stevenblack-gambling" => t.tx("Anúncios, vírus e apostas", "Ads, viruses and gambling"),
        "stevenblack-porn" => t.tx("Anúncios, vírus e conteúdo adulto", "Ads, viruses and adult content"),
        "hagezi-pro-mini" => t.tx("Anúncios, rastreadores e golpes", "Ads, trackers and scams"),
        "hagezi-tif-mini" | "urlhaus-filter" => t.tx("Sites que espalham vírus", "Sites that spread viruses"),
        "phishing-filter" => t.tx("Sites falsos que roubam senhas", "Fake sites that steal passwords"),
        "spamhaus-drop" => t.tx("Redes tomadas por criminosos", "Networks taken over by criminals"),
        "feodo-recommended" => t.tx("Servidores que comandam vírus", "Servers that command viruses"),
        "ipsum-level3" => t.tx("Endereços que estão em três listas ou mais", "Addresses that are in three lists or more"),
        "malicious-hash-sha256" | "signature-base-hashes" => t.tx("Arquivos de vírus conhecidos", "Files of known viruses"),
        _ => return None,
    })
}

impl Page {
    fn refresh(&mut self, ui: &mut Ui, t: &I18n) {
        if ui::again(ui, t, self.seen.reading()) {
            self.seen.again();
        }
    }

    /// The head of a layer: the way back, how it is, its switch and what else can be done.
    fn top(&mut self, ui: &mut Ui, t: &I18n, which: Layer, sub: &str, more: impl FnOnce(&mut Self, &mut Ui)) -> bool {
        let back = look::inner(ui, t, which.icon(), which.name(t), sub, |ui| self.refresh(ui, t));
        look::said(ui, t, &mut self.msg);
        let n = Layer::ALL.iter().position(|l| *l == which).unwrap_or(0);
        let st = self.layers(t)[n].clone();
        let busy = self.busy();
        let line = if busy { self.work.last() } else { st.line.clone() };
        let toggle = self.seen.get().and_then(|s| hub::switch_of(s, which, st.how));
        look::state(ui, st.color(), look::sign(which.icon(), which.tint()), &st.word, &line, |ui| {
            if busy {
                ui::spinner(ui);
                return;
            }
            if let Some((mut on, can)) = toggle {
                let r = ui.add_enabled_ui(can, |ui| ui::switch(ui, &mut on, which.name(t))).inner;
                if r.changed() {
                    self.switch(ui.ctx(), t, which, on);
                }
                ui.add_space(6.0);
            }
            more(self, ui);
        });
        ui.add_space(6.0);
        back
    }

    /// The public lists of one kind: which ones are used, how much each one has and since when.
    fn lists(&mut self, ui: &mut Ui, t: &I18n, kind: &'static str) {
        let Some(st) = self.seen.get().map(|s| s.lists.clone()) else {
            if ui::waiting(ui, t, self.seen.lost().then(|| why(t, "")).as_deref(), 3, 50.0) {
                self.seen.again();
            }
            return;
        };
        let (free, tint) = (!self.busy(), ui::here(ui.ctx()).tint);
        let (mut choice, mut get) = (None, None);
        look::group(ui, |ui| {
            for s in SOURCES.iter().filter(|s| s.kind == kind) {
                let (f, was) = (st.feeds.get(&s.id).cloned().unwrap_or_default(), st.on(s));
                let mut about = match f.updated {
                    None => t.tx("Ainda não baixada", "Not downloaded yet").into(),
                    Some(d) => format!("{} {}, {} {}", look::many(t, f.count), unit(t, kind), t.tx("baixada", "downloaded"), look::ago(t, d)),
                };
                if let Some(what) = what(t, &s.id) {
                    about = format!("{what}. {about}");
                }
                if !f.error.is_empty() {
                    about = format!("{} {}. {about}", t.tx("O último download falhou:", "The last download failed:"), f.error.trim_end_matches('.'));
                }
                let note = match s.note.as_str() {
                    "large" => t.tx(". Lista grande", ". Large list"),
                    "includesUnified" => t.tx(". Já inclui a primeira", ". Already has the first one"),
                    _ => "",
                };
                ui.push_id(&s.id, |ui| look::line(ui, "List", if was { tint } else { P.faint }, &s.name, &(about + note), |ui| {
                    let mut on = was;
                    ui.add_enabled_ui(free, |ui| if ui::switch(ui, &mut on, &s.name).changed() { choice = Some((s, on)) });
                    ui.add_space(4.0);
                    if ui::icon_button(ui, "ExternalLink", &format!("{} ({} {})", t.tx("Página da lista", "Page of the list"), t.t("secx.bl.license"), s.license)).clicked() {
                        sys::open_url(&s.homepage);
                    }
                    ui.add_enabled_ui(free, |ui| if ui::icon_button(ui, "Download", t.tx("Baixar agora", "Download now")).clicked() { get = Some(s) });
                }));
            }
        });
        let loading = t.tx("Baixando", "Downloading");
        if let Some((s, on)) = choice {
            if let Some(seen) = self.seen.get_mut() {
                seen.lists.feeds.entry(s.id.clone()).or_default().enabled = Some(on);
            }
            self.changed = Some(kind);
            let empty = on && st.feeds.get(&s.id).is_none_or(|f| f.count == 0);
            self.go(ui.ctx(), move |l| {
                feeds::edit(|st| st.feeds.entry(s.id.clone()).or_default().enabled = Some(on))?;
                if empty {
                    l.line(format!("{loading} {}", s.name));
                    feeds::update(s)?;
                }
                Ok(Done::said(""))
            });
        }
        if let Some(s) = get {
            let done = t.tx("{l}: {n} itens.", "{l}: {n} items.").replace("{l}", &s.name);
            let t = t.clone();
            self.go(ui.ctx(), move |l| {
                l.line(format!("{loading} {}", s.name));
                feeds::update(s).map(|n| Done::said(done.replace("{n}", &look::many(&t, n))))
            });
        }
    }

    fn update_lists(&mut self, ctx: &egui::Context, t: &I18n, kind: &'static str) {
        let t = t.clone();
        self.go(ctx, move |l| {
            l.line(t.tx("Baixando as listas ligadas", "Downloading the lists that are on"));
            let (ok, bad) = feeds::update_enabled(Some(kind));
            Ok(Done { good: bad == 0, text: t.t("secx.bl.updated").replace("{ok}", &ok.to_string()).replace("{total}", &(ok + bad).to_string()), look: None })
        });
    }

    // ---------- the layers

    pub(super) fn sites(&mut self, ui: &mut Ui, t: &I18n) -> bool {
        let back = self.top(ui, t, Layer::Sites, t.tx("O PC pergunta o endereço de cada site a um DNS que recusa os perigosos", "The PC asks a DNS that refuses the dangerous sites for the address of each one"), |s, ui| {
            if s.seen.get().is_some_and(|s| s.dns_kept) && ui::act(ui, "Undo2", t.tx("Voltar ao DNS de antes", "Back to the DNS from before"), true).clicked() {
                let (say, ok) = (t.tx("Voltando ao DNS de antes", "Going back to the DNS from before"), t.t("secx.dns.restored").to_string());
                s.go(ui.ctx(), move |l| {
                    l.line(say);
                    dns_use(None).map(|()| Done::said(ok))
                });
            }
        });
        let cards = self.seen.get().and_then(|s| s.cards.as_ref().ok()).cloned().unwrap_or_default();
        ui.horizontal(|ui| {
            ui::section(ui, t.tx("Escolha o filtro", "Choose the filter"));
            ui::tip(ui, t.t("secx.dns.desc"));
        });
        let ready = !cards.is_empty() && !self.busy();
        let mut to = None;
        let least = if ui.available_width() < 900.0 { 300.0 } else { 220.0 }; // four in a line or two and two
        ui::grid(ui, least, DNS.len(), |ui, n| {
            let (name, a, _, what) = DNS[n];
            let on = !cards.is_empty() && cards.iter().all(|c| c.uses(a));
            let (icon, tint) = [("Shield", P.teal), ("Cloud", P.peach), ("Users", P.violet), ("EyeOff", P.lime)][n];
            let mark = if on { Some((t.tx("Em uso", "In use"), P.ok)) } else { None };
            if look::way(ui, on, icon, tint, name, a[0], t.t(what), mark, ready).clicked() && !on {
                to = Some((name, a));
            }
        });
        if let Some((name, a)) = to {
            let (say, ok) = (format!("{} {name}", t.tx("Trocando o DNS para", "Changing the DNS to")), t.t("secx.dns.applied").replace("{n}", name));
            self.go(ui.ctx(), move |l| {
                l.line(say);
                dns_use(Some(a)).map(|()| Done::said(ok))
            });
        }
        let now: Vec<String> = cards.iter().map(|c| {
            let typed6 = c.fixed6.as_ref().is_some_and(|f| !f.is_empty());
            let servers: Vec<&str> = c.servers.iter().chain(c.servers6.iter().filter(|_| typed6)).map(String::as_str).collect();
            format!("{}: {}{}", c.name, if servers.is_empty() { "--".into() } else { servers.join(", ") }, if c.fixed.is_empty() { format!(" ({})", t.t("secx.dns.auto")) } else { String::new() })
        }).collect();
        if !now.is_empty() {
            ui::help(ui, &format!("{} {}", t.t("secx.dns.current"), now.join("; ")));
        }
        ui::help(ui, t.tx("Um navegador com \"DNS seguro\" próprio ligado não passa por este filtro.", "A browser with its own \"secure DNS\" turned on does not go through this filter."));
        ui.add_space(12.0);

        let (on, count) = self.seen.get().map_or((None, 0), |s| {
            let n = SOURCES.iter().filter(|x| x.kind == "hosts" && s.lists.on(x)).filter_map(|x| s.lists.feeds.get(&x.id)).map(|f| f.count).sum();
            (s.hosts.as_ref().ok().and_then(|h| h.community), n)
        });
        ui.horizontal(|ui| {
            ui::section(ui, t.tx("Lista dentro deste PC", "List inside this PC"));
            if let Some(n) = on {
                ui::badge(ui, &format!("{} {}", look::many(t, n), t.tx("sites barrados", "sites barred")), P.ok);
            }
            ui::tip(ui, &format!("{}\n\n{}\n\n{}", t.t("secx.bl.hostsDesc"), t.t("secx.bl.bigWarn"), t.t("secx.bl.footer")));
        });
        ui::help(ui, t.tx("Vai no arquivo hosts do Windows, até 10 mil sites. Serve para quando não dá para trocar o DNS.", "Goes into the hosts file of Windows, up to 10 thousand sites. It is for when the DNS cannot be changed."));
        self.lists(ui, t, "hosts");
        ui.add_space(2.0);
        let free = !self.busy();
        ui.horizontal_wrapped(|ui| {
            let again = on.is_some() && self.changed == Some("hosts");
            let name = if again { t.tx("Aplicar as listas novas", "Apply the new lists") } else if on.is_some() { t.t("secx.bl.reapply") } else { t.tx("Barrar os sites das listas", "Bar the sites of the lists") };
            if ui::act(ui, "Ban", name, free && count > 0).on_disabled_hover_text(t.tx("Baixe uma lista ligada primeiro", "Download a list that is on first")).clicked() {
                let mut text = t.tx("Os sites das listas ligadas entram num bloco próprio do arquivo hosts. O arquivo de agora é copiado antes.", "The sites of the lists that are on go into a block of their own in the hosts file. The file of now is copied first.").to_string();
                if count > hosts::WARN {
                    text = format!("{text}\n\n{}", t.t("secx.bl.bigWarn"));
                }
                let (say, ok) = (t.tx("Escrevendo o arquivo hosts", "Writing the hosts file"), t.tx("{n} sites das listas não abrem mais neste PC.", "{n} sites of the lists no longer open on this PC."));
                let tr = t.clone();
                self.ask = Some(Ask { title: t.tx("Barrar os sites das listas?", "Bar the sites of the lists?").into(), text, button: t.tx("Barrar", "Bar").into(), run: Box::new(move |l| {
                    l.line(say);
                    feeds::apply_hosts().map(|n| Done::said(ok.replace("{n}", &look::many(&tr, n))))
                }) });
            }
            if ui::act(ui, "RefreshCw", t.t("secx.bl.updateEnabled"), free).clicked() {
                self.update_lists(ui.ctx(), t, "hosts");
            }
            if on.is_some() && ui::act(ui, "Undo2", t.tx("Tirar do arquivo hosts", "Take out of the hosts file"), free).clicked() {
                let ok = t.t("secx.restored").to_string();
                self.go(ui.ctx(), move |_| feeds::remove_hosts().map(|()| Done::said(ok)));
            }
        });
        back
    }

    pub(super) fn attacks(&mut self, ui: &mut Ui, t: &I18n) -> bool {
        let fire = self.seen.get().and_then(|s| s.fire.as_ref().ok()).copied();
        let on = fire.is_some_and(|f| f.0.rules > 0);
        let again = |s: &mut Self, ctx: &egui::Context, fresh: bool| {
            let t = t.clone();
            s.doing = Some(Layer::Attacks);
            s.go(ctx, move |l| bar_attacks(&t, l, fresh).map(|n| Done::said(t.tx("O Firewall barra {n} endereços.", "The Firewall bars {n} addresses.").replace("{n}", &look::many(&t, n)))));
        };
        let back = self.top(ui, t, Layer::Attacks, t.tx("Regras próprias no Firewall do Windows, com listas públicas de redes criminosas", "Its own rules in Windows Firewall, from public lists of criminal networks"), |s, ui| {
            if on && ui::act(ui, "RefreshCw", t.tx("Atualizar os endereços", "Update the addresses"), true).clicked() {
                again(s, ui.ctx(), true);
            }
        });
        if on && fire.is_some_and(|f| f.1 == Some(false)) && look::warn(ui, t.tx("O Firewall do Windows está desligado", "Windows Firewall is off"), t.tx("Sem ele as regras não barram nada", "Without it the rules bar nothing"), Some(("ExternalLink", t.tx("Abrir o Firewall", "Open the Firewall"), true))) {
            sys::open_settings("windowsdefender://network");
        }
        if on && self.changed == Some("ip") && look::warn(ui, t.tx("As listas mudaram", "The lists changed"), t.tx("O Firewall ainda usa as de antes", "The Firewall still uses the ones from before"), Some(("Check", t.tx("Aplicar", "Apply"), !self.busy()))) {
            again(self, ui.ctx(), false);
        }
        ui.horizontal(|ui| {
            ui::section(ui, t.tx("Listas usadas", "Lists in use"));
            ui::tip(ui, &format!("{}\n\n{}", t.t("secx.bl.ipDesc"), t.t("secx.bl.footer")));
        });
        self.lists(ui, t, "ip");
        ui.add_space(4.0);
        ui::help(ui, t.tx("A rede local nunca é barrada, e as suas regras do Firewall não mudam.", "The local network is never barred, and your own Firewall rules do not change."));
        back
    }

    pub(super) fn files(&mut self, ui: &mut Ui, cx: &mut Cx) -> bool {
        let t = cx.t;
        let back = self.top(ui, t, Layer::Files, t.tx("Compara o que chega nas pastas vigiadas com listas de vírus conhecidos", "Compares what arrives in the watched folders with lists of known viruses"), |_, ui| {
            if ui::act(ui, "ShieldCheck", t.tx("Pastas e quarentena", "Folders and quarantine"), true).clicked() {
                nav::go_to(cx, "realtime", "");
            }
        });
        let Some((uses, known)) = self.seen.get().map(|s| (s.lists.hashes_on, s.known)) else {
            self.lists(ui, t, "hash");
            return back;
        };
        ui.horizontal(|ui| {
            ui::section(ui, t.tx("Listas de arquivos perigosos", "Lists of dangerous files"));
            if known > 0 {
                ui::badge(ui, &format!("{} {}", look::many(t, known), t.tx("arquivos conhecidos", "known files")), P.muted);
            }
            ui::tip(ui, &format!("{}\n\n{}", t.t("secx.bl.hashDesc"), t.t("secx.bl.footer")));
        });
        let mut on = uses;
        look::group(ui, |ui| look::line(ui, "FileSearch", ui::here(ui.ctx()).tint, t.tx("Comparar com estas listas", "Compare with these lists"), t.tx("Vale para o tempo real e para os arquivos que você mandar conferir", "Counts for real time and for the files you ask to check"), |ui| {
            ui.add_enabled_ui(!self.work.running(), |ui| ui::switch(ui, &mut on, t.tx("Comparar com estas listas", "Compare with these lists")));
        }));
        if on != uses {
            if let Some(s) = self.seen.get_mut() {
                s.lists.hashes_on = on;
            }
            let say = t.tx("Baixando as listas de arquivos perigosos", "Downloading the lists of dangerous files");
            self.go(ui.ctx(), move |l| {
                if on {
                    l.line(say);
                    feeds::use_hashes()?;
                } else {
                    feeds::edit(|s| s.hashes_on = false)?;
                }
                Ok(Done::said(""))
            });
        }
        ui.add_space(4.0);
        self.lists(ui, t, "hash");
        ui.add_space(4.0);
        ui::help(ui, t.tx("Só reconhece arquivos idênticos aos das listas. Um vírus novo passa: mantenha também um antivírus.", "It only recognises files identical to those of the lists. A new virus gets through: keep an antivirus too."));
        back
    }

    pub(super) fn windows(&mut self, ui: &mut Ui, cx: &mut Cx) -> bool {
        let t = cx.t;
        let steps: Vec<Step> = match self.hard.get() {
            Some(Ok(l)) => l.missing().iter().map(|i| Step::Hard(i.id)).collect(),
            _ => vec![],
        };
        let reading = self.hard.reading();
        let back = look::inner(ui, t, Layer::Windows.icon(), Layer::Windows.name(t), t.tx("Proteções do próprio Windows que vêm desligadas. Cada uma volta ao que era", "Protections of Windows itself that come turned off. Each one goes back to how it was"), |ui| {
            if ui::again(ui, t, reading) {
                self.hard.again();
            }
        });
        look::said(ui, t, &mut self.msg);
        let l = match self.hard.get() {
            Some(Ok(l)) => l.clone(),
            other => {
                let e = other.and_then(|r| r.as_ref().err()).map(|e| why(t, e)).or_else(|| self.hard.lost().then(|| why(t, "")));
                if ui::waiting(ui, t, e.as_deref(), 6, 50.0) {
                    self.hard.again();
                }
                return back;
            }
        };
        let busy = self.busy();
        let (all, st) = (l.essentials().count(), windows(t, self.hard.get()));
        let on = all - l.missing().len();
        let line = if busy { self.work.last() } else { st.line.clone() };
        let title = format!("{on} {} {all} {}", t.tx("de", "of"), t.tx("essenciais ligadas", "essential ones on"));
        look::state(ui, st.color(), |ui| drop(ui::ring(ui, 66.0, Some(on as f32 / all.max(1) as f32), st.color(), &title, &format!("{on}/{all}"))), &title, &line, |ui| {
            if busy {
                ui::spinner(ui);
            } else if !steps.is_empty() && ui::go(ui, "Lock", t.tx("Ligar as que faltam", "Turn on the missing ones"), true).clicked() {
                self.plan = Some(steps.into_iter().map(|s| (s, true)).collect());
            }
        });
        ui.add_space(6.0);
        if !l.defender {
            ui::help(ui, t.tx("O Microsoft Defender não é o antivírus ativo: as proteções dele não contam aqui.", "Microsoft Defender is not the active antivirus: its protections do not count here."));
        }
        let mut run: Option<(&'static hardening::Item, bool, bool)> = None;
        for risky in [false, true] {
            if risky {
                ui.add_space(8.0);
                ui::section(ui, t.tx("Fortes, mas podem atrapalhar", "Strong, but they may get in the way"));
            }
            look::group(ui, |ui| for i in hardening::ITEMS.iter().filter(|i| i.warn == risky) {
                let (name, about) = hard_words(t, i.id);
                let (now, kept, can) = (l.on(i.id), l.kept.iter().any(|k| k == i.id), l.defender || !i.defender);
                let lit = now == Some(true);
                ui.push_id(i.id, |ui| look::line(ui, hard_icon(i.id), if lit { Layer::Windows.tint() } else { P.faint }, name, about, |ui| {
                    if !can {
                        ui::badge(ui, t.tx("Precisa do Defender", "Needs Defender"), P.muted);
                    } else {
                        let mut want = lit;
                        // what DarkHub did not turn on is not DarkHub's to turn off
                        let free = !busy && (!lit || kept);
                        let r = ui.add_enabled_ui(free, |ui| ui::switch(ui, &mut want, name)).inner;
                        if r.changed() {
                            run = Some((i, want, true));
                        }
                        if lit && !kept {
                            r.on_disabled_hover_text(t.tx("Já estava assim antes do DarkHub", "It was like this before DarkHub"));
                        }
                    }
                    ui::tip(ui, &format!("{}\n\n{}", t.t(&format!("secx.hd.{}.name", i.id)), t.t(&format!("secx.hd.{}.desc", i.id))));
                    let test = i.id == "asr" && l.asr == "audit";
                    if can && !lit && kept && ui.add_enabled_ui(!busy, |ui| ui::icon_button(ui, "Undo2", t.tx("Voltar ao que era antes", "Back to how it was"))).inner.clicked() {
                        run = Some((i, false, true));
                    }
                    if test {
                        ui::badge(ui, t.tx("Só registrando, não barra", "Only recording, blocks nothing"), P.warn);
                    } else if can && i.id == "asr" && !lit {
                        if ui.add_enabled_ui(!busy, |ui| ui::small(ui, t.tx("Testar antes", "Try first"))).inner.on_hover_text(t.tx("Só registra o que seria barrado, sem barrar nada", "Only records what would be blocked, without blocking")).clicked() {
                            run = Some((i, true, false));
                        }
                        if l.asr == "partial" {
                            ui::badge(ui, t.tx("Parte ligada", "Partly on"), P.warn);
                        }
                    } else if can && now.is_none() {
                        ui::badge(ui, t.tx("Sem resposta", "No answer"), P.warn);
                    }
                }));
            });
        }
        if let Some((i, on, block)) = run {
            let name = hard_words(t, i.id).0;
            let done = format!("{name}: {}", if !on { t.t("secx.restored") } else if i.reboot { t.t("secx.hd.appliedReboot") } else if !block { t.tx("só registrando, sem barrar.", "only recording, without blocking.") } else { t.tx("pronto.", "done.") });
            let f = move |l: &Live| {
                l.line(name);
                let s = if on { hardening::apply(i.id, block) } else { hardening::restore(i.id) }?;
                Ok(Done { good: true, text: done, look: Some(Look::of(&s)) })
            };
            if on && i.warn {
                self.ask = Some(Ask { title: format!("{name}?"), text: t.t(&format!("secx.hd.{}.warn", i.id)).into(), button: t.tx("Ligar", "Turn on").into(), run: Box::new(f) });
            } else {
                self.go(ui.ctx(), f);
            }
        }
        back
    }

    // ---------- the tools

    pub(super) fn programs(&mut self, ui: &mut Ui, _cx: &mut Cx) -> bool {
        // `_cx`: the same shape as the other parts that open pages
        let t = _cx.t;
        let busy = self.scan.running();
        let mut start = false;
        let back = look::inner(ui, t, "Cpu", t.tx("Programas abertos", "Open programs"), t.tx("Assinatura, pasta e conteúdo de cada programa que está rodando", "Signature, folder and contents of each program that is running"), |ui| {
            if self.found.is_some() || busy {
                start = ui::again(ui, t, busy);
            }
        });
        look::said(ui, t, &mut self.msg);
        match &self.found {
            None if busy => {
                look::state(ui, P.sky, |ui| drop(ui.allocate_ui(egui::vec2(62.0, 62.0), |ui| ui.centered_and_justified(ui::spinner))), t.tx("Conferindo os programas abertos", "Checking the open programs"), t.tx("O Windows confere a assinatura de cada arquivo. Leva alguns segundos.", "Windows checks the signature of each file. It takes some seconds."), |_| {});
                ui.add_space(6.0);
                ui::waiting(ui, t, None, 5, 62.0);
            }
            None => ui::empty(ui, "Cpu", t.tx("O que está rodando neste PC?", "What is running on this PC?"), t.tx("Procura programas sem assinatura, em pastas temporárias ou com nome de parte do Windows. São sinais, não prova de vírus.", "Looks for programs without a signature, in temporary folders or named like a part of Windows. They are signs, not proof of a virus."), |ui| {
                start = ui::go(ui, "Search", t.tx("Conferir agora", "Check now"), true).clicked();
            }),
            Some(Err(e)) => start |= ui::waiting(ui, t, Some(&format!("{} {}", t.t("secx.proc.scanFailed"), why(t, e))), 0, 0.0),
            Some(Ok((l, files, hidden))) => {
                let mut s = format!("{} {}", t.num(*files as f64, 0), t.tx("programas conferidos", "programs checked"));
                if *hidden > 0 {
                    s += &format!("; {hidden} {}", t.tx("processos protegidos pelo Windows não puderam ser lidos", "processes protected by Windows could not be read"));
                }
                s += t.tx(". São sinais, não prova: isto não é um antivírus.", ". They are signs, not proof: this is not an antivirus.");
                let title = match l.len() {
                    0 => t.tx("Nenhum sinal estranho", "No odd signs").into(),
                    1 => t.tx("1 programa merece atenção", "1 program is worth a look").to_string(),
                    n => format!("{n} {}", t.tx("programas merecem atenção", "programs are worth a look")),
                };
                let (icon, c) = if l.is_empty() { ("CheckCircle2", P.ok) } else { ("Eye", P.warn) };
                look::state(ui, c, look::sign(icon, c), &title, &s, |_| {});
                ui.add_space(6.0);
                let mut end = None;
                for f in l {
                    if Self::found_one(ui, t, f, !self.work.running(), self.ending == Some(f.pid)) {
                        end = Some((f.pid, f.name.clone(), f.path.clone()));
                    }
                }
                if let Some((pid, name, path)) = end {
                    let (text, ok) = (format!("{path}\n\n{}", t.tx("O que não foi salvo nele se perde.", "Anything unsaved in it is lost.")), format!("{name} {}", t.tx("foi encerrado.", "was closed.")));
                    self.ask_pid = Some(pid);
                    self.ask = Some(Ask { title: t.t("secx.proc.killConfirm").replace("{name}", &name).replace("{pid}", &pid.to_string()), text, button: t.tx("Encerrar", "Close it").into(), run: Box::new(move |_| procscan::end(pid, &path).map(|()| Done::said(ok))) });
                }
            }
        }
        if start && !busy {
            self.scan.start(ui.ctx(), procscan::scan);
        }
        back
    }

    /// One program with signs. True: close it.
    fn found_one(ui: &mut Ui, t: &I18n, f: &Found, free: bool, ending: bool) -> bool {
        let c = if f.score >= 70 { P.bad } else { P.warn };
        let mut end = false;
        ui.push_id(f.pid, |ui| ui::card(ui, |ui| {
            ui.horizontal(|ui| {
                ui.set_height(44.0);
                ui::at_right(ui, |ui| {
                    if ending {
                        ui::spinner(ui);
                    } else {
                        end = ui::risk(ui, "XCircle", t.tx("Encerrar", "Close it"), free).clicked();
                    }
                    if ui::icon_button(ui, "FolderOpen", t.tx("Mostrar o arquivo", "Show the file")).clicked() {
                        sys::show_in_folder(Path::new(&f.path));
                    }
                });
                ui::glyph(ui, "AppWindow", c, 42.0);
                ui.add_space(4.0);
                ui::lines(ui, &format!("{} ({}, PID {})", f.name, t.bytes(f.mem as f64), f.pid), &f.path);
            });
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = egui::vec2(6.0, 4.0);
                ui.add_space(46.0);
                for s in &f.signs {
                    ui::badge(ui, sign(t, *s), c);
                }
            });
        }));
        end
    }

    /// The field and its button. True: a check started.
    pub(super) fn link_box(&mut self, ui: &mut Ui, t: &I18n) -> bool {
        let mut go = false;
        let ready = !self.link.trim().is_empty() && !self.link_job.running();
        ui::at_right(ui, |ui| go = ui::act(ui, "Search", t.t("secx.url.scan"), ready).clicked());
        let r = ui.add(TextEdit::singleline(&mut self.link).hint_text(t.tx("Cole aqui um link que você recebeu", "Paste a link you received here")).desired_width(ui.available_width() - 8.0).margin(egui::Margin::symmetric(12, 8)));
        r.ctx.accesskit_node_builder(r.id, |n| n.set_label(t.t("secx.url.input")));
        if r.changed() {
            self.verdict = None;
        }
        go |= ready && r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
        if go {
            let link = self.link.clone();
            self.verdict = None;
            self.link_job.start(ui.ctx(), move || links::check(&link, &feeds::rules(), feeds::lookup));
        }
        go
    }

    pub(super) fn links(&mut self, ui: &mut Ui, t: &I18n) -> bool {
        let back = look::inner(ui, t, "Link", t.tx("Conferir um link", "Check a link"), t.tx("Neste PC, sem abrir o site: nada é enviado", "On this PC, without opening the site: nothing is sent"), |_| {});
        look::said(ui, t, &mut self.msg);
        look::group(ui, |ui| ui.horizontal(|ui| {
            ui.set_height(48.0);
            ui.add_space(6.0);
            self.link_box(ui, t);
        }));
        ui.add_space(8.0);
        let lists = self.seen.get().map(|s| feeds::threats().filter(|x| s.lists.feeds.get(&x.id).is_some_and(|f| f.count > 0)).map(|x| s.lists.feeds[&x.id].count).sum::<usize>());
        match &self.verdict {
            None if self.link_job.running() => drop(ui::skeleton(ui, egui::vec2(ui.available_width(), 98.0))),
            None => ui::empty(ui, "Link", t.tx("Recebeu um link estranho?", "Got a strange link?"), t.tx("Copie o endereço, sem abrir, e cole acima. Ele é comparado com listas de golpes e com truques comuns no nome.", "Copy the address, without opening it, and paste it above. It is compared with lists of scams and with common tricks in the name."), |_| {}),
            Some(None) => look::state(ui, P.warn, look::sign("HelpCircle", P.warn), t.tx("Isto não é um endereço da web", "This is not a web address"), t.tx("Confira se copiou o link inteiro, como https://site.com", "Check that you copied the whole link, like https://site.com"), |_| {}),
            Some(Some(v)) => {
                let (icon, title, c, about) = judged(t, v, lists.is_some_and(|n| n > 0));
                look::state(ui, c, look::sign(icon, c), title, &format!("{}\n{about}", v.host), |_| {});
                if !v.flags.is_empty() {
                    ui.add_space(4.0);
                    look::group(ui, |ui| for f in &v.flags {
                        let (icon, text) = reason(t, f);
                        look::line(ui, icon, if v.score >= 35 { c } else { P.muted }, &text, "", |_| {});
                    });
                }
            }
        }
        ui.add_space(6.0);
        match lists {
            Some(0) => {
                if look::warn(ui, t.tx("Sem listas de golpes neste PC", "No lists of scams on this PC"), t.tx("Só os truques no nome são conferidos", "Only the tricks in the name are checked"), Some(("Download", t.tx("Baixar as listas", "Download the lists"), !self.busy()))) {
                    let (t, ctx) = (t.clone(), ui.ctx().clone());
                    self.go(&ctx, move |l| {
                        l.line(t.tx("Baixando as listas de golpes", "Downloading the lists of scams"));
                        let mut n = 0;
                        let mut bad = String::new();
                        for s in feeds::threats().filter(|s| s.note != "large") {
                            match feeds::update(s) {
                                Ok(x) => n += x,
                                Err(e) => bad = e,
                            }
                        }
                        if n == 0 { Err(bad) } else { Ok(Done::said(t.tx("{n} sites de golpe conhecidos. Confira o link de novo.", "{n} known scam sites. Check the link again.").replace("{n}", &look::many(&t, n)))) }
                    });
                }
            }
            Some(n) => drop(ui::help(ui, &t.tx("Comparado com {n} sites de golpe das listas baixadas.", "Compared with {n} scam sites of the downloaded lists.").replace("{n}", &look::many(t, n)))),
            None => {}
        }
        back
    }

    pub(super) fn network(&mut self, ui: &mut Ui, t: &I18n) -> bool {
        let ctx = ui.ctx().clone();
        if self.ips.is_none() && !self.ips_job.running() {
            self.ips_job.start(&ctx, IpLists::load);
        }
        if let Some(Ok(l)) = self.ips_job.poll() {
            self.ips = Some(Arc::new(l));
            self.conns.again();
        }
        let now = ui.input(|i| i.time);
        if now - self.conns_at > 3.0 {
            self.conns_at = now;
            self.conns.again();
        }
        let ips = self.ips.clone();
        self.conns.keep(&ctx, move |out| {
            out.send(net::connections().map(|l| {
                let names = net::programs();
                l.into_iter().map(|c| Conn {
                    program: names.get(&c.pid).filter(|_| c.pid != 0).cloned().unwrap_or_else(|| if c.pid == 0 { String::new() } else { format!("PID {}", c.pid) }),
                    listed: match (&ips, c.remote.0) {
                        (Some(l), IpAddr::V4(ip)) if c.state != "LISTENING" => l.find(ip).unwrap_or("").into(),
                        _ => String::new(),
                    },
                    c,
                }).collect()
            }));
        });
        ctx.request_repaint_after(std::time::Duration::from_secs(1));

        let back = look::inner(ui, t, "Network", t.tx("Conexões", "Connections"), t.tx("Quem fala com a internet agora, a cada 3 segundos", "What talks to the internet now, every 3 seconds"), |ui| {
            ui::search(ui, &mut self.filter, t.tx("Programa, endereço ou porta", "Program, address or port"), 230.0);
        });
        look::said(ui, t, &mut self.msg);
        ui::tabs_with(ui, &mut self.listening, &[(false, "Activity", t.tx("Conectados", "Connected")), (true, "Plug", t.tx("Portas abertas", "Open ports"))]);
        let l = match self.conns.get() {
            Some(Ok(l)) => l,
            other => {
                let e = other.and_then(|r| r.as_ref().err()).map(|e| why(t, e)).or_else(|| self.conns.lost().then(|| why(t, "")));
                if ui::waiting(ui, t, e.as_deref(), 7, 48.0) {
                    self.conns.again();
                }
                return back;
            }
        };
        let rows = by_program(l, &self.filter, self.listening);
        let bad = l.iter().filter(|c| !c.listed.is_empty()).count();
        if bad > 0 {
            look::state(ui, P.bad, look::sign("ShieldAlert", P.bad), &format!("{bad} {}", if bad == 1 { t.tx("conexão com endereço de uma lista", "connection to an address of a list") } else { t.tx("conexões com endereços de uma lista", "connections to addresses of a list") }), t.tx("Um endereço pode estar na lista por engano. Confira o programa antes de encerrar.", "An address can be on a list by mistake. Check the program before closing it."), |_| {});
            ui.add_space(6.0);
        }
        if rows.is_empty() {
            ui::empty(ui, "Network", t.t("secx.net.noMatch"), "", |_| {});
            return back;
        }
        let tint = ui::here(&ctx).tint;
        let mut open = None;
        look::group(ui, |ui| for (name, l) in &rows {
            let mut to: Vec<IpAddr> = l.iter().map(|c| c.c.remote.0).collect();
            to.sort();
            to.dedup();
            let (listed, odd) = (l.iter().find(|c| !c.listed.is_empty()), l.iter().any(|c| net::odd_port(&c.c)));
            let line = if self.listening {
                let mut p: Vec<u16> = l.iter().map(|c| c.c.local.1).collect();
                p.sort();
                p.dedup();
                format!("{} {}", if p.len() == 1 { t.tx("Porta", "Port") } else { t.tx("Portas", "Ports") }, p.iter().map(u16::to_string).collect::<Vec<_>>().join(", "))
            } else {
                format!("{} {}, {} {}", l.len(), if l.len() == 1 { t.tx("conexão", "connection") } else { t.tx("conexões", "connections") }, to.len(), if to.len() == 1 { t.tx("endereço", "address") } else { t.tx("endereços", "addresses") })
            };
            // Windows keeps them for a while after their program closed them
            let shown = if name.is_empty() { t.tx("Conexões já encerradas", "Connections already closed") } else { *name };
            let on = self.open.as_deref() == Some(name);
            let c = if listed.is_some() { P.bad } else if odd { P.warn } else { tint };
            if ui::row(ui, *name, shown, on, 46.0, |ui| {
                ui::at_right(ui, |ui| {
                    let (r, _) = ui.allocate_exact_size(egui::Vec2::splat(14.0), egui::Sense::hover());
                    ui::chevron(ui, r.center(), if on { 1.0 } else { 0.0 }, P.muted);
                    if let Some(c) = listed {
                        ui::badge(ui, &format!("{} {}", t.tx("Na lista", "On list"), c.listed), P.bad);
                    } else if odd {
                        ui::badge(ui, t.tx("Porta incomum", "Unusual port"), P.warn);
                    }
                });
                ui::glyph(ui, "AppWindow", c, 32.0);
                ui.add_space(4.0);
                ui::lines(ui, shown, &line);
            }).clicked() {
                open = Some((!on).then(|| name.to_string()));
            }
            if on {
                egui::Frame::new().inner_margin(egui::Margin { left: 58, right: 14, top: 2, bottom: 8 }).show(ui, |ui| {
                    ui.spacing_mut().item_spacing.y = 1.0;
                    for c in l {
                        let far = if self.listening { address(&c.c.local) } else { address(&c.c.remote) };
                        let color = if !c.listed.is_empty() { P.bad } else if net::odd_port(&c.c) { P.warn } else { P.soft };
                        ui.horizontal(|ui| {
                            ui::at_right(ui, |ui| ui.label(RichText::new(format!("{}, PID {}", state_word(t, c.c.state), c.c.pid)).size(12.0).color(P.muted)));
                            ui.add(egui::Label::new(RichText::new(far).font(theme::mono(12.0)).color(color)).truncate());
                        });
                    }
                });
            }
        });
        if let Some(o) = open {
            self.open = o;
        }
        back
    }

    pub(super) fn trackers(&mut self, ui: &mut Ui, t: &I18n) -> bool {
        let back = look::inner(ui, t, "EyeOff", t.tx("Rastreadores", "Trackers"), t.tx("Endereços que seguem você entre sites deixam de responder neste PC", "Addresses that follow you between sites stop answering on this PC"), |ui| self.refresh(ui, t));
        look::said(ui, t, &mut self.msg);
        let Some((on, count, kept)) = self.seen.get().map(|s| (s.hosts.as_ref().map(|h| h.trackers).map_err(|e| why(t, e)), s.hosts.as_ref().map_or(0, |h| h.blocked), s.own.clone())) else {
            if ui::waiting(ui, t, self.seen.lost().then(|| why(t, "")).as_deref(), 2, 98.0) {
                self.seen.again();
            }
            return back;
        };
        let on = match on {
            Ok(on) => on,
            Err(e) => {
                if ui::waiting(ui, t, Some(&e), 0, 0.0) {
                    self.seen.again();
                }
                return back;
            }
        };
        let text = self.trackers.get_or_insert_with(|| kept.join("\n"));
        let (own, bad) = domains(text);
        let (all, busy, dirty) = (all_trackers(&own), self.work.running(), own != kept);
        let title = if on { format!("{count} {}", t.tx("endereços barrados", "addresses barred")) } else { t.tx("Desligado", "Off").to_string() };
        let about = if busy { self.work.last() } else if on { t.tx("Os sites continuam abrindo. Vale para todos os navegadores deste PC.", "Sites keep opening. It counts for every browser of this PC.").into() } else { format!("{} {}", all.len(), t.tx("endereços conhecidos, como os do Google Analytics, DoubleClick e Taboola", "known addresses, such as those of Google Analytics, DoubleClick and Taboola")) };
        let mut to = None;
        look::state(ui, if on { P.ok } else { P.muted }, look::sign("EyeOff", ui::here(ui.ctx()).tint), &title, &about, |ui| {
            if busy {
                ui::spinner(ui);
                return;
            }
            let mut want = on;
            if ui::switch(ui, &mut want, t.tx("Barrar rastreadores", "Bar trackers")).changed() {
                to = Some(want);
            }
        });
        ui.add_space(8.0);
        ui::section(ui, t.tx("Seus endereços", "Your addresses"));
        ui::help(ui, t.tx("Um por linha. Entram junto com os conhecidos.", "One per line. They go in together with the known ones."));
        let r = ui.add(TextEdit::multiline(self.trackers.get_or_insert_default()).desired_rows(5).desired_width(f32::INFINITY).font(theme::mono(12.5)).hint_text(t.tx("ads.exemplo.com", "ads.example.com")).margin(egui::Margin::symmetric(12, 10)));
        r.ctx.accesskit_node_builder(r.id, |n| n.set_label(t.tx("Seus endereços", "Your addresses")));
        if !bad.is_empty() {
            ui::notice(ui, P.warn, &format!("{} {}", t.tx("Não são endereços e ficam de fora:", "These are not addresses and stay out:"), bad.iter().take(5).cloned().collect::<Vec<_>>().join(", ")));
        }
        if dirty {
            ui.horizontal(|ui| {
                if ui::go(ui, "Check", if on { t.tx("Salvar e aplicar", "Save and apply") } else { t.tx("Salvar", "Save") }, !busy).clicked() {
                    if on {
                        to = Some(true);
                    } else {
                        let ok = t.t("secx.tracking.saved").replace("{n}", &own.len().to_string());
                        let own = own.clone();
                        self.go(ui.ctx(), move |_| settings::save("security-trackers", &own).map(|()| Done::said(ok)).map_err(|e| e.to_string()));
                    }
                }
                if ui::button(ui, t.tx("Descartar", "Discard"), true).clicked() {
                    self.trackers = None;
                }
            });
        }
        if let Some(on) = to {
            let t = t.clone();
            self.go(ui.ctx(), move |l| {
                l.line(t.tx("Escrevendo o arquivo hosts", "Writing the hosts file"));
                if !on {
                    return hosts::change(|h| hosts::strip(&h.text, hosts::TRACK)).map(|()| Done::said(t.tx("Os rastreadores voltam a responder.", "Trackers answer again.")));
                }
                settings::save("security-trackers", &own).map_err(|e| e.to_string())?;
                hosts::change(|h| hosts::block_trackers(&h.text, &all))?;
                Ok(Done::said(t.tx("{n} endereços de rastreio barrados. Um navegador que já estava aberto só muda quando for aberto de novo.", "{n} tracking addresses barred. A browser that was already open only changes when it is opened again.").replace("{n}", &all.len().to_string())))
            });
        }
        back
    }

    // ---------- the rules of the person

    fn save_rules(&mut self, ctx: &egui::Context, new: feeds::Rules, ok: String) {
        self.go(ctx, move |_| settings::save("security-rules", &new).map(|()| Done::said(ok)).map_err(|e| e.to_string()));
    }

    pub(super) fn add_rule(&mut self, ctx: &egui::Context, t: &I18n, one: feeds::Rules) {
        let Some(old) = self.seen.get().map(|s| s.rules.clone()) else { return };
        match feeds::with_rule(&old, one) {
            Ok(new) if new == old => self.msg = Some((true, t.tx("Essa regra já existe.", "That rule is there already.").into())),
            Ok(new) => {
                self.rule.clear();
                self.rule2.clear();
                self.save_rules(ctx, new, t.tx("Regra acrescentada.", "Rule added.").into());
            }
            Err(_) => self.msg = Some((false, match self.kind {
                Kind::Site => t.tx("Isto não é um site. Escreva como golpe.com, sem https.", "This is not a site. Write it like scam.com, without https."),
                Kind::Word => t.tx("A palavra precisa de pelo menos 3 letras.", "The word needs at least 3 letters."),
                Kind::Brand => t.tx("Escreva o site de verdade, como banco.com, e a imitação com pelo menos 3 letras.", "Write the real site, like bank.com, and the imitation with at least 3 letters."),
                Kind::File => t.tx("Este arquivo não pôde ser usado.", "This file could not be used."),
            }.into())),
        }
    }

    pub(super) fn rules(&mut self, ui: &mut Ui, t: &I18n) -> bool {
        let back = look::inner(ui, t, "SlidersHorizontal", t.tx("Regras próprias", "Own rules"), t.tx("Contam ao conferir links e nos arquivos vigiados. Não barram sites no navegador", "They count when checking links and in the watched files. They do not bar sites in the browser"), |_| {});
        look::said(ui, t, &mut self.msg);
        let Some(r) = self.seen.get().map(|s| s.rules.clone()) else {
            if ui::waiting(ui, t, self.seen.lost().then(|| why(t, "")).as_deref(), 3, 50.0) {
                self.seen.again();
            }
            return back;
        };
        let tab = |n: usize, s: &str| if n > 0 { format!("{s} ({n})") } else { s.to_string() };
        let names = [tab(r.phishing_domains.len(), t.tx("Sites", "Sites")), tab(r.keywords.len(), t.tx("Palavras", "Words")), tab(r.brands.len(), t.tx("Marcas", "Brands")), tab(r.file_hashes.len(), t.tx("Arquivos", "Files"))];
        let was = self.kind;
        ui::tabs_with(ui, &mut self.kind, &[(Kind::Site, "Globe", &names[0]), (Kind::Word, "Type", &names[1]), (Kind::Brand, "Mask", &names[2]), (Kind::File, "File", &names[3])]);
        if was != self.kind {
            self.rule.clear();
            self.rule2.clear();
        }
        ui::help(ui, match self.kind {
            Kind::Site => t.tx("O conferidor de links diz para não abrir estes sites.", "The link checker says not to open these sites."),
            Kind::Word => t.tx("Um link com uma destas palavras ganha um aviso.", "A link with one of these words gets a warning."),
            Kind::Brand => t.tx("Avisa quando um link imita o nome de um site que você usa, como um banco.", "Warns when a link imitates the name of a site you use, such as a bank."),
            Kind::File => t.tx("Um arquivo idêntico a este é tratado como ameaça pelo tempo real.", "A file identical to this one is treated as a threat by real time."),
        });
        ui.add_space(4.0);
        let (free, ctx) = (!self.busy(), ui.ctx().clone());
        if self.kind == Kind::File {
            if ui::drop_zone(ui, "File", t.tx("Escolher um arquivo perigoso", "Choose a dangerous file"), t.tx("Só a impressão digital dele (SHA-256) é guardada. Ele não é aberto nem apagado", "Only its fingerprint (SHA-256) is kept. It is not opened or deleted")).clicked() {
                self.hash.open(&ctx, |d| {
                    let p: PathBuf = d.pick_file()?;
                    Some(dh_core::web::sha256_file(&p).map(|sha256| feeds::Hash { sha256, name: p.file_name().unwrap_or_default().to_string_lossy().into() }).map_err(|e| e.to_string()))
                });
            }
        } else {
            let brand = self.kind == Kind::Brand;
            let hints = match self.kind {
                Kind::Site => (t.tx("golpe.com", "scam.com"), ""),
                Kind::Word => (t.tx("premio-gratis", "free-prize"), ""),
                _ => (t.tx("Site de verdade: banco.com", "Real site: bank.com"), t.tx("Imitação: banc0", "Imitation: b4nk")),
            };
            let mut add = false;
            look::group(ui, |ui| ui.horizontal(|ui| {
                ui.set_height(48.0);
                ui.add_space(6.0);
                let full = !self.rule.trim().is_empty() && (!brand || !self.rule2.trim().is_empty());
                ui::at_right(ui, |ui| add = ui::act(ui, "Plus", t.t("rt.add"), full && free).clicked());
                let wide = ui.available_width() - 8.0;
                let fields: &mut [(&mut String, &str)] = &mut [(&mut self.rule, hints.0), (&mut self.rule2, hints.1)];
                let n = if brand { 2 } else { 1 };
                for (s, hint) in &mut fields[..n] {
                    let r = ui.add(TextEdit::singleline(*s).hint_text(*hint).desired_width((wide - 8.0 * (n - 1) as f32) / n as f32).margin(egui::Margin::symmetric(12, 8)));
                    r.ctx.accesskit_node_builder(r.id, |n| n.set_label(*hint));
                    add |= full && free && r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                }
            }));
            if add {
                let (a, b) = (self.rule.trim().to_string(), self.rule2.trim().to_string());
                self.add_rule(&ctx, t, match self.kind {
                    Kind::Site => feeds::Rules { phishing_domains: vec![a], ..Default::default() },
                    Kind::Word => feeds::Rules { keywords: vec![a], ..Default::default() },
                    _ => feeds::Rules { brands: vec![feeds::Brand { name: a.clone(), target: a, typos: vec![b] }], ..Default::default() },
                });
            }
        }
        ui.add_space(8.0);
        let mut new = r.clone();
        let out = t.t("rt.remove");
        let mut gone = None;
        let all: Vec<(String, String)> = match self.kind {
            Kind::Site => r.phishing_domains.iter().map(|s| (s.clone(), s.clone())).collect(),
            Kind::Word => r.keywords.iter().map(|s| (s.clone(), s.clone())).collect(),
            Kind::Brand => r.brands.iter().map(|b| (format!("{}: {}", b.target, b.typos.join(", ")), format!("{}\n{}", b.name, b.typos.join(", ")))).collect(),
            Kind::File => r.file_hashes.iter().map(|h| (if h.name.is_empty() { h.sha256.clone() } else { h.name.clone() }, format!("SHA-256 {}", h.sha256))).collect(),
        };
        let icon = ["Globe", "Type", "Mask", "File"][self.kind as usize];
        if all.is_empty() {
            ui::help(ui, t.tx("Nenhuma ainda.", "None yet."));
        }
        // shortcut: the first 300; a longer list is one that was imported, and is edited as text
        look::chips(ui, |ui| for (n, (s, full)) in all.iter().enumerate().take(300) {
            if ui.push_id(n, |ui| look::chip(ui, icon, s, full, out).1).inner && free {
                gone = Some(n);
            }
        });
        if all.len() > 300 {
            ui::help(ui, &format!("+ {}", all.len() - 300));
        }
        if let Some(n) = gone {
            match self.kind {
                Kind::Site => drop(new.phishing_domains.remove(n)),
                Kind::Word => drop(new.keywords.remove(n)),
                Kind::Brand => drop(new.brands.remove(n)),
                Kind::File => drop(new.file_hashes.remove(n)),
            }
            self.save_rules(&ctx, new, t.tx("Regra removida.", "Rule removed.").into());
        }
        ui.add_space(10.0);
        ui::fold(t.tx("Trazer ou levar em JSON", "Bring or take as JSON")).show(ui, |ui| self.json(ui, t, &r));
        back
    }

    fn json(&mut self, ui: &mut Ui, t: &I18n, r: &feeds::Rules) {
        let any = *r != feeds::Rules::default();
        let ctx = ui.ctx().clone();
        ui.horizontal_wrapped(|ui| {
            if ui::act(ui, "FolderOpen", t.tx("Abrir arquivo...", "Open file..."), true).clicked() {
                self.file.open(&ctx, |d| {
                    let p = d.add_filter("JSON", &["json"]).pick_file()?;
                    Some(std::fs::metadata(&p).and_then(|m| if m.len() > 8 << 20 { Err(std::io::Error::other("> 8 MB")) } else { std::fs::read(&p) }).map(|b| String::from_utf8_lossy(settings::no_bom(&b)).into_owned()).map_err(|e| e.to_string()))
                });
            }
            if ui::act(ui, "Edit3", t.tx("Editar as atuais", "Edit the current ones"), any).clicked() {
                self.json = serde_json::to_string_pretty(r).unwrap_or_default();
            }
            if ui::act(ui, "Copy", t.tx("Copiar as atuais", "Copy the current ones"), any).clicked() {
                ctx.copy_text(serde_json::to_string_pretty(r).unwrap_or_default());
            }
            if ui::act(ui, "FileText", t.tx("Ver modelo", "Show template"), true).clicked() {
                self.json = feeds::TEMPLATE.into();
            }
            if ui::risk(ui, "Trash2", t.t("secx.community.reset"), any && !self.busy()).clicked() {
                let ok = t.t("secx.community.resetDone").to_string();
                self.ask = Some(Ask { title: t.t("secx.community.reset").into(), text: t.t("secx.community.resetConfirm").into(), button: t.t("secx.community.reset").into(), run: Box::new(move |_| settings::save("security-rules", &feeds::Rules::default()).map(|()| Done::said(ok)).map_err(|e| e.to_string())) });
            }
        });
        let e = ui.add(TextEdit::multiline(&mut self.json).desired_rows(8).desired_width(f32::INFINITY).code_editor().hint_text(t.t("secx.community.paste")));
        e.ctx.accesskit_node_builder(e.id, |n| n.set_label("JSON"));
        if !ui::act(ui, "Check", t.tx("Usar estas regras", "Use these rules"), !self.json.trim().is_empty() && !self.busy()).clicked() {
            return;
        }
        match feeds::parse_rules(&self.json) {
            Err(e) => self.msg = Some((false, format!("{} {e}", t.t("secx.community.badJson")))),
            Ok((new, bad)) => {
                let count = |r: &feeds::Rules| format!("{} {}, {} {}, {} {}, {} {}", r.phishing_domains.len(), t.tx("sites", "sites"), r.keywords.len(), t.tx("palavras", "words"), r.brands.len(), t.tx("marcas", "brands"), r.file_hashes.len(), t.tx("arquivos", "files"));
                let mut ok = format!("{} {}.", t.tx("Regras em uso:", "Rules in use:"), count(&new));
                if bad > 0 {
                    ok += &format!(" {bad} {}", t.tx("itens inválidos ficaram de fora.", "invalid items were left out."));
                }
                if !any {
                    return self.save_rules(&ctx, new, ok);
                }
                let text = format!("{}\n\n{} {}\n{} {}", t.tx("As regras novas tomam o lugar das atuais; elas não se somam. Para acrescentar, use Editar as atuais.", "The new rules take the place of the current ones; they do not add up. To add, use Edit the current ones."), t.tx("Agora:", "Now:"), count(r), t.tx("Depois:", "After:"), count(&new));
                self.ask = Some(Ask { title: t.tx("Substituir as regras?", "Replace the rules?").into(), text, button: t.tx("Substituir", "Replace").into(), run: Box::new(move |_| settings::save("security-rules", &new).map(|()| Done::said(ok)).map_err(|e| e.to_string())) });
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dh_core::i18n::Lang;

    #[test]
    fn every_list_says_what_it_has() {
        let t = I18n::new(dh_core::i18n::Lang::En);
        assert!(SOURCES.iter().all(|s| what(&t, &s.id).is_some()));
    }
    #[test]
    fn a_link_is_only_called_clean_against_a_list() {
        let t = I18n::new(Lang::Pt);
        let v = |score| Verdict { host: "a.com".into(), score, flags: vec![] };
        assert_eq!([(100, true), (50, true), (0, true), (0, false)].map(|(s, l)| judged(&t, &v(s), l).1), ["Não abra", "Desconfie", "Nada contra ele", "Não dá para dizer"]);
        assert!(judged(&t, &v(0), true).3.contains("não garante"));
        assert_eq!(judged(&t, &v(0), false).2, P.soft, "without lists it is not green");
    }

    #[test]
    fn connections_by_program_with_the_listed_first() {
        let c = |program: &str, remote: &str, port, state, listed: &str| Conn { program: program.into(), listed: listed.into(), c: net::Conn { pid: 7, local: ("10.0.0.2".parse().unwrap(), 5000), remote: (remote.parse().unwrap(), port), state } };
        let l = [c("b.exe", "1.1.1.1", 443, "ESTABLISHED", ""), c("a.exe", "2.2.2.2", 443, "ESTABLISHED", ""), c("b.exe", "3.3.3.3", 80, "TIME_WAIT", ""), c("z.exe", "4.4.4.4", 443, "ESTABLISHED", "Spamhaus"), c("a.exe", "::", 0, "LISTENING", ""), c("y.exe", "5.5.5.5", 4444, "ESTABLISHED", "")];
        let names = |f: &str, listening| by_program(&l, f, listening).iter().map(|x| (x.0.to_string(), x.1.len())).collect::<Vec<_>>();
        assert_eq!(names("", false), [("z.exe".into(), 1), ("y.exe".into(), 1), ("a.exe".into(), 1), ("b.exe".into(), 2)]);
        assert_eq!(names("3.3.3.3:80", false), [("b.exe".into(), 1)]);
        assert_eq!((names("", true).len(), names("nobody", false).len()), (1, 0));
    }

    #[test]
    fn every_protection_has_its_own_words() {
        let t = I18n::new(Lang::En);
        let names: std::collections::HashSet<_> = hardening::ITEMS.iter().map(|i| hard_words(&t, i.id).0).collect();
        assert_eq!(names.len(), hardening::ITEMS.len());
        assert!(hardening::ITEMS.iter().all(|i| ui::has_icon(hard_icon(i.id))));
    }
}
