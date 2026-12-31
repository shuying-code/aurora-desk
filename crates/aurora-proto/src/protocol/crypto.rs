//! 加密握手与身份密钥派生模块（对应 Java 工程中的 protocol.crypto）。
//!
//! 负责会话码与密码的生成/归一化校验、Argon2id PSK 派生、Noise_XXpsk3 握手状态机
//! 以及传输层 AEAD 加密会话 [SecureSession]，同时承载原协议模块全部单元测试。

use std::fmt; // 引入模块 std::fmt

use argon2::{Algorithm, Argon2, Params, Version}; // 引入模块 argon2::
use sha2::{Digest, Sha256}; // 引入模块 sha2::
use snow::{Builder, HandshakeState, TransportState}; // 引入模块 snow::
use zeroize::Zeroizing; // 引入模块 zeroize::Zeroizing

use crate::config::protocol_config::{ // 引入模块 crate::config::protocol_config::
    ARGON2_ITERATIONS, ARGON2_LANES, ARGON2_MEMORY_KIB, CODE_ALPHABET, MAX_WIRE_PAYLOAD, // 构造或分支 ARGON2_ITERATIONS
    NOISE_PARAMS, PASSWORD_ALPHABET, PASSWORD_LEN, // 构造或分支 NOISE_PARAMS
    SESSION_CODE_LEN, // 构造或分支 SESSION_CODE_LEN
}; // 结束代码块
use crate::model::error::ProtoError; // 引入模块 crate::model::error::ProtoError
use crate::protocol::codec::MessageWire; // 引入模块 crate::protocol::codec::MessageWire

pub fn generate_session_code() -> String { // 定义公开函数 generate_session_code
    use rand::Rng; // 引入模块 rand::Rng
    let mut rng = rand::thread_rng(); // 声明可变变量 rng
    let mut raw = String::with_capacity(12); // 声明可变变量 raw
    for _ in 0..SESSION_CODE_LEN { // 遍历循环
        let idx = rng.gen_range(0..CODE_ALPHABET.len()); // 绑定变量 idx
        raw.push(CODE_ALPHABET[idx] as char); // 执行语句
    } // 结束代码块
    raw // 执行语句
} // 结束代码块

pub fn generate_password() -> String { // 定义公开函数 generate_password
    use rand::{seq::SliceRandom, Rng}; // 引入模块 rand::
    let mut rng = rand::thread_rng(); // 声明可变变量 rng
    let lower: Vec<u8> = PASSWORD_ALPHABET // 绑定变量 lower
        .iter() // 调用方法 iter
        .copied() // 调用方法 copied
        .filter(|b| b.is_ascii_lowercase()) // 按条件过滤
        .collect(); // 收集为集合
    let upper: Vec<u8> = PASSWORD_ALPHABET // 绑定变量 upper
        .iter() // 调用方法 iter
        .copied() // 调用方法 copied
        .filter(|b| b.is_ascii_uppercase()) // 按条件过滤
        .collect(); // 收集为集合
    let digits: Vec<u8> = PASSWORD_ALPHABET // 绑定变量 digits
        .iter() // 调用方法 iter
        .copied() // 调用方法 copied
        .filter(|b| b.is_ascii_digit()) // 按条件过滤
        .collect(); // 收集为集合
    let mut chars = Vec::with_capacity(PASSWORD_LEN); // 声明可变变量 chars
    chars.push(lower[rng.gen_range(0..lower.len())]); // 执行语句
    chars.push(upper[rng.gen_range(0..upper.len())]); // 执行语句
    chars.push(digits[rng.gen_range(0..digits.len())]); // 执行语句
    while chars.len() < PASSWORD_LEN { // 条件循环
        chars.push(PASSWORD_ALPHABET[rng.gen_range(0..PASSWORD_ALPHABET.len())]); // 执行语句
    } // 结束代码块
    chars.shuffle(&mut rng); // 执行语句
    chars.into_iter().map(char::from).collect() // 执行语句
} // 结束代码块

pub fn normalize_code(input: &str) -> Result<String, ProtoError> { // 定义公开函数 normalize_code
    let clean: String = input // 绑定变量 clean
        .chars() // 调用方法 chars
        .filter(|c| c.is_ascii_alphanumeric()) // 按条件过滤
        .collect::<String>() // 收集为集合
        .to_ascii_uppercase(); // 调用方法 to_ascii_uppercase
    if clean.len() != SESSION_CODE_LEN || !clean.bytes().all(|b| CODE_ALPHABET.contains(&b)) { // 条件判断
        return Err(ProtoError::InvalidCode); // 返回结果
    } // 结束代码块
    Ok(clean) // 返回成功结果
} // 结束代码块

pub fn validate_password(_password: &str) -> Result<(), ProtoError> { // 定义公开函数 validate_password
    Ok(()) // 返回成功结果
} // 结束代码块

/// 根据明文密码和房间号派生 32 字节 Noise PSK。
/// 公开盐值是房间号经域分离后的哈希，绝不直接使用房间号本身。
pub fn derive_psk(password: &str, code: &str) -> Result<Zeroizing<[u8; 32]>, ProtoError> { // 定义公开函数 derive_psk
    validate_password(password)?; // 调用 validate_password
    let code = normalize_code(code)?; // 绑定变量 code
    let params = Params::new(ARGON2_MEMORY_KIB, ARGON2_ITERATIONS, ARGON2_LANES, Some(32)) // 绑定变量 params
        .map_err(|err| ProtoError::Crypto(err.to_string()))?; // 错误处理与转换
    let argon = Argon2::new(Algorithm::Argon2id, Version::V0x13, params); // 绑定变量 argon
    let mut out = Zeroizing::new([0_u8; 32]); // 声明可变变量 out
    let digest = Sha256::digest(format!("aurora-desk/psk-salt/v1/{code}").as_bytes()); // 绑定变量 digest
    let salt = &digest[..16]; // 绑定变量 salt
    argon // 执行语句
        .hash_password_into(password.as_bytes(), salt, out.as_mut()) // 调用方法 hash_password_into
        .map_err(|err| ProtoError::Crypto(err.to_string()))?; // 错误处理与转换
    Ok(out) // 返回成功结果
} // 结束代码块

pub fn room_id_for_code(code: &str) -> Result<[u8; 16], ProtoError> { // 定义公开函数 room_id_for_code
    let normalized = normalize_code(code)?; // 绑定变量 normalized
    let digest = Sha256::digest(format!("aurora-room/{normalized}").as_bytes()); // 绑定变量 digest
    let mut id = [0_u8; 16]; // 声明可变变量 id
    id.copy_from_slice(&digest[..16]); // 执行语句
    Ok(id) // 返回成功结果
} // 结束代码块

/// 将 P2P 数据通道绑定到单个已认证的中继会话。两个令牌均在中继 Noise 会话内
/// 交换；没有密码的攻击者无法使双方在此值上达成一致。
pub fn derive_p2p_session_id( // 定义公开函数 derive_p2p_session_id
    code: &str, // 字段/参数 code
    client_token: &[u8; 32], // 字段/参数 client_token
    host_token: &[u8; 32], // 字段/参数 host_token
) -> Result<[u8; 32], ProtoError> { // 执行语句
    let normalized = normalize_code(code)?; // 绑定变量 normalized
    let mut hasher = Sha256::new(); // 声明可变变量 hasher
    hasher.update(b"aurora-desk/p2p-session/v1"); // 执行语句
    hasher.update(normalized.as_bytes()); // 执行语句
    hasher.update(client_token); // 执行语句
    hasher.update(host_token); // 执行语句
    let digest = hasher.finalize(); // 绑定变量 digest
    let mut session_id = [0_u8; 32]; // 声明可变变量 session_id
    session_id.copy_from_slice(&digest); // 执行语句
    Ok(session_id) // 返回成功结果
} // 结束代码块

pub struct SecureSession { // 定义结构体 SecureSession
    transport: TransportState, // 字段/参数 transport
} // 结束代码块

impl fmt::Debug for SecureSession { // 实现方法或特征
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result { // 定义函数 fmt
        f.write_str("SecureSession(<noise transport>)") // 执行语句
    } // 结束代码块
} // 结束代码块

