//! 内容区页头：页面标题与操作按钮、扫描进度条、提示横幅与统计卡片。

use iced::widget::{button, container, progress_bar, space, text, Column, Row};
use iced::{Alignment, Element, Length};

use crate::app::{App, ConfirmDialog, Message, ScanBar};
use crate::icons;
use crate::model::Tab;
use crate::theme::{self, BtnKind};
use crate::ui::{btn, btn_sm, icon};

fn page_title(app: &App) -> (&'static str, String) {
    match app.tab {
        Tab::Pending => ("待处理", "自动分析现有分组规则并给出建议；可修改建议分组后写入 Steam。".into()),
        Tab::Overview => (
            "分组总览",
            match &app.ov_selected {
                Some(name) if app.state.as_ref().and_then(|s| s.overview.as_ref()).is_some() => {
                    format!("「{}」· 分类描述、AI 分析与组内游戏", name)
                }
                _ => "按分组查看游戏与分类描述；可填写预期让 AI 重新分析。".into(),
            },
        ),
        Tab::Auto => ("自动分组", "按规则重置现有分组并重新分组全部游戏：先预览方案，再写入。".into()),
        Tab::History => ("记录与备份", "每次写入前自动备份，可撤销某次写入或整体回退。".into()),
        Tab::Settings => ("设置", "Steam 连接、AI 分组引擎与扫描选项。仅保存在本机 data/config.json。".into()),
    }
}

pub fn header<'a>(app: &'a App) -> Element<'a, Message> {
    let (title, sub) = page_title(app);
    let mut right = Row::new().spacing(8).align_y(Alignment::Center);

    match app.tab {
        Tab::Pending => {
            right = right.push(btn(
                "全部重新生成",
                BtnKind::Secondary,
                if app.job.is_some() || app.scan_bar.is_some() {
                    None
                } else {
                    Some(Message::ConfirmOpen(Box::new(ConfirmDialog {
                        title: "重新扫描并强制重新生成所有待处理游戏的建议？".into(),
                        body: "会再次调用大模型（或商店接口），可能产生费用。".into(),
                        label: "全部重新生成".into(),
                        danger: false,
                        action: crate::app::ConfirmAction::ScanForce,
                    })))
                },
            ));
        }
        Tab::Settings => {
            if app.settings_dirty {
                right = right.push(text("有未保存的修改").size(12).font(theme::semibold_font()).color(theme::WARN));
            }
            right = right.push(btn(
                if app.saving_settings { "保存中…" } else { "保存设置" },
                BtnKind::Primary,
                if app.saving_settings { None } else { Some(Message::SaveSettings) },
            ));
        }
        _ => {}
    }

    let scanning = app.job.is_some();
    // 设置页只保留「保存设置」按钮，不再显示「扫描并生成建议」
    if app.tab != Tab::Settings {
        let scan_btn = btn(
            if scanning { "正在处理…" } else { "扫描并生成建议" },
            BtnKind::Primary,
            if scanning || app.state.is_none() || app.loading { None } else { Some(Message::Scan(false)) },
        );
        right = right.push(scan_btn);
    }

    let title_col = Column::new()
        .spacing(3)
        .width(Length::Fill)
        .push(text(title).size(25).font(theme::heading_font()).color(theme::TEXT))
        .push(text(sub).size(13.0).font(theme::light_font()).color(theme::TEXT_3));
    container(
        Row::new()
            .spacing(12)
            .align_y(Alignment::Center)
            .width(Length::Fill)
            .push(title_col)
            .push(right),
    )
    .padding(theme::pad(10.0, 28.0, 10.0, 28.0))
    .width(Length::Fill)
    .into()
}

