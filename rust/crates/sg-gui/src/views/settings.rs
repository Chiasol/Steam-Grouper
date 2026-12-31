//! 「设置」页：Steam 连接、建议引擎、扫描参数、家庭库、已忽略游戏、重置与导入导出。

use iced::widget::{button, container, text, text_editor, text_input, Column, Row};
use iced::{Alignment, Background, Border, Color, Element, Length};

use crate::app::{App, EditorField, Field, Message};
use crate::fmt;
use crate::model::*;
use crate::theme::{self, BtnKind, Tone};
use crate::ui::{btn_sm, card_title, chip, chip_flow, fold_head, hint, status_dot, test_result, tip};

/// 锚点导航上的 7 个小节（与卡片编号 1..=7 对应）。
const SECTION_TITLES: [&str; 7] = [
    "Steam 连接",
    "AI 引擎",
    "扫描与提示",
    "家庭库",
    "已忽略",
    "重置",
    "导入导出",
];

pub fn panel<'a>(app: &'a App) -> Element<'a, Message> {
    let st = app.state.as_ref().unwrap();
    let mut col = Column::new().spacing(12).width(Length::Fill);

    col = col.push(steam_card(app, st));
    col = col.push(engine_card(app));
    col = col.push(scan_card(app));
    col = col.push(family_card(app, st));
    col = col.push(ignored_card(st));
    col = col.push(reset_card(st));
    col = col.push(export_card());

    col.into()
}

/* ---------------- 锚点导航与卡片外壳 ---------------- */

/// 页头下方的锚点导航（由主框架固定渲染，点击后滚动到对应卡片）。
pub fn anchor_nav<'a>(app: &'a App) -> Element<'a, Message> {
    let active = app.settings_anchor;
    let mut items: Vec<Element<'a, Message>> = Vec::new();
    for (i, title) in SECTION_TITLES.iter().enumerate() {
        let sec = i + 1;
        let on = active == Some(sec);
        // 圆点常驻占位，只有当前节发亮，避免切换时宽度抖动
        let dot = status_dot(if on { theme::PRIMARY } else { Color::TRANSPARENT }, on);
        let label = text(format!("{}. {}", sec, title))
            .size(12)
            .font(if on { theme::semibold_font() } else { theme::ui_font() })
            .color(if on { theme::TEXT } else { theme::TEXT_3 });
        let row = Row::new()
            .spacing(5)
            .align_y(Alignment::Center)
            .push(dot)
            .push(label);
        items.push(
            button(row)
                .padding([5, 9])
                .style(theme::button_style(BtnKind::Tab(on)))
                .on_press(Message::AnchorJump(sec))
                .into(),
        );
    }
    container(chip_flow(items))
        .padding([7, 10])
        .width(Length::Fill)
        .style(theme::soft_box_style)
        .into()
}

/// 卡片外壳：带锚点 id，供 `AnchorOp` 查询位置并滚动定位。
fn anchor_card<'a>(sec: usize, content: impl Into<Element<'a, Message>>) -> Element<'a, Message> {
    container(content)
        .padding(16)
        .width(Length::Fill)
        .style(theme::card_style)
        .id(crate::shell::settings_anchor_id(sec))
        .into()
}

/* ---------------- 小组件 ---------------- */

fn labeled<'a>(label: &'a str, control: impl Into<Element<'a, Message>>) -> Element<'a, Message> {
    Column::new()
        .spacing(4)
        .width(Length::Fill)
        .push(text(label).size(12).color(theme::TEXT_2))
        .push(control)
        .into()
}

/// 文本输入框；`reveal_key` 为 Some 时按密钥处理：默认遮蔽，右侧带「显示 / 隐藏」切换按钮。
fn text_field<'a>(
    app: &'a App,
    label: &'a str,
    placeholder: &'a str,
    value: &'a str,
    reveal_key: Option<&'static str>,
    on_input: impl Fn(String) -> Message + 'a,
) -> Element<'a, Message> {
    let secure = match reveal_key {
        Some(k) => !app.is_revealed(k),
        None => false,
    };
    let input = text_input(placeholder, value)
        .on_input(on_input)
        .secure(secure)
        .padding([7, 10])
        .size(13)
        .width(Length::Fill)
        .style(theme::input_style);
    let control: Element<'a, Message> = match reveal_key {
        Some(k) => {
            let shown = app.is_revealed(k);
            Row::new()
                .spacing(6)
                .align_y(Alignment::Center)
                .push(input)
                .push(btn_sm(
                    if shown { "隐藏" } else { "显示" },
                    BtnKind::Secondary,
                    Some(Message::RevealToggle(k.to_string())),
                ))
                .into()
        }
        None => input.into(),
    };
    labeled(label, control)
}

