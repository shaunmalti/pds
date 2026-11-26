// ONNX Runtime's prebuilt CoreML code calls `__isPlatformVersionAtLeast`,
// which lives in clang's runtime library. Rust links with -nodefaultlibs, so
// add that library explicitly or release builds fail to link on macOS.
fn main() {
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("macos") {
        return;
    }
    let out = std::process::Command::new("clang")
        .arg("-print-resource-dir")
        .output()
        .expect("clang not found; install the Xcode command line tools");
    let dir = String::from_utf8(out.stdout).unwrap();
    let lib = std::path::Path::new(dir.trim()).join("lib/darwin/libclang_rt.osx.a");
    println!("cargo:rustc-link-arg={}", lib.display());
    println!("cargo:rerun-if-changed=build.rs");
}
