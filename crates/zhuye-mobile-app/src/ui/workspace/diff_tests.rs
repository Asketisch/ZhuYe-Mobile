//! diff 拆分测试：覆盖修改、新增、删除文件与首段之前有杂项文本的情况。

use super::{DiffLineKind, parse_unified_diff, section_for, status_code, status_tone};

const DIFF: &str = "warning: in the working copy of 'a', LF will be replaced by CRLF\ndiff --git a/src/auth.rs b/src/auth.rs\nindex 1a2b3c4..5d6e7f8 100644\n--- a/src/auth.rs\n+++ b/src/auth.rs\n@@ -10,7 +10,9 @@ use crate::error::Error;\n-use crate::token::decode;\n+use crate::token::{decode, Claims};\n+use crate::middleware::session;\n \n pub fn verify(token: &str) -> Option<User> {\n     decode(token)\ndiff --git a/src/term.rs b/src/term.rs\nnew file mode 100644\n--- /dev/null\n+++ b/src/term.rs\n@@ -0,0 +1,3 @@\n+pub struct Term {\n+    pub cols: u16,\n+}\ndiff --git a/old_module.rs b/old_module.rs\ndeleted file mode 100644\n--- a/old_module.rs\n+++ /dev/null\n@@ -1,2 +0,0 @@\n-mod old_module;\n-\n";

#[test]
fn splits_by_file_and_classifies_lines() {
    let sections = parse_unified_diff(DIFF);
    let paths: Vec<&str> = sections.iter().map(|s| s.path.as_str()).collect();
    assert_eq!(
        paths,
        vec!["", "src/auth.rs", "src/term.rs", "old_module.rs"]
    );

    let auth = section_for(&sections, "src/auth.rs").expect("auth section");
    let kinds: Vec<DiffLineKind> = auth.lines.iter().map(|l| l.kind).collect();
    assert_eq!(
        kinds,
        vec![
            DiffLineKind::Meta,    // diff --git
            DiffLineKind::Meta,    // index
            DiffLineKind::Meta,    // ---
            DiffLineKind::Meta,    // +++
            DiffLineKind::Hunk,    // @@
            DiffLineKind::Remove,  // -use crate::token::decode;
            DiffLineKind::Add,     // +use crate::token::{decode, Claims};
            DiffLineKind::Add,     // +use crate::middleware::session;
            DiffLineKind::Context, // 空行
            DiffLineKind::Context, //  pub fn verify
            DiffLineKind::Context, //      decode(token)
        ]
    );
    // 标记字符被去掉，正文保留原样。
    assert_eq!(auth.lines[5].text, "use crate::token::decode;");
    assert_eq!(auth.lines[8].text, "");

    let term = section_for(&sections, "src/term.rs").expect("term section");
    assert_eq!(
        term.lines
            .iter()
            .filter(|l| l.kind == DiffLineKind::Add)
            .count(),
        3
    );
    // 新增文件的 `+++` 行是元信息，不会被当成新增内容。
    assert_eq!(term.lines[3].kind, DiffLineKind::Meta);
    assert_eq!(term.lines[3].text, "+++ b/src/term.rs");
    assert_eq!(term.lines[5].kind, DiffLineKind::Add);

    let removed = section_for(&sections, "old_module.rs").expect("removed section");
    assert_eq!(
        removed
            .lines
            .iter()
            .filter(|l| l.kind == DiffLineKind::Remove)
            .count(),
        2
    );
}

#[test]
fn first_section_keeps_leading_noise() {
    let sections = parse_unified_diff(DIFF);
    assert_eq!(sections[0].path, "");
    assert_eq!(sections[0].lines.len(), 1);
    assert_eq!(sections[0].lines[0].kind, DiffLineKind::Context);
}

#[test]
fn status_codes_keep_porcelain_letters() {
    // 上游返回的是去掉空格的 porcelain 状态码，不是单词。
    assert_eq!(status_code(" M"), "M");
    assert_eq!(status_code("MM"), "MM");
    assert_eq!(status_code("??"), "??");
    // 缺失时与 PWA 一样按修改处理。
    assert_eq!(status_code(""), "M");
}

