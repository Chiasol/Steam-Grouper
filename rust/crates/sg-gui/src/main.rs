//! Steam 分组 AI 助手 —— iced 桌面前端入口。

#![recursion_limit = "256"]
// Windows：以桌面（GUI）子系统链接，双击启动时不再附带一个控制台窗口。
// release 构建去掉控制台；debug 构建保留，方便本机查看日志与 panic 输出。
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod api;
mod app;
mod covers;
mod fmt;
mod icons;
mod model;
mod motion;
mod platform;
mod shell;
mod theme;
mod ui;
mod views;

use app::App;

fn window_settings() -> iced::window::Settings {
    let mut s = iced::window::Settings {
        size: iced::Size::new(1200.0, 840.0),
        position: iced::window::Position::Centered,
        min_size: Some(iced::Size::new(940.0, 640.0)),
        decorations: false,
        transparent: true,
        icon: icons::window_icon(),
        ..Default::default()
    };
    #[cfg(target_os = "windows")]
    {
        s.platform_specific.corner_preference = iced::window::settings::platform::CornerPreference::Round;
    }
    s
}

fn run() -> iced::Result {
    let mut app = iced::application(App::new, App::update, shell::view)
        .title("Steam 分组 AI 助手")
        .theme(App::theme)
        .style(|_app: &App, _theme: &iced::Theme| theme::window_style())
        .subscription(App::subscription)
        .default_font(theme::ui_font())
        .window(window_settings());
    // 内嵌的 LK Sans 2.0 子集字体：不依赖系统是否安装，保证各机器界面一致
    for bytes in theme::embedded_fonts() {
        app = app.font(bytes);
    }
    app.run()
}

