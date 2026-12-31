//! 「记录与备份」页：写入备份、写入记录、扫描历史。

use iced::widget::{container, text, Column, Row};
use iced::{Alignment, Element, Length};

use crate::app::{App, Message};
use crate::fmt;
use crate::model::*;
use crate::theme::{self, BtnKind, Tone};
use crate::ui::{btn_sm, card, card_title, chip, hint};

pub fn panel<'a>(app: &'a App) -> Element<'a, Message> {
    let st = app.state.as_ref().unwrap();
    let mut col = Column::new().spacing(12).width(Length::Fill);

    col = col.push(backup_card(app, st));
    col = col.push(history_card(app, st));

    col.into()
}

fn backup_card<'a>(app: &'a App, st: &'a StateData) -> Element<'a, Message> {
    let mut col = Column::new().spacing(8).width(Length::Fill);
    col = col.push(card_title("写入备份与恢复"));
    col = col.push(hint("备份保存在 data/backups/（最多 12 份）。"));

    let job_busy = app.job.is_some();

    if st.backups.is_empty() {
        col = col.push(hint("还没有备份。"));
    } else {
        for (i, b) in st.backups.iter().enumerate() {
            let time = fmt::fmt_time(&b.created_at);
            let time = if time == "—" || time.is_empty() { b.id.clone() } else { time };
            let reason = if b.reason.is_empty() { "写入前自动备份".to_string() } else { b.reason.clone() };

            let mut line1 = Row::new().spacing(8).align_y(Alignment::Center).width(Length::Fill);
            line1 = line1
                .push(text(time).size(13).font(theme::semibold_font()).color(theme::TEXT))
                .push(container(text("")).width(Length::Fixed(0.0)));
            if i == 0 {
                line1 = line1.push(chip("最近", Tone::New));
            }
            line1 = line1
                .push(text(reason).size(13).color(theme::TEXT_2).width(Length::Fill))
                .push(text(b.id.clone()).size(11).font(theme::mono_font()).color(theme::TEXT_4));

            let mut actions = Row::new().spacing(8).align_y(Alignment::Center).width(Length::Fill);
            if !b.undo_apply_id.is_empty() {
                let is_regroup = b.undo_apply_kind == "regroup";
                let label = if is_regroup { "只撤销这次重置" } else { "只撤销这次" };
                let undo_tip = if is_regroup {
                    "只撤销这次重置，之后的改动保持不动"
                } else {
                    "只撤销这次采用，之后的改动保持不动"
                };
                actions = actions.push(crate::ui::tip(
                    btn_sm(
                        label,
                        BtnKind::Primary,
                        if job_busy { None } else { Some(Message::UndoApply(b.undo_apply_id.clone())) },
                    )
                    .into(),
                    undo_tip,
                ));
            }
            actions = actions.push(btn_sm(
                "整体回退",
                BtnKind::Secondary,
                if job_busy { None } else { Some(Message::RestoreBackup(b.id.clone())) },
            ));
            let restore_hint = "整体回退到这份备份：此后的改动会一起回退，回退前会再自动备份";
            actions = actions.push(hint(restore_hint));

            let row = Column::new().spacing(6).width(Length::Fill).push(line1).push(actions);
            col = col.push(container(row).padding(10).width(Length::Fill).style(theme::soft_box_style));
        }
    }

    // 写入记录
    col = col.push(text("最近写入记录").size(15).font(theme::semibold_font()).color(theme::TEXT));
    if st.applies.is_empty() {
        col = col.push(hint("还没有写入记录。"));
    } else {
        for a in &st.applies {
            let mut items: Vec<Element<'a, Message>> = Vec::new();
            items.push(chip(fmt::apply_kind_label(&a.kind), Tone::Primary).into());
            items.push(text(fmt::fmt_time(&a.at)).size(12).color(theme::TEXT_3).into());
            if !a.summary.is_empty() {
                items.push(text(a.summary.clone()).size(13).color(theme::TEXT_2).into());
            }
            if let Some(u) = &a.undone {
                let at = u.get("at").and_then(|v| v.as_str()).unwrap_or("");
                let when = if at.is_empty() { String::new() } else { format!("（{}）", fmt::fmt_time(at)) };
                items.push(crate::ui::tip(chip("已撤销", Tone::Neutral).into(), format!("已撤销{}", when)));
            }
            if !a.backup_id.is_empty() {
                items.push(text(format!("备份 {}", a.backup_id)).size(11).font(theme::mono_font()).color(theme::TEXT_4).into());
            }
            if a.can_undo {
                let is_regroup = a.kind == "regroup";
                let label = if is_regroup { "撤销这次重置" } else { "撤销这次" };
                let undo_tip = if is_regroup {
                    "只撤销这一次按规则重置：恢复为写入前的分组，之后的其他改动保持不动"
                } else {
                    "只撤销这一次采用：把那次写入的游戏移回写入前的分组，之后的改动保持不动"
                };
                items.push(crate::ui::tip(
                    btn_sm(
                        label,
                        BtnKind::Secondary,
                        if job_busy { None } else { Some(Message::UndoApply(a.id.clone())) },
                    )
                    .into(),
                    undo_tip,
                ));
            }
            let row = Row::with_children(items)
                .spacing(8)
                .align_y(Alignment::Center)
                .wrap()
                .vertical_spacing(5);
            col = col.push(container(row).padding([8, 10]).width(Length::Fill).style(theme::soft_box_style));
        }
    }

    card(col).into()
}

