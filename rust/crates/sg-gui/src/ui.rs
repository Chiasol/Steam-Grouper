#![allow(dead_code)]
//! 小型界面组件封装：胶囊、按钮、卡片、提示条、字段等。

use iced::widget::{button, container, space, text, Button, Column, Container, Row};
use iced::{Alignment, Background, Border, Color, Element, Length, Shadow, Vector};

use crate::app::Message;
use crate::icons;
use crate::model::TestState;
use crate::theme::{self, BtnKind, PillKind, Tone};

pub fn chip<'a>(label: impl Into<String>, tone: Tone) -> Container<'a, Message> {
    let (_, fg, _) = tone.colors();
    container(text(label.into()).size(12).color(fg)).padding([2, 8]).style(theme::chip_style(tone))
}

pub fn pill<'a>(label: impl Into<String>, kind: PillKind) -> Container<'a, Message> {
    let fg = match kind {
        PillKind::Idle => theme::TEXT_2,
        PillKind::Ok => theme::SUCCESS,
        PillKind::Run => theme::WARN,
    };
    container(text(label.into()).size(12).color(fg)).padding([4, 12]).style(theme::pill_style(kind))
}

pub fn btn<'a>(label: impl Into<String>, kind: BtnKind, on_press: Option<Message>) -> Button<'a, Message> {
    button(text(label.into()).size(13).align_x(Alignment::Center))
        .padding([7, 14])
        .style(theme::button_style(kind))
        .on_press_maybe(on_press)
}

pub fn btn_sm<'a>(label: impl Into<String>, kind: BtnKind, on_press: Option<Message>) -> Button<'a, Message> {
    button(text(label.into()).size(12).align_x(Alignment::Center))
        .padding([4, 10])
        .style(theme::button_style(kind))
        .on_press_maybe(on_press)
}

pub fn card<'a>(content: impl Into<Element<'a, Message>>) -> Container<'a, Message> {
    container(content).padding(16).width(Length::Fill).style(theme::card_style)
}

pub fn soft_card<'a>(content: impl Into<Element<'a, Message>>) -> Container<'a, Message> {
    container(content).padding(12).width(Length::Fill).style(theme::soft_box_style)
}

pub fn banner_warn<'a>(content: impl Into<Element<'a, Message>>) -> Container<'a, Message> {
    container(content).padding([10, 14]).width(Length::Fill).style(theme::banner_warn_style)
}

pub fn banner_info<'a>(content: impl Into<Element<'a, Message>>) -> Container<'a, Message> {
    container(content).padding([10, 14]).width(Length::Fill).style(theme::banner_info_style)
}

/// 说明文字（小字灰色，Light 字重）。
pub fn hint<'a>(s: impl Into<String>) -> iced::widget::Text<'a> {
    text(s.into()).size(12).font(theme::light_font()).color(theme::TEXT_3)
}

/// 一行「标签 + 内容」的表单项说明。
pub fn kv<'a>(label: impl Into<String>, value: impl Into<String>) -> Row<'a, Message> {
    Row::with_children(vec![
        text(label.into()).size(12).color(theme::TEXT_3).into(),
        text(value.into()).size(12).color(theme::TEXT_2).into(),
    ])
    .spacing(6)
    .align_y(Alignment::Center)
}

/// 可折叠标题行（纯文字 + 箭头），点击后返回消息。
pub fn fold_head<'a>(label: impl Into<String>, open: bool, on_toggle: Message) -> Button<'a, Message> {
    let arrow = if open { "▽" } else { "▷" };
    button(
        Row::with_children(vec![
            text(arrow).size(12).color(theme::TEXT_3).into(),
            text(label.into()).size(12).color(theme::TEXT_2).into(),
        ])
        .spacing(4)
        .align_y(Alignment::Center),
    )
    .padding([2, 4])
    .style(theme::button_style(BtnKind::Ghost))
    .on_press(on_toggle)
}

