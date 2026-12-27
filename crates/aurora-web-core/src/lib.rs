//! Browser-side Aurora Desk protocol core.
//!
//! This crate is compiled to `wasm32-unknown-unknown` and exposes a small raw
//! C ABI to `app.js`. It deliberately reuses `aurora-proto` (snow Noise,
//! Argon2id PSK derivation, bincode framing, `FrameGate` / `FrameAssembler`)
//! instead of reimplementing the wire protocol in JavaScript.

use std::cell::RefCell;

use aurora_proto::{
    decode_host, derive_psk, encode_control, normalize_code, AssembledFrame, Codec, ControlMessage,
    FrameAssembler, FrameGate, HostInfo, HostMessage, KeyEvent, MouseButton, MouseEventKind,
    NoiseInitiator, QualityUpdate, SecureSession, MAX_CONTROL_MESSAGE, NOISE_PARAMS,
    PROTOCOL_VERSION, WIRE_PLAIN_TAG, WIRE_SEALED_TAG,
};
use base64::{engine::general_purpose::STANDARD, Engine as _};
use serde::Deserialize;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

enum WebState {
    Handshaking(NoiseInitiator),
    Ready(SecureSession),
}

struct WebSession {
    state: Option<WebState>,
    gate: FrameGate,
    assembler: FrameAssembler,
    plain_video: bool,
    frames: u64,
    total_frame_bytes: u64,
}

thread_local! {
    static SESSION: RefCell<Option<WebSession>> = const { RefCell::new(None) };
    static OUTPUT: RefCell<Vec<u8>> = const { RefCell::new(Vec::new()) };
    static BINARY_IN: RefCell<Vec<u8>> = const { RefCell::new(Vec::new()) };
    static BINARY_OUT: RefCell<Vec<u8>> = const { RefCell::new(Vec::new()) };
}

fn set_output(bytes: Vec<u8>) {
    OUTPUT.with(|output| {
        let mut output = output.borrow_mut();
        output.clear();
        output.extend_from_slice(&bytes);
    });
}

fn set_binary_output(bytes: Vec<u8>) {
    BINARY_OUT.with(|output| {
        *output.borrow_mut() = bytes;
    });
}

fn clear_binary_output() {
    BINARY_OUT.with(|output| {
        output.borrow_mut().clear();
    });
}

fn fail(message: impl Into<String>) -> i32 {
    let value = json!({"ok": false, "error": message.into()});
    set_output(serde_json::to_vec(&value).unwrap_or_else(|_| b"{\"ok\":false}".to_vec()));
    -1
}

fn fail_bin(message: impl Into<String>) -> i32 {
    clear_binary_output();
    fail(message)
}

fn succeed(value: Value) -> i32 {
    set_output(serde_json::to_vec(&value).unwrap_or_else(|_| b"{\"ok\":false}".to_vec()));
    0
}

fn succeed_payload(payload: Vec<u8>) -> i32 {
    succeed(json!({"ok": true, "payload": STANDARD.encode(payload)}))
}

unsafe fn input_str<'a>(ptr: *const u8, len: usize) -> Result<&'a str, String> {
    if len == 0 {
        return Ok("");
    }
    if ptr.is_null() {
        return Err("null input".into());
    }
    let bytes = std::slice::from_raw_parts(ptr, len);
    std::str::from_utf8(bytes).map_err(|_| "input is not UTF-8".into())
}

fn decode_b64(input: &str) -> Result<Vec<u8>, String> {
    STANDARD
        .decode(input.trim())
        .map_err(|_| "invalid base64 input".into())
}

fn with_session<F>(f: F) -> i32
where
    F: FnOnce(&mut WebSession) -> Result<i32, String>,
{
    let Some(mut session) = SESSION.with(|cell| cell.borrow_mut().take()) else {
        return fail("session is not initialized");
    };
    let result = f(&mut session);
    let returned = match result {
        Ok(code) => code,
        Err(error) => fail(error),
    };
    SESSION.with(|cell| *cell.borrow_mut() = Some(session));
    returned
}

fn ready_session<'a>(session: &'a mut WebSession) -> Result<&'a mut SecureSession, String> {
    match session.state.as_mut() {
        Some(WebState::Ready(transport)) => Ok(transport),
        _ => Err("Noise handshake is not complete".into()),
    }
}

fn seal_control(session: &mut WebSession, message: &ControlMessage) -> Result<i32, String> {
    let plain = encode_control(message).map_err(|error| error.to_string())?;
    if plain.len() > MAX_CONTROL_MESSAGE {
        return Err("control message too large".into());
    }
    let sealed = ready_session(session)?
        .seal(&plain)
        .map_err(|error| error.to_string())?;
    Ok(succeed_payload(sealed))
}

fn seal_control_bin(session: &mut WebSession, message: &ControlMessage) -> Result<i32, String> {
    clear_binary_output();
    let plain = encode_control(message).map_err(|error| error.to_string())?;
    if plain.len() > MAX_CONTROL_MESSAGE {
        return Err("control message too large".into());
    }
    let sealed = ready_session(session)?
        .seal(&plain)
        .map_err(|error| error.to_string())?;
    set_binary_output(sealed);
    Ok(0)
}

/// Allocates a byte buffer for JavaScript. The caller must free it with
/// `aurora_free(ptr, len)`.
#[no_mangle]
pub extern "C" fn aurora_alloc(len: usize) -> *mut u8 {
    if len == 0 {
        return std::ptr::NonNull::<u8>::dangling().as_ptr();
    }
    let mut buffer = vec![0_u8; len];
    let pointer = buffer.as_mut_ptr();
    std::mem::forget(buffer);
    pointer
}

#[no_mangle]
pub unsafe extern "C" fn aurora_free(ptr: *mut u8, len: usize) {
    if !ptr.is_null() && len > 0 {
        drop(Vec::from_raw_parts(ptr, len, len));
    }
}

#[no_mangle]
pub extern "C" fn aurora_out_ptr() -> *const u8 {
    OUTPUT.with(|output| output.borrow().as_ptr())
}

#[no_mangle]
pub extern "C" fn aurora_out_len() -> usize {
    OUTPUT.with(|output| output.borrow().len())
}