fn help_lines<'a>(
    app: &'a App,
    key: &'static str,
    title: &'a str,
    lines: Vec<&'a str>,
) -> Vec<Element<'a, Message>> {
    let open = app.open_helps.contains(key);
    let mut out: Vec<Element<'a, Message>> = Vec::new();
    out.push(fold_head(title, open, Message::HelpToggle(key.to_string())).into());
    if open {
        let mut body = Column::new().spacing(4).width(Length::Fill);
        for l in lines {
            body = body.push(text(l).size(12).color(theme::TEXT_2).width(Length::Fill));
        }
        out.push(container(body).padding(10).width(Length::Fill).style(theme::soft_box_style).into());
    }
    out
}

/// 服务商预设按钮：品牌色单字徽标 + 短名；当前 URL 对应哪家就高亮哪家。
fn preset_chip<'a>(p: &'static Preset, active: bool) -> Element<'a, Message> {
    let (hex, glyph) = preset_brand(p.id);
    let badge = container(
        text(glyph)
            .size(11)
            .font(theme::semibold_font())
            .color(Color::WHITE)
            .align_x(Alignment::Center),
    )
    .width(Length::Fixed(20.0))
    .height(Length::Fixed(20.0))
    .center_x(Length::Fixed(20.0))
    .center_y(Length::Fixed(20.0))
    .style(move |_| iced::widget::container::Style {
        text_color: None,
        background: Some(Background::Color(theme::c(hex))),
        border: Border { color: Color::TRANSPARENT, width: 0.0, radius: 6.0.into() },
        ..Default::default()
    });
    let row = Row::new()
        .spacing(6)
        .align_y(Alignment::Center)
        .push(badge)
        .push(
            text(p.short)
                .size(12)
                .font(if active { theme::semibold_font() } else { theme::ui_font() })
                .color(if active { theme::TEXT } else { theme::TEXT_2 }),
        );
    button(row)
        .padding([5, 9])
        .style(theme::button_style(BtnKind::Tab(active)))
        .on_press(Message::PresetPicked(p.label.to_string()))
        .into()
}

/* ---------------- 1. Steam 连接 ---------------- */

