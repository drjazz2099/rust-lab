use std::env;
use std::path::PathBuf;
use std::process::Command;

fn main() {
    println!("cargo:rerun-if-changed=native/apple_speech.m");
    println!("cargo:rerun-if-changed=native/Info.plist");

    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("macos") {
        return;
    }

    let manifest_dir = PathBuf::from(env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR"));
    let out_dir = PathBuf::from(env::var("OUT_DIR").expect("OUT_DIR must be set"));
    let obj_path = out_dir.join("apple_speech.o");
    let lib_path = out_dir.join("libapple_speech.a");
    let plist_path = manifest_dir.join("native/Info.plist");

    let status = Command::new("clang")
        .args([
            "-c",
            "-fobjc-arc",
            "-O2",
            "native/apple_speech.m",
            "-o",
            obj_path.to_str().expect("valid UTF-8 path"),
        ])
        .status()
        .expect("failed to run clang for Apple Speech Objective-C shim");
    assert!(
        status.success(),
        "clang failed compiling native/apple_speech.m"
    );

    let ar_status = Command::new("ar")
        .args([
            "rcs",
            lib_path.to_str().expect("valid UTF-8 path"),
            obj_path.to_str().expect("valid UTF-8 path"),
        ])
        .status()
        .expect("failed to run ar");
    assert!(ar_status.success(), "ar failed archiving libapple_speech.a");

    println!("cargo:rustc-link-search=native={}", out_dir.display());
    println!("cargo:rustc-link-lib=static=apple_speech");
    println!("cargo:rustc-link-lib=framework=Foundation");
    println!("cargo:rustc-link-lib=framework=Speech");

    // Embed Info.plist in the binary so macOS TCC displays proper Microphone & Speech Recognition
    // usage descriptions rather than terminating the process.
    println!(
        "cargo:rustc-link-arg-bin=meeting-tickets=-Wl,-sectcreate,__TEXT,__info_plist,{}",
        plist_path.display()
    );
}
