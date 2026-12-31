//! 沉浸式标题栏：左侧品牌与状态胶囊（整条可拖动、双击最大化），右侧窗口控制按钮。

use iced::widget::{button, container, mouse_area, text, Row};
use iced::{Alignment, Color, Element, Length};

use crate::app::{App, Message};
use crate::icons;
use crate::theme;
use crate::ui::{icon, logo};

const BTN_W: f32 = 46.0;

pub fn titlebar(app: &App) -> Element<'_, Message> {
    let brand = Row::new()
        .spacing(9)
        .align_y(Alignment::Center)
        .push(logo(22.0))
        .push(text("Steam 分组 AI 助手").size(12.5).font(theme::semibold_font()).color(theme::TEXT))
        .push(
            container(text("v3.0").size(10).font(theme::semibold_font()).color(theme::TEXT_3))
                .padding([1, 7])
                .style(theme::version_chip_style),
        );

    let left = Row::new()
        .spacing(12)
        .align_y(Alignment::Center)
        .push(brand)
        .push(steam_pill(app));

    let drag = mouse_area(
        container(left)
            .width(Length::Fill)
            .height(Length::Fill)
            .align_y(Alignment::Center)
            .padding(theme::pad(0.0, 14.0, 0.0, 14.0)),
    )
    .on_press(Message::WinDrag)
    .on_double_click(Message::WinToggleMax);

    let buttons = Row::new()
        .align_y(Alignment::Center)
        .push(win_btn(icons::MINIMIZE, Message::WinMinimize, false))
        .push(win_btn(
            if app.maximized { icons::RESTORE } else { icons::MAXIMIZE },
            Message::WinToggleMax,
            false,
        ))
        .push(win_btn(icons::CLOSE, Message::WinClose, true));

    container(
        Row::new()
            .width(Length::Fill)
            .height(Length::Fixed(theme::TITLEBAR_H))
            .push(drag)
            .push(buttons),
    )
    .width(Length::Fill)
    .height(Length::Fixed(theme::TITLEBAR_H))
    .into()
}

fn steam_pill(app: &App) -> Element<'_, Message> {
    let (color, label) = match &app.state {
        None => (theme::TEXT_4, "正在检查 Steam…"),
        Some(s) if s.steam_running => (theme::WARN, "Steam 正在运行"),
        Some(_) => (theme::SUCCESS, "Steam 未运行"),
    };
    let dot = container(iced::widget::space().width(Length::Fixed(6.0)).height(Length::Fixed(6.0))).style(move |_| {
        iced::widget::container::Style {
            background: Some(iced::Background::Color(color)),
            border: iced::Border { color: Color::TRANSPARENT, width: 0.0, radius: 999.0.into() },
            ..Default::default()
        }
    });
    container(
        Row::new()
            .spacing(6)
            .align_y(Alignment::Center)
            .push(dot)
            .push(text(label).size(11).color(theme::TEXT_2)),
    )
    .padding([3, 9])
    .style(theme::glass_pill_style(color))
    .into()
}

fn win_btn<'a>(icon_bytes: &'static [u8], msg: Message, close: bool) -> Element<'a, Message> {
    let glyph = container(icon(icon_bytes, 15.0, theme::TEXT_2))
        .width(Length::Fixed(BTN_W))
        .height(Length::Fixed(theme::TITLEBAR_H))
        .center_x(Length::Fixed(BTN_W))
        .center_y(Length::Fixed(theme::TITLEBAR_H));
    button(glyph)
        .padding(0)
        .width(Length::Fixed(BTN_W))
        .height(Length::Fixed(theme::TITLEBAR_H))
        .on_press(msg)
        .style(theme::win_btn_style(close))
        .into()
}
