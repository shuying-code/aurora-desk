//! 端到端远程控制冒烟测试工具（`aurora-smoke`）。

use std::{ // 引入模块 std::
    path::PathBuf, // 字段/参数 path
    process::ExitCode, // 字段/参数 process
    time::{Duration, Instant}, // 字段/参数 time
}; // 结束代码块

use aurora_viewer::{ // 引入模块 aurora_viewer::
    ControllerCommand, ControllerConfig, ControllerEvent, ControllerSession, ControllerStatus, // 构造或分支 ControllerCommand
    FileDirection, TransportStats, // 构造或分支 FileDirection
}; // 结束代码块
#[cfg(windows)] // 条件编译属性
use aurora_proto::proto::{KeyEvent, MouseButton, MouseEventKind}; // 引入模块 aurora_proto::proto::

#[cfg(windows)] // 条件编译属性
fn cursor_position() -> Result<(i32, i32), String> { // 定义函数 cursor_position
    use windows_sys::Win32::Foundation::POINT; // 引入模块 windows_sys::Win32::Foundation::POINT
    use windows_sys::Win32::UI::WindowsAndMessaging::GetCursorPos; // 引入模块 windows_sys::Win32::UI::WindowsAndMes...

    let mut point = POINT { x: 0, y: 0 }; // 声明可变变量 point
    let ok = unsafe { GetCursorPos(&mut point) }; // 绑定变量 ok
    if ok == 0 { // 条件判断
        return Err("GetCursorPos 调用失败".into()); // 返回结果
    } // 结束代码块
    Ok((point.x, point.y)) // 返回成功结果
} // 结束代码块

#[cfg(windows)] // 条件编译属性
fn key_is_down(vk: i32) -> bool { // 定义函数 key_is_down
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::GetAsyncKeyState; // 引入模块 windows_sys::Win32::UI::Input::Keyboa...
    ((unsafe { GetAsyncKeyState(vk) } as u16) & 0x8000) != 0 // 执行语句
} // 结束代码块

#[derive(Debug)] // 派生常用特征实现
struct Args { // 定义结构体 Args
    relay: String, // 字段/参数 relay
    code: String, // 字段/参数 code
    password: String, // 字段/参数 password
    output: PathBuf, // 字段/参数 output
    timeout: Duration, // 字段/参数 timeout
    reconnect: bool, // 字段/参数 reconnect
    marker: Option<PathBuf>, // 字段/参数 marker
    p2p: Option<String>, // 字段/参数 p2p
    require_p2p: bool, // 字段/参数 require_p2p
    upload: Option<PathBuf>, // 字段/参数 upload
    download: Option<String>, // 字段/参数 download
    download_dir: PathBuf, // 字段/参数 download_dir
    hold: Option<Duration>, // 字段/参数 hold
    frames_only: bool, // 字段/参数 frames_only
} // 结束代码块

impl Args { // 实现方法或特征
    fn parse() -> Result<Self, String> { // 定义函数 parse
        let mut relay = std::env::var("AURORA_RELAY") // 声明可变变量 relay
            .unwrap_or_else(|_| format!("ws://127.0.0.1:{}", aurora_proto::proto::DEFAULT_PORT)); // 调用方法 unwrap_or_else
        let mut code = std::env::var("AURORA_CODE").unwrap_or_default(); // 声明可变变量 code
        let mut password = std::env::var("AURORA_PASSWORD").unwrap_or_default(); // 声明可变变量 password
        let mut output = std::env::var_os("AURORA_SMOKE_OUTPUT") // 声明可变变量 output
            .map(PathBuf::from) // 映射转换值
            .unwrap_or_else(|| PathBuf::from("aurora-smoke-frame.png")); // 调用方法 unwrap_or_else
        let mut timeout = Duration::from_secs(30); // 声明可变变量 timeout
        let mut reconnect = false; // 声明可变变量 reconnect
        let mut marker = None; // 声明可变变量 marker
        let mut p2p = std::env::var("AURORA_P2P").ok(); // 声明可变变量 p2p
        let mut require_p2p = std::env::var_os("AURORA_REQUIRE_P2P").is_some(); // 声明可变变量 require_p2p
        let mut upload = None; // 声明可变变量 upload
        let mut download = None; // 声明可变变量 download
        let mut hold = None; // 声明可变变量 hold
        let mut frames_only = false; // 声明可变变量 frames_only
        let mut download_dir = std::env::var_os("AURORA_DOWNLOAD_DIR") // 声明可变变量 download_dir
            .map(PathBuf::from) // 映射转换值
            .unwrap_or_else(aurora_viewer::file_service::default_download_dir); // 调用方法 unwrap_or_else

        let mut args = std::env::args().skip(1); // 声明可变变量 args
        while let Some(arg) = args.next() { // 模式匹配循环
            let mut value = |name: &str| args.next().ok_or_else(|| format!("{name} 缺少参数值")); // 声明可变变量 value
            match arg.as_str() { // 模式匹配分支
                "--relay" => relay = value("--relay")?, // 匹配分支处理
                "--code" => code = value("--code")?, // 匹配分支处理
                "--password" => password = value("--password")?, // 匹配分支处理
                "--output" => output = PathBuf::from(value("--output")?), // 匹配分支处理
                "--reconnect" => reconnect = true, // 匹配分支处理
                "--frames-only" => frames_only = true, // 匹配分支处理
                "--marker" => marker = Some(PathBuf::from(value("--marker")?)), // 匹配分支处理
                "--p2p" => p2p = Some(value("--p2p")?), // 匹配分支处理
                "--require-p2p" => require_p2p = true, // 匹配分支处理
                "--upload" => upload = Some(PathBuf::from(value("--upload")?)), // 匹配分支处理
                "--download" => download = Some(value("--download")?), // 匹配分支处理
                "--download-dir" => download_dir = PathBuf::from(value("--download-dir")?), // 匹配分支处理
                "--hold" => { // 匹配分支处理
                    let secs = value("--hold")? // 绑定变量 secs
                        .parse::<u64>() // 调用方法 parse
                        .map_err(|_| "--hold 必须是秒数".to_string())?; // 错误处理与转换
                    hold = Some(Duration::from_secs(secs.min(300))); // 赋值 hold
                } // 结束代码块
                "--timeout" => { // 匹配分支处理
                    let secs = value("--timeout")? // 绑定变量 secs
                        .parse::<u64>() // 调用方法 parse
                        .map_err(|_| "--timeout 必须是秒数".to_string())?; // 错误处理与转换
                    timeout = Duration::from_secs(secs.max(1)); // 赋值 timeout
                } // 结束代码块
                "-h" | "--help" => { // 匹配分支处理
                    println!( // 输出控制台信息
                        "aurora-smoke --relay URL --code CODE [--password PASSWORD] \
                         [--output FILE] [--timeout SECS] [--frames-only] [--reconnect] [--marker FILE] \
                         [--p2p IP:PORT] [--require-p2p]\n\
                         [--upload FILE] [--download NAME] [--download-dir DIR]\n\
                         也可通过 AURORA_RELAY / AURORA_CODE / AURORA_PASSWORD / AURORA_P2P / \
                         AURORA_REQUIRE_P2P / AURORA_SMOKE_OUTPUT / AURORA_DOWNLOAD_DIR 提供参数。" // 执行语句
                    ); // 执行语句
                    std::process::exit(0); // 字段/参数 std
                } // 结束代码块
                other => return Err(format!("未知参数: {other}")), // 匹配分支处理
            } // 结束代码块
        } // 结束代码块
        if code.trim().is_empty() { // 条件判断
            return Err("缺少 --code 或 AURORA_CODE".into()); // 返回结果
        } // 结束代码块
        if password.is_empty() { // 条件判断
            return Err("缺少 --password 或 AURORA_PASSWORD".into()); // 返回结果
        } // 结束代码块
        if require_p2p // 条件判断
            && p2p // 执行语句
                .as_deref() // 调用方法 as_deref
                .map(str::trim) // 映射转换值
                .filter(|value| !value.is_empty()) // 按条件过滤
                .is_none() // 调用方法 is_none
        { // 开始代码块
            return Err("--require-p2p 需要同时提供 --p2p 或 AURORA_P2P".into()); // 返回结果
        } // 结束代码块
        if !cfg!(windows) && !frames_only { // 条件判断
            return Err("跨平台验收请加 --frames-only。默认键鼠检查需要主控端和被控端运行在同一个 Windows 桌面会话".into()); // 返回结果
        } // 结束代码块
        Ok(Self { // 返回成功结果
            relay, // 传入或列举 relay
            code, // 传入或列举 code
            password, // 传入或列举 password
            output, // 传入或列举 output
            timeout, // 传入或列举 timeout
            reconnect, // 传入或列举 reconnect
            marker, // 传入或列举 marker
            p2p, // 传入或列举 p2p
            require_p2p, // 传入或列举 require_p2p
            upload, // 传入或列举 upload
            download, // 传入或列举 download
            download_dir, // 传入或列举 download_dir
            hold, // 传入或列举 hold
            frames_only, // 传入或列举 frames_only
        }) // 结束代码块
    } // 结束代码块
} // 结束代码块