impl SecureSession { // 实现方法或特征
    pub fn new(transport: TransportState) -> Self { // 定义公开函数 new
        Self { transport } // 构造或分支 Self
    } // 结束代码块

    pub fn seal(&mut self, plaintext: &[u8]) -> Result<Vec<u8>, ProtoError> { // 定义公开函数 seal
        if plaintext.len() > MAX_WIRE_PAYLOAD { // 条件判断
            return Err(ProtoError::TooLarge); // 返回结果
        } // 结束代码块
        let mut out = vec![0_u8; plaintext.len() + 16 + 64]; // 声明可变变量 out
        let len = self // 绑定变量 len
            .transport // 调用方法 transport
            .write_message(plaintext, &mut out) // 调用方法 write_message
            .map_err(|err| ProtoError::Crypto(err.to_string()))?; // 错误处理与转换
        out.truncate(len); // 执行语句
        Ok(out) // 返回成功结果
    } // 结束代码块

    pub fn open(&mut self, ciphertext: &[u8]) -> Result<Vec<u8>, ProtoError> { // 定义公开函数 open
        // Noise 传输消息在链路上限制为 65,535 字节（含 16 字节 AEAD 标签）。
        // 在为明文缓冲区分配内存之前先拒绝超大的中继载荷。
        if ciphertext.len() < 16 || ciphertext.len() > MAX_WIRE_PAYLOAD + 16 { // 条件判断
            return Err(ProtoError::TooLarge); // 返回结果
        } // 结束代码块
        let mut out = vec![0_u8; ciphertext.len().saturating_sub(16)]; // 声明可变变量 out
        let len = self // 绑定变量 len
            .transport // 调用方法 transport
            .read_message(ciphertext, &mut out) // 调用方法 read_message
            .map_err(|err| ProtoError::Crypto(err.to_string()))?; // 错误处理与转换
        out.truncate(len); // 执行语句
        Ok(out) // 返回成功结果
    } // 结束代码块
} // 结束代码块

/// 供浏览器/WASM 客户端使用的同步 Noise 发起端。
///
/// 该实现有意与 [`handshake_initiator_with_prologue`] 保持完全一致：
/// 相同的参数字符串、相同的位于位置 3 的 Argon2id 派生 PSK 以及相同的 prologue 绑定。
pub struct NoiseInitiator { // 定义结构体 NoiseInitiator
    noise: HandshakeState, // 字段/参数 noise
} // 结束代码块

impl fmt::Debug for NoiseInitiator { // 实现方法或特征
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result { // 定义函数 fmt
        f.write_str("NoiseInitiator(<noise handshake>)") // 执行语句
    } // 结束代码块
} // 结束代码块

impl NoiseInitiator { // 实现方法或特征
    pub fn start( // 定义公开函数 start
        password: &str, // 字段/参数 password
        code: &str, // 字段/参数 code
        prologue: &[u8], // 字段/参数 prologue
    ) -> Result<(Self, Vec<u8>), ProtoError> { // 执行语句
        let psk = derive_psk(password, code)?; // 绑定变量 psk
        let params = NOISE_PARAMS // 绑定变量 params
            .parse() // 调用方法 parse
            .map_err(|err: snow::Error| ProtoError::Crypto(err.to_string()))?; // 错误处理与转换
        let builder = Builder::new(params) // 绑定变量 builder
            .prologue(prologue) // 调用方法 prologue
            .map_err(|err: snow::Error| ProtoError::Crypto(err.to_string()))?; // 错误处理与转换
        let keypair = builder // 绑定变量 keypair
            .generate_keypair() // 调用方法 generate_keypair
            .map_err(|err| ProtoError::Crypto(err.to_string()))?; // 错误处理与转换
        let mut noise = builder // 声明可变变量 noise
            .local_private_key(&keypair.private) // 调用方法 local_private_key
            .map_err(|err| ProtoError::Crypto(err.to_string()))? // 错误处理与转换
            .psk(3, &psk) // 调用方法 psk
            .map_err(|err| ProtoError::Crypto(err.to_string()))? // 错误处理与转换
            .build_initiator() // 调用方法 build_initiator
            .map_err(|err| ProtoError::Crypto(err.to_string()))?; // 错误处理与转换
        let mut buf = vec![0_u8; 4096]; // 声明可变变量 buf
        let len = noise // 绑定变量 len
            .write_message(&[], &mut buf) // 调用方法 write_message
            .map_err(|err| ProtoError::Crypto(err.to_string()))?; // 错误处理与转换
        Ok((Self { noise }, buf[..len].to_vec())) // 返回成功结果
    } // 结束代码块

    /// 消费响应端的第二条握手消息，返回发起端的第三条消息以及就绪的传输会话。
    pub fn finish(mut self, msg2: &[u8]) -> Result<(SecureSession, Vec<u8>), ProtoError> { // 定义公开函数 finish
        let mut buf = vec![0_u8; 4096]; // 声明可变变量 buf
        self.noise // 执行语句
            .read_message(msg2, &mut buf) // 调用方法 read_message
            .map_err(|err| ProtoError::Crypto(err.to_string()))?; // 错误处理与转换
        let len = self // 绑定变量 len
            .noise // 调用方法 noise
            .write_message(&[], &mut buf) // 调用方法 write_message
            .map_err(|err| ProtoError::Crypto(err.to_string()))?; // 错误处理与转换
        let msg3 = buf[..len].to_vec(); // 绑定变量 msg3
        let transport = self // 绑定变量 transport
            .noise // 调用方法 noise
            .into_transport_mode() // 调用方法 into_transport_mode
            .map_err(|err| ProtoError::Crypto(err.to_string()))?; // 错误处理与转换
        Ok((SecureSession::new(transport), msg3)) // 返回成功结果
    } // 结束代码块
} // 结束代码块


/// 控制端作为发起端，负责发送第 1 条消息。
pub async fn handshake_initiator<W: MessageWire>( // 定义公开异步函数 handshake_initiator
    password: &str, // 字段/参数 password
    code: &str, // 字段/参数 code
    wire: &mut W, // 字段/参数 wire
) -> Result<SecureSession, ProtoError> { // 执行语句
    handshake_initiator_with_prologue(password, code, &[], wire).await // 调用 handshake_initiator_with_prologue
} // 结束代码块

/// 与 [`handshake_initiator`] 相同，但会将应用层 prologue 绑定到 Noise 握手哈希中。
/// P2P 数据通道使用此机制绑定到特定的已认证中继会话。
pub async fn handshake_initiator_with_prologue<W: MessageWire>( // 定义公开异步函数 handshake_initiator_with_prologue
    password: &str, // 字段/参数 password
    code: &str, // 字段/参数 code
    prologue: &[u8], // 字段/参数 prologue
    wire: &mut W, // 字段/参数 wire
) -> Result<SecureSession, ProtoError> { // 执行语句
    let (initiator, msg1) = NoiseInitiator::start(password, code, prologue)?; // 解构绑定变量
    wire.send(msg1).await?; // 错误向上传播
    let reply = wire.recv().await?; // 绑定变量 reply
    let (session, msg3) = initiator.finish(&reply)?; // 解构绑定变量
    wire.send(msg3).await?; // 错误向上传播
    Ok(session) // 返回成功结果
} // 结束代码块

pub async fn handshake_responder<W: MessageWire>( // 定义公开异步函数 handshake_responder
    password: &str, // 字段/参数 password
    code: &str, // 字段/参数 code
    wire: &mut W, // 字段/参数 wire
) -> Result<SecureSession, ProtoError> { // 执行语句
    handshake_responder_with_prologue(password, code, &[], wire).await // 调用 handshake_responder_with_prologue
} // 结束代码块

