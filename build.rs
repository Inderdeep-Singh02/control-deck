fn main() {
    println!("cargo:rerun-if-changed=assets/icon.ico");
    #[cfg(windows)]
    if std::env::var("CARGO_CFG_TARGET_OS").is_ok_and(|system| system == "windows") {
        // The icon and name Windows shows in Explorer, the taskbar and Task Manager.
        let mut res = winresource::WindowsResource::new();
        res.set_icon("assets/icon.ico");
        res.set("FileDescription", "Sidelap");
        res.set("ProductName", "Sidelap");
        res.compile().expect("failed to embed icon");
        // Windows' own libraries only from Windows' own folder, not from where the program happens to lie.
        println!("cargo:rustc-link-arg-bins=/DEPENDENTLOADFLAG:0x800");
        // These bring in others without saying so. They come later, when `main` has seen to that for all.
        for late in ["dxgi.dll", "opengl32.dll", "secur32.dll"] {
            println!("cargo:rustc-link-arg-bins=/DELAYLOAD:{late}");
        }
        println!("cargo:rustc-link-arg-bins=delayimp.lib");
    }
}
