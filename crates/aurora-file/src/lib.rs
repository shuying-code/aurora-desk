//! Bounded, hash-verified file transfer helpers shared by host and controller.
//!
//! The wire protocol lives in `aurora-proto`. This crate owns the local
//! filesystem state machine: safe names, temporary files, atomic rename and
//! SHA-256 verification.

use std::{
    fs::{File, OpenOptions},
    io::{Read, Write},
    path::{Path, PathBuf},
    time::Duration,
};

use aurora_proto::{
    safe_destination, safe_file_name, ProtoError, FILE_DIGEST_PENDING, MAX_FILE_CHUNK,
    MAX_FILE_SIZE,
};
use sha2::{Digest, Sha256};
use thiserror::Error;

/// Keep at least this much free space after accepting a file. This protects
/// the system volume from being filled by an otherwise valid transfer.
pub const MIN_FREE_SPACE_RESERVE: u64 = 512 * 1024 * 1024;
/// File chunks travel through the same WebSocket relay as screen frames.
/// 2 x 60 KiB every 20 ms is about 6 MiB/s, below the relay's 16 MiB/s
/// per-connection budget so a large upload does not disconnect the session.
pub const TRANSFER_TICK_INTERVAL: Duration = Duration::from_millis(20);
pub const TRANSFER_CHUNKS_PER_TICK: usize = 2;

#[derive(Debug, Error)]
pub enum FileError {
    #[error("文件名不安全: {0}")]
    UnsafeName(String),
    #[error("文件超过 4 GiB 上限: {0} 字节")]
    TooLarge(u64),
    #[error("分片偏移不连续: 期望 {expected}，实际 {actual}")]
    BadOffset { expected: u64, actual: u64 },
    #[error("分片为空或超过 60 KiB: {0} 字节")]
    BadChunk(usize),
    #[error("传输数据超过声明大小")]
    Overflow,
    #[error("传输未完成: 已接收 {received}/{expected} 字节")]
    Incomplete { received: u64, expected: u64 },
    #[error("SHA-256 校验失败")]
    HashMismatch,
    #[error("文件摘要缺失，接收端拒绝落盘")]
    MissingDigest,
    #[error("接收目录超出配额: 已用 {used}，本次 {requested}，上限 {limit} 字节")]
    QuotaExceeded {
        used: u64,
        requested: u64,
        limit: u64,
    },
    #[error("磁盘剩余空间不足: 剩余 {free}，需要 {required} 字节")]
    InsufficientSpace { free: u64, required: u64 },
    #[error("文件不是普通文件或为符号链接")]
    NotRegularFile,
    #[error("文件名为空")]
    MissingName,
    #[error(transparent)]
    Io(#[from] std::io::Error),
    #[error(transparent)]
    Proto(#[from] ProtoError),
}

/// Metadata carried by `FileOffer` in either direction.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileOfferInfo {
    pub transfer_id: u32,
    pub name: String,
    pub size: u64,
    /// `None` means the SHA-256 follows in a `FileDigest` message after the
    /// chunks. The wire offer uses [`FILE_DIGEST_PENDING`] for this case.
    pub sha256: Option<[u8; 32]>,
}

/// Local receive-side limits applied before an incoming file is accepted.
#[derive(Debug, Clone, Copy)]
pub struct ReceivePolicy {
    /// Maximum total bytes of regular files allowed in the destination
    /// directory after this transfer. `None` disables the quota.
    pub max_total_bytes: Option<u64>,
    /// Free space that must remain on the target volume after this transfer.
    pub min_free_bytes: u64,
}

impl Default for ReceivePolicy {
    fn default() -> Self {
        Self {
            max_total_bytes: None,
            min_free_bytes: MIN_FREE_SPACE_RESERVE,
        }
    }
}

/// Receives one file into a directory.
///
/// Data is first written to a unique `.aurora-part-*` file in the destination
/// directory. `finish` verifies the declared length and SHA-256, flushes the
/// file, then renames it atomically. Dropping an unfinished transfer removes
/// the temporary file.
pub struct IncomingTransfer {
    transfer_id: u32,
    dir: PathBuf,
    name: String,
    temp_path: PathBuf,
    file: Option<File>,
    hasher: Sha256,
    size: u64,
    received: u64,
    sha256: Option<[u8; 32]>,
    finished: bool,
}

impl std::fmt::Debug for IncomingTransfer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("IncomingTransfer")
            .field("transfer_id", &self.transfer_id)
            .field("name", &self.name)
            .field("size", &self.size)
            .field("received", &self.received)
            .field("finished", &self.finished)
            .finish()
    }
}

