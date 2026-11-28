use std::{
    path::PathBuf,
    process::ExitCode,
    time::{Duration, Instant},
};

use aurora_client::{
    ControllerCommand, ControllerConfig, ControllerEvent, ControllerSession, ControllerStatus,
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

        let mut args = std::env::args().skip(1);
        while let Some(arg) = args.next() {
            let mut value = |name: &str| args.next().ok_or_else(|| format!("{name} 缺少参数值"));
            match arg.as_str() {
                "--relay" => relay = value("--relay")?,
                "--code" => code = value("--code")?,
                "--password" => password = value("--password")?,
                "--output" => output = PathBuf::from(value("--output")?),
                "--timeout" => {
                    let secs = value("--timeout")?
                        .parse::<u64>()
                        .map_err(|_| "--timeout 必须是秒数".to_string())?;
                    timeout = Duration::from_secs(secs.max(1));
                }
                "-h" | "--help" => {
                    println!(
                        "aurora-smoke --relay URL --code CODE [--password PASSWORD] \
                         [--output FILE] [--timeout SECS]\n\
                         也可通过 AURORA_RELAY / AURORA_CODE / AURORA_PASSWORD / \
                         AURORA_SMOKE_OUTPUT 提供参数。"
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
        Ok(Self {
            relay,
            code,
            password,
            output,
            timeout,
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
        quality: 72,
        max_width: 1280,
        target_fps: 15,
        input_enabled: true,
        auto_reconnect: false,
    };
    let mut session = ControllerSession::connect(&tokio::runtime::Handle::current(), config);
    let deadline = tokio::time::Instant::now() + args.timeout;
    let mut connected = false;
    let mut monitor_info = None;
    let mut frame = None;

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
                return Err(format!("连接中断: {reason}"));
            }
            ControllerEvent::Frame(remote) => {
                frame = Some(remote);
                break;
            }
            ControllerEvent::Notice(level, text) => {
                println!("notice {level:?}: {text}");
            }
            ControllerEvent::Latency(ms) => println!("latency {} ms", ms),
            ControllerEvent::ClipboardText(_) => {}
            ControllerEvent::Status(_) => {}
        }
    }

    if !connected {
        return Err("未收到 Connected 状态".into());
    }
    let frame = frame.ok_or_else(|| "未收到真实远程帧".to_string())?;
    if frame.width == 0
        || frame.height == 0
        || frame.rgba.len() != (frame.width * frame.height * 4) as usize
    {
        return Err("远程帧尺寸或 RGBA 长度无效".into());
    }
    if let Some(parent) = args.output.parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent).map_err(|err| format!("创建输出目录失败: {err}"))?;
        }
    }
    image::save_buffer(
        &args.output,
        &frame.rgba,
        frame.width,
        frame.height,
        image::ColorType::Rgba8,
    )
    .map_err(|err| format!("保存 PNG 失败: {err}"))?;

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
