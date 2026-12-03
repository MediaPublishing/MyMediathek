use std::{env, path::PathBuf, process::Command};

fn main() {
    println!("cargo:rerun-if-changed=src/player.m");
    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("macos") {
        return;
    }
    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    let object = out.join("player.o");
    let arch = match env::var("CARGO_CFG_TARGET_ARCH").unwrap().as_str() {
        "aarch64" => "arm64",
        "x86_64" => "x86_64",
        other => panic!("Unsupported macOS architecture {other}"),
    };
    let deployment =
        env::var("MACOSX_DEPLOYMENT_TARGET").unwrap_or_else(|_| "11.0".to_owned());
    let min_flag = format!("-mmacosx-version-min={deployment}");
    assert!(Command::new("xcrun")
        .args([
            "clang",
            "-arch",
            arch,
            &min_flag,
            "-fobjc-arc",
            "-c",
            "src/player.m",
            "-o"
        ])
        .arg(&object)
        .status()
        .unwrap()
        .success());
    assert!(Command::new("ar")
        .arg("crs")
        .arg(out.join("libnative_player.a"))
        .arg(object)
        .status()
        .unwrap()
        .success());
    println!("cargo:rustc-link-search=native={}", out.display());
    println!("cargo:rustc-link-lib=static=native_player");
    for framework in ["AppKit", "AVKit", "AVFoundation", "CoreMedia"] {
        println!("cargo:rustc-link-lib=framework={framework}");
    }
}