impl IncomingTransfer {
    pub fn begin(
        transfer_id: u32,
        name: &str,
        size: u64,
        sha256: [u8; 32],
        dir: &Path,
    ) -> Result<Self, FileError> {
        Self::begin_with_policy(
            transfer_id,
            name,
            size,
            sha256,
            dir,
            ReceivePolicy::default(),
        )
    }

    /// Like [`IncomingTransfer::begin`], but applies a destination quota and a
    /// required free-space reserve. The zero digest sentinel means the digest
    /// arrives later through [`IncomingTransfer::set_sha256`].
    pub fn begin_with_policy(
        transfer_id: u32,
        name: &str,
        size: u64,
        sha256: [u8; 32],
        dir: &Path,
        policy: ReceivePolicy,
    ) -> Result<Self, FileError> {
        if size > MAX_FILE_SIZE {
            return Err(FileError::TooLarge(size));
        }
        let name = safe_file_name(name).map_err(|err| match err {
            ProtoError::UnsafePath(reason) => FileError::UnsafeName(reason),
            other => FileError::Proto(other),
        })?;
        std::fs::create_dir_all(dir)?;
        // Validate early so a session never starts for a colliding unsafe name.
        let _ = safe_destination(dir, &name)?;
        if let Some(limit) = policy.max_total_bytes {
            let used = directory_usage(dir)?;
            if used.saturating_add(size) > limit {
                return Err(FileError::QuotaExceeded {
                    used,
                    requested: size,
                    limit,
                });
            }
        }
        if let Some(free) = available_space(dir)? {
            let required = size.saturating_add(policy.min_free_bytes);
            if free < required {
                return Err(FileError::InsufficientSpace { free, required });
            }
        }
        let temp_name = format!(".aurora-part-{transfer_id}-{}", uuid::Uuid::new_v4());
        let temp_path = dir.join(temp_name);
        let file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&temp_path)?;
        Ok(Self {
            transfer_id,
            dir: dir.to_path_buf(),
            name,
            temp_path,
            file: Some(file),
            hasher: Sha256::new(),
            size,
            received: 0,
            sha256: (sha256 != FILE_DIGEST_PENDING).then_some(sha256),
            finished: false,
        })
    }

    pub fn transfer_id(&self) -> u32 {
        self.transfer_id
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn size(&self) -> u64 {
        self.size
    }

    pub fn received(&self) -> u64 {
        self.received
    }

    pub fn sha256(&self) -> Option<[u8; 32]> {
        self.sha256
    }

    /// Sets or replaces the expected digest before `finish`. Used for offers
    /// whose digest arrives in a separate `FileDigest` message.
    pub fn set_sha256(&mut self, sha256: [u8; 32]) -> Result<(), FileError> {
        if self.finished {
            return Err(FileError::MissingDigest);
        }
        if sha256 == FILE_DIGEST_PENDING {
            return Err(FileError::MissingDigest);
        }
        self.sha256 = Some(sha256);
        Ok(())
    }

    /// Writes the next chunk. Chunks must arrive in order and may not exceed
    /// `MAX_FILE_CHUNK`. Returns `true` when the declared byte count is reached.
    pub fn write_chunk(&mut self, offset: u64, data: &[u8]) -> Result<bool, FileError> {
        if data.is_empty() || data.len() > MAX_FILE_CHUNK {
            return Err(FileError::BadChunk(data.len()));
        }
        if offset != self.received {
            return Err(FileError::BadOffset {
                expected: self.received,
                actual: offset,
            });
        }
        let end = self
            .received
            .checked_add(data.len() as u64)
            .ok_or(FileError::Overflow)?;
        if end > self.size {
            return Err(FileError::Overflow);
        }
        let file = self.file.as_mut().ok_or(FileError::Incomplete {
            received: self.received,
            expected: self.size,
        })?;
        file.write_all(data)?;
        self.hasher.update(data);
        self.received = end;
        Ok(self.received == self.size)
    }

    pub fn finish(mut self) -> Result<PathBuf, FileError> {
        if self.received != self.size {
            return Err(FileError::Incomplete {
                received: self.received,
                expected: self.size,
            });
        }
        let digest: [u8; 32] = self.hasher.clone().finalize().into();
        let expected = self.sha256.ok_or(FileError::MissingDigest)?;
        if !constant_time_eq(&digest, &expected) {
            return Err(FileError::HashMismatch);
        }
        let mut file = self.file.take().ok_or(FileError::Incomplete {
            received: self.received,
            expected: self.size,
        })?;
        file.flush()?;
        file.sync_all()?;
        drop(file);
        // Re-check at completion in case another file appeared meanwhile.
        let final_path = safe_destination(&self.dir, &self.name)?;
        std::fs::rename(&self.temp_path, &final_path)?;
        self.finished = true;
        Ok(final_path)
    }

    pub fn cancel(mut self) {
        self.cleanup();
    }

    fn cleanup(&mut self) {
        self.file.take();
        let _ = std::fs::remove_file(&self.temp_path);
        self.finished = true;
    }
}

