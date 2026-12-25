//! Git 页的行级渲染：分支卡片、改动条目（可展开 diff）、提交记录。

use gpui::{AnyElement, App, Context, div, prelude::*, px, relative};
use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::{ActiveTheme, Disableable, Icon, IconName, Sizable, StyledExt};
use zhuye_mobile_core::protocol::{GitLogEntry, GitStatusEntry};

use super::GitView;
use crate::theme;
use crate::ui::workspace::diff::{
    DiffLineKind, FileDiff, StatusTone, sections_for, status_code, status_tone,
};
use crate::ui::{card, code_surface, icon_tile, keyed, pill, relative_time};

/// 分支名、上游与领先 / 落后，以及右上角刷新图标按钮。
pub(super) fn branch_card(view: &GitView, cx: &mut Context<GitView>) -> AnyElement {
    let p = theme::palette();
    let mono = cx.theme().mono_font_family.clone();
    let Some(status) = view.loaded.as_ref().map(|loaded| &loaded.status) else {
        return div().into_any_element();
    };
    let ahead = (status.ahead > 0).then(|| pill(format!("↑ {}", status.ahead), p.ok));
    let behind = (status.behind > 0).then(|| pill(format!("↓ {}", status.behind), p.warn));
    let pills: Vec<AnyElement> = status
        .upstream
        .iter()
        .map(|upstream| pill(upstream.clone(), p.fg_3))
        .chain(ahead)
        .chain(behind)
        .collect();
    card(cx)
        .child(
            div()
                .w_full()
                .flex()
                .items_center()
                .gap(px(12.0))
                .child(icon_tile(
                    Icon::new(IconName::Github).small(),
                    p.ok.opacity(0.14),
                    p.ok,
                    38.0,
                ))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .gap(px(3.0))
                        .child(
                            div()
                                .font_family(mono)
                                .text_sm()
                                .font_semibold()
                                .text_color(p.fg)
                                .truncate()
                                .child(
                                    status
                                        .branch
                                        .clone()
                                        .unwrap_or_else(|| "（游离 HEAD）".into()),
                                ),
                        )
                        .when(!pills.is_empty(), |d| {
                            d.child(
                                div()
                                    .flex()
                                    .flex_row()
                                    .flex_wrap()
                                    .gap(px(5.0))
                                    .children(pills),
                            )
                        }),
                )
                .child(
                    Button::new("git-refresh")
                        .ghost()
                        .small()
                        .icon(IconName::RefreshCw)
                        .accessibility_label("刷新")
                        .disabled(view.loading)
                        .loading(view.loading)
                        .on_click(cx.listener(|this, _, _, cx| this.refresh(cx))),
                ),
        )
        .into_any_element()
}

/// 一条改动（位于分组卡片内）：状态码、等宽路径、增删行数、暂存按钮；点正文展开 diff。
pub(super) fn entry_row(
    view: &GitView,
    entry: &GitStatusEntry,
    writable: bool,
    cx: &mut Context<GitView>,
) -> AnyElement {
    let p = theme::palette();
    let mono = cx.theme().mono_font_family.clone();
    let code = status_code(&entry.status);
    let color = match status_tone(code) {
        StatusTone::Added => p.ok,
        StatusTone::Modified => p.warn,
        StatusTone::Deleted | StatusTone::Conflict => p.danger,
        StatusTone::Renamed | StatusTone::Untracked => p.info,
    };
    let diffs = view
        .loaded
        .as_ref()
        .map(|loaded| sections_for(&loaded.diffs, &entry.path))
        .unwrap_or_default();
    let has_diff = !diffs.is_empty();
    let staged = entry.staged;
    let row_key = format!("{}:{}", u8::from(staged), entry.path);
    let expanded = view.expanded.contains(&(staged, entry.path.clone()));
    let title = match entry.old_path.as_deref() {
        Some(old) if !old.is_empty() => format!("{old} → {}", entry.path),
        _ => entry.path.clone(),
    };
    let toggle_path = entry.path.clone();
    let stage_path = entry.path.clone();
    let stage_key = row_key.clone();
    div()
        .w_full()
        .flex()
        .flex_col()
        .child(
            div()
                .min_h(px(44.0))
                .flex()
                .items_center()
                .gap(px(6.0))
                .px(px(10.0))
                .py(px(6.0))
                .child(
                    div()
                        .id(keyed("git-entry", row_key))
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .items_center()
                        .gap(px(8.0))
                        .p(px(4.0))
                        .rounded(px(8.0))
                        .cursor_pointer()
                        .hover(|style| style.bg(p.surface_2))
                        .on_click(
                            cx.listener(move |this, _, _, cx| {
                                this.toggle(staged, &toggle_path, cx)
                            }),
                        )
                        .child(pill(code, color))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .font_family(mono.clone())
                                .text_xs()
                                .text_color(p.fg)
                                .truncate()
                                .child(title),
                        )
                        .when(entry.added > 0 || entry.removed > 0, |d| {
                            d.child(crate::ui::motion::diff_ratio_bar(
                                entry.added as u64,
                                entry.removed as u64,
                                32.0,
                                4.0,
                            ))
                        })
                        .when(entry.added > 0, |d| {
                            d.child(
                                div()
                                    .flex_none()
                                    .font_family(mono.clone())
                                    .text_size(px(11.0))
                                    .text_color(p.ok)
                                    .child(format!("+{}", entry.added)),
                            )
                        })
                        .when(entry.removed > 0, |d| {
                            d.child(
                                div()
                                    .flex_none()
                                    .font_family(mono.clone())
                                    .text_size(px(11.0))
                                    .text_color(p.danger)
                                    .child(format!("−{}", entry.removed)),
                            )
                        })
                        .when(has_diff, |d| {
                            d.child(
                                Icon::new(if expanded {
                                    IconName::ChevronDown
                                } else {
                                    IconName::ChevronRight
                                })
                                .xsmall()
                                .flex_none()
                                .text_color(p.fg_4),
                            )
                        }),
                )
                .when(writable, |d| {
                    d.child(
                        Button::new(keyed("git-stage", stage_key))
                            .ghost()
                            .xsmall()
                            .label(if staged { "取消" } else { "暂存" })
                            .disabled(view.busy)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.set_staged(stage_path.clone(), staged, cx)
                            })),
                    )
                }),
        )
        .when(expanded, |d| {
            d.child(div().px(px(10.0)).pb(px(10.0)).child(if has_diff {
                diff_panel(staged, &entry.path, &diffs, mono)
            } else {
                div()
                    .px(px(6.0))
                    .text_xs()
                    .text_color(p.fg_4)
                    .child("桌面端没有返回这个文件的改动内容")
                    .into_any_element()
            }))
        })
        .into_any_element()
}

