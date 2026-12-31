//! 跨平台剪贴板文本与图片同步服务（对应 Java 工程中的 `com.aurora.client.service` 包）。

use std::{ // 引入模块 std::
    sync::mpsc::{self, RecvTimeoutError}, // 字段/参数 sync
    thread, // 传入或列举 thread
    time::Duration, // 字段/参数 time
}; // 结束代码块

use aurora_proto::proto::{MAX_IMAGE_CLIPBOARD, MAX_IMAGE_CLIPBOARD_PIXELS, MAX_TEXT_CLIPBOARD}; // 引入模块 aurora_proto::proto::
pub use aurora_client_core::model::{ClipboardEvent, ClipboardImage}; // 引入模块 aurora_client_core::model::
use image::ImageEncoder; // 引入模块 image::ImageEncoder
use tokio::sync::mpsc::{self as tokio_mpsc, error::TrySendError}; // 引入模块 tokio::sync::mpsc::
use tracing::{debug, warn}; // 引入模块 tracing::

const POLL_INTERVAL: Duration = Duration::from_millis(700); // 定义常量 POLL_INTERVAL
const EVENT_QUEUE: usize = 4; // 定义常量 EVENT_QUEUE
const COMMAND_QUEUE: usize = 4; // 定义常量 COMMAND_QUEUE
/// 小于此边长的图片不再继续缩放；若畸形载荷仍超过字节上限，则直接丢弃。
const DOWNSCALE_MIN_SIDE: u32 = 64; // 定义常量 DOWNSCALE_MIN_SIDE
const DOWNSCALE_FACTOR: f32 = 0.75; // 定义常量 DOWNSCALE_FACTOR

enum Command { // 定义枚举 Command
    SetText(String), // 调用 SetText
    SetImage(ClipboardImage), // 调用 SetImage
} // 结束代码块

/// 将操作系统剪贴板桥接到异步会话。
///
/// `arboard::Clipboard` 运行在独立的阻塞线程上，避免 Windows 剪贴板所有权和
/// Linux 选区所有权绑定到可能随时在 await 点被重新调度的 tokio 工作线程。
pub struct ClipboardBridge { // 定义结构体 ClipboardBridge
    commands: Option<mpsc::SyncSender<Command>>, // 字段/参数 commands
    events: Option<tokio_mpsc::Receiver<ClipboardEvent>>, // 字段/参数 events
} // 结束代码块

impl ClipboardBridge { // 实现方法或特征
    pub fn start(enabled: bool) -> Self { // 定义公开函数 start
        #[cfg(target_os = "android")] // 条件编译属性
        { // 开始代码块
            // Android 上 arboard 无系统剪贴板后端，且本地权限模型不允许
            // 后台轮询系统剪贴板。桥接保持"已禁用"状态：不派发、不接收。
            let _ = enabled; // 绑定变量 _
            return Self { // 返回结果
                commands: None, // 字段/参数 commands
                events: None, // 字段/参数 events
            }; // 结束代码块
        } // 结束代码块
        #[cfg(not(target_os = "android"))] // 条件编译属性
        { // 开始代码块
            if !enabled { // 条件判断
                return Self { // 返回结果
                    commands: None, // 字段/参数 commands
                    events: None, // 字段/参数 events
                }; // 结束代码块
            } // 结束代码块
            let (command_tx, command_rx) = mpsc::sync_channel(COMMAND_QUEUE); // 解构绑定变量
            let (event_tx, event_rx) = tokio_mpsc::channel(EVENT_QUEUE); // 解构绑定变量
            match thread::Builder::new() // 模式匹配分支
                .name("aurora-clipboard".into()) // 调用方法 name
                .spawn(move || clipboard_worker(command_rx, event_tx)) // 调用方法 spawn
            { // 开始代码块
                Ok(_) => Self { // 返回成功结果
                    commands: Some(command_tx), // 字段/参数 commands
                    events: Some(event_rx), // 字段/参数 events
                }, // 结束代码块
                Err(error) => { // 返回错误结果
                    warn!(%error, "clipboard thread failed to start"); // 记录运行日志
                    Self { // 构造或分支 Self
                        commands: None, // 字段/参数 commands
                        events: None, // 字段/参数 events
                    } // 结束代码块
                } // 结束代码块
            } // 结束代码块
        } // 结束代码块
    } // 结束代码块