/// 状态圆点：测试状态等场景使用，`glow` 时带一圈柔光。
pub fn status_dot<'a>(color: Color, glow: bool) -> Element<'a, Message> {
    container(space().width(Length::Fixed(8.0)).height(Length::Fixed(8.0)))
        .style(move |_| iced::widget::container::Style {
            background: Some(Background::Color(color)),
            border: Border { color: Color::TRANSPARENT, width: 0.0, radius: 999.0.into() },
            shadow: if glow {
                Shadow { color: Color { a: 0.55, ..color }, offset: Vector::new(0.0, 0.0), blur_radius: 8.0 }
            } else {
                Shadow::default()
            },
            ..Default::default()
        })
        .into()
}

/// 连接测试状态：圆点 + 文案（未测试 / 测试中… / 成功 / 失败）。
pub fn test_result<'a>(label: &'static str, state: &'a TestState) -> Element<'a, Message> {
    let (dot, fg, msg, glow) = match state {
        TestState::Idle => (theme::TEXT_4, theme::TEXT_3, label, false),
        TestState::Running => (theme::WARN, theme::TEXT_3, "测试中…", false),
        TestState::Done { ok: true, text } => (theme::SUCCESS, theme::SUCCESS, text.as_str(), true),
        TestState::Done { ok: false, text } => (theme::DANGER, theme::DANGER, text.as_str(), false),
    };
    Row::new()
        .spacing(6)
        .align_y(Alignment::Center)
        .push(status_dot(dot, glow))
        .push(text(msg).size(12).color(fg))
        .into()
}

/* ---------------- 骨架屏 ---------------- */

/// 骨架屏占位块：圆角半透明块，随脉冲 `alpha`（0..=1）呼吸。
pub fn skel<'a>(width: Length, height: f32, radius: f32, alpha: f32) -> Element<'a, Message> {
    container(space())
        .width(width)
        .height(Length::Fixed(height))
        .style(theme::skeleton_style(radius, alpha))
        .into()
}

/// 待处理卡片形态的骨架屏（封面块 + 标题 / 说明 / 按钮占位）。
pub fn skeleton_card<'a>(alpha: f32) -> Element<'a, Message> {
    let boxed = container(
        Column::new()
            .spacing(7)
            .width(Length::Fill)
            .push(skel(Length::Fill, 13.0, 5.0, alpha))
            .push(skel(Length::Fixed(280.0), 13.0, 5.0, alpha))
            .push(skel(Length::Fixed(170.0), 10.0, 5.0, alpha)),
    )
    .padding(10)
    .width(Length::Fill)
    .style(theme::soft_box_style);
    let buttons = Row::new()
        .spacing(8)
        .push(skel(Length::Fixed(86.0), 29.0, 9.0, alpha))
        .push(skel(Length::Fixed(86.0), 29.0, 9.0, alpha))
        .push(skel(Length::Fixed(56.0), 29.0, 9.0, alpha));
    let info = Column::new()
        .spacing(9)
        .width(Length::Fill)
        .push(
            Row::new()
                .spacing(8)
                .align_y(Alignment::Center)
                .push(skel(Length::Fixed(170.0), 16.0, 5.0, alpha))
                .push(skel(Length::Fixed(52.0), 12.0, 5.0, alpha)),
        )
        .push(skel(Length::Fixed(210.0), 11.0, 5.0, alpha))
        .push(boxed)
        .push(buttons);
    let body = Row::new()
        .spacing(14)
        .align_y(Alignment::Start)
        .width(Length::Fill)
        .push(skel(Length::Fixed(168.0), 78.0, 10.0, alpha))
        .push(container(info).width(Length::Fill));
    container(body)
        .padding(14)
        .width(Length::Fill)
        .style(theme::card_style)
        .into()
}

