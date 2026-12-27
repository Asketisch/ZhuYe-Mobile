//! 调色板与尺寸计算测试。

use gpui::{px, size};

use super::super::palette::{Palette, ansi_rgb, indexed_rgb, resolve};
use super::fit;
use alacritty_terminal::term::color::Colors;
use alacritty_terminal::vte::ansi::{Color, NamedColor};

fn palette() -> Palette {
    Palette {
        fg: gpui::rgb(0xeeeeee).into(),
        bg: gpui::rgb(0x111111).into(),
        cursor: gpui::rgb(0xe8b46b).into(),
        cursor_fg: gpui::rgb(0x151514).into(),
    }
}

#[test]
fn indexed_palette_uses_warm_graphite_and_xterm_cube() {
    assert_eq!(ansi_rgb(1), gpui::rgb(0xf87171));
    assert_eq!(ansi_rgb(9), gpui::rgb(0xff948d));
    // 色立方：16 号是纯黑，231 号是纯白，196 号是纯红。
    assert_eq!(indexed_rgb(16), gpui::rgb(0x000000));
    assert_eq!(indexed_rgb(231), gpui::rgb(0xffffff));
    assert_eq!(indexed_rgb(196), gpui::rgb(0xff0000));
    // 灰阶：232 号是 8，255 号是 238。
    assert_eq!(indexed_rgb(232), gpui::rgb(0x080808));
    assert_eq!(indexed_rgb(255), gpui::rgb(0xeeeeee));
}

#[test]
fn fit_counts_cells_with_padding() {
    let metrics = super::Metrics {
        font: gpui::Font::default(),
        font_size: px(13.),
        cell_w: px(8.),
        line_h: px(18.),
    };
    // 100 宽：两侧各 8 的留白，剩 84 → 10 列；100 高：剩 84 → 4 行（每行 18）。
    assert_eq!(
        fit(size(px(100.), px(100.)), &metrics),
        Some(super::GridSize { cols: 10, rows: 4 })
    );
    // 区域再小也保底对齐服务端 10×4 下限。
    assert_eq!(
        fit(size(px(3.), px(3.)), &metrics),
        Some(super::GridSize { cols: 10, rows: 4 })
    );
    // 未完成有效布局（宽或高 <= 0 / NaN）时返回 None，避免误发 resize。
    assert_eq!(fit(size(px(0.), px(100.)), &metrics), None);
    assert_eq!(fit(size(px(100.), px(0.)), &metrics), None);
    assert_eq!(fit(size(px(-10.), px(100.)), &metrics), None);
}

#[test]
fn colors_resolve_through_overrides_theme_and_palette() {
    let colors = Colors::default();
    let p = palette();
    assert_eq!(
        resolve(Color::Named(NamedColor::Foreground), &colors, &p).0,
        p.fg
    );
    assert_eq!(
        resolve(Color::Named(NamedColor::Cursor), &colors, &p).0,
        p.cursor
    );
    assert_eq!(
        resolve(Color::Named(NamedColor::Background), &colors, &p).0,
        p.bg
    );
    assert_eq!(
        resolve(Color::Indexed(196), &colors, &p).0,
        gpui::Hsla::from(gpui::rgb(0xff0000))
    );
    assert_eq!(
        resolve(
            Color::Spec(alacritty_terminal::vte::ansi::Rgb { r: 1, g: 2, b: 3 }),
            &colors,
            &p
        )
        .0,
        gpui::Hsla::from(gpui::rgb(0x010203))
    );
    // 桌面端改过调色板时优先用它。
    let mut colors = Colors::default();
    colors[NamedColor::Foreground] = Some(alacritty_terminal::vte::ansi::Rgb { r: 9, g: 9, b: 9 });
    assert_eq!(
        resolve(Color::Named(NamedColor::Foreground), &colors, &p).0,
        gpui::Hsla::from(gpui::rgb(0x090909))
    );
}

#[test]
fn dim_named_colors_map_to_dimmed_base_palette() {
    let colors = Colors::default();
    let p = palette();
    let (dim_red, dimmed) = resolve(Color::Named(NamedColor::DimRed), &colors, &p);
    assert!(dimmed);
    assert_eq!(dim_red, gpui::Hsla::from(ansi_rgb(1)).opacity(0.66));
    let (dim_black, dimmed_black) = resolve(Color::Named(NamedColor::DimBlack), &colors, &p);
    assert!(dimmed_black);
    assert_eq!(dim_black, gpui::Hsla::from(ansi_rgb(0)).opacity(0.66));
}
