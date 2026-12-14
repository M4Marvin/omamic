// fframes' prebuilt FFmpeg 9.0 binaries were linked against x264 build 163,
// but the system libx264 exports build 165 (only `x264_encoder_open` is
// version-mangled). This shim forwards the old symbol to the new one; the
// x264 handle is opaque and the signature is unchanged, so this is ABI-safe.
fn main() {
    let out = std::env::var("OUT_DIR").unwrap();
    let c = format!("{out}/x264shim.c");
    std::fs::write(
        &c,
        "#include <stdint.h>\n#include <x264.h>\nx264_t *x264_encoder_open_163(x264_param_t *p) { return x264_encoder_open(p); }\n",
    )
    .unwrap();
    let o = format!("{out}/x264shim.o");
    let status = std::process::Command::new("cc")
        .args(["-O1", "-c", &c, "-o", &o])
        .status()
        .expect("cc for x264 shim");
    assert!(status.success(), "x264 shim compile failed");
    println!("cargo:rustc-link-arg={o}");
}
