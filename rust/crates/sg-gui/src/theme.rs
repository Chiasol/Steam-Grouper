#![allow(dead_code)]
//! 视觉主题：深色亚克力玻璃风格的令牌（颜色、字体、圆角）与各控件样式函数。
//!
//! 窗口本体由系统亚克力（或半透明深色底）提供背景，界面元素叠在磨砂玻璃之上：
//! 卡片/输入框使用低不透明度的白色叠加，强调色为亮蓝。

use iced::border::Radius;
use iced::font::{Style as FontStyle, Weight};
use iced::theme::Palette;
use iced::widget::{button, checkbox, container, pick_list, progress_bar, text_editor, text_input};
use iced::{Background, Border, Color, Font, Shadow, Theme, Vector};

pub const fn c(hex: u32) -> Color {
    Color::from_rgb8(((hex >> 16) & 0xff) as u8, ((hex >> 8) & 0xff) as u8, (hex & 0xff) as u8)
}

pub const fn rgba(hex: u32, a: f32) -> Color {
    Color {
        r: ((hex >> 16) & 0xff) as f32 / 255.0,
        g: ((hex >> 8) & 0xff) as f32 / 255.0,
        b: (hex & 0xff) as f32 / 255.0,
        a,
    }
}

/* ---------------- 调色板 ---------------- */

/// 窗口整体底色（半透明深蓝黑，叠在亚克力之上）。
pub const WINDOW_BG: Color = rgba(0x090d15, 0.82);
/// 主题调色板使用的不透明底色。
pub const PAGE_BG: Color = c(0x0c1018);
/// 玻璃卡片底色 / 更淡的软块底色。
pub const CARD_BG: Color = rgba(0xffffff, 0.055);
pub const CARD_SOFT: Color = rgba(0xffffff, 0.035);
/// 描边三档。
pub const BORDER: Color = rgba(0xffffff, 0.085);
pub const BORDER_SOFT: Color = rgba(0xffffff, 0.06);
pub const BORDER_STRONG: Color = rgba(0xffffff, 0.14);

/// 文字四档。
pub const TEXT: Color = c(0xf3f6fb);
pub const TEXT_2: Color = c(0xb9c3d4);
pub const TEXT_3: Color = c(0x8a95a8);
pub const TEXT_4: Color = c(0x667185);

/// 强调色（亮蓝）。
pub const PRIMARY: Color = c(0x5b8cff);
pub const PRIMARY_HOVER: Color = c(0x7aa2ff);
pub const PRIMARY_DARK: Color = c(0x4376ea);
pub const PRIMARY_SOFT: Color = rgba(0x5b8cff, 0.16);
pub const PRIMARY_BORDER: Color = rgba(0x5b8cff, 0.32);
pub const PRIMARY_DISABLED: Color = rgba(0x5b8cff, 0.36);
/// 强调色文字（用于深底上的高亮数字）。
pub const ACCENT_TEXT: Color = c(0x9dbcff);

pub const SUCCESS: Color = c(0x4fdba4);
pub const SUCCESS_SOFT: Color = rgba(0x4fdba4, 0.14);
pub const SUCCESS_BORDER: Color = rgba(0x4fdba4, 0.30);

pub const WARN: Color = c(0xffc266);
pub const WARN_SOFT: Color = rgba(0xffc266, 0.13);
pub const WARN_BORDER: Color = rgba(0xffc266, 0.28);

pub const DANGER: Color = c(0xff7b88);
pub const DANGER_HOVER: Color = c(0xff96a1);
pub const DANGER_DARK: Color = c(0xd9535f);
pub const DANGER_SOFT: Color = rgba(0xff7b88, 0.14);
pub const DANGER_BORDER: Color = rgba(0xff7b88, 0.32);

pub const NEW: Color = c(0xc4b0ff);
pub const NEW_SOFT: Color = rgba(0xc4b0ff, 0.15);
pub const NEW_BORDER: Color = rgba(0xc4b0ff, 0.30);

pub const MOVE: Color = c(0x76d6f2);
pub const MOVE_SOFT: Color = rgba(0x76d6f2, 0.13);
pub const MOVE_BORDER: Color = rgba(0x76d6f2, 0.28);

pub const FAMILY: Color = c(0xffb182);
pub const FAMILY_SOFT: Color = rgba(0xffb182, 0.14);
pub const FAMILY_BORDER: Color = rgba(0xffb182, 0.28);

/* ---------------- 侧边栏 ---------------- */

pub const SIDEBAR_BG: Color = rgba(0xffffff, 0.03);
pub const SIDEBAR_HOVER: Color = rgba(0xffffff, 0.055);
pub const SIDEBAR_PRESSED: Color = rgba(0xffffff, 0.085);
pub const SIDEBAR_ACTIVE: Color = rgba(0xffffff, 0.085);
pub const SIDEBAR_TEXT: Color = c(0x9aa5b8);
pub const SIDEBAR_TEXT_STRONG: Color = c(0xffffff);
pub const SIDEBAR_DIM: Color = c(0x64708a);
pub const SIDEBAR_LINE: Color = rgba(0xffffff, 0.07);
pub const SIDEBAR_W: f32 = 222.0;
pub const TITLEBAR_H: f32 = 42.0;

