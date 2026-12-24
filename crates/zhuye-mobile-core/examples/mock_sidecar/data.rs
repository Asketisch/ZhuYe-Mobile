//! 模拟 Sidecar 的确定性数据：设备状态、工作区、会话、文件、搜索与 Git。
//!
//! 形态与上游一致（camelCase 的移动端接口、porcelain 状态码、整棵工作树的 diff 文本）。

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

use serde_json::{Value, json};

pub(crate) const PROJECT: &str = "/mock/project";
pub(crate) const DOCS: &str = "/mock/docs";
pub(crate) const TURN_ID: &str = "99999999-9999-4999-8999-999999999999";
// 会话 id 在协议里是 UUID（`ThreadId`），模拟数据也必须遵守。
pub(crate) const FG: &str = "11111111-1111-4111-8111-111111111111";
pub(crate) const BG: &str = "22222222-2222-4222-8222-222222222222";
pub(crate) const HOSTED: &str = "33333333-3333-4333-8333-333333333333";
pub(crate) const H1: &str = "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa";
pub(crate) const H2: &str = "bbbbbbbb-bbbb-4bbb-8bbb-bbbbbbbbbbbb";
pub(crate) const H3: &str = "cccccccc-cccc-4ccc-8ccc-cccccccccccc";

// ── 数据 ──────────────────────────────────────────────────────────────────────

pub(crate) fn status() -> Value {
    json!({
        "status": "ok", "ready": true, "model": "gpt-5", "workspace": PROJECT,
        "active_agent": null, "session_id": null, "share_workspaces": true,
        "allow_remote_write": true, "mobile_web_enabled": true, "trust_mode": "token-only",
        "version": "0.1.4", "submodule_version": "mock",
    })
}

pub(crate) fn bootstrap(auth_required: bool) -> Value {
    json!({
        "host_name": "Mock Desktop", "dns_name": "mock-host.example.ts.net",
        "tailnet_name": "example.ts.net", "port": 4733, "version": "0.1.4",
        "submodule_version": "mock", "share_workspaces": true, "allow_remote_write": true,
        "trust_mode": "token-only", "auth_required": auth_required, "desktop": {"platform": "mock"},
    })
}

pub(crate) fn live_sessions() -> Value {
    json!([
        {"sessionId": FG, "title": "重构登录模块", "workspace": PROJECT, "model": "gpt-5",
         "slot": "foreground", "running": true, "pendingCount": 3, "permissionMode": "prompt", "readonly": false},
        {"sessionId": BG, "title": "夜间巡检", "workspace": DOCS, "model": "gpt-5-mini",
         "slot": "background", "running": false, "pendingCount": 0, "permissionMode": "auto", "readonly": false},
        {"sessionId": HOSTED, "title": "整理周报", "workspace": PROJECT, "model": "gpt-5",
         "slot": "hosted", "running": false, "pendingCount": 0, "permissionMode": "auto", "readonly": false},
    ])
}

pub(crate) fn workspaces() -> Value {
    json!([
        {"path": PROJECT, "label": "project", "last_used": 1_735_600_000, "session_count": 3, "is_current": true},
        {"path": DOCS, "label": "docs", "last_used": 1_735_000_000, "session_count": 1, "is_current": false},
    ])
}

pub(crate) fn sessions(query: &HashMap<String, String>) -> Value {
    let workspace = query
        .get("workspace")
        .map(String::as_str)
        .unwrap_or(PROJECT);
    let mut all: Vec<(
        std::borrow::Cow<'static, str>,
        std::borrow::Cow<'static, str>,
        &'static str,
        &'static str,
        i64,
        u32,
    )> = vec![
        (
            H1.into(),
            "梳理远程连接的鉴权流程".into(),
            PROJECT,
            "gpt-5",
            1_735_689_600,
            42u32,
        ),
        (
            H2.into(),
            "修复终端 resize 时的列数计算".into(),
            PROJECT,
            "gpt-5",
            1_735_000_000,
            17,
        ),
        (
            H3.into(),
            "撰写使用指南".into(),
            DOCS,
            "gpt-5-mini",
            1_734_000_000,
            9,
        ),
    ];
    // 追加一批生成的会话把总数凑过一页（HISTORY_LIMIT = 50）：历史会话的
    // 「加载更多」分页要有东西可翻。生成的条目时间依次变旧、跨两个工作区
    // （PROJECT 62 条 = 首页 50 + 第二页 12；DOCS 20 条）。
    const GENERATED: usize = 80;
    for i in 0..GENERATED {
        let ws = if i % 4 == 3 { DOCS } else { PROJECT };
        let started = 1_733_000_000_i64 - (i as i64) * 86_400;
        all.push((
            format!("22222222-2222-4222-8222-{i:012}").into(),
            format!("分页验证会话 #{:02}", i + 1).into(),
            ws,
            "gpt-5-mini",
            started,
            3 + (i % 7) as u32,
        ));
    }
    // 按 started_at 倒序（与桌面端一致），再按 limit / offset 切片。
    all.sort_by_key(|entry| std::cmp::Reverse(entry.4));
    let limit = query
        .get("limit")
        .and_then(|v| v.parse::<usize>().ok())
        .unwrap_or(all.len());
    let offset = query
        .get("offset")
        .and_then(|v| v.parse::<usize>().ok())
        .unwrap_or(0);
    let items: Vec<Value> = all
        .iter()
        .filter(|(_, _, ws, _, _, _)| *ws == workspace)
        .skip(offset)
        .take(limit)
        .map(|(id, title, _, model, started, count)| {
            json!({
                "session_id": id, "model": model, "started_at": unix_to_rfc3339(*started),
                "message_count": count, "title": title, "input_tokens": 1200, "output_tokens": 3400,
                "total_tokens": 4600,
            })
        })
        .collect();
    json!(items)
}

