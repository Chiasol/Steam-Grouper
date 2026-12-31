//! Steam 新版云存储文件（cloud-storage-namespace-1.json）里「自定义静态收藏集」的解析与写前计算。
//! 对应 Node 版 server/collection-format.js，保持同等语义。

use std::collections::{HashMap, HashSet};

use serde_json::{Map, Value};

use crate::error::SgError;
use crate::paths::normalize_name;

pub const COLLECTION_PREFIX: &str = "user-collections.";
pub const NAMESPACE_ID: &str = "1";
pub const UNION_METHOD_ID: &str = "union-collections";

/// 把 JSON 值按 JS `String(v)` 的大致语义转成字符串（仅用于 id / name / key / version）。
pub fn stringish(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Number(n) => n.to_string(),
        Value::Bool(b) => b.to_string(),
        _ => String::new(),
    }
}

fn value_to_f64(v: &Value) -> Option<f64> {
    match v {
        Value::Number(n) => n.as_f64(),
        Value::String(s) => s.trim().parse::<f64>().ok(),
        _ => None,
    }
}

fn to_int_value(v: &Value) -> Option<i64> {
    let n = match v {
        Value::Number(n) => {
            if let Some(i) = n.as_i64() {
                i as f64
            } else {
                n.as_f64()?
            }
        }
        Value::String(s) => s.trim().parse::<f64>().ok()?,
        _ => return None,
    };
    if n.is_finite() && n > 0.0 && n.fract() == 0.0 && n <= i64::MAX as f64 {
        Some(n as i64)
    } else {
        None
    }
}

pub fn sort_unique_numbers(list: &[i64]) -> Vec<i64> {
    let mut v: Vec<i64> = list.to_vec();
    v.sort_unstable();
    v.dedup();
    v
}

fn sort_unique_numbers_value(v: &Value) -> Vec<i64> {
    match v.as_array() {
        Some(arr) => {
            let mut out: Vec<i64> = arr.iter().filter_map(to_int_value).collect();
            out.sort_unstable();
            out.dedup();
            out
        }
        None => Vec::new(),
    }
}

/// entry 的 version 字段转数字（无效按 0）。
pub fn entry_version(entry: &Value) -> i64 {
    let Some(obj) = entry.as_object() else {
        return 0;
    };
    let Some(v) = obj.get("version") else {
        return 0;
    };
    match value_to_f64(v) {
        Some(n) if n.is_finite() && n > 0.0 => n.floor() as i64,
        _ => 0,
    }
}

#[derive(Debug, Clone)]
pub struct EditableCollection {
    pub key: String,
    #[allow(dead_code)]
    pub key_id: String,
    pub id: String,
    pub name: String,
    pub appids: Vec<i64>,
    pub payload: Map<String, Value>,
}

/// 解析单个可编辑静态收藏集；不是则返回 None。
pub fn parse_editable_collection(key: &str, entry: &Value) -> Option<EditableCollection> {
    if !key.starts_with(COLLECTION_PREFIX) {
        return None;
    }
    let key_id = &key[COLLECTION_PREFIX.len()..];
    if key_id.is_empty()
        || key_id == "favorite"
        || key_id == "hidden"
        || key_id.starts_with("from-tag-")
    {
        return None;
    }
    let obj = entry.as_object()?;
    if obj
        .get("is_deleted")
        .and_then(Value::as_bool)
        .unwrap_or(false)
    {
        return None;
    }
    let value_str = obj.get("value")?.as_str()?;
    let payload_val: Value = serde_json::from_str(value_str).ok()?;
    let payload = payload_val.as_object()?.clone();
    // 动态收藏集（filterSpec）没有 added 成员列表，不能改写成静态列表
    let added = payload.get("added")?;
    if !added.is_array() {
        return None;
    }
    let id = match payload.get("id") {
        Some(v) if !v.is_null() => stringish(v).trim().to_string(),
        _ => key_id.to_string(),
    };
    let id = if id.is_empty() {
        key_id.to_string()
    } else {
        id
    };
    let name = match payload.get("name") {
        Some(v) if !v.is_null() => stringish(v).trim().to_string(),
        _ => id.clone(),
    };
    let name = if name.is_empty() { id.clone() } else { name };

    let removed: HashSet<i64> =
        sort_unique_numbers_value(payload.get("removed").unwrap_or(&Value::Null))
            .into_iter()
            .collect();
    let appids = sort_unique_numbers_value(added)
        .into_iter()
        .filter(|n| !removed.contains(n))
        .collect();

    Some(EditableCollection {
        key: key.to_string(),
        key_id: key_id.to_string(),
        id,
        name,
        appids,
        payload,
    })
}