/// 整页骨架屏：用于启动读取本地数据的短暂空窗（页头 + 统计卡 + 卡片列表）。
pub fn skeleton_page<'a>(alpha: f32) -> Element<'a, Message> {
    let head = container(
        Row::new()
            .spacing(12)
            .align_y(Alignment::Center)
            .width(Length::Fill)
            .push(
                Column::new()
                    .spacing(7)
                    .width(Length::Fill)
                    .push(skel(Length::Fixed(170.0), 24.0, 6.0, alpha))
                    .push(skel(Length::Fixed(330.0), 12.0, 5.0, alpha)),
            )
            .push(skel(Length::Fixed(128.0), 34.0, 10.0, alpha)),
    )
    .padding(theme::pad(10.0, 28.0, 10.0, 28.0))
    .width(Length::Fill);
    let stats = Row::new()
        .spacing(12)
        .width(Length::Fill)
        .push(container(skel(Length::Fill, 30.0, 6.0, alpha)).width(Length::FillPortion(1)).padding(theme::pad(13.0, 18.0, 13.0, 18.0)))
        .push(container(skel(Length::Fill, 30.0, 6.0, alpha)).width(Length::FillPortion(1)).padding(theme::pad(13.0, 18.0, 13.0, 18.0)))
        .push(container(skel(Length::Fill, 30.0, 6.0, alpha)).width(Length::FillPortion(1)).padding(theme::pad(13.0, 18.0, 13.0, 18.0)));
    let mut body = Column::new().spacing(14).width(Length::Fill).max_width(1060.0);
    body = body.push(stats);
    body = body.push(
        Row::new()
            .spacing(8)
            .align_y(Alignment::Center)
            .push(skel(Length::Fixed(80.0), 18.0, 5.0, alpha))
            .push(skel(Length::Fixed(44.0), 20.0, 999.0, alpha)),
    );
    for _ in 0..3 {
        body = body.push(skeleton_card(alpha));
    }
    Column::new()
        .width(Length::Fill)
        .height(Length::Fill)
        .push(head)
        .push(
            container(container(body).padding(theme::pad(10.0, 28.0, 0.0, 28.0)).width(Length::Fill).center_x(Length::Fill))
                .width(Length::Fill)
                .height(Length::Fill),
        )
        .into()
}

/// 分组方案预览形态的骨架屏（用于生成分组方案过程中）。
pub fn skeleton_plan<'a>(alpha: f32) -> Element<'a, Message> {
    let mut col = Column::new().spacing(10).width(Length::Fill);
    col = col.push(skel(Length::Fixed(260.0), 12.0, 5.0, alpha));
    col = col.push(
        Row::new()
            .spacing(6)
            .push(skel(Length::Fixed(86.0), 24.0, 999.0, alpha))
            .push(skel(Length::Fixed(104.0), 24.0, 999.0, alpha))
            .push(skel(Length::Fixed(104.0), 24.0, 999.0, alpha)),
    );
    for i in 0..4 {
        let title_w = [150.0, 190.0, 132.0, 168.0][i];
        let mut g = Column::new().spacing(7).width(Length::Fill);
        g = g.push(
            Row::new()
                .spacing(8)
                .align_y(Alignment::Center)
                .push(skel(Length::Fixed(12.0), 12.0, 3.0, alpha))
                .push(skel(Length::Fixed(title_w), 15.0, 5.0, alpha))
                .push(skel(Length::Fixed(46.0), 20.0, 999.0, alpha)),
        );
        g = g.push(skel(Length::Fill, 12.0, 5.0, alpha));
        g = g.push(skel(Length::Fixed(360.0), 12.0, 5.0, alpha));
        col = col.push(container(g).padding(10).width(Length::Fill).style(theme::soft_box_style));
    }
    col.into()
}

/// 几行文字的骨架屏（用于总览描述 / AI 分析生成中）。
pub fn skeleton_lines<'a>(alpha: f32, widths: &[f32]) -> Element<'a, Message> {
    let mut col = Column::new().spacing(6).width(Length::Fill);
    for &w in widths {
        let width = if w <= 0.0 { Length::Fill } else { Length::Fixed(w) };
        col = col.push(skel(width, 12.0, 5.0, alpha));
    }
    col.into()
}

/// 横向流式排列的一组元素（自动换行）。
pub fn chip_flow<'a>(items: Vec<Element<'a, Message>>) -> Element<'a, Message> {
    Row::with_children(items)
        .spacing(6)
        .align_y(Alignment::Center)
        .wrap()
        .vertical_spacing(6)
        .into()
}

/// 卡片标题：左侧一条强调色竖条 + 标题文字。
pub fn card_title<'a>(title: impl Into<String>) -> Row<'a, Message> {
    let bar = container(iced::widget::space().width(Length::Fixed(3.0)).height(Length::Fixed(14.0)))
        .style(theme::accent_bar_style);
    Row::with_children(vec![
        bar.into(),
        text(title.into()).size(15).font(theme::semibold_font()).color(theme::TEXT).into(),
    ])
    .spacing(8)
    .align_y(Alignment::Center)
}