/* ---------------- 字体 ---------------- */

/// 界面主字体：LK Sans 2.0。
///
/// 四个字重都以子集形式内嵌在可执行文件里（见 `assets/fonts/`），不依赖系统是否安装该字体：
/// - Regular / Bold：GB2312 一级汉字（3755 个）+ 假名 + 常用标点 + 界面全部文案字符；
/// - Light：界面固定文案字符（用于副标题、提示等辅助文字）；
/// - Black：仅数字与常用符号（用于统计大数字）。
/// 子集之外的生僻字由系统字体自动回退，不会出现缺字方块。
pub const FONT_REGULAR: &[u8] = include_bytes!("../assets/fonts/LKSans-Regular.subset.ttf");
pub const FONT_BOLD: &[u8] = include_bytes!("../assets/fonts/LKSans-Bold.subset.ttf");
pub const FONT_LIGHT: &[u8] = include_bytes!("../assets/fonts/LKSans-Light.subset.ttf");
pub const FONT_BLACK: &[u8] = include_bytes!("../assets/fonts/LKSans-Black.subset.ttf");

/// 应用启动时注册给 iced 的子集字体。
pub fn embedded_fonts() -> [&'static [u8]; 4] {
    [FONT_REGULAR, FONT_BOLD, FONT_LIGHT, FONT_BLACK]
}

/// 界面正文字体：Regular（400）。
pub fn ui_font() -> Font {
    Font::with_name("LK Sans")
}

/// 页标题、卡片大标题：Bold。
pub fn heading_font() -> Font {
    Font { weight: Weight::Bold, ..ui_font() }
}

/// 强调文字（卡片标题、按钮、标签等）：LK Sans 没有 Semibold，统一用 Bold。
pub fn semibold_font() -> Font {
    Font { weight: Weight::Bold, ..ui_font() }
}

/// 辅助文字（页头副标题、说明、时间戳等）：Light（300），与正文形成层级。
pub fn light_font() -> Font {
    Font { weight: Weight::Light, ..ui_font() }
}

pub fn mono_font() -> Font {
    Font {
        family: iced::font::Family::Monospace,
        weight: Weight::Normal,
        style: FontStyle::Normal,
        stretch: iced::font::Stretch::Normal,
    }
}

/// 统计数字：Black 字重更有分量。
pub fn num_font() -> Font {
    Font { weight: Weight::Black, ..ui_font() }
}

/* ---------------- 主题 ---------------- */

pub fn app_theme() -> Theme {
    Theme::custom(
        "Steam Grouper Glass",
        Palette {
            background: PAGE_BG,
            text: TEXT,
            primary: PRIMARY,
            success: SUCCESS,
            warning: WARN,
            danger: DANGER,
        },
    )
}

/// 窗口清屏色（半透明深色底；配合透明窗口与系统亚克力使用）。
pub fn window_style() -> iced::theme::Style {
    iced::theme::Style { background_color: WINDOW_BG, text_color: TEXT }
}

/// 窗口根容器：完全透明，露出半透明底色与亚克力背景。
pub fn shell_style(_theme: &Theme) -> container::Style {
    container::Style { text_color: Some(TEXT), background: None, ..Default::default() }
}

/* ---------------- 按钮 ---------------- */

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BtnKind {
    Primary,
    Secondary,
    Ghost,
    Danger,
    DangerSolid,
    Tab(bool),
}