#[no_mangle]
pub extern "C" fn aurora_bin_ptr() -> *const u8 {
    BINARY_OUT.with(|output| output.borrow().as_ptr())
}

#[no_mangle]
pub extern "C" fn aurora_bin_len() -> usize {
    BINARY_OUT.with(|output| output.borrow().len())
}

#[no_mangle]
pub extern "C" fn aurora_bin_in_reserve(len: usize) -> *mut u8 {
    if len == 0 {
        return std::ptr::NonNull::<u8>::dangling().as_ptr();
    }
    BINARY_IN.with(|input| {
        let mut buf = input.borrow_mut();
        if buf.len() < len {
            buf.resize(len, 0);
        } else {
            buf.truncate(len);
        }
        buf.as_mut_ptr()
    })
}

/// Starts a Noise XXpsk3 handshake as the controller/initiator.
#[no_mangle]
pub unsafe extern "C" fn aurora_new_session(
    password_ptr: *const u8,
    password_len: usize,
    code_ptr: *const u8,
    code_len: usize,
) -> i32 {
    let password = match input_str(password_ptr, password_len) {
        Ok(value) => value,
        Err(error) => return fail(error),
    };
    let code = match input_str(code_ptr, code_len) {
        Ok(value) => value,
        Err(error) => return fail(error),
    };
    let code = match normalize_code(code) {
        Ok(value) => value,
        Err(_) => return fail("会话码格式不正确"),
    };
    let (initiator, msg1) = match NoiseInitiator::start(password, &code, &[]) {
        Ok(value) => value,
        Err(error) => return fail(error.to_string()),
    };
    SESSION.with(|cell| {
        *cell.borrow_mut() = Some(WebSession {
            state: Some(WebState::Handshaking(initiator)),
            gate: FrameGate::new(),
            assembler: FrameAssembler::new(),
            plain_video: false,
            frames: 0,
            total_frame_bytes: 0,
        });
    });
    succeed(json!({"ok": true, "msg1": STANDARD.encode(msg1)}))
}

#[no_mangle]
pub unsafe extern "C" fn aurora_handshake2(msg2_ptr: *const u8, msg2_len: usize) -> i32 {
    let msg2 = match input_str(msg2_ptr, msg2_len).and_then(decode_b64) {
        Ok(value) => value,
        Err(error) => return fail(error),
    };
    with_session(|session| {
        let Some(WebState::Handshaking(initiator)) = session.state.take() else {
            return Err("Noise handshake is not in initiator state".into());
        };
        let (transport, msg3) = initiator.finish(&msg2).map_err(|error| error.to_string())?;
        session.state = Some(WebState::Ready(transport));
        Ok(succeed(json!({"ok": true, "msg3": STANDARD.encode(msg3)})))
    })
}

#[no_mangle]
pub unsafe extern "C" fn aurora_seal_hello(
    name_ptr: *const u8,
    name_len: usize,
    os_ptr: *const u8,
    os_len: usize,
) -> i32 {
    let name = match input_str(name_ptr, name_len) {
        Ok(value) => value,
        Err(error) => return fail(error),
    };
    let os = match input_str(os_ptr, os_len) {
        Ok(value) => value,
        Err(error) => return fail(error),
    };
    with_session(|session| {
        seal_control(
            session,
            &ControlMessage::Hello {
                version: PROTOCOL_VERSION,
                client_name: name.to_string(),
                client_os: os.to_string(),
                app_version: env!("CARGO_PKG_VERSION").into(),
            },
        )
    })
}

#[no_mangle]
pub extern "C" fn aurora_protocol_version() -> u16 {
    PROTOCOL_VERSION
}

#[no_mangle]
pub extern "C" fn aurora_request_jpeg() -> i32 {
    with_session(|session| seal_control(session, &ControlMessage::SetVideoCodec(Codec::Jpeg)))
}

#[no_mangle]
pub extern "C" fn aurora_request_jpeg_bin() -> i32 {
    with_session(|session| seal_control_bin(session, &ControlMessage::SetVideoCodec(Codec::Jpeg)))
}

#[no_mangle]
pub extern "C" fn aurora_request_keyframe() -> i32 {
    with_session(|session| seal_control(session, &ControlMessage::RequestKeyframe))
}

#[no_mangle]
pub extern "C" fn aurora_request_keyframe_bin() -> i32 {
    with_session(|session| seal_control_bin(session, &ControlMessage::RequestKeyframe))
}

#[no_mangle]
pub unsafe extern "C" fn aurora_request_cursor_shape_bin(
    hash_ptr: *const u8,
    hash_len: usize,
) -> i32 {
    let raw = match input_str(hash_ptr, hash_len) {
        Ok(value) => value,
        Err(error) => return fail_bin(error),
    };
    let hash = match raw.trim().parse::<u64>() {
        Ok(value) => value,
        Err(_) => return fail_bin("invalid cursor hash"),
    };
    with_session(|session| seal_control_bin(session, &ControlMessage::RequestCursorShape { hash }))
}

#[no_mangle]
pub extern "C" fn aurora_ping(sequence: u32) -> i32 {
    with_session(|session| {
        seal_control(
            session,
            &ControlMessage::Ping {
                sequence: u64::from(sequence),
            },
        )
    })
}

#[no_mangle]
pub extern "C" fn aurora_ping_bin(sequence: u32) -> i32 {
    with_session(|session| {
        seal_control_bin(
            session,
            &ControlMessage::Ping {
                sequence: u64::from(sequence),
            },
        )
    })
}

#[no_mangle]
pub extern "C" fn aurora_set_quality(
    _quality: u32,
    _max_width: u32,
    target_fps: u32,
    monitor_id: i32,
) -> i32 {
    with_session(|session| {
        seal_control(
            session,
            &ControlMessage::SetQuality(QualityUpdate {
                // 全链路固定原画质，只有帧率允许在 30..=120 之间。
                quality: 92,
                max_width: 3840,
                target_fps: target_fps.clamp(30, 120) as u8,
                monitor_id: (monitor_id >= 0).then_some(monitor_id as u32),
            }),
        )
    })
}

