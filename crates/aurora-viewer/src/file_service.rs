//! 文件分片传输、SHA-256 校验与磁盘配额业务服务（对应 Java 工程中的 `com.aurora.client.service` 包）。
//!
//! 为被控端与控制端提供有界、带哈希校验的文件传输辅助逻辑。线路协议定义在
//! `aurora-proto` 中；本模块负责本地文件系统状态机：安全文件名、临时文件、原子重命名
//! 以及 SHA-256 校验。

use std::{ // 引入模块 std::
    fs::{File, OpenOptions}, // 字段/参数 fs
    io::{Read, Write}, // 字段/参数 io
    path::{Path, PathBuf}, // 字段/参数 path
    time::Duration, // 字段/参数 time
}; // 结束代码块

use aurora_proto::proto::{ // 引入模块 aurora_proto::proto::
    safe_destination, safe_file_name, ProtoError, FILE_DIGEST_PENDING, MAX_FILE_CHUNK, // 执行语句
    MAX_FILE_SIZE, // 构造或分支 MAX_FILE_SIZE
}; // 结束代码块
use sha2::{Digest, Sha256}; // 引入模块 sha2::
use thiserror::Error; // 引入模块 thiserror::Error

/// 接收文件后在目标分区至少保留的剩余空间，避免合法传输把系统盘写满。
pub const MIN_FREE_SPACE_RESERVE: u64 = 512 * 1024 * 1024; // 定义常量 MIN_FREE_SPACE_RESERVE
/// 文件分片与屏幕帧复用同一个 WebSocket 中继通道。
/// 每 20 ms 发送 2 x 60 KiB（约 6 MiB/s），低于中继单连接 16 MiB/s 的预算，
/// 避免大文件上传触发断开连接。
pub const TRANSFER_TICK_INTERVAL: Duration = Duration::from_millis(20); // 定义常量 TRANSFER_TICK_INTERVAL
pub const TRANSFER_CHUNKS_PER_TICK: usize = 2; // 定义常量 TRANSFER_CHUNKS_PER_TICK