pub fn button_style(kind: BtnKind) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |_theme, status| {
        let disabled = matches!(status, button::Status::Disabled);
        let hovered = matches!(status, button::Status::Hovered);
        let pressed = matches!(status, button::Status::Pressed);

        let mut border_color = Color::TRANSPARENT;
        let mut border_width = 0.0f32;
        let mut shadow = Shadow::default();
        let radius = 10.0f32;
        let bg;
        let fg;
        match kind {
            BtnKind::Primary => {
                bg = if disabled {
                    rgba(0x5b8cff, 0.28)
                } else if pressed {
                    PRIMARY_DARK
                } else if hovered {
                    c(0x7fa5ff)
                } else {
                    PRIMARY
                };
                fg = if disabled { rgba(0xffffff, 0.55) } else { Color::WHITE };
                // 悬停时高光更亮；按下时收起阴影，形成「压下去」的手感
                if !disabled && !pressed {
                    shadow = Shadow {
                        color: rgba(0x5b8cff, if hovered { 0.42 } else { 0.28 }),
                        offset: Vector::new(0.0, if hovered { 5.0 } else { 4.0 }),
                        blur_radius: if hovered { 18.0 } else { 14.0 },
                    };
                }
            }
            BtnKind::Secondary => {
                border_width = 1.0;
                if disabled {
                    bg = rgba(0xffffff, 0.035);
                    fg = TEXT_4;
                    border_color = rgba(0xffffff, 0.06);
                } else {
                    bg = if pressed {
                        rgba(0xffffff, 0.10)
                    } else if hovered {
                        rgba(0xffffff, 0.155)
                    } else {
                        rgba(0xffffff, 0.075)
                    };
                    fg = TEXT;
                    border_color = if pressed {
                        rgba(0xffffff, 0.16)
                    } else if hovered {
                        rgba(0xffffff, 0.26)
                    } else {
                        rgba(0xffffff, 0.115)
                    };
                }
            }
            BtnKind::Ghost => {
                bg = if disabled {
                    Color::TRANSPARENT
                } else if pressed {
                    rgba(0xffffff, 0.12)
                } else if hovered {
                    rgba(0xffffff, 0.09)
                } else {
                    Color::TRANSPARENT
                };
                fg = if disabled { TEXT_4 } else if hovered { TEXT } else { TEXT_2 };
            }
            BtnKind::Danger => {
                border_width = 1.0;
                border_color = if disabled {
                    rgba(0xffffff, 0.06)
                } else if hovered || pressed {
                    rgba(0xff7b88, 0.48)
                } else {
                    DANGER_BORDER
                };
                bg = if disabled {
                    rgba(0xffffff, 0.03)
                } else if pressed {
                    rgba(0xff7b88, 0.26)
                } else if hovered {
                    rgba(0xff7b88, 0.20)
                } else {
                    rgba(0xff7b88, 0.10)
                };
                fg = if disabled { TEXT_4 } else { DANGER };
            }
            BtnKind::DangerSolid => {
                bg = if disabled {
                    rgba(0xe5484d, 0.38)
                } else if pressed {
                    c(0xc93b40)
                } else if hovered {
                    c(0xf36066)
                } else {
                    c(0xe5484d)
                };
                fg = if disabled { rgba(0xffffff, 0.55) } else { Color::WHITE };
                if !disabled && !pressed {
                    shadow = Shadow {
                        color: rgba(0xe5484d, if hovered { 0.44 } else { 0.30 }),
                        offset: Vector::new(0.0, if hovered { 5.0 } else { 4.0 }),
                        blur_radius: if hovered { 18.0 } else { 14.0 },
                    };
                }
            }
            BtnKind::Tab(active) => {
                if active {
                    bg = if pressed { PRIMARY_DARK } else if hovered { c(0x7fa5ff) } else { PRIMARY };
                    fg = Color::WHITE;
                    if !pressed {
                        shadow = if hovered {
                            Shadow { color: rgba(0x5b8cff, 0.42), offset: Vector::new(0.0, 5.0), blur_radius: 18.0 }
                        } else {
                            Shadow { color: rgba(0x5b8cff, 0.28), offset: Vector::new(0.0, 4.0), blur_radius: 14.0 }
                        };
                    }
                } else {
                    bg = if pressed {
                        rgba(0xffffff, 0.12)
                    } else if hovered {
                        rgba(0xffffff, 0.09)
                    } else {
                        Color::TRANSPARENT
                    };
                    fg = if disabled { TEXT_4 } else if hovered { TEXT } else { TEXT_2 };
                }
            }
        }
        button::Style {
            background: if bg == Color::TRANSPARENT { None } else { Some(Background::Color(bg)) },
            text_color: fg,
            border: Border { color: border_color, width: border_width, radius: radius.into() },
            shadow,
            snap: true,
        }
    }
}

/// 侧边栏导航项：选中时为浅白玻璃底 + 白字；悬停时更淡的白底。
pub fn sidebar_item_style(active: bool) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |_theme, status| {
        let hovered = matches!(status, button::Status::Hovered);
        let pressed = matches!(status, button::Status::Pressed);
        let bg = if active {
            if pressed { rgba(0xffffff, 0.10) } else { SIDEBAR_ACTIVE }
        } else if pressed {
            SIDEBAR_PRESSED
        } else if hovered {
            SIDEBAR_HOVER
        } else {
            Color::TRANSPARENT
        };
        let fg = if active { SIDEBAR_TEXT_STRONG } else if hovered { c(0xdde3ee) } else { SIDEBAR_TEXT };
        button::Style {
            background: if bg == Color::TRANSPARENT { None } else { Some(Background::Color(bg)) },
            text_color: fg,
            border: Border { color: if active { rgba(0xffffff, 0.08) } else { Color::TRANSPARENT }, width: if active { 1.0 } else { 0.0 }, radius: 10.0.into() },
            shadow: Shadow::default(),
            snap: true,
        }
    }
}

/// 侧边栏底部的次要按钮（退出程序）。
pub fn sidebar_ghost_style() -> impl Fn(&Theme, button::Status) -> button::Style {
    move |_theme, status| {
        let hovered = matches!(status, button::Status::Hovered);
        let pressed = matches!(status, button::Status::Pressed);
        let bg = if pressed { SIDEBAR_PRESSED } else if hovered { SIDEBAR_HOVER } else { Color::TRANSPARENT };
        button::Style {
            background: if bg == Color::TRANSPARENT { None } else { Some(Background::Color(bg)) },
            text_color: if hovered { c(0xe7ebf2) } else { SIDEBAR_TEXT },
            border: Border { color: Color::TRANSPARENT, width: 0.0, radius: 10.0.into() },
            shadow: Shadow::default(),
            snap: true,
        }
    }
}

