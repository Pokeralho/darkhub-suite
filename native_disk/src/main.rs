//! Command-line shell of the disk engine: JSON on stdout, `cancel` on stdin. See `lib.rs`.
use std::io::BufRead;

fn main() {
    let argv: Vec<String> = std::env::args().skip(1).collect();
    // EOF is ignored: stdin may simply be closed.
    std::thread::spawn(|| {
        for line in std::io::stdin().lock().lines() {
            match line {
                Ok(l) if l.trim().eq_ignore_ascii_case("cancel") => disk_core::request_cancel(),
                Ok(_) => {}
                Err(_) => break,
            }
        }
    });
    let (code, out) = disk_core::execute(&argv, std::sync::Arc::new(disk_core::emit));
    disk_core::emit(&out);
    std::process::exit(code);
}