#[derive(Debug, Error)] // 派生常用特征实现
pub enum FileError { // 定义枚举 FileError
    #[error("文件名不安全: {0}")] // 错误提示信息定义
    UnsafeName(String), // 调用 UnsafeName
    #[error("文件超过 4 GiB 上限: {0} 字节")] // 错误提示信息定义
    TooLarge(u64), // 调用 TooLarge
    #[error("分片偏移不连续: 期望 {expected}，实际 {actual}")] // 错误提示信息定义
    BadOffset { expected: u64, actual: u64 }, // 构造或分支 BadOffset
    #[error("分片为空或超过 60 KiB: {0} 字节")] // 错误提示信息定义
    BadChunk(usize), // 调用 BadChunk
    #[error("传输数据超过声明大小")] // 错误提示信息定义
    Overflow, // 构造或分支 Overflow
    #[error("传输未完成: 已接收 {received}/{expected} 字节")] // 错误提示信息定义
    Incomplete { received: u64, expected: u64 }, // 构造或分支 Incomplete
    #[error("SHA-256 校验失败")] // 错误提示信息定义
    HashMismatch, // 构造或分支 HashMismatch
    #[error("文件摘要缺失，接收端拒绝落盘")] // 错误提示信息定义
    MissingDigest, // 构造或分支 MissingDigest
    #[error("接收目录超出配额: 已用 {used}，本次 {requested}，上限 {limit} 字节")] // 错误提示信息定义
    QuotaExceeded { // 构造或分支 QuotaExceeded
        used: u64, // 字段/参数 used
        requested: u64, // 字段/参数 requested
        limit: u64, // 字段/参数 limit
    }, // 结束代码块
    #[error("磁盘剩余空间不足: 剩余 {free}，需要 {required} 字节")] // 错误提示信息定义
    InsufficientSpace { free: u64, required: u64 }, // 构造或分支 InsufficientSpace
    #[error("文件不是普通文件或为符号链接")] // 错误提示信息定义
    NotRegularFile, // 构造或分支 NotRegularFile
    #[error("文件名为空")] // 错误提示信息定义
    MissingName, // 构造或分支 MissingName
    #[error(transparent)] // 错误提示信息定义
    Io(#[from] std::io::Error), // 调用 Io
    #[error(transparent)] // 错误提示信息定义
    Proto(#[from] ProtoError), // 调用 Proto
} // 结束代码块

/// 任一方向 `FileOffer` 消息携带的元数据。
#[derive(Debug, Clone, PartialEq, Eq)] // 派生常用特征实现
pub struct FileOfferInfo { // 定义结构体 FileOfferInfo
    pub transfer_id: u32, // 字段/参数 transfer_id
    pub name: String, // 字段/参数 name
    pub size: u64, // 字段/参数 size
    /// `None` 表示 SHA-256 会在所有分片发送完成后通过 `FileDigest` 消息下发；
    /// 线路上对应的 `FileOffer` 会使用 [`FILE_DIGEST_PENDING`] 作为占位。
    pub sha256: Option<[u8; 32]>, // 字段/参数 sha256
} // 结束代码块

/// 接收端在同意接收文件前应用的本地限制策略。
#[derive(Debug, Clone, Copy)] // 派生常用特征实现
pub struct ReceivePolicy { // 定义结构体 ReceivePolicy
    /// 本次传输后目标目录内允许的常规文件总字节数上限；`None` 表示不限制配额。
    pub max_total_bytes: Option<u64>, // 字段/参数 max_total_bytes
    /// 本次传输后目标磁盘分区必须保留的最小剩余空间。
    pub min_free_bytes: u64, // 字段/参数 min_free_bytes
} // 结束代码块

impl Default for ReceivePolicy { // 实现方法或特征
    fn default() -> Self { // 定义函数 default
        Self { // 构造或分支 Self
            max_total_bytes: None, // 字段/参数 max_total_bytes
            min_free_bytes: MIN_FREE_SPACE_RESERVE, // 字段/参数 min_free_bytes
        } // 结束代码块
    } // 结束代码块
} // 结束代码块

/// 将单个文件接收到指定目录。
///
/// 数据会先写入目标目录下唯一的 `.aurora-part-*` 临时文件。`finish` 会校验声明长度
/// 与 SHA-256，刷盘后原子重命名。未完成传输被 drop 时会自动清理临时文件。
pub struct IncomingTransfer { // 定义结构体 IncomingTransfer
    transfer_id: u32, // 字段/参数 transfer_id
    dir: PathBuf, // 字段/参数 dir
    name: String, // 字段/参数 name
    temp_path: PathBuf, // 字段/参数 temp_path
    file: Option<File>, // 字段/参数 file
    hasher: Sha256, // 字段/参数 hasher
    size: u64, // 字段/参数 size
    received: u64, // 字段/参数 received
    sha256: Option<[u8; 32]>, // 字段/参数 sha256
    finished: bool, // 字段/参数 finished
} // 结束代码块

impl std::fmt::Debug for IncomingTransfer { // 实现方法或特征
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result { // 定义函数 fmt
        f.debug_struct("IncomingTransfer") // 执行语句
            .field("transfer_id", &self.transfer_id) // 调用方法 field
            .field("name", &self.name) // 调用方法 field
            .field("size", &self.size) // 调用方法 field
            .field("received", &self.received) // 调用方法 field
            .field("finished", &self.finished) // 调用方法 field
            .finish() // 调用方法 finish
    } // 结束代码块
} // 结束代码块

impl IncomingTransfer { // 实现方法或特征
    pub fn begin( // 定义公开函数 begin
        transfer_id: u32, // 字段/参数 transfer_id
        name: &str, // 字段/参数 name
        size: u64, // 字段/参数 size
        sha256: [u8; 32], // 字段/参数 sha256
        dir: &Path, // 字段/参数 dir
    ) -> Result<Self, FileError> { // 执行语句
        Self::begin_with_policy( // 执行语句
            transfer_id, // 传入或列举 transfer_id
            name, // 传入或列举 name
            size, // 传入或列举 size
            sha256, // 传入或列举 sha256
            dir, // 传入或列举 dir
            ReceivePolicy::default(), // 执行语句
        ) // 结束代码块
    } // 结束代码块

    /// 与 [`IncomingTransfer::begin`] 类似，但额外应用目录配额与剩余空间保留限制。
    /// 全零摘要哨兵值表示真实摘要稍后通过 [`IncomingTransfer::set_sha256`] 提供。
    pub fn begin_with_policy( // 定义公开函数 begin_with_policy
        transfer_id: u32, // 字段/参数 transfer_id
        name: &str, // 字段/参数 name
        size: u64, // 字段/参数 size
        sha256: [u8; 32], // 字段/参数 sha256
        dir: &Path, // 字段/参数 dir
        policy: ReceivePolicy, // 字段/参数 policy
    ) -> Result<Self, FileError> { // 执行语句
        if size > MAX_FILE_SIZE { // 条件判断
            return Err(FileError::TooLarge(size)); // 返回结果
        } // 结束代码块
        let name = safe_file_name(name).map_err(|err| match err { // 绑定变量 name
            ProtoError::UnsafePath(reason) => FileError::UnsafeName(reason), // 匹配分支处理
            other => FileError::Proto(other), // 匹配分支处理
        })?; // 错误向上传播
        std::fs::create_dir_all(dir)?; // 字段/参数 std
        // 提前校验，避免因不安全或冲突文件名而启动传输会话。
        let _ = safe_destination(dir, &name)?; // 绑定变量 _
        if let Some(limit) = policy.max_total_bytes { // 模式匹配条件分支
            let used = directory_usage(dir)?; // 绑定变量 used
            if used.saturating_add(size) > limit { // 条件判断
                return Err(FileError::QuotaExceeded { // 返回结果
                    used, // 传入或列举 used
                    requested: size, // 字段/参数 requested
                    limit, // 传入或列举 limit
                }); // 结束代码块
            } // 结束代码块
        } // 结束代码块
        if let Some(free) = available_space(dir)? { // 模式匹配条件分支
            let required = size.saturating_add(policy.min_free_bytes); // 绑定变量 required
            if free < required { // 条件判断
                return Err(FileError::InsufficientSpace { free, required }); // 返回结果
            } // 结束代码块
        } // 结束代码块
        let temp_name = format!(".aurora-part-{transfer_id}-{}", uuid::Uuid::new_v4()); // 绑定变量 temp_name
        let temp_path = dir.join(temp_name); // 绑定变量 temp_path
        let file = OpenOptions::new() // 绑定变量 file
            .write(true) // 调用方法 write
            .create_new(true) // 调用方法 create_new
            .open(&temp_path)?; // 调用方法 open
        Ok(Self { // 返回成功结果
            transfer_id, // 传入或列举 transfer_id
            dir: dir.to_path_buf(), // 字段/参数 dir
            name, // 传入或列举 name
            temp_path, // 传入或列举 temp_path
            file: Some(file), // 字段/参数 file
            hasher: Sha256::new(), // 字段/参数 hasher
            size, // 传入或列举 size
            received: 0, // 字段/参数 received
            sha256: (sha256 != FILE_DIGEST_PENDING).then_some(sha256), // 字段/参数 sha256
            finished: false, // 字段/参数 finished
        }) // 结束代码块
    } // 结束代码块

    pub fn transfer_id(&self) -> u32 { // 定义公开函数 transfer_id
        self.transfer_id // 执行语句
    } // 结束代码块

    pub fn name(&self) -> &str { // 定义公开函数 name
        &self.name // 执行语句
    } // 结束代码块

    pub fn size(&self) -> u64 { // 定义公开函数 size
        self.size // 执行语句
    } // 结束代码块

    pub fn received(&self) -> u64 { // 定义公开函数 received
        self.received // 执行语句
    } // 结束代码块

    pub fn sha256(&self) -> Option<[u8; 32]> { // 定义公开函数 sha256
        self.sha256 // 执行语句
    } // 结束代码块

    /// 在 `finish` 之前设置或替换预期摘要，用于摘要通过独立 `FileDigest` 消息下发的传输。
    pub fn set_sha256(&mut self, sha256: [u8; 32]) -> Result<(), FileError> { // 定义公开函数 set_sha256
        if self.finished { // 条件判断
            return Err(FileError::MissingDigest); // 返回结果
        } // 结束代码块
        if sha256 == FILE_DIGEST_PENDING { // 条件判断
            return Err(FileError::MissingDigest); // 返回结果
        } // 结束代码块
        self.sha256 = Some(sha256); // 赋值 self.sha256
        Ok(()) // 返回成功结果
    } // 结束代码块

    /// 写入下一个分片。分片必须按序到达且不超过 `MAX_FILE_CHUNK`。
    /// 当已接收字节数达到声明大小时返回 `true`。
    pub fn write_chunk(&mut self, offset: u64, data: &[u8]) -> Result<bool, FileError> { // 定义公开函数 write_chunk
        if data.is_empty() || data.len() > MAX_FILE_CHUNK { // 条件判断
            return Err(FileError::BadChunk(data.len())); // 返回结果
        } // 结束代码块
        if offset != self.received { // 条件判断
            return Err(FileError::BadOffset { // 返回结果
                expected: self.received, // 字段/参数 expected
                actual: offset, // 字段/参数 actual
            }); // 结束代码块
        } // 结束代码块
        let end = self // 绑定变量 end
            .received // 调用方法 received
            .checked_add(data.len() as u64) // 调用方法 checked_add
            .ok_or(FileError::Overflow)?; // 错误处理与转换
        if end > self.size { // 条件判断
            return Err(FileError::Overflow); // 返回结果
        } // 结束代码块
        let file = self.file.as_mut().ok_or(FileError::Incomplete { // 绑定变量 file
            received: self.received, // 字段/参数 received
            expected: self.size, // 字段/参数 expected
        })?; // 错误向上传播
        file.write_all(data)?; // 错误向上传播
        self.hasher.update(data); // 执行语句
        self.received = end; // 赋值 self.received
        Ok(self.received == self.size) // 返回成功结果
    } // 结束代码块

    pub fn finish(mut self) -> Result<PathBuf, FileError> { // 定义公开函数 finish
        if self.received != self.size { // 条件判断
            return Err(FileError::Incomplete { // 返回结果
                received: self.received, // 字段/参数 received
                expected: self.size, // 字段/参数 expected
            }); // 结束代码块
        } // 结束代码块
        let digest: [u8; 32] = self.hasher.clone().finalize().into(); // 绑定变量 digest
        let expected = self.sha256.ok_or(FileError::MissingDigest)?; // 绑定变量 expected
        if !constant_time_eq(&digest, &expected) { // 条件判断
            return Err(FileError::HashMismatch); // 返回结果
        } // 结束代码块
        let mut file = self.file.take().ok_or(FileError::Incomplete { // 声明可变变量 file
            received: self.received, // 字段/参数 received
            expected: self.size, // 字段/参数 expected
        })?; // 错误向上传播
        file.flush()?; // 错误向上传播
        file.sync_all()?; // 错误向上传播
        drop(file); // 调用 drop
        // 完成前重新校验，防止传输期间目标目录中出现了同名不安全文件。
        let final_path = safe_destination(&self.dir, &self.name)?; // 绑定变量 final_path
        std::fs::rename(&self.temp_path, &final_path)?; // 字段/参数 std
        self.finished = true; // 赋值 self.finished
        Ok(final_path) // 返回成功结果
    } // 结束代码块

    pub fn cancel(mut self) { // 定义公开函数 cancel
        self.cleanup(); // 调用 cleanup
    } // 结束代码块

    fn cleanup(&mut self) { // 定义函数 cleanup
        self.file.take(); // 执行语句
        let _ = std::fs::remove_file(&self.temp_path); // 绑定变量 _
        self.finished = true; // 赋值 self.finished
    } // 结束代码块
} // 结束代码块

impl Drop for IncomingTransfer { // 实现方法或特征
    fn drop(&mut self) { // 定义函数 drop
        if !self.finished { // 条件判断
            self.cleanup(); // 调用 cleanup
        } // 结束代码块
    } // 结束代码块
} // 结束代码块

/// 按有界分片读取单个本地文件以便发送。
pub struct OutgoingFile { // 定义结构体 OutgoingFile
    offer: FileOfferInfo, // 字段/参数 offer
    path: PathBuf, // 字段/参数 path
    file: File, // 字段/参数 file
    offset: u64, // 字段/参数 offset
    hasher: Option<Sha256>, // 字段/参数 hasher
} // 结束代码块

impl std::fmt::Debug for OutgoingFile { // 实现方法或特征
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result { // 定义函数 fmt
        f.debug_struct("OutgoingFile") // 执行语句
            .field("offer", &self.offer) // 调用方法 field
            .field("path", &self.path) // 调用方法 field
            .field("offset", &self.offset) // 调用方法 field
            .finish() // 调用方法 finish
    } // 结束代码块
} // 结束代码块

impl OutgoingFile { // 实现方法或特征
    /// 打开文件但暂不计算哈希。摘要会在读取分片时同步计算，且必须在 `FileComplete` 前发送。
    pub fn open(transfer_id: u32, path: &Path) -> Result<Self, FileError> { // 定义公开函数 open
        Self::open_inner(transfer_id, path, None) // 执行语句
    } // 结束代码块

    /// 打开文件并立即计算哈希，适用于传输前就需要摘要的调用方（如诊断或测试）。
    pub fn open_hashed(transfer_id: u32, path: &Path) -> Result<Self, FileError> { // 定义公开函数 open_hashed
        let sha256 = hash_file(path)?; // 绑定变量 sha256
        Self::open_inner(transfer_id, path, Some(sha256)) // 执行语句
    } // 结束代码块

    fn open_inner( // 定义函数 open_inner
        transfer_id: u32, // 字段/参数 transfer_id
        path: &Path, // 字段/参数 path
        sha256: Option<[u8; 32]>, // 字段/参数 sha256
    ) -> Result<Self, FileError> { // 执行语句
        let metadata = std::fs::symlink_metadata(path)?; // 绑定变量 metadata
        if metadata.file_type().is_symlink() || !metadata.is_file() { // 条件判断
            return Err(FileError::NotRegularFile); // 返回结果
        } // 结束代码块
        if metadata.len() > MAX_FILE_SIZE { // 条件判断
            return Err(FileError::TooLarge(metadata.len())); // 返回结果
        } // 结束代码块
        let name = path // 绑定变量 name
            .file_name() // 调用方法 file_name
            .and_then(|value| value.to_str()) // 映射转换值
            .ok_or(FileError::MissingName)?; // 错误处理与转换
        let name = safe_file_name(name)?; // 绑定变量 name
        let file = File::open(path)?; // 绑定变量 file
        let hasher = sha256.is_none().then(Sha256::new); // 绑定变量 hasher
        Ok(Self { // 返回成功结果
            offer: FileOfferInfo { // 字段/参数 offer
                transfer_id, // 传入或列举 transfer_id
                name, // 传入或列举 name
                size: metadata.len(), // 字段/参数 size
                sha256, // 传入或列举 sha256
            }, // 结束代码块
            path: path.to_path_buf(), // 字段/参数 path
            file, // 传入或列举 file
            offset: 0, // 字段/参数 offset
            hasher, // 传入或列举 hasher
        }) // 结束代码块
    } // 结束代码块

    pub fn offer(&self) -> &FileOfferInfo { // 定义公开函数 offer
        &self.offer // 执行语句
    } // 结束代码块

    pub fn path(&self) -> &Path { // 定义公开函数 path
        &self.path // 执行语句
    } // 结束代码块

    pub fn next_chunk(&mut self) -> Result<Option<(u64, Vec<u8>)>, FileError> { // 定义公开函数 next_chunk
        if self.offset >= self.offer.size { // 条件判断
            return Ok(None); // 返回结果
        } // 结束代码块
        let remaining = self.offer.size - self.offset; // 绑定变量 remaining
        let length = remaining.min(MAX_FILE_CHUNK as u64) as usize; // 绑定变量 length
        let mut data = vec![0_u8; length]; // 声明可变变量 data
        self.file.read_exact(&mut data)?; // 错误向上传播
        if let Some(hasher) = self.hasher.as_mut() { // 模式匹配条件分支
            hasher.update(&data); // 执行语句
        } // 结束代码块
        let offset = self.offset; // 绑定变量 offset
        self.offset += length as u64; // 执行语句
        Ok(Some((offset, data))) // 返回成功结果
    } // 结束代码块

    /// 若打开文件时已预计算摘要则直接返回；否则仅在读满声明长度后返回 `Some`。
    pub fn digest(&self) -> Option<[u8; 32]> { // 定义公开函数 digest
        if let Some(sha256) = self.offer.sha256 { // 模式匹配条件分支
            return Some(sha256); // 返回结果
        } // 结束代码块
        if self.offset < self.offer.size { // 条件判断
            return None; // 返回结果
        } // 结束代码块
        self.hasher // 执行语句
            .as_ref() // 调用方法 as_ref
            .map(|hasher| hasher.clone().finalize().into()) // 映射转换值
    } // 结束代码块
} // 结束代码块

pub fn hash_file(path: &Path) -> Result<[u8; 32], FileError> { // 定义公开函数 hash_file
    let metadata = std::fs::symlink_metadata(path)?; // 绑定变量 metadata
    if metadata.file_type().is_symlink() || !metadata.is_file() { // 条件判断
        return Err(FileError::NotRegularFile); // 返回结果
    } // 结束代码块
    let mut file = File::open(path)?; // 声明可变变量 file
    let mut hasher = Sha256::new(); // 声明可变变量 hasher
    let mut buffer = vec![0_u8; MAX_FILE_CHUNK]; // 声明可变变量 buffer
    loop { // 持续循环
        let read = file.read(&mut buffer)?; // 绑定变量 read
        if read == 0 { // 条件判断
            break; // 跳出循环
        } // 结束代码块
        hasher.update(&buffer[..read]); // 执行语句
    } // 结束代码块
    Ok(hasher.finalize().into()) // 返回成功结果
} // 结束代码块

/// 列出共享目录顶层的常规文件，跳过符号链接。
pub fn list_shared_files(dir: &Path, limit: usize) -> std::io::Result<Vec<PathBuf>> { // 定义公开函数 list_shared_files
    let mut files = Vec::new(); // 声明可变变量 files
    for entry in std::fs::read_dir(dir)? { // 遍历循环
        let entry = entry?; // 绑定变量 entry
        let metadata = std::fs::symlink_metadata(entry.path())?; // 绑定变量 metadata
        if metadata.is_file() // 条件判断
            && !metadata.file_type().is_symlink() // 执行语句
            && metadata.len() <= MAX_FILE_SIZE // 执行语句
        { // 开始代码块
            files.push(entry.path()); // 执行语句
        } // 结束代码块
    } // 结束代码块
    files.sort(); // 执行语句
    files.truncate(limit); // 执行语句
    Ok(files) // 返回成功结果
} // 结束代码块

/// 汇总目录顶层常规文件的总大小（包括进行中的 `.aurora-part-*` 临时文件），不跟随符号链接。
pub fn directory_usage(dir: &Path) -> std::io::Result<u64> { // 定义公开函数 directory_usage
    let mut total = 0_u64; // 声明可变变量 total
    for entry in std::fs::read_dir(dir)? { // 遍历循环
        let entry = entry?; // 绑定变量 entry
        let metadata = std::fs::symlink_metadata(entry.path())?; // 绑定变量 metadata
        if metadata.is_file() && !metadata.file_type().is_symlink() { // 条件判断
            total = total.saturating_add(metadata.len()); // 赋值 total
        } // 结束代码块
    } // 结束代码块
    Ok(total) // 返回成功结果
} // 结束代码块

/// 尽力查询 `dir` 所在磁盘分区的可用空间。
///
/// 在未实现查询的平台上返回 `Ok(None)`，调用方必须将其视为“未知”而非“无限空间”。
pub fn available_space(dir: &Path) -> std::io::Result<Option<u64>> { // 定义公开函数 available_space
    #[cfg(target_os = "windows")] // 条件编译属性
    { // 开始代码块
        use std::os::windows::ffi::OsStrExt; // 引入模块 std::os::windows::ffi::OsStrExt
        use windows_sys::Win32::Storage::FileSystem::GetDiskFreeSpaceExW; // 引入模块 windows_sys::Win32::Storage::FileSyst...

        let wide: Vec<u16> = dir // 绑定变量 wide
            .as_os_str() // 调用方法 as_os_str
            .encode_wide() // 调用方法 encode_wide
            .chain(std::iter::once(0)) // 调用方法 chain
            .collect(); // 收集为集合
        let mut free = 0_u64; // 声明可变变量 free
        let ok = unsafe { // 绑定变量 ok
            GetDiskFreeSpaceExW( // 调用 GetDiskFreeSpaceExW
                wide.as_ptr(), // 执行语句
                &mut free, // 执行语句
                std::ptr::null_mut(), // 字段/参数 std
                std::ptr::null_mut(), // 字段/参数 std
            ) // 结束代码块
        }; // 结束代码块
        if ok == 0 { // 条件判断
            return Err(std::io::Error::last_os_error()); // 返回结果
        } // 结束代码块
        return Ok(Some(free)); // 返回结果
    } // 结束代码块
    #[cfg(unix)] // 条件编译属性
    { // 开始代码块
        use std::ffi::CString; // 引入模块 std::ffi::CString
        use std::os::unix::ffi::OsStrExt; // 引入模块 std::os::unix::ffi::OsStrExt

        let path = CString::new(dir.as_os_str().as_bytes()) // 绑定变量 path
            .map_err(|_| std::io::Error::new(std::io::ErrorKind::InvalidInput, "路径包含 NUL"))?; // 错误处理与转换
        let mut stats = std::mem::MaybeUninit::<libc::statvfs>::uninit(); // 声明可变变量 stats
        let rc = unsafe { libc::statvfs(path.as_ptr(), stats.as_mut_ptr()) }; // 绑定变量 rc
        if rc != 0 { // 条件判断
            return Err(std::io::Error::last_os_error()); // 返回结果
        } // 结束代码块
        let stats = unsafe { stats.assume_init() }; // 绑定变量 stats
        let free = (stats.f_bavail as u64).saturating_mul(stats.f_frsize as u64); // 绑定变量 free
        return Ok(Some(free)); // 返回结果
    } // 结束代码块
    #[allow(unreachable_code)] // 忽略指定编译警告
    Ok(None) // 返回成功结果
} // 结束代码块

pub use aurora_client_core::contract::default_download_dir; // 引入模块 aurora_client_core::contract::default...

fn constant_time_eq(left: &[u8; 32], right: &[u8; 32]) -> bool { // 定义函数 constant_time_eq
    let mut diff = 0_u8; // 声明可变变量 diff
    for (a, b) in left.iter().zip(right.iter()) { // 遍历循环
        diff |= a ^ b; // 执行语句
    } // 结束代码块
    diff == 0 // 执行语句
} // 结束代码块

#[cfg(test)] // 仅测试环境编译
mod tests { // 声明子模块 tests
    use super::*; // 引入模块 super::*
    use std::io::Write; // 引入模块 std::io::Write

    fn sha(data: &[u8]) -> [u8; 32] { // 定义函数 sha
        Sha256::digest(data).into() // 执行语句
    } // 结束代码块

    #[test] // 单元测试用例标记
    fn incoming_transfer_writes_atomically_after_hash_check() { // 定义函数 incoming_transfer_writes_atomically_after_hash_check
        let dir = tempfile::tempdir().unwrap(); // 绑定变量 dir
        let payload = b"aurora file transfer payload"; // 绑定变量 payload
        let mut transfer = IncomingTransfer::begin( // 声明可变变量 transfer
            7, // 执行语句
            "report.txt", // 执行语句
            payload.len() as u64, // 执行语句
            sha(payload), // 调用 sha
            dir.path(), // 执行语句
        ) // 结束代码块
        .unwrap(); // 提取结果值
        assert!(transfer.write_chunk(0, &payload[..10]).unwrap() == false); // 断言校验结果
        assert!(transfer.write_chunk(10, &payload[10..]).unwrap()); // 断言校验结果
        let final_path = transfer.finish().unwrap(); // 绑定变量 final_path
        assert_eq!(std::fs::read(&final_path).unwrap(), payload); // 断言校验结果
        assert_eq!(final_path.file_name().unwrap(), "report.txt"); // 断言校验结果
        let leftovers: Vec<_> = std::fs::read_dir(dir.path()) // 绑定变量 leftovers
            .unwrap() // 提取结果值
            .filter_map(|entry| entry.ok()) // 调用方法 filter_map
            .filter(|entry| { // 按条件过滤
                entry // 执行语句
                    .file_name() // 调用方法 file_name
                    .to_string_lossy() // 调用方法 to_string_lossy
                    .starts_with(".aurora-part-") // 调用方法 starts_with
            }) // 结束代码块
            .collect(); // 收集为集合
        assert!(leftovers.is_empty()); // 断言校验结果
    } // 结束代码块

    #[test] // 单元测试用例标记
    fn incoming_transfer_rejects_traversal_and_reserved_names() { // 定义函数 incoming_transfer_rejects_traversal_and_reserved_names
        let dir = tempfile::tempdir().unwrap(); // 绑定变量 dir
        for name in [ // 遍历循环
            "../escape.txt", // 执行语句
            "..\\escape.txt", // 执行语句
            "CON.txt", // 执行语句
            ".aurora-x", // 执行语句
            "", // 执行语句
        ] { // 执行语句
            assert!( // 断言校验结果
                IncomingTransfer::begin(1, name, 1, [0_u8; 32], dir.path()).is_err(), // 执行语句
                "name should be rejected: {name}" // 执行语句
            ); // 执行语句
        } // 结束代码块
    } // 结束代码块

    #[test] // 单元测试用例标记
    fn incoming_transfer_rejects_out_of_order_and_bad_chunks() { // 定义函数 incoming_transfer_rejects_out_of_order_and_bad_chunks
        let dir = tempfile::tempdir().unwrap(); // 绑定变量 dir
        let mut transfer = IncomingTransfer::begin(2, "a.bin", 8, [0_u8; 32], dir.path()).unwrap(); // 声明可变变量 transfer
        assert!(matches!( // 断言校验结果
            transfer.write_chunk(1, b"abcd"), // 执行语句
            Err(FileError::BadOffset { .. }) // 返回错误结果
        )); // 执行语句
        assert!(matches!( // 断言校验结果
            transfer.write_chunk(0, &[0_u8; MAX_FILE_CHUNK + 1]), // 执行语句
            Err(FileError::BadChunk(_)) // 返回错误结果
        )); // 执行语句
        assert!(matches!( // 断言校验结果
            transfer.write_chunk(0, b""), // 执行语句
            Err(FileError::BadChunk(0)) // 返回错误结果
        )); // 执行语句
    } // 结束代码块

    #[test] // 单元测试用例标记
    fn incoming_transfer_rejects_hash_mismatch_and_removes_temp() { // 定义函数 incoming_transfer_rejects_hash_mismatch_and_removes_temp
        let dir = tempfile::tempdir().unwrap(); // 绑定变量 dir
        let payload = b"tampered"; // 绑定变量 payload
        let mut transfer = // 声明可变变量 transfer
            IncomingTransfer::begin(3, "x.bin", payload.len() as u64, [9_u8; 32], dir.path()) // 执行语句
                .unwrap(); // 提取结果值
        assert!(transfer.write_chunk(0, payload).unwrap()); // 断言校验结果
        assert!(matches!(transfer.finish(), Err(FileError::HashMismatch))); // 断言校验结果
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0); // 断言校验结果
    } // 结束代码块

    #[test] // 单元测试用例标记
    fn incoming_transfer_accepts_deferred_digest_before_finish() { // 定义函数 incoming_transfer_accepts_deferred_digest_before_finish
        let dir = tempfile::tempdir().unwrap(); // 绑定变量 dir
        let payload = b"lazy digest"; // 绑定变量 payload
        let mut transfer = // 声明可变变量 transfer
            IncomingTransfer::begin(5, "lazy.bin", payload.len() as u64, [0_u8; 32], dir.path()) // 执行语句
                .unwrap(); // 提取结果值
        assert!(transfer.write_chunk(0, payload).unwrap()); // 断言校验结果
        assert!(matches!(transfer.finish(), Err(FileError::MissingDigest))); // 断言校验结果

        let mut transfer = // 声明可变变量 transfer
            IncomingTransfer::begin(6, "lazy.bin", payload.len() as u64, [0_u8; 32], dir.path()) // 执行语句
                .unwrap(); // 提取结果值
        assert!(transfer.write_chunk(0, payload).unwrap()); // 断言校验结果
        transfer.set_sha256(sha(payload)).unwrap(); // 执行语句
        let path = transfer.finish().unwrap(); // 绑定变量 path
        assert_eq!(std::fs::read(path).unwrap(), payload); // 断言校验结果
    } // 结束代码块

    #[test] // 单元测试用例标记
    fn incoming_transfer_enforces_quota_and_free_space_reserve() { // 定义函数 incoming_transfer_enforces_quota_and_free_space_reserve
        let dir = tempfile::tempdir().unwrap(); // 绑定变量 dir
        std::fs::write(dir.path().join("existing.bin"), vec![0_u8; 100]).unwrap(); // 字段/参数 std
        let quota = ReceivePolicy { // 绑定变量 quota
            max_total_bytes: Some(120), // 字段/参数 max_total_bytes
            min_free_bytes: 0, // 字段/参数 min_free_bytes
        }; // 结束代码块
        assert!(matches!( // 断言校验结果
            IncomingTransfer::begin_with_policy(1, "new.bin", 30, [0_u8; 32], dir.path(), quota), // 执行语句
            Err(FileError::QuotaExceeded { .. }) // 返回错误结果
        )); // 执行语句

        let no_space = ReceivePolicy { // 绑定变量 no_space
            max_total_bytes: None, // 字段/参数 max_total_bytes
            min_free_bytes: u64::MAX, // 字段/参数 min_free_bytes
        }; // 结束代码块
        assert!(matches!( // 断言校验结果
            IncomingTransfer::begin_with_policy(2, "new.bin", 30, [0_u8; 32], dir.path(), no_space), // 执行语句
            Err(FileError::InsufficientSpace { .. }) // 返回错误结果
        )); // 执行语句
    } // 结束代码块

    #[test] // 单元测试用例标记
    fn incoming_transfer_rejects_overflow_and_incomplete_finish() { // 定义函数 incoming_transfer_rejects_overflow_and_incomplete_finish
        let dir = tempfile::tempdir().unwrap(); // 绑定变量 dir
        let mut transfer = // 声明可变变量 transfer
            IncomingTransfer::begin(4, "small.bin", 4, sha(b"abc"), dir.path()).unwrap(); // 执行语句
        assert!(matches!( // 断言校验结果
            transfer.write_chunk(0, b"abcde"), // 执行语句
            Err(FileError::Overflow) // 返回错误结果
        )); // 执行语句
        assert!(matches!(transfer.write_chunk(0, b"ab"), Ok(false))); // 断言校验结果
        assert!(matches!( // 断言校验结果
            transfer.finish(), // 执行语句
            Err(FileError::Incomplete { .. }) // 返回错误结果
        )); // 执行语句
    } // 结束代码块

    #[test] // 单元测试用例标记
    fn outgoing_file_reports_metadata_and_bounded_chunks() { // 定义函数 outgoing_file_reports_metadata_and_bounded_chunks
        let dir = tempfile::tempdir().unwrap(); // 绑定变量 dir
        let path = dir.path().join("payload.bin"); // 绑定变量 path
        let payload = vec![0x5A_u8; MAX_FILE_CHUNK + 123]; // 绑定变量 payload
        std::fs::write(&path, &payload).unwrap(); // 字段/参数 std
        let mut outgoing = OutgoingFile::open(9, &path).unwrap(); // 声明可变变量 outgoing
        assert_eq!(outgoing.offer().name, "payload.bin"); // 断言校验结果
        assert_eq!(outgoing.offer().size, payload.len() as u64); // 断言校验结果
        assert_eq!(outgoing.offer().sha256, None); // 断言校验结果
        let mut assembled = Vec::new(); // 声明可变变量 assembled
        while let Some((offset, chunk)) = outgoing.next_chunk().unwrap() { // 模式匹配循环
            assert_eq!(offset, assembled.len() as u64); // 断言校验结果
            assert!(chunk.len() <= MAX_FILE_CHUNK); // 断言校验结果
            assembled.extend_from_slice(&chunk); // 执行语句
        } // 结束代码块
        assert_eq!(assembled, payload); // 断言校验结果
        assert_eq!(outgoing.digest(), Some(sha(&payload))); // 断言校验结果
        assert!(outgoing.next_chunk().unwrap().is_none()); // 断言校验结果
    } // 结束代码块

    #[test] // 单元测试用例标记
    fn outgoing_hashed_mode_reports_digest_before_transfer() { // 定义函数 outgoing_hashed_mode_reports_digest_before_transfer
        let dir = tempfile::tempdir().unwrap(); // 绑定变量 dir
        let path = dir.path().join("ready.bin"); // 绑定变量 path
        std::fs::write(&path, b"ready").unwrap(); // 字段/参数 std
        let outgoing = OutgoingFile::open_hashed(3, &path).unwrap(); // 绑定变量 outgoing
        assert_eq!(outgoing.offer().sha256, Some(sha(b"ready"))); // 断言校验结果
        assert_eq!(outgoing.digest(), Some(sha(b"ready"))); // 断言校验结果
    } // 结束代码块

    #[test] // 单元测试用例标记
    fn outgoing_rejects_directories_and_missing_files() { // 定义函数 outgoing_rejects_directories_and_missing_files
        let dir = tempfile::tempdir().unwrap(); // 绑定变量 dir
        assert!(matches!( // 断言校验结果
            OutgoingFile::open(1, dir.path()), // 执行语句
            Err(FileError::NotRegularFile) // 返回错误结果
        )); // 执行语句
        assert!(matches!( // 断言校验结果
            OutgoingFile::open(1, &dir.path().join("missing.bin")), // 执行语句
            Err(FileError::Io(_)) // 返回错误结果
        )); // 执行语句
    } // 结束代码块

    #[test] // 单元测试用例标记
    fn shared_file_listing_skips_directories_and_honors_limit() { // 定义函数 shared_file_listing_skips_directories_and_honors_limit
        let dir = tempfile::tempdir().unwrap(); // 绑定变量 dir
        for name in ["a.txt", "b.txt", "c.txt"] { // 遍历循环
            let mut file = File::create(dir.path().join(name)).unwrap(); // 声明可变变量 file
            file.write_all(b"x").unwrap(); // 执行语句
        } // 结束代码块
        std::fs::create_dir(dir.path().join("subdir")).unwrap(); // 字段/参数 std
        let files = list_shared_files(dir.path(), 2).unwrap(); // 绑定变量 files
        assert_eq!(files.len(), 2); // 断言校验结果
        assert!(files.iter().all(|path| path.is_file())); // 断言校验结果
    } // 结束代码块
} // 结束代码块
