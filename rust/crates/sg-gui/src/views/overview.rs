//! 「分组总览」页：歌单式分组卡片网格；点开某个分组进入详情（封面、描述、AI 分析、组内游戏）。

use iced::widget::{button, container, mouse_area, text, text_input, Column, Row};
use iced::{Alignment, Element, Length};

use crate::app::{App, Message};
use crate::covers::{self, Cover};
use crate::fmt;
use crate::icons;
use crate::model::*;
use crate::motion;
use crate::theme::{self, BtnKind, Tone};
use crate::ui::{btn, btn_sm, chip, chip_flow, empty, hint, icon, skel, skeleton_lines, tip};

pub fn panel<'a>(app: &'a App) -> Element<'a, Message> {
    let st = app.state.as_ref().unwrap();
    let Some(ov) = st.overview.as_ref() else {
        return empty("还没有扫描过", Some("扫描后这里会列出各分组。".into())).into();
    };
    if !st.scanned() {
        return empty("还没有扫描过", Some("扫描后这里会列出各分组。".into())).into();
    }
    if ov.groups.is_empty() {
        return empty("还没有自定义分组", Some("先在 Steam 里建分组并扫描。".into())).into();
    }
    if let Some(sel) = &app.ov_selected {
        if let Some(g) = ov.groups.iter().find(|g| &g.name == sel) {
            return detail(app, g, ov.ungrouped_count);
        }
    }
    grid(app, ov)
}

/* ---------------- 网格 ---------------- */

fn grid<'a>(app: &'a App, ov: &'a Overview) -> Element<'a, Message> {
    let mut col = Column::new().spacing(14).width(Length::Fill);

    // 未分组游戏
    if ov.ungrouped.is_empty() {
        let line = if ov.ignored_count > 0 {
            format!("没有未分组游戏（{} 款仅属于忽略的分组，不参与建议）。", ov.ignored_count)
        } else {
            format!("{} 款游戏都已分组。", ov.total_owned)
        };
        col = col.push(text(line).size(13).color(theme::TEXT_2));
    } else {
        let mut items: Vec<Element<'a, Message>> = Vec::new();
        items.push(text(format!("未分组 {} 款：", ov.ungrouped.len())).size(12.5).color(theme::TEXT_2).into());
        for x in &ov.ungrouped {
            let label = if x.family {
                format!("{} · 家庭库", x.name)
            } else {
                x.name.clone()
            };
            items.push(chip(label, if x.family { Tone::Family } else { Tone::Neutral }).into());
        }
        col = col.push(
            container(chip_flow(items))
                .padding(12)
                .width(Length::Fill)
                .style(theme::soft_box_style),
        );
    }

    let mut total_line = format!("共 {} 个分组，已分组 {} 款游戏。", ov.groups.len(), ov.grouped_count);
    if ov.ignored_count > 0 {
        total_line.push_str(&format!(
            "另有 {} 款仅属于忽略的分组，不参与建议、不计入未分组。",
            ov.ignored_count
        ));
    }
    if ov.removed_total != 0 {
        total_line.push_str(&format!("另有 {} 条已移除 / 失效条目（不参与统计）。", ov.removed_total));
    }
    col = col.push(hint(total_line));

    let mut cards: Vec<Element<'a, Message>> = Vec::new();
    for g in &ov.groups {
        cards.push(group_tile(app, g));
    }
    col = col.push(
        Row::with_children(cards)
            .spacing(16)
            .wrap()
            .vertical_spacing(14),
    );

    col.into()
}

/// 总览卡片封面尺寸：竖版 2:3（与 Steam 游戏库封面 library_600x900 同比例）。
pub const TILE_COVER_W: f32 = 196.0;
pub const TILE_COVER_H: f32 = 294.0;
/// 详情页大封面尺寸：同样是 2:3 竖版。
const DETAIL_COVER_W: f32 = 180.0;
const DETAIL_COVER_H: f32 = 270.0;

