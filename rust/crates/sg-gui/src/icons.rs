//! 侧边栏与界面用的线性图标（feather 风格，24×24，currentColor 描边）。

pub const PENDING: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M9 11l3 3L22 4"/><path d="M21 12v7a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2V5a2 2 0 0 1 2-2h11"/></svg>"##;

pub const OVERVIEW: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><rect x="3" y="3" width="7" height="7" rx="1.5"/><rect x="14" y="3" width="7" height="7" rx="1.5"/><rect x="3" y="14" width="7" height="7" rx="1.5"/><rect x="14" y="14" width="7" height="7" rx="1.5"/></svg>"##;

pub const AUTO: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><polygon points="13 2 3 14 12 14 11 22 21 10 12 10 13 2"/></svg>"##;

pub const HISTORY: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><circle cx="12" cy="12" r="9"/><polyline points="12 7 12 12 15.5 14"/></svg>"##;

pub const SETTINGS: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><line x1="4" y1="21" x2="4" y2="14"/><line x1="4" y1="10" x2="4" y2="3"/><line x1="12" y1="21" x2="12" y2="12"/><line x1="12" y1="8" x2="12" y2="3"/><line x1="20" y1="21" x2="20" y2="16"/><line x1="20" y1="12" x2="20" y2="3"/><line x1="1" y1="14" x2="7" y2="14"/><line x1="9" y1="8" x2="15" y2="8"/><line x1="17" y1="16" x2="23" y2="16"/></svg>"##;

pub const QUIT: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M9 21H5a2 2 0 0 1-2-2V5a2 2 0 0 1 2-2h4"/><polyline points="16 17 21 12 16 7"/><line x1="21" y1="12" x2="9" y2="12"/></svg>"##;

pub const SCAN: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><polyline points="23 4 23 10 17 10"/><path d="M20.49 15a9 9 0 1 1-2.12-9.36L23 10"/></svg>"##;

pub const BACK: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><polyline points="15 18 9 12 15 6"/></svg>"##;


/* ---------------- 窗口控制（标题栏） ---------------- */

pub const MINIMIZE: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.6" stroke-linecap="round"><line x1="6" y1="12" x2="18" y2="12"/></svg>"##;

pub const MAXIMIZE: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round"><rect x="5.5" y="5.5" width="13" height="13" rx="2"/></svg>"##;

pub const RESTORE: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round"><rect x="4.5" y="8.5" width="11" height="11" rx="2"/><path d="M8.5 8.5V6.5a2 2 0 0 1 2-2h6a2 2 0 0 1 2 2v6a2 2 0 0 1-2 2h-2"/></svg>"##;

pub const CLOSE: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.6" stroke-linecap="round"><line x1="6.5" y1="6.5" x2="17.5" y2="17.5"/><line x1="17.5" y1="6.5" x2="6.5" y2="17.5"/></svg>"##;


/* ---------------- 品牌标志 / 应用图标 ---------------- */

/// 应用标志：蓝紫渐变圆角方块 + 三块「分组瓷砖」+ 右上角 AI 星芒（64×64，SVG）。
pub const LOGO: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" width="64" height="64" viewBox="0 0 64 64" fill="none"><defs><linearGradient id="bg" x1="8" y1="4" x2="58" y2="60" gradientUnits="userSpaceOnUse"><stop offset="0" stop-color="#7aa7ff"/><stop offset="0.46" stop-color="#5b8cff"/><stop offset="1" stop-color="#7b5cff"/></linearGradient><linearGradient id="gloss" x1="32" y1="4" x2="32" y2="34" gradientUnits="userSpaceOnUse"><stop offset="0" stop-color="#ffffff" stop-opacity="0.34"/><stop offset="1" stop-color="#ffffff" stop-opacity="0"/></linearGradient></defs><rect x="4" y="4" width="56" height="56" rx="17" fill="url(#bg)"/><path d="M21 4h22a17 17 0 0 1 17 17v8H4v-8A17 17 0 0 1 21 4z" fill="url(#gloss)"/><rect x="4.75" y="4.75" width="54.5" height="54.5" rx="16.25" stroke="#ffffff" stroke-opacity="0.28" stroke-width="1.5"/><rect x="14" y="14" width="14" height="14" rx="4.5" fill="#ffffff" fill-opacity="0.5"/><rect x="14" y="32" width="14" height="14" rx="4.5" fill="#ffffff"/><rect x="32" y="32" width="14" height="14" rx="4.5" fill="#ffffff" fill-opacity="0.55"/><path d="M41 11.5c1.2 5.8 3.7 8.3 9.5 9.5-5.8 1.2-8.3 3.7-9.5 9.5-1.2-5.8-3.7-8.3-9.5-9.5 5.8-1.2 8.3-3.7 9.5-9.5z" fill="#ffffff"/></svg>"##;

/// 把 0..1 的通道值压到 0..255。
fn ch(v: f32) -> u8 {
    (v.clamp(0.0, 1.0) * 255.0 + 0.5) as u8
}

fn lerp3(a: [f32; 3], b: [f32; 3], t: f32) -> [f32; 3] {
    [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t, a[2] + (b[2] - a[2]) * t]
}

/// 圆角矩形内部判定（坐标系 0..64）。
fn in_rrect(x: f32, y: f32, x0: f32, y0: f32, w: f32, h: f32, r: f32) -> bool {
    let cx = x0 + w * 0.5;
    let cy = y0 + h * 0.5;
    let qx = (x - cx).abs() - (w * 0.5 - r);
    let qy = (y - cy).abs() - (h * 0.5 - r);
    let d = qx.max(0.0).powi(2) + qy.max(0.0).powi(2);
    d.sqrt() + qx.max(qy).min(0.0) - r <= 0.0
}