/// [`handshake_initiator_with_prologue`] 对应的响应端实现。
pub async fn handshake_responder_with_prologue<W: MessageWire>( // 定义公开异步函数 handshake_responder_with_prologue
    password: &str, // 字段/参数 password
    code: &str, // 字段/参数 code
    prologue: &[u8], // 字段/参数 prologue
    wire: &mut W, // 字段/参数 wire
) -> Result<SecureSession, ProtoError> { // 执行语句
    let psk = derive_psk(password, code)?; // 绑定变量 psk
    let params = NOISE_PARAMS // 绑定变量 params
        .parse() // 调用方法 parse
        .map_err(|err: snow::Error| ProtoError::Crypto(err.to_string()))?; // 错误处理与转换
    let builder = Builder::new(params) // 绑定变量 builder
        .prologue(prologue) // 调用方法 prologue
        .map_err(|err: snow::Error| ProtoError::Crypto(err.to_string()))?; // 错误处理与转换
    let keypair = builder // 绑定变量 keypair
        .generate_keypair() // 调用方法 generate_keypair
        .map_err(|err| ProtoError::Crypto(err.to_string()))?; // 错误处理与转换
    let mut noise = builder // 声明可变变量 noise
        .local_private_key(&keypair.private) // 调用方法 local_private_key
        .map_err(|err| ProtoError::Crypto(err.to_string()))? // 错误处理与转换
        .psk(3, &psk) // 调用方法 psk
        .map_err(|err| ProtoError::Crypto(err.to_string()))? // 错误处理与转换
        .build_responder() // 调用方法 build_responder
        .map_err(|err| ProtoError::Crypto(err.to_string()))?; // 错误处理与转换

    let mut buf = vec![0_u8; 4096]; // 声明可变变量 buf
    let first = wire.recv().await?; // 绑定变量 first
    noise // 执行语句
        .read_message(&first, &mut buf) // 调用方法 read_message
        .map_err(|err| ProtoError::Crypto(err.to_string()))?; // 错误处理与转换
    let len = noise // 绑定变量 len
        .write_message(&[], &mut buf) // 调用方法 write_message
        .map_err(|err| ProtoError::Crypto(err.to_string()))?; // 错误处理与转换
    wire.send(buf[..len].to_vec()).await?; // 错误向上传播
    let third = wire.recv().await?; // 绑定变量 third
    // 第三条消息的载荷使用基于 PSK 派生的密钥进行认证，因此此处的解密失败
    // 意味着对端使用了错误密码（或刻意篡改了握手记录）。将其单独报告为
    // AuthFailed，以便被控端执行按房间维度的锁定策略。
    noise // 执行语句
        .read_message(&third, &mut buf) // 调用方法 read_message
        .map_err(|err| match err { // 错误处理与转换
            snow::Error::Decrypt => ProtoError::AuthFailed, // 匹配分支处理
            other => ProtoError::Crypto(other.to_string()), // 匹配分支处理
        })?; // 错误向上传播
    let transport = noise // 绑定变量 transport
        .into_transport_mode() // 调用方法 into_transport_mode
        .map_err(|err| ProtoError::Crypto(err.to_string()))?; // 错误处理与转换
    Ok(SecureSession::new(transport)) // 返回成功结果
} // 结束代码块


#[cfg(test)] // 仅测试环境编译
mod tests { // 声明子模块 tests
    use super::*; // 引入模块 super::*
    use async_trait::async_trait; // 引入模块 async_trait::async_trait
    use crate::config::protocol_config::*; // 引入模块 crate::config::protocol_config::*
    use crate::model::error::ProtoError; // 引入模块 crate::model::error::ProtoError
    use crate::model::protocol_dto::*; // 引入模块 crate::model::protocol_dto::*
    use crate::protocol::codec::*; // 引入模块 crate::protocol::codec::*
        use std::time::Duration; // 引入模块 std::time::Duration
    use tokio::sync::mpsc; // 引入模块 tokio::sync::mpsc

    struct MemoryWire { // 定义结构体 MemoryWire
        tx: mpsc::UnboundedSender<Vec<u8>>, // 字段/参数 tx
        rx: mpsc::UnboundedReceiver<Vec<u8>>, // 字段/参数 rx
    } // 结束代码块

    #[async_trait] // 启用异步特征支持
    impl MessageWire for MemoryWire { // 实现方法或特征
        async fn send(&mut self, data: Vec<u8>) -> Result<(), ProtoError> { // 定义异步函数 send
            self.tx.send(data).map_err(|_| { // 执行语句
                ProtoError::Io(std::io::Error::new( // 执行语句
                    std::io::ErrorKind::BrokenPipe, // 字段/参数 std
                    "peer gone", // 执行语句
                )) // 执行语句
            }) // 结束代码块
        } // 结束代码块

        async fn recv(&mut self) -> Result<Vec<u8>, ProtoError> { // 定义异步函数 recv
            self.rx.recv().await.ok_or_else(|| { // 执行语句
                ProtoError::Io(std::io::Error::new( // 执行语句
                    std::io::ErrorKind::UnexpectedEof, // 字段/参数 std
                    "peer gone", // 执行语句
                )) // 执行语句
            }) // 结束代码块
        } // 结束代码块
    } // 结束代码块

    #[test] // 单元测试用例标记
    fn session_codes_are_normalized_and_validated() { // 定义函数 session_codes_are_normalized_and_validated
        let code = generate_session_code(); // 绑定变量 code
        assert_eq!(code.len(), 9); // 断言校验结果
        let normalized = normalize_code(&code.to_lowercase()).unwrap(); // 绑定变量 normalized
        assert_eq!(normalized, code); // 断言校验结果
        assert_eq!(normalize_code(&code).unwrap(), code); // 断言校验结果
        assert!(normalize_code("ABC").is_err()); // 断言校验结果
        assert!(normalize_code("00-000-000").is_err()); // 断言校验结果
        assert!(normalize_code("ABC-DEF-GHI").is_err()); // 断言校验结果
    } // 结束代码块

    #[test] // 单元测试用例标记
    fn generated_passwords_have_expected_entropy_shape() { // 定义函数 generated_passwords_have_expected_entropy_shape
        let password = generate_password(); // 绑定变量 password
        assert_eq!(password.len(), PASSWORD_LEN); // 断言校验结果
        assert!(password.chars().any(|c| c.is_ascii_lowercase())); // 断言校验结果
        assert!(password.chars().any(|c| c.is_ascii_uppercase())); // 断言校验结果
        assert!(password.chars().any(|c| c.is_ascii_digit())); // 断言校验结果
        assert!(validate_password(&password).is_ok()); // 断言校验结果
        assert!(validate_password("").is_ok()); // 断言校验结果
        assert!(validate_password("short").is_ok()); // 断言校验结果
        assert!(validate_password("123456789012").is_ok()); // 断言校验结果
        assert!(validate_password("aaaaaaaaaaaa").is_ok()); // 断言校验结果
        assert!(validate_password("correct horse battery").is_ok()); // 断言校验结果
        assert_ne!(generate_password(), generate_password()); // 断言校验结果
    } // 结束代码块

    #[test] // 单元测试用例标记
    fn password_derivation_is_stable_and_salt_bound() { // 定义函数 password_derivation_is_stable_and_salt_bound
        let first = derive_psk("correct horse battery", "123456789").unwrap(); // 绑定变量 first
        let second = derive_psk("correct horse battery", "123456789").unwrap(); // 绑定变量 second
        let other = derive_psk("correct horse battery!", "123456789").unwrap(); // 绑定变量 other
        let other_room = derive_psk("correct horse battery", "123456780").unwrap(); // 绑定变量 other_room
        let empty = derive_psk("", "123456789").unwrap(); // 绑定变量 empty
        assert_eq!(first.as_ref(), second.as_ref()); // 断言校验结果
        assert_ne!(first.as_ref(), other.as_ref()); // 断言校验结果
        assert_ne!(first.as_ref(), other_room.as_ref()); // 断言校验结果
        assert_ne!(empty.as_ref(), first.as_ref()); // 断言校验结果
    } // 结束代码块

