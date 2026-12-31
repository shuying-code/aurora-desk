//! 浏览器端 Aurora Desk 协议核心。
//!
//! 本 crate 编译为 `wasm32-unknown-unknown`，向 `app.js` 暴露精简的原生 C ABI。
//! 它有意直接复用 `aurora-proto`（snow Noise、Argon2id PSK 派生、bincode 封包、
//! `FrameGate` / `FrameAssembler`），而非在 JavaScript 中重新实现线协议。

use std::cell::RefCell; // 引入模块 std::cell::RefCell

use aurora_proto::proto::{ // 引入模块 aurora_proto::proto::
    decode_host, derive_psk, encode_control, normalize_code, AssembledFrame, Codec, ControlMessage, // 执行语句
    FrameAssembler, FrameGate, HostInfo, HostMessage, KeyEvent, MouseButton, MouseEventKind, // 构造或分支 FrameAssembler
    NoiseInitiator, QualityUpdate, SecureSession, MAX_CONTROL_MESSAGE, NOISE_PARAMS, // 构造或分支 NoiseInitiator
    PROTOCOL_VERSION, WIRE_PLAIN_TAG, WIRE_SEALED_TAG, // 构造或分支 PROTOCOL_VERSION
}; // 结束代码块
use base64::{engine::general_purpose::STANDARD, Engine as _}; // 引入模块 base64::
use serde::Deserialize; // 引入模块 serde::Deserialize
use serde_json::{json, Value}; // 引入模块 serde_json::
use sha2::{Digest, Sha256}; // 引入模块 sha2::

enum WebState { // 定义枚举 WebState
    Handshaking(NoiseInitiator), // 调用 Handshaking
    Ready(SecureSession), // 调用 Ready
} // 结束代码块

struct WebSession { // 定义结构体 WebSession
    state: Option<WebState>, // 字段/参数 state
    gate: FrameGate, // 字段/参数 gate
    assembler: FrameAssembler, // 字段/参数 assembler
    plain_video: bool, // 字段/参数 plain_video
    frames: u64, // 字段/参数 frames
    total_frame_bytes: u64, // 字段/参数 total_frame_bytes
} // 结束代码块

thread_local! { // 执行语句
    static SESSION: RefCell<Option<WebSession>> = const { RefCell::new(None) }; // 定义静态变量 SESSION
    static OUTPUT: RefCell<Vec<u8>> = const { RefCell::new(Vec::new()) }; // 定义静态变量 OUTPUT
    static BINARY_IN: RefCell<Vec<u8>> = const { RefCell::new(Vec::new()) }; // 定义静态变量 BINARY_IN
    static BINARY_OUT: RefCell<Vec<u8>> = const { RefCell::new(Vec::new()) }; // 定义静态变量 BINARY_OUT
} // 结束代码块

fn set_output(bytes: Vec<u8>) { // 定义函数 set_output
    OUTPUT.with(|output| { // 执行语句
        let mut output = output.borrow_mut(); // 声明可变变量 output
        output.clear(); // 执行语句
        output.extend_from_slice(&bytes); // 执行语句
    }); // 结束代码块
} // 结束代码块

fn set_binary_output(bytes: Vec<u8>) { // 定义函数 set_binary_output
    BINARY_OUT.with(|output| { // 执行语句
        *output.borrow_mut() = bytes; // 赋值 *output.borrow_mut()
    }); // 结束代码块
} // 结束代码块

fn clear_binary_output() { // 定义函数 clear_binary_output
    BINARY_OUT.with(|output| { // 执行语句
        output.borrow_mut().clear(); // 执行语句
    }); // 结束代码块
} // 结束代码块

fn fail(message: impl Into<String>) -> i32 { // 定义函数 fail
    let value = json!({"ok": false, "error": message.into()}); // 绑定变量 value
    set_output(serde_json::to_vec(&value).unwrap_or_else(|_| b"{\"ok\":false}".to_vec())); // 调用 set_output
    -1 // 执行语句
} // 结束代码块

fn fail_bin(message: impl Into<String>) -> i32 { // 定义函数 fail_bin
    clear_binary_output(); // 调用 clear_binary_output
    fail(message) // 调用 fail
} // 结束代码块

fn succeed(value: Value) -> i32 { // 定义函数 succeed
    set_output(serde_json::to_vec(&value).unwrap_or_else(|_| b"{\"ok\":false}".to_vec())); // 调用 set_output
    0 // 执行语句
} // 结束代码块

fn succeed_payload(payload: Vec<u8>) -> i32 { // 定义函数 succeed_payload
    succeed(json!({"ok": true, "payload": STANDARD.encode(payload)})) // 调用 succeed
} // 结束代码块

unsafe fn input_str<'a>(ptr: *const u8, len: usize) -> Result<&'a str, String> { // 定义函数 input_str
    if len == 0 { // 条件判断
        return Ok(""); // 返回结果
    } // 结束代码块
    if ptr.is_null() { // 条件判断
        return Err("null input".into()); // 返回结果
    } // 结束代码块
    let bytes = std::slice::from_raw_parts(ptr, len); // 绑定变量 bytes
    std::str::from_utf8(bytes).map_err(|_| "input is not UTF-8".into()) // 字段/参数 std
} // 结束代码块

fn decode_b64(input: &str) -> Result<Vec<u8>, String> { // 定义函数 decode_b64
    STANDARD // 执行语句
        .decode(input.trim()) // 调用方法 decode
        .map_err(|_| "invalid base64 input".into()) // 错误处理与转换
} // 结束代码块

fn with_session<F>(f: F) -> i32 // 定义函数 with_session
where // 泛型约束条件
    F: FnOnce(&mut WebSession) -> Result<i32, String>, // 执行语句
{ // 开始代码块
    let Some(mut session) = SESSION.with(|cell| cell.borrow_mut().take()) else { // 绑定变量 Some
        return fail("session is not initialized"); // 返回结果
    }; // 结束代码块
    let result = f(&mut session); // 绑定变量 result
    let returned = match result { // 绑定变量 returned
        Ok(code) => code, // 返回成功结果
        Err(error) => fail(error), // 返回错误结果
    }; // 结束代码块
    SESSION.with(|cell| *cell.borrow_mut() = Some(session)); // 赋值 SESSION.with(|cell| *...
    returned // 返回结果
} // 结束代码块

fn ready_session<'a>(session: &'a mut WebSession) -> Result<&'a mut SecureSession, String> { // 定义函数 ready_session
    match session.state.as_mut() { // 模式匹配分支
        Some(WebState::Ready(transport)) => Ok(transport), // 构造有值选项
        _ => Err("Noise handshake is not complete".into()), // 匹配分支处理
    } // 结束代码块
} // 结束代码块

fn seal_control(session: &mut WebSession, message: &ControlMessage) -> Result<i32, String> { // 定义函数 seal_control
    let plain = encode_control(message).map_err(|error| error.to_string())?; // 绑定变量 plain
    if plain.len() > MAX_CONTROL_MESSAGE { // 条件判断
        return Err("control message too large".into()); // 返回结果
    } // 结束代码块
    let sealed = ready_session(session)? // 绑定变量 sealed
        .seal(&plain) // 调用方法 seal
        .map_err(|error| error.to_string())?; // 错误处理与转换
    Ok(succeed_payload(sealed)) // 返回成功结果
} // 结束代码块

fn seal_control_bin(session: &mut WebSession, message: &ControlMessage) -> Result<i32, String> { // 定义函数 seal_control_bin
    clear_binary_output(); // 调用 clear_binary_output
    let plain = encode_control(message).map_err(|error| error.to_string())?; // 绑定变量 plain
    if plain.len() > MAX_CONTROL_MESSAGE { // 条件判断
        return Err("control message too large".into()); // 返回结果
    } // 结束代码块
    let sealed = ready_session(session)? // 绑定变量 sealed
        .seal(&plain) // 调用方法 seal
        .map_err(|error| error.to_string())?; // 错误处理与转换
    set_binary_output(sealed); // 调用 set_binary_output
    Ok(0) // 返回成功结果
} // 结束代码块

/// 为 JavaScript 分配字节缓冲区。调用方必须通过 `aurora_free(ptr, len)` 释放。
#[no_mangle] // 保持原始导出符号名
pub extern "C" fn aurora_alloc(len: usize) -> *mut u8 { // 定义公开函数 aurora_alloc
    if len == 0 { // 条件判断
        return std::ptr::NonNull::<u8>::dangling().as_ptr(); // 返回结果
    } // 结束代码块
    let mut buffer = vec![0_u8; len]; // 声明可变变量 buffer
    let pointer = buffer.as_mut_ptr(); // 绑定变量 pointer
    std::mem::forget(buffer); // 字段/参数 std
    pointer // 执行语句
} // 结束代码块

#[no_mangle] // 保持原始导出符号名
pub unsafe extern "C" fn aurora_free(ptr: *mut u8, len: usize) { // 定义公开函数 aurora_free
    if !ptr.is_null() && len > 0 { // 条件判断
        drop(Vec::from_raw_parts(ptr, len, len)); // 调用 drop
    } // 结束代码块
} // 结束代码块

#[no_mangle] // 保持原始导出符号名
pub extern "C" fn aurora_out_ptr() -> *const u8 { // 定义公开函数 aurora_out_ptr
    OUTPUT.with(|output| output.borrow().as_ptr()) // 执行语句
} // 结束代码块

#[no_mangle] // 保持原始导出符号名
pub extern "C" fn aurora_out_len() -> usize { // 定义公开函数 aurora_out_len
    OUTPUT.with(|output| output.borrow().len()) // 执行语句
} // 结束代码块

#[no_mangle] // 保持原始导出符号名
pub extern "C" fn aurora_bin_ptr() -> *const u8 { // 定义公开函数 aurora_bin_ptr
    BINARY_OUT.with(|output| output.borrow().as_ptr()) // 执行语句
} // 结束代码块

