//! Runs a program from the text editor with the tools installed on this PC, in a folder of its own, with a time limit.
use crate::tool::{self, Live, Temp};
use dh_core::proc;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::AtomicBool;
use std::time::{Duration, Instant};

pub struct Language {
    pub id: &'static str,
    pub label: &'static str,
    pub exts: &'static [&'static str],
    exes: &'static [&'static str],
    pub install: &'static str,
}
const fn l(id: &'static str, label: &'static str, exts: &'static [&'static str], exes: &'static [&'static str], install: &'static str) -> Language {
    Language { id, label, exts, exes, install }
}
/// Same order as `examples::EXAMPLES`.
pub const LANGUAGES: [Language; 10] = [
    l("javascript", "JavaScript (Node)", &["js", "mjs", "cjs"], &["node.exe"], "winget install OpenJS.NodeJS.LTS"),
    l("python", "Python", &["py"], &["python.exe", "py.exe", "python3.exe"], "winget install Python.Python.3.13"),
    l("powershell", "PowerShell", &["ps1"], &["pwsh.exe", "powershell.exe"], ""),
    l("c", "C", &["c"], &["gcc.exe", "clang.exe"], "winget install BrechtSanders.WinLibs.POSIX.UCRT"),
    l("cpp", "C++", &["cpp", "cc", "cxx"], &["g++.exe", "clang++.exe"], "winget install BrechtSanders.WinLibs.POSIX.UCRT"),
    l("csharp", "C# (.NET 10+)", &["cs"], &["dotnet.exe"], "winget install Microsoft.DotNet.SDK.10"),
    l("java", "Java 11+", &["java"], &["java.exe"], "winget install EclipseAdoptium.Temurin.21.JDK"),
    l("go", "Go", &["go"], &["go.exe"], "winget install GoLang.Go"),
    l("rust", "Rust", &["rs"], &["rustc.exe"], "winget install Rustlang.Rustup"),
    l("batch", "Batch (cmd)", &["bat", "cmd"], &["cmd.exe"], ""),
];
/// `dotnet run` compiles in the same step, and the first time that takes most of a minute.
pub const BUILDS: u64 = 60;
/// Seconds until it is stopped, when the person gives `secs` to the program.
pub fn allowed(i: usize, secs: u64) -> u64 {
    secs + if LANGUAGES[i].id == "csharp" { BUILDS } else { 0 }
}
pub fn for_file(f: &Path) -> Option<usize> {
    let e = tool::ext(f);
    LANGUAGES.iter().position(|l| l.exts.contains(&e.as_str()))
}

fn find(exe: &str) -> Vec<PathBuf> {
    let sys32 = PathBuf::from(std::env::var_os("SystemRoot").unwrap_or_default()).join("System32");
    match exe {
        "cmd.exe" => return vec![sys32.join(exe)],
        "powershell.exe" => return vec![sys32.join(r"WindowsPowerShell\v1.0").join(exe)],
        _ => {}
    }
    // the Store's python.exe opens the Store instead of running code
    std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default()).filter(|p| p.is_absolute() && !p.to_string_lossy().to_lowercase().contains("windowsapps")).map(|p| p.join(exe)).filter(|p| p.is_file()).collect()
}
/// The biggest major version a program reports: `10.0.100 [C:\...]` by line, or `version "1.8.0"`.
fn major(s: &str) -> u32 {
    s.lines().filter_map(|l| l.split_once("version \"").map_or(l, |x| x.1).trim().split(|c: char| !c.is_ascii_digit()).next()?.parse().ok()).max().unwrap_or(0)
}
fn runtime(i: usize) -> Option<PathBuf> {
    let l = &LANGUAGES[i];
    let asks = |exe: &Path, arg: &str, min: u32| {
        let mut c = proc::for_user(exe);
        c.arg(arg);
        tool::run(c, vec![], Duration::from_secs(8), &AtomicBool::new(false)).is_ok_and(|o| major(&format!("{}\n{}", String::from_utf8_lossy(&o.stdout), o.stderr)) >= min)
    };
    // an old Java first in PATH must not hide a newer one
    l.exes.iter().flat_map(|e| find(e)).find(|exe| match l.id {
        "csharp" => asks(exe, "--list-sdks", 10), // a lone .cs file needs SDK 10
        "java" => asks(exe, "-version", 11),      // a lone .java file needs 11
        _ => true,
    })
}
pub fn runtimes() -> [Option<PathBuf>; 10] {
    let mut v = std::thread::scope(|s| (0..10).map(|i| s.spawn(move || runtime(i))).collect::<Vec<_>>().into_iter().map(|h| h.join().ok().flatten()).collect::<Vec<_>>());
    std::array::from_fn(|i| v[i].take())
}

#[derive(Debug, PartialEq, Clone)]
pub enum End {
    Exit(i32),
    Compile,
    Cancelled,
    Timeout,
    Error(String),
}

