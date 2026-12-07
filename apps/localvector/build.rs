//! Windows only: embed the app icon and version info (VERSIONINFO) into `localvector.exe`.
//!
//! On every other target this does nothing. A missing resource compiler is a warning, so a
//! cross-compile from macOS or Linux still links, unless `LOCALVECTOR_REQUIRE_WINRES=1` turns it into
//! an error (for release builds).

fn main() -> Result<(), String> {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=../../assets/app-icon/localvector.ico");
    println!("cargo:rerun-if-env-changed=LOCALVECTOR_REQUIRE_WINRES");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return Ok(());
    }
    let mut res = winresource::WindowsResource::new();
    res.set_icon("../../assets/app-icon/localvector.ico")
        .set("ProductName", "Local Vector")
        .set("FileDescription", "Local Vector vector illustration editor")
        .set("CompanyName", "Styx Studios")
        .set("LegalCopyright", "Copyright (c) the Local Vector authors. MIT OR Apache-2.0.")
        .set("OriginalFilename", "localvector.exe")
        .set("InternalName", "localvector");
    if let Err(e) = res.compile() {
        if std::env::var_os("LOCALVECTOR_REQUIRE_WINRES").is_some() {
            return Err(format!("embedding Windows resources failed: {e}"));
        }
        println!("cargo:warning=localvector.exe built without icon/version resources: {e}");
    }
    Ok(())
}
