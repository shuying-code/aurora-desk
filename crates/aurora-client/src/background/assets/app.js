(() => {
  "use strict";

  const $ = (id) => document.getElementById(id);
  const state = {
    token: "",
    snapshot: null,
    page: "connect",
    settingsBuilt: false,
    settingsDirty: false,
    lastNoticeId: 0,
    frameSession: null,
    lastFrameSeq: 0,
    frameRequest: null,
    frameTimer: 0,
    pollTimer: 0,
    quitting: false,
    quitChecking: false,
    pointerRaf: 0,
    inputQueue: [],
    inputSending: false,
    keyCapture: false,
  };

  const QUALITY_PRESETS = [
    { key: "smooth", label: "流畅", detail: "低码率", values: { quality: 48, max_width: 960, target_fps: 30 } },
    { key: "standard", label: "标准", detail: "均衡", values: { quality: 72, max_width: 1600, target_fps: 20 } },
    { key: "hd", label: "高清", detail: "高画质", values: { quality: 80, max_width: 1920, target_fps: 16 } },
    { key: "original", label: "原画", detail: "最高画质", values: { quality: 92, max_width: 3840, target_fps: 12 } },
  ];

  function qualityPresetOf(settings) {
    return (
      QUALITY_PRESETS.find(
        (preset) =>
          Number(settings.quality) === preset.values.quality &&
          Number(settings.max_width) === preset.values.max_width &&
          Number(settings.target_fps) === preset.values.target_fps,
      ) || null
    );
  }

  function normalizeSessionCode(value) {
    const alnum = String(value || "").replace(/[^0-9A-Za-z]/g, "").toUpperCase();
    if (alnum.length !== 9) return null;
    return `${alnum.slice(0, 3)}-${alnum.slice(3, 6)}-${alnum.slice(6, 9)}`;
  }

  function validPassword(value) {
    const text = String(value || "").trim();
    if (text.length < 12 || text.length > 128) return false;
    if (/^\d+$/.test(text)) return false;
    return new Set(text).size >= 3;
  }

  function pairText(code, password) {
    return `会话码：${code}\n密码：${password}`;
  }

  // 从「会话码 + 密码」合并文本中拆出两个字段，兼容标签格式和两行纯文本。
  function parsePairInput(text) {
    const source = String(text || "").trim();
    if (!source) return null;
    let code = null;
    let password = null;
    const codeLabel = source.match(/(?:会话码|session\s*code|code)\s*[:：=]?\s*([0-9A-Za-z-]{5,24})/i);
    if (codeLabel) code = normalizeSessionCode(codeLabel[1]);
    const passLabel = source.match(/(?:密码|password|pass)\s*[:：=]?\s*([^\r\n,，;；]+)/i);
    if (passLabel) {
      const candidate = passLabel[1].trim().split(/\s+/)[0];
      if (validPassword(candidate)) password = candidate;
    }
    if (!code || !password) {
      const tokens = source
        .split(/[\s,，;；|/:：]+/)
        .map((token) => token.replace(/^[^0-9A-Za-z-]+|[^0-9A-Za-z-]+$/g, ""))
        .filter(Boolean);
      if (!code) {
        for (const token of tokens) {
          const candidate = normalizeSessionCode(token);
          if (candidate) {
            code = candidate;
            break;
          }
        }
      }
      if (!password) {
        for (const token of tokens) {
          if (validPassword(token) && token !== code) {
            password = token;
            break;
          }
        }
      }
    }
    if (!code || !password) return null;
    return { code, password };
  }

  function isConnectingStatus(status) {
    return /正在连接|正在等待|正在建立|重连/.test(String(status || ""));
  }

  // 中继服务器只保存主机（IP 或域名）；ws://、默认端口与 /ws 路径由客户端补全。
  function relayHost(value) {
    const text = String(value ?? "").trim();
    if (!text) return "";
    if (/^wss:\/\//i.test(text) || /^https:\/\//i.test(text)) return text;
    let rest = text.replace(/^(ws|http):\/\//i, "");
    const slash = rest.indexOf("/");
    if (slash >= 0) rest = rest.slice(0, slash);
    if (rest.startsWith("[")) {
      const end = rest.indexOf("]");
      return end > 0 ? rest.slice(1, end) : rest;
    }
    // 裸 IPv6 字面量包含多个冒号，原样保留。
    if ((rest.match(/:/g) || []).length > 1) return rest;
    return rest.replace(/:\d+$/, "");
  }

  const SETTINGS_SECTIONS = [
    {
      title: "网络与中继",
      glyph: "◈",
      fields: [
        { key: "relay_url", label: "中继服务器 IP", hint: "只填 IP，端口默认 8765（与服务端同步）", type: "text", placeholder: "192.168.1.10" },
        { key: "p2p_server", label: "P2P 服务", hint: "留空则仅使用中继", type: "text", placeholder: "1.2.3.4:8766" },
        { key: "display_name", label: "设备名称", hint: "显示给对方的名称", type: "text", placeholder: "DESKTOP-AURORA" },
      ],
    },
    {
      title: "显示与性能",
      glyph: "▣",
      fields: [
        { key: "video_preset", label: "清晰度", hint: "流畅优先 / 画质优先 一键预设", type: "video_preset" },
        { key: "quality", label: "画质", hint: "JPEG 压缩质量", type: "range", min: 20, max: 92, step: 1, suffix: "%" },
        { key: "max_width", label: "最大宽度", hint: "发送端缩放上限", type: "range", min: 480, max: 3840, step: 20, suffix: " px" },
        { key: "target_fps", label: "目标帧率", hint: "远端画面刷新上限", type: "range", min: 1, max: 30, step: 1, suffix: " fps" },
      ],
    },
    {
      title: "文件与剪贴板",
      glyph: "▤",
      fields: [
        { key: "allow_file_transfer", label: "文件传输", hint: "允许与被控端互传文件", type: "toggle" },
        { key: "file_download_dir", label: "接收目录", hint: "接收文件的保存位置", type: "text", placeholder: "下载目录" },
        { key: "file_share_dir", label: "共享目录", hint: "可被对方下载的目录，留空关闭", type: "text", placeholder: "可选" },
        { key: "file_receive_quota_gb", label: "接收配额", hint: "接收目录总量上限", type: "range", min: 1, max: 1024, step: 1, suffix: " GB" },
        { key: "allow_clipboard_text", label: "剪贴板文本同步", hint: "默认开启，重连后生效", type: "toggle" },
      ],
    },
    {
      title: "后台与浏览器",
      glyph: "◎",
      fields: [
        { key: "run_in_background", label: "后台运行", hint: "关闭窗口时隐藏到后台；关闭此项则先询问是否彻底退出", type: "toggle" },
        { key: "launch_at_login", label: "开机自启", hint: "登录 Windows 后以后台模式启动（静默进入托盘）", type: "toggle" },
        { key: "web_ui_enabled", label: "浏览器 UI", hint: "仅监听 127.0.0.1", type: "toggle" },
        { key: "web_ui_port", label: "浏览器端口", hint: "1024–65535，修改后需重新打开", type: "number", min: 1024, max: 65535 },
        { key: "global_hotkey", label: "召唤快捷键", hint: "全局显示 / 隐藏客户端窗口", type: "text", placeholder: "Ctrl+Alt+Shift+A" },
      ],
    },
    {
      title: "界面与系统",
      glyph: "✦",
      fields: [
        { key: "ui_skin", label: "界面风格", hint: "星雾玻璃 / 霜镜科技", type: "select", options: [["star_mist", "星雾玻璃"], ["frost_glass", "霜镜科技"]] },
        { key: "ui_material", label: "窗口材质", hint: "星雾 / 云母 / 纯色", type: "select", options: [["star_mist", "星雾"], ["mica", "云母"], ["solid", "纯色"]] },
        { key: "auto_reconnect", label: "断线重连", hint: "连接中断后自动重试", type: "toggle" },
        { key: "allow_input", label: "允许远程键鼠", hint: "被控时允许操作本机", type: "toggle" },
        { key: "start_host_on_launch", label: "启动时开启被控", hint: "应用启动后自动共享", type: "toggle" },
      ],
    },
  ];

  function initToken() {
    const params = new URLSearchParams(window.location.search);
    const meta = document.querySelector('meta[name="aurora-token"]');
    const metaToken = meta && meta.content !== "__AURORA_TOKEN__" ? meta.content : "";
    const token = params.get("token") || metaToken || sessionStorage.getItem("aurora.web.token") || "";
    if (token && token !== "__AURORA_TOKEN__") {
      state.token = token;
      sessionStorage.setItem("aurora.web.token", token);
    }
    if (params.has("token")) {
      params.delete("token");
      const query = params.toString();
      history.replaceState(null, "", `${window.location.pathname}${query ? `?${query}` : ""}${window.location.hash}`);
    }
  }

  async function api(path, options = {}) {
    const headers = new Headers(options.headers || {});
    if (state.token) headers.set("X-Aurora-Token", state.token);
    const response = await fetch(path, { ...options, headers, cache: "no-store" });
    if (response.status === 403) {
      throw new Error("访问令牌无效，请从 Aurora Desk 客户端重新打开浏览器 UI");
    }
    return response;
  }

  async function sendCommand(command, successMessage) {
    const response = await api("/api/command", {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify(command),
    });
    if (!response.ok) {
      const detail = await response.text();
      throw new Error(detail || `请求失败（HTTP ${response.status}）`);
    }
    if (successMessage) toast(successMessage, "success");
  }

  function quietCommand(command) {
    sendCommand(command).catch(() => {});
  }

  function queueInput(command) {
    if (!isLive() || state.quitting) return;
    const queue = state.inputQueue;
    if (command.type === "pointer_move" && queue.at(-1)?.type === "pointer_move") {
      queue[queue.length - 1] = command;
    } else {
      queue.push(command);
    }
    if (!state.inputSending) flushInput();
  }

  async function flushInput() {
    state.inputSending = true;
    while (state.inputQueue.length && !state.quitting) {
      try {
        await sendCommand(state.inputQueue.shift());
      } catch (_) {}
    }
    state.inputSending = false;
  }

  async function waitForProcessExit() {
    let failures = 0;
    const deadline = performance.now() + 6000;
    while (performance.now() < deadline) {
      await new Promise((resolve) => window.setTimeout(resolve, 300));
      try {
        const response = await api("/api/snapshot");
        if (!response.ok) return false;
        failures = 0;
      } catch (error) {
        const text = String(error?.message || error);
        if (!(error instanceof TypeError) && !/Failed to fetch|NetworkError|load failed/i.test(text)) {
          return false;
        }
        failures += 1;
        if (failures >= 2) return true;
      }
    }
    return false;
  }

  function finishShutdown() {
    state.quitting = true;
    window.clearTimeout(state.pollTimer);
    window.clearTimeout(state.frameTimer);
    state.frameRequest?.abort();
    cancelAnimationFrame(state.pointerRaf);
    $("shutdown-overlay").hidden = false;
  }

  function toast(text, kind = "info") {
    const node = document.createElement("div");
    node.className = `toast ${kind}`;
    node.textContent = text;
    $("toasts").appendChild(node);
    window.setTimeout(() => node.remove(), 4200);
  }

  function setPage(page) {
    state.page = page;
    document.querySelectorAll(".page").forEach((node) => {
      node.classList.toggle("active", node.id === `page-${page}`);
    });
    document.querySelectorAll(".tab").forEach((node) => {
      node.classList.toggle("active", node.dataset.page === page);
    });
  }

  function bindNavigation() {
    document.querySelectorAll(".tab").forEach((tab) => {
      tab.addEventListener("click", () => setPage(tab.dataset.page));
    });
  }

  function setConnection(mode, text) {
    const pill = $("connection-pill");
    pill.className = `status-pill ${mode}`;
    $("connection-text").textContent = text;
  }

  function applySnapshot(snapshot) {
    const wasLive = isLive();
    state.snapshot = snapshot;
    const controller = snapshot.controller || {};
    const share = snapshot.share || {};
    const ui = snapshot.ui || {};

    const frameSession = controller.live ? controller.session_id : null;
    if (frameSession !== state.frameSession) {
      window.clearTimeout(state.frameTimer);
      state.frameRequest?.abort();
      state.frameRequest = null;
      cancelAnimationFrame(state.pointerRaf);
      state.pointerRaf = 0;
      state.inputQueue.length = 0;
      state.frameSession = frameSession;
      state.lastFrameSeq = 0;
      const canvas = $("screen");
      canvas.getContext("2d", { alpha: false }).clearRect(0, 0, canvas.width, canvas.height);
      $("canvas-empty").hidden = false;
      if (frameSession != null) frameLoop();
    }
    if (controller.live && !wasLive) {
      setPage("connect");
    }

    renderConnection(controller);
    renderViewer(controller);
    renderShare(share);
    renderRuntime(ui, snapshot);
    renderSettings(snapshot.settings || {});
    renderNotices(snapshot.notices || []);
  }

  function renderConnection(controller) {
    const status = controller.status || "尚未连接";
    const busy = !controller.live && isConnectingStatus(status);
    if (controller.live) {
      setConnection("online", `中继已连接 · ${controller.host || "远端设备"}`);
    } else if (/失败|错误|断开/.test(status)) {
      setConnection("offline", status);
    } else if (/连接|等待|认证|重连/.test(status)) {
      setConnection("working", status);
    } else {
      // Show relay status when not in a session
      const relayStatus = controller.relay_status || "未连接";
      if (/已连接/.test(relayStatus)) {
        setConnection("online", relayStatus);
      } else if (/检测|重连|连接/.test(relayStatus)) {
        setConnection("working", relayStatus);
      } else if (/无法|失败|错误/.test(relayStatus)) {
        setConnection("offline", relayStatus);
      } else {
        setConnection("idle", relayStatus);
      }
    }
    $("connect-button").disabled = busy;
    $("connect-cancel").hidden = !busy;

    $("controller-status").textContent = status;
    let detail = "支持鼠标、滚轮、键盘与多显示器切换";
    if (controller.live) {
      detail = `${controller.host || "远端设备"} · ${controller.os || ""} · ${(controller.monitors || []).length} 个显示器`;
    } else if (controller.error) {
      detail = controller.error;
    }
    $("controller-detail").textContent = detail;

    const dot = $("controller-dot");
    dot.className = "state-dot";
    if (controller.live) dot.classList.add("live");
    else if (/连接|等待|认证|重连/.test(status)) dot.classList.add("working");
    else if (/失败|错误|断开/.test(status)) dot.classList.add("error");

    const chip = $("transport-chip");
    if (controller.live) {
      chip.textContent = controller.p2p_active ? "P2P 直连" : "中继加密";
      chip.classList.toggle("active", true);
    } else {
      chip.textContent = "待命";
      chip.classList.remove("active");
    }

    const hint = $("connect-hint");
    hint.textContent = controller.error || "同一台被控端同时只允许一个主控端。";
    hint.classList.toggle("error", Boolean(controller.error));
  }

  function renderViewer(controller) {
    const viewer = $("viewer");
    viewer.hidden = !controller.live;
    if (!controller.live) {
      $("canvas-empty").hidden = false;
      return;
    }
    $("remote-host").textContent = controller.host || "远程桌面";
    $("remote-meta").textContent = `${controller.os || ""} · ${controller.status || ""}`;
    $("hud-transport").textContent = controller.p2p_active ? "P2P 直连" : "加密中继";
    const routeParts = [];
    if (controller.relay_family) {
      let route = controller.relay_family;
      if (controller.relay_rtt_ms != null) route += ` ${controller.relay_rtt_ms}ms`;
      if (controller.relay_alt_family && controller.relay_alt_rtt_ms != null) {
        route += ` · 备用 ${controller.relay_alt_family} ${controller.relay_alt_rtt_ms}ms`;
      }
      routeParts.push(route);
    }
    $("hud-stats").textContent = `${controller.latency_ms ?? "--"} ms · ${((controller.bandwidth_kbps || 0) / 1000).toFixed(1)} Mbps${routeParts.length ? " · " + routeParts.join(" · ") : ""}`;
    $("frame-meta").textContent = controller.frame_width
      ? `${controller.frame_width} × ${controller.frame_height} · ${(controller.fps || 0).toFixed(1)} fps`
      : "等待首帧…";
    $("frame-bytes").textContent = `视频 ${Math.round((controller.jpeg_bytes || 0) / 1024)} KiB`;

    const settings = state.snapshot?.settings || {};
    const qualityPreset = qualityPresetOf(settings);
    $("quality-select").value = qualityPreset ? qualityPreset.key : "custom";

    const monitors = controller.monitors || [];
    const wrap = $("monitor-wrap");
    const select = $("monitor-select");
    wrap.hidden = monitors.length <= 1;
    select.innerHTML = "";
    monitors.forEach((monitor) => {
      const option = document.createElement("option");
      option.value = String(monitor.id);
      option.textContent = `显示器 ${monitor.id} · ${monitor.width}×${monitor.height}`;
      select.appendChild(option);
    });
    if (monitors.length) {
      select.value = String(controller.selected_monitor || monitors[0].id);
    }
  }

  function renderShare(share) {
    const code = share.code || "--- --- ---";
    const groups = code.split("-");
    const codeRoot = $("share-code");
    codeRoot.innerHTML = "";
    groups.forEach((group) => {
      const node = document.createElement("span");
      node.textContent = group || "---";
      codeRoot.appendChild(node);
    });
    $("share-password").textContent = share.password || "••••••••••••";
    $("share-message").textContent = share.message || "";

    const labels = {
      starting: "正在启动",
      waiting_peer: "等待主控端",
      connected: "正在被控",
      error: "共享错误",
      stopped: "尚未启动",
    };
    const label = labels[share.status] || (share.running ? "正在共享" : "尚未启动");
    $("share-pill-text").textContent = label;
    const pill = $("share-pill");
    pill.className = "status-pill";
    if (share.status === "connected") pill.classList.add("online");
    else if (share.status === "error") pill.classList.add("offline");
    else if (share.status === "starting" || share.status === "waiting_peer") pill.classList.add("working");
    else pill.classList.add("idle");

    $("share-status-text").textContent = label;
    // 被控端始终运行，不显示启动/停止按钮状态切换
    const startBtn = $("share-start");
    if (startBtn) {
      startBtn.hidden = false;
      startBtn.disabled = true;
      startBtn.textContent = share.status === "connected" ? "正在被控中" : "被控端运行中";
    }
  }

  function renderRuntime(ui, snapshot) {
    const backgroundPill = $("background-pill");
    backgroundPill.className = "status-pill";
    if (ui.run_in_background) {
      backgroundPill.classList.add("online");
      $("background-text").textContent = "关闭窗口后隐藏到后台";
    } else {
      backgroundPill.classList.add("subtle");
      $("background-text").textContent = "关闭窗口需确认";
    }

    $("fact-background").textContent = ui.run_in_background ? "开启" : "关闭（关闭窗口需确认）";
    $("fact-web").textContent = ui.web_ui_error ? "监听失败" : ui.web_ui_url ? "监听中" : "已关闭";
    $("fact-hotkey").textContent = ui.global_hotkey || "未设置";
    $("hotkey-note").textContent = `${ui.global_hotkey || "快捷键"} 召唤 / 隐藏客户端`;
    $("hotkey-warning").hidden = !ui.hotkey_error;
    $("hotkey-warning").textContent = ui.hotkey_error || "";
    $("footer-meta").textContent = `v${snapshot.version || "--"} · 协议 v${snapshot.protocol || "--"} · ${ui.global_hotkey || ""}`;

    $("hide-client").disabled = !ui.window_visible;
    $("show-client").title = ui.window_visible ? "把桌面客户端窗口带到前台" : "客户端窗口当前隐藏";
    $("hud-input").textContent = ui.window_visible ? "点击画面后可直接操作远端" : "客户端窗口已隐藏，本页面仍可控制";
  }

  function renderNotices(notices) {
    notices.forEach((notice) => {
      if (notice.id <= state.lastNoticeId) return;
      state.lastNoticeId = notice.id;
      const kind = notice.level === "danger" ? "error" : notice.level === "success" ? "success" : notice.level === "warning" ? "warning" : "info";
      toast(notice.text, kind);
    });
  }

  function buildSettings() {
    const root = $("settings-sections");
    root.innerHTML = "";
    SETTINGS_SECTIONS.forEach((section) => {
      const card = document.createElement("section");
      card.className = "settings-section glass";

      const head = document.createElement("div");
      head.className = "settings-section-head";
      const glyph = document.createElement("span");
      glyph.className = "section-glyph";
      glyph.textContent = section.glyph;
      const title = document.createElement("strong");
      title.textContent = section.title;
      head.append(glyph, title);
      card.appendChild(head);

      const divider = document.createElement("div");
      divider.className = "settings-divider";
      card.appendChild(divider);

      section.fields.forEach((field) => card.appendChild(buildSettingsField(field)));
      root.appendChild(card);
    });
    state.settingsBuilt = true;
  }

  function buildSettingsField(field) {
    const row = document.createElement("label");
    row.className = "settings-field";

    const label = document.createElement("div");
    label.className = "settings-label";
    const name = document.createElement("span");
    name.textContent = field.label;
    const hint = document.createElement("small");
    hint.textContent = field.hint || "";
    label.append(name, hint);
    row.appendChild(label);

    const control = document.createElement("div");
    control.className = "settings-control";

    if (field.type === "toggle") {
      const switchLabel = document.createElement("label");
      switchLabel.className = "switch";
      const input = document.createElement("input");
      input.type = "checkbox";
      input.dataset.field = field.key;
      const track = document.createElement("span");
      switchLabel.append(input, track);
      control.appendChild(switchLabel);
    } else if (field.type === "range") {
      const wrap = document.createElement("div");
      wrap.className = "range-wrap";
      const input = document.createElement("input");
      input.type = "range";
      input.dataset.field = field.key;
      input.min = String(field.min);
      input.max = String(field.max);
      input.step = String(field.step || 1);
      const value = document.createElement("span");
      value.className = "range-value";
      input.addEventListener("input", () => { value.textContent = `${input.value}${field.suffix || ""}`; });
      wrap.append(input, value);
      control.appendChild(wrap);
    } else if (field.type === "select") {
      const select = document.createElement("select");
      select.dataset.field = field.key;
      field.options.forEach(([value, labelText]) => {
        const option = document.createElement("option");
        option.value = value;
        option.textContent = labelText;
        select.appendChild(option);
      });
      control.appendChild(select);
    } else if (field.type === "video_preset") {
      const select = document.createElement("select");
      select.id = "settings-video-preset";
      const custom = document.createElement("option");
      custom.value = "";
      custom.textContent = "自定义";
      select.appendChild(custom);
      QUALITY_PRESETS.forEach((preset) => {
        const option = document.createElement("option");
        option.value = preset.label;
        option.textContent = `${preset.detail} · ${preset.values.max_width}p · ${preset.values.target_fps}fps`;
        select.appendChild(option);
      });
      select.addEventListener("change", () => {
        const index = select.selectedIndex - 1;
        if (index < 0) return;
        const preset = QUALITY_PRESETS[index];
        for (const [key, value] of [
          ["quality", preset.values.quality],
          ["max_width", preset.values.max_width],
          ["target_fps", preset.values.target_fps],
        ]) {
          const input = document.querySelector(`[data-field="${key}"]`);
          if (!input) continue;
          input.value = String(value);
          input.dispatchEvent(new Event("input", { bubbles: true }));
        }
      });
      control.appendChild(select);
    } else {
      const input = document.createElement("input");
      input.type = field.type === "number" ? "number" : "text";
      input.dataset.field = field.key;
      if (field.min !== undefined) input.min = String(field.min);
      if (field.max !== undefined) input.max = String(field.max);
      if (field.placeholder) input.placeholder = field.placeholder;
      input.spellcheck = false;
      control.appendChild(input);
    }

    row.appendChild(control);
    return row;
  }

  function renderSettings(settings) {
    if (!state.settingsBuilt) buildSettings();
    if (!state.settingsDirty) populateSettings(settings);
  }

  function populateSettings(settings) {
    document.querySelectorAll("[data-field]").forEach((input) => {
      const key = input.dataset.field;
      const value = settings[key];
      if (input.type === "checkbox") input.checked = Boolean(value);
      else input.value = key === "relay_url" ? relayHost(value) : (value ?? "");
      if (input.type === "range") {
        const suffix = findField(input.dataset.field)?.suffix || "";
        const output = input.parentElement?.querySelector(".range-value");
        if (output) output.textContent = `${input.value}${suffix}`;
      }
    });
    const presetSelect = $("settings-video-preset");
    if (presetSelect) {
      const preset = qualityPresetOf(settings);
      presetSelect.selectedIndex = preset ? QUALITY_PRESETS.indexOf(preset) + 1 : 0;
    }
    setSaveState(false);
  }

  function findField(key) {
    for (const section of SETTINGS_SECTIONS) {
      const found = section.fields.find((field) => field.key === key);
      if (found) return found;
    }
    return null;
  }

  function collectSettings() {
    const settings = { ...(state.snapshot?.settings || {}) };
    document.querySelectorAll("[data-field]").forEach((input) => {
      const key = input.dataset.field;
      if (input.type === "checkbox") settings[key] = input.checked;
      else if (input.type === "range" || input.type === "number") settings[key] = Number(input.value || 0);
      else settings[key] = input.value.trim();
    });
    return settings;
  }

  function setSaveState(dirty) {
    state.settingsDirty = dirty;
    const node = $("save-state");
    node.textContent = dirty ? "有未保存的更改" : "所有更改已保存";
    node.classList.toggle("dirty", dirty);
  }

  function bindSettings() {
    document.addEventListener("input", (event) => {
      if (event.target.closest("#settings-form")) setSaveState(true);
    });
    document.addEventListener("change", (event) => {
      if (event.target.closest("#settings-form")) setSaveState(true);
    });
    $("settings-form").addEventListener("submit", async (event) => {
      event.preventDefault();
      try {
        await sendCommand({ type: "save_settings", settings: collectSettings() }, "设置已保存，后台配置立即生效");
        setSaveState(false);
      } catch (error) {
        toast(error.message, "error");
      }
    });
    $("settings-reload").addEventListener("click", () => {
      populateSettings(state.snapshot?.settings || {});
      toast("已重新读取客户端设置", "info");
    });
  }

  function bindActions() {
    $("show-client").addEventListener("click", async () => {
      try {
        await sendCommand({ type: "show_window" }, "已召唤客户端窗口");
      } catch (error) {
        toast(error.message, "error");
      }
    });
    $("hide-client").addEventListener("click", async () => {
      try {
        await sendCommand({ type: "hide_window" }, "客户端窗口已隐藏，进程仍在后台运行");
      } catch (error) {
        toast(error.message, "error");
      }
    });
    $("quit-client").addEventListener("click", () => $("quit-dialog").showModal());
    $("quit-cancel").addEventListener("click", () => $("quit-dialog").close());
    $("quit-confirm").addEventListener("click", async () => {
      if (state.quitChecking) return;
      state.quitChecking = true;
      $("quit-confirm").disabled = true;
      $("quit-dialog").close();
      toast("正在等待后台进程退出…", "info");
      try {
        await sendCommand({ type: "quit" });
      } catch (_) {
        // The process may close the socket before the response arrives.
      }
      const exited = await waitForProcessExit();
      $("quit-confirm").disabled = false;
      state.quitChecking = false;
      if (exited) {
        finishShutdown();
      } else {
        toast("未能确认后台进程退出，它可能仍在运行。请重试「彻底退出」。", "error");
      }
    });

    $("code-input").addEventListener("paste", (event) => {
      const text = event.clipboardData?.getData("text") || "";
      const pair = parsePairInput(text);
      if (!pair) return;
      event.preventDefault();
      $("code-input").value = pair.code;
      $("password-input").value = pair.password;
      toast("已自动填入会话码与密码", "success");
    });

    $("connect-form").addEventListener("submit", async (event) => {
      event.preventDefault();
      const code = $("code-input").value.trim();
      const password = $("password-input").value;
      if (!code || !password) {
        toast("请填写会话码与密码", "warning");
        return;
      }
      $("connect-hint").textContent = "正在发起加密连接…";
      $("connect-hint").classList.remove("error");
      try {
        await sendCommand({ type: "connect", code, password });
      } catch (error) {
        toast(error.message, "error");
      }
    });

    $("disconnect-button").addEventListener("click", () => quietCommand({ type: "disconnect" }));
    $("connect-cancel").addEventListener("click", () => quietCommand({ type: "disconnect" }));
    $("keyframe-button").addEventListener("click", () => quietCommand({ type: "request_keyframe" }));
    $("quality-select").addEventListener("change", async (event) => {
      const preset = QUALITY_PRESETS.find((option) => option.key === event.target.value);
      if (!preset) return;
      const settings = { ...(state.snapshot?.settings || {}), ...preset.values };
      try {
        await sendCommand({ type: "save_settings", settings }, `清晰度已切换为「${preset.label}」`);
        setSaveState(false);
      } catch (error) {
        toast(error.message, "error");
        event.target.value = "custom";
      }
    });
    $("monitor-select").addEventListener("change", (event) => {
      quietCommand({ type: "select_monitor", id: Number(event.target.value) });
    });

    $("share-start").addEventListener("click", async () => {
      // 被控端始终运行，无需手动启动
      toast("被控端始终运行中，关闭程序才会停止共享", "info");
    });
    $("share-regenerate").addEventListener("click", async () => {
      try { await sendCommand({ type: "share_regenerate" }, "已生成新会话码，被控端仍在运行"); } catch (error) { toast(error.message, "error"); }
    });
    $("copy-code").addEventListener("click", () => {
      const share = state.snapshot?.share || {};
      copyText(pairText(share.code || "", share.password || ""), "会话码与密码已复制");
    });
    $("copy-password").addEventListener("click", () => {
      const share = state.snapshot?.share || {};
      copyText(pairText(share.code || "", share.password || ""), "会话码与密码已复制");
    });
  }

  async function copyText(text, message) {
    if (!text) return;
    try {
      await navigator.clipboard.writeText(text);
      toast(message, "success");
    } catch (_) {
      const input = document.createElement("textarea");
      input.value = text;
      document.body.appendChild(input);
      input.select();
      document.execCommand("copy");
      input.remove();
      toast(message, "success");
    }
  }

  function bindCanvas() {
    const canvas = $("screen");

    canvas.addEventListener("pointermove", (event) => queuePointer(event));
    canvas.addEventListener("pointerdown", (event) => {
      canvas.focus();
      canvas.setPointerCapture(event.pointerId);
      sendMouseButton(event, "down");
      event.preventDefault();
    });
    canvas.addEventListener("pointerup", (event) => {
      sendMouseButton(event, "up");
      event.preventDefault();
    });
    canvas.addEventListener("contextmenu", (event) => event.preventDefault());
    canvas.addEventListener("wheel", (event) => {
      event.preventDefault();
      if (!isLive()) return;
      const vertical = event.deltaY === 0 ? 0 : event.deltaY > 0 ? -1 : 1;
      const horizontal = event.deltaX === 0 ? 0 : event.deltaX > 0 ? -1 : 1;
      if (vertical || horizontal) {
        queueInput({ type: "wheel", horizontal, vertical });
      }
    }, { passive: false });

    canvas.addEventListener("focus", () => { state.keyCapture = true; });
    canvas.addEventListener("blur", () => { state.keyCapture = false; });

    window.addEventListener("keydown", (event) => {
      if (!state.keyCapture || state.quitting || event.isComposing) return;
      event.preventDefault();
      event.stopPropagation();
      if (event.repeat) return;
      queueInput({ type: "key", action: "down", code: event.code });
    }, true);

    window.addEventListener("keyup", (event) => {
      if (!state.keyCapture || state.quitting) return;
      event.preventDefault();
      event.stopPropagation();
      queueInput({ type: "key", action: "up", code: event.code });
    }, true);

    window.addEventListener("paste", (event) => {
      if (!state.keyCapture) return;
      const text = event.clipboardData?.getData("text");
      if (text) {
        event.preventDefault();
        queueInput({ type: "text_input", text });
      }
    });
  }

  function queuePointer(event) {
    if (!isLive()) return;
    cancelAnimationFrame(state.pointerRaf);
    state.pointerRaf = requestAnimationFrame(() => {
      state.pointerRaf = 0;
      const position = pointerPosition(event);
      if (position) queueInput({ type: "pointer_move", ...position });
    });
  }

  function pointerPosition(event) {
    const rect = $("screen").getBoundingClientRect();
    if (!rect.width || !rect.height) return null;
    return {
      x: Math.min(1, Math.max(0, (event.clientX - rect.left) / rect.width)),
      y: Math.min(1, Math.max(0, (event.clientY - rect.top) / rect.height)),
    };
  }

  function sendMouseButton(event, action) {
    const names = { 0: "left", 1: "middle", 2: "right" };
    const button = names[event.button];
    if (!button) return;
    cancelAnimationFrame(state.pointerRaf);
    state.pointerRaf = 0;
    if (state.inputQueue.at(-1)?.type === "pointer_move") state.inputQueue.pop();
    queueInput({ type: "mouse_button", button, action, ...pointerPosition(event) });
  }

  function isLive() {
    return Boolean(state.snapshot?.controller?.live);
  }

  async function frameLoop() {
    const session = state.frameSession;
    if (state.quitting || session == null) return;
    const request = new AbortController();
    state.frameRequest = request;
    let delay = 0;
    try {
      const response = await api(`/api/frame?session_id=${session}&after=${state.lastFrameSeq}&wait=true`, { signal: request.signal });
      if (response.status === 200 && response.headers.get("x-frame-session-id") === String(session)) {
        const seq = response.headers.get("x-frame-seq");
        const blob = await response.blob();
        const bitmap = await createImageBitmap(blob);
        try {
          if (!request.signal.aborted && !state.quitting) {
            drawFrame(bitmap, seq, blob.size);
          }
        } finally {
          bitmap.close();
        }
      }
    } catch (_) {
      delay = 150;
    }
    if (state.frameRequest === request && !state.quitting) {
      state.frameRequest = null;
      if (delay) {
        state.frameTimer = window.setTimeout(frameLoop, delay);
      } else {
        frameLoop();
      }
    }
  }

  function drawFrame(bitmap, seq, bytes) {
    const canvas = $("screen");
    if (canvas.width !== bitmap.width || canvas.height !== bitmap.height) {
      canvas.width = bitmap.width;
      canvas.height = bitmap.height;
    }
    const context = canvas.getContext("2d", { alpha: false });
    context.drawImage(bitmap, 0, 0);
    state.lastFrameSeq = seq;
    $("canvas-empty").hidden = true;
    $("frame-meta").textContent = `${bitmap.width} × ${bitmap.height} · ${(state.snapshot?.controller?.fps || 0).toFixed(1)} fps`;
    $("frame-bytes").textContent = `视频 ${Math.round(bytes / 1024)} KiB`;
  }

  async function pollLoop() {
    if (state.quitting) return;
    try {
      const response = await api("/api/snapshot");
      if (!response.ok) throw new Error(`HTTP ${response.status}`);
      const snapshot = await response.json();
      applySnapshot(snapshot);
    } catch (error) {
      if (String(error.message).includes("访问令牌")) {
        setConnection("offline", "访问令牌无效");
        toast(error.message, "error");
        state.quitting = true;
        return;
      }
      setConnection("offline", "客户端进程未响应");
    }
    state.pollTimer = window.setTimeout(pollLoop, 700);
  }

  function boot() {
    initToken();
    bindNavigation();
    bindSettings();
    bindActions();
    bindCanvas();
    if (!state.token) {
      toast("缺少访问令牌，请从 Aurora Desk 客户端打开本页面", "warning");
    }
    pollLoop();
  }

  boot();
})();