pub fn run(i: usize, exe: &Path, code: &str, input: String, limit: Duration, cancel: &AtomicBool, live: &Live) -> (End, Duration) {
    let t = Instant::now();
    (go(i, exe, code, input, limit, cancel, live).unwrap_or_else(|e| match e.as_str() {
        "cancelled" => End::Cancelled,
        "timeout" => End::Timeout,
        _ => End::Error(e),
    }), t.elapsed())
}
fn go(i: usize, exe: &Path, code: &str, input: String, limit: Duration, cancel: &AtomicBool, live: &Live) -> Result<End, String> {
    const CAP: usize = 512 * 1024;
    let l = &LANGUAGES[i];
    let dir = Temp::new()?;
    // Java wants the file named after its public class; Main is what the examples use
    let file = if l.id == "java" { "Main.java".into() } else { format!("main.{}", l.exts[0]) };
    let body = match l.id {
        "powershell" => format!("\u{feff}{code}"), // without the mark, 5.1 reads accents wrong
        // cmd splits words of files without CR, and needs UTF-8 switched on for accents
        "batch" => format!("@chcp 65001 >nul\r\n{}", code.replace("\r\n", "\n").replace('\n', "\r\n")),
        _ => code.into(),
    };
    std::fs::write(dir.0.join(&file), body).map_err(|e| e.to_string())?;
    let command = |exe: &Path, args: &[&str]| {
        let mut c: Command = proc::for_user(exe); // their code, or one they pasted: never as administrator
        c.args(args).current_dir(&dir.0).env("PYTHONIOENCODING", "utf-8").env("DOTNET_CLI_TELEMETRY_OPTOUT", "1").env("DOTNET_NOLOGO", "1");
        c
    };
    let out = dir.0.join("main.exe");
    let compile: Option<&[&str]> = match l.id {
        "c" => Some(&["main.c", "-O1", "-o", "main.exe"]),
        "cpp" => Some(&["main.cpp", "-O1", "-std=c++20", "-o", "main.exe"]),
        "rust" => Some(&["main.rs", "-O", "-o", "main.exe"]),
        "go" => Some(&["build", "-o", "main.exe", "main.go"]),
        _ => None,
    };
    if let Some(a) = compile {
        // the time limit is for the program, not for the compiler
        let code = tool::run_live(command(exe, a), vec![], Duration::from_secs(180), cancel, CAP, live)?;
        if code != Some(0) || !out.exists() {
            return Ok(End::Compile);
        }
        live.iter().for_each(|b| b.lock().unwrap_or_else(|e| e.into_inner()).clear()); // warnings
    }
    let c = match l.id {
        "python" if exe.ends_with("py.exe") => command(exe, &["-3", "-u", &file]),
        "python" => command(exe, &["-u", &file]),
        "powershell" => command(exe, &["-NoLogo", "-NoProfile", "-NonInteractive", "-ExecutionPolicy", "Bypass", "-Command", r"[Console]::OutputEncoding = [Text.UTF8Encoding]::new($false); & .\main.ps1; exit $LASTEXITCODE"]),
        "csharp" => command(exe, &["run", &file]),
        "batch" => command(exe, &["/d", "/c", r".\main.bat"]),
        "java" => command(exe, &["-Dfile.encoding=UTF-8", "-Dstdout.encoding=UTF-8", "-Dstderr.encoding=UTF-8", "-Dstdin.encoding=UTF-8", &file]),
        "javascript" => command(exe, &[&file]),
        _ => command(&out, &[]),
    };
    Ok(End::Exit(tool::run_live(c, input.into_bytes(), limit, cancel, CAP, live)?.unwrap_or(-1)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::examples::EXAMPLES;
    fn once(i: usize, exe: &Path, code: &str, input: &str, secs: u64) -> (End, String, String) {
        let live = Live::default();
        let r = run(i, exe, code, input.into(), Duration::from_secs(secs), &AtomicBool::new(false), &live).0;
        let text = |n: usize| String::from_utf8_lossy(&live[n].lock().unwrap()).into_owned();
        (r, text(0), text(1))
    }
    #[test]
    fn examples_run_in_every_installed_language() {
        let found = runtimes();
        for (i, l) in LANGUAGES.iter().enumerate() {
            assert_eq!(l.id, EXAMPLES[i].0);
            let Some(exe) = &found[i] else {
                println!("{}: not installed", l.id);
                continue;
            };
            for (n, code) in EXAMPLES[i].1.iter().enumerate() {
                let (end, out, err) = once(i, exe, code, if l.id == "c" { "2 3\n" } else { "Zoé\n" }, 90);
                assert_eq!(end, End::Exit(0), "{} {n}: {out}{err}", l.id);
                let want = match (n, l.id) {
                    (0, _) => "Olá, mundo!",
                    (1, "c") => "2 + 3 = 5",
                    (1, _) => "Olá, Zo",
                    (_, "cpp") => "Soma: 29",
                    _ => "7 x 10 = 70",
                };
                assert!(out.contains(want), "{} {n}: {out:?}{err}", l.id);
            }
            println!("{}: ok", l.id);
        }
        assert_eq!((allowed(5, 10), allowed(0, 10)), (10 + BUILDS, 10));
        let ps = found[2].as_deref().unwrap();
        assert_eq!(once(2, ps, "while(1){}", "", 2).0, End::Timeout);
        assert_eq!(once(9, found[9].as_deref().unwrap(), "exit /b 7", "", 9).0, End::Exit(7));
        assert_eq!((major("8.0.1 [x]\n10.0.100 [y]"), major("java version \"1.8.0\""), major("")), (10, 1, 0));
    }
}
