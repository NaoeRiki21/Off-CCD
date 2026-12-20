fn main() {
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        let mut res = winresource::WindowsResource::new();
        res.set_icon("logo.ico");
        // Cargo forwards `rustc-link-arg-bin` to `[[bin]]` unit-test harnesses as well,
        // so only embed the UAC `requireAdministrator` manifest for release builds.
        if std::env::var("PROFILE").as_deref() == Ok("release") {
            res.set_manifest_file("app.manifest");
        }
        res.set("ProductName", "Off-CCD");
        res.set("FileDescription", "Off-CCD CPU Affinity Manager");
        res.set("FileVersion", concat!(env!("CARGO_PKG_VERSION"), ".0"));
        res.set("ProductVersion", concat!(env!("CARGO_PKG_VERSION"), ".0"));
        res.compile_for("Off-CCD")
            .expect("failed to compile Windows resources");
    }
    println!("cargo:rerun-if-changed=logo.ico");
    println!("cargo:rerun-if-changed=app.manifest");
}