    pub fn is_enabled(&self) -> bool { // 定义公开函数 is_enabled
        self.events.is_some() // 执行语句
    } // 结束代码块

    pub async fn recv(&mut self) -> Option<ClipboardEvent> { // 定义公开异步函数 recv
        match self.events.as_mut() { // 模式匹配分支
            Some(events) => events.recv().await, // 构造有值选项
            None => std::future::pending::<Option<ClipboardEvent>>().await, // 匹配分支处理
        } // 结束代码块
    } // 结束代码块

    pub fn set_text(&self, text: String) { // 定义公开函数 set_text
        if !is_syncable(&text) { // 条件判断
            return; // 返回结果
        } // 结束代码块
        if let Some(commands) = &self.commands { // 模式匹配条件分支
            // 远端更新剪贴板的速度可能快于操作系统应用速度。此时丢弃最新更新
            // 而非让队列无限增长；下次轮询会带来更新的值。
            let _ = commands.try_send(Command::SetText(text)); // 绑定变量 _
        } // 结束代码块
    } // 结束代码块

    /// 将 PNG 编码的 RGBA 图片入队写入操作系统剪贴板。工作线程会校验并转换
    /// 载荷；无效图片将被丢弃。
    pub fn set_image(&self, image: ClipboardImage) { // 定义公开函数 set_image
        if image.png.is_empty() || image.png.len() > MAX_IMAGE_CLIPBOARD { // 条件判断
            return; // 返回结果
        } // 结束代码块
        if let Some(commands) = &self.commands { // 模式匹配条件分支
            let _ = commands.try_send(Command::SetImage(image)); // 绑定变量 _
        } // 结束代码块
    } // 结束代码块

    pub fn shutdown(&mut self) { // 定义公开函数 shutdown
        self.commands = None; // 赋值 self.commands
        self.events = None; // 赋值 self.events
    } // 结束代码块
} // 结束代码块

