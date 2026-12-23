#[cfg(windows)]
fn main() {
    use std::path::PathBuf;

    println!("cargo::rerun-if-changed=build.rs");
    println!("cargo::rerun-if-env-changed=CARGO_PKG_VERSION");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }

    let manifest_dir =
        PathBuf::from(std::env::var_os("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR"));
    let icon = manifest_dir.join("../../packaging/windows/omamic.ico");
    println!("cargo::rerun-if-changed={}", icon.display());

    let version = std::env::var("CARGO_PKG_VERSION").expect("CARGO_PKG_VERSION");
    let mut numeric_parts = version.split('.');
    let file_version = format!(
        "{}.{}.{}.0",
        numeric_parts.next().unwrap_or("0"),
        numeric_parts.next().unwrap_or("0"),
        numeric_parts
            .next()
            .unwrap_or("0")
            .split(['-', '+'])
            .next()
            .unwrap_or("0")
    );

    let mut resource = winresource::WindowsResource::new();
    resource.set_icon(&icon.to_string_lossy());
    resource.set("ProductName", "omamic");
    resource.set("FileDescription", "omamic desktop agent");
    resource.set("CompanyName", "omamic contributors");
    resource.set(
        "LegalCopyright",
        "Copyright (c) omamic contributors (GPL-3.0-or-later)",
    );
    resource.set("FileVersion", &file_version);
    resource.set("ProductVersion", &version);
    resource
        .compile()
        .expect("embed Windows version and icon resources");
}

#[cfg(not(windows))]
fn main() {
    println!("cargo::rerun-if-changed=build.rs");
}