#[no_mangle]
pub extern "C" fn aurora_set_quality_bin(
    _quality: u32,
    _max_width: u32,
    target_fps: u32,
    monitor_id: i32,
) -> i32 {
    with_session(|session| {
        seal_control_bin(
            session,
            &ControlMessage::SetQuality(QualityUpdate {
                // 全链路固定原画质，只有帧率允许在 30..=120 之间。
                quality: 92,
                max_width: 3840,
                target_fps: target_fps.clamp(30, 120) as u8,
                monitor_id: (monitor_id >= 0).then_some(monitor_id as u32),
            }),
        )
    })
}

#[no_mangle]
pub extern "C" fn aurora_bye() -> i32 {
    with_session(|session| seal_control(session, &ControlMessage::Bye))
}

#[no_mangle]
pub extern "C" fn aurora_bye_bin() -> i32 {
    with_session(|session| seal_control_bin(session, &ControlMessage::Bye))
}

#[no_mangle]
pub extern "C" fn aurora_reset() {
    SESSION.with(|cell| *cell.borrow_mut() = None);
    BINARY_IN.with(|input| input.borrow_mut().clear());
    clear_binary_output();
    set_output(b"{\"ok\":true}".to_vec());
}

#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum BrowserCommand {
    PointerMove {
        monitor_id: u32,
        x: f64,
        y: f64,
    },
    MouseButton {
        button: MouseButton,
        action: MouseEventKind,
    },
    Wheel {
        horizontal: i32,
        vertical: i32,
    },
    Key {
        action: KeyAction,
        key: String,
    },
    Text {
        text: String,
    },
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
enum KeyAction {
    Down,
    Up,
}

fn parse_browser_command(raw: &str) -> Result<ControlMessage, String> {
    let command: BrowserCommand =
        serde_json::from_str(raw).map_err(|_| "invalid control command JSON".to_string())?;
    let message = match command {
        BrowserCommand::PointerMove { monitor_id, x, y } => ControlMessage::PointerMove {
            monitor_id,
            x: x.clamp(0.0, 1.0),
            y: y.clamp(0.0, 1.0),
        },
        BrowserCommand::MouseButton { button, action } => {
            ControlMessage::MouseButton { button, action }
        }
        BrowserCommand::Wheel {
            horizontal,
            vertical,
        } => ControlMessage::Wheel {
            horizontal,
            vertical,
        },
        BrowserCommand::Key { action, key } => ControlMessage::Key(match action {
            KeyAction::Down => KeyEvent::Down { key },
            KeyAction::Up => KeyEvent::Up { key },
        }),
        BrowserCommand::Text { text } => {
            if text.len() > 4096 {
                return Err("text input too large".into());
            }
            ControlMessage::Key(KeyEvent::Text { text })
        }
    };
    Ok(message)
}

#[no_mangle]
pub extern "C" fn aurora_pointer_move_bin(monitor_id: u32, x: f64, y: f64) -> i32 {
    if !x.is_finite() || !y.is_finite() {
        return fail_bin("pointer coordinate is not finite");
    }
    let message = ControlMessage::PointerMove {
        monitor_id,
        x: x.clamp(0.0, 1.0),
        y: y.clamp(0.0, 1.0),
    };
    with_session(|session| seal_control_bin(session, &message))
}

#[no_mangle]
pub unsafe extern "C" fn aurora_control(json_ptr: *const u8, json_len: usize) -> i32 {
    let raw = match input_str(json_ptr, json_len) {
        Ok(value) => value,
        Err(error) => return fail(error),
    };
    let message = match parse_browser_command(raw) {
        Ok(message) => message,
        Err(error) => return fail(error),
    };
    with_session(|session| seal_control(session, &message))
}

#[no_mangle]
pub unsafe extern "C" fn aurora_control_bin(json_ptr: *const u8, json_len: usize) -> i32 {
    let raw = match input_str(json_ptr, json_len) {
        Ok(value) => value,
        Err(error) => return fail_bin(error),
    };
    let message = match parse_browser_command(raw) {
        Ok(message) => message,
        Err(error) => return fail_bin(error),
    };
    with_session(|session| seal_control_bin(session, &message))
}

fn decode_host_payload(session: &mut WebSession, payload: &[u8]) -> Result<HostMessage, String> {
    if session.plain_video {
        if let [WIRE_PLAIN_TAG, rest @ ..] = payload {
            if let Ok(message) = decode_host(rest) {
                if message.is_video() {
                    return Ok(message);
                }
                return Err("unexpected plaintext non-video host message".into());
            }
            // Defensive fallback if an older host sent untagged ciphertext starting with 0x01.
        } else if let [WIRE_SEALED_TAG, rest @ ..] = payload {
            if let Ok(plain) = ready_session(session)?.open(rest) {
                return decode_host(&plain).map_err(|error| error.to_string());
            }
            // Defensive fallback if an older host sent untagged ciphertext starting with 0x00.
        }
    }
    let plain = ready_session(session)?
        .open(payload)
        .map_err(|error| error.to_string())?;
    decode_host(&plain).map_err(|error| error.to_string())
}

#[no_mangle]
pub unsafe extern "C" fn aurora_open_host(payload_ptr: *const u8, payload_len: usize) -> i32 {
    clear_binary_output();
    let payload = match input_str(payload_ptr, payload_len).and_then(decode_b64) {
        Ok(value) => value,
        Err(error) => return fail(error),
    };
    with_session(|session| {
        let message = decode_host_payload(session, &payload)?;
        handle_host_message(session, message, false)
    })
}

#[no_mangle]
pub extern "C" fn aurora_open_host_bin(len: usize) -> i32 {
    clear_binary_output();
    BINARY_IN.with(|input| {
        let buf = input.borrow();
        if len > buf.len() {
            return fail_bin("binary input out of bounds");
        }
        let payload = &buf[..len];
        with_session(|session| {
            let message = decode_host_payload(session, payload)?;
            handle_host_message(session, message, true)
        })
    })
}

