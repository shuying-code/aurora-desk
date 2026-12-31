"use strict"; // 启用严格模式

// Aurora Desk service worker: 离线外壳缓存。
// 策略为 network-first（页面与静态资源优先取最新版本，网络失败回退缓存），
// /ws、/api、动态管理响应永不缓存。缓存版本通过 CACHE_NAME 管理。
const CACHE_NAME = "aurora-web-v2"; // 声明常量 CACHE_NAME
const SHELL = [ // 声明常量 SHELL
  "/app", // 执行语句
  "/manifest.webmanifest", // 执行语句
  "/assets/app.css", // 执行语句
  "/assets/app.js", // 执行语句
  "/assets/aurora_core.wasm", // 执行语句
  "/assets/icons/icon-192.png", // 执行语句
  "/assets/icons/icon-512.png", // 执行语句
  "/assets/icons/icon-maskable-512.png", // 执行语句
  "/assets/icons/apple-touch-icon-180.png", // 执行语句
]; // 执行语句

const CACHEABLE_PATH = /^\/(app|admin|assets\/|manifest\.webmanifest|favicon\.ico)/; // 声明常量 CACHEABLE_PATH

self.addEventListener("install", (event) => { // 调用 addEventListener
  event.waitUntil( // 执行语句
    caches // 执行语句
      .open(CACHE_NAME) // 执行语句
      .then((cache) => cache.addAll(SHELL)) // 执行语句
      .then(() => self.skipWaiting()), // 执行语句
  ); // 执行语句
}); // 结束代码块

self.addEventListener("activate", (event) => { // 调用 addEventListener
  event.waitUntil( // 执行语句
    caches // 执行语句
      .keys() // 执行语句
      .then((keys) => // 执行语句
        Promise.all(keys.filter((key) => key !== CACHE_NAME).map((key) => caches.delete(key))), // 执行语句
      ) // 结束代码块
      .then(() => self.clients.claim()), // 执行语句
  ); // 执行语句
}); // 结束代码块

self.addEventListener("fetch", (event) => { // 调用 addEventListener
  const request = event.request; // 声明常量 request
  if (request.method !== "GET") return; // 条件判断
  const url = new URL(request.url); // 声明常量 url
  if (url.origin !== self.location.origin) return; // 条件判断
  const raw = url.pathname.startsWith("/ws") || url.pathname.startsWith("/api/"); // 声明常量 raw
  if (raw) return; // 动态响应永不缓存、不拦截。

  event.respondWith( // 执行语句
    fetch(request) // 调用 fetch
      .then((response) => { // 执行语句
        if (response.ok && CACHEABLE_PATH.test(url.pathname)) { // 条件判断
          const copy = response.clone(); // 声明常量 copy
          caches.open(CACHE_NAME).then((cache) => cache.put(request, copy)).catch(() => {}); // 执行语句
        } // 结束代码块
        return response; // 返回结果
      }) // 结束代码块
      .catch(() => caches.match(request).then((cached) => cached || Response.error())), // 执行语句
  ); // 执行语句
}); // 结束代码块
