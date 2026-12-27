//! 把仓库 docs/ 下的用户操作手册与部署文档嵌入客户端二进制，
//! 让「帮助」页可以完全离线查看。改动文档后重新构建即可生效。

use std::path::Path;

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    let manifest_dir = env!("CARGO_MANIFEST_DIR");
    let docs_dir = Path::new(manifest_dir).join("..").join("..").join("docs");

    let mut code = String::from("// 由 build.rs 生成：内嵌的 docs/*.md 内容。\n");
    for (file, const_name) in [
        ("USER_GUIDE.md", "DOC_USER_GUIDE"),
        ("DEPLOYMENT.md", "DOC_DEPLOYMENT"),
    ] {
        let path = docs_dir.join(file);
        println!("cargo:rerun-if-changed={}", path.display());
        let text = std::fs::read_to_string(&path)
            .unwrap_or_else(|error| panic!("docs/{file} must exist for embedding: {error}"));
        // Debug 转义生成合法的 Rust 字符串字面量，内容再特殊也不会破坏语法。
        code.push_str(&format!("pub const {const_name}: &str = {:?};\n", text));
    }

    let out_dir = std::env::var("OUT_DIR").expect("OUT_DIR");
    std::fs::write(Path::new(&out_dir).join("embedded_docs.rs"), code)
        .expect("write embedded_docs.rs");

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
