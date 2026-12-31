//! 界面交互动效：统一的时长、缓动与进度计算。
//!
//! 动画不依赖额外的定时器线程：`App` 里的 [`Motion`] 记录各动画的起始时刻，
//! 动画进行期间 `App::subscription` 额外订阅 16ms 心跳触发重绘；
//! 动画结束后自动退订，界面静止时不占用 CPU。

use std::time::Duration;

pub use iced::time::Instant;

/// 切页 / 总览子页切换：内容轻微上移并淡入。
pub const PAGE_MS: u64 = 220;
/// 确认框 / 提示弹层进场。
pub const MODAL_MS: u64 = 170;
/// Toast 进场。
pub const TOAST_IN_MS: u64 = 220;
/// Toast 退场。
pub const TOAST_OUT_MS: u64 = 160;
/// 侧边栏激活指示条在项间过渡（旧项收缩、新项展开）。
pub const SIDEBAR_MS: u64 = 200;
/// 总览分组封面：悬停时轻微放大的时长。
pub const TILE_ZOOM_MS: u64 = 220;
/// 总览分组封面：轮播切换成员封面时遮罩淡出的时长。
pub const TILE_SWAP_MS: u64 = 240;
/// 总览分组封面：悬停时轮播切换成员封面的间隔。
pub const TILE_CYCLE_MS: u64 = 1600;
/// 骨架屏呼吸脉冲的周期。
pub const SKELETON_PERIOD_MS: u64 = 1500;
/// 动画心跳间隔（约 60fps）。
pub const FRAME: Duration = Duration::from_millis(16);

/// 封面悬停动画的相位：`index` 为当前显示的成员下标，`zoom` 为放大程度（0..=1），
/// `veil` 为切换瞬间覆盖在新封面上的暗色遮罩不透明度（0 表示没有切换，直接显示）。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TileCycle {
    pub index: usize,
    pub zoom: f32,
    pub veil: f32,
}

/// 各动画的起始时刻；`None` 表示该动画当前静止。
#[derive(Debug, Clone, Default)]
pub struct Motion {
    /// 页面内容过渡（切页、进入 / 退出总览详情、首次加载完成）。
    pub page_t0: Option<Instant>,
    /// 模态弹层（确认框、Steam 提示）进场。
    pub modal_t0: Option<Instant>,
    /// 当前 Toast 进场起始；进场播放完后为 `None`。
    pub toast_in: Option<Instant>,
    /// 当前 Toast 开始退场的时刻。
    pub toast_out: Option<Instant>,
    /// 侧边栏激活指示条过渡的起始时刻。
    pub sidebar_t0: Option<Instant>,
    /// 总览分组卡片被悬停的起始时刻；`None` 表示当前没有悬停的卡片。
    pub hover_t0: Option<Instant>,
}

impl Motion {
    /// 是否有动画正在播放（决定是否订阅心跳）。
    pub fn busy(&self) -> bool {
        running(self.page_t0, PAGE_MS)
            || running(self.modal_t0, MODAL_MS)
            || running(self.toast_in, TOAST_IN_MS)
            || running(self.toast_out, TOAST_OUT_MS)
            || running(self.sidebar_t0, SIDEBAR_MS)
    }

    /// 清掉已经播放完的进场动画时间戳。
    pub fn settle(&mut self) {
        if !running(self.page_t0, PAGE_MS) {
            self.page_t0 = None;
        }
        if !running(self.modal_t0, MODAL_MS) {
            self.modal_t0 = None;
        }
        if !running(self.toast_in, TOAST_IN_MS) {
            self.toast_in = None;
        }
        if !running(self.sidebar_t0, SIDEBAR_MS) {
            self.sidebar_t0 = None;
        }
    }

    /// 开始侧边栏指示条过渡。
    pub fn start_sidebar(&mut self) {
        self.sidebar_t0 = Some(Instant::now());
    }

    /// 侧边栏指示条过渡是否仍在播放。
    pub fn sidebar_running(&self) -> bool {
        running(self.sidebar_t0, SIDEBAR_MS)
    }

    /// 开始悬停 / 切换成另一张分组卡片（重置缩放与轮播计时）。
    pub fn start_hover(&mut self) {
        self.hover_t0 = Some(Instant::now());
    }

    /// 结束悬停。
    pub fn end_hover(&mut self) {
        self.hover_t0 = None;
    }

    /// 当前悬停已持续的毫秒数；没有悬停时为 0。
    pub fn hover_elapsed_ms(&self) -> f32 {
        self.hover_t0
            .map(|t| t.elapsed().as_secs_f32() * 1000.0)
            .unwrap_or(0.0)
    }

    /// 开始页面内容过渡。
    pub fn start_page(&mut self) {
        self.page_t0 = Some(Instant::now());
    }

    /// 开始模态弹层进场。
    pub fn start_modal(&mut self) {
        self.modal_t0 = Some(Instant::now());
    }

