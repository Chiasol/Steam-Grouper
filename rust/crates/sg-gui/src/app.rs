//! 应用状态、消息与更新逻辑（Elm 架构）。

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::time::Duration;

use iced::widget::{combo_box, text_editor};
use iced::{clipboard, window, Task};
use serde_json::{json, Value};

use crate::api::{self, CallOk, UiError};
use crate::covers::{self, Cover, CoverMap};
use crate::fmt;
use crate::model::*;
use crate::motion::{self, Motion};
use crate::theme;
use sg_core::prompts::{DEFAULT_SYSTEM_PROMPT, DEFAULT_USER_TEMPLATE};

#[derive(Debug, Clone)]
pub struct ActiveJob {
    pub id: String,
    pub kind: JobKind,
}

#[derive(Debug, Clone)]
pub struct ScanBar {
    pub text: String,
    pub pct: f32,
    pub cancelling: bool,
}

#[derive(Debug, Clone)]
pub struct ConfirmDialog {
    pub title: String,
    pub body: String,
    pub label: String,
    pub danger: bool,
    pub action: ConfirmAction,
}

#[derive(Debug, Clone)]
pub enum ConfirmAction {
    ScanForce,
    ExampleRules,
    Apply(Value),
    RegroupApply(String),
    RegroupDiscard,
    Undo(String),
    Restore(String),
    Reset(String),
    ImportSettings(Value),
    Quit,
}

