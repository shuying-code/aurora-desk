//! 把本仓库 `docs/` 下的用户操作手册与部署文档嵌入 UI 库，
//! 让「帮助」页可以完全离线查看。

use std::path::Path; // 引入模块 std::path::Path

fn main() { // 定义函数 main
    println!("cargo:rerun-if-changed=build.rs"); // 输出控制台信息
    let manifest_dir = env!("CARGO_MANIFEST_DIR"); // 绑定变量 manifest_dir
    let docs_dir = Path::new(manifest_dir).join("..").join("..").join("docs"); // 绑定变量 docs_dir

    let mut code = String::from("// 由 build.rs 生成：内嵌的 docs/*.md 内容。\n");
    for (file, const_name) in [ // 遍历循环
        ("USER_GUIDE.md", "DOC_USER_GUIDE"), // 执行语句
        ("DEPLOYMENT.md", "DOC_DEPLOYMENT"), // 执行语句
    ] { // 执行语句
        let path = docs_dir.join(file); // 绑定变量 path
        println!("cargo:rerun-if-changed={}", path.display()); // 输出控制台信息
        let text = std::fs::read_to_string(&path) // 绑定变量 text
            .unwrap_or_else(|error| panic!("docs/{file} 必须存在以便嵌入: {error}")); // 调用方法 unwrap_or_else
        code.push_str(&format!("pub const {const_name}: &str = {:?};\n", text)); // 赋值 code.push_str(&format...
    } // 结束代码块

    let out_dir = std::env::var("OUT_DIR").expect("OUT_DIR"); // 绑定变量 out_dir
    std::fs::write(Path::new(&out_dir).join("embedded_docs.rs"), code) // 字段/参数 std
        .expect("写入 embedded_docs.rs 失败"); // 提取结果值
} // 结束代码块
