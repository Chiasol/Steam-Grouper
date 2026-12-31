//! 侧边栏：半透明玻璃竖栏，承载五个主导航与退出入口。

use iced::widget::{button, container, space, text, Column, Row};
use iced::{Alignment, Element, Length};

use crate::app::{App, ConfirmDialog, Message};
use crate::icons;
use crate::model::Tab;
use crate::motion;
use crate::theme;
use crate::ui::{icon, nav_item};

pub fn sidebar<'a>(app: &'a App) -> Element<'a, Message> {
    let st = app.state.as_ref();
    let pending_badge = st.map(|s| s.total_pending()).unwrap_or(0);
    let groups_badge = st.and_then(|s| s.overview.as_ref()).map(|o| o.groups.len()).unwrap_or(0);

    let mut col = Column::new()
        .width(Length::Fill)
        .height(Length::Fill)
        .padding(theme::pad(10.0, 10.0, 12.0, 10.0))
        .spacing(2);

    col = col.push(section_label("资料库"));
    col = col.push(nav_item(
        icons::PENDING,
        "待处理",
        app.tab == Tab::Pending,
        bar_for(app, Tab::Pending),
        if pending_badge > 0 { Some(pending_badge as i64) } else { None },
        Message::Tab(Tab::Pending),
    ));
    col = col.push(nav_item(
        icons::OVERVIEW,
        "分组总览",
        app.tab == Tab::Overview,
        bar_for(app, Tab::Overview),
        if groups_badge > 0 { Some(groups_badge as i64) } else { None },
        Message::Tab(Tab::Overview),
    ));
    col = col.push(nav_item(
        icons::AUTO,
        "自动分组",
        app.tab == Tab::Auto,
        bar_for(app, Tab::Auto),
        None,
        Message::Tab(Tab::Auto),
    ));

    col = col.push(section_label("记录"));
    col = col.push(nav_item(
        icons::HISTORY,
        "记录与备份",
        app.tab == Tab::History,
        bar_for(app, Tab::History),
        None,
        Message::Tab(Tab::History),
    ));

    col = col.push(section_label("系统"));
    col = col.push(nav_item(
        icons::SETTINGS,
        "设置",
        app.tab == Tab::Settings,
        bar_for(app, Tab::Settings),
        None,
        Message::Tab(Tab::Settings),
    ));

    col = col.push(space().height(Length::Fill));

    col = col.push(
        container(container(space().height(Length::Fixed(1.0))).width(Length::Fill).style(theme::sidebar_line_style))
            .padding(theme::pad(6.0, 4.0, 6.0, 4.0))
            .width(Length::Fill),
    );

    let quit_label = Row::new()
        .spacing(10)
        .align_y(Alignment::Center)
        .push(icon(icons::QUIT, 16.0, theme::SIDEBAR_TEXT))
        .push(text("退出程序").size(13).color(theme::SIDEBAR_TEXT).width(Length::Fill));
    let quit = button(quit_label)
        .padding([9, 12])
        .width(Length::Fill)
        .style(theme::sidebar_ghost_style())
        .on_press(Message::ConfirmOpen(Box::new(ConfirmDialog {
            title: "退出 Steam 分组 AI 助手？".into(),
            body: "退出后窗口会关闭；还没保存的设置修改不会保留。下次重新运行程序即可再次打开。".into(),
            label: "退出程序".into(),
            danger: false,
            action: crate::app::ConfirmAction::Quit,
        })));
    col = col.push(quit);

    col = col.push(
        container(
            Column::new()
                .spacing(3)
                .push(text("本地运行 · 数据仅保存在本机").size(10.5).color(theme::SIDEBAR_DIM))
                .push(text("Ctrl+1–5 切页 · Ctrl+S 保存").size(10.0).color(theme::SIDEBAR_DIM))
                .push(text("Esc 关闭弹层 / 返回").size(10.0).color(theme::SIDEBAR_DIM)),
        )
        .padding(theme::pad(8.0, 12.0, 0.0, 12.0)),
    );

    let panel = container(col).width(Length::Fill).height(Length::Fill).style(theme::sidebar_style);
    container(panel)
        .width(Length::Fixed(theme::SIDEBAR_W))
        .height(Length::Fill)
        .into()
}

fn section_label<'a>(label: &'a str) -> Element<'a, Message> {
    container(text(label).size(10.5).font(theme::semibold_font()).color(theme::SIDEBAR_DIM))
        .padding(theme::pad(14.0, 12.0, 6.0, 12.0))
        .into()
}

/// 某项左侧指示条的展开程度：当前页为 1；切页瞬间旧项由 1 收缩到 0、新项由 0 展开到 1。
fn bar_for(app: &App, tab: Tab) -> f32 {
    if app.tab == tab {
        1.0
    } else if app.prev_tab == Some(tab) {
        let p = motion::ease_out(motion::sidebar_progress(&app.motion));
        (1.0 - p).clamp(0.0, 1.0)
    } else {
        0.0
    }
}
