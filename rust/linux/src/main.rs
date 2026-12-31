//! `darkhub-linux`: the command line over the engine. It shows what it would do; only `--yes` changes something.
use dh_linux::engine::{Change, Engine, State, Status, Who};
use dh_linux::tree::Tree;
use dh_linux::tweaks::{self, Scope, Tweak, When};
use dh_linux::{Msg, msg};
use serde_json::{Value, json};
use std::process::ExitCode;

const HELP: [&str; 2] = [
    "darkhub-linux: DarkHub para Linux (primeira base)

  pc                      o que é este PC
  list                    os ajustes e como estão
  show ID                 o que um ajuste faz, custa e muda
  apply ID... | --picks   mostra o que mudaria; com --yes, muda
  undo ID... | --all      mostra o que voltaria; com --yes, volta

  --yes          muda de verdade
  --force        ao desfazer, apaga também um arquivo do DarkHub que foi editado
  --lang pt|en   idioma      --json   saída para programas
  --root PASTA   usa uma árvore de arquivos no lugar do sistema      --home /home/ana   o usuário nessa árvore

Ajustes do sistema pedem sudo; os do usuário, sem sudo.",
    "darkhub-linux: DarkHub for Linux (first base)

  pc                      what this PC is
  list                    the tweaks and how they are
  show ID                 what a tweak does, costs and changes
  apply ID... | --picks   shows what would change; with --yes, changes it
  undo ID... | --all      shows what would go back; with --yes, puts it back

  --yes          really change it
  --force        when undoing, also delete a file of DarkHub that was edited
  --lang pt|en   language      --json   output for programs
  --root FOLDER  use a tree of files instead of the system      --home /home/ana   the user in that tree

Tweaks of the system need sudo; those of the user, no sudo.",
];

#[derive(Default)]
struct Args {
    words: Vec<String>,
    yes: bool,
    force: bool,
    json: bool,
    all: bool,
    picks: bool,
    lang: Option<String>,
    root: Option<String>,
    home: Option<String>,
}

fn args(given: impl Iterator<Item = String>) -> Result<Args, Msg> {
    let (mut a, mut it) = (Args::default(), given);
    while let Some(w) = it.next() {
        let mut next = || it.next().ok_or_else(|| msg(format!("Falta o valor de {w}."), format!("{w} needs a value.")));
        match w.as_str() {
            "--yes" => a.yes = true,
            "--force" => a.force = true,
            "--json" => a.json = true,
            "--all" => a.all = true,
            "--picks" => a.picks = true,
            "--lang" => a.lang = Some(next()?),
            "--root" => a.root = Some(next()?),
            "--home" => a.home = Some(next()?),
            "-h" | "--help" => a.words.insert(0, "help".into()),
            _ if w.starts_with('-') => return Err(msg(format!("Opção desconhecida: {w}"), format!("Unknown option: {w}"))),
            _ => a.words.push(w),
        }
    }
    Ok(a)
}

/// Effective user, from the kernel. Unknown counts as a user: it may change less.
fn is_root() -> bool {
    std::fs::read_to_string("/proc/self/status").is_ok_and(|s| s.lines().any(|l| l.strip_prefix("Uid:").is_some_and(|u| u.split_whitespace().nth(1) == Some("0"))))
}

fn open(a: &Args, env: &dyn Fn(&str) -> Option<String>) -> Result<Engine, Msg> {
    if let Some(root) = &a.root {
        if env("PKEXEC_UID").is_some() {
            return Err(msg("--root não vale com pkexec.", "--root is not allowed with pkexec."));
        }
        if !std::path::Path::new(root).is_dir() {
            return Err(msg(format!("{root} não é uma pasta."), format!("{root} is not a folder.")));
        }
        return Ok(Engine::new(Tree::new(root, a.home.clone()), Who::Any, &|_| None));
    }
    if a.home.is_some() {
        return Err(msg("--home só vale com --root.", "--home only works with --root."));
    }
    if !cfg!(target_os = "linux") {
        return Err(msg("Isto muda um Linux. Aqui, use --root com uma árvore de arquivos.", "This changes a Linux system. Here, use --root with a tree of files."));
    }
    if std::path::Path::new("/etc/NIXOS").exists() {
        return Err(msg("O NixOS se configura pelo configuration.nix: o DarkHub não muda nada nele.", "NixOS is set up in configuration.nix: DarkHub does not change anything on it."));
    }
    // the home of root is not the one of who plays
    let (who, home) = if is_root() { (Who::Root, None) } else { (Who::User, env("HOME").filter(|h| h.starts_with('/'))) };
    Ok(Engine::new(Tree::new("/", home), who, env))
}