#[cfg(not(target_os = "android"))] // 条件编译属性
fn clipboard_worker(commands: mpsc::Receiver<Command>, events: tokio_mpsc::Sender<ClipboardEvent>) { // 定义函数 clipboard_worker
    let mut clipboard = match arboard::Clipboard::new() { // 声明可变变量 clipboard
        Ok(clipboard) => clipboard, // 返回成功结果
        Err(error) => { // 返回错误结果
            warn!(%error, "clipboard unavailable"); // 记录运行日志
            return; // 返回结果
        } // 结束代码块
    }; // 结束代码块
    // 将当前剪贴板内容作为基线，避免开启同步时立刻发送会话开始前已复制的敏感内容。
    let mut last_text = clipboard.get_text().ok().filter(|text| is_syncable(text)); // 声明可变变量 last_text
    let mut last_image = clipboard // 声明可变变量 last_image
        .get_image() // 调用方法 get_image
        .ok() // 调用方法 ok
        .and_then(|image| encode_image(image.width, image.height, &image.bytes)) // 映射转换值
        .map(|image| image.png); // 映射转换值
    loop { // 持续循环
        match commands.recv_timeout(POLL_INTERVAL) { // 模式匹配分支
            Ok(Command::SetText(text)) => { // 返回成功结果
                if !is_syncable(&text) { // 条件判断
                    continue; // 跳过本轮继续循环
                } // 结束代码块
                match clipboard.set_text(text.clone()) { // 模式匹配分支
                    Ok(()) => { // 返回成功结果
                        last_text = Some(text); // 赋值 last_text
                        last_image = None; // 赋值 last_image
                    } // 结束代码块
                    Err(error) => debug!(%error, "clipboard set failed"), // 返回错误结果
                } // 结束代码块
            } // 结束代码块
            Ok(Command::SetImage(image)) => match decode_image(&image) { // 返回成功结果
                Ok(rgba) => { // 返回成功结果
                    let data = arboard::ImageData { // 绑定变量 data
                        width: image.width as usize, // 字段/参数 width
                        height: image.height as usize, // 字段/参数 height
                        bytes: rgba.into(), // 字段/参数 bytes
                    }; // 结束代码块
                    match clipboard.set_image(data) { // 模式匹配分支
                        Ok(()) => { // 返回成功结果
                            last_image = Some(image.png); // 赋值 last_image
                            last_text = None; // 赋值 last_text
                        } // 结束代码块
                        Err(error) => debug!(%error, "clipboard image set failed"), // 返回错误结果
                    } // 结束代码块
                } // 结束代码块
                Err(error) => debug!(%error, "remote clipboard image rejected"), // 返回错误结果
            }, // 结束代码块
            Err(RecvTimeoutError::Timeout) => { // 返回错误结果
                let Ok(text) = clipboard.get_text() else { // 绑定变量 Ok
                    continue; // 跳过本轮继续循环
                }; // 结束代码块
                if is_syncable(&text) && last_text.as_deref() != Some(text.as_str()) { // 条件判断
                    match events.try_send(ClipboardEvent::Text(text.clone())) { // 模式匹配分支
                        Ok(()) => { // 返回成功结果
                            last_text = Some(text); // 赋值 last_text
                            last_image = None; // 赋值 last_image
                        } // 结束代码块
                        Err(TrySendError::Full(_)) => {} // 返回错误结果
                        Err(TrySendError::Closed(_)) => return, // 返回错误结果
                    } // 结束代码块
                    continue; // 跳过本轮继续循环
                } // 结束代码块
                let Ok(raw) = clipboard.get_image() else { // 绑定变量 Ok
                    continue; // 跳过本轮继续循环
                }; // 结束代码块
                let Some(image) = encode_image(raw.width, raw.height, &raw.bytes) else { // 绑定变量 Some
                    continue; // 跳过本轮继续循环
                }; // 结束代码块
                if last_image.as_deref() == Some(image.png.as_slice()) { // 条件判断
                    continue; // 跳过本轮继续循环
                } // 结束代码块
                match events.try_send(ClipboardEvent::Image(image.clone())) { // 模式匹配分支
                    Ok(()) => { // 返回成功结果
                        last_image = Some(image.png); // 赋值 last_image
                        last_text = None; // 赋值 last_text
                    } // 结束代码块
                    Err(TrySendError::Full(_)) => {} // 返回错误结果
                    Err(TrySendError::Closed(_)) => return, // 返回错误结果
                } // 结束代码块
            } // 结束代码块
            Err(RecvTimeoutError::Disconnected) => return, // 返回错误结果
        } // 结束代码块
    } // 结束代码块
} // 结束代码块

