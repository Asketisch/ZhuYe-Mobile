//! `/v1/fs/*`、`/v1/search`、`/v1/git/*` 的响应类型。
//!
//! 来源：桌面仓库 `crates/desktop-host/src/services/{files/mod.rs, search.rs, git/mod.rs}`，经
//! `remote_ext/local_http_rpc.rs`、`local_http_git.rs` 原样 `serde_json` 序列化。内嵌 PWA 对这些字段做了
//! 大量「或者」式容错（`is_dir|isDir|kind`、`matches|results`…），这里按真实结构强类型，并全部
//! `#[serde(default)]` 以容忍上游增删字段。

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// 单个目录条目（上游 `DirEntry`）。`kind` 为 `"dir"`、`"file"` 或 `"symlink"`；
/// 上游 `max_depth > 1` 时会平铺返回多级条目，`depth` 是相对请求目录的层数。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct FsEntry {
    pub name: String,
    pub path: String,
    pub kind: String,
    pub size: u64,
    pub mtime: i64,
    pub depth: usize,
}

impl FsEntry {
    pub fn is_dir(&self) -> bool {
        self.kind.eq_ignore_ascii_case("dir") || self.kind.eq_ignore_ascii_case("directory")
    }
}

/// `/v1/fs/list` 响应（上游 `DirListing`）。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct DirListing {
    pub root: String,
    pub entries: Vec<FsEntry>,
    pub truncated: bool,
}

impl DirListing {
    /// 只取请求目录的直接子条目：客户端与 PWA 一样按 `max_depth: 1` 逐级浏览，
    /// 这里再按 `depth` 过滤一次，即使桌面端返回了更深层级也不会混进列表。
    pub fn direct_children(&self) -> Vec<&FsEntry> {
        self.entries
            .iter()
            .filter(|entry| entry.depth == 0)
            .collect()
    }
}

/// `/v1/fs/read` 响应（上游 `FileReadResult`）。`binary` 或 `truncated` 为 true 时仅支持只读预览。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct FileContent {
    pub path: String,
    pub content: String,
    pub size: u64,
    pub binary: bool,
    pub truncated: bool,
}

/// 单条搜索命中（上游 `FileSearchHit`；PWA 未读取 `context`，原生端照常展示）。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct FileSearchHit {
    pub path: String,
    pub line: usize,
    pub context: String,
}

/// `/v1/search` 响应（上游 `FileSearchResult`）。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct FileSearchResult {
    pub root: String,
    pub query: String,
    pub hits: Vec<FileSearchHit>,
    pub truncated: bool,
}

/// 单个 Git 状态条目（上游 `GitStatusEntry`）。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct GitStatusEntry {
    pub path: String,
    /// 去掉空格后的 `git status --porcelain` 状态码（如 `M`、`MM`、`??`、`A`）。
    pub status: String,
    pub staged: bool,
    pub old_path: Option<String>,
    pub added: usize,
    pub removed: usize,
}

/// `/v1/git/status` 响应（上游 `GitStatus`）。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct GitStatus {
    pub branch: Option<String>,
    pub upstream: Option<String>,
    pub ahead: u32,
    pub behind: u32,
    pub entries: Vec<GitStatusEntry>,
    pub raw: String,
    pub is_repo: bool,
}

/// 单条提交记录（上游 `GitLogEntry`）。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct GitLogEntry {
    pub hash: String,
    pub short_hash: String,
    pub author: String,
    pub timestamp: i64,
    pub subject: String,
}

/// 从「字符串或对象」形态的响应里取出可展示文本（diff、提交结果等）。
///
/// 上游这些路由直接返回 JSON 字符串；若上游日后改为对象，则依次尝试 `diff`、`output`、`content`。
pub fn text_from(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Null => String::new(),
        Value::Object(map) => ["diff", "output", "content", "message"]
            .iter()
            .find_map(|k| map.get(*k).and_then(Value::as_str))
            .map(str::to_owned)
            .unwrap_or_else(|| serde_json::to_string_pretty(v).unwrap_or_default()),
        other => serde_json::to_string_pretty(other).unwrap_or_default(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn dir_listing_parses_upstream_shape() {
        let v = json!({
            "root": "/ws",
            "entries": [
                {"name": "src", "path": "/ws/src", "kind": "dir", "size": 0, "mtime": 1, "depth": 0},
                {"name": "a.rs", "path": "/ws/a.rs", "kind": "file", "size": 12, "mtime": 2, "depth": 1}
            ],
            "truncated": false
        });
        let listing: DirListing = serde_json::from_value(v).unwrap();
        assert!(listing.entries[0].is_dir());
        assert!(!listing.entries[1].is_dir());
        assert_eq!(listing.entries[1].size, 12);
        // 更深层级的条目不混进当前目录的列表。
        let children = listing.direct_children();
        assert_eq!(children.len(), 1);
        assert_eq!(children[0].name, "src");
    }

    #[test]
    fn file_content_flags_drive_readonly() {
        let fc: FileContent = serde_json::from_value(json!({
            "path": "a.rs", "content": "fn main() {}", "size": 11, "binary": false, "truncated": true
        }))
        .unwrap();
        assert!(fc.truncated);
        assert!(!fc.binary);
    }

    #[test]
    fn search_reads_context_field() {
        let r: FileSearchResult = serde_json::from_value(json!({
            "root": "/ws", "query": "main",
            "hits": [{"path": "a.rs", "line": 3, "context": "fn main() {}"}],
            "truncated": false
        }))
        .unwrap();
        assert_eq!(r.hits[0].context, "fn main() {}");
        assert_eq!(r.hits[0].line, 3);
    }

    #[test]
    fn git_status_parses_upstream_shape() {
        let s: GitStatus = serde_json::from_value(json!({
            "branch": "main", "upstream": "origin/main", "ahead": 1, "behind": 0,
            "entries": [{"path": "a.rs", "status": "M", "staged": false, "old_path": null,
                         "added": 3, "removed": 1}],
            "raw": " M a.rs", "is_repo": true
        }))
        .unwrap();
        assert_eq!(s.branch.as_deref(), Some("main"));
        assert!(!s.entries[0].staged);
        assert_eq!(s.entries[0].added, 3);
    }

    #[test]
    fn text_from_accepts_string_or_object() {
        assert_eq!(text_from(&json!("diff --git")), "diff --git");
        assert_eq!(text_from(&json!({"diff": "+a"})), "+a");
        assert_eq!(text_from(&json!({"output": "-b"})), "-b");
        assert_eq!(text_from(&Value::Null), "");
    }
}
