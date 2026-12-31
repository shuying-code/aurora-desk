(() => { // 执行语句
  "use strict"; // 启用严格模式

  const $ = (id) => document.getElementById(id); // 声明常量 $
  const state = { // 声明常量 state
    token: "", // 执行语句
    snapshot: null, // 执行语句
    page: "connect", // 执行语句
    settingsBuilt: false, // 执行语句
    settingsDirty: false, // 执行语句
    lastNoticeId: 0, // 执行语句
    frameSession: null, // 执行语句
    lastFrameSeq: 0, // 执行语句
    frameRequest: null, // 执行语句
    frameTimer: 0, // 执行语句
    pollTimer: 0, // 执行语句
    quitting: false, // 执行语句
    quitChecking: false, // 执行语句
    pointerRaf: 0, // 执行语句
    inputQueue: [], // 执行语句
    inputSending: false, // 执行语句
    keyCapture: false, // 执行语句
  }; // 结束代码块

  function normalizeSessionCode(value) { // 定义函数 normalizeSessionCode
    const alnum = String(value || "").replace(/[^0-9A-Za-z]/g, "").toUpperCase(); // 声明常量 alnum
    if (alnum.length !== 9) return null; // 条件判断
    return `${alnum.slice(0, 3)}-${alnum.slice(3, 6)}-${alnum.slice(6, 9)}`; // 返回结果
  } // 结束代码块

  function pairText(code, password) { // 定义函数 pairText
    return `会话码：${code}\n密码：${password}`; // 返回结果
  } // 结束代码块

  // 从「会话码 + 密码」合并文本中拆出两个字段，兼容标签格式、短密码、符号密码和空密码。
  function parsePairInput(text) { // 定义函数 parsePairInput
    const source = String(text || "").trim(); // 声明常量 source
    if (!source) return null; // 条件判断
    const lines = source.split(/\r?\n/); // 声明常量 lines
    let code = null; // 声明变量 code
    let password = null; // 声明变量 password
    for (const line of lines) { // 遍历循环
      const lower = line.toLowerCase(); // 声明常量 lower
      if (!code) { // 条件判断
        const m = line.match(/(?:会话码|session\s*code|code)\s*[:：=＝]?\s*([0-9A-Za-z-]{5,24})/i); // 声明常量 m
        if (m) code = normalizeSessionCode(m[1]); // 条件判断
      } // 结束代码块
      if (password === null) { // 条件判断
        for (const label of ["密码", "password", "pass"]) { // 遍历循环
          const idx = lower.indexOf(label); // 声明常量 idx
          if (idx === -1) continue; // 条件判断
          const rest = line.slice(idx + label.length).replace(/^[\s:：=＝]+/, ""); // 声明常量 rest
          password = rest.trim(); // 赋值 password
          break; // 跳出循环或分支
        } // 结束代码块
      } // 结束代码块
    } // 结束代码块
    if (!code) { // 条件判断
      const tokens = source.split(/[\s,，;；|/:：]+/).filter(Boolean); // 声明常量 tokens
      for (let i = 0; i < tokens.length; i += 1) { // 遍历循环
        const candidate = normalizeSessionCode(tokens[i]); // 声明常量 candidate
        if (candidate) { // 条件判断
          code = candidate; // 赋值 code
          if (password === null && i + 1 < tokens.length) { // 条件判断
            password = tokens.slice(i + 1).join(" "); // 赋值 password
          } // 结束代码块
          break; // 跳出循环或分支
        } // 结束代码块
      } // 结束代码块
    } // 结束代码块
    if (!code || password === null) return null; // 条件判断
    if (normalizeSessionCode(password) === code && password.length <= 16) return null; // 条件判断
    return { code, password }; // 返回结果
  } // 结束代码块

  function isConnectingStatus(status) { // 定义函数 isConnectingStatus
    return /正在连接|正在等待|正在建立|重连/.test(String(status || "")); // 返回结果
  } // 结束代码块

  // 中继服务器只保存主机（IP 或域名）；ws://、默认端口与 /ws 路径由客户端补全。
  function relayHost(value) { // 定义函数 relayHost
    const text = String(value ?? "").trim(); // 声明常量 text
    if (!text) return ""; // 条件判断
    if (/^wss:\/\//i.test(text) || /^https:\/\//i.test(text)) return text; // 条件判断
    let rest = text.replace(/^(ws|http):\/\//i, ""); // 声明变量 rest
    const slash = rest.indexOf("/"); // 声明常量 slash
    if (slash >= 0) rest = rest.slice(0, slash); // 条件判断
    if (rest.startsWith("[")) { // 条件判断
      const end = rest.indexOf("]"); // 声明常量 end
      return end > 0 ? rest.slice(1, end) : rest; // 返回结果
    } // 结束代码块
    // 裸 IPv6 字面量包含多个冒号，原样保留。
    if ((rest.match(/:/g) || []).length > 1) return rest; // 条件判断
    return rest.replace(/:\d+$/, ""); // 返回结果
  } // 结束代码块

  const SETTINGS_SECTIONS = [ // 声明常量 SETTINGS_SECTIONS
    { // 开始代码块
      title: "网络与中继", // 执行语句
      glyph: "◈", // 执行语句
      fields: [ // 执行语句
        { key: "relay_url", label: "中继服务器 IP", hint: "只填 IP，端口默认 8765（与服务端同步）", type: "text", placeholder: "192.168.1.10" }, // 执行语句
        { key: "p2p_server", label: "P2P 服务", hint: "留空则仅使用中继", type: "text", placeholder: "1.2.3.4:8766" }, // 执行语句
        { key: "display_name", label: "设备名称", hint: "显示给对方的名称", type: "text", placeholder: "DESKTOP-AURORA" }, // 执行语句
      ], // 结束代码块
    }, // 结束代码块
    { // 开始代码块
      title: "显示与性能", // 执行语句
      glyph: "▣", // 执行语句
      fields: [ // 执行语句
        { key: "quality_note", label: "清晰度", hint: "固定为原画 · 原始分辨率", type: "note" }, // 执行语句
        { key: "target_fps", label: "目标帧率", hint: "远端画面刷新上限", type: "range", min: 30, max: 120, step: 1, suffix: " fps" }, // 执行语句
      ], // 结束代码块
    }, // 结束代码块
    { // 开始代码块
      title: "后台与浏览器", // 执行语句
      glyph: "◎", // 执行语句
      fields: [ // 执行语句
        { key: "run_in_background", label: "后台运行", hint: "关闭窗口时隐藏到后台；关闭此项则先询问是否彻底退出", type: "toggle" }, // 执行语句
        { key: "launch_at_login", label: "开机自启", hint: "登录 Windows 后以后台模式启动（静默进入托盘）", type: "toggle" }, // 执行语句
        { key: "web_ui_enabled", label: "浏览器 UI", hint: "仅监听 127.0.0.1", type: "toggle" }, // 执行语句
        { key: "web_ui_port", label: "浏览器端口", hint: "1024–65535，修改后需重新打开", type: "number", min: 1024, max: 65535 }, // 执行语句
        { key: "global_hotkey", label: "召唤快捷键", hint: "全局显示 / 隐藏客户端窗口", type: "text", placeholder: "Ctrl+Alt+Shift+A" }, // 执行语句
      ], // 结束代码块
    }, // 结束代码块
    { // 开始代码块
      title: "界面与系统", // 执行语句
      glyph: "✦", // 执行语句
      fields: [ // 执行语句
        { key: "ui_skin", label: "界面风格", hint: "星雾玻璃 / 霜镜科技", type: "select", options: [["star_mist", "星雾玻璃"], ["frost_glass", "霜镜科技"]] }, // 执行语句
        { key: "ui_material", label: "窗口材质", hint: "星雾 / 云母 / 纯色", type: "select", options: [["star_mist", "星雾"], ["mica", "云母"], ["solid", "纯色"]] }, // 执行语句
        { key: "auto_reconnect", label: "断线重连", hint: "连接中断后自动重试", type: "toggle" }, // 执行语句
        { key: "start_host_on_launch", label: "启动时开启被控", hint: "应用启动后自动共享", type: "toggle" }, // 执行语句
      ], // 结束代码块
    }, // 结束代码块
  ]; // 执行语句

  function initToken() { // 定义函数 initToken
    const params = new URLSearchParams(window.location.search); // 声明常量 params
    const meta = document.querySelector('meta[name="aurora-token"]'); // 声明常量 meta
    const metaToken = meta && meta.content !== "__AURORA_TOKEN__" ? meta.content : ""; // 声明常量 metaToken
    const token = params.get("token") || metaToken || sessionStorage.getItem("aurora.web.token") || ""; // 声明常量 token
    if (token && token !== "__AURORA_TOKEN__") { // 条件判断
      state.token = token; // 赋值 state.token
      sessionStorage.setItem("aurora.web.token", token); // 执行语句
    } // 结束代码块
    if (params.has("token")) { // 条件判断
      params.delete("token"); // 执行语句
      const query = params.toString(); // 声明常量 query
      history.replaceState(null, "", `${window.location.pathname}${query ? `?${query}` : ""}${window.location.hash}`); // 执行语句
    } // 结束代码块
  } // 结束代码块

  async function api(path, options = {}) { // 定义函数 api
    const headers = new Headers(options.headers || {}); // 声明常量 headers
    if (state.token) headers.set("X-Aurora-Token", state.token); // 条件判断
    const response = await fetch(path, { ...options, headers, cache: "no-store" }); // 声明常量 response
    if (response.status === 403) { // 条件判断
      throw new Error("访问令牌无效，请从 Aurora Desk 客户端重新打开浏览器 UI"); // 抛出异常
    } // 结束代码块
    return response; // 返回结果
  } // 结束代码块

  async function sendCommand(command, successMessage) { // 定义函数 sendCommand
    const controller = new AbortController(); // 声明常量 controller
    const timeoutId = window.setTimeout(() => controller.abort(), 2500); // 声明常量 timeoutId
    try { // 异常捕获块
      const response = await api("/api/command", { // 声明常量 response
        method: "POST", // 执行语句
        headers: { "Content-Type": "application/json" }, // 执行语句
        body: JSON.stringify(command), // 执行语句
        signal: controller.signal, // 执行语句
      }); // 结束代码块
      if (!response.ok) { // 条件判断
        const detail = await response.text(); // 声明常量 detail
        throw new Error(detail || `请求失败（HTTP ${response.status}）`); // 抛出异常
      } // 结束代码块
      if (successMessage) toast(successMessage, "success"); // 条件判断
    } finally { // 最终清理逻辑
      window.clearTimeout(timeoutId); // 执行语句
    } // 结束代码块
  } // 结束代码块

  function quietCommand(command) { // 定义函数 quietCommand
    sendCommand(command).catch(() => {}); // 调用 sendCommand
  } // 结束代码块

  function queueInput(command) { // 定义函数 queueInput
    if (!isLive() || state.quitting) return; // 条件判断
    const queue = state.inputQueue; // 声明常量 queue
    if (command.type === "pointer_move" && queue.at(-1)?.type === "pointer_move") { // 条件判断
      queue[queue.length - 1] = command; // 赋值 queue[queue.length - 1]
    } else { // 否则分支
      queue.push(command); // 执行语句
    } // 结束代码块
    if (!state.inputSending) flushInput(); // 条件判断
  } // 结束代码块

  async function flushInput() { // 定义函数 flushInput
    if (state.inputSending) return; // 条件判断
    state.inputSending = true; // 赋值 state.inputSending
    try { // 异常捕获块
      while (state.inputQueue.length && !state.quitting) { // 条件循环
        try { // 异常捕获块
          await sendCommand(state.inputQueue.shift()); // 执行语句
        } catch (_) {} // 捕获并处理异常
      } // 结束代码块
    } finally { // 最终清理逻辑
      state.inputSending = false; // 赋值 state.inputSending
    } // 结束代码块
  } // 结束代码块

  async function waitForProcessExit() { // 定义函数 waitForProcessExit
    let failures = 0; // 声明变量 failures
    const deadline = performance.now() + 6000; // 声明常量 deadline
    while (performance.now() < deadline) { // 条件循环
      await new Promise((resolve) => window.setTimeout(resolve, 300)); // 执行语句
      try { // 异常捕获块
        const response = await api("/api/snapshot"); // 声明常量 response
        if (!response.ok) return false; // 条件判断
        failures = 0; // 赋值 failures
      } catch (error) { // 捕获并处理异常
        const text = String(error?.message || error); // 声明常量 text
        if (!(error instanceof TypeError) && !/Failed to fetch|NetworkError|load failed/i.test(text)) { // 条件判断
          return false; // 返回结果
        } // 结束代码块
        failures += 1; // 执行语句
        if (failures >= 2) return true; // 条件判断
      } // 结束代码块
    } // 结束代码块
    return false; // 返回结果
  } // 结束代码块

  function finishShutdown() { // 定义函数 finishShutdown
    state.quitting = true; // 赋值 state.quitting
    window.clearTimeout(state.pollTimer); // 执行语句
    window.clearTimeout(state.frameTimer); // 执行语句
    state.frameRequest?.abort(); // 执行语句
    cancelAnimationFrame(state.pointerRaf); // 调用 cancelAnimationFrame
    $("shutdown-overlay").hidden = false; // 赋值 $("shutdown-overlay")...
  } // 结束代码块

  function toast(text, kind = "info") { // 定义函数 toast
    const node = document.createElement("div"); // 声明常量 node
    node.className = `toast ${kind}`; // 赋值 node.className
    node.textContent = text; // 赋值 node.textContent
    $("toasts").appendChild(node); // 调用 $
    window.setTimeout(() => node.remove(), 4200); // 执行语句
  } // 结束代码块

  function setPage(page) { // 定义函数 setPage
    state.page = page; // 赋值 state.page
    document.querySelectorAll(".page").forEach((node) => { // 执行语句
      node.classList.toggle("active", node.id === `page-${page}`); // 执行语句
    }); // 结束代码块
    document.querySelectorAll(".tab").forEach((node) => { // 执行语句
      node.classList.toggle("active", node.dataset.page === page); // 执行语句
    }); // 结束代码块
  } // 结束代码块

  function bindNavigation() { // 定义函数 bindNavigation
    document.querySelectorAll(".tab").forEach((tab) => { // 执行语句
      tab.addEventListener("click", () => setPage(tab.dataset.page)); // 执行语句
    }); // 结束代码块
  } // 结束代码块

  function setConnection(mode, text) { // 定义函数 setConnection
    const pill = $("connection-pill"); // 声明常量 pill
    pill.className = `status-pill ${mode}`; // 赋值 pill.className
    $("connection-text").textContent = text; // 赋值 $("connection-text")....
  } // 结束代码块

  function applySnapshot(snapshot) { // 定义函数 applySnapshot
    const wasLive = isLive(); // 声明常量 wasLive
    state.snapshot = snapshot; // 赋值 state.snapshot
    const controller = snapshot.controller || {}; // 声明常量 controller
    const share = snapshot.share || {}; // 声明常量 share
    const ui = snapshot.ui || {}; // 声明常量 ui

    const frameSession = controller.live ? controller.session_id : null; // 声明常量 frameSession
    if (frameSession !== state.frameSession) { // 条件判断
      window.clearTimeout(state.frameTimer); // 执行语句
      state.frameRequest?.abort(); // 执行语句
      state.frameRequest = null; // 赋值 state.frameRequest
      cancelAnimationFrame(state.pointerRaf); // 调用 cancelAnimationFrame
      state.pointerRaf = 0; // 赋值 state.pointerRaf
      state.inputQueue.length = 0; // 赋值 state.inputQueue.length
      state.frameSession = frameSession; // 赋值 state.frameSession
      state.lastFrameSeq = 0; // 赋值 state.lastFrameSeq
      const canvas = $("screen"); // 声明常量 canvas
      canvas.classList.remove("remote-cursor-hidden"); // 执行语句
      canvas.getContext("2d", { alpha: false }).clearRect(0, 0, canvas.width, canvas.height); // 执行语句
      $("canvas-empty").hidden = false; // 赋值 $("canvas-empty").hidden
      if (frameSession != null) frameLoop(); // 条件判断
    } // 结束代码块
    if (controller.live && !wasLive) { // 条件判断
      setPage("connect"); // 调用 setPage
    } // 结束代码块

    renderConnection(controller); // 调用 renderConnection
    renderViewer(controller); // 调用 renderViewer
    renderShare(share); // 调用 renderShare
    renderRuntime(ui, snapshot); // 调用 renderRuntime
    renderSettings(snapshot.settings || {}); // 调用 renderSettings
    renderNotices(snapshot.notices || []); // 调用 renderNotices
  } // 结束代码块

  function renderConnection(controller) { // 定义函数 renderConnection
    const status = controller.status || "尚未连接"; // 声明常量 status
    const busy = !controller.live && isConnectingStatus(status); // 声明常量 busy
    if (controller.live) { // 条件判断
      setConnection("online", `中继已连接 · ${controller.host || "远端设备"}`); // 调用 setConnection
    } else if (/失败|错误|断开/.test(status)) { // 否则若满足条件
      setConnection("offline", status); // 调用 setConnection
    } else if (/连接|等待|认证|重连/.test(status)) { // 否则若满足条件
      setConnection("working", status); // 调用 setConnection
    } else { // 否则分支
      // Show relay status when not in a session（中文说明：会话）
      const relayStatus = controller.relay_status || "未连接"; // 声明常量 relayStatus
      if (/已连接/.test(relayStatus)) { // 条件判断
        setConnection("online", relayStatus); // 调用 setConnection
      } else if (/检测|重连|连接/.test(relayStatus)) { // 否则若满足条件
        setConnection("working", relayStatus); // 调用 setConnection
      } else if (/无法|失败|错误/.test(relayStatus)) { // 否则若满足条件
        setConnection("offline", relayStatus); // 调用 setConnection
      } else { // 否则分支
        setConnection("idle", relayStatus); // 调用 setConnection
      } // 结束代码块
    } // 结束代码块
    $("connect-button").disabled = busy; // 赋值 $("connect-button").d...
    $("connect-cancel").hidden = !busy; // 赋值 $("connect-cancel").h...

    $("controller-status").textContent = status; // 赋值 $("controller-status"...
    let detail = "支持鼠标、滚轮、键盘与多显示器切换"; // 声明变量 detail
    if (controller.live) { // 条件判断
      detail = `${controller.host || "远端设备"} · ${controller.os || ""} · ${(controller.monitors || []).length} 个显示器`; // 赋值 detail
    } else if (controller.error) { // 否则若满足条件
      detail = controller.error; // 赋值 detail
    } // 结束代码块
    $("controller-detail").textContent = detail; // 赋值 $("controller-detail"...

    const dot = $("controller-dot"); // 声明常量 dot
    dot.className = "state-dot"; // 赋值 dot.className
    if (controller.live) dot.classList.add("live"); // 条件判断
    else if (/连接|等待|认证|重连/.test(status)) dot.classList.add("working"); // 否则若满足条件
    else if (/失败|错误|断开/.test(status)) dot.classList.add("error"); // 否则若满足条件

    const chip = $("transport-chip"); // 声明常量 chip
    if (controller.live) { // 条件判断
      chip.textContent = controller.p2p_active ? "P2P 直连" : "中继加密"; // 赋值 chip.textContent
      chip.classList.toggle("active", true); // 执行语句
    } else { // 否则分支
      chip.textContent = "待命"; // 赋值 chip.textContent
      chip.classList.remove("active"); // 执行语句
    } // 结束代码块

    const hint = $("connect-hint"); // 声明常量 hint
    hint.textContent = controller.error || "同一台被控端同时只允许一个主控端。"; // 赋值 hint.textContent
    hint.classList.toggle("error", Boolean(controller.error)); // 执行语句
  } // 结束代码块

  function renderViewer(controller) { // 定义函数 renderViewer
    const viewer = $("viewer"); // 声明常量 viewer
    viewer.hidden = !controller.live; // 赋值 viewer.hidden
    if (!controller.live) { // 条件判断
      $("canvas-empty").hidden = false; // 赋值 $("canvas-empty").hidden
      return; // 返回结果
    } // 结束代码块
    $("remote-host").textContent = controller.host || "远程桌面"; // 赋值 $("remote-host").text...
    $("remote-meta").textContent = `${controller.os || ""} · ${controller.status || ""}`; // 赋值 $("remote-meta").text...
    $("hud-transport").textContent = controller.p2p_active ? "P2P 直连" : "加密中继"; // 赋值 $("hud-transport").te...
    const routeParts = []; // 声明常量 routeParts
    if (controller.relay_family) { // 条件判断
      let route = controller.relay_family; // 声明变量 route
      if (controller.relay_rtt_ms != null) route += ` ${controller.relay_rtt_ms}ms`; // 条件判断
      if (controller.relay_alt_family && controller.relay_alt_rtt_ms != null) { // 条件判断
        route += ` · 备用 ${controller.relay_alt_family} ${controller.relay_alt_rtt_ms}ms`; // 执行语句
      } // 结束代码块
      routeParts.push(route); // 执行语句
    } // 结束代码块
    $("hud-stats").textContent = `${controller.latency_ms ?? "--"} ms · ${((controller.bandwidth_kbps || 0) / 1000).toFixed(1)} Mbps${routeParts.length ? " · " + routeParts.join(" · ") : ""}`; // 赋值 $("hud-stats").textCo...
    $("frame-meta").textContent = controller.frame_width // 赋值 $("frame-meta").textC...
      ? `${controller.frame_width} × ${controller.frame_height} · ${(controller.fps || 0).toFixed(1)} fps` // 执行语句
      : "等待首帧…"; // 执行语句
    $("frame-bytes").textContent = `视频 ${Math.round((controller.jpeg_bytes || 0) / 1024)} KiB`; // 赋值 $("frame-bytes").text...

    const monitors = controller.monitors || []; // 声明常量 monitors
    const wrap = $("monitor-wrap"); // 声明常量 wrap
    const select = $("monitor-select"); // 声明常量 select
    wrap.hidden = monitors.length <= 1; // 赋值 wrap.hidden
    select.innerHTML = ""; // 赋值 select.innerHTML
    monitors.forEach((monitor) => { // 执行语句
      const option = document.createElement("option"); // 声明常量 option
      option.value = String(monitor.id); // 赋值 option.value
      option.textContent = `显示器 ${monitor.id} · ${monitor.width}×${monitor.height}`; // 赋值 option.textContent
      select.appendChild(option); // 执行语句
    }); // 结束代码块
    if (monitors.length) { // 条件判断
      select.value = String(controller.selected_monitor || monitors[0].id); // 赋值 select.value
    } // 结束代码块
  } // 结束代码块

  function renderShare(share) { // 定义函数 renderShare
    const code = share.code || "--- --- ---"; // 声明常量 code
    const groups = code.split("-"); // 声明常量 groups
    const codeRoot = $("share-code"); // 声明常量 codeRoot
    codeRoot.innerHTML = ""; // 赋值 codeRoot.innerHTML
    groups.forEach((group) => { // 执行语句
      const node = document.createElement("span"); // 声明常量 node
      node.textContent = group || "---"; // 赋值 node.textContent
      codeRoot.appendChild(node); // 执行语句
    }); // 结束代码块
    $("share-password").textContent = share.password || "••••••••••••"; // 赋值 $("share-password").t...
    $("share-message").textContent = share.message || ""; // 赋值 $("share-message").te...

    const labels = { // 声明常量 labels
      starting: "正在启动", // 执行语句
      waiting_peer: "等待主控端", // 执行语句
      connected: "正在被控", // 执行语句
      error: "共享错误", // 执行语句
      stopped: "尚未启动", // 执行语句
    }; // 结束代码块
    const label = labels[share.status] || (share.running ? "正在共享" : "尚未启动"); // 声明常量 label
    $("share-pill-text").textContent = label; // 赋值 $("share-pill-text")....
    const pill = $("share-pill"); // 声明常量 pill
    pill.className = "status-pill"; // 赋值 pill.className
    if (share.status === "connected") pill.classList.add("online"); // 条件判断
    else if (share.status === "error") pill.classList.add("offline"); // 否则若满足条件
    else if (share.status === "starting" || share.status === "waiting_peer") pill.classList.add("working"); // 否则若满足条件
    else pill.classList.add("idle"); // 否则分支

    $("share-status-text").textContent = label; // 赋值 $("share-status-text"...
    // 被控端始终运行，不显示启动/停止按钮状态切换
    const startBtn = $("share-start"); // 声明常量 startBtn
    if (startBtn) { // 条件判断
      startBtn.hidden = false; // 赋值 startBtn.hidden
      startBtn.disabled = true; // 赋值 startBtn.disabled
      startBtn.textContent = share.status === "connected" ? "正在被控中" : "被控端运行中"; // 赋值 startBtn.textContent
    } // 结束代码块
  } // 结束代码块

  function renderRuntime(ui, snapshot) { // 定义函数 renderRuntime
    const backgroundPill = $("background-pill"); // 声明常量 backgroundPill
    backgroundPill.className = "status-pill"; // 赋值 backgroundPill.className
    if (ui.run_in_background) { // 条件判断
      backgroundPill.classList.add("online"); // 执行语句
      $("background-text").textContent = "关闭窗口后隐藏到后台"; // 赋值 $("background-text")....
    } else { // 否则分支
      backgroundPill.classList.add("subtle"); // 执行语句
      $("background-text").textContent = "关闭窗口需确认"; // 赋值 $("background-text")....
    } // 结束代码块

    $("fact-background").textContent = ui.run_in_background ? "开启" : "关闭（关闭窗口需确认）"; // 赋值 $("fact-background")....
    $("fact-web").textContent = ui.web_ui_error ? "监听失败" : ui.web_ui_url ? "监听中" : "已关闭"; // 赋值 $("fact-web").textCon...
    $("fact-hotkey").textContent = ui.global_hotkey || "未设置"; // 赋值 $("fact-hotkey").text...
    $("hotkey-note").textContent = `${ui.global_hotkey || "快捷键"} 召唤 / 隐藏客户端`; // 赋值 $("hotkey-note").text...
    $("hotkey-warning").hidden = !ui.hotkey_error; // 赋值 $("hotkey-warning").h...
    $("hotkey-warning").textContent = ui.hotkey_error || ""; // 赋值 $("hotkey-warning").t...
    $("footer-meta").textContent = `v${snapshot.version || "--"} · 协议 v${snapshot.protocol || "--"} · ${ui.global_hotkey || ""}`; // 赋值 $("footer-meta").text...

    $("hide-client").disabled = !ui.window_visible; // 赋值 $("hide-client").disa...
    $("show-client").title = ui.window_visible ? "把桌面客户端窗口带到前台" : "客户端窗口当前隐藏"; // 赋值 $("show-client").title
    $("hud-input").textContent = ui.window_visible ? "点击画面后可直接操作远端" : "客户端窗口已隐藏，本页面仍可控制"; // 赋值 $("hud-input").textCo...
  } // 结束代码块

  function renderNotices(notices) { // 定义函数 renderNotices
    notices.forEach((notice) => { // 执行语句
      if (notice.id <= state.lastNoticeId) return; // 条件判断
      state.lastNoticeId = notice.id; // 赋值 state.lastNoticeId
      const kind = notice.level === "danger" ? "error" : notice.level === "success" ? "success" : notice.level === "warning" ? "warning" : "info"; // 声明常量 kind
      toast(notice.text, kind); // 调用 toast
    }); // 结束代码块
  } // 结束代码块

  function buildSettings() { // 定义函数 buildSettings
    const root = $("settings-sections"); // 声明常量 root
    root.innerHTML = ""; // 赋值 root.innerHTML
    SETTINGS_SECTIONS.forEach((section) => { // 执行语句
      const card = document.createElement("section"); // 声明常量 card
      card.className = "settings-section glass"; // 赋值 card.className

      const head = document.createElement("div"); // 声明常量 head
      head.className = "settings-section-head"; // 赋值 head.className
      const glyph = document.createElement("span"); // 声明常量 glyph
      glyph.className = "section-glyph"; // 赋值 glyph.className
      glyph.textContent = section.glyph; // 赋值 glyph.textContent
      const title = document.createElement("strong"); // 声明常量 title
      title.textContent = section.title; // 赋值 title.textContent
      head.append(glyph, title); // 执行语句
      card.appendChild(head); // 执行语句

      const divider = document.createElement("div"); // 声明常量 divider
      divider.className = "settings-divider"; // 赋值 divider.className
      card.appendChild(divider); // 执行语句

      section.fields.forEach((field) => card.appendChild(buildSettingsField(field))); // 执行语句
      root.appendChild(card); // 执行语句
    }); // 结束代码块
    state.settingsBuilt = true; // 赋值 state.settingsBuilt
  } // 结束代码块

  function buildSettingsField(field) { // 定义函数 buildSettingsField
    const row = document.createElement("label"); // 声明常量 row
    row.className = "settings-field"; // 赋值 row.className

    const label = document.createElement("div"); // 声明常量 label
    label.className = "settings-label"; // 赋值 label.className
    const name = document.createElement("span"); // 声明常量 name
    name.textContent = field.label; // 赋值 name.textContent
    const hint = document.createElement("small"); // 声明常量 hint
    hint.textContent = field.hint || ""; // 赋值 hint.textContent
    label.append(name, hint); // 执行语句
    row.appendChild(label); // 执行语句

    const control = document.createElement("div"); // 声明常量 control
    control.className = "settings-control"; // 赋值 control.className

    if (field.type === "toggle") { // 条件判断
      const switchLabel = document.createElement("label"); // 声明常量 switchLabel
      switchLabel.className = "switch"; // 赋值 switchLabel.className
      const input = document.createElement("input"); // 声明常量 input
      input.type = "checkbox"; // 赋值 input.type
      input.dataset.field = field.key; // 赋值 input.dataset.field
      const track = document.createElement("span"); // 声明常量 track
      switchLabel.append(input, track); // 执行语句
      control.appendChild(switchLabel); // 执行语句
    } else if (field.type === "range") { // 否则若满足条件
      const wrap = document.createElement("div"); // 声明常量 wrap
      wrap.className = "range-wrap"; // 赋值 wrap.className
      const input = document.createElement("input"); // 声明常量 input
      input.type = "range"; // 赋值 input.type
      input.dataset.field = field.key; // 赋值 input.dataset.field
      input.min = String(field.min); // 赋值 input.min
      input.max = String(field.max); // 赋值 input.max
      input.step = String(field.step || 1); // 赋值 input.step
      const value = document.createElement("span"); // 声明常量 value
      value.className = "range-value"; // 赋值 value.className
      input.addEventListener("input", () => { value.textContent = `${input.value}${field.suffix || ""}`; }); // 赋值 input.addEventListene...
      wrap.append(input, value); // 执行语句
      control.appendChild(wrap); // 执行语句
    } else if (field.type === "select") { // 否则若满足条件
      const select = document.createElement("select"); // 声明常量 select
      select.dataset.field = field.key; // 赋值 select.dataset.field
      field.options.forEach(([value, labelText]) => { // 执行语句
        const option = document.createElement("option"); // 声明常量 option
        option.value = value; // 赋值 option.value
        option.textContent = labelText; // 赋值 option.textContent
        select.appendChild(option); // 执行语句
      }); // 结束代码块
      control.appendChild(select); // 执行语句
    } else if (field.type === "note") { // 否则若满足条件
      const note = document.createElement("span"); // 声明常量 note
      note.className = "settings-note"; // 赋值 note.className
      note.textContent = "原画 · 原始分辨率"; // 赋值 note.textContent
      control.appendChild(note); // 执行语句
    } else { // 否则分支
      const input = document.createElement("input"); // 声明常量 input
      input.type = field.type === "number" ? "number" : "text"; // 赋值 input.type
      input.dataset.field = field.key; // 赋值 input.dataset.field
      if (field.min !== undefined) input.min = String(field.min); // 条件判断
      if (field.max !== undefined) input.max = String(field.max); // 条件判断
      if (field.placeholder) input.placeholder = field.placeholder; // 条件判断
      input.spellcheck = false; // 赋值 input.spellcheck
      control.appendChild(input); // 执行语句
    } // 结束代码块

    row.appendChild(control); // 执行语句
    return row; // 返回结果
  } // 结束代码块

  function renderSettings(settings) { // 定义函数 renderSettings
    if (!state.settingsBuilt) buildSettings(); // 条件判断
    if (!state.settingsDirty) populateSettings(settings); // 条件判断
  } // 结束代码块

  function populateSettings(settings) { // 定义函数 populateSettings
    document.querySelectorAll("[data-field]").forEach((input) => { // 执行语句
      const key = input.dataset.field; // 声明常量 key
      const value = settings[key]; // 声明常量 value
      if (input.type === "checkbox") input.checked = Boolean(value); // 条件判断
      else input.value = key === "relay_url" ? relayHost(value) : (value ?? ""); // 否则分支
      if (input.type === "range") { // 条件判断
        const suffix = findField(input.dataset.field)?.suffix || ""; // 声明常量 suffix
        const output = input.parentElement?.querySelector(".range-value"); // 声明常量 output
        if (output) output.textContent = `${input.value}${suffix}`; // 条件判断
      } // 结束代码块
    }); // 结束代码块
    setSaveState(false); // 调用 setSaveState
  } // 结束代码块

  function findField(key) { // 定义函数 findField
    for (const section of SETTINGS_SECTIONS) { // 遍历循环
      const found = section.fields.find((field) => field.key === key); // 声明常量 found
      if (found) return found; // 条件判断
    } // 结束代码块
    return null; // 返回结果
  } // 结束代码块

  function collectSettings() { // 定义函数 collectSettings
    const settings = { ...(state.snapshot?.settings || {}) }; // 声明常量 settings
    document.querySelectorAll("[data-field]").forEach((input) => { // 执行语句
      const key = input.dataset.field; // 声明常量 key
      if (input.type === "checkbox") settings[key] = input.checked; // 条件判断
      else if (input.type === "range" || input.type === "number") settings[key] = Number(input.value || 0); // 否则若满足条件
      else settings[key] = input.value.trim(); // 否则分支
    }); // 结束代码块
    return settings; // 返回结果
  } // 结束代码块

  function setSaveState(dirty) { // 定义函数 setSaveState
    state.settingsDirty = dirty; // 赋值 state.settingsDirty
    const node = $("save-state"); // 声明常量 node
    node.textContent = dirty ? "有未保存的更改" : "所有更改已保存"; // 赋值 node.textContent
    node.classList.toggle("dirty", dirty); // 执行语句
  } // 结束代码块

  function bindSettings() { // 定义函数 bindSettings
    document.addEventListener("input", (event) => { // 执行语句
      if (event.target.closest("#settings-form")) setSaveState(true); // 条件判断
    }); // 结束代码块
    document.addEventListener("change", (event) => { // 执行语句
      if (event.target.closest("#settings-form")) setSaveState(true); // 条件判断
    }); // 结束代码块
    $("settings-form").addEventListener("submit", async (event) => { // 调用 $
      event.preventDefault(); // 执行语句
      try { // 异常捕获块
        await sendCommand({ type: "save_settings", settings: collectSettings() }, "设置已保存，后台配置立即生效"); // 执行语句
        setSaveState(false); // 调用 setSaveState
      } catch (error) { // 捕获并处理异常
        toast(error.message, "error"); // 调用 toast
      } // 结束代码块
    }); // 结束代码块
    $("settings-reload").addEventListener("click", () => { // 调用 $
      populateSettings(state.snapshot?.settings || {}); // 调用 populateSettings
      toast("已重新读取客户端设置", "info"); // 调用 toast
    }); // 结束代码块
  } // 结束代码块

  function bindActions() { // 定义函数 bindActions
    $("show-client").addEventListener("click", async () => { // 调用 $
      try { // 异常捕获块
        await sendCommand({ type: "show_window" }, "已召唤客户端窗口"); // 执行语句
      } catch (error) { // 捕获并处理异常
        toast(error.message, "error"); // 调用 toast
      } // 结束代码块
    }); // 结束代码块
    $("hide-client").addEventListener("click", async () => { // 调用 $
      try { // 异常捕获块
        await sendCommand({ type: "hide_window" }, "客户端窗口已隐藏，进程仍在后台运行"); // 执行语句
      } catch (error) { // 捕获并处理异常
        toast(error.message, "error"); // 调用 toast
      } // 结束代码块
    }); // 结束代码块
    $("quit-client").addEventListener("click", () => $("quit-dialog").showModal()); // 调用 $
    $("quit-cancel").addEventListener("click", () => $("quit-dialog").close()); // 调用 $
    $("quit-confirm").addEventListener("click", async () => { // 调用 $
      if (state.quitChecking) return; // 条件判断
      state.quitChecking = true; // 赋值 state.quitChecking
      $("quit-confirm").disabled = true; // 赋值 $("quit-confirm").dis...
      $("quit-dialog").close(); // 调用 $
      toast("正在等待后台进程退出…", "info"); // 调用 toast
      try { // 异常捕获块
        await sendCommand({ type: "quit" }); // 执行语句
      } catch (_) { // 捕获并处理异常
        // The process may close the socket before the response arrives.（中文说明：关闭、响应）
      } // 结束代码块
      const exited = await waitForProcessExit(); // 声明常量 exited
      $("quit-confirm").disabled = false; // 赋值 $("quit-confirm").dis...
      state.quitChecking = false; // 赋值 state.quitChecking
      if (exited) { // 条件判断
        finishShutdown(); // 调用 finishShutdown
      } else { // 否则分支
        toast("未能确认后台进程退出，它可能仍在运行。请重试「彻底退出」。", "error"); // 调用 toast
      } // 结束代码块
    }); // 结束代码块

    $("code-input").addEventListener("paste", (event) => { // 调用 $
      const text = event.clipboardData?.getData("text") || ""; // 声明常量 text
      const pair = parsePairInput(text); // 声明常量 pair
      if (!pair) return; // 条件判断
      event.preventDefault(); // 执行语句
      $("code-input").value = pair.code; // 赋值 $("code-input").value
      $("password-input").value = pair.password; // 赋值 $("password-input").v...
      toast("已自动填入会话码与密码", "success"); // 调用 toast
    }); // 结束代码块

    $("connect-form").addEventListener("submit", async (event) => { // 调用 $
      event.preventDefault(); // 执行语句
      let code = $("code-input").value.trim(); // 声明变量 code
      let password = $("password-input").value; // 声明变量 password
      if (!password) { // 条件判断
        const pair = parsePairInput(code); // 声明常量 pair
        if (pair) { // 条件判断
          code = pair.code; // 赋值 code
          password = pair.password; // 赋值 password
          $("code-input").value = pair.code; // 赋值 $("code-input").value
          $("password-input").value = pair.password; // 赋值 $("password-input").v...
        } // 结束代码块
      } // 结束代码块
      if (!code) { // 条件判断
        toast("请填写会话码", "warning"); // 调用 toast
        return; // 返回结果
      } // 结束代码块
      $("connect-hint").textContent = "正在发起加密连接…"; // 赋值 $("connect-hint").tex...
      $("connect-hint").classList.remove("error"); // 调用 $
      try { // 异常捕获块
        await sendCommand({ type: "connect", code, password }); // 执行语句
      } catch (error) { // 捕获并处理异常
        toast(error.message, "error"); // 调用 toast
      } // 结束代码块
    }); // 结束代码块

    $("disconnect-button").addEventListener("click", () => quietCommand({ type: "disconnect" })); // 调用 $
    $("connect-cancel").addEventListener("click", () => quietCommand({ type: "disconnect" })); // 调用 $
    $("keyframe-button").addEventListener("click", () => quietCommand({ type: "request_keyframe" })); // 调用 $
    $("monitor-select").addEventListener("change", (event) => { // 调用 $
      quietCommand({ type: "select_monitor", id: Number(event.target.value) }); // 调用 quietCommand
    }); // 结束代码块

    $("share-start").addEventListener("click", async () => { // 调用 $
      // 被控端始终运行，无需手动启动
      toast("被控端始终运行中，关闭程序才会停止共享", "info"); // 调用 toast
    }); // 结束代码块
    $("share-regenerate").addEventListener("click", async () => { // 调用 $
      try { await sendCommand({ type: "share_regenerate" }, "已生成新会话码，被控端仍在运行"); } catch (error) { toast(error.message, "error"); } // 异常捕获块
    }); // 结束代码块
    $("copy-code").addEventListener("click", () => { // 调用 $
      const share = state.snapshot?.share || {}; // 声明常量 share
      copyText(pairText(share.code || "", share.password || ""), "会话码与密码已复制"); // 调用 copyText
    }); // 结束代码块
    $("copy-password").addEventListener("click", () => { // 调用 $
      const share = state.snapshot?.share || {}; // 声明常量 share
      copyText(pairText(share.code || "", share.password || ""), "会话码与密码已复制"); // 调用 copyText
    }); // 结束代码块
  } // 结束代码块

  async function copyText(text, message) { // 定义函数 copyText
    if (!text) return; // 条件判断
    try { // 异常捕获块
      await navigator.clipboard.writeText(text); // 执行语句
      toast(message, "success"); // 调用 toast
    } catch (_) { // 捕获并处理异常
      const input = document.createElement("textarea"); // 声明常量 input
      input.value = text; // 赋值 input.value
      document.body.appendChild(input); // 执行语句
      input.select(); // 执行语句
      document.execCommand("copy"); // 执行语句
      input.remove(); // 执行语句
      toast(message, "success"); // 调用 toast
    } // 结束代码块
  } // 结束代码块

  function bindCanvas() { // 定义函数 bindCanvas
    const canvas = $("screen"); // 声明常量 canvas

    canvas.addEventListener("pointerenter", () => { // 执行语句
      if (isLive()) canvas.classList.add("remote-cursor-hidden"); // 条件判断
    }); // 结束代码块
    canvas.addEventListener("pointerleave", () => { // 执行语句
      canvas.classList.remove("remote-cursor-hidden"); // 执行语句
    }); // 结束代码块
    canvas.addEventListener("pointermove", (event) => { // 执行语句
      canvas.classList.toggle("remote-cursor-hidden", isLive()); // 执行语句
      queuePointer(event); // 调用 queuePointer
    }); // 结束代码块
    canvas.addEventListener("pointerdown", (event) => { // 执行语句
      canvas.focus(); // 执行语句
      canvas.setPointerCapture(event.pointerId); // 执行语句
      sendMouseButton(event, "down"); // 调用 sendMouseButton
      event.preventDefault(); // 执行语句
    }); // 结束代码块
    canvas.addEventListener("pointerup", (event) => { // 执行语句
      sendMouseButton(event, "up"); // 调用 sendMouseButton
      event.preventDefault(); // 执行语句
    }); // 结束代码块
    canvas.addEventListener("contextmenu", (event) => event.preventDefault()); // 执行语句
    canvas.addEventListener("wheel", (event) => { // 执行语句
      event.preventDefault(); // 执行语句
      if (!isLive()) return; // 条件判断
      const vertical = event.deltaY === 0 ? 0 : event.deltaY > 0 ? -1 : 1; // 声明常量 vertical
      const horizontal = event.deltaX === 0 ? 0 : event.deltaX > 0 ? -1 : 1; // 声明常量 horizontal
      if (vertical || horizontal) { // 条件判断
        queueInput({ type: "wheel", horizontal, vertical }); // 调用 queueInput
      } // 结束代码块
    }, { passive: false }); // 执行语句

    canvas.addEventListener("focus", () => { state.keyCapture = true; }); // 赋值 canvas.addEventListen...
    canvas.addEventListener("blur", () => { state.keyCapture = false; }); // 赋值 canvas.addEventListen...

    window.addEventListener("keydown", (event) => { // 执行语句
      if (!state.keyCapture || state.quitting || event.isComposing) return; // 条件判断
      event.preventDefault(); // 执行语句
      event.stopPropagation(); // 执行语句
      if (event.repeat) return; // 条件判断
      queueInput({ type: "key", action: "down", code: event.code }); // 调用 queueInput
    }, true); // 执行语句

    window.addEventListener("keyup", (event) => { // 执行语句
      if (!state.keyCapture || state.quitting) return; // 条件判断
      event.preventDefault(); // 执行语句
      event.stopPropagation(); // 执行语句
      queueInput({ type: "key", action: "up", code: event.code }); // 调用 queueInput
    }, true); // 执行语句

    window.addEventListener("paste", (event) => { // 执行语句
      if (!state.keyCapture) return; // 条件判断
      const text = event.clipboardData?.getData("text"); // 声明常量 text
      if (text) { // 条件判断
        event.preventDefault(); // 执行语句
        queueInput({ type: "text_input", text }); // 调用 queueInput
      } // 结束代码块
    }); // 结束代码块
  } // 结束代码块

  function queuePointer(event) { // 定义函数 queuePointer
    if (!isLive()) return; // 条件判断
    cancelAnimationFrame(state.pointerRaf); // 调用 cancelAnimationFrame
    state.pointerRaf = requestAnimationFrame(() => { // 赋值 state.pointerRaf
      state.pointerRaf = 0; // 赋值 state.pointerRaf
      const position = pointerPosition(event); // 声明常量 position
      if (position) queueInput({ type: "pointer_move", ...position }); // 条件判断
    }); // 结束代码块
  } // 结束代码块

  function pointerPosition(event) { // 定义函数 pointerPosition
    const rect = $("screen").getBoundingClientRect(); // 声明常量 rect
    if (!rect.width || !rect.height) return null; // 条件判断
    return { // 返回结果
      x: Math.min(1, Math.max(0, (event.clientX - rect.left) / rect.width)), // 执行语句
      y: Math.min(1, Math.max(0, (event.clientY - rect.top) / rect.height)), // 执行语句
    }; // 结束代码块
  } // 结束代码块

  function sendMouseButton(event, action) { // 定义函数 sendMouseButton
    const names = { 0: "left", 1: "middle", 2: "right" }; // 声明常量 names
    const button = names[event.button]; // 声明常量 button
    if (!button) return; // 条件判断
    cancelAnimationFrame(state.pointerRaf); // 调用 cancelAnimationFrame
    state.pointerRaf = 0; // 赋值 state.pointerRaf
    if (state.inputQueue.at(-1)?.type === "pointer_move") state.inputQueue.pop(); // 条件判断
    queueInput({ type: "mouse_button", button, action, ...pointerPosition(event) }); // 调用 queueInput
  } // 结束代码块

  function isLive() { // 定义函数 isLive
    return Boolean(state.snapshot?.controller?.live); // 返回结果
  } // 结束代码块

  async function frameLoop() { // 定义函数 frameLoop
    const session = state.frameSession; // 声明常量 session
    if (state.quitting || session == null) return; // 条件判断
    const request = new AbortController(); // 声明常量 request
    state.frameRequest = request; // 赋值 state.frameRequest
    let delay = 0; // 声明变量 delay
    try { // 异常捕获块
      const response = await api(`/api/frame?session_id=${session}&after=${state.lastFrameSeq}&wait=true`, { signal: request.signal }); // 声明常量 response
      if (response.status === 200 && response.headers.get("x-frame-session-id") === String(session)) { // 条件判断
        const seq = response.headers.get("x-frame-seq"); // 声明常量 seq
        const blob = await response.blob(); // 声明常量 blob
        const bitmap = await createImageBitmap(blob); // 声明常量 bitmap
        try { // 异常捕获块
          if (!request.signal.aborted && !state.quitting) { // 条件判断
            drawFrame(bitmap, seq, blob.size); // 调用 drawFrame
          } // 结束代码块
        } finally { // 最终清理逻辑
          bitmap.close(); // 执行语句
        } // 结束代码块
      } else { // 否则分支
        // 204/500：服务端重编码繁忙或帧尚未就绪，稍等后重试，
        // 避免无帧时对 /api/frame 的紧循环空转。
        delay = 30; // 赋值 delay
      } // 结束代码块
    } catch (_) { // 捕获并处理异常
      delay = 150; // 赋值 delay
    } // 结束代码块
    if (state.frameRequest === request && !state.quitting) { // 条件判断
      state.frameRequest = null; // 赋值 state.frameRequest
      if (delay) { // 条件判断
        state.frameTimer = window.setTimeout(frameLoop, delay); // 赋值 state.frameTimer
      } else { // 否则分支
        frameLoop(); // 调用 frameLoop
      } // 结束代码块
    } // 结束代码块
  } // 结束代码块

  function drawFrame(bitmap, seq, bytes) { // 定义函数 drawFrame
    const canvas = $("screen"); // 声明常量 canvas
    if (canvas.width !== bitmap.width || canvas.height !== bitmap.height) { // 条件判断
      canvas.width = bitmap.width; // 赋值 canvas.width
      canvas.height = bitmap.height; // 赋值 canvas.height
    } // 结束代码块
    const context = canvas.getContext("2d", { alpha: false }); // 声明常量 context
    context.drawImage(bitmap, 0, 0); // 执行语句
    state.lastFrameSeq = seq; // 赋值 state.lastFrameSeq
    $("canvas-empty").hidden = true; // 赋值 $("canvas-empty").hidden
    $("frame-meta").textContent = `${bitmap.width} × ${bitmap.height} · ${(state.snapshot?.controller?.fps || 0).toFixed(1)} fps`; // 赋值 $("frame-meta").textC...
    $("frame-bytes").textContent = `视频 ${Math.round(bytes / 1024)} KiB`; // 赋值 $("frame-bytes").text...
  } // 结束代码块

  async function pollLoop() { // 定义函数 pollLoop
    if (state.quitting) return; // 条件判断
    try { // 异常捕获块
      const response = await api("/api/snapshot"); // 声明常量 response
      if (!response.ok) throw new Error(`HTTP ${response.status}`); // 条件判断
      const snapshot = await response.json(); // 声明常量 snapshot
      applySnapshot(snapshot); // 调用 applySnapshot
    } catch (error) { // 捕获并处理异常
      if (String(error.message).includes("访问令牌")) { // 条件判断
        setConnection("offline", "访问令牌无效"); // 调用 setConnection
        toast(error.message, "error"); // 调用 toast
        state.quitting = true; // 赋值 state.quitting
        return; // 返回结果
      } // 结束代码块
      setConnection("offline", "客户端进程未响应"); // 调用 setConnection
    } // 结束代码块
    state.pollTimer = window.setTimeout(pollLoop, 700); // 赋值 state.pollTimer
  } // 结束代码块

  function boot() { // 定义函数 boot
    initToken(); // 调用 initToken
    bindNavigation(); // 调用 bindNavigation
    bindSettings(); // 调用 bindSettings
    bindActions(); // 调用 bindActions
    bindCanvas(); // 调用 bindCanvas
    if (!state.token) { // 条件判断
      toast("缺少访问令牌，请从 Aurora Desk 客户端打开本页面", "warning"); // 调用 toast
    } // 结束代码块
    pollLoop(); // 调用 pollLoop
  } // 结束代码块

  boot(); // 调用 boot
})(); // 执行语句