/// 校验原始 RGBA 像素并编码为 PNG；若载荷超过传输上限，则逐步缩小直到符合要求。
#[cfg(not(target_os = "android"))] // 条件编译属性
fn encode_image(width: usize, height: usize, rgba: &[u8]) -> Option<ClipboardImage> { // 定义函数 encode_image
    let (width, height) = (u32::try_from(width).ok()?, u32::try_from(height).ok()?); // 解构绑定变量
    if width == 0 // 条件判断
        || height == 0 // 执行语句
        || u64::from(width) * u64::from(height) > MAX_IMAGE_CLIPBOARD_PIXELS // 执行语句
        || rgba.len() != width as usize * height as usize * 4 // 执行语句
    { // 开始代码块
        return None; // 返回结果
    } // 结束代码块
    let mut image = image::RgbaImage::from_raw(width, height, rgba.to_vec())?; // 声明可变变量 image
    let mut png = encode_png(&image)?; // 声明可变变量 png
    while png.len() > MAX_IMAGE_CLIPBOARD { // 条件循环
        let new_width = (image.width() as f32 * DOWNSCALE_FACTOR).floor().max(1.0) as u32; // 绑定变量 new_width
        let new_height = (image.height() as f32 * DOWNSCALE_FACTOR).floor().max(1.0) as u32; // 绑定变量 new_height
        if new_width < DOWNSCALE_MIN_SIDE && new_height < DOWNSCALE_MIN_SIDE { // 条件判断
            warn!( // 记录运行日志
                width, // 传入或列举 width
                height, "clipboard image exceeds the byte cap after downscaling" // 执行语句
            ); // 执行语句
            return None; // 返回结果
        } // 结束代码块
        image = image::imageops::resize( // 赋值 image
            &image, // 执行语句
            new_width, // 传入或列举 new_width
            new_height, // 传入或列举 new_height
            image::imageops::FilterType::Triangle, // 字段/参数 image
        ); // 执行语句
        png = encode_png(&image)?; // 赋值 png
    } // 结束代码块
    Some(ClipboardImage { // 构造有值选项
        width: image.width(), // 字段/参数 width
        height: image.height(), // 字段/参数 height
        png, // 传入或列举 png
    }) // 结束代码块
} // 结束代码块

#[cfg(not(target_os = "android"))] // 条件编译属性
fn encode_png(image: &image::RgbaImage) -> Option<Vec<u8>> { // 定义函数 encode_png
    let mut bytes = Vec::new(); // 声明可变变量 bytes
    let encoder = image::codecs::png::PngEncoder::new_with_quality( // 绑定变量 encoder
        &mut bytes, // 执行语句
        image::codecs::png::CompressionType::Fast, // 字段/参数 image
        image::codecs::png::FilterType::Adaptive, // 字段/参数 image
    ); // 执行语句
    encoder // 执行语句
        .write_image( // 调用方法 write_image
            image.as_raw(), // 执行语句
            image.width(), // 执行语句
            image.height(), // 执行语句
            image::ExtendedColorType::Rgba8, // 字段/参数 image
        ) // 结束代码块
        .ok()?; // 调用方法 ok
    Some(bytes) // 构造有值选项
} // 结束代码块

/// 将对端提供的 PNG 解码回 `arboard` 所需的 RGBA 字节。
#[cfg(not(target_os = "android"))] // 条件编译属性
fn decode_image(image: &ClipboardImage) -> Result<Vec<u8>, String> { // 定义函数 decode_image
    if image.width == 0 // 条件判断
        || image.height == 0 // 执行语句
        || u64::from(image.width) * u64::from(image.height) > MAX_IMAGE_CLIPBOARD_PIXELS // 执行语句
    { // 开始代码块
        return Err("out-of-range dimensions".into()); // 返回结果
    } // 结束代码块
    let decoded = image::load_from_memory(&image.png).map_err(|err| err.to_string())?; // 绑定变量 decoded
    if decoded.width() != image.width || decoded.height() != image.height { // 条件判断
        return Err("dimension mismatch".into()); // 返回结果
    } // 结束代码块
    Ok(decoded.to_rgba8().into_raw()) // 返回成功结果
} // 结束代码块

pub fn is_syncable(text: &str) -> bool { // 定义公开函数 is_syncable
    !text.is_empty() && text.len() <= MAX_TEXT_CLIPBOARD // 执行语句
} // 结束代码块

#[cfg(test)] // 仅测试环境编译
mod tests { // 声明子模块 tests
    use super::*; // 引入模块 super::*

    #[test] // 单元测试用例标记
    fn clipboard_text_limits_reject_empty_and_oversized_values() { // 定义函数 clipboard_text_limits_reject_empty_and_oversized_values
        assert!(!is_syncable("")); // 断言校验结果
        assert!(is_syncable("hello")); // 断言校验结果
        assert!(is_syncable(&"x".repeat(MAX_TEXT_CLIPBOARD))); // 断言校验结果
        assert!(!is_syncable(&"x".repeat(MAX_TEXT_CLIPBOARD + 1))); // 断言校验结果
    } // 结束代码块

