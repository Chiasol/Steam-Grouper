//! 游戏封面：从 Steam CDN 下载图片并缓存到 data/covers/，转为 iced 图片句柄。
//!
//! - 横版 header 图（460×215，约 2.14:1）：用于列表行、待处理卡片、自动分组预览等横向位置；
//! - 竖版游戏库封面 library_600x900（2:3）：用于「分组总览」的卡片与详情大图，比例为 2:3，
//!   与封面本身一致，不会被裁切。
//!
//! 网络不可用或图片缺失时退回占位色块，不影响其它功能。

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use iced::widget::{container, image, text};
use iced::widget::image::Handle;
use iced::{ContentFit, Element, Length};

use crate::app::{App, Message};
use crate::model::GameLite;
use crate::theme;

pub const MAX_BYTES: usize = 3 * 1024 * 1024;
/// 同时下载的批次数量：每批内顺序下载，避免一次性发出过多请求。
const BATCH: usize = 3;

#[derive(Debug, Clone)]
pub enum Cover {
    Loading,
    Ready(Handle),
    Failed,
}

pub type CoverMap = HashMap<i64, Cover>;

/// 横版 header 图地址（460×215）。
pub fn cover_url(appid: i64) -> String {
    format!(
        "https://cdn.cloudflare.steamstatic.com/steam/apps/{}/header.jpg",
        appid
    )
}

/// 竖版游戏库封面地址（600×900，2:3）。
pub fn tall_url(appid: i64) -> String {
    format!(
        "https://cdn.cloudflare.steamstatic.com/steam/apps/{}/library_600x900.jpg",
        appid
    )
}

pub fn cache_path(dir: &Path, appid: i64) -> PathBuf {
    dir.join("covers").join(format!("{}.jpg", appid))
}

/// 竖版封面单独一份缓存文件，与横版互不影响。
pub fn tall_cache_path(dir: &Path, appid: i64) -> PathBuf {
    dir.join("covers").join(format!("{}_tall.jpg", appid))
}

/// 磁盘缓存中已有的横版封面：直接以路径方式交给 iced 读取。
pub fn cached_handle(dir: &Path, appid: i64) -> Option<Handle> {
    let p = cache_path(dir, appid);
    if p.is_file() {
        Some(Handle::from_path(p))
    } else {
        None
    }
}

/// 磁盘缓存中已有的竖版封面。
pub fn cached_tall_handle(dir: &Path, appid: i64) -> Option<Handle> {
    let p = tall_cache_path(dir, appid);
    if p.is_file() {
        Some(Handle::from_path(p))
    } else {
        None
    }
}

/// 为一批尚未缓存的横版封面生成下载任务（返回 Message::CoversLoaded）。
pub fn download_tasks(dir: PathBuf, ids: Vec<i64>) -> iced::Task<Message> {
    download_kind(dir, ids, false)
}

/// 为一批尚未缓存的竖版封面生成下载任务（返回 Message::TallCoversLoaded）。
pub fn tall_download_tasks(dir: PathBuf, ids: Vec<i64>) -> iced::Task<Message> {
    download_kind(dir, ids, true)
}

fn download_kind(dir: PathBuf, ids: Vec<i64>, tall: bool) -> iced::Task<Message> {
    let mut tasks = Vec::new();
    for chunk in ids.chunks(BATCH) {
        let dir = dir.clone();
        let chunk: Vec<i64> = chunk.to_vec();
        tasks.push(iced::Task::perform(
            async move {
                let mut out: Vec<(i64, Option<Vec<u8>>)> = Vec::new();
                for appid in chunk {
                    let path = if tall { tall_cache_path(&dir, appid) } else { cache_path(&dir, appid) };
                    if let Ok(bytes) = tokio::fs::read(&path).await {
                        if !bytes.is_empty() && bytes.len() <= MAX_BYTES {
                            out.push((appid, Some(bytes)));
                            continue;
                        }
                    }
                    let url = if tall { tall_url(appid) } else { cover_url(appid) };
                    match sg_core::net::get_bytes(&url, 10_000).await {
                        Ok((status, bytes))
                            if (200..300).contains(&status)
                                && !bytes.is_empty()
                                && bytes.len() <= MAX_BYTES =>
                        {
                            if let Some(parent) = path.parent() {
                                let _ = tokio::fs::create_dir_all(parent).await;
                            }
                            let _ = tokio::fs::write(&path, &bytes).await;
                            out.push((appid, Some(bytes)));
                        }
                        _ => out.push((appid, None)),
                    }
                }
                if tall {
                    Message::TallCoversLoaded(out)
                } else {
                    Message::CoversLoaded(out)
                }
            },
            |m| m,
        ));
    }
    iced::Task::batch(tasks)
}

