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
    /// 文件级元信息（`diff --git`、`index`、`+++`、`---`、`new file mode` 等）。
    Meta,
    /// 未改动的上下文行。
    Context,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiffLine {
    pub kind: DiffLineKind,
    /// 去掉行首标记之后的文本（元信息行保留原文）。
    pub text: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileDiff {
    /// 仓库相对路径；无法从段里识别路径时为空串。
    pub path: String,
    pub lines: Vec<DiffLine>,
}

/// 解析 `git diff` 风格的统一 diff。
///
/// 以 `diff --git a/X b/X` 分段；第一个 `diff --git` 之前若有内容，归入路径为空的段。
/// 新增文件的 `+++` 侧、删除文件的 `---` 侧可能是 `/dev/null`，路径取另一侧。
pub fn parse_unified_diff(text: &str) -> Vec<FileDiff> {
    let mut sections: Vec<FileDiff> = Vec::new();
    for raw in text.lines() {
        if let Some(rest) = raw.strip_prefix("diff --git ") {
            sections.push(FileDiff {
                path: path_from_git_header(rest),
                lines: vec![DiffLine {
                    kind: DiffLineKind::Meta,
                    text: raw.to_owned(),
                }],
            });
            continue;
        }
        let kind = if raw.starts_with('+') && !raw.starts_with("+++ ") {
            DiffLineKind::Add
        } else if raw.starts_with('-') && !raw.starts_with("--- ") {
            DiffLineKind::Remove
        } else if raw.starts_with("@@") {
            DiffLineKind::Hunk
        } else if raw.is_empty() {
            DiffLineKind::Context
        } else if raw.starts_with('+')
            || raw.starts_with('-')
            || raw.starts_with('\\')
            || raw.starts_with("index ")
            || raw.starts_with("new ")
            || raw.starts_with("deleted ")
            || raw.starts_with("old ")
            || raw.starts_with("rename ")
            || raw.starts_with("similarity ")
            || raw.starts_with("copy ")
            || raw.starts_with("Binary ")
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
        let last = sections.len().checked_sub(1);
        match last.map(|ix| &mut sections[ix]) {
            Some(section) => section.lines.push(DiffLine { kind, text }),
            None => sections.push(FileDiff {
                path: String::new(),
                lines: vec![DiffLine { kind, text }],
            }),
        }
    }
    sections
}

/// 从 `a/X b/X` 里取路径：取最后一个 ` b/` 之后的 `b/` 一侧（即当前路径），
/// 这样 `a/` 一侧的路径里恰好含有 ` b/` 时也不会切错。
fn path_from_git_header(rest: &str) -> String {
    match rest.rsplit_once(" b/") {
        Some((_, new)) if !new.is_empty() => new.to_owned(),
        _ => rest.strip_prefix("a/").unwrap_or(rest).to_owned(),
    }
}

/// 找出某个文件的 diff 段。
pub fn section_for<'a>(sections: &'a [FileDiff], path: &str) -> Option<&'a FileDiff> {
    sections.iter().find(|section| section.path == path)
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
