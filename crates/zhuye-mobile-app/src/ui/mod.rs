//! 界面层：导航壳与各屏幕视图。
//!
//! - [`shell`]：屏幕栈、顶栏、轻提示与深链分发；
//! - [`peers`]：设备列表与添加设备（配对）；
//! - [`session`]：设备详情（实时会话 / 工作区 / 历史会话）与聊天视图；
//! - [`workspace`]：文件、搜索、Git；
//! - [`terminal`]：远程终端。

pub mod motion;
pub mod peers;
pub mod session;
pub mod shell;
pub mod terminal;
pub mod workspace;

mod widgets;

pub use widgets::*;