fn group_tile<'a>(app: &'a App, g: &'a OverviewGroup) -> Element<'a, Message> {
    // 悬停时封面轻微放大，并每隔一段时间轮播切换成员封面
    let hovered = app.tile_hover.as_deref() == Some(g.name.as_str());
    let fx = if hovered {
        motion::tile_cycle(app.tile_hover_ms(), ready_covers(app, g))
    } else {
        motion::TileCycle { index: 0, zoom: 0.0, veil: 0.0 }
    };
    let cover = covers::group_cover(
        app,
        &g.name,
        &g.games,
        TILE_COVER_W,
        TILE_COVER_H,
        10.0,
        fx.index,
        fx.zoom,
        fx.veil,
    );

    let mut c = Column::new()
        .spacing(7)
        .width(Length::Fill)
        .push(cover)
        .push(text(g.name.clone()).size(14).font(theme::semibold_font()).color(theme::TEXT));

    let mut sub = Row::new().spacing(6).align_y(Alignment::Center).push(
        text(format!("{} 款游戏", g.count)).size(12).color(theme::TEXT_3),
    );
    if g.description_stale {
        sub = sub.push(chip("描述待更新", Tone::Warn));
    }
    if g.analysis.is_some() {
        sub = sub.push(chip("有 AI 分析", Tone::Primary));
    }
    c = c.push(sub);

    let tile = button(c)
        .padding(8)
        .width(Length::Fixed(TILE_COVER_W + 18.0))
        .style(theme::tile_btn_style())
        .on_press(Message::OvOpenGroup(g.name.clone()));
    mouse_area(tile)
        .on_enter(Message::TileHover { name: g.name.clone(), hovered: true })
        .on_exit(Message::TileHover { name: g.name.clone(), hovered: false })
        .into()
}

/// 组内有可用竖版封面的成员数（没有时按 1 处理，避免除零）。
fn ready_covers(app: &App, g: &OverviewGroup) -> usize {
    g.games
        .iter()
        .filter(|x| matches!(app.tall_covers.get(&x.appid), Some(Cover::Ready(_))))
        .count()
        .max(1)
}

/* ---------------- 详情 ---------------- */

