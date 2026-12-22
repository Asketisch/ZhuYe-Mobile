//! Git 页的行级渲染：分支卡片、改动条目（可展开 diff）、提交记录。

use gpui::{AnyElement, App, Context, div, prelude::*};
use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::{ActiveTheme, Disableable, Icon, IconName, Sizable, StyledExt, Theme};
use zhuye_mobile_core::protocol::{GitLogEntry, GitStatusEntry};

use super::GitView;
use crate::ui::keyed;
use crate::ui::workspace::diff::{
    DiffLineKind, FileDiff, StatusTone, sections_for, status_code, status_tone,
};
use crate::ui::{pill, relative_time};

/// 分支名、上游与领先 / 落后，以及刷新按钮。
pub(super) fn branch_card(view: &GitView, cx: &mut Context<GitView>) -> AnyElement {
    let theme = cx.theme().clone();
    let Some(status) = view.loaded.as_ref().map(|loaded| &loaded.status) else {
        return div().into_any_element();
    };
    let ahead = (status.ahead > 0).then(|| pill(format!("领先 {}", status.ahead), theme.success));
    let behind =
        (status.behind > 0).then(|| pill(format!("落后 {}", status.behind), theme.warning));
    let pills: Vec<AnyElement> = status
        .upstream
        .iter()
        .map(|upstream| pill(upstream.clone(), theme.muted_foreground))
        .chain(ahead)
        .chain(behind)
        .collect();
    div()
        .w_full()
        .flex()
        .items_start()
        .gap_2()
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .gap_1()
                .child(
                    div().text_sm().font_semibold().truncate().child(
                        status
                            .branch
                            .clone()
                            .unwrap_or_else(|| "（游离 HEAD）".into()),
                    ),
                )
                .child(div().flex().flex_row().flex_wrap().gap_1().children(pills)),
        )
        .child(
            Button::new("git-refresh")
                .ghost()
                .small()
                .icon(IconName::RefreshCw)
                .accessibility_label("刷新")
                .disabled(view.loading)
                .on_click(cx.listener(|this, _, _, cx| this.refresh(cx))),
        )
        .into_any_element()
}

/// 一条改动：状态码、路径、行数、暂存按钮；点正文展开该文件的 diff。
pub(super) fn entry_row(
    view: &GitView,
    entry: &GitStatusEntry,
    writable: bool,
    cx: &mut Context<GitView>,
) -> AnyElement {
    let theme = cx.theme().clone();
    let code = status_code(&entry.status);
    let color = match status_tone(code) {
        StatusTone::Added => theme.success,
        StatusTone::Modified => theme.warning,
        StatusTone::Deleted | StatusTone::Conflict => theme.danger,
        StatusTone::Renamed | StatusTone::Untracked => theme.info,
    };
    let diffs = view
        .loaded
        .as_ref()
        .map(|loaded| sections_for(&loaded.diffs, &entry.path))
        .unwrap_or_default();
    let has_diff = !diffs.is_empty();
    let expanded = view.expanded.contains(&entry.path);
    let title = match entry.old_path.as_deref() {
        Some(old) if !old.is_empty() => format!("{old} → {}", entry.path),
        _ => entry.path.clone(),
    };
    let stat = match (entry.added, entry.removed) {
        (0, 0) => None,
        (added, removed) => Some(format!("+{added} −{removed}")),
    };
    let staged = entry.staged;
    let toggle_path = entry.path.clone();
    let stage_path = entry.path.clone();
    div()
        .w_full()
        .flex()
        .flex_col()
        .gap_1()
        .child(
            div()
                .flex()
                .items_center()
                .gap_2()
                .child(
                    div()
                        .id(keyed("git-entry", entry.path.clone()))
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .items_center()
                        .gap_2()
                        .p_1()
                        .rounded(theme.radius)
                        .cursor_pointer()
                        .hover(|style| style.bg(theme.accent))
                        .on_click(cx.listener(move |this, _, _, cx| this.toggle(&toggle_path, cx)))
                        .child(pill(code, color))
                        .child(div().flex_1().min_w_0().text_sm().truncate().child(title))
                        .children(stat.map(|stat| {
                            div()
                                .flex_none()
                                .text_xs()
                                .text_color(theme.muted_foreground)
                                .child(stat)
                        }))
                        .when(has_diff, |d| {
                            d.child(
                                Icon::new(if expanded {
                                    IconName::ChevronDown
                                } else {
                                    IconName::ChevronRight
                                })
                                .small()
                                .text_color(theme.muted_foreground),
                            )
                        }),
                )
                .when(writable, |d| {
                    d.child(
                        Button::new(keyed("git-stage", stage_path.clone()))
                            .ghost()
                            .small()
                            .label(if staged { "取消暂存" } else { "暂存" })
                            .disabled(view.busy)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.set_staged(stage_path.clone(), staged, cx)
                            })),
                    )
                }),
        )
        .when(expanded, |d| {
            d.child(if has_diff {
                diff_panel(&entry.path, &diffs, &theme)
            } else {
                div()
                    .ml_6()
                    .text_xs()
                    .text_color(theme.muted_foreground)
                    .child("桌面端没有返回这个文件的改动内容")
                    .into_any_element()
            })
        })
        .into_any_element()
}

/// 按文件着色显示 diff：保留增删、上下文、块头及说明行，支持横向滚动避免窄屏挤压。
fn diff_panel(path: &str, sections: &[&FileDiff], theme: &Theme) -> AnyElement {
    let lines: Vec<AnyElement> = sections
        .iter()
        .flat_map(|section| section.lines.iter())
        .filter(|line| line.kind != DiffLineKind::Meta)
        .map(|line| {
            let (marker, color, tint) = match line.kind {
                DiffLineKind::Add => ("+", theme.success, Some(theme.success)),
                DiffLineKind::Remove => ("-", theme.danger, Some(theme.danger)),
                DiffLineKind::Hunk => ("@@", theme.info, None),
                DiffLineKind::Note => ("·", theme.muted_foreground, None),
                DiffLineKind::Context => ("", theme.foreground, None),
                DiffLineKind::Meta => ("", theme.muted_foreground, None),
            };
            div()
                .flex()
                .items_start()
                .px_2()
                .when_some(tint, |d, tint| d.bg(tint.opacity(0.12)))
                .child(div().flex_none().w_5().text_color(color).child(marker))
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
    div()
        .id(keyed("git-diff", path.to_owned()))
        .ml_4()
        .p_2()
        .rounded(theme.radius)
        .border_1()
        .border_color(theme.border)
        .bg(theme.background)
        .font_family(theme.mono_font_family.clone())
        .text_size(theme.mono_font_size)
        .overflow_x_scroll()
        .flex()
        .flex_col()
        .children(lines)
        .into_any_element()
}

/// 一条提交记录。
pub(super) fn log_row(entry: &GitLogEntry, cx: &App) -> AnyElement {
    let theme = cx.theme();
    div()
        .w_full()
        .flex()
        .items_start()
        .gap_2()
        .p_3()
        .rounded(theme.radius_lg)
        .border_1()
        .border_color(theme.border)
        .bg(theme.sidebar)
        .child(pill(entry.short_hash.clone(), theme.info))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .gap_0p5()
                .child(div().text_sm().child(entry.subject.clone()))
                .child(
                    div()
                        .text_xs()
                        .text_color(theme.muted_foreground)
                        .child(format!(
                            "{} · {}",
                            entry.author,
                            relative_time(entry.timestamp)
                        )),
                ),
        )
        .into_any_element()
}