pub(crate) fn snapshot(id: &str) -> Value {
    let title = match id {
        BG => "夜间巡检",
        _ => "重构登录模块",
    };
    json!({
        "session_id": id, "title": title, "slot": "hosted", "workspace": PROJECT, "model": "gpt-5",
        "running": id == FG, "permission_mode": "prompt",
        "records": [
            {"type": "session_meta", "session_id": id, "model": "gpt-5", "started_at": "2025-01-01T00:00:00Z", "workspace": PROJECT},
            {"type": "message", "turn_id": TURN_ID, "role": "user", "content": "帮我看看登录模块怎么重构"},
            {"type": "message", "turn_id": TURN_ID, "role": "assistant",
             "content": [{"type": "text", "text": "好的。先给出**要点**：\n\n1. 把会话校验抽成中间件\n2. `auth.rs` 只负责令牌刷新\n3. 补一组失败路径的测试\n\n```rust\nfn verify(token: &str) -> Result<Claims, Error> {\n    decode(token).map_err(Error::from)\n}\n```"}]},
            {"type": "tool_execution", "session_id": id, "turn_id": TURN_ID, "call_id": "call-1", "tool_name": "bash",
             "phase": "completed", "is_error": false, "at": "2025-01-01T00:00:05Z"},
            {"type": "compaction", "turn_id": TURN_ID, "strategy": "llm_summarize", "removed_count": 12,
             "summary": "保留了鉴权相关的结论", "before_tokens": 9000, "after_tokens": 3200},
        ],
        "pending_interactions": if id == FG { pending_interactions() } else { json!([]) },
        "in_flight_preview": null,
    })
}

/// 前台会话自带的挂起交互：工具审批、选择题、自由输入。
/// 环境变量 `MOCK_PENDING`（逗号分隔的 `approval` / `question` / `ask`）可以只保留其中几项，
/// 便于单独验证某一类卡片（挂起区高度有限，靠后的卡片要滚动才看得到）。
pub(crate) fn pending_interactions() -> Value {
    let all = [
        (
            "approval",
            json!({"request_id": "req-approve", "kind": {"type": "tool", "tool_name": "write_file"},
            "summary": "写入 src/auth.rs", "created_at_ms": 1_735_600_000_000_i64, "expires_at_ms": null,
            "payload": {"args": {"path": "src/auth.rs", "content": "// 重写后的鉴权中间件……"}}}),
        ),
        (
            "question",
            json!({"request_id": "req-question", "kind": {"type": "question"}, "summary": "选择方案",
            "created_at_ms": 1_735_600_000_000_i64, "expires_at_ms": null,
            "payload": {"questions": [
                {"header": "方案", "question": "令牌刷新放在哪一层？", "multi_select": false,
                 "options": [{"label": "中间件", "description": "统一处理，改动小"},
                             {"label": "路由处理器", "description": "按需定制，改动大"}]},
                {"header": "测试", "question": "需要补哪些测试？", "multi_select": true,
                 "options": [{"label": "单元测试", "description": ""}, {"label": "集成测试", "description": "需要起服务"}]}
            ]}}),
        ),
        (
            "ask",
            json!({"request_id": "req-ask", "kind": {"type": "ask_user"}, "summary": "迁移截止时间",
            "created_at_ms": 1_735_600_000_000_i64, "expires_at_ms": null,
            "payload": {"prompt": "这次迁移希望在什么时间点之前完成？", "secret": false, "placeholder": "例如：本周五"}}),
        ),
    ];
    let wanted = std::env::var("MOCK_PENDING").unwrap_or_default();
    let wanted: Vec<String> = wanted
        .split(',')
        .map(|s| s.trim().to_owned())
        .filter(|s| !s.is_empty())
        .collect();
    let kept: Vec<&Value> = all
        .iter()
        .filter(|(name, _)| wanted.is_empty() || wanted.iter().any(|w| w == name))
        .map(|(_, value)| value)
        .collect();
    json!(kept)
}