impl Drop for IncomingTransfer {
    fn drop(&mut self) {
        if !self.finished {
            self.cleanup();
        }
    }
}

/// Reads one local file into bounded chunks for sending.
pub struct OutgoingFile {
    offer: FileOfferInfo,
    path: PathBuf,
    file: File,
    offset: u64,
    hasher: Option<Sha256>,
}

impl std::fmt::Debug for OutgoingFile {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("OutgoingFile")
            .field("offer", &self.offer)
            .field("path", &self.path)
            .field("offset", &self.offset)
            .finish()
    }
}

impl OutgoingFile {
    /// Opens a file without hashing it. The digest is computed while chunks
    /// are read and must be sent before `FileComplete`.
    pub fn open(transfer_id: u32, path: &Path) -> Result<Self, FileError> {
        Self::open_inner(transfer_id, path, None)
    }

    /// Opens a file and hashes it immediately. Useful for callers that need a
    /// digest before transfer (for example diagnostics or tests).
    pub fn open_hashed(transfer_id: u32, path: &Path) -> Result<Self, FileError> {
        let sha256 = hash_file(path)?;
        Self::open_inner(transfer_id, path, Some(sha256))
    }

    fn open_inner(
        transfer_id: u32,
        path: &Path,
        sha256: Option<[u8; 32]>,
    ) -> Result<Self, FileError> {
        let metadata = std::fs::symlink_metadata(path)?;
        if metadata.file_type().is_symlink() || !metadata.is_file() {
            return Err(FileError::NotRegularFile);
        }
        if metadata.len() > MAX_FILE_SIZE {
            return Err(FileError::TooLarge(metadata.len()));
        }
        let name = path
            .file_name()
            .and_then(|value| value.to_str())
            .ok_or(FileError::MissingName)?;
        let name = safe_file_name(name)?;
        let file = File::open(path)?;
        let hasher = sha256.is_none().then(Sha256::new);
        Ok(Self {
            offer: FileOfferInfo {
                transfer_id,
                name,
                size: metadata.len(),
                sha256,
            },
            path: path.to_path_buf(),
            file,
            offset: 0,
            hasher,
        })
    }