    #[test] // 单元测试用例标记
    fn safe_file_names_reject_traversal_and_reserved_names() { // 定义函数 safe_file_names_reject_traversal_and_reserved_names
        assert_eq!(safe_file_name("report.pdf").unwrap(), "report.pdf"); // 断言校验结果
        assert!(safe_file_name("../escape.txt").is_err()); // 断言校验结果
        assert!(safe_file_name("..\\escape.txt").is_err()); // 断言校验结果
        assert!(safe_file_name("/etc/passwd").is_err()); // 断言校验结果
        assert!(safe_file_name("CON.txt").is_err()); // 断言校验结果
        assert!(safe_file_name("bad\0name").is_err()); // 断言校验结果
        assert_eq!(safe_file_name("a:b?.txt").unwrap(), "a_b_.txt"); // 断言校验结果
        assert_eq!(safe_file_name("trailing. ").unwrap(), "trailing"); // 断言校验结果
        assert!(safe_file_name("..").is_err()); // 断言校验结果
        assert!(safe_file_name("...").is_err()); // 断言校验结果
        assert_eq!(safe_file_name("foo.").unwrap(), "foo"); // 断言校验结果
        assert_eq!(safe_file_name("foo ").unwrap(), "foo"); // 断言校验结果
        assert!(safe_file_name("con.txt").is_err()); // 断言校验结果
        assert!(safe_file_name("CON").is_err()); // 断言校验结果
    } // 结束代码块

    #[test] // 单元测试用例标记
    fn destination_never_escapes_directory() { // 定义函数 destination_never_escapes_directory
        let dir = tempfile::tempdir().unwrap(); // 绑定变量 dir
        let existing = dir.path().join("photo.png"); // 绑定变量 existing
        std::fs::write(&existing, b"x").unwrap(); // 字段/参数 std
        let next = safe_destination(dir.path(), "photo.png").unwrap(); // 绑定变量 next
        assert_eq!(next, dir.path().join("photo (1).png")); // 断言校验结果
        assert!(next.starts_with(dir.path())); // 断言校验结果
        assert!(safe_destination(dir.path(), "../oops").is_err()); // 断言校验结果
    } // 结束代码块

    #[test] // 单元测试用例标记
    fn relay_payloads_are_explicitly_opaque() { // 定义函数 relay_payloads_are_explicitly_opaque
        let msg = RelayClientMessage::Payload { // 绑定变量 msg
            data: vec![1, 2, 3], // 字段/参数 data
        }; // 结束代码块
        let text = serde_json::to_string(&msg).unwrap(); // 绑定变量 text
        assert!(text.contains("\"type\":\"payload\"")); // 断言校验结果
        assert!(!text.contains("password")); // 断言校验结果
        assert!(text.contains("\"data\":\"AQID\"")); // 断言校验结果
    } // 结束代码块

    #[test] // 单元测试用例标记
    fn relay_error_frames_are_valid_json_without_duplicate_keys() { // 定义函数 relay_error_frames_are_valid_json_without_duplicate_keys
        let frames = [ // 绑定变量 frames
            RelayServerMessage::Error { // 执行语句
                error: RelayError::RoomFull, // 字段/参数 error
            }, // 结束代码块
            RelayServerMessage::Error { // 执行语句
                error: RelayError::Protocol("bad frame".into()), // 字段/参数 error
            }, // 结束代码块
            RelayServerMessage::Created { // 执行语句
                code: "ABC-DEF-GHJ".into(), // 字段/参数 code
                expires_in_secs: 60, // 字段/参数 expires_in_secs
            }, // 结束代码块
            RelayServerMessage::Pong, // 执行语句
        ]; // 执行语句
        for frame in frames { // 遍历循环
            let text = serde_json::to_string(&frame).unwrap(); // 绑定变量 text
            assert_eq!(text.matches("\"type\"").count(), 1, "{text}"); // 断言校验结果
            let decoded: RelayServerMessage = serde_json::from_str(&text).unwrap(); // 绑定变量 decoded
            assert_eq!(decoded, frame); // 断言校验结果
        } // 结束代码块
        assert_eq!( // 断言校验结果
            serde_json::to_value(RelayServerMessage::Error { // 字段/参数 serde_json
                error: RelayError::RoomFull // 字段/参数 error
            }) // 结束代码块
            .unwrap(), // 提取结果值
            serde_json::json!({"type": "error", "error": "room_full"}) // 字段/参数 serde_json
        ); // 执行语句
        assert_eq!( // 断言校验结果
            serde_json::to_value(RelayServerMessage::Error { // 字段/参数 serde_json
                error: RelayError::Protocol("bad frame".into()) // 字段/参数 error
            }) // 结束代码块
            .unwrap(), // 提取结果值
            serde_json::json!({"type": "error", "error": {"protocol": "bad frame"}}) // 字段/参数 serde_json
        ); // 执行语句
    } // 结束代码块

    #[test] // 单元测试用例标记
    fn code_room_ids_are_stable_and_distinct() { // 定义函数 code_room_ids_are_stable_and_distinct
        let a = room_id_for_code("123456789").unwrap(); // 绑定变量 a
        let b = room_id_for_code("123 456 789").unwrap(); // 绑定变量 b
        let c = room_id_for_code("123456780").unwrap(); // 绑定变量 c
        assert_eq!(a, b); // 断言校验结果
        assert_ne!(a, c); // 断言校验结果
    } // 结束代码块

    #[test] // 单元测试用例标记
    fn control_messages_round_trip() { // 定义函数 control_messages_round_trip
        let original = ControlMessage::PointerMove { // 绑定变量 original
            monitor_id: 2, // 字段/参数 monitor_id
            x: 0.25, // 字段/参数 x
            y: 0.75, // 字段/参数 y
        }; // 结束代码块
        let bytes = encode_control(&original).unwrap(); // 绑定变量 bytes
        assert_eq!(decode_control(&bytes).unwrap(), original); // 断言校验结果
    } // 结束代码块

    #[test] // 单元测试用例标记
    fn file_digest_messages_round_trip() { // 定义函数 file_digest_messages_round_trip
        let control = ControlMessage::FileDigest { // 绑定变量 control
            transfer_id: 7, // 字段/参数 transfer_id
            sha256: [0x42; 32], // 字段/参数 sha256
        }; // 结束代码块
        let bytes = encode_control(&control).unwrap(); // 绑定变量 bytes
        assert_eq!(decode_control(&bytes).unwrap(), control); // 断言校验结果

        let host = HostMessage::FileDigest { // 绑定变量 host
            transfer_id: 8, // 字段/参数 transfer_id
            sha256: [0x24; 32], // 字段/参数 sha256
        }; // 结束代码块
        let bytes = encode_host(&host).unwrap(); // 绑定变量 bytes
        assert_eq!(decode_host(&bytes).unwrap(), host); // 断言校验结果
    } // 结束代码块

    #[test] // 单元测试用例标记
    fn secure_desktop_round_trips_interactive_flag() { // 定义函数 secure_desktop_round_trips_interactive_flag
        let host = HostMessage::SecureDesktop { // 绑定变量 host
            active: true, // 字段/参数 active
            interactive: true, // 字段/参数 interactive
            reason: "lock screen helper ready".into(), // 字段/参数 reason
        }; // 结束代码块
        let bytes = encode_host(&host).unwrap(); // 绑定变量 bytes
        assert_eq!(decode_host(&bytes).unwrap(), host); // 断言校验结果
    } // 结束代码块

    #[test] // 单元测试用例标记
    fn oversized_control_message_is_rejected() { // 定义函数 oversized_control_message_is_rejected
        let message = ControlMessage::ClipboardText { // 绑定变量 message
            text: "x".repeat(MAX_CONTROL_MESSAGE + 32), // 字段/参数 text
        }; // 结束代码块
        assert!(matches!( // 断言校验结果
            encode_control(&message), // 调用 encode_control
            Err(ProtoError::TooLarge) // 返回错误结果
        )); // 执行语句
    } // 结束代码块

    #[test] // 单元测试用例标记
    fn maximum_file_chunk_fits_control_and_wire_limits() { // 定义函数 maximum_file_chunk_fits_control_and_wire_limits
        let message = ControlMessage::FileChunk { // 绑定变量 message
            transfer_id: 1, // 字段/参数 transfer_id
            offset: 0, // 字段/参数 offset
            data: vec![0x5A; MAX_FILE_CHUNK], // 字段/参数 data
        }; // 结束代码块
        let encoded = encode_control(&message).unwrap(); // 绑定变量 encoded
        assert!(encoded.len() <= MAX_CONTROL_MESSAGE); // 断言校验结果
        assert!(encoded.len() + 16 <= MAX_WIRE_PAYLOAD); // 断言校验结果
        assert_eq!(decode_control(&encoded).unwrap(), message); // 断言校验结果
    } // 结束代码块

