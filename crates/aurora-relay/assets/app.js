"use strict";

(() => {
  const $ = (id) => document.getElementById(id);
  const encoder = new TextEncoder();
  const decoder = new TextDecoder();
  const ADMIN_HANDOFF_KEY = "aurora.admin.handoff";
  const POINTER_MIN_INTERVAL_MS = 8;
  const POINTER_BUFFER_LIMIT = 32 * 1024;
  const KEYFRAME_REQ_COOLDOWN_MS = 2500;
  const HUD_UPDATE_INTERVAL_MS = 250;
  const MIN_RENDER_INTERVAL_MS = 1000 / 120;
  const MAX_CURSOR_CACHE = 64;
  const MAX_H264_QUEUE = 6;
  const MAX_H264_META = 32;
  const MAX_JPEG_QUEUE = 4;

  let wasm = null;
  let loadPromise = null;
  let socket = null;
  let connected = false;
  let viewerVisible = false;
  let handshakeStage = "idle";
  let pendingPointer = null;
  let pointerTimer = 0;
  let lastPointerSentAt = 0;
  let pointerInsideCanvas = false;
  const pressedButtons = new Set();
  let pingTimer = 0;
  let pingSequence = 0;
  let lastPongAt = Date.now();
  const pingSentAt = new Map();
  let lastRttMs = null;
  let frameCount = 0;
  let lastFrame = null;
  let currentMonitorId = 0;
  let expectedCode = "";

  // Video decoding & rendering state
  let advertisesH264 = false;
  let h264HwAccel = "prefer-hardware";
  let h264Fallback = false;
  let videoDecode = null;
  let h264AwaitingKeyframe = true;
  let lastH264Seq = null;
  let h264ConsecutiveErrors = 0;
  const h264MetaByTs = new Map();
  let lastH264Event = null;
  let lastKeyframeReqAt = 0;

  let jpegRawQueue = [];
  let jpegDisplayQueue = [];
  let jpegDecodeBusy = false;
  let jpegAwaitingFull = false;
  let lastJpegSeq = null;

  let displayPending = null;
  let screenRaf = 0;
  let lastRenderAt = 0;
  let screenContext = null;
  let glState = null;
  let webglFailed = false;
  let glListenersAttached = false;
  let lastHudAt = 0;
  let fpsWindowStart = 0;
  let fpsWindowFrames = 0;
  let currentFps = 0;

  // Remote hardware CSS cursor state (;cursor=meta)
  let cursorMetaActive = false;
  const cursorShapes = new Map();
  const requestedCursorShapes = new Set();
  let activeCursorHash = "0";
  let activeCursorVisible = true;
  let activeCursorCss = "default";
  let lastCursorPos = null;
  let cursorResizeCanvas = null;
  let cursorStyleToken = 0;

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
    codec: "",
    plainVideo: false,
    cursorMeta: false,
    fps: 0,
    rttMs: null,
    gpuRenderer: "",
    hwAccel: "",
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

  function extractLabeledValue(lines, labels, preserveEmpty) {
    for (const line of lines) {
      const lower = line.toLowerCase();
      for (const label of labels) {
        const idx = lower.indexOf(label);
        if (idx === -1) continue;
        const after = line.slice(idx + label.length);
        const stripped = after.replace(/^[\s:：=＝]+/, "");
        if (!stripped && preserveEmpty) {
          return { found: true, value: "" };
        }
        if (stripped) {
          return { found: true, value: stripped.trim() };
        }
      }
    }
    return { found: false, value: "" };
  }

  function parseSharePair(text) {
    const raw = String(text || "").trim();
    if (!raw) return null;
    const lines = raw.split(/\r?\n/);
    const codeMatch = extractLabeledValue(lines, ["会话码", "session code", "code"], false);
    const passMatch = extractLabeledValue(lines, ["密码", "password", "pass"], true);

    let code = "";
    if (codeMatch.found) {
      const token = codeMatch.value.split(/[\s，,；;|/\\]/)[0] || "";
      const norm = normalizeCode(token);
      if (norm.length === 9) code = norm;
    }

    let password = passMatch.found ? passMatch.value : null;

    if (!code) {
      const tokens = raw.split(/[\s，,；;|/\\：:]+/).filter(Boolean);
      for (let i = 0; i < tokens.length; i += 1) {
        const norm = normalizeCode(tokens[i]);
        if (norm.length === 9) {
          code = norm;
          if (password === null && i + 1 < tokens.length) {
            password = tokens.slice(i + 1).join(" ");
          }
          break;
        }
      }
    }

    if (!code || password === null) return null;
    if (normalizeCode(password) === code && password.length <= 16) return null;
    return { code, password };
  }

  function takeLaunchOptions() {
    const query = new URLSearchParams(window.location.search);
    const code = normalizeCode(query.get("code") || "");
    const autoconnectParam = query.get("autoconnect") === "1";
    let password = "";
    let autoconnect = false;
    try {
      const raw = sessionStorage.getItem(ADMIN_HANDOFF_KEY);
      sessionStorage.removeItem(ADMIN_HANDOFF_KEY);
      if (raw && autoconnectParam && code) {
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
          autoconnect = true;
        }
      }
    } catch (_) {
      password = "";
      autoconnect = false;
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
    return { code, password, autoconnect };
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
    lastPongAt = Date.now();
    fpsWindowStart = performance.now();
    fpsWindowFrames = 0;
    currentFps = 0;
    lastRenderAt = 0;
    lastHudAt = 0;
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

  // Transient view over WASM linear memory; valid only until the next WASM call.
  function readBinaryOutputView() {
    const ptr = wasm.exports.aurora_bin_ptr();
    const len = wasm.exports.aurora_bin_len();
    return new Uint8Array(wasm.exports.memory.buffer, ptr, len);
  }

  // Owned copy safe to retain across async boundaries.
  function readBinaryOutputCopy() {
    return readBinaryOutputView().slice();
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

  function callNumber(name, ...args) {
    ensureCore();
    return parseOutput(wasm.exports[name](...args));
  }

  function openHostBinary(arrayBuffer) {
    ensureCore();
    const bytes = new Uint8Array(arrayBuffer);
    const ptr = wasm.exports.aurora_bin_in_reserve(bytes.length);
    if (bytes.length > 0) {
      new Uint8Array(wasm.exports.memory.buffer, ptr, bytes.length).set(bytes);
    }
    const rc = wasm.exports.aurora_open_host_bin(bytes.length);
    return parseOutput(rc);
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

  function sendBytes(bytes) {
    if (!socket || socket.readyState !== WebSocket.OPEN) {
      throw new Error("中继 WebSocket 未连接");
    }
    socket.send(bytes);
  }

  function sendPayload(dataBase64) {
    sendBytes(b64ToBytes(dataBase64));
  }

  function sendBinResult(rc) {
    if (rc !== 0) parseOutput(rc);
    sendBytes(readBinaryOutputView());
  }

  function sendPointerMove(monitorId, x, y) {
    ensureCore();
    if (typeof wasm.exports.aurora_pointer_move_bin === "function") {
      sendBinResult(wasm.exports.aurora_pointer_move_bin(monitorId, x, y));
      return;
    }
    sendControl({ type: "pointer_move", monitor_id: monitorId, x, y });
  }

  function sendControl(command) {
    ensureCore();
    if (typeof wasm.exports.aurora_control_bin === "function") {
      const input = allocString(JSON.stringify(command));
      let rc;
      try {
        rc = wasm.exports.aurora_control_bin(input.ptr, input.len);
      } finally {
        wasm.exports.aurora_free(input.ptr, input.len);
      }
      sendBinResult(rc);
      return;
    }
    const value = call1("aurora_control", JSON.stringify(command));
    sendPayload(value.payload);
  }

  function sendRequestKeyframe() {
    ensureCore();
    if (typeof wasm.exports.aurora_request_keyframe_bin === "function") {
      sendBinResult(wasm.exports.aurora_request_keyframe_bin());
      return;
    }
    sendPayload(call0("aurora_request_keyframe").payload);
  }

  function sendRequestJpeg() {
    ensureCore();
    if (typeof wasm.exports.aurora_request_jpeg_bin === "function") {
      sendBinResult(wasm.exports.aurora_request_jpeg_bin());
      return;
    }
    sendPayload(call0("aurora_request_jpeg").payload);
  }

  function sendRequestCursorShape(hashStr) {
    ensureCore();
    if (typeof wasm.exports.aurora_request_cursor_shape_bin !== "function") return;
    const input = allocString(String(hashStr));
    let rc;
    try {
      rc = wasm.exports.aurora_request_cursor_shape_bin(input.ptr, input.len);
    } finally {
      wasm.exports.aurora_free(input.ptr, input.len);
    }
    sendBinResult(rc);
  }

  function sendPing(sequence) {
    ensureCore();
    if (typeof wasm.exports.aurora_ping_bin === "function") {
      sendBinResult(wasm.exports.aurora_ping_bin(sequence));
      return;
    }
    sendPayload(callNumber("aurora_ping", sequence).payload);
  }

  function sendSetQuality(quality, maxWidth, targetFps, monitorId) {
    ensureCore();
    if (typeof wasm.exports.aurora_set_quality_bin === "function") {
      sendBinResult(wasm.exports.aurora_set_quality_bin(quality, maxWidth, targetFps, monitorId));
      return;
    }
    sendPayload(callNumber("aurora_set_quality", quality, maxWidth, targetFps, monitorId).payload);
  }

  function sendBye() {
    ensureCore();
    if (typeof wasm.exports.aurora_bye_bin === "function") {
      sendBinResult(wasm.exports.aurora_bye_bin());
      return;
    }
    sendPayload(call0("aurora_bye").payload);
  }

  function b64ToBytes(base64) {
    const binary = atob(base64);
    const bytes = new Uint8Array(binary.length);
    for (let i = 0; i < binary.length; i += 1) bytes[i] = binary.charCodeAt(i);
    return bytes;
  }

  function bytesToBase64(bytes) {
    let binary = "";
    for (let offset = 0; offset < bytes.length; offset += 0x8000) {
      binary += String.fromCharCode(...bytes.subarray(offset, offset + 0x8000));
    }
    return btoa(binary);
  }

  async function decodeJpegBytes(bytes) {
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

  function h264Config(codec, hwAccel) {
    return {
      codec,
      hardwareAcceleration: hwAccel || h264HwAccel,
      optimizeForLatency: true,
    };
  }

  async function supportsH264() {
    if (typeof VideoDecoder !== "function" || typeof EncodedVideoChunk !== "function") {
      return false;
    }
    const candidates = [
      { codec: "avc1.640033", hw: "prefer-hardware" },
      { codec: "avc1.640028", hw: "prefer-hardware" },
      { codec: "avc1.4D4028", hw: "prefer-hardware" },
      { codec: "avc1.42E028", hw: "prefer-hardware" },
      { codec: "avc1.640033", hw: "no-preference" },
      { codec: "avc1.640028", hw: "no-preference" },
      { codec: "avc1.4D4028", hw: "no-preference" },
      { codec: "avc1.42E028", hw: "no-preference" },
    ];
    for (const candidate of candidates) {
      try {
        const res = await VideoDecoder.isConfigSupported(h264Config(candidate.codec, candidate.hw));
        if (res && res.supported) {
          h264HwAccel = candidate.hw;
          state.hwAccel = h264HwAccel;
          return true;
        }
      } catch (_) {}
    }
    return false;
  }

  // Scans Annex B byte stream supporting both 3-byte and 4-byte start codes.
  function scanAnnexB(bytes) {
    let codec = null;
    let hasIdr = false;
    let hasSps = false;
    const len = bytes.length;
    let i = 0;
    while (i + 3 < len) {
      if (bytes[i] === 0 && bytes[i + 1] === 0) {
        let startLen = 0;
        if (bytes[i + 2] === 1) {
          startLen = 3;
        } else if (i + 4 < len && bytes[i + 2] === 0 && bytes[i + 3] === 1) {
          startLen = 4;
        }
        if (startLen > 0) {
          const nalIndex = i + startLen;
          if (nalIndex < len) {
            const nalType = bytes[nalIndex] & 0x1f;
            if (nalType === 7) {
              hasSps = true;
              if (!codec && nalIndex + 3 < len) {
                codec =
                  "avc1." +
                  bytes[nalIndex + 1].toString(16).padStart(2, "0") +
                  bytes[nalIndex + 2].toString(16).padStart(2, "0") +
                  bytes[nalIndex + 3].toString(16).padStart(2, "0");
              }
            } else if (nalType === 5) {
              hasIdr = true;
            }
          }
          i = nalIndex + 1;
          continue;
        }
      }
      i += 1;
    }
    return { codec, hasIdr, hasSps };
  }

  function requestKeyframeThrottled() {
    if (!connected) return;
    const now = performance.now();
    if (now - lastKeyframeReqAt < KEYFRAME_REQ_COOLDOWN_MS) return;
    lastKeyframeReqAt = now;
    try {
      sendRequestKeyframe();
    } catch (_) {}
  }

  function clearVideoDecoder() {
    const current = videoDecode;
    videoDecode = null;
    h264MetaByTs.clear();
    if (!current) return;
    try {
      if (current.decoder && current.decoder.state !== "closed") {
        current.decoder.close();
      }
    } catch (_) {}
  }

  function clearJpegQueue() {
    jpegRawQueue.length = 0;
    for (const entry of jpegDisplayQueue) {
      try {
        entry.bitmap.close?.();
      } catch (_) {}
    }
    jpegDisplayQueue.length = 0;
    jpegAwaitingFull = false;
    lastJpegSeq = null;
  }

  function onH264FrameOutput(owner, videoFrame) {
    if (videoDecode !== owner || !connected) {
      try {
        videoFrame.close();
      } catch (_) {}
      return;
    }
    const ts = videoFrame.timestamp;
    const meta = h264MetaByTs.get(ts) || lastH264Event;
    for (const key of h264MetaByTs.keys()) {
      if (key <= ts) h264MetaByTs.delete(key);
    }
    h264ConsecutiveErrors = 0;
    if (displayPending) {
      try {
        displayPending.bitmap.close?.();
      } catch (_) {}
    }
    displayPending = { bitmap: videoFrame, event: meta };
    scheduleRender();
  }

  function onH264DecoderError(owner, _err) {
    if (videoDecode !== owner) return;
    clearVideoDecoder();
    h264AwaitingKeyframe = true;
    if (h264HwAccel === "prefer-hardware") {
      // Some TV-box/mobile HW decoders accept isConfigSupported but fail at runtime
      // on high-res or high-profile streams; relax to no-preference before falling back to JPEG.
      h264HwAccel = "no-preference";
      state.hwAccel = h264HwAccel;
      h264ConsecutiveErrors = 0;
      if (connected) requestKeyframeThrottled();
      return;
    }
    h264ConsecutiveErrors += 1;
    if (h264ConsecutiveErrors >= 3 && connected) {
      h264Fallback = true;
      try {
        sendRequestJpeg();
      } catch (_) {}
    } else if (connected) {
      requestKeyframeThrottled();
    }
  }

  function enqueueH264Frame(event, data) {
    if (h264Fallback) return;
    if (jpegRawQueue.length || jpegDisplayQueue.length || lastJpegSeq !== null) {
      clearJpegQueue();
    }
    const info = scanAnnexB(data);
    const isKey = Boolean(event.keyframe || (info.hasIdr && info.hasSps));
    if (!isKey) {
      if (!videoDecode || videoDecode.decoder.state !== "configured" || h264AwaitingKeyframe) {
        requestKeyframeThrottled();
        return;
      }
      if (lastH264Seq !== null && event.seq !== lastH264Seq + 1) {
        h264AwaitingKeyframe = true;
        requestKeyframeThrottled();
        return;
      }
      if (videoDecode.decoder.decodeQueueSize > MAX_H264_QUEUE) {
        clearVideoDecoder();
        h264AwaitingKeyframe = true;
        requestKeyframeThrottled();
        return;
      }
    } else {
      const codec = info.codec || videoDecode?.codec || "avc1.640028";
      const key = `${codec}/${event.width}/${event.height}`;
      if (!videoDecode || videoDecode.key !== key || videoDecode.decoder.state !== "configured") {
        clearVideoDecoder();
        const current = { key, codec, decoder: null };
        current.decoder = new VideoDecoder({
          output: (frame) => onH264FrameOutput(current, frame),
          error: (error) => onH264DecoderError(current, error),
        });
        videoDecode = current;
        try {
          current.decoder.configure(h264Config(codec));
        } catch (error) {
          onH264DecoderError(current, error);
          return;
        }
      }
      h264AwaitingKeyframe = false;
    }

    lastH264Seq = event.seq;
    lastH264Event = event;
    const ts = Math.round(event.seq * 16667);
    h264MetaByTs.set(ts, event);
    if (h264MetaByTs.size > MAX_H264_META) {
      const oldest = h264MetaByTs.keys().next().value;
      h264MetaByTs.delete(oldest);
    }
    try {
      videoDecode.decoder.decode(
        new EncodedVideoChunk({
          type: isKey ? "key" : "delta",
          timestamp: ts,
          data,
        }),
      );
    } catch (error) {
      onH264DecoderError(videoDecode, error);
    }
  }

  function isFullRect(event) {
    const frameWidth = event.frame_width ?? event.width;
    const frameHeight = event.frame_height ?? event.height;
    return (
      event.x === 0 &&
      event.y === 0 &&
      event.width === frameWidth &&
      event.height === frameHeight
    );
  }

  function enqueueJpegFrame(event, bytes) {
    if (videoDecode) {
      clearVideoDecoder();
      h264AwaitingKeyframe = true;
      lastH264Seq = null;
    }
    const full = isFullRect(event);
    if (full) {
      jpegRawQueue.length = 0;
      jpegAwaitingFull = false;
      jpegRawQueue.push({ event, bytes, isFull: true });
      lastJpegSeq = event.seq;
    } else {
      if (
        jpegAwaitingFull ||
        (lastJpegSeq !== null && event.seq !== lastJpegSeq + 1) ||
        jpegRawQueue.length >= MAX_JPEG_QUEUE
      ) {
        jpegRawQueue.length = 0;
        jpegAwaitingFull = true;
        requestKeyframeThrottled();
        return;
      }
      jpegRawQueue.push({ event, bytes, isFull: false });
      lastJpegSeq = event.seq;
    }
    pumpJpegDecode();
  }

  async function pumpJpegDecode() {
    if (jpegDecodeBusy) return;
    jpegDecodeBusy = true;
    try {
      while (connected && jpegRawQueue.length > 0) {
        const item = jpegRawQueue.shift();
        const frameSocket = socket;
        let bitmap;
        try {
          bitmap = await decodeJpegBytes(item.bytes);
        } catch (_) {
          continue;
        }
        if (socket !== frameSocket || !connected) {
          bitmap.close?.();
          continue;
        }
        if (item.isFull) {
          for (const entry of jpegDisplayQueue) {
            try {
              entry.bitmap.close?.();
            } catch (_) {}
          }
          jpegDisplayQueue.length = 0;
        }
        jpegDisplayQueue.push({ bitmap, event: item.event });
        scheduleRender();
      }
    } finally {
      jpegDecodeBusy = false;
      if (connected && jpegRawQueue.length > 0) pumpJpegDecode();
    }
  }

  function compileGlShader(gl, type, source) {
    const shader = gl.createShader(type);
    if (!shader) return null;
    gl.shaderSource(shader, source);
    gl.compileShader(shader);
    if (!gl.getShaderParameter(shader, gl.COMPILE_STATUS)) {
      gl.deleteShader(shader);
      return null;
    }
    return shader;
  }

  function disposeWebGlState() {
    if (!glState) return;
    const { gl, program, texture, buffer } = glState;
    try {
      if (texture) gl.deleteTexture(texture);
      if (buffer) gl.deleteBuffer(buffer);
      if (program) gl.deleteProgram(program);
    } catch (_) {}
    glState = null;
  }

  function initWebGl(canvas) {
    if (webglFailed) return null;
    if (glState) return glState.lost ? null : glState;
    const attrs = {
      alpha: false,
      antialias: false,
      depth: false,
      stencil: false,
      desynchronized: true,
      powerPreference: "high-performance",
      preserveDrawingBuffer: false,
    };
    let gl = null;
    let kind = "";
    try {
      gl = canvas.getContext("webgl2", attrs);
      if (gl) {
        kind = "webgl2";
      } else {
        gl = canvas.getContext("webgl", attrs);
        if (gl) kind = "webgl";
      }
    } catch (_) {
      gl = null;
    }
    if (!gl) {
      webglFailed = true;
      state.gpuRenderer = "2d";
      return null;
    }

    const vsSrc = [
      "attribute vec2 a_pos;",
      "attribute vec2 a_uv;",
      "varying vec2 v_uv;",
      "void main() {",
      "  gl_Position = vec4(a_pos, 0.0, 1.0);",
      "  v_uv = a_uv;",
      "}",
    ].join("\n");
    const fsSrc = [
      "precision mediump float;",
      "uniform sampler2D u_tex;",
      "varying vec2 v_uv;",
      "void main() {",
      "  gl_FragColor = vec4(texture2D(u_tex, v_uv).rgb, 1.0);",
      "}",
    ].join("\n");

    const vs = compileGlShader(gl, gl.VERTEX_SHADER, vsSrc);
    const fs = compileGlShader(gl, gl.FRAGMENT_SHADER, fsSrc);
    if (!vs || !fs) {
      if (vs) gl.deleteShader(vs);
      if (fs) gl.deleteShader(fs);
      webglFailed = true;
      state.gpuRenderer = "2d";
      return null;
    }

    const program = gl.createProgram();
    gl.attachShader(program, vs);
    gl.attachShader(program, fs);
    gl.linkProgram(program);
    gl.deleteShader(vs);
    gl.deleteShader(fs);
    if (!gl.getProgramParameter(program, gl.LINK_STATUS)) {
      gl.deleteProgram(program);
      webglFailed = true;
      state.gpuRenderer = "2d";
      return null;
    }

    const buffer = gl.createBuffer();
    gl.bindBuffer(gl.ARRAY_BUFFER, buffer);
    // Triangle strip full-screen quad with top-down UVs (UNPACK_FLIP_Y_WEBGL = false).
    const verts = new Float32Array([
      -1, -1, 0, 1,
       1, -1, 1, 1,
      -1,  1, 0, 0,
       1,  1, 1, 0,
    ]);
    gl.bufferData(gl.ARRAY_BUFFER, verts, gl.STATIC_DRAW);

    gl.useProgram(program);
    const posLoc = gl.getAttribLocation(program, "a_pos");
    const uvLoc = gl.getAttribLocation(program, "a_uv");
    gl.enableVertexAttribArray(posLoc);
    gl.vertexAttribPointer(posLoc, 2, gl.FLOAT, false, 16, 0);
    gl.enableVertexAttribArray(uvLoc);
    gl.vertexAttribPointer(uvLoc, 2, gl.FLOAT, false, 16, 8);

    const texture = gl.createTexture();
    gl.bindTexture(gl.TEXTURE_2D, texture);
    gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_S, gl.CLAMP_TO_EDGE);
    gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_T, gl.CLAMP_TO_EDGE);
    gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MIN_FILTER, gl.LINEAR);
    gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MAG_FILTER, gl.LINEAR);
    gl.pixelStorei(gl.UNPACK_FLIP_Y_WEBGL, false);
    gl.uniform1i(gl.getUniformLocation(program, "u_tex"), 0);

    if (!glListenersAttached) {
      glListenersAttached = true;
      canvas.addEventListener("webglcontextlost", (ev) => {
        ev.preventDefault();
        if (glState) glState.lost = true;
        if (connected) requestKeyframeThrottled();
      });
      canvas.addEventListener("webglcontextrestored", () => {
        disposeWebGlState();
        initWebGl(canvas);
        if (connected) requestKeyframeThrottled();
      });
    }

    glState = {
      gl,
      kind,
      program,
      buffer,
      texture,
      texWidth: 0,
      texHeight: 0,
      lost: false,
    };
    state.gpuRenderer = kind;
    return glState;
  }

  function drawBitmapGl(canvas, bitmap, event, frameWidth, frameHeight, full) {
    const renderer = initWebGl(canvas);
    if (!renderer) return false;
    const { gl } = renderer;
    try {
      gl.viewport(0, 0, frameWidth, frameHeight);
      gl.bindTexture(gl.TEXTURE_2D, renderer.texture);
      if (renderer.texWidth !== frameWidth || renderer.texHeight !== frameHeight) {
        if (!full) return false;
        gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGBA, gl.RGBA, gl.UNSIGNED_BYTE, bitmap);
        renderer.texWidth = frameWidth;
        renderer.texHeight = frameHeight;
      } else if (full) {
        gl.texSubImage2D(gl.TEXTURE_2D, 0, 0, 0, gl.RGBA, gl.UNSIGNED_BYTE, bitmap);
      } else {
        gl.texSubImage2D(gl.TEXTURE_2D, 0, event.x, event.y, gl.RGBA, gl.UNSIGNED_BYTE, bitmap);
      }
      gl.drawArrays(gl.TRIANGLE_STRIP, 0, 4);
      return true;
    } catch (_) {
      disposeWebGlState();
      webglFailed = true;
      state.gpuRenderer = "2d";
      return false;
    }
  }

  function drawBitmap(bitmap, event) {
    const frameWidth = event.frame_width ?? event.width;
    const frameHeight = event.frame_height ?? event.height;
    const full = isFullRect(event);
    const canvas = $("screen");
    if (canvas.width !== frameWidth || canvas.height !== frameHeight) {
      // Resizing clears the canvas, so a patch without a matching base image
      // would float over an empty backdrop; wait for the next full frame.
      if (!full) return;
      canvas.width = frameWidth;
      canvas.height = frameHeight;
      screenContext = null;
      if (glState) {
        glState.texWidth = 0;
        glState.texHeight = 0;
      }
    }
    if (!webglFailed && drawBitmapGl(canvas, bitmap, event, frameWidth, frameHeight, full)) {
      $("canvas-empty").hidden = true;
      return;
    }
    if (!screenContext) {
      screenContext =
        canvas.getContext("2d", { alpha: false, desynchronized: true }) ||
        canvas.getContext("2d", { alpha: false });
      state.gpuRenderer = "2d";
    }
    if (full) {
      screenContext.drawImage(bitmap, 0, 0, frameWidth, frameHeight);
    } else {
      screenContext.drawImage(bitmap, event.x, event.y, event.width, event.height);
    }
    $("canvas-empty").hidden = true;
  }

  function recordRenderedFrame(event, now) {
    currentMonitorId = event.monitor_id;
    frameCount = event.frames;
    const bytes = event.bytes ?? event.jpeg_bytes ?? 0;
    const frameWidth = event.frame_width ?? event.width;
    const frameHeight = event.frame_height ?? event.height;

    state.frames = frameCount;
    state.lastFrameWidth = frameWidth;
    state.lastFrameHeight = frameHeight;
    state.lastFrameBytes = bytes;
    state.codec = event.codec;
    lastFrame = {
      width: event.width,
      height: event.height,
      jpegBytes: bytes,
      codec: event.codec,
      seq: event.seq,
      monitorId: event.monitor_id,
      timestamp: Date.now(),
    };

    fpsWindowFrames += 1;
    if (!fpsWindowStart) fpsWindowStart = now;
    const elapsed = now - fpsWindowStart;
    if (elapsed >= 1000) {
      currentFps = Math.round((fpsWindowFrames * 1000) / elapsed);
      state.fps = currentFps;
      fpsWindowStart = now;
      fpsWindowFrames = 0;
    }

    if (now - lastHudAt >= HUD_UPDATE_INTERVAL_MS || frameCount <= 2) {
      lastHudAt = now;
      const rttPart = lastRttMs !== null ? ` · ${lastRttMs} ms` : "";
      $("frame-stats").textContent = `${frameCount} 帧`;
      $("frame-meta").textContent =
        `${frameWidth}×${frameHeight} · ${String(event.codec || "").toUpperCase()} · ${currentFps} fps${rttPart} · ${bytes.toLocaleString()} B`;
    }
  }

  function scheduleRender() {
    if (!screenRaf && connected) {
      screenRaf = requestAnimationFrame(renderTick);
    }
  }

  function renderTick() {
    screenRaf = 0;
    if (!connected) return;
    const now = performance.now();
    if (lastRenderAt && now - lastRenderAt < MIN_RENDER_INTERVAL_MS) {
      if (displayPending || jpegDisplayQueue.length > 0) {
        screenRaf = requestAnimationFrame(renderTick);
      }
      return;
    }
    if (displayPending || jpegDisplayQueue.length > 0) {
      lastRenderAt = now;
    }
    if (displayPending) {
      const entry = displayPending;
      displayPending = null;
      try {
        if (entry.event) drawBitmap(entry.bitmap, entry.event);
      } finally {
        try {
          entry.bitmap.close?.();
        } catch (_) {}
      }
      if (entry.event) recordRenderedFrame(entry.event, now);
    } else {
      while (jpegDisplayQueue.length > 0) {
        const entry = jpegDisplayQueue.shift();
        try {
          drawBitmap(entry.bitmap, entry.event);
        } finally {
          try {
            entry.bitmap.close?.();
          } catch (_) {}
        }
        recordRenderedFrame(entry.event, now);
      }
    }
    if (displayPending || jpegDisplayQueue.length > 0) {
      scheduleRender();
    }
  }

  // ---- Hardware CSS Cursor (;cursor=meta) ----
  function targetCursorSize(origW, origH, hx, hy, scale) {
    if (!origW || !origH) return { width: 16, height: 16, hx: 0, hy: 0 };
    const s = Number.isFinite(scale) && scale > 0 ? scale : 1;
    const rawW = origW * s;
    const rawH = origH * s;
    const rawLong = Math.max(rawW, rawH, 1);
    const minLong = Math.min(Math.max(origW, origH), 24);
    const maxLong = 64;
    let factor = 1;
    if (rawLong > maxLong) factor = maxLong / rawLong;
    else if (rawLong < minLong) factor = minLong / rawLong;
    const width = Math.max(1, Math.min(64, Math.round(rawW * factor)));
    const height = Math.max(1, Math.min(64, Math.round(rawH * factor)));
    const scaledHx = Math.max(0, Math.min(width - 1, Math.round((hx * width) / origW)));
    const scaledHy = Math.max(0, Math.min(height - 1, Math.round((hy * height) / origH)));
    return { width, height, hx: scaledHx, hy: scaledHy };
  }

  async function buildCursorCss(shape, target) {
    const key = `${target.width}x${target.height}@${target.hx},${target.hy}`;
    const cached = shape.cssCache.get(key);
    if (cached) return cached;
    let dataUrl;
    if (
      target.width === shape.width &&
      target.height === shape.height &&
      shape.width <= 64 &&
      shape.height <= 64
    ) {
      dataUrl = `data:image/png;base64,${bytesToBase64(shape.pngBytes)}`;
    } else {
      const bitmap = await createImageBitmap(new Blob([shape.pngBytes], { type: "image/png" }));
      try {
        if (!cursorResizeCanvas) cursorResizeCanvas = document.createElement("canvas");
        cursorResizeCanvas.width = target.width;
        cursorResizeCanvas.height = target.height;
        const ctx = cursorResizeCanvas.getContext("2d");
        ctx.clearRect(0, 0, target.width, target.height);
        ctx.drawImage(bitmap, 0, 0, target.width, target.height);
        dataUrl = cursorResizeCanvas.toDataURL("image/png");
      } finally {
        bitmap.close?.();
      }
    }
    const css = `url("${dataUrl}") ${target.hx} ${target.hy}, default`;
    shape.cssCache.set(key, css);
    return css;
  }

  function applyCursorStyle() {
    const canvas = $("screen");
    if (!canvas) return;
    if (!connected || !pointerInsideCanvas) {
      canvas.style.cursor = "";
      return;
    }
    if (!cursorMetaActive) {
      canvas.style.cursor = "none";
      return;
    }
    if (!activeCursorVisible) {
      canvas.style.cursor = "none";
      return;
    }
    canvas.style.cursor = activeCursorCss || "default";
  }

  function refreshActiveCursorCss() {
    const shape = cursorShapes.get(activeCursorHash);
    if (!shape) {
      activeCursorCss = "default";
      applyCursorStyle();
      return;
    }
    const canvas = $("screen");
    const box = canvas ? imageContentRect(canvas) : null;
    const scale = box && canvas.width ? box.width / canvas.width : 1;
    const target = targetCursorSize(
      shape.width,
      shape.height,
      shape.hotspotX,
      shape.hotspotY,
      scale,
    );
    const token = ++cursorStyleToken;
    buildCursorCss(shape, target)
      .then((css) => {
        if (token !== cursorStyleToken) return;
        activeCursorCss = css;
        applyCursorStyle();
      })
      .catch(() => {
        if (token !== cursorStyleToken) return;
        activeCursorCss = "default";
        applyCursorStyle();
      });
  }

  function updateTouchCursorOverlay() {
    const img = $("remote-cursor");
    if (!img) return;
    if (
      !connected ||
      !cursorMetaActive ||
      !touchSessionActive ||
      !activeCursorVisible ||
      !lastCursorPos
    ) {
      img.hidden = true;
      return;
    }
    const shape = cursorShapes.get(lastCursorPos.hash);
    const canvas = $("screen");
    const wrap = $("canvas-wrap");
    const box = canvas ? imageContentRect(canvas) : null;
    if (!shape || !box || !wrap || !canvas.width || !canvas.height) {
      img.hidden = true;
      return;
    }
    const wrapRect = wrap.getBoundingClientRect();
    const scaleX = box.width / canvas.width;
    const scaleY = box.height / canvas.height;
    const target = targetCursorSize(
      shape.width,
      shape.height,
      shape.hotspotX,
      shape.hotspotY,
      scaleX,
    );
    if (img.dataset.hash !== lastCursorPos.hash) {
      img.src = `data:image/png;base64,${bytesToBase64(shape.pngBytes)}`;
      img.dataset.hash = lastCursorPos.hash;
    }
    const x = box.left - wrapRect.left + lastCursorPos.x * scaleX - target.hx;
    const y = box.top - wrapRect.top + lastCursorPos.y * scaleY - target.hy;
    img.style.width = `${target.width}px`;
    img.style.height = `${target.height}px`;
    img.style.transform = `translate3d(${Math.round(x)}px, ${Math.round(y)}px, 0)`;
    img.hidden = false;
  }

  function clearCursorState() {
    cursorMetaActive = false;
    state.cursorMeta = false;
    cursorShapes.clear();
    requestedCursorShapes.clear();
    activeCursorHash = "0";
    activeCursorVisible = true;
    activeCursorCss = "default";
    lastCursorPos = null;
    cursorStyleToken += 1;
    const screen = $("screen");
    if (screen) screen.style.cursor = "";
    const img = $("remote-cursor");
    if (img) {
      img.hidden = true;
      img.removeAttribute("data-hash");
    }
  }

  // Drops all in-flight frame state so a stale decoded frame can never be
  // drawn after a disconnect or into a new session.
  function clearDisplayState() {
    if (screenRaf) {
      cancelAnimationFrame(screenRaf);
      screenRaf = 0;
    }
    h264Fallback = false;
    h264AwaitingKeyframe = true;
    lastH264Seq = null;
    h264ConsecutiveErrors = 0;
    lastH264Event = null;
    lastKeyframeReqAt = 0;
    clearVideoDecoder();
    clearJpegQueue();
    if (displayPending) {
      try {
        displayPending.bitmap.close?.();
      } catch (_) {}
      displayPending = null;
    }
    state.plainVideo = false;
    state.codec = "";
    state.fps = 0;
    state.rttMs = null;
    lastRttMs = null;
    pingSentAt.clear();
    fpsWindowStart = 0;
    fpsWindowFrames = 0;
    currentFps = 0;
    lastRenderAt = 0;
    lastHudAt = 0;
    if (glState) {
      glState.texWidth = 0;
      glState.texHeight = 0;
    }
    clearCursorState();
  }

  function handleHostEvent(event, hasBinaryPayload) {
    if (event.kind === "welcome") {
      const expectedVer = wasm.exports.aurora_protocol_version?.() ?? 7;
      if (event.version !== expectedVer) {
        throw new Error(
          `版本不一致，被控端为 ${event.app_version || "unknown"}（协议 v${event.version}），` +
          `当前客户端协议 v${expectedVer}，请使用相同版本`,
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
      sendSetQuality(92, 3840, 60, -1);
      // Kick off an immediate ping to populate RTT in the HUD.
      pingSequence += 1;
      pingSentAt.set(pingSequence, performance.now());
      sendPing(pingSequence);
      return;
    }
    if (event.kind === "plain_video_enabled") {
      state.plainVideo = true;
      return;
    }
    if (event.kind === "frame") {
      if (event.codec === "h264") {
        const bytes = hasBinaryPayload ? readBinaryOutputCopy() : b64ToBytes(event.h264_base64);
        enqueueH264Frame(event, bytes);
      } else {
        const bytes = hasBinaryPayload ? readBinaryOutputCopy() : b64ToBytes(event.jpeg_base64);
        enqueueJpegFrame(event, bytes);
      }
      return;
    }
    if (event.kind === "cursor_shape") {
      cursorMetaActive = true;
      state.cursorMeta = true;
      const hash = String(event.hash || "0");
      const pngBytes = hasBinaryPayload ? readBinaryOutputCopy() : b64ToBytes(event.png_base64);
      if (cursorShapes.size >= MAX_CURSOR_CACHE && !cursorShapes.has(hash)) {
        const oldest = cursorShapes.keys().next().value;
        cursorShapes.delete(oldest);
      }
      cursorShapes.set(hash, {
        width: event.width,
        height: event.height,
        hotspotX: event.hotspot_x,
        hotspotY: event.hotspot_y,
        pngBytes,
        cssCache: new Map(),
      });
      requestedCursorShapes.delete(hash);
      if (hash === activeCursorHash || activeCursorHash === "0") {
        activeCursorHash = hash;
        refreshActiveCursorCss();
      }
      updateTouchCursorOverlay();
      return;
    }
    if (event.kind === "cursor_pos") {
      cursorMetaActive = true;
      state.cursorMeta = true;
      const hash = String(event.hash || "0");
      lastCursorPos = {
        monitorId: event.monitor_id,
        x: event.x,
        y: event.y,
        visible: Boolean(event.visible),
        hash,
      };
      activeCursorVisible = Boolean(event.visible);
      if (hash !== "0" && hash !== activeCursorHash) {
        activeCursorHash = hash;
        if (cursorShapes.has(hash)) {
          refreshActiveCursorCss();
        } else if (!requestedCursorShapes.has(hash)) {
          requestedCursorShapes.add(hash);
          try {
            sendRequestCursorShape(hash);
          } catch (_) {}
        }
      }
      applyCursorStyle();
      updateTouchCursorOverlay();
      return;
    }
    if (event.kind === "pong") {
      lastPongAt = Date.now();
      const sent = pingSentAt.get(event.sequence);
      if (typeof sent === "number") {
        lastRttMs = Math.max(0, Math.round(performance.now() - sent));
        state.rttMs = lastRttMs;
        pingSentAt.delete(event.sequence);
      }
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

  function handleHostPayload(base64) {
    const event = call1("aurora_open_host", base64);
    handleHostEvent(event, false);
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

  function completeHandshake2(msg2Base64) {
    const result = call1("aurora_handshake2", msg2Base64);
    sendPayload(result.msg3);
    let clientOs = navigator.platform || "browser";
    if (advertisesH264) clientOs += ";video=h264";
    clientOs += ";video=plain;cursor=meta";
    const hello = call2("aurora_seal_hello", "Aurora Desk Browser", clientOs);
    sendPayload(hello.payload);
    handshakeStage = "awaiting_welcome";
  }

  function handleEncrypted(base64) {
    if (handshakeStage === "awaiting_msg2") {
      completeHandshake2(base64);
      return;
    }
    if (handshakeStage === "awaiting_welcome" || handshakeStage === "ready") {
      if (handshakeStage === "awaiting_welcome") handshakeStage = "ready";
      handleHostPayload(base64);
      return;
    }
    throw new Error("收到意外的加密数据");
  }

  function handleBinaryFrame(arrayBuffer) {
    if (handshakeStage === "awaiting_msg2") {
      completeHandshake2(bytesToBase64(new Uint8Array(arrayBuffer)));
      return;
    }
    if (handshakeStage === "awaiting_welcome" || handshakeStage === "ready") {
      if (handshakeStage === "awaiting_welcome") handshakeStage = "ready";
      const event = openHostBinary(arrayBuffer);
      handleHostEvent(event, true);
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
    clearDisplayState();
    pendingPointer = null;
    pressedButtons.clear();
    if (pointerTimer) {
      clearTimeout(pointerTimer);
      pointerTimer = 0;
    }
    lastPointerSentAt = 0;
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
    let code = $("code-input").value.trim();
    let password = $("password-input").value;
    if (!password) {
      const pair = parseSharePair(code);
      if (pair) {
        code = pair.code;
        password = pair.password;
        $("code-input").value = formatSessionCode(pair.code);
        $("password-input").value = pair.password;
      }
    }
    const unsupported = browserSupportError();
    if (unsupported) return setHint(unsupported, true);
    if (!code) return setHint("请输入会话码", true);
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
            handleBinaryFrame(event.data);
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
        pingSentAt.set(pingSequence, performance.now());
        if (pingSentAt.size > 16) {
          const oldest = pingSentAt.keys().next().value;
          pingSentAt.delete(oldest);
        }
        try {
          sendPing(pingSequence);
        } catch (_) {}
        if (Date.now() - lastPongAt > 30000) {
          failSession(new Error("心跳超时，远端无响应"));
        }
      }, 8000);
    } catch (error) {
      failSession(error);
    }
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
    return { monitor_id: currentMonitorId, x, y };
  }

  // Leading-edge + 8ms coalesced pointer dispatch: immediate send when idle,
  // coalesced to ~125Hz during rapid motion.
  function queuePointerMove(event) {
    if (!connected) return;
    pendingPointer = { x: event.clientX, y: event.clientY };
    const elapsed = performance.now() - lastPointerSentAt;
    if (elapsed >= POINTER_MIN_INTERVAL_MS && socket && socket.bufferedAmount <= POINTER_BUFFER_LIMIT) {
      flushPointerMove();
    } else if (!pointerTimer) {
      const wait = Math.max(1, POINTER_MIN_INTERVAL_MS - elapsed);
      pointerTimer = setTimeout(flushPointerMove, wait);
    }
  }

  function flushPointerMove() {
    if (pointerTimer) {
      clearTimeout(pointerTimer);
      pointerTimer = 0;
    }
    if (!pendingPointer || !connected) return;
    if (!socket || socket.readyState !== WebSocket.OPEN) return;
    if (socket.bufferedAmount > POINTER_BUFFER_LIMIT) {
      pointerTimer = setTimeout(flushPointerMove, POINTER_MIN_INTERVAL_MS);
      return;
    }
    const { x, y } = pendingPointer;
    pendingPointer = null;
    const command = pointerCommand(x, y);
    if (command) {
      lastPointerSentAt = performance.now();
      sendPointerMove(command.monitor_id, command.x, command.y);
    }
  }

  function sendButton(event, button, action) {
    sendButtonAt(event.clientX, event.clientY, button, action);
  }

  function sendButtonAt(clientX, clientY, button, action) {
    pendingPointer = null;
    if (pointerTimer) {
      clearTimeout(pointerTimer);
      pointerTimer = 0;
    }
    const command = pointerCommand(clientX, clientY);
    if (command) {
      lastPointerSentAt = performance.now();
      sendPointerMove(command.monitor_id, command.x, command.y);
    }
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
      pointerInsideCanvas = Boolean(
        box &&
          event.clientX >= box.left &&
          event.clientX <= box.left + box.width &&
          event.clientY >= box.top &&
          event.clientY <= box.top + box.height,
      );
      applyCursorStyle();
      queuePointerMove(event);
    });
    canvas.addEventListener("mouseleave", () => {
      pointerInsideCanvas = false;
      applyCursorStyle();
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
        if (pendingPointer) flushPointerMove();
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
    window.addEventListener("resize", () => {
      if (connected && cursorMetaActive) {
        refreshActiveCursorCss();
        updateTouchCursorOverlay();
      }
    });
    installTouchHandlers();
  }

  // ---- 移动端 / 触控 / 电视盒子 ----
  function setViewZoom(zoom) {
    viewZoom = Math.min(4, Math.max(0.5, zoom));
    const canvas = $("screen");
    canvas.style.transformOrigin = "0 0";
    canvas.style.transform = `scale(${viewZoom})`;
    if (connected && cursorMetaActive) {
      refreshActiveCursorCss();
      updateTouchCursorOverlay();
    }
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
      updateTouchCursorOverlay();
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
      if (touchPointers.size === 0) twoFingerUsed = false;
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
        sendBye();
      } catch (_) {}
    }
    closeSocket();
    showConnect("已断开");
    setStatus("未连接", null);
  }

  function handleCodePaste(event) {
    const text = event.clipboardData?.getData("text") || "";
    const pair = parseSharePair(text);
    if (!pair) return;
    event.preventDefault();
    $("code-input").value = formatSessionCode(pair.code);
    $("password-input").value = pair.password;
    setHint(
      pair.password ? "已自动识别会话码与密码。" : "已自动识别会话码（无密码）。",
      false,
    );
  }

  function boot() {
    $("code-input").addEventListener("paste", handleCodePaste);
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
    if (launch.autoconnect) {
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
