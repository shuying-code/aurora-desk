//! 最新值覆盖异步通道（对应 Java 工程中的 `infrastructure.network` 层）。
//!
//! 仅保留单个待消费项的通道，适用于新媒体数据可覆盖旧数据的场景。

use std::sync::{Arc, Mutex}; // 引入模块 std::sync::

use tokio::sync::mpsc::{self, error::TryRecvError}; // 引入模块 tokio::sync::mpsc::

pub struct Sender<T> { // 定义结构体 Sender
    slot: Arc<Mutex<Option<T>>>, // 字段/参数 slot
    wake: mpsc::Sender<()>, // 字段/参数 wake
} // 结束代码块

pub struct Receiver<T> { // 定义结构体 Receiver
    slot: Arc<Mutex<Option<T>>>, // 字段/参数 slot
    wake: mpsc::Receiver<()>, // 字段/参数 wake
} // 结束代码块

pub fn channel<T>() -> (Sender<T>, Receiver<T>) { // 定义公开函数 channel
    let slot = Arc::new(Mutex::new(None)); // 绑定变量 slot
    let (tx, rx) = mpsc::channel(1); // 解构绑定变量
    ( // 开始代码块
        Sender { // 构造或分支 Sender
            slot: slot.clone(), // 字段/参数 slot
            wake: tx, // 字段/参数 wake
        }, // 结束代码块
        Receiver { slot, wake: rx }, // 构造或分支 Receiver
    ) // 结束代码块
} // 结束代码块

impl<T> Clone for Sender<T> { // 实现方法或特征
    fn clone(&self) -> Self { // 定义函数 clone
        Self { // 构造或分支 Self
            slot: self.slot.clone(), // 字段/参数 slot
            wake: self.wake.clone(), // 字段/参数 wake
        } // 结束代码块
    } // 结束代码块
} // 结束代码块

impl<T> Sender<T> { // 实现方法或特征
    /// 返回是否替换了尚未消费的旧项；若接收端已关闭，则返回该项本身。
    pub fn replace(&self, item: T) -> Result<bool, T> { // 定义公开函数 replace
        let mut slot = self.slot.lock().expect("latest item mutex poisoned"); // 声明可变变量 slot
        if matches!( // 条件判断
            self.wake.try_send(()), // 执行语句
            Err(mpsc::error::TrySendError::Closed(())) // 返回错误结果
        ) { // 执行语句
            return Err(item); // 返回结果
        } // 结束代码块
        let old = slot.replace(item); // 绑定变量 old
        drop(slot); // 调用 drop
        Ok(old.is_some()) // 返回成功结果
    } // 结束代码块
} // 结束代码块

impl<T> Receiver<T> { // 实现方法或特征
    pub async fn recv(&mut self) -> Option<T> { // 定义公开异步函数 recv
        while self.wake.recv().await.is_some() { // 条件循环
            if let Some(item) = self.take() { // 模式匹配条件分支
                return Some(item); // 返回结果
            } // 结束代码块
        } // 结束代码块
        None // 空选项值
    } // 结束代码块

    pub fn try_recv(&mut self) -> Result<T, TryRecvError> { // 定义公开函数 try_recv
        loop { // 持续循环
            self.wake.try_recv()?; // 错误向上传播
            if let Some(item) = self.take() { // 模式匹配条件分支
                return Ok(item); // 返回结果
            } // 结束代码块
        } // 结束代码块
    } // 结束代码块

    fn take(&self) -> Option<T> { // 定义函数 take
        self.slot.lock().expect("latest item mutex poisoned").take() // 执行语句
    } // 结束代码块
} // 结束代码块

#[cfg(test)] // 仅测试环境编译
mod tests { // 声明子模块 tests
    use super::*; // 引入模块 super::*

    #[tokio::test] // 异步单元测试标记
    async fn slow_receiver_gets_only_the_newest_item() { // 定义异步函数 slow_receiver_gets_only_the_newest_item
        let (tx, mut rx) = channel(); // 解构绑定变量
        assert_eq!(tx.replace(1), Ok(false)); // 断言校验结果
        assert_eq!(tx.replace(2), Ok(true)); // 断言校验结果
        assert_eq!(rx.recv().await, Some(2)); // 断言校验结果
        assert_eq!(rx.try_recv(), Err(TryRecvError::Empty)); // 断言校验结果
        assert_eq!(tx.replace(3), Ok(false)); // 断言校验结果
        drop(tx); // 调用 drop
        assert_eq!(rx.recv().await, Some(3)); // 断言校验结果
        assert_eq!(rx.recv().await, None); // 断言校验结果
    } // 结束代码块
} // 结束代码块