/* ---------------- 视图组件 ---------------- */

/// 悬停时封面的最大放大比例（相对边长，约 +5%）。
pub const TILE_MAX_ZOOM: f32 = 0.05;

fn placeholder_color(appid: i64) -> iced::Color {
    const PALETTE: [u32; 8] = [
        0x2b4a8b, 0x1f6f8b, 0x5b4b8a, 0x8a5a2b, 0x2f6b4f, 0x7a3b56, 0x3d5a80, 0x4a5b6e,
    ];
    let idx = ((appid as u64).wrapping_mul(2_654_435_761) >> 16) as usize % PALETTE.len();
    theme::c(PALETTE[idx])
}

/// 按比例提亮（`f > 0`）或压暗（`f < 0`）一个颜色。
fn shade(c: iced::Color, f: f32) -> iced::Color {
    let mix = |v: f32| {
        if f >= 0.0 {
            v + (1.0 - v) * f
        } else {
            v * (1.0 + f)
        }
    };
    iced::Color::from_rgb(mix(c.r).clamp(0.0, 1.0), mix(c.g).clamp(0.0, 1.0), mix(c.b).clamp(0.0, 1.0))
}

/// 渐变底 + 首字占位方块：没有可用封面的游戏 / 分组使用。
fn gradient_tile<'a>(seed: i64, name: &str, w: f32, h: f32, radius: f32) -> Element<'a, Message> {
    let base = placeholder_color(seed);
    let top = shade(base, 0.22);
    let bottom = shade(base, -0.42);
    let ch = initial_of(name);
    let size = (w.min(h) * 0.34).clamp(12.0, 46.0);
    container(
        text(ch)
            .size(size)
            .font(theme::heading_font())
            .color(theme::rgba(0xffffff, 0.9)),
    )
    .width(Length::Fixed(w))
    .height(Length::Fixed(h))
    .center_x(Length::Fixed(w))
    .center_y(Length::Fixed(h))
    .style(move |_| iced::widget::container::Style {
        background: Some(theme::gradient_bg(top, bottom)),
        border: iced::Border { color: theme::rgba(0xffffff, 0.10), width: 1.0, radius: radius.into() },
        shadow: iced::Shadow {
            color: theme::rgba(0x000000, 0.22),
            offset: iced::Vector::new(0.0, 6.0),
            blur_radius: 14.0,
        },
        ..Default::default()
    })
    .into()
}

fn placeholder<'a>(appid: i64, name: &str, w: f32, h: f32, radius: f32, loading: bool) -> Element<'a, Message> {
    if loading {
        return container(iced::widget::space())
            .width(Length::Fixed(w))
            .height(Length::Fixed(h))
            .style(move |_| iced::widget::container::Style {
                background: Some(iced::Background::Color(theme::c(0x1b2333))),
                border: iced::Border { color: iced::Color::TRANSPARENT, width: 0.0, radius: radius.into() },
                ..Default::default()
            })
            .into();
    }
    gradient_tile(appid, name, w, h, radius)
}

