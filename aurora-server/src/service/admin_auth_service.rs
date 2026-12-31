//! 管理员认证、会话与改密服务（对应 Java 工程中的 `service` 业务层）。

use std::{ // 引入模块 std::
    collections::{HashMap, VecDeque}, // 字段/参数 collections
    fs, // 传入或列举 fs
    net::IpAddr, // 字段/参数 net
    path::PathBuf, // 字段/参数 path
    sync::{Arc, Mutex}, // 字段/参数 sync
    time::{Duration, Instant}, // 字段/参数 time
}; // 结束代码块

use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine as _}; // 引入模块 base64::
use rand::{rngs::OsRng, RngCore}; // 引入模块 rand::
use sha2::{Digest, Sha256}; // 引入模块 sha2::
use subtle::ConstantTimeEq; // 引入模块 subtle::ConstantTimeEq
pub(crate) const SESSION_IDLE: Duration = Duration::from_secs(30 * 60); // 定义常量 SESSION_IDLE
pub(crate) const DEFAULT_PASSWORD: &str = "admin"; // 定义常量 DEFAULT_PASSWORD
const LOGIN_WINDOW: Duration = Duration::from_secs(5 * 60); // 定义常量 LOGIN_WINDOW
const LOGIN_LIMIT: usize = 8; // 定义常量 LOGIN_LIMIT
const MAX_SESSIONS: usize = 32; // 定义常量 MAX_SESSIONS

fn hash_password(password: &str) -> [u8; 32] { // 定义函数 hash_password
    Sha256::digest(password.as_bytes()).into() // 执行语句
} // 结束代码块

#[derive(Clone)] // 派生常用特征实现
pub(crate) struct AdminAuth { // 定义结构体 AdminAuth
    credentials: Option<Arc<AdminCredentials>>, // 字段/参数 credentials
    config_path: Option<PathBuf>, // 字段/参数 config_path
    inner: Arc<Mutex<AdminState>>, // 字段/参数 inner
} // 结束代码块

struct AdminCredentials { // 定义结构体 AdminCredentials
    username: String, // 字段/参数 username
    inner: Mutex<AdminCredentialInner>, // 字段/参数 inner
} // 结束代码块

struct AdminCredentialInner { // 定义结构体 AdminCredentialInner
    password_hash: [u8; 32], // 字段/参数 password_hash
    password_change_required: bool, // 字段/参数 password_change_required
} // 结束代码块

#[derive(Default)] // 派生常用特征实现
struct AdminState { // 定义结构体 AdminState
    sessions: HashMap<[u8; 32], Instant>, // 字段/参数 sessions
    login_attempts: HashMap<IpAddr, VecDeque<Instant>>, // 字段/参数 login_attempts
} // 结束代码块

#[derive(Debug, Clone, Copy, PartialEq, Eq)] // 派生常用特征实现
pub(crate) enum AdminLoginError { // 定义枚举 AdminLoginError
    Disabled, // 构造或分支 Disabled
    InvalidCredentials, // 构造或分支 InvalidCredentials
    RateLimited, // 构造或分支 RateLimited
    Unavailable, // 构造或分支 Unavailable
} // 结束代码块

#[derive(Debug, PartialEq)] // 派生常用特征实现
pub(crate) struct LoginResult { // 定义结构体 LoginResult
    pub token: String, // 字段/参数 token
    pub password_change_required: bool, // 字段/参数 password_change_required
} // 结束代码块

#[derive(Debug, Clone, Copy, PartialEq, Eq)] // 派生常用特征实现
pub(crate) enum ChangePasswordError { // 定义枚举 ChangePasswordError
    InvalidOldPassword, // 构造或分支 InvalidOldPassword
    InvalidNewPassword, // 构造或分支 InvalidNewPassword
    Unavailable, // 构造或分支 Unavailable
    IoError, // 构造或分支 IoError
} // 结束代码块

impl AdminAuth { // 实现方法或特征
    #[cfg(test)] // 仅测试环境编译
    pub(crate) fn disabled() -> Self { // 定义公开函数 disabled
        Self { // 构造或分支 Self
            credentials: None, // 字段/参数 credentials
            config_path: None, // 字段/参数 config_path
            inner: Arc::new(Mutex::new(AdminState::default())), // 字段/参数 inner
        } // 结束代码块
    } // 结束代码块

