// Setup's icon, manifest and version (tools/setup.rc).
include!("../rc.rs");

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=../rc.rs");
    println!("cargo:rerun-if-changed=setup.manifest");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    let here = std::path::PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR"));
    let icon = here.join("../../resources/wavy-flo.ico");
    println!("cargo:rerun-if-changed={}", icon.display());
    // 24: RT_MANIFEST; the numbers in VERSIONINFO: VOS_NT_WINDOWS32, VFT_APP.
    let script = format!(
        r#"101 ICON "{icon}"
1 24 "{manifest}"

1 VERSIONINFO
FILEVERSION 1,0,0,0
PRODUCTVERSION 1,0,0,0
FILEFLAGSMASK 0x3fL
FILEOS 0x40004L
FILETYPE 0x1L
BEGIN
  BLOCK "StringFileInfo"
  BEGIN
    BLOCK "040904b0"
    BEGIN
      VALUE "CompanyName", "Wavy-Flo"
      VALUE "FileDescription", "Wavy-Flo Setup"
      VALUE "ProductName", "Wavy-Flo"
      VALUE "OriginalFilename", "Wavy-Flo Setup.exe"
    END
  END
  BLOCK "VarFileInfo"
  BEGIN
    VALUE "Translation", 0x409, 1200
  END
END
"#,
        icon = rc_path(&icon),
        manifest = rc_path(&here.join("setup.manifest")),
    );
    if link_resources("setup", &script) {
        // The manifest is in the resources, so the linker adds none.
        println!("cargo:rustc-link-arg-bins=/MANIFEST:NO");
    }
}
