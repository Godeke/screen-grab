fn main() {
    println!("cargo:rerun-if-changed=app.manifest");
    println!("cargo:rerun-if-changed=assets/screen-grab.ico");

    #[cfg(target_os = "windows")]
    {
        let mut res = winresource::WindowsResource::new();
        res.set_icon("assets/screen-grab.ico");
        res.set_manifest_file("app.manifest");
        res.set("ProductName", "ScreenGrab");
        res.set(
            "FileDescription",
            "ScreenGrab — Fast Native Windows Screen Capture & Editor",
        );
        res.set("LegalCopyright", "Copyright (c) 2026 Godeke");
        res.compile()
            .expect("Failed to compile Windows icon/manifest resource");
    }
}