pub fn scan_bar<'a>(app: &'a App, bar: &'a ScanBar) -> Element<'a, Message> {
    let pct = bar.pct.clamp(0.0, 100.0);
    let running = app.job.is_some();
    let cancel = btn_sm(
        if bar.cancelling { "正在取消…" } else { "取消任务" },
        BtnKind::Secondary,
        if running && !bar.cancelling { Some(Message::CancelJob) } else { None },
    );
    let cancel_el: Element<'a, Message> = if running { cancel.into() } else { space().width(Length::Fixed(0.0)).into() };
    let top = Row::new()
        .spacing(10)
        .align_y(Alignment::Center)
        .width(Length::Fill)
        .push(icon(icons::SCAN, 14.0, theme::PRIMARY))
        .push(text(bar.text.clone()).size(13).color(theme::TEXT).width(Length::Fill))
        .push(text(format!("{}%", pct.round() as i64)).size(12).font(theme::mono_font()).color(theme::TEXT_3))
        .push(cancel_el);
    let boxed = container(
        Column::new()
            .spacing(8)
            .width(Length::Fill)
            .push(top)
            .push(progress_bar(0.0..=100.0, pct).girth(6.0).style(theme::progress_style)),
    )
    .padding([10, 14])
    .width(Length::Fill)
    .style(theme::scanbar_style);
    container(boxed).padding(theme::pad(0.0, 28.0, 8.0, 28.0)).width(Length::Fill).into()
}

pub fn banners<'a>(app: &'a App) -> Element<'a, Message> {
    let st = match &app.state {
        Some(s) => s,
        None => return space().height(Length::Fixed(0.0)).into(),
    };
    let mut col = Column::new().spacing(10).width(Length::Fill);

    let mut setup_msgs: Vec<&str> = Vec::new();
    if !st.setup.steam_configured {
        setup_msgs.push("先在「设置」填写 SteamID64 与 API Key。");
    } else if !st.setup.llm_configured {
        setup_msgs.push("AI 模型配置不完整（缺少接口地址或模型名），请到「设置 → AI 分组引擎」补全。");
    }
    if !setup_msgs.is_empty() {
        let row = Row::new()
            .spacing(10)
            .align_y(Alignment::Center)
            .width(Length::Fill)
            .push(text(setup_msgs.join(" ")).size(13).color(theme::WARN).width(Length::Fill))
            .push(btn_sm("去设置", BtnKind::Secondary, Some(Message::Tab(Tab::Settings))));
        col = col.push(container(row).padding([9, 14]).width(Length::Fill).style(theme::banner_warn_style));
    }
    if !st.warnings.is_empty() {
        let msg = format!("上次扫描备注：{}", st.warnings.join("；"));
        col = col.push(
            container(text(msg).size(13).color(theme::c(0xbcd2ff)))
                .padding([9, 14])
                .width(Length::Fill)
                .style(theme::banner_info_style),
        );
    }
    col.into()
}

fn stat_box<'a>(num: String, label: &'a str, accent: bool, on_press: Option<Message>) -> Element<'a, Message> {
    let content = Column::new()
        .spacing(3)
        .width(Length::Fill)
        .push(
            text(num)
                .size(26)
                .font(theme::num_font())
                .color(if accent { theme::ACCENT_TEXT } else { theme::TEXT }),
        )
        .push(text(label).size(12).color(if accent { theme::TEXT_2 } else { theme::TEXT_3 }));
    match on_press {
        Some(msg) => button(content)
            .padding([13, 18])
            .width(Length::Fill)
            .on_press(msg)
            .style(theme::stat_btn_style(accent))
            .into(),
        None => container(content)
            .padding([13, 18])
            .width(Length::Fill)
            .style(theme::stat_box_style(accent))
            .into(),
    }
}


pub fn stats_row<'a>(app: &'a App) -> Element<'a, Message> {
    let st = match &app.state {
        Some(s) => s,
        None => return space().height(Length::Fixed(0.0)).into(),
    };
    let scanned = st.scanned();
    let owned_num = if scanned {
        format!(
            "{}{} / {}",
            st.stats.owned,
            if st.stats.family > 0 { format!("+{}", st.stats.family) } else { String::new() },
            st.stats.groups
        )
    } else {
        "–".into()
    };
    Row::new()
        .spacing(12)
        .width(Length::Fill)
        .push(stat_box(
            if scanned { st.total_pending().to_string() } else { "–".into() },
            "待处理",
            true,
            Some(Message::Tab(Tab::Pending)),
        ))
        .push(stat_box(
            if scanned { st.stats.archived.to_string() } else { "–".into() },
            "已归档",
            false,
            None,
        ))
        .push(stat_box(owned_num, "库存游戏 / 现有分组", false, Some(Message::Tab(Tab::Overview))))
        .into()
}