/// 四角星（星芒）内部判定：astroid 凹边星形，中心 (cx,cy)，半径 r。
fn in_sparkle(x: f32, y: f32, cx: f32, cy: f32, r: f32) -> bool {
    let dx = (x - cx).abs() / r;
    let dy = (y - cy).abs() / r;
    dx.powf(2.0 / 3.0) + dy.powf(2.0 / 3.0) <= 1.0
}

/// 前景叠一层（直通 alpha 合成）：把 src（rgb, alpha）覆盖到 dst 上。
fn over(dst: &mut [f32; 4], rgb: [f32; 3], a: f32) {
    if a <= 0.0 {
        return;
    }
    let out_a = a + dst[3] * (1.0 - a);
    if out_a > 0.0 {
        for i in 0..3 {
            dst[i] = (rgb[i] * a + dst[i] * dst[3] * (1.0 - a)) / out_a;
        }
    }
    dst[3] = out_a;
}

/// 单个子采样点的颜色（与 [`LOGO`] 同一套图形，坐标系 0..64）。
fn sample_icon(x: f32, y: f32) -> [f32; 4] {
    let mut out = [0.0f32; 4];
    if !in_rrect(x, y, 4.0, 4.0, 56.0, 56.0, 17.0) {
        return out;
    }
    let c0 = [0x7a as f32 / 255.0, 0xa7 as f32 / 255.0, 0xff as f32 / 255.0];
    let c1 = [0x5b as f32 / 255.0, 0x8c as f32 / 255.0, 0xff as f32 / 255.0];
    let c2 = [0x7b as f32 / 255.0, 0x5c as f32 / 255.0, 0xff as f32 / 255.0];
    let t = ((x - 8.0) + (y - 4.0)) / 106.0;
    let bg = if t < 0.46 { lerp3(c0, c1, (t / 0.46).clamp(0.0, 1.0)) } else { lerp3(c1, c2, ((t - 0.46) / 0.54).clamp(0.0, 1.0)) };
    over(&mut out, bg, 1.0);
    // 顶部柔和高光
    if y < 30.0 {
        let g = (1.0 - (y - 4.0) / 26.0).clamp(0.0, 1.0);
        over(&mut out, [1.0, 1.0, 1.0], 0.30 * g);
    }
    // 外描边
    if !in_rrect(x, y, 5.6, 5.6, 52.8, 52.8, 15.5) {
        over(&mut out, [1.0, 1.0, 1.0], 0.26);
    }
    // 三块分组瓷砖
    if in_rrect(x, y, 14.0, 14.0, 14.0, 14.0, 4.5) {
        over(&mut out, [1.0, 1.0, 1.0], 0.52);
    }
    if in_rrect(x, y, 14.0, 32.0, 14.0, 14.0, 4.5) {
        over(&mut out, [1.0, 1.0, 1.0], 1.0);
    }
    if in_rrect(x, y, 32.0, 32.0, 14.0, 14.0, 4.5) {
        over(&mut out, [1.0, 1.0, 1.0], 0.56);
    }
    // AI 星芒
    if in_sparkle(x, y, 41.0, 21.0, 9.6) {
        over(&mut out, [1.0, 1.0, 1.0], 1.0);
    }
    out
}

/// 运行时栅格化应用图标（RGBA，用于任务栏 / Alt+Tab 窗口图标）。
pub fn app_icon_rgba(size: u32) -> Vec<u8> {
    let n = size.max(8) as usize;
    let ss = 4usize;
    let mut out = Vec::with_capacity(n * n * 4);
    for py in 0..n {
        for px in 0..n {
            let mut acc = [0.0f32; 4];
            for sy in 0..ss {
                for sx in 0..ss {
                    let x = (px as f32 + (sx as f32 + 0.5) / ss as f32) / n as f32 * 64.0;
                    let y = (py as f32 + (sy as f32 + 0.5) / ss as f32) / n as f32 * 64.0;
                    let c = sample_icon(x, y);
                    // 加权平均（直通 alpha：按 alpha 加权累积颜色）
                    acc[0] += c[0] * c[3];
                    acc[1] += c[1] * c[3];
                    acc[2] += c[2] * c[3];
                    acc[3] += c[3];
                }
            }
            let k = (ss * ss) as f32;
            let a = acc[3] / k;
            let (r, g, b) = if acc[3] > 0.0 {
                ((acc[0] / acc[3]), (acc[1] / acc[3]), (acc[2] / acc[3]))
            } else {
                (0.0, 0.0, 0.0)
            };
            out.extend_from_slice(&[ch(r), ch(g), ch(b), ch(a)]);
        }
    }
    out
}

/// 窗口图标（64×64 RGBA）。
pub fn window_icon() -> Option<iced::window::Icon> {
    iced::window::icon::from_rgba(app_icon_rgba(64), 64, 64).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn app_icon_has_expected_size_and_center_pixels() {
        let rgba = app_icon_rgba(32);
        assert_eq!(rgba.len(), 32 * 32 * 4);
        // 四角透明，中心区域不透明
        assert_eq!(rgba[3], 0);
        let mid = (16 * 32 + 16) * 4;
        assert!(rgba[mid + 3] > 200);
        assert!(rgba[mid] > 100);
        assert!(window_icon().is_some());
    }
}
