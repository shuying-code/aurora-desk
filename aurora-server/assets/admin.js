"use strict"; // 启用严格模式

(() => { // 执行语句
  const $ = (id) => document.getElementById(id); // 声明常量 $
  const HANDOFF_KEY = "aurora.admin.handoff"; // 声明常量 HANDOFF_KEY
  const state = { // 声明常量 state
    enabled: false, // 执行语句
    authenticated: false, // 执行语句
    passwordChangeRequired: false, // 执行语句
    sessions: [], // 执行语句
    lastError: "", // 执行语句
  }; // 结束代码块
  window.__auroraAdmin = state; // 赋值 window.__auroraAdmin

  let pollTimer = 0; // 声明变量 pollTimer
  let pollInFlight = false; // 声明变量 pollInFlight

  function node(tag, className, text) { // 定义函数 node
    const element = document.createElement(tag); // 声明常量 element
    if (className) element.className = className; // 条件判断
    if (text !== undefined) element.textContent = text; // 条件判断
    return element; // 返回结果
  } // 结束代码块

  function normalizeCode(value) { // 定义函数 normalizeCode
    return String(value || "") // 返回结果
      .toUpperCase() // 执行语句
      .replace(/[^0-9A-Z]/g, ""); // 执行语句
  } // 结束代码块

  function formatCode(value) { // 定义函数 formatCode
    const code = normalizeCode(value); // 声明常量 code
    return code.length === 9 ? `${code.slice(0, 3)}-${code.slice(3, 6)}-${code.slice(6)}` : code; // 返回结果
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

  function formatDuration(totalSeconds) { // 定义函数 formatDuration
    const seconds = Math.max(0, Math.floor(Number(totalSeconds) || 0)); // 声明常量 seconds
    const days = Math.floor(seconds / 86400); // 声明常量 days
    const hours = Math.floor((seconds % 86400) / 3600); // 声明常量 hours
    const minutes = Math.floor((seconds % 3600) / 60); // 声明常量 minutes
    const rest = seconds % 60; // 声明常量 rest
    if (days > 0) return `${days} 天 ${hours} 小时`; // 条件判断
    if (hours > 0) return `${hours} 小时 ${minutes} 分`; // 条件判断
    if (minutes > 0) return `${minutes} 分 ${rest} 秒`; // 条件判断
    return `${rest} 秒`; // 返回结果
  } // 结束代码块

  function setConn(text, mode) { // 定义函数 setConn
    $("conn-text").textContent = text; // 赋值 $("conn-text").textCo...
    const pill = $("conn-pill"); // 声明常量 pill
    pill.classList.remove("online", "offline"); // 执行语句
    if (mode) pill.classList.add(mode); // 条件判断
  } // 结束代码块

  function setLoginError(message) { // 定义函数 setLoginError
    const error = $("login-error"); // 声明常量 error
    error.textContent = message || ""; // 赋值 error.textContent
    error.hidden = !message; // 赋值 error.hidden
  } // 结束代码块

  function setRemoteHint(message, isError) { // 定义函数 setRemoteHint
    const hint = $("remote-hint"); // 声明常量 hint
    hint.textContent = // 执行语句
      message || // 执行语句
      "密码只用于本地 Noise 握手；不会发送给 relay，也不会写入 URL。"; // 执行语句
    hint.classList.toggle("error", Boolean(isError)); // 执行语句
  } // 结束代码块

  function setPasswordHint(message, isError) { // 定义函数 setPasswordHint
    const hint = $("password-hint"); // 声明常量 hint
    hint.textContent = message || ""; // 赋值 hint.textContent
    hint.classList.toggle("error", Boolean(isError)); // 执行语句
  } // 结束代码块

  function togglePasswordPanel(show, message) { // 定义函数 togglePasswordPanel
    $("password-panel").hidden = !show; // 赋值 $("password-panel").h...
    if (message !== undefined) { // 条件判断
      setPasswordHint(message, false); // 调用 setPasswordHint
    } // 结束代码块
    if (show) { // 条件判断
      $("old-password").focus(); // 调用 $
    } // 结束代码块
  } // 结束代码块

  function stopPolling() { // 定义函数 stopPolling
    if (pollTimer) clearInterval(pollTimer); // 条件判断
    pollTimer = 0; // 赋值 pollTimer
  } // 结束代码块

  function showLogin(message, disabled) { // 定义函数 showLogin
    state.authenticated = false; // 赋值 state.authenticated
    state.passwordChangeRequired = false; // 赋值 state.passwordChangeR...
    stopPolling(); // 调用 stopPolling
    $("login-view").hidden = false; // 赋值 $("login-view").hidden
    $("admin-view").hidden = true; // 赋值 $("admin-view").hidden
    $("logout-button").hidden = true; // 赋值 $("logout-button").hi...
    $("change-password-toggle").hidden = true; // 赋值 $("change-password-to...
    $("password-panel").hidden = true; // 赋值 $("password-panel").h...
    $("old-password").value = ""; // 赋值 $("old-password").value
    $("new-password").value = ""; // 赋值 $("new-password").value
    $("confirm-password").value = ""; // 赋值 $("confirm-password")...
    setPasswordHint(""); // 调用 setPasswordHint
    $("login-form").hidden = Boolean(disabled); // 赋值 $("login-form").hidden
    $("admin-disabled").hidden = !disabled; // 赋值 $("admin-disabled").h...
    $("remote-password").value = ""; // 赋值 $("remote-password")....
    setRemoteHint(""); // 调用 setRemoteHint
    setLoginError(message || ""); // 调用 setLoginError
    setConn(disabled ? "未配置" : "未登录", disabled ? "offline" : null); // 调用 setConn
  } // 结束代码块

  function showAdmin() { // 定义函数 showAdmin
    state.authenticated = true; // 赋值 state.authenticated
    $("login-view").hidden = true; // 赋值 $("login-view").hidden
    $("admin-view").hidden = false; // 赋值 $("admin-view").hidden
    $("logout-button").hidden = false; // 赋值 $("logout-button").hi...
    $("change-password-toggle").hidden = false; // 赋值 $("change-password-to...
    $("admin-password").value = ""; // 赋值 $("admin-password").v...
    setLoginError(""); // 调用 setLoginError
    setConn("正在同步", null); // 调用 setConn
    if (state.passwordChangeRequired) { // 条件判断
      togglePasswordPanel( // 调用 togglePasswordPanel
        true, // 执行语句
        "当前正在使用默认初始密码 admin，建议立即修改管理员密码。", // 执行语句
      ); // 执行语句
    } else { // 否则分支
      $("password-panel").hidden = true; // 赋值 $("password-panel").h...
      setPasswordHint(""); // 调用 setPasswordHint
    } // 结束代码块
  } // 结束代码块

  async function api(path, options = {}) { // 定义函数 api
    const response = await fetch(path, { // 声明常量 response
      cache: "no-store", // 执行语句
      credentials: "same-origin", // 执行语句
      ...options, // 执行语句
      headers: { // 执行语句
        ...(options.body ? { "content-type": "application/json" } : {}), // 执行语句
        ...(options.headers || {}), // 执行语句
      }, // 结束代码块
    }); // 结束代码块
    const text = await response.text(); // 声明常量 text
    let body = null; // 声明变量 body
    if (text) { // 条件判断
      try { // 异常捕获块
        body = JSON.parse(text); // 赋值 body
      } catch (_) { // 捕获并处理异常
        body = { error: text.slice(0, 200) }; // 赋值 body
      } // 结束代码块
    } // 结束代码块
    if (!response.ok) { // 条件判断
      const error = new Error( // 声明常量 error
        body && body.error ? body.error : `请求失败: HTTP ${response.status}`, // 执行语句
      ); // 执行语句
      error.status = response.status; // 赋值 error.status
      throw error; // 抛出异常
    } // 结束代码块
    return body; // 返回结果
  } // 结束代码块

  function peerRow(label, peer, roleClass) { // 定义函数 peerRow
    if (!peer) { // 条件判断
      const empty = node("div", "peer-row peer-row-empty"); // 声明常量 empty
      empty.append( // 执行语句
        node("span", `role-badge ${roleClass}`, label), // 调用 node
        node("span", "peer-meta", "未连接"), // 调用 node
      ); // 执行语句
      return empty; // 返回结果
    } // 结束代码块
    const row = node("div", "peer-row"); // 声明常量 row
    row.append( // 执行语句
      node("span", `role-badge ${roleClass}`, label), // 调用 node
      node("span", "peer-ip", peer.ip), // 调用 node
      node("span", "peer-time", `已连接 ${formatDuration(peer.connected_secs)}`), // 调用 node
    ); // 执行语句
    return row; // 返回结果
  } // 结束代码块

  function selectSession(code) { // 定义函数 selectSession
    $("remote-code").value = formatCode(code); // 赋值 $("remote-code").value
    $("remote-panel").scrollIntoView({ behavior: "smooth", block: "center" }); // 调用 $
    $("remote-password").focus(); // 调用 $
    setRemoteHint("已选择该会话，请输入被控端密码后开始控制。"); // 调用 setRemoteHint
  } // 结束代码块

  function sessionCard(session) { // 定义函数 sessionCard
    const card = node( // 声明常量 card
      "article", // 执行语句
      `session-card ${session.can_control ? "session-available" : ""}`, // 执行语句
    ); // 执行语句
    const head = node("div", "session-head"); // 声明常量 head
    const identity = node("div", "session-identity"); // 声明常量 identity
    identity.append(node("code", "session-code", formatCode(session.session_code))); // 执行语句
    const phase = session.phase === "connected" ? "已配对" : "等待控制端"; // 声明常量 phase
    identity.append(node("span", `tag ${session.can_control ? "tag-on" : ""}`, phase)); // 执行语句
    head.append(identity); // 执行语句

    if (session.can_control) { // 条件判断
      const control = node("button", "secondary small", "接管此会话"); // 声明常量 control
      control.type = "button"; // 赋值 control.type
      control.addEventListener("click", () => selectSession(session.session_code)); // 执行语句
      head.append(control); // 执行语句
    } // 结束代码块
    card.append(head); // 执行语句

    const meta = node( // 声明常量 meta
      "p", // 执行语句
      "session-meta", // 执行语句
      `创建于 ${formatDuration(session.created_secs_ago)}前 · 空闲 ${formatDuration(session.idle_secs)}`, // 执行语句
    ); // 执行语句
    card.append(meta); // 执行语句

    const peers = node("div", "peer-list"); // 声明常量 peers
    peers.append( // 执行语句
      peerRow("HOST", session.host, "host"), // 调用 peerRow
      peerRow("CONTROLLER", session.controller, "controller"), // 调用 peerRow
    ); // 执行语句
    card.append(peers); // 执行语句
    return card; // 返回结果
  } // 结束代码块

  function renderSessions(sessions) { // 定义函数 renderSessions
    const list = $("client-list"); // 声明常量 list
    list.replaceChildren(); // 执行语句
    state.sessions = sessions; // 赋值 state.sessions
    let clients = 0; // 声明变量 clients
    let available = 0; // 声明变量 available
    for (const session of sessions) { // 遍历循环
      if (session.host) clients += 1; // 条件判断
      clients += session.clients ?? Number(Boolean(session.controller)); // 执行语句
      if (session.can_control) available += 1; // 条件判断
      list.append(sessionCard(session)); // 执行语句
    } // 结束代码块
    if (!sessions.length) { // 条件判断
      list.append(node("p", "empty-state", "暂无在线客户端。")); // 执行语句
    } // 结束代码块
    $("client-count").textContent = `${sessions.length} 个会话 · ${clients} 个客户端`; // 赋值 $("client-count").tex...
    $("remote-tag").textContent = available ? `${available} 个会话可接管` : "等待输入"; // 赋值 $("remote-tag").textC...
    $("remote-tag").classList.toggle("tag-on", available > 0); // 调用 $
  } // 结束代码块

  function updateLastActivity(value) { // 定义函数 updateLastActivity
    $("last-activity").textContent = // 调用 $
      value === null || value === undefined ? "暂无" : `${formatDuration(value)}前`; // 执行语句
  } // 结束代码块

  function renderOverview(overview) { // 定义函数 renderOverview
    const status = overview.status || {}; // 声明常量 status
    $("service").textContent = status.service || "—"; // 赋值 $("service").textContent
    $("version").textContent = status.version || "—"; // 赋值 $("version").textContent
    $("protocol").textContent = `v${status.protocol}`; // 赋值 $("protocol").textCon...
    $("uptime").textContent = formatDuration(status.uptime_secs); // 赋值 $("uptime").textContent
    $("rooms").textContent = `${status.rooms} / ${status.max_rooms}`; // 赋值 $("rooms").textContent
    $("peers").textContent = `${status.hosts} / ${status.controllers}`; // 赋值 $("peers").textContent
    updateLastActivity(status.last_activity_secs); // 调用 updateLastActivity

    const p2p = status.p2p || {}; // 声明常量 p2p
    $("p2p-tag").textContent = p2p.enabled ? "已启用" : "未启用"; // 赋值 $("p2p-tag").textContent
    $("p2p-tag").classList.toggle("tag-on", Boolean(p2p.enabled)); // 调用 $
    $("p2p-rooms").textContent = p2p.rooms ?? "—"; // 赋值 $("p2p-rooms").textCo...
    $("p2p-max-rooms").textContent = p2p.max_rooms ?? "—"; // 赋值 $("p2p-max-rooms").te...
    $("p2p-probes").textContent = p2p.probes ?? "—"; // 赋值 $("p2p-probes").textC...
    $("p2p-rejected").textContent = p2p.rejected ?? "—"; // 赋值 $("p2p-rejected").tex...
    $("p2p-rate-limited").textContent = p2p.rate_limited ?? "—"; // 赋值 $("p2p-rate-limited")...

    renderSessions(Array.isArray(overview.sessions) ? overview.sessions : []); // 调用 renderSessions
    setConn("实时", "online"); // 调用 setConn
  } // 结束代码块

  async function refreshOverview() { // 定义函数 refreshOverview
    if (!state.authenticated || pollInFlight) return; // 条件判断
    pollInFlight = true; // 赋值 pollInFlight
    try { // 异常捕获块
      renderOverview(await api("/api/admin/overview")); // 调用 renderOverview
    } catch (error) { // 捕获并处理异常
      if (error.status === 401) { // 条件判断
        showLogin("登录已过期，请重新登录。"); // 调用 showLogin
      } else { // 否则分支
        setConn("连接中断", "offline"); // 调用 setConn
        state.lastError = error.message; // 赋值 state.lastError
      } // 结束代码块
    } finally { // 最终清理逻辑
      pollInFlight = false; // 赋值 pollInFlight
    } // 结束代码块
  } // 结束代码块

  async function enterAdmin() { // 定义函数 enterAdmin
    showAdmin(); // 调用 showAdmin
    await refreshOverview(); // 执行语句
    if (!state.authenticated) return; // 条件判断
    stopPolling(); // 调用 stopPolling
    pollTimer = setInterval(refreshOverview, 3000); // 赋值 pollTimer
  } // 结束代码块

  async function checkSession() { // 定义函数 checkSession
    try { // 异常捕获块
      const session = await api("/api/admin/session"); // 声明常量 session
      state.enabled = Boolean(session.enabled); // 赋值 state.enabled
      if (!session.enabled) { // 条件判断
        showLogin("", true); // 调用 showLogin
        return; // 返回结果
      } // 结束代码块
      if (session.authenticated) { // 条件判断
        state.passwordChangeRequired = Boolean(session.password_change_required); // 赋值 state.passwordChangeR...
        await enterAdmin(); // 执行语句
      } else { // 否则分支
        state.passwordChangeRequired = false; // 赋值 state.passwordChangeR...
        showLogin(""); // 调用 showLogin
      } // 结束代码块
    } catch (error) { // 捕获并处理异常
      showLogin(error.message); // 调用 showLogin
    } // 结束代码块
  } // 结束代码块

  async function login(event) { // 定义函数 login
    event.preventDefault(); // 执行语句
    const button = $("login-button"); // 声明常量 button
    const username = $("admin-username").value; // 声明常量 username
    const password = $("admin-password").value; // 声明常量 password
    if (!username || !password) { // 条件判断
      setLoginError("请输入管理员账号和密码。"); // 调用 setLoginError
      return; // 返回结果
    } // 结束代码块
    button.disabled = true; // 赋值 button.disabled
    button.textContent = "正在验证…"; // 赋值 button.textContent
    setLoginError(""); // 调用 setLoginError
    try { // 异常捕获块
      const result = await api("/api/admin/login", { // 声明常量 result
        method: "POST", // 执行语句
        body: JSON.stringify({ username, password }), // 执行语句
      }); // 结束代码块
      state.passwordChangeRequired = Boolean(result && result.password_change_required); // 赋值 state.passwordChangeR...
      $("admin-password").value = ""; // 赋值 $("admin-password").v...
      await enterAdmin(); // 执行语句
    } catch (error) { // 捕获并处理异常
      setLoginError(error.message); // 调用 setLoginError
      if (error.status === 503) { // 条件判断
        $("login-form").hidden = true; // 赋值 $("login-form").hidden
        $("admin-disabled").hidden = false; // 赋值 $("admin-disabled").h...
      } // 结束代码块
    } finally { // 最终清理逻辑
      button.disabled = false; // 赋值 button.disabled
      button.textContent = "登录控制台"; // 赋值 button.textContent
    } // 结束代码块
  } // 结束代码块

  async function logout() { // 定义函数 logout
    try { // 异常捕获块
      await api("/api/admin/logout", { method: "POST" }); // 执行语句
    } catch (_) {} // 捕获并处理异常
    showLogin("已退出登录。"); // 调用 showLogin
  } // 结束代码块

  async function changePassword(event) { // 定义函数 changePassword
    event.preventDefault(); // 执行语句
    const oldPassword = $("old-password").value; // 声明常量 oldPassword
    const newPassword = $("new-password").value; // 声明常量 newPassword
    const confirmPassword = $("confirm-password").value; // 声明常量 confirmPassword
    const newLen = Array.from(newPassword).length; // 声明常量 newLen
    if (!oldPassword) { // 条件判断
      setPasswordHint("请输入原密码。", true); // 调用 setPasswordHint
      $("old-password").focus(); // 调用 $
      return; // 返回结果
    } // 结束代码块
    if (newLen < 1 || newLen > 128) { // 条件判断
      setPasswordHint("新密码长度必须为 1–128 个字符。", true); // 调用 setPasswordHint
      $("new-password").focus(); // 调用 $
      return; // 返回结果
    } // 结束代码块
    if (newPassword !== confirmPassword) { // 条件判断
      setPasswordHint("两次输入的新密码不一致。", true); // 调用 setPasswordHint
      $("confirm-password").focus(); // 调用 $
      return; // 返回结果
    } // 结束代码块
    const button = $("password-submit"); // 声明常量 button
    button.disabled = true; // 赋值 button.disabled
    button.textContent = "正在保存…"; // 赋值 button.textContent
    try { // 异常捕获块
      await api("/api/admin/change-password", { // 执行语句
        method: "POST", // 执行语句
        body: JSON.stringify({ // 执行语句
          old_password: oldPassword, // 执行语句
          new_password: newPassword, // 执行语句
        }), // 执行语句
      }); // 结束代码块
      state.passwordChangeRequired = false; // 赋值 state.passwordChangeR...
      $("old-password").value = ""; // 赋值 $("old-password").value
      $("new-password").value = ""; // 赋值 $("new-password").value
      $("confirm-password").value = ""; // 赋值 $("confirm-password")...
      setPasswordHint("管理员密码已修改并保存。", false); // 调用 setPasswordHint
    } catch (error) { // 捕获并处理异常
      setPasswordHint(error.message, true); // 调用 setPasswordHint
    } finally { // 最终清理逻辑
      button.disabled = false; // 赋值 button.disabled
      button.textContent = "保存新密码"; // 赋值 button.textContent
    } // 结束代码块
  } // 结束代码块

  function handleRemoteCodePaste(event) { // 定义函数 handleRemoteCodePaste
    const text = event.clipboardData?.getData("text") || ""; // 声明常量 text
    const pair = parseSharePair(text); // 声明常量 pair
    if (!pair) return; // 条件判断
    event.preventDefault(); // 执行语句
    $("remote-code").value = formatCode(pair.code); // 赋值 $("remote-code").value
    $("remote-password").value = pair.password; // 赋值 $("remote-password")....
    setRemoteHint( // 调用 setRemoteHint
      pair.password ? "已自动识别会话码与密码。" : "已自动识别会话码（无密码）。", // 执行语句
      false, // 执行语句
    ); // 执行语句
  } // 结束代码块

  function startRemoteControl(event) { // 定义函数 startRemoteControl
    event.preventDefault(); // 执行语句
    let rawCode = $("remote-code").value; // 声明变量 rawCode
    let password = $("remote-password").value; // 声明变量 password
    if (!password) { // 条件判断
      const pair = parseSharePair(rawCode); // 声明常量 pair
      if (pair) { // 条件判断
        rawCode = pair.code; // 赋值 rawCode
        password = pair.password; // 赋值 password
        $("remote-code").value = formatCode(pair.code); // 赋值 $("remote-code").value
        $("remote-password").value = pair.password; // 赋值 $("remote-password")....
      } // 结束代码块
    } // 结束代码块
    const code = normalizeCode(rawCode); // 声明常量 code
    if (code.length !== 9) { // 条件判断
      setRemoteHint("会话码应为 9 位字母数字。", true); // 调用 setRemoteHint
      $("remote-code").focus(); // 调用 $
      return; // 返回结果
    } // 结束代码块
    try { // 异常捕获块
      sessionStorage.setItem( // 执行语句
        HANDOFF_KEY, // 执行语句
        JSON.stringify({ code, password, createdAt: Date.now() }), // 执行语句
      ); // 执行语句
    } catch (_) { // 捕获并处理异常
      setRemoteHint("浏览器无法暂存一次性凭据，请检查站点存储权限。", true); // 调用 setRemoteHint
      return; // 返回结果
    } // 结束代码块
    $("remote-code").value = formatCode(code); // 赋值 $("remote-code").value
    $("remote-password").value = ""; // 赋值 $("remote-password")....
    setRemoteHint("正在打开浏览器控制器…"); // 调用 setRemoteHint
    window.location.assign(`/app?code=${encodeURIComponent(code)}&autoconnect=1`); // 执行语句
  } // 结束代码块

  function tickClock() { // 定义函数 tickClock
    $("clock").textContent = new Date().toLocaleTimeString(); // 赋值 $("clock").textContent
  } // 结束代码块

  function boot() { // 定义函数 boot
    $("login-form").addEventListener("submit", login); // 调用 $
    $("logout-button").addEventListener("click", logout); // 调用 $
    $("change-password-toggle").addEventListener("click", () => { // 调用 $
      const panel = $("password-panel"); // 声明常量 panel
      togglePasswordPanel(panel.hidden, panel.hidden ? "" : undefined); // 调用 togglePasswordPanel
    }); // 结束代码块
    $("password-cancel").addEventListener("click", () => togglePasswordPanel(false)); // 调用 $
    $("password-form").addEventListener("submit", changePassword); // 调用 $
    $("remote-code").addEventListener("paste", handleRemoteCodePaste); // 调用 $
    $("remote-form").addEventListener("submit", startRemoteControl); // 调用 $
    $("admin-username").addEventListener("input", () => setLoginError("")); // 调用 $
    $("admin-password").addEventListener("input", () => setLoginError("")); // 调用 $
    $("remote-code").addEventListener("input", () => setRemoteHint("")); // 调用 $
    $("remote-password").addEventListener("input", () => setRemoteHint("")); // 调用 $
    tickClock(); // 调用 tickClock
    setInterval(tickClock, 1000); // 调用 setInterval
    checkSession(); // 调用 checkSession
  } // 结束代码块

  window.addEventListener("pageshow", (event) => { // 执行语句
    if (event.persisted && state.authenticated) refreshOverview(); // 条件判断
  }); // 结束代码块

  if (document.readyState === "loading") { // 条件判断
    document.addEventListener("DOMContentLoaded", boot); // 执行语句
  } else { // 否则分支
    boot(); // 调用 boot
  } // 结束代码块
})(); // 执行语句
