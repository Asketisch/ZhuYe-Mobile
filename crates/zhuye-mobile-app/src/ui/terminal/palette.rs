//! 终端 Warm Graphite 调色盘与 ANSI / xterm 256 色解析。
//!
//! 16 色采用与烛夜暗色界面和谐的柔和对比色，避免纯红/纯蓝刺眼与 `#000000` 不可读。

use alacritty_terminal::term::color::Colors;
use alacritty_terminal::vte::ansi::{Color, NamedColor, Rgb};
use gpui::{Hsla, Rgba};

use crate::theme;

/// 终端默认前景、背景与光标色。
#[derive(Clone, Copy)]
pub(super) struct Palette {
    pub fg: Hsla,
    pub bg: Hsla,
    pub cursor: Hsla,
    pub cursor_fg: Hsla,
}

impl Palette {
    /// Warm Graphite 暗色终端配色（凹陷 `#151514` 画布 + 暖琥珀光标）。
    pub(super) fn warm_graphite() -> Self {
        let p = theme::palette();
        Self {
            fg: p.term_fg,
            bg: p.term_bg,
            cursor: p.accent,
            cursor_fg: p.term_bg,
        }
    }
}

/// 定制的 Warm Graphite ANSI 16 色调色板（0–7 标准色，8–15 亮色）。
pub(super) fn ansi_rgb(index: u8) -> Rgba {
    const TABLE: [u32; 16] = [
        0x2d2d2b, 0xf87171, 0x6ee787, 0xe8b46b, 0x6ea8fe, 0xc792ea, 0x79c0ff, 0xd6d3cc, 0x6e6c66,
        0xff948d, 0x8ef5a4, 0xf4cb87, 0x93c5fd, 0xdeb8ff, 0xa5d6ff, 0xf2f0ec,
    ];
    let [_, r, g, b] = TABLE[index as usize % 16].to_be_bytes();
    Rgba {
        r: r as f32 / 255.,
        g: g as f32 / 255.,
        b: b as f32 / 255.,
        a: 1.,
    }
}

/// xterm 256 色调色板：0–15 取定制 16 色，16–231 为 6×6×6 色立方，232–255 为灰阶。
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

/// 解析单元格颜色：优先桌面端 OSC 覆盖值，其次主题默认，最后定制/256 色调色板。
/// 返回颜色与该颜色本身是否已做过暗色衰减（避免与 `Flags::DIM` 叠加乘两次 0.66）。
pub(super) fn resolve(color: Color, colors: &Colors, palette: &Palette) -> (Hsla, bool) {
    match color {
        Color::Named(named) => match colors[named as usize] {
            Some(rgb) => (hsla(rgb), false),
            None => match named {
                NamedColor::Foreground | NamedColor::BrightForeground => (palette.fg, false),
                NamedColor::Cursor => (palette.cursor, false),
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