#[tokio::main] // 异步运行时主入口
async fn main() -> ExitCode { // 定义异步函数 main
    match run().await { // 模式匹配分支
        Ok(()) => ExitCode::SUCCESS, // 返回成功结果
        Err(error) => { // 返回错误结果
            eprintln!("aurora-smoke failed: {error}"); // 输出控制台信息
            ExitCode::FAILURE // 执行语句
        } // 结束代码块
    } // 结束代码块
} // 结束代码块

async fn run() -> Result<(), String> { // 定义异步函数 run
    let args = Args::parse()?; // 绑定变量 args
    let started = Instant::now(); // 绑定变量 started
    let config = ControllerConfig { // 绑定变量 config
        relay_url: args.relay.clone(), // 字段/参数 relay_url
        code: args.code.clone(), // 字段/参数 code
        password: args.password.clone(), // 字段/参数 password
        client_name: "Aurora Smoke".into(), // 字段/参数 client_name
        quality: 92, // 字段/参数 quality
        max_width: 3840, // 字段/参数 max_width
        target_fps: 60, // 字段/参数 target_fps
        input_enabled: !args.frames_only, // 字段/参数 input_enabled
        allow_clipboard: false, // 字段/参数 allow_clipboard
        allow_clipboard_image: false, // 字段/参数 allow_clipboard_image
        auto_reconnect: args.reconnect, // 字段/参数 auto_reconnect
        download_dir: Some(args.download_dir.clone()), // 字段/参数 download_dir
        p2p_server: args.p2p.clone(), // 字段/参数 p2p_server
        prefer_nv12: false, // 字段/参数 prefer_nv12
    }; // 结束代码块
    let mut session = ControllerSession::connect(&tokio::runtime::Handle::current(), config); // 声明可变变量 session
    let deadline = tokio::time::Instant::now() + args.timeout; // 绑定变量 deadline
    let mut connected = false; // 声明可变变量 connected
    #[cfg(windows)] // 条件编译属性
    let mut monitor_info = None; // 声明可变变量 monitor_info
    let mut frame = None; // 声明可变变量 frame
    let mut transport = TransportStats::default(); // 声明可变变量 transport
    let mut saw_p2p_frame = false; // 声明可变变量 saw_p2p_frame
    let mut file_offers: Vec<(u32, String, u64, Option<[u8; 32]>)> = Vec::new(); // 声明可变变量 file_offers

    while tokio::time::Instant::now() < deadline { // 条件循环
        let event = tokio::time::timeout_at(deadline, session.events.recv()) // 绑定变量 event
            .await // 等待异步操作完成
            .map_err(|_| "等待真实远程帧超时".to_string())? // 错误处理与转换
            .ok_or_else(|| "控制器事件通道已关闭".to_string())?; // 错误处理与转换
        match event { // 模式匹配分支
            ControllerEvent::Status(ControllerStatus::Connected { // 执行语句
                host, os, monitors, .. // 执行语句
            }) => { // 匹配分支处理
                connected = true; // 赋值 connected
                println!("connected host={host} os={os} monitors={}", monitors.len()); // 输出控制台信息
                #[cfg(windows)] // 条件编译属性
                { // 开始代码块
                    monitor_info = monitors.first().copied(); // 赋值 monitor_info
                } // 结束代码块
                for monitor in &monitors { // 遍历循环
                    println!( // 输出控制台信息
                        "monitor id={} x={} y={} width={} height={} scale={}", // 执行语句
                        monitor.id, // 执行语句
                        monitor.x, // 执行语句
                        monitor.y, // 执行语句
                        monitor.width, // 执行语句
                        monitor.height, // 执行语句
                        monitor.scale_factor // 执行语句
                    ); // 执行语句
                } // 结束代码块
            } // 结束代码块
            ControllerEvent::Status(ControllerStatus::AuthFailed(reason)) => { // 匹配分支处理
                return Err(format!("认证失败: {reason}")); // 返回结果
            } // 结束代码块
            ControllerEvent::Status(ControllerStatus::Stopped(reason)) => { // 匹配分支处理
                return Err(format!("会话停止: {reason}")); // 返回结果
            } // 结束代码块
            ControllerEvent::Status(ControllerStatus::Reconnecting { reason, .. }) => { // 匹配分支处理
                println!("reconnecting: {reason}"); // 输出控制台信息
                if !args.reconnect { // 条件判断
                    return Err(format!("连接中断: {reason}")); // 返回结果
                } // 结束代码块
            } // 结束代码块
            ControllerEvent::Frame(remote) => { // 匹配分支处理
                saw_p2p_frame |= remote.via_p2p; // 执行语句
                frame = Some(remote); // 赋值 frame
                if !args.require_p2p || (saw_p2p_frame && transport.p2p_udp_datagrams_received > 0) // 条件判断
                { // 开始代码块
                    break; // 跳出循环
                } // 结束代码块
            } // 结束代码块
            ControllerEvent::FrameDecodeFailed(error) => { // 匹配分支处理
                println!("frame decode failed: {error}"); // 输出控制台信息
            } // 结束代码块
            ControllerEvent::Notice(level, text) => { // 匹配分支处理
                println!("notice {level:?}: {text}"); // 输出控制台信息
            } // 结束代码块
            ControllerEvent::SecureDesktop { // 执行语句
                active, // 传入或列举 active
                interactive, // 传入或列举 interactive
                reason, // 传入或列举 reason
            } => { // 匹配分支处理
                println!("secure desktop active={active} interactive={interactive}: {reason}"); // 输出控制台信息
            } // 结束代码块
            ControllerEvent::Latency(ms) => println!("latency {} ms", ms), // 匹配分支处理
            ControllerEvent::ClipboardText(_) => {} // 匹配分支处理
            ControllerEvent::Transport(stats) => { // 匹配分支处理
                println!( // 输出控制台信息
                    "transport p2p_active={} generation={} p2p_frames={} relay_frames={} \
                     udp_sent={} udp_received={} p2p_bytes={} fallback={:?}", // 执行语句
                    stats.p2p_active, // 执行语句
                    stats.generation, // 执行语句
                    stats.p2p_frames, // 执行语句
                    stats.relay_frames, // 执行语句
                    stats.p2p_udp_datagrams_sent, // 执行语句
                    stats.p2p_udp_datagrams_received, // 执行语句
                    stats.p2p_bytes_received, // 执行语句
                    stats.fallback_reason // 执行语句
                ); // 执行语句
                saw_p2p_frame |= stats.p2p_frames > 0; // 执行语句
                transport = stats; // 赋值 transport
                if frame.is_some() // 条件判断
                    && (!args.require_p2p // 执行语句
                        || (saw_p2p_frame && transport.p2p_udp_datagrams_received > 0)) // 执行语句
                { // 开始代码块
                    break; // 跳出循环
                } // 结束代码块
            } // 结束代码块
            ControllerEvent::FileOffer { // 执行语句
                transfer_id, // 传入或列举 transfer_id
                name, // 传入或列举 name
                size, // 传入或列举 size
                sha256, // 传入或列举 sha256
            } => { // 匹配分支处理
                println!( // 输出控制台信息
                    "file offer id={transfer_id} name={name} size={size} sha256={}", // 执行语句
                    sha256 // 执行语句
                        .map(|value| hex::encode(value)) // 映射转换值
                        .unwrap_or_else(|| "pending".into()) // 调用方法 unwrap_or_else
                ); // 执行语句
                file_offers.push((transfer_id, name, size, sha256)); // 执行语句
            } // 结束代码块
            ControllerEvent::FileProgress { // 执行语句
                transfer_id, // 传入或列举 transfer_id
                direction, // 传入或列举 direction
                name, // 传入或列举 name
                transferred, // 传入或列举 transferred
                total, // 传入或列举 total
            } => { // 匹配分支处理
                println!( // 输出控制台信息
                    "file progress id={transfer_id} direction={direction:?} name={name} \
                     transferred={transferred}/{total}" // 执行语句
                ); // 执行语句
            } // 结束代码块
            ControllerEvent::FileCompleted { // 执行语句
                transfer_id, // 传入或列举 transfer_id
                direction, // 传入或列举 direction
                name, // 传入或列举 name
                path, // 传入或列举 path
                .. // 链式调用
            } => { // 匹配分支处理
                println!( // 输出控制台信息
                    "file completed id={transfer_id} direction={direction:?} name={name} \
                     path={}", // 执行语句
                    path.display() // 执行语句
                ); // 执行语句
            } // 结束代码块
            ControllerEvent::FileFailed { // 执行语句
                transfer_id, // 传入或列举 transfer_id
                direction, // 传入或列举 direction
                name, // 传入或列举 name
                error, // 传入或列举 error
            } => { // 匹配分支处理
                println!( // 输出控制台信息
                    "file failed id={transfer_id} direction={direction:?} name={name} \
                     error={error}" // 执行语句
                ); // 执行语句
            } // 结束代码块
            ControllerEvent::Status(_) => {} // 匹配分支处理
            ControllerEvent::Route(route) => { // 匹配分支处理
                println!( // 输出控制台信息
                    "route family={} remote={} rtt={:?}ms alt={}({:?}ms) reason={}", // 执行语句
                    route.family, // 执行语句
                    route.remote, // 执行语句
                    route.rtt_ms, // 执行语句
                    route.alt_family, // 执行语句
                    route.alt_rtt_ms, // 执行语句
                    route.reason, // 执行语句
                ); // 执行语句
            } // 结束代码块
            ControllerEvent::Cursor(_) => {} // 匹配分支处理
            ControllerEvent::CursorShape(_) => {} // 匹配分支处理
            ControllerEvent::PlainVideoEnabled => {} // 匹配分支处理
        } // 结束代码块
    } // 结束代码块

    if !connected { // 条件判断
        return Err("未收到 Connected 状态".into()); // 返回结果
    } // 结束代码块
    let mut frame = frame.ok_or_else(|| "未收到真实远程帧".to_string())?; // 声明可变变量 frame
    if args.require_p2p && !saw_p2p_frame { // 条件判断
        return Err("配置了 --require-p2p，但未收到 UDP P2P 数据帧".into()); // 返回结果
    } // 结束代码块
    if args.reconnect { // 条件判断
        let first = frame; // 绑定变量 first
        write_marker(args.marker.as_deref())?; // 调用 write_marker
        println!("first session frame seq={}", first.seq); // 输出控制台信息
        save_png(&args.output, &first)?; // 调用 save_png
        let second = wait_for_reconnect(&mut session, deadline).await?; // 绑定变量 second
        println!("second session frame seq={}", second.seq); // 输出控制台信息
        frame = second; // 赋值 frame
    } // 结束代码块
    if frame.width == 0 // 条件判断
        || frame.height == 0 // 执行语句
        || frame.rgba.len() != (frame.width * frame.height * 4) as usize // 执行语句
    { // 开始代码块
        return Err("远程帧尺寸或 RGBA 长度无效".into()); // 返回结果
    } // 结束代码块
    save_png(&args.output, &frame)?; // 调用 save_png

    #[cfg(windows)] // 条件编译属性
    if !args.frames_only { // 条件判断
        let monitor = monitor_info.ok_or_else(|| "未收到显示器信息".to_string())?; // 绑定变量 monitor
        verify_local_input(&mut session, &frame, &monitor).await?; // 调用 verify_local_input
    } // 结束代码块

    if let Some(upload_path) = args.upload.clone() { // 模式匹配条件分支
        let expected_sha = aurora_viewer::file_service::hash_file(&upload_path) // 绑定变量 expected_sha
            .map_err(|err| format!("计算上传文件哈希失败: {err}"))?; // 错误处理与转换
        let expected_size = std::fs::metadata(&upload_path) // 绑定变量 expected_size
            .map_err(|err| format!("读取上传文件信息失败: {err}"))? // 错误处理与转换
            .len(); // 调用方法 len
        session // 执行语句
            .commands // 调用方法 commands
            .send(ControllerCommand::FileUpload(upload_path.clone())) // 调用方法 send
            .await // 等待异步操作完成
            .map_err(|_| "发送文件上传命令失败".to_string())?; // 错误处理与转换
        let (saved_path, saved_name, saved_sha) = // 解构绑定变量
            wait_for_file_completion(&mut session, FileDirection::Upload, deadline).await?; // 调用 wait_for_file_completion
        if saved_sha != expected_sha { // 条件判断
            return Err(format!( // 返回结果
                "上传完成事件哈希不一致: expected={} actual={}", // 执行语句
                hex::encode(expected_sha), // 字段/参数 hex
                hex::encode(saved_sha) // 字段/参数 hex
            )); // 执行语句
        } // 结束代码块
        println!( // 输出控制台信息
            "file upload name={saved_name} bytes={expected_size} sha256={} local={}", // 执行语句
            hex::encode(expected_sha), // 字段/参数 hex
            saved_path.display() // 执行语句
        ); // 执行语句
    } // 结束代码块

    if let Some(download_name) = args.download.clone() { // 模式匹配条件分支
        let (transfer_id, _name, size, expected_sha) = // 解构绑定变量
            wait_for_file_offer(&mut session, &download_name, &mut file_offers, deadline).await?; // 调用 wait_for_file_offer
        session // 执行语句
            .commands // 调用方法 commands
            .send(ControllerCommand::FileAccept { transfer_id }) // 调用方法 send
            .await // 等待异步操作完成
            .map_err(|_| "发送文件接收命令失败".to_string())?; // 错误处理与转换
        let (path, saved_name, saved_sha) = // 解构绑定变量
            wait_for_file_completion(&mut session, FileDirection::Download, deadline).await?; // 调用 wait_for_file_completion
        let actual_sha = // 绑定变量 actual_sha
            aurora_viewer::file_service::hash_file(&path).map_err(|err| format!("计算下载文件哈希失败: {err}"))?; // 字段/参数 aurora_viewer
        let expected = expected_sha.unwrap_or(saved_sha); // 绑定变量 expected
        if saved_sha != expected || actual_sha != expected { // 条件判断
            return Err(format!( // 返回结果
                "下载文件哈希不一致: offer={} event={} disk={}", // 执行语句
                expected_sha // 执行语句
                    .map(|value| hex::encode(value)) // 映射转换值
                    .unwrap_or_else(|| "pending".into()), // 调用方法 unwrap_or_else
                hex::encode(saved_sha), // 字段/参数 hex
                hex::encode(actual_sha) // 字段/参数 hex
            )); // 执行语句
        } // 结束代码块
        println!( // 输出控制台信息
            "file download name={saved_name} bytes={size} sha256={} path={}", // 执行语句
            hex::encode(actual_sha), // 字段/参数 hex
            path.display() // 执行语句
        ); // 执行语句
    } // 结束代码块

    if let Some(hold) = args.hold { // 模式匹配条件分支
        // 交互观察窗口：在会话保持期间围绕屏幕中心轻微晃动指针，以验证
        // 被控端的输入驱动捕获，并在较新被控端上覆盖仅发送脏矩形区域的
        // 局部帧传输路径。
        let monitor_id = frame.monitor_id; // 绑定变量 monitor_id
        let hold_started = Instant::now(); // 绑定变量 hold_started
        let hold_deadline = hold_started + hold; // 绑定变量 hold_deadline
        let mut step = 0_f64; // 声明可变变量 step
        let mut observed = Vec::new(); // 声明可变变量 observed
        let mut hold_bytes: u64 = 0; // 声明可变变量 hold_bytes
        let mut hold_p2p_frames: u64 = 0; // 声明可变变量 hold_p2p_frames
        let mut hold_relay_frames: u64 = 0; // 声明可变变量 hold_relay_frames
        let mut hold_full_frames: u64 = 0; // 声明可变变量 hold_full_frames
        let mut hold_partial_frames: u64 = 0; // 声明可变变量 hold_partial_frames
        let mut hold_intervals_ms: Vec<u64> = Vec::new(); // 声明可变变量 hold_intervals_ms
        let mut prev_at: Option<Instant> = None; // 声明可变变量 prev_at
        let mut last_codec = frame.codec; // 声明可变变量 last_codec
        let mut last_latency_ms: Option<u32> = None; // 声明可变变量 last_latency_ms
        while Instant::now() < hold_deadline { // 条件循环
            if !args.frames_only { // 条件判断
                step += 1.0; // 执行语句
                session // 执行语句
                    .commands // 调用方法 commands
                    .send(ControllerCommand::PointerMove { // 调用方法 send
                        monitor_id, // 传入或列举 monitor_id
                        x: (0.50 + (step * 0.9).sin() * 0.04).clamp(0.0, 1.0), // 字段/参数 x
                        y: (0.50 + (step * 0.7).cos() * 0.04).clamp(0.0, 1.0), // 字段/参数 y
                    }) // 结束代码块
                    .await // 等待异步操作完成
                    .map_err(|_| "hold 阶段发送鼠标移动失败".to_string())?; // 错误处理与转换
            } // 结束代码块
            while let Ok(event) = session.events.try_recv() { // 模式匹配循环
                match event { // 模式匹配分支
                    ControllerEvent::Status(ControllerStatus::Stopped(reason)) // 执行语句
                    | ControllerEvent::Status(ControllerStatus::AuthFailed(reason)) => { // 匹配分支处理
                        return Err(format!("hold 阶段会话终止: {reason}")); // 返回结果
                    } // 结束代码块
                    ControllerEvent::Transport(stats) => { // 匹配分支处理
                        transport = stats; // 赋值 transport
                    } // 结束代码块
                    ControllerEvent::Latency(ms) => { // 匹配分支处理
                        last_latency_ms = Some(ms); // 赋值 last_latency_ms
                    } // 结束代码块
                    ControllerEvent::Notice(level, text) => { // 匹配分支处理
                        println!("hold notice {level:?}: {text}"); // 输出控制台信息
                    } // 结束代码块
                    ControllerEvent::Frame(remote) => { // 匹配分支处理
                        let now = remote.received_at; // 绑定变量 now
                        if let Some(prev) = prev_at { // 模式匹配条件分支
                            hold_intervals_ms // 执行语句
                                .push(now.saturating_duration_since(prev).as_millis() as u64); // 追加元素
                        } // 结束代码块
                        prev_at = Some(now); // 赋值 prev_at
                        hold_bytes = hold_bytes.saturating_add(remote.jpeg_bytes as u64); // 赋值 hold_bytes
                        if remote.via_p2p { // 条件判断
                            hold_p2p_frames += 1; // 执行语句
                        } else { // 否则分支
                            hold_relay_frames += 1; // 执行语句
                        } // 结束代码块
                        let is_full = remote.is_full(); // 绑定变量 is_full
                        if is_full { // 条件判断
                            hold_full_frames += 1; // 执行语句
                        } else { // 否则分支
                            hold_partial_frames += 1; // 执行语句
                        } // 结束代码块
                        last_codec = remote.codec; // 赋值 last_codec
                        observed.push(( // 执行语句
                            remote.seq, // 执行语句
                            remote.frame_width, // 执行语句
                            remote.frame_height, // 执行语句
                            remote.x, // 执行语句
                            remote.y, // 执行语句
                            remote.width, // 执行语句
                            remote.height, // 执行语句
                            is_full, // 传入或列举 is_full
                        )); // 执行语句
                    } // 结束代码块
                    _ => {} // 匹配分支处理
                } // 结束代码块
            } // 结束代码块
            tokio::time::sleep(Duration::from_millis(20)).await; // 字段/参数 tokio
        } // 结束代码块
        let elapsed_secs = hold_started.elapsed().as_secs_f64().max(0.001); // 绑定变量 elapsed_secs
        let total = observed.len() as u64; // 绑定变量 total
        let avg_fps = total as f64 / elapsed_secs; // 绑定变量 avg_fps
        let avg_bitrate_mbps = (hold_bytes as f64 * 8.0) / elapsed_secs / 1_000_000.0; // 绑定变量 avg_bitrate_mbps
        let avg_frame_bytes = if total > 0 { hold_bytes / total } else { 0 }; // 绑定变量 avg_frame_bytes
        hold_intervals_ms.sort_unstable(); // 执行语句
        let pct = |p: usize| -> u64 { // 绑定变量 pct
            if hold_intervals_ms.is_empty() { // 条件判断
                0 // 执行语句
            } else { // 否则分支
                let idx = (hold_intervals_ms.len() - 1) * p / 100; // 绑定变量 idx
                hold_intervals_ms[idx] // 执行语句
            } // 结束代码块
        }; // 结束代码块
        for (seq, fw, fh, x, y, w, h, full) in observed.iter().take(15) { // 遍历循环
            println!( // 输出控制台信息
                "hold frame seq={seq} canvas={fw}x{fh} patch=({x},{y}) {w}x{h} {}", // 执行语句
                if *full { "full" } else { "partial" } // 条件判断
            ); // 执行语句
        } // 结束代码块
        if observed.len() > 15 { // 条件判断
            println!("hold ... ({} more frames)", observed.len() - 15); // 输出控制台信息
        } // 结束代码块
        println!( // 输出控制台信息
            "hold summary frames={total} (full={hold_full_frames} partial={hold_partial_frames}) \
             p2p={hold_p2p_frames} relay={hold_relay_frames} avg_fps={avg_fps:.2} \
             avg_bitrate_mbps={avg_bitrate_mbps:.2} avg_frame_bytes={avg_frame_bytes} \
             total_bytes={hold_bytes} p50_interval_ms={} p95_interval_ms={} \
             codec={last_codec:?} latency_ms={last_latency_ms:?}", // 执行语句
            pct(50), // 调用 pct
            pct(95), // 调用 pct
        ); // 执行语句
    } // 结束代码块

    session.stop(); // 执行语句

    println!("frame seq={}", frame.seq); // 输出控制台信息
    println!("frame size={}x{}", frame.width, frame.height); // 输出控制台信息
    println!("frame monitor={}", frame.monitor_id); // 输出控制台信息
    println!("codec={:?} bytes={}", frame.codec, frame.jpeg_bytes); // 输出控制台信息
    if frame.codec == aurora_proto::proto::Codec::Jpeg { // 条件判断
        println!("jpeg bytes={}", frame.jpeg_bytes); // 输出控制台信息
    } // 结束代码块
    println!("frame via_p2p={}", frame.via_p2p); // 输出控制台信息
    println!( // 输出控制台信息
        "p2p active={} generation={} frames={} relay_frames={} udp_sent={} udp_received={} \
         p2p_bytes_received={} fallback={:?}", // 执行语句
        transport.p2p_active, // 执行语句
        transport.generation, // 执行语句
        transport.p2p_frames, // 执行语句
        transport.relay_frames, // 执行语句
        transport.p2p_udp_datagrams_sent, // 执行语句
        transport.p2p_udp_datagrams_received, // 执行语句
        transport.p2p_bytes_received, // 执行语句
        transport.fallback_reason // 执行语句
    ); // 执行语句
    println!("elapsed ms={}", started.elapsed().as_millis()); // 输出控制台信息
    if args.frames_only { // 条件判断
        println!("input skipped (--frames-only)"); // 输出控制台信息
    } // 结束代码块
    println!("png={}", args.output.display()); // 输出控制台信息
    Ok(()) // 返回成功结果
} // 结束代码块

