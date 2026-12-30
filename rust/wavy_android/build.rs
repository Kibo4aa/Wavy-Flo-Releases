// Newer devices have their memory in pages of 16 KB, and open no library laid out for
// smaller ones; older devices take one laid out for these as well.
fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("android") {
        println!("cargo:rustc-link-arg-examples=-Wl,-z,max-page-size=16384");
        // What no library of the system's has is found out here, not when a device opens it.
        println!("cargo:rustc-link-arg-examples=-Wl,--no-undefined");
    }
}
