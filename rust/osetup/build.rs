fn main() {
    // read whole into memory: it goes on, and says what happened, when the pendrive comes out
    println!("cargo:rustc-link-arg-bins=/SWAPRUN:CD");
    println!("cargo:rerun-if-changed=../../build/icon.ico");
    let mut r = winresource::WindowsResource::new();
    r.set_icon("../../build/icon.ico").set("ProductName", "DarkOS").set("FileDescription", "DarkOS Setup");
    r.compile().expect("the program icon is embedded");
}
