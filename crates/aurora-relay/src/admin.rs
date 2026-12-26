use std::{
    collections::{HashMap, VecDeque},
    fs,
    net::IpAddr,
    path::PathBuf,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine as _};
use rand::{rngs::OsRng, RngCore};
use sha2::{Digest, Sha256};
use subtle::ConstantTimeEq;
pub(crate) const SESSION_IDLE: Duration = Duration::from_secs(30 * 60);
pub(crate) const DEFAULT_PASSWORD: &str = "aurora-admin";
const LOGIN_WINDOW: Duration = Duration::from_secs(5 * 60);
const LOGIN_LIMIT: usize = 8;
const MAX_SESSIONS: usize = 32;

fn hash_password(password: &str) -> [u8; 32] {
    Sha256::digest(password.as_bytes()).into()
}

#[derive(Clone)]
pub(crate) struct AdminAuth {
    credentials: Option<Arc<AdminCredentials>>,
    config_path: Option<PathBuf>,
    inner: Arc<Mutex<AdminState>>,
}

struct AdminCredentials {
    username: String,
    inner: Mutex<AdminCredentialInner>,
}

struct AdminCredentialInner {
    password_hash: [u8; 32],
    password_change_required: bool,
}

#[derive(Default)]
struct AdminState {
    sessions: HashMap<[u8; 32], Instant>,
    login_attempts: HashMap<IpAddr, VecDeque<Instant>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum AdminLoginError {
    Disabled,
    InvalidCredentials,
    RateLimited,
    Unavailable,
}

#[derive(Debug, PartialEq)]
pub(crate) struct LoginResult {
    pub token: String,
    pub password_change_required: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ChangePasswordError {
    InvalidOldPassword,
    InvalidNewPassword,
    Unavailable,
    IoError,
}

impl AdminAuth {
    #[cfg(test)]
    pub(crate) fn disabled() -> Self {
        Self {
            credentials: None,
            config_path: None,
            inner: Arc::new(Mutex::new(AdminState::default())),
        }
    }

    pub(crate) fn enabled(username: String, password: String) -> Self {
        Self {
            credentials: Some(Arc::new(AdminCredentials {
                username,
                inner: Mutex::new(AdminCredentialInner {
                    password_hash: hash_password(&password),
                    password_change_required: false,
                }),
            })),
            config_path: None,
            inner: Arc::new(Mutex::new(AdminState::default())),
        }
    }

    pub(crate) fn with_default_password(username: String, config_path: PathBuf) -> Self {
        Self {
            credentials: Some(Arc::new(AdminCredentials {
                username,
                inner: Mutex::new(AdminCredentialInner {
                    password_hash: hash_password(DEFAULT_PASSWORD),
                    password_change_required: true,
                }),
            })),
            config_path: Some(config_path),
            inner: Arc::new(Mutex::new(AdminState::default())),
        }
    }

    pub(crate) fn with_persisted_hash(
        username: String,
        config_path: PathBuf,
        hash: [u8; 32],
    ) -> Self {
        Self {
            credentials: Some(Arc::new(AdminCredentials {
                username,
                inner: Mutex::new(AdminCredentialInner {
                    password_hash: hash,
                    password_change_required: false,
                }),
            })),
            config_path: Some(config_path),
            inner: Arc::new(Mutex::new(AdminState::default())),
        }
    }

    pub(crate) fn is_enabled(&self) -> bool {
        self.credentials.is_some()
    }

    pub(crate) fn username(&self) -> Option<&str> {
        self.credentials
            .as_ref()
            .map(|credentials| credentials.username.as_str())
    }

    pub(crate) fn password_change_required(&self) -> bool {
        self.credentials
            .as_ref()
            .and_then(|c| c.inner.lock().ok())
            .is_some_and(|inner| inner.password_change_required)
    }

    pub(crate) fn login(
        &self,
        username: &str,
        password: &str,
        peer_ip: IpAddr,
    ) -> Result<LoginResult, AdminLoginError> {
        let Some(credentials) = self.credentials.as_ref() else {
            return Err(AdminLoginError::Disabled);
        };
        {
            let mut state = self
                .inner
                .lock()
                .map_err(|_| AdminLoginError::Unavailable)?;
            let now = Instant::now();
            prune_state(&mut state, now);
            let attempts = state.login_attempts.entry(peer_ip).or_default();
            if attempts.len() >= LOGIN_LIMIT {
                return Err(AdminLoginError::RateLimited);
            }
            attempts.push_back(now);
        }

        let username_matches =
            constant_time_eq(username.as_bytes(), credentials.username.as_bytes());
        let provided_hash = hash_password(password);
        let password_matches = {
            let inner = credentials
                .inner
                .lock()
                .map_err(|_| AdminLoginError::Unavailable)?;
            constant_time_eq(&provided_hash, &inner.password_hash)
        };
        if !(username_matches & password_matches) {
            return Err(AdminLoginError::InvalidCredentials);
        }

        let mut state = self
            .inner
            .lock()
            .map_err(|_| AdminLoginError::Unavailable)?;
        state.login_attempts.remove(&peer_ip);
        let password_change_required = credentials
            .inner
            .lock()
            .map_err(|_| AdminLoginError::Unavailable)?
            .password_change_required;
        Ok(LoginResult {
            token: create_session(&mut state, Instant::now()),
            password_change_required,
        })
    }