#[test]
fn status_tone_reads_both_porcelain_columns() {
    use super::StatusTone;
    assert_eq!(status_tone("M"), StatusTone::Modified);
    assert_eq!(status_tone("MM"), StatusTone::Modified);
    assert_eq!(status_tone("T"), StatusTone::Modified);
    assert_eq!(status_tone("A"), StatusTone::Added);
    assert_eq!(status_tone("AM"), StatusTone::Added);
    assert_eq!(status_tone("D"), StatusTone::Deleted);
    assert_eq!(status_tone(" D"), StatusTone::Deleted);
    assert_eq!(status_tone("R"), StatusTone::Renamed);
    assert_eq!(status_tone("C"), StatusTone::Renamed);
    assert_eq!(status_tone("??"), StatusTone::Untracked);
    assert_eq!(status_tone("UU"), StatusTone::Conflict);
    assert_eq!(status_tone("AA"), StatusTone::Conflict);
    assert_eq!(status_tone("DD"), StatusTone::Conflict);
    assert_eq!(status_tone(""), StatusTone::Modified);
}

#[test]
fn git_header_path_takes_b_side() {
    let sections = parse_unified_diff(
        "diff --git a/src/b/x.rs b/src/b/x.rs\n--- a/src/b/x.rs\n+++ b/src/b/x.rs\n@@ -1 +1 @@\n-a\n+b\n",
    );
    assert_eq!(sections[0].path, "src/b/x.rs");
}

#[test]
fn hunk_keeps_plus_plus_and_minus_minus_lines_and_notes() {
    let raw = concat!(
        "diff --git a/q.sql b/q.sql\n",
        "--- a/q.sql\n",
        "+++ b/q.sql\n",
        "@@ -1,2 +1,2 @@\n",
        "--- old comment\n",
        "+++ new comment\n",
        "\\ No newline at end of file\n",
        "diff --git a/img.png b/img.png\n",
        "Binary files a/img.png and b/img.png differ\n",
    );
    let sections = parse_unified_diff(raw);
    let sql = section_for(&sections, "q.sql").unwrap();
    assert_eq!(sql.lines[4].kind, DiffLineKind::Remove);
    assert_eq!(sql.lines[4].text, "-- old comment");
    assert_eq!(sql.lines[5].kind, DiffLineKind::Add);
    assert_eq!(sql.lines[5].text, "++ new comment");
    assert_eq!(sql.lines[6].kind, DiffLineKind::Note);

    let img = section_for(&sections, "img.png").unwrap();
    assert_eq!(img.lines[1].kind, DiffLineKind::Note);
}

#[test]
fn parses_c_quoted_utf8_and_space_b_paths() {
    let raw = concat!(
        "diff --git \"a/\\344\\270\\255\\346\\226\\207.rs\" \"b/\\344\\270\\255\\346\\226\\207.rs\"\n",
        "--- \"a/\\344\\270\\255\\346\\226\\207.rs\"\n",
        "+++ \"b/\\344\\270\\255\\346\\226\\207.rs\"\n",
        "@@ -1 +1 @@\n",
        "-a\n",
        "+b\n",
        "diff --git a/src/a b/c.rs b/src/a b/c.rs\n",
        "--- a/src/a b/c.rs\n",
        "+++ b/src/a b/c.rs\n",
        "@@ -1 +1 @@\n",
        "-1\n",
        "+2\n",
    );
    let sections = parse_unified_diff(raw);
    assert_eq!(sections[0].path, "中文.rs");
    assert_eq!(sections[1].path, "src/a b/c.rs");
}

#[test]
fn parses_upstream_truncation_marker_without_polluting_hunk() {
    let raw = concat!(
        "diff --git a/src/big.rs b/src/big.rs\n",
        "--- a/src/big.rs\n",
        "+++ b/src/big.rs\n",
        "@@ -1,2 +1,2 @@\n",
        "-old\n",
        "+new\n",
        "... [diff truncated at 4194304 bytes]\n",
    );
    let parsed = super::parse_unified_diff_report(raw);
    assert!(parsed.truncated);
    assert_eq!(parsed.sections.len(), 1);
    assert!(
        parsed.sections[0]
            .lines
            .iter()
            .all(|l| !l.text.contains("diff truncated"))
    );

    let normal = super::parse_unified_diff_report(DIFF);
    assert!(!normal.truncated);
}
