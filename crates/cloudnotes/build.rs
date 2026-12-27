fn main() {
    println!("cargo:rerun-if-changed=assets/app.ico");

    #[cfg(target_os = "windows")]
    {
        let manifest_dir =
            std::path::PathBuf::from(std::env::var_os("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR"));
        let out_dir = std::path::PathBuf::from(std::env::var_os("OUT_DIR").expect("OUT_DIR"));
        let icon = manifest_dir.join("assets").join("app.ico");
        let rc = out_dir.join("app.rc");
        // Resource id 1: GPUI's Windows backend loads the window/taskbar icon
        // with LoadImageW(module, MAKEINTRESOURCE(1), IMAGE_ICON, ...).
        let icon_path = icon.display().to_string().replace('\\', "\\\\");
        std::fs::write(&rc, format!("1 ICON \"{icon_path}\"\n")).expect("write app.rc");
        embed_resource::compile(&rc, embed_resource::NONE)
            .manifest_optional()
            .expect("embed app icon resource");
    }
}
