//! 烛夜移动端设计系统：对齐 ZhuYe-Desktop 的 Warm Graphite 暗色 + 暖琥珀（`#e8b46b`）体系。
//!
//! 统一收敛层级表面、细描边、文字对比度阶梯、移动端排版字号、圆角常量，
//! 以及跨平台真实等宽字体探测（修复 Android 下 `gpui-kit` 默认值回退到比例字体 `Roboto` 的问题）。

use gpui::{App, Font, FontStyle, FontWeight, Hsla, Rgba, SharedString, px};
use gpui_kit::component::{Theme, ThemeMode, theme::ThemeColor};

/// 公共布局与圆角常量（逻辑像素）。
pub const PAGE_PAD_X: f32 = 16.0;
pub const HEADER_H: f32 = 48.0;
pub const CARD_RADIUS: f32 = 14.0;
pub const TILE_RADIUS: f32 = 12.0;
pub const COMPOSER_RADIUS: f32 = 22.0;
pub const BUBBLE_RADIUS: f32 = 18.0;
pub const CONTROL_MIN_H: f32 = 40.0;

/// 移动端默认终端字号与缩放范围。
pub const TERM_FONT_DEFAULT_MOBILE: f32 = 11.5;
pub const TERM_FONT_DEFAULT_DESKTOP: f32 = 12.5;
pub const TERM_FONT_MIN: f32 = 9.0;
pub const TERM_FONT_MAX: f32 = 18.0;

/// 烛夜 Warm Graphite 暗色调色盘（语义值与 `ZhuYe-Desktop/crates/gpui/src/theme/tokens.rs` 对齐）。
#[derive(Debug, Clone, Copy)]
pub struct ZhuyePalette {
    pub bg: Hsla,
    pub bg_2: Hsla,
    pub surface: Hsla,
    pub surface_2: Hsla,
    pub surface_3: Hsla,
    pub line_subtle: Hsla,
    pub line: Hsla,
    pub line_strong: Hsla,
    pub fg: Hsla,
    pub fg_2: Hsla,
    pub fg_3: Hsla,
    pub fg_4: Hsla,
    pub fill: Hsla,
    pub fill_2: Hsla,
    pub on_accent: Hsla,
    pub accent: Hsla,
    pub accent_hover: Hsla,
    pub accent_active: Hsla,
    pub accent_bg: Hsla,
    pub accent_line: Hsla,
    pub accent_soft: Hsla,
    pub user_bubble_bg: Hsla,
    pub user_bubble_line: Hsla,
    pub ok: Hsla,
    pub warn: Hsla,
    pub danger: Hsla,
    pub info: Hsla,
    pub term_bg: Hsla,
    pub term_fg: Hsla,
    pub term_line: Hsla,
    pub diff_add: Hsla,
    pub diff_del: Hsla,
}

impl ZhuyePalette {
    pub fn dark() -> Self {
        Self {
            bg: rgb_hex(0x1a1a1a),
            bg_2: rgb_hex(0x232322),
            surface: rgb_hex(0x242423),
            surface_2: rgb_hex(0x2b2b2a),
            surface_3: rgb_hex(0x333332),
            line_subtle: rgb_hex(0x30302e),
            line: rgb_hex(0x3a3a39),
            line_strong: rgb_hex(0x4a4a48),
            fg: rgb_hex(0xf2f0ec),
            fg_2: rgb_hex(0xc9c6bf),
            fg_3: rgb_hex(0xa8a69f),
            fg_4: rgb_hex(0x85847e),
            fill: rgb_hex(0x323231),
            fill_2: rgb_hex(0x3d3d3b),
            on_accent: rgb_hex(0x1b1a17),
            accent: rgb_hex(0xe8b46b),
            accent_hover: rgb_hex(0xefbe7d),
            accent_active: rgb_hex(0xd29d55),
            accent_bg: rgb_hex(0x3a2f1e),
            accent_line: rgb_hex(0x6b5238),
            accent_soft: rgba_u8(232, 180, 107, 0.14),
            user_bubble_bg: rgb_hex(0x2e2a23),
            user_bubble_line: rgb_hex(0x4d4131),
            ok: rgb_hex(0x3fb950),
            warn: rgb_hex(0xe3a857),
            danger: rgb_hex(0xf85149),
            info: rgb_hex(0x79c0ff),
            term_bg: rgb_hex(0x151514),
            term_fg: rgb_hex(0xe2dfd7),
            term_line: rgb_hex(0x2d2d2b),
            diff_add: rgb_hex(0x3fb950),
            diff_del: rgb_hex(0xf85149),
        }
    }

