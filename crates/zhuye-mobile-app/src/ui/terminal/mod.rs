//! 远程终端：`/v1/ws/pty` + 本地 VT 解析 + 自绘等宽网格 + 输入栏。
//!
//! 手机只是显示与输入：shell 跑在桌面端，这里解析它输出的转义序列并把按键发回去。

mod input_bar;
mod palette;
mod term_render;
mod term_screen;
mod term_view;
mod vt;

pub use term_view::TerminalView;
