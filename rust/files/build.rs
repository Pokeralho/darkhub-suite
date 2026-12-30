fn main() {
    println!("cargo:rerun-if-changed=files.ico");
    println!("cargo:rerun-if-changed=DarkHubFiles.manifest");
    let mut r = winresource::WindowsResource::new();
    r.set_manifest_file("DarkHubFiles.manifest");
    r.set_icon("files.ico").set("ProductName", "DarkHub Suite").set("FileDescription", "DarkHub Files");
    r.compile().expect("the program icon is embedded");
}
