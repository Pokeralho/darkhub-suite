//! The program that reads the menus of other programs ends with whoever asked for it: each one that stays is 49 MB.
use std::io::{BufRead, BufReader};
use std::os::windows::process::CommandExt;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

fn ends(k: &mut Child) -> bool {
    let from = Instant::now();
    while from.elapsed() < Duration::from_secs(10) {
        if k.try_wait().unwrap().is_some() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    let _ = k.kill();
    false
}
#[test]
fn a_menu_that_was_left_takes_its_program_along() {
    let data = std::env::temp_dir().join(format!("desk-programs-{}", std::process::id()));
    let run = || Command::new(env!("CARGO_BIN_EXE_DarkHubDesk")).arg("programs").arg("--data").arg(&data).creation_flags(0x0800_0000).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().unwrap();
    // whoever asked is gone while the pieces of other programs are still being read
    for wait in [0, 30, 100] {
        let mut k = run();
        std::thread::sleep(Duration::from_millis(wait));
        drop(k.stdin.take());
        let from = Instant::now();
        assert!(ends(&mut k), "{wait}");
        println!("closed after {wait} ms: gone in {:?}", from.elapsed());
    }
    // the menu was read and is open
    let mut k = run();
    let (way, mut line) = (k.stdin.take(), String::new());
    BufReader::new(k.stdout.take().unwrap()).read_line(&mut line).unwrap();
    assert!(line.starts_with('[') && k.try_wait().unwrap().is_none(), "{line}");
    drop(way);
    assert!(ends(&mut k));
}