#[allow(dead_code)]
#[derive(Debug, Clone)]
pub enum SimpleKind {
    Regen(i64),
    Ack(i64),
    Ignore(i64, String),
    Unignore(i64, String),
    Apply,
    SaveRules,
    SaveSettings,
    ImportSettings,
    RegroupApply,
    RegroupDiscard,
    Undo(String),
    Restore(String),
    Reset(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Field {
    SteamId64,
    SteamApiKey,
    LeveldbUser,
    NetworkProxy,
    LlmBaseUrl,
    LlmModel,
    LlmApiKey,
    ScanGrouped,
    ScanBatch,
    ScanMeta,
    IgnoreCollections,
    FamilyToken,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EditorField {
    ExtraRules,
    SystemPrompt,
    UserTemplate,
}

#[derive(Debug, Clone)]
pub struct TestDone {
    pub value: Value,
    pub network: Option<NetworkInfo>,
}

#[allow(dead_code)]
#[derive(Debug, Clone)]
pub enum Message {
    Booted(Result<StateData, UiError>),
    BootRetry,
    Reloaded(Result<StateData, UiError>),
    Tick,
    SteamStatus(bool),
    Tab(Tab),
    Scan(bool),
    CancelJob,
    JobStarted { kind: JobKind, key: Option<String>, result: Result<String, UiError> },
    SimpleDone(SimpleKind, Result<CallOk, UiError>),
    ExportDone(Result<bool, UiError>),
    ImportFilePicked(Result<Option<Value>, UiError>),
    SteamTested(Box<TestDone>),
    FamilyTested(Value),
    LlmTested(Value),
    // 待处理
    Picked { mode: Mode, appid: i64, checked: bool },
    GroupEdit { appid: i64, value: String },
    GroupPick { appid: i64, value: String },
    ApplyOne { appid: i64 },
    ApplyAll(Mode),
    ApplyPicked(Mode),
    ArchiveKeeps,
    Regen(i64),
    Ack(i64),
    Ignore(i64),
    Unignore(i64),
    // 总览
    ExpectEdit { group: String, value: String },
    ExpectToggle(String),
    RemovedToggle(String),
    OvDescribe(String),
    OvAnalyze(String),
    OvCopyName(String),
    OvCopyPlan(String),
    OvOpenGroup(String),
    OvCloseGroup,
    CoversLoaded(Vec<(i64, Option<Vec<u8>>)>),
    /// 竖版封面（总览卡片 / 详情大图，2:3）下载完成。
    TallCoversLoaded(Vec<(i64, Option<Vec<u8>>)>),
    // 自动分组
    RulesEdited(text_editor::Action),
    SaveRules,
    ExampleRules,
    RegroupGenerate,
    PlanGroupToggle(String),
    PlanExpandAll,
    PlanCollapseAll,
    PlanRulesToggle,
    PlanDiscard,
    PlanApply,
    // 记录与备份
    UndoApply(String),
    RestoreBackup(String),
    // 设置
    Field(Field, String),
    EditorFieldChanged(EditorField, text_editor::Action),
    PresetPicked(String),
    SaveSettings,
    TestSteam,
    TestLlm,
    TestFamily,
    RestorePrompts,
    ExportSettings,
    ImportSettings,
    ResetRequested(String),
    TogglePrompts,
    UseDetected,
    // 通用
    ConfirmOpen(Box<ConfirmDialog>),
    ConfirmCancel,
    ConfirmAccept,
    ToastExpired(u64),
    ToastGone(u64),
    ModalRecheck,
    ModalClose,
    HelpToggle(String),
    // 动效心跳与快捷键
    AnimTick,
    ShortcutSave,
    ShortcutEsc,
    // 微交互与动效状态
    TileHover { name: String, hovered: bool },
    CardHover { appid: i64, hovered: bool },
    HistoryToggleAll,
    // 设置页：锚点导航 / 密钥显示 / AI 配置方案
    AnchorJump(usize),
    AnchorScrolled(usize, Option<f32>),
    RevealToggle(String),
    ProfileNameEdit(String),
    ProfileSaveNew,
    ProfileApply(usize),
    ProfileDelete(usize),
    ProfilesSaved(Result<(), UiError>),
    WinSize(iced::Size),
    // 窗口（沉浸式标题栏 / 边框 / 亚克力）
    WindowReady(Option<window::Id>),
    WindowHandle(u64),
    WinDrag,
    WinMinimize,
    WinToggleMax,
    WinClose,
    WinResize(window::Direction),
    WinSizeCheck,
    MaximizedChanged(bool),
}

pub struct App {
    pub dir: PathBuf,
    pub loading: bool,
    pub boot_error: Option<String>,
    pub state: Option<StateData>,
    pub tab: Tab,
    /// 上一次的页签（切页时用于侧边栏指示条在旧项收缩、新项展开）。
    pub prev_tab: Option<Tab>,
    /// 交互动效状态（切页过渡、弹层与 Toast 动画的起始时刻）。
    pub motion: Motion,
    /// 当前悬停的总览分组卡片名（封面放大 + 成员封面轮播）。
    pub tile_hover: Option<String>,
    /// 当前悬停的待处理卡片 appid（描边提亮）。
    pub hover_card: Option<i64>,
    /// 已保存的 AI 配置方案（多套服务商配置，一键切换）。
    pub llm_profiles: Vec<LlmProfile>,
    /// 「保存为方案」输入框里的名称。
    pub profile_name: String,
    /// 切换方案并保存后，用来说明切换了哪套方案的一次性文案。
    pub profile_toast: Option<String>,
    /// 处于「显示」状态的敏感输入框（"steam" / "llm" / "family"）。
    pub revealed: HashSet<String>,
    /// 设置页锚点导航当前选中的节号（1..=7）。
    pub settings_anchor: Option<usize>,
    /// 记录页「扫描历史」是否展开全部（默认只显示最近 5 条）。
    pub history_all: bool,
    /// 窗口当前逻辑尺寸（宽, 高），由 resize 事件更新。
    pub win_size: Option<(f32, f32)>,
    pub toast: Option<ToastState>,
    pub toast_seq: u64,
    pub confirm: Option<ConfirmDialog>,
    pub covers: CoverMap,
    /// 竖版封面（library_600x900，2:3）：供分组总览卡片与详情大图使用。
    pub tall_covers: CoverMap,
    pub ov_selected: Option<String>,
    pub window: Option<window::Id>,
    pub maximized: bool,

    pub job: Option<ActiveJob>,
    pub scan_bar: Option<ScanBar>,
    pub last_force: bool,
    pub modal_wanted: bool,
    pub modal_status: (bool, String),

    pub picked: HashSet<(Mode, i64)>,
    pub group_edits: HashMap<i64, String>,
    pub regen_busy: HashSet<i64>,

    pub expect_drafts: HashMap<String, String>,
    pub expect_open: HashMap<String, bool>,
    pub open_removed: HashSet<String>,
    pub overview_busy: Option<String>,

    pub rules_editor: text_editor::Content,
    pub rules_dirty: bool,
    pub rules_note: Option<String>,
    pub open_plan_groups: HashSet<String>,
    pub plan_rules_open: bool,
    pub open_helps: HashSet<String>,

    pub form: SettingsForm,
    pub settings_dirty: bool,
    pub saving_settings: bool,
    pub saving_rules: bool,
    pub steam_test: TestState,
    pub llm_test: TestState,
    pub family_test: TestState,
    pub net_info_override: Option<NetworkInfo>,
    pub open_prompts: bool,
    pub llm_extra_editor: text_editor::Content,
    pub llm_system_editor: text_editor::Content,
    pub llm_user_editor: text_editor::Content,
    pub busy_apply: bool,
    /// 待处理卡片「建议分组」组合框的可选分组（已有分组 + AI 建议的新分组）。
    /// 仅作为未命中卡片时的兜底状态。
    pub group_combo: combo_box::State<String>,
    /// 每张待处理卡片各自的组合框状态，避免一张卡片的筛选文字影响另一张。
    pub group_combos: HashMap<i64, combo_box::State<String>>,
    /// 上次构建组合框时的分组选项；变化时才重建各卡片状态。
    pub group_opts: Vec<String>,

    pub tick: u64,
}

/// 全局快捷键：
/// - `Ctrl+1`…`Ctrl+5`：切换到对应页面（待处理 / 分组总览 / 自动分组 / 记录与备份 / 设置）
/// - `Ctrl+S`：保存当前页可保存的内容（设置页保存设置，自动分组页保存规则）
/// - `Esc`：关闭确认框 / Steam 提示，或从总览分组详情返回列表
///
/// 文字输入框聚焦时也不影响：带 Ctrl 的组合键不会产生文字输入，Esc 只在弹层或子页打开时生效。
pub(crate) fn key_message(event: iced::Event, _status: iced::event::Status, _window: window::Id) -> Option<Message> {
    use iced::keyboard::{key::Named, Event as KbEvent, Key};

    let iced::Event::Keyboard(KbEvent::KeyPressed { key, modifiers, .. }) = event else {
        return None;
    };
    if modifiers.command() && !modifiers.alt() {
        if let Key::Character(c) = &key {
            let bytes = c.as_bytes();
            if bytes.len() == 1 {
                let ch = bytes[0].to_ascii_lowercase();
                if (b'1'..=b'5').contains(&ch) {
                    return Some(Message::Tab(Tab::all()[(ch - b'1') as usize]));
                }
                if ch == b's' {
                    return Some(Message::ShortcutSave);
                }
            }
        }
    } else if key == Key::Named(Named::Escape) && modifiers.is_empty() {
        return Some(Message::ShortcutEsc);
    }
    None
}

impl App {
    pub fn new() -> (Self, Task<Message>) {
        let dir = sg_core::app::data_dir();
        let _ = std::fs::create_dir_all(&dir);
        let form = SettingsForm::from_config(&sg_core::config::Config::default());
        let llm_profiles = api::load_llm_profiles(&dir);
        let app = App {
            dir: dir.clone(),
            loading: true,
            boot_error: None,
            state: None,
            tab: Tab::Pending,
            prev_tab: None,
            motion: Motion::default(),
            tile_hover: None,
            hover_card: None,
            llm_profiles,
            profile_name: String::new(),
            profile_toast: None,
            revealed: HashSet::new(),
            settings_anchor: None,
            history_all: false,
            win_size: None,
            toast: None,
            toast_seq: 0,
            confirm: None,
            covers: HashMap::new(),
            tall_covers: HashMap::new(),
            ov_selected: None,
            window: None,
            maximized: false,
            job: None,
            scan_bar: None,
            last_force: false,
            modal_wanted: false,
            modal_status: (false, "正在检测 Steam 状态…".into()),
            picked: HashSet::new(),
            group_edits: HashMap::new(),
            regen_busy: HashSet::new(),
            expect_drafts: HashMap::new(),
            expect_open: HashMap::new(),
            open_removed: HashSet::new(),
            overview_busy: None,
            rules_editor: text_editor::Content::new(),
            rules_dirty: false,
            rules_note: None,
            open_plan_groups: HashSet::new(),
            plan_rules_open: false,
            open_helps: HashSet::new(),
            form,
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
            group_combo: combo_box::State::new(Vec::new()),
            group_combos: HashMap::new(),
            group_opts: Vec::new(),
            tick: 0,
        };
        let task = Task::perform(
            async move {
                let d = dir.clone();
                tokio::task::spawn_blocking(move || api::boot(d))
                    .await
                    .map_err(|e| UiError::new("TASK", format!("启动失败：{}", e)))?
            },
            Message::Booted,
        );
        let win_task = iced::window::latest().map(Message::WindowReady);
        (app, Task::batch(vec![task, win_task]))
    }

    pub fn subscription(&self) -> iced::Subscription<Message> {
        let mut subs = vec![
            iced::time::every(Duration::from_millis(700)).map(|_| Message::Tick),
            iced::window::resize_events().map(|(_id, size)| Message::WinSize(size)),
        ];
        // 有动画 / 骨架屏 / 悬停封面轮播在进行时才订阅约 60fps 的心跳；静止后自动退订
        if self.needs_frame_tick() {
            subs.push(iced::time::every(motion::FRAME).map(|_| Message::AnimTick));
        }
        if self.state.is_some() {
            subs.push(iced::event::listen_with(key_message));
        }
        iced::Subscription::batch(subs)
    }

    /// 是否需要 16ms 帧心跳：交互动效、骨架屏呼吸脉冲、总览封面悬停轮播。
    pub fn needs_frame_tick(&self) -> bool {
        self.motion.busy() || self.skeleton_active() || self.tile_hover.is_some()
    }

    /// 是否有骨架屏正在显示（加载中、扫描、生成分组方案、总览描述 / 分析）。
    pub fn skeleton_active(&self) -> bool {
        self.loading
            || matches!(&self.job, Some(j) if matches!(j.kind, JobKind::Scan | JobKind::Regroup))
            || self.overview_busy.is_some()
    }

    pub fn theme(&self) -> iced::Theme {
        theme::app_theme()
    }

    /* ---------------- 小工具 ---------------- */

    /// 打开确认框，并触发弹层进场动画。
    fn open_confirm(&mut self, dialog: ConfirmDialog) {
        self.motion.start_modal();
        self.confirm = Some(dialog);
    }

    /// Esc：依次关闭确认框 / Steam 弹层 / 总览详情 / 展开的提示词编辑区。
    fn on_escape(&mut self) -> Task<Message> {
        if self.confirm.is_some() {
            self.confirm = None;
            self.motion.clear_modal();
            return Task::none();
        }
        if self.modal_wanted {
            self.modal_wanted = false;
            self.motion.clear_modal();
            return Task::none();
        }
        if self.tab == Tab::Overview && self.ov_selected.is_some() {
            return self.update(Message::OvCloseGroup);
        }
        if self.open_prompts {
            self.open_prompts = false;
        }
        Task::none()
    }

    fn toast(&mut self, msg: impl Into<String>, error: bool) -> Task<Message> {
        self.toast_seq += 1;
        let id = self.toast_seq;
        self.toast = Some(ToastState { msg: msg.into(), error, id });
        self.motion.start_toast();
        let ms = if error { 5200 } else { 2600 };
        Task::perform(
            async move { tokio::time::sleep(Duration::from_millis(ms)).await },
            move |_| Message::ToastExpired(id),
        )
    }

    fn reload_task(&self) -> Task<Message> {
        let dir = self.dir.clone();
        Task::perform(
            async move {
                tokio::task::spawn_blocking(move || api::load_state_sync(&dir))
                    .await
                    .map_err(|e| UiError::new("TASK", format!("刷新状态失败：{}", e)))?
            },
            Message::Reloaded,
        )
    }

    fn fill_form(&mut self, st: &StateData) {
        self.form = SettingsForm::from_config(&st.config);
        self.llm_extra_editor = text_editor::Content::with_text(&self.form.llm_extra_rules);
        self.llm_system_editor = text_editor::Content::with_text(&self.form.llm_system_prompt);
        self.llm_user_editor = text_editor::Content::with_text(&self.form.llm_user_prompt_template);
        self.settings_dirty = false;
        self.net_info_override = None;
    }

    pub fn set_state(&mut self, st: StateData, force_form: bool) {
        let mut valid: HashSet<(Mode, i64)> = HashSet::new();
        for it in &st.pending_new {
            valid.insert((Mode::New, it.appid));
        }
        for it in &st.pending_grouped {
            valid.insert((Mode::Grouped, it.appid));
        }
        self.picked.retain(|k| valid.contains(k));
        self.group_edits.clear();
        self.regen_busy.retain(|id| valid.iter().any(|(_, a)| a == id));

        if let Some(ov) = &st.overview {
            let names: HashSet<&str> = ov.groups.iter().map(|g| g.name.as_str()).collect();
            self.expect_drafts.retain(|k, _| names.contains(k.as_str()));
            self.expect_open.retain(|k, _| names.contains(k.as_str()));
            self.open_removed.retain(|k| names.contains(k.as_str()));
            if self.ov_selected.as_deref().map(|n| !names.contains(n)).unwrap_or(false) {
                self.ov_selected = None;
            }
        } else {
            self.expect_drafts.clear();
            self.expect_open.clear();
            self.open_removed.clear();
            self.ov_selected = None;
        }

        if !self.rules_dirty {
            let saved = st.config.regroup.rules.clone();
            if self.rules_editor.text() != saved {
                self.rules_editor = text_editor::Content::with_text(&saved);
            }
        }

        let plan_names: HashSet<String> = st
            .regroup_plan
            .as_ref()
            .map(|p| p.groups.iter().map(|g| g.name.clone()).collect())
            .unwrap_or_default();
        self.open_plan_groups.retain(|n| plan_names.contains(n));

        if force_form || !self.settings_dirty {
            self.fill_form(&st);
        }
        let opts = group_options(&st);
        if self.group_opts != opts {
            self.group_opts = opts.clone();
            self.group_combo = combo_box::State::new(opts.clone());
            self.group_combos.clear();
        }
        let ids: HashSet<i64> = valid.iter().map(|(_, id)| *id).collect();
        self.group_combos.retain(|id, _| ids.contains(id));
        for id in ids {
            self.group_combos
                .entry(id)
                .or_insert_with(|| combo_box::State::new(opts.clone()));
        }
        self.state = Some(st);
        self.loading = false;
    }

    /// 收集当前界面可能要显示封面的游戏，缺失的发起下载（磁盘已有则直接使用）。
    fn ensure_covers(&mut self) -> Task<Message> {
        let Some(st) = &self.state else { return Task::none() };
        let mut ids: Vec<i64> = Vec::new();
        for it in st.pending_new.iter().chain(st.pending_grouped.iter()) {
            ids.push(it.appid);
        }
        if let Some(ov) = &st.overview {
            for g in &ov.groups {
                for x in &g.games {
                    ids.push(x.appid);
                }
                if let Some(a) = &g.analysis {
                    for m in a.moves.iter() {
                        ids.push(m.appid);
                    }
                    for m in a.adds.iter().chain(a.skips.iter()) {
                        ids.push(m.appid);
                    }
                }
            }
            for x in &ov.ungrouped {
                ids.push(x.appid);
            }
        }
        if let Some(p) = &st.regroup_plan {
            for g in &p.groups {
                for m in &g.members {
                    ids.push(m.appid);
                }
            }
        }
        // 总览的竖版封面（卡片与详情大图）：只需要分组内的成员游戏
        let mut tall_ids: Vec<i64> = Vec::new();
        if let Some(ov) = &st.overview {
            for g in &ov.groups {
                for x in &g.games {
                    tall_ids.push(x.appid);
                }
            }
        }
        let head_task = self.fetch_covers(ids, false);
        let tall_task = self.fetch_covers(tall_ids, true);
        Task::batch(vec![head_task, tall_task])
    }

    /// 按封面类型（横版 header / 竖版 library）加载缺失的封面：磁盘已有直接使用，否则发起下载。
    fn fetch_covers(&mut self, ids: Vec<i64>, tall: bool) -> Task<Message> {
        let mut seen: HashSet<i64> = HashSet::new();
        let mut todo: Vec<i64> = Vec::new();
        for id in ids {
            let map = if tall { &mut self.tall_covers } else { &mut self.covers };
            if !seen.insert(id) || map.contains_key(&id) {
                continue;
            }
            let cached = if tall {
                covers::cached_tall_handle(&self.dir, id)
            } else {
                covers::cached_handle(&self.dir, id)
            };
            match cached {
                Some(h) => {
                    map.insert(id, Cover::Ready(h));
                }
                None => {
                    map.insert(id, Cover::Loading);
                    todo.push(id);
                }
            }
        }
        if todo.is_empty() {
            return Task::none();
        }
        if tall {
            covers::tall_download_tasks(self.dir.clone(), todo)
        } else {
            covers::download_tasks(self.dir.clone(), todo)
        }
    }

    fn switch_tab(&mut self, tab: Tab) {
        if self.tab != tab {
            self.prev_tab = Some(self.tab);
            self.motion.start_sidebar();
            self.motion.start_page();
            self.tile_hover = None;
            self.hover_card = None;
        }
        self.tab = tab;
        if tab == Tab::Settings && !self.settings_dirty {
            if let Some(st) = self.state.clone() {
                self.fill_form(&st);
            }
        }
    }

    /// 当前悬停在总览分组卡片上已持续的毫秒数。
    pub fn tile_hover_ms(&self) -> f32 {
        self.motion.hover_elapsed_ms()
    }

    /// 当前表单的 LLM 配置是否与某套已保存方案一致（返回其下标）。
    pub fn active_profile(&self) -> Option<usize> {
        self.llm_profiles
            .iter()
            .position(|p| p.matches(&self.form.llm_base_url, &self.form.llm_model, &self.form.llm_api_key))
    }

    /// 敏感输入框是否处于「显示」状态。
    pub fn is_revealed(&self, key: &str) -> bool {
        self.revealed.contains(key)
    }

    /* ---------------- 更新 ---------------- */

    pub fn update(&mut self, message: Message) -> Task<Message> {
        match message {
            Message::WindowReady(id) => {
                self.window = id;
                match id {
                    Some(id) => Task::batch(vec![
                        iced::window::raw_id::<Message>(id).map(Message::WindowHandle),
                        iced::window::size(id).map(Message::WinSize),
                    ]),
                    None => Task::none(),
                }
            }
            Message::WinSize(size) => {
                self.win_size = Some((size.width, size.height));
                match self.window {
                    Some(id) => iced::window::is_maximized(id).map(Message::MaximizedChanged),
                    None => Task::none(),
                }
            }
            Message::WindowHandle(hwnd) => {
                crate::platform::apply_window_effects(hwnd);
                Task::none()
            }
            Message::WinDrag => match self.window {
                Some(id) => iced::window::drag::<Message>(id),
                None => Task::none(),
            },
            Message::WinMinimize => match self.window {
                Some(id) => iced::window::minimize::<Message>(id, true),
                None => Task::none(),
            },
            Message::WinToggleMax => match self.window {
                Some(id) => Task::batch(vec![
                    iced::window::toggle_maximize::<Message>(id),
                    iced::window::is_maximized(id).map(Message::MaximizedChanged),
                ]),
                None => Task::none(),
            },
            Message::WinClose => {
                self.open_confirm(ConfirmDialog {
                    title: "退出 Steam 分组 AI 助手？".into(),
                    body: "退出后窗口会关闭；还没保存的设置修改不会保留。下次重新运行程序即可再次打开。".into(),
                    label: "退出程序".into(),
                    danger: false,
                    action: ConfirmAction::Quit,
                });
                Task::none()
            }
            Message::WinResize(dir) => match self.window {
                Some(id) => iced::window::drag_resize::<Message>(id, dir),
                None => Task::none(),
            },
            Message::WinSizeCheck => match self.window {
                Some(id) => iced::window::is_maximized(id).map(Message::MaximizedChanged),
                None => Task::none(),
            },
            Message::MaximizedChanged(v) => {
                self.maximized = v;
                Task::none()
            }
            Message::Booted(result) => match result {
                Ok(st) => {
                    self.boot_error = None;
                    self.set_state(st, true);
                    self.sync_rules_from_state();
                    self.motion.start_page();
                    self.ensure_covers()
                }
                Err(e) => {
                    self.loading = false;
                    self.boot_error = Some(e.message);
                    self.toast(format!("读取状态失败：{}", self.boot_error.clone().unwrap_or_default()), true)
                }
            },
            Message::BootRetry => {
                self.loading = true;
                self.boot_error = None;
                let dir = self.dir.clone();
                Task::perform(
                    async move {
                        tokio::task::spawn_blocking(move || api::boot(dir))
                            .await
                            .map_err(|e| UiError::new("TASK", format!("启动失败：{}", e)))?
                    },
                    Message::Booted,
                )
            }
            Message::Reloaded(result) => match result {
                Ok(st) => {
                    self.set_state(st, false);
                    self.ensure_covers()
                }
                Err(e) => self.toast(e.message, true),
            },
            Message::CoversLoaded(list) => {
                for (appid, bytes) in list {
                    match bytes {
                        Some(b) if !b.is_empty() => {
                            self.covers.insert(appid, Cover::Ready(iced::widget::image::Handle::from_bytes(b)));
                        }
                        _ => {
                            self.covers.insert(appid, Cover::Failed);
                        }
                    }
                }
                Task::none()
            }
            Message::TallCoversLoaded(list) => {
                for (appid, bytes) in list {
                    match bytes {
                        Some(b) if !b.is_empty() => {
                            self.tall_covers
                                .insert(appid, Cover::Ready(iced::widget::image::Handle::from_bytes(b)));
                        }
                        _ => {
                            self.tall_covers.insert(appid, Cover::Failed);
                        }
                    }
                }
                Task::none()
            }
            Message::OvOpenGroup(name) => {
                self.ov_selected = Some(name);
                self.motion.start_page();
                self.tile_hover = None;
                self.motion.end_hover();
                crate::shell::scroll_top(Tab::Overview)
            }
            Message::OvCloseGroup => {
                self.ov_selected = None;
                self.motion.start_page();
                crate::shell::scroll_top(Tab::Overview)
            }
            Message::Tick => self.on_tick(),
            Message::SteamStatus(running) => self.on_steam_status(running),
            Message::Tab(t) => {
                let changed = self.tab != t;
                self.switch_tab(t);
                let task = self.ensure_covers();
                if changed {
                    // 切页回到顶部：各页共用同一个滚动区，不重置会把上一页的滚动偏移带过来
                    Task::batch(vec![task, crate::shell::scroll_top(t)])
                } else {
                    task
                }
            }
            Message::Scan(_) => {
                if self.job.is_some() {
                    return Task::none();
                }
                self.do_scan(false)
            }
            Message::CancelJob => self.on_cancel_job(),
            Message::JobStarted { kind, key, result } => self.on_job_started(kind, key, result),
            Message::SimpleDone(kind, result) => self.on_simple_done(kind, result),
            Message::ExportDone(result) => match result {
                Ok(true) => self.toast("设置已导出（不含密钥、SteamID64 等个人信息）", false),
                Ok(false) => Task::none(),
                Err(e) => self.toast(e.message, true),
            },
            Message::ImportFilePicked(result) => match result {
                Ok(Some(payload)) => {
                    self.open_confirm(ConfirmDialog {
                        title: "导入设置？".into(),
                        body: "• 会按文件覆盖引擎、模型地址与参数、扫描 / 规则等非密钥设置\n\
                               • 文件里没有密钥、SteamID64、家庭库令牌（或为空）时，保留当前已填的值\n\
                               • 不会改动本地 Steam 分组与记录"
                            .into(),
                        label: "导入设置".into(),
                        danger: false,
                        action: ConfirmAction::ImportSettings(payload),
                    });
                    Task::none()
                }
                Ok(None) => Task::none(),
                Err(e) => {
                    if e.code == "BAD_JSON" {
                        self.toast("文件不是有效的 JSON，无法导入", true)
                    } else {
                        self.toast(e.message, true)
                    }
                }
            },
            Message::SteamTested(done) => {
                if let Some(net) = &done.network {
                    self.net_info_override = Some(net.clone());
                }
                self.steam_test = test_state(&done.value);
                Task::none()
            }
            Message::FamilyTested(v) => {
                self.family_test = test_state(&v);
                Task::none()
            }
            Message::LlmTested(v) => {
                self.llm_test = test_state(&v);
                Task::none()
            }
            Message::Picked { mode, appid, checked } => {
                if checked {
                    self.picked.insert((mode, appid));
                } else {
                    self.picked.remove(&(mode, appid));
                }
                Task::none()
            }
            Message::GroupEdit { appid, value } => {
                self.group_edits.insert(appid, value);
                Task::none()
            }
            Message::GroupPick { appid, value } => {
                self.group_edits.insert(appid, value);
                Task::none()
            }
            Message::ApplyOne { appid } => self.apply_one(appid),
            Message::ApplyAll(mode) => self.request_apply_all(mode),
            Message::ApplyPicked(mode) => self.request_apply_picked(mode),
            Message::ArchiveKeeps => self.request_archive_keeps(),
            Message::Regen(appid) => self.do_regen(appid),
            Message::Ack(appid) => self.simple_task(SimpleKind::Ack(appid), api::ack(appid)),
            Message::Ignore(appid) => {
                let name = self
                    .find_pending(appid)
                    .map(|it| it.name.clone())
                    .unwrap_or_else(|| appid.to_string());
                self.simple_task(SimpleKind::Ignore(appid, name), api::ignore(appid))
            }
            Message::Unignore(appid) => {
                let name = self
                    .state
                    .as_ref()
                    .and_then(|s| s.ignored_games.iter().find(|g| g.appid == appid))
                    .map(|g| g.name.clone())
                    .unwrap_or_else(|| appid.to_string());
                self.simple_task(SimpleKind::Unignore(appid, name), api::unignore(appid))
            }
            Message::ExpectEdit { group, value } => {
                self.expect_drafts.insert(group, value);
                Task::none()
            }
            Message::ExpectToggle(group) => {
                let open = self.expect_open_of(&group);
                self.expect_open.insert(group, !open);
                Task::none()
            }
            Message::RemovedToggle(group) => {
                if !self.open_removed.remove(&group) {
                    self.open_removed.insert(group);
                }
                Task::none()
            }
            Message::OvDescribe(name) => self.ov_describe(name),
            Message::OvAnalyze(name) => self.ov_analyze(name),
            Message::OvCopyName(name) => {
                let t = self
                    .state
                    .as_ref()
                    .and_then(|s| s.overview.as_ref())
                    .and_then(|ov| ov.groups.iter().find(|g| g.name == name))
                    .and_then(|g| g.analysis.as_ref())
                    .map(|a| a.suggested_name.clone())
                    .unwrap_or_default();
                if t.is_empty() {
                    return Task::none();
                }
                Task::batch(vec![
                    clipboard::write::<Message>(t.clone()),
                    self.toast(format!("已复制组名建议：{}", t), false),
                ])
            }
            Message::OvCopyPlan(name) => {
                let text = self
                    .state
                    .as_ref()
                    .and_then(|s| s.overview.as_ref())
                    .and_then(|ov| ov.groups.iter().find(|g| g.name == name))
                    .map(fmt::overview_plan_text)
                    .unwrap_or_default();
                if text.is_empty() {
                    return Task::none();
                }
                Task::batch(vec![
                    clipboard::write::<Message>(text),
                    self.toast(
                        format!("已复制「{}」的调整清单，回到 Steam 里照着改即可", name),
                        false,
                    ),
                ])
            }
            Message::RulesEdited(action) => {
                self.rules_editor.perform(action);
                self.rules_dirty = true;
                self.rules_note = None;
                Task::none()
            }
            Message::SaveRules => self.save_rules(),
            Message::ExampleRules => {
                let cur = self.rules_editor.text();
                let cur = cur.trim();
                if !cur.is_empty() && cur != EXAMPLE_RULES.trim() {
                    self.open_confirm(ConfirmDialog {
                        title: "用示例规则替换当前内容？".into(),
                        body: String::new(),
                        label: "替换".into(),
                        danger: false,
                        action: ConfirmAction::ExampleRules,
                    });
                    Task::none()
                } else {
                    self.set_example_rules();
                    Task::none()
                }
            }
            Message::RegroupGenerate => self.regroup_generate(),
            Message::PlanGroupToggle(name) => {
                if !self.open_plan_groups.remove(&name) {
                    self.open_plan_groups.insert(name);
                }
                Task::none()
            }
            Message::PlanExpandAll => {
                if let Some(p) = self.state.as_ref().and_then(|s| s.regroup_plan.as_ref()) {
                    self.open_plan_groups = p.groups.iter().map(|g| g.name.clone()).collect();
                }
                Task::none()
            }
            Message::PlanCollapseAll => {
                self.open_plan_groups.clear();
                Task::none()
            }
            Message::PlanRulesToggle => {
                self.plan_rules_open = !self.plan_rules_open;
                Task::none()
            }
            Message::PlanDiscard => self.request_discard_plan(),
            Message::PlanApply => self.request_apply_plan(),
            Message::UndoApply(apply_id) => self.request_undo(apply_id),
            Message::RestoreBackup(backup_id) => self.request_restore(backup_id),
            Message::Field(field, value) => {
                self.settings_dirty = true;
                match field {
                    Field::SteamId64 => self.form.steam_id64 = value,
                    Field::SteamApiKey => self.form.steam_api_key = value,
                    Field::LeveldbUser => self.form.leveldb_user = value,
                    Field::NetworkProxy => self.form.network_proxy = value,
                    Field::LlmBaseUrl => self.form.llm_base_url = value,
                    Field::LlmModel => self.form.llm_model = value,
                    Field::LlmApiKey => self.form.llm_api_key = value,
                    Field::ScanGrouped => self.form.scan_grouped = value,
                    Field::ScanBatch => self.form.scan_batch = value,
                    Field::ScanMeta => self.form.scan_meta = value,
                    Field::IgnoreCollections => self.form.ignore_collections = value,
                    Field::FamilyToken => self.form.family_token = value,
                }
                Task::none()
            }
            Message::EditorFieldChanged(field, action) => {
                if action.is_edit() {
                    self.settings_dirty = true;
                }
                match field {
                    EditorField::ExtraRules => {
                        self.llm_extra_editor.perform(action);
                        self.form.llm_extra_rules = self.llm_extra_editor.text();
                    }
                    EditorField::SystemPrompt => {
                        self.llm_system_editor.perform(action);
                        self.form.llm_system_prompt = self.llm_system_editor.text();
                    }
                    EditorField::UserTemplate => {
                        self.llm_user_editor.perform(action);
                        self.form.llm_user_prompt_template = self.llm_user_editor.text();
                    }
                }
                Task::none()
            }
            Message::PresetPicked(label) => {
                if let Some(p) = preset_by_label(&label) {
                    if !p.base_url.is_empty() {
                        self.form.llm_base_url = p.base_url.to_string();
                        self.form.llm_model = p.model.to_string();
                    }
                }
                self.settings_dirty = true;
                Task::none()
            }
            Message::SaveSettings => self.save_settings(),
            Message::TestSteam => {
                self.steam_test = TestState::Running;
                let api_key = self.form.steam_api_key.trim().to_string();
                let steam_id = self.form.steam_id64.trim().to_string();
                let proxy = self.form.network_proxy.trim().to_string();
                Task::perform(api::test_steam(api_key, steam_id, proxy), |(v, net)| {
                    Message::SteamTested(Box::new(TestDone { value: v, network: Some(net) }))
                })
            }
            Message::TestFamily => {
                self.family_test = TestState::Running;
                let token = self.form.family_token.trim().to_string();
                let steam_id = self.form.steam_id64.trim().to_string();
                let api_key = self.form.steam_api_key.trim().to_string();
                Task::perform(api::test_family(token, steam_id, api_key), Message::FamilyTested)
            }
            Message::TestLlm => {
                self.llm_test = TestState::Running;
                let llm = json!({
                    "baseUrl": self.form.llm_base_url.trim(),
                    "model": self.form.llm_model.trim(),
                    "apiKey": self.form.llm_api_key.trim(),
                    "systemPrompt": self.form.llm_system_prompt,
                    "userPromptTemplate": self.form.llm_user_prompt_template,
                    "extraRules": self.form.llm_extra_rules,
                });
                Task::perform(api::test_llm(llm), Message::LlmTested)
            }
            Message::RestorePrompts => {
                self.form.llm_system_prompt = DEFAULT_SYSTEM_PROMPT.to_string();
                self.form.llm_user_prompt_template = DEFAULT_USER_TEMPLATE.to_string();
                self.llm_system_editor = text_editor::Content::with_text(DEFAULT_SYSTEM_PROMPT);
                self.llm_user_editor = text_editor::Content::with_text(DEFAULT_USER_TEMPLATE);
                self.settings_dirty = true;
                self.toast("已恢复默认提示词，记得点「保存设置」", false)
            }
            Message::ExportSettings => self.export_settings(),
            Message::ImportSettings => {
                let dir = self.dir.clone();
                let _ = dir;
                Task::perform(pick_import_payload(), Message::ImportFilePicked)
            }
            Message::ResetRequested(scope) => {
                let (title, body, label, danger) = if scope == "all" {
                    (
                        "清空全部建议与历史？",
                        "包括未分组游戏已经生成过的建议，下次扫描会重新生成（可能再次调用大模型）。",
                        "清空全部",
                        true,
                    )
                } else {
                    (
                        "清除所有「待确认」记录？",
                        "之后所有已分组的游戏会在后续扫描中重新被提示一次。",
                        "清除记录",
                        false,
                    )
                };
                self.open_confirm(ConfirmDialog {
                    title: title.into(),
                    body: body.into(),
                    label: label.into(),
                    danger,
                    action: ConfirmAction::Reset(scope),
                });
                Task::none()
            }
            Message::TogglePrompts => {
                self.open_prompts = !self.open_prompts;
                Task::none()
            }
            Message::UseDetected => {
                if let Some(id) = self.state.as_ref().map(|s| s.detected_steam_id.clone()) {
                    if !id.is_empty() {
                        self.form.steam_id64 = id;
                        self.settings_dirty = true;
                        return self.toast("已填入检测到的 SteamID64", false);
                    }
                }
                Task::none()
            }
            Message::ConfirmOpen(dialog) => {
                self.open_confirm(*dialog);
                Task::none()
            }
            Message::ConfirmCancel => {
                self.confirm = None;
                self.motion.clear_modal();
                Task::none()
            }
            Message::ConfirmAccept => {
                let Some(d) = self.confirm.take() else {
                    return Task::none();
                };
                self.motion.clear_modal();
                self.run_confirm(d.action)
            }
            Message::ToastExpired(id) => {
                // 到期不立刻移除，先播一段退场动画，播完由 ToastGone 清理
                if self.toast.as_ref().map(|t| t.id) == Some(id) && self.motion.end_toast() {
                    return Task::perform(
                        async move { tokio::time::sleep(Duration::from_millis(motion::TOAST_OUT_MS)).await },
                        move |_| Message::ToastGone(id),
                    );
                }
                Task::none()
            }
            Message::ToastGone(id) => {
                if self.toast.as_ref().map(|t| t.id) == Some(id) {
                    self.toast = None;
                    self.motion.clear_toast();
                }
                Task::none()
            }
            Message::AnimTick => {
                self.motion.settle();
                if self.prev_tab.is_some() && !self.motion.sidebar_running() {
                    self.prev_tab = None;
                }
                Task::none()
            }
            Message::TileHover { name, hovered } => {
                if hovered {
                    if self.tile_hover.as_deref() != Some(name.as_str()) {
                        self.tile_hover = Some(name);
                        self.motion.start_hover();
                    }
                } else if self.tile_hover.as_deref() == Some(name.as_str()) {
                    self.tile_hover = None;
                    self.motion.end_hover();
                }
                Task::none()
            }
            Message::CardHover { appid, hovered } => {
                if hovered {
                    self.hover_card = Some(appid);
                } else if self.hover_card == Some(appid) {
                    self.hover_card = None;
                }
                Task::none()
            }
            Message::HistoryToggleAll => {
                self.history_all = !self.history_all;
                Task::none()
            }
            Message::RevealToggle(key) => {
                if !self.revealed.remove(&key) {
                    self.revealed.insert(key);
                }
                Task::none()
            }
            Message::ProfileNameEdit(v) => {
                self.profile_name = v;
                Task::none()
            }
            Message::ProfileSaveNew => self.save_profile_from_form(),
            Message::ProfileApply(idx) => self.apply_profile(idx),
            Message::ProfileDelete(idx) => self.delete_profile(idx),
            Message::ProfilesSaved(result) => match result {
                Ok(()) => Task::none(),
                Err(e) => self.toast(format!("保存 AI 配置方案失败：{}", e.message), true),
            },
            Message::AnchorJump(sec) => self.anchor_jump(sec),
            Message::AnchorScrolled(sec, y) => {
                self.settings_anchor = Some(sec);
                match y {
                    Some(y) => iced::widget::operation::scroll_to(
                        crate::shell::page_scroll_id(Tab::Settings),
                        iced::widget::operation::AbsoluteOffset { x: None, y: Some(y) },
                    ),
                    None => Task::none(),
                }
            }
            Message::ShortcutSave => match self.tab {
                Tab::Settings => self.save_settings(),
                Tab::Auto if self.rules_dirty => self.save_rules(),
                _ => Task::none(),
            },
            Message::ShortcutEsc => self.on_escape(),
            Message::ModalRecheck => {
                self.modal_status = (false, "正在检测 Steam 状态…".into());
                Task::perform(async { api::steam_running() }, Message::SteamStatus)
            }
            Message::ModalClose => {
                self.modal_wanted = false;
                self.motion.clear_modal();
                Task::none()
            }
            Message::HelpToggle(key) => {
                if !self.open_helps.remove(&key) {
                    self.open_helps.insert(key);
                }
                Task::none()
            }
        }
    }

    /* ---------------- 定时器：任务轮询 + Steam 状态 ---------------- */

    fn on_tick(&mut self) -> Task<Message> {
        self.tick = self.tick.wrapping_add(1);
        let mut tasks: Vec<Task<Message>> = Vec::new();
        if self.job.is_some() {
            if let Some(t) = self.poll_job() {
                tasks.push(t);
            }
        }
        let want_check = if self.modal_wanted { self.tick % 2 == 0 } else { self.tick % 6 == 0 };
        if want_check {
            tasks.push(Task::perform(async { api::steam_running() }, Message::SteamStatus));
        }
        if tasks.is_empty() {
            Task::none()
        } else {
            Task::batch(tasks)
        }
    }

    fn on_steam_status(&mut self, running: bool) -> Task<Message> {
        if let Some(st) = &mut self.state {
            st.steam_running = running;
        }
        if self.modal_wanted {
            if running {
                self.modal_status = (false, "Steam 还在运行，请从托盘彻底退出…".into());
                return Task::none();
            }
            self.modal_status = (true, "Steam 已退出，继续扫描…".into());
            self.modal_wanted = false;
            self.motion.clear_modal();
            return self.do_scan(self.last_force);
        }
        Task::none()
    }

    fn poll_job(&mut self) -> Option<Task<Message>> {
        let active = self.job.clone()?;
        let Some(snap) = api::job_snapshot(&active.id) else {
            self.job = None;
            self.scan_bar = None;
            self.overview_busy = None;
            let t1 = self.toast("任务已结束或服务已重启，请重新发起任务", true);
            let t2 = self.reload_task();
            return Some(Task::batch(vec![t1, t2]));
        };
        if !snap.done {
            if let Some(bar) = &mut self.scan_bar {
                let text = if !snap.message.trim().is_empty() {
                    snap.message.clone()
                } else if snap.cancelled {
                    "正在取消任务…".into()
                } else {
                    "处理中…".into()
                };
                bar.text = text;
                bar.pct = snap.pct.clamp(0, 100) as f32;
            }
            return None;
        }

        self.job = None;
        self.scan_bar = None;
        self.overview_busy = None;
        let kind = active.kind;

        if let Some(err) = snap.error {
            let cancelled = snap.cancelled || snap.code.as_deref() == Some("CANCELLED");
            if cancelled {
                let t = self.toast("任务已取消", false);
                let r = self.reload_task();
                return Some(Task::batch(vec![t, r]));
            }
            let code = snap.code.clone().unwrap_or_default();
            if kind == JobKind::Scan && code == "STEAM_RUNNING" {
                self.modal_wanted = true;
                self.motion.start_modal();
                self.modal_status = (false, "正在检测 Steam 状态…".into());
                return None;
            }
            let t = self.toast(err, true);
            let go_settings = (kind == JobKind::Scan
                && matches!(code.as_str(), "NEED_STEAM_ID" | "NEED_STEAM_KEY" | "NEED_LLM"))
                || (kind == JobKind::Regroup && matches!(code.as_str(), "NEED_STEAM_ID" | "NEED_LLM"));
            if go_settings {
                self.switch_tab(Tab::Settings);
            }
            return Some(t);
        }

        // 成功：优先使用任务快照里的 state，否则重新读取
        let mut tasks: Vec<Task<Message>> = Vec::new();
        match snap.state.as_ref().map(api::parse_state) {
            Some(Ok(st)) => {
                self.set_state(st, false);
            }
            _ => {
                tasks.push(self.reload_task());
            }
        }
        let state_loaded = self.state.is_some();
        match kind {
            JobKind::Scan => {
                self.expect_drafts.clear();
                self.picked.clear();
                let msg = if let Some(st) = &self.state {
                    format!(
                        "扫描完成：{} 款未分组，{} 款已分组待确认",
                        st.stats.new_count, st.stats.grouped_pending
                    )
                } else {
                    "扫描完成".into()
                };
                if state_loaded {
                    let t = self.toast(msg, false);
                    tasks.push(t);
                    if let Some(st) = &self.state {
                        if st.stats.new_count + st.stats.grouped_pending > 0 {
                            self.tab = Tab::Pending;
                        }
                    }
                }
            }
            JobKind::Overview => {
                let msg = if snap.message.trim().is_empty() { "完成".to_string() } else { snap.message.clone() };
                let t = self.toast(msg, false);
                tasks.push(t);
            }
            JobKind::Regroup => {
                self.rules_dirty = false;
                self.rules_note = None;
                self.sync_rules_from_state();
                let msg = if snap.message.trim().is_empty() { "完成".to_string() } else { snap.message.clone() };
                let t = self.toast(msg, false);
                tasks.push(t);
            }
        }
        if tasks.is_empty() {
            None
        } else {
            Some(Task::batch(tasks))
        }
    }

    fn sync_rules_from_state(&mut self) {
        if self.rules_dirty {
            return;
        }
        if let Some(st) = &self.state {
            let saved = st.config.regroup.rules.clone();
            if self.rules_editor.text() != saved {
                self.rules_editor = text_editor::Content::with_text(&saved);
            }
        }
    }

    fn on_cancel_job(&mut self) -> Task<Message> {
        let Some(job) = self.job.clone() else {
            return Task::none();
        };
        match api::cancel(&job.id) {
            Ok(_) => {
                if let Some(bar) = &mut self.scan_bar {
                    bar.cancelling = true;
                    bar.text = "正在取消任务…".into();
                }
                Task::none()
            }
            Err(e) => self.toast(e.message, true),
        }
    }

    fn do_scan(&mut self, force: bool) -> Task<Message> {
        if self.job.is_some() {
            return Task::none();
        }
        self.last_force = force;
        self.scan_bar = Some(ScanBar { text: "启动扫描…".into(), pct: 1.0, cancelling: false });
        Task::perform(api::start_scan_job(force), move |result| Message::JobStarted {
            kind: JobKind::Scan,
            key: None,
            result,
        })
    }

    fn on_job_started(&mut self, kind: JobKind, key: Option<String>, result: Result<String, UiError>) -> Task<Message> {
        match result {
            Ok(id) => {
                self.job = Some(ActiveJob { id, kind });
                if let Some(bar) = &mut self.scan_bar {
                    if kind != JobKind::Scan {
                        bar.text = "准备中…".into();
                        bar.pct = 1.0;
                    } else {
                        bar.text = "准备中…".into();
                        bar.pct = 1.0;
                    }
                }
                Task::none()
            }
            Err(e) => {
                self.scan_bar = None;
                self.overview_busy = None;
                let go_settings = (kind == JobKind::Regroup
                    && matches!(e.code.as_str(), "NEED_STEAM_ID" | "NEED_LLM"))
                    || (kind == JobKind::Scan
                        && matches!(e.code.as_str(), "NEED_STEAM_ID" | "NEED_STEAM_KEY" | "NEED_LLM"));
                if go_settings {
                    self.switch_tab(Tab::Settings);
                }
                let _ = key;
                self.toast(e.message, true)
            }
        }
    }

    /* ---------------- 待处理 ---------------- */

    pub fn find_pending(&self, appid: i64) -> Option<&PendingItem> {
        let st = self.state.as_ref()?;
        st.pending_new
            .iter()
            .chain(st.pending_grouped.iter())
            .find(|it| it.appid == appid)
    }

    pub fn group_value(&self, it: &PendingItem) -> String {
        self.group_edits
            .get(&it.appid)
            .cloned()
            .unwrap_or_else(|| it.suggested_group().to_string())
    }

    fn normalize_ws(s: &str) -> String {
        s.split_whitespace().collect::<Vec<_>>().join(" ")
    }

    fn collect_overrides(&self, ready: &[&PendingItem]) -> Result<HashMap<i64, String>, String> {
        let mut overrides = HashMap::new();
        for it in ready {
            let value = Self::normalize_ws(&self.group_value(it));
            if value.is_empty() {
                return Err(format!("《{}》的建议分组不能为空，请填写后再采用", it.name));
            }
            if value != it.suggested_group() {
                overrides.insert(it.appid, value);
            }
        }
        Ok(overrides)
    }

    fn apply_one(&mut self, appid: i64) -> Task<Message> {
        if self.job.is_some() {
            return self.toast("有任务正在进行，请等它完成后再采用建议", false);
        }
        let Some(it) = self.find_pending(appid).cloned() else {
            return self.toast("这条待处理记录已不存在，请刷新后重试", true);
        };
        let fallback = it.suggested_group().to_string();
        let value = Self::normalize_ws(&self.group_value(&it));
        if value.is_empty() {
            return self.toast("建议分组不能为空，请填写分组名后再采用", true);
        }
        let mut body = json!({ "appids": [appid] });
        if !fallback.is_empty() && value != fallback {
            let mut map = serde_json::Map::new();
            map.insert(appid.to_string(), json!(value));
            body["overrides"] = Value::Object(map);
        }
        self.run_apply(body)
    }

    fn run_apply(&mut self, body: Value) -> Task<Message> {
        if self.busy_apply {
            return Task::none();
        }
        self.busy_apply = true;
        let dir = self.dir.clone();
        Task::perform(api::apply_suggestions(dir, body), move |r| Message::SimpleDone(SimpleKind::Apply, r))
    }

    fn request_apply_all(&mut self, mode: Mode) -> Task<Message> {
        let Some(st) = self.state.as_ref() else {
            return Task::none();
        };
        if self.job.is_some() {
            return self.toast("有任务正在进行，请等它完成后再采用建议", false);
        }
        let items = st.pending_items(mode);
        let label = mode.label();
        if items.is_empty() {
            return self.toast(format!("「{}」里没有待处理的游戏", label), false);
        }
        let ready: Vec<&PendingItem> = items.iter().filter(|it| it.has_group()).collect();
        if ready.is_empty() {
            return self.toast(format!("「{}」里还没有可采用的建议，请先点右上角「扫描并生成建议」", label), false);
        }
        let overrides = match self.collect_overrides(&ready) {
            Ok(o) => o,
            Err(msg) => return self.toast(msg, true),
        };
        let target_of = |it: &PendingItem| -> String {
            overrides.get(&it.appid).cloned().unwrap_or_else(|| it.suggested_group().to_string())
        };
        let known: HashSet<String> = st.all_group_names.iter().cloned().collect();
        let mut new_names: Vec<String> = Vec::new();
        for it in &ready {
            let t = target_of(it);
            if !known.contains(&t) && !new_names.contains(&t) {
                new_names.push(t);
            }
        }
        let (title, body_text) = if mode == Mode::New {
            let new_line = if new_names.is_empty() {
                String::new()
            } else {
                format!("会自动新建分组：{}\n", new_names.join("、"))
            };
            (
                format!("确认把「未分组」里 {} 条已有建议写入 Steam？", ready.len()),
                format!(
                    "{}\n写入前会自动备份原分组；请先完全退出 Steam。\n还没有生成建议的游戏会留在列表里。",
                    new_line
                ),
            )
        } else {
            let moves = ready
                .iter()
                .filter(|it| !it.current_groups.iter().any(|g| g == &target_of(it)))
                .count();
            let keeps = ready.len() - moves;
            (
                format!("确认采用「已分组 · 待确认」里 {} 条已有建议？", ready.len()),
                format!(
                    "• {} 款会换组并写入 Steam{}\n• {} 款保留当前分组：只归档，不改 Steam\n写入前会自动备份原分组；请先完全退出 Steam。",
                    moves,
                    if new_names.is_empty() {
                        String::new()
                    } else {
                        format!("（新建分组：{}）", new_names.join("、"))
                    },
                    keeps
                ),
            )
        };
        let mut body = json!({ "scope": mode.key() });
        if !overrides.is_empty() {
            let mut map = serde_json::Map::new();
            for (k, v) in &overrides {
                map.insert(k.to_string(), json!(v));
            }
            body["overrides"] = Value::Object(map);
        }
        self.open_confirm(ConfirmDialog {
            title,
            body: body_text,
            label: "采用并写入".into(),
            danger: false,
            action: ConfirmAction::Apply(body),
        });
        Task::none()
    }

    fn request_apply_picked(&mut self, mode: Mode) -> Task<Message> {
        let Some(st) = self.state.as_ref() else {
            return Task::none();
        };
        if self.job.is_some() {
            return self.toast("有任务正在进行，请等它完成后再采用建议", false);
        }
        let items = st.pending_items(mode);
        let label = mode.label();
        let picked: Vec<&PendingItem> = items
            .iter()
            .filter(|it| self.picked.contains(&(mode, it.appid)))
            .collect();
        if picked.is_empty() {
            return self.toast(format!("先在「{}」里勾选要采用的游戏", label), false);
        }
        let ready: Vec<&PendingItem> = picked.iter().copied().filter(|it| it.has_group()).collect();
        if ready.is_empty() {
            return self.toast("所选游戏还没有可采用的建议，请先取消勾选或点「生成建议」", false);
        }
        let overrides = match self.collect_overrides(&ready) {
            Ok(o) => o,
            Err(msg) => return self.toast(msg, true),
        };
        let target_of = |it: &PendingItem| -> String {
            overrides.get(&it.appid).cloned().unwrap_or_else(|| it.suggested_group().to_string())
        };
        let known: HashSet<String> = st.all_group_names.iter().cloned().collect();
        let mut new_names: Vec<String> = Vec::new();
        for it in &ready {
            let t = target_of(it);
            if !known.contains(&t) && !new_names.contains(&t) {
                new_names.push(t);
            }
        }
        let skipped = picked.len() - ready.len();
        let detail = if mode == Mode::New {
            format!("• {} 款未分组游戏加入建议分组并写入 Steam\n", ready.len())
        } else {
            let moves = ready
                .iter()
                .filter(|it| !it.current_groups.iter().any(|g| g == &target_of(it)))
                .count();
            format!(
                "• {} 款换组并写入 Steam\n• {} 款保留当前分组：只归档，不改 Steam\n",
                moves,
                ready.len() - moves
            )
        };
        let mut body_text = detail;
        if !new_names.is_empty() {
            body_text.push_str(&format!("• 会自动新建分组：{}\n", new_names.join("、")));
        }
        if skipped > 0 {
            body_text.push_str(&format!("• 另勾选 {} 款还没生成建议，本次跳过、仍留在列表里\n", skipped));
        }
        body_text.push_str("写入前会自动备份原分组；请先完全退出 Steam。");
        let mut body = json!({ "appids": ready.iter().map(|it| it.appid).collect::<Vec<_>>() });
        if !overrides.is_empty() {
            let mut map = serde_json::Map::new();
            for (k, v) in &overrides {
                map.insert(k.to_string(), json!(v));
            }
            body["overrides"] = Value::Object(map);
        }
        self.open_confirm(ConfirmDialog {
            title: format!("采用所选 {} 条建议？", ready.len()),
            body: body_text,
            label: "采用所选".into(),
            danger: false,
            action: ConfirmAction::Apply(body),
        });
        Task::none()
    }

    fn request_archive_keeps(&mut self) -> Task<Message> {
        let Some(st) = self.state.as_ref() else {
            return Task::none();
        };
        if self.job.is_some() {
            return self.toast("有任务正在进行，请等它完成后再归档", false);
        }
        let keeps: Vec<&PendingItem> = st
            .pending_grouped
            .iter()
            .filter(|it| {
                it.has_group() && it.current_groups.iter().any(|g| g == it.suggested_group())
            })
            .collect();
        if keeps.is_empty() {
            return self.toast("「已分组 · 待确认」里没有建议「保留当前分组」的游戏", false);
        }
        self.open_confirm(ConfirmDialog {
            title: format!("只归档 {} 条「保留当前分组」建议？", keeps.len()),
            body: "• 只归档这些建议，不改 Steam，也不处理建议换组 / 新分组的游戏\n\
                   • 归档后这些游戏不再出现在「待确认」里\n\
                   • 之后可在「记录与备份」页只撤销这次归档"
                .into(),
            label: "仅归档保留项".into(),
            danger: false,
            action: ConfirmAction::Apply(json!({ "scope": "grouped-keeps" })),
        });
        Task::none()
    }

    fn do_regen(&mut self, appid: i64) -> Task<Message> {
        if self.job.is_some() {
            return self.toast("有任务正在进行，请等它完成后再试", false);
        }
        if !self.regen_busy.insert(appid) {
            return Task::none();
        }
        self.simple_task(SimpleKind::Regen(appid), api::resuggest(appid))
    }

    fn simple_task<F>(&self, kind: SimpleKind, fut: F) -> Task<Message>
    where
        F: std::future::Future<Output = Result<CallOk, UiError>> + Send + 'static,
    {
        Task::perform(fut, move |r| Message::SimpleDone(kind.clone(), r))
    }

    /* ---------------- 总览 ---------------- */

    pub fn expect_value(&self, g: &OverviewGroup) -> String {
        self.expect_drafts.get(&g.name).cloned().unwrap_or_else(|| g.expectation.clone())
    }

    pub fn expect_open_of(&self, name: &str) -> bool {
        if let Some(v) = self.expect_open.get(name) {
            return *v;
        }
        self.state
            .as_ref()
            .and_then(|s| s.overview.as_ref())
            .and_then(|ov| ov.groups.iter().find(|g| g.name == name))
            .map(|g| !g.expectation.is_empty() && g.analysis.is_none())
            .unwrap_or(false)
    }

    fn ov_describe(&mut self, name: String) -> Task<Message> {
        if self.job.is_some() {
            return self.toast("有任务正在进行，请等它完成", false);
        }
        if self.overview_busy.is_some() {
            return Task::none();
        }
        let key = format!("describe:{}", name);
        self.overview_busy = Some(key.clone());
        self.scan_bar = Some(ScanBar { text: "准备中…".into(), pct: 1.0, cancelling: false });
        let dir = self.dir.clone();
        Task::perform(api::start_describe_job(dir, vec![name]), move |result| Message::JobStarted {
            kind: JobKind::Overview,
            key: Some(key),
            result,
        })
    }

    fn ov_analyze(&mut self, name: String) -> Task<Message> {
        let Some(st) = self.state.as_ref() else {
            return Task::none();
        };
        let expectation = st
            .overview
            .as_ref()
            .and_then(|ov| ov.groups.iter().find(|g| g.name == name))
            .map(|g| self.expect_value(g))
            .unwrap_or_default()
            .trim()
            .to_string();
        if expectation.is_empty() {
            return self.toast(
                "请先写下你对这个组的预期，例如：这个组只收能双人同屏的合作游戏",
                false,
            );
        }
        if self.job.is_some() {
            return self.toast("有任务正在进行，请等它完成", false);
        }
        if self.overview_busy.is_some() {
            return Task::none();
        }
        self.expect_open.insert(name.clone(), true);
        let key = format!("analyze:{}", name);
        self.overview_busy = Some(key.clone());
        self.scan_bar = Some(ScanBar { text: "准备中…".into(), pct: 1.0, cancelling: false });
        let dir = self.dir.clone();
        Task::perform(api::start_analyze_job(dir, name, expectation), move |result| Message::JobStarted {
            kind: JobKind::Overview,
            key: Some(key),
            result,
        })
    }

    /* ---------------- 自动分组 ---------------- */

    fn save_rules(&mut self) -> Task<Message> {
        if self.saving_rules {
            return Task::none();
        }
        self.saving_rules = true;
        let rules = self.rules_editor.text();
        let dir = self.dir.clone();
        Task::perform(api::save_rules(dir, rules), move |r| Message::SimpleDone(SimpleKind::SaveRules, r))
    }

    fn set_example_rules(&mut self) {
        self.rules_editor = text_editor::Content::with_text(EXAMPLE_RULES);
        self.rules_dirty = true;
        self.rules_note = None;
    }

    fn regroup_generate(&mut self) -> Task<Message> {
        let rules = self.rules_editor.text().trim().to_string();
        if rules.is_empty() {
            return self.toast("请先写下你的分组规则，再生成方案", true);
        }
        if self.job.is_some() {
            return self.toast("有任务正在进行，请等它完成", false);
        }
        self.scan_bar = Some(ScanBar { text: "准备中…".into(), pct: 1.0, cancelling: false });
        let dir = self.dir.clone();
        Task::perform(api::start_regroup_job(dir, rules), move |result| Message::JobStarted {
            kind: JobKind::Regroup,
            key: None,
            result,
        })
    }

    fn request_apply_plan(&mut self) -> Task<Message> {
        let Some(st) = self.state.as_ref() else {
            return Task::none();
        };
        let Some(p) = st.regroup_plan.as_ref() else {
            return Task::none();
        };
        if self.job.is_some() {
            return self.toast("有任务正在进行，请等它完成后再写入", false);
        }
        let stats = &p.stats;
        let preserve = if st.config.ignore_collections.is_empty() {
            "收藏夹、已隐藏".to_string()
        } else {
            st.config.ignore_collections.join("、")
        };
        let group_count = if stats.group_count != 0 { stats.group_count } else { p.groups.len() as i64 };
        let total = if stats.total_games > 0 { stats.total_games.to_string() } else { "全部".to_string() };
        let mut body = format!(
            "• 写入 {} 个分组，共 {} 款游戏\n",
            group_count, total
        );
        if !stats.created_groups.is_empty() {
            body.push_str(&format!("• 新建 {} 个分组：{}\n", stats.created_groups.len(), stats.created_groups.join("、")));
        }
        if !stats.deleted_groups.is_empty() {
            body.push_str(&format!("• 删除 {} 个旧分组：{}\n", stats.deleted_groups.len(), stats.deleted_groups.join("、")));
        }
        body.push_str(&format!(
            "• 忽略名单里的分组（{}）保持不变\n• 请先完全退出 Steam；写入前会自动备份当前分组，可在「记录与备份」页恢复",
            preserve
        ));
        self.open_confirm(ConfirmDialog {
            title: "确认按这个方案重置并写入 Steam？".into(),
            body,
            label: "确认写入".into(),
            danger: false,
            action: ConfirmAction::RegroupApply(p.id.clone()),
        });
        Task::none()
    }

    fn request_discard_plan(&mut self) -> Task<Message> {
        self.open_confirm(ConfirmDialog {
            title: "放弃当前分组方案？".into(),
            body: "不会改动 Steam，只会删除这份预览方案。".into(),
            label: "放弃方案".into(),
            danger: true,
            action: ConfirmAction::RegroupDiscard,
        });
        Task::none()
    }

    /* ---------------- 记录与备份 ---------------- */

    fn request_undo(&mut self, apply_id: String) -> Task<Message> {
        if self.job.is_some() {
            return self.toast("有任务正在进行，请等它完成后再撤销", false);
        }
        let rec = self
            .state
            .as_ref()
            .and_then(|s| s.applies.iter().find(|a| a.id == apply_id))
            .cloned();
        let is_regroup = rec.as_ref().map(|a| a.kind == "regroup").unwrap_or(false);
        let when = rec.as_ref().map(|a| fmt::fmt_time(&a.at)).unwrap_or_default();
        let what = rec
            .as_ref()
            .map(|a| a.summary.clone())
            .filter(|s| !s.is_empty())
            .map(|s| format!("（{}）", s))
            .unwrap_or_default();
        let when_part = if when.is_empty() { "这次".to_string() } else { format!(" {} ", when) };
        let (title, body) = if is_regroup {
            (
                "只撤销这一次「按规则重置」？".to_string(),
                format!(
                    "撤销{}的按规则重置{}：\n• 分组恢复为这次重置写入前的状态；之后的其他采用 / 撤销 / 恢复如已发生则不能只撤销这一次\n• 重置前的建议、待确认记录与分类描述记录一并还原，可重新决定\n• 请先完全退出 Steam；撤销前会自动备份当前分组",
                    when_part, what
                ),
            )
        } else {
            (
                "只撤销这一次采用？".to_string(),
                format!(
                    "撤销{}的采用写入{}：\n• 只把这次写入的游戏移回写入前的分组；之后的其他采用 / 撤销保持不动\n• 这次对应的建议会回到待办，可重新决定\n• 如果同一款游戏之后又被改过组，那一款会跳过\n• 请先完全退出 Steam；撤销前会自动备份当前分组",
                    when_part, what
                ),
            )
        };
        self.open_confirm(ConfirmDialog {
            title,
            body,
            label: if is_regroup { "撤销这次重置".into() } else { "撤销这次".into() },
            danger: true,
            action: ConfirmAction::Undo(apply_id),
        });
        Task::none()
    }

    fn request_restore(&mut self, backup_id: String) -> Task<Message> {
        if self.job.is_some() {
            return self.toast("有任务正在进行，请等它完成后再回退备份", false);
        }
        let b = self
            .state
            .as_ref()
            .and_then(|s| s.backups.iter().find(|b| b.id == backup_id))
            .cloned();
        let when = b.as_ref().map(|b| fmt::fmt_time(&b.created_at)).unwrap_or_else(|| backup_id.clone());
        let reason = b
            .as_ref()
            .map(|b| b.reason.clone())
            .filter(|r| !r.is_empty())
            .map(|r| format!("（{}）", r))
            .unwrap_or_default();
        let body = format!(
            "将把 Steam 里的自定义分组整体恢复为 {} 的版本{}。\n\
             • 会把这份备份之后的所有改动（包括之后的其他采用、撤销、重置）一起回退\n\
             • 若只想撤回某一次「采用建议」或「按规则重置」，请点那条备份的「只撤销这次」\n\
             • 当前分组会先自动备份，之后还可以再回退回来\n\
             • 请先完全退出 Steam\n\
             • 只恢复 Steam 分组；本地扫描建议会按回退后的分组重置",
            when, reason
        );
        self.open_confirm(ConfirmDialog {
            title: "整体回退到这份备份？".into(),
            body,
            label: "整体回退".into(),
            danger: true,
            action: ConfirmAction::Restore(backup_id),
        });
        Task::none()
    }

    /* ---------------- 设置 ---------------- */

    /// 设置页锚点导航：先查询目标卡片当前在页面中的纵向位置，再滚动到那里。
    fn anchor_jump(&mut self, sec: usize) -> Task<Message> {
        self.settings_anchor = Some(sec);
        if sec <= 1 {
            return crate::shell::scroll_top(Tab::Settings);
        }
        let op = crate::shell::AnchorOp { sec, y: None, viewport_top: None };
        iced::advanced::widget::operate(op).map(move |y| Message::AnchorScrolled(sec, y))
    }

    /// 把当前表单里的 AI 配置保存为一套方案（同名覆盖）。
    fn save_profile_from_form(&mut self) -> Task<Message> {
        let base_url = self.form.llm_base_url.trim().to_string();
        let model = self.form.llm_model.trim().to_string();
        if base_url.is_empty() || model.is_empty() {
            return self.toast("请先填写接口地址与模型名称，再保存为方案", true);
        }
        let mut name = self.profile_name.trim().to_string();
        if name.is_empty() {
            name = format!("{} · {}", provider_of_url(&base_url), model);
        }
        let profile = LlmProfile {
            name: name.clone(),
            base_url,
            model,
            api_key: self.form.llm_api_key.trim().to_string(),
        };
        if let Some(existing) = self.llm_profiles.iter_mut().find(|p| p.name == name) {
            *existing = profile;
        } else {
            self.llm_profiles.push(profile);
        }
        self.profile_name.clear();
        self.profile_toast = Some(format!("已保存方案「{}」，点它即可一键切换", name));
        let profiles = self.llm_profiles.clone();
        let dir = self.dir.clone();
        Task::perform(api::save_llm_profiles(dir, profiles), Message::ProfilesSaved)
    }

    /// 把某套已保存方案填进表单（点「保存设置」/ Ctrl+S 后才写入配置）。
    fn apply_profile(&mut self, idx: usize) -> Task<Message> {
        let Some(p) = self.llm_profiles.get(idx).cloned() else {
            return Task::none();
        };
        self.form.llm_base_url = p.base_url.clone();
        self.form.llm_model = p.model.clone();
        self.form.llm_api_key = p.api_key.clone();
        self.llm_test = TestState::Idle;
        self.settings_dirty = true;
        self.profile_toast = Some(format!(
            "已填入方案「{}」，点「保存设置」或按 Ctrl+S 后生效",
            p.name
        ));
        self.toast(format!("已切换到方案「{}」", p.name), false)
    }

    /// 删除某套已保存方案。
    fn delete_profile(&mut self, idx: usize) -> Task<Message> {
        if idx >= self.llm_profiles.len() {
            return Task::none();
        }
        let removed = self.llm_profiles.remove(idx);
        if self
            .profile_toast
            .as_ref()
            .map(|s| s.contains(removed.name.as_str()))
            .unwrap_or(false)
        {
            self.profile_toast = None;
        }
        let profiles = self.llm_profiles.clone();
        let dir = self.dir.clone();
        Task::batch(vec![
            Task::perform(api::save_llm_profiles(dir, profiles), Message::ProfilesSaved),
            self.toast(format!("已删除方案「{}」", removed.name), false),
        ])
    }

    fn save_settings(&mut self) -> Task<Message> {
        if self.saving_settings {
            return Task::none();
        }
        self.saving_settings = true;
        let payload = self.form.to_payload();
        let dir = self.dir.clone();
        Task::perform(api::save_settings(dir, payload), move |r| Message::SimpleDone(SimpleKind::SaveSettings, r))
    }

    fn export_settings(&mut self) -> Task<Message> {
        let dir = self.dir.clone();
        Task::perform(
            async move {
                let data = api::export_settings(dir).await?;
                let text = serde_json::to_string_pretty(&data)
                    .map_err(|e| UiError::new("EXPORT", format!("序列化设置失败：{}", e)))?;
                let picked = tokio::task::spawn_blocking(move || {
                    rfd::FileDialog::new()
                        .set_file_name("steam-grouper-settings.json")
                        .add_filter("JSON", &["json"])
                        .save_file()
                })
                .await
                .map_err(|e| UiError::new("EXPORT", format!("打开保存对话框失败：{}", e)))?;
                let Some(path) = picked else {
                    return Ok(false);
                };
                std::fs::write(&path, text).map_err(|e| UiError::new("EXPORT", format!("写入文件失败：{}", e)))?;
                Ok(true)
            },
            Message::ExportDone,
        )
    }

    /* ---------------- 确认对话框 ---------------- */

    fn run_confirm(&mut self, action: ConfirmAction) -> Task<Message> {
        match action {
            ConfirmAction::ScanForce => self.do_scan(true),
            ConfirmAction::ExampleRules => {
                self.set_example_rules();
                Task::none()
            }
            ConfirmAction::Apply(body) => self.run_apply(body),
            ConfirmAction::RegroupApply(id) => {
                let dir = self.dir.clone();
                Task::perform(api::apply_regroup(dir, id), move |r| Message::SimpleDone(SimpleKind::RegroupApply, r))
            }
            ConfirmAction::RegroupDiscard => {
                let dir = self.dir.clone();
                Task::perform(api::discard_regroup(dir), move |r| Message::SimpleDone(SimpleKind::RegroupDiscard, r))
            }
            ConfirmAction::Undo(id) => {
                let dir = self.dir.clone();
                let id2 = id.clone();
                Task::perform(api::undo_apply(dir, id), move |r| Message::SimpleDone(SimpleKind::Undo(id2.clone()), r))
            }
            ConfirmAction::Restore(id) => {
                let dir = self.dir.clone();
                let id2 = id.clone();
                Task::perform(api::restore_backup(dir, id), move |r| Message::SimpleDone(SimpleKind::Restore(id2.clone()), r))
            }
            ConfirmAction::Reset(scope) => {
                let scope2 = scope.clone();
                Task::perform(api::reset(scope), move |r| Message::SimpleDone(SimpleKind::Reset(scope2.clone()), r))
            }
            ConfirmAction::ImportSettings(payload) => {
                let dir = self.dir.clone();
                Task::perform(api::import_settings(dir, payload), move |r| Message::SimpleDone(SimpleKind::ImportSettings, r))
            }
            ConfirmAction::Quit => iced::exit(),
        }
    }

    fn on_simple_done(&mut self, kind: SimpleKind, result: Result<CallOk, UiError>) -> Task<Message> {
        match &kind {
            SimpleKind::Regen(id) => {
                if !matches!(&result, Ok(_)) {
                    self.regen_busy.remove(id);
                }
            }
            SimpleKind::Apply => self.busy_apply = false,
            SimpleKind::SaveRules => self.saving_rules = false,
            SimpleKind::SaveSettings => self.saving_settings = false,
            _ => {}
        }

        match result {
            Ok(ok) => {
                let message = ok.message.clone();
                let force_form = matches!(kind, SimpleKind::SaveSettings | SimpleKind::ImportSettings);
                if let Some(st) = ok.state {
                    self.set_state(st, force_form);
                }
                match kind {
                    SimpleKind::Regen(id) => {
                        self.regen_busy.remove(&id);
                        self.toast("已重新生成建议", false)
                    }
                    SimpleKind::Ack(_) => self.toast("已归档，不再出现在「待确认」里", false),
                    SimpleKind::Ignore(_, name) => self.toast(
                        format!(
                            "已忽略《{}》，之后不再为它生成建议（可在 设置 → 已忽略的游戏 里取消忽略）",
                            name
                        ),
                        false,
                    ),
                    SimpleKind::Unignore(_, name) => self.toast(
                        format!("已取消忽略《{}》，下次扫描会重新给出建议", name),
                        false,
                    ),
                    SimpleKind::Apply => {
                        self.picked.clear();
                        let msg = if message.is_empty() { "已采用并写入 Steam".to_string() } else { message };
                        self.toast(msg, false)
                    }
                    SimpleKind::SaveRules => {
                        self.rules_dirty = false;
                        self.rules_note = Some("规则已保存".into());
                        self.toast("分组规则已保存", false)
                    }
                    SimpleKind::SaveSettings => {
                        self.profile_toast = None;
                        self.toast("设置已保存", false)
                    }
                    SimpleKind::ImportSettings => {
                        let msg = if message.is_empty() { "已导入设置".to_string() } else { message };
                        self.toast(msg, false)
                    }
                    SimpleKind::RegroupApply => {
                        let msg = if message.is_empty() { "已按方案写入 Steam".to_string() } else { message };
                        self.toast(msg, false)
                    }
                    SimpleKind::RegroupDiscard => {
                        let msg = if message.is_empty() { "已放弃当前方案".to_string() } else { message };
                        self.toast(msg, false)
                    }
                    SimpleKind::Undo(id) => {
                        if message.is_empty() {
                            let is_regroup = self
                                .state
                                .as_ref()
                                .and_then(|s| s.applies.iter().find(|a| a.id == id))
                                .map(|a| a.kind == "regroup")
                                .unwrap_or(false);
                            self.toast(if is_regroup { "已撤销这次按规则重置" } else { "已撤销这次采用" }, false)
                        } else {
                            self.toast(message, false)
                        }
                    }
                    SimpleKind::Restore(_) => {
                        let msg = if message.is_empty() { "已从备份恢复".to_string() } else { message };
                        self.toast(msg, false)
                    }
                    SimpleKind::Reset(scope) => {
                        if scope == "grouped" {
                            self.toast("已清除「待确认」记录", false)
                        } else {
                            self.toast("已清空全部建议与历史", false)
                        }
                    }
                }
            }
            Err(e) => {
                match &kind {
                    SimpleKind::Regen(id) => {
                        self.regen_busy.remove(id);
                    }
                    SimpleKind::SaveRules => {
                        self.rules_note = Some(e.message.clone());
                    }
                    _ => {}
                }
                let refresh = match &kind {
                    SimpleKind::Apply => matches!(
                        e.code.as_str(),
                        "STALE_PLAN" | "NOT_PENDING" | "NO_SUGGESTION" | "BAD_GROUP_NAME"
                    ),
                    SimpleKind::RegroupApply => {
                        matches!(e.code.as_str(), "STALE_PLAN" | "NO_PLAN" | "NEED_STEAM_ID")
                    }
                    SimpleKind::Undo(_) => {
                        matches!(e.code.as_str(), "STEAM_RUNNING" | "NOT_FOUND" | "ALREADY_UNDONE" | "NOT_UNDOABLE")
                    }
                    SimpleKind::Restore(_) => {
                        matches!(e.code.as_str(), "STALE_PLAN" | "BAD_BACKUP" | "NEED_STEAM_ID")
                    }
                    _ => false,
                };
                let t = self.toast(e.message, true);
                if refresh {
                    let r = self.reload_task();
                    Task::batch(vec![t, r])
                } else {
                    t
                }
            }
        }
    }
}

fn test_state(v: &Value) -> TestState {
    let ok = v.get("ok").and_then(|x| x.as_bool()).unwrap_or(false);
    if ok {
        let msg = v.get("message").and_then(|x| x.as_str()).unwrap_or("连接成功").to_string();
        TestState::Done { ok: true, text: msg }
    } else {
        let err = v.get("error").and_then(|x| x.as_str()).unwrap_or("未知错误").to_string();
        TestState::Done { ok: false, text: format!("失败：{}", err) }
    }
}

async fn pick_import_payload() -> Result<Option<Value>, UiError> {
    let picked = tokio::task::spawn_blocking(move || {
        rfd::FileDialog::new().add_filter("JSON", &["json"]).pick_file()
    })
    .await
    .map_err(|e| UiError::new("IMPORT", format!("打开文件对话框失败：{}", e)))?;
    let Some(path) = picked else {
        return Ok(None);
    };
    let text = std::fs::read_to_string(&path).map_err(|e| UiError::new("IMPORT", format!("读取文件失败：{}", e)))?;
    match serde_json::from_str::<Value>(&text) {
        Ok(v) => Ok(Some(v)),
        Err(_) => Err(UiError::new("BAD_JSON", "文件不是有效的 JSON，无法导入")),
    }
}