fn handle_host_message(
    session: &mut WebSession,
    message: HostMessage,
    binary_out: bool,
) -> Result<i32, String> {
    clear_binary_output();
    match message {
        HostMessage::Welcome {
            version,
            host,
            session_code,
        } => Ok(succeed(welcome_value(version, &host, &session_code))),
        HostMessage::PlainVideoEnabled => {
            session.plain_video = true;
            Ok(succeed(json!({"ok": true, "kind": "plain_video_enabled"})))
        }
        HostMessage::FrameChunk { .. } | HostMessage::FrameRect { .. } => {
            open_frame(session, message, binary_out)
        }
        HostMessage::CursorShape {
            hash,
            width,
            height,
            hotspot_x,
            hotspot_y,
            png,
        } => {
            let hash_str = hash.to_string();
            if binary_out {
                let bytes = png.len();
                set_binary_output(png);
                Ok(succeed(json!({
                    "ok": true,
                    "kind": "cursor_shape",
                    "hash": hash_str,
                    "width": width,
                    "height": height,
                    "hotspot_x": hotspot_x,
                    "hotspot_y": hotspot_y,
                    "bytes": bytes,
                })))
            } else {
                Ok(succeed(json!({
                    "ok": true,
                    "kind": "cursor_shape",
                    "hash": hash_str,
                    "width": width,
                    "height": height,
                    "hotspot_x": hotspot_x,
                    "hotspot_y": hotspot_y,
                    "bytes": png.len(),
                    "png_base64": STANDARD.encode(&png),
                })))
            }
        }
        HostMessage::CursorPos {
            monitor_id,
            x,
            y,
            visible,
            hash,
        } => Ok(succeed(json!({
            "ok": true,
            "kind": "cursor_pos",
            "monitor_id": monitor_id,
            "x": x,
            "y": y,
            "visible": visible,
            "hash": hash.to_string(),
        }))),
        HostMessage::Pong { sequence } => Ok(succeed(
            json!({"ok": true, "kind": "pong", "sequence": sequence}),
        )),
        HostMessage::Notice { level, text } => Ok(succeed(json!({
            "ok": true,
            "kind": "notice",
            "level": format!("{level:?}").to_lowercase(),
            "text": text,
        }))),
        HostMessage::SecureDesktop {
            active,
            interactive,
            reason,
        } => Ok(succeed(json!({
            "ok": true,
            "kind": "secure_desktop",
            "active": active,
            "interactive": interactive,
            "reason": reason,
        }))),
        HostMessage::Bye { reason } => Ok(succeed(json!({
            "ok": true,
            "kind": "bye",
            "reason": reason,
        }))),
        HostMessage::ClipboardText { text } => Ok(succeed(json!({
            "ok": true,
            "kind": "clipboard_text",
            "text": text,
        }))),
        HostMessage::ClipboardImage { width, height, .. } => Ok(succeed(json!({
            "ok": true,
            "kind": "clipboard_image",
            "width": width,
            "height": height,
        }))),
        HostMessage::P2pAccept { .. }
        | HostMessage::P2pReject { .. }
        | HostMessage::P2pStatus { .. }
        | HostMessage::P2pHeartbeat { .. }
        | HostMessage::FileOffer { .. }
        | HostMessage::FileAccept { .. }
        | HostMessage::FileChunk { .. }
        | HostMessage::FileComplete { .. }
        | HostMessage::FileCancel { .. }
        | HostMessage::FileDigest { .. } => Ok(succeed(json!({"ok": true, "kind": "ignored"}))),
    }
}

fn welcome_value(version: u16, host: &HostInfo, session_code: &str) -> Value {
    json!({
        "ok": true,
        "kind": "welcome",
        "version": version,
        "session_code": session_code,
        "device_name": host.device_name,
        "os": host.os,
        "arch": host.arch,
        "app_version": host.app_version,
        "monitors": host.monitors,
    })
}

fn open_frame(
    session: &mut WebSession,
    message: HostMessage,
    binary_out: bool,
) -> Result<i32, String> {
    match &message {
        HostMessage::FrameChunk {
            generation,
            seq,
            offset,
            total_len,
            data,
            ..
        }
        | HostMessage::FrameRect {
            generation,
            seq,
            offset,
            total_len,
            data,
            ..
        } => {
            if !session
                .gate
                .accepts(*generation, *seq, *offset, *total_len, data.len())
            {
                return Ok(succeed(json!({"ok": true, "kind": "duplicate"})));
            }
        }
        _ => return Err("not a frame chunk".into()),
    };
    let assembled = session
        .assembler
        .push(message, web_now_ms())
        .map_err(|error| error.to_string())?;
    let Some(frame) = assembled else {
        return Ok(succeed(json!({"ok": true, "kind": "frame_partial"})));
    };
    session.frames = session.frames.saturating_add(1);
    session.total_frame_bytes = session
        .total_frame_bytes
        .saturating_add(frame.data.len() as u64);
    let frames = session.frames;
    let total_bytes = session.total_frame_bytes;
    if binary_out {
        let meta = frame_value_bin(&frame, frames, total_bytes);
        set_binary_output(frame.data);
        Ok(succeed(meta))
    } else {
        Ok(succeed(frame_value(&frame, frames, total_bytes)))
    }
}

fn frame_value_bin(frame: &AssembledFrame, frames: u64, total_bytes: u64) -> Value {
    json!({
        "ok": true,
        "kind": "frame",
        "seq": frame.seq,
        "monitor_id": frame.monitor_id,
        "codec": match frame.codec { Codec::Jpeg => "jpeg", Codec::H264 => "h264" },
        "width": frame.width,
        "height": frame.height,
        "frame_width": frame.rect.map_or(frame.width, |rect| rect.frame_width),
        "frame_height": frame.rect.map_or(frame.height, |rect| rect.frame_height),
        "x": frame.rect.map_or(0, |rect| rect.x),
        "y": frame.rect.map_or(0, |rect| rect.y),
        "timestamp_ms": frame.timestamp_ms,
        "keyframe": frame.keyframe,
        "bytes": frame.data.len(),
        "jpeg_bytes": frame.data.len(),
        "frames": frames,
        "total_frame_bytes": total_bytes,
    })
}