#[cfg(windows)] // 条件编译属性
async fn verify_local_input( // 定义异步函数 verify_local_input
    session: &mut ControllerSession, // 字段/参数 session
    frame: &aurora_viewer::RemoteFrame, // 字段/参数 frame
    monitor: &aurora_proto::proto::MonitorInfo, // 字段/参数 monitor
) -> Result<(), String> { // 执行语句
    let before = cursor_position()?; // 绑定变量 before
    let (target_x, target_y) = pick_target(frame.width, frame.height, monitor, before); // 解构绑定变量
    session // 执行语句
        .commands // 调用方法 commands
        .send(ControllerCommand::PointerMove { // 调用方法 send
            monitor_id: frame.monitor_id, // 字段/参数 monitor_id
            x: target_x as f64 / frame.width.max(1) as f64, // 字段/参数 x
            y: target_y as f64 / frame.height.max(1) as f64, // 字段/参数 y
        }) // 结束代码块
        .await // 等待异步操作完成
        .map_err(|_| "发送鼠标移动失败".to_string())?; // 错误处理与转换
    barrier(session).await?; // 调用 barrier
    let after_pointer = cursor_position()?; // 绑定变量 after_pointer

    session // 执行语句
        .commands // 调用方法 commands
        .send(ControllerCommand::MouseButton { // 调用方法 send
            button: MouseButton::Left, // 字段/参数 button
            action: MouseEventKind::Up, // 字段/参数 action
        }) // 结束代码块
        .await // 等待异步操作完成
        .map_err(|_| "发送鼠标按键失败".to_string())?; // 错误处理与转换
    barrier(session).await?; // 调用 barrier

    session // 执行语句
        .commands // 调用方法 commands
        .send(ControllerCommand::Key(KeyEvent::Down { // 调用方法 send
            key: "ShiftLeft".into(), // 字段/参数 key
        })) // 执行语句
        .await // 等待异步操作完成
        .map_err(|_| "发送按键按下失败".to_string())?; // 错误处理与转换
    barrier(session).await?; // 调用 barrier
    let key_injected = key_is_down(0x10); // 绑定变量 key_injected
    session // 执行语句
        .commands // 调用方法 commands
        .send(ControllerCommand::Key(KeyEvent::Up { // 调用方法 send
            key: "ShiftLeft".into(), // 字段/参数 key
        })) // 执行语句
        .await // 等待异步操作完成
        .map_err(|_| "发送按键抬起失败".to_string())?; // 错误处理与转换
    barrier(session).await?; // 调用 barrier
    let key_released = !key_is_down(0x10); // 绑定变量 key_released

    session // 执行语句
        .commands // 调用方法 commands
        .send(ControllerCommand::Key(KeyEvent::Down { // 调用方法 send
            key: "ControlLeft".into(), // 字段/参数 key
        })) // 执行语句
        .await // 等待异步操作完成
        .map_err(|_| "发送 Ctrl 按下失败".to_string())?; // 错误处理与转换
    session // 执行语句
        .commands // 调用方法 commands
        .send(ControllerCommand::Key(KeyEvent::Down { // 调用方法 send
            key: "KeyC".into(), // 字段/参数 key
        })) // 执行语句
        .await // 等待异步操作完成
        .map_err(|_| "发送 C 按下失败".to_string())?; // 错误处理与转换
    barrier(session).await?; // 调用 barrier
    let ctrl_c_down = key_is_down(0x11) && key_is_down(0x43); // 绑定变量 ctrl_c_down
    session // 执行语句
        .commands // 调用方法 commands
        .send(ControllerCommand::Key(KeyEvent::Up { key: "KeyC".into() })) // 调用方法 send
        .await // 等待异步操作完成
        .map_err(|_| "发送 C 抬起失败".to_string())?; // 错误处理与转换
    session // 执行语句
        .commands // 调用方法 commands
        .send(ControllerCommand::Key(KeyEvent::Up { // 调用方法 send
            key: "ControlLeft".into(), // 字段/参数 key
        })) // 执行语句
        .await // 等待异步操作完成
        .map_err(|_| "发送 Ctrl 抬起失败".to_string())?; // 错误处理与转换
    barrier(session).await?; // 调用 barrier
    let ctrl_c_released = !key_is_down(0x11) && !key_is_down(0x43); // 绑定变量 ctrl_c_released

    let moved = before != after_pointer; // 绑定变量 moved
    println!( // 输出控制台信息
        "input cursor_before={before:?} cursor_after_pointer={after_pointer:?} \
         moved={moved} \
         key_injected={key_injected} key_released={key_released} \
         ctrl_c_down={ctrl_c_down} ctrl_c_released={ctrl_c_released}" // 执行语句
    ); // 执行语句
    if !moved { // 条件判断
        return Err("真实鼠标注入未改变系统光标位置".into()); // 返回结果
    } // 结束代码块
    if !key_injected { // 条件判断
        return Err("真实按键注入未被本机接收".into()); // 返回结果
    } // 结束代码块
    if !key_released { // 条件判断
        return Err("真实按键抬起未被本机接收".into()); // 返回结果
    } // 结束代码块
    if !ctrl_c_down { // 条件判断
        return Err("真实 Ctrl+C 组合键按下未被本机接收".into()); // 返回结果
    } // 结束代码块
    if !ctrl_c_released { // 条件判断
        return Err("真实 Ctrl+C 组合键抬起未被本机接收".into()); // 返回结果
    } // 结束代码块
    Ok(()) // 返回成功结果
} // 结束代码块