    pub(crate) fn change_password(
        &self,
        old_password: &str,
        new_password: &str,
    ) -> Result<(), ChangePasswordError> {
        let Some(credentials) = self.credentials.as_ref() else {
            return Err(ChangePasswordError::Unavailable);
        };
        let new_len = new_password.chars().count();
        if !(12..=128).contains(&new_len) {
            return Err(ChangePasswordError::InvalidNewPassword);
        }
        let old_hash = hash_password(old_password);
        let new_hash = hash_password(new_password);

        let mut inner = credentials
            .inner
            .lock()
            .map_err(|_| ChangePasswordError::Unavailable)?;

        if !constant_time_eq(&old_hash, &inner.password_hash) {
            return Err(ChangePasswordError::InvalidOldPassword);
        }

        // Persist the new hash to the config file
        if let Some(config_path) = &self.config_path {
            let encoded = URL_SAFE_NO_PAD.encode(new_hash);
            fs::write(config_path, format!("{encoded}\n"))
                .map_err(|_| ChangePasswordError::IoError)?;
        }

        inner.password_hash = new_hash;
        inner.password_change_required = false;
        Ok(())
    }

    pub(crate) fn validate(&self, token: &str) -> bool {
        let key = token_key(token);
        let Ok(mut state) = self.inner.lock() else {
            return false;
        };
        let now = Instant::now();
        prune_sessions(&mut state, now);
        let Some(last_seen) = state.sessions.get_mut(&key) else {
            return false;
        };
        *last_seen = now;
        true
    }

    pub(crate) fn logout(&self, token: &str) {
        let key = token_key(token);
        if let Ok(mut state) = self.inner.lock() {
            state.sessions.remove(&key);
        }
    }
}

/// Persist a password hash to the config file.
#[cfg(test)]
pub(crate) fn save_password_hash(path: &PathBuf, hash: &[u8; 32]) -> std::io::Result<()> {
    let encoded = URL_SAFE_NO_PAD.encode(hash);
    fs::write(path, format!("{encoded}\n"))
}

/// Load a persisted password hash from the config file.
/// Returns `None` if the file does not exist or cannot be parsed.
pub(crate) fn load_password_hash(path: &PathBuf) -> Option<[u8; 32]> {
    let content = fs::read_to_string(path).ok()?;
    let encoded = content.trim();
    if encoded.is_empty() {
        return None;
    }
    let bytes = URL_SAFE_NO_PAD.decode(encoded).ok()?;
    if bytes.len() != 32 {
        return None;
    }
    let mut hash = [0u8; 32];
    hash.copy_from_slice(&bytes);
    Some(hash)
}

/// Resolve the config file path for admin password persistence.
/// Checks `AURORA_ADMIN_CONFIG` env var first, then falls back to
/// `admin-password.hash` alongside the binary, then CWD.
pub(crate) fn resolve_config_path() -> PathBuf {
    if let Ok(path) = std::env::var("AURORA_ADMIN_CONFIG") {
        let path = path.trim();
        if !path.is_empty() {
            return PathBuf::from(path);
        }
    }
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            return dir.join("admin-password.hash");
        }
    }
    PathBuf::from("admin-password.hash")
}

fn create_session(state: &mut AdminState, now: Instant) -> String {
    prune_sessions(state, now);
    if state.sessions.len() >= MAX_SESSIONS {
        if let Some(oldest) = state
            .sessions
            .iter()
            .min_by_key(|(_, last_seen)| **last_seen)
            .map(|(key, _)| *key)
        {
            state.sessions.remove(&oldest);
        }
    }

    let mut bytes = [0_u8; 32];
    OsRng.fill_bytes(&mut bytes);
    let token = URL_SAFE_NO_PAD.encode(bytes);
    state.sessions.insert(token_key(&token), now);
    token
}

fn token_key(token: &str) -> [u8; 32] {
    Sha256::digest(token.as_bytes()).into()
}

fn constant_time_eq(left: &[u8], right: &[u8]) -> bool {
    if left.len() != right.len() {
        return false;
    }
    left.ct_eq(right).into()
}

