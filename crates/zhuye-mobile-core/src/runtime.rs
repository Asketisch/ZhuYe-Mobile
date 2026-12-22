//! 独立线程上的 tokio 运行时：所有网络 I/O 都投递到这里执行。
//!
//! GPUI 的前景 / 后台任务有自己的执行器，不能在其中运行 reqwest / tokio-tungstenite（它们内部会
//! `tokio::spawn`，需要运行时上下文）。因此这里持有一个常驻 tokio 运行时，界面层通过
//! [`RuntimeHandle::spawn`] 拿到可在任意执行器上 `await` 的结果。

use std::future::Future;

use tokio::runtime::Handle;

use crate::error::MobileError;

/// 常驻 tokio 运行时的句柄（可克隆、跨线程）。
#[derive(Debug, Clone)]
pub struct RuntimeHandle {
    handle: Handle,
}

impl RuntimeHandle {
    /// 在专用线程 `zhuye-mobile-io` 上启动运行时（2 个 worker，兼顾移动端功耗）。
    pub fn new() -> Result<Self, MobileError> {
        let (tx, rx) = std::sync::mpsc::sync_channel::<Result<Handle, String>>(1);
        std::thread::Builder::new()
            .name("zhuye-mobile-io".into())
            .spawn(move || {
                let built = tokio::runtime::Builder::new_multi_thread()
                    .worker_threads(2)
                    .thread_name("zhuye-mobile-io")
                    .enable_all()
                    .build();
                match built {
                    Ok(rt) => {
                        if tx.send(Ok(rt.handle().clone())).is_ok() {
                            // 运行时随本线程常驻；线程不退出，句柄始终有效。
                            rt.block_on(std::future::pending::<()>());
                        }
                    }
                    Err(e) => {
                        let _ = tx.send(Err(e.to_string()));
                    }
                }
            })
            .map_err(|e| MobileError::Storage(format!("启动网络线程失败：{e}")))?;
        let handle = rx
            .recv()
            .map_err(|_| MobileError::Storage("网络线程意外退出".into()))?
            .map_err(MobileError::Storage)?;
        Ok(Self { handle })
    }

    /// 底层 tokio 句柄。
    pub fn handle(&self) -> Handle {
        self.handle.clone()
    }

    /// 投递一次性异步任务，返回可在任意执行器（含 GPUI 任务）上等待的结果。
    pub fn spawn<T, F>(
        &self,
        fut: F,
    ) -> impl Future<Output = Result<T, MobileError>> + Send + 'static
    where
        F: Future<Output = T> + Send + 'static,
        T: Send + 'static,
    {
        let (tx, rx) = tokio::sync::oneshot::channel();
        self.handle.spawn(async move {
            let _ = tx.send(fut.await);
        });
        async move {
            rx.await
                .map_err(|_| MobileError::Stream("网络任务已被取消".into()))
        }
    }

    /// 投递长期运行的任务（会话流循环等）；任务 panic 只记录日志，不影响其它任务。
    pub fn spawn_detached<F>(&self, name: &'static str, fut: F)
    where
        F: Future<Output = ()> + Send + 'static,
    {
        let join = self.handle.spawn(fut);
        self.handle.spawn(async move {
            if let Err(e) = join.await
                && e.is_panic()
            {
                log::error!("后台任务 `{name}` panic：{e}");
            }
        });
    }

    /// 在当前线程阻塞等待（仅供测试与非 GPUI 线程使用；不得在 GPUI 主线程或 tokio 线程内调用）。
    pub fn block_on<F: Future>(&self, fut: F) -> F::Output {
        self.handle.block_on(fut)
    }
}

#[cfg(test)]
mod tests {
    use super::RuntimeHandle;
    use std::time::Duration;

    #[test]
    fn spawn_result_can_be_awaited_off_runtime() {
        let rt = RuntimeHandle::new().unwrap();
        let fut = rt.spawn(async {
            tokio::time::sleep(Duration::from_millis(5)).await;
            42
        });
        // 直接在测试线程上轮询（不在 tokio 运行时内），模拟 GPUI 任务等待结果。
        let got = rt.block_on(fut).unwrap();
        assert_eq!(got, 42);
    }

    #[test]
    fn detached_task_runs_and_handle_is_cloneable() {
        let rt = RuntimeHandle::new().unwrap();
        let (tx, rx) = std::sync::mpsc::channel();
        let clone = rt.clone();
        clone.spawn_detached("test", async move {
            let _ = tx.send("done");
        });
        assert_eq!(rx.recv_timeout(Duration::from_secs(5)).unwrap(), "done");
    }
}
