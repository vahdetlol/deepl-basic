fn main() {
    println!("cargo:rerun-if-changed=assets/logo.ico");
    if std::env::var_os("CARGO_CFG_WINDOWS").is_some() {
        let mut res = winresource::WindowsResource::new();
        res.set_icon("assets/logo.ico");
        res.set("ProductName", "DeepL Basic");
        res.set("FileDescription", "DeepL Basic");
        res.compile()
            .expect("failed to embed Windows executable icon resource");
    }
}