fn save_png(path: &std::path::Path, frame: &aurora_viewer::RemoteFrame) -> Result<(), String> { // 定义函数 save_png
    if let Some(parent) = path.parent() { // 模式匹配条件分支
        if !parent.as_os_str().is_empty() { // 条件判断
            std::fs::create_dir_all(parent).map_err(|err| format!("创建输出目录失败: {err}"))?; // 字段/参数 std
        } // 结束代码块
    } // 结束代码块
    image::save_buffer( // 字段/参数 image
        path, // 传入或列举 path
        &frame.rgba, // 执行语句
        frame.width, // 执行语句
        frame.height, // 执行语句
        image::ColorType::Rgba8, // 字段/参数 image
    ) // 结束代码块
    .map_err(|err| format!("保存 PNG 失败: {err}")) // 错误处理与转换
} // 结束代码块

fn write_marker(path: Option<&std::path::Path>) -> Result<(), String> { // 定义函数 write_marker
    let Some(path) = path else { // 绑定变量 Some
        return Ok(()); // 返回结果
    }; // 结束代码块
    if let Some(parent) = path.parent() { // 模式匹配条件分支
        if !parent.as_os_str().is_empty() { // 条件判断
            std::fs::create_dir_all(parent).map_err(|err| format!("创建标记目录失败: {err}"))?; // 字段/参数 std
        } // 结束代码块
    } // 结束代码块
    std::fs::write(path, b"first-frame\n").map_err(|err| format!("写入标记失败: {err}")) // 字段/参数 std
} // 结束代码块

