//! 工作区响应 DTO 契约测试。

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
