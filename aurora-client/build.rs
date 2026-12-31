//! 在 Windows MSVC release 构建中为 `aurora-client.exe` 嵌入管理员 UAC 清单。
//! 离线文档嵌入已迁至 `crates/aurora-ui/build.rs`。

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows")
        && std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc")
        && std::env::var("PROFILE").as_deref() == Ok("release")
    {
        println!("cargo:rustc-link-arg-bin=aurora-client=/MANIFEST:EMBED");
        println!(
            "cargo:rustc-link-arg-bin=aurora-client=/MANIFESTUAC:level='requireAdministrator' uiAccess='false'"
        );
    }
}
