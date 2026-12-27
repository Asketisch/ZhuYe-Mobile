//! WebSocket 通道：会话流 `/v1/ws/session` 与终端流 `/v1/ws/pty`。
//!
//! 两者都由 [`crate::runtime::RuntimeHandle`] 上的常驻任务驱动，界面层只通过 channel 收发。

mod pty;
mod session;
mod util;

pub use pty::{MIN_PTY_COLS, MIN_PTY_ROWS, PtyCommand, PtyEvent, PtyEvents, PtySender, PtyStream};
pub use session::{
    SessionCommand, SessionEvents, SessionStream, SessionSubmitter, SessionTarget, StreamEvent,
};
pub(crate) use util::redact_query_token;

#[cfg(test)]
mod auth_tests;
#[cfg(test)]
mod bind_tests;
#[cfg(test)]
mod limits_tests;
#[cfg(test)]
mod tests;
