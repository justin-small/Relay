//! libwebrtc's Objective-C categories are only linked on a Mac when asked for (`-ObjC`); without it the first peer connection crashes.
fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("macos") {
        println!("cargo:rustc-link-arg=-ObjC");
    }
}
