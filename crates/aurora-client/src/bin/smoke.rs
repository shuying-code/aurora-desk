use std::{
    path::PathBuf,
    process::ExitCode,
    time::{Duration, Instant},
};

use aurora_client::{
    ControllerCommand, ControllerConfig, ControllerEvent, ControllerSession, ControllerStatus,
    TransportStats,
};
use aurora_proto::{KeyEvent, MouseButton, MouseEventKind};

#[cfg(windows)]
fn cursor_position() -> Result<(i32, i32), String> {
    use windows_sys::Win32::Foundation::POINT;
    use windows_sys::Win32::UI::WindowsAndMessaging::GetCursorPos;

    let mut point = POINT { x: 0, y: 0 };
    let ok = unsafe { GetCursorPos(&mut point) };
    if ok == 0 {
        return Err("GetCursorPos 调用失败".into());
    }
    Ok((point.x, point.y))
}

#[cfg(windows)]
fn key_is_down(vk: i32) -> bool {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::GetAsyncKeyState;
    ((unsafe { GetAsyncKeyState(vk) } as u16) & 0x8000) != 0
}

#[derive(Debug)]
struct Args {
    relay: String,
    code: String,
    password: String,
    output: PathBuf,
    timeout: Duration,
    reconnect: bool,
    marker: Option<PathBuf>,
    quality: u8,
    max_width: u32,
    p2p: Option<String>,
    require_p2p: bool,
}

impl Args {
    fn parse() -> Result<Self, String> {
        let mut relay = std::env::var("AURORA_RELAY")
            .unwrap_or_else(|_| format!("ws://127.0.0.1:{}", aurora_proto::DEFAULT_PORT));
        let mut code = std::env::var("AURORA_CODE").unwrap_or_default();
        let mut password = std::env::var("AURORA_PASSWORD").unwrap_or_default();
        let mut output = std::env::var_os("AURORA_SMOKE_OUTPUT")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("aurora-smoke-frame.png"));
        let mut timeout = Duration::from_secs(30);
        let mut reconnect = false;
        let mut marker = None;
        let mut quality = 72_u8;
        let mut max_width = 1280_u32;
        let mut p2p = std::env::var("AURORA_P2P").ok();
        let mut require_p2p = std::env::var_os("AURORA_REQUIRE_P2P").is_some();

        let mut args = std::env::args().skip(1);
        while let Some(arg) = args.next() {
            let mut value = |name: &str| args.next().ok_or_else(|| format!("{name} 缺少参数值"));
            match arg.as_str() {
                "--relay" => relay = value("--relay")?,
                "--code" => code = value("--code")?,
                "--password" => password = value("--password")?,
                "--output" => output = PathBuf::from(value("--output")?),
                "--reconnect" => reconnect = true,
                "--marker" => marker = Some(PathBuf::from(value("--marker")?)),
                "--quality" => {
                    quality = value("--quality")?
                        .parse::<u8>()
                        .map_err(|_| "--quality 必须是 20-95 的整数".to_string())?
                        .clamp(20, 95);
                }
                "--max-width" => {
                    max_width = value("--max-width")?
                        .parse::<u32>()
                        .map_err(|_| "--max-width 必须是整数".to_string())?
                        .max(320);
                }
                "--p2p" => p2p = Some(value("--p2p")?),
                "--require-p2p" => require_p2p = true,
                "--timeout" => {
                    let secs = value("--timeout")?
                        .parse::<u64>()
                        .map_err(|_| "--timeout 必须是秒数".to_string())?;
                    timeout = Duration::from_secs(secs.max(1));
                }
                "-h" | "--help" => {
                    println!(
                        "aurora-smoke --relay URL --code CODE [--password PASSWORD] \
                         [--output FILE] [--timeout SECS] [--reconnect] [--marker FILE] \
                         [--quality 20-95] [--max-width PX] [--p2p IP:PORT] [--require-p2p]\n\
                         也可通过 AURORA_RELAY / AURORA_CODE / AURORA_PASSWORD / AURORA_P2P / \
                         AURORA_REQUIRE_P2P / AURORA_SMOKE_OUTPUT 提供参数。"
                    );
                    std::process::exit(0);
                }
                other => return Err(format!("未知参数: {other}")),
            }
        }
        if code.trim().is_empty() {
            return Err("缺少 --code 或 AURORA_CODE".into());
        }
        if password.is_empty() {
            return Err("缺少 --password 或 AURORA_PASSWORD".into());
        }
        if require_p2p
            && p2p
                .as_deref()
                .map(str::trim)
                .filter(|value| !value.is_empty())
                .is_none()
        {
            return Err("--require-p2p 需要同时提供 --p2p 或 AURORA_P2P".into());
        }
        Ok(Self {
            relay,
            code,
            password,
            output,
            timeout,
            reconnect,
            marker,
            quality,
            max_width,
            p2p,
            require_p2p,
        })
    }
}

