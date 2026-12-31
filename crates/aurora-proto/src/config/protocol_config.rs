//! 线协议核心常量配置（对应 Java 工程中的 config 配置包）。
//!
//! 集中管理协议版本、报文上限、帧分片尺寸、文件传输限制、剪贴板限制以及
//! Noise 握手与 Argon2id 密钥派生参数，供客户端、服务端与浏览器 WASM 核心共享。

/// v5 将双向的 `ClipboardImage` 重新定义为分片 PNG 字节，并将密码错误的
/// Noise 握手向响应端报告为 `AuthFailed`。
pub const PROTOCOL_VERSION: u16 = 7; // 定义常量 PROTOCOL_VERSION
/// 单条 bincode 编码控制消息的大小上限。文件分片携带 60 KiB 载荷，
/// 因此信封需要比普通指针/按键消息稍大的空间，同时仍需满足 [`MAX_WIRE_PAYLOAD`] 限制。
pub const MAX_CONTROL_MESSAGE: usize = 62 * 1024; // 定义常量 MAX_CONTROL_MESSAGE
/// 单条中继 JSON 载荷是对最多 65,535 字节 Noise 消息的 base64 编码
///（约 88 KiB）。将 WebSocket 信封保持在 256 KiB 可留出充足余量，
/// 同时防止未认证对端在校验前让中继服务缓冲 2 MiB 的数据帧。
pub const MAX_WS_MESSAGE: usize = 32 * 1024 * 1024; // 定义常量 MAX_WS_MESSAGE
/// Noise 传输明文的最大尺寸：65,535 字节线协议上限减去 16 字节 AEAD 标签。
pub const MAX_WIRE_PAYLOAD: usize = 65_535 - 16; // 定义常量 MAX_WIRE_PAYLOAD
pub const MAX_FRAME_CHUNK: usize = 60 * 1024; // 定义常量 MAX_FRAME_CHUNK
/// 明文（未加密）视频帧绕过 65,535 字节的 Noise 线协议上限，
/// 可发送较大的单次分片以降低封包开销。
pub const MAX_PLAIN_FRAME_CHUNK: usize = 4 * 1024 * 1024; // 定义常量 MAX_PLAIN_FRAME_CHUNK
pub const MAX_FRAME_BYTES: usize = 32 * 1024 * 1024; // 定义常量 MAX_FRAME_BYTES
pub const MAX_INFLIGHT_FRAMES: usize = 4; // 定义常量 MAX_INFLIGHT_FRAMES
/// 单个会话中所有部分重组帧的总字节上限。防止对端通过通告多个
/// 永远不会完成的大帧来预占数十 MB 内存。
pub const MAX_INFLIGHT_FRAME_BYTES: usize = 64 * 1024 * 1024; // 定义常量 MAX_INFLIGHT_FRAME_BYTES
pub const MAX_FILE_CHUNK: usize = 60 * 1024; // 定义常量 MAX_FILE_CHUNK
pub const MAX_FILE_SIZE: u64 = 4 * 1024 * 1024 * 1024; // 定义常量 MAX_FILE_SIZE
/// `FileOffer.sha256` 中的哨兵值，表示摘要将在所有分片发送完成后
/// 通过 `FileDigest` 消息下发。这使得双向都能在单次哈希的同时流式传输文件，
/// 而无需为生成 offer 预先完整读取文件。
pub const FILE_DIGEST_PENDING: [u8; 32] = [0_u8; 32]; // 定义常量 FILE_DIGEST_PENDING
/// 剪贴板文本通过单条控制消息传输，因此经 bincode 封装后必须小于 [`MAX_CONTROL_MESSAGE`]。
pub const MAX_TEXT_CLIPBOARD: usize = 12 * 1024; // 定义常量 MAX_TEXT_CLIPBOARD
/// 剪贴板图片以压缩 PNG 字节传输，并拆分为 [`CLIPBOARD_IMAGE_CHUNK`] 大小的控制消息。
/// 解码像素预算用于防止恶意对端通过大量微小分片通告超大图片。
pub const MAX_IMAGE_CLIPBOARD: usize = 4 * 1024 * 1024; // 定义常量 MAX_IMAGE_CLIPBOARD
pub const MAX_IMAGE_CLIPBOARD_PIXELS: u64 = 4096 * 4096; // 定义常量 MAX_IMAGE_CLIPBOARD_PIXELS
pub const CLIPBOARD_IMAGE_CHUNK: usize = 60 * 1024; // 定义常量 CLIPBOARD_IMAGE_CHUNK
/// 部分重组的剪贴板图片超过此时长后将被丢弃。
pub const CLIPBOARD_IMAGE_TIMEOUT_MS: u64 = 10 * 1000; // 定义常量 CLIPBOARD_IMAGE_TIMEOUT_MS
pub const MAX_ROOM_CLIENTS: usize = 4; // 定义常量 MAX_ROOM_CLIENTS
/// 附加到 `Hello.client_os` 的可选能力标识。早于硬件视频支持的 v4 协议对端
/// 会忽略它并继续传输 JPEG。
pub const H264_HELLO_SUFFIX: &str = ";video=h264"; // 定义常量 H264_HELLO_SUFFIX
/// 附加到 `Hello.client_os` 的可选能力标识：控制端接受明文（未加密）视频载荷，
/// 以削减逐帧 Noise 加解密开销。仅桌面端会附加此标识；中继端始终无法感知。
pub const PLAIN_VIDEO_HELLO_SUFFIX: &str = ";video=plain"; // 定义常量 PLAIN_VIDEO_HELLO_SUFFIX
/// 附加到 `Hello.client_os` 的可选能力标识：控制端自行合成真实的被控端光标，
/// 因此被控端跳过逐帧 GDI 光标绘制，改为发送光标形状/位置元数据。
pub const CURSOR_META_HELLO_SUFFIX: &str = ";cursor=meta"; // 定义常量 CURSOR_META_HELLO_SUFFIX
/// 被控端发送 [`HostMessage::PlainVideoEnabled`] 后，附加在被控端到控制端
/// 载荷前的线协议标签。`0x00` 表示 Noise 密文，`0x01` 表示明文 bincode。
/// 不支持该能力的对端仍保持旧的无标签密文格式。
pub const WIRE_SEALED_TAG: u8 = 0x00; // 定义常量 WIRE_SEALED_TAG
pub const WIRE_PLAIN_TAG: u8 = 0x01; // 定义常量 WIRE_PLAIN_TAG
pub const DEFAULT_PORT: u16 = 8765; // 定义常量 DEFAULT_PORT
pub const ROOM_LIFETIME_SECS: u64 = 12 * 60 * 60; // 定义常量 ROOM_LIFETIME_SECS
pub const SESSION_IDLE_SECS: u64 = 10 * 60; // 定义常量 SESSION_IDLE_SECS
pub const NOISE_PARAMS: &str = "Noise_XXpsk3_25519_ChaChaPoly_BLAKE2s"; // 定义常量 NOISE_PARAMS
pub const ARGON2_MEMORY_KIB: u32 = 19 * 1024; // 定义常量 ARGON2_MEMORY_KIB
pub const ARGON2_ITERATIONS: u32 = 2; // 定义常量 ARGON2_ITERATIONS
pub const ARGON2_LANES: u32 = 1; // 定义常量 ARGON2_LANES

pub const SESSION_CODE_LEN: usize = 9; // 定义常量 SESSION_CODE_LEN
pub const PASSWORD_MIN_LEN: usize = 12; // 定义常量 PASSWORD_MIN_LEN
pub const PASSWORD_MAX_LEN: usize = 128; // 定义常量 PASSWORD_MAX_LEN
pub const PASSWORD_LEN: usize = 16; // 定义常量 PASSWORD_LEN
pub const CODE_ALPHABET: &[u8] = b"0123456789"; // 定义常量 CODE_ALPHABET
pub const PASSWORD_ALPHABET: &[u8] = b"abcdefghijkmnopqrstuvwxyzABCDEFGHJKLMNPQRSTUVWXYZ23456789"; // 定义常量 PASSWORD_ALPHABET

