use std::{env, fs, path::{Path, PathBuf}, process::Command};

fn main() {
    println!("cargo::rerun-if-changed=Cargo.toml");
    println!("cargo::rerun-if-changed=media");

    // Arch Linux libx264 ABI shim: ffmpeg-sys-fframes prebuilt references
    // x264_encoder_open_163 while Arch ships libx264.so.165.
    if env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("linux") {
        let out_dir = PathBuf::from(env::var_os("OUT_DIR").expect("OUT_DIR"));
        let shim_c = out_dir.join("x264shim.c");
        let shim_o = out_dir.join("x264shim.o");
        fs::write(
            &shim_c,
            "#include <stdint.h>\n#include <x264.h>\nx264_t *x264_encoder_open_163(x264_param_t *p) { return x264_encoder_open(p); }\n",
        )
        .expect("write x264shim.c");

        let cc = env::var_os("CC").unwrap_or_else(|| "cc".into());
        let status = Command::new(&cc)
            .args(["-O1", "-c"])
            .arg(&shim_c)
            .arg("-o")
            .arg(&shim_o)
            .status()
            .expect("invoke cc for x264shim.c");
        assert!(status.success(), "cc failed compiling x264shim.c");

        println!("cargo:rustc-link-arg={}", shim_o.display());
        println!("cargo:rustc-link-arg=-Wl,--export-dynamic-symbol=x264_encoder_open_163");
        println!("cargo:rustc-link-lib=x264");
    }

    if env::var_os("CARGO_FEATURE_DYNAMIC_LINKING").is_none() {
        return;
    }
    let origin = match env::var("CARGO_CFG_TARGET_OS").as_deref() {
        Ok("macos") => "@loader_path",
        Ok("linux") => "$ORIGIN",
        _ => return,
    };
    if env::var("CARGO_CFG_TARGET_FEATURE")
        .unwrap_or_default()
        .split(',')
        .any(|f| f == "crt-static")
    {
        return;
    }

    let target = env::var("TARGET").unwrap();
    let libdir = Command::new(env::var_os("RUSTC").unwrap())
        .args(["--print", "target-libdir", "--target"])
        .arg(&target)
        .output()
        .expect("run rustc to locate the target's Rust libraries");
    assert!(
        libdir.status.success(),
        "rustc --print target-libdir failed"
    );
    let libdir = String::from_utf8(libdir.stdout).unwrap();
    let libdir = libdir.trim_end();
    let deps = format!("{origin}/deps");
    for dir in [deps.as_str(), origin, libdir] {
        println!("cargo::rustc-link-arg-bins=-Wl,-rpath");
        println!("cargo::rustc-link-arg-bins=-Xlinker");
        println!("cargo::rustc-link-arg-bins={dir}");
    }

    if target == "aarch64-unknown-linux-gnu"
        && env::var("HOST").as_deref() == Ok(target.as_str())
        && env::var_os("RUSTC_LINKER").is_none()
        && !env::var("CARGO_ENCODED_RUSTFLAGS")
            .unwrap_or_default()
            .contains("link")
    {
        let linker_dir = Path::new(libdir).join("../bin/gcc-ld");
        if linker_dir.join("ld.lld").is_file() {
            println!("cargo::rustc-link-arg-bins=-B{}", linker_dir.display());
            println!("cargo::rustc-link-arg-bins=-fuse-ld=lld");
            println!("cargo::rustc-link-arg-bins=-Wl,--threads=1");
        }
    }
}