async fn wait_for_reconnect( // 定义异步函数 wait_for_reconnect
    session: &mut ControllerSession, // 字段/参数 session
    deadline: tokio::time::Instant, // 字段/参数 deadline
) -> Result<aurora_viewer::RemoteFrame, String> { // 执行语句
    let mut saw_disconnect = false; // 声明可变变量 saw_disconnect
    let mut saw_connected = false; // 声明可变变量 saw_connected
    loop { // 持续循环
        let event = tokio::time::timeout_at(deadline, session.events.recv()) // 绑定变量 event
            .await // 等待异步操作完成
            .map_err(|_| "等待断线重连超时".to_string())? // 错误处理与转换
            .ok_or_else(|| "控制器事件通道已关闭".to_string())?; // 错误处理与转换
        match event { // 模式匹配分支
            ControllerEvent::Status(ControllerStatus::Reconnecting { attempt, reason }) => { // 匹配分支处理
                saw_disconnect = true; // 赋值 saw_disconnect
                println!("reconnect attempt={attempt} reason={reason}"); // 输出控制台信息
            } // 结束代码块
            ControllerEvent::Status(ControllerStatus::Connected { host, .. }) => { // 匹配分支处理
                if saw_disconnect { // 条件判断
                    saw_connected = true; // 赋值 saw_connected
                    println!("reconnected host={host}"); // 输出控制台信息
                } // 结束代码块
            } // 结束代码块
            ControllerEvent::Status(ControllerStatus::AuthFailed(reason)) => { // 匹配分支处理
                return Err(format!("重连认证失败: {reason}")); // 返回结果
            } // 结束代码块
            ControllerEvent::Status(ControllerStatus::Stopped(reason)) => { // 匹配分支处理
                return Err(format!("重连期间会话停止: {reason}")); // 返回结果
            } // 结束代码块
            ControllerEvent::Frame(frame) if saw_connected => return Ok(frame), // 匹配分支处理
            ControllerEvent::Notice(level, text) => println!("notice {level:?}: {text}"), // 匹配分支处理
            _ => {} // 匹配分支处理
        } // 结束代码块
    } // 结束代码块
} // 结束代码块