fn frame_value(frame: &AssembledFrame, frames: u64, total_bytes: u64) -> Value {
    json!({
        "ok": true,
        "kind": "frame",
        "seq": frame.seq,
        "monitor_id": frame.monitor_id,
        "codec": match frame.codec { Codec::Jpeg => "jpeg", Codec::H264 => "h264" },
        "width": frame.width,
        "height": frame.height,
        "frame_width": frame.rect.map_or(frame.width, |rect| rect.frame_width),
        "frame_height": frame.rect.map_or(frame.height, |rect| rect.frame_height),
        "x": frame.rect.map_or(0, |rect| rect.x),
        "y": frame.rect.map_or(0, |rect| rect.y),
        "timestamp_ms": frame.timestamp_ms,
        "keyframe": frame.keyframe,
        "jpeg_bytes": frame.data.len(),
        "jpeg_base64": (frame.codec == Codec::Jpeg).then(|| STANDARD.encode(&frame.data)),
        "h264_base64": (frame.codec == Codec::H264).then(|| STANDARD.encode(&frame.data)),
        "frames": frames,
        "total_frame_bytes": total_bytes,
    })
}

fn self_test_vector() -> Result<Value, String> {
    let params: snow::params::NoiseParams = NOISE_PARAMS
        .parse()
        .map_err(|error: snow::Error| error.to_string())?;
    let psk = derive_psk("aurora-web-vector-password-2026", "123456789")
        .map_err(|error| error.to_string())?;
    let initiator_static = [0x11_u8; 32];
    let initiator_ephemeral = [0x21_u8; 32];
    let responder_static = [0x31_u8; 32];
    let responder_ephemeral = [0x41_u8; 32];
    let mut initiator = snow::Builder::new(params.clone())
        .local_private_key(&initiator_static)
        .map_err(|error| error.to_string())?
        .fixed_ephemeral_key_for_testing_only(&initiator_ephemeral)
        .psk(3, &psk)
        .map_err(|error| error.to_string())?
        .build_initiator()
        .map_err(|error| error.to_string())?;
    let mut responder = snow::Builder::new(params)
        .local_private_key(&responder_static)
        .map_err(|error| error.to_string())?
        .fixed_ephemeral_key_for_testing_only(&responder_ephemeral)
        .psk(3, &psk)
        .map_err(|error| error.to_string())?
        .build_responder()
        .map_err(|error| error.to_string())?;
    let mut buf = vec![0_u8; 4096];
    let mut read = vec![0_u8; 4096];
    let len = initiator
        .write_message(&[], &mut buf)
        .map_err(|error| error.to_string())?;
    let msg1 = buf[..len].to_vec();
    responder
        .read_message(&msg1, &mut read)
        .map_err(|error| error.to_string())?;
    let len = responder
        .write_message(&[], &mut buf)
        .map_err(|error| error.to_string())?;
    let msg2 = buf[..len].to_vec();
    initiator
        .read_message(&msg2, &mut read)
        .map_err(|error| error.to_string())?;
    let len = initiator
        .write_message(&[], &mut buf)
        .map_err(|error| error.to_string())?;
    let msg3 = buf[..len].to_vec();
    responder
        .read_message(&msg3, &mut read)
        .map_err(|error| error.to_string())?;
    let mut initiator = initiator
        .into_transport_mode()
        .map_err(|error| error.to_string())?;
    let mut responder = responder
        .into_transport_mode()
        .map_err(|error| error.to_string())?;
    let mut ciphertext = vec![0_u8; 128];
    let len = initiator
        .write_message(b"aurora-web-vector-v1", &mut ciphertext)
        .map_err(|error| error.to_string())?;
    let ciphertext = ciphertext[..len].to_vec();
    responder
        .read_message(&ciphertext, &mut read)
        .map_err(|error| error.to_string())?;
    let mut reply = vec![0_u8; 128];
    let len = responder
        .write_message(b"aurora-web-vector-reply", &mut reply)
        .map_err(|error| error.to_string())?;
    let reply = reply[..len].to_vec();
    let opened = {
        let mut plain = vec![0_u8; 128];
        let len = initiator
            .read_message(&reply, &mut plain)
            .map_err(|error| error.to_string())?;
        plain[..len].to_vec()
    };
    if opened != b"aurora-web-vector-reply" {
        return Err("self-test reply mismatch".into());
    }
    let mut hasher = Sha256::new();
    hasher.update(&msg1);
    hasher.update(&msg2);
    hasher.update(&msg3);
    hasher.update(&ciphertext);
    let hash = to_hex(&hasher.finalize());
    Ok(json!({
        "ok": true,
        "hash": hash,
        "ciphertext": to_hex(&ciphertext),
        "msg1_len": msg1.len(),
        "msg2_len": msg2.len(),
        "msg3_len": msg3.len(),
    }))
}

fn to_hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

#[no_mangle]
pub extern "C" fn aurora_self_test() -> i32 {
    match self_test_vector() {
        Ok(value) => succeed(value),
        Err(error) => fail(error),
    }
}

// ---------------------------------------------------------------------------
// Randomness bridge for getrandom 0.2 and 0.3 on wasm32-unknown-unknown.
// The JavaScript loader supplies `env.aurora_random_fill`, backed by
// `crypto.getRandomValues`. No CDN or async call is involved.
// ---------------------------------------------------------------------------

#[cfg(target_arch = "wasm32")]
unsafe extern "C" {
    fn aurora_random_fill(dest: *mut u8, len: usize) -> i32;
    fn aurora_now_ms() -> f64;
}

fn web_now_ms() -> u64 {
    #[cfg(target_arch = "wasm32")]
    {
        unsafe { aurora_now_ms() as u64 }
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        aurora_proto::now_ms()
    }
}

fn fill_random(dest: &mut [u8]) -> bool {
    #[cfg(target_arch = "wasm32")]
    {
        unsafe { aurora_random_fill(dest.as_mut_ptr(), dest.len()) == 0 }
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        // Native builds only run unit tests; use the OS RNG.
        getrandom03::fill(dest).is_ok()
    }
}

fn random_error() -> getrandom03::Error {
    getrandom03::Error::new_custom(1)
}

#[no_mangle]
pub unsafe extern "Rust" fn __getrandom_v03_custom(
    dest: *mut u8,
    len: usize,
) -> Result<(), getrandom03::Error> {
    if dest.is_null() {
        return Err(random_error());
    }
    let slice = std::slice::from_raw_parts_mut(dest, len);
    if fill_random(slice) {
        Ok(())
    } else {
        Err(random_error())
    }
}

