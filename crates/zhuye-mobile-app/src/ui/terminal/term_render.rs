//! 终端网格的绘制：按等宽单元格排版，处理 ANSI 颜色、反显、粗体、下划线、宽字符与光标。
//!
//! 调色板与尺寸计算（[`Palette`]、[`Metrics`]、[`fit`]、[`indexed_rgb`]）不依赖网格内容，单独可测。

use alacritty_terminal::term::TermMode;
use alacritty_terminal::term::cell::{Cell, Flags};
use alacritty_terminal::term::color::Colors;
use alacritty_terminal::vte::ansi::{Color, CursorShape, NamedColor, Rgb};
use gpui::{
    App, Bounds, Font, FontStyle, FontWeight, Hsla, Pixels, Rgba, Size, StrikethroughStyle,
    TextAlign, TextRun, UnderlineStyle, Window, fill, outline, point, px,
};
use gpui_kit::component::ActiveTheme;

use super::vt::{Size as GridSize, Vt};

/// 终端的默认前景 / 背景：取自应用主题，保证与其它页面一致。
#[derive(Clone, Copy)]
pub(super) struct Palette {
    pub fg: Hsla,
    pub bg: Hsla,
}

/// 等宽字体的度量：一个单元格的宽高。整张网格共用，保证列对齐。
#[derive(Clone)]
pub(super) struct Metrics {
    pub font: Font,
    pub font_size: Pixels,
    pub cell_w: Pixels,
    pub line_h: Pixels,
}

impl Metrics {
    /// 用主题的等宽字体量出单元格尺寸。
    pub fn measure(cx: &App) -> Self {
        let theme = cx.theme();
        let font = Font {
            family: theme.mono_font_family.clone(),
            features: Default::default(),
            fallbacks: None,
            weight: FontWeight::NORMAL,
            style: FontStyle::Normal,
        };
        let font_size = theme.mono_font_size;
        let text_system = cx.text_system();
        let font_id = text_system.resolve_font(&font);
        let cell_w = text_system
            .advance(font_id, font_size, 'M')
            .map(|advance| advance.width)
            .unwrap_or(px(8.))
            .max(px(4.));
        Self {
            font,
            font_size,
            cell_w,
            line_h: (font_size * 1.3).floor().max(px(1.)),
        }
    }
}

/// 网格四周的留白。
pub(super) const PAD: Pixels = px(6.);

/// 一块区域能放下的行列数（至少 2 列 1 行）。
pub(super) fn fit(area: Size<Pixels>, metrics: &Metrics) -> GridSize {
    let cols = ((area.width - PAD * 2.) / metrics.cell_w).floor().max(2.) as usize;
    let rows = ((area.height - PAD * 2.) / metrics.line_h).floor().max(1.) as usize;
    GridSize { cols, rows }
}

/// xterm 的 16 色标准调色板。
pub(super) fn ansi_rgb(index: u8) -> Rgba {
    const TABLE: [u32; 16] = [
        0x000000, 0xcd0000, 0x00cd00, 0xcdcd00, 0x0000ee, 0xcd00cd, 0x00cdcd, 0xe5e5e5, 0x7f7f7f,
        0xff0000, 0x00ff00, 0xffff00, 0x5c5cff, 0xff00ff, 0x00ffff, 0xffffff,
    ];
    let [_, r, g, b] = TABLE[index as usize % 16].to_be_bytes();
    Rgba {
        r: r as f32 / 255.,
        g: g as f32 / 255.,
        b: b as f32 / 255.,
        a: 1.,
    }
}

