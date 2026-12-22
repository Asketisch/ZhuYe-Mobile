//! 工作区工具：文件浏览 / 预览 / 编辑、搜索、Git。
//!
//! 行为对齐 PWA 的 `app_workspace.js`：都针对设备详情里选中的那个工作区目录。

mod diff;
mod file_view;
mod files_view;
mod git;
mod search_view;

pub use file_view::FileView;
pub use files_view::FilesView;
pub use git::GitView;
pub use search_view::SearchView;
