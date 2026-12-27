fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows")
        && std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc")
        && std::env::var("PROFILE").as_deref() == Ok("release")
    {
        println!("cargo:rustc-link-arg-bin=aurora-host=/MANIFEST:EMBED");
        println!(
            "cargo:rustc-link-arg-bin=aurora-host=/MANIFESTUAC:level='requireAdministrator' uiAccess='false'"
        );
    }
}