fn fill_random_02(dest: &mut [u8]) -> Result<(), getrandom02::Error> {
    if fill_random(dest) {
        Ok(())
    } else {
        Err(getrandom02::Error::UNEXPECTED)
    }
}

getrandom02::register_custom_getrandom!(fill_random_02);

#[cfg(test)]
mod tests {
    use super::*;
    use aurora_proto::{
        decode_control, encode_host, Codec, HostMessage, MouseButton, MouseEventKind,
    };
    use snow::Builder;

    fn call_with_strings(
        function: unsafe extern "C" fn(*const u8, usize, *const u8, usize) -> i32,
        a: &str,
        b: &str,
    ) -> Value {
        unsafe { assert_eq!(function(a.as_ptr(), a.len(), b.as_ptr(), b.len()), 0) };
        let ptr = aurora_out_ptr();
        let len = aurora_out_len();
        serde_json::from_slice(unsafe { std::slice::from_raw_parts(ptr, len) }).unwrap()
    }

    fn call_one(function: unsafe extern "C" fn(*const u8, usize) -> i32, value: &str) -> Value {
        unsafe { assert_eq!(function(value.as_ptr(), value.len()), 0) };
        let ptr = aurora_out_ptr();
        let len = aurora_out_len();
        serde_json::from_slice(unsafe { std::slice::from_raw_parts(ptr, len) }).unwrap()
    }

    #[test]
    fn web_core_allows_empty_password_session_start() {
        let start = call_with_strings(aurora_new_session, "", "123456789");
        assert_eq!(start["ok"], true);
        assert!(start["msg1"].as_str().is_some_and(|s| !s.is_empty()));
        assert!(derive_psk("", "123456789").is_ok());
    }

    #[test]
    fn web_core_handshake_and_transport_are_wire_compatible() {
        let password = "correct horse battery staple";
        let code = "123456789";
        let start = call_with_strings(aurora_new_session, password, code);
        assert_eq!(start["ok"], true);
        let msg1 = decode_b64(start["msg1"].as_str().unwrap()).unwrap();

        // Build the responder manually so the handshake can proceed message by
        // message while the web core stays purely synchronous.
        let psk = derive_psk(password, code).unwrap();
        let params = NOISE_PARAMS.parse::<snow::params::NoiseParams>().unwrap();
        let builder = Builder::new(params);
        let keypair = builder.generate_keypair().unwrap();
        let mut responder = builder
            .local_private_key(&keypair.private)
            .unwrap()
            .psk(3, &psk)
            .unwrap()
            .build_responder()
            .unwrap();
        let mut buf = vec![0_u8; 4096];
        responder.read_message(&msg1, &mut buf).unwrap();
        let len = responder.write_message(&[], &mut buf).unwrap();
        let msg2 = buf[..len].to_vec();

        let handshake2 = call_one(aurora_handshake2, &STANDARD.encode(&msg2));
        assert_eq!(handshake2["ok"], true);
        let msg3 = decode_b64(handshake2["msg3"].as_str().unwrap()).unwrap();
        responder.read_message(&msg3, &mut buf).unwrap();
        let mut responder = responder.into_transport_mode().unwrap();

        // Web -> host: encrypted Hello.
        let hello_envelope = unsafe {
            assert_eq!(
                aurora_seal_hello("browser".as_ptr(), 7, "windows".as_ptr(), 7),
                0
            );
            let ptr = aurora_out_ptr();
            let len = aurora_out_len();
            serde_json::from_slice::<Value>(std::slice::from_raw_parts(ptr, len)).unwrap()
        };
        let hello = decode_b64(hello_envelope["payload"].as_str().unwrap()).unwrap();
        let mut plain = vec![0_u8; 4096];
        let len = responder.read_message(&hello, &mut plain).unwrap();
        let hello = decode_control(&plain[..len]).unwrap();
        assert!(
            matches!(hello, ControlMessage::Hello { version, .. } if version == PROTOCOL_VERSION)
        );

        // Host -> web: Welcome.
        let welcome = HostMessage::Welcome {
            version: PROTOCOL_VERSION,
            host: HostInfo {
                device_name: "测试主机".into(),
                os: "windows".into(),
                arch: "x86_64".into(),
                app_version: "0.1.0".into(),
                monitors: vec![aurora_proto::MonitorInfo {
                    id: 7,
                    x: 0,
                    y: 0,
                    width: 1600,
                    height: 900,
                    scale_factor: 1.0,
                }],
            },
            session_code: code.into(),
        };
        let sealed = seal_host(&mut responder, &welcome);
        let welcome_value = call_one(aurora_open_host, &STANDARD.encode(sealed));
        assert_eq!(welcome_value["kind"], "welcome");
        assert_eq!(welcome_value["device_name"], "测试主机");
        assert_eq!(welcome_value["monitors"][0]["width"], 1600);

        // Host -> web: a multi-chunk frame. Each chunk is sealed separately,
        // proving transport interoperability and frame reassembly.
        let jpeg = b"\xff\xd8aurora-test-frame\xff\xd9".to_vec();
        let mid = jpeg.len() / 2;
        for (seq, offset, chunk) in [
            (42_u64, 0_usize, jpeg[..mid].to_vec()),
            (42_u64, mid, jpeg[mid..].to_vec()),
        ] {
            let message = HostMessage::FrameChunk {
                seq,
                generation: 0,
                monitor_id: 7,
                codec: Codec::Jpeg,
                width: 1600,
                height: 900,
                timestamp_ms: 1,
                keyframe: true,
                total_len: jpeg.len() as u32,
                offset: offset as u32,
                data: chunk,
            };
            let sealed = seal_host(&mut responder, &message);
            let value = call_one(aurora_open_host, &STANDARD.encode(sealed));
            if offset == 0 {
                assert_eq!(value["kind"], "frame_partial");
            } else {
                assert_eq!(value["kind"], "frame");
                assert_eq!(value["jpeg_bytes"], jpeg.len() as u64);
                assert_eq!(
                    decode_b64(value["jpeg_base64"].as_str().unwrap()).unwrap(),
                    jpeg
                );
            }
        }

        // Duplicate chunk must be rejected by FrameGate.
        let duplicate = HostMessage::FrameChunk {
            seq: 42,
            generation: 0,
            monitor_id: 7,
            codec: Codec::Jpeg,
            width: 1600,
            height: 900,
            timestamp_ms: 1,
            keyframe: true,
            total_len: jpeg.len() as u32,
            offset: 0,
            data: jpeg[..mid].to_vec(),
        };
        let sealed = seal_host(&mut responder, &duplicate);
        let value = call_one(aurora_open_host, &STANDARD.encode(sealed));
        assert_eq!(value["kind"], "duplicate");

        // Host -> web: a multi-chunk partial-region update carries the canvas
        // bounds and patch placement alongside the payload dimensions.
        let patch = b"\xff\xd8aurora-rect-patch\xff\xd9".to_vec();
        let mid = patch.len() / 2;
        for (seq, offset, chunk) in [
            (43_u64, 0_usize, patch[..mid].to_vec()),
            (43_u64, mid, patch[mid..].to_vec()),
        ] {
            let message = HostMessage::FrameRect {
                seq,
                generation: 0,
                monitor_id: 7,
                codec: Codec::Jpeg,
                frame_width: 1600,
                frame_height: 900,
                x: 704,
                y: 386,
                width: 192,
                height: 128,
                timestamp_ms: 2,
                keyframe: false,
                total_len: patch.len() as u32,
                offset: offset as u32,
                data: chunk,
            };
            let sealed = seal_host(&mut responder, &message);
            let value = call_one(aurora_open_host, &STANDARD.encode(sealed));
            if offset == 0 {
                assert_eq!(value["kind"], "frame_partial");
            } else {
                assert_eq!(value["kind"], "frame");
                assert_eq!(value["jpeg_bytes"], patch.len() as u64);
                assert_eq!(value["frame_width"], 1600);
                assert_eq!(value["frame_height"], 900);
                assert_eq!(value["x"], 704);
                assert_eq!(value["y"], 386);
                assert_eq!(value["width"], 192);
                assert_eq!(value["height"], 128);
                assert_eq!(
                    decode_b64(value["jpeg_base64"].as_str().unwrap()).unwrap(),
                    patch
                );
            }
        }

        // Web -> host: mouse control message.
        let control = br#"{"type":"mouse_button","button":"left","action":"down"}"#;
        let value = call_one(aurora_control, std::str::from_utf8(control).unwrap());
        let sealed = decode_b64(value["payload"].as_str().unwrap()).unwrap();
        let len = responder.read_message(&sealed, &mut plain).unwrap();
        let control = decode_control(&plain[..len]).unwrap();
        assert!(matches!(
            control,
            ControlMessage::MouseButton {
                button: MouseButton::Left,
                action: MouseEventKind::Down
            }
        ));
    }

