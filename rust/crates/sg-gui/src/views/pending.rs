//! 「待处理」页：未分组 / 已分组待确认卡片列表（带游戏封面）。

use iced::widget::{checkbox, combo_box, container, space, text, Column, Row};
use iced::{Alignment, Element, Length};

use crate::app::{App, Message};
use crate::covers;
use crate::fmt;
use crate::model::*;
use crate::theme::{self, BtnKind, Tone};
use crate::ui::{btn, chip, empty, hint};

pub fn panel<'a>(app: &'a App) -> Element<'a, Message> {
    let st = app.state.as_ref().unwrap();
    let mut col = Column::new().spacing(16).width(Length::Fill);

    // 现有分组概览
    if st.scanned() {
        if st.groups.is_empty() {
            col = col.push(hint("Steam 里还没有自定义分组，新分组需按建议在 Steam 里新建。"));
        } else {
            let mut chips: Vec<Element<'a, Message>> = Vec::new();
            chips.push(
                text("现有分组")
                    .size(12)
                    .font(theme::semibold_font())
                    .color(theme::TEXT_3)
                    .into(),
            );
            for g in &st.groups {
                chips.push(chip(format!("{} · {}", g.name, g.count), Tone::Neutral).into());
            }
            col = col.push(crate::ui::chip_flow(chips));
        }
    }

    col = col.push(section(app, Mode::New));
    col = col.push(section(app, Mode::Grouped));

    col.into()
}

fn section<'a>(app: &'a App, mode: Mode) -> Element<'a, Message> {
    let st = app.state.as_ref().unwrap();
    let items = st.pending_items(mode);
    let mut col = Column::new().spacing(12).width(Length::Fill);

    let picked_count = items
        .iter()
        .filter(|it| app.picked.contains(&(mode, it.appid)))
        .count();
    let blocked = app.job.is_some() || app.busy_apply || app.scan_bar.is_some();

    let mut head = Row::new().spacing(8).align_y(Alignment::Center);
    head = head
        .push(
            text(if mode == Mode::New { "未分组" } else { "已分组 · 待确认" })
                .size(16)
                .font(theme::semibold_font())
                .color(theme::TEXT),
        )
        .push(chip(format!("{} 款", items.len()), Tone::Neutral))
        .push(space().width(Length::Fill));

    if picked_count > 0 {
        head = head.push(btn(
            format!("采用所选（{}）", picked_count),
            BtnKind::Primary,
            if blocked { None } else { Some(Message::ApplyPicked(mode)) },
        ));
    }
    if mode == Mode::Grouped {
        head = head.push(btn(
            "仅归档保留项",
            BtnKind::Secondary,
            if blocked { None } else { Some(Message::ArchiveKeeps) },
        ));
        head = head.push(btn(
            "全部采用建议",
            BtnKind::Secondary,
            if blocked { None } else { Some(Message::ApplyAll(mode)) },
        ));
    } else {
        head = head.push(btn(
            "全部采用并写入",
            BtnKind::Secondary,
            if blocked { None } else { Some(Message::ApplyAll(mode)) },
        ));
    }
    col = col.push(head);

    if !st.scanned() {
        col = col.push(empty("还没有扫描过", Some("先扫描一次。".into())));
    } else if items.is_empty() {
        col = col.push(empty(
            if mode == Mode::New { "没有未分组的游戏" } else { "没有待确认的已分组游戏" },
            None,
        ));
    } else {
        for it in items {
            col = col.push(card(app, mode, it));
        }
    }

    if mode == Mode::Grouped && st.stats.grouped_deferred > 0 {
        col = col.push(hint(format!(
            "另有 {} 款超出本轮上限，下次扫描继续提示。",
            st.stats.grouped_deferred
        )));
    }

    col.into()
}