fn detail<'a>(app: &'a App, g: &'a OverviewGroup, ungrouped_count: i64) -> Element<'a, Message> {
    let mut col = Column::new().spacing(16).width(Length::Fill);

    // 返回
    let back = button(
        Row::new()
            .spacing(2)
            .align_y(Alignment::Center)
            .push(icon(icons::BACK, 15.0, theme::TEXT_2))
            .push(text("全部分组").size(12.5).color(theme::TEXT_2)),
    )
    .padding([4, 8])
    .style(theme::button_style(BtnKind::Ghost))
    .on_press(Message::OvCloseGroup);
    col = col.push(Row::new().push(back));

    /* ---------- 头部：封面 + 信息 ---------- */
    let cover = covers::group_cover(
        app,
        &g.name,
        &g.games,
        DETAIL_COVER_W,
        DETAIL_COVER_H,
        12.0,
        0,
        0.0,
        0.0,
    );
    let mut info = Column::new().spacing(8).width(Length::Fill);
    let describe_key = format!("describe:{}", g.name);
    let describe_busy = app.overview_busy.as_deref() == Some(describe_key.as_str());
    let analyze_key = format!("analyze:{}", g.name);
    let analyze_busy = app.overview_busy.as_deref() == Some(analyze_key.as_str());
    let pulse = motion::pulse();

    info = info.push(
        Row::new()
            .spacing(10)
            .align_y(Alignment::Center)
            .push(text(g.name.clone()).size(24).font(theme::heading_font()).color(theme::TEXT))
            .push(chip(format!("{} 款", g.count), Tone::Neutral)),
    );

    // 分类描述（生成中显示骨架屏）
    if describe_busy && g.description.is_empty() {
        info = info.push(
            container(skeleton_lines(pulse, &[0.0, 360.0, 240.0]))
                .padding(10)
                .width(Length::Fill)
                .style(theme::soft_box_style),
        );
    } else if g.description.is_empty() {
        info = info.push(text("还没有分类描述。").size(13).color(theme::TEXT_4));
    } else {
        info = info.push(text(g.description.clone()).size(13.5).color(theme::TEXT_2).line_height(1.55));
        let provider = app.state.as_ref().map(|s| ai_provider(&s.config)).unwrap_or_default();
        let mut note = format!("分类描述 · 来源：{}", source_label(&g.desc_source, &provider));
        if !g.desc_at.is_empty() {
            note.push_str(&format!(" · {}", fmt::fmt_time(&g.desc_at)));
        }
        let mut note_row = Row::new().spacing(6).align_y(Alignment::Center);
        note_row = note_row.push(text(note).size(11.5).color(theme::TEXT_4));
        if g.description_stale {
            note_row = note_row.push(chip("分组成员已变动，描述可能过期", Tone::Warn));
        }
        info = info.push(note_row);
    }

    // 操作按钮
    let busy = app.overview_busy.is_some() || app.job.is_some();
    let describe_label = if describe_busy {
        "处理中…".to_string()
    } else if g.description.is_empty() {
        "生成描述".to_string()
    } else {
        "重新生成描述".to_string()
    };
    let describe_btn = btn(
        describe_label,
        if g.description.is_empty() { BtnKind::Primary } else { BtnKind::Secondary },
        if busy { None } else { Some(Message::OvDescribe(g.name.clone())) },
    );

    let open = app.expect_open_of(&g.name);
    let fold_label = if !g.expectation.is_empty() && g.analysis.is_some() {
        "修改预期 / 重新分析"
    } else {
        "按预期重新分析"
    };
    let fold_btn = btn(
        format!("{} {}", if open { "▽" } else { "▷" }, fold_label),
        BtnKind::Secondary,
        Some(Message::ExpectToggle(g.name.clone())),
    );

    info = info.push(
        Row::new()
            .spacing(8)
            .align_y(Alignment::Center)
            .push(describe_btn)
            .push(fold_btn),
    );

    // 按预期分析输入区
    if open {
        let value = app.expect_value(g);
        let gname = g.name.clone();
        let input = text_input(
            "例如：这个组只收能双人同屏或联机的合作游戏；单人的、纯线上对战的不算。",
            &value,
        )
        .on_input(move |v| Message::ExpectEdit { group: gname.clone(), value: v })
        .padding([7, 10])
        .size(13)
        .width(Length::Fill)
        .style(theme::input_style);

        let analyze_blocked = app.overview_busy.is_some() || app.job.is_some();
        let analyze_label = if analyze_busy {
            "处理中…".to_string()
        } else if g.analysis.is_some() {
            "按新预期重新分析".to_string()
        } else {
            "按预期分析并重新分类".to_string()
        };
        let analyze_btn = btn(
            analyze_label,
            BtnKind::Primary,
            if analyze_blocked { None } else { Some(Message::OvAnalyze(g.name.clone())) },
        );
        let tools = Row::new()
            .spacing(10)
            .align_y(Alignment::Center)
            .push(analyze_btn)
            .push(hint(format!(
                "重新判断组内 {} 款与未分组 {} 款的归类。",
                g.count, ungrouped_count
            )));
        info = info.push(
            container(Column::new().spacing(8).width(Length::Fill).push(input).push(tools))
                .padding(10)
                .width(Length::Fill)
                .style(theme::soft_box_style),
        );
    }

    // 已移除 / 失效残留
    let removed_count = g.removed_total();
    if removed_count > 0 {
        let ropen = app.open_removed.contains(&g.name);
        let label = if ropen {
            format!("▽ 另 {} 条已移除/失效的残留条目（不参与统计）", removed_count)
        } else {
            format!("▷ 另 {} 条已移除/失效的残留条目（不参与统计）", removed_count)
        };
        info = info.push(btn_sm(label, BtnKind::Ghost, Some(Message::RemovedToggle(g.name.clone()))));
        if ropen {
            let mut body = Column::new().spacing(6).width(Length::Fill);
            body = body.push(hint("已不在库存但仍在收藏里，不参与统计。清理需在 Steam 删除该收藏并重建。"));
            let mut items: Vec<Element<'a, Message>> = Vec::new();
            for x in &g.removed {
                let name = if x.name.is_empty() { "名称未查到".to_string() } else { x.name.clone() };
                items.push(chip(format!("{} #{}", name, x.appid), Tone::Removed).into());
            }
            if items.is_empty() {
                body = body.push(hint("（没有可显示的残留条目名单）"));
            } else {
                body = body.push(chip_flow(items));
            }
            info = info.push(container(body).padding(10).width(Length::Fill).style(theme::soft_box_style));
        }
    }

    col = col.push(
        Row::new()
            .spacing(20)
            .align_y(Alignment::Start)
            .width(Length::Fill)
            .push(cover)
            .push(info),
    );

    /* ---------- AI 分析结果（分析中显示骨架屏） ---------- */
    if analyze_busy {
        col = col.push(analysis_skeleton(pulse));
    } else if let Some(a) = &g.analysis {
        col = col.push(analysis_block(app, g, a));
    }

    /* ---------- 组内游戏 ---------- */
    let mut list = Column::new().spacing(4).width(Length::Fill);
    if g.games.is_empty() {
        list = list.push(hint("（没有游戏记录）"));
    } else {
        for x in &g.games {
            list = list.push(game_row(app, x));
        }
    }
    let head = Row::new()
        .spacing(8)
        .align_y(Alignment::Center)
        .push(text("组内游戏").size(15).font(theme::semibold_font()).color(theme::TEXT))
        .push(chip(format!("{} 款", g.games.len()), Tone::Neutral))
        .push(text("按游玩时长排序").size(11.5).color(theme::TEXT_4));
    col = col.push(
        container(Column::new().spacing(8).width(Length::Fill).push(head).push(list))
            .padding(16)
            .width(Length::Fill)
            .style(theme::card_style),
    );

    col.into()
}