#[tokio::main]
async fn main() -> ExitCode {
    match run().await {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("aurora-smoke failed: {error}");
            ExitCode::FAILURE
        }
    }
}

async fn run() -> Result<(), String> {
    let args = Args::parse()?;
    let started = Instant::now();
    let config = ControllerConfig {
        relay_url: args.relay.clone(),
        code: args.code.clone(),
        password: args.password.clone(),
        client_name: "Aurora Smoke".into(),
        quality: args.quality,
        max_width: args.max_width,
        target_fps: 15,
        input_enabled: true,
        allow_clipboard: false,
        auto_reconnect: args.reconnect,
        p2p_server: args.p2p.clone(),
    };
    let mut session = ControllerSession::connect(&tokio::runtime::Handle::current(), config);
    let deadline = tokio::time::Instant::now() + args.timeout;
    let mut connected = false;
    let mut monitor_info = None;
    let mut frame = None;
    let mut transport = TransportStats::default();
    let mut saw_p2p_frame = false;

    while tokio::time::Instant::now() < deadline {
        let event = tokio::time::timeout_at(deadline, session.events.recv())
            .await
            .map_err(|_| "等待真实远程帧超时".to_string())?
            .ok_or_else(|| "控制器事件通道已关闭".to_string())?;
        match event {
            ControllerEvent::Status(ControllerStatus::Connected {
                host, os, monitors, ..
            }) => {
                connected = true;
                println!("connected host={host} os={os} monitors={}", monitors.len());
                monitor_info = monitors.first().copied();
                for monitor in &monitors {
                    println!(
                        "monitor id={} x={} y={} width={} height={} scale={}",
                        monitor.id,
                        monitor.x,
                        monitor.y,
                        monitor.width,
                        monitor.height,
                        monitor.scale_factor
                    );
                }
            }
            ControllerEvent::Status(ControllerStatus::AuthFailed(reason)) => {
                return Err(format!("认证失败: {reason}"));
            }
            ControllerEvent::Status(ControllerStatus::Stopped(reason)) => {
                return Err(format!("会话停止: {reason}"));
            }
            ControllerEvent::Status(ControllerStatus::Reconnecting { reason, .. }) => {
                println!("reconnecting: {reason}");
                if !args.reconnect {
                    return Err(format!("连接中断: {reason}"));
                }
            }
            ControllerEvent::Frame(remote) => {
                saw_p2p_frame |= remote.via_p2p;
                frame = Some(remote);
                if !args.require_p2p || (saw_p2p_frame && transport.p2p_udp_datagrams_received > 0)
                {
                    break;
                }
            }
            ControllerEvent::Notice(level, text) => {
                println!("notice {level:?}: {text}");
            }
            ControllerEvent::Latency(ms) => println!("latency {} ms", ms),
            ControllerEvent::ClipboardText(_) => {}
            ControllerEvent::Transport(stats) => {
                println!(
                    "transport p2p_active={} generation={} p2p_frames={} relay_frames={} \
                     udp_sent={} udp_received={} p2p_bytes={} fallback={:?}",
                    stats.p2p_active,
                    stats.generation,
                    stats.p2p_frames,
                    stats.relay_frames,
                    stats.p2p_udp_datagrams_sent,
                    stats.p2p_udp_datagrams_received,
                    stats.p2p_bytes_received,
                    stats.fallback_reason
                );
                saw_p2p_frame |= stats.p2p_frames > 0;
                transport = stats;
                if frame.is_some()
                    && (!args.require_p2p
                        || (saw_p2p_frame && transport.p2p_udp_datagrams_received > 0))
                {
                    break;
                }
            }
            ControllerEvent::Status(_) => {}
        }
    }

    if !connected {
        return Err("未收到 Connected 状态".into());
    }
    let mut frame = frame.ok_or_else(|| "未收到真实远程帧".to_string())?;
    if args.require_p2p && !saw_p2p_frame {
        return Err("配置了 --require-p2p，但未收到 UDP P2P 数据帧".into());
    }
    if args.reconnect {
        let first = frame;
        write_marker(args.marker.as_deref())?;
        println!("first session frame seq={}", first.seq);
        save_png(&args.output, &first)?;
        let second = wait_for_reconnect(&mut session, deadline).await?;
        println!("second session frame seq={}", second.seq);
        frame = second;
    }
    if frame.width == 0
        || frame.height == 0
        || frame.rgba.len() != (frame.width * frame.height * 4) as usize
    {
        return Err("远程帧尺寸或 RGBA 长度无效".into());
    }
    save_png(&args.output, &frame)?;

    let before = cursor_position().unwrap_or_default();
    let monitor = monitor_info.ok_or_else(|| "未收到显示器信息".to_string())?;
    let (target_x, target_y) = pick_target(frame.width, frame.height, &monitor, before);
    session
        .commands
        .send(ControllerCommand::PointerMove {
            monitor_id: frame.monitor_id,
            x: target_x as f64 / frame.width.max(1) as f64,
            y: target_y as f64 / frame.height.max(1) as f64,
        })
        .await
        .map_err(|_| "发送鼠标移动失败".to_string())?;
    barrier(&mut session).await?;
    let after_pointer = cursor_position().unwrap_or_default();

    session
        .commands
        .send(ControllerCommand::MouseButton {
            button: MouseButton::Left,
            action: MouseEventKind::Up,
        })
        .await
        .map_err(|_| "发送鼠标按键失败".to_string())?;
    barrier(&mut session).await?;

    session
        .commands
        .send(ControllerCommand::Key(KeyEvent::Down {
            key: "ShiftLeft".into(),
        }))
        .await
        .map_err(|_| "发送按键按下失败".to_string())?;
    barrier(&mut session).await?;
    let key_injected = key_is_down(0x10);
    session
        .commands
        .send(ControllerCommand::Key(KeyEvent::Up {
            key: "ShiftLeft".into(),
        }))
        .await
        .map_err(|_| "发送按键抬起失败".to_string())?;
    barrier(&mut session).await?;
    let key_released = !key_is_down(0x10);

    session
        .commands
        .send(ControllerCommand::Key(KeyEvent::Down {
            key: "ControlLeft".into(),
        }))
        .await
        .map_err(|_| "发送 Ctrl 按下失败".to_string())?;
    session
        .commands
        .send(ControllerCommand::Key(KeyEvent::Down {
            key: "KeyC".into(),
        }))
        .await
        .map_err(|_| "发送 C 按下失败".to_string())?;
    barrier(&mut session).await?;
    let ctrl_c_down = key_is_down(0x11) && key_is_down(0x43);
    session
        .commands
        .send(ControllerCommand::Key(KeyEvent::Up { key: "KeyC".into() }))
        .await
        .map_err(|_| "发送 C 抬起失败".to_string())?;
    session
        .commands
        .send(ControllerCommand::Key(KeyEvent::Up {
            key: "ControlLeft".into(),
        }))
        .await
        .map_err(|_| "发送 Ctrl 抬起失败".to_string())?;
    barrier(&mut session).await?;
    let ctrl_c_released = !key_is_down(0x11) && !key_is_down(0x43);
    session.stop();

    let after = cursor_position().unwrap_or_default();
    let moved = before != after_pointer || after_pointer != before;
    println!("frame seq={}", frame.seq);
    println!("frame size={}x{}", frame.width, frame.height);
    println!("frame monitor={}", frame.monitor_id);
    println!("jpeg bytes={}", frame.jpeg_bytes);
    println!("frame via_p2p={}", frame.via_p2p);
    println!(
        "p2p active={} generation={} frames={} relay_frames={} udp_sent={} udp_received={} \
         p2p_bytes_received={} fallback={:?}",
        transport.p2p_active,
        transport.generation,
        transport.p2p_frames,
        transport.relay_frames,
        transport.p2p_udp_datagrams_sent,
        transport.p2p_udp_datagrams_received,
        transport.p2p_bytes_received,
        transport.fallback_reason
    );
    println!("elapsed ms={}", started.elapsed().as_millis());
    println!(
        "input cursor_before={before:?} cursor_after_pointer={after_pointer:?} \
         cursor_after={after:?} moved={moved} \
         key_injected={key_injected} key_released={key_released} \
         ctrl_c_down={ctrl_c_down} ctrl_c_released={ctrl_c_released}"
    );
    if !moved {
        return Err("真实鼠标注入未改变系统光标位置".into());
    }
    if !key_injected {
        return Err("真实按键注入未被本机接收".into());
    }
    if !key_released {
        return Err("真实按键抬起未被本机接收".into());
    }
    if !ctrl_c_down {
        return Err("真实 Ctrl+C 组合键按下未被本机接收".into());
    }
    if !ctrl_c_released {
        return Err("真实 Ctrl+C 组合键抬起未被本机接收".into());
    }
    println!("png={}", args.output.display());
    Ok(())
}

