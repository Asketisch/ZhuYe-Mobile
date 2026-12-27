//! 终端网格的绘制：按等宽单元格排版，处理 ANSI 颜色、反显、粗体、下划线、宽字符与高对比琥珀光标。
//!
//! 调色板已拆至 [`super::palette`]；尺寸计算（[`Metrics`]、[`fit`]）不依赖网格内容，单独可测。

use alacritty_terminal::term::TermMode;
use alacritty_terminal::term::cell::{Cell, Flags};
use alacritty_terminal::term::color::Colors;
use alacritty_terminal::vte::ansi::{Color, CursorShape, NamedColor};
use gpui::{
    App, Bounds, Font, FontStyle, FontWeight, Hsla, Pixels, Size, StrikethroughStyle, TextAlign,
    TextRun, UnderlineStyle, Window, fill, outline, point, px,
};
use gpui_kit::component::ActiveTheme;

use super::palette::{Palette, resolve};
use super::vt::{Size as GridSize, Vt};

/// 等宽字体的度量：一个单元格的宽高。整张网格共用，保证列对齐。
#[derive(Clone)]
pub(super) struct Metrics {
    pub font: Font,
    pub font_size: Pixels,
    pub cell_w: Pixels,
    pub line_h: Pixels,
}

impl Metrics {
    /// 按指定逻辑字号测量主题等宽字体的单元格尺寸（取 `'M'` 与 `'0'` 较宽者）。
    pub fn measure(cx: &App, font_size: f32) -> Self {
        let theme = cx.theme();
        let font = Font {
            family: theme.mono_font_family.clone(),
            features: Default::default(),
            fallbacks: None,
            weight: FontWeight::NORMAL,
            style: FontStyle::Normal,
        };
        let size_px = px(font_size);
        let text_system = cx.text_system();
        let font_id = text_system.resolve_font(&font);
        let advance = |ch: char| {
            text_system
                .advance(font_id, size_px, ch)
                .map(|a| a.width)
                .ok()
        };
        let cell_w = advance('M')
            .into_iter()
            .chain(advance('0'))
            .fold(px(0.), Pixels::max);
        let cell_w = if cell_w > px(0.) {
            cell_w
        } else {
            px(font_size * 0.6)
        }
        .max(px(4.));
        Self {
            font,
            font_size: size_px,
            cell_w,
            line_h: px((font_size * 1.38).round().max(1.0)),
        }
    }
}

/// 网格四周的留白。
pub(super) const PAD: Pixels = px(8.);

/// 一块区域能放下的行列数（下限对齐服务端 10×4；未完成有效布局时返回 `None`）。
pub(super) fn fit(area: Size<Pixels>, metrics: &Metrics) -> Option<GridSize> {
    if !(area.width > px(0.) && area.height > px(0.)) {
        return None;
    }
    let min_cols = zhuye_mobile_core::ws::MIN_PTY_COLS as f32;
    let min_rows = zhuye_mobile_core::ws::MIN_PTY_ROWS as f32;
    let cols = ((area.width - PAD * 2.) / metrics.cell_w)
        .floor()
        .max(min_cols) as usize;
    let rows = ((area.height - PAD * 2.) / metrics.line_h)
        .floor()
        .max(min_rows) as usize;
    Some(GridSize { cols, rows })
}

/// 单元格最终的前景、背景与文字样式。
struct Style {
    bg: Hsla,
    run: TextRun,
}

fn style_of(cell: &Cell, base: &Font, colors: &Colors, palette: &Palette) -> Style {
    let flags = cell.flags;
    let (mut fg, fg_dimmed) = resolve(cell.fg, colors, palette);
    let (mut bg, _) = resolve(cell.bg, colors, palette);
    if flags.contains(Flags::INVERSE) {
        std::mem::swap(&mut fg, &mut bg);
    }
    if flags.contains(Flags::DIM) && !fg_dimmed {
        fg = fg.opacity(0.66);
    }
    let underline = flags
        .intersects(
            Flags::UNDERLINE
                | Flags::DOUBLE_UNDERLINE
                | Flags::DOTTED_UNDERLINE
                | Flags::DASHED_UNDERLINE,
        )
        .then(|| UnderlineStyle {
            thickness: px(1.),
            color: Some(fg),
            wavy: false,
        })
        .or_else(|| {
            flags.contains(Flags::UNDERCURL).then(|| UnderlineStyle {
                thickness: px(1.),
                color: Some(fg),
                wavy: true,
            })
        });
    let run = TextRun {
        len: 0,
        font: Font {
            weight: if flags.intersects(Flags::BOLD) {
                FontWeight::BOLD
            } else {
                base.weight
            },
            style: if flags.contains(Flags::ITALIC) {
                FontStyle::Italic
            } else {
                base.style
            },
            ..base.clone()
        },
        color: fg,
        background_color: None,
        underline,
        strikethrough: flags
            .contains(Flags::STRIKEOUT)
            .then(|| StrikethroughStyle {
                thickness: px(1.),
                color: Some(fg),
            }),
    };
    Style { bg, run }
}

