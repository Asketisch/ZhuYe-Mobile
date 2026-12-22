//! VT 解析与终端网格：把桌面端 shell 的输出喂给 `alacritty_terminal`（与桌面端同一个解析器），
//! 界面层只负责把格子画出来。这里不涉及任何像素，布局尺寸由 [`Size`] 的行列数表达。

use alacritty_terminal::event::VoidListener;
use alacritty_terminal::grid::{Dimensions, Scroll};
use alacritty_terminal::index::{Line, Point};
use alacritty_terminal::term::{Config, Term, TermMode, cell};
use alacritty_terminal::vte::ansi::{Processor, StdSyncHandler};

/// 回滚缓冲的行数上限。
const HISTORY: usize = 10_000;

/// 网格的行列数。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Size {
    pub cols: usize,
    pub rows: usize,
}

impl Dimensions for Size {
    fn total_lines(&self) -> usize {
        self.rows + HISTORY
    }

    fn screen_lines(&self) -> usize {
        self.rows
    }

    fn columns(&self) -> usize {
        self.cols
    }
}

/// 一台「虚拟终端」：解析器 + 网格。
pub(super) struct Vt {
    term: Term<VoidListener>,
    parser: Processor<StdSyncHandler>,
    size: Size,
}

impl Vt {
    pub(super) fn new(size: Size) -> Self {
        let config = Config {
            scrolling_history: HISTORY,
            ..Config::default()
        };
        Self {
            term: Term::new(config, &size, VoidListener),
            parser: Processor::new(),
            size,
        }
    }

    pub(super) fn size(&self) -> Size {
        self.size
    }

    pub(super) fn term(&self) -> &Term<VoidListener> {
        &self.term
    }

    /// 喂入一段输出（转义序列在这里被消化）。
    pub(super) fn feed(&mut self, text: &str) {
        self.parser.advance(&mut self.term, text.as_bytes());
    }

    /// 调整行列数；尺寸没变时什么也不做。返回是否真的变了。
    pub(super) fn resize(&mut self, size: Size) -> bool {
        if size == self.size {
            return false;
        }
        self.size = size;
        self.term.resize(size);
        true
    }

    /// 在回滚缓冲里移动视图：正数向上翻，负数向下翻。全屏应用（备用屏幕）里没有回滚，忽略。
    pub(super) fn scroll(&mut self, lines: i32) {
        if lines == 0 || self.alt_screen() {
            return;
        }
        self.term.scroll_display(Scroll::Delta(lines));
    }

    pub(super) fn scroll_to_bottom(&mut self) {
        self.term.scroll_display(Scroll::Bottom);
    }

    /// 当前向上回看的历史行数（0 表示在底部最新输出）。
    pub(super) fn display_offset(&self) -> usize {
        self.term.grid().display_offset()
    }

    /// 是否处在备用屏幕（vim、top 这类全屏应用）。
    pub(super) fn alt_screen(&self) -> bool {
        self.term.mode().contains(TermMode::ALT_SCREEN)
    }

    /// 光标在可见区域里的位置（行从 0 开始）。
    pub(super) fn cursor(&self) -> Point {
        self.term.grid().cursor.point
    }

    /// 应用光标模式（DECCKM）：方向键要发 `SS3` 序列而不是 CSI。
    pub(super) fn app_cursor(&self) -> bool {
        self.term.mode().contains(TermMode::APP_CURSOR)
    }

    /// 彻底重置终端状态（重连时使用）：清掉备用屏幕、光标模式、滚动区、残余解析态与历史。
    pub(super) fn reset(&mut self) {
        *self = Self::new(self.size);
    }

    /// 本地清屏：重置解析器、清掉回滚缓冲与可见区域，光标回到左上角（不经 VT 解析器以免被残余转义吞掉）。
    pub(super) fn clear_screen(&mut self) {
        self.parser = Processor::new();
        self.term.scroll_display(Scroll::Bottom);
        let default_cell = cell::Cell::default();
        let grid = self.term.grid_mut();
        grid.clear_history();
        for row in 0..self.size.rows as i32 {
            grid[Line(row)].reset(&default_cell);
        }
        grid.cursor.point = Point::default();
        grid.cursor.input_needs_wrap = false;
    }

    /// 可见区域（含滚动回看位置）的纯文本，供「复制」使用。
    /// 宽字符占位格不产出；保留组合/ZWJ 零宽字符，合并软换行，去掉行尾空白与首尾空行。
    pub(super) fn visible_text(&self) -> String {
        let grid = self.term.grid();
        let offset = grid.display_offset();
        let rows = self.size.rows;
        let mut lines: Vec<String> = vec![String::new(); rows];
        let mut wrapped: Vec<bool> = vec![false; rows];
        for indexed in grid.display_iter() {
            let row = (indexed.point.line.0 + offset as i32) as usize;
            let Some(line) = lines.get_mut(row) else {
                break;
            };
            let cell = indexed.cell;
            if indexed.point.column.0 + 1 == self.size.cols
                && cell.flags.contains(cell::Flags::WRAPLINE)
            {
                wrapped[row] = true;
            }
            if cell
                .flags
                .intersects(cell::Flags::WIDE_CHAR_SPACER | cell::Flags::LEADING_WIDE_CHAR_SPACER)
            {
                continue;
            }
            line.push(cell.c);
            if let Some(zero) = cell.zerowidth() {
                line.extend(zero);
            }
        }
        let mut out = String::new();
        for (i, line) in lines.iter().enumerate() {
            if wrapped[i] {
                out.push_str(line);
            } else {
                out.push_str(line.trim_end());
                if i + 1 < rows {
                    out.push('\n');
                }
            }
        }
        out.trim_matches('\n').to_owned()
    }
}

#[cfg(test)]
#[path = "vt_tests.rs"]
mod tests;