    pub(crate) fn enabled(username: String, password: String) -> Self { // 定义公开函数 enabled
        Self { // 构造或分支 Self
            credentials: Some(Arc::new(AdminCredentials { // 字段/参数 credentials
                username, // 传入或列举 username
                inner: Mutex::new(AdminCredentialInner { // 字段/参数 inner
                    password_hash: hash_password(&password), // 字段/参数 password_hash
                    password_change_required: false, // 字段/参数 password_change_required
                }), // 执行语句
            })), // 执行语句
            config_path: None, // 字段/参数 config_path
            inner: Arc::new(Mutex::new(AdminState::default())), // 字段/参数 inner
        } // 结束代码块
    } // 结束代码块

    pub(crate) fn with_default_password(username: String, config_path: PathBuf) -> Self { // 定义公开函数 with_default_password
        Self { // 构造或分支 Self
            credentials: Some(Arc::new(AdminCredentials { // 字段/参数 credentials
                username, // 传入或列举 username
                inner: Mutex::new(AdminCredentialInner { // 字段/参数 inner
                    password_hash: hash_password(DEFAULT_PASSWORD), // 字段/参数 password_hash
                    password_change_required: true, // 字段/参数 password_change_required
                }), // 执行语句
            })), // 执行语句
            config_path: Some(config_path), // 字段/参数 config_path
            inner: Arc::new(Mutex::new(AdminState::default())), // 字段/参数 inner
        } // 结束代码块
    } // 结束代码块

    pub(crate) fn with_persisted_hash( // 定义公开函数 with_persisted_hash
        username: String, // 字段/参数 username
        config_path: PathBuf, // 字段/参数 config_path
        hash: [u8; 32], // 字段/参数 hash
    ) -> Self { // 执行语句
        Self { // 构造或分支 Self
            credentials: Some(Arc::new(AdminCredentials { // 字段/参数 credentials
                username, // 传入或列举 username
                inner: Mutex::new(AdminCredentialInner { // 字段/参数 inner
                    password_hash: hash, // 字段/参数 password_hash
                    password_change_required: false, // 字段/参数 password_change_required
                }), // 执行语句
            })), // 执行语句
            config_path: Some(config_path), // 字段/参数 config_path
            inner: Arc::new(Mutex::new(AdminState::default())), // 字段/参数 inner
        } // 结束代码块
    } // 结束代码块

    pub(crate) fn is_enabled(&self) -> bool { // 定义公开函数 is_enabled
        self.credentials.is_some() // 执行语句
    } // 结束代码块

    pub(crate) fn username(&self) -> Option<&str> { // 定义公开函数 username
        self.credentials // 执行语句
            .as_ref() // 调用方法 as_ref
            .map(|credentials| credentials.username.as_str()) // 映射转换值
    } // 结束代码块

    pub(crate) fn password_change_required(&self) -> bool { // 定义公开函数 password_change_required
        self.credentials // 执行语句
            .as_ref() // 调用方法 as_ref
            .and_then(|c| c.inner.lock().ok()) // 映射转换值
            .is_some_and(|inner| inner.password_change_required) // 调用方法 is_some_and
    } // 结束代码块

