fn main() {
    // The icon and name Windows shows in Explorer, the taskbar and Task Manager.
    let mut res = winresource::WindowsResource::new();
    res.set_icon("assets/icon.ico");
    res.set("FileDescription", "Control Deck");
    res.set("ProductName", "Control Deck");
    res.compile().expect("failed to embed icon");
    println!("cargo:rerun-if-changed=assets/icon.ico");
}