#[no_mangle] // 保持原始导出符号名
pub extern "C" fn aurora_bin_len() -> usize { // 定义公开函数 aurora_bin_len
    BINARY_OUT.with(|output| output.borrow().len()) // 执行语句
} // 结束代码块

#[no_mangle] // 保持原始导出符号名
pub extern "C" fn aurora_bin_in_reserve(len: usize) -> *mut u8 { // 定义公开函数 aurora_bin_in_reserve
    if len == 0 { // 条件判断
        return std::ptr::NonNull::<u8>::dangling().as_ptr(); // 返回结果
    } // 结束代码块
    BINARY_IN.with(|input| { // 执行语句
        let mut buf = input.borrow_mut(); // 声明可变变量 buf
        if buf.len() < len { // 条件判断
            buf.resize(len, 0); // 执行语句
        } else { // 否则分支
            buf.truncate(len); // 执行语句
        } // 结束代码块
        buf.as_mut_ptr() // 执行语句
    }) // 结束代码块
} // 结束代码块

/// 以控制端/发起端身份启动 Noise XXpsk3 握手。
#[no_mangle] // 保持原始导出符号名
pub unsafe extern "C" fn aurora_new_session( // 定义公开函数 aurora_new_session
    password_ptr: *const u8, // 字段/参数 password_ptr
    password_len: usize, // 字段/参数 password_len
    code_ptr: *const u8, // 字段/参数 code_ptr
    code_len: usize, // 字段/参数 code_len
) -> i32 { // 执行语句
    let password = match input_str(password_ptr, password_len) { // 绑定变量 password
        Ok(value) => value, // 返回成功结果
        Err(error) => return fail(error), // 返回错误结果
    }; // 结束代码块
    let code = match input_str(code_ptr, code_len) { // 绑定变量 code
        Ok(value) => value, // 返回成功结果
        Err(error) => return fail(error), // 返回错误结果
    }; // 结束代码块
    let code = match normalize_code(code) { // 绑定变量 code
        Ok(value) => value, // 返回成功结果
        Err(_) => return fail("会话码格式不正确"), // 返回错误结果
    }; // 结束代码块
    let (initiator, msg1) = match NoiseInitiator::start(password, &code, &[]) { // 解构绑定变量
        Ok(value) => value, // 返回成功结果
        Err(error) => return fail(error.to_string()), // 返回错误结果
    }; // 结束代码块
    SESSION.with(|cell| { // 执行语句
        *cell.borrow_mut() = Some(WebSession { // 赋值 *cell.borrow_mut()
            state: Some(WebState::Handshaking(initiator)), // 字段/参数 state
            gate: FrameGate::new(), // 字段/参数 gate
            assembler: FrameAssembler::new(), // 字段/参数 assembler
            plain_video: false, // 字段/参数 plain_video
            frames: 0, // 字段/参数 frames
            total_frame_bytes: 0, // 字段/参数 total_frame_bytes
        }); // 结束代码块
    }); // 结束代码块
    succeed(json!({"ok": true, "msg1": STANDARD.encode(msg1)})) // 调用 succeed
} // 结束代码块

#[no_mangle] // 保持原始导出符号名
pub unsafe extern "C" fn aurora_handshake2(msg2_ptr: *const u8, msg2_len: usize) -> i32 { // 定义公开函数 aurora_handshake2
    let msg2 = match input_str(msg2_ptr, msg2_len).and_then(decode_b64) { // 绑定变量 msg2
        Ok(value) => value, // 返回成功结果
        Err(error) => return fail(error), // 返回错误结果
    }; // 结束代码块
    with_session(|session| { // 调用 with_session
        let Some(WebState::Handshaking(initiator)) = session.state.take() else { // 绑定变量 Some
            return Err("Noise handshake is not in initiator state".into()); // 返回结果
        }; // 结束代码块
        let (transport, msg3) = initiator.finish(&msg2).map_err(|error| error.to_string())?; // 解构绑定变量
        session.state = Some(WebState::Ready(transport)); // 赋值 session.state
        Ok(succeed(json!({"ok": true, "msg3": STANDARD.encode(msg3)}))) // 返回成功结果
    }) // 结束代码块
} // 结束代码块

#[no_mangle] // 保持原始导出符号名
pub unsafe extern "C" fn aurora_seal_hello( // 定义公开函数 aurora_seal_hello
    name_ptr: *const u8, // 字段/参数 name_ptr
    name_len: usize, // 字段/参数 name_len
    os_ptr: *const u8, // 字段/参数 os_ptr
    os_len: usize, // 字段/参数 os_len
) -> i32 { // 执行语句
    let name = match input_str(name_ptr, name_len) { // 绑定变量 name
        Ok(value) => value, // 返回成功结果
        Err(error) => return fail(error), // 返回错误结果
    }; // 结束代码块
    let os = match input_str(os_ptr, os_len) { // 绑定变量 os
        Ok(value) => value, // 返回成功结果
        Err(error) => return fail(error), // 返回错误结果
    }; // 结束代码块
    with_session(|session| { // 调用 with_session
        seal_control( // 调用 seal_control
            session, // 传入或列举 session
            &ControlMessage::Hello { // 执行语句
                version: PROTOCOL_VERSION, // 字段/参数 version
                client_name: name.to_string(), // 字段/参数 client_name
                client_os: os.to_string(), // 字段/参数 client_os
                app_version: env!("CARGO_PKG_VERSION").into(), // 字段/参数 app_version
            }, // 结束代码块
        ) // 结束代码块
    }) // 结束代码块
} // 结束代码块

#[no_mangle] // 保持原始导出符号名
pub extern "C" fn aurora_protocol_version() -> u16 { // 定义公开函数 aurora_protocol_version
    PROTOCOL_VERSION // 执行语句
} // 结束代码块

#[no_mangle] // 保持原始导出符号名
pub extern "C" fn aurora_request_jpeg() -> i32 { // 定义公开函数 aurora_request_jpeg
    with_session(|session| seal_control(session, &ControlMessage::SetVideoCodec(Codec::Jpeg))) // 调用 with_session
} // 结束代码块

#[no_mangle] // 保持原始导出符号名
pub extern "C" fn aurora_request_jpeg_bin() -> i32 { // 定义公开函数 aurora_request_jpeg_bin
    with_session(|session| seal_control_bin(session, &ControlMessage::SetVideoCodec(Codec::Jpeg))) // 调用 with_session
} // 结束代码块

#[no_mangle] // 保持原始导出符号名
pub extern "C" fn aurora_request_keyframe() -> i32 { // 定义公开函数 aurora_request_keyframe
    with_session(|session| seal_control(session, &ControlMessage::RequestKeyframe)) // 调用 with_session
} // 结束代码块

#[no_mangle] // 保持原始导出符号名
pub extern "C" fn aurora_request_keyframe_bin() -> i32 { // 定义公开函数 aurora_request_keyframe_bin
    with_session(|session| seal_control_bin(session, &ControlMessage::RequestKeyframe)) // 调用 with_session
} // 结束代码块

#[no_mangle] // 保持原始导出符号名
pub unsafe extern "C" fn aurora_request_cursor_shape_bin( // 定义公开函数 aurora_request_cursor_shape_bin
    hash_ptr: *const u8, // 字段/参数 hash_ptr
    hash_len: usize, // 字段/参数 hash_len
) -> i32 { // 执行语句
    let raw = match input_str(hash_ptr, hash_len) { // 绑定变量 raw
        Ok(value) => value, // 返回成功结果
        Err(error) => return fail_bin(error), // 返回错误结果
    }; // 结束代码块
    let hash = match raw.trim().parse::<u64>() { // 绑定变量 hash
        Ok(value) => value, // 返回成功结果
        Err(_) => return fail_bin("invalid cursor hash"), // 返回错误结果
    }; // 结束代码块
    with_session(|session| seal_control_bin(session, &ControlMessage::RequestCursorShape { hash })) // 调用 with_session
} // 结束代码块

#[no_mangle] // 保持原始导出符号名
pub extern "C" fn aurora_ping(sequence: u32) -> i32 { // 定义公开函数 aurora_ping
    with_session(|session| { // 调用 with_session
        seal_control( // 调用 seal_control
            session, // 传入或列举 session
            &ControlMessage::Ping { // 执行语句
                sequence: u64::from(sequence), // 字段/参数 sequence
            }, // 结束代码块
        ) // 结束代码块
    }) // 结束代码块
} // 结束代码块

#[no_mangle] // 保持原始导出符号名
pub extern "C" fn aurora_ping_bin(sequence: u32) -> i32 { // 定义公开函数 aurora_ping_bin
    with_session(|session| { // 调用 with_session
        seal_control_bin( // 调用 seal_control_bin
            session, // 传入或列举 session
            &ControlMessage::Ping { // 执行语句
                sequence: u64::from(sequence), // 字段/参数 sequence
            }, // 结束代码块
        ) // 结束代码块
    }) // 结束代码块
} // 结束代码块

#[no_mangle] // 保持原始导出符号名
pub extern "C" fn aurora_set_quality( // 定义公开函数 aurora_set_quality
    _quality: u32, // 字段/参数 _quality
    _max_width: u32, // 字段/参数 _max_width
    target_fps: u32, // 字段/参数 target_fps
    monitor_id: i32, // 字段/参数 monitor_id
) -> i32 { // 执行语句
    with_session(|session| { // 调用 with_session
        seal_control( // 调用 seal_control
            session, // 传入或列举 session
            &ControlMessage::SetQuality(QualityUpdate { // 执行语句
                // 全链路固定原画质，只有帧率允许在 30..=120 之间。
                quality: 92, // 字段/参数 quality
                max_width: 3840, // 字段/参数 max_width
                target_fps: target_fps.clamp(30, 120) as u8, // 字段/参数 target_fps
                monitor_id: (monitor_id >= 0).then_some(monitor_id as u32), // 字段/参数 monitor_id
            }), // 执行语句
        ) // 结束代码块
    }) // 结束代码块
} // 结束代码块