async fn wait_for_file_offer( // 定义异步函数 wait_for_file_offer
    session: &mut ControllerSession, // 字段/参数 session
    wanted_name: &str, // 字段/参数 wanted_name
    offers: &mut Vec<(u32, String, u64, Option<[u8; 32]>)>, // 字段/参数 offers
    deadline: tokio::time::Instant, // 字段/参数 deadline
) -> Result<(u32, String, u64, Option<[u8; 32]>), String> { // 执行语句
    if let Some(found) = offers // 模式匹配条件分支
        .iter() // 调用方法 iter
        .find(|(_, name, _, _)| name == wanted_name) // 调用方法 find
        .cloned() // 调用方法 cloned
    { // 开始代码块
        return Ok(found); // 返回结果
    } // 结束代码块
    loop { // 持续循环
        let event = tokio::time::timeout_at(deadline, session.events.recv()) // 绑定变量 event
            .await // 等待异步操作完成
            .map_err(|_| format!("等待文件提议超时: {wanted_name}"))? // 错误处理与转换
            .ok_or_else(|| "控制器事件通道已关闭".to_string())?; // 错误处理与转换
        match event { // 模式匹配分支
            ControllerEvent::FileOffer { // 执行语句
                transfer_id, // 传入或列举 transfer_id
                name, // 传入或列举 name
                size, // 传入或列举 size
                sha256, // 传入或列举 sha256
            } => { // 匹配分支处理
                println!( // 输出控制台信息
                    "file offer id={transfer_id} name={name} size={size} sha256={}", // 执行语句
                    sha256 // 执行语句
                        .map(|value| hex::encode(value)) // 映射转换值
                        .unwrap_or_else(|| "pending".into()) // 调用方法 unwrap_or_else
                ); // 执行语句
                if name == wanted_name { // 条件判断
                    return Ok((transfer_id, name, size, sha256)); // 返回结果
                } // 结束代码块
                offers.push((transfer_id, name, size, sha256)); // 执行语句
            } // 结束代码块
            ControllerEvent::Status(ControllerStatus::Stopped(reason)) => { // 匹配分支处理
                return Err(format!("等待文件提议时会话停止: {reason}")); // 返回结果
            } // 结束代码块
            ControllerEvent::Status(ControllerStatus::AuthFailed(reason)) => { // 匹配分支处理
                return Err(format!("等待文件提议时认证失败: {reason}")); // 返回结果
            } // 结束代码块
            ControllerEvent::Status(ControllerStatus::Reconnecting { reason, .. }) => { // 匹配分支处理
                return Err(format!("等待文件提议时连接中断: {reason}")); // 返回结果
            } // 结束代码块
            _ => {} // 匹配分支处理
        } // 结束代码块
    } // 结束代码块
} // 结束代码块