    #[tokio::test] // 异步单元测试标记
    async fn matching_passwords_complete_a_handshake() { // 定义异步函数 matching_passwords_complete_a_handshake
        let (a_tx, a_rx) = mpsc::unbounded_channel(); // 解构绑定变量
        let (b_tx, b_rx) = mpsc::unbounded_channel(); // 解构绑定变量
        let mut controller = MemoryWire { tx: a_tx, rx: b_rx }; // 声明可变变量 controller
        let mut host = MemoryWire { tx: b_tx, rx: a_rx }; // 声明可变变量 host
        let (controller_session, host_session) = tokio::join!( // 解构绑定变量
            handshake_initiator("correct horse battery", "123456789", &mut controller), // 调用 handshake_initiator
            handshake_responder("correct horse battery", "123456789", &mut host) // 调用 handshake_responder
        ); // 执行语句
        let mut controller_session = controller_session.unwrap(); // 声明可变变量 controller_session
        let mut host_session = host_session.unwrap(); // 声明可变变量 host_session
        let sealed = controller_session.seal(b"hello aurora").unwrap(); // 绑定变量 sealed
        assert_ne!(&sealed, b"hello aurora"); // 断言校验结果
        assert_eq!(host_session.open(&sealed).unwrap(), b"hello aurora"); // 断言校验结果
    } // 结束代码块

    #[tokio::test] // 异步单元测试标记
    async fn empty_passwords_complete_a_handshake() { // 定义异步函数 empty_passwords_complete_a_handshake
        let (a_tx, a_rx) = mpsc::unbounded_channel(); // 解构绑定变量
        let (b_tx, b_rx) = mpsc::unbounded_channel(); // 解构绑定变量
        let mut controller = MemoryWire { tx: a_tx, rx: b_rx }; // 声明可变变量 controller
        let mut host = MemoryWire { tx: b_tx, rx: a_rx }; // 声明可变变量 host
        let (controller_session, host_session) = tokio::join!( // 解构绑定变量
            handshake_initiator("", "123456789", &mut controller), // 调用 handshake_initiator
            handshake_responder("", "123456789", &mut host) // 调用 handshake_responder
        ); // 执行语句
        let mut controller_session = controller_session.unwrap(); // 声明可变变量 controller_session
        let mut host_session = host_session.unwrap(); // 声明可变变量 host_session
        let sealed = controller_session.seal(b"hello empty").unwrap(); // 绑定变量 sealed
        assert_eq!(host_session.open(&sealed).unwrap(), b"hello empty"); // 断言校验结果
    } // 结束代码块

    #[tokio::test] // 异步单元测试标记
    async fn wrong_password_fails_the_handshake() { // 定义异步函数 wrong_password_fails_the_handshake
        let (a_tx, a_rx) = mpsc::unbounded_channel(); // 解构绑定变量
        let (b_tx, b_rx) = mpsc::unbounded_channel(); // 解构绑定变量
        let mut controller = MemoryWire { tx: a_tx, rx: b_rx }; // 声明可变变量 controller
        let mut host = MemoryWire { tx: b_tx, rx: a_rx }; // 声明可变变量 host
        let (controller_result, host_result) = tokio::join!( // 解构绑定变量
            handshake_initiator("wrong password", "123456789", &mut controller), // 调用 handshake_initiator
            handshake_responder("correct horse battery", "123456789", &mut host) // 调用 handshake_responder
        ); // 执行语句
        assert!(controller_result.is_err() || host_result.is_err()); // 断言校验结果
    } // 结束代码块

    #[tokio::test] // 异步单元测试标记
    async fn wrong_password_is_reported_to_the_host_as_auth_failed() { // 定义异步函数 wrong_password_is_reported_to_the_host_as_auth_failed
        let (a_tx, a_rx) = mpsc::unbounded_channel(); // 解构绑定变量
        let (b_tx, b_rx) = mpsc::unbounded_channel(); // 解构绑定变量
        let mut controller = MemoryWire { tx: a_tx, rx: b_rx }; // 声明可变变量 controller
        let mut host = MemoryWire { tx: b_tx, rx: a_rx }; // 声明可变变量 host
        // XXpsk3 的发起端半程不包含绑定 PSK 的载荷，
        // 因此密码错误仅在响应端可见。
        let (_, host_result) = tokio::join!( // 解构绑定变量
            handshake_initiator("wrong password", "123456789", &mut controller), // 调用 handshake_initiator
            handshake_responder("correct horse battery", "123456789", &mut host) // 调用 handshake_responder
        ); // 执行语句
        assert!(matches!(host_result, Err(ProtoError::AuthFailed))); // 断言校验结果
    } // 结束代码块

    #[test] // 单元测试用例标记
    fn clipboard_image_chunks_round_trip_through_the_assembler() { // 定义函数 clipboard_image_chunks_round_trip_through_the_assembler
        let mut png = vec![0_u8; 8]; // 声明可变变量 png
        png[..8].copy_from_slice(b"\x89PNG\r\n\x1a\n"); // 执行语句
        png.extend((0..250_000_u32).map(|byte| (byte % 251) as u8)); // 执行语句
        let total_len = png.len() as u32; // 绑定变量 total_len
        let chunks = image_chunks(&png).unwrap(); // 绑定变量 chunks
        assert!(chunks.len() > 1); // 断言校验结果
        assert!(chunks // 断言校验结果
            .iter() // 调用方法 iter
            .all(|(_, chunk)| !chunk.is_empty() && chunk.len() <= CLIPBOARD_IMAGE_CHUNK)); // 调用方法 all

        let chunk_count = chunks.len(); // 绑定变量 chunk_count
        let mut assembler = ClipboardImageAssembler::new(); // 声明可变变量 assembler
        let mut completed = None; // 声明可变变量 completed
        for (index, (offset, chunk)) in chunks.into_iter().enumerate() { // 遍历循环
            let result = assembler.push(640, 480, total_len, offset, chunk, index as u64); // 绑定变量 result
            assert!(result.is_ok()); // 断言校验结果
            if index + 1 < chunk_count { // 条件判断
                assert!(result.unwrap().is_none()); // 断言校验结果
            } else { // 否则分支
                completed = result.unwrap(); // 赋值 completed
            } // 结束代码块
        } // 结束代码块
        let image = completed.expect("final chunk completes the image"); // 绑定变量 image
        assert_eq!(image.width, 640); // 断言校验结果
        assert_eq!(image.height, 480); // 断言校验结果
        assert_eq!(image.png, png); // 断言校验结果
    } // 结束代码块

    #[test] // 单元测试用例标记
    fn clipboard_image_assembler_enforces_bounds_and_order() { // 定义函数 clipboard_image_assembler_enforces_bounds_and_order
        let mut assembler = ClipboardImageAssembler::new(); // 声明可变变量 assembler
        assert!(matches!( // 断言校验结果
            assembler.push(0, 10, 10, 0, vec![1; 10], 0), // 执行语句
            Err(ProtoError::Protocol(_)) // 返回错误结果
        )); // 执行语句
        assert!(matches!( // 断言校验结果
            assembler.push(70000, 70000, 10, 0, vec![1; 10], 0), // 执行语句
            Err(ProtoError::Protocol(_)) // 返回错误结果
        )); // 执行语句
        assert!(matches!( // 断言校验结果
            assembler.push( // 执行语句
                10, // 执行语句
                10, // 执行语句
                (MAX_IMAGE_CLIPBOARD + 1024) as u32, // 执行语句
                0, // 执行语句
                vec![1; 10], // 执行语句
                0 // 执行语句
            ), // 结束代码块
            Err(ProtoError::TooLarge) // 返回错误结果
        )); // 执行语句
        assert!(matches!( // 断言校验结果
            assembler.push(10, 10, 20, 0, vec![1; CLIPBOARD_IMAGE_CHUNK + 1], 0), // 执行语句
            Err(ProtoError::TooLarge) // 返回错误结果
        )); // 执行语句
        assembler.push(10, 10, 30, 0, vec![1; 10], 0).unwrap(); // 执行语句
        assert!(matches!( // 断言校验结果
            assembler.push(10, 10, 30, 10, vec![2; 10], 0), // 执行语句
            Ok(None) // 返回成功结果
        )); // 执行语句
        assert!(matches!( // 断言校验结果
            assembler.push(10, 10, 30, 5, vec![3; 10], 0), // 执行语句
            Err(ProtoError::Protocol(_)) // 返回错误结果
        )); // 执行语句
    } // 结束代码块

