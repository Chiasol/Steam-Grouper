//! 主窗口框架：沉浸式标题栏 + 侧边栏 + 内容区（页头 / 进度条 / 页面内容），
//! 以及窗口边缘缩放热区、模态框与 Toast 浮层。

mod header;
mod sidebar;
mod titlebar;

use iced::widget::{container, mouse_area, opaque, scrollable, space, stack, text, Column, Row};
use iced::{Alignment, Color, Element, Length, Padding};

use crate::app::{App, ConfirmDialog, Message};
use crate::model::Tab;
use crate::motion;
use crate::theme::{self, BtnKind};
use crate::ui::{self, btn, card_title};
use crate::views;

pub fn view(app: &App) -> Element<'_, Message> {
    let content = content_area(app);

    let shell = Column::new()
        .width(Length::Fill)
        .height(Length::Fill)
        .push(titlebar::titlebar(app))
        .push(
            Row::new()
                .width(Length::Fill)
                .height(Length::Fill)
                .push(sidebar::sidebar(app))
                .push(
                    container(space().width(Length::Fixed(1.0)).height(Length::Fill))
                        .width(Length::Fixed(1.0))
                        .height(Length::Fill)
                        .style(theme::sidebar_line_style),
                )
                .push(
                    container(content)
                        .width(Length::Fill)
                        .height(Length::Fill)
                        .style(theme::content_style),
                ),
        );
    let root = container(shell)
        .width(Length::Fill)
        .height(Length::Fill)
        .style(theme::shell_style);

    let mut layers: Vec<Element<'_, Message>> = vec![root.into()];

    if let Some(d) = &app.confirm {
        layers.push(modal_layer(confirm_card(d), motion::modal_progress(&app.motion)));
    } else if app.modal_wanted {
        layers.push(modal_layer(steam_modal(app), motion::modal_progress(&app.motion)));
    }
    if let Some(t) = &app.toast {
        // 进场：从下方 14px 淡入上移到位；退场：向下 10px 淡出
        let (alpha, rise) = motion::toast_phase(&app.motion);
        let toast = container(
            container(
                text(t.msg.clone())
                    .size(13)
                    .font(theme::semibold_font())
                    .color(Color { a: alpha, ..Color::WHITE }),
            )
            .padding([10, 16])
            .style(theme::toast_style(t.error, alpha)),
        )
        .width(Length::Fill)
        .height(Length::Fill)
        .padding(Padding { top: 22.0, right: 22.0, bottom: 22.0 - rise, left: 22.0 })
        .align_x(Alignment::End)
        .align_y(Alignment::End);
        layers.push(toast.into());
    }
    // 窗口缩放热区放在最上层：贴边 4px 可拖拽缩放
    layers.push(resize_layer());

    stack(layers).width(Length::Fill).height(Length::Fill).into()
}

/* ---------------- 内容区 ---------------- */

fn content_area<'a>(app: &'a App) -> Element<'a, Message> {
    if app.loading {
        // 启动读取本地数据时的短暂空窗：整页骨架屏（随脉冲呼吸）
        return ui::skeleton_page(motion::pulse());
    }
    if let Some(err) = &app.boot_error {
        return centered(
            Column::new()
                .spacing(12)
                .align_x(Alignment::Center)
                .push(text("读取状态失败").size(16).font(theme::semibold_font()).color(theme::DANGER))
                .push(text(err.clone()).size(13).color(theme::TEXT_2))
                .push(btn("重试", BtnKind::Primary, Some(Message::BootRetry))),
        );
    }
    if app.state.is_none() {
        return centered(Column::new().push(text("没有可显示的数据").size(13).color(theme::TEXT_3)));
    }

    let mut col = Column::new()
        .width(Length::Fill)
        .height(Length::Fill)
        .push(header::header(app));
    if let Some(bar) = &app.scan_bar {
        col = col.push(header::scan_bar(app, bar));
    }
    // 设置页：锚点导航固定在页头与内容区之间（不随页面滚动消失）
    if app.tab == Tab::Settings {
        col = col.push(
            container(views::settings::anchor_nav(app))
                .padding(theme::pad(0.0, 28.0, 10.0, 28.0))
                .width(Length::Fill)
                .center_x(Length::Fill),
        );
    }
    col = col.push(page_body(app));

    // 切页 / 进入或退出总览详情：内容自下略微上移，同时一层深色遮罩淡出
    let p = motion::page_progress(&app.motion);
    if p >= 1.0 {
        return col.into();
    }
    let e = motion::ease_out(p);
    let shift = (1.0 - e) * 10.0;
    let shifted = container(col)
        .padding(Padding { top: shift, right: 0.0, bottom: 0.0, left: 0.0 })
        .width(Length::Fill)
        .height(Length::Fill);
    let veil = container(space())
        .width(Length::Fill)
        .height(Length::Fill)
        .style(theme::page_veil((1.0 - e) * 0.72));
    stack(vec![shifted.into(), veil.into()])
        .width(Length::Fill)
        .height(Length::Fill)
        .into()
}