async fn wait_for_file_completion( // 定义异步函数 wait_for_file_completion
    session: &mut ControllerSession, // 字段/参数 session
    direction: FileDirection, // 字段/参数 direction
    deadline: tokio::time::Instant, // 字段/参数 deadline
) -> Result<(PathBuf, String, [u8; 32]), String> { // 执行语句
    loop { // 持续循环
        let event = tokio::time::timeout_at(deadline, session.events.recv()) // 绑定变量 event
            .await // 等待异步操作完成
            .map_err(|_| format!("等待文件传输完成超时: {direction:?}"))? // 错误处理与转换
            .ok_or_else(|| "控制器事件通道已关闭".to_string())?; // 错误处理与转换
        match event { // 模式匹配分支
            ControllerEvent::FileCompleted { // 执行语句
                direction: event_direction, // 字段/参数 direction
                name, // 传入或列举 name
                path, // 传入或列举 path
                sha256, // 传入或列举 sha256
                .. // 链式调用
            } if event_direction == direction => return Ok((path, name, sha256)), // 匹配分支处理
            ControllerEvent::FileFailed { // 执行语句
                direction: event_direction, // 字段/参数 direction
                name, // 传入或列举 name
                error, // 传入或列举 error
                .. // 链式调用
            } if event_direction == direction => { // 匹配分支处理
                return Err(format!("文件传输失败: {name} · {error}")); // 返回结果
            } // 结束代码块
            ControllerEvent::Status(ControllerStatus::Stopped(reason)) => { // 匹配分支处理
                return Err(format!("文件传输时会话停止: {reason}")); // 返回结果
            } // 结束代码块
            ControllerEvent::Status(ControllerStatus::AuthFailed(reason)) => { // 匹配分支处理
                return Err(format!("文件传输时认证失败: {reason}")); // 返回结果
            } // 结束代码块
            ControllerEvent::Status(ControllerStatus::Reconnecting { reason, .. }) => { // 匹配分支处理
                return Err(format!("文件传输时连接中断: {reason}")); // 返回结果
            } // 结束代码块
            ControllerEvent::FileProgress { // 执行语句
                direction: event_direction, // 字段/参数 direction
                transferred, // 传入或列举 transferred
                total, // 传入或列举 total
                .. // 链式调用
            } if event_direction == direction => { // 匹配分支处理
                println!("file progress {event_direction:?} {transferred}/{total}"); // 输出控制台信息
            } // 结束代码块
            _ => {} // 匹配分支处理
        } // 结束代码块
    } // 结束代码块
} // 结束代码块

