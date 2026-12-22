//! 会话：设备详情（实时 / 历史会话入口）与聊天视图。
//!
//! 聊天视图按职责拆成几个文件，都实现在 `ChatView` 上：
//! `chat_view`（状态与渲染）、`chat_stream`（流连接与快照对齐）、`chat_items`（会话条目渲染）、
//! `pending_dock`（挂起交互）、`composer`（标题栏、操作条与输入框）。

mod chat_items;
mod chat_stream;
mod chat_view;
mod composer;
mod peer_detail;
mod pending_dock;

pub use chat_view::ChatView;
pub use peer_detail::PeerDetailView;