fn centered<'a>(inner: impl Into<Element<'a, Message>>) -> Element<'a, Message> {
    container(inner)
        .width(Length::Fill)
        .height(Length::Fill)
        .center_x(Length::Fill)
        .center_y(Length::Fill)
        .padding(40)
        .into()
}

fn page_body<'a>(app: &'a App) -> Element<'a, Message> {
    let mut col = Column::new().spacing(14).width(Length::Fill);
    col = col.push(header::banners(app));
    if app.tab == Tab::Pending {
        col = col.push(header::stats_row(app));
    }
    col = col.push(match app.tab {
        Tab::Pending => views::pending::panel(app),
        Tab::Overview => views::overview::panel(app),
        Tab::Auto => views::auto::panel(app),
        Tab::History => views::history::panel(app),
        Tab::Settings => views::settings::panel(app),
    });
    col = col.push(space().height(Length::Fixed(24.0)));

    let inner = container(col).max_width(1060.0).width(Length::Fill);
    scrollable(
        container(inner)
            .padding(theme::pad(10.0, 28.0, 0.0, 28.0))
            .width(Length::Fill)
            .center_x(Length::Fill),
    )
    .id(page_scroll_id(app.tab))
    .height(Length::Fill)
    .width(Length::Fill)
    .into()
}

/// 页面滚动区的控件 id（每个页签一个，便于切页后把滚动位置归零）。
pub fn page_scroll_id(tab: Tab) -> iced::widget::Id {
    iced::widget::Id::new(match tab {
        Tab::Pending => "page-pending",
        Tab::Overview => "page-overview",
        Tab::Auto => "page-auto",
        Tab::History => "page-history",
        Tab::Settings => "page-settings",
    })
}

/// 设置页 7 张卡片的锚点 id（与 `settings.rs` 里的节号 1..=7 一一对应）。
pub const SETTINGS_ANCHOR_IDS: [&str; 7] = [
    "settings-sec-1",
    "settings-sec-2",
    "settings-sec-3",
    "settings-sec-4",
    "settings-sec-5",
    "settings-sec-6",
    "settings-sec-7",
];

/// 设置页卡片锚点 id（节号 1..=7；越界时归到最后一节）。
pub fn settings_anchor_id(sec: usize) -> iced::widget::Id {
    let idx = sec.clamp(1, SETTINGS_ANCHOR_IDS.len()) - 1;
    iced::widget::Id::new(SETTINGS_ANCHOR_IDS[idx])
}

/// 查询某张设置卡片在页面滚动内容里的纵向位置（内容坐标 y），供锚点导航滚动定位。
///
/// 卡片容器带 `settings_anchor_id(sec)` 作为 id；本 Operation 遍历控件树时记录卡片的布局位置，
/// 并减去设置页滚动区视口顶部，换算成滚动内容的 y 偏移。未找到时返回 `None`。
/// （滚动内容的布局坐标本身就是内容坐标，不随当前滚动位置变化。）
pub struct AnchorOp {
    pub sec: usize,
    pub y: Option<f32>,
    pub viewport_top: Option<f32>,
}

impl iced::advanced::widget::Operation<Option<f32>> for AnchorOp {
    fn container(&mut self, id: Option<&iced::widget::Id>, bounds: iced::Rectangle) {
        if let Some(id) = id {
            if *id == settings_anchor_id(self.sec) {
                self.y = Some(bounds.y);
            }
        }
    }

    fn scrollable(
        &mut self,
        id: Option<&iced::widget::Id>,
        bounds: iced::Rectangle,
        _content_bounds: iced::Rectangle,
        _translation: iced::Vector,
        _state: &mut dyn iced::advanced::widget::operation::Scrollable,
    ) {
        if let Some(id) = id {
            if *id == page_scroll_id(Tab::Settings) {
                self.viewport_top = Some(bounds.y);
            }
        }
    }

    fn traverse(
        &mut self,
        operate: &mut dyn FnMut(&mut dyn iced::advanced::widget::Operation<Option<f32>>),
    ) {
        operate(self);
    }

    fn finish(&self) -> iced::advanced::widget::operation::Outcome<Option<f32>> {
        let target = match (self.y, self.viewport_top) {
            // 卡片在滚动内容里的偏移 = 卡片的布局 y - 滚动区视口顶部 y
            (Some(cy), Some(top)) => Some((cy - top).max(0.0)),
            (Some(cy), None) => Some(cy.max(0.0)),
            _ => None,
        };
        iced::advanced::widget::operation::Outcome::Some(target)
    }
}

/// 把指定页签的滚动区滚回顶部（切页时调用）。
pub fn scroll_top(tab: Tab) -> iced::Task<Message> {
    iced::widget::operation::scroll_to(
        page_scroll_id(tab),
        iced::widget::operation::AbsoluteOffset { x: None, y: Some(0.0) },
    )
}

