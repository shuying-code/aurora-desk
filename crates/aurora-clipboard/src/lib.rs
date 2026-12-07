use std::{
    sync::mpsc::{self, RecvTimeoutError},
    thread,
    time::Duration,
};

use aurora_proto::MAX_TEXT_CLIPBOARD;
use tokio::sync::mpsc::{self as tokio_mpsc, error::TrySendError};
use tracing::{debug, warn};

const POLL_INTERVAL: Duration = Duration::from_millis(700);
const EVENT_QUEUE: usize = 4;
const COMMAND_QUEUE: usize = 4;

enum Command {
    SetText(String),
}

/// Bridges the OS clipboard to an async session.
///
/// `arboard::Clipboard` is kept on a dedicated blocking thread so Windows
/// clipboard ownership and Linux selection ownership are not tied to a
/// tokio worker that may be rescheduled at any await point.
pub struct ClipboardBridge {
    commands: Option<mpsc::SyncSender<Command>>,
    events: Option<tokio_mpsc::Receiver<String>>,
}

impl ClipboardBridge {
    pub fn start(enabled: bool) -> Self {
        #[cfg(target_os = "android")]
        {
            // Android 上 arboard 无系统剪贴板后端，且本地权限模型不允许
            // 后台轮询系统剪贴板。桥接保持"已禁用"状态：不派发、不接收。
            let _ = enabled;
            return Self {
                commands: None,
                events: None,
            };
        }
        #[cfg(not(target_os = "android"))]
        {
            if !enabled {
                return Self {
                    commands: None,
                    events: None,
                };
            }
            let (command_tx, command_rx) = mpsc::sync_channel(COMMAND_QUEUE);
            let (event_tx, event_rx) = tokio_mpsc::channel(EVENT_QUEUE);
            match thread::Builder::new()
                .name("aurora-clipboard".into())
                .spawn(move || clipboard_worker(command_rx, event_tx))
            {
                Ok(_) => Self {
                    commands: Some(command_tx),
                    events: Some(event_rx),
                },
                Err(error) => {
                    warn!(%error, "clipboard thread failed to start");
                    Self {
                        commands: None,
                        events: None,
                    }
                }
            }
        }
    }

    pub fn is_enabled(&self) -> bool {
        self.events.is_some()
    }

    pub async fn recv(&mut self) -> Option<String> {
        match self.events.as_mut() {
            Some(events) => events.recv().await,
            None => std::future::pending::<Option<String>>().await,
        }
    }

    pub fn set_text(&self, text: String) {
        if !is_syncable(&text) {
            return;
        }
        if let Some(commands) = &self.commands {
            // A remote peer can update the clipboard faster than the OS can
            // apply it. Drop the newest update instead of growing an
            // unbounded queue; the next poll will offer a fresher value.
            let _ = commands.try_send(Command::SetText(text));
        }
    }

    pub fn shutdown(&mut self) {
        self.commands = None;
        self.events = None;
    }
}

#[cfg(not(target_os = "android"))]
fn clipboard_worker(commands: mpsc::Receiver<Command>, events: tokio_mpsc::Sender<String>) {
    let mut clipboard = match arboard::Clipboard::new() {
        Ok(clipboard) => clipboard,
        Err(error) => {
            warn!(%error, "clipboard unavailable");
            return;
        }
    };
    // Treat the current clipboard as the baseline so enabling sync does not
    // immediately send a secret that was copied before the session started.
    let mut last_text = clipboard.get_text().ok().filter(|text| is_syncable(text));
    loop {
        match commands.recv_timeout(POLL_INTERVAL) {
            Ok(Command::SetText(text)) => {
                if !is_syncable(&text) {
                    continue;
                }
                match clipboard.set_text(text.clone()) {
                    Ok(()) => last_text = Some(text),
                    Err(error) => debug!(%error, "clipboard set failed"),
                }
            }
            Err(RecvTimeoutError::Timeout) => {
                let Ok(text) = clipboard.get_text() else {
                    continue;
                };
                if !is_syncable(&text) || last_text.as_deref() == Some(text.as_str()) {
                    continue;
                }
                match events.try_send(text.clone()) {
                    Ok(()) => last_text = Some(text),
                    Err(TrySendError::Full(_)) => {}
                    Err(TrySendError::Closed(_)) => return,
                }
            }
            Err(RecvTimeoutError::Disconnected) => return,
        }
    }
}

pub fn is_syncable(text: &str) -> bool {
    !text.is_empty() && text.len() <= MAX_TEXT_CLIPBOARD
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clipboard_text_limits_reject_empty_and_oversized_values() {
        assert!(!is_syncable(""));
        assert!(is_syncable("hello"));
        assert!(is_syncable(&"x".repeat(MAX_TEXT_CLIPBOARD)));
        assert!(!is_syncable(&"x".repeat(MAX_TEXT_CLIPBOARD + 1)));
    }
}