/// 分组总览的卡片按钮（整张卡片可点，悬停时提亮）。
pub fn tile_btn_style() -> impl Fn(&Theme, button::Status) -> button::Style {
    move |_theme, status| {
        let hovered = matches!(status, button::Status::Hovered);
        let pressed = matches!(status, button::Status::Pressed);
        button::Style {
            background: Some(Background::Color(if pressed {
                rgba(0xffffff, 0.05)
            } else if hovered {
                rgba(0xffffff, 0.08)
            } else {
                rgba(0xffffff, 0.035)
            })),
            text_color: TEXT,
            border: Border {
                color: if hovered { BORDER_STRONG } else { BORDER_SOFT },
                width: 1.0,
                radius: 18.0.into(),
            },
            shadow: if hovered {
                Shadow { color: rgba(0x000000, 0.28), offset: Vector::new(0.0, 6.0), blur_radius: 18.0 }
            } else {
                Shadow::default()
            },
            snap: true,
        }
    }
}

/// 复选框：玻璃底 + 强调色勾选。
pub fn checkbox_style() -> impl Fn(&Theme, checkbox::Status) -> checkbox::Style {
    move |_theme, status| {
        let (checked, hovered, disabled) = match status {
            checkbox::Status::Active { is_checked } => (is_checked, false, false),
            checkbox::Status::Hovered { is_checked } => (is_checked, true, false),
            checkbox::Status::Disabled { is_checked } => (is_checked, false, true),
        };
        checkbox::Style {
            background: Background::Color(if checked {
                PRIMARY
            } else if disabled {
                rgba(0xffffff, 0.04)
            } else if hovered {
                rgba(0xffffff, 0.12)
            } else {
                rgba(0xffffff, 0.07)
            }),
            icon_color: Color::WHITE,
            border: Border {
                color: if checked {
                    PRIMARY
                } else if hovered {
                    PRIMARY_BORDER
                } else {
                    rgba(0xffffff, 0.24)
                },
                width: 1.0,
                radius: 5.0.into(),
            },
            text_color: Some(if disabled {
                TEXT_4
            } else if checked {
                TEXT
            } else {
                TEXT_2
            }),
        }
    }
}

/// 标题栏窗口控制按钮：最小化/最大化（悬停浅白）与关闭（悬停红底）。
pub fn win_btn_style(close: bool) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |_theme, status| {
        let disabled = matches!(status, button::Status::Disabled);
        let hovered = matches!(status, button::Status::Hovered);
        let pressed = matches!(status, button::Status::Pressed);
        let bg = if disabled {
            Color::TRANSPARENT
        } else if close {
            if pressed {
                c(0xbf353a)
            } else if hovered {
                c(0xe5484d)
            } else {
                Color::TRANSPARENT
            }
        } else if pressed {
            rgba(0xffffff, 0.12)
        } else if hovered {
            rgba(0xffffff, 0.085)
        } else {
            Color::TRANSPARENT
        };
        button::Style {
            background: if bg == Color::TRANSPARENT { None } else { Some(Background::Color(bg)) },
            text_color: if close && hovered && !disabled { Color::WHITE } else { TEXT_2 },
            border: Border { color: Color::TRANSPARENT, width: 0.0, radius: 0.0.into() },
            shadow: Shadow::default(),
            snap: true,
        }
    }
}

/* ---------------- 容器 ---------------- */

pub fn content_style(_theme: &Theme) -> container::Style {
    container::Style { text_color: Some(TEXT), background: None, ..Default::default() }
}

pub fn page_style(_theme: &Theme) -> container::Style {
    container::Style { text_color: Some(TEXT), background: None, ..Default::default() }
}

pub fn sidebar_style(_theme: &Theme) -> container::Style {
    container::Style {
        text_color: Some(SIDEBAR_TEXT),
        background: Some(Background::Color(SIDEBAR_BG)),
        ..Default::default()
    }
}

pub fn sidebar_line_style(_theme: &Theme) -> container::Style {
    container::Style { background: Some(Background::Color(SIDEBAR_LINE)), ..Default::default() }
}

pub fn sidebar_badge_style(active: bool) -> impl Fn(&Theme) -> container::Style {
    move |_theme| {
        let (bg, fg) = if active {
            (rgba(0x5b8cff, 0.30), c(0xdbe6ff))
        } else {
            (rgba(0xffffff, 0.075), TEXT_3)
        };
        container::Style {
            text_color: Some(fg),
            background: Some(Background::Color(bg)),
            border: Border { color: Color::TRANSPARENT, width: 0.0, radius: 999.0.into() },
            shadow: Shadow::default(),
            snap: true,
        }
    }
}