fn prune_state(state: &mut AdminState, now: Instant) {
    prune_sessions(state, now);
    state.login_attempts.retain(|_, attempts| {
        while attempts
            .front()
            .is_some_and(|attempt| now.duration_since(*attempt) >= LOGIN_WINDOW)
        {
            attempts.pop_front();
        }
        !attempts.is_empty()
    });
}

fn prune_sessions(state: &mut AdminState, now: Instant) {
    state
        .sessions
        .retain(|_, last_seen| now.duration_since(*last_seen) < SESSION_IDLE);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn auth() -> AdminAuth {
        AdminAuth::enabled("operator".into(), "correct horse battery staple".into())
    }

    #[test]
    fn valid_login_creates_a_sliding_session() {
        let auth = auth();
        let ip = "127.0.0.1".parse().unwrap();
        let result = auth
            .login("operator", "correct horse battery staple", ip)
            .unwrap();
        assert!(!result.password_change_required);
        assert!(auth.validate(&result.token));
        auth.logout(&result.token);
        assert!(!auth.validate(&result.token));
    }

    #[test]
    fn invalid_credentials_are_rate_limited_per_ip() {
        let auth = auth();
        let ip = "127.0.0.1".parse().unwrap();
        for _ in 0..LOGIN_LIMIT {
            assert_eq!(
                auth.login("operator", "wrong password value", ip),
                Err(AdminLoginError::InvalidCredentials)
            );
        }
        assert_eq!(
            auth.login("operator", "correct horse battery staple", ip),
            Err(AdminLoginError::RateLimited)
        );
        assert_eq!(
            auth.login(
                "operator",
                "correct horse battery staple",
                "127.0.0.2".parse().unwrap()
            )
            .is_ok(),
            true
        );
    }

    #[test]
    fn default_password_flags_change_required() {
        let tmp = std::env::temp_dir().join("aurora-test-default.hash");
        let _ = fs::remove_file(&tmp);
        let auth = AdminAuth::with_default_password("admin".into(), tmp.clone());
        let ip = "127.0.0.1".parse().unwrap();
        let result = auth
            .login("admin", DEFAULT_PASSWORD, ip)
            .unwrap();
        assert!(result.password_change_required);
        let _ = fs::remove_file(&tmp);
    }

    #[test]
    fn change_password_updates_hash_and_persists() {
        let tmp = std::env::temp_dir().join("aurora-test-change.hash");
        let _ = fs::remove_file(&tmp);
        let auth = AdminAuth::with_default_password("admin".into(), tmp.clone());
        // Change from default to new password
        assert!(auth
            .change_password(DEFAULT_PASSWORD, "new-secure-password-123")
            .is_ok());
        // Old password no longer works
        let ip = "127.0.0.1".parse().unwrap();
        assert_eq!(
            auth.login("admin", DEFAULT_PASSWORD, ip),
            Err(AdminLoginError::InvalidCredentials)
        );
        // New password works and does not require change
        let result = auth
            .login("admin", "new-secure-password-123", ip)
            .unwrap();
        assert!(!result.password_change_required);
        // File was persisted
        assert!(tmp.exists());
        let loaded = load_password_hash(&tmp);
        assert!(loaded.is_some());
        let _ = fs::remove_file(&tmp);
    }

    #[test]
    fn change_password_rejects_short_new_password() {
        let auth = AdminAuth::with_default_password("admin".into(), PathBuf::from("nonexistent.hash"));
        assert_eq!(
            auth.change_password(DEFAULT_PASSWORD, "short"),
            Err(ChangePasswordError::InvalidNewPassword)
        );
    }

    #[test]
    fn change_password_rejects_wrong_old_password() {
        let auth = AdminAuth::with_default_password("admin".into(), PathBuf::from("nonexistent.hash"));
        assert_eq!(
            auth.change_password("wrong-old-password", "new-secure-password-123"),
            Err(ChangePasswordError::InvalidOldPassword)
        );
    }

    #[test]
    fn load_save_password_hash_roundtrip() {
        let tmp = std::env::temp_dir().join("aurora-test-roundtrip.hash");
        let _ = fs::remove_file(&tmp);
        let hash = hash_password("test-password-123");
        save_password_hash(&tmp, &hash).unwrap();
        let loaded = load_password_hash(&tmp).unwrap();
        assert_eq!(hash, loaded);
        let _ = fs::remove_file(&tmp);
    }

    #[test]
    fn load_password_hash_returns_none_for_missing_file() {
        assert!(load_password_hash(&PathBuf::from("nonexistent-file-xyz.hash")).is_none());
    }

    #[test]
    fn disabled_admin_rejects_login() {
        assert_eq!(
            AdminAuth::disabled().login(
                "admin",
                "correct horse battery staple",
                "127.0.0.1".parse().unwrap()
            ),
            Err(AdminLoginError::Disabled)
        );
    }
}