    /// 关闭弹层时清掉进场状态。
    pub fn clear_modal(&mut self) {
        self.modal_t0 = None;
    }

    /// 开始新的 Toast 进场（会取消尚未播放完的退场）。
    pub fn start_toast(&mut self) {
        self.toast_in = Some(Instant::now());
        self.toast_out = None;
    }

    /// 开始 Toast 退场；已经在退场时返回 false。
    pub fn end_toast(&mut self) -> bool {
        if self.toast_out.is_some() {
            return false;
        }
        self.toast_out = Some(Instant::now());
        true
    }

    /// 清空 Toast 动画状态（Toast 已从界面移除时调用）。
    pub fn clear_toast(&mut self) {
        self.toast_in = None;
        self.toast_out = None;
    }
}

/// 自 `t0` 起经过 `ms` 毫秒的线性进度（0..=1）；`None` 视为已完成。
pub fn progress(t0: Option<Instant>, ms: u64) -> f32 {
    match t0 {
        Some(_) if ms == 0 => 1.0,
        None => 1.0,
        Some(start) => {
            let elapsed = start.elapsed().as_secs_f32() * 1000.0;
            (elapsed / ms as f32).clamp(0.0, 1.0)
        }
    }
}

/// 动画是否仍在进行。
pub fn running(t0: Option<Instant>, ms: u64) -> bool {
    progress(t0, ms) < 1.0
}

/// 缓出（快起慢停），用于进场。
pub fn ease_out(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    1.0 - (1.0 - t).powi(3)
}

/// 缓入（慢起快停），用于退场。
pub fn ease_in(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    t * t
}

/// Toast 当前状态：`(不透明度 0..=1, 距最终位置的上升像素)`。
/// 进场从下方 14px 淡入并上移到位；退场向下 10px 淡出。
pub fn toast_phase(m: &Motion) -> (f32, f32) {
    if let Some(t0) = m.toast_out {
        let e = ease_in(progress(Some(t0), TOAST_OUT_MS));
        (1.0 - e, e * 10.0)
    } else {
        let e = ease_out(progress(m.toast_in, TOAST_IN_MS));
        (e, (1.0 - e) * 14.0)
    }
}

/// 模态弹层当前的进场进度（0..=1）。
pub fn modal_progress(m: &Motion) -> f32 {
    progress(m.modal_t0, MODAL_MS)
}

/// 页面过渡当前的进度（0..=1）。
pub fn page_progress(m: &Motion) -> f32 {
    progress(m.page_t0, PAGE_MS)
}

/// 侧边栏指示条过渡进度（0..=1）。
pub fn sidebar_progress(m: &Motion) -> f32 {
    progress(m.sidebar_t0, SIDEBAR_MS)
}

/// 悬停分组卡片持续 `elapsed_ms` 时的封面动画状态。
///
/// - 前 `TILE_ZOOM_MS` 内封面从 1.0 放大到 1.0 + 最大放大量；
/// - 之后每 `TILE_CYCLE_MS` 切换到下一张成员封面，切换瞬间覆盖一层暗色遮罩并快速淡出，
///   形成轮播的淡入效果；只有 1 张可用封面时只缩放不轮播。
pub fn tile_cycle(elapsed_ms: f32, count: usize) -> TileCycle {
    let count = count.max(1);
    let t = elapsed_ms.max(0.0);
    let zoom = ease_out((t / TILE_ZOOM_MS as f32).clamp(0.0, 1.0));
    if count <= 1 {
        return TileCycle { index: 0, zoom, veil: 0.0 };
    }
    let cycle = TILE_CYCLE_MS as f32;
    let steps = (t / cycle).floor() as usize;
    let index = steps % count;
    let since_swap = t - steps as f32 * cycle;
    let veil = if steps > 0 {
        (1.0 - ease_out((since_swap / TILE_SWAP_MS as f32).clamp(0.0, 1.0))) * 0.45
    } else {
        0.0
    };
    TileCycle { index, zoom, veil }
}

/// 骨架屏呼吸脉冲：给定已流逝毫秒数与周期，返回 0..=1 的平滑起伏（正弦）。
pub fn pulse_at(elapsed_ms: f32, period_ms: u64) -> f32 {
    let p = period_ms.max(1) as f32;
    let phase = elapsed_ms.rem_euclid(p) / p;
    (phase * std::f32::consts::TAU).sin() * 0.5 + 0.5
}

