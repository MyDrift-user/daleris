fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=assets/icon.ico");
    println!("cargo:rerun-if-changed=assets/icon-tabs.ico");
    println!("cargo:rerun-if-changed=assets/nightly");
    println!("cargo:rerun-if-env-changed=DALERIS_NIGHTLY");
    embed_icon();
    // The DLLs the program imports come from System32 only, never from its own folder, which for the portable program
    // can be Downloads, where anything can be put next to it. OpenGL is the exception: glutin loads it by name when the
    // window opens, the usual way, so a Mesa opengl32.dll next to the program (as in the test VM) is still the one used.
    // Its import is put off until then, as otherwise the loader would take System32's before glutin asks.
    if std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc") {
        println!("cargo:rustc-link-arg-bins=/DEPENDENTLOADFLAG:0x800");
        println!("cargo:rustc-link-arg-bins=/DELAYLOAD:opengl32.dll");
        println!("cargo:rustc-link-arg-bins=delayimp.lib");
    }
    // The self-contained MinGW toolchain has no libshlwapi.a, which a dependency
    // (webbrowser) links against. GNU ld can link straight against a DLL, so give it
    // a private copy of the system's shlwapi.dll to resolve the import from.
    if std::env::var("CARGO_CFG_TARGET_ENV").as_deref() != Ok("gnu") {
        return;
    }
    let out = std::env::var("OUT_DIR").unwrap();
    let root = std::env::var("SystemRoot").unwrap_or_else(|_| "C:\\Windows".into());
    let src = std::path::Path::new(&root).join("System32").join("shlwapi.dll");
    let dst = std::path::Path::new(&out).join("shlwapi.dll");
    if std::fs::copy(&src, &dst).is_ok() {
        println!("cargo:rustc-link-search=native={out}");
    }
}

/// Icon and version details of the .exe. Without a resource compiler the program still
/// builds, just without them.
#[cfg(windows)]
fn embed_icon() {
    let mut res = winresource::WindowsResource::new();
    // 1 is the program's icon, 2 the other one people can choose: see shell.rs
    // a nightly build has its own, see crates/integration/src/app.rs, and its number, which the MSI needs to go up too
    let nightly = std::env::var("DALERIS_NIGHTLY").ok().filter(|v| !v.is_empty());
    let (name, icons) = if nightly.is_some() { ("Daleris Nightly", "assets/nightly") } else { ("Daleris", "assets") };
    res.set_icon_with_id(&format!("{icons}/icon.ico"), "1").set_icon_with_id(&format!("{icons}/icon-tabs.ico"), "2").set("ProductName", name).set("FileDescription", name);
    if let Some(v) = nightly {
        let number = v.split('.').fold(0, |n, part| n << 16 | part.parse::<u64>().expect("DALERIS_NIGHTLY is a version such as 26.12.2903")) << 16;
        res.set_version_info(winresource::VersionInfo::FILEVERSION, number).set_version_info(winresource::VersionInfo::PRODUCTVERSION, number);
        res.set("FileVersion", &v).set("ProductVersion", &v);
    }
    if let Err(e) = res.compile() {
        println!("cargo:warning=building without the embedded icon: {e}");
    }
}

#[cfg(not(windows))]
fn embed_icon() {}
