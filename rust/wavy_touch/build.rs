// An iPad gives a program's first thread a stack of 1 MB, an eighth of a Mac's: the
// program's window is worked out on it. This says how large it is to be.
fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("ios") {
        println!("cargo:rustc-link-arg-bins=-Wl,-stack_size,0x1000000");
    }
}
