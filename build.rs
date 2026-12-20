fn main() {
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        let mut res = winresource::WindowsResource::new();
        res.set_icon("logo.ico");
        res.set_manifest_file("app.manifest");
        res.set("ProductName", "Off-CCD");
        res.set("FileDescription", "Off-CCD CPU Affinity Manager");
        res.set("FileVersion", "2.0.0.0");
        res.set("ProductVersion", "2.0.0.0");
        res.compile().expect("failed to compile Windows resources");
    }
    println!("cargo:rerun-if-changed=logo.ico");
    println!("cargo:rerun-if-changed=app.manifest");
}
