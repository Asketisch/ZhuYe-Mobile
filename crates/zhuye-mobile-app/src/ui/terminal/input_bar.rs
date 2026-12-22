//! 终端输入栏：单行横滑实体键帽条 + 胶囊命令输入框。
//!
//! 回车把整行加上 `\r` 发给桌面端的 shell（与 PWA 一致）：中文输入法的组字过程留在输入框里，
//! 不会把拼音漏进终端。快捷键直接发原始字节；方向键按当前光标模式选序列。

use gpui::{AnyElement, Context, Div, div, prelude::*, px};
use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::{ActiveTheme, Icon, IconName, Sizable, input::Input};

use super::term_view::TerminalView;
use crate::theme::{self, COMPOSER_RADIUS};

/// 方向键枚举（消除对 `seq[2]` 字节下标的隐式假设）。
#[derive(Clone, Copy)]
pub(super) enum ArrowDir {
    Up,
    Down,
    Left,
    Right,
}

impl ArrowDir {
    pub(super) fn sequence(self, app_cursor: bool) -> &'static [u8] {
        match (app_cursor, self) {
            (false, Self::Up) => b"\x1b[A",
            (false, Self::Down) => b"\x1b[B",
            (false, Self::Right) => b"\x1b[C",
            (false, Self::Left) => b"\x1b[D",
            (true, Self::Up) => b"\x1bOA",
            (true, Self::Down) => b"\x1bOB",
            (true, Self::Right) => b"\x1bOC",
            (true, Self::Left) => b"\x1bOD",
        }
    }
}

/// 一个快捷键。
#[derive(Clone, Copy)]
pub(super) enum Key {
    /// 固定的字节序列。
    Raw(&'static [u8]),
    /// 方向键，应用光标模式下换成 `SS3`。
    Arrow(ArrowDir),
    /// 本地清屏，不发给桌面端。
    Clear,
    /// 复制可见区域文本（含滚动回看位置）到剪贴板，不发给桌面端。
    CopyScreen,
}

/// 单行横滑常用键帽（复制位于顶栏，这里保留高频控制键、方向键、常用符号与本地清屏）。
const KEYS: &[(&str, &str, Key)] = &[
    ("term-key-esc", "Esc", Key::Raw(b"\x1b")),
    ("term-key-tab", "Tab", Key::Raw(b"\t")),
    ("term-key-ctrl-c", "^C", Key::Raw(b"\x03")),
    ("term-key-ctrl-d", "^D", Key::Raw(b"\x04")),
    ("term-key-up", "↑", Key::Arrow(ArrowDir::Up)),
    ("term-key-down", "↓", Key::Arrow(ArrowDir::Down)),
    ("term-key-left", "←", Key::Arrow(ArrowDir::Left)),
    ("term-key-right", "→", Key::Arrow(ArrowDir::Right)),
    ("term-key-pipe", "|", Key::Raw(b"|")),
    ("term-key-slash", "/", Key::Raw(b"/")),
    ("term-key-dash", "-", Key::Raw(b"-")),
    ("term-key-tilde", "~", Key::Raw(b"~")),
    ("term-key-home", "Home", Key::Raw(b"\x1b[H")),
    ("term-key-end", "End", Key::Raw(b"\x1b[F")),
    ("term-key-clear", "清屏", Key::Clear),
];

pub(super) fn reconnect_button(cx: &mut Context<TerminalView>) -> Div {
    div().flex_none().child(
        Button::new("term-reconnect")
            .outline()
            .small()
            .label("重新连接")
            .on_click(cx.listener(|this, _, _, cx| this.reconnect(cx))),
    )
}

pub(super) fn render(view: &TerminalView, cx: &mut Context<TerminalView>) -> AnyElement {
    let p = theme::palette();
    let mono = cx.theme().mono_font_family.clone();
    let connected = view.is_open();
    let input = view.input.clone();
    let keys = KEYS.iter().map(|(id, label, key)| {
        // 「清屏」只作用于本地缓冲，断开时也可用；其余键需要连接。
        let enabled = connected || matches!(key, Key::Clear);
        let key = *key;
        div()
            .id(*id)
            .flex_none()
            .h(px(30.0))
            .min_w(px(34.0))
            .px(px(10.0))
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(8.0))
            .border_1()
            .border_color(p.line)
            .bg(p.surface_2)
            .font_family(mono.clone())
            .text_xs()
            .text_color(if enabled { p.fg_2 } else { p.fg_4 })
            .when(!enabled, |d| d.opacity(0.48))
            .when(enabled, |d| {
                d.cursor_pointer()
                    .hover(|s| s.bg(p.surface_3).border_color(p.line_strong))
                    .on_click(cx.listener(move |this, _, _, cx| this.send_key(key, cx)))
            })
            .child(*label)
    });
    div()
        .flex_none()
        .flex()
        .flex_col()
        .gap(px(8.0))
        .pt(px(6.0))
        .pb(px(10.0))
        .bg(p.bg_2)
        .border_t_1()
        .border_color(p.line_subtle)
        .child(
            div()
                .id("term-keys-scroll")
                .w_full()
                .overflow_x_scroll()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(6.0))
                .px(px(10.0))
                .children(keys),
        )
        .child(
            div().px(px(10.0)).child(
                div()
                    .w_full()
                    .min_h(px(44.0))
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap_2()
                    .pl(px(14.0))
                    .pr(px(5.0))
                    .py(px(4.0))
                    .rounded(px(COMPOSER_RADIUS))
                    .border_1()
                    .border_color(p.line)
                    .bg(p.surface)
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(Input::new(&input).appearance(false)),
                    )
                    .child(
                        div()
                            .id("term-send")
                            .w(px(34.0))
                            .h(px(34.0))
                            .flex_none()
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded_full()
                            .bg(if connected { p.accent } else { p.fill })
                            .text_color(if connected { p.on_accent } else { p.fg_4 })
                            .when(connected, |d| {
                                d.cursor_pointer().hover(|s| s.bg(p.accent_hover)).on_click(
                                    cx.listener(|this, _, window, cx| this.send_line(window, cx)),
                                )
                            })
                            .child(Icon::new(IconName::ArrowUp).small()),
                    ),
            ),
        )
        .into_any_element()
}