#[no_mangle] // 保持原始导出符号名
pub extern "C" fn aurora_set_quality_bin( // 定义公开函数 aurora_set_quality_bin
    _quality: u32, // 字段/参数 _quality
    _max_width: u32, // 字段/参数 _max_width
    target_fps: u32, // 字段/参数 target_fps
    monitor_id: i32, // 字段/参数 monitor_id
) -> i32 { // 执行语句
    with_session(|session| { // 调用 with_session
        seal_control_bin( // 调用 seal_control_bin
            session, // 传入或列举 session
            &ControlMessage::SetQuality(QualityUpdate { // 执行语句
                // 全链路固定原画质，只有帧率允许在 30..=120 之间。
                quality: 92, // 字段/参数 quality
                max_width: 3840, // 字段/参数 max_width
                target_fps: target_fps.clamp(30, 120) as u8, // 字段/参数 target_fps
                monitor_id: (monitor_id >= 0).then_some(monitor_id as u32), // 字段/参数 monitor_id
            }), // 执行语句
        ) // 结束代码块
    }) // 结束代码块
} // 结束代码块

#[no_mangle] // 保持原始导出符号名
pub extern "C" fn aurora_bye() -> i32 { // 定义公开函数 aurora_bye
    with_session(|session| seal_control(session, &ControlMessage::Bye)) // 调用 with_session
} // 结束代码块

#[no_mangle] // 保持原始导出符号名
pub extern "C" fn aurora_bye_bin() -> i32 { // 定义公开函数 aurora_bye_bin
    with_session(|session| seal_control_bin(session, &ControlMessage::Bye)) // 调用 with_session
} // 结束代码块

#[no_mangle] // 保持原始导出符号名
pub extern "C" fn aurora_reset() { // 定义公开函数 aurora_reset
    SESSION.with(|cell| *cell.borrow_mut() = None); // 赋值 SESSION.with(|cell| *...
    BINARY_IN.with(|input| input.borrow_mut().clear()); // 执行语句
    clear_binary_output(); // 调用 clear_binary_output
    set_output(b"{\"ok\":true}".to_vec()); // 调用 set_output
} // 结束代码块

#[derive(Deserialize)] // 派生常用特征实现
#[serde(tag = "type", rename_all = "snake_case")] // 序列化/反序列化属性
enum BrowserCommand { // 定义枚举 BrowserCommand
    PointerMove { // 构造或分支 PointerMove
        monitor_id: u32, // 字段/参数 monitor_id
        x: f64, // 字段/参数 x
        y: f64, // 字段/参数 y
    }, // 结束代码块
    MouseButton { // 构造或分支 MouseButton
        button: MouseButton, // 字段/参数 button
        action: MouseEventKind, // 字段/参数 action
    }, // 结束代码块
    Wheel { // 构造或分支 Wheel
        horizontal: i32, // 字段/参数 horizontal
        vertical: i32, // 字段/参数 vertical
    }, // 结束代码块
    Key { // 构造或分支 Key
        action: KeyAction, // 字段/参数 action
        key: String, // 字段/参数 key
    }, // 结束代码块
    Text { // 构造或分支 Text
        text: String, // 字段/参数 text
    }, // 结束代码块
} // 结束代码块

#[derive(Deserialize)] // 派生常用特征实现
#[serde(rename_all = "snake_case")] // 序列化/反序列化属性
enum KeyAction { // 定义枚举 KeyAction
    Down, // 构造或分支 Down
    Up, // 构造或分支 Up
} // 结束代码块

fn parse_browser_command(raw: &str) -> Result<ControlMessage, String> { // 定义函数 parse_browser_command
    let command: BrowserCommand = // 绑定变量 command
        serde_json::from_str(raw).map_err(|_| "invalid control command JSON".to_string())?; // 字段/参数 serde_json
    let message = match command { // 绑定变量 message
        BrowserCommand::PointerMove { monitor_id, x, y } => ControlMessage::PointerMove { // 匹配分支处理
            monitor_id, // 传入或列举 monitor_id
            x: x.clamp(0.0, 1.0), // 字段/参数 x
            y: y.clamp(0.0, 1.0), // 字段/参数 y
        }, // 结束代码块
        BrowserCommand::MouseButton { button, action } => { // 匹配分支处理
            ControlMessage::MouseButton { button, action } // 执行语句
        } // 结束代码块
        BrowserCommand::Wheel { // 执行语句
            horizontal, // 传入或列举 horizontal
            vertical, // 传入或列举 vertical
        } => ControlMessage::Wheel { // 匹配分支处理
            horizontal, // 传入或列举 horizontal
            vertical, // 传入或列举 vertical
        }, // 结束代码块
        BrowserCommand::Key { action, key } => ControlMessage::Key(match action { // 匹配分支处理
            KeyAction::Down => KeyEvent::Down { key }, // 匹配分支处理
            KeyAction::Up => KeyEvent::Up { key }, // 匹配分支处理
        }), // 执行语句
        BrowserCommand::Text { text } => { // 匹配分支处理
            if text.len() > 4096 { // 条件判断
                return Err("text input too large".into()); // 返回结果
            } // 结束代码块
            ControlMessage::Key(KeyEvent::Text { text }) // 执行语句
        } // 结束代码块
    }; // 结束代码块
    Ok(message) // 返回成功结果
} // 结束代码块

#[no_mangle] // 保持原始导出符号名
pub extern "C" fn aurora_pointer_move_bin(monitor_id: u32, x: f64, y: f64) -> i32 { // 定义公开函数 aurora_pointer_move_bin
    if !x.is_finite() || !y.is_finite() { // 条件判断
        return fail_bin("pointer coordinate is not finite"); // 返回结果
    } // 结束代码块
    let message = ControlMessage::PointerMove { // 绑定变量 message
        monitor_id, // 传入或列举 monitor_id
        x: x.clamp(0.0, 1.0), // 字段/参数 x
        y: y.clamp(0.0, 1.0), // 字段/参数 y
    }; // 结束代码块
    with_session(|session| seal_control_bin(session, &message)) // 调用 with_session
} // 结束代码块

#[no_mangle] // 保持原始导出符号名
pub unsafe extern "C" fn aurora_control(json_ptr: *const u8, json_len: usize) -> i32 { // 定义公开函数 aurora_control
    let raw = match input_str(json_ptr, json_len) { // 绑定变量 raw
        Ok(value) => value, // 返回成功结果
        Err(error) => return fail(error), // 返回错误结果
    }; // 结束代码块
    let message = match parse_browser_command(raw) { // 绑定变量 message
        Ok(message) => message, // 返回成功结果
        Err(error) => return fail(error), // 返回错误结果
    }; // 结束代码块
    with_session(|session| seal_control(session, &message)) // 调用 with_session
} // 结束代码块

#[no_mangle] // 保持原始导出符号名
pub unsafe extern "C" fn aurora_control_bin(json_ptr: *const u8, json_len: usize) -> i32 { // 定义公开函数 aurora_control_bin
    let raw = match input_str(json_ptr, json_len) { // 绑定变量 raw
        Ok(value) => value, // 返回成功结果
        Err(error) => return fail_bin(error), // 返回错误结果
    }; // 结束代码块
    let message = match parse_browser_command(raw) { // 绑定变量 message
        Ok(message) => message, // 返回成功结果
        Err(error) => return fail_bin(error), // 返回错误结果
    }; // 结束代码块
    with_session(|session| seal_control_bin(session, &message)) // 调用 with_session
} // 结束代码块

fn decode_host_payload(session: &mut WebSession, payload: &[u8]) -> Result<HostMessage, String> { // 定义函数 decode_host_payload
    if session.plain_video { // 条件判断
        if let [WIRE_PLAIN_TAG, rest @ ..] = payload { // 模式匹配条件分支
            if let Ok(message) = decode_host(rest) { // 模式匹配条件分支
                if message.is_video() { // 条件判断
                    return Ok(message); // 返回结果
                } // 结束代码块
                return Err("unexpected plaintext non-video host message".into()); // 返回结果
            } // 结束代码块
            // 防御性回退：防止旧版被控端发送了以 0x01 开头的无标签密文。
        } else if let [WIRE_SEALED_TAG, rest @ ..] = payload { // 否则若满足条件
            if let Ok(plain) = ready_session(session)?.open(rest) { // 模式匹配条件分支
                return decode_host(&plain).map_err(|error| error.to_string()); // 返回结果
            } // 结束代码块
            // 防御性回退：防止旧版被控端发送了以 0x00 开头的无标签密文。
        } // 结束代码块
    } // 结束代码块
    let plain = ready_session(session)? // 绑定变量 plain
        .open(payload) // 调用方法 open
        .map_err(|error| error.to_string())?; // 错误处理与转换
    decode_host(&plain).map_err(|error| error.to_string()) // 调用 decode_host
} // 结束代码块

#[no_mangle] // 保持原始导出符号名
pub unsafe extern "C" fn aurora_open_host(payload_ptr: *const u8, payload_len: usize) -> i32 { // 定义公开函数 aurora_open_host
    clear_binary_output(); // 调用 clear_binary_output
    let payload = match input_str(payload_ptr, payload_len).and_then(decode_b64) { // 绑定变量 payload
        Ok(value) => value, // 返回成功结果
        Err(error) => return fail(error), // 返回错误结果
    }; // 结束代码块
    with_session(|session| { // 调用 with_session
        let message = decode_host_payload(session, &payload)?; // 绑定变量 message
        handle_host_message(session, message, false) // 调用 handle_host_message
    }) // 结束代码块
} // 结束代码块

