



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