/// 侧边栏当前项的左侧小竖条；`bar` 为 0..=1 的展开程度（切页时在项间过渡）。
pub fn nav_indicator_style(bar: f32) -> impl Fn(&Theme) -> container::Style {
    let b = bar.clamp(0.0, 1.0);
    move |_theme| container::Style {
        background: Some(Background::Color(Color { a: b, ..PRIMARY })),
        border: Border { color: Color::TRANSPARENT, width: 0.0, radius: 2.0.into() },
        shadow: if b > 0.01 {
            Shadow { color: rgba(0x5b8cff, 0.55 * b), offset: Vector::new(0.0, 0.0), blur_radius: 8.0 }
        } else {
            Shadow::default()
        },
        ..Default::default()
    }
}

pub fn card_style(_theme: &Theme) -> container::Style {
    container::Style {
        text_color: None,
        background: Some(Background::Color(CARD_BG)),
        border: Border { color: BORDER, width: 1.0, radius: 16.0.into() },
        shadow: Shadow { color: rgba(0x000000, 0.20), offset: Vector::new(0.0, 8.0), blur_radius: 22.0 },
        snap: true,
    }
}

pub fn card_picked_style(_theme: &Theme) -> container::Style {
    container::Style {
        text_color: None,
        background: Some(Background::Color(rgba(0x5b8cff, 0.12))),
        border: Border { color: PRIMARY, width: 1.0, radius: 16.0.into() },
        shadow: Shadow { color: rgba(0x5b8cff, 0.16), offset: Vector::new(0.0, 6.0), blur_radius: 20.0 },
        snap: true,
    }
}

/// 可悬停的玻璃卡片：悬停时描边微亮、底色略提、阴影加深；已勾选时保持强调样式。
pub fn card_state_style(picked: bool, hovered: bool) -> impl Fn(&Theme) -> container::Style {
    move |theme| {
        if picked {
            return card_picked_style(theme);
        }
        if hovered {
            container::Style {
                text_color: None,
                background: Some(Background::Color(rgba(0xffffff, 0.078))),
                border: Border { color: rgba(0xffffff, 0.17), width: 1.0, radius: 16.0.into() },
                shadow: Shadow { color: rgba(0x000000, 0.28), offset: Vector::new(0.0, 10.0), blur_radius: 26.0 },
                snap: true,
            }
        } else {
            card_style(theme)
        }
    }
}

/// 骨架屏占位块：半透明白玻璃底色，随 `alpha`（0..=1 的脉冲）呼吸。
pub fn skeleton_style(radius: f32, alpha: f32) -> impl Fn(&Theme) -> container::Style {
    let a = alpha.clamp(0.0, 1.0);
    move |_theme| container::Style {
        text_color: None,
        background: Some(Background::Color(rgba(0xffffff, 0.03 + 0.065 * a))),
        border: Border { color: rgba(0xffffff, 0.045 + 0.035 * a), width: 1.0, radius: radius.into() },
        shadow: Shadow::default(),
        snap: true,
    }
}

/// 总览分组封面轮播切换时的暗色遮罩。
pub fn tile_veil(alpha: f32) -> impl Fn(&Theme) -> container::Style {
    let a = alpha.clamp(0.0, 1.0);
    move |_theme| container::Style {
        text_color: None,
        background: Some(Background::Color(rgba(0x0a0e17, a))),
        border: Border { color: Color::TRANSPARENT, width: 0.0, radius: 12.0.into() },
        shadow: Shadow::default(),
        snap: false,
    }
}

/// 双色线性渐变背景（大致由左上到右下）。
pub fn gradient_bg(from: Color, to: Color) -> Background {
    let linear = iced::gradient::Linear::new(0.95)
        .add_stop(0.0, from)
        .add_stop(1.0, to);
    Background::Gradient(iced::Gradient::Linear(linear))
}

pub fn soft_box_style(_theme: &Theme) -> container::Style {
    container::Style {
        text_color: None,
        background: Some(Background::Color(CARD_SOFT)),
        border: Border { color: BORDER_SOFT, width: 1.0, radius: 12.0.into() },
        shadow: Shadow::default(),
        snap: true,
    }
}

pub fn inset_style(_theme: &Theme) -> container::Style {
    container::Style {
        text_color: None,
        background: Some(Background::Color(rgba(0x000000, 0.20))),
        border: Border { color: BORDER_SOFT, width: 1.0, radius: 12.0.into() },
        shadow: Shadow::default(),
        snap: true,
    }
}

pub fn topbar_style(_theme: &Theme) -> container::Style {
    container::Style { text_color: None, background: None, ..Default::default() }
}

pub fn banner_warn_style(_theme: &Theme) -> container::Style {
    container::Style {
        text_color: Some(WARN),
        background: Some(Background::Color(WARN_SOFT)),
        border: Border { color: WARN_BORDER, width: 1.0, radius: 12.0.into() },
        shadow: Shadow::default(),
        snap: true,
    }
}

pub fn banner_info_style(_theme: &Theme) -> container::Style {
    container::Style {
        text_color: Some(c(0xbcd2ff)),
        background: Some(Background::Color(rgba(0x5b8cff, 0.10))),
        border: Border { color: rgba(0x5b8cff, 0.22), width: 1.0, radius: 12.0.into() },
        shadow: Shadow::default(),
        snap: true,
    }
}