#[no_mangle] // 保持原始导出符号名
pub extern "C" fn aurora_open_host_bin(len: usize) -> i32 { // 定义公开函数 aurora_open_host_bin
    clear_binary_output(); // 调用 clear_binary_output
    BINARY_IN.with(|input| { // 执行语句
        let buf = input.borrow(); // 绑定变量 buf
        if len > buf.len() { // 条件判断
            return fail_bin("binary input out of bounds"); // 返回结果
        } // 结束代码块
        let payload = &buf[..len]; // 绑定变量 payload
        with_session(|session| { // 调用 with_session
            let message = decode_host_payload(session, payload)?; // 绑定变量 message
            handle_host_message(session, message, true) // 调用 handle_host_message
        }) // 结束代码块
    }) // 结束代码块
} // 结束代码块

fn handle_host_message( // 定义函数 handle_host_message
    session: &mut WebSession, // 字段/参数 session
    message: HostMessage, // 字段/参数 message
    binary_out: bool, // 字段/参数 binary_out
) -> Result<i32, String> { // 执行语句
    clear_binary_output(); // 调用 clear_binary_output
    match message { // 模式匹配分支
        HostMessage::Welcome { // 执行语句
            version, // 传入或列举 version
            host, // 传入或列举 host
            session_code, // 传入或列举 session_code
        } => Ok(succeed(welcome_value(version, &host, &session_code))), // 匹配分支处理
        HostMessage::PlainVideoEnabled => { // 匹配分支处理
            session.plain_video = true; // 赋值 session.plain_video
            Ok(succeed(json!({"ok": true, "kind": "plain_video_enabled"}))) // 返回成功结果
        } // 结束代码块
        HostMessage::FrameChunk { .. } | HostMessage::FrameRect { .. } => { // 匹配分支处理
            open_frame(session, message, binary_out) // 调用 open_frame
        } // 结束代码块
        HostMessage::CursorShape { // 执行语句
            hash, // 传入或列举 hash
            width, // 传入或列举 width
            height, // 传入或列举 height
            hotspot_x, // 传入或列举 hotspot_x
            hotspot_y, // 传入或列举 hotspot_y
            png, // 传入或列举 png
        } => { // 匹配分支处理
            let hash_str = hash.to_string(); // 绑定变量 hash_str
            if binary_out { // 条件判断
                let bytes = png.len(); // 绑定变量 bytes
                set_binary_output(png); // 调用 set_binary_output
                Ok(succeed(json!({ // 返回成功结果
                    "ok": true, // 执行语句
                    "kind": "cursor_shape", // 执行语句
                    "hash": hash_str, // 执行语句
                    "width": width, // 执行语句
                    "height": height, // 执行语句
                    "hotspot_x": hotspot_x, // 执行语句
                    "hotspot_y": hotspot_y, // 执行语句
                    "bytes": bytes, // 执行语句
                }))) // 执行语句
            } else { // 否则分支
                Ok(succeed(json!({ // 返回成功结果
                    "ok": true, // 执行语句
                    "kind": "cursor_shape", // 执行语句
                    "hash": hash_str, // 执行语句
                    "width": width, // 执行语句
                    "height": height, // 执行语句
                    "hotspot_x": hotspot_x, // 执行语句
                    "hotspot_y": hotspot_y, // 执行语句
                    "bytes": png.len(), // 执行语句
                    "png_base64": STANDARD.encode(&png), // 执行语句
                }))) // 执行语句
            } // 结束代码块
        } // 结束代码块
        HostMessage::CursorPos { // 执行语句
            monitor_id, // 传入或列举 monitor_id
            x, // 传入或列举 x
            y, // 传入或列举 y
            visible, // 传入或列举 visible
            hash, // 传入或列举 hash
        } => Ok(succeed(json!({ // 匹配分支处理
            "ok": true, // 执行语句
            "kind": "cursor_pos", // 执行语句
            "monitor_id": monitor_id, // 执行语句
            "x": x, // 执行语句
            "y": y, // 执行语句
            "visible": visible, // 执行语句
            "hash": hash.to_string(), // 执行语句
        }))), // 执行语句
        HostMessage::Pong { sequence } => Ok(succeed( // 匹配分支处理
            json!({"ok": true, "kind": "pong", "sequence": sequence}), // 执行语句
        )), // 执行语句
        HostMessage::Notice { level, text } => Ok(succeed(json!({ // 匹配分支处理
            "ok": true, // 执行语句
            "kind": "notice", // 执行语句
            "level": format!("{level:?}").to_lowercase(), // 执行语句
            "text": text, // 执行语句
        }))), // 执行语句
        HostMessage::SecureDesktop { // 执行语句
            active, // 传入或列举 active
            interactive, // 传入或列举 interactive
            reason, // 传入或列举 reason
        } => Ok(succeed(json!({ // 匹配分支处理
            "ok": true, // 执行语句
            "kind": "secure_desktop", // 执行语句
            "active": active, // 执行语句
            "interactive": interactive, // 执行语句
            "reason": reason, // 执行语句
        }))), // 执行语句
        HostMessage::Bye { reason } => Ok(succeed(json!({ // 匹配分支处理
            "ok": true, // 执行语句
            "kind": "bye", // 执行语句
            "reason": reason, // 执行语句
        }))), // 执行语句
        HostMessage::ClipboardText { text } => Ok(succeed(json!({ // 匹配分支处理
            "ok": true, // 执行语句
            "kind": "clipboard_text", // 执行语句
            "text": text, // 执行语句
        }))), // 执行语句
        HostMessage::ClipboardImage { width, height, .. } => Ok(succeed(json!({ // 匹配分支处理
            "ok": true, // 执行语句
            "kind": "clipboard_image", // 执行语句
            "width": width, // 执行语句
            "height": height, // 执行语句
        }))), // 执行语句
        HostMessage::P2pAccept { .. } // 执行语句
        | HostMessage::P2pReject { .. } // 执行语句
        | HostMessage::P2pStatus { .. } // 执行语句
        | HostMessage::P2pHeartbeat { .. } // 执行语句
        | HostMessage::FileOffer { .. } // 执行语句
        | HostMessage::FileAccept { .. } // 执行语句
        | HostMessage::FileChunk { .. } // 执行语句
        | HostMessage::FileComplete { .. } // 执行语句
        | HostMessage::FileCancel { .. } // 执行语句
        | HostMessage::FileDigest { .. } => Ok(succeed(json!({"ok": true, "kind": "ignored"}))), // 匹配分支处理
    } // 结束代码块
} // 结束代码块

fn welcome_value(version: u16, host: &HostInfo, session_code: &str) -> Value { // 定义函数 welcome_value
    json!({ // 执行语句
        "ok": true, // 执行语句
        "kind": "welcome", // 执行语句
        "version": version, // 执行语句
        "session_code": session_code, // 执行语句
        "device_name": host.device_name, // 执行语句
        "os": host.os, // 执行语句
        "arch": host.arch, // 执行语句
        "app_version": host.app_version, // 执行语句
        "monitors": host.monitors, // 执行语句
    }) // 结束代码块
} // 结束代码块

fn open_frame( // 定义函数 open_frame
    session: &mut WebSession, // 字段/参数 session
    message: HostMessage, // 字段/参数 message
    binary_out: bool, // 字段/参数 binary_out
) -> Result<i32, String> { // 执行语句
    match &message { // 模式匹配分支
        HostMessage::FrameChunk { // 执行语句
            generation, // 传入或列举 generation
            seq, // 传入或列举 seq
            offset, // 传入或列举 offset
            total_len, // 传入或列举 total_len
            data, // 传入或列举 data
            .. // 链式调用
        } // 结束代码块
        | HostMessage::FrameRect { // 执行语句
            generation, // 传入或列举 generation
            seq, // 传入或列举 seq
            offset, // 传入或列举 offset
            total_len, // 传入或列举 total_len
            data, // 传入或列举 data
            .. // 链式调用
        } => { // 匹配分支处理
            if !session // 条件判断
                .gate // 调用方法 gate
                .accepts(*generation, *seq, *offset, *total_len, data.len()) // 调用方法 accepts
            { // 开始代码块
                return Ok(succeed(json!({"ok": true, "kind": "duplicate"}))); // 返回结果
            } // 结束代码块
        } // 结束代码块
        _ => return Err("not a frame chunk".into()), // 匹配分支处理
    }; // 结束代码块
    let assembled = session // 绑定变量 assembled
        .assembler // 调用方法 assembler
        .push(message, web_now_ms()) // 追加元素
        .map_err(|error| error.to_string())?; // 错误处理与转换
    let Some(frame) = assembled else { // 绑定变量 Some
        return Ok(succeed(json!({"ok": true, "kind": "frame_partial"}))); // 返回结果
    }; // 结束代码块
    session.frames = session.frames.saturating_add(1); // 赋值 session.frames
    session.total_frame_bytes = session // 赋值 session.total_frame_b...
        .total_frame_bytes // 调用方法 total_frame_bytes
        .saturating_add(frame.data.len() as u64); // 调用方法 saturating_add
    let frames = session.frames; // 绑定变量 frames
    let total_bytes = session.total_frame_bytes; // 绑定变量 total_bytes
    if binary_out { // 条件判断
        let meta = frame_value_bin(&frame, frames, total_bytes); // 绑定变量 meta
        set_binary_output(frame.data); // 调用 set_binary_output
        Ok(succeed(meta)) // 返回成功结果
    } else { // 否则分支
        Ok(succeed(frame_value(&frame, frames, total_bytes))) // 返回成功结果
    } // 结束代码块
} // 结束代码块

