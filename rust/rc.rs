// Compiles Windows resources (icon, manifest, version) with the Windows SDK's
// rc.exe and links them into a crate's programs. Shared by build scripts
// (include!), as Qt's build compiles wavy-flo.rc and setup.rc.

/// rc.exe: RC when set, else the newest Windows SDK's.
fn find_rc() -> Option<std::path::PathBuf> {
    if let Some(rc) = std::env::var_os("RC") {
        return Some(rc.into());
    }
    let kits = std::path::PathBuf::from(std::env::var_os("ProgramFiles(x86)")?).join("Windows Kits/10/bin");
    let mut versions: Vec<std::path::PathBuf> = std::fs::read_dir(kits).ok()?.flatten().map(|e| e.path()).filter(|p| p.join("x64/rc.exe").is_file()).collect();
    versions.sort();
    versions.pop().map(|v| v.join("x64/rc.exe"))
}

/// The resource script `script` (absolute paths, numbers for every constant:
/// no headers are included) compiled and linked into the crate's programs.
/// Without rc.exe the programs are built without the resources, with a
/// warning.
fn link_resources(name: &str, script: &str) -> bool {
    let out = std::path::PathBuf::from(std::env::var_os("OUT_DIR").expect("OUT_DIR"));
    let rc_file = out.join(format!("{name}.rc"));
    let res_file = out.join(format!("{name}.res"));
    if std::fs::write(&rc_file, script).is_err() {
        return false;
    }
    let done = find_rc().and_then(|rc| std::process::Command::new(rc).arg("/nologo").arg("/fo").arg(&res_file).arg(&rc_file).status().ok());
    if done.is_some_and(|s| s.success()) {
        println!("cargo:rustc-link-arg-bins={}", res_file.display());
        true
    } else {
        println!("cargo:warning=rc.exe not found or failed: built without the icon and other resources");
        false
    }
}

/// A path as a resource script takes it.
fn rc_path(p: &std::path::Path) -> String {
    p.to_string_lossy().replace('\\', "/")
}