    #[test] // 单元测试用例标记
    fn clipboard_image_assembler_completion_requires_a_png_signature() { // 定义函数 clipboard_image_assembler_completion_requires_a_png_signature
        let mut assembler = ClipboardImageAssembler::new(); // 声明可变变量 assembler
        assert!(assembler.push(4, 4, 8, 0, b"notapng!".to_vec(), 0).is_err()); // 断言校验结果
        let mut png = b"\x89PNG\r\n\x1a\nrest".to_vec(); // 声明可变变量 png
        png.resize(8, 0); // 执行语句
        let len = png.len() as u32; // 绑定变量 len
        assert!(assembler.push(4, 4, len, 0, png, 0).unwrap().is_some()); // 断言校验结果
    } // 结束代码块

    #[test] // 单元测试用例标记
    fn clipboard_image_assembler_sweeps_stale_transfers() { // 定义函数 clipboard_image_assembler_sweeps_stale_transfers
        let mut assembler = ClipboardImageAssembler::new(); // 声明可变变量 assembler
        let mut png = b"\x89PNG\r\n\x1a\nabc".to_vec(); // 声明可变变量 png
        png.resize(12, 0); // 执行语句
        assembler // 执行语句
            .push(2, 2, png.len() as u32, 0, png[..6].to_vec(), 5_000) // 追加元素
            .unwrap(); // 提取结果值
        assembler.sweep(5_000 + CLIPBOARD_IMAGE_TIMEOUT_MS + 1); // 执行语句
        assert!(assembler // 断言校验结果
            .push(2, 2, png.len() as u32, 0, png[..4].to_vec(), 20_000) // 追加元素
            .unwrap() // 提取结果值
            .is_none()); // 调用方法 is_none
    } // 结束代码块

    #[test] // 单元测试用例标记
    fn image_chunks_reject_payloads_outside_the_cap() { // 定义函数 image_chunks_reject_payloads_outside_the_cap
        assert!(matches!(image_chunks(&[]), Err(ProtoError::TooLarge))); // 断言校验结果
        assert!(matches!( // 断言校验结果
            image_chunks(&vec![0; MAX_IMAGE_CLIPBOARD + 1]), // 调用 image_chunks
            Err(ProtoError::TooLarge) // 返回错误结果
        )); // 执行语句
    } // 结束代码块

    #[test] // 单元测试用例标记
    fn frame_assembler_reassembles_chunks_and_rejects_bad_offsets() { // 定义函数 frame_assembler_reassembles_chunks_and_rejects_bad_offsets
        let mut assembler = FrameAssembler::new(); // 声明可变变量 assembler
        let chunk = |offset: u32, data: &[u8]| HostMessage::FrameChunk { // 绑定变量 chunk
            seq: 7, // 字段/参数 seq
            generation: 0, // 字段/参数 generation
            monitor_id: 1, // 字段/参数 monitor_id
            codec: Codec::Jpeg, // 字段/参数 codec
            width: 1280, // 字段/参数 width
            height: 720, // 字段/参数 height
            timestamp_ms: 42, // 字段/参数 timestamp_ms
            keyframe: true, // 字段/参数 keyframe
            total_len: 6, // 字段/参数 total_len
            offset, // 传入或列举 offset
            data: data.to_vec(), // 字段/参数 data
        }; // 结束代码块
        assert!(assembler.push(chunk(0, b"abc"), 100).unwrap().is_none()); // 断言校验结果
        assert!(assembler.push(chunk(1, b"def"), 100).is_err()); // 断言校验结果
        let frame = assembler.push(chunk(3, b"def"), 100).unwrap().unwrap(); // 绑定变量 frame
        assert_eq!(frame.data, b"abcdef"); // 断言校验结果
        assert_eq!(frame.width, 1280); // 断言校验结果
        assert!(assembler.push(chunk(0, b"zzzzzzz"), 101).is_err()); // 断言校验结果
    } // 结束代码块

    #[test] // 单元测试用例标记
    fn frame_assembler_accepts_large_single_chunk_plain_frame() { // 定义函数 frame_assembler_accepts_large_single_chunk_plain_frame
        let mut assembler = FrameAssembler::new(); // 声明可变变量 assembler
        let payload = vec![0x5Au8; 200 * 1024]; // 绑定变量 payload
        let message = HostMessage::FrameChunk { // 绑定变量 message
            seq: 1, // 字段/参数 seq
            generation: 0, // 字段/参数 generation
            monitor_id: 1, // 字段/参数 monitor_id
            codec: Codec::H264, // 字段/参数 codec
            width: 3840, // 字段/参数 width
            height: 2160, // 字段/参数 height
            timestamp_ms: 42, // 字段/参数 timestamp_ms
            keyframe: true, // 字段/参数 keyframe
            total_len: payload.len() as u32, // 字段/参数 total_len
            offset: 0, // 字段/参数 offset
            data: payload.clone(), // 字段/参数 data
        }; // 结束代码块
        let frame = assembler.push(message, 100).unwrap().unwrap(); // 绑定变量 frame
        assert_eq!(frame.data, payload); // 断言校验结果
        assert!(frame.is_full_frame()); // 断言校验结果
    } // 结束代码块

    #[test] // 单元测试用例标记
    fn frame_assembler_reassembles_partial_rect_updates() { // 定义函数 frame_assembler_reassembles_partial_rect_updates
        let mut assembler = FrameAssembler::new(); // 声明可变变量 assembler
        let rect = |offset: u32, data: &[u8]| HostMessage::FrameRect { // 绑定变量 rect
            seq: 11, // 字段/参数 seq
            generation: 0, // 字段/参数 generation
            monitor_id: 1, // 字段/参数 monitor_id
            codec: Codec::Jpeg, // 字段/参数 codec
            frame_width: 1280, // 字段/参数 frame_width
            frame_height: 720, // 字段/参数 frame_height
            x: 320, // 字段/参数 x
            y: 240, // 字段/参数 y
            width: 128, // 字段/参数 width
            height: 128, // 字段/参数 height
            timestamp_ms: 43, // 字段/参数 timestamp_ms
            keyframe: false, // 字段/参数 keyframe
            total_len: 6, // 字段/参数 total_len
            offset, // 传入或列举 offset
            data: data.to_vec(), // 字段/参数 data
        }; // 结束代码块
        assert!(assembler.push(rect(0, b"abc"), 100).unwrap().is_none()); // 断言校验结果
        let frame = assembler.push(rect(3, b"def"), 100).unwrap().unwrap(); // 绑定变量 frame
        assert_eq!(frame.data, b"abcdef"); // 断言校验结果
        assert_eq!(frame.width, 128); // 断言校验结果
        assert_eq!(frame.height, 128); // 断言校验结果
        let info = frame.rect.expect("partial update carries rect info"); // 绑定变量 info
        assert_eq!(info.frame_width, 1280); // 断言校验结果
        assert_eq!(info.frame_height, 720); // 断言校验结果
        assert_eq!( // 断言校验结果
            (info.x, info.y, info.width, info.height), // 执行语句
            (320, 240, 128, 128) // 执行语句
        ); // 执行语句
        assert!(!frame.is_full_frame()); // 断言校验结果
    } // 结束代码块

