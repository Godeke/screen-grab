fn main() {
    println!("cargo:rerun-if-changed=app.manifest");
    #[cfg(target_os = "windows")]
    {
        let manifest_path = std::path::Path::new("app.manifest")
            .canonicalize()
            .expect("app.manifest not found");
        println!("cargo:rustc-link-arg-bins=/MANIFEST:EMBED");
        println!(
            "cargo:rustc-link-arg-bins=/MANIFESTINPUT:{}",
            manifest_path.display()
        );
    }
}