fn steam_card<'a>(app: &'a App, st: &'a StateData) -> Element<'a, Message> {
    let mut col = Column::new().spacing(8).width(Length::Fill);
    col = col.push(card_title("1. Steam 连接"));

    col = col.push(text_field(
        app,
        "SteamID64",
        "17 位数字，例如 7656119xxxxxxxxxx",
        &app.form.steam_id64,
        None,
        |v| Message::Field(Field::SteamId64, v),
    ));

    // 检测到的 SteamID64 提示
    if !st.detected_steam_id.is_empty() {
        let row = Row::new()
            .spacing(8)
            .align_y(Alignment::Center)
            .push(
                text(format!("检测到本机最近登录的 SteamID64：{}", st.detected_steam_id))
                    .size(12)
                    .color(theme::TEXT_2),
            )
            .push(btn_sm("填入", BtnKind::Secondary, Some(Message::UseDetected)));
        col = col.push(row);
    } else if !st.scanned() {
        col = col.push(hint("未检测到 SteamID64，请手动填写。"));
    }

    col = col.push(text_field(
        app,
        "Steam Web API Key",
        "在 steamcommunity.com/dev/apikey 免费申请",
        &app.form.steam_api_key,
        Some("steam"),
        |v| Message::Field(Field::SteamApiKey, v),
    ));
    col = col.push(text_field(
        app,
        "网络代理（可选）",
        "留空跟随系统代理；direct 强制直连",
        &app.form.network_proxy,
        None,
        |v| Message::Field(Field::NetworkProxy, v),
    ));
    if let Some(net) = app.net_info_override.as_ref().or(st.network.as_ref()) {
        col = col.push(hint(fmt::network_summary(net)));
    }

    let steam_busy = matches!(app.steam_test, TestState::Running);
    let test_row = Row::new()
        .spacing(10)
        .align_y(Alignment::Center)
        .width(Length::Fill)
        .push(btn_sm(
            "测试 Steam 连接",
            BtnKind::Secondary,
            if steam_busy { None } else { Some(Message::TestSteam) },
        ))
        .push(test_result("未测试", &app.steam_test));
    col = col.push(test_row);

    for el in help_lines(
        app,
        "steam",
        "怎么拿到这两项？读不到库存怎么办？",
        vec![
            "1. API Key：在 steamcommunity.com/dev/apikey 申请，域名随意。",
            "2. SteamID64：Steam「账户明细」或个人资料页地址栏里的 17 位数字。",
            "3. 隐私：「游戏详情」设为公开，并取消勾选「始终将总游戏时间设为私密」，否则只会返回 0 款游戏。",
            "4. 超时：国内直连不稳定，默认跟随系统代理并重试；也可填入代理地址或 direct。",
        ],
    ) {
        col = col.push(el);
    }

    let leveldb_open = app.open_helps.contains("leveldb");
    col = col.push(fold_head(
        "高级：读取哪个本地账户的分组？",
        leveldb_open,
        Message::HelpToggle("leveldb".into()),
    ));
    if leveldb_open {
        let body = Column::new()
            .spacing(8)
            .width(Length::Fill)
            .push(hint("一般留空，程序会按 SteamID64 自动匹配新版 Steam 的账户目录；仅旧版客户端需要手动指定。"))
            .push(text_field(
                app,
                "本地账户 UID（可留空）",
                "例如 1070096371",
                &app.form.leveldb_user,
                None,
                |v| Message::Field(Field::LeveldbUser, v),
            ));
        col = col.push(container(body).padding(10).width(Length::Fill).style(theme::soft_box_style));
    }

    anchor_card(1, col)
}

/* ---------------- 2. 建议引擎 ---------------- */

