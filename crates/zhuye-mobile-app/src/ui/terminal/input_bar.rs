//! 终端输入栏：常用控制键 + 一行文本框。
//!
//! 回车把整行加上 `\r` 发给桌面端的 shell（与 PWA 一致）：中文输入法的组字过程留在输入框里，
//! 不会把拼音漏进终端。快捷键直接发原始字节；方向键按当前光标模式选序列。

use gpui::{AnyElement, Context, Div, div, prelude::*};
use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::{ActiveTheme, Disableable, Sizable, input::Input};

use super::term_view::TerminalView;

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

/// 与 PWA 的快捷键一致，另外补了左右方向键与复制。
const KEYS: &[(&str, &str, Key)] = &[
    ("term-key-ctrl-c", "Ctrl+C", Key::Raw(b"\x03")),
    ("term-key-ctrl-d", "Ctrl+D", Key::Raw(b"\x04")),
    ("term-key-esc", "Esc", Key::Raw(b"\x1b")),
    ("term-key-tab", "Tab", Key::Raw(b"\t")),
    ("term-key-up", "↑", Key::Arrow(ArrowDir::Up)),
    ("term-key-down", "↓", Key::Arrow(ArrowDir::Down)),
    ("term-key-left", "←", Key::Arrow(ArrowDir::Left)),
    ("term-key-right", "→", Key::Arrow(ArrowDir::Right)),
    ("term-key-copy", "复制", Key::CopyScreen),
    ("term-key-clear", "清屏", Key::Clear),
];

pub(super) fn reconnect_button(cx: &mut Context<TerminalView>) -> Div {
    div().child(
        Button::new("term-reconnect")
            .outline()
            .small()
            .label("重新连接")
            .on_click(cx.listener(|this, _, _, cx| this.reconnect(cx))),
    )
}

pub(super) fn render(view: &TerminalView, cx: &mut Context<TerminalView>) -> AnyElement {
    let theme = cx.theme().clone();
    let connected = view.is_open();
    let input = view.input.clone();
    let keys = KEYS.iter().map(|(id, label, key)| {
        // 「复制」与「清屏」只作用于本地缓冲，断开时也可用；其余键需要连接。
        let local_only = matches!(key, Key::CopyScreen | Key::Clear);
        div().flex_none().child(
            Button::new(*id)
                .outline()
                .small()
                .label(*label)
                .disabled(!connected && !local_only)
                .on_click(cx.listener(move |this, _, _, cx| this.send_key(*key, cx))),
        )
    });
    div()
        .flex_none()
        .flex()
        .flex_col()
        .gap_1p5()
        .px_3()
        .pt_1p5()
        .pb_2()
        .border_t_1()
        .border_color(theme.border)
        .child(
            // 快捷键多到一行放不下（手机宽度约 390–412pt）：自动换行而不是横向滚动，
            // 保证「复制」「清屏」这类常用键不需要横向滑动就能点到。
            div()
                .flex_none()
                .flex()
                .flex_row()
                .flex_wrap()
                .gap_1p5()
                .py_0p5()
                .children(keys),
        )
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap_2()
                .child(div().flex_1().min_w_0().child(Input::new(&input)))
                .child(
                    Button::new("term-send")
                        .primary()
                        .small()
                        .label("发送")
                        .disabled(!connected)
                        .on_click(cx.listener(|this, _, window, cx| this.send_line(window, cx))),
                ),
        )
        .into_any_element()
}
