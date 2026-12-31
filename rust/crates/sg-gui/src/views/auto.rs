//! 「自动分组」页：填写分组规则、预览 AI 生成的方案、确认写入。

use iced::widget::{container, text, text_editor, Column, Row};
use iced::{Alignment, Element, Length};

use crate::app::{App, Message};
use crate::fmt;
use crate::model::*;
use crate::theme::{self, BtnKind, Tone};
use crate::ui::{btn, btn_sm, card_title, chip, chip_flow, empty, fold_head, hint, tip};

const RULES_PLACEHOLDER: &str = "例：按核心玩法/题材把全部游戏分成 8–12 组，每款只进一个组；同一系列满 3 款可单独成组；Roguelite、Metroidvania 这类玩法特征明确的单列；不设「其他/杂项」组，每款都要落到最接近的组；组名沿用现有命名风格。";

pub fn panel<'a>(app: &'a App) -> Element<'a, Message> {
    let st = app.state.as_ref().unwrap();
    let mut col = Column::new().spacing(12).width(Length::Fill);

    let left = rules_card(app);
    let right = preview_card(app, st);
    col = col.push(
        Row::new()
            .spacing(14)
            .align_y(Alignment::Start)
            .width(Length::Fill)
            .push(left)
            .push(right),
    );
    col.into()
}

/* ---------------- 左：规则 ---------------- */

fn rules_card<'a>(app: &'a App) -> Element<'a, Message> {
    let mut col = Column::new().spacing(10).width(Length::Fill);
    col = col.push(card_title("1. 我的分组规则"));

    let editor = text_editor(&app.rules_editor)
        .placeholder(RULES_PLACEHOLDER)
        .on_action(Message::RulesEdited)
        .height(Length::Fixed(200.0))
        .padding(10)
        .size(13)
        .style(theme::editor_style);
    col = col.push(editor);

    let job_busy = app.job.is_some();
    let save = btn_sm(
        if app.saving_rules { "保存中…" } else { "保存规则" },
        BtnKind::Secondary,
        if app.saving_rules || job_busy { None } else { Some(Message::SaveRules) },
    );
    let example = btn_sm("填入示例", BtnKind::Secondary, if job_busy { None } else { Some(Message::ExampleRules) });
    let generate = btn(
        "生成分组方案",
        BtnKind::Primary,
        if job_busy { None } else { Some(Message::RegroupGenerate) },
    );
    let buttons = Row::with_children(vec![save.into(), example.into(), generate.into()])
        .spacing(6)
        .align_y(Alignment::Center)
        .wrap()
        .vertical_spacing(6);
    col = col.push(buttons);

    // 规则状态
    let len = app.rules_editor.text().trim().chars().count();
    let status: Option<(String, bool)> = if let Some(note) = &app.rules_note {
        Some((note.clone(), len > MAX_RULES_LEN))
    } else if len > MAX_RULES_LEN {
        Some((format!("规则过长（{}/{} 字），请精简", len, MAX_RULES_LEN), true))
    } else if app.rules_dirty {
        Some((format!("有未保存的修改 · {}/{} 字", len, MAX_RULES_LEN), false))
    } else if len > 0 {
        Some((format!("已保存 · {}/{} 字", len, MAX_RULES_LEN), false))
    } else {
        None
    };
    if let Some((msg, err)) = status {
        col = col.push(text(msg).size(12).color(if err { theme::DANGER } else { theme::TEXT_3 }));
    }

    // 帮助
    let help_open = app.open_helps.contains("auto");
    col = col.push(fold_head("规则怎么写？生成方案会怎么执行？", help_open, Message::HelpToggle("auto".into())));
    if help_open {
        let bullets = [
            ("规则", "写清按什么分（玩法 / 题材 / 系列）、分几组、哪些主题单列或合并、不要哪些组。"),
            ("命名", "未指定组名时沿用现有分组的语言与命名风格。"),
            ("执行", "先设计整套分组，再逐批归类，每款只进一组。"),
            ("模型", "规则文字与游戏列表会发送给「设置」里配置的 AI 大模型生成方案。"),
            ("写入", "整组替换，方案外的旧自定义分组会被删除；原分组先备份到 data/backups/。"),
        ];
        let mut body = Column::new().spacing(5).width(Length::Fill);
        for (k, v) in bullets {
            let mut line = Row::new().spacing(6).align_y(Alignment::Start);
            line = line
                .push(text(format!("· {}", k)).size(12).font(theme::semibold_font()).color(theme::TEXT_2))
                .push(text(v).size(12).color(theme::TEXT_2).width(Length::Fill));
            body = body.push(line);
        }
        col = col.push(container(body).padding(10).width(Length::Fill).style(theme::soft_box_style));
    }

    container(col).padding(16).width(Length::Fixed(340.0)).style(theme::card_style).into()
}