fn engine_card<'a>(app: &'a App) -> Element<'a, Message> {
    let mut col = Column::new().spacing(8).width(Length::Fill);
    col = col.push(card_title("2. AI 分组引擎"));
    col = col.push(hint(format!(
        "分组建议、分类描述与自动分组都由 {} 完成（OpenAI 兼容接口）。",
        provider_of_url(&app.form.llm_base_url)
    )));

    {
        // 预设：带品牌徽标的按钮组（当前 Base URL 对应哪家就高亮哪家）
        let preset_id = detect_preset(&app.form.llm_base_url);
        let mut chips: Vec<Element<'a, Message>> = Vec::new();
        for p in PRESETS.iter() {
            chips.push(preset_chip(p, p.id == preset_id));
        }
        col = col.push(labeled("服务商预设", chip_flow(chips)));

        col = col.push(text_field(
            app,
            "接口地址 Base URL（OpenAI 兼容）",
            "https://api.deepseek.com/v1",
            &app.form.llm_base_url,
            None,
            |v| Message::Field(Field::LlmBaseUrl, v),
        ));
        col = col.push(text_field(
            app,
            "模型名称",
            "deepseek-chat",
            &app.form.llm_model,
            None,
            |v| Message::Field(Field::LlmModel, v),
        ));
        col = col.push(text_field(
            app,
            "API Key",
            "sk-…",
            &app.form.llm_api_key,
            Some("llm"),
            |v| Message::Field(Field::LlmApiKey, v),
        ));

        // 多套配置方案：一键填入 / 删除
        let mut saved: Vec<Element<'a, Message>> = Vec::new();
        let active = app.active_profile();
        for (i, p) in app.llm_profiles.iter().enumerate() {
            let on = active == Some(i);
            let mut name_row = Row::new().spacing(6).align_y(Alignment::Center).push(
                text(p.name.clone())
                    .size(12)
                    .font(if on { theme::semibold_font() } else { theme::ui_font() })
                    .color(if on { theme::TEXT } else { theme::TEXT_2 }),
            );
            if on {
                name_row = name_row.push(chip("使用中", Tone::Primary));
            }
            let apply_btn = button(name_row)
                .padding([5, 10])
                .style(theme::button_style(BtnKind::Tab(on)))
                .on_press(Message::ProfileApply(i));
            let del = tip(
                btn_sm("删除", BtnKind::Ghost, Some(Message::ProfileDelete(i))).into(),
                "删除这套方案（不影响当前填写的配置）",
            );
            saved.push(
                Row::new()
                    .spacing(4)
                    .align_y(Alignment::Center)
                    .push(apply_btn)
                    .push(del)
                    .into(),
            );
        }
        if saved.is_empty() {
            col = col.push(hint(
                "还没有保存的方案：可以为常用服务商各存一套（接口地址 + 模型 + Key），以后点一下即可切换。",
            ));
        } else {
            col = col.push(labeled(
                "已保存的方案（点名称一键填入，再「保存设置」生效）",
                chip_flow(saved),
            ));
        }

        let save_row = Row::new()
            .spacing(6)
            .align_y(Alignment::Center)
            .width(Length::Fill)
            .push(
                text_input("方案名称，如：DeepSeek 主力", &app.profile_name)
                    .on_input(Message::ProfileNameEdit)
                    .padding([7, 10])
                    .size(13)
                    .width(Length::Fill)
                    .style(theme::input_style),
            )
            .push(btn_sm(
                "保存当前为方案",
                BtnKind::Secondary,
                Some(Message::ProfileSaveNew),
            ));
        col = col.push(labeled("保存当前配置为方案（名称为空时自动生成）", save_row));
        if let Some(msg) = &app.profile_toast {
            col = col.push(text(msg.clone()).size(12).color(theme::ACCENT_TEXT));
        }

        let llm_busy = matches!(app.llm_test, TestState::Running);
        let test_row = Row::new()
            .spacing(10)
            .align_y(Alignment::Center)
            .width(Length::Fill)
            .push(btn_sm(
                "测试 AI 连接",
                BtnKind::Secondary,
                if llm_busy { None } else { Some(Message::TestLlm) },
            ))
            .push(test_result("未测试", &app.llm_test));
        col = col.push(test_row);

        let extra_editor = text_editor(&app.llm_extra_editor)
            .placeholder("例如：买来送朋友的游戏放到「联机」组；我不玩恐怖游戏，恐怖的单独放一组。")
            .on_action(|a| Message::EditorFieldChanged(EditorField::ExtraRules, a))
            .height(Length::Fixed(64.0))
            .padding(10)
            .size(13)
            .style(theme::editor_style);
        col = col.push(labeled("额外要求（可选，附在每次请求末尾）", extra_editor));

        col = col.push(fold_head("高级：自定义提示词", app.open_prompts, Message::TogglePrompts));
        if app.open_prompts {
            let sys_editor = text_editor(&app.llm_system_editor)
                .on_action(|a| Message::EditorFieldChanged(EditorField::SystemPrompt, a))
                .height(Length::Fixed(200.0))
                .padding(10)
                .size(13)
                .style(theme::editor_style);
            let user_editor = text_editor(&app.llm_user_editor)
                .on_action(|a| Message::EditorFieldChanged(EditorField::UserTemplate, a))
                .height(Length::Fixed(130.0))
                .padding(10)
                .size(13)
                .style(theme::editor_style);
            let body = Column::new()
                .spacing(8)
                .width(Length::Fill)
                .push(labeled("系统提示词", sys_editor))
                .push(labeled("用户提示词模板（需保留 {{groups}} 与 {{games}}）", user_editor))
                .push(btn_sm("恢复默认提示词", BtnKind::Secondary, Some(Message::RestorePrompts)));
            col = col.push(container(body).padding(10).width(Length::Fill).style(theme::soft_box_style));
        }
    }

    anchor_card(2, col)
}

/* ---------------- 3. 扫描与提示 ---------------- */