pub fn stat_accent_style(_theme: &Theme) -> container::Style {
    container::Style {
        text_color: None,
        background: Some(Background::Color(rgba(0x5b8cff, 0.13))),
        border: Border { color: rgba(0x5b8cff, 0.30), width: 1.0, radius: 16.0.into() },
        shadow: Shadow { color: rgba(0x5b8cff, 0.10), offset: Vector::new(0.0, 6.0), blur_radius: 18.0 },
        snap: true,
    }
}

/// 模态遮罩：`alpha` 为 0..=1 的进场进度（乘以基础不透明度 0.55）。
pub fn modal_backdrop(alpha: f32) -> impl Fn(&Theme) -> container::Style {
    let a = alpha.clamp(0.0, 1.0) * 0.55;
    move |_theme| container::Style {
        text_color: None,
        background: Some(Background::Color(rgba(0x04070d, a))),
        border: Border::default(),
        shadow: Shadow::default(),
        snap: false,
    }
}

/// 切页过渡用的深色遮罩：`alpha` 从约 0.72 淡出到 0。
pub fn page_veil(alpha: f32) -> impl Fn(&Theme) -> container::Style {
    let a = alpha.clamp(0.0, 1.0);
    move |_theme| container::Style {
        text_color: None,
        background: Some(Background::Color(rgba(0x0a0e17, a))),
        border: Border::default(),
        shadow: Shadow::default(),
        snap: false,
    }
}

pub fn modal_card(_theme: &Theme) -> container::Style {
    container::Style {
        text_color: None,
        background: Some(Background::Color(rgba(0x1a2130, 0.94))),
        border: Border { color: rgba(0xffffff, 0.12), width: 1.0, radius: 18.0.into() },
        shadow: Shadow { color: rgba(0x000000, 0.50), offset: Vector::new(0.0, 22.0), blur_radius: 54.0 },
        snap: true,
    }
}

/// Toast 卡片样式；`alpha` 为 0..=1 的显示不透明度（进出场动画用）。
pub fn toast_style(error: bool, alpha: f32) -> impl Fn(&Theme) -> container::Style {
    let a = alpha.clamp(0.0, 1.0);
    let bg = if error { rgba(0xd94652, a) } else { rgba(0x1c2434, 0.95 * a) };
    let border = if error { rgba(0xffffff, 0.18 * a) } else { rgba(0xffffff, 0.10 * a) };
    let shadow = 0.40 * a;
    move |_theme| container::Style {
        text_color: Some(Color { a, ..Color::WHITE }),
        background: Some(Background::Color(bg)),
        border: Border { color: border, width: 1.0, radius: 12.0.into() },
        shadow: Shadow { color: rgba(0x000000, shadow), offset: Vector::new(0.0, 10.0), blur_radius: 28.0 },
        snap: true,
    }
}

/* ---------------- 胶囊标签 ---------------- */

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tone {
    Neutral,
    Primary,
    Success,
    Warn,
    Danger,
    New,
    Move,
    Family,
    /// 已移除/失效的残留条目（灰色、弱化）
    Removed,
    /// 深色背景上的标签（用于「最近」等）
    Solid,
}

impl Tone {
    pub fn colors(self) -> (Color, Color, Color) {
        // (背景, 文字, 边框)
        match self {
            Tone::Neutral => (rgba(0xffffff, 0.075), TEXT_2, rgba(0xffffff, 0.10)),
            Tone::Primary => (PRIMARY_SOFT, ACCENT_TEXT, PRIMARY_BORDER),
            Tone::Success => (SUCCESS_SOFT, SUCCESS, SUCCESS_BORDER),
            Tone::Warn => (WARN_SOFT, WARN, WARN_BORDER),
            Tone::Danger => (DANGER_SOFT, DANGER, DANGER_BORDER),
            Tone::New => (NEW_SOFT, NEW, NEW_BORDER),
            Tone::Move => (MOVE_SOFT, MOVE, MOVE_BORDER),
            Tone::Family => (FAMILY_SOFT, FAMILY, FAMILY_BORDER),
            Tone::Removed => (rgba(0xffffff, 0.04), c(0x7d8899), rgba(0xffffff, 0.07)),
            Tone::Solid => (PRIMARY, Color::WHITE, PRIMARY),
        }
    }
}