/// 以当前系统时间计算的骨架屏脉冲值（0..=1）。
pub fn pulse() -> f32 {
    let ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs_f32() * 1000.0)
        .unwrap_or(0.0);
    pulse_at(ms, SKELETON_PERIOD_MS)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn progress_and_easing_endpoints() {
        assert_eq!(progress(None, 100), 1.0);
        assert!(!running(None, 100));

        assert!((ease_out(0.0) - 0.0).abs() < 1e-6);
        assert!((ease_out(1.0) - 1.0).abs() < 1e-6);
        assert!(ease_out(0.5) > 0.5, "缓出应快起慢停");
        assert!((ease_in(0.5) - 0.25).abs() < 1e-6, "缓入应慢起快停");

        let t0 = Some(Instant::now());
        assert!(running(t0, 10_000));
        assert!(progress(t0, 10_000) < 1.0);
        assert!(progress(Some(Instant::now()), 0) <= 1.0);
    }

    #[test]
    fn toast_phase_moves_in_and_out() {
        let mut m = Motion::default();
        // 静止且没有 Toast 时等价于完全显示
        assert_eq!(toast_phase(&m), (1.0, 0.0));
        assert!(!m.busy());

        m.start_toast();
        let (alpha, rise) = toast_phase(&m);
        assert!(alpha < 0.2 && rise > 10.0, "刚出现时应几乎透明且位于下方: alpha={alpha} rise={rise}");
        assert!(m.busy());

        // 退场：一开始仍完全不透明、在最终位置，随后淡出并下沉
        m.start_toast();
        assert!(m.end_toast());
        assert!(!m.end_toast(), "重复开始退场应返回 false");
        let (alpha, rise) = toast_phase(&m);
        assert!(alpha > 0.9, "刚进入退场时应仍可见: alpha={alpha}");
        assert!(rise < 2.0, "刚进入退场时应仍在原位: rise={rise}");
        assert!(m.busy());

        m.clear_toast();
        assert!(!m.busy());
        assert_eq!(toast_phase(&m), (1.0, 0.0));
    }

    #[test]
    fn sidebar_indicator_and_hover_states() {
        let mut m = Motion::default();
        assert_eq!(sidebar_progress(&m), 1.0, "静止时指示条视为已完成");
        assert!(!m.sidebar_running());
        m.start_sidebar();
        assert!(m.sidebar_running());
        assert!(m.busy(), "指示条动画期间应驱动心跳");
        assert!(sidebar_progress(&m) < 1.0);
        m.sidebar_t0 = None;
        assert!(!m.busy());

        assert_eq!(m.hover_elapsed_ms(), 0.0);
        m.start_hover();
        assert!(m.hover_t0.is_some());
        m.end_hover();
        assert_eq!(m.hover_elapsed_ms(), 0.0);
        assert!(m.hover_t0.is_none());
    }

    #[test]
    fn tile_cycle_zooms_then_rotates_with_fade() {
        // 没有悬停：第一张、未放大、无遮罩
        let c0 = tile_cycle(0.0, 4);
        assert_eq!((c0.index, c0.zoom, c0.veil), (0, 0.0, 0.0));
        // 缩放阶段结束
        let c1 = tile_cycle(TILE_ZOOM_MS as f32, 4);
        assert_eq!(c1.index, 0);
        assert!((c1.zoom - 1.0).abs() < 1e-6);
        assert_eq!(c1.veil, 0.0, "第一个周期内不切封面");
        // 第一次切换：换到下一张，遮罩最浓，随后淡出
        let at_swap = tile_cycle(TILE_CYCLE_MS as f32 + 1.0, 4);
        assert_eq!(at_swap.index, 1);
        assert!(at_swap.veil > 0.40, "切换瞬间应有遮罩: {}", at_swap.veil);
        assert!((at_swap.zoom - 1.0).abs() < 1e-6);
        let after = tile_cycle(TILE_CYCLE_MS as f32 + TILE_SWAP_MS as f32 + 1.0, 4);
        assert_eq!(after.index, 1);
        assert_eq!(after.veil, 0.0, "淡出结束后不再有遮罩");
        // 轮播一轮回到第一张
        let full = tile_cycle(TILE_CYCLE_MS as f32 * 4.0 + 1.0, 4);
        assert_eq!(full.index, 0);
        // 只有一张封面：只缩放、不轮播
        let single = tile_cycle(TILE_CYCLE_MS as f32 * 3.0 + 10.0, 1);
        assert_eq!((single.index, single.veil), (0, 0.0));
        assert!((single.zoom - 1.0).abs() < 1e-6);
    }

    #[test]
    fn pulse_oscillates_between_zero_and_one() {
        assert!((pulse_at(0.0, 1000) - 0.5).abs() < 1e-6);
        assert!((pulse_at(250.0, 1000) - 1.0).abs() < 1e-6);
        assert!((pulse_at(500.0, 1000) - 0.5).abs() < 1e-6);
        assert!(pulse_at(750.0, 1000) < 1e-6);
        for i in 0..50 {
            let v = pulse_at(i as f32 * 37.0, 900);
            assert!((0.0..=1.0).contains(&v), "脉冲应在 0..=1 之间: {v}");
        }
        // 负值按周期取模，不会 panic
        let _ = pulse_at(-123.0, 1000);
        let p = pulse();
        assert!((0.0..=1.0).contains(&p));
    }
}