fn scan_card<'a>(app: &'a App) -> Element<'a, Message> {
    let mut col = Column::new().spacing(8).width(Length::Fill);
    col = col.push(card_title("3. 扫描与提示"));

    let three = Row::new()
        .spacing(10)
        .align_y(Alignment::Start)
        .width(Length::Fill)
        .push(
            Column::new().width(Length::Fill).push(text_field(
                app,
                "「待确认」上限（款/轮）",
                "20",
                &app.form.scan_grouped,
                None,
                |v| Message::Field(Field::ScanGrouped, v),
            )),
        )
        .push(
            Column::new().width(Length::Fill).push(text_field(
                app,
                "模型每批游戏数（款/批）",
                "20",
                &app.form.scan_batch,
                None,
                |v| Message::Field(Field::ScanBatch, v),
            )),
        )
        .push(
            Column::new().width(Length::Fill).push(text_field(
                app,
                "资料抓取上限（款/轮）",
                "36",
                &app.form.scan_meta,
                None,
                |v| Message::Field(Field::ScanMeta, v),
            )),
        );
    col = col.push(three);
    col = col.push(hint(
        "待确认：每轮最多让多少款已分组游戏进入「待确认」，超出顺延（未分组不限）；每批：一次发给大模型的游戏数；资料抓取：每轮最多补全多少款游戏的类型/标签。",
    ));
    col = col.push(text_field(
        app,
        "忽略的分组名（逗号分隔）",
        "已隐藏",
        &app.form.ignore_collections,
        None,
        |v| Message::Field(Field::IgnoreCollections, v),
    ));
    col = col.push(hint(
        "名单内的分组不在分组总览与「现有分组」中展示，写入 Steam 时原样保留；仅属于这些分组的游戏也不参与待处理建议与自动分组，需要参与时把分组名从名单里删掉并重新扫描即可。",
    ));

    anchor_card(3, col)
}

/* ---------------- 4. 家庭共享库 ---------------- */

fn family_info_text(st: &StateData) -> String {
    let fi = &st.family_info;
    let ft = &st.family_token;
    let mut bits: Vec<String> = Vec::new();
    if !fi.fetched_at.is_empty() {
        let mut s = format!("上次读取：{}", fmt::fmt_time(&fi.fetched_at));
        if !fi.group_name.is_empty() {
            s.push_str(&format!(" · 家庭组「{}」", fi.group_name));
        }
        if fi.member_count > 0 {
            s.push_str(&format!("（{} 人）", fi.member_count));
        }
        s.push_str(&format!(" · 当前生效的家庭库游戏 {} 款", fi.count));
        bits.push(s);
    } else {
        bits.push("还没有读取过家庭库名单。".into());
    }
    if ft.present {
        if ft.ok {
            if ft.exp_at.is_empty() {
                bits.push("令牌有效".into());
            } else {
                bits.push(format!("令牌有效期至 {}", fmt::fmt_time(&ft.exp_at)));
            }
        } else {
            let state = if ft.expired { "已过期" } else { "无效" };
            let dup = ft.error.is_empty()
                || (ft.expired && ft.error.contains("过期"))
                || (!ft.expired && ft.error.contains("无效"));
            let err = if dup { String::new() } else { format!("（{}）", ft.error) };
            bits.push(format!("令牌{}{}，请更新", state, err));
        }
    } else {
        bits.push("未填写令牌（不读取家庭共享库）".into());
    }
    bits.join("；")
}

fn family_card<'a>(app: &'a App, st: &'a StateData) -> Element<'a, Message> {
    let mut col = Column::new().spacing(8).width(Length::Fill);
    col = col.push(card_title("4. 家庭共享库（可选）"));
    col = col.push(hint("填令牌后一并读取 Steam 家庭共享库。"));
    col = col.push(text_field(
        app,
        "家庭库访问令牌 access_token",
        "eyJ 开头的长串（来自 steamLoginSecure Cookie）",
        &app.form.family_token,
        Some("family"),
        |v| Message::Field(Field::FamilyToken, v),
    ));

    let fam_busy = matches!(app.family_test, TestState::Running);
    let test_row = Row::new()
        .spacing(10)
        .align_y(Alignment::Center)
        .width(Length::Fill)
        .push(btn_sm(
            "测试家庭库令牌",
            BtnKind::Secondary,
            if fam_busy { None } else { Some(Message::TestFamily) },
        ))
        .push(test_result("未测试", &app.family_test));
    col = col.push(test_row);
    col = col.push(hint(family_info_text(st)));

    for el in help_lines(
        app,
        "family",
        "怎么拿到令牌？",
        vec![
            "1. 浏览器登录 store.steampowered.com。",
            "2. F12 → Application → Cookies → store.steampowered.com，复制 steamLoginSecure 里 || 后以 eyJ 开头的整段。",
            "3. 令牌约 24 小时过期，过期后换新令牌保存再扫描即可。",
        ],
    ) {
        col = col.push(el);
    }

    anchor_card(4, col)
}

