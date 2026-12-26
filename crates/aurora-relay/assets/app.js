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
  let decodeBusy = false;
  let advertisesH264 = false;
  let h264Fallback = false;
  let videoDecode = null;
  let displayPending = null;
  let screenRaf = 0;
  let lastDrawAt = 0;
  let lastHost = null;
  let displayStep = 0;
  let screenContext = null;

  // 移动端 / 触控状态
  let viewZoom = 1;
  const touchPointers = new Map();
  let twoFinger = null;
  let twoFingerUsed = false;
  let longPressTimer = 0;
  let longPressFired = false;
  let lastTapAt = 0;
  let lastTapPoint = null;
  let touchSessionActive = false;
  let touchSessionClear = 0;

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
    clearDisplayState();
    $("viewer").hidden = true;
    $("connect-panel").hidden = false;
    $("kb-area").hidden = true;
    setViewZoom(1);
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
    startScreenRender();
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
    if (typeof createImageBitmap === "function") return createImageBitmap(blob);
    const url = URL.createObjectURL(blob);
    try {
      return await new Promise((resolve, reject) => {
        const image = new Image();
        image.onload = () => resolve(image);
        image.onerror = () => reject(new Error("JPEG 解码失败"));
        image.src = url;
      });
    } finally {
      URL.revokeObjectURL(url);
    }
  }

  function h264Config(codec) {
    return { codec, hardwareAcceleration: "prefer-hardware", optimizeForLatency: true };
  }

  async function supportsH264() {
    if (typeof VideoDecoder !== "function" || typeof EncodedVideoChunk !== "function"
        || !wasm.exports.aurora_request_jpeg) return false;
    try {
      return (await VideoDecoder.isConfigSupported(h264Config("avc1.42E028"))).supported;
    } catch (_) {
      return false;
    }
  }

  function avcCodec(bytes) {
    for (let i = 0; i + 6 < bytes.length; i += 1) {
      if (bytes[i] === 0 && bytes[i + 1] === 0 && bytes[i + 2] === 1
          && (bytes[i + 3] & 31) === 7) {
        return "avc1." + Array.from(bytes.subarray(i + 4, i + 7),
          (byte) => byte.toString(16).padStart(2, "0")).join("");
      }
    }
    throw new Error("H.264 画面缺少 SPS");
  }

  function clearVideoDecoder() {
    const current = videoDecode;
    videoDecode = null;
    if (!current) return;
    current.pending?.reject(new Error("H.264 解码已重置"));
    if (current.decoder.state !== "closed") current.decoder.close();
  }

  function decodeH264(event) {
    const data = b64ToBytes(event.h264_base64);
    const codec = avcCodec(data);
    const key = [codec, event.width, event.height].join("/");
    if (videoDecode?.key !== key) {
      clearVideoDecoder();
      const current = { key, pending: null, decoder: null };
      current.decoder = new VideoDecoder({
        output: (frame) => {
          if (current.pending) current.pending.resolve(frame);
          else frame.close();
        },
        error: (error) => current.pending?.reject(error),
      });
      videoDecode = current;
      current.decoder.configure(h264Config(codec));
    }
    const current = videoDecode;
    return new Promise((resolve, reject) => {
      const timeout = setTimeout(() => current.pending?.reject(new Error("H.264 解码超时")), 700);
      const finish = (settle) => (value) => {
        current.pending = null;
        clearTimeout(timeout);
        settle(value);
      };
      current.pending = { resolve: finish(resolve), reject: finish(reject) };
      try {
        current.decoder.decode(new EncodedVideoChunk({ type: "key", timestamp: event.seq, data }));
      } catch (error) {
        current.pending.reject(error);
      }
    });
  }

  function drawBitmap(bitmap, event) {
    const frameWidth = event.frame_width ?? event.width;
    const frameHeight = event.frame_height ?? event.height;
    const full = event.x === 0
      && event.y === 0
      && event.width === frameWidth
      && event.height === frameHeight;
    const canvas = $("screen");
    if (canvas.width !== frameWidth || canvas.height !== frameHeight) {
      // Resizing clears the canvas, so a patch without a matching base image
      // would float over an empty backdrop; wait for the next full frame.
      if (!full) return;
      canvas.width = frameWidth;
      canvas.height = frameHeight;
      screenContext = null;
    }
    if (!screenContext) {
      screenContext = canvas.getContext("2d", { alpha: false });
    }
    const context = screenContext;
    if (full) {
      context.drawImage(bitmap, 0, 0, frameWidth, frameHeight);
    } else {
      context.drawImage(bitmap, event.x, event.y, event.width, event.height);
    }
    $("canvas-empty").hidden = true;
  }

  // Serial decode chain: only the newest raw frame survives in `pendingFrame`;
  // the most recently decoded frame lands in `displayPending` (newest-wins,
  // older pending bitmaps are closed immediately).
  async function pumpDecode() {
    if (decodeBusy) return;
    decodeBusy = true;
    try {
      while (connected) {
        const event = pendingFrame;
        if (!event) return;
        pendingFrame = null;
        const frameSocket = socket;
        let bitmap;
        try {
          if (event.codec === "h264") {
            if (h264Fallback) continue;
            bitmap = await decodeH264(event);
          } else {
            clearVideoDecoder();
            bitmap = await decodeJpeg(event.jpeg_base64);
          }
        } catch (_) {
          if (event.codec === "h264" && socket === frameSocket && connected) {
            clearVideoDecoder();
            h264Fallback = true;
            sendPayload(call0("aurora_request_jpeg").payload);
          }
          continue;
        }
        if (socket !== frameSocket || !connected) {
          bitmap.close?.();
          continue;
        }
        displayPending?.bitmap.close?.();
        displayPending = { bitmap, event };
      }
    } finally {
      decodeBusy = false;
      // A frame may have arrived between the loop exit and this flag reset.
      if (connected && pendingFrame) pumpDecode();
    }
  }

  // Paced presentation: frames are drawn at the cadence the host captured
  // them (bounded to [8, 200] ms per frame), so bursts from the network are
  // smoothed instead of being blitted back-to-back. Late frames draw
  // immediately, which keeps end-to-end latency bounded and lets the pacer
  // resync after stalls. `displayStep` is an EMA of host timestamp deltas
  // divided by sequence deltas, so clock skew between machines is irrelevant.
  function startScreenRender() {
    if (!screenRaf && connected) {
      screenRaf = requestAnimationFrame(renderTick);
    }
  }

  function nextDrawDue() {
    if (lastDrawAt === 0) return 0;
    const due = lastDrawAt + Math.max(displayStep, 8);
    return Math.min(due, lastDrawAt + 24);
  }

  function updateDisplayStep(event) {
    if (!Number.isFinite(event.timestamp_ms)) return;
    if (!lastHost) {
      lastHost = { seq: event.seq, ts: event.timestamp_ms };
      return;
    }
    const seqDelta = event.seq - lastHost.seq;
    if (seqDelta <= 0) return;
    const tsDelta = event.timestamp_ms - lastHost.ts;
    const step = Math.min(200, Math.max(8, tsDelta / Math.min(seqDelta, 4)));
    displayStep = displayStep ? displayStep * 0.8 + step * 0.2 : step;
    lastHost = { seq: event.seq, ts: event.timestamp_ms };
  }

  function renderTick() {
    screenRaf = 0;
    if (!connected) return;
    const entry = displayPending;
    if (entry) {
      const now = performance.now();
      const due = entry.event.codec === "h264" ? 0 : nextDrawDue();
      if (now >= due) {
        displayPending = null;
        try {
          drawBitmap(entry.bitmap, entry.event);
        } finally {
          entry.bitmap.close?.();
        }
        currentMonitorId = entry.event.monitor_id;
        frameCount = entry.event.frames;
        state.frames = frameCount;
        lastFrame = {
          width: entry.event.width,
          height: entry.event.height,
          jpegBytes: entry.event.jpeg_bytes,
          codec: entry.event.codec,
          seq: entry.event.seq,
          monitorId: entry.event.monitor_id,
          timestamp: Date.now(),
        };
        state.lastFrameWidth = entry.event.frame_width ?? entry.event.width;
        state.lastFrameHeight = entry.event.frame_height ?? entry.event.height;
        state.lastFrameBytes = entry.event.jpeg_bytes;
        updateDisplayStep(entry.event);
        lastDrawAt = now;
        $("frame-stats").textContent = `${frameCount} 帧`;
        $("frame-meta").textContent = `${entry.event.frame_width ?? entry.event.width}×${entry.event.frame_height ?? entry.event.height} · ${entry.event.jpeg_bytes.toLocaleString()} B · seq ${entry.event.seq}`;
      }
    }
    screenRaf = requestAnimationFrame(renderTick);
  }

  // Drops all in-flight frame state so a stale decoded frame can never be
  // drawn after a disconnect or into a new session.
  function clearDisplayState() {
    pendingFrame = null;
    h264Fallback = false;
    clearVideoDecoder();
    if (displayPending) {
      try {
        displayPending.bitmap.close?.();
      } catch (_) {}
      displayPending = null;
    }
    lastDrawAt = 0;
    lastHost = null;
    displayStep = 0;
  }

  function handleHostPayload(base64) {
    const event = call1("aurora_open_host", base64);
    if (event.kind === "welcome") {
      if (event.version !== (wasm.exports.aurora_protocol_version?.() ?? 3)) {
        const expectedVer = wasm.exports.aurora_protocol_version?.() ?? 3;
        throw new Error(
          `版本不一致，被控端为 ${event.app_version || "unknown"}（协议 v${event.version}），` +
          `当前客户端协议 v${expectedVer}，请使用相同版本`
        );
      }
      if (normalizeCode(event.session_code) !== expectedCode) {
        throw new Error("会话码校验失败，已拒绝此主机");
      }
      state.hostName = event.device_name || "远程桌面";
      $("host-name").textContent = `${event.device_name || "远程桌面"} · ${event.os || ""}`;
      $("frame-meta").textContent = `v${event.app_version || ""} · 协议 v${event.version} · ${event.monitors?.length || 0} 个显示器`;
      showViewer();
      const monitorId = event.monitors && event.monitors.length ? event.monitors[0].id : 0;
      currentMonitorId = monitorId;
      const qualityMessage = callNumber("aurora_set_quality", 72, 1600, 60, -1);
      sendPayload(qualityMessage.payload);
      sendPayload(call0("aurora_request_keyframe").payload);
      return;
    }
    if (event.kind === "frame") {
      pendingFrame = event;
      pumpDecode().catch((error) => {
        if (connected) failSession(error);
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
      const platform = navigator.platform || "browser";
      const hello = call2("aurora_seal_hello", "Aurora Desk Browser",
        advertisesH264 ? platform + ";video=h264" : platform);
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
    const screen = $("screen");
    if (screen) screen.style.cursor = "";
    clearDisplayState();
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
      advertisesH264 = await supportsH264();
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

  function imageContentRect(canvas) {
    const rect = canvas.getBoundingClientRect();
    if (rect.width <= 0 || rect.height <= 0) return null;
    const frameWidth = canvas.width || rect.width;
    const frameHeight = canvas.height || rect.height;
    const scale = Math.min(rect.width / frameWidth, rect.height / frameHeight);
    const displayWidth = frameWidth * scale;
    const displayHeight = frameHeight * scale;
    if (!(displayWidth > 0) || !(displayHeight > 0)) return null;
    const left = rect.left + (rect.width - displayWidth) / 2;
    const top = rect.top + (rect.height - displayHeight) / 2;
    return { left, top, width: displayWidth, height: displayHeight };
  }

  function pointerCommand(clientX, clientY) {
    const canvas = $("screen");
    const box = imageContentRect(canvas);
    if (!box) return null;
    const x = Math.min(1, Math.max(0, (clientX - box.left) / box.width));
    const y = Math.min(1, Math.max(0, (clientY - box.top) / box.height));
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
    sendButtonAt(event.clientX, event.clientY, button, action);
  }

  function sendButtonAt(clientX, clientY, button, action) {
    pendingPointer = null;
    if (pointerRaf) cancelAnimationFrame(pointerRaf);
    pointerRaf = 0;
    const command = pointerCommand(clientX, clientY);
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
    canvas.addEventListener("mousemove", (event) => {
      if (isSyntheticMouse(event)) return;
      const box = connected ? imageContentRect(canvas) : null;
      const inside = Boolean(
        box &&
          event.clientX >= box.left &&
          event.clientX <= box.left + box.width &&
          event.clientY >= box.top &&
          event.clientY <= box.top + box.height,
      );
      canvas.style.cursor = inside ? "none" : "";
      queuePointerMove(event);
    });
    canvas.addEventListener("mouseleave", () => {
      canvas.style.cursor = "";
    });
    canvas.addEventListener("mousedown", (event) => {
      if (!connected) return;
      if (isSyntheticMouse(event)) return;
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
      if (isSyntheticMouse(event)) return;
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
        if (isSyntheticMouse(event)) return;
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
    installTouchHandlers();
  }

  // ---- 移动端 / 触控 / 电视盒子 ----
  function setViewZoom(zoom) {
    viewZoom = Math.min(4, Math.max(0.5, zoom));
    const canvas = $("screen");
    canvas.style.transformOrigin = "0 0";
    canvas.style.transform = `scale(${viewZoom})`;
  }

  function isCoarsePointer() {
    return Boolean(
      window.matchMedia && window.matchMedia("(pointer: coarse)").matches,
    );
  }

  function isTvDevice() {
    const ua = navigator.userAgent || "";
    return /(TV|SmartTV|Tizen|Web0S|WebOS|VIDAA|PlayStation|Xbox|AFT[BMST])/i.test(
      ua,
    );
  }

  // 浏览器会在触摸后被合成鼠标事件（iOS/部分 Android 均如此），
  // 用会话标记避免同一手势被发送两次。
  function isSyntheticMouse(event) {
    if (touchSessionActive) return true;
    const capability = event.sourceCapabilities;
    return Boolean(capability && capability.firesTouchEvents);
  }

  function scheduleTouchSessionClear() {
    if (touchSessionClear) clearTimeout(touchSessionClear);
    touchSessionClear = setTimeout(() => {
      touchSessionActive = false;
      touchSessionClear = 0;
    }, 700);
  }

  function touchPinchBase() {
    const ids = Array.from(touchPointers.keys());
    const a = touchPointers.get(ids[0]);
    const b = touchPointers.get(ids[1]);
    return {
      baseDist: Math.hypot(a.x - b.x, a.y - b.y),
      baseMidX: (a.x + b.x) / 2,
      baseMidY: (a.y + b.y) / 2,
      baseZoom: viewZoom,
    };
  }

  function startTouchLongPress() {
    longPressFired = false;
    longPressTimer = setTimeout(() => {
      if (!connected || touchPointers.size !== 1) return;
      const point = Array.from(touchPointers.values())[0];
      if (point.moved) return;
      longPressFired = true;
      sendButtonAt(point.x, point.y, "right", "down");
    }, 500);
  }

  function cancelTouchLongPress() {
    if (longPressTimer) clearTimeout(longPressTimer);
    longPressTimer = 0;
  }

  function touchTap(clientX, clientY) {
    const now = Date.now();
    const previous = lastTapPoint;
    const close = Boolean(
      previous &&
        Math.abs(clientX - previous.x) < 28 &&
        Math.abs(clientY - previous.y) < 28,
    );
    if (close && now - lastTapAt < 350) {
      setViewZoom(1);
      lastTapAt = 0;
      lastTapPoint = null;
      return;
    }
    lastTapAt = now;
    lastTapPoint = { x: clientX, y: clientY };
    sendButtonAt(clientX, clientY, "left", "down");
    sendButtonAt(clientX, clientY, "left", "up");
  }

  function installTouchHandlers() {
    if (!window.PointerEvent) return;
    const wrap = $("canvas-wrap");

    wrap.addEventListener(
      "pointerdown",
      (event) => {
        if (event.pointerType !== "touch") return;
        if (!connected) return;
        event.preventDefault();
        try {
          wrap.setPointerCapture(event.pointerId);
        } catch (_) {}
        touchSessionActive = true;
        if (touchSessionClear) {
          clearTimeout(touchSessionClear);
          touchSessionClear = 0;
        }
        touchPointers.set(event.pointerId, {
          x: event.clientX,
          y: event.clientY,
          startX: event.clientX,
          startY: event.clientY,
          startAt: Date.now(),
          moved: false,
        });
        if (touchPointers.size === 1) {
          startTouchLongPress();
        } else if (touchPointers.size === 2) {
          cancelTouchLongPress();
          twoFingerUsed = true;
          twoFinger = touchPinchBase();
        } else {
          cancelTouchLongPress();
          touchPointers.delete(event.pointerId);
        }
      },
      { passive: false },
    );

    wrap.addEventListener("pointermove", (event) => {
      if (event.pointerType !== "touch" || !connected) return;
      const point = touchPointers.get(event.pointerId);
      if (!point) return;
      point.x = event.clientX;
      point.y = event.clientY;
      if (
        Math.abs(event.clientX - point.startX) > 8 ||
        Math.abs(event.clientY - point.startY) > 8
      ) {
        point.moved = true;
      }
      if (touchPointers.size === 1) {
        if (point.moved) {
          cancelTouchLongPress();
          queuePointerMove(event);
        }
        return;
      }
      if (twoFinger && touchPointers.size === 2) {
        cancelTouchLongPress();
        const ids = Array.from(touchPointers.keys());
        const a = touchPointers.get(ids[0]);
        const b = touchPointers.get(ids[1]);
        const dist = Math.hypot(a.x - b.x, a.y - b.y);
        const midX = (a.x + b.x) / 2;
        const midY = (a.y + b.y) / 2;
        if (twoFinger.baseDist >= 8) {
          setViewZoom(twoFinger.baseZoom * (dist / twoFinger.baseDist));
        }
        const panX = midX - twoFinger.baseMidX;
        const panY = midY - twoFinger.baseMidY;
        if (Math.abs(panX) >= 3 || Math.abs(panY) >= 3) {
          twoFingerUsed = true;
          sendControl({
            type: "wheel",
            horizontal: Math.round(panX * 1.1),
            vertical: Math.round(panY * 1.1),
          });
          twoFinger.baseMidX = midX;
          twoFinger.baseMidY = midY;
        }
      }
    });

    const finishTouch = (event, cancelled) => {
      const point = touchPointers.get(event.pointerId);
      touchPointers.delete(event.pointerId);
      if (touchPointers.size < 2) twoFinger = null;
      if (
        point &&
        connected &&
        touchPointers.size === 0 &&
        !twoFingerUsed
      ) {
        if (longPressFired) {
          sendButtonAt(event.clientX, event.clientY, "right", "up");
        } else if (
          !point.moved &&
          Date.now() - point.startAt < 500 &&
          !cancelled
        ) {
          touchTap(event.clientX, event.clientY);
        }
      }
      cancelTouchLongPress();
      scheduleTouchSessionClear();
    };

    wrap.addEventListener("pointerup", (event) => {
      if (event.pointerType === "touch") finishTouch(event, false);
    });
    wrap.addEventListener("pointercancel", (event) => {
      if (event.pointerType === "touch") finishTouch(event, true);
    });
  }

  function installSoftKeyboard() {
    const area = $("kb-area");
    const box = $("kb-box");
    $("kb-button").addEventListener("click", () => {
      area.hidden = !area.hidden;
      if (!area.hidden) box.focus();
    });
    $("kb-send").addEventListener("click", () => {
      const text = box.value;
      box.value = "";
      if (!text || !connected) return;
      sendControl({
        type: "text",
        text: text.length > 4096 ? text.slice(0, 4096) : text,
      });
    });
    box.addEventListener("keydown", (event) => event.stopPropagation());
    box.addEventListener("keyup", (event) => event.stopPropagation());
  }

  function applyDeviceUi() {
    const coarse = isCoarsePointer();
    const tv = isTvDevice();
    $("kb-button").hidden = !(coarse || tv);
    if (!coarse && !tv) return;
    const hint = $("touch-hint-text");
    hint.textContent = tv
      ? "遥控器模式：方向键移动指针、确定键点击；方向、数字与菜单键会直接发送到被控端。"
      : "触摸操作：轻点＝左键 · 长按＝右键 · 双指滑动＝滚轮 · 双指捏合＝缩放 · 双击＝还原 1:1";
    $("touch-hints").hidden = false;
  }

  function registerServiceWorker() {
    if (!("serviceWorker" in navigator)) return;
    const secure =
      location.protocol === "https:" ||
      location.hostname === "localhost" ||
      location.hostname === "127.0.0.1";
    if (!secure) return;
    navigator.serviceWorker.register("/sw.js", { scope: "/" }).catch(() => {});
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
    $("zoom-in").addEventListener("click", () => setViewZoom(viewZoom * 1.2));
    $("zoom-out").addEventListener("click", () => setViewZoom(viewZoom / 1.2));
    $("zoom-reset").addEventListener("click", () => setViewZoom(1));
    installInputHandlers();
    installSoftKeyboard();
    registerServiceWorker();
    applyDeviceUi();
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