/// 一段可以整体排版的文本：普通字符按单元格宽度强制对齐，宽字符单独成段。
struct Segment {
    col: usize,
    cells: usize,
    wide: bool,
    text: String,
    runs: Vec<TextRun>,
}

/// 实心块状光标盖住的字符，用于在琥珀光标上方以深色反显重绘。
struct CursorGlyph {
    text: String,
    wide: bool,
    run: TextRun,
}

/// 一行的绘制数据。
#[derive(Default)]
struct RowPaint {
    segments: Vec<Segment>,
    /// 每个单元格的背景色；`None` 表示默认背景。
    backgrounds: Vec<Option<Hsla>>,
}

/// 把可见区域的单元格整理成逐行的绘制数据。
///
/// 必须走 `display_iter`：回滚浏览时可见区是历史里的一段，按行号直接索引网格会拿错行。
fn collect_rows(
    vt: &Vt,
    base: &Font,
    colors: &Colors,
    palette: &Palette,
    cursor_block: Option<(usize, usize)>,
) -> (Vec<RowPaint>, Option<CursorGlyph>) {
    let grid = vt.term().grid();
    let offset = grid.display_offset();
    let mut rows: Vec<RowPaint> = (0..vt.size().rows).map(|_| RowPaint::default()).collect();
    let mut cursor_glyph = None;
    for indexed in grid.display_iter() {
        let row = (indexed.point.line.0 + offset as i32) as usize;
        let col = indexed.point.column.0;
        let Some(paint) = rows.get_mut(row) else {
            break;
        };
        let cell: &Cell = indexed.cell;
        let has_decoration = cell.flags.intersects(
            Flags::UNDERLINE
                | Flags::DOUBLE_UNDERLINE
                | Flags::UNDERCURL
                | Flags::DOTTED_UNDERLINE
                | Flags::DASHED_UNDERLINE
                | Flags::STRIKEOUT,
        );
        let is_blank = cell.c == ' ' && cell.zerowidth().is_none() && !has_decoration;
        let is_default_bg = cell.bg == Color::Named(NamedColor::Background)
            && colors[NamedColor::Background as usize].is_none()
            && !cell.flags.contains(Flags::INVERSE);
        if is_blank && is_default_bg {
            paint.backgrounds.push(None);
            continue;
        }
        let style = style_of(cell, base, colors, palette);
        paint
            .backgrounds
            .push((style.bg != palette.bg).then_some(style.bg));
        // 宽字符右侧的占位格与纯空白单元不产出文字段；带下划线/删除线的空格必须保留以免断线。
        if cell
            .flags
            .intersects(Flags::WIDE_CHAR_SPACER | Flags::LEADING_WIDE_CHAR_SPACER)
            || cell.flags.contains(Flags::HIDDEN)
            || is_blank
        {
            continue;
        }
        let mut text = String::with_capacity(4);
        text.push(cell.c);
        if let Some(zero) = cell.zerowidth() {
            text.extend(zero);
        }
        let wide = cell.flags.contains(Flags::WIDE_CHAR);
        let mut run = style.run;
        run.len = text.len();
        if cursor_block == Some((row, col)) {
            let mut inv_run = run.clone();
            inv_run.color = palette.cursor_fg;
            cursor_glyph = Some(CursorGlyph {
                text: text.clone(),
                wide,
                run: inv_run,
            });
        }
        match paint.segments.last_mut() {
            // 相邻的普通字符合成一段，样式变化用多个 TextRun 表达。
            Some(last) if !wide && !last.wide && last.col + last.cells == col => {
                last.cells += 1;
                last.text.push_str(&text);
                last.runs.push(run);
            }
            _ => paint.segments.push(Segment {
                col,
                cells: if wide { 2 } else { 1 },
                wide,
                text,
                runs: vec![run],
            }),
        }
    }
    (rows, cursor_glyph)
}