    fn seal_host(transport: &mut snow::TransportState, message: &HostMessage) -> Vec<u8> {
        let plain = encode_host(message).unwrap();
        let mut output = vec![0_u8; plain.len() + 128];
        let len = transport.write_message(&plain, &mut output).unwrap();
        output.truncate(len);
        output
    }

    #[test]
    fn self_test_vector_matches_expected_hash() {
        let value = self_test_vector().unwrap();
        assert_eq!(value["msg1_len"], 48);
        assert_eq!(value["msg2_len"], 96);
        assert_eq!(value["msg3_len"], 64);
        assert_eq!(
            value["hash"].as_str().unwrap(),
            "9cfbd4cbb7739e476617a3ddab2334c6dd048946a184ec0a0b2e70ee0e1449c7"
        );
        assert_eq!(
            value["ciphertext"].as_str().unwrap(),
            "9448c82e071191f3b185047e6d565cc721fe15ca163d93095c6eb2739fa50bd7daee71d2"
        );
    }

    #[test]
    fn random_bridge_is_available_for_native_tests() {
        let mut bytes = [0_u8; 32];
        assert!(fill_random(&mut bytes));
        assert_ne!(bytes, [0_u8; 32]);
    }

    fn open_host_bin_bytes(payload: &[u8]) -> (i32, Value, Vec<u8>) {
        let ptr = aurora_bin_in_reserve(payload.len());
        if !payload.is_empty() {
            unsafe {
                std::slice::from_raw_parts_mut(ptr, payload.len()).copy_from_slice(payload);
            }
        }
        let rc = aurora_open_host_bin(payload.len());
        let json = unsafe {
            serde_json::from_slice(std::slice::from_raw_parts(
                aurora_out_ptr(),
                aurora_out_len(),
            ))
            .unwrap()
        };
        let bin = unsafe {
            std::slice::from_raw_parts(aurora_bin_ptr(), aurora_bin_len()).to_vec()
        };
        (rc, json, bin)
    }

    fn tagged(tag: u8, body: &[u8]) -> Vec<u8> {
        let mut out = Vec::with_capacity(body.len() + 1);
        out.push(tag);
        out.extend_from_slice(body);
        out
    }

