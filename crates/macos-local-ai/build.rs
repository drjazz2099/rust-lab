use std::env;
use std::path::PathBuf;
use std::process::Command;

fn main() {
    println!("cargo:rerun-if-changed=native/apple_nl.m");

    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("macos") {
        return;
    }

    let out_dir = PathBuf::from(env::var("OUT_DIR").expect("OUT_DIR must be set"));
    let obj_path = out_dir.join("apple_nl.o");
    let lib_path = out_dir.join("libapple_nl.a");

    let status = Command::new("clang")
        .args([
            "-c",
            "-fobjc-arc",
            "-O2",
            "native/apple_nl.m",
            "-o",
            obj_path.to_str().expect("valid UTF-8 path"),
        ])
        .status()
        .expect("failed to run clang for Objective-C shim");
    assert!(status.success(), "clang failed compiling native/apple_nl.m");

    let ar_status = Command::new("ar")
        .args([
            "rcs",
            lib_path.to_str().expect("valid UTF-8 path"),
            obj_path.to_str().expect("valid UTF-8 path"),
        ])
        .status()
        .expect("failed to run ar");
    assert!(ar_status.success(), "ar failed archiving libapple_nl.a");

    println!("cargo:rustc-link-search=native={}", out_dir.display());
    println!("cargo:rustc-link-lib=static=apple_nl");
    println!("cargo:rustc-link-lib=framework=Foundation");
    println!("cargo:rustc-link-lib=framework=NaturalLanguage");
}