fn main() -> ExitCode {
    let env = |k: &str| std::env::var(k).ok().filter(|v| !v.is_empty());
    let given = args(std::env::args().skip(1));
    let lang = given.as_ref().ok().and_then(|a| a.lang.clone()).or_else(|| ["LC_ALL", "LC_MESSAGES", "LANG"].iter().find_map(|k| env(k))).unwrap_or_default();
    let pt = lang.starts_with("pt");
    match given.and_then(|a| run(&a, pt, &env)) {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => ExitCode::FAILURE,
        Err(e) => {
            eprintln!("{}", e.get(pt));
            ExitCode::from(2)
        }
    }
}

/// False: something asked for was not done.
fn run(a: &Args, pt: bool, env: &dyn Fn(&str) -> Option<String>) -> Result<bool, Msg> {
    let l = |t: [&'static str; 2]| t[usize::from(!pt)];
    let command = a.words.first().map_or("help", |w| w);
    if command == "help" {
        println!("{}", l(HELP));
        return Ok(true);
    }
    let ids = &a.words[1..];
    let e = open(a, env)?;
    match command {
        "pc" => {
            if a.json { print(&json!(e.pc)) } else { print_pc(&e, pt) }
            Ok(true)
        }
        "list" => {
            let all = e.status();
            if a.json {
                print(&all.iter().map(|(t, s)| to_json(t, s)).collect());
                return Ok(true);
            }
            for (t, s) in &all {
                println!("{:<16} {:<22} {}", t.id, state(s, pt), l(t.name));
                if let State::Absent(m) | State::Unknown(m) = &s.state {
                    println!("{:<40}{}", "", m.get(pt));
                }
            }
            Ok(true)
        }
        "show" => {
            for t in chosen(ids)? {
                let s = e.status_of(t);
                if a.json {
                    print(&to_json(t, &s));
                    continue;
                }
                println!("{} ({}): {}\n\n{}\n\n{}: {}\n{}: {}\n{}\n", l(t.name), t.id, state(&s, pt), l(t.about), l(["Custo", "Cost"]), l(t.cost), l(["Fonte", "Source"]), t.source, when(t, pt));
                if let Ok(c) = e.apply(t, true) {
                    changes(&c, pt);
                }
            }
            Ok(!ids.is_empty())
        }
        "apply" | "undo" => {
            let apply = command == "apply";
            let list: Vec<&Tweak> = match () {
                () if apply && a.picks => e.status().into_iter().filter(|(t, s)| t.pick && s.state == State::Off && may(&e, t)).map(|(t, _)| t).collect(),
                () if !apply && a.all => e.status().into_iter().filter(|(t, s)| s.ours && may(&e, t)).map(|(t, _)| t).collect(),
                () if ids.is_empty() => return Err(msg("Diga quais ajustes. Veja: darkhub-linux list", "Say which tweaks. See: darkhub-linux list")),
                () => chosen(ids)?,
            };
            if apply && a.yes && e.pc.immutable == Some("steamos") && !a.json {
                println!("{}\n", l([
                    "SteamOS: uma atualização do sistema pode descartar arquivos em /etc. Confira depois de cada uma.",
                    "SteamOS: an update of the system may discard files in /etc. Check again after each one.",
                ]));
            }
            let (mut ok, mut out) = (true, vec![]);
            for t in list {
                let r = if apply { e.apply(t, !a.yes) } else { e.undo(t, !a.yes, a.force) };
                ok &= r.is_ok();
                if a.json {
                    out.push(match &r {
                        Ok(c) => json!({ "id": t.id, "done": a.yes, "changes": c }),
                        Err(m) => json!({ "id": t.id, "error": m }),
                    });
                    continue;
                }
                println!("{}: {}", t.id, l(t.name));
                match r {
                    Ok(c) if c.is_empty() => println!("  {}", l(["nada a mudar", "nothing to change"])),
                    Ok(c) => {
                        changes(&c, pt);
                        if a.yes {
                            println!("  {} {}", l(["feito.", "done."]), when(t, pt));
                        }
                    }
                    Err(m) => println!("  {}: {}", l(["não foi feito", "not done"]), m.get(pt)),
                }
            }
            if a.json {
                print(&Value::Array(out));
            } else if !a.yes {
                println!("\n{}", l(["Nada foi mudado. Para mudar, repita com --yes.", "Nothing was changed. To change it, repeat with --yes."]));
            }
            Ok(ok)
        }
        _ => Err(msg(format!("Comando desconhecido: {command}. Veja: darkhub-linux help"), format!("Unknown command: {command}. See: darkhub-linux help"))),
    }
}

/// With `--picks` and `--all`, each half of the list belongs to one run: with sudo and without.
fn may(e: &Engine, t: &Tweak) -> bool {
    match e.who {
        Who::Any => true,
        Who::Root => t.scope == Scope::System,
        Who::User => t.scope == Scope::User,
    }
}

fn chosen(ids: &[String]) -> Result<Vec<&'static Tweak>, Msg> {
    ids.iter().map(|id| tweaks::get(id).ok_or_else(|| msg(format!("Ajuste desconhecido: {id}"), format!("Unknown tweak: {id}")))).collect()
}

