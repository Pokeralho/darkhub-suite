//! DarkHub.SysOps.exe: one JSON request on stdin, one JSON response on stdout, then exit.
//!
//! Request:  { "v": 1, "dryRun": false, "ops": [ { "op": "reg.read" | "reg.set" | "reg.deleteValue" | "reg.deleteKey"
//!             | "reg.deleteKeyIfEmpty", "key": "HKLM\\...", "name": "...", "type": "REG_DWORD", "data": ... }, ... ] }
//! Response: { "v": 1, "ok": true, "results": [ ... one per op, same order ... ] }
//!
//! There is deliberately no "run a command" op: the helper only knows a closed list of operations, and every key and
//! value is validated here again (the JS side validates first). `dryRun` validates the writes without touching the
//! registry (used by the catalog test). `--version` prints the protocol version.

use serde_json::json;
use std::io::{Read, Write};
use sysops_core::{handle, MAX_INPUT, PROTOCOL};

fn main() {
    if std::env::args().any(|a| a == "--version") {
        println!("{{\"v\":{PROTOCOL},\"name\":\"DarkHub.SysOps\",\"version\":\"{}\"}}", env!("CARGO_PKG_VERSION"));
        return;
    }
    let mut input = String::new();
    let out = match std::io::stdin().take(MAX_INPUT).read_to_string(&mut input) {
        Ok(_) => handle(input.trim_start_matches('\u{feff}')),
        Err(e) => json!({ "v": PROTOCOL, "ok": false, "error": format!("cannot read stdin: {e}") }),
    };
    let mut stdout = std::io::stdout().lock();
    let _ = writeln!(stdout, "{out}");
    let _ = stdout.flush();
}