fn game_row<'a>(app: &'a App, x: &'a GameLite) -> Element<'a, Message> {
    let mut r = Row::new()
        .spacing(12)
        .align_y(Alignment::Center)
        .push(covers::cover(app, x.appid, &x.name, 76.0, 36.0, 6.0))
        .push(text(x.name.clone()).size(13.5).color(theme::TEXT).width(Length::Fill));
    if x.family {
        r = r.push(chip("家庭库", Tone::Family));
    }
    r = r.push(text(fmt::fmt_playtime(x.playtime)).size(12).color(theme::TEXT_3));
    container(r).padding([5, 6]).width(Length::Fill).into()
}

/// 按预期分析进行中的骨架屏（替代分析结果卡片）。
fn analysis_skeleton<'a>(alpha: f32) -> Element<'a, Message> {
    let mut col = Column::new().spacing(10).width(Length::Fill);
    col = col.push(
        Row::new()
            .spacing(8)
            .align_y(Alignment::Center)
            .push(skel(Length::Fixed(64.0), 13.0, 5.0, alpha))
            .push(skel(Length::Fixed(150.0), 17.0, 5.0, alpha))
            .push(skel(Length::Fixed(78.0), 22.0, 999.0, alpha)),
    );
    col = col.push(skeleton_lines(alpha, &[420.0, 0.0]));
    col = col.push(
        Row::new()
            .spacing(6)
            .push(skel(Length::Fixed(82.0), 24.0, 999.0, alpha))
            .push(skel(Length::Fixed(96.0), 24.0, 999.0, alpha))
            .push(skel(Length::Fixed(110.0), 24.0, 999.0, alpha))
            .push(skel(Length::Fixed(110.0), 24.0, 999.0, alpha)),
    );
    col = col.push(skel(Length::Fixed(180.0), 13.0, 5.0, alpha));
    col = col.push(skeleton_lines(alpha, &[320.0, 260.0, 300.0]));
    col = col.push(skel(Length::Fixed(150.0), 29.0, 9.0, alpha));
    container(col).padding(14).width(Length::Fill).style(theme::card_style).into()
}