pub(crate) fn fs_list(body: &Value) -> Value {
    let path = body["path"].as_str().unwrap_or(PROJECT);
    let entry = |name: &str, kind: &str, size: u64| json!({"name": name, "path": path, "kind": kind, "size": size, "mtime": 1_735_600_000, "depth": 0});
    let fix = |mut e: Value, name: &str| {
        e["path"] = json!(format!("{path}/{name}"));
        e
    };
    let names: &[(&str, &str, u64)] = match path {
        PROJECT => &[
            ("src", "dir", 0),
            ("docs", "dir", 0),
            (".git", "dir", 0),
            ("README.md", "file", 1840),
            ("Cargo.toml", "file", 612),
            ("notes.txt", "file", 96),
        ],
        p if p == format!("{PROJECT}/src") => &[
            ("auth.rs", "file", 5_312),
            ("main.rs", "file", 2_140),
            ("tests", "dir", 0),
        ],
        p if p == format!("{PROJECT}/docs") => &[("指南.md", "file", 9_820), ("assets", "dir", 0)],
        p if p == format!("{PROJECT}/docs/assets") => &[("logo.png", "file", 204_800)],
        p if p == DOCS => &[("README.md", "file", 420)],
        _ => &[],
    };
    let entries: Vec<Value> = names
        .iter()
        .map(|(name, kind, size)| fix(entry(name, kind, *size), name))
        .collect();
    json!({"root": path, "entries": entries, "truncated": false})
}

/// 保存过的文件内容：模拟端记在内存里，再次读取时能看到保存结果（重启后恢复初始内容）。
static WRITES: OnceLock<Mutex<HashMap<String, String>>> = OnceLock::new();

fn writes() -> &'static Mutex<HashMap<String, String>> {
    WRITES.get_or_init(|| Mutex::new(HashMap::new()))
}

pub(crate) fn fs_read(body: &Value) -> Value {
    let path = body["path"].as_str().unwrap_or_default();
    let saved = writes()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(path)
        .cloned();
    let content = match saved {
        Some(content) => content,
        None => match path {
            p if p.ends_with("README.md") && p.starts_with(PROJECT) => README.to_owned(),
            p if p.ends_with("Cargo.toml") => CARGO.to_owned(),
            p if p.ends_with("main.rs") => MAIN_RS.to_owned(),
            p if p.ends_with("指南.md") => {
                "# 使用指南\n\n1. 在桌面端启用远程连接\n2. 手机与桌面登录同一个 Tailscale 账号\n3. 扫码或粘贴链接添加设备\n".to_owned()
            }
            p if p.ends_with("notes.txt") => {
                "临时记：\n- 看一下 resize 的列数\n- 周五前迁移\n".to_owned()
            }
            _ => String::new(),
        },
    };
    let binary = path.ends_with(".png");
    json!({"path": path, "content": content, "size": content.len(), "binary": binary, "truncated": false})
}

/// `POST /v1/fs/write {workspace, path, content}`：记下内容，返回与上游一致的字符串。
pub(crate) fn fs_write(body: &Value) -> Value {
    let path = body["path"].as_str().unwrap_or_default().to_owned();
    let content = body["content"].as_str().unwrap_or_default().to_owned();
    writes()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .insert(path, content);
    json!("ok")
}

pub(crate) fn search(body: &Value) -> Value {
    let query = body["query"].as_str().unwrap_or_default().to_lowercase();
    let all = [
        (
            "src/auth.rs",
            12,
            "pub fn verify(token: &str) -> Result<Claims, Error> {",
        ),
        (
            "src/auth.rs",
            48,
            "    let claims = decode(token).map_err(Error::from)?;",
        ),
        ("src/main.rs", 9, "mod auth;"),
        ("docs/指南.md", 3, "3. 扫码或粘贴链接添加设备"),
    ];
    let hits: Vec<Value> = all
        .iter()
        .filter(|(path, line, ctx)| {
            format!("{path}:{line}:{ctx}")
                .to_lowercase()
                .contains(&query)
        })
        .map(|(path, line, ctx)| json!({"path": path, "line": line, "context": ctx}))
        .collect();
    json!({"root": PROJECT, "query": body["query"], "hits": hits, "truncated": false})
}

