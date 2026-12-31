//! 把本仓库 `docs/` 下的用户操作手册与部署文档嵌入 UI 库，
//! 让「帮助」页可以完全离线查看。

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
            .unwrap_or_else(|error| panic!("docs/{file} 必须存在以便嵌入: {error}"));
        code.push_str(&format!("pub const {const_name}: &str = {:?};\n", text));
    }

    let out_dir = std::env::var("OUT_DIR").expect("OUT_DIR");
    std::fs::write(Path::new(&out_dir).join("embedded_docs.rs"), code)
        .expect("写入 embedded_docs.rs 失败");
}