#[cfg(windows)] // 条件编译属性
fn pick_target( // 定义函数 pick_target
    frame_width: u32, // 字段/参数 frame_width
    frame_height: u32, // 字段/参数 frame_height
    monitor: &aurora_proto::proto::MonitorInfo, // 字段/参数 monitor
    current: (i32, i32), // 字段/参数 current
) -> (u32, u32) { // 执行语句
    let scale = if monitor.scale_factor.is_finite() && monitor.scale_factor > 0.0 { // 绑定变量 scale
        monitor.scale_factor as f64 // 执行语句
    } else { // 否则分支
        1.0 // 执行语句
    }; // 结束代码块
    let logical_width = (monitor.width as f64 / scale).round().max(1.0); // 绑定变量 logical_width
    let logical_height = (monitor.height as f64 / scale).round().max(1.0); // 绑定变量 logical_height
    for (nx, ny) in [(0.16, 0.22), (0.78, 0.72), (0.42, 0.58)] { // 遍历循环
        let screen_x = monitor.x + (nx * (logical_width - 1.0)).round() as i32; // 绑定变量 screen_x
        let screen_y = monitor.y + (ny * (logical_height - 1.0)).round() as i32; // 绑定变量 screen_y
        if (screen_x - current.0).abs() + (screen_y - current.1).abs() > 32 { // 条件判断
            return ( // 返回结果
                (nx * frame_width.saturating_sub(1) as f64).round() as u32, // 执行语句
                (ny * frame_height.saturating_sub(1) as f64).round() as u32, // 执行语句
            ); // 执行语句
        } // 结束代码块
    } // 结束代码块
    (frame_width / 2, frame_height / 2) // 执行语句
} // 结束代码块

#[cfg(windows)] // 条件编译属性
async fn barrier(session: &mut ControllerSession) -> Result<(), String> { // 定义异步函数 barrier
    session // 执行语句
        .commands // 调用方法 commands
        .send(ControllerCommand::Ping) // 调用方法 send
        .await // 等待异步操作完成
        .map_err(|_| "发送往返屏障失败".to_string())?; // 错误处理与转换
    let deadline = tokio::time::Instant::now() + Duration::from_secs(30); // 绑定变量 deadline
    loop { // 持续循环
        let event = tokio::time::timeout_at(deadline, session.events.recv()) // 绑定变量 event
            .await // 等待异步操作完成
            .map_err(|_| "等待输入处理确认超时".to_string())? // 错误处理与转换
            .ok_or_else(|| "控制器事件通道已关闭".to_string())?; // 错误处理与转换
        match event { // 模式匹配分支
            ControllerEvent::Latency(ms) => { // 匹配分支处理
                println!("barrier latency={ms} ms"); // 输出控制台信息
                return Ok(()); // 返回结果
            } // 结束代码块
            ControllerEvent::Status(ControllerStatus::Stopped(reason)) => { // 匹配分支处理
                return Err(format!("会话提前停止: {reason}")); // 返回结果
            } // 结束代码块
            ControllerEvent::Status(ControllerStatus::AuthFailed(reason)) => { // 匹配分支处理
                return Err(format!("认证失败: {reason}")); // 返回结果
            } // 结束代码块
            _ => {} // 匹配分支处理
        } // 结束代码块
    } // 结束代码块
} // 结束代码块