fn frame_value_bin(frame: &AssembledFrame, frames: u64, total_bytes: u64) -> Value { // 定义函数 frame_value_bin
    json!({ // 执行语句
        "ok": true, // 执行语句
        "kind": "frame", // 执行语句
        "seq": frame.seq, // 执行语句
        "monitor_id": frame.monitor_id, // 执行语句
        "codec": match frame.codec { Codec::Jpeg => "jpeg", Codec::H264 => "h264" }, // 匹配分支处理
        "width": frame.width, // 执行语句
        "height": frame.height, // 执行语句
        "frame_width": frame.rect.map_or(frame.width, |rect| rect.frame_width), // 执行语句
        "frame_height": frame.rect.map_or(frame.height, |rect| rect.frame_height), // 执行语句
        "x": frame.rect.map_or(0, |rect| rect.x), // 执行语句
        "y": frame.rect.map_or(0, |rect| rect.y), // 执行语句
        "timestamp_ms": frame.timestamp_ms, // 执行语句
        "keyframe": frame.keyframe, // 执行语句
        "bytes": frame.data.len(), // 执行语句
        "jpeg_bytes": frame.data.len(), // 执行语句
        "frames": frames, // 执行语句
        "total_frame_bytes": total_bytes, // 执行语句
    }) // 结束代码块
} // 结束代码块

fn frame_value(frame: &AssembledFrame, frames: u64, total_bytes: u64) -> Value { // 定义函数 frame_value
    json!({ // 执行语句
        "ok": true, // 执行语句
        "kind": "frame", // 执行语句
        "seq": frame.seq, // 执行语句
        "monitor_id": frame.monitor_id, // 执行语句
        "codec": match frame.codec { Codec::Jpeg => "jpeg", Codec::H264 => "h264" }, // 匹配分支处理
        "width": frame.width, // 执行语句
        "height": frame.height, // 执行语句
        "frame_width": frame.rect.map_or(frame.width, |rect| rect.frame_width), // 执行语句
        "frame_height": frame.rect.map_or(frame.height, |rect| rect.frame_height), // 执行语句
        "x": frame.rect.map_or(0, |rect| rect.x), // 执行语句
        "y": frame.rect.map_or(0, |rect| rect.y), // 执行语句
        "timestamp_ms": frame.timestamp_ms, // 执行语句
        "keyframe": frame.keyframe, // 执行语句
        "jpeg_bytes": frame.data.len(), // 执行语句
        "jpeg_base64": (frame.codec == Codec::Jpeg).then(|| STANDARD.encode(&frame.data)), // 执行语句
        "h264_base64": (frame.codec == Codec::H264).then(|| STANDARD.encode(&frame.data)), // 执行语句
        "frames": frames, // 执行语句
        "total_frame_bytes": total_bytes, // 执行语句
    }) // 结束代码块
} // 结束代码块

fn self_test_vector() -> Result<Value, String> { // 定义函数 self_test_vector
    let params: snow::params::NoiseParams = NOISE_PARAMS // 绑定变量 params
        .parse() // 调用方法 parse
        .map_err(|error: snow::Error| error.to_string())?; // 错误处理与转换
    let psk = derive_psk("aurora-web-vector-password-2026", "123456789") // 绑定变量 psk
        .map_err(|error| error.to_string())?; // 错误处理与转换
    let initiator_static = [0x11_u8; 32]; // 绑定变量 initiator_static
    let initiator_ephemeral = [0x21_u8; 32]; // 绑定变量 initiator_ephemeral
    let responder_static = [0x31_u8; 32]; // 绑定变量 responder_static
    let responder_ephemeral = [0x41_u8; 32]; // 绑定变量 responder_ephemeral
    let mut initiator = snow::Builder::new(params.clone()) // 声明可变变量 initiator
        .local_private_key(&initiator_static) // 调用方法 local_private_key
        .map_err(|error| error.to_string())? // 错误处理与转换
        .fixed_ephemeral_key_for_testing_only(&initiator_ephemeral) // 调用方法 fixed_ephemeral_key_for_testing_only
        .psk(3, &psk) // 调用方法 psk
        .map_err(|error| error.to_string())? // 错误处理与转换
        .build_initiator() // 调用方法 build_initiator
        .map_err(|error| error.to_string())?; // 错误处理与转换
    let mut responder = snow::Builder::new(params) // 声明可变变量 responder
        .local_private_key(&responder_static) // 调用方法 local_private_key
        .map_err(|error| error.to_string())? // 错误处理与转换
        .fixed_ephemeral_key_for_testing_only(&responder_ephemeral) // 调用方法 fixed_ephemeral_key_for_testing_only
        .psk(3, &psk) // 调用方法 psk
        .map_err(|error| error.to_string())? // 错误处理与转换
        .build_responder() // 调用方法 build_responder
        .map_err(|error| error.to_string())?; // 错误处理与转换
    let mut buf = vec![0_u8; 4096]; // 声明可变变量 buf
    let mut read = vec![0_u8; 4096]; // 声明可变变量 read
    let len = initiator // 绑定变量 len
        .write_message(&[], &mut buf) // 调用方法 write_message
        .map_err(|error| error.to_string())?; // 错误处理与转换
    let msg1 = buf[..len].to_vec(); // 绑定变量 msg1
    responder // 执行语句
        .read_message(&msg1, &mut read) // 调用方法 read_message
        .map_err(|error| error.to_string())?; // 错误处理与转换
    let len = responder // 绑定变量 len
        .write_message(&[], &mut buf) // 调用方法 write_message
        .map_err(|error| error.to_string())?; // 错误处理与转换
    let msg2 = buf[..len].to_vec(); // 绑定变量 msg2
    initiator // 执行语句
        .read_message(&msg2, &mut read) // 调用方法 read_message
        .map_err(|error| error.to_string())?; // 错误处理与转换
    let len = initiator // 绑定变量 len
        .write_message(&[], &mut buf) // 调用方法 write_message
        .map_err(|error| error.to_string())?; // 错误处理与转换
    let msg3 = buf[..len].to_vec(); // 绑定变量 msg3
    responder // 执行语句
        .read_message(&msg3, &mut read) // 调用方法 read_message
        .map_err(|error| error.to_string())?; // 错误处理与转换
    let mut initiator = initiator // 声明可变变量 initiator
        .into_transport_mode() // 调用方法 into_transport_mode
        .map_err(|error| error.to_string())?; // 错误处理与转换
    let mut responder = responder // 声明可变变量 responder
        .into_transport_mode() // 调用方法 into_transport_mode
        .map_err(|error| error.to_string())?; // 错误处理与转换
    let mut ciphertext = vec![0_u8; 128]; // 声明可变变量 ciphertext
    let len = initiator // 绑定变量 len
        .write_message(b"aurora-web-vector-v1", &mut ciphertext) // 调用方法 write_message
        .map_err(|error| error.to_string())?; // 错误处理与转换
    let ciphertext = ciphertext[..len].to_vec(); // 绑定变量 ciphertext
    responder // 执行语句
        .read_message(&ciphertext, &mut read) // 调用方法 read_message
        .map_err(|error| error.to_string())?; // 错误处理与转换
    let mut reply = vec![0_u8; 128]; // 声明可变变量 reply
    let len = responder // 绑定变量 len
        .write_message(b"aurora-web-vector-reply", &mut reply) // 调用方法 write_message
        .map_err(|error| error.to_string())?; // 错误处理与转换
    let reply = reply[..len].to_vec(); // 绑定变量 reply
    let opened = { // 绑定变量 opened
        let mut plain = vec![0_u8; 128]; // 声明可变变量 plain
        let len = initiator // 绑定变量 len
            .read_message(&reply, &mut plain) // 调用方法 read_message
            .map_err(|error| error.to_string())?; // 错误处理与转换
        plain[..len].to_vec() // 执行语句
    }; // 结束代码块
    if opened != b"aurora-web-vector-reply" { // 条件判断
        return Err("self-test reply mismatch".into()); // 返回结果
    } // 结束代码块
    let mut hasher = Sha256::new(); // 声明可变变量 hasher
    hasher.update(&msg1); // 执行语句
    hasher.update(&msg2); // 执行语句
    hasher.update(&msg3); // 执行语句
    hasher.update(&ciphertext); // 执行语句
    let hash = to_hex(&hasher.finalize()); // 绑定变量 hash
    Ok(json!({ // 返回成功结果
        "ok": true, // 执行语句
        "hash": hash, // 执行语句
        "ciphertext": to_hex(&ciphertext), // 执行语句
        "msg1_len": msg1.len(), // 执行语句
        "msg2_len": msg2.len(), // 执行语句
        "msg3_len": msg3.len(), // 执行语句
    })) // 执行语句
} // 结束代码块

fn to_hex(bytes: &[u8]) -> String { // 定义函数 to_hex
    bytes.iter().map(|byte| format!("{byte:02x}")).collect() // 执行语句
} // 结束代码块

#[no_mangle] // 保持原始导出符号名
pub extern "C" fn aurora_self_test() -> i32 { // 定义公开函数 aurora_self_test
    match self_test_vector() { // 模式匹配分支
        Ok(value) => succeed(value), // 返回成功结果
        Err(error) => fail(error), // 返回错误结果
    } // 结束代码块
} // 结束代码块

// ---------------------------------------------------------------------------
// 面向 wasm32-unknown-unknown 上 getrandom 0.2 与 0.3 的随机数桥接。
// JavaScript 加载器提供基于 `crypto.getRandomValues` 的 `env.aurora_random_fill`。
// 不涉及任何 CDN 或异步调用。
// ---------------------------------------------------------------------------

#[cfg(target_arch = "wasm32")] // 条件编译属性
unsafe extern "C" { // 不安全代码块
    fn aurora_random_fill(dest: *mut u8, len: usize) -> i32; // 定义函数 aurora_random_fill
    fn aurora_now_ms() -> f64; // 定义函数 aurora_now_ms
} // 结束代码块

fn web_now_ms() -> u64 { // 定义函数 web_now_ms
    #[cfg(target_arch = "wasm32")] // 条件编译属性
    { // 开始代码块
        unsafe { aurora_now_ms() as u64 } // 不安全代码块
    } // 结束代码块
    #[cfg(not(target_arch = "wasm32"))] // 条件编译属性
    { // 开始代码块
        aurora_proto::proto::now_ms() // 字段/参数 aurora_proto
    } // 结束代码块
} // 结束代码块