fn card<'a>(app: &'a App, mode: Mode, it: &'a PendingItem) -> Element<'a, Message> {
    let s = it.suggestion.as_ref();
    let has_group = it.has_group();
    let picked = app.picked.contains(&(mode, it.appid));
    let cur_value = app.group_value(it);
    let edited = has_group && cur_value != it.suggested_group();
    let blocked = app.job.is_some() || app.busy_apply || app.scan_bar.is_some();

    let mut col = Column::new().spacing(8).width(Length::Fill);

    // 第一行：标题 + 标签 + 选择
    let mut title_row = Row::new().spacing(8).align_y(Alignment::Center);
    title_row = title_row
        .push(text(it.name.clone()).size(15).font(theme::semibold_font()).color(theme::TEXT))
        .push(text(format!("#{}", it.appid)).size(11).color(theme::TEXT_4))
        .push(space().width(Length::Fill));
    if it.family {
        title_row = title_row.push(chip("家庭库", Tone::Family));
    }
    if !it.hint.is_empty() {
        title_row = title_row.push(chip(it.hint.clone(), Tone::Warn));
    }
    if has_group {
        let appid = it.appid;
        title_row = title_row.push(
            checkbox(picked)
                .label("选择")
                .text_size(12)
                .size(16)
                .style(theme::checkbox_style())
                .on_toggle(move |checked| Message::Picked { mode, appid, checked }),
        );
    }
    col = col.push(title_row);

    // 第二行：时长 + 当前分组
    let mut meta_row = Row::new().spacing(6).align_y(Alignment::Center);
    meta_row = meta_row.push(text(format!("时长 {}", fmt::fmt_playtime(it.playtime))).size(12).color(theme::TEXT_3));
    if mode == Mode::Grouped && !it.current_groups.is_empty() {
        meta_row = meta_row.push(text("· 当前分组：").size(12).color(theme::TEXT_3));
        for g in &it.current_groups {
            meta_row = meta_row.push(chip(g.clone(), Tone::Neutral));
        }
    }
    col = col.push(meta_row);

    // 建议块
    let mut sugg = Column::new().spacing(6).width(Length::Fill);
    if let Some(s) = s {
        if has_group {
            let appid = it.appid;
            let combo = app.group_combos.get(&appid).unwrap_or(&app.group_combo);
            let mut row1 = Row::new().spacing(8).align_y(Alignment::Center);
            // 一个控件同时支持手动输入新分组名与从已有 / 建议分组里选
            row1 = row1
                .push(text("建议分组").size(12).color(theme::TEXT_3))
                .push(
                    combo_box(combo, "输入或选择分组", Some(&cur_value), move |v: String| {
                        Message::GroupPick { appid, value: v }
                    })
                    .on_input(move |v| Message::GroupEdit { appid, value: v })
                    .padding([6, 10])
                    .size(13)
                    .width(Length::Fixed(268.0))
                    .input_style(theme::input_style)
                    .menu_style(theme::menu_style),
                );
            if mode == Mode::Grouped {
                if it.current_groups.iter().any(|g| g == &s.group) {
                    row1 = row1.push(chip("建议保留当前分组", Tone::Success));
                } else if s.is_new_group {
                    row1 = row1.push(chip("建议新分组", Tone::New));
                } else {
                    row1 = row1.push(chip("建议换组", Tone::Move));
                }
            } else if s.is_new_group {
                row1 = row1.push(chip("建议新分组", Tone::New));
            }
            let conf_tone = match s.confidence.as_str() {
                "high" => Tone::Success,
                "medium" => Tone::Primary,
                _ => Tone::Neutral,
            };
            row1 = row1.push(chip(fmt::conf_label(&s.confidence), conf_tone));
            if edited {
                row1 = row1.push(chip("已修改", Tone::Warn));
            }
            sugg = sugg.push(row1);
        }
        let reason = if s.reason.is_empty() { "（没有给出理由）" } else { s.reason.as_str() };
        sugg = sugg.push(text(reason).size(13).color(theme::TEXT_2).line_height(1.45));
        let provider = ai_provider(&app.state.as_ref().unwrap().config);
        let source = source_label(&s.engine, &provider);
        let note = if s.created_at.is_empty() {
            format!("来源：{}", source)
        } else {
            format!("来源：{} · {}", source, fmt::fmt_time(&s.created_at))
        };
        sugg = sugg.push(text(note).size(11.5).font(theme::light_font()).color(theme::TEXT_3));
    } else {
        sugg = sugg.push(text("还没有生成建议，可点下方按钮单独生成。").size(13).color(theme::TEXT_3));
    }
    col = col.push(container(sugg).padding(10).width(Length::Fill).style(theme::soft_box_style));

    // 操作行
    let mut actions = Row::new().spacing(8).align_y(Alignment::Center);
    if has_group {
        match mode {
            Mode::New => {
                actions = actions.push(btn(
                    "采用并写入",
                    BtnKind::Primary,
                    if blocked { None } else { Some(Message::ApplyOne { appid: it.appid }) },
                ));
            }
            Mode::Grouped => {
                let keep = it.current_groups.iter().any(|g| g == it.suggested_group());
                let (label, kind) = if keep { ("采用（保留）", BtnKind::Primary) } else { ("采用并移动", BtnKind::Primary) };
                actions = actions.push(btn(
                    label,
                    kind,
                    if blocked { None } else { Some(Message::ApplyOne { appid: it.appid }) },
                ));
            }
        }
    }
    let regen_label = if app.regen_busy.contains(&it.appid) {
        "生成中…"
    } else if has_group {
        "重新生成"
    } else {
        "生成建议"
    };
    actions = actions.push(btn(
        regen_label,
        BtnKind::Secondary,
        if blocked || app.regen_busy.contains(&it.appid) { None } else { Some(Message::Regen(it.appid)) },
    ));
    if mode == Mode::Grouped {
        actions = actions.push(btn(
            "归档",
            BtnKind::Secondary,
            if app.job.is_some() { None } else { Some(Message::Ack(it.appid)) },
        ));
    }
    actions = actions.push(btn(
        "忽略",
        BtnKind::Ghost,
        if app.job.is_some() { None } else { Some(Message::Ignore(it.appid)) },
    ));
    col = col.push(actions);

    // 左侧封面 + 右侧信息；整个卡片支持悬停描边提亮
    let info = container(col).width(Length::Fill);
    let body = Row::new()
        .spacing(14)
        .align_y(Alignment::Start)
        .width(Length::Fill)
        .push(covers::cover(app, it.appid, &it.name, 168.0, 78.0, 10.0))
        .push(info);

    let hovered = app.hover_card == Some(it.appid);
    let card_el = container(body)
        .padding(14)
        .width(Length::Fill)
        .style(theme::card_state_style(picked, hovered));
    let appid = it.appid;
    iced::widget::mouse_area(card_el)
        .on_enter(Message::CardHover { appid, hovered: true })
        .on_exit(Message::CardHover { appid, hovered: false })
        .into()
}
