//! 统一 diff 文本的拆分：按文件切成段，再把每行归类，供 Git 页按文件着色显示。
//!
//! 桌面端的 `/v1/git/working-diff` 返回整棵工作树的 `git diff` 文本；这里只做纯文本处理。

/// diff 中一行的归类。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DiffLineKind {
    /// 新增行（`+`）。
    Add,
    /// 删除行（`-`）。
    Remove,
    /// 块头（`@@ … @@`）。
    Hunk,
    /// 文件级元信息（`diff --git`、`index`、`+++`、`---`、`new file mode` 等，默认隐藏）。
    Meta,
    /// 需向用户展示的说明行（二进制差异、重命名/复制、无尾换行等）。
    Note,
    /// 未改动的上下文行。
    Context,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiffLine {
    pub kind: DiffLineKind,
    /// 去掉行首标记之后的文本（元信息行与说明行保留原文）。
    pub text: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileDiff {
    /// 仓库相对路径；无法从段里识别路径时为空串。
    pub path: String,
    pub lines: Vec<DiffLine>,
}

/// 解析统一 diff 的结果，附带是否检测到上游截断尾标。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ParsedDiff {
    pub sections: Vec<FileDiff>,
    pub truncated: bool,
}

/// 识别上游 `diff_stat.rs` 追加的截断尾标行：`... [diff truncated at <N> bytes]`。
fn is_truncation_marker(line: &str) -> bool {
    line.strip_prefix("... [diff truncated at ")
        .and_then(|rest| rest.strip_suffix(" bytes]"))
        .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
}

/// 解析 `git diff` 风格的统一 diff，并识别上游 4 MiB 截断尾标。
pub fn parse_unified_diff_report(text: &str) -> ParsedDiff {
    let mut sections: Vec<FileDiff> = Vec::new();
    let mut in_hunk = false;
    let mut truncated = false;
    let trimmed = text.trim_end_matches(['\r', '\n']);
    let body = match trimmed.rsplit_once('\n') {
        Some((head, last)) if is_truncation_marker(last) => {
            truncated = true;
            head
        }
        None if is_truncation_marker(trimmed) => {
            return ParsedDiff {
                sections,
                truncated: true,
            };
        }
        _ => text,
    };
    for raw in body.lines() {
        if let Some(rest) = raw.strip_prefix("diff --git ") {
            in_hunk = false;
            sections.push(FileDiff {
                path: path_from_git_header(rest),
                lines: vec![DiffLine {
                    kind: DiffLineKind::Meta,
                    text: raw.to_owned(),
                }],
            });
            continue;
        }
        let kind = if in_hunk {
            if raw.starts_with("@@") {
                DiffLineKind::Hunk
            } else if raw.starts_with('+') {
                DiffLineKind::Add
            } else if raw.starts_with('-') {
                DiffLineKind::Remove
            } else if raw.starts_with('\\') {
                DiffLineKind::Note
            } else {
                DiffLineKind::Context
            }
        } else if raw.starts_with("@@") {
            in_hunk = true;
            DiffLineKind::Hunk
        } else if let Some(rest) = raw.strip_prefix("+++ ") {
            if let Some(section) = sections.last_mut()
                && let Some(path) = path_from_plus_minus(rest, "b/")
            {
                section.path = path;
            }
            DiffLineKind::Meta
        } else if let Some(rest) = raw.strip_prefix("--- ") {
            if let Some(section) = sections.last_mut()
                && section.path.is_empty()
                && let Some(path) = path_from_plus_minus(rest, "a/")
            {
                section.path = path;
            }
            DiffLineKind::Meta
        } else if raw.starts_with("Binary ")
            || raw.starts_with("rename ")
            || raw.starts_with("copy ")
            || raw.starts_with('\\')
        {
            DiffLineKind::Note
        } else if raw.is_empty() {
            DiffLineKind::Context
        } else if raw.starts_with("index ")
            || raw.starts_with("new ")
            || raw.starts_with("deleted ")
            || raw.starts_with("old ")
            || raw.starts_with("similarity ")
        {
            DiffLineKind::Meta
        } else {
            DiffLineKind::Context
        };
        let text = match kind {
            DiffLineKind::Add | DiffLineKind::Remove => raw[1..].to_owned(),
            DiffLineKind::Context if raw.starts_with(' ') => raw[1..].to_owned(),
            _ => raw.to_owned(),
        };
        match sections.last_mut() {
            Some(section) => section.lines.push(DiffLine { kind, text }),
            None => sections.push(FileDiff {
                path: String::new(),
                lines: vec![DiffLine { kind, text }],
            }),
        }
    }
    ParsedDiff {
        sections,
        truncated,
    }
}

/// 解析 `git diff` 风格的统一 diff。
///
/// 以 `diff --git a/X b/X` 分段；支持 C 引号转义路径（如中文文件名）与含 ` b/` 的路径。
/// hunk 内以 `+`/`-` 开头的行一律视为增删行（含 `++ `/`-- ` 开头的真实内容）。
#[cfg(test)]
pub fn parse_unified_diff(text: &str) -> Vec<FileDiff> {
    parse_unified_diff_report(text).sections
}