/// 从完整 pairs 里提取所有可编辑的静态收藏集（含空组）。
pub fn extract_editable_collections(pairs: &[Value]) -> Vec<EditableCollection> {
    let mut out = Vec::new();
    for pair in pairs {
        let Some(arr) = pair.as_array() else {
            continue;
        };
        if arr.len() < 2 {
            continue;
        }
        let key = stringish(&arr[0]);
        if let Some(c) = parse_editable_collection(&key, &arr[1]) {
            out.push(c);
        }
    }
    out
}

fn base64url(data: &[u8]) -> String {
    const ALPHABET: &[u8; 64] =
        b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    let mut out = String::with_capacity((data.len() * 4 + 2) / 3);
    let mut i = 0;
    while i < data.len() {
        let b0 = data[i] as u32;
        let b1 = if i + 1 < data.len() {
            data[i + 1] as u32
        } else {
            0
        };
        let b2 = if i + 2 < data.len() {
            data[i + 2] as u32
        } else {
            0
        };
        let n = (b0 << 16) | (b1 << 8) | b2;
        out.push(ALPHABET[((n >> 18) & 63) as usize] as char);
        out.push(ALPHABET[((n >> 12) & 63) as usize] as char);
        if i + 1 < data.len() {
            out.push(ALPHABET[((n >> 6) & 63) as usize] as char);
        }
        if i + 2 < data.len() {
            out.push(ALPHABET[(n & 63) as usize] as char);
        }
        i += 3;
    }
    out
}

fn new_collection_id(taken: &HashSet<String>) -> Result<String, SgError> {
    for _ in 0..50 {
        let id = format!("uc-{}", base64url(&crate::util::random_bytes(9)));
        if !taken.contains(&format!("{}{}", COLLECTION_PREFIX, id)) {
            return Ok(id);
        }
    }
    Err(SgError::new("ID_CONFLICT", "无法生成不冲突的收藏集 ID"))
}

#[derive(Debug, Clone, Default)]
pub struct DesiredCollection {
    pub id: Option<String>,
    pub name: String,
    pub appids: Vec<i64>,
}

#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CollectionSummary {
    pub id: String,
    pub name: String,
    pub appids: Vec<i64>,
}

#[derive(Debug, Clone, Default, serde::Serialize)]
pub struct PlanStats {
    pub created: Vec<String>,
    pub updated: Vec<String>,
    pub deleted: Vec<String>,
    pub unchanged: Vec<String>,
}

#[derive(Debug, Clone)]
pub struct PlanResult {
    pub pairs: Vec<Value>,
    pub changed: bool,
    pub stats: PlanStats,
    pub deleted_keys: Vec<String>,
    pub changed_keys: Vec<String>,
    pub modified: Vec<String>,
    pub namespace_version: Option<String>,
    pub collections: Vec<CollectionSummary>,
}

struct DesiredNorm {
    id: String,
    name: String,
    appids: Vec<i64>,
}

fn build_entry(
    key: &str,
    payload: &Map<String, Value>,
    version: i64,
    now: i64,
    previous: Option<&Value>,
) -> Value {
    let mut m = Map::new();
    m.insert("key".into(), Value::String(key.to_string()));
    m.insert("timestamp".into(), Value::from(now));
    m.insert(
        "value".into(),
        Value::String(serde_json::to_string(&Value::Object(payload.clone())).unwrap_or_default()),
    );
    m.insert("version".into(), Value::String(version.to_string()));
    let prev = previous.and_then(Value::as_object);
    let crm = prev
        .and_then(|o| o.get("conflictResolutionMethod"))
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .unwrap_or("custom");
    let smi = prev
        .and_then(|o| o.get("strMethodId"))
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .unwrap_or(UNION_METHOD_ID);
    m.insert(
        "conflictResolutionMethod".into(),
        Value::String(crm.to_string()),
    );
    m.insert("strMethodId".into(), Value::String(smi.to_string()));
    Value::Object(m)
}

