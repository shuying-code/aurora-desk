//! 在 Windows MSVC release 构建中为 `aurora-client.exe` 嵌入管理员 UAC 清单。
//! 离线文档嵌入已迁至 `crates/aurora-ui/build.rs`。

fn main() { // 定义函数 main
    println!("cargo:rerun-if-changed=build.rs"); // 输出控制台信息
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") // 条件判断
        && std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc") // 执行语句
        && std::env::var("PROFILE").as_deref() == Ok("release") // 执行语句
    { // 开始代码块
        println!("cargo:rustc-link-arg-bin=aurora-client=/MANIFEST:EMBED"); // 输出控制台信息
        println!( // 输出控制台信息
            "cargo:rustc-link-arg-bin=aurora-client=/MANIFESTUAC:level='requireAdministrator' uiAccess='false'" // 执行语句
        ); // 执行语句
    } // 结束代码块
} // 结束代码块