/// 从 `+++ b/...` 或 `--- a/...` 读取路径（忽略 `/dev/null` 与 tab 后的时间戳）。
fn path_from_plus_minus(rest: &str, prefix: &str) -> Option<String> {
    let token = rest.split('\t').next().unwrap_or(rest).trim();
    if token == "/dev/null" {
        return None;
    }
    let decoded = unquote_git_path(token);
    Some(decoded.strip_prefix(prefix).unwrap_or(&decoded).to_owned())
}

/// 解码 git 默认 `core.quotepath=true` 输出的 C 引号路径（支持八进制 UTF-8 字节转义）。
fn unquote_git_path(token: &str) -> String {
    let Some(inner) = token.strip_prefix('"').and_then(|s| s.strip_suffix('"')) else {
        return token.to_owned();
    };
    let bytes = inner.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'\\' && i + 1 < bytes.len() {
            i += 1;
            match bytes[i] {
                b'\\' => out.push(b'\\'),
                b'"' => out.push(b'"'),
                b'n' => out.push(b'\n'),
                b'r' => out.push(b'\r'),
                b't' => out.push(b'\t'),
                b'a' => out.push(0x07),
                b'b' => out.push(0x08),
                b'f' => out.push(0x0c),
                b'v' => out.push(0x0b),
                b'0'..=b'7' if i + 2 < bytes.len() => {
                    if let Ok(oct) = std::str::from_utf8(&bytes[i..i + 3])
                        && let Ok(val) = u8::from_str_radix(oct, 8)
                    {
                        out.push(val);
                        i += 2;
                    } else {
                        out.push(bytes[i]);
                    }
                }
                other => out.push(other),
            }
        } else {
            out.push(bytes[i]);
        }
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// 从 `a/X b/X` 或 `"a/X" "b/X"` 里取当前路径。
fn path_from_git_header(rest: &str) -> String {
    if rest.starts_with('"') {
        let mut i = 1;
        let bytes = rest.as_bytes();
        while i < bytes.len() {
            if bytes[i] == b'\\' {
                i += 2;
                continue;
            }
            if bytes[i] == b'"' {
                let tail = rest[i + 1..].trim_start();
                if !tail.is_empty() {
                    let decoded = unquote_git_path(tail);
                    return decoded.strip_prefix("b/").unwrap_or(&decoded).to_owned();
                }
                let first = unquote_git_path(&rest[..=i]);
                return first.strip_prefix("a/").unwrap_or(&first).to_owned();
            }
            i += 1;
        }
    }
    match rest.rsplit_once(" b/") {
        Some((_, new)) if !new.is_empty() => {
            let decoded = unquote_git_path(new);
            decoded.strip_prefix("b/").unwrap_or(&decoded).to_owned()
        }
        _ => {
            let decoded = unquote_git_path(rest);
            decoded.strip_prefix("a/").unwrap_or(&decoded).to_owned()
        }
    }
}

/// 找出某个文件的第一段 diff（兼容单段调用与测试）。
#[cfg(test)]
pub fn section_for<'a>(sections: &'a [FileDiff], path: &str) -> Option<&'a FileDiff> {
    sections.iter().find(|section| section.path == path)
}

/// 找出某个文件的全部 diff 段（无 `HEAD` 初始提交时 `AM` 文件会有 staged 与 unstaged 两段）。
pub fn sections_for<'a>(sections: &'a [FileDiff], path: &str) -> Vec<&'a FileDiff> {
    sections
        .iter()
        .filter(|section| section.path == path)
        .collect()
}

/// `/v1/git/status` 的 `status` 是去掉空格的 porcelain 状态码（`M`、`MM`、`??`…）；
/// 上游缺失时按 PWA 的做法显示 `M`。
pub fn status_code(status: &str) -> &str {
    let code = status.trim();
    if code.is_empty() { "M" } else { code }
}

/// 状态码的语义，决定标记的颜色。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StatusTone {
    Added,
    Modified,
    Deleted,
    Renamed,
    Untracked,
    Conflict,
}

/// 解读两列的 porcelain 状态码：首列是暂存区、次列是工作区。
pub fn status_tone(code: &str) -> StatusTone {
    let code = status_code(code);
    match code {
        // `UU`、`AA`、`DD` 等都是未合并的冲突状态。
        _ if code.contains('U') || code == "AA" || code == "DD" => StatusTone::Conflict,
        _ if code.starts_with('A') => StatusTone::Added,
        _ if code.starts_with('R') || code.starts_with('C') => StatusTone::Renamed,
        _ if code.contains('D') => StatusTone::Deleted,
        _ if code.starts_with('?') => StatusTone::Untracked,
        _ => StatusTone::Modified,
    }
}

#[cfg(test)]
#[path = "diff_tests.rs"]
mod tests;
