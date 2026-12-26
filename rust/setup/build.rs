fn main() {
    println!("cargo:rerun-if-changed=../../build/icon.ico");
    println!("cargo:rerun-if-changed=../app/DarkHub.manifest");
    let mut manifest = std::fs::read_to_string("../app/DarkHub.manifest").expect("the manifest of the app");
    // a development build only paints pictures, and does it without questions
    if std::env::var("PROFILE").as_deref() == Ok("release") {
        let asks = manifest.replace(r#"level="asInvoker""#, r#"level="requireAdministrator""#);
        assert_ne!(asks, manifest);
        manifest = asks;
    }
    let mut r = winresource::WindowsResource::new();
    r.set_manifest(&manifest);
    r.set_icon("../../build/icon.ico").set("ProductName", "DarkHub Suite").set("FileDescription", "DarkHub Setup");
    r.compile().expect("the program icon is embedded");
    // it runs as administrator from the folder of downloads: a library left there by somebody else is not loaded
    println!("cargo:rustc-link-arg-bins=/DEPENDENTLOADFLAG:0x800");
}
