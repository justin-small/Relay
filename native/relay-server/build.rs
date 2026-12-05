//! libwebrtc (the remote intercom's audio, through `relay-module-intercom_remote`) keeps Objective-C categories in its static library: without this
//! the macOS linker leaves them out and the program fails as soon as it makes a connection.

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("macos") {
        println!("cargo:rustc-link-arg=-ObjC");
    }
}
