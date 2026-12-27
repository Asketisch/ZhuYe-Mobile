//! `RuntimeHandle` 常驻 tokio 运行时单元测试。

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
