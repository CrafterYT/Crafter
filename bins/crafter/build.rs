//! Puts the application manifest into `crafter.exe`: sharp text on every screen, long paths.

fn main() {
    println!("cargo:rerun-if-changed=crafter.manifest");
    let folder = std::env::var("CARGO_MANIFEST_DIR").unwrap_or_default();
    println!("cargo:rustc-link-arg-bins=/MANIFEST:EMBED");
    println!("cargo:rustc-link-arg-bins=/MANIFESTINPUT:{folder}\\crafter.manifest");
}