    pub(crate) fn login( // 定义公开函数 login
        &self, // 执行语句
        username: &str, // 字段/参数 username
        password: &str, // 字段/参数 password
        peer_ip: IpAddr, // 字段/参数 peer_ip
    ) -> Result<LoginResult, AdminLoginError> { // 执行语句
        let Some(credentials) = self.credentials.as_ref() else { // 绑定变量 Some
            return Err(AdminLoginError::Disabled); // 返回结果
        }; // 结束代码块
        { // 开始代码块
            let mut state = self // 声明可变变量 state
                .inner // 调用方法 inner
                .lock() // 调用方法 lock
                .map_err(|_| AdminLoginError::Unavailable)?; // 错误处理与转换
            let now = Instant::now(); // 绑定变量 now
            prune_state(&mut state, now); // 调用 prune_state
            let attempts = state.login_attempts.entry(peer_ip).or_default(); // 绑定变量 attempts
            if attempts.len() >= LOGIN_LIMIT { // 条件判断
                return Err(AdminLoginError::RateLimited); // 返回结果
            } // 结束代码块
            attempts.push_back(now); // 执行语句
        } // 结束代码块

        let username_matches = // 绑定变量 username_matches
            constant_time_eq(username.as_bytes(), credentials.username.as_bytes()); // 调用 constant_time_eq
        let provided_hash = hash_password(password); // 绑定变量 provided_hash
        let password_matches = { // 绑定变量 password_matches
            let inner = credentials // 绑定变量 inner
                .inner // 调用方法 inner
                .lock() // 调用方法 lock
                .map_err(|_| AdminLoginError::Unavailable)?; // 错误处理与转换
            constant_time_eq(&provided_hash, &inner.password_hash) // 调用 constant_time_eq
        }; // 结束代码块
        if !(username_matches & password_matches) { // 条件判断
            return Err(AdminLoginError::InvalidCredentials); // 返回结果
        } // 结束代码块

        let mut state = self // 声明可变变量 state
            .inner // 调用方法 inner
            .lock() // 调用方法 lock
            .map_err(|_| AdminLoginError::Unavailable)?; // 错误处理与转换
        state.login_attempts.remove(&peer_ip); // 执行语句
        let password_change_required = credentials // 绑定变量 password_change_required
            .inner // 调用方法 inner
            .lock() // 调用方法 lock
            .map_err(|_| AdminLoginError::Unavailable)? // 错误处理与转换
            .password_change_required; // 调用方法 password_change_required
        Ok(LoginResult { // 返回成功结果
            token: create_session(&mut state, Instant::now()), // 字段/参数 token
            password_change_required, // 传入或列举 password_change_required
        }) // 结束代码块
    } // 结束代码块

    pub(crate) fn change_password( // 定义公开函数 change_password
        &self, // 执行语句
        old_password: &str, // 字段/参数 old_password
        new_password: &str, // 字段/参数 new_password
    ) -> Result<(), ChangePasswordError> { // 执行语句
        let Some(credentials) = self.credentials.as_ref() else { // 绑定变量 Some
            return Err(ChangePasswordError::Unavailable); // 返回结果
        }; // 结束代码块
        let new_len = new_password.chars().count(); // 绑定变量 new_len
        if !(1..=128).contains(&new_len) { // 条件判断
            return Err(ChangePasswordError::InvalidNewPassword); // 返回结果
        } // 结束代码块
        let old_hash = hash_password(old_password); // 绑定变量 old_hash
        let new_hash = hash_password(new_password); // 绑定变量 new_hash

        let mut inner = credentials // 声明可变变量 inner
            .inner // 调用方法 inner
            .lock() // 调用方法 lock
            .map_err(|_| ChangePasswordError::Unavailable)?; // 错误处理与转换

        if !constant_time_eq(&old_hash, &inner.password_hash) { // 条件判断
            return Err(ChangePasswordError::InvalidOldPassword); // 返回结果
        } // 结束代码块

        // 将新哈希持久化到配置文件
        if let Some(config_path) = &self.config_path { // 模式匹配条件分支
            let encoded = URL_SAFE_NO_PAD.encode(new_hash); // 绑定变量 encoded
            fs::write(config_path, format!("{encoded}\n")) // 字段/参数 fs
                .map_err(|_| ChangePasswordError::IoError)?; // 错误处理与转换
        } // 结束代码块

        inner.password_hash = new_hash; // 赋值 inner.password_hash
        inner.password_change_required = false; // 赋值 inner.password_change...
        Ok(()) // 返回成功结果
    } // 结束代码块

    pub(crate) fn validate(&self, token: &str) -> bool { // 定义公开函数 validate
        let key = token_key(token); // 绑定变量 key
        let Ok(mut state) = self.inner.lock() else { // 绑定变量 Ok
            return false; // 返回结果
        }; // 结束代码块
        let now = Instant::now(); // 绑定变量 now
        prune_sessions(&mut state, now); // 调用 prune_sessions
        let Some(last_seen) = state.sessions.get_mut(&key) else { // 绑定变量 Some
            return false; // 返回结果
        }; // 结束代码块
        *last_seen = now; // 赋值 *last_seen
        true // 布尔常量值
    } // 结束代码块