    /// 投影到 `gpui-kit` 的 `ThemeColor`。
    fn apply_to_colors(&self, c: &mut ThemeColor) {
        c.background = self.bg;
        c.foreground = self.fg;
        c.border = self.line;
        c.muted = self.fill;
        c.muted_foreground = self.fg_3;

        c.accent = self.accent_bg;
        c.accent_foreground = self.fg;
        c.primary = self.accent;
        c.primary_hover = self.accent_hover;
        c.primary_active = self.accent_active;
        c.primary_foreground = self.on_accent;
        c.secondary = self.surface_2;
        c.secondary_hover = self.surface_3;
        c.secondary_active = self.fill_2;
        c.secondary_foreground = self.fg;

        c.button = self.surface_2;
        c.button_hover = self.surface_3;
        c.button_active = self.fill_2;
        c.button_foreground = self.fg;
        c.button_primary = self.accent;
        c.button_primary_hover = self.accent_hover;
        c.button_primary_active = self.accent_active;
        c.button_primary_foreground = self.on_accent;
        c.button_secondary = self.fill;
        c.button_secondary_hover = self.fill_2;
        c.button_secondary_active = self.line_strong;
        c.button_secondary_foreground = self.fg;
        c.button_danger = self.danger;
        c.button_danger_hover = self.danger;
        c.button_danger_active = self.danger;
        c.button_danger_foreground = rgb_hex(0xf7f5f1);

        c.input = self.surface_2;
        c.caret = self.accent;
        c.ring = self.accent;
        c.selection = self.accent_soft;
        c.popover = self.surface_2;
        c.popover_foreground = self.fg;

        c.sidebar = self.surface;
        c.sidebar_foreground = self.fg;
        c.sidebar_border = self.line_subtle;
        c.sidebar_accent = self.fill;
        c.sidebar_accent_foreground = self.fg;
        c.sidebar_primary = self.accent;
        c.sidebar_primary_foreground = self.on_accent;

        c.list = self.bg;
        c.list_even = self.bg_2;
        c.list_head = self.surface;
        c.list_hover = self.fill;
        c.list_active = self.accent_bg;
        c.list_active_border = self.accent_line;
        c.list_highlight_foreground = self.fg;

        c.scrollbar = self.bg;
        c.scrollbar_thumb = self.line;
        c.scrollbar_thumb_hover = self.line_strong;

        c.danger = self.danger;
        c.danger_hover = self.danger;
        c.danger_active = self.danger;
        c.danger_foreground = rgb_hex(0xf7f5f1);
        c.success = self.ok;
        c.success_hover = self.ok;
        c.success_active = self.ok;
        c.success_foreground = self.on_accent;
        c.warning = self.warn;
        c.warning_hover = self.warn;
        c.warning_active = self.warn;
        c.warning_foreground = self.on_accent;
        c.info = self.info;
        c.info_hover = self.info;
        c.info_active = self.info;
        c.info_foreground = self.on_accent;

        c.link = self.accent;
        c.link_hover = self.accent_hover;
        c.link_active = self.accent_active;
        c.overlay = rgba_u8(0, 0, 0, 0.58);
    }
}

/// 当前主题调色盘（暗色 Warm Graphite）。
pub fn palette() -> ZhuyePalette {
    ZhuyePalette::dark()
}

/// 初始化并应用 Warm Graphite 暗色主题、移动端排版与真实等宽字体。
pub fn apply_theme(cx: &mut App) {
    Theme::change(ThemeMode::Dark, None, cx);
    let mono = resolve_mono_font(cx);
    let p = palette();
    Theme::update(cx, |theme| {
        p.apply_to_colors(&mut theme.colors);
        theme.font_size = px(15.0);
        theme.mono_font_size = px(12.5);
        if let Some(family) = mono {
            theme.mono_font_family = family;
        }
        theme.radius = px(10.0);
        theme.radius_lg = px(CARD_RADIUS);
        // 移动端触控不需要桌面端外扩焦点蓝环（易被容器裁剪）。
        theme.focus_ring = false;
        theme.shadow = true;
    });
}

/// 按平台候选列表探测真实已安装的等宽字体，防止 Android 回退到比例字体 `Roboto`。
fn resolve_mono_font(cx: &App) -> Option<SharedString> {
    const CANDIDATES: &[&str] = if cfg!(any(target_os = "ios", target_os = "macos")) {
        &["Menlo", "SF Mono", "Monaco", "Courier New"]
    } else if cfg!(target_os = "android") {
        &["Roboto Mono", "Droid Sans Mono", "Noto Sans Mono"]
    } else {
        &[
            "JetBrains Mono",
            "DejaVu Sans Mono",
            "Liberation Mono",
            "Noto Sans Mono",
        ]
    };
    let ts = cx.text_system();
    let probe = |name: &str| Font {
        family: SharedString::from(name.to_owned()),
        features: Default::default(),
        fallbacks: None,
        weight: FontWeight::NORMAL,
        style: FontStyle::Normal,
    };
    let missing = ts.resolve_font(&probe("zhuye-missing-font-sentinel"));
    for name in CANDIDATES {
        if ts.resolve_font(&probe(name)) != missing {
            log::info!("选用等宽字体：{name}");
            return Some(SharedString::from(*name));
        }
    }
    log::warn!("未探测到平台等宽字体，沿用组件库默认值");
    None
}

/// 解析 24 位 RGB 十六进制颜色为 `Hsla`。
pub fn rgb_hex(hex: u32) -> Hsla {
    rgba_u8(
        ((hex >> 16) & 0xff) as u8,
        ((hex >> 8) & 0xff) as u8,
        (hex & 0xff) as u8,
        1.0,
    )
}

/// 解析 RGBA（8 位通道 + 0..1 透明度）为 `Hsla`。
pub fn rgba_u8(r: u8, g: u8, b: u8, a: f32) -> Hsla {
    Rgba {
        r: f32::from(r) / 255.0,
        g: f32::from(g) / 255.0,
        b: f32::from(b) / 255.0,
        a: a.clamp(0.0, 1.0),
    }
    .into()
}
