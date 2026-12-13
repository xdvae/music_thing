// Gives tunebox.exe its icon on Windows.
fn main() {
    println!("cargo:rerun-if-changed=assets/icon/tunebox.ico");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        let mut res = winresource::WindowsResource::new();
        res.set_icon("assets/icon/tunebox.ico");
        res.set("ProductName", "tunebox");
        res.set("FileDescription", "tunebox music player");
        if let Err(e) = res.compile() {
            println!("cargo:warning=couldn't embed the icon: {e}");
        }
    }
}
