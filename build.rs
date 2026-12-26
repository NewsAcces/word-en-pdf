fn main() {
    println!("cargo:rerun-if-changed=assets/icone.ico");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        let mut r = winresource::WindowsResource::new();
        r.set_icon("assets/icone.ico")
            .set("ProductName", "Word en PDF")
            .set("FileDescription", "Word en PDF");
        if let Err(e) = r.compile() {
            println!("cargo:warning=icône non intégrée : {e}");
        }
    }
}