fn build_tombstone(key: &str, version: i64, now: i64) -> Value {
    let mut m = Map::new();
    m.insert("key".into(), Value::String(key.to_string()));
    m.insert("timestamp".into(), Value::from(now));
    m.insert("is_deleted".into(), Value::Bool(true));
    m.insert("version".into(), Value::String(version.to_string()));
    Value::Object(m)
}

fn same_membership(existing: &EditableCollection, d: &DesiredNorm) -> bool {
    existing.name == d.name && existing.appids == d.appids
}

/// 计算一次完整改写（不写盘）。返回计划结果与统计。
pub fn plan_namespace_write(
    pairs: &[Value],
    desired: &[DesiredCollection],
    preserve_names: &[String],
    modified: &[String],
    namespace_version: i64,
    now: i64,
    gen_id: Option<&dyn Fn(&HashSet<String>) -> String>,
) -> Result<PlanResult, SgError> {
    let preserve: HashSet<String> = preserve_names
        .iter()
        .map(|n| normalize_name(n))
        .filter(|n| !n.is_empty())
        .collect();

    let mut desired_list: Vec<DesiredNorm> = Vec::new();
    let mut seen_names: HashSet<String> = HashSet::new();
    for raw in desired {
        let name = normalize_name(&raw.name);
        if name.is_empty() {
            return Err(SgError::new("BAD_GROUP_NAME", "目标分组名为空"));
        }
        let key_name = name.to_lowercase();
        if seen_names.contains(&key_name) {
            return Err(SgError::new(
                "DUPLICATE_GROUP",
                format!("目标分组有重名：「{}」", name),
            ));
        }
        if preserve.contains(&name) {
            return Err(SgError::new(
                "NAME_CONFLICT",
                format!("分组「{}」在忽略名单里，不能被自动分组改写", name),
            ));
        }
        seen_names.insert(key_name);
        let id = raw
            .id
            .as_deref()
            .map(str::trim)
            .unwrap_or("")
            .to_string();
        desired_list.push(DesiredNorm {
            id,
            name,
            appids: sort_unique_numbers(&raw.appids),
        });
    }

    // 现有可编辑项，按文件顺序
    let mut existing: Vec<(usize, EditableCollection)> = Vec::new();
    for (i, pair) in pairs.iter().enumerate() {
        let Some(arr) = pair.as_array() else {
            continue;
        };
        if arr.len() < 2 {
            continue;
        }
        let key = stringish(&arr[0]);
        if let Some(c) = parse_editable_collection(&key, &arr[1]) {
            existing.push((i, c));
        }
    }

    let preserved_pairs: HashSet<usize> = existing
        .iter()
        .filter(|(_, c)| preserve.contains(&normalize_name(&c.name)))
        .map(|(idx, _)| *idx)
        .collect();
    let pair_to_existing: HashMap<usize, usize> = existing
        .iter()
        .enumerate()
        .map(|(ei, (pi, _))| (*pi, ei))
        .collect();

    // 匹配：先按 id，再按名称（仅未保留项）
    let mut matched: HashMap<usize, usize> = HashMap::new(); // pair_index -> desired index
    let mut used_desired: HashSet<usize> = HashSet::new();
    for (di, d) in desired_list.iter().enumerate() {
        if d.id.is_empty() {
            continue;
        }
        if let Some((pi, _)) = existing
            .iter()
            .find(|(pi, c)| !preserved_pairs.contains(pi) && c.id == d.id && !matched.contains_key(pi))
        {
            matched.insert(*pi, di);
            used_desired.insert(di);
        }
    }
    for (di, d) in desired_list.iter().enumerate() {
        if used_desired.contains(&di) {
            continue;
        }
        if let Some((pi, _)) = existing.iter().find(|(pi, c)| {
            !preserved_pairs.contains(pi) && c.name == d.name && !matched.contains_key(pi)
        }) {
            matched.insert(*pi, di);
            used_desired.insert(di);
        }
    }

    let mut max_version = namespace_version.max(0);
    for pair in pairs {
        if let Some(arr) = pair.as_array() {
            if arr.len() >= 2 && arr[1].is_object() {
                max_version = max_version.max(entry_version(&arr[1]));
            }
        }
    }
    let mut next_version = max_version + 1;

    let mut taken_keys: HashSet<String> = HashSet::new();
    for pair in pairs {
        if let Some(arr) = pair.as_array() {
            if !arr.is_empty() && !arr[0].is_null() {
                taken_keys.insert(stringish(&arr[0]));
            }
        }
    }

    let mut result: Vec<Value> = Vec::with_capacity(pairs.len() + desired_list.len());
    let mut stats = PlanStats::default();
    let mut deleted_keys: Vec<String> = Vec::new();
    let mut changed_keys: Vec<String> = Vec::new();
    let mut processed_desired: HashSet<usize> = HashSet::new();

    for (i, pair) in pairs.iter().enumerate() {
        let Some(arr) = pair.as_array() else {
            result.push(pair.clone());
            continue;
        };
        if arr.len() < 2 {
            result.push(pair.clone());
            continue;
        }
        let key = stringish(&arr[0]);
        let entry = &arr[1];
        let Some(entry_obj) = entry.as_object() else {
            result.push(pair.clone());
            continue;
        };
        if entry_obj
            .get("is_deleted")
            .and_then(Value::as_bool)
            .unwrap_or(false)
        {
            result.push(pair.clone());
            continue;
        }
        let Some(&ei) = pair_to_existing.get(&i) else {
            // 非收藏数据（或动态/旧标签等）：原样保留
            result.push(pair.clone());
            continue;
        };
        if preserved_pairs.contains(&i) {
            result.push(pair.clone());
            continue;
        }
        let Some(&di) = matched.get(&i) else {
            // 不在目标状态里 → 墓碑删除
            let ts = build_tombstone(&key, next_version, now);
            next_version += 1;
            let ex = &existing[ei].1;
            stats.deleted.push(ex.name.clone());
            deleted_keys.push(key.clone());
            changed_keys.push(key.clone());
            result.push(Value::Array(vec![Value::String(key), ts]));
            continue;
        };
        processed_desired.insert(di);
        let d = &desired_list[di];
        let ex = &existing[ei].1;
        if same_membership(ex, d) {
            result.push(pair.clone());
            stats.unchanged.push(d.name.clone());
            continue;
        }
        let mut payload = ex.payload.clone();
        payload.insert("id".into(), Value::String(ex.id.clone()));
        payload.insert("name".into(), Value::String(d.name.clone()));
        payload.insert(
            "added".into(),
            Value::Array(d.appids.iter().map(|n| Value::from(*n)).collect()),
        );
        payload.insert("removed".into(), Value::Array(vec![]));
        let new_entry = build_entry(&key, &payload, next_version, now, Some(entry));
        next_version += 1;
        stats.updated.push(d.name.clone());
        changed_keys.push(key.clone());
        result.push(Value::Array(vec![Value::String(key), new_entry]));
    }

    // 新建收藏集（按 desired 顺序追加）
    for (di, d) in desired_list.iter().enumerate() {
        if processed_desired.contains(&di) {
            continue;
        }
        let id = match gen_id {
            Some(f) => f(&taken_keys),
            None => new_collection_id(&taken_keys)?,
        };
        let cid = if id.starts_with("uc-") {
            id.clone()
        } else {
            format!("uc-{}", id)
        };
        let key = format!("{}{}", COLLECTION_PREFIX, cid);
        if taken_keys.contains(&key) {
            return Err(SgError::new(
                "ID_CONFLICT",
                format!("新收藏集 ID 冲突：{}", cid),
            ));
        }
        taken_keys.insert(key.clone());
        let mut payload = Map::new();
        payload.insert("id".into(), Value::String(cid));
        payload.insert("name".into(), Value::String(d.name.clone()));
        payload.insert(
            "added".into(),
            Value::Array(d.appids.iter().map(|n| Value::from(*n)).collect()),
        );
        payload.insert("removed".into(), Value::Array(vec![]));
        let new_entry = build_entry(&key, &payload, next_version, now, None);
        next_version += 1;
        stats.created.push(d.name.clone());
        changed_keys.push(key.clone());
        result.push(Value::Array(vec![Value::String(key), new_entry]));
    }

    let changed = !changed_keys.is_empty();
    let mut next_modified: Vec<String> = modified.to_vec();
    if changed {
        for k in &changed_keys {
            if !next_modified.contains(k) {
                next_modified.push(k.clone());
            }
        }
    }
    let collections: Vec<CollectionSummary> = extract_editable_collections(&result)
        .into_iter()
        .map(|c| CollectionSummary {
            id: c.id,
            name: c.name,
            appids: c.appids,
        })
        .collect();
    let namespace_version_out = if changed {
        Some((next_version - 1).to_string())
    } else {
        None
    };

    Ok(PlanResult {
        pairs: result,
        changed,
        stats,
        deleted_keys,
        changed_keys,
        modified: next_modified,
        namespace_version: namespace_version_out,
        collections,
    })
}