/* ---------------- 5. 已忽略的游戏 ---------------- */

fn ignored_card<'a>(st: &'a StateData) -> Element<'a, Message> {
    let mut col = Column::new().spacing(8).width(Length::Fill);
    col = col.push(card_title(format!("5. 已忽略的游戏（{} 款）", st.ignored_games.len())));
    col = col.push(hint("忽略后不再生成建议，也不计入待处理与总览。"));

    if st.ignored_games.is_empty() {
        col = col.push(hint("还没有忽略任何游戏。"));
    } else {
        for g in &st.ignored_games {
            let mut line = Row::new().spacing(8).align_y(Alignment::Center).width(Length::Fill);
            line = line
                .push(text(g.name.clone()).size(13).font(theme::semibold_font()).color(theme::TEXT))
                .push(text(format!("#{}", g.appid)).size(11).color(theme::TEXT_4));
            if !g.at.is_empty() {
                line = line.push(text(format!("忽略于 {}", fmt::fmt_time(&g.at))).size(12).color(theme::TEXT_4));
            }
            line = line
                .push(iced::widget::space().width(Length::Fill))
                .push(btn_sm("取消忽略", BtnKind::Secondary, Some(Message::Unignore(g.appid))));
            col = col.push(container(line).padding([6, 10]).width(Length::Fill).style(theme::soft_box_style));
        }
    }

    anchor_card(5, col)
}

/* ---------------- 6. 重置本地数据 ---------------- */

fn reset_card<'a>(st: &'a StateData) -> Element<'a, Message> {
    let mut col = Column::new().spacing(8).width(Length::Fill);
    col = col.push(card_title("6. 重置本地数据"));
    col = col.push(hint("只影响本地记录，不改动 Steam 分组。"));
    let row = Row::new()
        .spacing(8)
        .align_y(Alignment::Center)
        .push(btn_sm(
            "清除「待确认」记录",
            BtnKind::Secondary,
            Some(Message::ResetRequested("grouped".into())),
        ))
        .push(btn_sm(
            "清空全部建议与历史",
            BtnKind::Danger,
            Some(Message::ResetRequested("all".into())),
        ))
        .wrap()
        .vertical_spacing(8);
    col = col.push(row);

    if !st.collections_user_id.is_empty() {
        let src_name = match st.collections_source.as_str() {
            "cloudstorage" => "（Steam 云端存储文件）",
            "leveldb" => "（htmlcache 数据库）",
            _ => "",
        };
        col = col.push(hint(format!(
            "本地账户 {}{} · {} 个分组",
            st.collections_user_id, src_name, st.stats.groups
        )));
    }

    anchor_card(6, col)
}

/* ---------------- 7. 导出 / 导入设置 ---------------- */

fn export_card<'a>() -> Element<'a, Message> {
    let mut col = Column::new().spacing(8).width(Length::Fill);
    col = col.push(card_title("7. 导出 / 导入设置"));
    col = col.push(hint("导出不含 SteamID64 与各类密钥；导入时留空的密钥保留当前值。"));
    let row = Row::new()
        .spacing(8)
        .align_y(Alignment::Center)
        .push(btn_sm("导出设置", BtnKind::Secondary, Some(Message::ExportSettings)))
        .push(btn_sm("导入设置…", BtnKind::Secondary, Some(Message::ImportSettings)))
        .wrap()
        .vertical_spacing(8);
    col = col.push(row);
    anchor_card(7, col)
}
