fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=assets/icon.ico");
    println!("cargo:rerun-if-changed=assets/icon-tabs.ico");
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
    res.set_icon_with_id("assets/icon.ico", "1").set_icon_with_id("assets/icon-tabs.ico", "2").set("ProductName", "Daleris").set("FileDescription", "Daleris");
    if let Err(e) = res.compile() {
        println!("cargo:warning=building without the embedded icon: {e}");
    }
}

#[cfg(not(windows))]
fn embed_icon() {}
