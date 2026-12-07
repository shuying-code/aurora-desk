"use strict";

(() => {
  const $ = (id) => document.getElementById(id);
  const encoder = new TextEncoder();
  const decoder = new TextDecoder();
  const ADMIN_HANDOFF_KEY = "aurora.admin.handoff";

  let wasm = null;
  let wasmMemory = null;
  let loadPromise = null;
  let socket = null;
  let connected = false;
  let viewerVisible = false;
  let handshakeStage = "idle";
  let pendingPointer = null;
  let pointerRaf = 0;
  const pressedButtons = new Set();
  let pingTimer = 0;
  let pingSequence = 0;
  let lastPongAt = Date.now();
  let frameCount = 0;
  let lastFrame = null;
  let currentMonitorId = 0;
  let expectedCode = "";
  let pendingFrame = null;
  let framePumpRunning = false;
  let screenContext = null;

  const state = {
    connected: false,
    connecting: false,
    frames: 0,
    lastFrameWidth: 0,
    lastFrameHeight: 0,
    lastFrameBytes: 0,
    hostName: "",
    error: "",
  };
  window.__aurora = state;

  function setStatus(text, mode) {
    $("status-text").textContent = text;
    const pill = $("conn-pill");
    pill.classList.remove("online", "offline");
    if (mode) pill.classList.add(mode);
    state.connected = mode === "online";
  }

  function setHint(text, isError) {
    const hint = $("form-hint");
    hint.textContent = text;
    hint.classList.toggle("error", Boolean(isError));
  }

  function normalizeCode(value) {
    return String(value || "")
      .toUpperCase()
      .replace(/[^0-9A-Z]/g, "");
  }

  function takeLaunchOptions() {
    const query = new URLSearchParams(window.location.search);
    const code = normalizeCode(query.get("code") || "");
    const autoconnect = query.get("autoconnect") === "1";
    let password = "";
    try {
      const raw = sessionStorage.getItem(ADMIN_HANDOFF_KEY);
      sessionStorage.removeItem(ADMIN_HANDOFF_KEY);
      if (raw && autoconnect && code) {
        const handoff = JSON.parse(raw);
        const fresh =
          handoff &&
          typeof handoff.createdAt === "number" &&
          Date.now() - handoff.createdAt >= 0 &&
          Date.now() - handoff.createdAt < 60_000;
        if (
          fresh &&
          normalizeCode(handoff.code) === code &&
          typeof handoff.password === "string"
        ) {
          password = handoff.password;
        }
      }
    } catch (_) {
      password = "";
    }
    if (query.has("code") || query.has("autoconnect")) {
      query.delete("autoconnect");
      const next = query.toString();
      history.replaceState(
        null,
        "",
        `${window.location.pathname}${next ? `?${next}` : ""}`,
      );
    }
    return { code, password };
  }

  function showConnect(message) {
    connected = false;
    viewerVisible = false;
    state.connecting = false;
    state.connected = false;
    handshakeStage = "idle";
    pendingFrame = null;
    $("viewer").hidden = true;
    $("connect-panel").hidden = false;
    $("connect-button").disabled = false;
    $("connect-button").textContent = "建立加密连接";
    if (message) setHint(message, true);
  }

  function showViewer() {
    connected = true;
    viewerVisible = true;
    state.connecting = false;
    pendingFrame = null;
    lastPongAt = Date.now();
    showStatusOnline();
    $("connect-panel").hidden = true;
    $("viewer").hidden = false;
    $("canvas-wrap").focus();
  }

  function showStatusOnline() {
    setStatus("已连接 · 端到端加密", "online");
    state.connected = true;
  }

  async function loadCore() {
    if (loadPromise) return loadPromise;
    loadPromise = (async () => {
      const response = await fetch("/assets/aurora_core.wasm", { cache: "no-store" });
      if (!response.ok) throw new Error(`WASM 加载失败: HTTP ${response.status}`);
      const bytes = await response.arrayBuffer();
      let instance = null;
      const imports = {
        env: {
          aurora_random_fill(ptr, len) {
            try {
              if (!instance) return -1;
              const memory = instance.exports.memory;
              const view = new Uint8Array(memory.buffer, ptr, len);
              globalThis.crypto.getRandomValues(view);
              return 0;
            } catch (_) {
              return -1;
            }
          },
          aurora_now_ms() {
            return Date.now();
          },
        },
      };
      const result = await WebAssembly.instantiate(bytes, imports);
      instance = result.instance;
      wasm = instance;
      wasmMemory = instance.exports.memory;
      if (typeof wasm.exports.aurora_self_test !== "function") {
        throw new Error("WASM 缺少 Aurora 协议导出");
      }
      return wasm;
    })();
    return loadPromise;
  }

  function ensureCore() {
    if (!wasm) throw new Error("WASM 尚未加载");
    return wasm;
  }

  function readOutput() {
    const ptr = wasm.exports.aurora_out_ptr();
    const len = wasm.exports.aurora_out_len();
    const bytes = new Uint8Array(wasm.exports.memory.buffer, ptr, len);
    return decoder.decode(bytes);
  }

  function parseOutput(returnCode) {
    const text = readOutput();
    let parsed;
    try {
      parsed = JSON.parse(text);
    } catch (_) {
      throw new Error(`协议核心返回无效 JSON (rc=${returnCode})`);
    }
    if (!parsed.ok) throw new Error(parsed.error || "协议核心调用失败");
    return parsed;
  }

  function allocString(value) {
    const bytes = encoder.encode(value);
    const ptr = wasm.exports.aurora_alloc(bytes.length);
    if (bytes.length > 0) {
      new Uint8Array(wasm.exports.memory.buffer, ptr, bytes.length).set(bytes);
    }
    return { ptr, len: bytes.length };
  }

  function call1(name, value) {
    ensureCore();
    const input = allocString(value);
    try {
      const rc = wasm.exports[name](input.ptr, input.len);
      return parseOutput(rc);
    } finally {
      wasm.exports.aurora_free(input.ptr, input.len);
    }
  }

  function call2(name, first, second) {
    ensureCore();
    const a = allocString(first);
    const b = allocString(second);
    try {
      const rc = wasm.exports[name](a.ptr, a.len, b.ptr, b.len);
      return parseOutput(rc);
    } finally {
      wasm.exports.aurora_free(a.ptr, a.len);
      wasm.exports.aurora_free(b.ptr, b.len);
    }
  }

  function call0(name) {
    ensureCore();
    return parseOutput(wasm.exports[name]());
  }

  function relayWebSocketUrl(input) {
    const trimmed = (input || "").trim();
    if (!trimmed) {
      const scheme = location.protocol === "https:" ? "wss:" : "ws:";
      return `${scheme}//${location.host}/ws`;
    }
    let base;
    if (trimmed.startsWith("https://")) base = `wss://${trimmed.slice(8)}`;
    else if (trimmed.startsWith("http://")) base = `ws://${trimmed.slice(7)}`;
    else if (trimmed.startsWith("ws://") || trimmed.startsWith("wss://")) base = trimmed;
    else base = `ws://${trimmed}`;
    base = base.replace(/\/+$/, "");
    if (!base.endsWith("/ws")) base += "/ws";
    return base;
  }

  function sendJson(value) {
    if (!socket || socket.readyState !== WebSocket.OPEN) {
      throw new Error("中继 WebSocket 未连接");
    }
    socket.send(JSON.stringify(value));
  }

  function sendPayload(dataBase64) {
    if (!socket || socket.readyState !== WebSocket.OPEN) {
      throw new Error("中继 WebSocket 未连接");
    }
    socket.send(b64ToBytes(dataBase64));
  }

  function sendControl(command) {
    const value = call1("aurora_control", JSON.stringify(command));
    sendPayload(value.payload);
  }

  function b64ToBytes(base64) {
    const binary = atob(base64);
    const bytes = new Uint8Array(binary.length);
    for (let i = 0; i < binary.length; i += 1) bytes[i] = binary.charCodeAt(i);
    return bytes;
  }

  async function decodeJpeg(base64) {
    const bytes = b64ToBytes(base64);
    const blob = new Blob([bytes], { type: "image/jpeg" });
    const bitmap = await createImageBitmap(blob);
    return { bitmap, bytes: bytes.length };
  }

  function drawBitmap(bitmap, width, height) {
    const canvas = $("screen");
    if (canvas.width !== width || canvas.height !== height) {
      canvas.width = width;
      canvas.height = height;
      screenContext = null;
    }
    if (!screenContext) {
      screenContext = canvas.getContext("2d", { alpha: false });
    }
    const context = screenContext;
    context.drawImage(bitmap, 0, 0, width, height);
    bitmap.close();
    $("canvas-empty").hidden = true;
  }

  async function pumpFrames() {
    if (framePumpRunning) return;
    framePumpRunning = true;
    try {
      while (pendingFrame && connected) {
        const event = pendingFrame;
        const frameSocket = socket;
        pendingFrame = null;
        let decoded;
        try {
          decoded = await decodeJpeg(event.jpeg_base64);
        } catch (_) {
          continue;
        }
        if (socket !== frameSocket || !connected) {
          decoded.bitmap.close();
          continue;
        }
        drawBitmap(decoded.bitmap, event.width, event.height);
        currentMonitorId = event.monitor_id;
        frameCount = event.frames;
        state.frames = frameCount;
        lastFrame = {
          width: event.width,
          height: event.height,
          jpegBytes: decoded.bytes,
          seq: event.seq,
          monitorId: event.monitor_id,
          timestamp: Date.now(),
        };
        state.lastFrameWidth = event.width;
        state.lastFrameHeight = event.height;
        state.lastFrameBytes = decoded.bytes;
        $("frame-stats").textContent = `${frameCount} 帧`;
        $("frame-meta").textContent = `${event.width}×${event.height} · ${decoded.bytes.toLocaleString()} B · seq ${event.seq}`;
      }
    } finally {
      framePumpRunning = false;
    }
  }

  function handleHostPayload(base64) {
    const event = call1("aurora_open_host", base64);
    if (event.kind === "welcome") {
      if (event.version !== 3) {
        throw new Error(`协议版本不匹配: ${event.version}`);
      }
      if (normalizeCode(event.session_code) !== expectedCode) {
        throw new Error("会话码校验失败，已拒绝此主机");
      }
      state.hostName = event.device_name || "远程桌面";
      $("host-name").textContent = `${event.device_name || "远程桌面"} · ${event.os || ""}`;
      $("frame-meta").textContent = `协议 v${event.version} · ${event.monitors?.length || 0} 个显示器`;
      showViewer();
      const monitorId = event.monitors && event.monitors.length ? event.monitors[0].id : 0;
      currentMonitorId = monitorId;
      const qualityMessage = callNumber("aurora_set_quality", 72, 1600, 20, -1);
      sendPayload(qualityMessage.payload);
      sendPayload(call0("aurora_request_keyframe").payload);
      return;
    }
    if (event.kind === "frame") {
      pendingFrame = event;
      const frameSocket = socket;
      pumpFrames().catch((error) => {
        if (socket === frameSocket) failSession(error);
      });
      return;
    }
    if (event.kind === "pong") {
      lastPongAt = Date.now();
      return;
    }
    if (event.kind === "notice") {
      setHint(event.text, event.level === "error");
      return;
    }
    if (event.kind === "bye") {
      setStatus("对端已结束会话", "offline");
      closeSocket();
      showConnect(`会话已结束: ${event.reason}`);
    }
  }

  function handleRelayMessage(message) {
    switch (message.type) {
      case "payload":
        handleEncrypted(message.data);
        break;
      case "error":
        failSession(new Error(`中继拒绝: ${formatRelayError(message.error)}`));
        break;
      case "peer_left":
        failSession(new Error("对端已离开房间"));
        break;
      case "created":
      case "pong":
        break;
      default:
        break;
    }
  }

  function handleEncrypted(base64) {
    if (handshakeStage === "awaiting_msg2") {
      const result = call1("aurora_handshake2", base64);
      sendPayload(result.msg3);
      const hello = call2("aurora_seal_hello", "Aurora Desk Browser", navigator.platform || "browser");
      sendPayload(hello.payload);
      handshakeStage = "awaiting_welcome";
      return;
    }
    if (handshakeStage === "awaiting_welcome" || handshakeStage === "ready") {
      if (handshakeStage === "awaiting_welcome") handshakeStage = "ready";
      handleHostPayload(base64);
      return;
    }
    throw new Error("收到意外的加密数据");
  }

  function formatRelayError(error) {
    if (typeof error === "string") return error;
    if (error && typeof error === "object") {
      return Object.entries(error).map(([key, value]) => `${key}: ${value}`).join(", ");
    }
    return String(error);
  }

  function failSession(error) {
    state.error = error.message;
    setStatus("连接失败", "offline");
    closeSocket();
    showConnect(error.message || "连接失败");
  }

  function closeSocket() {
    const connection = socket;
    socket = null;
    if (connection) {
      try {
        connection.close();
      } catch (_) {}
    }
    connected = false;
    state.connected = false;
    pendingFrame = null;
    pendingPointer = null;
    pressedButtons.clear();
    if (pointerRaf) cancelAnimationFrame(pointerRaf);
    pointerRaf = 0;
    clearInterval(pingTimer);
    pingTimer = 0;
    lastPongAt = Date.now();
    try {
      call0("aurora_reset");
    } catch (_) {}
  }

  async function connect(event) {
    if (event && typeof event.preventDefault === "function") event.preventDefault();
    if (state.connecting) return;
    const relay = $("relay-input").value;
    const code = $("code-input").value.trim();
    const password = $("password-input").value;
    const unsupported = browserSupportError();
    if (unsupported) return setHint(unsupported, true);
    if (!code) return setHint("请输入会话码", true);
    if (!password) return setHint("请输入密码", true);
    expectedCode = normalizeCode(code);
    state.connecting = true;
    state.error = "";
    lastPongAt = Date.now();
    $("connect-button").disabled = true;
    $("connect-button").textContent = "加载加密核心…";
    try {
      await loadCore();
      const start = call2("aurora_new_session", password, code);
      $("password-input").value = "";
      const url = relayWebSocketUrl(relay);
      setStatus("正在连接中继…", null);
      const connection = new WebSocket(url);
      socket = connection;
      connection.binaryType = "arraybuffer";
      connection.addEventListener("open", () => {
        if (socket !== connection) return;
        setStatus("已连接中继，等待房间…", null);
        try {
          sendJson({ type: "join", code });
        } catch (error) {
          failSession(error);
        }
      });
      connection.addEventListener("message", (event) => {
        if (socket !== connection) return;
        try {
          if (typeof event.data !== "string") {
            const bytes = new Uint8Array(event.data);
            let binary = "";
            for (let offset = 0; offset < bytes.length; offset += 0x8000) {
              binary += String.fromCharCode(...bytes.subarray(offset, offset + 0x8000));
            }
            handleEncrypted(btoa(binary));
            return;
          }
          const message = JSON.parse(event.data);
          if (message.type === "joined") {
            handshakeStage = "awaiting_msg2";
            lastPongAt = Date.now();
            setStatus("正在建立端到端加密…", null);
            sendPayload(start.msg1);
            return;
          }
          handleRelayMessage(message);
        } catch (error) {
          failSession(error);
        }
      });
      connection.addEventListener("error", () => {
        if (socket === connection) failSession(new Error("无法连接 relay WebSocket"));
      });
      connection.addEventListener("close", () => {
        if (socket !== connection) return;
        setStatus(connected ? "连接已断开" : "中继在连接完成前关闭", "offline");
        closeSocket();
        showConnect("连接已断开，请重新连接");
      });
      pingTimer = setInterval(() => {
        if (socket !== connection || !connected) return;
        pingSequence += 1;
        try {
          const ping = call1Number("aurora_ping", pingSequence);
          sendPayload(ping.payload);
        } catch (_) {}
        if (Date.now() - lastPongAt > 30000) {
          failSession(new Error("心跳超时，远端无响应"));
        }
      }, 8000);
    } catch (error) {
      failSession(error);
    }
  }

  function callNumber(name, ...args) {
    ensureCore();
    return parseOutput(wasm.exports[name](...args));
  }

  function call1Number(name, value) {
    ensureCore();
    return parseOutput(wasm.exports[name](value));
  }

  function pointerCommand(clientX, clientY) {
    const canvas = $("screen");
    const rect = canvas.getBoundingClientRect();
    if (rect.width <= 0 || rect.height <= 0) return null;
    const x = Math.min(1, Math.max(0, (clientX - rect.left) / rect.width));
    const y = Math.min(1, Math.max(0, (clientY - rect.top) / rect.height));
    return {
      type: "pointer_move",
      monitor_id: currentMonitorId,
      x,
      y,
    };
  }

  function queuePointerMove(event) {
    if (!connected) return;
    pendingPointer = { x: event.clientX, y: event.clientY };
    if (!pointerRaf) pointerRaf = requestAnimationFrame(flushPointerMove);
  }

  function flushPointerMove() {
    pointerRaf = 0;
    if (!pendingPointer || !connected) return;
    if (socket.bufferedAmount > 16 * 1024) {
      pointerRaf = requestAnimationFrame(flushPointerMove);
      return;
    }
    const { x, y } = pendingPointer;
    pendingPointer = null;
    const command = pointerCommand(x, y);
    if (command) sendControl(command);
  }

  function sendButton(event, button, action) {
    pendingPointer = null;
    if (pointerRaf) cancelAnimationFrame(pointerRaf);
    pointerRaf = 0;
    const command = pointerCommand(event.clientX, event.clientY);
    if (command) sendControl(command);
    sendControl({ type: "mouse_button", button, action });
  }

  function mouseButtonName(button) {
    if (button === 0) return "left";
    if (button === 1) return "middle";
    if (button === 2) return "right";
    return null;
  }

  function installInputHandlers() {
    const canvas = $("screen");
    canvas.addEventListener("mousemove", queuePointerMove);
    canvas.addEventListener("mousedown", (event) => {
      if (!connected) return;
      event.preventDefault();
      $("canvas-wrap").focus();
      const button = mouseButtonName(event.button);
      if (button) {
        sendButton(event, button, "down");
        pressedButtons.add(button);
      }
    });
    window.addEventListener("mouseup", (event) => {
      if (!connected) return;
      const button = mouseButtonName(event.button);
      if (pressedButtons.delete(button)) {
        event.preventDefault();
        sendButton(event, button, "up");
      }
    });
    canvas.addEventListener("contextmenu", (event) => event.preventDefault());
    canvas.addEventListener(
      "wheel",
      (event) => {
        if (!connected) return;
        event.preventDefault();
        sendControl({
          type: "wheel",
          horizontal: Math.round(event.deltaX),
          vertical: Math.round(event.deltaY),
        });
      },
      { passive: false },
    );
    window.addEventListener("keydown", (event) => {
      if (!connected || !viewerVisible) return;
      if (event.target instanceof HTMLInputElement || event.target instanceof HTMLTextAreaElement) return;
      if (!event.code) return;
      sendControl({ type: "key", action: "down", key: event.code });
      if (event.code === "Tab" || event.code === "Space" || event.code.startsWith("Arrow")) {
        event.preventDefault();
      }
    });
    window.addEventListener("keyup", (event) => {
      if (!connected || !viewerVisible) return;
      if (event.target instanceof HTMLInputElement || event.target instanceof HTMLTextAreaElement) return;
      if (!event.code) return;
      sendControl({ type: "key", action: "up", key: event.code });
    });
  }

  function browserSupportError() {
    const missing = [];
    if (typeof WebAssembly !== "object") missing.push("WebAssembly");
    if (typeof createImageBitmap !== "function") missing.push("createImageBitmap");
    if (
      !window.crypto ||
      typeof window.crypto.getRandomValues !== "function"
    ) {
      missing.push("crypto.getRandomValues");
    }
    return missing.length
      ? `当前浏览器缺少 ${missing.join("、")}，请升级到较新的 Chrome、Edge 或 Firefox。`
      : "";
  }

  function disconnect() {
    if (connected) {
      try {
        const bye = call0("aurora_bye");
        sendPayload(bye.payload);
      } catch (_) {}
    }
    closeSocket();
    showConnect("已断开");
    setStatus("未连接", null);
  }

  function boot() {
    $("connect-form").addEventListener("submit", connect);
    $("disconnect-button").addEventListener("click", disconnect);
    installInputHandlers();
    $("relay-input").value = "";
    setStatus("未连接", null);
    const unsupported = browserSupportError();
    if (unsupported) {
      $("connect-button").disabled = true;
      setHint(unsupported, true);
    } else {
      loadCore().catch((error) => setHint(error.message, true));
    }
    const launch = takeLaunchOptions();
    if (launch.code) {
      $("code-input").value = formatSessionCode(launch.code);
      setHint("已载入会话码，请输入被控端密码。");
    }
    if (launch.password) {
      $("password-input").value = launch.password;
      setHint("管理员凭据已载入，正在建立加密连接…");
      requestAnimationFrame(connect);
    }

    window.AuroraCore = {
      selfTest: async () => {
        await loadCore();
        return call0("aurora_self_test");
      },
      frameCount: () => frameCount,
      lastFrame: () => lastFrame,
      relayWebSocketUrl,
    };
  }

  function formatSessionCode(code) {
    const normalized = normalizeCode(code);
    return normalized.length === 9
      ? `${normalized.slice(0, 3)}-${normalized.slice(3, 6)}-${normalized.slice(6)}`
      : normalized;
  }

  if (document.readyState === "loading") {
    document.addEventListener("DOMContentLoaded", boot);
  } else {
    boot();
  }
})();