    #[test] // 单元测试用例标记
    fn frame_assembler_rejects_rect_payloads_outside_the_canvas() { // 定义函数 frame_assembler_rejects_rect_payloads_outside_the_canvas
        let mut assembler = FrameAssembler::new(); // 声明可变变量 assembler
        for (x, y, width, height) in [ // 遍历循环
            (1280, 0, 64, 64), // 执行语句
            (0, 720, 64, 64), // 执行语句
            (1260, 660, 64, 64), // 执行语句
            (0, 0, 0, 64), // 执行语句
            (0, 0, 64, 0), // 执行语句
        ] { // 执行语句
            let message = HostMessage::FrameRect { // 绑定变量 message
                seq: 5, // 字段/参数 seq
                generation: 0, // 字段/参数 generation
                monitor_id: 0, // 字段/参数 monitor_id
                codec: Codec::Jpeg, // 字段/参数 codec
                frame_width: 1280, // 字段/参数 frame_width
                frame_height: 720, // 字段/参数 frame_height
                x, // 传入或列举 x
                y, // 传入或列举 y
                width, // 传入或列举 width
                height, // 传入或列举 height
                timestamp_ms: 0, // 字段/参数 timestamp_ms
                keyframe: false, // 字段/参数 keyframe
                total_len: 2, // 字段/参数 total_len
                offset: 0, // 字段/参数 offset
                data: vec![0], // 字段/参数 data
            }; // 结束代码块
            assert!( // 断言校验结果
                assembler.push(message, 0).is_err(), // 执行语句
                "rect {x},{y} {width}x{height}" // 执行语句
            ); // 执行语句
        } // 结束代码块
    } // 结束代码块

    #[test] // 单元测试用例标记
    fn frame_assembler_treats_full_canvas_rect_as_full_frame() { // 定义函数 frame_assembler_treats_full_canvas_rect_as_full_frame
        let mut assembler = FrameAssembler::new(); // 声明可变变量 assembler
        let message = HostMessage::FrameRect { // 绑定变量 message
            seq: 5, // 字段/参数 seq
            generation: 0, // 字段/参数 generation
            monitor_id: 0, // 字段/参数 monitor_id
            codec: Codec::Jpeg, // 字段/参数 codec
            frame_width: 1280, // 字段/参数 frame_width
            frame_height: 720, // 字段/参数 frame_height
            x: 0, // 字段/参数 x
            y: 0, // 字段/参数 y
            width: 1280, // 字段/参数 width
            height: 720, // 字段/参数 height
            timestamp_ms: 0, // 字段/参数 timestamp_ms
            keyframe: false, // 字段/参数 keyframe
            total_len: 1, // 字段/参数 total_len
            offset: 0, // 字段/参数 offset
            data: vec![0x7E], // 字段/参数 data
        }; // 结束代码块
        let frame = assembler.push(message, 0).unwrap().unwrap(); // 绑定变量 frame
        assert!(frame.is_full_frame()); // 断言校验结果
    } // 结束代码块

    #[test] // 单元测试用例标记
    fn frame_assembler_rejects_inconsistent_chunk_metadata() { // 定义函数 frame_assembler_rejects_inconsistent_chunk_metadata
        let mut assembler = FrameAssembler::new(); // 声明可变变量 assembler
        let first = HostMessage::FrameChunk { // 绑定变量 first
            seq: 9, // 字段/参数 seq
            generation: 0, // 字段/参数 generation
            monitor_id: 1, // 字段/参数 monitor_id
            codec: Codec::Jpeg, // 字段/参数 codec
            width: 1280, // 字段/参数 width
            height: 720, // 字段/参数 height
            timestamp_ms: 42, // 字段/参数 timestamp_ms
            keyframe: true, // 字段/参数 keyframe
            total_len: 8, // 字段/参数 total_len
            offset: 0, // 字段/参数 offset
            data: b"aaaa".to_vec(), // 字段/参数 data
        }; // 结束代码块
        assert!(assembler.push(first, 100).unwrap().is_none()); // 断言校验结果

        for mismatch in [ // 遍历循环
            HostMessage::FrameChunk { // 执行语句
                seq: 9, // 字段/参数 seq
                generation: 0, // 字段/参数 generation
                monitor_id: 2, // 字段/参数 monitor_id
                codec: Codec::Jpeg, // 字段/参数 codec
                width: 1280, // 字段/参数 width
                height: 720, // 字段/参数 height
                timestamp_ms: 42, // 字段/参数 timestamp_ms
                keyframe: true, // 字段/参数 keyframe
                total_len: 8, // 字段/参数 total_len
                offset: 4, // 字段/参数 offset
                data: b"bbbb".to_vec(), // 字段/参数 data
            }, // 结束代码块
            HostMessage::FrameChunk { // 执行语句
                seq: 9, // 字段/参数 seq
                generation: 0, // 字段/参数 generation
                monitor_id: 1, // 字段/参数 monitor_id
                codec: Codec::Jpeg, // 字段/参数 codec
                width: 640, // 字段/参数 width
                height: 720, // 字段/参数 height
                timestamp_ms: 42, // 字段/参数 timestamp_ms
                keyframe: true, // 字段/参数 keyframe
                total_len: 8, // 字段/参数 total_len
                offset: 4, // 字段/参数 offset
                data: b"bbbb".to_vec(), // 字段/参数 data
            }, // 结束代码块
            HostMessage::FrameChunk { // 执行语句
                seq: 9, // 字段/参数 seq
                generation: 0, // 字段/参数 generation
                monitor_id: 1, // 字段/参数 monitor_id
                codec: Codec::Jpeg, // 字段/参数 codec
                width: 1280, // 字段/参数 width
                height: 720, // 字段/参数 height
                timestamp_ms: 43, // 字段/参数 timestamp_ms
                keyframe: true, // 字段/参数 keyframe
                total_len: 8, // 字段/参数 total_len
                offset: 4, // 字段/参数 offset
                data: b"bbbb".to_vec(), // 字段/参数 data
            }, // 结束代码块
        ] { // 执行语句
            assert!(matches!( // 断言校验结果
                assembler.push(mismatch, 101), // 执行语句
                Err(ProtoError::Protocol(_)) // 返回错误结果
            )); // 执行语句
        } // 结束代码块
    } // 结束代码块

    #[test] // 单元测试用例标记
    fn frame_assembler_rejects_empty_and_zero_total_chunks() { // 定义函数 frame_assembler_rejects_empty_and_zero_total_chunks
        let mut assembler = FrameAssembler::new(); // 声明可变变量 assembler
        let chunk = |total_len: u32, data: &[u8]| HostMessage::FrameChunk { // 绑定变量 chunk
            seq: 3, // 字段/参数 seq
            generation: 0, // 字段/参数 generation
            monitor_id: 0, // 字段/参数 monitor_id
            codec: Codec::Jpeg, // 字段/参数 codec
            width: 1, // 字段/参数 width
            height: 1, // 字段/参数 height
            timestamp_ms: 0, // 字段/参数 timestamp_ms
            keyframe: false, // 字段/参数 keyframe
            total_len, // 传入或列举 total_len
            offset: 0, // 字段/参数 offset
            data: data.to_vec(), // 字段/参数 data
        }; // 结束代码块
        assert!(assembler.push(chunk(0, b""), 0).is_err()); // 断言校验结果
        assert!(assembler.push(chunk(4, b""), 0).is_err()); // 断言校验结果
    } // 结束代码块

    #[test] // 单元测试用例标记
    fn frame_assembler_bound_is_enforced() { // 定义函数 frame_assembler_bound_is_enforced
        let mut assembler = FrameAssembler::new(); // 声明可变变量 assembler
        for seq in 0..(MAX_INFLIGHT_FRAMES as u64 + 2) { // 遍历循环
            let message = HostMessage::FrameChunk { // 绑定变量 message
                seq, // 传入或列举 seq
                generation: 0, // 字段/参数 generation
                monitor_id: 0, // 字段/参数 monitor_id
                codec: Codec::Jpeg, // 字段/参数 codec
                width: 1, // 字段/参数 width
                height: 1, // 字段/参数 height
                timestamp_ms: seq, // 字段/参数 timestamp_ms
                keyframe: false, // 字段/参数 keyframe
                total_len: 2, // 字段/参数 total_len
                offset: 0, // 字段/参数 offset
                data: vec![0], // 字段/参数 data
            }; // 结束代码块
            assembler.push(message, seq).unwrap(); // 执行语句
        } // 结束代码块
        assert!(assembler.frames.len() <= MAX_INFLIGHT_FRAMES); // 断言校验结果
        assembler.sweep(10_000, 1_000); // 执行语句
        assert!(assembler.frames.is_empty()); // 断言校验结果
    } // 结束代码块

