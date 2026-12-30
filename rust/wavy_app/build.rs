// The laptop's own graphics card rather than the one inside the processor,
// for OpenGL: the drivers look for these two numbers among what the program
// exports, as Wavy-Flo.exe has them (main.cpp's NvOptimusEnablement).
// And the program's icon (resources/wavy-flo.rc): named IDI_ICON1, as
// wavy-flo.rc names it.
include!("../rc.rs");

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=../rc.rs");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        println!("cargo:rustc-link-arg-bins=/EXPORT:NvOptimusEnablement,DATA");
        println!("cargo:rustc-link-arg-bins=/EXPORT:AmdPowerXpressRequestHighPerformance,DATA");
        // What an effect pack's panic is told to (crash.rs).
        println!("cargo:rustc-link-arg-bins=/EXPORT:WavyReportPanic");
        let icon = std::path::Path::new(&std::env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR")).join("../../resources/wavy-flo.ico");
        println!("cargo:rerun-if-changed={}", icon.display());
        link_resources("wavy-flo", &format!("IDI_ICON1 ICON DISCARDABLE \"{}\"\n", rc_path(&icon)));
    }
}