    pub(crate) fn logout(&self, token: &str) { // 定义公开函数 logout
        let key = token_key(token); // 绑定变量 key
        if let Ok(mut state) = self.inner.lock() { // 模式匹配条件分支
            state.sessions.remove(&key); // 执行语句
        } // 结束代码块
    } // 结束代码块
} // 结束代码块

/// 将密码哈希持久化到配置文件。
#[cfg(test)] // 仅测试环境编译
pub(crate) fn save_password_hash(path: &PathBuf, hash: &[u8; 32]) -> std::io::Result<()> { // 定义公开函数 save_password_hash
    let encoded = URL_SAFE_NO_PAD.encode(hash); // 绑定变量 encoded
    fs::write(path, format!("{encoded}\n")) // 字段/参数 fs
} // 结束代码块

/// 从配置文件加载持久化的密码哈希。
/// 若文件不存在或无法解析，则返回 `None`。
pub(crate) fn load_password_hash(path: &PathBuf) -> Option<[u8; 32]> { // 定义公开函数 load_password_hash
    let content = fs::read_to_string(path).ok()?; // 绑定变量 content
    let encoded = content.trim(); // 绑定变量 encoded
    if encoded.is_empty() { // 条件判断
        return None; // 返回结果
    } // 结束代码块
    let bytes = URL_SAFE_NO_PAD.decode(encoded).ok()?; // 绑定变量 bytes
    if bytes.len() != 32 { // 条件判断
        return None; // 返回结果
    } // 结束代码块
    let mut hash = [0u8; 32]; // 声明可变变量 hash
    hash.copy_from_slice(&bytes); // 执行语句
    Some(hash) // 构造有值选项
} // 结束代码块

/// 解析管理员密码持久化配置文件的路径。
/// 优先检查 `AURORA_ADMIN_CONFIG` 环境变量，其次回退到可执行文件同级目录的
/// `admin-password.hash`，最后回退到当前工作目录（CWD）。
pub(crate) fn resolve_config_path() -> PathBuf { // 定义公开函数 resolve_config_path
    if let Ok(path) = std::env::var("AURORA_ADMIN_CONFIG") { // 模式匹配条件分支
        let path = path.trim(); // 绑定变量 path
        if !path.is_empty() { // 条件判断
            return PathBuf::from(path); // 返回结果
        } // 结束代码块
    } // 结束代码块
    if let Ok(exe) = std::env::current_exe() { // 模式匹配条件分支
        if let Some(dir) = exe.parent() { // 模式匹配条件分支
            return dir.join("admin-password.hash"); // 返回结果
        } // 结束代码块
    } // 结束代码块
    PathBuf::from("admin-password.hash") // 执行语句
} // 结束代码块

fn create_session(state: &mut AdminState, now: Instant) -> String { // 定义函数 create_session
    prune_sessions(state, now); // 调用 prune_sessions
    if state.sessions.len() >= MAX_SESSIONS { // 条件判断
        if let Some(oldest) = state // 模式匹配条件分支
            .sessions // 调用方法 sessions
            .iter() // 调用方法 iter
            .min_by_key(|(_, last_seen)| **last_seen) // 调用方法 min_by_key
            .map(|(key, _)| *key) // 映射转换值
        { // 开始代码块
            state.sessions.remove(&oldest); // 执行语句
        } // 结束代码块
    } // 结束代码块

    let mut bytes = [0_u8; 32]; // 声明可变变量 bytes
    OsRng.fill_bytes(&mut bytes); // 执行语句
    let token = URL_SAFE_NO_PAD.encode(bytes); // 绑定变量 token
    state.sessions.insert(token_key(&token), now); // 执行语句
    token // 执行语句
} // 结束代码块

fn token_key(token: &str) -> [u8; 32] { // 定义函数 token_key
    Sha256::digest(token.as_bytes()).into() // 执行语句
} // 结束代码块