fn fill_random(dest: &mut [u8]) -> bool { // 定义函数 fill_random
    #[cfg(target_arch = "wasm32")] // 条件编译属性
    { // 开始代码块
        unsafe { aurora_random_fill(dest.as_mut_ptr(), dest.len()) == 0 } // 不安全代码块
    } // 结束代码块
    #[cfg(not(target_arch = "wasm32"))] // 条件编译属性
    { // 开始代码块
        // 原生构建仅用于运行单元测试；使用操作系统 RNG。
        getrandom03::fill(dest).is_ok() // 字段/参数 getrandom03
    } // 结束代码块
} // 结束代码块

fn random_error() -> getrandom03::Error { // 定义函数 random_error
    getrandom03::Error::new_custom(1) // 字段/参数 getrandom03
} // 结束代码块

#[no_mangle] // 保持原始导出符号名
pub unsafe extern "Rust" fn __getrandom_v03_custom( // 定义公开函数 __getrandom_v03_custom
    dest: *mut u8, // 字段/参数 dest
    len: usize, // 字段/参数 len
) -> Result<(), getrandom03::Error> { // 执行语句
    if dest.is_null() { // 条件判断
        return Err(random_error()); // 返回结果
    } // 结束代码块
    let slice = std::slice::from_raw_parts_mut(dest, len); // 绑定变量 slice
    if fill_random(slice) { // 条件判断
        Ok(()) // 返回成功结果
    } else { // 否则分支
        Err(random_error()) // 返回错误结果
    } // 结束代码块
} // 结束代码块

fn fill_random_02(dest: &mut [u8]) -> Result<(), getrandom02::Error> { // 定义函数 fill_random_02
    if fill_random(dest) { // 条件判断
        Ok(()) // 返回成功结果
    } else { // 否则分支
        Err(getrandom02::Error::UNEXPECTED) // 返回错误结果
    } // 结束代码块
} // 结束代码块

getrandom02::register_custom_getrandom!(fill_random_02); // 字段/参数 getrandom02

#[cfg(test)] // 仅测试环境编译
mod tests { // 声明子模块 tests
    use super::*; // 引入模块 super::*
    use aurora_proto::proto::{ // 引入模块 aurora_proto::proto::
        decode_control, encode_host, Codec, HostMessage, MouseButton, MouseEventKind, // 执行语句
    }; // 结束代码块
    use snow::Builder; // 引入模块 snow::Builder

    fn call_with_strings( // 定义函数 call_with_strings
        function: unsafe extern "C" fn(*const u8, usize, *const u8, usize) -> i32, // 字段/参数 function
        a: &str, // 字段/参数 a
        b: &str, // 字段/参数 b
    ) -> Value { // 执行语句
        unsafe { assert_eq!(function(a.as_ptr(), a.len(), b.as_ptr(), b.len()), 0) }; // 不安全代码块
        let ptr = aurora_out_ptr(); // 绑定变量 ptr
        let len = aurora_out_len(); // 绑定变量 len
        serde_json::from_slice(unsafe { std::slice::from_raw_parts(ptr, len) }).unwrap() // 字段/参数 serde_json
    } // 结束代码块

    fn call_one(function: unsafe extern "C" fn(*const u8, usize) -> i32, value: &str) -> Value { // 定义函数 call_one
        unsafe { assert_eq!(function(value.as_ptr(), value.len()), 0) }; // 不安全代码块
        let ptr = aurora_out_ptr(); // 绑定变量 ptr
        let len = aurora_out_len(); // 绑定变量 len
        serde_json::from_slice(unsafe { std::slice::from_raw_parts(ptr, len) }).unwrap() // 字段/参数 serde_json
    } // 结束代码块

    #[test] // 单元测试用例标记
    fn web_core_allows_empty_password_session_start() { // 定义函数 web_core_allows_empty_password_session_start
        let start = call_with_strings(aurora_new_session, "", "123456789"); // 绑定变量 start
        assert_eq!(start["ok"], true); // 断言校验结果
        assert!(start["msg1"].as_str().is_some_and(|s| !s.is_empty())); // 断言校验结果
        assert!(derive_psk("", "123456789").is_ok()); // 断言校验结果
    } // 结束代码块

    #[test] // 单元测试用例标记
    fn web_core_handshake_and_transport_are_wire_compatible() { // 定义函数 web_core_handshake_and_transport_are_wire_compatible
        let password = "correct horse battery staple"; // 绑定变量 password
        let code = "123456789"; // 绑定变量 code
        let start = call_with_strings(aurora_new_session, password, code); // 绑定变量 start
        assert_eq!(start["ok"], true); // 断言校验结果
        let msg1 = decode_b64(start["msg1"].as_str().unwrap()).unwrap(); // 绑定变量 msg1

        // 手动构造响应端，使握手可以逐消息推进，同时保持 Web 核心纯同步。
        let psk = derive_psk(password, code).unwrap(); // 绑定变量 psk
        let params = NOISE_PARAMS.parse::<snow::params::NoiseParams>().unwrap(); // 绑定变量 params
        let builder = Builder::new(params); // 绑定变量 builder
        let keypair = builder.generate_keypair().unwrap(); // 绑定变量 keypair
        let mut responder = builder // 声明可变变量 responder
            .local_private_key(&keypair.private) // 调用方法 local_private_key
            .unwrap() // 提取结果值
            .psk(3, &psk) // 调用方法 psk
            .unwrap() // 提取结果值
            .build_responder() // 调用方法 build_responder
            .unwrap(); // 提取结果值
        let mut buf = vec![0_u8; 4096]; // 声明可变变量 buf
        responder.read_message(&msg1, &mut buf).unwrap(); // 执行语句
        let len = responder.write_message(&[], &mut buf).unwrap(); // 绑定变量 len
        let msg2 = buf[..len].to_vec(); // 绑定变量 msg2

        let handshake2 = call_one(aurora_handshake2, &STANDARD.encode(&msg2)); // 绑定变量 handshake2
        assert_eq!(handshake2["ok"], true); // 断言校验结果
        let msg3 = decode_b64(handshake2["msg3"].as_str().unwrap()).unwrap(); // 绑定变量 msg3
        responder.read_message(&msg3, &mut buf).unwrap(); // 执行语句
        let mut responder = responder.into_transport_mode().unwrap(); // 声明可变变量 responder

        // Web -> 被控端：加密的 Hello。
        let hello_envelope = unsafe { // 绑定变量 hello_envelope
            assert_eq!( // 断言校验结果
                aurora_seal_hello("browser".as_ptr(), 7, "windows".as_ptr(), 7), // 调用 aurora_seal_hello
                0 // 执行语句
            ); // 执行语句
            let ptr = aurora_out_ptr(); // 绑定变量 ptr
            let len = aurora_out_len(); // 绑定变量 len
            serde_json::from_slice::<Value>(std::slice::from_raw_parts(ptr, len)).unwrap() // 字段/参数 serde_json
        }; // 结束代码块
        let hello = decode_b64(hello_envelope["payload"].as_str().unwrap()).unwrap(); // 绑定变量 hello
        let mut plain = vec![0_u8; 4096]; // 声明可变变量 plain
        let len = responder.read_message(&hello, &mut plain).unwrap(); // 绑定变量 len
        let hello = decode_control(&plain[..len]).unwrap(); // 绑定变量 hello
        assert!( // 断言校验结果
            matches!(hello, ControlMessage::Hello { version, .. } if version == PROTOCOL_VERSION) // 执行语句
        ); // 执行语句

        // 被控端 -> Web：Welcome。
        let welcome = HostMessage::Welcome { // 绑定变量 welcome
            version: PROTOCOL_VERSION, // 字段/参数 version
            host: HostInfo { // 字段/参数 host
                device_name: "测试主机".into(), // 字段/参数 device_name
                os: "windows".into(), // 字段/参数 os
                arch: "x86_64".into(), // 字段/参数 arch
                app_version: "0.1.0".into(), // 字段/参数 app_version
                monitors: vec![aurora_proto::proto::MonitorInfo { // 字段/参数 monitors
                    id: 7, // 字段/参数 id
                    x: 0, // 字段/参数 x
                    y: 0, // 字段/参数 y
                    width: 1600, // 字段/参数 width
                    height: 900, // 字段/参数 height
                    scale_factor: 1.0, // 字段/参数 scale_factor
                }], // 执行语句
            }, // 结束代码块
            session_code: code.into(), // 字段/参数 session_code
        }; // 结束代码块
        let sealed = seal_host(&mut responder, &welcome); // 绑定变量 sealed
        let welcome_value = call_one(aurora_open_host, &STANDARD.encode(sealed)); // 绑定变量 welcome_value
        assert_eq!(welcome_value["kind"], "welcome"); // 断言校验结果
        assert_eq!(welcome_value["device_name"], "测试主机"); // 断言校验结果
        assert_eq!(welcome_value["monitors"][0]["width"], 1600); // 断言校验结果

        // 被控端 -> Web：多分片帧。每个分片单独加密，以验证传输互通性与帧重组。
        let jpeg = b"\xff\xd8aurora-test-frame\xff\xd9".to_vec(); // 绑定变量 jpeg
        let mid = jpeg.len() / 2; // 绑定变量 mid
        for (seq, offset, chunk) in [ // 遍历循环
            (42_u64, 0_usize, jpeg[..mid].to_vec()), // 执行语句
            (42_u64, mid, jpeg[mid..].to_vec()), // 执行语句
        ] { // 执行语句
            let message = HostMessage::FrameChunk { // 绑定变量 message
                seq, // 传入或列举 seq
                generation: 0, // 字段/参数 generation
                monitor_id: 7, // 字段/参数 monitor_id
                codec: Codec::Jpeg, // 字段/参数 codec
                width: 1600, // 字段/参数 width
                height: 900, // 字段/参数 height
                timestamp_ms: 1, // 字段/参数 timestamp_ms
                keyframe: true, // 字段/参数 keyframe
                total_len: jpeg.len() as u32, // 字段/参数 total_len
                offset: offset as u32, // 字段/参数 offset
                data: chunk, // 字段/参数 data
            }; // 结束代码块
            let sealed = seal_host(&mut responder, &message); // 绑定变量 sealed
            let value = call_one(aurora_open_host, &STANDARD.encode(sealed)); // 绑定变量 value
            if offset == 0 { // 条件判断
                assert_eq!(value["kind"], "frame_partial"); // 断言校验结果
            } else { // 否则分支
                assert_eq!(value["kind"], "frame"); // 断言校验结果
                assert_eq!(value["jpeg_bytes"], jpeg.len() as u64); // 断言校验结果
                assert_eq!( // 断言校验结果
                    decode_b64(value["jpeg_base64"].as_str().unwrap()).unwrap(), // 调用 decode_b64
                    jpeg // 执行语句
                ); // 执行语句
            } // 结束代码块
        } // 结束代码块

        // 重复分片必须被 FrameGate 拒绝。
        let duplicate = HostMessage::FrameChunk { // 绑定变量 duplicate
            seq: 42, // 字段/参数 seq
            generation: 0, // 字段/参数 generation
            monitor_id: 7, // 字段/参数 monitor_id
            codec: Codec::Jpeg, // 字段/参数 codec
            width: 1600, // 字段/参数 width
            height: 900, // 字段/参数 height
            timestamp_ms: 1, // 字段/参数 timestamp_ms
            keyframe: true, // 字段/参数 keyframe
            total_len: jpeg.len() as u32, // 字段/参数 total_len
            offset: 0, // 字段/参数 offset
            data: jpeg[..mid].to_vec(), // 字段/参数 data
        }; // 结束代码块
        let sealed = seal_host(&mut responder, &duplicate); // 绑定变量 sealed
        let value = call_one(aurora_open_host, &STANDARD.encode(sealed)); // 绑定变量 value
        assert_eq!(value["kind"], "duplicate"); // 断言校验结果

        // 被控端 -> Web：多分片局部区域更新，随载荷尺寸一并携带画布边界与补丁位置。
        let patch = b"\xff\xd8aurora-rect-patch\xff\xd9".to_vec(); // 绑定变量 patch
        let mid = patch.len() / 2; // 绑定变量 mid
        for (seq, offset, chunk) in [ // 遍历循环
            (43_u64, 0_usize, patch[..mid].to_vec()), // 执行语句
            (43_u64, mid, patch[mid..].to_vec()), // 执行语句
        ] { // 执行语句
            let message = HostMessage::FrameRect { // 绑定变量 message
                seq, // 传入或列举 seq
                generation: 0, // 字段/参数 generation
                monitor_id: 7, // 字段/参数 monitor_id
                codec: Codec::Jpeg, // 字段/参数 codec
                frame_width: 1600, // 字段/参数 frame_width
                frame_height: 900, // 字段/参数 frame_height
                x: 704, // 字段/参数 x
                y: 386, // 字段/参数 y
                width: 192, // 字段/参数 width
                height: 128, // 字段/参数 height
                timestamp_ms: 2, // 字段/参数 timestamp_ms
                keyframe: false, // 字段/参数 keyframe
                total_len: patch.len() as u32, // 字段/参数 total_len
                offset: offset as u32, // 字段/参数 offset
                data: chunk, // 字段/参数 data
            }; // 结束代码块
            let sealed = seal_host(&mut responder, &message); // 绑定变量 sealed
            let value = call_one(aurora_open_host, &STANDARD.encode(sealed)); // 绑定变量 value
            if offset == 0 { // 条件判断
                assert_eq!(value["kind"], "frame_partial"); // 断言校验结果
            } else { // 否则分支
                assert_eq!(value["kind"], "frame"); // 断言校验结果
                assert_eq!(value["jpeg_bytes"], patch.len() as u64); // 断言校验结果
                assert_eq!(value["frame_width"], 1600); // 断言校验结果
                assert_eq!(value["frame_height"], 900); // 断言校验结果
                assert_eq!(value["x"], 704); // 断言校验结果
                assert_eq!(value["y"], 386); // 断言校验结果
                assert_eq!(value["width"], 192); // 断言校验结果
                assert_eq!(value["height"], 128); // 断言校验结果
                assert_eq!( // 断言校验结果
                    decode_b64(value["jpeg_base64"].as_str().unwrap()).unwrap(), // 调用 decode_b64
                    patch // 执行语句
                ); // 执行语句
            } // 结束代码块
        } // 结束代码块

        // Web -> 被控端：鼠标控制消息。
        let control = br#"{"type":"mouse_button","button":"left","action":"down"}"#; // 绑定变量 control
        let value = call_one(aurora_control, std::str::from_utf8(control).unwrap()); // 绑定变量 value
        let sealed = decode_b64(value["payload"].as_str().unwrap()).unwrap(); // 绑定变量 sealed
        let len = responder.read_message(&sealed, &mut plain).unwrap(); // 绑定变量 len
        let control = decode_control(&plain[..len]).unwrap(); // 绑定变量 control
        assert!(matches!( // 断言校验结果
            control, // 传入或列举 control
            ControlMessage::MouseButton { // 执行语句
                button: MouseButton::Left, // 字段/参数 button
                action: MouseEventKind::Down // 字段/参数 action
            } // 结束代码块
        )); // 执行语句
    } // 结束代码块

