//! 静态资源与 PWA 控制器（对应 Java Spring `@Controller`）。

use axum::{ // 引入模块 axum::
    http::{header, HeaderMap, HeaderValue, StatusCode}, // 字段/参数 http
    middleware::Next, // 字段/参数 middleware
    response::{Html, IntoResponse, Response}, // 字段/参数 response
}; // 结束代码块

const ADMIN_HTML: &str = include_str!("../../assets/admin.html"); // 定义常量 ADMIN_HTML
const ADMIN_JS: &str = include_str!("../../assets/admin.js"); // 定义常量 ADMIN_JS
const APP_HTML: &str = include_str!("../../assets/app.html"); // 定义常量 APP_HTML
const APP_JS: &str = include_str!("../../assets/app.js"); // 定义常量 APP_JS
const APP_CSS: &str = include_str!("../../assets/app.css"); // 定义常量 APP_CSS
const WEB_CORE_WASM: &[u8] = include_bytes!("../../assets/aurora_core.wasm"); // 定义常量 WEB_CORE_WASM
const APP_MANIFEST: &str = include_str!("../../assets/manifest.webmanifest"); // 定义常量 APP_MANIFEST
const SERVICE_WORKER_JS: &str = include_str!("../../assets/sw.js"); // 定义常量 SERVICE_WORKER_JS
const ICON_192: &[u8] = include_bytes!("../../assets/icons/icon-192.png"); // 定义常量 ICON_192
const ICON_512: &[u8] = include_bytes!("../../assets/icons/icon-512.png"); // 定义常量 ICON_512
const ICON_MASKABLE_512: &[u8] = include_bytes!("../../assets/icons/icon-maskable-512.png"); // 定义常量 ICON_MASKABLE_512
const APPLE_TOUCH_ICON: &[u8] = include_bytes!("../../assets/icons/apple-touch-icon-180.png"); // 定义常量 APPLE_TOUCH_ICON

pub async fn admin_page() -> Response { // 定义公开异步函数 admin_page
    html_response(ADMIN_HTML) // 调用 html_response
} // 结束代码块

pub async fn browser_app() -> Response { // 定义公开异步函数 browser_app
    html_response(APP_HTML) // 调用 html_response
} // 结束代码块

fn html_response(body: &'static str) -> Response { // 定义函数 html_response
    let mut response = Html(body).into_response(); // 声明可变变量 response
    response // 执行语句
        .headers_mut() // 调用方法 headers_mut
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store")); // 插入键值元素
    response // 执行语句
} // 结束代码块

pub async fn security_headers(request: axum::extract::Request, next: Next) -> Response { // 定义公开异步函数 security_headers
    let mut response = next.run(request).await; // 声明可变变量 response
    let headers = response.headers_mut(); // 绑定变量 headers
    headers.insert( // 执行语句
        "content-security-policy", // 执行语句
        HeaderValue::from_static( // 执行语句
            "default-src 'self'; img-src 'self' data: blob:; script-src 'self' 'wasm-unsafe-eval'; \
             style-src 'self'; connect-src 'self' ws: wss:; object-src 'none'; \
             frame-ancestors 'none'; base-uri 'none'; form-action 'self'", // 执行语句
        ), // 结束代码块
    ); // 执行语句
    headers.insert("x-frame-options", HeaderValue::from_static("DENY")); // 执行语句
    headers.insert( // 执行语句
        header::X_CONTENT_TYPE_OPTIONS, // 字段/参数 header
        HeaderValue::from_static("nosniff"), // 执行语句
    ); // 执行语句
    headers.insert( // 执行语句
        header::REFERRER_POLICY, // 字段/参数 header
        HeaderValue::from_static("no-referrer"), // 执行语句
    ); // 执行语句
    headers.insert( // 执行语句
        "permissions-policy", // 执行语句
        HeaderValue::from_static("camera=(), microphone=(), geolocation=(), payment=(), usb=()"), // 执行语句
    ); // 执行语句
    response // 执行语句
} // 结束代码块

pub async fn asset( // 定义公开异步函数 asset
    axum::extract::Path(name): axum::extract::Path<String>, // 字段/参数 axum
) -> Result<Response, StatusCode> { // 执行语句
    let (content_type, body): (&'static str, &'static [u8]) = match name.as_str() { // 解构绑定变量
        "admin.js" => ("application/javascript; charset=utf-8", ADMIN_JS.as_bytes()), // 匹配分支处理
        "app.js" => ("application/javascript; charset=utf-8", APP_JS.as_bytes()), // 匹配分支处理
        "app.css" => ("text/css; charset=utf-8", APP_CSS.as_bytes()), // 匹配分支处理
        "aurora_core.wasm" => ("application/wasm", WEB_CORE_WASM), // 匹配分支处理
        _ => return Err(StatusCode::NOT_FOUND), // 匹配分支处理
    }; // 结束代码块
    Ok(static_response(content_type, body)) // 返回成功结果
} // 结束代码块

pub async fn web_manifest() -> Response { // 定义公开异步函数 web_manifest
    static_response( // 调用 static_response
        "application/manifest+json; charset=utf-8", // 执行语句
        APP_MANIFEST.as_bytes(), // 执行语句
    ) // 结束代码块
} // 结束代码块

pub async fn service_worker() -> Response { // 定义公开异步函数 service_worker
    static_response( // 调用 static_response
        "text/javascript; charset=utf-8", // 执行语句
        SERVICE_WORKER_JS.as_bytes(), // 执行语句
    ) // 结束代码块
} // 结束代码块

pub async fn favicon() -> Response { // 定义公开异步函数 favicon
    static_response("image/png", ICON_192) // 调用 static_response
} // 结束代码块

pub async fn icon( // 定义公开异步函数 icon
    axum::extract::Path(name): axum::extract::Path<String>, // 字段/参数 axum
) -> Result<Response, StatusCode> { // 执行语句
    let body: &'static [u8] = match name.as_str() { // 绑定变量 body
        "icon-192.png" => ICON_192, // 匹配分支处理
        "icon-512.png" => ICON_512, // 匹配分支处理
        "icon-maskable-512.png" => ICON_MASKABLE_512, // 匹配分支处理
        "apple-touch-icon-180.png" => APPLE_TOUCH_ICON, // 匹配分支处理
        _ => return Err(StatusCode::NOT_FOUND), // 匹配分支处理
    }; // 结束代码块
    Ok(static_response("image/png", body)) // 返回成功结果
} // 结束代码块

fn static_response(content_type: &'static str, body: &'static [u8]) -> Response { // 定义函数 static_response
    let mut headers = HeaderMap::new(); // 声明可变变量 headers
    headers.insert(header::CONTENT_TYPE, HeaderValue::from_static(content_type)); // 执行语句
    headers.insert( // 执行语句
        header::CACHE_CONTROL, // 字段/参数 header
        HeaderValue::from_static("no-cache, no-store, must-revalidate"), // 执行语句
    ); // 执行语句
    (headers, body).into_response() // 执行语句
} // 结束代码块