pub fn chip_style(tone: Tone) -> impl Fn(&Theme) -> container::Style {
    move |_theme| {
        let (bg, fg, border) = tone.colors();
        container::Style {
            text_color: Some(fg),
            background: Some(Background::Color(bg)),
            border: Border { color: border, width: 1.0, radius: 999.0.into() },
            shadow: Shadow::default(),
            snap: true,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PillKind {
    Idle,
    Ok,
    Run,
}

pub fn pill_style(kind: PillKind) -> impl Fn(&Theme) -> container::Style {
    move |_theme| {
        let (bg, fg, border) = match kind {
            PillKind::Idle => (rgba(0xffffff, 0.07), TEXT_2, rgba(0xffffff, 0.10)),
            PillKind::Ok => (SUCCESS_SOFT, SUCCESS, SUCCESS_BORDER),
            PillKind::Run => (WARN_SOFT, WARN, WARN_BORDER),
        };
        container::Style {
            text_color: Some(fg),
            background: Some(Background::Color(bg)),
            border: Border { color: border, width: 1.0, radius: 999.0.into() },
            shadow: Shadow::default(),
            snap: true,
        }
    }
}

/// 标题栏里的状态胶囊（Steam 运行状态等），以强调色着色。
pub fn glass_pill_style(tint: Color) -> impl Fn(&Theme) -> container::Style {
    let bg = Color { a: 0.13, ..tint };
    let border = Color { a: 0.28, ..tint };
    move |_theme| container::Style {
        text_color: Some(TEXT_2),
        background: Some(Background::Color(bg)),
        border: Border { color: border, width: 1.0, radius: 999.0.into() },
        shadow: Shadow::default(),
        snap: true,
    }
}

/// 版本号小徽标。
pub fn version_chip_style(_theme: &Theme) -> container::Style {
    container::Style {
        text_color: Some(TEXT_3),
        background: Some(Background::Color(rgba(0xffffff, 0.06))),
        border: Border { color: rgba(0xffffff, 0.08), width: 1.0, radius: 999.0.into() },
        shadow: Shadow::default(),
        snap: true,
    }
}

/* ---------------- 输入控件 ---------------- */

pub fn input_style(_theme: &Theme, status: text_input::Status) -> text_input::Style {
    let focused = matches!(status, text_input::Status::Focused { .. });
    let hovered = matches!(status, text_input::Status::Hovered);
    text_input::Style {
        background: Background::Color(rgba(0xffffff, if focused { 0.085 } else { 0.055 })),
        border: Border {
            color: if focused { PRIMARY } else if hovered { rgba(0xffffff, 0.22) } else { rgba(0xffffff, 0.12) },
            width: if focused { 1.4 } else { 1.0 },
            radius: 10.0.into(),
        },
        icon: TEXT_3,
        placeholder: TEXT_4,
        value: TEXT,
        selection: rgba(0x5b8cff, 0.40),
    }
}

pub fn editor_style(_theme: &Theme, status: text_editor::Status) -> text_editor::Style {
    let focused = matches!(status, text_editor::Status::Focused { .. });
    let hovered = matches!(status, text_editor::Status::Hovered);
    text_editor::Style {
        background: Background::Color(rgba(0x000000, 0.16)),
        border: Border {
            color: if focused { PRIMARY } else if hovered { rgba(0xffffff, 0.22) } else { rgba(0xffffff, 0.11) },
            width: if focused { 1.4 } else { 1.0 },
            radius: 12.0.into(),
        },
        placeholder: TEXT_4,
        value: TEXT,
        selection: rgba(0x5b8cff, 0.40),
    }
}

pub fn pick_style(_theme: &Theme, status: pick_list::Status) -> pick_list::Style {
    let opened = matches!(status, pick_list::Status::Opened { .. } | pick_list::Status::Hovered);
    pick_list::Style {
        text_color: TEXT,
        placeholder_color: TEXT_4,
        handle_color: TEXT_3,
        background: Background::Color(rgba(0xffffff, 0.06)),
        border: Border {
            color: if opened { PRIMARY } else { rgba(0xffffff, 0.12) },
            width: if opened { 1.4 } else { 1.0 },
            radius: 10.0.into(),
        },
    }
}

pub fn progress_style(_theme: &Theme) -> progress_bar::Style {
    progress_bar::Style {
        background: Background::Color(rgba(0xffffff, 0.10)),
        bar: Background::Color(PRIMARY),
        border: Border { color: Color::TRANSPARENT, width: 0.0, radius: 999.0.into() },
    }
}

pub fn radius(v: f32) -> Radius {
    v.into()
}

/// 四边内边距（上、右、下、左）。
pub fn pad(top: f32, right: f32, bottom: f32, left: f32) -> iced::Padding {
    iced::Padding { top, right, bottom, left }
}

/* ---------------- 补充样式 ---------------- */

pub fn menu_style(_theme: &Theme) -> iced::overlay::menu::Style {
    iced::overlay::menu::Style {
        text_color: TEXT,
        background: Background::Color(rgba(0x151c29, 0.98)),
        border: Border { color: rgba(0xffffff, 0.12), width: 1.0, radius: 10.0.into() },
        selected_text_color: Color::WHITE,
        selected_background: Background::Color(rgba(0x5b8cff, 0.30)),
        shadow: Shadow { color: rgba(0x000000, 0.45), offset: Vector::new(0.0, 10.0), blur_radius: 26.0 },
    }
}

pub fn tooltip_style(_theme: &Theme) -> container::Style {
    container::Style {
        text_color: Some(TEXT),
        background: Some(Background::Color(rgba(0x0e1420, 0.97))),
        border: Border { color: rgba(0xffffff, 0.12), width: 1.0, radius: 8.0.into() },
        shadow: Shadow { color: rgba(0x000000, 0.40), offset: Vector::new(0.0, 6.0), blur_radius: 16.0 },
        snap: true,
    }
}

pub fn tabbar_style(_theme: &Theme) -> container::Style {
    container::Style {
        text_color: None,
        background: Some(Background::Color(rgba(0xffffff, 0.04))),
        border: Border { color: BORDER_SOFT, width: 1.0, radius: 14.0.into() },
        shadow: Shadow::default(),
        snap: true,
    }
}

pub fn logo_style(_theme: &Theme) -> container::Style {
    container::Style {
        text_color: Some(Color::WHITE),
        background: Some(Background::Color(PRIMARY)),
        border: Border { color: rgba(0xffffff, 0.22), width: 1.0, radius: 8.0.into() },
        shadow: Shadow { color: rgba(0x5b8cff, 0.45), offset: Vector::new(0.0, 2.0), blur_radius: 10.0 },
        snap: true,
    }
}

pub fn accent_bar_style(_theme: &Theme) -> container::Style {
    container::Style {
        text_color: None,
        background: Some(Background::Color(PRIMARY)),
        border: Border { color: Color::TRANSPARENT, width: 0.0, radius: 2.0.into() },
        shadow: Shadow { color: rgba(0x5b8cff, 0.5), offset: Vector::new(0.0, 0.0), blur_radius: 6.0 },
        snap: true,
    }
}

pub fn scanbar_style(_theme: &Theme) -> container::Style {
    container::Style {
        text_color: None,
        background: Some(Background::Color(rgba(0xffffff, 0.045))),
        border: Border { color: BORDER, width: 1.0, radius: 14.0.into() },
        shadow: Shadow::default(),
        snap: true,
    }
}

/// 统计卡片：强调卡带蓝色调，普通卡为普通玻璃卡。
pub fn stat_box_style(accent: bool) -> impl Fn(&Theme) -> container::Style {
    move |_theme| container::Style {
        text_color: None,
        background: Some(Background::Color(if accent { rgba(0x5b8cff, 0.13) } else { CARD_BG })),
        border: Border {
            color: if accent { rgba(0x5b8cff, 0.30) } else { BORDER },
            width: 1.0,
            radius: 16.0.into(),
        },
        shadow: Shadow {
            color: if accent { rgba(0x5b8cff, 0.10) } else { rgba(0x000000, 0.20) },
            offset: Vector::new(0.0, 8.0),
            blur_radius: 22.0,
        },
        snap: true,
    }
}

pub fn stat_btn_style(accent: bool) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |_theme, status| {
        let hovered = matches!(status, button::Status::Hovered);
        let pressed = matches!(status, button::Status::Pressed);
        let bg = if accent {
            if pressed {
                rgba(0x5b8cff, 0.20)
            } else if hovered {
                rgba(0x5b8cff, 0.16)
            } else {
                rgba(0x5b8cff, 0.13)
            }
        } else if pressed {
            rgba(0xffffff, 0.09)
        } else if hovered {
            rgba(0xffffff, 0.075)
        } else {
            CARD_BG
        };
        button::Style {
            background: Some(Background::Color(bg)),
            text_color: TEXT,
            border: Border {
                color: if hovered {
                    if accent { PRIMARY } else { rgba(0xffffff, 0.22) }
                } else if accent {
                    rgba(0x5b8cff, 0.30)
                } else {
                    BORDER
                },
                width: 1.0,
                radius: 16.0.into(),
            },
            shadow: Shadow {
                color: if accent { rgba(0x5b8cff, 0.10) } else { rgba(0x000000, 0.20) },
                offset: Vector::new(0.0, 8.0),
                blur_radius: 22.0,
            },
            snap: true,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 内嵌的四个子集字体：只有它们（模拟未安装 LK Sans 的机器）时，
    /// 也必须能用同一个族名 "LK Sans" 匹配到 Light / Regular / Bold / Black 四个字重。
    #[test]
    fn embedded_fonts_cover_all_weights_under_one_family() {
        use fontdb::{Database, Family, Query, Stretch, Style, Weight};

        let mut db = Database::new();
        for bytes in embedded_fonts() {
            assert!(bytes.len() > 1024, "子集字体不应为空");
            db.load_font_data(bytes.to_vec());
        }
        assert_eq!(db.len(), 4, "四个子集字体应各解析出一个字体面");

        for (weight, expected) in [
            (Weight::LIGHT, 300u16),
            (Weight::NORMAL, 400),
            (Weight::BOLD, 700),
            (Weight::BLACK, 900),
        ] {
            let query = Query {
                families: &[Family::Name("LK Sans")],
                weight,
                stretch: Stretch::Normal,
                style: Style::Normal,
            };
            let id = db.query(&query).unwrap_or_else(|| panic!("找不到 LK Sans 字重 {}", expected));
            let face = db.face(id).unwrap();
            assert_eq!(face.weight.0, expected, "字重 {} 匹配到了 {}", expected, face.weight.0);
        }
    }

    #[test]
    fn ui_font_helpers_use_lk_sans() {
        assert_eq!(ui_font().family, iced::font::Family::Name("LK Sans"));
        assert_eq!(light_font().weight, Weight::Light);
        assert_eq!(heading_font().weight, Weight::Bold);
        assert_eq!(num_font().weight, Weight::Black);
    }
}