/// 回读校验：期望的收藏集都在、名称/成员正确，且被删的 key 都成了墓碑。
pub fn verify_namespace_write(
    pairs: &[Value],
    desired: &[DesiredCollection],
    deleted: &[(String, String)],
) -> Result<(), String> {
    let editable = extract_editable_collections(pairs);
    for d in desired {
        let name = normalize_name(&d.name);
        let appids = sort_unique_numbers(&d.appids);
        let wanted_id = d.id.as_deref().map(str::trim).unwrap_or("");
        let mut hit = if !wanted_id.is_empty() {
            editable.iter().find(|c| c.id == wanted_id)
        } else {
            None
        };
        if hit.is_none() {
            hit = editable.iter().find(|c| c.name == name);
        }
        let Some(hit) = hit else {
            return Err(format!("回读时找不到分组「{}」", name));
        };
        if hit.name != name {
            return Err(format!("分组「{}」名称写入不一致", name));
        }
        if hit.appids != appids {
            return Err(format!("分组「{}」成员与预期不一致", name));
        }
    }
    if !deleted.is_empty() {
        let alive: HashSet<&str> = editable.iter().map(|c| c.key.as_str()).collect();
        for (id, name) in deleted {
            let key = if id.starts_with(COLLECTION_PREFIX) {
                id.clone()
            } else {
                format!("{}{}", COLLECTION_PREFIX, id)
            };
            if alive.contains(key.as_str()) {
                return Err(format!("旧分组「{}」未删除干净", name));
            }
        }
    }
    Ok(())
}