    #[test] // 单元测试用例标记
    fn p2p_session_id_binds_both_tokens_and_code() { // 定义函数 p2p_session_id_binds_both_tokens_and_code
        let client = [0x11_u8; 32]; // 绑定变量 client
        let host = [0x22_u8; 32]; // 绑定变量 host
        let first = derive_p2p_session_id("123456789", &client, &host).unwrap(); // 绑定变量 first
        let second = derive_p2p_session_id("123 456 789", &client, &host).unwrap(); // 绑定变量 second
        assert_eq!(first, second); // 断言校验结果
        assert_ne!( // 断言校验结果
            first, // 传入或列举 first
            derive_p2p_session_id("123456780", &client, &host).unwrap() // 调用 derive_p2p_session_id
        ); // 执行语句
        let mut other_client = client; // 声明可变变量 other_client
        other_client[0] ^= 1; // 执行语句
        assert_ne!( // 断言校验结果
            first, // 传入或列举 first
            derive_p2p_session_id("123456789", &other_client, &host).unwrap() // 调用 derive_p2p_session_id
        ); // 执行语句
        let mut other_host = host; // 声明可变变量 other_host
        other_host[0] ^= 1; // 执行语句
        assert_ne!( // 断言校验结果
            first, // 传入或列举 first
            derive_p2p_session_id("123456789", &client, &other_host).unwrap() // 调用 derive_p2p_session_id
        ); // 执行语句
    } // 结束代码块

    #[test] // 单元测试用例标记
    fn frame_gate_drops_duplicates_and_stale_generations() { // 定义函数 frame_gate_drops_duplicates_and_stale_generations
        let mut gate = FrameGate::new(); // 声明可变变量 gate
        assert!(gate.accepts(1, 5, 0, 4, 4)); // 断言校验结果
        assert!(!gate.accepts(1, 5, 4, 8, 4), "duplicate completed frame"); // 断言校验结果
        assert!(gate.accepts(1, 6, 0, 8, 4)); // 断言校验结果
        assert!(gate.accepts(1, 6, 4, 8, 4)); // 断言校验结果
        assert!(gate.accepts(2, 7, 0, 4, 4)); // 断言校验结果
        assert!( // 断言校验结果
            !gate.accepts(1, 8, 0, 4, 4), // 执行语句
            "older generation must not appear after fallback" // 执行语句
        ); // 执行语句
        assert!(gate.accepts(2, 8, 0, 4, 4)); // 断言校验结果
    } // 结束代码块

    #[test] // 单元测试用例标记
    fn frame_gate_rejects_out_of_order_and_empty_chunks() { // 定义函数 frame_gate_rejects_out_of_order_and_empty_chunks
        let mut gate = FrameGate::new(); // 声明可变变量 gate
        assert!(gate.accepts(0, 4, 0, 8, 4)); // 断言校验结果
        assert!(!gate.accepts(0, 3, 0, 4, 4), "older in-flight frame"); // 断言校验结果
        assert!(gate.accepts(0, 5, 0, 8, 4), "newer frame supersedes"); // 断言校验结果
        assert!(!gate.accepts(0, 4, 4, 8, 4), "abandoned frame chunk"); // 断言校验结果
        assert!(!gate.accepts(0, 6, 0, 0, 0)); // 断言校验结果
    } // 结束代码块

    #[test] // 单元测试用例标记
    fn frame_gate_reports_lost_chunks_as_missed() { // 定义函数 frame_gate_reports_lost_chunks_as_missed
        let mut gate = FrameGate::new(); // 声明可变变量 gate
        assert!(!gate.take_missed()); // 断言校验结果
        // 在半接收帧之上开始的新帧意味着中间分片已丢失。
        assert!(gate.accepts(0, 10, 0, 100, 50)); // 断言校验结果
        assert!(gate.accepts(0, 11, 0, 4, 4)); // 断言校验结果
        assert!(gate.take_missed()); // 断言校验结果
        assert!(!gate.take_missed(), "flag clears after being taken"); // 断言校验结果
        // 代次递增同样是潜在的丢包点。
        assert!(gate.accepts(3, 12, 0, 4, 4)); // 断言校验结果
        assert!(gate.take_missed()); // 断言校验结果
    } // 结束代码块

    #[test] // 单元测试用例标记
    fn cursor_messages_round_trip_and_classify_as_video() { // 定义函数 cursor_messages_round_trip_and_classify_as_video
        let shape = HostMessage::CursorShape { // 绑定变量 shape
            hash: 0x1234, // 字段/参数 hash
            width: 32, // 字段/参数 width
            height: 32, // 字段/参数 height
            hotspot_x: 3, // 字段/参数 hotspot_x
            hotspot_y: 5, // 字段/参数 hotspot_y
            png: vec![1, 2, 3], // 字段/参数 png
        }; // 结束代码块
        let shape_again = decode_host(&encode_host(&shape).unwrap()).unwrap(); // 绑定变量 shape_again
        assert_eq!(shape, shape_again); // 断言校验结果
        assert!( // 断言校验结果
            !shape.is_video(), // 执行语句
            "cursor glyph travels on the control path" // 执行语句
        ); // 执行语句
        let pos = HostMessage::CursorPos { // 绑定变量 pos
            monitor_id: 7, // 字段/参数 monitor_id
            x: 320, // 字段/参数 x
            y: 240, // 字段/参数 y
            visible: true, // 字段/参数 visible
            hash: 0x1234, // 字段/参数 hash
        }; // 结束代码块
        let pos_again = decode_host(&encode_host(&pos).unwrap()).unwrap(); // 绑定变量 pos_again
        assert_eq!(pos, pos_again); // 断言校验结果
        assert!(pos.is_video(), "cursor position rides the video channel"); // 断言校验结果
        let marker = HostMessage::PlainVideoEnabled; // 绑定变量 marker
        assert_eq!(decode_host(&encode_host(&marker).unwrap()).unwrap(), marker); // 断言校验结果
        assert!(!marker.is_video()); // 断言校验结果
    } // 结束代码块

    #[tokio::test] // 异步单元测试标记
    async fn mismatched_p2p_prologue_fails_handshake() { // 定义异步函数 mismatched_p2p_prologue_fails_handshake
        let (a_tx, a_rx) = mpsc::unbounded_channel(); // 解构绑定变量
        let (b_tx, b_rx) = mpsc::unbounded_channel(); // 解构绑定变量
        let mut controller = MemoryWire { tx: a_tx, rx: b_rx }; // 声明可变变量 controller
        let mut host = MemoryWire { tx: b_tx, rx: a_rx }; // 声明可变变量 host
        let result = tokio::time::timeout(Duration::from_secs(2), async { // 绑定变量 result
            tokio::join!( // 字段/参数 tokio
                handshake_initiator_with_prologue( // 调用 handshake_initiator_with_prologue
                    "correct horse battery", // 执行语句
                    "ABC-DEF-GHJ", // 执行语句
                    b"session-a", // 执行语句
                    &mut controller, // 执行语句
                ), // 结束代码块
                handshake_responder_with_prologue( // 调用 handshake_responder_with_prologue
                    "correct horse battery", // 执行语句
                    "ABC-DEF-GHJ", // 执行语句
                    b"session-b", // 执行语句
                    &mut host, // 执行语句
                ) // 结束代码块
            ) // 结束代码块
        }) // 结束代码块
        .await; // 等待异步操作完成
        match result { // 模式匹配分支
            Ok((controller_result, host_result)) => { // 返回成功结果
                assert!(controller_result.is_err() || host_result.is_err()); // 断言校验结果
            } // 结束代码块
            Err(_) => { // 返回错误结果
                // 发起端会拒绝响应端的第二条握手消息且不会发送第三条消息。
                // 即使响应端仍阻塞等待第三条消息，这同样属于握手失败。
            } // 结束代码块
        } // 结束代码块
    } // 结束代码块
} // 结束代码块