    pub fn offer(&self) -> &FileOfferInfo {
        &self.offer
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn next_chunk(&mut self) -> Result<Option<(u64, Vec<u8>)>, FileError> {
        if self.offset >= self.offer.size {
            return Ok(None);
        }
        let remaining = self.offer.size - self.offset;
        let length = remaining.min(MAX_FILE_CHUNK as u64) as usize;
        let mut data = vec![0_u8; length];
        self.file.read_exact(&mut data)?;
        if let Some(hasher) = self.hasher.as_mut() {
            hasher.update(&data);
        }
        let offset = self.offset;
        self.offset += length as u64;
        Ok(Some((offset, data)))
    }

    /// Returns the precomputed digest when the file was opened with one;
    /// otherwise returns `Some` only after the declared length was read.
    pub fn digest(&self) -> Option<[u8; 32]> {
        if let Some(sha256) = self.offer.sha256 {
            return Some(sha256);
        }
        if self.offset < self.offer.size {
            return None;
        }
        self.hasher
            .as_ref()
            .map(|hasher| hasher.clone().finalize().into())
    }
}

pub fn hash_file(path: &Path) -> Result<[u8; 32], FileError> {
    let metadata = std::fs::symlink_metadata(path)?;
    if metadata.file_type().is_symlink() || !metadata.is_file() {
        return Err(FileError::NotRegularFile);
    }
    let mut file = File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buffer = vec![0_u8; MAX_FILE_CHUNK];
    loop {
        let read = file.read(&mut buffer)?;
        if read == 0 {
            break;
        }
        hasher.update(&buffer[..read]);
    }
    Ok(hasher.finalize().into())
}

/// Lists top-level regular files in a share directory, skipping symlinks.
pub fn list_shared_files(dir: &Path, limit: usize) -> std::io::Result<Vec<PathBuf>> {
    let mut files = Vec::new();
    for entry in std::fs::read_dir(dir)? {
        let entry = entry?;
        let metadata = std::fs::symlink_metadata(entry.path())?;
        if metadata.is_file()
            && !metadata.file_type().is_symlink()
            && metadata.len() <= MAX_FILE_SIZE
        {
            files.push(entry.path());
        }
    }
    files.sort();
    files.truncate(limit);
    Ok(files)
}

/// Sums the sizes of top-level regular files (including `.aurora-part-*`
/// in-flight files) without following symlinks.
pub fn directory_usage(dir: &Path) -> std::io::Result<u64> {
    let mut total = 0_u64;
    for entry in std::fs::read_dir(dir)? {
        let entry = entry?;
        let metadata = std::fs::symlink_metadata(entry.path())?;
        if metadata.is_file() && !metadata.file_type().is_symlink() {
            total = total.saturating_add(metadata.len());
        }
    }
    Ok(total)
}

/// Best-effort free space for the volume containing `dir`.
///
/// Returns `Ok(None)` on platforms without an implemented query. Callers must
/// treat that as "unknown", not as "unlimited".
pub fn available_space(dir: &Path) -> std::io::Result<Option<u64>> {
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::ffi::OsStrExt;
        use windows_sys::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;

        let wide: Vec<u16> = dir
            .as_os_str()
            .encode_wide()
            .chain(std::iter::once(0))
            .collect();
        let mut free = 0_u64;
        let ok = unsafe {
            GetDiskFreeSpaceExW(
                wide.as_ptr(),
                &mut free,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
            )
        };
        if ok == 0 {
            return Err(std::io::Error::last_os_error());
        }
        return Ok(Some(free));
    }
    #[cfg(unix)]
    {
        use std::ffi::CString;
        use std::os::unix::ffi::OsStrExt;

        let path = CString::new(dir.as_os_str().as_bytes())
            .map_err(|_| std::io::Error::new(std::io::ErrorKind::InvalidInput, "路径包含 NUL"))?;
        let mut stats = std::mem::MaybeUninit::<libc::statvfs>::uninit();
        let rc = unsafe { libc::statvfs(path.as_ptr(), stats.as_mut_ptr()) };
        if rc != 0 {
            return Err(std::io::Error::last_os_error());
        }
        let stats = unsafe { stats.assume_init() };
        let free = (stats.f_bavail as u64).saturating_mul(stats.f_frsize as u64);
        return Ok(Some(free));
    }
    #[allow(unreachable_code)]
    Ok(None)
}

