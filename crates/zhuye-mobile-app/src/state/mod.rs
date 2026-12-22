//! 界面背后的状态：应用级实体（设备清单、网络运行时）、导航路由与异步辅助。

use std::future::Future;

use gpui::Context;
use zhuye_mobile_core::{MobileError, RuntimeHandle};

pub mod app_state;
pub mod nav;

pub use app_state::{AppState, Toast, ToastLevel};
pub use nav::{ChatTarget, Nav, Route};

/// 在网络线程上运行 `fut`，完成后回到界面线程执行 `on_done`（视图已销毁时自动放弃）。`fut` 以
/// `Result<T, MobileError>` 为输出，网络任务被取消与请求失败在这里归并为同一个 `Result`；
///
/// 所有网络请求都经由这里，不在 GPUI 线程上阻塞等待。
pub fn spawn_io<V: 'static, T: Send + 'static, F, H>(
    cx: &mut Context<V>,
    runtime: &RuntimeHandle,
    fut: F,
    on_done: H,
) where
    F: Future<Output = Result<T, MobileError>> + Send + 'static,
    H: FnOnce(&mut V, Result<T, MobileError>, &mut Context<V>) + 'static,
{
    let fut = runtime.spawn(fut);
    cx.spawn(async move |this, cx| {
        // 外层 `Err` 是网络任务被取消，内层是请求本身的失败；归并为同一个错误类型。
        let result = fut.await.and_then(|inner| inner);
        let _ = this.update(cx, |view, cx| on_done(view, result, cx));
    })
    .detach();
}