/* ---------------- 右：方案预览 ---------------- */

fn preview_card<'a>(app: &'a App, st: &'a StateData) -> Element<'a, Message> {
    let mut col = Column::new().spacing(10).width(Length::Fill);
    col = col.push(card_title("2. 方案预览与写入"));

    let plan = st.regroup_plan.as_ref().filter(|p| !p.groups.is_empty());
    // 正在生成分组方案：用方案预览形态的骨架屏反馈进度（隐藏旧方案，避免误以为已更新）
    if matches!(&app.job, Some(j) if j.kind == JobKind::Regroup) {
        col = col.push(hint("AI 正在设计分组方案，稍等片刻…（可用顶部进度条取消）"));
        col = col.push(crate::ui::skeleton_plan(crate::motion::pulse()));
        return container(col).padding(16).width(Length::Fill).style(theme::card_style).into();
    }
    let Some(plan) = plan else {
        let mut sub = String::from("写下规则后点「生成分组方案」预览。");
        if !st.setup.llm_configured {
            sub.push_str("\n还没有配置 AI 模型：请先在「设置 → AI 分组引擎」补全接口地址与模型。");
        }
        if !st.scanned() || st.stats.owned == 0 {
            sub.push_str("\n还没有库存游戏：请先在「设置」填好 Steam 连接并扫描。");
        }
        col = col.push(empty("还没有分组方案", Some(sub)));
        return container(col).padding(16).width(Length::Fill).style(theme::card_style).into();
    };

    // meta
    let provider = ai_provider(&st.config);
    let mut meta = format!("按规则生成 · {}", fmt::fmt_time(&plan.created_at));
    meta.push_str(&format!(" · {}", source_label(&plan.engine, &provider)));
    if !plan.model.is_empty() {
        meta.push_str(&format!(" · 模型 {}", plan.model));
    }
    col = col.push(text(meta).size(12).color(theme::TEXT_3));

    // 统计 chips
    let s = &plan.stats;
    let group_count = if s.group_count != 0 { s.group_count } else { plan.groups.len() as i64 };
    let mut stats: Vec<Element<'a, Message>> = vec![chip(
        format!("共 {} 款 · {} 组", s.total_games, group_count),
        Tone::Neutral,
    )
    .into()];
    if !s.reused_groups.is_empty() {
        stats.push(tip(
            chip(format!("沿用旧组名 {} 个", s.reused_groups.len()), Tone::Success).into(),
            s.reused_groups.join("、"),
        ));
    }
    if !s.created_groups.is_empty() {
        stats.push(tip(
            chip(format!("新建组名 {} 个", s.created_groups.len()), Tone::New).into(),
            s.created_groups.join("、"),
        ));
    }
    if !s.extra_groups.is_empty() {
        stats.push(tip(
            chip(format!("补充分组 {} 个", s.extra_groups.len()), Tone::Warn).into(),
            s.extra_groups.join("、"),
        ));
    }
    if !s.deleted_groups.is_empty() {
        stats.push(tip(
            chip(format!("写入后删除旧分组 {} 个", s.deleted_groups.len()), Tone::Warn).into(),
            s.deleted_groups.join("、"),
        ));
    }
    if s.meta_missing > 0 {
        stats.push(tip(
            chip(format!("缺资料 {} 款", s.meta_missing), Tone::Warn).into(),
            "缺少商店资料，主要按游戏名称判断",
        ));
    }
    col = col.push(chip_flow(stats));

    if !s.deleted_groups.is_empty() {
        let mut items: Vec<Element<'a, Message>> = Vec::new();
        items.push(text("写入后会删除的旧分组：").size(12).color(theme::TEXT_2).into());
        for n in &s.deleted_groups {
            items.push(chip(n.clone(), Tone::Neutral).into());
        }
        col = col.push(chip_flow(items));
    }

    if !plan.warnings.is_empty() {
        let mut wcol = Column::new().spacing(3).width(Length::Fill);
        for w in &plan.warnings {
            wcol = wcol.push(text(format!("· {}", w)).size(12.5).color(theme::WARN));
        }
        col = col.push(
            container(wcol)
                .padding([8, 12])
                .width(Length::Fill)
                .style(|_| iced::widget::container::Style {
                    background: Some(iced::Background::Color(theme::WARN_SOFT)),
                    border: iced::Border { color: theme::WARN_BORDER, width: 1.0, radius: 10.0.into() },
                    ..Default::default()
                }),
        );
    }

    // 本次规则
    col = col.push(fold_head("本次使用的分组规则", app.plan_rules_open, Message::PlanRulesToggle));
    if app.plan_rules_open {
        let rules_text = if plan.rules.trim().is_empty() { "（未记录规则文本）" } else { plan.rules.as_str() };
        col = col.push(
            container(text(rules_text).size(12).color(theme::TEXT_2))
                .padding(10)
                .width(Length::Fill)
                .style(theme::soft_box_style),
        );
    }

    // 工具行
    let tools = Row::new()
        .spacing(8)
        .align_y(Alignment::Center)
        .push(btn_sm("展开全部", BtnKind::Secondary, Some(Message::PlanExpandAll)))
        .push(btn_sm("收起全部", BtnKind::Secondary, Some(Message::PlanCollapseAll)))
        .push(hint("点组名可展开成员与归类理由"));
    col = col.push(tools);

    // 分组列表
    for g in &plan.groups {
        let open = app.open_plan_groups.contains(&g.name);
        let member_count = if !g.members.is_empty() { g.members.len() as i64 } else { g.count };
        let header_content = Row::new()
            .spacing(8)
            .align_y(Alignment::Center)
            .width(Length::Fill)
            .push(text(if open { "▽" } else { "▷" }).size(12).color(theme::TEXT_3))
            .push(text(g.name.clone()).size(14).font(theme::semibold_font()).color(theme::TEXT))
            .push(chip(format!("{} 款", member_count), Tone::Neutral));
        let gname = g.name.clone();
        let header = iced::widget::button(header_content)
            .padding([6, 8])
            .width(Length::Fill)
            .style(theme::button_style(BtnKind::Ghost))
            .on_press(Message::PlanGroupToggle(gname));

        let mut gcol = Column::new().spacing(6).width(Length::Fill);
        gcol = gcol.push(header);
        if open {
            let mut body = Column::new().spacing(6).width(Length::Fill);
            if !g.description.is_empty() {
                body = body.push(text(g.description.clone()).size(13).color(theme::TEXT_2).line_height(1.5));
            }
            if g.members.is_empty() {
                body = body.push(hint("（这个分组没有成员）"));
            }
            for m in &g.members {
                let mut line = Row::new().spacing(8).align_y(Alignment::Center).width(Length::Fill);
                line = line
                    .push(crate::covers::cover(app, m.appid, &m.name, 58.0, 27.0, 5.0))
                    .push(text(m.name.clone()).size(13).font(theme::semibold_font()).color(theme::TEXT))
                    .push(text(format!("#{}", m.appid)).size(11).color(theme::TEXT_4))
                    .push(text(fmt::fmt_playtime(m.playtime)).size(12).color(theme::TEXT_3));
                if m.family {
                    line = line.push(chip("家庭库", Tone::Family));
                }
                if !m.reason.is_empty() {
                    line = line.push(text(m.reason.clone()).size(12).color(theme::TEXT_3).width(Length::Fill));
                }
                body = body.push(line);
            }
            gcol = gcol.push(container(body).padding(10).width(Length::Fill).style(theme::soft_box_style));
        }
        col = col.push(gcol);
    }

    // 写入操作
    let job_busy = app.job.is_some();
    let apply_btn = btn(
        "确认写入 Steam（重置并重新分组）",
        BtnKind::Primary,
        if job_busy { None } else { Some(Message::PlanApply) },
    );
    let regen_btn = btn("重新生成方案", BtnKind::Secondary, if job_busy { None } else { Some(Message::RegroupGenerate) });
    let discard_btn = btn("放弃方案", BtnKind::Danger, if job_busy { None } else { Some(Message::PlanDiscard) });
    let actions = Row::with_children(vec![apply_btn.into(), regen_btn.into(), discard_btn.into()])
        .spacing(8)
        .align_y(Alignment::Center)
        .wrap()
        .vertical_spacing(8);
    col = col.push(actions);
    col = col.push(hint("写入前请退出 Steam；会先自动备份。"));

    container(col).padding(16).width(Length::Fill).style(theme::card_style).into()
}