    #[cfg(not(target_os = "android"))] // 条件编译属性
    #[test] // 单元测试用例标记
    fn image_round_trip_is_lossless_png() { // 定义函数 image_round_trip_is_lossless_png
        let mut rgba = vec![0_u8; 64 * 64 * 4]; // 声明可变变量 rgba
        for y in 0..64_u32 { // 遍历循环
            for x in 0..64_u32 { // 遍历循环
                let index = (y * 64 + x) as usize * 4; // 绑定变量 index
                rgba[index] = x as u8 * 4; // 赋值 rgba[index]
                rgba[index + 1] = y as u8 * 4; // 赋值 rgba[index + 1]
                rgba[index + 2] = 128; // 赋值 rgba[index + 2]
                rgba[index + 3] = 255; // 赋值 rgba[index + 3]
            } // 结束代码块
        } // 结束代码块
        let encoded = encode_image(64, 64, &rgba).expect("encodes"); // 绑定变量 encoded
        assert_eq!(encoded.width, 64); // 断言校验结果
        assert_eq!(encoded.height, 64); // 断言校验结果
        assert!(!encoded.png.is_empty()); // 断言校验结果
        assert!(encoded.png.len() <= MAX_IMAGE_CLIPBOARD); // 断言校验结果
        let decoded = decode_image(&encoded).expect("decodes"); // 绑定变量 decoded
        assert_eq!(decoded, rgba); // 断言校验结果
    } // 结束代码块

    #[cfg(not(target_os = "android"))] // 条件编译属性
    #[test] // 单元测试用例标记
    fn oversized_images_are_downscaled_under_the_cap() { // 定义函数 oversized_images_are_downscaled_under_the_cap
        // Xorshift 噪声会使 PNG 难以压缩，因此原始 6.8 MiB 帧在触发缩放前
        // 仍会高于 4 MiB 上限。
        const SIDE: usize = 1300; // 定义常量 SIDE
        let mut state = 0x9E3779B9_u32; // 声明可变变量 state
        let mut rgba = vec![0_u8; SIDE * SIDE * 4]; // 声明可变变量 rgba
        for byte in rgba.iter_mut() { // 遍历循环
            state ^= state << 13; // 执行语句
            state ^= state >> 17; // 执行语句
            state ^= state << 5; // 执行语句
            *byte = state as u8; // 赋值 *byte
        } // 结束代码块
        let image = encode_image(SIDE, SIDE, &rgba).expect("encode succeeds"); // 绑定变量 image
        assert!(image.png.len() <= MAX_IMAGE_CLIPBOARD); // 断言校验结果
        assert!(image.width < SIDE as u32 && image.height < SIDE as u32); // 断言校验结果
    } // 结束代码块

    #[cfg(not(target_os = "android"))] // 条件编译属性
    #[test] // 单元测试用例标记
    fn malformed_images_are_rejected_on_both_sides() { // 定义函数 malformed_images_are_rejected_on_both_sides
        assert!(encode_image(0, 10, &[]).is_none()); // 断言校验结果
        assert!(encode_image(10, 10, &[0; 10]).is_none()); // 断言校验结果
        assert!(encode_image(70000, 70000, &[0; 8]).is_none()); // 断言校验结果
        assert!(decode_image(&ClipboardImage { // 断言校验结果
            width: 1, // 字段/参数 width
            height: 1, // 字段/参数 height
            png: b"not really a png".to_vec(), // 字段/参数 png
        }) // 结束代码块
        .is_err()); // 调用方法 is_err
        assert!(decode_image(&ClipboardImage { // 断言校验结果
            width: 640, // 字段/参数 width
            height: 480, // 字段/参数 height
            png: vec![0; 8], // 字段/参数 png
        }) // 结束代码块
        .is_err()); // 调用方法 is_err
    } // 结束代码块
} // 结束代码块
