//! 与桌面端 Sidecar 线格式一致的 DTO 镜像。
//!
//! 不直接依赖上游 `remote-ipc`：桌面版依赖 submodule 内的 path crate，无法作 git 依赖；插件仓库
//! 副本落后。移动端只用到其中少量 DTO，故在此镜像并在每处标注来源文件，由 `tests/` 下的契约
//! 测试用上游真实 JSON 夹具防止漂移。

/// `/status`、`/mobile/api/*`、`/v1/workspaces` 的响应类型。
mod dto;
/// `/v1/ws/pty` 帧。
mod pty;
/// `/v1/fs/*`、`/v1/search`、`/v1/git/*` 的宽松响应类型（上游为内联 JSON，字段形态不固定）。
mod workspace;

pub use dto::{
    BootstrapInfo, InFlightPreview, LiveSessionSummary, SessionSnapshot, SharedWorkspaceEntry,
    StatusInfo, TailscaleTrustMode, ToolCallPreview,
};
pub use pty::WsPtyFrame;
pub use workspace::{
    DirListing, FileContent, FileSearchHit, FileSearchResult, FsEntry, GitLogEntry, GitStatus,
    GitStatusEntry, text_from,
};
