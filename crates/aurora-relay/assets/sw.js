"use strict";

// Aurora Desk service worker: 离线外壳缓存。
// 策略为 network-first（页面与静态资源优先取最新版本，网络失败回退缓存），
// /ws、/api、动态管理响应永不缓存。缓存版本通过 CACHE_NAME 管理。
const CACHE_NAME = "aurora-web-v2";
const SHELL = [
  "/app",
  "/manifest.webmanifest",
  "/assets/app.css",
  "/assets/app.js",
  "/assets/aurora_core.wasm",
  "/assets/icons/icon-192.png",
  "/assets/icons/icon-512.png",
  "/assets/icons/icon-maskable-512.png",
  "/assets/icons/apple-touch-icon-180.png",
];

const CACHEABLE_PATH = /^\/(app|admin|assets\/|manifest\.webmanifest|favicon\.ico)/;

self.addEventListener("install", (event) => {
  event.waitUntil(
    caches
      .open(CACHE_NAME)
      .then((cache) => cache.addAll(SHELL))
      .then(() => self.skipWaiting()),
  );
});

self.addEventListener("activate", (event) => {
  event.waitUntil(
    caches
      .keys()
      .then((keys) =>
        Promise.all(keys.filter((key) => key !== CACHE_NAME).map((key) => caches.delete(key))),
      )
      .then(() => self.clients.claim()),
  );
});

self.addEventListener("fetch", (event) => {
  const request = event.request;
  if (request.method !== "GET") return;
  const url = new URL(request.url);
  if (url.origin !== self.location.origin) return;
  const raw = url.pathname.startsWith("/ws") || url.pathname.startsWith("/api/");
  if (raw) return; // 动态响应永不缓存、不拦截。

  event.respondWith(
    fetch(request)
      .then((response) => {
        if (response.ok && CACHEABLE_PATH.test(url.pathname)) {
          const copy = response.clone();
          caches.open(CACHE_NAME).then((cache) => cache.put(request, copy)).catch(() => {});
        }
        return response;
      })
      .catch(() => caches.match(request).then((cached) => cached || Response.error())),
  );
});