/// xterm 的 256 色调色板：0–15 取标准色，16–231 是 6×6×6 色立方，232–255 是灰阶。
pub(super) fn indexed_rgb(index: u8) -> Rgba {
    match index {
        0..=15 => ansi_rgb(index),
        16..=231 => {
            let n = index - 16;
            let level = |v: u8| match v {
                0 => 0,
                1 => 95,
                v => 135 + (v - 2) * 40,
            };
            Rgba {
                r: level(n / 36) as f32 / 255.,
                g: level(n / 6 % 6) as f32 / 255.,
                b: level(n % 6) as f32 / 255.,
                a: 1.,
            }
        }
        v => {
            let gray = (8 + (v - 232) * 10) as f32 / 255.;
            Rgba {
                r: gray,
                g: gray,
                b: gray,
                a: 1.,
            }
        }
    }
}

fn hsla(rgb: Rgb) -> Hsla {
    Rgba {
        r: rgb.r as f32 / 255.,
        g: rgb.g as f32 / 255.,
        b: rgb.b as f32 / 255.,
        a: 1.,
    }
    .into()
}

/// 解析单元格里的颜色：优先取桌面端用 OSC 改过的值，其次主题默认，最后标准调色板。
/// 返回颜色与该颜色本身是否已做过暗色衰减（避免与 `Flags::DIM` 叠加乘两次 0.66）。
fn resolve(color: Color, colors: &Colors, palette: &Palette) -> (Hsla, bool) {
    match color {
        Color::Named(named) => match colors[named as usize] {
            Some(rgb) => (hsla(rgb), false),
            None => match named {
                NamedColor::Foreground | NamedColor::Cursor | NamedColor::BrightForeground => {
                    (palette.fg, false)
                }
                NamedColor::DimForeground => (palette.fg.opacity(0.66), true),
                NamedColor::Background => (palette.bg, false),
                NamedColor::DimBlack
                | NamedColor::DimRed
                | NamedColor::DimGreen
                | NamedColor::DimYellow
                | NamedColor::DimBlue
                | NamedColor::DimMagenta
                | NamedColor::DimCyan
                | NamedColor::DimWhite => {
                    let base_idx = (named as usize - NamedColor::DimBlack as usize) as u8;
                    (Hsla::from(ansi_rgb(base_idx)).opacity(0.66), true)
                }
                _ => (ansi_rgb(named as u8).into(), false),
            },
        },
        // `NamedColor` 的 0–255 号位就是 256 色调色板的覆盖值。
        Color::Indexed(index) => match colors[index as usize] {
            Some(rgb) => (hsla(rgb), false),
            None => (indexed_rgb(index).into(), false),
        },
        Color::Spec(rgb) => (hsla(rgb), false),
    }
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
fn collect_rows(vt: &Vt, base: &Font, colors: &Colors, palette: &Palette) -> Vec<RowPaint> {
    let grid = vt.term().grid();
    let offset = grid.display_offset();
    let mut rows: Vec<RowPaint> = (0..vt.size().rows).map(|_| RowPaint::default()).collect();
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
    rows
}

/// 画整张网格：先铺背景与光标，再逐行排文字。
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
    let rows = collect_rows(vt, &metrics.font, colors, palette);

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
                (None, None) => {}
                // 同色继续延伸，不动起点。
                (Some(_), Some(_)) => {}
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

    // 光标画在文字下面，保证压在光标上的字仍然可读；回滚浏览时不显示。
    let cursor = vt.cursor();
    let show_cursor = term.mode().contains(TermMode::SHOW_CURSOR);
    if show_cursor
        && grid.display_offset() == 0
        && (0..rows.len()).contains(&(cursor.line.0 as usize))
    {
        let cell = Bounds::new(
            point(
                origin.x + metrics.cell_w * cursor.column.0 as f32,
                origin.y + metrics.line_h * cursor.line.0 as f32,
            ),
            Size {
                width: metrics.cell_w,
                height: metrics.line_h,
            },
        );
        paint_cursor(cell, term.cursor_style().shape, palette, window);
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
    let color = palette.fg;
    match shape {
        CursorShape::Hidden => {}
        CursorShape::Block => window.paint_quad(fill(cell, color.opacity(0.4))),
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