/// 单张游戏封面（header 图，约 2.14:1）。加载中或失败时显示占位块。
pub fn cover<'a>(app: &'a App, appid: i64, name: &str, w: f32, h: f32, radius: f32) -> Element<'a, Message> {
    match app.covers.get(&appid) {
        Some(Cover::Ready(handle)) => image(handle.clone())
            .width(Length::Fixed(w))
            .height(Length::Fixed(h))
            .content_fit(ContentFit::Cover)
            .border_radius(radius)
            .into(),
        Some(Cover::Failed) => placeholder(appid, name, w, h, radius, false),
        _ => placeholder(appid, name, w, h, radius, true),
    }
}

/// 分组封面：单张大封面（默认取组内游玩时长最高、且已有缓存的成员竖版封面）。
///
/// `w × h` 应保持竖版封面的 2:3 比例（如 196×294），`ContentFit::Cover` 不再裁切画面。
///
/// - 悬停时 `zoom` 由 0 渐变到 1，封面在固定框内居中略微放大（溢出部分落在卡片内边距里）；
/// - `index` 每隔一段时间切到下一张成员封面，`veil` 是切换瞬间覆盖的暗色遮罩，淡出后露出新封面；
/// - 组内没有任何可用封面时，用「渐变底 + 组名首字」占位，悬停时同样轻微放大。
pub fn group_cover<'a>(
    app: &'a App,
    name: &str,
    games: &'a [GameLite],
    w: f32,
    h: f32,
    radius: f32,
    index: usize,
    zoom: f32,
    veil: f32,
) -> Element<'a, Message> {
    let pool: Vec<&GameLite> = games
        .iter()
        .filter(|g| matches!(app.tall_covers.get(&g.appid), Some(Cover::Ready(_))))
        .collect();
    let z = zoom.clamp(0.0, 1.0);
    let ew = w * (1.0 + TILE_MAX_ZOOM * z);
    let eh = h * (1.0 + TILE_MAX_ZOOM * z);
    let Some(g) = pool.get(if pool.is_empty() { 0 } else { index % pool.len() }) else {
        let tile = gradient_tile(seed_of(name), name, ew, eh, radius);
        return zoomed_box(tile, w, h);
    };
    let handle = match app.tall_covers.get(&g.appid) {
        Some(Cover::Ready(h)) => h.clone(),
        _ => return zoomed_box(gradient_tile(seed_of(name), name, ew, eh, radius), w, h),
    };
    let img: Element<'a, Message> = image(handle)
        .width(Length::Fixed(ew))
        .height(Length::Fixed(eh))
        .content_fit(ContentFit::Cover)
        .border_radius(radius)
        .into();
    let mut layers: Vec<Element<'a, Message>> = vec![zoomed_box(img, w, h)];
    if veil > 0.001 {
        let shade: Element<'a, Message> = container(iced::widget::space())
            .width(Length::Fixed(w))
            .height(Length::Fixed(h))
            .style(theme::tile_veil(veil))
            .into();
        layers.push(shade);
    }
    if layers.len() == 1 {
        layers.remove(0)
    } else {
        iced::widget::stack(layers)
            .width(Length::Fixed(w))
            .height(Length::Fixed(h))
            .into()
    }
}

/// 把一个（可能比 `w × h` 大的）封面居中放进 `w × h` 的布局框里；容器不裁剪，形成放大效果。
fn zoomed_box<'a>(inner: Element<'a, Message>, w: f32, h: f32) -> Element<'a, Message> {
    container(inner)
        .width(Length::Fixed(w))
        .height(Length::Fixed(h))
        .center_x(Length::Fixed(w))
        .center_y(Length::Fixed(h))
        .into()
}

/// 占位封面上的首字：优先取第一个字母/汉字（跳过「01 |」这类编号前缀）。
fn initial_of(name: &str) -> String {
    name.chars()
        .find(|c| c.is_alphabetic())
        .or_else(|| name.chars().find(|c| !c.is_whitespace()))
        .map(|c| c.to_uppercase().to_string())
        .unwrap_or_else(|| "SG".to_string())
}

fn seed_of(s: &str) -> i64 {
    let mut h: u64 = 5381;
    for b in s.bytes() {
        h = h.wrapping_mul(33).wrapping_add(b as u64);
    }
    (h & 0x7fff_ffff) as i64
}