/// 单文件展开 Diff 最多渲染的行数，防止超大改动拖慢界面。
const MAX_DIFF_LINES: usize = 500;

/// 凹陷 `#151514` Diff 面板：增删行 14% 柔和底色，12px 等宽字体与横向滚动。
fn diff_panel(
    staged: bool,
    path: &str,
    sections: &[&FileDiff],
    mono: gpui::SharedString,
) -> AnyElement {
    let p = theme::palette();
    let all_lines: Vec<_> = sections
        .iter()
        .flat_map(|section| section.lines.iter())
        .filter(|line| line.kind != DiffLineKind::Meta)
        .collect();
    let omitted = all_lines.len().saturating_sub(MAX_DIFF_LINES);
    let mut lines: Vec<AnyElement> = all_lines
        .into_iter()
        .take(MAX_DIFF_LINES)
        .map(|line| {
            let (marker, color, tint) = match line.kind {
                DiffLineKind::Add => ("+", p.diff_add, Some(p.diff_add)),
                DiffLineKind::Remove => ("-", p.diff_del, Some(p.diff_del)),
                DiffLineKind::Hunk => ("@@", p.info, Some(p.info.opacity(0.6))),
                DiffLineKind::Note => ("·", p.fg_4, None),
                DiffLineKind::Context => ("", p.fg_2, None),
                DiffLineKind::Meta => ("", p.fg_4, None),
            };
            div()
                .flex()
                .items_start()
                .px(px(8.0))
                .py(px(1.0))
                .when_some(tint, |d, tint| d.bg(tint.opacity(0.14)))
                .child(
                    div()
                        .flex_none()
                        .w(px(18.0))
                        .text_color(color)
                        .child(marker),
                )
                .child(
                    div()
                        .flex_none()
                        .whitespace_nowrap()
                        .text_color(color)
                        .child(line.text.clone()),
                )
                .into_any_element()
        })
        .collect();
    if omitted > 0 {
        lines.push(
            div()
                .px(px(8.0))
                .py(px(4.0))
                .text_color(p.fg_4)
                .child(format!(
                    "…（已省略剩余 {omitted} 行，请在桌面端查看完整改动）"
                ))
                .into_any_element(),
        );
    }
    code_surface()
        .overflow_hidden()
        .child(
            div()
                .id(keyed("git-diff", format!("{}:{}", u8::from(staged), path)))
                .w_full()
                .py(px(6.0))
                .font_family(mono)
                .text_size(px(12.0))
                .line_height(relative(1.45))
                .overflow_x_scroll()
                .flex()
                .flex_col()
                .children(lines),
        )
        .into_any_element()
}

/// 分组容器内的一条提交记录。
pub(super) fn log_row(entry: &GitLogEntry, cx: &App) -> AnyElement {
    let p = theme::palette();
    let mono = cx.theme().mono_font_family.clone();
    div()
        .w_full()
        .flex()
        .items_start()
        .gap(px(10.0))
        .px(px(14.0))
        .py(px(11.0))
        .child(
            div()
                .flex_none()
                .px(px(6.0))
                .py(px(2.0))
                .rounded(px(6.0))
                .bg(p.accent_bg)
                .font_family(mono)
                .text_size(px(11.0))
                .text_color(p.accent)
                .child(entry.short_hash.clone()),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .gap(px(3.0))
                .child(
                    div()
                        .text_sm()
                        .text_color(p.fg)
                        .child(entry.subject.clone()),
                )
                .child(div().text_xs().text_color(p.fg_4).child(format!(
                    "{} · {}",
                    entry.author,
                    relative_time(entry.timestamp)
                ))),
        )
        .into_any_element()
}