/// 画整张网格：先铺背景，再逐行排文字，最后画高对比琥珀光标（实心块状光标反显重绘字符）。
pub(super) fn paint(
    vt: &Vt,
    area: Bounds<Pixels>,
    metrics: &Metrics,
    palette: &Palette,
    window: &mut Window,
    cx: &mut App,
) {
    let term = vt.term();
    let colors = term.colors();
    window.paint_quad(fill(area, palette.bg));
    let origin = area.origin + point(PAD, PAD);
    let grid = term.grid();
    let cursor = vt.cursor();
    let cursor_shape = term.cursor_style().shape;
    let show_cursor = term.mode().contains(TermMode::SHOW_CURSOR)
        && grid.display_offset() == 0
        && (0..vt.size().rows).contains(&(cursor.line.0 as usize));
    let cursor_block = (show_cursor && cursor_shape == CursorShape::Block)
        .then_some((cursor.line.0 as usize, cursor.column.0));
    let (rows, cursor_glyph) = collect_rows(vt, &metrics.font, colors, palette, cursor_block);

    for (r, row) in rows.iter().enumerate() {
        let top = origin.y + metrics.line_h * r as f32;
        let backgrounds = &row.backgrounds;
        // 连续同色的背景合并成一块，少画一些矩形。
        let mut start: Option<(usize, Hsla)> = None;
        for (c, bg) in backgrounds.iter().enumerate() {
            match (start, bg) {
                (None, Some(bg)) => start = Some((c, *bg)),
                (Some((from, color)), Some(bg)) if bg != &color => {
                    paint_bg(origin.x, top, from, c, metrics, color, window);
                    start = Some((c, *bg));
                }
                (Some((from, color)), None) => {
                    paint_bg(origin.x, top, from, c, metrics, color, window);
                    start = None;
                }
                (None, None) | (Some(_), Some(_)) => {}
            }
        }
        if let Some((from, color)) = start {
            paint_bg(
                origin.x,
                top,
                from,
                backgrounds.len(),
                metrics,
                color,
                window,
            );
        }
    }

    for (r, row) in rows.into_iter().enumerate() {
        let top = origin.y + metrics.line_h * r as f32;
        for segment in row.segments {
            let at = point(origin.x + metrics.cell_w * segment.col as f32, top);
            // 宽字符按两格居中；普通字符强制每个字形占一格，列才对得齐。
            let (align, align_width, force) = if segment.wide {
                (TextAlign::Center, Some(metrics.cell_w * 2.), None)
            } else {
                (TextAlign::Left, None, Some(metrics.cell_w))
            };
            let line = window.text_system().shape_line(
                segment.text.into(),
                metrics.font_size,
                &segment.runs,
                force,
            );
            let _ = line.paint(at, metrics.line_h, align, align_width, window, cx);
        }
    }

    if show_cursor {
        let width_cells = if cursor_glyph.as_ref().is_some_and(|g| g.wide) {
            2.
        } else {
            1.
        };
        let cell = Bounds::new(
            point(
                origin.x + metrics.cell_w * cursor.column.0 as f32,
                origin.y + metrics.line_h * cursor.line.0 as f32,
            ),
            Size {
                width: metrics.cell_w * width_cells,
                height: metrics.line_h,
            },
        );
        paint_cursor(cell, cursor_shape, palette, window);
        if let Some(glyph) = cursor_glyph {
            let (align, align_width, force) = if glyph.wide {
                (TextAlign::Center, Some(metrics.cell_w * 2.), None)
            } else {
                (TextAlign::Left, None, Some(metrics.cell_w))
            };
            let line = window.text_system().shape_line(
                glyph.text.into(),
                metrics.font_size,
                &[glyph.run],
                force,
            );
            let _ = line.paint(cell.origin, metrics.line_h, align, align_width, window, cx);
        }
    }
}

fn paint_bg(
    x: Pixels,
    y: Pixels,
    from: usize,
    to: usize,
    metrics: &Metrics,
    color: Hsla,
    window: &mut Window,
) {
    window.paint_quad(fill(
        Bounds::new(
            point(x + metrics.cell_w * from as f32, y),
            Size {
                width: metrics.cell_w * (to - from) as f32,
                height: metrics.line_h,
            },
        ),
        color,
    ));
}

fn paint_cursor(cell: Bounds<Pixels>, shape: CursorShape, palette: &Palette, window: &mut Window) {
    let color = palette.cursor;
    match shape {
        CursorShape::Hidden => {}
        CursorShape::Block => window.paint_quad(fill(cell, color.opacity(0.92))),
        CursorShape::HollowBlock => window.paint_quad(outline(cell, color, Default::default())),
        CursorShape::Underline => window.paint_quad(fill(
            Bounds::new(
                point(cell.origin.x, cell.origin.y + cell.size.height - px(2.)),
                Size {
                    width: cell.size.width,
                    height: px(2.),
                },
            ),
            color,
        )),
        CursorShape::Beam => window.paint_quad(fill(
            Bounds::new(
                cell.origin,
                Size {
                    width: px(2.),
                    height: cell.size.height,
                },
            ),
            color,
        )),
    }
}

#[cfg(test)]
#[path = "term_render_tests.rs"]
mod tests;
