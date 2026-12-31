//! 无外部依赖的小工具：可复现范围内唯一的随机字节（非加密用途）与 UTC 时间格式化。
//! 这样核心库不依赖任何原生/平台 crate，GNU 工具链也能零额外二进制直接链接。

use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

static COUNTER: AtomicU64 = AtomicU64::new(0x9E37_79B9_7F4A_7C15);

fn splitmix64(mut x: u64) -> u64 {
    x = x.wrapping_add(0x9E37_79B9_7F4A_7C15);
    let mut z = x;
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

/// 生成 n 字节随机外观的数据（用于 uc- 收藏集 ID 与记录 ID，只需唯一性，不是密码学随机）。
pub fn random_bytes(n: usize) -> Vec<u8> {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos() as u64)
        .unwrap_or(0);
    let cnt = COUNTER.fetch_add(0x9E37_79B9_7F4A_7C15, Ordering::Relaxed);
    let stack = 0u8;
    let addr = &stack as *const u8 as u64;
    let mut state = splitmix64(nanos ^ cnt ^ addr.rotate_left(7) ^ ((std::process::id() as u64) << 32));
    let mut out = Vec::with_capacity(n + 8);
    while out.len() < n {
        state = splitmix64(state);
        out.extend_from_slice(&state.to_le_bytes());
    }
    out.truncate(n);
    out
}

/// 当前 UTC 时间（秒, 毫秒）。
pub fn now_unix_millis() -> (i64, i64) {
    match SystemTime::now().duration_since(UNIX_EPOCH) {
        Ok(d) => (d.as_secs() as i64, d.subsec_millis() as i64),
        Err(_) => (0, 0),
    }
}

/// Howard Hinnant 的 civil_from_days：把 1970-01-01 起的天数转为 (年, 月, 日)。
fn civil_from_days(z: i64) -> (i64, u32, u32) {
    let z = z + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = (if mp < 10 { mp + 3 } else { mp - 9 }) as u32;
    (if m <= 2 { y + 1 } else { y }, m, d)
}

fn ymd_hms(secs: i64) -> (i64, u32, u32, u32, u32, u32) {
    let days = secs.div_euclid(86_400);
    let rem = secs.rem_euclid(86_400);
    let (y, m, d) = civil_from_days(days);
    let h = (rem / 3600) as u32;
    let mi = ((rem % 3600) / 60) as u32;
    let s = (rem % 60) as u32;
    (y, m, d, h, mi, s)
}

/// 毫秒时间戳 → RFC3339 UTC 字符串。
pub fn iso_from_millis(ms: i64) -> String {
    let secs = ms.div_euclid(1000);
    let milli = ms.rem_euclid(1000);
    let (y, m, d, h, mi, s) = ymd_hms(secs);
    format!(
        "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}.{:03}Z",
        y, m, d, h, mi, s, milli
    )
}

/// 当前 UTC 毫秒时间戳。
pub fn now_ms() -> i64 {
    let (secs, ms) = now_unix_millis();
    secs * 1000 + ms
}

/// RFC3339 UTC 时间，例如 2026-12-31T09:10:11.123Z。
pub fn iso_now() -> String {
    let (secs, ms) = now_unix_millis();
    let (y, m, d, h, mi, s) = ymd_hms(secs);
    format!(
        "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}.{:03}Z",
        y, m, d, h, mi, s, ms
    )
}

/// 备份目录时间戳（UTC）：YYYYMMDD-HHMMSS-mmm。
pub fn stamp_utc() -> String {
    let (secs, ms) = now_unix_millis();
    let (y, m, d, h, mi, s) = ymd_hms(secs);
    format!("{:04}{:02}{:02}-{:02}{:02}{:02}-{:03}", y, m, d, h, mi, s, ms)
}
