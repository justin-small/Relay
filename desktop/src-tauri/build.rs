fn main() {
    // libwebrtc's Objective-C categories, as relay-server/build.rs does for its own program.
    if std::env::var("CARGO_CFG_TARGET_OS").is_ok_and(|os| os == "macos") {
        println!("cargo:rustc-link-arg=-ObjC");
    }
    tauri_build::build();
}
