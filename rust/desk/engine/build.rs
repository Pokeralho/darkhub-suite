fn main() {
    // the editions of Windows without Media Player ("N") do not have these two: the program has to start there too
    for d in ["mfplat.dll", "mfreadwrite.dll"] {
        println!("cargo:rustc-link-arg-bins=/DELAYLOAD:{d}");
    }
    println!("cargo:rustc-link-arg-bins=delayimp.lib");
    println!("cargo:rerun-if-changed=../../../build/icon.ico");
    println!("cargo:rerun-if-changed=../../app/DarkHub.manifest");
    let mut r = winresource::WindowsResource::new();
    // the one of DarkHub: no administrator, Windows 10 and 11, sharp on every monitor
    r.set_manifest_file("../../app/DarkHub.manifest");
    r.set_icon("../../../build/icon.ico").set("ProductName", "DarkHub Suite").set("FileDescription", "DarkHub Desk");
    r.compile().expect("the program icon is embedded");
}