fn print(v: &Value) {
    println!("{v:#}");
}

fn to_json(t: &Tweak, s: &Status) -> Value {
    let two = |x: [&str; 2]| json!({ "pt": x[0], "en": x[1] });
    json!({ "id": t.id, "scope": t.scope, "when": t.when, "risk": t.risk, "pick": t.pick, "name": two(t.name), "about": two(t.about),
        "cost": two(t.cost), "source": t.source, "status": s })
}

fn state(s: &Status, pt: bool) -> String {
    let l = |a: &str, b: &str| if pt { a.to_string() } else { b.to_string() };
    match &s.state {
        State::On if s.pending => l("[ligado ao reiniciar]", "[on after restart]"),
        State::On if s.ours => l("[ligado]", "[on]"),
        State::On => l("[já vem assim]", "[already so]"),
        State::Partial(n, of) => format!("[{n} {} {of}]", if pt { "de" } else { "of" }),
        State::Off if s.ours => l("[mudado por outro]", "[changed by other]"),
        State::Off => l("[desligado]", "[off]"),
        State::Absent(_) => l("[não se aplica]", "[does not apply]"),
        State::Unknown(_) => l("[não lido]", "[not read]"),
    }
}

fn when(t: &Tweak, pt: bool) -> &'static str {
    let w = match t.when {
        When::Now => ["Vale na hora.", "Takes effect at once."],
        When::Session => ["Vale na hora, até o PC reiniciar.", "Takes effect at once, until the PC restarts."],
        When::Login => ["Vale depois de sair da conta e entrar de novo.", "Takes effect after you sign out and in again."],
        When::Restart => ["Vale depois de reiniciar o PC.", "Takes effect after the PC restarts."],
    };
    w[usize::from(!pt)]
}

fn changes(c: &[Change], pt: bool) {
    for c in c {
        let show = |v: &Option<String>| match v {
            None => if pt { "(não existe)" } else { "(does not exist)" }.to_string(),
            Some(v) if v.trim().contains('\n') => format!("\n      {}", v.trim().replace('\n', "\n      ")),
            Some(v) => v.trim().to_string(),
        };
        println!("  {}: {} -> {}", c.path, show(&c.from), show(&c.to));
    }
}