/// Default controller download directory.
pub fn default_download_dir() -> PathBuf {
    #[cfg(target_os = "windows")]
    {
        if let Some(profile) = std::env::var_os("USERPROFILE") {
            return PathBuf::from(profile).join("Downloads").join("Aurora Desk");
        }
    }
    #[cfg(not(target_os = "windows"))]
    {
        if let Some(home) = std::env::var_os("HOME") {
            return PathBuf::from(home).join("Downloads").join("Aurora Desk");
        }
    }
    std::env::temp_dir().join("aurora-desk-downloads")
}

fn constant_time_eq(left: &[u8; 32], right: &[u8; 32]) -> bool {
    let mut diff = 0_u8;
    for (a, b) in left.iter().zip(right.iter()) {
        diff |= a ^ b;
    }
    diff == 0
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn sha(data: &[u8]) -> [u8; 32] {
        Sha256::digest(data).into()
    }

    #[test]
    fn incoming_transfer_writes_atomically_after_hash_check() {
        let dir = tempfile::tempdir().unwrap();
        let payload = b"aurora file transfer payload";
        let mut transfer = IncomingTransfer::begin(
            7,
            "report.txt",
            payload.len() as u64,
            sha(payload),
            dir.path(),
        )
        .unwrap();
        assert!(transfer.write_chunk(0, &payload[..10]).unwrap() == false);
        assert!(transfer.write_chunk(10, &payload[10..]).unwrap());
        let final_path = transfer.finish().unwrap();
        assert_eq!(std::fs::read(&final_path).unwrap(), payload);
        assert_eq!(final_path.file_name().unwrap(), "report.txt");
        let leftovers: Vec<_> = std::fs::read_dir(dir.path())
            .unwrap()
            .filter_map(|entry| entry.ok())
            .filter(|entry| {
                entry
                    .file_name()
                    .to_string_lossy()
                    .starts_with(".aurora-part-")
            })
            .collect();
        assert!(leftovers.is_empty());
    }

    #[test]
    fn incoming_transfer_rejects_traversal_and_reserved_names() {
        let dir = tempfile::tempdir().unwrap();
        for name in [
            "../escape.txt",
            "..\\escape.txt",
            "CON.txt",
            ".aurora-x",
            "",
        ] {
            assert!(
                IncomingTransfer::begin(1, name, 1, [0_u8; 32], dir.path()).is_err(),
                "name should be rejected: {name}"
            );
        }
    }

    #[test]
    fn incoming_transfer_rejects_out_of_order_and_bad_chunks() {
        let dir = tempfile::tempdir().unwrap();
        let mut transfer = IncomingTransfer::begin(2, "a.bin", 8, [0_u8; 32], dir.path()).unwrap();
        assert!(matches!(
            transfer.write_chunk(1, b"abcd"),
            Err(FileError::BadOffset { .. })
        ));
        assert!(matches!(
            transfer.write_chunk(0, &[0_u8; MAX_FILE_CHUNK + 1]),
            Err(FileError::BadChunk(_))
        ));
        assert!(matches!(
            transfer.write_chunk(0, b""),
            Err(FileError::BadChunk(0))
        ));
    }

    #[test]
    fn incoming_transfer_rejects_hash_mismatch_and_removes_temp() {
        let dir = tempfile::tempdir().unwrap();
        let payload = b"tampered";
        let mut transfer =
            IncomingTransfer::begin(3, "x.bin", payload.len() as u64, [9_u8; 32], dir.path())
                .unwrap();
        assert!(transfer.write_chunk(0, payload).unwrap());
        assert!(matches!(transfer.finish(), Err(FileError::HashMismatch)));
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);
    }

    #[test]
    fn incoming_transfer_accepts_deferred_digest_before_finish() {
        let dir = tempfile::tempdir().unwrap();
        let payload = b"lazy digest";
        let mut transfer =
            IncomingTransfer::begin(5, "lazy.bin", payload.len() as u64, [0_u8; 32], dir.path())
                .unwrap();
        assert!(transfer.write_chunk(0, payload).unwrap());
        assert!(matches!(transfer.finish(), Err(FileError::MissingDigest)));

        let mut transfer =
            IncomingTransfer::begin(6, "lazy.bin", payload.len() as u64, [0_u8; 32], dir.path())
                .unwrap();
        assert!(transfer.write_chunk(0, payload).unwrap());
        transfer.set_sha256(sha(payload)).unwrap();
        let path = transfer.finish().unwrap();
        assert_eq!(std::fs::read(path).unwrap(), payload);
    }

    #[test]
    fn incoming_transfer_enforces_quota_and_free_space_reserve() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("existing.bin"), vec![0_u8; 100]).unwrap();
        let quota = ReceivePolicy {
            max_total_bytes: Some(120),
            min_free_bytes: 0,
        };
        assert!(matches!(
            IncomingTransfer::begin_with_policy(1, "new.bin", 30, [0_u8; 32], dir.path(), quota),
            Err(FileError::QuotaExceeded { .. })
        ));

        let no_space = ReceivePolicy {
            max_total_bytes: None,
            min_free_bytes: u64::MAX,
        };
        assert!(matches!(
            IncomingTransfer::begin_with_policy(2, "new.bin", 30, [0_u8; 32], dir.path(), no_space),
            Err(FileError::InsufficientSpace { .. })
        ));
    }

    #[test]
    fn incoming_transfer_rejects_overflow_and_incomplete_finish() {
        let dir = tempfile::tempdir().unwrap();
        let mut transfer =
            IncomingTransfer::begin(4, "small.bin", 4, sha(b"abc"), dir.path()).unwrap();
        assert!(matches!(
            transfer.write_chunk(0, b"abcde"),
            Err(FileError::Overflow)
        ));
        assert!(matches!(transfer.write_chunk(0, b"ab"), Ok(false)));
        assert!(matches!(
            transfer.finish(),
            Err(FileError::Incomplete { .. })
        ));
    }

    #[test]
    fn outgoing_file_reports_metadata_and_bounded_chunks() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("payload.bin");
        let payload = vec![0x5A_u8; MAX_FILE_CHUNK + 123];
        std::fs::write(&path, &payload).unwrap();
        let mut outgoing = OutgoingFile::open(9, &path).unwrap();
        assert_eq!(outgoing.offer().name, "payload.bin");
        assert_eq!(outgoing.offer().size, payload.len() as u64);
        assert_eq!(outgoing.offer().sha256, None);
        let mut assembled = Vec::new();
        while let Some((offset, chunk)) = outgoing.next_chunk().unwrap() {
            assert_eq!(offset, assembled.len() as u64);
            assert!(chunk.len() <= MAX_FILE_CHUNK);
            assembled.extend_from_slice(&chunk);
        }
        assert_eq!(assembled, payload);
        assert_eq!(outgoing.digest(), Some(sha(&payload)));
        assert!(outgoing.next_chunk().unwrap().is_none());
    }

    #[test]
    fn outgoing_hashed_mode_reports_digest_before_transfer() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("ready.bin");
        std::fs::write(&path, b"ready").unwrap();
        let outgoing = OutgoingFile::open_hashed(3, &path).unwrap();
        assert_eq!(outgoing.offer().sha256, Some(sha(b"ready")));
        assert_eq!(outgoing.digest(), Some(sha(b"ready")));
    }

    #[test]
    fn outgoing_rejects_directories_and_missing_files() {
        let dir = tempfile::tempdir().unwrap();
        assert!(matches!(
            OutgoingFile::open(1, dir.path()),
            Err(FileError::NotRegularFile)
        ));
        assert!(matches!(
            OutgoingFile::open(1, &dir.path().join("missing.bin")),
            Err(FileError::Io(_))
        ));
    }

    #[test]
    fn shared_file_listing_skips_directories_and_honors_limit() {
        let dir = tempfile::tempdir().unwrap();
        for name in ["a.txt", "b.txt", "c.txt"] {
            let mut file = File::create(dir.path().join(name)).unwrap();
            file.write_all(b"x").unwrap();
        }
        std::fs::create_dir(dir.path().join("subdir")).unwrap();
        let files = list_shared_files(dir.path(), 2).unwrap();
        assert_eq!(files.len(), 2);
        assert!(files.iter().all(|path| path.is_file()));
    }
}