/// 深色小气泡，用于给胶囊等控件补充说明。
pub fn tip<'a>(content: Element<'a, Message>, tip_text: impl Into<String>) -> Element<'a, Message> {
    iced::widget::tooltip(
        content,
        container(text(tip_text.into()).size(12))
            .padding([6, 9])
            .max_width(320.0)
            .style(theme::tooltip_style),
        iced::widget::tooltip::Position::Top,
    )
    .into()
}

/// 等宽数字/编号文字颜色辅助。
pub fn mono<'a>(s: impl Into<String>) -> iced::widget::Text<'a> {
    text(s.into()).size(11).color(theme::TEXT_4).font(theme::mono_font())
}

/// 生成一列用于包裹可见分隔线的空条目（避免空列）。
pub fn empty<'a>(title: impl Into<String>, sub: Option<String>) -> Container<'a, Message> {
    let mut col = Column::new().spacing(4).align_x(Alignment::Center);
    col = col.push(text(title.into()).size(14).color(theme::TEXT_2).font(theme::semibold_font()));
    if let Some(s) = sub {
        col = col.push(text(s).size(12).font(theme::light_font()).color(theme::TEXT_3));
    }
    container(col)
        .padding([28, 16])
        .width(Length::Fill)
        .center_x(Length::Fill)
        .style(theme::soft_box_style)
}

/// 品牌标志（多色渐变 SVG，不重新着色）。
pub fn logo<'a>(size: f32) -> Element<'a, Message> {
    iced::widget::svg(iced::widget::svg::Handle::from_memory(icons::LOGO))
        .width(Length::Fixed(size))
        .height(Length::Fixed(size))
        .into()
}

/// 线性图标（SVG，着色为指定颜色）。
pub fn icon<'a>(bytes: &'static [u8], size: f32, color: iced::Color) -> Element<'a, Message> {
    iced::widget::svg(iced::widget::svg::Handle::from_memory(bytes))
        .width(Length::Fixed(size))
        .height(Length::Fixed(size))
        .style(move |_, _| iced::widget::svg::Style { color: Some(color) })
        .into()
}

/// 侧边栏导航项：左侧指示条 + 图标 + 文字 + 可选计数徽标。
///
/// `bar` 为左侧指示条的展开程度（0..=1）：当前页为 1，切页时由 [sidebar] 驱动旧项收缩、新项展开。
pub fn nav_item<'a>(
    icon_bytes: &'static [u8],
    label: &'a str,
    active: bool,
    bar: f32,
    badge: Option<i64>,
    on_press: Message,
) -> Element<'a, Message> {
    let fg = if active { theme::SIDEBAR_TEXT_STRONG } else { theme::SIDEBAR_TEXT };
    let icon_color = if active { theme::ACCENT_TEXT } else { theme::SIDEBAR_TEXT };
    let b = bar.clamp(0.0, 1.0);
    let bar_h = 4.0 + 12.0 * b;
    let indicator = iced::widget::container(iced::widget::space().width(Length::Fixed(3.0)).height(Length::Fixed(bar_h)))
        .style(theme::nav_indicator_style(b));
    let mut row = Row::new()
        .spacing(10)
        .align_y(Alignment::Center)
        .push(indicator)
        .push(icon(icon_bytes, 17.0, icon_color))
        .push(
            text(label)
                .size(13.5)
                .font(if active { theme::semibold_font() } else { theme::ui_font() })
                .color(fg)
                .width(Length::Fill),
        );
    if let Some(n) = badge {
        row = row.push(
            container(
                text(n.to_string())
                    .size(10.5)
                    .font(theme::semibold_font())
                    .color(if active { theme::c(0xdbe6ff) } else { theme::TEXT_3 }),
            )
            .padding([1, 7])
            .style(theme::sidebar_badge_style(active)),
        );
    }
    button(row)
        .padding([8, 10])
        .width(Length::Fill)
        .on_press(on_press)
        .style(theme::sidebar_item_style(active))
        .into()
}
