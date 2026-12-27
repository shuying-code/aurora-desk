//! 静态资源与 PWA 控制器（对应 Java Spring `@Controller`）。

use axum::{
    http::{header, HeaderMap, HeaderValue, StatusCode},
    middleware::Next,
    response::{Html, IntoResponse, Response},
};

const ADMIN_HTML: &str = include_str!("../../assets/admin.html");
const ADMIN_JS: &str = include_str!("../../assets/admin.js");
const APP_HTML: &str = include_str!("../../assets/app.html");
const APP_JS: &str = include_str!("../../assets/app.js");
const APP_CSS: &str = include_str!("../../assets/app.css");
const WEB_CORE_WASM: &[u8] = include_bytes!("../../assets/aurora_core.wasm");
const APP_MANIFEST: &str = include_str!("../../assets/manifest.webmanifest");
const SERVICE_WORKER_JS: &str = include_str!("../../assets/sw.js");
const ICON_192: &[u8] = include_bytes!("../../assets/icons/icon-192.png");
const ICON_512: &[u8] = include_bytes!("../../assets/icons/icon-512.png");
const ICON_MASKABLE_512: &[u8] = include_bytes!("../../assets/icons/icon-maskable-512.png");
const APPLE_TOUCH_ICON: &[u8] = include_bytes!("../../assets/icons/apple-touch-icon-180.png");

pub async fn admin_page() -> Response {
    html_response(ADMIN_HTML)
}

pub async fn browser_app() -> Response {
    html_response(APP_HTML)
}

fn html_response(body: &'static str) -> Response {
    let mut response = Html(body).into_response();
    response
        .headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    response
}

pub async fn security_headers(request: axum::extract::Request, next: Next) -> Response {
    let mut response = next.run(request).await;
    let headers = response.headers_mut();
    headers.insert(
        "content-security-policy",
        HeaderValue::from_static(
            "default-src 'self'; img-src 'self' data: blob:; script-src 'self' 'wasm-unsafe-eval'; \
             style-src 'self'; connect-src 'self' ws: wss:; object-src 'none'; \
             frame-ancestors 'none'; base-uri 'none'; form-action 'self'",
        ),
    );
    headers.insert("x-frame-options", HeaderValue::from_static("DENY"));
    headers.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    headers.insert(
        header::REFERRER_POLICY,
        HeaderValue::from_static("no-referrer"),
    );
    headers.insert(
        "permissions-policy",
        HeaderValue::from_static("camera=(), microphone=(), geolocation=(), payment=(), usb=()"),
    );
    response
}

pub async fn asset(
    axum::extract::Path(name): axum::extract::Path<String>,
) -> Result<Response, StatusCode> {
    let (content_type, body): (&'static str, &'static [u8]) = match name.as_str() {
        "admin.js" => ("application/javascript; charset=utf-8", ADMIN_JS.as_bytes()),
        "app.js" => ("application/javascript; charset=utf-8", APP_JS.as_bytes()),
        "app.css" => ("text/css; charset=utf-8", APP_CSS.as_bytes()),
        "aurora_core.wasm" => ("application/wasm", WEB_CORE_WASM),
        _ => return Err(StatusCode::NOT_FOUND),
    };
    Ok(static_response(content_type, body))
}

pub async fn web_manifest() -> Response {
    static_response(
        "application/manifest+json; charset=utf-8",
        APP_MANIFEST.as_bytes(),
    )
}

pub async fn service_worker() -> Response {
    static_response(
        "text/javascript; charset=utf-8",
        SERVICE_WORKER_JS.as_bytes(),
    )
}

pub async fn favicon() -> Response {
    static_response("image/png", ICON_192)
}

pub async fn icon(
    axum::extract::Path(name): axum::extract::Path<String>,
) -> Result<Response, StatusCode> {
    let body: &'static [u8] = match name.as_str() {
        "icon-192.png" => ICON_192,
        "icon-512.png" => ICON_512,
        "icon-maskable-512.png" => ICON_MASKABLE_512,
        "apple-touch-icon-180.png" => APPLE_TOUCH_ICON,
        _ => return Err(StatusCode::NOT_FOUND),
    };
    Ok(static_response("image/png", body))
}

fn static_response(content_type: &'static str, body: &'static [u8]) -> Response {
    let mut headers = HeaderMap::new();
    headers.insert(header::CONTENT_TYPE, HeaderValue::from_static(content_type));
    headers.insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static("no-cache, no-store, must-revalidate"),
    );
    (headers, body).into_response()
}