fn main() -> iced::Result {
    // Windows：透明窗口 + 系统亚克力需要带 alpha 的交换链（Vulkan 提供 PostMultiplied，DX12 仅 Opaque）。
    // 优先尝试 Vulkan；若因缺少驱动等原因启动失败，则回退到默认后端（不透明窗口），界面仍正常可用。
    #[cfg(target_os = "windows")]
    let prefer_vulkan = std::env::var_os("WGPU_BACKEND").is_none();
    #[cfg(target_os = "windows")]
    if prefer_vulkan {
        std::env::set_var("WGPU_BACKEND", "vulkan");
    }
    let result = run();
    #[cfg(target_os = "windows")]
    if result.is_err() && prefer_vulkan {
        std::env::remove_var("WGPU_BACKEND");
        return run();
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::*;
    use crate::model::*;
    use iced::widget::text_editor;
    use serde_json::json;

    fn sample_state() -> StateData {
        let mut v = json!({
            "ok": true,
            "steamRunning": true,
            "lastScanAt": "2026-12-19T20:19:00Z",
            "collectionsUserId": "451194626",
            "collectionsSource": "cloudstorage",
            "detectedSteamId": "76561198000000000",
            "setup": { "steamConfigured": true, "llmConfigured": true, "hasGroups": true },
            "network": { "proxyUrl": "", "source": "", "note": "", "active": false, "error": "" },
            "stats": { "owned": 72, "family": 9, "ignored": 1, "groups": 12, "newCount": 1, "groupedPending": 2, "groupedDeferred": 1, "archived": 12 },
            "familyInfo": { "count": 9, "groupId": "g", "groupName": "Game_Group", "memberCount": 3, "fetchedAt": "2026-12-19T20:19:00Z" },
            "familyToken": { "present": true, "ok": false, "expired": true, "expAt": "2026-12-19T20:19:00Z", "steamId": "1", "error": "令牌已过期" },
            "groups": [ { "name": "01 | 动作", "count": 3 } ],
            "allGroupNames": [ "01 | 动作", "02 | 休闲" ],
            "pendingNew": [ {
                "appid": 1, "name": "Game A", "playtime": 120, "family": true, "mode": "new",
                "currentGroups": [], "hint": "测试版",
                "suggestion": { "group": "01 | 动作", "isNewGroup": false, "confidence": "high", "reason": "因为", "engine": "llm", "createdAt": "2026-12-19T20:19:00Z" }
            }, {
                "appid": 11, "name": "Game NoSugg", "playtime": 0, "mode": "new", "suggestion": null
            } ],
            "pendingGrouped": [ {
                "appid": 2, "name": "Game B", "playtime": 30, "mode": "grouped",
                "currentGroups": ["02 | 休闲"],
                "suggestion": { "group": "01 | 动作", "isNewGroup": true, "confidence": "medium", "reason": "", "engine": "rules", "createdAt": "" }
            } ],
            "ignoredGames": [ { "appid": 9, "name": "Ignored", "playtime": 0, "at": "2026-12-19T20:19:00Z" } ],
            "overview": {
                "totalOwned": 72, "groupedCount": 71, "ungroupedCount": 1, "removedTotal": 1,
                "ungrouped": [ { "appid": 3, "name": "New One", "playtime": 0, "family": true } ],
                "groups": [ {
                    "name": "01 | 动作", "count": 3, "removedCount": 1, "notOwnedCount": 0,
                    "removed": [ { "appid": 99, "name": "" } ],
                    "games": [ { "appid": 1, "name": "Game A", "playtime": 120, "family": true } ],
                    "description": "描述", "descriptionStale": true, "descSource": "llm", "descAt": "2026-12-19T20:19:00Z",
                    "expectation": "只收合作", "expectationAt": "",
                    "analysis": {
                        "suggestedName": "动作冒险", "nameReason": "更贴切", "description": "新描述",
                        "at": "2026-12-19T20:19:00Z", "engine": "llm", "stale": true,
                        "keepCount": 2, "moveCount": 1, "addCount": 1, "skipCount": 1,
                        "moves": [ { "appid": 1, "name": "Game A", "toGroup": "02 | 休闲", "isNewGroup": true, "reason": "r" } ],
                        "adds": [ { "appid": 3, "name": "New One", "reason": "a", "missing": false } ],
                        "skips": [ { "appid": 4, "name": "Skip", "reason": "s", "missing": true } ]
                    }
                } ]
            },
            "regroupPlan": {
                "id": "p1", "createdAt": "2026-12-19T20:19:00Z", "rules": "规则", "engine": "llm", "model": "deepseek-chat",
                "oldGroupNames": ["01 | 动作"],
                "groups": [ { "name": "动作", "description": "d", "count": 1, "members": [ { "appid": 1, "name": "Game A", "playtime": 120, "family": true, "reason": "r" } ] } ],
                "stats": { "totalGames": 1, "groupCount": 1, "createdGroups": ["动作"], "reusedGroups": [], "deletedGroups": ["旧组"], "extraGroups": ["补"], "metaMissing": 1, "familyCount": 1 },
                "warnings": ["w1"]
            },
            "applies": [ { "id": "a1", "kind": "suggestions", "at": "2026-12-19T20:19:00Z", "summary": "写入 1 款", "backupId": "b1", "added": 1, "moved": 0, "kept": 0, "undone": { "at": "2026-12-19T20:30:00Z" }, "canUndo": true } ],
            "backups": [ { "id": "b1", "createdAt": "2026-12-19T20:19:00Z", "accountId": "1", "reason": "", "undoApplyId": "a1", "undoApplyKind": "regroup" } ],
            "history": [ { "id": "h1", "at": "2026-12-19T20:19:00Z", "engine": "llm", "owned": 72, "familyCount": 9, "newCount": 1, "groupedSuggested": 2, "groupedDeferred": 1, "generated": 1, "reused": 10, "failed": 0, "metaUsed": 5, "notes": ["n"] } ],
            "warnings": ["上次扫描备注"],
        });
        v["config"] = serde_json::to_value(sg_core::config::Config::default()).unwrap();
        serde_json::from_value(v).expect("sample state")
    }

    fn blank_app(state: Option<StateData>) -> App {
        App {
            dir: std::path::PathBuf::from("."),
            loading: state.is_none(),
            boot_error: None,
            state,
            tab: Tab::Pending,
            prev_tab: None,
            motion: Default::default(),
            tile_hover: None,
            hover_card: None,
            llm_profiles: Vec::new(),
            profile_name: String::new(),
            profile_toast: None,
            revealed: Default::default(),
            settings_anchor: None,
            history_all: false,
            win_size: None,
            toast: None,
            toast_seq: 0,
            confirm: None,
            covers: Default::default(),
            tall_covers: Default::default(),
            ov_selected: None,
            window: None,
            maximized: false,
            job: None,
            scan_bar: None,
            last_force: false,
            modal_wanted: false,
            modal_status: (false, "正在检测 Steam 状态…".into()),
            picked: Default::default(),
            group_edits: Default::default(),
            regen_busy: Default::default(),
            expect_drafts: Default::default(),
            expect_open: Default::default(),
            open_removed: Default::default(),
            overview_busy: None,
            rules_editor: text_editor::Content::new(),
            rules_dirty: false,
            rules_note: None,
            open_plan_groups: Default::default(),
            plan_rules_open: false,
            open_helps: Default::default(),
            form: SettingsForm::default(),
            settings_dirty: false,
            saving_settings: false,
            saving_rules: false,
            steam_test: TestState::Idle,
            llm_test: TestState::Idle,
            family_test: TestState::Idle,
            net_info_override: None,
            open_prompts: false,
            llm_extra_editor: text_editor::Content::new(),
            llm_system_editor: text_editor::Content::new(),
            llm_user_editor: text_editor::Content::new(),
            busy_apply: false,
            group_combo: iced::widget::combo_box::State::new(Vec::new()),
            group_combos: Default::default(),
            group_opts: Vec::new(),
            tick: 0,
        }
    }

    #[test]
    fn view_renders_all_tabs_and_fold_states() {
        let st = sample_state();
        let mut app = blank_app(Some(st.clone()));
        app.form = SettingsForm::from_config(&st.config);
        app.group_combo = iced::widget::combo_box::State::new(model::group_options(&st));
        app.rules_editor = text_editor::Content::with_text(&st.config.regroup.rules);

        for tab in Tab::all() {
            app.tab = tab;
            let _ = shell::view(&app);
        }

        // 总览：展开预期输入与残留名单，并显示分析块
        app.tab = Tab::Overview;
        app.expect_open.insert("01 | 动作".into(), true);
        app.open_removed.insert("01 | 动作".into());
        app.expect_drafts.insert("01 | 动作".into(), "只收合作".into());
        app.overview_busy = Some("describe:01 | 动作".into());
        let _ = shell::view(&app);
        app.overview_busy = None;

        // 自动分组：展开方案分组、规则与帮助
        app.tab = Tab::Auto;
        app.open_plan_groups.insert("动作".into());
        app.plan_rules_open = true;
        app.open_helps.insert("auto".into());
        app.rules_dirty = true;
        app.rules_note = Some("规则已保存".into());
        let _ = shell::view(&app);

        // 设置：展开帮助与提示词
        app.tab = Tab::Settings;
        app.open_helps.insert("steam".into());
        app.open_helps.insert("leveldb".into());
        app.open_helps.insert("family".into());
        app.open_prompts = true;
        app.settings_dirty = true;
        app.steam_test = TestState::Running;
        app.llm_test = TestState::Done { ok: true, text: "模型已响应".into() };
        app.family_test = TestState::Done { ok: false, text: "失败：过期".into() };
        let _ = shell::view(&app);

        // 总览详情页：带封面（加载中 / 失败 / 已就绪）、分析块与残留折叠
        app.tab = Tab::Overview;
        app.ov_selected = Some("01 | 动作".into());
        app.covers.insert(1, crate::covers::Cover::Ready(iced::widget::image::Handle::from_bytes(vec![1, 2, 3])));
        app.covers.insert(3, crate::covers::Cover::Failed);
        app.tall_covers.insert(1, crate::covers::Cover::Ready(iced::widget::image::Handle::from_bytes(vec![1, 2, 3])));
        app.tall_covers.insert(3, crate::covers::Cover::Failed);
        let _ = shell::view(&app);
        app.covers.clear();
        app.tall_covers.clear();
        let _ = shell::view(&app);
    }

    #[test]
    fn view_renders_overlays_and_empty_plan() {
        let mut st = sample_state();
        st.regroup_plan = None;
        st.setup.llm_configured = false;
        st.pending_new.clear();
        st.pending_grouped.clear();
        let mut app = blank_app(Some(st));
        app.tab = Tab::Auto;
        let _ = shell::view(&app);
        app.tab = Tab::Pending;
        let _ = shell::view(&app);

        // 确认框
        app.confirm = Some(ConfirmDialog {
            title: "确认".into(),
            body: "内容".into(),
            label: "确定".into(),
            danger: true,
            action: ConfirmAction::Quit,
        });
        let _ = shell::view(&app);
        // Steam 退出提示
        app.confirm = None;
        app.modal_wanted = true;
        let _ = shell::view(&app);
        app.modal_status = (true, "Steam 已退出，继续扫描…".into());
        let _ = shell::view(&app);
        app.modal_wanted = false;
        // toast（普通 / 错误）
        app.toast = Some(ToastState { msg: "已保存".into(), error: false, id: 1 });
        let _ = shell::view(&app);
        app.toast = Some(ToastState { msg: "失败".into(), error: true, id: 2 });
        let _ = shell::view(&app);
        // 扫描进度条
        app.scan_bar = Some(ScanBar { text: "扫描中…".into(), pct: 42.0, cancelling: false });
        app.job = Some(ActiveJob { id: "j1".into(), kind: JobKind::Scan });
        let _ = shell::view(&app);
        app.scan_bar = Some(ScanBar { text: "正在取消任务…".into(), pct: 50.0, cancelling: true });
        let _ = shell::view(&app);

        // 动效中间态：切页遮罩、弹层进场、Toast 进出场都要能正常渲染
        app.tab = Tab::Pending;
        app.toast = Some(ToastState { msg: "已保存".into(), error: false, id: 3 });
        app.motion.start_page();
        app.motion.start_toast();
        app.motion.start_modal();
        let _ = shell::view(&app);
        app.motion.toast_in = None;
        assert!(app.motion.end_toast());
        let _ = shell::view(&app);
        app.motion.clear_toast();
        app.motion.clear_modal();
        let _ = shell::view(&app);
        assert!(app.motion.busy(), "刚设置的页面过渡应仍在播放");
        app.motion.settle();
    }

    #[test]
    fn view_renders_loading_and_error_states() {
        let mut app = blank_app(None);
        let _ = shell::view(&app);
        app.loading = false;
        app.boot_error = Some("读不到配置".into());
        let _ = shell::view(&app);
    }

    #[test]
    fn update_handles_tabs_form_and_confirm() {
        let st = sample_state();
        let mut app = blank_app(Some(st.clone()));
        app.form = SettingsForm::from_config(&st.config);

        let _ = app.update(Message::Tab(Tab::Settings));
        assert_eq!(app.tab, Tab::Settings);
        let _ = app.update(Message::Field(Field::LlmModel, "gpt-4o-mini".into()));
        assert_eq!(app.form.llm_model, "gpt-4o-mini");
        assert!(app.settings_dirty);

        // 切走再回来不应覆盖未保存的修改
        let _ = app.update(Message::Tab(Tab::Pending));
        let _ = app.update(Message::Tab(Tab::Settings));
        assert_eq!(app.form.llm_model, "gpt-4o-mini");
        assert!(app.settings_dirty);

        // 预设回填地址与模型
        let _ = app.update(Message::PresetPicked("DeepSeek（深度求索）".into()));
        assert_eq!(app.form.llm_base_url, "https://api.deepseek.com/v1");
        assert_eq!(app.form.llm_model, "deepseek-chat");
        let _ = app.update(Message::PresetPicked("自定义（自己填下面两项）".into()));
        assert_eq!(app.form.llm_model, "deepseek-chat");

        // 折叠开关
        let _ = app.update(Message::HelpToggle("steam".into()));
        assert!(app.open_helps.contains("steam"));
        let _ = app.update(Message::HelpToggle("steam".into()));
        assert!(!app.open_helps.contains("steam"));
        let _ = app.update(Message::TogglePrompts);
        assert!(app.open_prompts);

        // 确认框
        let _ = app.update(Message::ConfirmOpen(Box::new(ConfirmDialog {
            title: "t".into(),
            body: "b".into(),
            label: "ok".into(),
            danger: false,
            action: ConfirmAction::Quit,
        })));
        assert!(app.confirm.is_some());
        let _ = app.update(Message::ConfirmCancel);
        assert!(app.confirm.is_none());

        // 卡片输入与下拉选择
        let _ = app.update(Message::GroupEdit { appid: 1, value: "新分组".into() });
        assert_eq!(app.group_value(app.find_pending(1).unwrap()), "新分组");
        let _ = app.update(Message::GroupPick { appid: 2, value: "02 | 休闲".into() });
        assert_eq!(app.group_value(app.find_pending(2).unwrap()), "02 | 休闲");

        // 勾选
        let _ = app.update(Message::Picked { mode: Mode::New, appid: 1, checked: true });
        assert!(app.picked.contains(&(Mode::New, 1)));
        let _ = app.update(Message::Picked { mode: Mode::New, appid: 1, checked: false });
        assert!(!app.picked.contains(&(Mode::New, 1)));

        // 总览打开分组详情 / 返回
        let _ = app.update(Message::OvOpenGroup("01 | 动作".into()));
        assert_eq!(app.ov_selected.as_deref(), Some("01 | 动作"));
        let _ = app.update(Message::OvCloseGroup);
        assert!(app.ov_selected.is_none());

        // 封面结果写入缓存
        let _ = app.update(Message::CoversLoaded(vec![(1, Some(vec![9, 8, 7])), (2, None)]));
        assert!(matches!(app.covers.get(&1), Some(crate::covers::Cover::Ready(_))));
        assert!(matches!(app.covers.get(&2), Some(crate::covers::Cover::Failed)));
        let _ = app.update(Message::TallCoversLoaded(vec![(1, Some(vec![6, 5, 4])), (2, None)]));
        assert!(matches!(app.tall_covers.get(&1), Some(crate::covers::Cover::Ready(_))));
        assert!(matches!(app.tall_covers.get(&2), Some(crate::covers::Cover::Failed)));

        // 竖版封面地址与缓存路径：与横版 header 分开，避免互相覆盖
        assert!(crate::covers::tall_url(730).ends_with("/steam/apps/730/library_600x900.jpg"));
        assert_eq!(crate::covers::tall_cache_path(std::path::Path::new("data"), 730), std::path::Path::new("data").join("covers").join("730_tall.jpg"));
        assert_ne!(crate::covers::tall_cache_path(std::path::Path::new("data"), 730), crate::covers::cache_path(std::path::Path::new("data"), 730));

        // 总览折叠与草稿
        let _ = app.update(Message::ExpectToggle("01 | 动作".into()));
        assert!(app.expect_open_of("01 | 动作"));
        let _ = app.update(Message::ExpectEdit { group: "01 | 动作".into(), value: "只收合作".into() });
        let g = &app.state.as_ref().unwrap().overview.as_ref().unwrap().groups[0];
        assert_eq!(app.expect_value(g), "只收合作");
        let _ = app.update(Message::RemovedToggle("01 | 动作".into()));
        assert!(app.open_removed.contains("01 | 动作"));

        // 窗口消息：关闭窗口按钮走退出确认；无窗口句柄时拖拽/缩放等安全返回
        let _ = app.update(Message::MaximizedChanged(true));
        assert!(app.maximized);
        let _ = app.update(Message::WinClose);
        assert!(matches!(app.confirm.as_ref().map(|d| &d.action), Some(ConfirmAction::Quit)));
        let _ = app.update(Message::ConfirmCancel);
        let _ = app.update(Message::WinDrag);
        let _ = app.update(Message::WinMinimize);
        let _ = app.update(Message::WinToggleMax);
        let _ = app.update(Message::WinResize(iced::window::Direction::East));
        let _ = app.update(Message::WinSizeCheck);
        let _ = app.update(Message::WindowReady(None));
        assert!(app.window.is_none());
    }

    fn key_event(key: iced::keyboard::Key, modifiers: iced::keyboard::Modifiers) -> iced::Event {
        iced::Event::Keyboard(iced::keyboard::Event::KeyPressed {
            key: key.clone(),
            modified_key: key,
            physical_key: iced::keyboard::key::Physical::Unidentified(
                iced::keyboard::key::NativeCode::Unidentified,
            ),
            location: iced::keyboard::Location::Standard,
            modifiers,
            text: None,
            repeat: false,
        })
    }

    #[test]
    fn keyboard_shortcuts_map_to_messages() {
        use iced::keyboard::key::Named;
        use iced::keyboard::{Key, Modifiers};

        let win = iced::window::Id::unique();
        let press = |key: Key, modifiers: Modifiers| {
            crate::app::key_message(key_event(key, modifiers), iced::event::Status::Ignored, win)
        };

        // Ctrl+1..5 → 对应页面
        for (i, tab) in Tab::all().into_iter().enumerate() {
            let key = Key::Character(((b'1' + i as u8) as char).to_string().into());
            match press(key, Modifiers::CTRL) {
                Some(Message::Tab(t)) => assert_eq!(t, tab),
                other => panic!("Ctrl+{} 应切到 {:?}，实际 {:?}", i + 1, tab, other),
            }
        }
        // Ctrl+S（含大写 S）→ 保存
        assert!(matches!(press(Key::Character("s".into()), Modifiers::CTRL), Some(Message::ShortcutSave)));
        assert!(matches!(
            press(Key::Character("S".into()), Modifiers::CTRL | Modifiers::SHIFT),
            Some(Message::ShortcutSave)
        ));
        // Esc → 关闭弹层
        assert!(matches!(press(Key::Named(Named::Escape), Modifiers::NONE), Some(Message::ShortcutEsc)));

        // 不带 Ctrl 的数字 / s 不触发快捷键（正常输入文字）
        assert!(press(Key::Character("3".into()), Modifiers::NONE).is_none());
        assert!(press(Key::Character("s".into()), Modifiers::NONE).is_none());
        // Alt+数字、Ctrl+Esc 不触发
        assert!(press(Key::Character("2".into()), Modifiers::ALT).is_none());
        assert!(press(Key::Named(Named::Escape), Modifiers::CTRL).is_none());
        // 其它键放行
        assert!(press(Key::Named(Named::Enter), Modifiers::NONE).is_none());
        assert!(press(Key::Character("a".into()), Modifiers::CTRL).is_none());
    }

    #[test]
    fn escape_and_ctrl_s_on_update() {
        let st = sample_state();
        let mut app = blank_app(Some(st.clone()));
        app.form = SettingsForm::from_config(&st.config);

        // 确认框：打开带进场时间戳，Esc 关闭并清除
        let _ = app.update(Message::ConfirmOpen(Box::new(ConfirmDialog {
            title: "t".into(),
            body: "b".into(),
            label: "ok".into(),
            danger: false,
            action: ConfirmAction::Quit,
        })));
        assert!(app.confirm.is_some());
        assert!(app.motion.modal_t0.is_some());
        let _ = app.update(Message::ShortcutEsc);
        assert!(app.confirm.is_none());
        assert!(app.motion.modal_t0.is_none());

        // 总览详情：进入触发页面过渡，Esc 返回列表
        app.tab = Tab::Overview;
        let _ = app.update(Message::OvOpenGroup("01 | 动作".into()));
        assert_eq!(app.ov_selected.as_deref(), Some("01 | 动作"));
        assert!(app.motion.page_t0.is_some());
        let _ = app.update(Message::ShortcutEsc);
        assert!(app.ov_selected.is_none());

        // Steam 提示弹层：Esc 等同取消
        app.modal_wanted = true;
        app.motion.start_modal();
        let _ = app.update(Message::ShortcutEsc);
        assert!(!app.modal_wanted);
        assert!(app.motion.modal_t0.is_none());

        // 展开的提示词区域：Esc 收起
        app.open_prompts = true;
        let _ = app.update(Message::ShortcutEsc);
        assert!(!app.open_prompts);

        // Ctrl+S：设置页保存设置，自动分组页在规则有改动时保存规则，其它页忽略
        app.tab = Tab::Settings;
        let _ = app.update(Message::ShortcutSave);
        assert!(app.saving_settings, "设置页 Ctrl+S 应触发保存设置");
        app.saving_settings = false;
        app.tab = Tab::Auto;
        app.rules_dirty = false;
        let _ = app.update(Message::ShortcutSave);
        assert!(!app.saving_rules, "规则未修改时不应触发保存");
        app.rules_dirty = true;
        let _ = app.update(Message::ShortcutSave);
        assert!(app.saving_rules, "自动分组页 Ctrl+S 应保存规则");
        app.saving_rules = false;
        app.tab = Tab::Pending;
        let _ = app.update(Message::ShortcutSave);
        assert!(!app.saving_settings && !app.saving_rules);

        // 切页触发页面过渡
        let _ = app.update(Message::Tab(Tab::History));
        assert!(app.motion.page_t0.is_some());
    }

    #[test]
    fn profiles_hover_reveal_history_and_anchors() {
        let mut app = blank_app(Some(sample_state()));
        app.tab = Tab::Settings;

        // 保存方案：名称为空时自动生成
        app.form.llm_base_url = "https://api.deepseek.com/v1".into();
        app.form.llm_model = "deepseek-chat".into();
        app.form.llm_api_key = "sk-abc".into();
        let _ = app.update(Message::ProfileSaveNew);
        assert_eq!(app.llm_profiles.len(), 1);
        assert_eq!(app.llm_profiles[0].name, "DeepSeek · deepseek-chat");
        assert_eq!(app.active_profile(), Some(0));
        assert!(app.profile_toast.is_some());

        // 命名保存；改模型后与已存方案不再匹配
        let _ = app.update(Message::ProfileNameEdit("主力".into()));
        app.form.llm_model = "deepseek-reasoner".into();
        assert_eq!(app.active_profile(), None);
        let _ = app.update(Message::ProfileSaveNew);
        assert_eq!(app.llm_profiles.len(), 2);
        assert_eq!(app.llm_profiles[1].name, "主力");
        assert_eq!(app.profile_name, "", "保存后应清空名称输入框");

        // 切换方案：填回表单、标脏并提示
        app.settings_dirty = false;
        let _ = app.update(Message::ProfileApply(0));
        assert_eq!(app.form.llm_model, "deepseek-chat");
        assert_eq!(app.form.llm_api_key, "sk-abc");
        assert!(app.settings_dirty);
        assert_eq!(app.active_profile(), Some(0));

        // 删除方案
        let _ = app.update(Message::ProfileDelete(0));
        assert_eq!(app.llm_profiles.len(), 1);
        assert_eq!(app.llm_profiles[0].name, "主力");

        // 密钥显示 / 隐藏
        assert!(!app.is_revealed("llm"));
        let _ = app.update(Message::RevealToggle("llm".into()));
        assert!(app.is_revealed("llm"));
        let _ = app.update(Message::RevealToggle("llm".into()));
        assert!(!app.is_revealed("llm"));

        // 锚点导航：点击立即高亮，查询结果回填也更新高亮
        let _ = app.update(Message::AnchorJump(3));
        assert_eq!(app.settings_anchor, Some(3));
        let _ = app.update(Message::AnchorScrolled(5, Some(420.0)));
        assert_eq!(app.settings_anchor, Some(5));

        // 历史折叠开关
        assert!(!app.history_all);
        let _ = app.update(Message::HistoryToggleAll);
        assert!(app.history_all);

        // 卡片悬停与总览封面悬停（悬停期间需要帧心跳）
        let _ = app.update(Message::CardHover { appid: 7, hovered: true });
        assert_eq!(app.hover_card, Some(7));
        let _ = app.update(Message::CardHover { appid: 8, hovered: false });
        assert_eq!(app.hover_card, Some(7), "其它卡片的退出不影响当前悬停");
        let _ = app.update(Message::TileHover { name: "01 | 动作".into(), hovered: true });
        assert!(app.tile_hover.is_some());
        assert!(app.needs_frame_tick());
        let _ = app.update(Message::TileHover { name: "01 | 动作".into(), hovered: false });
        assert!(app.tile_hover.is_none());
        let _ = app.update(Message::CardHover { appid: 7, hovered: false });
        assert!(app.hover_card.is_none());

        // 切页：记录旧页签并启动侧边栏指示条过渡
        let _ = app.update(Message::Tab(Tab::Overview));
        assert_eq!(app.prev_tab, Some(Tab::Settings));
        assert!(app.motion.sidebar_running());
        assert!(app.tile_hover.is_none() && app.hover_card.is_none());
    }

    #[test]
    fn toast_enters_plays_out_and_is_removed() {
        let mut app = blank_app(Some(sample_state()));
        // 读取失败会弹错误 Toast，同时开始进场动画
        let _ = app.update(Message::Booted(Err(crate::api::UiError::new("X", "读不到配置"))));
        let id = app.toast.as_ref().expect("应出现错误 Toast").id;
        assert!(app.toast.as_ref().unwrap().error);
        assert!(app.motion.toast_in.is_some(), "新 Toast 应先播进场动画");

        // 非当前 Toast 的到期消息不影响当前 Toast
        let _ = app.update(Message::ToastExpired(id + 1));
        assert!(app.toast.is_some());
        assert!(app.motion.toast_out.is_none());

        // 到期后不立刻移除，先进入退场动画
        let _ = app.update(Message::ToastExpired(id));
        assert!(app.toast.is_some(), "到期应先播退场动画");
        assert!(app.motion.toast_out.is_some());
        let _ = app.update(Message::ToastExpired(id));
        assert!(app.motion.toast_out.is_some());

        // 退场结束才真正移除
        let _ = app.update(Message::ToastGone(id));
        assert!(app.toast.is_none());
        assert!(app.motion.toast_out.is_none());
        assert!(app.motion.toast_in.is_none());

        // 迟到的 ToastGone 不会误删新 Toast
        let _ = app.update(Message::Booted(Err(crate::api::UiError::new("X", "又失败了"))));
        let new_id = app.toast.as_ref().unwrap().id;
        assert_ne!(new_id, id);
        let _ = app.update(Message::ToastGone(id));
        assert!(app.toast.is_some());
    }
}