fn save_png(path: &std::path::Path, frame: &aurora_client::RemoteFrame) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent).map_err(|err| format!("创建输出目录失败: {err}"))?;
        }
    }
    image::save_buffer(
        path,
        &frame.rgba,
        frame.width,
        frame.height,
        image::ColorType::Rgba8,
    )
    .map_err(|err| format!("保存 PNG 失败: {err}"))
}

fn write_marker(path: Option<&std::path::Path>) -> Result<(), String> {
    let Some(path) = path else {
        return Ok(());
    };
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent).map_err(|err| format!("创建标记目录失败: {err}"))?;
        }
    }
    std::fs::write(path, b"first-frame\n").map_err(|err| format!("写入标记失败: {err}"))
}

async fn wait_for_reconnect(
    session: &mut ControllerSession,
    deadline: tokio::time::Instant,
) -> Result<aurora_client::RemoteFrame, String> {
    let mut saw_disconnect = false;
    let mut saw_connected = false;
    loop {
        let event = tokio::time::timeout_at(deadline, session.events.recv())
            .await
            .map_err(|_| "等待断线重连超时".to_string())?
            .ok_or_else(|| "控制器事件通道已关闭".to_string())?;
        match event {
            ControllerEvent::Status(ControllerStatus::Reconnecting { attempt, reason }) => {
                saw_disconnect = true;
                println!("reconnect attempt={attempt} reason={reason}");
            }
            ControllerEvent::Status(ControllerStatus::Connected { host, .. }) => {
                if saw_disconnect {
                    saw_connected = true;
                    println!("reconnected host={host}");
                }
            }
            ControllerEvent::Status(ControllerStatus::AuthFailed(reason)) => {
                return Err(format!("重连认证失败: {reason}"));
            }
            ControllerEvent::Status(ControllerStatus::Stopped(reason)) => {
                return Err(format!("重连期间会话停止: {reason}"));
            }
            ControllerEvent::Frame(frame) if saw_connected => return Ok(frame),
            ControllerEvent::Notice(level, text) => println!("notice {level:?}: {text}"),
            _ => {}
        }
    }
}