pub(crate) fn git_status() -> Value {
    json!({
        "branch": "feat/mobile-client", "upstream": "origin/feat/mobile-client", "ahead": 2, "behind": 0,
        "entries": [
            // status 是去掉空格的 porcelain 状态码；上游不统计行数，added/removed 恒为 0。
            {"path": "src/auth.rs", "status": "M", "staged": false, "old_path": null, "added": 0, "removed": 0},
            {"path": "src/term.rs", "status": "A", "staged": true, "old_path": null, "added": 0, "removed": 0},
            {"path": "README.md", "status": "MM", "staged": true, "old_path": null, "added": 0, "removed": 0},
            {"path": "old_module.rs", "status": "D", "staged": false, "old_path": null, "added": 0, "removed": 0},
            {"path": "notes.txt", "status": "??", "staged": false, "old_path": null, "added": 0, "removed": 0},
        ],
        "raw": "", "is_repo": true,
    })
}

pub(crate) fn git_log() -> Value {
    json!([
        {"hash": "a1b2c3d4e5f60718293a4b5c6d7e8f90a1b2c3d4", "short_hash": "a1b2c3d", "author": "Demon", "timestamp": 1_735_600_000, "subject": "feat(remote): 支持 WebSocket 终端"},
        {"hash": "b2c3d4e5f60718293a4b5c6d7e8f90a1b2c3d4e5", "short_hash": "b2c3d4e", "author": "Demon", "timestamp": 1_735_500_000, "subject": "fix(auth): 修复令牌过期后的重试"},
        {"hash": "c3d4e5f60718293a4b5c6d7e8f90a1b2c3d4e5f6", "short_hash": "c3d4e5f", "author": "Asketisch", "timestamp": 1_735_000_000, "subject": "docs: 补充远程连接说明"},
    ])
}

pub(crate) const DIFF: &str = "diff --git a/README.md b/README.md\nindex 2f0c1d7..9ab3e55 100644\n--- a/README.md\n+++ b/README.md\n@@ -1,4 +1,5 @@\n # mock-project\n \n 用于驱动 ZhuYe Mobile 的示例工作区。\n+（已修改）\ndiff --git a/old_module.rs b/old_module.rs\ndeleted file mode 100644\nindex 3d5a7c9..0000000\n--- a/old_module.rs\n+++ /dev/null\n@@ -1,2 +0,0 @@\n-mod old_module;\n-\ndiff --git a/src/auth.rs b/src/auth.rs\nindex 1a2b3c4..5d6e7f8 100644\n--- a/src/auth.rs\n+++ b/src/auth.rs\n@@ -10,7 +10,9 @@ use crate::error::Error;\n-use crate::token::decode;\n+use crate::token::{decode, Claims};\n+use crate::middleware::session;\n \n pub fn verify(token: &str) -> Option<User> {\n     decode(token)\ndiff --git a/src/term.rs b/src/term.rs\nnew file mode 100644\n--- /dev/null\n+++ b/src/term.rs\n@@ -0,0 +1,3 @@\n+pub struct Term {\n+    pub cols: u16,\n+}\ndiff --git a/notes.txt b/notes.txt\nnew file mode 100644\n--- /dev/null\n+++ b/notes.txt\n@@ -0,0 +1,2 @@\n+待办：补齐移动端的终端屏幕\n+";

pub(crate) const README: &str = "# mock-project\n\n用于驱动 **ZhuYe Mobile** 界面验证的示例工作区。\n\n## 结构\n\n- `src/` 业务代码\n- `docs/` 文档\n\n```toml\n[package]\nname = \"mock-project\"\n```\n";

pub(crate) const CARGO: &str = "[package]\nname = \"mock-project\"\nversion = \"0.1.0\"\nedition = \"2024\"\n\n[dependencies]\nserde = { version = \"1\", features = [\"derive\"] }\n";

pub(crate) const MAIN_RS: &str = "mod auth;\n\nfn main() {\n    let claims = auth::verify(\"token\").expect(\"valid\");\n    println!(\"hello {:?}\", claims);\n}\n";

pub(crate) fn unix_to_rfc3339(secs: i64) -> String {
    // 只用于 `started_at`，按 UTC 输出；天数换算与界面层的 `civil_date` 相同。
    let days = secs.div_euclid(86_400);
    let rem = secs.rem_euclid(86_400);
    let (z, era) = (days + 719_468, (days + 719_468).div_euclid(146_097));
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = if m <= 2 { y + 1 } else { y };
    format!(
        "{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}Z",
        rem / 3600,
        rem % 3600 / 60,
        rem % 60
    )
}