fn constant_time_eq(left: &[u8], right: &[u8]) -> bool { // 定义函数 constant_time_eq
    if left.len() != right.len() { // 条件判断
        return false; // 返回结果
    } // 结束代码块
    left.ct_eq(right).into() // 执行语句
} // 结束代码块

fn prune_state(state: &mut AdminState, now: Instant) { // 定义函数 prune_state
    prune_sessions(state, now); // 调用 prune_sessions
    state.login_attempts.retain(|_, attempts| { // 执行语句
        while attempts // 条件循环
            .front() // 调用方法 front
            .is_some_and(|attempt| now.duration_since(*attempt) >= LOGIN_WINDOW) // 调用方法 is_some_and
        { // 开始代码块
            attempts.pop_front(); // 执行语句
        } // 结束代码块
        !attempts.is_empty() // 执行语句
    }); // 结束代码块
} // 结束代码块

fn prune_sessions(state: &mut AdminState, now: Instant) { // 定义函数 prune_sessions
    state // 执行语句
        .sessions // 调用方法 sessions
        .retain(|_, last_seen| now.duration_since(*last_seen) < SESSION_IDLE); // 调用方法 retain
} // 结束代码块

#[cfg(test)] // 仅测试环境编译
mod tests { // 声明子模块 tests
    use super::*; // 引入模块 super::*

    fn auth() -> AdminAuth { // 定义函数 auth
        AdminAuth::enabled("operator".into(), "correct horse battery staple".into()) // 执行语句
    } // 结束代码块

    #[test] // 单元测试用例标记
    fn valid_login_creates_a_sliding_session() { // 定义函数 valid_login_creates_a_sliding_session
        let auth = auth(); // 绑定变量 auth
        let ip = "127.0.0.1".parse().unwrap(); // 绑定变量 ip
        let result = auth // 绑定变量 result
            .login("operator", "correct horse battery staple", ip) // 调用方法 login
            .unwrap(); // 提取结果值
        assert!(!result.password_change_required); // 断言校验结果
        assert!(auth.validate(&result.token)); // 断言校验结果
        auth.logout(&result.token); // 执行语句
        assert!(!auth.validate(&result.token)); // 断言校验结果
    } // 结束代码块

    #[test] // 单元测试用例标记
    fn invalid_credentials_are_rate_limited_per_ip() { // 定义函数 invalid_credentials_are_rate_limited_per_ip
        let auth = auth(); // 绑定变量 auth
        let ip = "127.0.0.1".parse().unwrap(); // 绑定变量 ip
        for _ in 0..LOGIN_LIMIT { // 遍历循环
            assert_eq!( // 断言校验结果
                auth.login("operator", "wrong password value", ip), // 执行语句
                Err(AdminLoginError::InvalidCredentials) // 返回错误结果
            ); // 执行语句
        } // 结束代码块
        assert_eq!( // 断言校验结果
            auth.login("operator", "correct horse battery staple", ip), // 执行语句
            Err(AdminLoginError::RateLimited) // 返回错误结果
        ); // 执行语句
        assert_eq!( // 断言校验结果
            auth.login( // 执行语句
                "operator", // 执行语句
                "correct horse battery staple", // 执行语句
                "127.0.0.2".parse().unwrap() // 执行语句
            ) // 结束代码块
            .is_ok(), // 调用方法 is_ok
            true // 布尔常量值
        ); // 执行语句
    } // 结束代码块

    #[test] // 单元测试用例标记
    fn default_password_flags_change_required() { // 定义函数 default_password_flags_change_required
        let tmp = std::env::temp_dir().join("aurora-test-default.hash"); // 绑定变量 tmp
        let _ = fs::remove_file(&tmp); // 绑定变量 _
        let auth = AdminAuth::with_default_password("admin".into(), tmp.clone()); // 绑定变量 auth
        let ip = "127.0.0.1".parse().unwrap(); // 绑定变量 ip
        let result = auth // 绑定变量 result
            .login("admin", DEFAULT_PASSWORD, ip) // 调用方法 login
            .unwrap(); // 提取结果值
        assert!(result.password_change_required); // 断言校验结果
        let _ = fs::remove_file(&tmp); // 绑定变量 _
    } // 结束代码块

