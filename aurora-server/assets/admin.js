"use strict";

(() => {
  const $ = (id) => document.getElementById(id);
  const HANDOFF_KEY = "aurora.admin.handoff";
  const state = {
    enabled: false,
    authenticated: false,
    passwordChangeRequired: false,
    sessions: [],
    lastError: "",
  };
  window.__auroraAdmin = state;

  let pollTimer = 0;
  let pollInFlight = false;

  function node(tag, className, text) {
    const element = document.createElement(tag);
    if (className) element.className = className;
    if (text !== undefined) element.textContent = text;
    return element;
  }

  function normalizeCode(value) {
    return String(value || "")
      .toUpperCase()
      .replace(/[^0-9A-Z]/g, "");
  }

  function formatCode(value) {
    const code = normalizeCode(value);
    return code.length === 9 ? `${code.slice(0, 3)}-${code.slice(3, 6)}-${code.slice(6)}` : code;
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

  function formatDuration(totalSeconds) {
    const seconds = Math.max(0, Math.floor(Number(totalSeconds) || 0));
    const days = Math.floor(seconds / 86400);
    const hours = Math.floor((seconds % 86400) / 3600);
    const minutes = Math.floor((seconds % 3600) / 60);
    const rest = seconds % 60;
    if (days > 0) return `${days} 天 ${hours} 小时`;
    if (hours > 0) return `${hours} 小时 ${minutes} 分`;
    if (minutes > 0) return `${minutes} 分 ${rest} 秒`;
    return `${rest} 秒`;
  }

  function setConn(text, mode) {
    $("conn-text").textContent = text;
    const pill = $("conn-pill");
    pill.classList.remove("online", "offline");
    if (mode) pill.classList.add(mode);
  }

  function setLoginError(message) {
    const error = $("login-error");
    error.textContent = message || "";
    error.hidden = !message;
  }

  function setRemoteHint(message, isError) {
    const hint = $("remote-hint");
    hint.textContent =
      message ||
      "密码只用于本地 Noise 握手；不会发送给 relay，也不会写入 URL。";
    hint.classList.toggle("error", Boolean(isError));
  }

  function setPasswordHint(message, isError) {
    const hint = $("password-hint");
    hint.textContent = message || "";
    hint.classList.toggle("error", Boolean(isError));
  }

  function togglePasswordPanel(show, message) {
    $("password-panel").hidden = !show;
    if (message !== undefined) {
      setPasswordHint(message, false);
    }
    if (show) {
      $("old-password").focus();
    }
  }

  function stopPolling() {
    if (pollTimer) clearInterval(pollTimer);
    pollTimer = 0;
  }

  function showLogin(message, disabled) {
    state.authenticated = false;
    state.passwordChangeRequired = false;
    stopPolling();
    $("login-view").hidden = false;
    $("admin-view").hidden = true;
    $("logout-button").hidden = true;
    $("change-password-toggle").hidden = true;
    $("password-panel").hidden = true;
    $("old-password").value = "";
    $("new-password").value = "";
    $("confirm-password").value = "";
    setPasswordHint("");
    $("login-form").hidden = Boolean(disabled);
    $("admin-disabled").hidden = !disabled;
    $("remote-password").value = "";
    setRemoteHint("");
    setLoginError(message || "");
    setConn(disabled ? "未配置" : "未登录", disabled ? "offline" : null);
  }

  function showAdmin() {
    state.authenticated = true;
    $("login-view").hidden = true;
    $("admin-view").hidden = false;
    $("logout-button").hidden = false;
    $("change-password-toggle").hidden = false;
    $("admin-password").value = "";
    setLoginError("");
    setConn("正在同步", null);
    if (state.passwordChangeRequired) {
      togglePasswordPanel(
        true,
        "当前正在使用默认初始密码 admin，建议立即修改管理员密码。",
      );
    } else {
      $("password-panel").hidden = true;
      setPasswordHint("");
    }
  }

  async function api(path, options = {}) {
    const response = await fetch(path, {
      cache: "no-store",
      credentials: "same-origin",
      ...options,
      headers: {
        ...(options.body ? { "content-type": "application/json" } : {}),
        ...(options.headers || {}),
      },
    });
    const text = await response.text();
    let body = null;
    if (text) {
      try {
        body = JSON.parse(text);
      } catch (_) {
        body = { error: text.slice(0, 200) };
      }
    }
    if (!response.ok) {
      const error = new Error(
        body && body.error ? body.error : `请求失败: HTTP ${response.status}`,
      );
      error.status = response.status;
      throw error;
    }
    return body;
  }

  function peerRow(label, peer, roleClass) {
    if (!peer) {
      const empty = node("div", "peer-row peer-row-empty");
      empty.append(
        node("span", `role-badge ${roleClass}`, label),
        node("span", "peer-meta", "未连接"),
      );
      return empty;
    }
    const row = node("div", "peer-row");
    row.append(
      node("span", `role-badge ${roleClass}`, label),
      node("span", "peer-ip", peer.ip),
      node("span", "peer-time", `已连接 ${formatDuration(peer.connected_secs)}`),
    );
    return row;
  }

  function selectSession(code) {
    $("remote-code").value = formatCode(code);
    $("remote-panel").scrollIntoView({ behavior: "smooth", block: "center" });
    $("remote-password").focus();
    setRemoteHint("已选择该会话，请输入被控端密码后开始控制。");
  }

  function sessionCard(session) {
    const card = node(
      "article",
      `session-card ${session.can_control ? "session-available" : ""}`,
    );
    const head = node("div", "session-head");
    const identity = node("div", "session-identity");
    identity.append(node("code", "session-code", formatCode(session.session_code)));
    const phase = session.phase === "connected" ? "已配对" : "等待控制端";
    identity.append(node("span", `tag ${session.can_control ? "tag-on" : ""}`, phase));
    head.append(identity);

    if (session.can_control) {
      const control = node("button", "secondary small", "接管此会话");
      control.type = "button";
      control.addEventListener("click", () => selectSession(session.session_code));
      head.append(control);
    }
    card.append(head);

    const meta = node(
      "p",
      "session-meta",
      `创建于 ${formatDuration(session.created_secs_ago)}前 · 空闲 ${formatDuration(session.idle_secs)}`,
    );
    card.append(meta);

    const peers = node("div", "peer-list");
    peers.append(
      peerRow("HOST", session.host, "host"),
      peerRow("CONTROLLER", session.controller, "controller"),
    );
    card.append(peers);
    return card;
  }

  function renderSessions(sessions) {
    const list = $("client-list");
    list.replaceChildren();
    state.sessions = sessions;
    let clients = 0;
    let available = 0;
    for (const session of sessions) {
      if (session.host) clients += 1;
      clients += session.clients ?? Number(Boolean(session.controller));
      if (session.can_control) available += 1;
      list.append(sessionCard(session));
    }
    if (!sessions.length) {
      list.append(node("p", "empty-state", "暂无在线客户端。"));
    }
    $("client-count").textContent = `${sessions.length} 个会话 · ${clients} 个客户端`;
    $("remote-tag").textContent = available ? `${available} 个会话可接管` : "等待输入";
    $("remote-tag").classList.toggle("tag-on", available > 0);
  }

  function updateLastActivity(value) {
    $("last-activity").textContent =
      value === null || value === undefined ? "暂无" : `${formatDuration(value)}前`;
  }

  function renderOverview(overview) {
    const status = overview.status || {};
    $("service").textContent = status.service || "—";
    $("version").textContent = status.version || "—";
    $("protocol").textContent = `v${status.protocol}`;
    $("uptime").textContent = formatDuration(status.uptime_secs);
    $("rooms").textContent = `${status.rooms} / ${status.max_rooms}`;
    $("peers").textContent = `${status.hosts} / ${status.controllers}`;
    updateLastActivity(status.last_activity_secs);

    const p2p = status.p2p || {};
    $("p2p-tag").textContent = p2p.enabled ? "已启用" : "未启用";
    $("p2p-tag").classList.toggle("tag-on", Boolean(p2p.enabled));
    $("p2p-rooms").textContent = p2p.rooms ?? "—";
    $("p2p-max-rooms").textContent = p2p.max_rooms ?? "—";
    $("p2p-probes").textContent = p2p.probes ?? "—";
    $("p2p-rejected").textContent = p2p.rejected ?? "—";
    $("p2p-rate-limited").textContent = p2p.rate_limited ?? "—";

    renderSessions(Array.isArray(overview.sessions) ? overview.sessions : []);
    setConn("实时", "online");
  }

  async function refreshOverview() {
    if (!state.authenticated || pollInFlight) return;
    pollInFlight = true;
    try {
      renderOverview(await api("/api/admin/overview"));
    } catch (error) {
      if (error.status === 401) {
        showLogin("登录已过期，请重新登录。");
      } else {
        setConn("连接中断", "offline");
        state.lastError = error.message;
      }
    } finally {
      pollInFlight = false;
    }
  }

  async function enterAdmin() {
    showAdmin();
    await refreshOverview();
    if (!state.authenticated) return;
    stopPolling();
    pollTimer = setInterval(refreshOverview, 3000);
  }

  async function checkSession() {
    try {
      const session = await api("/api/admin/session");
      state.enabled = Boolean(session.enabled);
      if (!session.enabled) {
        showLogin("", true);
        return;
      }
      if (session.authenticated) {
        state.passwordChangeRequired = Boolean(session.password_change_required);
        await enterAdmin();
      } else {
        state.passwordChangeRequired = false;
        showLogin("");
      }
    } catch (error) {
      showLogin(error.message);
    }
  }

  async function login(event) {
    event.preventDefault();
    const button = $("login-button");
    const username = $("admin-username").value;
    const password = $("admin-password").value;
    if (!username || !password) {
      setLoginError("请输入管理员账号和密码。");
      return;
    }
    button.disabled = true;
    button.textContent = "正在验证…";
    setLoginError("");
    try {
      const result = await api("/api/admin/login", {
        method: "POST",
        body: JSON.stringify({ username, password }),
      });
      state.passwordChangeRequired = Boolean(result && result.password_change_required);
      $("admin-password").value = "";
      await enterAdmin();
    } catch (error) {
      setLoginError(error.message);
      if (error.status === 503) {
        $("login-form").hidden = true;
        $("admin-disabled").hidden = false;
      }
    } finally {
      button.disabled = false;
      button.textContent = "登录控制台";
    }
  }

  async function logout() {
    try {
      await api("/api/admin/logout", { method: "POST" });
    } catch (_) {}
    showLogin("已退出登录。");
  }

  async function changePassword(event) {
    event.preventDefault();
    const oldPassword = $("old-password").value;
    const newPassword = $("new-password").value;
    const confirmPassword = $("confirm-password").value;
    const newLen = Array.from(newPassword).length;
    if (!oldPassword) {
      setPasswordHint("请输入原密码。", true);
      $("old-password").focus();
      return;
    }
    if (newLen < 1 || newLen > 128) {
      setPasswordHint("新密码长度必须为 1–128 个字符。", true);
      $("new-password").focus();
      return;
    }
    if (newPassword !== confirmPassword) {
      setPasswordHint("两次输入的新密码不一致。", true);
      $("confirm-password").focus();
      return;
    }
    const button = $("password-submit");
    button.disabled = true;
    button.textContent = "正在保存…";
    try {
      await api("/api/admin/change-password", {
        method: "POST",
        body: JSON.stringify({
          old_password: oldPassword,
          new_password: newPassword,
        }),
      });
      state.passwordChangeRequired = false;
      $("old-password").value = "";
      $("new-password").value = "";
      $("confirm-password").value = "";
      setPasswordHint("管理员密码已修改并保存。", false);
    } catch (error) {
      setPasswordHint(error.message, true);
    } finally {
      button.disabled = false;
      button.textContent = "保存新密码";
    }
  }

  function handleRemoteCodePaste(event) {
    const text = event.clipboardData?.getData("text") || "";
    const pair = parseSharePair(text);
    if (!pair) return;
    event.preventDefault();
    $("remote-code").value = formatCode(pair.code);
    $("remote-password").value = pair.password;
    setRemoteHint(
      pair.password ? "已自动识别会话码与密码。" : "已自动识别会话码（无密码）。",
      false,
    );
  }

  function startRemoteControl(event) {
    event.preventDefault();
    let rawCode = $("remote-code").value;
    let password = $("remote-password").value;
    if (!password) {
      const pair = parseSharePair(rawCode);
      if (pair) {
        rawCode = pair.code;
        password = pair.password;
        $("remote-code").value = formatCode(pair.code);
        $("remote-password").value = pair.password;
      }
    }
    const code = normalizeCode(rawCode);
    if (code.length !== 9) {
      setRemoteHint("会话码应为 9 位字母数字。", true);
      $("remote-code").focus();
      return;
    }
    try {
      sessionStorage.setItem(
        HANDOFF_KEY,
        JSON.stringify({ code, password, createdAt: Date.now() }),
      );
    } catch (_) {
      setRemoteHint("浏览器无法暂存一次性凭据，请检查站点存储权限。", true);
      return;
    }
    $("remote-code").value = formatCode(code);
    $("remote-password").value = "";
    setRemoteHint("正在打开浏览器控制器…");
    window.location.assign(`/app?code=${encodeURIComponent(code)}&autoconnect=1`);
  }

  function tickClock() {
    $("clock").textContent = new Date().toLocaleTimeString();
  }

  function boot() {
    $("login-form").addEventListener("submit", login);
    $("logout-button").addEventListener("click", logout);
    $("change-password-toggle").addEventListener("click", () => {
      const panel = $("password-panel");
      togglePasswordPanel(panel.hidden, panel.hidden ? "" : undefined);
    });
    $("password-cancel").addEventListener("click", () => togglePasswordPanel(false));
    $("password-form").addEventListener("submit", changePassword);
    $("remote-code").addEventListener("paste", handleRemoteCodePaste);
    $("remote-form").addEventListener("submit", startRemoteControl);
    $("admin-username").addEventListener("input", () => setLoginError(""));
    $("admin-password").addEventListener("input", () => setLoginError(""));
    $("remote-code").addEventListener("input", () => setRemoteHint(""));
    $("remote-password").addEventListener("input", () => setRemoteHint(""));
    tickClock();
    setInterval(tickClock, 1000);
    checkSession();
  }

  window.addEventListener("pageshow", (event) => {
    if (event.persisted && state.authenticated) refreshOverview();
  });

  if (document.readyState === "loading") {
    document.addEventListener("DOMContentLoaded", boot);
  } else {
    boot();
  }
})();
