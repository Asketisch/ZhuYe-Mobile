//! VT 解析测试：文本落格、颜色、尺寸变化与回滚。

use alacritty_terminal::index::{Column, Line};
use alacritty_terminal::term::TermMode;
use alacritty_terminal::term::cell::Flags;
use alacritty_terminal::vte::ansi::{Color, CursorShape, NamedColor};

use super::{Size, Vt};

/// 可见区第 `line` 行的文本（按当前回滚位置）。
fn grid_text(vt: &Vt, line: usize) -> String {
    let grid = vt.term().grid();
    let scrolled = Line(line as i32 - grid.display_offset() as i32);
    let row = &grid[scrolled];
    (0..vt.size().cols)
        .map(|col| row[Column(col)].c)
        .collect::<String>()
        .trim_end()
        .to_owned()
}

#[test]
fn printed_text_lands_in_the_grid() {
    let mut vt = Vt::new(Size { cols: 20, rows: 5 });
    vt.feed("hi\r\nthere");
    assert_eq!(grid_text(&vt, 0), "hi");
    assert_eq!(grid_text(&vt, 1), "there");
    // 光标停在第二行末尾。
    assert_eq!(
        vt.cursor(),
        alacritty_terminal::index::Point::new(Line(1), Column(5))
    );
}

#[test]
fn sgr_colors_and_reset() {
    let mut vt = Vt::new(Size { cols: 20, rows: 3 });
    vt.feed("\x1b[31mred\x1b[0m plain");
    let row = &vt.term().grid()[Line(0)];
    assert_eq!(row[Column(0)].fg, Color::Named(NamedColor::Red));
    assert_eq!(row[Column(4)].fg, Color::Named(NamedColor::Foreground));
    // 反显记在标记位上，绘制时才交换前景与背景。
    vt.feed("\x1b[7mX");
    let row = &vt.term().grid()[Line(0)];
    let cell = &row[Column(9)];
    assert!(cell.flags.contains(Flags::INVERSE));
    assert_eq!(cell.c, 'X');
}

#[test]
fn truecolor_and_indexed_palette() {
    let mut vt = Vt::new(Size { cols: 20, rows: 3 });
    vt.feed("\x1b[38;2;10;20;30mA\x1b[38;5;100mB");
    let row = &vt.term().grid()[Line(0)];
    assert_eq!(
        row[Column(0)].fg,
        Color::Spec(alacritty_terminal::vte::ansi::Rgb {
            r: 10,
            g: 20,
            b: 30
        })
    );
    assert_eq!(row[Column(1)].fg, Color::Indexed(100));
}

#[test]
fn resize_keeps_content_and_updates_size() {
    let mut vt = Vt::new(Size { cols: 20, rows: 5 });
    vt.feed("abc");
    assert!(vt.resize(Size { cols: 10, rows: 3 }));
    assert_eq!(vt.size(), Size { cols: 10, rows: 3 });
    assert_eq!(grid_text(&vt, 0), "abc");
    // 尺寸没变时不重复调整。
    assert!(!vt.resize(Size { cols: 10, rows: 3 }));
}

#[test]
fn scrollback_scrolls_the_view() {
    let mut vt = Vt::new(Size { cols: 20, rows: 5 });
    for n in 1..=10 {
        vt.feed(&format!("L{n}\r\n"));
    }
    assert_eq!(vt.term().grid().display_offset(), 0);
    // 5 行的屏幕放进 10 行：可见区是第 7–10 行加一个空行。
    assert_eq!(grid_text(&vt, 0), "L7");
    vt.scroll(3);
    assert_eq!(vt.term().grid().display_offset(), 3);
    assert_eq!(grid_text(&vt, 0), "L4");
    vt.scroll(-3);
    assert_eq!(vt.term().grid().display_offset(), 0);
    // 超出回滚范围时停在顶部，不会越界。
    vt.scroll(10_000);
    assert_eq!(grid_text(&vt, 0), "L1");
}

#[test]
fn alt_screen_tracks_full_screen_apps() {
    let mut vt = Vt::new(Size { cols: 20, rows: 5 });
    assert!(!vt.alt_screen());
    vt.feed("\x1b[?1049h");
    assert!(vt.alt_screen());
    // 备用屏幕里滚动不改变回滚位置，而是交给界面层去发方向键。
    vt.scroll(3);
    assert_eq!(vt.term().grid().display_offset(), 0);
    vt.feed("\x1b[?1049l");
    assert!(!vt.alt_screen());
}

#[test]
fn cursor_style_follows_escapes() {
    let mut vt = Vt::new(Size { cols: 10, rows: 3 });
    assert_eq!(vt.term().cursor_style().shape, CursorShape::Block);
    vt.feed("\x1b[3 q");
    assert_eq!(vt.term().cursor_style().shape, CursorShape::Underline);
    // 隐藏光标。
    vt.feed("\x1b[?25l");
    assert!(!vt.term().mode().contains(TermMode::SHOW_CURSOR));
}

#[test]
fn visible_text_returns_the_viewport_with_scrollback() {
    let mut vt = Vt::new(Size { cols: 20, rows: 3 });
    // 最后一行不带换行，光标停在 L6 上，可见区正好是 L4..L6。
    for i in 1..=5 {
        vt.feed(&format!("L{i}\r\n"));
    }
    vt.feed("L6");
    let text = vt.visible_text();
    assert!(text.contains("L4"));
    assert!(text.contains("L5"));
    assert!(text.contains("L6"));
    assert!(!text.contains("L1"));

    // 回滚到顶部：可见区变成最前面的行。
    vt.scroll(10_000);
    let top = vt.visible_text();
    assert!(top.starts_with("L1"));
    assert!(!top.contains("L6"));
}

#[test]
fn clear_screen_recovers_mid_escape_and_reset_exits_alt_screen() {
    let mut vt = Vt::new(Size { cols: 20, rows: 4 });
    vt.feed("hello\x1b["); // 故意留一个未结束的 CSI 序列。
    vt.clear_screen();
    assert_eq!(vt.visible_text(), "");
    assert_eq!(vt.cursor(), alacritty_terminal::index::Point::default());

    vt.feed("\x1b[?1049h\x1b[?1h\x1b[?25l");
    assert!(vt.alt_screen());
    assert!(vt.app_cursor());
    vt.reset();
    assert!(!vt.alt_screen());
    assert!(!vt.app_cursor());
    assert!(vt.term().mode().contains(TermMode::SHOW_CURSOR));
}

#[test]
fn visible_text_keeps_wide_and_zerowidth_chars() {
    let mut vt = Vt::new(Size { cols: 10, rows: 2 });
    vt.feed("中文e\u{0301}");
    assert_eq!(vt.visible_text(), "中文e\u{0301}");
}
