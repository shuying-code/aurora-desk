use std::{
    collections::{HashMap, VecDeque},
    net::IpAddr,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine as _};
use rand::{rngs::OsRng, RngCore};
use sha2::{Digest, Sha256};
use subtle::ConstantTimeEq;
use zeroize::Zeroizing;

pub(crate) const SESSION_IDLE: Duration = Duration::from_secs(30 * 60);
const LOGIN_WINDOW: Duration = Duration::from_secs(5 * 60);
const LOGIN_LIMIT: usize = 8;
const MAX_SESSIONS: usize = 32;

#[derive(Clone)]
pub(crate) struct AdminAuth {
    credentials: Option<Arc<AdminCredentials>>,
    inner: Arc<Mutex<AdminState>>,
}

struct AdminCredentials {
    username: String,
    password: Zeroizing<String>,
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

impl AdminAuth {
    pub(crate) fn disabled() -> Self {
        Self {
            credentials: None,
            inner: Arc::new(Mutex::new(AdminState::default())),
        }
    }

    pub(crate) fn enabled(username: String, password: String) -> Self {
        Self {
            credentials: Some(Arc::new(AdminCredentials {
                username,
                password: Zeroizing::new(password),
            })),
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

    pub(crate) fn login(
        &self,
        username: &str,
        password: &str,
        peer_ip: IpAddr,
    ) -> Result<String, AdminLoginError> {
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
        let password_matches =
            constant_time_eq(password.as_bytes(), credentials.password.as_bytes());
        if !(username_matches & password_matches) {
            return Err(AdminLoginError::InvalidCredentials);
        }

        let mut state = self
            .inner
            .lock()
            .map_err(|_| AdminLoginError::Unavailable)?;
        state.login_attempts.remove(&peer_ip);
        Ok(create_session(&mut state, Instant::now()))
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
        let token = auth
            .login("operator", "correct horse battery staple", ip)
            .unwrap();
        assert!(auth.validate(&token));
        auth.logout(&token);
        assert!(!auth.validate(&token));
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