/// 读取命名空间文件文本 → pairs（顶层必须是数组，否则抛错，避免损坏文件被覆盖）。
pub fn parse_namespace_pairs(text: &str) -> Result<Vec<Value>, SgError> {
    if text.trim().is_empty() {
        return Err(SgError::bad_storage("Steam 云端存储文件为空，拒绝改写"));
    }
    let data: Value = serde_json::from_str(text).map_err(|e| {
        SgError::bad_storage(format!(
            "Steam 云端存储文件不是合法 JSON（{}），拒绝改写",
            e
        ))
    })?;
    match data {
        Value::Array(arr) => Ok(arr),
        _ => Err(SgError::bad_storage(
            "Steam 云端存储文件顶层不是数组，拒绝改写",
        )),
    }
}

/// 从 cloud-storage-namespaces.json 里取 namespace 1 的版本水位。
pub fn namespace_version_from_record(records: &[Value]) -> i64 {
    let mut best = 0;
    for rec in records {
        let Some(arr) = rec.as_array() else {
            continue;
        };
        if arr.len() < 2 {
            continue;
        }
        if stringish(&arr[0]) != NAMESPACE_ID {
            continue;
        }
        if let Some(n) = value_to_f64(&arr[1]) {
            if n.is_finite() {
                best = best.max(n.floor() as i64);
            }
        }
    }
    best
}

