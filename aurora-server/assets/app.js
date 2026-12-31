"use strict"; // 启用严格模式

(() => { // 执行语句
  const $ = (id) => document.getElementById(id); // 声明常量 $
  const encoder = new TextEncoder(); // 声明常量 encoder
  const decoder = new TextDecoder(); // 声明常量 decoder
  const ADMIN_HANDOFF_KEY = "aurora.admin.handoff"; // 声明常量 ADMIN_HANDOFF_KEY
  const POINTER_MIN_INTERVAL_MS = 8; // 声明常量 POINTER_MIN_INTERVAL_MS
  const POINTER_BUFFER_LIMIT = 32 * 1024; // 声明常量 POINTER_BUFFER_LIMIT
  const KEYFRAME_REQ_COOLDOWN_MS = 2500; // 声明常量 KEYFRAME_REQ_COOLDOWN_MS
  const HUD_UPDATE_INTERVAL_MS = 250; // 声明常量 HUD_UPDATE_INTERVAL_MS
  const MIN_RENDER_INTERVAL_MS = 1000 / 120; // 声明常量 MIN_RENDER_INTERVAL_MS
  const MAX_CURSOR_CACHE = 64; // 声明常量 MAX_CURSOR_CACHE
  const MAX_H264_QUEUE = 6; // 声明常量 MAX_H264_QUEUE
  const MAX_H264_META = 32; // 声明常量 MAX_H264_META
  const MAX_JPEG_QUEUE = 4; // 声明常量 MAX_JPEG_QUEUE

  let wasm = null; // 声明变量 wasm
  let loadPromise = null; // 声明变量 loadPromise
  let socket = null; // 声明变量 socket
  let connected = false; // 声明变量 connected
  let viewerVisible = false; // 声明变量 viewerVisible
  let handshakeStage = "idle"; // 声明变量 handshakeStage
  let pendingPointer = null; // 声明变量 pendingPointer
  let pointerTimer = 0; // 声明变量 pointerTimer
  let lastPointerSentAt = 0; // 声明变量 lastPointerSentAt
  let pointerInsideCanvas = false; // 声明变量 pointerInsideCanvas
  const pressedButtons = new Set(); // 声明常量 pressedButtons
  let pingTimer = 0; // 声明变量 pingTimer
  let pingSequence = 0; // 声明变量 pingSequence
  let lastPongAt = Date.now(); // 声明变量 lastPongAt
  const pingSentAt = new Map(); // 声明常量 pingSentAt
  let lastRttMs = null; // 声明变量 lastRttMs
  let frameCount = 0; // 声明变量 frameCount
  let lastFrame = null; // 声明变量 lastFrame
  let currentMonitorId = 0; // 声明变量 currentMonitorId
  let expectedCode = ""; // 声明变量 expectedCode

  // Video decoding & rendering state（中文说明：状态、视频）
  let advertisesH264 = false; // 声明变量 advertisesH264
  let h264HwAccel = "prefer-hardware"; // 声明变量 h264HwAccel
  let h264Fallback = false; // 声明变量 h264Fallback
  let videoDecode = null; // 声明变量 videoDecode
  let h264AwaitingKeyframe = true; // 声明变量 h264AwaitingKeyframe
  let lastH264Seq = null; // 声明变量 lastH264Seq
  let h264ConsecutiveErrors = 0; // 声明变量 h264ConsecutiveErrors
  const h264MetaByTs = new Map(); // 声明常量 h264MetaByTs
  let lastH264Event = null; // 声明变量 lastH264Event
  let lastKeyframeReqAt = 0; // 声明变量 lastKeyframeReqAt

  let jpegRawQueue = []; // 声明变量 jpegRawQueue
  let jpegDisplayQueue = []; // 声明变量 jpegDisplayQueue
  let jpegDecodeBusy = false; // 声明变量 jpegDecodeBusy
  let jpegAwaitingFull = false; // 声明变量 jpegAwaitingFull
  let lastJpegSeq = null; // 声明变量 lastJpegSeq

  let displayPending = null; // 声明变量 displayPending
  let screenRaf = 0; // 声明变量 screenRaf
  let lastRenderAt = 0; // 声明变量 lastRenderAt
  let screenContext = null; // 声明变量 screenContext
  let glState = null; // 声明变量 glState
  let webglFailed = false; // 声明变量 webglFailed
  let glListenersAttached = false; // 声明变量 glListenersAttached
  let lastHudAt = 0; // 声明变量 lastHudAt
  let fpsWindowStart = 0; // 声明变量 fpsWindowStart
  let fpsWindowFrames = 0; // 声明变量 fpsWindowFrames
  let currentFps = 0; // 声明变量 currentFps

  // Remote hardware CSS cursor state (;cursor=meta)（中文说明：状态、光标）
  let cursorMetaActive = false; // 声明变量 cursorMetaActive
  const cursorShapes = new Map(); // 声明常量 cursorShapes
  const requestedCursorShapes = new Set(); // 声明常量 requestedCursorShapes
  let activeCursorHash = "0"; // 声明变量 activeCursorHash
  let activeCursorVisible = true; // 声明变量 activeCursorVisible
  let activeCursorCss = "default"; // 声明变量 activeCursorCss
  let lastCursorPos = null; // 声明变量 lastCursorPos
  let cursorResizeCanvas = null; // 声明变量 cursorResizeCanvas
  let cursorStyleToken = 0; // 声明变量 cursorStyleToken

  // 移动端 / 触控状态
  let viewZoom = 1; // 声明变量 viewZoom
  const touchPointers = new Map(); // 声明常量 touchPointers
  let twoFinger = null; // 声明变量 twoFinger
  let twoFingerUsed = false; // 声明变量 twoFingerUsed
  let longPressTimer = 0; // 声明变量 longPressTimer
  let longPressFired = false; // 声明变量 longPressFired
  let lastTapAt = 0; // 声明变量 lastTapAt
  let lastTapPoint = null; // 声明变量 lastTapPoint
  let touchSessionActive = false; // 声明变量 touchSessionActive
  let touchSessionClear = 0; // 声明变量 touchSessionClear

  const state = { // 声明常量 state
    connected: false, // 执行语句
    connecting: false, // 执行语句
    frames: 0, // 执行语句
    lastFrameWidth: 0, // 执行语句
    lastFrameHeight: 0, // 执行语句
    lastFrameBytes: 0, // 执行语句
    hostName: "", // 执行语句
    error: "", // 执行语句
    codec: "", // 执行语句
    plainVideo: false, // 执行语句
    cursorMeta: false, // 执行语句
    fps: 0, // 执行语句
    rttMs: null, // 执行语句
    gpuRenderer: "", // 执行语句
    hwAccel: "", // 执行语句
  }; // 结束代码块
  window.__aurora = state; // 赋值 window.__aurora

  function setStatus(text, mode) { // 定义函数 setStatus
    $("status-text").textContent = text; // 赋值 $("status-text").text...
    const pill = $("conn-pill"); // 声明常量 pill
    pill.classList.remove("online", "offline"); // 执行语句
    if (mode) pill.classList.add(mode); // 条件判断
    state.connected = mode === "online"; // 赋值 state.connected
  } // 结束代码块

  function setHint(text, isError) { // 定义函数 setHint
    const hint = $("form-hint"); // 声明常量 hint
    hint.textContent = text; // 赋值 hint.textContent
    hint.classList.toggle("error", Boolean(isError)); // 执行语句
  } // 结束代码块

  function normalizeCode(value) { // 定义函数 normalizeCode
    return String(value || "") // 返回结果
      .toUpperCase() // 执行语句
      .replace(/[^0-9A-Z]/g, ""); // 执行语句
  } // 结束代码块

  function extractLabeledValue(lines, labels, preserveEmpty) { // 定义函数 extractLabeledValue
    for (const line of lines) { // 遍历循环
      const lower = line.toLowerCase(); // 声明常量 lower
      for (const label of labels) { // 遍历循环
        const idx = lower.indexOf(label); // 声明常量 idx
        if (idx === -1) continue; // 条件判断
        const after = line.slice(idx + label.length); // 声明常量 after
        const stripped = after.replace(/^[\s:：=＝]+/, ""); // 声明常量 stripped
        if (!stripped && preserveEmpty) { // 条件判断
          return { found: true, value: "" }; // 返回结果
        } // 结束代码块
        if (stripped) { // 条件判断
          return { found: true, value: stripped.trim() }; // 返回结果
        } // 结束代码块
      } // 结束代码块
    } // 结束代码块
    return { found: false, value: "" }; // 返回结果
  } // 结束代码块

  function parseSharePair(text) { // 定义函数 parseSharePair
    const raw = String(text || "").trim(); // 声明常量 raw
    if (!raw) return null; // 条件判断
    const lines = raw.split(/\r?\n/); // 声明常量 lines
    const codeMatch = extractLabeledValue(lines, ["会话码", "session code", "code"], false); // 声明常量 codeMatch
    const passMatch = extractLabeledValue(lines, ["密码", "password", "pass"], true); // 声明常量 passMatch

    let code = ""; // 声明变量 code
    if (codeMatch.found) { // 条件判断
      const token = codeMatch.value.split(/[\s，,；;|/\\]/)[0] || ""; // 声明常量 token
      const norm = normalizeCode(token); // 声明常量 norm
      if (norm.length === 9) code = norm; // 条件判断
    } // 结束代码块

    let password = passMatch.found ? passMatch.value : null; // 声明变量 password

    if (!code) { // 条件判断
      const tokens = raw.split(/[\s，,；;|/\\：:]+/).filter(Boolean); // 声明常量 tokens
      for (let i = 0; i < tokens.length; i += 1) { // 遍历循环
        const norm = normalizeCode(tokens[i]); // 声明常量 norm
        if (norm.length === 9) { // 条件判断
          code = norm; // 赋值 code
          if (password === null && i + 1 < tokens.length) { // 条件判断
            password = tokens.slice(i + 1).join(" "); // 赋值 password
          } // 结束代码块
          break; // 跳出循环或分支
        } // 结束代码块
      } // 结束代码块
    } // 结束代码块

    if (!code || password === null) return null; // 条件判断
    if (normalizeCode(password) === code && password.length <= 16) return null; // 条件判断
    return { code, password }; // 返回结果
  } // 结束代码块

  function takeLaunchOptions() { // 定义函数 takeLaunchOptions
    const query = new URLSearchParams(window.location.search); // 声明常量 query
    const code = normalizeCode(query.get("code") || ""); // 声明常量 code
    const autoconnectParam = query.get("autoconnect") === "1"; // 声明常量 autoconnectParam
    let password = ""; // 声明变量 password
    let autoconnect = false; // 声明变量 autoconnect
    try { // 异常捕获块
      const raw = sessionStorage.getItem(ADMIN_HANDOFF_KEY); // 声明常量 raw
      sessionStorage.removeItem(ADMIN_HANDOFF_KEY); // 执行语句
      if (raw && autoconnectParam && code) { // 条件判断
        const handoff = JSON.parse(raw); // 声明常量 handoff
        const fresh = // 声明常量 fresh
          handoff && // 执行语句
          typeof handoff.createdAt === "number" && // 执行语句
          Date.now() - handoff.createdAt >= 0 && // 执行语句
          Date.now() - handoff.createdAt < 60_000; // 执行语句
        if ( // 条件判断
          fresh && // 执行语句
          normalizeCode(handoff.code) === code && // 调用 normalizeCode
          typeof handoff.password === "string" // 执行语句
        ) { // 执行语句
          password = handoff.password; // 赋值 password
          autoconnect = true; // 赋值 autoconnect
        } // 结束代码块
      } // 结束代码块
    } catch (_) { // 捕获并处理异常
      password = ""; // 赋值 password
      autoconnect = false; // 赋值 autoconnect
    } // 结束代码块
    if (query.has("code") || query.has("autoconnect")) { // 条件判断
      query.delete("autoconnect"); // 执行语句
      const next = query.toString(); // 声明常量 next
      history.replaceState( // 执行语句
        null, // 执行语句
        "", // 执行语句
        `${window.location.pathname}${next ? `?${next}` : ""}`, // 执行语句
      ); // 执行语句
    } // 结束代码块
    return { code, password, autoconnect }; // 返回结果
  } // 结束代码块

  function showConnect(message) { // 定义函数 showConnect
    connected = false; // 赋值 connected
    viewerVisible = false; // 赋值 viewerVisible
    state.connecting = false; // 赋值 state.connecting
    state.connected = false; // 赋值 state.connected
    handshakeStage = "idle"; // 赋值 handshakeStage
    clearDisplayState(); // 调用 clearDisplayState
    $("viewer").hidden = true; // 赋值 $("viewer").hidden
    $("connect-panel").hidden = false; // 赋值 $("connect-panel").hi...
    $("kb-area").hidden = true; // 赋值 $("kb-area").hidden
    setViewZoom(1); // 调用 setViewZoom
    $("connect-button").disabled = false; // 赋值 $("connect-button").d...
    $("connect-button").textContent = "建立加密连接"; // 赋值 $("connect-button").t...
    if (message) setHint(message, true); // 条件判断
  } // 结束代码块

  function showViewer() { // 定义函数 showViewer
    connected = true; // 赋值 connected
    viewerVisible = true; // 赋值 viewerVisible
    state.connecting = false; // 赋值 state.connecting
    lastPongAt = Date.now(); // 赋值 lastPongAt
    fpsWindowStart = performance.now(); // 赋值 fpsWindowStart
    fpsWindowFrames = 0; // 赋值 fpsWindowFrames
    currentFps = 0; // 赋值 currentFps
    lastRenderAt = 0; // 赋值 lastRenderAt
    lastHudAt = 0; // 赋值 lastHudAt
    showStatusOnline(); // 调用 showStatusOnline
    $("connect-panel").hidden = true; // 赋值 $("connect-panel").hi...
    $("viewer").hidden = false; // 赋值 $("viewer").hidden
    $("canvas-wrap").focus(); // 调用 $
  } // 结束代码块

  function showStatusOnline() { // 定义函数 showStatusOnline
    setStatus("已连接 · 端到端加密", "online"); // 调用 setStatus
    state.connected = true; // 赋值 state.connected
  } // 结束代码块

  async function loadCore() { // 定义函数 loadCore
    if (loadPromise) return loadPromise; // 条件判断
    loadPromise = (async () => { // 赋值 loadPromise
      const response = await fetch("/assets/aurora_core.wasm", { cache: "no-store" }); // 声明常量 response
      if (!response.ok) throw new Error(`WASM 加载失败: HTTP ${response.status}`); // 条件判断
      const bytes = await response.arrayBuffer(); // 声明常量 bytes
      let instance = null; // 声明变量 instance
      const imports = { // 声明常量 imports
        env: { // 执行语句
          aurora_random_fill(ptr, len) { // 调用 aurora_random_fill
            try { // 异常捕获块
              if (!instance) return -1; // 条件判断
              const memory = instance.exports.memory; // 声明常量 memory
              const view = new Uint8Array(memory.buffer, ptr, len); // 声明常量 view
              globalThis.crypto.getRandomValues(view); // 执行语句
              return 0; // 返回结果
            } catch (_) { // 捕获并处理异常
              return -1; // 返回结果
            } // 结束代码块
          }, // 结束代码块
          aurora_now_ms() { // 调用 aurora_now_ms
            return Date.now(); // 返回结果
          }, // 结束代码块
        }, // 结束代码块
      }; // 结束代码块
      const result = await WebAssembly.instantiate(bytes, imports); // 声明常量 result
      instance = result.instance; // 赋值 instance
      wasm = instance; // 赋值 wasm
      if (typeof wasm.exports.aurora_self_test !== "function") { // 条件判断
        throw new Error("WASM 缺少 Aurora 协议导出"); // 抛出异常
      } // 结束代码块
      return wasm; // 返回结果
    })(); // 执行语句
    return loadPromise; // 返回结果
  } // 结束代码块

  function ensureCore() { // 定义函数 ensureCore
    if (!wasm) throw new Error("WASM 尚未加载"); // 条件判断
    return wasm; // 返回结果
  } // 结束代码块

  function readOutput() { // 定义函数 readOutput
    const ptr = wasm.exports.aurora_out_ptr(); // 声明常量 ptr
    const len = wasm.exports.aurora_out_len(); // 声明常量 len
    const bytes = new Uint8Array(wasm.exports.memory.buffer, ptr, len); // 声明常量 bytes
    return decoder.decode(bytes); // 返回结果
  } // 结束代码块

  function parseOutput(returnCode) { // 定义函数 parseOutput
    const text = readOutput(); // 声明常量 text
    let parsed; // 声明变量 parsed
    try { // 异常捕获块
      parsed = JSON.parse(text); // 赋值 parsed
    } catch (_) { // 捕获并处理异常
      throw new Error(`协议核心返回无效 JSON (rc=${returnCode})`); // 抛出异常
    } // 结束代码块
    if (!parsed.ok) throw new Error(parsed.error || "协议核心调用失败"); // 条件判断
    return parsed; // 返回结果
  } // 结束代码块

  // Transient view over WASM linear memory; valid only until the next WASM call.（中文说明）
  function readBinaryOutputView() { // 定义函数 readBinaryOutputView
    const ptr = wasm.exports.aurora_bin_ptr(); // 声明常量 ptr
    const len = wasm.exports.aurora_bin_len(); // 声明常量 len
    return new Uint8Array(wasm.exports.memory.buffer, ptr, len); // 返回结果
  } // 结束代码块

  // Owned copy safe to retain across async boundaries.（中文说明：同步、复制）
  function readBinaryOutputCopy() { // 定义函数 readBinaryOutputCopy
    return readBinaryOutputView().slice(); // 返回结果
  } // 结束代码块

  function allocString(value) { // 定义函数 allocString
    const bytes = encoder.encode(value); // 声明常量 bytes
    const ptr = wasm.exports.aurora_alloc(bytes.length); // 声明常量 ptr
    if (bytes.length > 0) { // 条件判断
      new Uint8Array(wasm.exports.memory.buffer, ptr, bytes.length).set(bytes); // 执行语句
    } // 结束代码块
    return { ptr, len: bytes.length }; // 返回结果
  } // 结束代码块

  function call1(name, value) { // 定义函数 call1
    ensureCore(); // 调用 ensureCore
    const input = allocString(value); // 声明常量 input
    try { // 异常捕获块
      const rc = wasm.exports[name](input.ptr, input.len); // 声明常量 rc
      return parseOutput(rc); // 返回结果
    } finally { // 最终清理逻辑
      wasm.exports.aurora_free(input.ptr, input.len); // 执行语句
    } // 结束代码块
  } // 结束代码块

  function call2(name, first, second) { // 定义函数 call2
    ensureCore(); // 调用 ensureCore
    const a = allocString(first); // 声明常量 a
    const b = allocString(second); // 声明常量 b
    try { // 异常捕获块
      const rc = wasm.exports[name](a.ptr, a.len, b.ptr, b.len); // 声明常量 rc
      return parseOutput(rc); // 返回结果
    } finally { // 最终清理逻辑
      wasm.exports.aurora_free(a.ptr, a.len); // 执行语句
      wasm.exports.aurora_free(b.ptr, b.len); // 执行语句
    } // 结束代码块
  } // 结束代码块

  function call0(name) { // 定义函数 call0
    ensureCore(); // 调用 ensureCore
    return parseOutput(wasm.exports[name]()); // 返回结果
  } // 结束代码块

  function callNumber(name, ...args) { // 定义函数 callNumber
    ensureCore(); // 调用 ensureCore
    return parseOutput(wasm.exports[name](...args)); // 返回结果
  } // 结束代码块

  function openHostBinary(arrayBuffer) { // 定义函数 openHostBinary
    ensureCore(); // 调用 ensureCore
    const bytes = new Uint8Array(arrayBuffer); // 声明常量 bytes
    const ptr = wasm.exports.aurora_bin_in_reserve(bytes.length); // 声明常量 ptr
    if (bytes.length > 0) { // 条件判断
      new Uint8Array(wasm.exports.memory.buffer, ptr, bytes.length).set(bytes); // 执行语句
    } // 结束代码块
    const rc = wasm.exports.aurora_open_host_bin(bytes.length); // 声明常量 rc
    return parseOutput(rc); // 返回结果
  } // 结束代码块

  function relayWebSocketUrl(input) { // 定义函数 relayWebSocketUrl
    const trimmed = (input || "").trim(); // 声明常量 trimmed
    if (!trimmed) { // 条件判断
      const scheme = location.protocol === "https:" ? "wss:" : "ws:"; // 声明常量 scheme
      return `${scheme}//${location.host}/ws`; // 返回结果
    } // 结束代码块
    let base; // 声明变量 base
    if (trimmed.startsWith("https://")) base = `wss://${trimmed.slice(8)}`; // 条件判断
    else if (trimmed.startsWith("http://")) base = `ws://${trimmed.slice(7)}`; // 否则若满足条件
    else if (trimmed.startsWith("ws://") || trimmed.startsWith("wss://")) base = trimmed; // 否则若满足条件
    else base = `ws://${trimmed}`; // 否则分支
    base = base.replace(/\/+$/, ""); // 赋值 base
    if (!base.endsWith("/ws")) base += "/ws"; // 条件判断
    return base; // 返回结果
  } // 结束代码块

  function sendJson(value) { // 定义函数 sendJson
    if (!socket || socket.readyState !== WebSocket.OPEN) { // 条件判断
      throw new Error("中继 WebSocket 未连接"); // 抛出异常
    } // 结束代码块
    socket.send(JSON.stringify(value)); // 执行语句
  } // 结束代码块

  function sendBytes(bytes) { // 定义函数 sendBytes
    if (!socket || socket.readyState !== WebSocket.OPEN) { // 条件判断
      throw new Error("中继 WebSocket 未连接"); // 抛出异常
    } // 结束代码块
    socket.send(bytes); // 执行语句
  } // 结束代码块

  function sendPayload(dataBase64) { // 定义函数 sendPayload
    sendBytes(b64ToBytes(dataBase64)); // 调用 sendBytes
  } // 结束代码块

  function sendBinResult(rc) { // 定义函数 sendBinResult
    if (rc !== 0) parseOutput(rc); // 条件判断
    sendBytes(readBinaryOutputView()); // 调用 sendBytes
  } // 结束代码块

  function sendPointerMove(monitorId, x, y) { // 定义函数 sendPointerMove
    ensureCore(); // 调用 ensureCore
    if (typeof wasm.exports.aurora_pointer_move_bin === "function") { // 条件判断
      sendBinResult(wasm.exports.aurora_pointer_move_bin(monitorId, x, y)); // 调用 sendBinResult
      return; // 返回结果
    } // 结束代码块
    sendControl({ type: "pointer_move", monitor_id: monitorId, x, y }); // 调用 sendControl
  } // 结束代码块

  function sendControl(command) { // 定义函数 sendControl
    ensureCore(); // 调用 ensureCore
    if (typeof wasm.exports.aurora_control_bin === "function") { // 条件判断
      const input = allocString(JSON.stringify(command)); // 声明常量 input
      let rc; // 声明变量 rc
      try { // 异常捕获块
        rc = wasm.exports.aurora_control_bin(input.ptr, input.len); // 赋值 rc
      } finally { // 最终清理逻辑
        wasm.exports.aurora_free(input.ptr, input.len); // 执行语句
      } // 结束代码块
      sendBinResult(rc); // 调用 sendBinResult
      return; // 返回结果
    } // 结束代码块
    const value = call1("aurora_control", JSON.stringify(command)); // 声明常量 value
    sendPayload(value.payload); // 调用 sendPayload
  } // 结束代码块

  function sendRequestKeyframe() { // 定义函数 sendRequestKeyframe
    ensureCore(); // 调用 ensureCore
    if (typeof wasm.exports.aurora_request_keyframe_bin === "function") { // 条件判断
      sendBinResult(wasm.exports.aurora_request_keyframe_bin()); // 调用 sendBinResult
      return; // 返回结果
    } // 结束代码块
    sendPayload(call0("aurora_request_keyframe").payload); // 调用 sendPayload
  } // 结束代码块

  function sendRequestJpeg() { // 定义函数 sendRequestJpeg
    ensureCore(); // 调用 ensureCore
    if (typeof wasm.exports.aurora_request_jpeg_bin === "function") { // 条件判断
      sendBinResult(wasm.exports.aurora_request_jpeg_bin()); // 调用 sendBinResult
      return; // 返回结果
    } // 结束代码块
    sendPayload(call0("aurora_request_jpeg").payload); // 调用 sendPayload
  } // 结束代码块

  function sendRequestCursorShape(hashStr) { // 定义函数 sendRequestCursorShape
    ensureCore(); // 调用 ensureCore
    if (typeof wasm.exports.aurora_request_cursor_shape_bin !== "function") return; // 条件判断
    const input = allocString(String(hashStr)); // 声明常量 input
    let rc; // 声明变量 rc
    try { // 异常捕获块
      rc = wasm.exports.aurora_request_cursor_shape_bin(input.ptr, input.len); // 赋值 rc
    } finally { // 最终清理逻辑
      wasm.exports.aurora_free(input.ptr, input.len); // 执行语句
    } // 结束代码块
    sendBinResult(rc); // 调用 sendBinResult
  } // 结束代码块

  function sendPing(sequence) { // 定义函数 sendPing
    ensureCore(); // 调用 ensureCore
    if (typeof wasm.exports.aurora_ping_bin === "function") { // 条件判断
      sendBinResult(wasm.exports.aurora_ping_bin(sequence)); // 调用 sendBinResult
      return; // 返回结果
    } // 结束代码块
    sendPayload(callNumber("aurora_ping", sequence).payload); // 调用 sendPayload
  } // 结束代码块

  function sendSetQuality(quality, maxWidth, targetFps, monitorId) { // 定义函数 sendSetQuality
    ensureCore(); // 调用 ensureCore
    if (typeof wasm.exports.aurora_set_quality_bin === "function") { // 条件判断
      sendBinResult(wasm.exports.aurora_set_quality_bin(quality, maxWidth, targetFps, monitorId)); // 调用 sendBinResult
      return; // 返回结果
    } // 结束代码块
    sendPayload(callNumber("aurora_set_quality", quality, maxWidth, targetFps, monitorId).payload); // 调用 sendPayload
  } // 结束代码块

  function sendBye() { // 定义函数 sendBye
    ensureCore(); // 调用 ensureCore
    if (typeof wasm.exports.aurora_bye_bin === "function") { // 条件判断
      sendBinResult(wasm.exports.aurora_bye_bin()); // 调用 sendBinResult
      return; // 返回结果
    } // 结束代码块
    sendPayload(call0("aurora_bye").payload); // 调用 sendPayload
  } // 结束代码块

  function b64ToBytes(base64) { // 定义函数 b64ToBytes
    const binary = atob(base64); // 声明常量 binary
    const bytes = new Uint8Array(binary.length); // 声明常量 bytes
    for (let i = 0; i < binary.length; i += 1) bytes[i] = binary.charCodeAt(i); // 遍历循环
    return bytes; // 返回结果
  } // 结束代码块

  function bytesToBase64(bytes) { // 定义函数 bytesToBase64
    let binary = ""; // 声明变量 binary
    for (let offset = 0; offset < bytes.length; offset += 0x8000) { // 遍历循环
      binary += String.fromCharCode(...bytes.subarray(offset, offset + 0x8000)); // 执行语句
    } // 结束代码块
    return btoa(binary); // 返回结果
  } // 结束代码块

  async function decodeJpegBytes(bytes) { // 定义函数 decodeJpegBytes
    const blob = new Blob([bytes], { type: "image/jpeg" }); // 声明常量 blob
    if (typeof createImageBitmap === "function") return createImageBitmap(blob); // 条件判断
    const url = URL.createObjectURL(blob); // 声明常量 url
    try { // 异常捕获块
      return await new Promise((resolve, reject) => { // 返回结果
        const image = new Image(); // 声明常量 image
        image.onload = () => resolve(image); // 赋值 image.onload
        image.onerror = () => reject(new Error("JPEG 解码失败")); // 赋值 image.onerror
        image.src = url; // 赋值 image.src
      }); // 结束代码块
    } finally { // 最终清理逻辑
      URL.revokeObjectURL(url); // 执行语句
    } // 结束代码块
  } // 结束代码块

  function h264Config(codec, hwAccel) { // 定义函数 h264Config
    return { // 返回结果
      codec, // 执行语句
      hardwareAcceleration: hwAccel || h264HwAccel, // 执行语句
      optimizeForLatency: true, // 执行语句
    }; // 结束代码块
  } // 结束代码块

  async function supportsH264() { // 定义函数 supportsH264
    if (typeof VideoDecoder !== "function" || typeof EncodedVideoChunk !== "function") { // 条件判断
      return false; // 返回结果
    } // 结束代码块
    const candidates = [ // 声明常量 candidates
      { codec: "avc1.640033", hw: "prefer-hardware" }, // 执行语句
      { codec: "avc1.640028", hw: "prefer-hardware" }, // 执行语句
      { codec: "avc1.4D4028", hw: "prefer-hardware" }, // 执行语句
      { codec: "avc1.42E028", hw: "prefer-hardware" }, // 执行语句
      { codec: "avc1.640033", hw: "no-preference" }, // 执行语句
      { codec: "avc1.640028", hw: "no-preference" }, // 执行语句
      { codec: "avc1.4D4028", hw: "no-preference" }, // 执行语句
      { codec: "avc1.42E028", hw: "no-preference" }, // 执行语句
    ]; // 执行语句
    for (const candidate of candidates) { // 遍历循环
      try { // 异常捕获块
        const res = await VideoDecoder.isConfigSupported(h264Config(candidate.codec, candidate.hw)); // 声明常量 res
        if (res && res.supported) { // 条件判断
          h264HwAccel = candidate.hw; // 赋值 h264HwAccel
          state.hwAccel = h264HwAccel; // 赋值 state.hwAccel
          return true; // 返回结果
        } // 结束代码块
      } catch (_) {} // 捕获并处理异常
    } // 结束代码块
    return false; // 返回结果
  } // 结束代码块

  // Scans Annex B byte stream supporting both 3-byte and 4-byte start codes.（中文说明：启动、端口）
  function scanAnnexB(bytes) { // 定义函数 scanAnnexB
    let codec = null; // 声明变量 codec
    let hasIdr = false; // 声明变量 hasIdr
    let hasSps = false; // 声明变量 hasSps
    const len = bytes.length; // 声明常量 len
    let i = 0; // 声明变量 i
    while (i + 3 < len) { // 条件循环
      if (bytes[i] === 0 && bytes[i + 1] === 0) { // 条件判断
        let startLen = 0; // 声明变量 startLen
        if (bytes[i + 2] === 1) { // 条件判断
          startLen = 3; // 赋值 startLen
        } else if (i + 4 < len && bytes[i + 2] === 0 && bytes[i + 3] === 1) { // 否则若满足条件
          startLen = 4; // 赋值 startLen
        } // 结束代码块
        if (startLen > 0) { // 条件判断
          const nalIndex = i + startLen; // 声明常量 nalIndex
          if (nalIndex < len) { // 条件判断
            const nalType = bytes[nalIndex] & 0x1f; // 声明常量 nalType
            if (nalType === 7) { // 条件判断
              hasSps = true; // 赋值 hasSps
              if (!codec && nalIndex + 3 < len) { // 条件判断
                codec = // 执行语句
                  "avc1." + // 执行语句
                  bytes[nalIndex + 1].toString(16).padStart(2, "0") + // 执行语句
                  bytes[nalIndex + 2].toString(16).padStart(2, "0") + // 执行语句
                  bytes[nalIndex + 3].toString(16).padStart(2, "0"); // 执行语句
              } // 结束代码块
            } else if (nalType === 5) { // 否则若满足条件
              hasIdr = true; // 赋值 hasIdr
            } // 结束代码块
          } // 结束代码块
          i = nalIndex + 1; // 赋值 i
          continue; // 跳过本轮继续循环
        } // 结束代码块
      } // 结束代码块
      i += 1; // 执行语句
    } // 结束代码块
    return { codec, hasIdr, hasSps }; // 返回结果
  } // 结束代码块

  function requestKeyframeThrottled() { // 定义函数 requestKeyframeThrottled
    if (!connected) return; // 条件判断
    const now = performance.now(); // 声明常量 now
    if (now - lastKeyframeReqAt < KEYFRAME_REQ_COOLDOWN_MS) return; // 条件判断
    lastKeyframeReqAt = now; // 赋值 lastKeyframeReqAt
    try { // 异常捕获块
      sendRequestKeyframe(); // 调用 sendRequestKeyframe
    } catch (_) {} // 捕获并处理异常
  } // 结束代码块

  function clearVideoDecoder() { // 定义函数 clearVideoDecoder
    const current = videoDecode; // 声明常量 current
    videoDecode = null; // 赋值 videoDecode
    h264MetaByTs.clear(); // 执行语句
    if (!current) return; // 条件判断
    try { // 异常捕获块
      if (current.decoder && current.decoder.state !== "closed") { // 条件判断
        current.decoder.close(); // 执行语句
      } // 结束代码块
    } catch (_) {} // 捕获并处理异常
  } // 结束代码块

  function clearJpegQueue() { // 定义函数 clearJpegQueue
    jpegRawQueue.length = 0; // 赋值 jpegRawQueue.length
    for (const entry of jpegDisplayQueue) { // 遍历循环
      try { // 异常捕获块
        entry.bitmap.close?.(); // 执行语句
      } catch (_) {} // 捕获并处理异常
    } // 结束代码块
    jpegDisplayQueue.length = 0; // 赋值 jpegDisplayQueue.length
    jpegAwaitingFull = false; // 赋值 jpegAwaitingFull
    lastJpegSeq = null; // 赋值 lastJpegSeq
  } // 结束代码块

  function onH264FrameOutput(owner, videoFrame) { // 定义函数 onH264FrameOutput
    if (videoDecode !== owner || !connected) { // 条件判断
      try { // 异常捕获块
        videoFrame.close(); // 执行语句
      } catch (_) {} // 捕获并处理异常
      return; // 返回结果
    } // 结束代码块
    const ts = videoFrame.timestamp; // 声明常量 ts
    const meta = h264MetaByTs.get(ts) || lastH264Event; // 声明常量 meta
    for (const key of h264MetaByTs.keys()) { // 遍历循环
      if (key <= ts) h264MetaByTs.delete(key); // 条件判断
    } // 结束代码块
    h264ConsecutiveErrors = 0; // 赋值 h264ConsecutiveErrors
    if (displayPending) { // 条件判断
      try { // 异常捕获块
        displayPending.bitmap.close?.(); // 执行语句
      } catch (_) {} // 捕获并处理异常
    } // 结束代码块
    displayPending = { bitmap: videoFrame, event: meta }; // 赋值 displayPending
    scheduleRender(); // 调用 scheduleRender
  } // 结束代码块

  function onH264DecoderError(owner, _err) { // 定义函数 onH264DecoderError
    if (videoDecode !== owner) return; // 条件判断
    clearVideoDecoder(); // 调用 clearVideoDecoder
    h264AwaitingKeyframe = true; // 赋值 h264AwaitingKeyframe
    if (h264HwAccel === "prefer-hardware") { // 条件判断
      // Some TV-box/mobile HW decoders accept isConfigSupported but fail at runtime（中文说明：配置、端口）
      // on high-res or high-profile streams; relax to no-preference before falling back to JPEG.（中文说明：文件）
      h264HwAccel = "no-preference"; // 赋值 h264HwAccel
      state.hwAccel = h264HwAccel; // 赋值 state.hwAccel
      h264ConsecutiveErrors = 0; // 赋值 h264ConsecutiveErrors
      if (connected) requestKeyframeThrottled(); // 条件判断
      return; // 返回结果
    } // 结束代码块
    h264ConsecutiveErrors += 1; // 执行语句
    if (h264ConsecutiveErrors >= 3 && connected) { // 条件判断
      h264Fallback = true; // 赋值 h264Fallback
      try { // 异常捕获块
        sendRequestJpeg(); // 调用 sendRequestJpeg
      } catch (_) {} // 捕获并处理异常
    } else if (connected) { // 否则若满足条件
      requestKeyframeThrottled(); // 调用 requestKeyframeThrottled
    } // 结束代码块
  } // 结束代码块

  function enqueueH264Frame(event, data) { // 定义函数 enqueueH264Frame
    if (h264Fallback) return; // 条件判断
    if (jpegRawQueue.length || jpegDisplayQueue.length || lastJpegSeq !== null) { // 条件判断
      clearJpegQueue(); // 调用 clearJpegQueue
    } // 结束代码块
    const info = scanAnnexB(data); // 声明常量 info
    const isKey = Boolean(event.keyframe || (info.hasIdr && info.hasSps)); // 声明常量 isKey
    if (!isKey) { // 条件判断
      if (!videoDecode || videoDecode.decoder.state !== "configured" || h264AwaitingKeyframe) { // 条件判断
        requestKeyframeThrottled(); // 调用 requestKeyframeThrottled
        return; // 返回结果
      } // 结束代码块
      if (lastH264Seq !== null && event.seq !== lastH264Seq + 1) { // 条件判断
        h264AwaitingKeyframe = true; // 赋值 h264AwaitingKeyframe
        requestKeyframeThrottled(); // 调用 requestKeyframeThrottled
        return; // 返回结果
      } // 结束代码块
      if (videoDecode.decoder.decodeQueueSize > MAX_H264_QUEUE) { // 条件判断
        clearVideoDecoder(); // 调用 clearVideoDecoder
        h264AwaitingKeyframe = true; // 赋值 h264AwaitingKeyframe
        requestKeyframeThrottled(); // 调用 requestKeyframeThrottled
        return; // 返回结果
      } // 结束代码块
    } else { // 否则分支
      const codec = info.codec || videoDecode?.codec || "avc1.640028"; // 声明常量 codec
      const key = `${codec}/${event.width}/${event.height}`; // 声明常量 key
      if (!videoDecode || videoDecode.key !== key || videoDecode.decoder.state !== "configured") { // 条件判断
        clearVideoDecoder(); // 调用 clearVideoDecoder
        const current = { key, codec, decoder: null }; // 声明常量 current
        current.decoder = new VideoDecoder({ // 赋值 current.decoder
          output: (frame) => onH264FrameOutput(current, frame), // 执行语句
          error: (error) => onH264DecoderError(current, error), // 执行语句
        }); // 结束代码块
        videoDecode = current; // 赋值 videoDecode
        try { // 异常捕获块
          current.decoder.configure(h264Config(codec)); // 执行语句
        } catch (error) { // 捕获并处理异常
          onH264DecoderError(current, error); // 调用 onH264DecoderError
          return; // 返回结果
        } // 结束代码块
      } // 结束代码块
      h264AwaitingKeyframe = false; // 赋值 h264AwaitingKeyframe
    } // 结束代码块

    lastH264Seq = event.seq; // 赋值 lastH264Seq
    lastH264Event = event; // 赋值 lastH264Event
    const ts = Math.round(event.seq * 16667); // 声明常量 ts
    h264MetaByTs.set(ts, event); // 执行语句
    if (h264MetaByTs.size > MAX_H264_META) { // 条件判断
      const oldest = h264MetaByTs.keys().next().value; // 声明常量 oldest
      h264MetaByTs.delete(oldest); // 执行语句
    } // 结束代码块
    try { // 异常捕获块
      videoDecode.decoder.decode( // 执行语句
        new EncodedVideoChunk({ // 执行语句
          type: isKey ? "key" : "delta", // 执行语句
          timestamp: ts, // 执行语句
          data, // 执行语句
        }), // 执行语句
      ); // 执行语句
    } catch (error) { // 捕获并处理异常
      onH264DecoderError(videoDecode, error); // 调用 onH264DecoderError
    } // 结束代码块
  } // 结束代码块

  function isFullRect(event) { // 定义函数 isFullRect
    const frameWidth = event.frame_width ?? event.width; // 声明常量 frameWidth
    const frameHeight = event.frame_height ?? event.height; // 声明常量 frameHeight
    return ( // 返回结果
      event.x === 0 && // 执行语句
      event.y === 0 && // 执行语句
      event.width === frameWidth && // 执行语句
      event.height === frameHeight // 执行语句
    ); // 执行语句
  } // 结束代码块

  function enqueueJpegFrame(event, bytes) { // 定义函数 enqueueJpegFrame
    if (videoDecode) { // 条件判断
      clearVideoDecoder(); // 调用 clearVideoDecoder
      h264AwaitingKeyframe = true; // 赋值 h264AwaitingKeyframe
      lastH264Seq = null; // 赋值 lastH264Seq
    } // 结束代码块
    const full = isFullRect(event); // 声明常量 full
    if (full) { // 条件判断
      jpegRawQueue.length = 0; // 赋值 jpegRawQueue.length
      jpegAwaitingFull = false; // 赋值 jpegAwaitingFull
      jpegRawQueue.push({ event, bytes, isFull: true }); // 执行语句
      lastJpegSeq = event.seq; // 赋值 lastJpegSeq
    } else { // 否则分支
      if ( // 条件判断
        jpegAwaitingFull || // 执行语句
        (lastJpegSeq !== null && event.seq !== lastJpegSeq + 1) || // 执行语句
        jpegRawQueue.length >= MAX_JPEG_QUEUE // 执行语句
      ) { // 执行语句
        jpegRawQueue.length = 0; // 赋值 jpegRawQueue.length
        jpegAwaitingFull = true; // 赋值 jpegAwaitingFull
        requestKeyframeThrottled(); // 调用 requestKeyframeThrottled
        return; // 返回结果
      } // 结束代码块
      jpegRawQueue.push({ event, bytes, isFull: false }); // 执行语句
      lastJpegSeq = event.seq; // 赋值 lastJpegSeq
    } // 结束代码块
    pumpJpegDecode(); // 调用 pumpJpegDecode
  } // 结束代码块

  async function pumpJpegDecode() { // 定义函数 pumpJpegDecode
    if (jpegDecodeBusy) return; // 条件判断
    jpegDecodeBusy = true; // 赋值 jpegDecodeBusy
    try { // 异常捕获块
      while (connected && jpegRawQueue.length > 0) { // 条件循环
        const item = jpegRawQueue.shift(); // 声明常量 item
        const frameSocket = socket; // 声明常量 frameSocket
        let bitmap; // 声明变量 bitmap
        try { // 异常捕获块
          bitmap = await decodeJpegBytes(item.bytes); // 赋值 bitmap
        } catch (_) { // 捕获并处理异常
          continue; // 跳过本轮继续循环
        } // 结束代码块
        if (socket !== frameSocket || !connected) { // 条件判断
          bitmap.close?.(); // 执行语句
          continue; // 跳过本轮继续循环
        } // 结束代码块
        if (item.isFull) { // 条件判断
          for (const entry of jpegDisplayQueue) { // 遍历循环
            try { // 异常捕获块
              entry.bitmap.close?.(); // 执行语句
            } catch (_) {} // 捕获并处理异常
          } // 结束代码块
          jpegDisplayQueue.length = 0; // 赋值 jpegDisplayQueue.length
        } // 结束代码块
        jpegDisplayQueue.push({ bitmap, event: item.event }); // 执行语句
        scheduleRender(); // 调用 scheduleRender
      } // 结束代码块
    } finally { // 最终清理逻辑
      jpegDecodeBusy = false; // 赋值 jpegDecodeBusy
      if (connected && jpegRawQueue.length > 0) pumpJpegDecode(); // 条件判断
    } // 结束代码块
  } // 结束代码块

  function compileGlShader(gl, type, source) { // 定义函数 compileGlShader
    const shader = gl.createShader(type); // 声明常量 shader
    if (!shader) return null; // 条件判断
    gl.shaderSource(shader, source); // 执行语句
    gl.compileShader(shader); // 执行语句
    if (!gl.getShaderParameter(shader, gl.COMPILE_STATUS)) { // 条件判断
      gl.deleteShader(shader); // 执行语句
      return null; // 返回结果
    } // 结束代码块
    return shader; // 返回结果
  } // 结束代码块

  function disposeWebGlState() { // 定义函数 disposeWebGlState
    if (!glState) return; // 条件判断
    const { gl, program, texture, buffer } = glState; // 赋值 const { gl, program, ...
    try { // 异常捕获块
      if (texture) gl.deleteTexture(texture); // 条件判断
      if (buffer) gl.deleteBuffer(buffer); // 条件判断
      if (program) gl.deleteProgram(program); // 条件判断
    } catch (_) {} // 捕获并处理异常
    glState = null; // 赋值 glState
  } // 结束代码块

  function initWebGl(canvas) { // 定义函数 initWebGl
    if (webglFailed) return null; // 条件判断
    if (glState) return glState.lost ? null : glState; // 条件判断
    const attrs = { // 声明常量 attrs
      alpha: false, // 执行语句
      antialias: false, // 执行语句
      depth: false, // 执行语句
      stencil: false, // 执行语句
      desynchronized: true, // 执行语句
      powerPreference: "high-performance", // 执行语句
      preserveDrawingBuffer: false, // 执行语句
    }; // 结束代码块
    let gl = null; // 声明变量 gl
    let kind = ""; // 声明变量 kind
    try { // 异常捕获块
      gl = canvas.getContext("webgl2", attrs); // 赋值 gl
      if (gl) { // 条件判断
        kind = "webgl2"; // 赋值 kind
      } else { // 否则分支
        gl = canvas.getContext("webgl", attrs); // 赋值 gl
        if (gl) kind = "webgl"; // 条件判断
      } // 结束代码块
    } catch (_) { // 捕获并处理异常
      gl = null; // 赋值 gl
    } // 结束代码块
    if (!gl) { // 条件判断
      webglFailed = true; // 赋值 webglFailed
      state.gpuRenderer = "2d"; // 赋值 state.gpuRenderer
      return null; // 返回结果
    } // 结束代码块

    const vsSrc = [ // 声明常量 vsSrc
      "attribute vec2 a_pos;", // 执行语句
      "attribute vec2 a_uv;", // 执行语句
      "varying vec2 v_uv;", // 执行语句
      "void main() {", // 执行语句
      "  gl_Position = vec4(a_pos, 0.0, 1.0);", // 赋值 "  gl_Position
      "  v_uv = a_uv;", // 赋值 "  v_uv
      "}", // 执行语句
    ].join("\n"); // 执行语句
    const fsSrc = [ // 声明常量 fsSrc
      "precision mediump float;", // 执行语句
      "uniform sampler2D u_tex;", // 执行语句
      "varying vec2 v_uv;", // 执行语句
      "void main() {", // 执行语句
      "  gl_FragColor = vec4(texture2D(u_tex, v_uv).rgb, 1.0);", // 赋值 "  gl_FragColor
      "}", // 执行语句
    ].join("\n"); // 执行语句

    const vs = compileGlShader(gl, gl.VERTEX_SHADER, vsSrc); // 声明常量 vs
    const fs = compileGlShader(gl, gl.FRAGMENT_SHADER, fsSrc); // 声明常量 fs
    if (!vs || !fs) { // 条件判断
      if (vs) gl.deleteShader(vs); // 条件判断
      if (fs) gl.deleteShader(fs); // 条件判断
      webglFailed = true; // 赋值 webglFailed
      state.gpuRenderer = "2d"; // 赋值 state.gpuRenderer
      return null; // 返回结果
    } // 结束代码块

    const program = gl.createProgram(); // 声明常量 program
    gl.attachShader(program, vs); // 执行语句
    gl.attachShader(program, fs); // 执行语句
    gl.linkProgram(program); // 执行语句
    gl.deleteShader(vs); // 执行语句
    gl.deleteShader(fs); // 执行语句
    if (!gl.getProgramParameter(program, gl.LINK_STATUS)) { // 条件判断
      gl.deleteProgram(program); // 执行语句
      webglFailed = true; // 赋值 webglFailed
      state.gpuRenderer = "2d"; // 赋值 state.gpuRenderer
      return null; // 返回结果
    } // 结束代码块

    const buffer = gl.createBuffer(); // 声明常量 buffer
    gl.bindBuffer(gl.ARRAY_BUFFER, buffer); // 执行语句
    // Triangle strip full-screen quad with top-down UVs (UNPACK_FLIP_Y_WEBGL = false).（中文说明：去除、屏幕）
    const verts = new Float32Array([ // 声明常量 verts
      -1, -1, 0, 1, // 执行语句
       1, -1, 1, 1, // 执行语句
      -1,  1, 0, 0, // 执行语句
       1,  1, 1, 0, // 执行语句
    ]); // 执行语句
    gl.bufferData(gl.ARRAY_BUFFER, verts, gl.STATIC_DRAW); // 执行语句

    gl.useProgram(program); // 执行语句
    const posLoc = gl.getAttribLocation(program, "a_pos"); // 声明常量 posLoc
    const uvLoc = gl.getAttribLocation(program, "a_uv"); // 声明常量 uvLoc
    gl.enableVertexAttribArray(posLoc); // 执行语句
    gl.vertexAttribPointer(posLoc, 2, gl.FLOAT, false, 16, 0); // 执行语句
    gl.enableVertexAttribArray(uvLoc); // 执行语句
    gl.vertexAttribPointer(uvLoc, 2, gl.FLOAT, false, 16, 8); // 执行语句

    const texture = gl.createTexture(); // 声明常量 texture
    gl.bindTexture(gl.TEXTURE_2D, texture); // 执行语句
    gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_S, gl.CLAMP_TO_EDGE); // 执行语句
    gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_T, gl.CLAMP_TO_EDGE); // 执行语句
    gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MIN_FILTER, gl.LINEAR); // 执行语句
    gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MAG_FILTER, gl.LINEAR); // 执行语句
    gl.pixelStorei(gl.UNPACK_FLIP_Y_WEBGL, false); // 执行语句
    gl.uniform1i(gl.getUniformLocation(program, "u_tex"), 0); // 执行语句

    if (!glListenersAttached) { // 条件判断
      glListenersAttached = true; // 赋值 glListenersAttached
      canvas.addEventListener("webglcontextlost", (ev) => { // 执行语句
        ev.preventDefault(); // 执行语句
        if (glState) glState.lost = true; // 条件判断
        if (connected) requestKeyframeThrottled(); // 条件判断
      }); // 结束代码块
      canvas.addEventListener("webglcontextrestored", () => { // 执行语句
        disposeWebGlState(); // 调用 disposeWebGlState
        initWebGl(canvas); // 调用 initWebGl
        if (connected) requestKeyframeThrottled(); // 条件判断
      }); // 结束代码块
    } // 结束代码块

    glState = { // 赋值 glState
      gl, // 执行语句
      kind, // 执行语句
      program, // 执行语句
      buffer, // 执行语句
      texture, // 执行语句
      texWidth: 0, // 执行语句
      texHeight: 0, // 执行语句
      lost: false, // 执行语句
    }; // 结束代码块
    state.gpuRenderer = kind; // 赋值 state.gpuRenderer
    return glState; // 返回结果
  } // 结束代码块

  function drawBitmapGl(canvas, bitmap, event, frameWidth, frameHeight, full) { // 定义函数 drawBitmapGl
    const renderer = initWebGl(canvas); // 声明常量 renderer
    if (!renderer) return false; // 条件判断
    const { gl } = renderer; // 赋值 const { gl }
    try { // 异常捕获块
      gl.viewport(0, 0, frameWidth, frameHeight); // 执行语句
      gl.bindTexture(gl.TEXTURE_2D, renderer.texture); // 执行语句
      if (renderer.texWidth !== frameWidth || renderer.texHeight !== frameHeight) { // 条件判断
        if (!full) return false; // 条件判断
        gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGBA, gl.RGBA, gl.UNSIGNED_BYTE, bitmap); // 执行语句
        renderer.texWidth = frameWidth; // 赋值 renderer.texWidth
        renderer.texHeight = frameHeight; // 赋值 renderer.texHeight
      } else if (full) { // 否则若满足条件
        gl.texSubImage2D(gl.TEXTURE_2D, 0, 0, 0, gl.RGBA, gl.UNSIGNED_BYTE, bitmap); // 执行语句
      } else { // 否则分支
        gl.texSubImage2D(gl.TEXTURE_2D, 0, event.x, event.y, gl.RGBA, gl.UNSIGNED_BYTE, bitmap); // 执行语句
      } // 结束代码块
      gl.drawArrays(gl.TRIANGLE_STRIP, 0, 4); // 执行语句
      return true; // 返回结果
    } catch (_) { // 捕获并处理异常
      disposeWebGlState(); // 调用 disposeWebGlState
      webglFailed = true; // 赋值 webglFailed
      state.gpuRenderer = "2d"; // 赋值 state.gpuRenderer
      return false; // 返回结果
    } // 结束代码块
  } // 结束代码块

  function drawBitmap(bitmap, event) { // 定义函数 drawBitmap
    const frameWidth = event.frame_width ?? event.width; // 声明常量 frameWidth
    const frameHeight = event.frame_height ?? event.height; // 声明常量 frameHeight
    const full = isFullRect(event); // 声明常量 full
    const canvas = $("screen"); // 声明常量 canvas
    if (canvas.width !== frameWidth || canvas.height !== frameHeight) { // 条件判断
      // Resizing clears the canvas, so a patch without a matching base image（中文说明：清空）
      // would float over an empty backdrop; wait for the next full frame.（中文说明：等待、帧）
      if (!full) return; // 条件判断
      canvas.width = frameWidth; // 赋值 canvas.width
      canvas.height = frameHeight; // 赋值 canvas.height
      screenContext = null; // 赋值 screenContext
      if (glState) { // 条件判断
        glState.texWidth = 0; // 赋值 glState.texWidth
        glState.texHeight = 0; // 赋值 glState.texHeight
      } // 结束代码块
    } // 结束代码块
    if (!webglFailed && drawBitmapGl(canvas, bitmap, event, frameWidth, frameHeight, full)) { // 条件判断
      $("canvas-empty").hidden = true; // 赋值 $("canvas-empty").hidden
      return; // 返回结果
    } // 结束代码块
    if (!screenContext) { // 条件判断
      screenContext = // 执行语句
        canvas.getContext("2d", { alpha: false, desynchronized: true }) || // 执行语句
        canvas.getContext("2d", { alpha: false }); // 执行语句
      state.gpuRenderer = "2d"; // 赋值 state.gpuRenderer
    } // 结束代码块
    if (full) { // 条件判断
      screenContext.drawImage(bitmap, 0, 0, frameWidth, frameHeight); // 执行语句
    } else { // 否则分支
      screenContext.drawImage(bitmap, event.x, event.y, event.width, event.height); // 执行语句
    } // 结束代码块
    $("canvas-empty").hidden = true; // 赋值 $("canvas-empty").hidden
  } // 结束代码块

  function recordRenderedFrame(event, now) { // 定义函数 recordRenderedFrame
    currentMonitorId = event.monitor_id; // 赋值 currentMonitorId
    frameCount = event.frames; // 赋值 frameCount
    const bytes = event.bytes ?? event.jpeg_bytes ?? 0; // 声明常量 bytes
    const frameWidth = event.frame_width ?? event.width; // 声明常量 frameWidth
    const frameHeight = event.frame_height ?? event.height; // 声明常量 frameHeight

    state.frames = frameCount; // 赋值 state.frames
    state.lastFrameWidth = frameWidth; // 赋值 state.lastFrameWidth
    state.lastFrameHeight = frameHeight; // 赋值 state.lastFrameHeight
    state.lastFrameBytes = bytes; // 赋值 state.lastFrameBytes
    state.codec = event.codec; // 赋值 state.codec
    lastFrame = { // 赋值 lastFrame
      width: event.width, // 执行语句
      height: event.height, // 执行语句
      jpegBytes: bytes, // 执行语句
      codec: event.codec, // 执行语句
      seq: event.seq, // 执行语句
      monitorId: event.monitor_id, // 执行语句
      timestamp: Date.now(), // 执行语句
    }; // 结束代码块

    fpsWindowFrames += 1; // 执行语句
    if (!fpsWindowStart) fpsWindowStart = now; // 条件判断
    const elapsed = now - fpsWindowStart; // 声明常量 elapsed
    if (elapsed >= 1000) { // 条件判断
      currentFps = Math.round((fpsWindowFrames * 1000) / elapsed); // 赋值 currentFps
      state.fps = currentFps; // 赋值 state.fps
      fpsWindowStart = now; // 赋值 fpsWindowStart
      fpsWindowFrames = 0; // 赋值 fpsWindowFrames
    } // 结束代码块

    if (now - lastHudAt >= HUD_UPDATE_INTERVAL_MS || frameCount <= 2) { // 条件判断
      lastHudAt = now; // 赋值 lastHudAt
      const rttPart = lastRttMs !== null ? ` · ${lastRttMs} ms` : ""; // 声明常量 rttPart
      $("frame-stats").textContent = `${frameCount} 帧`; // 赋值 $("frame-stats").text...
      $("frame-meta").textContent = // 调用 $
        `${frameWidth}×${frameHeight} · ${String(event.codec || "").toUpperCase()} · ${currentFps} fps${rttPart} · ${bytes.toLocaleString()} B`; // 执行语句
    } // 结束代码块
  } // 结束代码块

  function scheduleRender() { // 定义函数 scheduleRender
    if (!screenRaf && connected) { // 条件判断
      screenRaf = requestAnimationFrame(renderTick); // 赋值 screenRaf
    } // 结束代码块
  } // 结束代码块

  function renderTick() { // 定义函数 renderTick
    screenRaf = 0; // 赋值 screenRaf
    if (!connected) return; // 条件判断
    const now = performance.now(); // 声明常量 now
    if (lastRenderAt && now - lastRenderAt < MIN_RENDER_INTERVAL_MS) { // 条件判断
      if (displayPending || jpegDisplayQueue.length > 0) { // 条件判断
        screenRaf = requestAnimationFrame(renderTick); // 赋值 screenRaf
      } // 结束代码块
      return; // 返回结果
    } // 结束代码块
    if (displayPending || jpegDisplayQueue.length > 0) { // 条件判断
      lastRenderAt = now; // 赋值 lastRenderAt
    } // 结束代码块
    if (displayPending) { // 条件判断
      const entry = displayPending; // 声明常量 entry
      displayPending = null; // 赋值 displayPending
      try { // 异常捕获块
        if (entry.event) drawBitmap(entry.bitmap, entry.event); // 条件判断
      } finally { // 最终清理逻辑
        try { // 异常捕获块
          entry.bitmap.close?.(); // 执行语句
        } catch (_) {} // 捕获并处理异常
      } // 结束代码块
      if (entry.event) recordRenderedFrame(entry.event, now); // 条件判断
    } else { // 否则分支
      while (jpegDisplayQueue.length > 0) { // 条件循环
        const entry = jpegDisplayQueue.shift(); // 声明常量 entry
        try { // 异常捕获块
          drawBitmap(entry.bitmap, entry.event); // 调用 drawBitmap
        } finally { // 最终清理逻辑
          try { // 异常捕获块
            entry.bitmap.close?.(); // 执行语句
          } catch (_) {} // 捕获并处理异常
        } // 结束代码块
        recordRenderedFrame(entry.event, now); // 调用 recordRenderedFrame
      } // 结束代码块
    } // 结束代码块
    if (displayPending || jpegDisplayQueue.length > 0) { // 条件判断
      scheduleRender(); // 调用 scheduleRender
    } // 结束代码块
  } // 结束代码块

  // ---- Hardware CSS Cursor (;cursor=meta) ----（中文说明：光标）
  function targetCursorSize(origW, origH, hx, hy, scale) { // 定义函数 targetCursorSize
    if (!origW || !origH) return { width: 16, height: 16, hx: 0, hy: 0 }; // 条件判断
    const s = Number.isFinite(scale) && scale > 0 ? scale : 1; // 声明常量 s
    const rawW = origW * s; // 声明常量 rawW
    const rawH = origH * s; // 声明常量 rawH
    const rawLong = Math.max(rawW, rawH, 1); // 声明常量 rawLong
    const minLong = Math.min(Math.max(origW, origH), 24); // 声明常量 minLong
    const maxLong = 64; // 声明常量 maxLong
    let factor = 1; // 声明变量 factor
    if (rawLong > maxLong) factor = maxLong / rawLong; // 条件判断
    else if (rawLong < minLong) factor = minLong / rawLong; // 否则若满足条件
    const width = Math.max(1, Math.min(64, Math.round(rawW * factor))); // 声明常量 width
    const height = Math.max(1, Math.min(64, Math.round(rawH * factor))); // 声明常量 height
    const scaledHx = Math.max(0, Math.min(width - 1, Math.round((hx * width) / origW))); // 声明常量 scaledHx
    const scaledHy = Math.max(0, Math.min(height - 1, Math.round((hy * height) / origH))); // 声明常量 scaledHy
    return { width, height, hx: scaledHx, hy: scaledHy }; // 返回结果
  } // 结束代码块

  async function buildCursorCss(shape, target) { // 定义函数 buildCursorCss
    const key = `${target.width}x${target.height}@${target.hx},${target.hy}`; // 声明常量 key
    const cached = shape.cssCache.get(key); // 声明常量 cached
    if (cached) return cached; // 条件判断
    let dataUrl; // 声明变量 dataUrl
    if ( // 条件判断
      target.width === shape.width && // 执行语句
      target.height === shape.height && // 执行语句
      shape.width <= 64 && // 执行语句
      shape.height <= 64 // 执行语句
    ) { // 执行语句
      dataUrl = `data:image/png;base64,${bytesToBase64(shape.pngBytes)}`; // 赋值 dataUrl
    } else { // 否则分支
      const bitmap = await createImageBitmap(new Blob([shape.pngBytes], { type: "image/png" })); // 声明常量 bitmap
      try { // 异常捕获块
        if (!cursorResizeCanvas) cursorResizeCanvas = document.createElement("canvas"); // 条件判断
        cursorResizeCanvas.width = target.width; // 赋值 cursorResizeCanvas.width
        cursorResizeCanvas.height = target.height; // 赋值 cursorResizeCanvas.he...
        const ctx = cursorResizeCanvas.getContext("2d"); // 声明常量 ctx
        ctx.clearRect(0, 0, target.width, target.height); // 执行语句
        ctx.drawImage(bitmap, 0, 0, target.width, target.height); // 执行语句
        dataUrl = cursorResizeCanvas.toDataURL("image/png"); // 赋值 dataUrl
      } finally { // 最终清理逻辑
        bitmap.close?.(); // 执行语句
      } // 结束代码块
    } // 结束代码块
    const css = `url("${dataUrl}") ${target.hx} ${target.hy}, default`; // 声明常量 css
    shape.cssCache.set(key, css); // 执行语句
    return css; // 返回结果
  } // 结束代码块

  function applyCursorStyle() { // 定义函数 applyCursorStyle
    const canvas = $("screen"); // 声明常量 canvas
    if (!canvas) return; // 条件判断
    if (!connected || !pointerInsideCanvas) { // 条件判断
      canvas.style.cursor = ""; // 赋值 canvas.style.cursor
      return; // 返回结果
    } // 结束代码块
    if (!cursorMetaActive) { // 条件判断
      canvas.style.cursor = "none"; // 赋值 canvas.style.cursor
      return; // 返回结果
    } // 结束代码块
    if (!activeCursorVisible) { // 条件判断
      canvas.style.cursor = "none"; // 赋值 canvas.style.cursor
      return; // 返回结果
    } // 结束代码块
    canvas.style.cursor = activeCursorCss || "default"; // 赋值 canvas.style.cursor
  } // 结束代码块

  function refreshActiveCursorCss() { // 定义函数 refreshActiveCursorCss
    const shape = cursorShapes.get(activeCursorHash); // 声明常量 shape
    if (!shape) { // 条件判断
      activeCursorCss = "default"; // 赋值 activeCursorCss
      applyCursorStyle(); // 调用 applyCursorStyle
      return; // 返回结果
    } // 结束代码块
    const canvas = $("screen"); // 声明常量 canvas
    const box = canvas ? imageContentRect(canvas) : null; // 声明常量 box
    const scale = box && canvas.width ? box.width / canvas.width : 1; // 声明常量 scale
    const target = targetCursorSize( // 声明常量 target
      shape.width, // 执行语句
      shape.height, // 执行语句
      shape.hotspotX, // 执行语句
      shape.hotspotY, // 执行语句
      scale, // 执行语句
    ); // 执行语句
    const token = ++cursorStyleToken; // 声明常量 token
    buildCursorCss(shape, target) // 调用 buildCursorCss
      .then((css) => { // 执行语句
        if (token !== cursorStyleToken) return; // 条件判断
        activeCursorCss = css; // 赋值 activeCursorCss
        applyCursorStyle(); // 调用 applyCursorStyle
      }) // 结束代码块
      .catch(() => { // 执行语句
        if (token !== cursorStyleToken) return; // 条件判断
        activeCursorCss = "default"; // 赋值 activeCursorCss
        applyCursorStyle(); // 调用 applyCursorStyle
      }); // 结束代码块
  } // 结束代码块

  function updateTouchCursorOverlay() { // 定义函数 updateTouchCursorOverlay
    const img = $("remote-cursor"); // 声明常量 img
    if (!img) return; // 条件判断
    if ( // 条件判断
      !connected || // 执行语句
      !cursorMetaActive || // 执行语句
      !touchSessionActive || // 执行语句
      !activeCursorVisible || // 执行语句
      !lastCursorPos // 执行语句
    ) { // 执行语句
      img.hidden = true; // 赋值 img.hidden
      return; // 返回结果
    } // 结束代码块
    const shape = cursorShapes.get(lastCursorPos.hash); // 声明常量 shape
    const canvas = $("screen"); // 声明常量 canvas
    const wrap = $("canvas-wrap"); // 声明常量 wrap
    const box = canvas ? imageContentRect(canvas) : null; // 声明常量 box
    if (!shape || !box || !wrap || !canvas.width || !canvas.height) { // 条件判断
      img.hidden = true; // 赋值 img.hidden
      return; // 返回结果
    } // 结束代码块
    const wrapRect = wrap.getBoundingClientRect(); // 声明常量 wrapRect
    const scaleX = box.width / canvas.width; // 声明常量 scaleX
    const scaleY = box.height / canvas.height; // 声明常量 scaleY
    const target = targetCursorSize( // 声明常量 target
      shape.width, // 执行语句
      shape.height, // 执行语句
      shape.hotspotX, // 执行语句
      shape.hotspotY, // 执行语句
      scaleX, // 执行语句
    ); // 执行语句
    if (img.dataset.hash !== lastCursorPos.hash) { // 条件判断
      img.src = `data:image/png;base64,${bytesToBase64(shape.pngBytes)}`; // 赋值 img.src
      img.dataset.hash = lastCursorPos.hash; // 赋值 img.dataset.hash
    } // 结束代码块
    const x = box.left - wrapRect.left + lastCursorPos.x * scaleX - target.hx; // 声明常量 x
    const y = box.top - wrapRect.top + lastCursorPos.y * scaleY - target.hy; // 声明常量 y
    img.style.width = `${target.width}px`; // 赋值 img.style.width
    img.style.height = `${target.height}px`; // 赋值 img.style.height
    img.style.transform = `translate3d(${Math.round(x)}px, ${Math.round(y)}px, 0)`; // 赋值 img.style.transform
    img.hidden = false; // 赋值 img.hidden
  } // 结束代码块

  function clearCursorState() { // 定义函数 clearCursorState
    cursorMetaActive = false; // 赋值 cursorMetaActive
    state.cursorMeta = false; // 赋值 state.cursorMeta
    cursorShapes.clear(); // 执行语句
    requestedCursorShapes.clear(); // 执行语句
    activeCursorHash = "0"; // 赋值 activeCursorHash
    activeCursorVisible = true; // 赋值 activeCursorVisible
    activeCursorCss = "default"; // 赋值 activeCursorCss
    lastCursorPos = null; // 赋值 lastCursorPos
    cursorStyleToken += 1; // 执行语句
    const screen = $("screen"); // 声明常量 screen
    if (screen) screen.style.cursor = ""; // 条件判断
    const img = $("remote-cursor"); // 声明常量 img
    if (img) { // 条件判断
      img.hidden = true; // 赋值 img.hidden
      img.removeAttribute("data-hash"); // 执行语句
    } // 结束代码块
  } // 结束代码块

  // Drops all in-flight frame state so a stale decoded frame can never be（中文说明：状态、帧）
  // drawn after a disconnect or into a new session.（中文说明：连接、断开连接）
  function clearDisplayState() { // 定义函数 clearDisplayState
    if (screenRaf) { // 条件判断
      cancelAnimationFrame(screenRaf); // 调用 cancelAnimationFrame
      screenRaf = 0; // 赋值 screenRaf
    } // 结束代码块
    h264Fallback = false; // 赋值 h264Fallback
    h264AwaitingKeyframe = true; // 赋值 h264AwaitingKeyframe
    lastH264Seq = null; // 赋值 lastH264Seq
    h264ConsecutiveErrors = 0; // 赋值 h264ConsecutiveErrors
    lastH264Event = null; // 赋值 lastH264Event
    lastKeyframeReqAt = 0; // 赋值 lastKeyframeReqAt
    clearVideoDecoder(); // 调用 clearVideoDecoder
    clearJpegQueue(); // 调用 clearJpegQueue
    if (displayPending) { // 条件判断
      try { // 异常捕获块
        displayPending.bitmap.close?.(); // 执行语句
      } catch (_) {} // 捕获并处理异常
      displayPending = null; // 赋值 displayPending
    } // 结束代码块
    state.plainVideo = false; // 赋值 state.plainVideo
    state.codec = ""; // 赋值 state.codec
    state.fps = 0; // 赋值 state.fps
    state.rttMs = null; // 赋值 state.rttMs
    lastRttMs = null; // 赋值 lastRttMs
    pingSentAt.clear(); // 执行语句
    fpsWindowStart = 0; // 赋值 fpsWindowStart
    fpsWindowFrames = 0; // 赋值 fpsWindowFrames
    currentFps = 0; // 赋值 currentFps
    lastRenderAt = 0; // 赋值 lastRenderAt
    lastHudAt = 0; // 赋值 lastHudAt
    if (glState) { // 条件判断
      glState.texWidth = 0; // 赋值 glState.texWidth
      glState.texHeight = 0; // 赋值 glState.texHeight
    } // 结束代码块
    clearCursorState(); // 调用 clearCursorState
  } // 结束代码块

  function handleHostEvent(event, hasBinaryPayload) { // 定义函数 handleHostEvent
    if (event.kind === "welcome") { // 条件判断
      const expectedVer = wasm.exports.aurora_protocol_version?.() ?? 7; // 声明常量 expectedVer
      if (event.version !== expectedVer) { // 条件判断
        throw new Error( // 抛出异常
          `版本不一致，被控端为 ${event.app_version || "unknown"}（协议 v${event.version}），` + // 执行语句
          `当前客户端协议 v${expectedVer}，请使用相同版本`, // 执行语句
        ); // 执行语句
      } // 结束代码块
      if (normalizeCode(event.session_code) !== expectedCode) { // 条件判断
        throw new Error("会话码校验失败，已拒绝此主机"); // 抛出异常
      } // 结束代码块
      state.hostName = event.device_name || "远程桌面"; // 赋值 state.hostName
      $("host-name").textContent = `${event.device_name || "远程桌面"} · ${event.os || ""}`; // 赋值 $("host-name").textCo...
      $("frame-meta").textContent = `v${event.app_version || ""} · 协议 v${event.version} · ${event.monitors?.length || 0} 个显示器`; // 赋值 $("frame-meta").textC...
      showViewer(); // 调用 showViewer
      const monitorId = event.monitors && event.monitors.length ? event.monitors[0].id : 0; // 声明常量 monitorId
      currentMonitorId = monitorId; // 赋值 currentMonitorId
      sendSetQuality(92, 3840, 60, -1); // 调用 sendSetQuality
      // Kick off an immediate ping to populate RTT in the HUD.（中文说明）
      pingSequence += 1; // 执行语句
      pingSentAt.set(pingSequence, performance.now()); // 执行语句
      sendPing(pingSequence); // 调用 sendPing
      return; // 返回结果
    } // 结束代码块
    if (event.kind === "plain_video_enabled") { // 条件判断
      state.plainVideo = true; // 赋值 state.plainVideo
      return; // 返回结果
    } // 结束代码块
    if (event.kind === "frame") { // 条件判断
      if (event.codec === "h264") { // 条件判断
        const bytes = hasBinaryPayload ? readBinaryOutputCopy() : b64ToBytes(event.h264_base64); // 声明常量 bytes
        enqueueH264Frame(event, bytes); // 调用 enqueueH264Frame
      } else { // 否则分支
        const bytes = hasBinaryPayload ? readBinaryOutputCopy() : b64ToBytes(event.jpeg_base64); // 声明常量 bytes
        enqueueJpegFrame(event, bytes); // 调用 enqueueJpegFrame
      } // 结束代码块
      return; // 返回结果
    } // 结束代码块
    if (event.kind === "cursor_shape") { // 条件判断
      cursorMetaActive = true; // 赋值 cursorMetaActive
      state.cursorMeta = true; // 赋值 state.cursorMeta
      const hash = String(event.hash || "0"); // 声明常量 hash
      const pngBytes = hasBinaryPayload ? readBinaryOutputCopy() : b64ToBytes(event.png_base64); // 声明常量 pngBytes
      if (cursorShapes.size >= MAX_CURSOR_CACHE && !cursorShapes.has(hash)) { // 条件判断
        const oldest = cursorShapes.keys().next().value; // 声明常量 oldest
        cursorShapes.delete(oldest); // 执行语句
      } // 结束代码块
      cursorShapes.set(hash, { // 执行语句
        width: event.width, // 执行语句
        height: event.height, // 执行语句
        hotspotX: event.hotspot_x, // 执行语句
        hotspotY: event.hotspot_y, // 执行语句
        pngBytes, // 执行语句
        cssCache: new Map(), // 执行语句
      }); // 结束代码块
      requestedCursorShapes.delete(hash); // 执行语句
      if (hash === activeCursorHash || activeCursorHash === "0") { // 条件判断
        activeCursorHash = hash; // 赋值 activeCursorHash
        refreshActiveCursorCss(); // 调用 refreshActiveCursorCss
      } // 结束代码块
      updateTouchCursorOverlay(); // 调用 updateTouchCursorOverlay
      return; // 返回结果
    } // 结束代码块
    if (event.kind === "cursor_pos") { // 条件判断
      cursorMetaActive = true; // 赋值 cursorMetaActive
      state.cursorMeta = true; // 赋值 state.cursorMeta
      const hash = String(event.hash || "0"); // 声明常量 hash
      lastCursorPos = { // 赋值 lastCursorPos
        monitorId: event.monitor_id, // 执行语句
        x: event.x, // 执行语句
        y: event.y, // 执行语句
        visible: Boolean(event.visible), // 执行语句
        hash, // 执行语句
      }; // 结束代码块
      activeCursorVisible = Boolean(event.visible); // 赋值 activeCursorVisible
      if (hash !== "0" && hash !== activeCursorHash) { // 条件判断
        activeCursorHash = hash; // 赋值 activeCursorHash
        if (cursorShapes.has(hash)) { // 条件判断
          refreshActiveCursorCss(); // 调用 refreshActiveCursorCss
        } else if (!requestedCursorShapes.has(hash)) { // 否则若满足条件
          requestedCursorShapes.add(hash); // 执行语句
          try { // 异常捕获块
            sendRequestCursorShape(hash); // 调用 sendRequestCursorShape
          } catch (_) {} // 捕获并处理异常
        } // 结束代码块
      } // 结束代码块
      applyCursorStyle(); // 调用 applyCursorStyle
      updateTouchCursorOverlay(); // 调用 updateTouchCursorOverlay
      return; // 返回结果
    } // 结束代码块
    if (event.kind === "pong") { // 条件判断
      lastPongAt = Date.now(); // 赋值 lastPongAt
      const sent = pingSentAt.get(event.sequence); // 声明常量 sent
      if (typeof sent === "number") { // 条件判断
        lastRttMs = Math.max(0, Math.round(performance.now() - sent)); // 赋值 lastRttMs
        state.rttMs = lastRttMs; // 赋值 state.rttMs
        pingSentAt.delete(event.sequence); // 执行语句
      } // 结束代码块
      return; // 返回结果
    } // 结束代码块
    if (event.kind === "notice") { // 条件判断
      setHint(event.text, event.level === "error"); // 调用 setHint
      return; // 返回结果
    } // 结束代码块
    if (event.kind === "bye") { // 条件判断
      setStatus("对端已结束会话", "offline"); // 调用 setStatus
      closeSocket(); // 调用 closeSocket
      showConnect(`会话已结束: ${event.reason}`); // 调用 showConnect
    } // 结束代码块
  } // 结束代码块

  function handleHostPayload(base64) { // 定义函数 handleHostPayload
    const event = call1("aurora_open_host", base64); // 声明常量 event
    handleHostEvent(event, false); // 调用 handleHostEvent
  } // 结束代码块

  function handleRelayMessage(message) { // 定义函数 handleRelayMessage
    switch (message.type) { // 分支匹配
      case "payload": // 分支选项
        handleEncrypted(message.data); // 调用 handleEncrypted
        break; // 跳出循环或分支
      case "error": // 分支选项
        failSession(new Error(`中继拒绝: ${formatRelayError(message.error)}`)); // 调用 failSession
        break; // 跳出循环或分支
      case "peer_left": // 分支选项
        failSession(new Error("对端已离开房间")); // 调用 failSession
        break; // 跳出循环或分支
      case "created": // 分支选项
      case "pong": // 分支选项
        break; // 跳出循环或分支
      default: // 分支选项
        break; // 跳出循环或分支
    } // 结束代码块
  } // 结束代码块

  function completeHandshake2(msg2Base64) { // 定义函数 completeHandshake2
    const result = call1("aurora_handshake2", msg2Base64); // 声明常量 result
    sendPayload(result.msg3); // 调用 sendPayload
    let clientOs = navigator.platform || "browser"; // 声明变量 clientOs
    if (advertisesH264) clientOs += ";video=h264"; // 条件判断
    clientOs += ";video=plain;cursor=meta"; // 执行语句
    const hello = call2("aurora_seal_hello", "Aurora Desk Browser", clientOs); // 声明常量 hello
    sendPayload(hello.payload); // 调用 sendPayload
    handshakeStage = "awaiting_welcome"; // 赋值 handshakeStage
  } // 结束代码块

  function handleEncrypted(base64) { // 定义函数 handleEncrypted
    if (handshakeStage === "awaiting_msg2") { // 条件判断
      completeHandshake2(base64); // 调用 completeHandshake2
      return; // 返回结果
    } // 结束代码块
    if (handshakeStage === "awaiting_welcome" || handshakeStage === "ready") { // 条件判断
      if (handshakeStage === "awaiting_welcome") handshakeStage = "ready"; // 条件判断
      handleHostPayload(base64); // 调用 handleHostPayload
      return; // 返回结果
    } // 结束代码块
    throw new Error("收到意外的加密数据"); // 抛出异常
  } // 结束代码块

  function handleBinaryFrame(arrayBuffer) { // 定义函数 handleBinaryFrame
    if (handshakeStage === "awaiting_msg2") { // 条件判断
      completeHandshake2(bytesToBase64(new Uint8Array(arrayBuffer))); // 调用 completeHandshake2
      return; // 返回结果
    } // 结束代码块
    if (handshakeStage === "awaiting_welcome" || handshakeStage === "ready") { // 条件判断
      if (handshakeStage === "awaiting_welcome") handshakeStage = "ready"; // 条件判断
      const event = openHostBinary(arrayBuffer); // 声明常量 event
      handleHostEvent(event, true); // 调用 handleHostEvent
      return; // 返回结果
    } // 结束代码块
    throw new Error("收到意外的加密数据"); // 抛出异常
  } // 结束代码块

  function formatRelayError(error) { // 定义函数 formatRelayError
    if (typeof error === "string") return error; // 条件判断
    if (error && typeof error === "object") { // 条件判断
      return Object.entries(error).map(([key, value]) => `${key}: ${value}`).join(", "); // 返回结果
    } // 结束代码块
    return String(error); // 返回结果
  } // 结束代码块

  function failSession(error) { // 定义函数 failSession
    state.error = error.message; // 赋值 state.error
    setStatus("连接失败", "offline"); // 调用 setStatus
    closeSocket(); // 调用 closeSocket
    showConnect(error.message || "连接失败"); // 调用 showConnect
  } // 结束代码块

  function closeSocket() { // 定义函数 closeSocket
    const connection = socket; // 声明常量 connection
    socket = null; // 赋值 socket
    if (connection) { // 条件判断
      try { // 异常捕获块
        connection.close(); // 执行语句
      } catch (_) {} // 捕获并处理异常
    } // 结束代码块
    connected = false; // 赋值 connected
    state.connected = false; // 赋值 state.connected
    clearDisplayState(); // 调用 clearDisplayState
    pendingPointer = null; // 赋值 pendingPointer
    pressedButtons.clear(); // 执行语句
    if (pointerTimer) { // 条件判断
      clearTimeout(pointerTimer); // 调用 clearTimeout
      pointerTimer = 0; // 赋值 pointerTimer
    } // 结束代码块
    lastPointerSentAt = 0; // 赋值 lastPointerSentAt
    clearInterval(pingTimer); // 调用 clearInterval
    pingTimer = 0; // 赋值 pingTimer
    lastPongAt = Date.now(); // 赋值 lastPongAt
    try { // 异常捕获块
      call0("aurora_reset"); // 调用 call0
    } catch (_) {} // 捕获并处理异常
  } // 结束代码块

  async function connect(event) { // 定义函数 connect
    if (event && typeof event.preventDefault === "function") event.preventDefault(); // 条件判断
    if (state.connecting) return; // 条件判断
    const relay = $("relay-input").value; // 声明常量 relay
    let code = $("code-input").value.trim(); // 声明变量 code
    let password = $("password-input").value; // 声明变量 password
    if (!password) { // 条件判断
      const pair = parseSharePair(code); // 声明常量 pair
      if (pair) { // 条件判断
        code = pair.code; // 赋值 code
        password = pair.password; // 赋值 password
        $("code-input").value = formatSessionCode(pair.code); // 赋值 $("code-input").value
        $("password-input").value = pair.password; // 赋值 $("password-input").v...
      } // 结束代码块
    } // 结束代码块
    const unsupported = browserSupportError(); // 声明常量 unsupported
    if (unsupported) return setHint(unsupported, true); // 条件判断
    if (!code) return setHint("请输入会话码", true); // 条件判断
    expectedCode = normalizeCode(code); // 赋值 expectedCode
    state.connecting = true; // 赋值 state.connecting
    state.error = ""; // 赋值 state.error
    lastPongAt = Date.now(); // 赋值 lastPongAt
    $("connect-button").disabled = true; // 赋值 $("connect-button").d...
    $("connect-button").textContent = "加载加密核心…"; // 赋值 $("connect-button").t...
    try { // 异常捕获块
      await loadCore(); // 执行语句
      advertisesH264 = await supportsH264(); // 赋值 advertisesH264
      const start = call2("aurora_new_session", password, code); // 声明常量 start
      $("password-input").value = ""; // 赋值 $("password-input").v...
      const url = relayWebSocketUrl(relay); // 声明常量 url
      setStatus("正在连接中继…", null); // 调用 setStatus
      const connection = new WebSocket(url); // 声明常量 connection
      socket = connection; // 赋值 socket
      connection.binaryType = "arraybuffer"; // 赋值 connection.binaryType
      connection.addEventListener("open", () => { // 执行语句
        if (socket !== connection) return; // 条件判断
        setStatus("已连接中继，等待房间…", null); // 调用 setStatus
        try { // 异常捕获块
          sendJson({ type: "join", code }); // 调用 sendJson
        } catch (error) { // 捕获并处理异常
          failSession(error); // 调用 failSession
        } // 结束代码块
      }); // 结束代码块
      connection.addEventListener("message", (event) => { // 执行语句
        if (socket !== connection) return; // 条件判断
        try { // 异常捕获块
          if (typeof event.data !== "string") { // 条件判断
            handleBinaryFrame(event.data); // 调用 handleBinaryFrame
            return; // 返回结果
          } // 结束代码块
          const message = JSON.parse(event.data); // 声明常量 message
          if (message.type === "joined") { // 条件判断
            handshakeStage = "awaiting_msg2"; // 赋值 handshakeStage
            lastPongAt = Date.now(); // 赋值 lastPongAt
            setStatus("正在建立端到端加密…", null); // 调用 setStatus
            sendPayload(start.msg1); // 调用 sendPayload
            return; // 返回结果
          } // 结束代码块
          handleRelayMessage(message); // 调用 handleRelayMessage
        } catch (error) { // 捕获并处理异常
          failSession(error); // 调用 failSession
        } // 结束代码块
      }); // 结束代码块
      connection.addEventListener("error", () => { // 执行语句
        if (socket === connection) failSession(new Error("无法连接 relay WebSocket")); // 条件判断
      }); // 结束代码块
      connection.addEventListener("close", () => { // 执行语句
        if (socket !== connection) return; // 条件判断
        setStatus(connected ? "连接已断开" : "中继在连接完成前关闭", "offline"); // 调用 setStatus
        closeSocket(); // 调用 closeSocket
        showConnect("连接已断开，请重新连接"); // 调用 showConnect
      }); // 结束代码块
      pingTimer = setInterval(() => { // 赋值 pingTimer
        if (socket !== connection || !connected) return; // 条件判断
        pingSequence += 1; // 执行语句
        pingSentAt.set(pingSequence, performance.now()); // 执行语句
        if (pingSentAt.size > 16) { // 条件判断
          const oldest = pingSentAt.keys().next().value; // 声明常量 oldest
          pingSentAt.delete(oldest); // 执行语句
        } // 结束代码块
        try { // 异常捕获块
          sendPing(pingSequence); // 调用 sendPing
        } catch (_) {} // 捕获并处理异常
        if (Date.now() - lastPongAt > 30000) { // 条件判断
          failSession(new Error("心跳超时，远端无响应")); // 调用 failSession
        } // 结束代码块
      }, 8000); // 执行语句
    } catch (error) { // 捕获并处理异常
      failSession(error); // 调用 failSession
    } // 结束代码块
  } // 结束代码块

  function imageContentRect(canvas) { // 定义函数 imageContentRect
    const rect = canvas.getBoundingClientRect(); // 声明常量 rect
    if (rect.width <= 0 || rect.height <= 0) return null; // 条件判断
    const frameWidth = canvas.width || rect.width; // 声明常量 frameWidth
    const frameHeight = canvas.height || rect.height; // 声明常量 frameHeight
    const scale = Math.min(rect.width / frameWidth, rect.height / frameHeight); // 声明常量 scale
    const displayWidth = frameWidth * scale; // 声明常量 displayWidth
    const displayHeight = frameHeight * scale; // 声明常量 displayHeight
    if (!(displayWidth > 0) || !(displayHeight > 0)) return null; // 条件判断
    const left = rect.left + (rect.width - displayWidth) / 2; // 声明常量 left
    const top = rect.top + (rect.height - displayHeight) / 2; // 声明常量 top
    return { left, top, width: displayWidth, height: displayHeight }; // 返回结果
  } // 结束代码块

  function pointerCommand(clientX, clientY) { // 定义函数 pointerCommand
    const canvas = $("screen"); // 声明常量 canvas
    const box = imageContentRect(canvas); // 声明常量 box
    if (!box) return null; // 条件判断
    const x = Math.min(1, Math.max(0, (clientX - box.left) / box.width)); // 声明常量 x
    const y = Math.min(1, Math.max(0, (clientY - box.top) / box.height)); // 声明常量 y
    return { monitor_id: currentMonitorId, x, y }; // 返回结果
  } // 结束代码块

  // Leading-edge + 8ms coalesced pointer dispatch: immediate send when idle,（中文说明：发送）
  // coalesced to ~125Hz during rapid motion.（中文说明）
  function queuePointerMove(event) { // 定义函数 queuePointerMove
    if (!connected) return; // 条件判断
    pendingPointer = { x: event.clientX, y: event.clientY }; // 赋值 pendingPointer
    const elapsed = performance.now() - lastPointerSentAt; // 声明常量 elapsed
    if (elapsed >= POINTER_MIN_INTERVAL_MS && socket && socket.bufferedAmount <= POINTER_BUFFER_LIMIT) { // 条件判断
      flushPointerMove(); // 调用 flushPointerMove
    } else if (!pointerTimer) { // 否则若满足条件
      const wait = Math.max(1, POINTER_MIN_INTERVAL_MS - elapsed); // 声明常量 wait
      pointerTimer = setTimeout(flushPointerMove, wait); // 赋值 pointerTimer
    } // 结束代码块
  } // 结束代码块

  function flushPointerMove() { // 定义函数 flushPointerMove
    if (pointerTimer) { // 条件判断
      clearTimeout(pointerTimer); // 调用 clearTimeout
      pointerTimer = 0; // 赋值 pointerTimer
    } // 结束代码块
    if (!pendingPointer || !connected) return; // 条件判断
    if (!socket || socket.readyState !== WebSocket.OPEN) return; // 条件判断
    if (socket.bufferedAmount > POINTER_BUFFER_LIMIT) { // 条件判断
      pointerTimer = setTimeout(flushPointerMove, POINTER_MIN_INTERVAL_MS); // 赋值 pointerTimer
      return; // 返回结果
    } // 结束代码块
    const { x, y } = pendingPointer; // 赋值 const { x, y }
    pendingPointer = null; // 赋值 pendingPointer
    const command = pointerCommand(x, y); // 声明常量 command
    if (command) { // 条件判断
      lastPointerSentAt = performance.now(); // 赋值 lastPointerSentAt
      sendPointerMove(command.monitor_id, command.x, command.y); // 调用 sendPointerMove
    } // 结束代码块
  } // 结束代码块

  function sendButton(event, button, action) { // 定义函数 sendButton
    sendButtonAt(event.clientX, event.clientY, button, action); // 调用 sendButtonAt
  } // 结束代码块

  function sendButtonAt(clientX, clientY, button, action) { // 定义函数 sendButtonAt
    pendingPointer = null; // 赋值 pendingPointer
    if (pointerTimer) { // 条件判断
      clearTimeout(pointerTimer); // 调用 clearTimeout
      pointerTimer = 0; // 赋值 pointerTimer
    } // 结束代码块
    const command = pointerCommand(clientX, clientY); // 声明常量 command
    if (command) { // 条件判断
      lastPointerSentAt = performance.now(); // 赋值 lastPointerSentAt
      sendPointerMove(command.monitor_id, command.x, command.y); // 调用 sendPointerMove
    } // 结束代码块
    sendControl({ type: "mouse_button", button, action }); // 调用 sendControl
  } // 结束代码块

  function mouseButtonName(button) { // 定义函数 mouseButtonName
    if (button === 0) return "left"; // 条件判断
    if (button === 1) return "middle"; // 条件判断
    if (button === 2) return "right"; // 条件判断
    return null; // 返回结果
  } // 结束代码块

  function installInputHandlers() { // 定义函数 installInputHandlers
    const canvas = $("screen"); // 声明常量 canvas
    canvas.addEventListener("mousemove", (event) => { // 执行语句
      if (isSyntheticMouse(event)) return; // 条件判断
      const box = connected ? imageContentRect(canvas) : null; // 声明常量 box
      pointerInsideCanvas = Boolean( // 赋值 pointerInsideCanvas
        box && // 执行语句
          event.clientX >= box.left && // 执行语句
          event.clientX <= box.left + box.width && // 执行语句
          event.clientY >= box.top && // 执行语句
          event.clientY <= box.top + box.height, // 执行语句
      ); // 执行语句
      applyCursorStyle(); // 调用 applyCursorStyle
      queuePointerMove(event); // 调用 queuePointerMove
    }); // 结束代码块
    canvas.addEventListener("mouseleave", () => { // 执行语句
      pointerInsideCanvas = false; // 赋值 pointerInsideCanvas
      applyCursorStyle(); // 调用 applyCursorStyle
    }); // 结束代码块
    canvas.addEventListener("mousedown", (event) => { // 执行语句
      if (!connected) return; // 条件判断
      if (isSyntheticMouse(event)) return; // 条件判断
      event.preventDefault(); // 执行语句
      $("canvas-wrap").focus(); // 调用 $
      const button = mouseButtonName(event.button); // 声明常量 button
      if (button) { // 条件判断
        sendButton(event, button, "down"); // 调用 sendButton
        pressedButtons.add(button); // 执行语句
      } // 结束代码块
    }); // 结束代码块
    window.addEventListener("mouseup", (event) => { // 执行语句
      if (!connected) return; // 条件判断
      if (isSyntheticMouse(event)) return; // 条件判断
      const button = mouseButtonName(event.button); // 声明常量 button
      if (pressedButtons.delete(button)) { // 条件判断
        event.preventDefault(); // 执行语句
        sendButton(event, button, "up"); // 调用 sendButton
      } // 结束代码块
    }); // 结束代码块
    canvas.addEventListener("contextmenu", (event) => event.preventDefault()); // 执行语句
    canvas.addEventListener( // 执行语句
      "wheel", // 执行语句
      (event) => { // 执行语句
        if (!connected) return; // 条件判断
        if (isSyntheticMouse(event)) return; // 条件判断
        event.preventDefault(); // 执行语句
        if (pendingPointer) flushPointerMove(); // 条件判断
        sendControl({ // 调用 sendControl
          type: "wheel", // 执行语句
          horizontal: Math.round(event.deltaX), // 执行语句
          vertical: Math.round(event.deltaY), // 执行语句
        }); // 结束代码块
      }, // 结束代码块
      { passive: false }, // 执行语句
    ); // 执行语句
    window.addEventListener("keydown", (event) => { // 执行语句
      if (!connected || !viewerVisible) return; // 条件判断
      if (event.target instanceof HTMLInputElement || event.target instanceof HTMLTextAreaElement) return; // 条件判断
      if (!event.code) return; // 条件判断
      sendControl({ type: "key", action: "down", key: event.code }); // 调用 sendControl
      if (event.code === "Tab" || event.code === "Space" || event.code.startsWith("Arrow")) { // 条件判断
        event.preventDefault(); // 执行语句
      } // 结束代码块
    }); // 结束代码块
    window.addEventListener("keyup", (event) => { // 执行语句
      if (!connected || !viewerVisible) return; // 条件判断
      if (event.target instanceof HTMLInputElement || event.target instanceof HTMLTextAreaElement) return; // 条件判断
      if (!event.code) return; // 条件判断
      sendControl({ type: "key", action: "up", key: event.code }); // 调用 sendControl
    }); // 结束代码块
    window.addEventListener("resize", () => { // 执行语句
      if (connected && cursorMetaActive) { // 条件判断
        refreshActiveCursorCss(); // 调用 refreshActiveCursorCss
        updateTouchCursorOverlay(); // 调用 updateTouchCursorOverlay
      } // 结束代码块
    }); // 结束代码块
    installTouchHandlers(); // 调用 installTouchHandlers
  } // 结束代码块

  // ---- 移动端 / 触控 / 电视盒子 ----
  function setViewZoom(zoom) { // 定义函数 setViewZoom
    viewZoom = Math.min(4, Math.max(0.5, zoom)); // 赋值 viewZoom
    const canvas = $("screen"); // 声明常量 canvas
    canvas.style.transformOrigin = "0 0"; // 赋值 canvas.style.transfor...
    canvas.style.transform = `scale(${viewZoom})`; // 赋值 canvas.style.transform
    if (connected && cursorMetaActive) { // 条件判断
      refreshActiveCursorCss(); // 调用 refreshActiveCursorCss
      updateTouchCursorOverlay(); // 调用 updateTouchCursorOverlay
    } // 结束代码块
  } // 结束代码块

  function isCoarsePointer() { // 定义函数 isCoarsePointer
    return Boolean( // 返回结果
      window.matchMedia && window.matchMedia("(pointer: coarse)").matches, // 执行语句
    ); // 执行语句
  } // 结束代码块

  function isTvDevice() { // 定义函数 isTvDevice
    const ua = navigator.userAgent || ""; // 声明常量 ua
    return /(TV|SmartTV|Tizen|Web0S|WebOS|VIDAA|PlayStation|Xbox|AFT[BMST])/i.test( // 返回结果
      ua, // 执行语句
    ); // 执行语句
  } // 结束代码块

  // 浏览器会在触摸后被合成鼠标事件（iOS/部分 Android 均如此），
  // 用会话标记避免同一手势被发送两次。
  function isSyntheticMouse(event) { // 定义函数 isSyntheticMouse
    if (touchSessionActive) return true; // 条件判断
    const capability = event.sourceCapabilities; // 声明常量 capability
    return Boolean(capability && capability.firesTouchEvents); // 返回结果
  } // 结束代码块

  function scheduleTouchSessionClear() { // 定义函数 scheduleTouchSessionClear
    if (touchSessionClear) clearTimeout(touchSessionClear); // 条件判断
    touchSessionClear = setTimeout(() => { // 赋值 touchSessionClear
      touchSessionActive = false; // 赋值 touchSessionActive
      touchSessionClear = 0; // 赋值 touchSessionClear
      updateTouchCursorOverlay(); // 调用 updateTouchCursorOverlay
    }, 700); // 执行语句
  } // 结束代码块

  function touchPinchBase() { // 定义函数 touchPinchBase
    const ids = Array.from(touchPointers.keys()); // 声明常量 ids
    const a = touchPointers.get(ids[0]); // 声明常量 a
    const b = touchPointers.get(ids[1]); // 声明常量 b
    return { // 返回结果
      baseDist: Math.hypot(a.x - b.x, a.y - b.y), // 执行语句
      baseMidX: (a.x + b.x) / 2, // 执行语句
      baseMidY: (a.y + b.y) / 2, // 执行语句
      baseZoom: viewZoom, // 执行语句
    }; // 结束代码块
  } // 结束代码块

  function startTouchLongPress() { // 定义函数 startTouchLongPress
    longPressFired = false; // 赋值 longPressFired
    longPressTimer = setTimeout(() => { // 赋值 longPressTimer
      if (!connected || touchPointers.size !== 1) return; // 条件判断
      const point = Array.from(touchPointers.values())[0]; // 声明常量 point
      if (point.moved) return; // 条件判断
      longPressFired = true; // 赋值 longPressFired
      sendButtonAt(point.x, point.y, "right", "down"); // 调用 sendButtonAt
    }, 500); // 执行语句
  } // 结束代码块

  function cancelTouchLongPress() { // 定义函数 cancelTouchLongPress
    if (longPressTimer) clearTimeout(longPressTimer); // 条件判断
    longPressTimer = 0; // 赋值 longPressTimer
  } // 结束代码块

  function touchTap(clientX, clientY) { // 定义函数 touchTap
    const now = Date.now(); // 声明常量 now
    const previous = lastTapPoint; // 声明常量 previous
    const close = Boolean( // 声明常量 close
      previous && // 执行语句
        Math.abs(clientX - previous.x) < 28 && // 执行语句
        Math.abs(clientY - previous.y) < 28, // 执行语句
    ); // 执行语句
    if (close && now - lastTapAt < 350) { // 条件判断
      setViewZoom(1); // 调用 setViewZoom
      lastTapAt = 0; // 赋值 lastTapAt
      lastTapPoint = null; // 赋值 lastTapPoint
      return; // 返回结果
    } // 结束代码块
    lastTapAt = now; // 赋值 lastTapAt
    lastTapPoint = { x: clientX, y: clientY }; // 赋值 lastTapPoint
    sendButtonAt(clientX, clientY, "left", "down"); // 调用 sendButtonAt
    sendButtonAt(clientX, clientY, "left", "up"); // 调用 sendButtonAt
  } // 结束代码块

  function installTouchHandlers() { // 定义函数 installTouchHandlers
    if (!window.PointerEvent) return; // 条件判断
    const wrap = $("canvas-wrap"); // 声明常量 wrap

    wrap.addEventListener( // 执行语句
      "pointerdown", // 执行语句
      (event) => { // 执行语句
        if (event.pointerType !== "touch") return; // 条件判断
        if (!connected) return; // 条件判断
        event.preventDefault(); // 执行语句
        try { // 异常捕获块
          wrap.setPointerCapture(event.pointerId); // 执行语句
        } catch (_) {} // 捕获并处理异常
        touchSessionActive = true; // 赋值 touchSessionActive
        if (touchSessionClear) { // 条件判断
          clearTimeout(touchSessionClear); // 调用 clearTimeout
          touchSessionClear = 0; // 赋值 touchSessionClear
        } // 结束代码块
        touchPointers.set(event.pointerId, { // 执行语句
          x: event.clientX, // 执行语句
          y: event.clientY, // 执行语句
          startX: event.clientX, // 执行语句
          startY: event.clientY, // 执行语句
          startAt: Date.now(), // 执行语句
          moved: false, // 执行语句
        }); // 结束代码块
        if (touchPointers.size === 1) { // 条件判断
          startTouchLongPress(); // 调用 startTouchLongPress
        } else if (touchPointers.size === 2) { // 否则若满足条件
          cancelTouchLongPress(); // 调用 cancelTouchLongPress
          twoFingerUsed = true; // 赋值 twoFingerUsed
          twoFinger = touchPinchBase(); // 赋值 twoFinger
        } else { // 否则分支
          cancelTouchLongPress(); // 调用 cancelTouchLongPress
          touchPointers.delete(event.pointerId); // 执行语句
        } // 结束代码块
      }, // 结束代码块
      { passive: false }, // 执行语句
    ); // 执行语句

    wrap.addEventListener("pointermove", (event) => { // 执行语句
      if (event.pointerType !== "touch" || !connected) return; // 条件判断
      const point = touchPointers.get(event.pointerId); // 声明常量 point
      if (!point) return; // 条件判断
      point.x = event.clientX; // 赋值 point.x
      point.y = event.clientY; // 赋值 point.y
      if ( // 条件判断
        Math.abs(event.clientX - point.startX) > 8 || // 执行语句
        Math.abs(event.clientY - point.startY) > 8 // 执行语句
      ) { // 执行语句
        point.moved = true; // 赋值 point.moved
      } // 结束代码块
      if (touchPointers.size === 1) { // 条件判断
        if (point.moved) { // 条件判断
          cancelTouchLongPress(); // 调用 cancelTouchLongPress
          queuePointerMove(event); // 调用 queuePointerMove
        } // 结束代码块
        return; // 返回结果
      } // 结束代码块
      if (twoFinger && touchPointers.size === 2) { // 条件判断
        cancelTouchLongPress(); // 调用 cancelTouchLongPress
        const ids = Array.from(touchPointers.keys()); // 声明常量 ids
        const a = touchPointers.get(ids[0]); // 声明常量 a
        const b = touchPointers.get(ids[1]); // 声明常量 b
        const dist = Math.hypot(a.x - b.x, a.y - b.y); // 声明常量 dist
        const midX = (a.x + b.x) / 2; // 声明常量 midX
        const midY = (a.y + b.y) / 2; // 声明常量 midY
        if (twoFinger.baseDist >= 8) { // 条件判断
          setViewZoom(twoFinger.baseZoom * (dist / twoFinger.baseDist)); // 调用 setViewZoom
        } // 结束代码块
        const panX = midX - twoFinger.baseMidX; // 声明常量 panX
        const panY = midY - twoFinger.baseMidY; // 声明常量 panY
        if (Math.abs(panX) >= 3 || Math.abs(panY) >= 3) { // 条件判断
          twoFingerUsed = true; // 赋值 twoFingerUsed
          sendControl({ // 调用 sendControl
            type: "wheel", // 执行语句
            horizontal: Math.round(panX * 1.1), // 执行语句
            vertical: Math.round(panY * 1.1), // 执行语句
          }); // 结束代码块
          twoFinger.baseMidX = midX; // 赋值 twoFinger.baseMidX
          twoFinger.baseMidY = midY; // 赋值 twoFinger.baseMidY
        } // 结束代码块
      } // 结束代码块
    }); // 结束代码块

    const finishTouch = (event, cancelled) => { // 声明常量 finishTouch
      const point = touchPointers.get(event.pointerId); // 声明常量 point
      touchPointers.delete(event.pointerId); // 执行语句
      if (touchPointers.size < 2) twoFinger = null; // 条件判断
      if ( // 条件判断
        point && // 执行语句
        connected && // 执行语句
        touchPointers.size === 0 && // 执行语句
        !twoFingerUsed // 执行语句
      ) { // 执行语句
        if (longPressFired) { // 条件判断
          sendButtonAt(event.clientX, event.clientY, "right", "up"); // 调用 sendButtonAt
        } else if ( // 否则若满足条件
          !point.moved && // 执行语句
          Date.now() - point.startAt < 500 && // 执行语句
          !cancelled // 执行语句
        ) { // 执行语句
          touchTap(event.clientX, event.clientY); // 调用 touchTap
        } // 结束代码块
      } // 结束代码块
      if (touchPointers.size === 0) twoFingerUsed = false; // 条件判断
      cancelTouchLongPress(); // 调用 cancelTouchLongPress
      scheduleTouchSessionClear(); // 调用 scheduleTouchSessionClear
    }; // 结束代码块

    wrap.addEventListener("pointerup", (event) => { // 执行语句
      if (event.pointerType === "touch") finishTouch(event, false); // 条件判断
    }); // 结束代码块
    wrap.addEventListener("pointercancel", (event) => { // 执行语句
      if (event.pointerType === "touch") finishTouch(event, true); // 条件判断
    }); // 结束代码块
  } // 结束代码块

  function installSoftKeyboard() { // 定义函数 installSoftKeyboard
    const area = $("kb-area"); // 声明常量 area
    const box = $("kb-box"); // 声明常量 box
    $("kb-button").addEventListener("click", () => { // 调用 $
      area.hidden = !area.hidden; // 赋值 area.hidden
      if (!area.hidden) box.focus(); // 条件判断
    }); // 结束代码块
    $("kb-send").addEventListener("click", () => { // 调用 $
      const text = box.value; // 声明常量 text
      box.value = ""; // 赋值 box.value
      if (!text || !connected) return; // 条件判断
      sendControl({ // 调用 sendControl
        type: "text", // 执行语句
        text: text.length > 4096 ? text.slice(0, 4096) : text, // 执行语句
      }); // 结束代码块
    }); // 结束代码块
    box.addEventListener("keydown", (event) => event.stopPropagation()); // 执行语句
    box.addEventListener("keyup", (event) => event.stopPropagation()); // 执行语句
  } // 结束代码块

  function applyDeviceUi() { // 定义函数 applyDeviceUi
    const coarse = isCoarsePointer(); // 声明常量 coarse
    const tv = isTvDevice(); // 声明常量 tv
    $("kb-button").hidden = !(coarse || tv); // 赋值 $("kb-button").hidden
    if (!coarse && !tv) return; // 条件判断
    const hint = $("touch-hint-text"); // 声明常量 hint
    hint.textContent = tv // 赋值 hint.textContent
      ? "遥控器模式：方向键移动指针、确定键点击；方向、数字与菜单键会直接发送到被控端。" // 执行语句
      : "触摸操作：轻点＝左键 · 长按＝右键 · 双指滑动＝滚轮 · 双指捏合＝缩放 · 双击＝还原 1:1"; // 执行语句
    $("touch-hints").hidden = false; // 赋值 $("touch-hints").hidden
  } // 结束代码块

  function registerServiceWorker() { // 定义函数 registerServiceWorker
    if (!("serviceWorker" in navigator)) return; // 条件判断
    const secure = // 声明常量 secure
      location.protocol === "https:" || // 执行语句
      location.hostname === "localhost" || // 执行语句
      location.hostname === "127.0.0.1"; // 执行语句
    if (!secure) return; // 条件判断
    navigator.serviceWorker.register("/sw.js", { scope: "/" }).catch(() => {}); // 执行语句
  } // 结束代码块

  function browserSupportError() { // 定义函数 browserSupportError
    const missing = []; // 声明常量 missing
    if (typeof WebAssembly !== "object") missing.push("WebAssembly"); // 条件判断
    if (typeof createImageBitmap !== "function") missing.push("createImageBitmap"); // 条件判断
    if ( // 条件判断
      !window.crypto || // 执行语句
      typeof window.crypto.getRandomValues !== "function" // 执行语句
    ) { // 执行语句
      missing.push("crypto.getRandomValues"); // 执行语句
    } // 结束代码块
    return missing.length // 返回结果
      ? `当前浏览器缺少 ${missing.join("、")}，请升级到较新的 Chrome、Edge 或 Firefox。` // 执行语句
      : ""; // 执行语句
  } // 结束代码块

  function disconnect() { // 定义函数 disconnect
    if (connected) { // 条件判断
      try { // 异常捕获块
        sendBye(); // 调用 sendBye
      } catch (_) {} // 捕获并处理异常
    } // 结束代码块
    closeSocket(); // 调用 closeSocket
    showConnect("已断开"); // 调用 showConnect
    setStatus("未连接", null); // 调用 setStatus
  } // 结束代码块

  function handleCodePaste(event) { // 定义函数 handleCodePaste
    const text = event.clipboardData?.getData("text") || ""; // 声明常量 text
    const pair = parseSharePair(text); // 声明常量 pair
    if (!pair) return; // 条件判断
    event.preventDefault(); // 执行语句
    $("code-input").value = formatSessionCode(pair.code); // 赋值 $("code-input").value
    $("password-input").value = pair.password; // 赋值 $("password-input").v...
    setHint( // 调用 setHint
      pair.password ? "已自动识别会话码与密码。" : "已自动识别会话码（无密码）。", // 执行语句
      false, // 执行语句
    ); // 执行语句
  } // 结束代码块

  function boot() { // 定义函数 boot
    $("code-input").addEventListener("paste", handleCodePaste); // 调用 $
    $("connect-form").addEventListener("submit", connect); // 调用 $
    $("disconnect-button").addEventListener("click", disconnect); // 调用 $
    $("zoom-in").addEventListener("click", () => setViewZoom(viewZoom * 1.2)); // 调用 $
    $("zoom-out").addEventListener("click", () => setViewZoom(viewZoom / 1.2)); // 调用 $
    $("zoom-reset").addEventListener("click", () => setViewZoom(1)); // 调用 $
    installInputHandlers(); // 调用 installInputHandlers
    installSoftKeyboard(); // 调用 installSoftKeyboard
    registerServiceWorker(); // 调用 registerServiceWorker
    applyDeviceUi(); // 调用 applyDeviceUi
    $("relay-input").value = ""; // 赋值 $("relay-input").value
    setStatus("未连接", null); // 调用 setStatus
    const unsupported = browserSupportError(); // 声明常量 unsupported
    if (unsupported) { // 条件判断
      $("connect-button").disabled = true; // 赋值 $("connect-button").d...
      setHint(unsupported, true); // 调用 setHint
    } else { // 否则分支
      loadCore().catch((error) => setHint(error.message, true)); // 调用 loadCore
    } // 结束代码块
    const launch = takeLaunchOptions(); // 声明常量 launch
    if (launch.code) { // 条件判断
      $("code-input").value = formatSessionCode(launch.code); // 赋值 $("code-input").value
      setHint("已载入会话码，请输入被控端密码。"); // 调用 setHint
    } // 结束代码块
    if (launch.autoconnect) { // 条件判断
      $("password-input").value = launch.password; // 赋值 $("password-input").v...
      setHint("管理员凭据已载入，正在建立加密连接…"); // 调用 setHint
      requestAnimationFrame(connect); // 调用 requestAnimationFrame
    } // 结束代码块

    window.AuroraCore = { // 赋值 window.AuroraCore
      selfTest: async () => { // 执行语句
        await loadCore(); // 执行语句
        return call0("aurora_self_test"); // 返回结果
      }, // 结束代码块
      frameCount: () => frameCount, // 执行语句
      lastFrame: () => lastFrame, // 执行语句
      relayWebSocketUrl, // 执行语句
    }; // 结束代码块
  } // 结束代码块

  function formatSessionCode(code) { // 定义函数 formatSessionCode
    const normalized = normalizeCode(code); // 声明常量 normalized
    return normalized.length === 9 // 返回结果
      ? `${normalized.slice(0, 3)}-${normalized.slice(3, 6)}-${normalized.slice(6)}` // 执行语句
      : normalized; // 执行语句
  } // 结束代码块

  if (document.readyState === "loading") { // 条件判断
    document.addEventListener("DOMContentLoaded", boot); // 执行语句
  } else { // 否则分支
    boot(); // 调用 boot
  } // 结束代码块
})(); // 执行语句
