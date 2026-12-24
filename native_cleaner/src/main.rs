//! DarkHub.Cleaner.exe: see lib.rs.
fn main() {
    let argv: Vec<String> = std::env::args().skip(1).collect();
    let (code, out) = cleaner_core::execute(&argv);
    cleaner_core::util::emit(&out);
    std::process::exit(code);
}