/* ---------------- 窗口缩放热区 ---------------- */

fn resize_layer() -> Element<'static, Message> {
    use iced::window::Direction as D;

    fn handle(dir: D, ax: Alignment, ay: Alignment, w: Length, h: Length) -> Element<'static, Message> {
        let area = mouse_area(space().width(w).height(h)).on_press(Message::WinResize(dir));
        container(area)
            .width(Length::Fill)
            .height(Length::Fill)
            .align_x(ax)
            .align_y(ay)
            .into()
    }

    const T: f32 = 4.0;
    const C: f32 = 9.0;
    let fill = Length::Fill;
    let fx = |v: f32| Length::Fixed(v);

    stack(vec![
        handle(D::North, Alignment::Start, Alignment::Start, fill, fx(T)),
        handle(D::South, Alignment::Start, Alignment::End, fill, fx(T)),
        handle(D::West, Alignment::Start, Alignment::Start, fx(T), fill),
        handle(D::East, Alignment::End, Alignment::Start, fx(T), fill),
        handle(D::NorthWest, Alignment::Start, Alignment::Start, fx(C), fx(C)),
        handle(D::NorthEast, Alignment::End, Alignment::Start, fx(C), fx(C)),
        handle(D::SouthWest, Alignment::Start, Alignment::End, fx(C), fx(C)),
        handle(D::SouthEast, Alignment::End, Alignment::End, fx(C), fx(C)),
    ])
    .width(Length::Fill)
    .height(Length::Fill)
    .into()
}

/* ---------------- 浮层 ---------------- */

/// 模态浮层：遮罩按 `reveal` 淡入，卡片从下方 10px 处上移到位。
fn modal_layer<'a>(content: Element<'a, Message>, reveal: f32) -> Element<'a, Message> {
    let e = motion::ease_out(reveal);
    let shift = (1.0 - e) * 10.0;
    opaque(
        container(content)
            .padding(Padding { top: 20.0 + shift, right: 20.0, bottom: 20.0 - shift, left: 20.0 })
            .width(Length::Fill)
            .height(Length::Fill)
            .center_x(Length::Fill)
            .center_y(Length::Fill)
            .style(theme::modal_backdrop(e)),
    )
    .into()
}

fn confirm_card<'a>(d: &'a ConfirmDialog) -> Element<'a, Message> {
    let mut col = Column::new().spacing(14).width(Length::Fill).max_width(560.0);
    col = col.push(card_title(d.title.clone()));
    if !d.body.is_empty() {
        col = col.push(text(d.body.clone()).size(13).color(theme::TEXT_2).line_height(1.55));
    }
    let actions = Row::new()
        .spacing(8)
        .align_y(Alignment::Center)
        .width(Length::Fill)
        .push(space().width(Length::Fill))
        .push(btn("取消", BtnKind::Secondary, Some(Message::ConfirmCancel)))
        .push(btn(
            d.label.clone(),
            if d.danger { BtnKind::DangerSolid } else { BtnKind::Primary },
            Some(Message::ConfirmAccept),
        ));
    col = col.push(actions);
    container(col).padding(24).max_width(600.0).style(theme::modal_card).into()
}

fn steam_modal<'a>(app: &'a App) -> Element<'a, Message> {
    let (ok, status_text) = &app.modal_status;
    let dot_color = if *ok { theme::SUCCESS } else { theme::WARN };
    let mut col = Column::new().spacing(12).width(Length::Fill).max_width(520.0);
    col = col.push(card_title("需要先完全退出 Steam"));
    col = col.push(text("Steam 正在占用本地分组数据，请先完全退出：").size(13).color(theme::TEXT_2));
    for line in [
        "1. 托盘右键 Steam →「退出」（可能在 ^ 折叠区）；",
        "2. 等几秒，确认窗口与托盘图标都消失；",
        "3. 点「重新检查」，通过后自动继续。",
    ] {
        col = col.push(text(line).size(13).color(theme::TEXT_2));
    }
    let dot = container(space().width(Length::Fixed(8.0)).height(Length::Fixed(8.0))).style(move |_| {
        iced::widget::container::Style {
            background: Some(iced::Background::Color(dot_color)),
            border: iced::Border { color: Color::TRANSPARENT, width: 0.0, radius: 999.0.into() },
            ..Default::default()
        }
    });
    col = col.push(
        Row::new()
            .spacing(8)
            .align_y(Alignment::Center)
            .push(dot)
            .push(text(status_text.clone()).size(13).color(theme::TEXT_2)),
    );
    let actions = Row::new()
        .spacing(8)
        .align_y(Alignment::Center)
        .width(Length::Fill)
        .push(space().width(Length::Fill))
        .push(btn("重新检查", BtnKind::Secondary, Some(Message::ModalRecheck)))
        .push(btn("取消", BtnKind::Secondary, Some(Message::ModalClose)));
    col = col.push(actions);
    container(col).padding(24).max_width(560.0).style(theme::modal_card).into()
}
