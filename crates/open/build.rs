fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    // The DLLs this imports come from System32 only, never from the folder it's in.
    if std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc") {
        println!("cargo:rustc-link-arg-bins=/DEPENDENTLOADFLAG:0x800");
    }
}