    fn seal_host(transport: &mut snow::TransportState, message: &HostMessage) -> Vec<u8> { // 定义函数 seal_host
        let plain = encode_host(message).unwrap(); // 绑定变量 plain
        let mut output = vec![0_u8; plain.len() + 128]; // 声明可变变量 output
        let len = transport.write_message(&plain, &mut output).unwrap(); // 绑定变量 len
        output.truncate(len); // 执行语句
        output // 执行语句
    } // 结束代码块

    #[test] // 单元测试用例标记
    fn self_test_vector_matches_expected_hash() { // 定义函数 self_test_vector_matches_expected_hash
        let value = self_test_vector().unwrap(); // 绑定变量 value
        assert_eq!(value["msg1_len"], 48); // 断言校验结果
        assert_eq!(value["msg2_len"], 96); // 断言校验结果
        assert_eq!(value["msg3_len"], 64); // 断言校验结果
        assert_eq!( // 断言校验结果
            value["hash"].as_str().unwrap(), // 执行语句
            "9cfbd4cbb7739e476617a3ddab2334c6dd048946a184ec0a0b2e70ee0e1449c7" // 执行语句
        ); // 执行语句
        assert_eq!( // 断言校验结果
            value["ciphertext"].as_str().unwrap(), // 执行语句
            "9448c82e071191f3b185047e6d565cc721fe15ca163d93095c6eb2739fa50bd7daee71d2" // 执行语句
        ); // 执行语句
    } // 结束代码块

    #[test] // 单元测试用例标记
    fn random_bridge_is_available_for_native_tests() { // 定义函数 random_bridge_is_available_for_native_tests
        let mut bytes = [0_u8; 32]; // 声明可变变量 bytes
        assert!(fill_random(&mut bytes)); // 断言校验结果
        assert_ne!(bytes, [0_u8; 32]); // 断言校验结果
    } // 结束代码块

    fn open_host_bin_bytes(payload: &[u8]) -> (i32, Value, Vec<u8>) { // 定义函数 open_host_bin_bytes
        let ptr = aurora_bin_in_reserve(payload.len()); // 绑定变量 ptr
        if !payload.is_empty() { // 条件判断
            unsafe { // 不安全代码块
                std::slice::from_raw_parts_mut(ptr, payload.len()).copy_from_slice(payload); // 字段/参数 std
            } // 结束代码块
        } // 结束代码块
        let rc = aurora_open_host_bin(payload.len()); // 绑定变量 rc
        let json = unsafe { // 绑定变量 json
            serde_json::from_slice(std::slice::from_raw_parts( // 字段/参数 serde_json
                aurora_out_ptr(), // 调用 aurora_out_ptr
                aurora_out_len(), // 调用 aurora_out_len
            )) // 执行语句
            .unwrap() // 提取结果值
        }; // 结束代码块
        let bin = unsafe { // 绑定变量 bin
            std::slice::from_raw_parts(aurora_bin_ptr(), aurora_bin_len()).to_vec() // 字段/参数 std
        }; // 结束代码块
        (rc, json, bin) // 执行语句
    } // 结束代码块

    fn tagged(tag: u8, body: &[u8]) -> Vec<u8> { // 定义函数 tagged
        let mut out = Vec::with_capacity(body.len() + 1); // 声明可变变量 out
        out.push(tag); // 执行语句
        out.extend_from_slice(body); // 执行语句
        out // 执行语句
    } // 结束代码块

