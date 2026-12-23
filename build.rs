// Puts the icon into the exe (Explorer, taskbar, Start menu).
fn main() {
    println!("cargo:rerun-if-changed=assets/claude-everywhere.ico");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        let mut res = winresource::WindowsResource::new();
        res.set_icon("assets/claude-everywhere.ico");
        res.compile().expect("cannot embed the icon");
    }
}
