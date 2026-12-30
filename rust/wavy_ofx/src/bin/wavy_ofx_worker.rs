//! A plug-in host process for the tests: what Wavy-Flo's own main does when
//! started with --ofx-worker, and nothing else.

fn main() {
    let args: Vec<String> = std::env::args().collect();
    std::process::exit(wavy_ofx::worker_main(&args));
}