fn history_card<'a>(app: &'a App, st: &'a StateData) -> Element<'a, Message> {
    let mut col = Column::new().spacing(8).width(Length::Fill);
    col = col.push(card_title("扫描历史"));
    col = col.push(hint("每次扫描一条，最多 30 条。"));

    let total = st.history.len();
    if total == 0 {
        col = col.push(hint("还没有扫描记录。"));
        return card(col).into();
    }

    // 列宽按比例分配：窗口变窄时各列一起收缩，不会把右侧备注挤出视野
    const P_TIME: u16 = 14;
    const P_ENGINE: u16 = 10;
    const P_OWNED: u16 = 6;
    const P_FAMILY: u16 = 6;
    const P_NEW: u16 = 6;
    const P_GROUPED: u16 = 9;
    const P_GEN: u16 = 15;
    const P_META: u16 = 7;
    const P_NOTES: u16 = 14;

    let cell = |s: String, p: u16, header: bool| -> Element<'a, Message> {
        if header {
            text(s)
                .size(11)
                .font(theme::semibold_font())
                .color(theme::TEXT_3)
                .width(Length::FillPortion(p))
                .into()
        } else {
            text(s)
                .size(12)
                .color(theme::TEXT_2)
                .width(Length::FillPortion(p))
                .into()
        }
    };
    let head_cell = |s: &'static str, p: u16, tip_text: &'static str| -> Element<'a, Message> {
        let c: Element<'a, Message> = text(s)
            .size(11)
            .font(theme::semibold_font())
            .color(theme::TEXT_3)
            .width(Length::FillPortion(p))
            .into();
        crate::ui::tip(c, tip_text)
    };

    let head = Row::new()
        .spacing(8)
        .align_y(Alignment::Center)
        .width(Length::Fill)
        .push(cell("时间".into(), P_TIME, true))
        .push(cell("引擎".into(), P_ENGINE, true))
        .push(cell("库存".into(), P_OWNED, true))
        .push(cell("家庭库".into(), P_FAMILY, true))
        .push(cell("未分组".into(), P_NEW, true))
        .push(head_cell("待确认", P_GROUPED, "本轮 / 顺延（超出本轮上限、下次继续提示）"))
        .push(head_cell("生成/复用/失败", P_GEN, "本轮新生成 / 复用已有建议 / 失败 的建议数"))
        .push(cell("资料抓取".into(), P_META, true))
        .push(text("备注").size(11).font(theme::semibold_font()).color(theme::TEXT_3).width(Length::FillPortion(P_NOTES)));
    col = col.push(head);

    let collapsed = !app.history_all && total > 5;
    let show = if collapsed { 5 } else { total };

    let provider = ai_provider(&st.config);
    for r in st.history.iter().take(show) {
        let engine = source_label(&r.engine, &provider);
        let notes = if r.notes.is_empty() { "—".to_string() } else { r.notes.join("；") };
        let row = Row::new()
            .spacing(8)
            .align_y(Alignment::Start)
            .width(Length::Fill)
            .push(cell(fmt::fmt_time(&r.at), P_TIME, false))
            .push(cell(engine, P_ENGINE, false))
            .push(cell(r.owned.to_string(), P_OWNED, false))
            .push(cell(r.family_count.to_string(), P_FAMILY, false))
            .push(cell(r.new_count.to_string(), P_NEW, false))
            .push(cell(format!("{} / {}", r.grouped_suggested, r.grouped_deferred), P_GROUPED, false))
            .push(cell(format!("{} / {} / {}", r.generated, r.reused, r.failed), P_GEN, false))
            .push(cell(r.meta_used.to_string(), P_META, false))
            .push(text(notes).size(12).color(theme::TEXT_2).width(Length::FillPortion(P_NOTES)));
        col = col.push(row);
    }

    if total > 5 {
        let label = if collapsed {
            format!("查看全部 {} 条", total)
        } else {
            "收起，只显示最近 5 条".to_string()
        };
        let footer = Row::new()
            .spacing(10)
            .align_y(Alignment::Center)
            .width(Length::Fill)
            .push(hint(format!("当前显示最近 {} 条 / 共 {} 条", show, total)))
            .push(btn_sm(label, BtnKind::Secondary, Some(Message::HistoryToggleAll)));
        col = col.push(footer);
    }

    card(col).into()
}
