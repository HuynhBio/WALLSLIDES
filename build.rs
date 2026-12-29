fn main() {
    println!("cargo:rerun-if-changed=assets/app.manifest");
    let target_os = std::env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
    let target_env = std::env::var("CARGO_CFG_TARGET_ENV").unwrap_or_default();
    if target_os == "windows"
        && target_env == "msvc"
        && let Ok(manifest_dir) = std::env::var("CARGO_MANIFEST_DIR")
    {
        println!("cargo:rustc-link-arg=/MANIFEST:EMBED");
        println!("cargo:rustc-link-arg=/MANIFESTINPUT:{manifest_dir}\\assets\\app.manifest");
    }
}

