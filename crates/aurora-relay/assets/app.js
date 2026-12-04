"use strict";

(() => {
  const $ = (id) => document.getElementById(id);
  const encoder = new TextEncoder();
  const decoder = new TextDecoder();

  let wasm = null;
  let wasmMemory = null;
  let loadPromise = null;
  let socket = null;
  let connected = false;
  let viewerVisible = false;
  let handshakeStage = "idle";
  let lastPointer = null;
  let pointerRaf = 0;
  let pingTimer = 0;
  let pingSequence = 0;
  let lastPongAt = Date.now();
  let frameCount = 0;
  let lastFrame = null;
  let currentMonitorId = 0;
  let expectedCode = "";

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

  function showConnect(message) {
    connected = false;
    viewerVisible = false;
    state.connecting = false;
    state.connected = false;
    handshakeStage = "idle";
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
    sendJson({ type: "payload", data: dataBase64 });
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

  async function drawJpeg(base64, width, height) {
    const bytes = b64ToBytes(base64);
    const blob = new Blob([bytes], { type: "image/jpeg" });
    const bitmap = await createImageBitmap(blob);
    const canvas = $("screen");
    canvas.width = width;
    canvas.height = height;
    const context = canvas.getContext("2d", { alpha: false });
    context.drawImage(bitmap, 0, 0, width, height);
    bitmap.close();
    $("canvas-empty").hidden = true;
    return bytes.length;
  }

  async function handleHostPayload(base64) {
    const event = call1("aurora_open_host", base64);
    if (event.kind === "welcome") {
      if (event.version !== 2) {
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
      sendControl({
        type: "pointer_move",
        monitor_id: monitorId,
        x: 0.5,
        y: 0.5,
      });
      const quality = call0("aurora_request_keyframe");
      sendPayload(quality.payload);
      const qualityMessage = callNumber("aurora_set_quality", 72, 1600, 20, -1);
      sendPayload(qualityMessage.payload);
      return;
    }
    if (event.kind === "frame") {
      const bytes = await drawJpeg(event.jpeg_base64, event.width, event.height);
      frameCount = event.frames;
      lastFrame = {
        width: event.width,
        height: event.height,
        jpegBytes: bytes,
        seq: event.seq,
        monitorId: event.monitor_id,
        timestamp: Date.now(),
      };
      state.frames = frameCount;
      state.lastFrameWidth = event.width;
      state.lastFrameHeight = event.height;
      state.lastFrameBytes = bytes;
      $("frame-stats").textContent = `${frameCount} 帧`;
      $("frame-meta").textContent = `${event.width}×${event.height} · ${bytes.toLocaleString()} B · seq ${event.seq}`;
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
      case "joined":
        handshakeStage = "awaiting_msg2";
        setStatus("正在建立端到端加密…", null);
        break;
      case "payload":
        handleEncrypted(message.data).catch((error) => failSession(error));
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

  async function handleEncrypted(base64) {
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
      await handleHostPayload(base64);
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
    if (socket) {
      try {
        socket.close();
      } catch (_) {}
      socket = null;
    }
    connected = false;
    state.connected = false;
    clearInterval(pingTimer);
    pingTimer = 0;
    lastPongAt = Date.now();
    try {
      call0("aurora_reset");
    } catch (_) {}
  }

  async function connect(event) {
    event.preventDefault();
    if (state.connecting) return;
    const relay = $("relay-input").value;
    const code = $("code-input").value.trim();
    const password = $("password-input").value;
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
      socket = new WebSocket(url);
      socket.binaryType = "arraybuffer";
      socket.addEventListener("open", () => {
        setStatus("已连接中继，等待房间…", null);
        sendJson({ type: "join", code });
      });
      socket.addEventListener("message", (event) => {
        try {
          const message = JSON.parse(typeof event.data === "string" ? event.data : decoder.decode(event.data));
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
      socket.addEventListener("error", () => failSession(new Error("无法连接 relay WebSocket")));
      socket.addEventListener("close", () => {
        if (connected) {
          setStatus("连接已断开", "offline");
          showConnect("连接已断开，请重新连接");
        }
      });
      pingTimer = setInterval(() => {
        if (!connected) return;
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
    const command = pointerCommand(event.clientX, event.clientY);
    if (!command) return;
    lastPointer = { ...command, clientX: event.clientX, clientY: event.clientY };
    if (pointerRaf) return;
    pointerRaf = requestAnimationFrame(() => {
      pointerRaf = 0;
      if (!lastPointer || !connected) return;
      try {
        sendControl(lastPointer);
      } catch (_) {}
    });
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
      if (button) sendControl({ type: "mouse_button", button, action: "down" });
    });
    canvas.addEventListener("mouseup", (event) => {
      if (!connected) return;
      event.preventDefault();
      const button = mouseButtonName(event.button);
      if (button) sendControl({ type: "mouse_button", button, action: "up" });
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
    loadCore().catch((error) => setHint(error.message, true));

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

  if (document.readyState === "loading") {
    document.addEventListener("DOMContentLoaded", boot);
  } else {
    boot();
  }
})();
