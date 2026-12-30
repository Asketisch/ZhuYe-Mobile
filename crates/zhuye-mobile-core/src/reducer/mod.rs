//! 事件归约：把会话快照与 `Event` 流折叠为可直接渲染的聊天模型。
//!
//! 逐条对齐内嵌 PWA `server/web/app.js` 的 `handleEvent` / `renderSnapshotRecords` /
//! `renderPendingDock`，但以纯函数 + 单元测试实现，不依赖任何界面框架。

mod chat_model;
mod pending;
mod sync;
mod text;

pub use chat_model::{
    ChatItem, ChatModel, Role, ToolState, is_stream_lagged_code, is_stream_lagged_event,
};
pub use pending::{PendingCard, PendingKind};
pub use sync::{SnapshotSync, SyncOutcome};
pub use text::{
    extract_text, has_goal_continuation_marker, pretty_json, strip_injected_system_blocks,
};

#[cfg(test)]
#[path = "pending_tests.rs"]
mod pending_tests;
#[cfg(test)]
#[path = "sync_edge_tests.rs"]
mod sync_edge_tests;
#[cfg(test)]
#[path = "sync_tests.rs"]
mod sync_tests;
#[cfg(test)]
#[path = "sync_truncated_tests.rs"]
mod sync_truncated_tests;
#[cfg(test)]
mod tests;