/// 更新 cloud-storage-namespaces.json 中 namespace 1 的版本水位（保留其他记录）。
pub fn with_namespace_version(records: &[Value], version: &str) -> Vec<Value> {
    let mut found = false;
    let mut out: Vec<Value> = Vec::with_capacity(records.len() + 1);
    for rec in records {
        if let Some(arr) = rec.as_array() {
            if arr.len() >= 2 && stringish(&arr[0]) == NAMESPACE_ID {
                found = true;
                out.push(Value::Array(vec![
                    arr[0].clone(),
                    Value::String(version.to_string()),
                ]));
                continue;
            }
        }
        out.push(rec.clone());
    }
    if !found {
        out.push(Value::Array(vec![
            Value::from(1),
            Value::String(version.to_string()),
        ]));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn entry(payload: Value, version: i64) -> Value {
        let id = payload["id"].as_str().unwrap();
        json!({
            "key": format!("{}{}", COLLECTION_PREFIX, id),
            "timestamp": 100,
            "value": payload.to_string(),
            "version": version.to_string(),
            "conflictResolutionMethod": "custom",
            "strMethodId": "union-collections",
        })
    }

    fn pair(payload: Value, version: i64) -> Value {
        let id = payload["id"].as_str().unwrap();
        Value::Array(vec![
            Value::String(format!("{}{}", COLLECTION_PREFIX, id)),
            entry(payload, version),
        ])
    }

    fn find_pair<'a>(pairs: &'a [Value], key: &str) -> Option<&'a Value> {
        pairs.iter().find_map(|p| {
            let arr = p.as_array()?;
            if arr.len() >= 2 && arr[0].as_str() == Some(key) {
                Some(&arr[1])
            } else {
                None
            }
        })
    }

    #[test]
    fn plan_updates_creates_tombstones_and_preserves() {
        let pairs = vec![
            json!(["some-other-key", {"key": "some-other-key", "value": "not-a-collection", "version": "3"}]),
            pair(json!({"id":"favorite","name":"收藏夹","added":[1],"removed":[]}), 4),
            pair(json!({"id":"hidden","name":"已隐藏","added":[2],"removed":[]}), 5),
            pair(json!({"id":"uc-a","name":"Old A","added":[1,2],"removed":[2],"color":"blue"}), 6),
            pair(json!({"id":"uc-b","name":"Old B","added":[3],"removed":[]}), 7),
            pair(json!({"id":"uc-c","name":"Keep Me","added":[4],"removed":[]}), 8),
            pair(json!({"id":"uc-keep","name":"Untouched","added":[9,8],"removed":[]}), 9),
            json!(["user-collections.uc-dyn", {"key":"user-collections.uc-dyn","value":"{\"id\":\"uc-dyn\",\"name\":\"动态\",\"filterSpec\":{}}","version":"10"}]),
            json!(["user-collections.uc-dead", {"key":"user-collections.uc-dead","is_deleted":true,"timestamp":1,"version":"11"}]),
        ];
        let desired = vec![
            DesiredCollection { id: None, name: "Old A".into(), appids: vec![1, 1] },
            DesiredCollection { id: None, name: "New Group".into(), appids: vec![5, 5, 3] },
            DesiredCollection { id: None, name: "Untouched".into(), appids: vec![9, 8] },
        ];
        let gen = |_t: &HashSet<String>| "uc-new1".to_string();
        let res = plan_namespace_write(
            &pairs,
            &desired,
            &["收藏夹".into(), "已隐藏".into(), "Keep Me".into()],
            &["pending-key".into(), "user-collections.uc-x".into()],
            12,
            2000,
            Some(&gen),
        )
        .unwrap();

        assert!(res.changed);
        assert_eq!(res.stats.created, vec!["New Group"]);
        assert!(res.stats.updated.is_empty());
        assert_eq!(res.stats.deleted, vec!["Old B"]);
        let mut unchanged = res.stats.unchanged.clone();
        unchanged.sort();
        assert_eq!(unchanged, vec!["Old A", "Untouched"]);

        // Old A 有效成员没变：原条目原样保留，不消耗版本
        assert_eq!(find_pair(&res.pairs, "user-collections.uc-a").unwrap(), &pairs[3].as_array().unwrap()[1]);

        // Old B → 墓碑版本 13
        let tomb = find_pair(&res.pairs, "user-collections.uc-b").unwrap();
        assert_eq!(
            tomb,
            &json!({"key":"user-collections.uc-b","timestamp":2000,"is_deleted":true,"version":"13"})
        );

        // 新建分组：版本 14
        let created_key = "user-collections.uc-new1";
        let new_entry = find_pair(&res.pairs, created_key).unwrap();
        assert_eq!(new_entry["version"], "14");
        assert_eq!(new_entry["timestamp"], 2000);
        assert_eq!(new_entry["key"], created_key);
        assert_eq!(
            serde_json::from_str::<Value>(new_entry["value"].as_str().unwrap()).unwrap(),
            json!({"id":"uc-new1","name":"New Group","added":[3,5],"removed":[]})
        );
        assert_eq!(res.namespace_version.as_deref(), Some("14"));
        assert_eq!(
            res.modified,
            vec![
                "pending-key",
                "user-collections.uc-x",
                "user-collections.uc-b",
                created_key
            ]
        );

        // 保留项、动态收藏集、旧墓碑、非收藏数据原样
        assert_eq!(find_pair(&res.pairs, "user-collections.favorite").unwrap(), &pairs[1].as_array().unwrap()[1]);
        assert_eq!(find_pair(&res.pairs, "user-collections.uc-c").unwrap(), &pairs[5].as_array().unwrap()[1]);
        assert_eq!(find_pair(&res.pairs, "user-collections.uc-dyn").unwrap(), &pairs[7].as_array().unwrap()[1]);
        assert_eq!(find_pair(&res.pairs, "user-collections.uc-dead").unwrap(), &pairs[8].as_array().unwrap()[1]);
        assert_eq!(res.pairs[0], pairs[0]);

        let mut names: Vec<_> = res.collections.iter().map(|c| c.name.clone()).collect();
        names.sort();
        assert_eq!(names, vec!["Keep Me", "New Group", "Old A", "Untouched"]);
    }

    #[test]
    fn plan_updates_existing_group_and_rename_by_id() {
        let pairs = vec![
            pair(json!({"id":"uc-a","name":"Old","added":[1,2],"removed":[2],"extraField":{"keep":true}}), 5),
            pair(json!({"id":"uc-b","name":"Rename Me","added":[3],"removed":[]}), 6),
        ];
        let desired = vec![
            DesiredCollection { id: None, name: "Old".into(), appids: vec![1, 2, 4] },
            DesiredCollection { id: Some("uc-b".into()), name: "New Name".into(), appids: vec![3] },
        ];
        let res = plan_namespace_write(&pairs, &desired, &[], &[], 0, 3000, None).unwrap();
        assert!(res.changed);
        let mut updated = res.stats.updated.clone();
        updated.sort();
        assert_eq!(updated, vec!["New Name", "Old"]);

        let a = find_pair(&res.pairs, "user-collections.uc-a").unwrap();
        assert_eq!(a["version"], "7");
        assert_eq!(
            serde_json::from_str::<Value>(a["value"].as_str().unwrap()).unwrap(),
            json!({"id":"uc-a","name":"Old","added":[1,2,4],"removed":[],"extraField":{"keep":true}})
        );

        let b = find_pair(&res.pairs, "user-collections.uc-b").unwrap();
        assert_eq!(b["key"], "user-collections.uc-b");
        let b_val: Value = serde_json::from_str(b["value"].as_str().unwrap()).unwrap();
        assert_eq!(b_val["id"], "uc-b");
        assert_eq!(b_val["name"], "New Name");
        assert_eq!(b["version"], "8");
        assert_eq!(res.namespace_version.as_deref(), Some("8"));
    }

    #[test]
    fn plan_no_change_keeps_everything() {
        let pairs = vec![pair(json!({"id":"uc-a","name":"A","added":[1],"removed":[]}), 5)];
        let desired = vec![DesiredCollection { id: None, name: "A".into(), appids: vec![1] }];
        let res = plan_namespace_write(&pairs, &desired, &[], &["pending".into()], 9, 4000, None).unwrap();
        assert!(!res.changed);
        assert_eq!(res.stats.unchanged, vec!["A"]);
        assert_eq!(res.modified, vec!["pending"]);
        assert!(res.namespace_version.is_none());
        assert_eq!(res.pairs[0], pairs[0]);
    }

    #[test]
    fn plan_rejects_bad_desired() {
        let pairs = vec![pair(json!({"id":"favorite","name":"收藏夹","added":[1],"removed":[]}), 1)];
        let dup = vec![
            DesiredCollection { id: None, name: "A".into(), appids: vec![1] },
            DesiredCollection { id: None, name: "A".into(), appids: vec![2] },
        ];
        assert_eq!(plan_namespace_write(&pairs, &dup, &[], &[], 0, 1, None).unwrap_err().code, "DUPLICATE_GROUP");
        let empty = vec![DesiredCollection { id: None, name: "  ".into(), appids: vec![1] }];
        assert_eq!(plan_namespace_write(&pairs, &empty, &[], &[], 0, 1, None).unwrap_err().code, "BAD_GROUP_NAME");
        let conflict = vec![DesiredCollection { id: None, name: "收藏夹".into(), appids: vec![1] }];
        assert_eq!(
            plan_namespace_write(&pairs, &conflict, &["收藏夹".into()], &[], 0, 1, None).unwrap_err().code,
            "NAME_CONFLICT"
        );
    }

    #[test]
    fn extract_editable_skips_special_entries_and_keeps_empty() {
        let pairs = vec![
            pair(json!({"id":"favorite","name":"收藏夹","added":[1],"removed":[]}), 1),
            pair(json!({"id":"hidden","name":"已隐藏","added":[2],"removed":[]}), 1),
            json!(["user-collections.from-tag-x", {"value":"{\"id\":\"x\",\"name\":\"旧标签\",\"added\":[3],\"removed\":[]}"}]),
            json!(["user-collections.uc-dyn", {"value":"{\"id\":\"uc-dyn\",\"name\":\"动态\",\"filterSpec\":{\"a\":1}}"}]),
            json!(["user-collections.uc-dead", {"key":"user-collections.uc-dead","is_deleted":true}]),
            pair(json!({"id":"uc-empty","name":"空组","added":[],"removed":[]}), 1),
            json!(["not-a-collection", {"value":"x"}]),
            json!("junk"),
        ];
        let list: Vec<_> = extract_editable_collections(&pairs)
            .into_iter()
            .map(|c| (c.id, c.name, c.appids))
            .collect();
        assert_eq!(list, vec![("uc-empty".to_string(), "空组".to_string(), vec![])]);
    }

    #[test]
    fn namespace_helpers_and_verify() {
        assert_eq!(parse_namespace_pairs("").unwrap_err().code, "BAD_STORAGE_FILE");
        assert_eq!(parse_namespace_pairs("{bad").unwrap_err().code, "BAD_STORAGE_FILE");
        assert_eq!(parse_namespace_pairs("{\"a\":1}").unwrap_err().code, "BAD_STORAGE_FILE");
        assert!(parse_namespace_pairs(" [] ").unwrap().is_empty());

        let rec = vec![json!([1, "10"]), json!(["2", "99"]), json!([1, "12"])];
        assert_eq!(namespace_version_from_record(&rec), 12);
        assert_eq!(namespace_version_from_record(&[json!(["3", "9"])]), 0);
        assert_eq!(with_namespace_version(&[json!([2, "5"])], "17"), vec![json!([2, "5"]), json!([1, "17"])]);
        assert_eq!(
            with_namespace_version(&[json!([1, "10"]), json!([2, "5"])], "18"),
            vec![json!([1, "18"]), json!([2, "5"])]
        );

        let pairs = vec![pair(json!({"id":"uc-a","name":"A","added":[1],"removed":[]}), 1)];
        let desired_ok = vec![DesiredCollection { id: None, name: "A".into(), appids: vec![1] }];
        assert!(verify_namespace_write(&pairs, &desired_ok, &[]).is_ok());
        let desired_bad = vec![DesiredCollection { id: None, name: "A".into(), appids: vec![1, 2] }];
        assert!(verify_namespace_write(&pairs, &desired_bad, &[]).is_err());
        assert!(verify_namespace_write(&pairs, &[], &[("uc-a".into(), "A".into())]).is_err());
    }
}