    #[test] // 单元测试用例标记
    fn change_password_updates_hash_and_persists() { // 定义函数 change_password_updates_hash_and_persists
        let tmp = std::env::temp_dir().join("aurora-test-change.hash"); // 绑定变量 tmp
        let _ = fs::remove_file(&tmp); // 绑定变量 _
        let auth = AdminAuth::with_default_password("admin".into(), tmp.clone()); // 绑定变量 auth
        // 从默认密码修改为新密码
        assert!(auth // 断言校验结果
            .change_password(DEFAULT_PASSWORD, "new-secure-password-123") // 调用方法 change_password
            .is_ok()); // 调用方法 is_ok
        // 旧密码不再有效
        let ip = "127.0.0.1".parse().unwrap(); // 绑定变量 ip
        assert_eq!( // 断言校验结果
            auth.login("admin", DEFAULT_PASSWORD, ip), // 执行语句
            Err(AdminLoginError::InvalidCredentials) // 返回错误结果
        ); // 执行语句
        // 新密码可用且不再要求修改密码
        let result = auth // 绑定变量 result
            .login("admin", "new-secure-password-123", ip) // 调用方法 login
            .unwrap(); // 提取结果值
        assert!(!result.password_change_required); // 断言校验结果
        // 文件已持久化
        assert!(tmp.exists()); // 断言校验结果
        let loaded = load_password_hash(&tmp); // 绑定变量 loaded
        assert!(loaded.is_some()); // 断言校验结果
        let _ = fs::remove_file(&tmp); // 绑定变量 _
    } // 结束代码块

    #[test] // 单元测试用例标记
    fn change_password_rejects_empty_new_password() { // 定义函数 change_password_rejects_empty_new_password
        let auth = AdminAuth::with_default_password("admin".into(), PathBuf::from("nonexistent.hash")); // 绑定变量 auth
        assert_eq!( // 断言校验结果
            auth.change_password(DEFAULT_PASSWORD, ""), // 执行语句
            Err(ChangePasswordError::InvalidNewPassword) // 返回错误结果
        ); // 执行语句
    } // 结束代码块

    #[test] // 单元测试用例标记
    fn change_password_rejects_wrong_old_password() { // 定义函数 change_password_rejects_wrong_old_password
        let auth = AdminAuth::with_default_password("admin".into(), PathBuf::from("nonexistent.hash")); // 绑定变量 auth
        assert_eq!( // 断言校验结果
            auth.change_password("wrong-old-password", "new-secure-password-123"), // 执行语句
            Err(ChangePasswordError::InvalidOldPassword) // 返回错误结果
        ); // 执行语句
    } // 结束代码块

    #[test] // 单元测试用例标记
    fn load_save_password_hash_roundtrip() { // 定义函数 load_save_password_hash_roundtrip
        let tmp = std::env::temp_dir().join("aurora-test-roundtrip.hash"); // 绑定变量 tmp
        let _ = fs::remove_file(&tmp); // 绑定变量 _
        let hash = hash_password("test-password-123"); // 绑定变量 hash
        save_password_hash(&tmp, &hash).unwrap(); // 调用 save_password_hash
        let loaded = load_password_hash(&tmp).unwrap(); // 绑定变量 loaded
        assert_eq!(hash, loaded); // 断言校验结果
        let _ = fs::remove_file(&tmp); // 绑定变量 _
    } // 结束代码块

    #[test] // 单元测试用例标记
    fn load_password_hash_returns_none_for_missing_file() { // 定义函数 load_password_hash_returns_none_for_missing_file
        assert!(load_password_hash(&PathBuf::from("nonexistent-file-xyz.hash")).is_none()); // 断言校验结果
    } // 结束代码块

    #[test] // 单元测试用例标记
    fn disabled_admin_rejects_login() { // 定义函数 disabled_admin_rejects_login
        assert_eq!( // 断言校验结果
            AdminAuth::disabled().login( // 执行语句
                "admin", // 执行语句
                "correct horse battery staple", // 执行语句
                "127.0.0.1".parse().unwrap() // 执行语句
            ), // 结束代码块
            Err(AdminLoginError::Disabled) // 返回错误结果
        ); // 执行语句
    } // 结束代码块
} // 结束代码块
