use std::{
    path::PathBuf,
    process::ExitCode,
    time::{Duration, Instant},
};

use aurora_client_lib::{
    ControllerCommand, ControllerConfig, ControllerEvent, ControllerSession, ControllerStatus,
    FileDirection, TransportStats,
};
#[cfg(windows)]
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
    p2p: Option<String>,
    require_p2p: bool,
    upload: Option<PathBuf>,
    download: Option<String>,
    download_dir: PathBuf,
    hold: Option<Duration>,
    frames_only: bool,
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
        let mut p2p = std::env::var("AURORA_P2P").ok();
        let mut require_p2p = std::env::var_os("AURORA_REQUIRE_P2P").is_some();
        let mut upload = None;
        let mut download = None;
        let mut hold = None;
        let mut frames_only = false;
        let mut download_dir = std::env::var_os("AURORA_DOWNLOAD_DIR")
            .map(PathBuf::from)
            .unwrap_or_else(aurora_file::default_download_dir);

        let mut args = std::env::args().skip(1);
        while let Some(arg) = args.next() {
            let mut value = |name: &str| args.next().ok_or_else(|| format!("{name} 缺少参数值"));
            match arg.as_str() {
                "--relay" => relay = value("--relay")?,
                "--code" => code = value("--code")?,
                "--password" => password = value("--password")?,
                "--output" => output = PathBuf::from(value("--output")?),
                "--reconnect" => reconnect = true,
                "--frames-only" => frames_only = true,
                "--marker" => marker = Some(PathBuf::from(value("--marker")?)),
                "--p2p" => p2p = Some(value("--p2p")?),
                "--require-p2p" => require_p2p = true,
                "--upload" => upload = Some(PathBuf::from(value("--upload")?)),
                "--download" => download = Some(value("--download")?),
                "--download-dir" => download_dir = PathBuf::from(value("--download-dir")?),
                "--hold" => {
                    let secs = value("--hold")?
                        .parse::<u64>()
                        .map_err(|_| "--hold 必须是秒数".to_string())?;
                    hold = Some(Duration::from_secs(secs.min(300)));
                }
                "--timeout" => {
                    let secs = value("--timeout")?
                        .parse::<u64>()
                        .map_err(|_| "--timeout 必须是秒数".to_string())?;
                    timeout = Duration::from_secs(secs.max(1));
                }
                "-h" | "--help" => {
                    println!(
                        "aurora-smoke --relay URL --code CODE [--password PASSWORD] \
                         [--output FILE] [--timeout SECS] [--frames-only] [--reconnect] [--marker FILE] \
                         [--p2p IP:PORT] [--require-p2p]\n\
                         [--upload FILE] [--download NAME] [--download-dir DIR]\n\
                         也可通过 AURORA_RELAY / AURORA_CODE / AURORA_PASSWORD / AURORA_P2P / \
                         AURORA_REQUIRE_P2P / AURORA_SMOKE_OUTPUT / AURORA_DOWNLOAD_DIR 提供参数。"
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
        if !cfg!(windows) && !frames_only {
            return Err("跨平台验收请加 --frames-only。默认键鼠检查需要主控端和被控端运行在同一个 Windows 桌面会话".into());
        }
        Ok(Self {
            relay,
            code,
            password,
            output,
            timeout,
            reconnect,
            marker,
            p2p,
            require_p2p,
            upload,
            download,
            download_dir,
            hold,
            frames_only,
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
        quality: 92,
        max_width: 3840,
        target_fps: 60,
        input_enabled: !args.frames_only,
        allow_clipboard: false,
        allow_clipboard_image: false,
        auto_reconnect: args.reconnect,
        download_dir: Some(args.download_dir.clone()),
        p2p_server: args.p2p.clone(),
        prefer_nv12: false,
    };
    let mut session = ControllerSession::connect(&tokio::runtime::Handle::current(), config);
    let deadline = tokio::time::Instant::now() + args.timeout;
    let mut connected = false;
    #[cfg(windows)]
    let mut monitor_info = None;
    let mut frame = None;
    let mut transport = TransportStats::default();
    let mut saw_p2p_frame = false;
    let mut file_offers: Vec<(u32, String, u64, Option<[u8; 32]>)> = Vec::new();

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
                #[cfg(windows)]
                {
                    monitor_info = monitors.first().copied();
                }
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
            ControllerEvent::FrameDecodeFailed(error) => {
                println!("frame decode failed: {error}");
            }
            ControllerEvent::Notice(level, text) => {
                println!("notice {level:?}: {text}");
            }
            ControllerEvent::SecureDesktop {
                active,
                interactive,
                reason,
            } => {
                println!("secure desktop active={active} interactive={interactive}: {reason}");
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
            ControllerEvent::FileOffer {
                transfer_id,
                name,
                size,
                sha256,
            } => {
                println!(
                    "file offer id={transfer_id} name={name} size={size} sha256={}",
                    sha256
                        .map(|value| hex::encode(value))
                        .unwrap_or_else(|| "pending".into())
                );
                file_offers.push((transfer_id, name, size, sha256));
            }
            ControllerEvent::FileProgress {
                transfer_id,
                direction,
                name,
                transferred,
                total,
            } => {
                println!(
                    "file progress id={transfer_id} direction={direction:?} name={name} \
                     transferred={transferred}/{total}"
                );
            }
            ControllerEvent::FileCompleted {
                transfer_id,
                direction,
                name,
                path,
                ..
            } => {
                println!(
                    "file completed id={transfer_id} direction={direction:?} name={name} \
                     path={}",
                    path.display()
                );
            }
            ControllerEvent::FileFailed {
                transfer_id,
                direction,
                name,
                error,
            } => {
                println!(
                    "file failed id={transfer_id} direction={direction:?} name={name} \
                     error={error}"
                );
            }
            ControllerEvent::Status(_) => {}
            ControllerEvent::Route(route) => {
                println!(
                    "route family={} remote={} rtt={:?}ms alt={}({:?}ms) reason={}",
                    route.family,
                    route.remote,
                    route.rtt_ms,
                    route.alt_family,
                    route.alt_rtt_ms,
                    route.reason,
                );
            }
            ControllerEvent::Cursor(_) => {}
            ControllerEvent::CursorShape(_) => {}
            ControllerEvent::PlainVideoEnabled => {}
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

    #[cfg(windows)]
    if !args.frames_only {
        let monitor = monitor_info.ok_or_else(|| "未收到显示器信息".to_string())?;
        verify_local_input(&mut session, &frame, &monitor).await?;
    }

    if let Some(upload_path) = args.upload.clone() {
        let expected_sha = aurora_file::hash_file(&upload_path)
            .map_err(|err| format!("计算上传文件哈希失败: {err}"))?;
        let expected_size = std::fs::metadata(&upload_path)
            .map_err(|err| format!("读取上传文件信息失败: {err}"))?
            .len();
        session
            .commands
            .send(ControllerCommand::FileUpload(upload_path.clone()))
            .await
            .map_err(|_| "发送文件上传命令失败".to_string())?;
        let (saved_path, saved_name, saved_sha) =
            wait_for_file_completion(&mut session, FileDirection::Upload, deadline).await?;
        if saved_sha != expected_sha {
            return Err(format!(
                "上传完成事件哈希不一致: expected={} actual={}",
                hex::encode(expected_sha),
                hex::encode(saved_sha)
            ));
        }
        println!(
            "file upload name={saved_name} bytes={expected_size} sha256={} local={}",
            hex::encode(expected_sha),
            saved_path.display()
        );
    }

    if let Some(download_name) = args.download.clone() {
        let (transfer_id, _name, size, expected_sha) =
            wait_for_file_offer(&mut session, &download_name, &mut file_offers, deadline).await?;
        session
            .commands
            .send(ControllerCommand::FileAccept { transfer_id })
            .await
            .map_err(|_| "发送文件接收命令失败".to_string())?;
        let (path, saved_name, saved_sha) =
            wait_for_file_completion(&mut session, FileDirection::Download, deadline).await?;
        let actual_sha =
            aurora_file::hash_file(&path).map_err(|err| format!("计算下载文件哈希失败: {err}"))?;
        let expected = expected_sha.unwrap_or(saved_sha);
        if saved_sha != expected || actual_sha != expected {
            return Err(format!(
                "下载文件哈希不一致: offer={} event={} disk={}",
                expected_sha
                    .map(|value| hex::encode(value))
                    .unwrap_or_else(|| "pending".into()),
                hex::encode(saved_sha),
                hex::encode(actual_sha)
            ));
        }
        println!(
            "file download name={saved_name} bytes={size} sha256={} path={}",
            hex::encode(actual_sha),
            path.display()
        );
    }

    if let Some(hold) = args.hold {
        // Interactive observation window: jiggle the pointer around the
        // screen center while the session stays alive. This exercises the
        // host's input-driven capture and, on recent hosts, the
        // partial-region frame path that only ships the dirty tiles.
        let monitor_id = frame.monitor_id;
        let hold_started = Instant::now();
        let hold_deadline = hold_started + hold;
        let mut step = 0_f64;
        let mut observed = Vec::new();
        let mut hold_bytes: u64 = 0;
        let mut hold_p2p_frames: u64 = 0;
        let mut hold_relay_frames: u64 = 0;
        let mut hold_full_frames: u64 = 0;
        let mut hold_partial_frames: u64 = 0;
        let mut hold_intervals_ms: Vec<u64> = Vec::new();
        let mut prev_at: Option<Instant> = None;
        let mut last_codec = frame.codec;
        let mut last_latency_ms: Option<u32> = None;
        while Instant::now() < hold_deadline {
            if !args.frames_only {
                step += 1.0;
                session
                    .commands
                    .send(ControllerCommand::PointerMove {
                        monitor_id,
                        x: (0.50 + (step * 0.9).sin() * 0.04).clamp(0.0, 1.0),
                        y: (0.50 + (step * 0.7).cos() * 0.04).clamp(0.0, 1.0),
                    })
                    .await
                    .map_err(|_| "hold 阶段发送鼠标移动失败".to_string())?;
            }
            while let Ok(event) = session.events.try_recv() {
                match event {
                    ControllerEvent::Status(ControllerStatus::Stopped(reason))
                    | ControllerEvent::Status(ControllerStatus::AuthFailed(reason)) => {
                        return Err(format!("hold 阶段会话终止: {reason}"));
                    }
                    ControllerEvent::Transport(stats) => {
                        transport = stats;
                    }
                    ControllerEvent::Latency(ms) => {
                        last_latency_ms = Some(ms);
                    }
                    ControllerEvent::Notice(level, text) => {
                        println!("hold notice {level:?}: {text}");
                    }
                    ControllerEvent::Frame(remote) => {
                        let now = remote.received_at;
                        if let Some(prev) = prev_at {
                            hold_intervals_ms
                                .push(now.saturating_duration_since(prev).as_millis() as u64);
                        }
                        prev_at = Some(now);
                        hold_bytes = hold_bytes.saturating_add(remote.jpeg_bytes as u64);
                        if remote.via_p2p {
                            hold_p2p_frames += 1;
                        } else {
                            hold_relay_frames += 1;
                        }
                        let is_full = remote.is_full();
                        if is_full {
                            hold_full_frames += 1;
                        } else {
                            hold_partial_frames += 1;
                        }
                        last_codec = remote.codec;
                        observed.push((
                            remote.seq,
                            remote.frame_width,
                            remote.frame_height,
                            remote.x,
                            remote.y,
                            remote.width,
                            remote.height,
                            is_full,
                        ));
                    }
                    _ => {}
                }
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        let elapsed_secs = hold_started.elapsed().as_secs_f64().max(0.001);
        let total = observed.len() as u64;
        let avg_fps = total as f64 / elapsed_secs;
        let avg_bitrate_mbps = (hold_bytes as f64 * 8.0) / elapsed_secs / 1_000_000.0;
        let avg_frame_bytes = if total > 0 { hold_bytes / total } else { 0 };
        hold_intervals_ms.sort_unstable();
        let pct = |p: usize| -> u64 {
            if hold_intervals_ms.is_empty() {
                0
            } else {
                let idx = (hold_intervals_ms.len() - 1) * p / 100;
                hold_intervals_ms[idx]
            }
        };
        for (seq, fw, fh, x, y, w, h, full) in observed.iter().take(15) {
            println!(
                "hold frame seq={seq} canvas={fw}x{fh} patch=({x},{y}) {w}x{h} {}",
                if *full { "full" } else { "partial" }
            );
        }
        if observed.len() > 15 {
            println!("hold ... ({} more frames)", observed.len() - 15);
        }
        println!(
            "hold summary frames={total} (full={hold_full_frames} partial={hold_partial_frames}) \
             p2p={hold_p2p_frames} relay={hold_relay_frames} avg_fps={avg_fps:.2} \
             avg_bitrate_mbps={avg_bitrate_mbps:.2} avg_frame_bytes={avg_frame_bytes} \
             total_bytes={hold_bytes} p50_interval_ms={} p95_interval_ms={} \
             codec={last_codec:?} latency_ms={last_latency_ms:?}",
            pct(50),
            pct(95),
        );
    }

    session.stop();

    println!("frame seq={}", frame.seq);
    println!("frame size={}x{}", frame.width, frame.height);
    println!("frame monitor={}", frame.monitor_id);
    println!("codec={:?} bytes={}", frame.codec, frame.jpeg_bytes);
    if frame.codec == aurora_proto::Codec::Jpeg {
        println!("jpeg bytes={}", frame.jpeg_bytes);
    }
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
    if args.frames_only {
        println!("input skipped (--frames-only)");
    }
    println!("png={}", args.output.display());
    Ok(())
}

#[cfg(windows)]
async fn verify_local_input(
    session: &mut ControllerSession,
    frame: &aurora_client_lib::RemoteFrame,
    monitor: &aurora_proto::MonitorInfo,
) -> Result<(), String> {
    let before = cursor_position()?;
    let (target_x, target_y) = pick_target(frame.width, frame.height, monitor, before);
    session
        .commands
        .send(ControllerCommand::PointerMove {
            monitor_id: frame.monitor_id,
            x: target_x as f64 / frame.width.max(1) as f64,
            y: target_y as f64 / frame.height.max(1) as f64,
        })
        .await
        .map_err(|_| "发送鼠标移动失败".to_string())?;
    barrier(session).await?;
    let after_pointer = cursor_position()?;

    session
        .commands
        .send(ControllerCommand::MouseButton {
            button: MouseButton::Left,
            action: MouseEventKind::Up,
        })
        .await
        .map_err(|_| "发送鼠标按键失败".to_string())?;
    barrier(session).await?;

    session
        .commands
        .send(ControllerCommand::Key(KeyEvent::Down {
            key: "ShiftLeft".into(),
        }))
        .await
        .map_err(|_| "发送按键按下失败".to_string())?;
    barrier(session).await?;
    let key_injected = key_is_down(0x10);
    session
        .commands
        .send(ControllerCommand::Key(KeyEvent::Up {
            key: "ShiftLeft".into(),
        }))
        .await
        .map_err(|_| "发送按键抬起失败".to_string())?;
    barrier(session).await?;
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
    barrier(session).await?;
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
    barrier(session).await?;
    let ctrl_c_released = !key_is_down(0x11) && !key_is_down(0x43);

    let moved = before != after_pointer;
    println!(
        "input cursor_before={before:?} cursor_after_pointer={after_pointer:?} \
         moved={moved} \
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
    Ok(())
}

fn save_png(path: &std::path::Path, frame: &aurora_client_lib::RemoteFrame) -> Result<(), String> {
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
) -> Result<aurora_client_lib::RemoteFrame, String> {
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

async fn wait_for_file_offer(
    session: &mut ControllerSession,
    wanted_name: &str,
    offers: &mut Vec<(u32, String, u64, Option<[u8; 32]>)>,
    deadline: tokio::time::Instant,
) -> Result<(u32, String, u64, Option<[u8; 32]>), String> {
    if let Some(found) = offers
        .iter()
        .find(|(_, name, _, _)| name == wanted_name)
        .cloned()
    {
        return Ok(found);
    }
    loop {
        let event = tokio::time::timeout_at(deadline, session.events.recv())
            .await
            .map_err(|_| format!("等待文件提议超时: {wanted_name}"))?
            .ok_or_else(|| "控制器事件通道已关闭".to_string())?;
        match event {
            ControllerEvent::FileOffer {
                transfer_id,
                name,
                size,
                sha256,
            } => {
                println!(
                    "file offer id={transfer_id} name={name} size={size} sha256={}",
                    sha256
                        .map(|value| hex::encode(value))
                        .unwrap_or_else(|| "pending".into())
                );
                if name == wanted_name {
                    return Ok((transfer_id, name, size, sha256));
                }
                offers.push((transfer_id, name, size, sha256));
            }
            ControllerEvent::Status(ControllerStatus::Stopped(reason)) => {
                return Err(format!("等待文件提议时会话停止: {reason}"));
            }
            ControllerEvent::Status(ControllerStatus::AuthFailed(reason)) => {
                return Err(format!("等待文件提议时认证失败: {reason}"));
            }
            ControllerEvent::Status(ControllerStatus::Reconnecting { reason, .. }) => {
                return Err(format!("等待文件提议时连接中断: {reason}"));
            }
            _ => {}
        }
    }
}

async fn wait_for_file_completion(
    session: &mut ControllerSession,
    direction: FileDirection,
    deadline: tokio::time::Instant,
) -> Result<(PathBuf, String, [u8; 32]), String> {
    loop {
        let event = tokio::time::timeout_at(deadline, session.events.recv())
            .await
            .map_err(|_| format!("等待文件传输完成超时: {direction:?}"))?
            .ok_or_else(|| "控制器事件通道已关闭".to_string())?;
        match event {
            ControllerEvent::FileCompleted {
                direction: event_direction,
                name,
                path,
                sha256,
                ..
            } if event_direction == direction => return Ok((path, name, sha256)),
            ControllerEvent::FileFailed {
                direction: event_direction,
                name,
                error,
                ..
            } if event_direction == direction => {
                return Err(format!("文件传输失败: {name} · {error}"));
            }
            ControllerEvent::Status(ControllerStatus::Stopped(reason)) => {
                return Err(format!("文件传输时会话停止: {reason}"));
            }
            ControllerEvent::Status(ControllerStatus::AuthFailed(reason)) => {
                return Err(format!("文件传输时认证失败: {reason}"));
            }
            ControllerEvent::Status(ControllerStatus::Reconnecting { reason, .. }) => {
                return Err(format!("文件传输时连接中断: {reason}"));
            }
            ControllerEvent::FileProgress {
                direction: event_direction,
                transferred,
                total,
                ..
            } if event_direction == direction => {
                println!("file progress {event_direction:?} {transferred}/{total}");
            }
            _ => {}
        }
    }
}

#[cfg(windows)]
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

#[cfg(windows)]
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