fn pick_target(
    frame_width: u32,
    frame_height: u32,
    monitor: &aurora_proto::MonitorInfo,
    current: (i32, i32),
) -> (u32, u32) {
    let scale = if monitor.scale_factor.is_finite() && monitor.scale_factor > 0.0 {
        monitor.scale_factor as f64
    } else {
        1.0
    };
    let logical_width = (monitor.width as f64 / scale).round().max(1.0);
    let logical_height = (monitor.height as f64 / scale).round().max(1.0);
    for (nx, ny) in [(0.16, 0.22), (0.78, 0.72), (0.42, 0.58)] {
        let screen_x = monitor.x + (nx * (logical_width - 1.0)).round() as i32;
        let screen_y = monitor.y + (ny * (logical_height - 1.0)).round() as i32;
        if (screen_x - current.0).abs() + (screen_y - current.1).abs() > 32 {
            return (
                (nx * frame_width.saturating_sub(1) as f64).round() as u32,
                (ny * frame_height.saturating_sub(1) as f64).round() as u32,
            );
        }
    }
    (frame_width / 2, frame_height / 2)
}

async fn barrier(session: &mut ControllerSession) -> Result<(), String> {
    session
        .commands
        .send(ControllerCommand::Ping)
        .await
        .map_err(|_| "发送往返屏障失败".to_string())?;
    let deadline = tokio::time::Instant::now() + Duration::from_secs(30);
    loop {
        let event = tokio::time::timeout_at(deadline, session.events.recv())
            .await
            .map_err(|_| "等待输入处理确认超时".to_string())?
            .ok_or_else(|| "控制器事件通道已关闭".to_string())?;
        match event {
            ControllerEvent::Latency(ms) => {
                println!("barrier latency={ms} ms");
                return Ok(());
            }
            ControllerEvent::Status(ControllerStatus::Stopped(reason)) => {
                return Err(format!("会话提前停止: {reason}"));
            }
            ControllerEvent::Status(ControllerStatus::AuthFailed(reason)) => {
                return Err(format!("认证失败: {reason}"));
            }
            _ => {}
        }
    }
}
