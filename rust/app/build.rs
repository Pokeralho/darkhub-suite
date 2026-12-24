fn main() {
    println!("cargo:rerun-if-changed=../../build/icon.ico");
    let mut r = winresource::WindowsResource::new();
    r.set_icon("../../build/icon.ico").set("ProductName", "DarkHub Suite").set("FileDescription", "DarkHub");
    r.compile().expect("the program icon is embedded");
}