    #[test]
    fn binary_abi_handles_plain_video_cursor_and_control() {
        let password = "correct horse battery staple";
        let code = "123456789";
        let start = call_with_strings(aurora_new_session, password, code);
        assert_eq!(start["ok"], true);
        let msg1 = decode_b64(start["msg1"].as_str().unwrap()).unwrap();

        let psk = derive_psk(password, code).unwrap();
        let params = NOISE_PARAMS.parse::<snow::params::NoiseParams>().unwrap();
        let builder = Builder::new(params);
        let keypair = builder.generate_keypair().unwrap();
        let mut responder = builder
            .local_private_key(&keypair.private)
            .unwrap()
            .psk(3, &psk)
            .unwrap()
            .build_responder()
            .unwrap();
        let mut buf = vec![0_u8; 4096];
        responder.read_message(&msg1, &mut buf).unwrap();
        let len = responder.write_message(&[], &mut buf).unwrap();
        let msg2 = buf[..len].to_vec();

        let handshake2 = call_one(aurora_handshake2, &STANDARD.encode(&msg2));
        assert_eq!(handshake2["ok"], true);
        let msg3 = decode_b64(handshake2["msg3"].as_str().unwrap()).unwrap();
        responder.read_message(&msg3, &mut buf).unwrap();
        let mut responder = responder.into_transport_mode().unwrap();

        // Enable plaintext video mode.
        let sealed_enable = seal_host(&mut responder, &HostMessage::PlainVideoEnabled);
        let (rc, val, bin) = open_host_bin_bytes(&sealed_enable);
        assert_eq!(rc, 0);
        assert_eq!(val["kind"], "plain_video_enabled");
        assert!(bin.is_empty());

        // Plaintext H.264 IDR keyframe.
        let idr = vec![0, 0, 0, 1, 0x67, 0x64, 0x00, 0x28, 0, 0, 0, 1, 0x65, 0x88];
        let key_msg = HostMessage::FrameChunk {
            seq: 1,
            generation: 0,
            monitor_id: 7,
            codec: Codec::H264,
            width: 1920,
            height: 1080,
            timestamp_ms: 100,
            keyframe: true,
            total_len: idr.len() as u32,
            offset: 0,
            data: idr.clone(),
        };
        let (rc, val, bin) = open_host_bin_bytes(&tagged(WIRE_PLAIN_TAG, &encode_host(&key_msg).unwrap()));
        assert_eq!(rc, 0);
        assert_eq!(val["kind"], "frame");
        assert_eq!(val["codec"], "h264");
        assert_eq!(val["keyframe"], true);
        assert_eq!(val["bytes"], idr.len() as u64);
        assert!(val.get("h264_base64").is_none());
        assert_eq!(bin, idr);

        // Plaintext H.264 P-frame (non-keyframe).
        let pframe = vec![0, 0, 0, 1, 0x41, 0x9a, 0x22];
        let p_msg = HostMessage::FrameChunk {
            seq: 2,
            generation: 0,
            monitor_id: 7,
            codec: Codec::H264,
            width: 1920,
            height: 1080,
            timestamp_ms: 116,
            keyframe: false,
            total_len: pframe.len() as u32,
            offset: 0,
            data: pframe.clone(),
        };
        let (rc, val, bin) = open_host_bin_bytes(&tagged(WIRE_PLAIN_TAG, &encode_host(&p_msg).unwrap()));
        assert_eq!(rc, 0);
        assert_eq!(val["kind"], "frame");
        assert_eq!(val["keyframe"], false);
        assert_eq!(bin, pframe);

        // Plaintext CursorPos with full u64 hash preserved as string.
        let cursor_hash: u64 = 0xfedc_ba98_7654_3211;
        let pos_msg = HostMessage::CursorPos {
            monitor_id: 7,
            x: 120,
            y: 340,
            visible: true,
            hash: cursor_hash,
        };
        let (rc, val, bin) = open_host_bin_bytes(&tagged(WIRE_PLAIN_TAG, &encode_host(&pos_msg).unwrap()));
        assert_eq!(rc, 0);
        assert_eq!(val["kind"], "cursor_pos");
        assert_eq!(val["x"], 120);
        assert_eq!(val["y"], 340);
        assert_eq!(val["visible"], true);
        assert_eq!(val["hash"], cursor_hash.to_string());
        assert!(bin.is_empty());

        // Sealed CursorShape with PNG returned in binary output buffer.
        let png = b"\x89PNGcursor-glyph".to_vec();
        let shape_msg = HostMessage::CursorShape {
            hash: cursor_hash,
            width: 32,
            height: 32,
            hotspot_x: 4,
            hotspot_y: 5,
            png: png.clone(),
        };
        let sealed_shape = seal_host(&mut responder, &shape_msg);
        let (rc, val, bin) = open_host_bin_bytes(&tagged(WIRE_SEALED_TAG, &sealed_shape));
        assert_eq!(rc, 0);
        assert_eq!(val["kind"], "cursor_shape");
        assert_eq!(val["hash"], cursor_hash.to_string());
        assert_eq!(val["width"], 32);
        assert_eq!(val["height"], 32);
        assert_eq!(val["hotspot_x"], 4);
        assert_eq!(val["hotspot_y"], 5);
        assert_eq!(bin, png);

        // Spoofed plaintext non-video message must be rejected.
        let spoofed = tagged(
            WIRE_PLAIN_TAG,
            &encode_host(&HostMessage::Bye {
                reason: "spoof".into(),
            })
            .unwrap(),
        );
        let (rc, val, bin) = open_host_bin_bytes(&spoofed);
        assert_eq!(rc, -1);
        assert_eq!(val["ok"], false);
        assert!(bin.is_empty());

        // Binary outbound controls decrypt cleanly on responder.
        let mut plain = vec![0_u8; 4096];

        assert_eq!(aurora_pointer_move_bin(7, 0.25, 0.75), 0);
        let sealed = unsafe { std::slice::from_raw_parts(aurora_bin_ptr(), aurora_bin_len()).to_vec() };
        let len = responder.read_message(&sealed, &mut plain).unwrap();
        assert!(matches!(
            decode_control(&plain[..len]).unwrap(),
            ControlMessage::PointerMove { monitor_id: 7, x, y }
                if (x - 0.25).abs() < 1e-9 && (y - 0.75).abs() < 1e-9
        ));

        let cmd = br#"{"type":"mouse_button","button":"right","action":"down"}"#;
        unsafe { assert_eq!(aurora_control_bin(cmd.as_ptr(), cmd.len()), 0) };
        let sealed = unsafe { std::slice::from_raw_parts(aurora_bin_ptr(), aurora_bin_len()).to_vec() };
        let len = responder.read_message(&sealed, &mut plain).unwrap();
        assert!(matches!(
            decode_control(&plain[..len]).unwrap(),
            ControlMessage::MouseButton {
                button: MouseButton::Right,
                action: MouseEventKind::Down
            }
        ));

        let hash_str = cursor_hash.to_string();
        unsafe { assert_eq!(aurora_request_cursor_shape_bin(hash_str.as_ptr(), hash_str.len()), 0) };
        let sealed = unsafe { std::slice::from_raw_parts(aurora_bin_ptr(), aurora_bin_len()).to_vec() };
        let len = responder.read_message(&sealed, &mut plain).unwrap();
        assert!(matches!(
            decode_control(&plain[..len]).unwrap(),
            ControlMessage::RequestCursorShape { hash } if hash == cursor_hash
        ));
    }
}