fn print_pc(e: &Engine, pt: bool) {
    let p = &e.pc;
    let line = |a: &str, b: &str, v: String| println!("{:<14} {}", if pt { a } else { b }, if v.is_empty() { "--".into() } else { v });
    let some = |v: &Option<String>| v.clone().unwrap_or_else(|| "--".into());
    line("Distribuição", "Distribution", p.immutable.map_or(p.distro.clone(), |i| format!("{} ({}: {i})", p.distro, if pt { "imutável" } else { "immutable" })));
    line("Kernel", "Kernel", p.kernel.clone());
    line("Processador", "CPU", format!("{} ({} threads)", p.cpu, p.threads));
    line("Clock", "Clock", format!("{}, {}, {}", some(&p.cpu_driver), some(&p.governor), some(&p.epp)));
    line("Energia", "Power", p.power_managers.join(", "));
    line("Escalonador", "Scheduler", p.scheduler.clone().unwrap_or_else(|| "EEVDF/CFS".into()));
    for g in &p.gpus {
        line("Placa de vídeo", "Graphics", format!("{} {} ({}{})", g.maker, g.id, g.driver, if g.driver == "nvidia" { format!(" {}", some(&p.nvidia)) } else { String::new() }));
    }
    line("Memória", "Memory", format!("{:.1} GiB", p.ram_kib as f64 / 1_048_576.0));
    line("Troca", "Swap", p.swaps.iter().map(|s| format!("{} {:.1} GiB", s.0, s.1 as f64 / 1_048_576.0)).collect::<Vec<_>>().join(", "));
    line("Sessão", "Session", format!("{}, {}", some(&p.session), some(&p.desktop)));
    line("Bateria", "Battery", if p.battery { if pt { "sim" } else { "yes" } } else if pt { "não" } else { "no" }.into());
    line("Pacotes", "Packages", p.packages.join(", "));
    line("Programas", "Programs", p.tools.join(", "));
}

#[cfg(test)]
mod tests {
    use super::*;

    fn go(w: &[&str]) -> Result<bool, Msg> {
        run(&args(w.iter().map(|w| w.to_string()))?, false, &|_| None)
    }

    #[test]
    fn dry_by_default() {
        let d = std::env::temp_dir().join(format!("darkhub-linux-cli-{}", std::process::id()));
        std::fs::create_dir_all(d.join("proc/sys/vm")).unwrap();
        let maps = d.join("proc/sys/vm/max_map_count");
        std::fs::write(&maps, "65530\n").unwrap();
        let root = d.to_str().unwrap();
        let now = || std::fs::read_to_string(&maps).unwrap().trim().to_string();
        for c in [&["pc"][..], &["list"], &["list", "--json"], &["show", "map-count"], &["apply", "map-count"], &["apply", "--picks", "--json"]] {
            assert_eq!(go(&[c, &["--root", root]].concat()), Ok(true), "{c:?}");
        }
        assert_eq!((now().as_str(), d.join("etc").exists()), ("65530", false));
        assert_eq!(go(&["apply", "map-count", "--yes", "--root", root]), Ok(true));
        assert_eq!(go(&["undo", "--all", "--root", root]), Ok(true));
        assert_eq!(now(), "1048576");
        assert_eq!(go(&["undo", "--all", "--yes", "--root", root]), Ok(true));
        assert_eq!((now().as_str(), d.join("etc").exists()), ("65530", false));
        assert_eq!(go(&["apply", "ntsync", "--yes", "--root", root]), Ok(false), "not for this PC");
        for bad in [&["apply"][..], &["apply", "nope"], &["fly"], &["list", "--rot", "x"], &["list", "--root"]] {
            assert!(go(&if bad.contains(&"--root") { bad.to_vec() } else { [bad, &["--root", root]].concat() }).is_err(), "{bad:?}");
        }
        let _ = std::fs::remove_dir_all(d);
    }
}