    #[test] // 单元测试用例标记
    fn binary_abi_handles_plain_video_cursor_and_control() { // 定义函数 binary_abi_handles_plain_video_cursor_and_control
        let password = "correct horse battery staple"; // 绑定变量 password
        let code = "123456789"; // 绑定变量 code
        let start = call_with_strings(aurora_new_session, password, code); // 绑定变量 start
        assert_eq!(start["ok"], true); // 断言校验结果
        let msg1 = decode_b64(start["msg1"].as_str().unwrap()).unwrap(); // 绑定变量 msg1

        let psk = derive_psk(password, code).unwrap(); // 绑定变量 psk
        let params = NOISE_PARAMS.parse::<snow::params::NoiseParams>().unwrap(); // 绑定变量 params
        let builder = Builder::new(params); // 绑定变量 builder
        let keypair = builder.generate_keypair().unwrap(); // 绑定变量 keypair
        let mut responder = builder // 声明可变变量 responder
            .local_private_key(&keypair.private) // 调用方法 local_private_key
            .unwrap() // 提取结果值
            .psk(3, &psk) // 调用方法 psk
            .unwrap() // 提取结果值
            .build_responder() // 调用方法 build_responder
            .unwrap(); // 提取结果值
        let mut buf = vec![0_u8; 4096]; // 声明可变变量 buf
        responder.read_message(&msg1, &mut buf).unwrap(); // 执行语句
        let len = responder.write_message(&[], &mut buf).unwrap(); // 绑定变量 len
        let msg2 = buf[..len].to_vec(); // 绑定变量 msg2

        let handshake2 = call_one(aurora_handshake2, &STANDARD.encode(&msg2)); // 绑定变量 handshake2
        assert_eq!(handshake2["ok"], true); // 断言校验结果
        let msg3 = decode_b64(handshake2["msg3"].as_str().unwrap()).unwrap(); // 绑定变量 msg3
        responder.read_message(&msg3, &mut buf).unwrap(); // 执行语句
        let mut responder = responder.into_transport_mode().unwrap(); // 声明可变变量 responder

        // 启用明文视频模式。
        let sealed_enable = seal_host(&mut responder, &HostMessage::PlainVideoEnabled); // 绑定变量 sealed_enable
        let (rc, val, bin) = open_host_bin_bytes(&sealed_enable); // 解构绑定变量
        assert_eq!(rc, 0); // 断言校验结果
        assert_eq!(val["kind"], "plain_video_enabled"); // 断言校验结果
        assert!(bin.is_empty()); // 断言校验结果

        // 明文 H.264 IDR 关键帧。
        let idr = vec![0, 0, 0, 1, 0x67, 0x64, 0x00, 0x28, 0, 0, 0, 1, 0x65, 0x88]; // 绑定变量 idr
        let key_msg = HostMessage::FrameChunk { // 绑定变量 key_msg
            seq: 1, // 字段/参数 seq
            generation: 0, // 字段/参数 generation
            monitor_id: 7, // 字段/参数 monitor_id
            codec: Codec::H264, // 字段/参数 codec
            width: 1920, // 字段/参数 width
            height: 1080, // 字段/参数 height
            timestamp_ms: 100, // 字段/参数 timestamp_ms
            keyframe: true, // 字段/参数 keyframe
            total_len: idr.len() as u32, // 字段/参数 total_len
            offset: 0, // 字段/参数 offset
            data: idr.clone(), // 字段/参数 data
        }; // 结束代码块
        let (rc, val, bin) = open_host_bin_bytes(&tagged(WIRE_PLAIN_TAG, &encode_host(&key_msg).unwrap())); // 解构绑定变量
        assert_eq!(rc, 0); // 断言校验结果
        assert_eq!(val["kind"], "frame"); // 断言校验结果
        assert_eq!(val["codec"], "h264"); // 断言校验结果
        assert_eq!(val["keyframe"], true); // 断言校验结果
        assert_eq!(val["bytes"], idr.len() as u64); // 断言校验结果
        assert!(val.get("h264_base64").is_none()); // 断言校验结果
        assert_eq!(bin, idr); // 断言校验结果

        // 明文 H.264 P 帧（非关键帧）。
        let pframe = vec![0, 0, 0, 1, 0x41, 0x9a, 0x22]; // 绑定变量 pframe
        let p_msg = HostMessage::FrameChunk { // 绑定变量 p_msg
            seq: 2, // 字段/参数 seq
            generation: 0, // 字段/参数 generation
            monitor_id: 7, // 字段/参数 monitor_id
            codec: Codec::H264, // 字段/参数 codec
            width: 1920, // 字段/参数 width
            height: 1080, // 字段/参数 height
            timestamp_ms: 116, // 字段/参数 timestamp_ms
            keyframe: false, // 字段/参数 keyframe
            total_len: pframe.len() as u32, // 字段/参数 total_len
            offset: 0, // 字段/参数 offset
            data: pframe.clone(), // 字段/参数 data
        }; // 结束代码块
        let (rc, val, bin) = open_host_bin_bytes(&tagged(WIRE_PLAIN_TAG, &encode_host(&p_msg).unwrap())); // 解构绑定变量
        assert_eq!(rc, 0); // 断言校验结果
        assert_eq!(val["kind"], "frame"); // 断言校验结果
        assert_eq!(val["keyframe"], false); // 断言校验结果
        assert_eq!(bin, pframe); // 断言校验结果

        // 明文 CursorPos，完整 u64 哈希以字符串形式保留。
        let cursor_hash: u64 = 0xfedc_ba98_7654_3211; // 绑定变量 cursor_hash
        let pos_msg = HostMessage::CursorPos { // 绑定变量 pos_msg
            monitor_id: 7, // 字段/参数 monitor_id
            x: 120, // 字段/参数 x
            y: 340, // 字段/参数 y
            visible: true, // 字段/参数 visible
            hash: cursor_hash, // 字段/参数 hash
        }; // 结束代码块
        let (rc, val, bin) = open_host_bin_bytes(&tagged(WIRE_PLAIN_TAG, &encode_host(&pos_msg).unwrap())); // 解构绑定变量
        assert_eq!(rc, 0); // 断言校验结果
        assert_eq!(val["kind"], "cursor_pos"); // 断言校验结果
        assert_eq!(val["x"], 120); // 断言校验结果
        assert_eq!(val["y"], 340); // 断言校验结果
        assert_eq!(val["visible"], true); // 断言校验结果
        assert_eq!(val["hash"], cursor_hash.to_string()); // 断言校验结果
        assert!(bin.is_empty()); // 断言校验结果

        // 加密的 CursorShape，PNG 数据通过二进制输出缓冲区返回。
        let png = b"\x89PNGcursor-glyph".to_vec(); // 绑定变量 png
        let shape_msg = HostMessage::CursorShape { // 绑定变量 shape_msg
            hash: cursor_hash, // 字段/参数 hash
            width: 32, // 字段/参数 width
            height: 32, // 字段/参数 height
            hotspot_x: 4, // 字段/参数 hotspot_x
            hotspot_y: 5, // 字段/参数 hotspot_y
            png: png.clone(), // 字段/参数 png
        }; // 结束代码块
        let sealed_shape = seal_host(&mut responder, &shape_msg); // 绑定变量 sealed_shape
        let (rc, val, bin) = open_host_bin_bytes(&tagged(WIRE_SEALED_TAG, &sealed_shape)); // 解构绑定变量
        assert_eq!(rc, 0); // 断言校验结果
        assert_eq!(val["kind"], "cursor_shape"); // 断言校验结果
        assert_eq!(val["hash"], cursor_hash.to_string()); // 断言校验结果
        assert_eq!(val["width"], 32); // 断言校验结果
        assert_eq!(val["height"], 32); // 断言校验结果
        assert_eq!(val["hotspot_x"], 4); // 断言校验结果
        assert_eq!(val["hotspot_y"], 5); // 断言校验结果
        assert_eq!(bin, png); // 断言校验结果

        // 伪造的明文非视频消息必须被拒绝。
        let spoofed = tagged( // 绑定变量 spoofed
            WIRE_PLAIN_TAG, // 构造或分支 WIRE_PLAIN_TAG
            &encode_host(&HostMessage::Bye { // 执行语句
                reason: "spoof".into(), // 字段/参数 reason
            }) // 结束代码块
            .unwrap(), // 提取结果值
        ); // 执行语句
        let (rc, val, bin) = open_host_bin_bytes(&spoofed); // 解构绑定变量
        assert_eq!(rc, -1); // 断言校验结果
        assert_eq!(val["ok"], false); // 断言校验结果
        assert!(bin.is_empty()); // 断言校验结果

        // 二进制出站控制消息在响应端应能正常解密。
        let mut plain = vec![0_u8; 4096]; // 声明可变变量 plain

        assert_eq!(aurora_pointer_move_bin(7, 0.25, 0.75), 0); // 断言校验结果
        let sealed = unsafe { std::slice::from_raw_parts(aurora_bin_ptr(), aurora_bin_len()).to_vec() }; // 绑定变量 sealed
        let len = responder.read_message(&sealed, &mut plain).unwrap(); // 绑定变量 len
        assert!(matches!( // 断言校验结果
            decode_control(&plain[..len]).unwrap(), // 调用 decode_control
            ControlMessage::PointerMove { monitor_id: 7, x, y } // 执行语句
                if (x - 0.25).abs() < 1e-9 && (y - 0.75).abs() < 1e-9 // 条件判断
        )); // 执行语句

        let cmd = br#"{"type":"mouse_button","button":"right","action":"down"}"#; // 绑定变量 cmd
        unsafe { assert_eq!(aurora_control_bin(cmd.as_ptr(), cmd.len()), 0) }; // 不安全代码块
        let sealed = unsafe { std::slice::from_raw_parts(aurora_bin_ptr(), aurora_bin_len()).to_vec() }; // 绑定变量 sealed
        let len = responder.read_message(&sealed, &mut plain).unwrap(); // 绑定变量 len
        assert!(matches!( // 断言校验结果
            decode_control(&plain[..len]).unwrap(), // 调用 decode_control
            ControlMessage::MouseButton { // 执行语句
                button: MouseButton::Right, // 字段/参数 button
                action: MouseEventKind::Down // 字段/参数 action
            } // 结束代码块
        )); // 执行语句

        let hash_str = cursor_hash.to_string(); // 绑定变量 hash_str
        unsafe { assert_eq!(aurora_request_cursor_shape_bin(hash_str.as_ptr(), hash_str.len()), 0) }; // 不安全代码块
        let sealed = unsafe { std::slice::from_raw_parts(aurora_bin_ptr(), aurora_bin_len()).to_vec() }; // 绑定变量 sealed
        let len = responder.read_message(&sealed, &mut plain).unwrap(); // 绑定变量 len
        assert!(matches!( // 断言校验结果
            decode_control(&plain[..len]).unwrap(), // 调用 decode_control
            ControlMessage::RequestCursorShape { hash } if hash == cursor_hash // 执行语句
        )); // 执行语句
    } // 结束代码块
} // 结束代码块