fn analysis_block<'a>(app: &'a App, g: &'a OverviewGroup, a: &'a Analysis) -> Element<'a, Message> {
    let mut col = Column::new().spacing(8).width(Length::Fill);

    let renamed = !a.suggested_name.is_empty() && a.suggested_name != g.name;

    // 组名建议行
    let mut name_row = Row::new().spacing(8).align_y(Alignment::Center);
    name_row = name_row
        .push(text("组名建议").size(12).color(theme::TEXT_3))
        .push(text(a.suggested_name.clone()).size(15).font(theme::semibold_font()).color(theme::TEXT));
    if renamed {
        name_row = name_row.push(chip("建议改名", Tone::New));
    } else {
        name_row = name_row.push(chip("与现名相同", Tone::Neutral));
    }
    name_row = name_row.push(btn_sm(
        "复制组名",
        BtnKind::Secondary,
        if a.suggested_name.is_empty() { None } else { Some(Message::OvCopyName(g.name.clone())) },
    ));
    if a.stale {
        name_row = name_row.push(chip("分组成员已变化，结果可能已过时，可重新分析", Tone::Warn));
    }
    col = col.push(name_row);

    if !a.name_reason.is_empty() {
        col = col.push(text(a.name_reason.clone()).size(13).color(theme::TEXT_2));
    }
    if !a.description.is_empty() {
        let mut d = Column::new().spacing(2).width(Length::Fill);
        d = d.push(text("按预期更新的分类描述：").size(12).color(theme::TEXT_3));
        d = d.push(text(a.description.clone()).size(13).color(theme::TEXT_2).line_height(1.5));
        col = col.push(d);
    }
    col = col.push(text(format!("按你的预期“{}”分析 · {}", g.expectation, fmt::fmt_time(&a.at))).size(11).color(theme::TEXT_4));

    // 统计 chips
    let stats_items: Vec<Element<'a, Message>> = vec![
        chip(format!("保留 {} 款", a.keep_count), Tone::Neutral).into(),
        chip(
            format!("建议移出 {} 款", a.move_count),
            if a.move_count > 0 { Tone::Move } else { Tone::Neutral },
        )
        .into(),
        chip(
            format!("未分组加入 {} 款", a.add_count),
            if a.add_count > 0 { Tone::Success } else { Tone::Neutral },
        )
        .into(),
        chip(format!("未分组不加入 {} 款", a.skip_count), Tone::Neutral).into(),
    ];
    col = col.push(chip_flow(stats_items));

    // 建议移出
    if !a.moves.is_empty() {
        col = col.push(
            text(format!("建议移出「{}」的游戏（{}）", g.name, a.moves.len()))
                .size(13)
                .font(theme::semibold_font())
                .color(theme::TEXT),
        );
        let mut list = Column::new().spacing(6).width(Length::Fill);
        for m in &a.moves {
            let mut line = Row::new().spacing(6).align_y(Alignment::Center);
            line = line
                .push(text(m.name.clone()).size(13).font(theme::semibold_font()).color(theme::TEXT))
                .push(text(format!("#{}", m.appid)).size(11).color(theme::TEXT_4))
                .push(text("→").size(13).color(theme::TEXT_3))
                .push(chip(
                    format!("{}{}", m.to_group, if m.is_new_group { " · 建议新分组" } else { "" }),
                    Tone::Move,
                ));
            let mut item = Column::new().spacing(2).width(Length::Fill).push(line);
            if !m.reason.is_empty() {
                item = item.push(text(m.reason.clone()).size(12).color(theme::TEXT_3));
            }
            list = list.push(item);
        }
        col = col.push(list);
    }

    // 建议加入
    if !a.adds.is_empty() {
        col = col.push(
            text(format!("建议加入「{}」的未分组游戏（{}）", g.name, a.adds.len()))
                .size(13)
                .font(theme::semibold_font())
                .color(theme::TEXT),
        );
        let mut list = Column::new().spacing(6).width(Length::Fill);
        for m in &a.adds {
            let mut line = Row::new().spacing(6).align_y(Alignment::Center);
            line = line
                .push(text(m.name.clone()).size(13).font(theme::semibold_font()).color(theme::TEXT))
                .push(text(format!("#{}", m.appid)).size(11).color(theme::TEXT_4))
                .push(text("→").size(13).color(theme::TEXT_3))
                .push(chip(format!("加入「{}」", g.name), Tone::Success));
            let mut item = Column::new().spacing(2).width(Length::Fill).push(line);
            if !m.reason.is_empty() {
                item = item.push(text(m.reason.clone()).size(12).color(theme::TEXT_3));
            }
            list = list.push(item);
        }
        col = col.push(list);
    }

    // 不加入本组
    if !a.skips.is_empty() {
        col = col.push(
            text(format!("不加入本组的未分组游戏（{}）", a.skip_count))
                .size(13)
                .font(theme::semibold_font())
                .color(theme::TEXT),
        );
        let items: Vec<Element<'a, Message>> = a
            .skips
            .iter()
            .map(|m| {
                let c: Element<'a, Message> = chip(m.name.clone(), Tone::Neutral).into();
                if m.reason.is_empty() {
                    c
                } else {
                    tip(c, m.reason.clone())
                }
            })
            .collect();
        col = col.push(chip_flow(items));
    }

    // 复制调整清单
    let total = a.moves.len() + a.adds.len();
    if fmt::analysis_has_plan(a) {
        col = col.push(Row::new().push(btn_sm(
            format!("复制调整清单（{} 条）", total),
            BtnKind::Primary,
            Some(Message::OvCopyPlan(g.name.clone())),
        )));
    } else {
        col = col.push(hint("按新预期：组内都保留，无未分组游戏加入。"));
    }

    let _ = app;
    container(col).padding(14).width(Length::Fill).style(theme::card_style).into()
}
