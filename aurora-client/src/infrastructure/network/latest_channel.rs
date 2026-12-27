//! 最新值覆盖异步通道（对应 Java 工程中的 `infrastructure.network` 层）。
//!
//! 仅保留单个待消费项的通道，适用于新媒体数据可覆盖旧数据的场景。

use std::sync::{Arc, Mutex};

use tokio::sync::mpsc::{self, error::TryRecvError};

pub struct Sender<T> {
    slot: Arc<Mutex<Option<T>>>,
    wake: mpsc::Sender<()>,
}

pub struct Receiver<T> {
    slot: Arc<Mutex<Option<T>>>,
    wake: mpsc::Receiver<()>,
}

pub fn channel<T>() -> (Sender<T>, Receiver<T>) {
    let slot = Arc::new(Mutex::new(None));
    let (tx, rx) = mpsc::channel(1);
    (
        Sender {
            slot: slot.clone(),
            wake: tx,
        },
        Receiver { slot, wake: rx },
    )
}

impl<T> Clone for Sender<T> {
    fn clone(&self) -> Self {
        Self {
            slot: self.slot.clone(),
            wake: self.wake.clone(),
        }
    }
}

impl<T> Sender<T> {
    /// 返回是否替换了尚未消费的旧项；若接收端已关闭，则返回该项本身。
    pub fn replace(&self, item: T) -> Result<bool, T> {
        let mut slot = self.slot.lock().expect("latest item mutex poisoned");
        if matches!(
            self.wake.try_send(()),
            Err(mpsc::error::TrySendError::Closed(()))
        ) {
            return Err(item);
        }
        let old = slot.replace(item);
        drop(slot);
        Ok(old.is_some())
    }
}

impl<T> Receiver<T> {
    pub async fn recv(&mut self) -> Option<T> {
        while self.wake.recv().await.is_some() {
            if let Some(item) = self.take() {
                return Some(item);
            }
        }
        None
    }

    pub fn try_recv(&mut self) -> Result<T, TryRecvError> {
        loop {
            self.wake.try_recv()?;
            if let Some(item) = self.take() {
                return Ok(item);
            }
        }
    }

    fn take(&self) -> Option<T> {
        self.slot.lock().expect("latest item mutex poisoned").take()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn slow_receiver_gets_only_the_newest_item() {
        let (tx, mut rx) = channel();
        assert_eq!(tx.replace(1), Ok(false));
        assert_eq!(tx.replace(2), Ok(true));
        assert_eq!(rx.recv().await, Some(2));
        assert_eq!(rx.try_recv(), Err(TryRecvError::Empty));
        assert_eq!(tx.replace(3), Ok(false));
        drop(tx);
        assert_eq!(rx.recv().await, Some(3));
        assert_eq!(rx.recv().await, None);
    }
}
