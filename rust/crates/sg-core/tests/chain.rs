//! 垂直切片集成测试：写入 Steam 与撤销链（对应 Node 版 collection-format / steam-write / undo 测试）。

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Once;

use serde_json::{json, Value};
use sg_core::apply::{apply_games, ApplyMode, ApplyOp, ApplyOptions};
use sg_core::backups::{list_backups, MAIN_FILE, MODIFIED_FILE, NAMESPACES_FILE};
use sg_core::collection::{
    extract_editable_collections, parse_namespace_pairs, DesiredCollection,
};
use sg_core::paths::{cloud_storage_paths, StoragePaths};
use sg_core::steam_write::{
    read_managed_collections, restore_steam_backup, write_steam_collections, RestoreOptions,
    WriteOptions,
};
use sg_core::store::load_store;
use sg_core::undo::{restore_from_backup, undo_apply, RestoreChainOptions, UndoOptions};

const STEAM_ID: &str = "76561198012345678";
const ACCOUNT: &str = "52079950";
const ALLOW_RUNNING: &str = "SG_ALLOW_STEAM_RUNNING";

static TMP_SEQ: AtomicU64 = AtomicU64::new(0);

struct TempDir {
    path: PathBuf,
}

impl TempDir {
    fn new() -> Self {
        let n = TMP_SEQ.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!("sg-rs-test-{}-{}", std::process::id(), n));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path).unwrap();
        Self { path }
    }
    fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

fn allow_running() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        std::env::set_var(ALLOW_RUNNING, "1");
        std::env::remove_var("SG_STEAM_PATH");
        std::env::remove_var("SG_DATA_DIR");
    });
}

fn coll_pair(id: &str, name: &str, added: &[i64], version: i64) -> Value {
    let key = format!("user-collections.{}", id);
    let payload = json!({"id": id, "name": name, "added": added, "removed": []});
    json!([
        key,
        {
            "key": key,
            "timestamp": 100,
            "value": payload.to_string(),
            "version": version.to_string(),
            "conflictResolutionMethod": "custom",
            "strMethodId": "union-collections",
        }
    ])
}

struct Fixture {
    _tmp: TempDir,
    root: PathBuf,
    steam: PathBuf,
    backup_root: PathBuf,
    data_dir: PathBuf,
    main_path: PathBuf,
    modified_path: PathBuf,
    namespaces_path: PathBuf,
    main_text: String,
}

impl Fixture {
    fn paths(&self) -> StoragePaths {
        cloud_storage_paths(Some(&self.steam), Some(STEAM_ID), None).unwrap()
    }
}

fn setup_fake_steam(with_aux: bool) -> Fixture {
    allow_running();
    let tmp = TempDir::new();
    let root = tmp.path().to_path_buf();
    let steam = root.join("Steam");
    let dir = steam
        .join("userdata")
        .join(ACCOUNT)
        .join("config")
        .join("cloudstorage");
    fs::create_dir_all(&dir).unwrap();

    let main = json!([
        ["some-other-key", {"key": "some-other-key", "value": "x", "version": "2"}],
        coll_pair("favorite", "收藏夹", &[999], 3),
        coll_pair("uc-g1", "G1", &[1, 2], 4),
        coll_pair("uc-g2", "G2", &[3], 5),
        ["user-collections.uc-dyn", {"key": "user-collections.uc-dyn", "timestamp": 1, "version": "6", "value": json!({"id":"uc-dyn","name":"Dynamic","filterSpec":{"type":"genre"}}).to_string()}],
    ]);
    let main_text = serde_json::to_string(&main).unwrap();
    let main_path = dir.join(MAIN_FILE);
    let modified_path = dir.join(MODIFIED_FILE);
    let namespaces_path = dir.join(NAMESPACES_FILE);
    fs::write(&main_path, &main_text).unwrap();
    if with_aux {
        fs::write(&modified_path, serde_json::to_string(&json!(["pending-key"])).unwrap()).unwrap();
        fs::write(
            &namespaces_path,
            serde_json::to_string(&json!([[1, "50"], [3, "9"]])).unwrap(),
        )
        .unwrap();
    }
    let backup_root = root.join("backups");
    let data_dir = root.join("data");
    Fixture {
        _tmp: tmp,
        root,
        steam,
        backup_root,
        data_dir,
        main_path,
        modified_path,
        namespaces_path,
        main_text,
    }
}

fn names_in(file: &Path) -> Vec<String> {
    let text = fs::read_to_string(file).unwrap();
    let pairs = parse_namespace_pairs(&text).unwrap();
    let mut out: Vec<String> = extract_editable_collections(&pairs)
        .into_iter()
        .map(|c| {
            format!(
                "{}:{}",
                c.name,
                c.appids
                    .iter()
                    .map(|n| n.to_string())
                    .collect::<Vec<_>>()
                    .join(",")
            )
        })
        .collect();
    out.sort();
    out
}

fn desired(name: &str, appids: &[i64]) -> DesiredCollection {
    DesiredCollection {
        id: None,
        name: name.to_string(),
        appids: appids.to_vec(),
    }
}

#[test]
fn write_creates_backup_sidecars_and_restores() {
    let f = setup_fake_steam(true);
    let paths = f.paths();
    let res = write_steam_collections(&WriteOptions {
        paths: paths.clone(),
        desired: vec![
            desired("G1", &[1, 2, 7]),
            desired("New Group", &[4]),
            desired("Empty One", &[]),
        ],
        preserve_names: vec!["收藏夹".into()],
        reason: "单元测试写入".into(),
        backup_root: f.backup_root.clone(),
        require_closed: false,
        now_seconds: Some(1_700_000_000),
    })
    .unwrap();

    assert!(res.ok && res.changed);
    assert_eq!(res.stats.updated, vec!["G1"]);
    let mut created = res.stats.created.clone();
    created.sort();
    assert_eq!(created, vec!["Empty One", "New Group"]);
    assert_eq!(res.stats.deleted, vec!["G2"]);
    let backup = res.backup.clone().expect("应生成备份");
    assert!(Path::new(&backup.dir).join(MAIN_FILE).exists());
    assert_eq!(
        fs::read_to_string(Path::new(&backup.dir).join(MAIN_FILE)).unwrap(),
        f.main_text
    );

    assert_eq!(
        names_in(&f.main_path),
        vec!["Empty One:", "G1:1,2,7", "New Group:4"]
    );

    // 非收藏数据、动态收藏集、收藏夹原样保留
    let pairs = parse_namespace_pairs(&fs::read_to_string(&f.main_path).unwrap()).unwrap();
    assert!(pairs.iter().any(|p| p[0] == "some-other-key"));
    assert!(pairs.iter().any(|p| p[0] == "user-collections.uc-dyn"));
    let fav = pairs
        .iter()
        .find_map(|p| {
            let a = p.as_array()?;
            (a[0] == "user-collections.favorite").then(|| a[1].clone())
        })
        .unwrap();
    let fav_val: Value = serde_json::from_str(fav["value"].as_str().unwrap()).unwrap();
    assert_eq!(fav_val["added"], json!([999]));
    assert_eq!(fav["version"], "3");

    // 被删除的 G2 写成墓碑
    let tomb = pairs
        .iter()
        .find_map(|p| {
            let a = p.as_array()?;
            (a[0] == "user-collections.uc-g2").then(|| a[1].clone())
        })
        .unwrap();
    assert_eq!(tomb["is_deleted"], true);
    assert!(tomb.get("value").is_none());
    assert!(tomb["version"].as_str().unwrap().parse::<i64>().unwrap() > 50);

    // 侧车：modified 合并旧待上传项 + 本次改动 key；namespaces 的 namespace 1 更新到最高版本
    let modified: Value =
        serde_json::from_str(&fs::read_to_string(&f.modified_path).unwrap()).unwrap();
    let mod_list: Vec<String> = modified
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_str().unwrap().to_string())
        .collect();
    assert!(mod_list.contains(&"pending-key".to_string()));
    for key in &res.changed_keys {
        assert!(mod_list.contains(key));
    }
    let namespaces: Value =
        serde_json::from_str(&fs::read_to_string(&f.namespaces_path).unwrap()).unwrap();
    let ns1 = namespaces
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r.as_array().unwrap()[0].to_string() == "\"1\"" || r.as_array().unwrap()[0] == 1)
        .unwrap();
    let max_ver = pairs
        .iter()
        .filter_map(|p| {
            let a = p.as_array()?;
            a.get(1)?.get("version")?.as_str()?.parse::<i64>().ok()
        })
        .max()
        .unwrap();
    assert_eq!(ns1.as_array().unwrap()[1].as_str().unwrap(), max_ver.to_string());
    let ns3 = namespaces
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r.as_array().unwrap()[0] == 3)
        .unwrap();
    assert_eq!(ns3, &json!([3, "9"]));

    // 再次写入同样目标：无变化、不产生新备份
    let res2 = write_steam_collections(&WriteOptions {
        paths: paths.clone(),
        desired: vec![
            desired("G1", &[1, 2, 7]),
            desired("New Group", &[4]),
            desired("Empty One", &[]),
        ],
        preserve_names: vec!["收藏夹".into()],
        reason: "再次写入".into(),
        backup_root: f.backup_root.clone(),
        require_closed: false,
        now_seconds: None,
    })
    .unwrap();
    assert!(!res2.changed);
    assert!(res2.backup.is_none());
    assert_eq!(list_backups(&f.backup_root).len(), 1);

    // 备份恢复：应回到最初的 G1 / G2，并再生成一份恢复前备份
    let restored = restore_steam_backup(&RestoreOptions {
        backup_id: res.backup.clone().unwrap().id,
        paths: paths.clone(),
        preserve_names: vec!["收藏夹".into()],
        backup_root: f.backup_root.clone(),
        require_closed: false,
    })
    .unwrap();
    assert_eq!(restored.restored_from, res.backup.unwrap().id);
    assert!(restored.write.changed);
    assert_eq!(names_in(&f.main_path), vec!["G1:1,2", "G2:3"]);

    let pairs_after = parse_namespace_pairs(&fs::read_to_string(&f.main_path).unwrap()).unwrap();
    let fav_after = pairs_after
        .iter()
        .find_map(|p| {
            let a = p.as_array()?;
            (a[0] == "user-collections.favorite").then(|| a[1].clone())
        })
        .unwrap();
    let fav_val_after: Value =
        serde_json::from_str(fav_after["value"].as_str().unwrap()).unwrap();
    assert_eq!(fav_val_after["added"], json!([999]));

    let backups = list_backups(&f.backup_root);
    assert_eq!(backups.len(), 2);
    assert_eq!(backups[0].id, restored.write.backup.clone().unwrap().id);
    assert!(backups[0].reason.contains("恢复备份"));
}

#[test]
fn write_without_aux_files_creates_sidecars() {
    let f = setup_fake_steam(false);
    let paths = f.paths();
    let (_state, managed) =
        read_managed_collections(&paths, &["收藏夹".to_string()]).unwrap();
    let managed_names: Vec<String> = managed
        .iter()
        .map(|c| format!("{}:{}", c.name, c.appids.iter().map(|n| n.to_string()).collect::<Vec<_>>().join(",")))
        .collect();
    assert_eq!(managed_names, vec!["G1:1,2", "G2:3"]);

    let res = write_steam_collections(&WriteOptions {
        paths: paths.clone(),
        desired: vec![
            DesiredCollection {
                id: Some("uc-g1".into()),
                name: "G1".into(),
                appids: vec![1, 2],
            },
            DesiredCollection {
                id: Some("uc-g2".into()),
                name: "G2".into(),
                appids: vec![3, 8],
            },
        ],
        preserve_names: vec!["收藏夹".into()],
        reason: "补侧车文件".into(),
        backup_root: f.backup_root.clone(),
        require_closed: false,
        now_seconds: None,
    })
    .unwrap();
    assert!(res.changed);
    let modified: Value =
        serde_json::from_str(&fs::read_to_string(&f.modified_path).unwrap()).unwrap();
    assert_eq!(modified, json!(["user-collections.uc-g2"]));
    let namespaces: Value =
        serde_json::from_str(&fs::read_to_string(&f.namespaces_path).unwrap()).unwrap();
    assert_eq!(namespaces, json!([[1, "7"]]));
}

#[test]
fn write_refuses_corrupt_file_and_bad_paths() {
    let f = setup_fake_steam(true);
    let paths = f.paths();
    fs::write(&f.main_path, "{broken").unwrap();
    let err = write_steam_collections(&WriteOptions {
        paths: paths.clone(),
        desired: vec![desired("G1", &[1])],
        preserve_names: vec![],
        reason: "损坏文件".into(),
        backup_root: f.backup_root.clone(),
        require_closed: false,
        now_seconds: None,
    })
    .unwrap_err();
    assert_eq!(err.code, "BAD_STORAGE_FILE");
    assert_eq!(fs::read_to_string(&f.main_path).unwrap(), "{broken");
    assert!(!f.backup_root.exists());

    // 账户 ID 非法
    let bad = cloud_storage_paths(Some(&f.steam), None, Some("../evil")).unwrap_err();
    assert_eq!(bad.code, "BAD_ACCOUNT");
    // 目录下没有 cloudstorage 文件
    let missing =
        cloud_storage_paths(Some(&f.root), Some(STEAM_ID), None).unwrap_err();
    assert_eq!(missing.code, "NO_CLOUDSTORAGE");
}

#[test]
fn restore_missing_backup_is_rejected() {
    let f = setup_fake_steam(true);
    let err = restore_steam_backup(&RestoreOptions {
        backup_id: "../etc/passwd".into(),
        paths: f.paths(),
        preserve_names: vec![],
        backup_root: f.backup_root.clone(),
        require_closed: false,
    })
    .unwrap_err();
    assert_eq!(err.code, "BAD_BACKUP");
}

fn apply_op(
    f: &Fixture,
    appid: i64,
    group: &str,
    mode: ApplyMode,
    now_seconds: Option<i64>,
) -> sg_core::apply::ApplyResult {
    apply_games(&ApplyOptions {
        paths: f.paths(),
        data_dir: f.data_dir.clone(),
        backup_root: f.backup_root.clone(),
        preserve_names: vec!["收藏夹".into()],
        ops: vec![ApplyOp {
            appid,
            name: format!("Game {}", appid),
            mode,
            to_group: group.to_string(),
        }],
        reason: None,
        now_seconds,
    })
    .unwrap()
}

#[test]
fn apply_move_and_single_undo_chain() {
    let f = setup_fake_steam(true);
    let first = apply_op(&f, 1, "G2", ApplyMode::Move, Some(1_700_000_100));
    assert!(first.message.contains("换组"), "message: {}", first.message);
    assert!(first.write.changed);
    assert_eq!(names_in(&f.main_path), vec!["G1:2", "G2:1,3"]);

    let store = load_store(&f.data_dir).unwrap();
    assert_eq!(store.applies.len(), 1);
    assert_eq!(store.applies[0].id, first.apply_id);
    assert_eq!(store.applies[0].changes.len(), 1);
    assert_eq!(store.applies[0].changes[0].from_groups, vec!["G1"]);

    // 撤销这次采用
    let undo = undo_apply(&UndoOptions {
        paths: f.paths(),
        data_dir: f.data_dir.clone(),
        backup_root: f.backup_root.clone(),
        preserve_names: vec!["收藏夹".into()],
        apply_id: None,
        now_seconds: Some(1_700_000_200),
    })
    .unwrap();
    assert_eq!(undo.reverted, vec![1]);
    assert!(undo.skipped.is_empty());
    assert!(undo.removed_groups.is_empty());
    assert_eq!(names_in(&f.main_path), vec!["G1:1,2", "G2:3"]);

    let store = load_store(&f.data_dir).unwrap();
    assert_eq!(store.applies.len(), 2);
    assert_eq!(store.applies[0].kind, "undo");
    assert!(store.applies[1].undone.is_some());
    assert_eq!(undo.apply_id, first.apply_id);

    // 重复撤销同一条记录被拒
    let again = undo_apply(&UndoOptions {
        paths: f.paths(),
        data_dir: f.data_dir.clone(),
        backup_root: f.backup_root.clone(),
        preserve_names: vec!["收藏夹".into()],
        apply_id: Some(first.apply_id.clone()),
        now_seconds: None,
    })
    .unwrap_err();
    assert_eq!(again.code, "ALREADY_UNDONE");
}

#[test]
fn apply_to_new_group_and_undo_removes_created_group() {
    let f = setup_fake_steam(true);
    let res = apply_op(&f, 2, "New Group", ApplyMode::Move, Some(1_700_001_000));
    assert_eq!(res.write.stats.created, vec!["New Group"]);
    assert_eq!(names_in(&f.main_path), vec!["G1:1", "G2:3", "New Group:2"]);

    let undo = undo_apply(&UndoOptions {
        paths: f.paths(),
        data_dir: f.data_dir.clone(),
        backup_root: f.backup_root.clone(),
        preserve_names: vec!["收藏夹".into()],
        apply_id: Some(res.apply_id),
        now_seconds: Some(1_700_001_100),
    })
    .unwrap();
    assert_eq!(undo.reverted, vec![2]);
    assert_eq!(undo.removed_groups, vec!["New Group"]);
    assert_eq!(names_in(&f.main_path), vec!["G1:1,2", "G2:3"]);

    // 新建的分组不再出现在可编辑集合里（被写成墓碑）
    let pairs = parse_namespace_pairs(&fs::read_to_string(&f.main_path).unwrap()).unwrap();
    let editable = extract_editable_collections(&pairs);
    assert!(editable.iter().all(|c| c.name != "New Group"));
    let tombstones = pairs
        .iter()
        .filter(|p| {
            p.as_array()
                .and_then(|a| a.get(1))
                .and_then(|e| e.get("is_deleted"))
                .and_then(Value::as_bool)
                == Some(true)
        })
        .count();
    assert!(tombstones >= 1);
}

#[test]
fn apply_add_mode_and_undo_keeps_other_groups() {
    let f = setup_fake_steam(true);
    let res = apply_op(&f, 5, "G2", ApplyMode::Add, Some(1_700_002_000));
    assert!(res.message.contains("未分组游戏入组"));
    assert_eq!(names_in(&f.main_path), vec!["G1:1,2", "G2:3,5"]);

    let undo = undo_apply(&UndoOptions {
        paths: f.paths(),
        data_dir: f.data_dir.clone(),
        backup_root: f.backup_root.clone(),
        preserve_names: vec!["收藏夹".into()],
        apply_id: None,
        now_seconds: None,
    })
    .unwrap();
    assert_eq!(undo.reverted, vec![5]);
    assert_eq!(names_in(&f.main_path), vec!["G1:1,2", "G2:3"]);
}

#[test]
fn undo_skips_games_touched_by_newer_apply_and_restore_blocks_it() {
    let f = setup_fake_steam(true);
    let first = apply_op(&f, 1, "G2", ApplyMode::Move, Some(1_700_003_000)); // G1 -> G2
    let _second = apply_op(&f, 1, "G3", ApplyMode::Move, Some(1_700_003_100)); // G2 -> G3
    assert_eq!(names_in(&f.main_path), vec!["G1:2", "G2:3", "G3:1"]);

    // 撤销第一次：1 已被后续操作改动 → 跳过
    let undo = undo_apply(&UndoOptions {
        paths: f.paths(),
        data_dir: f.data_dir.clone(),
        backup_root: f.backup_root.clone(),
        preserve_names: vec!["收藏夹".into()],
        apply_id: Some(first.apply_id.clone()),
        now_seconds: Some(1_700_003_200),
    })
    .unwrap();
    assert!(undo.reverted.is_empty());
    assert_eq!(undo.skipped, vec![1]);
    assert!(undo.message.contains("跳过"));
    assert_eq!(names_in(&f.main_path), vec!["G1:2", "G2:3", "G3:1"]);

    // 整体回退到第一次写入前的备份：回到 G1:1,2 / G2:3
    let first_backup = first.summary.backup_id.clone();
    let rolled = restore_from_backup(&RestoreChainOptions {
        paths: f.paths(),
        data_dir: f.data_dir.clone(),
        backup_root: f.backup_root.clone(),
        preserve_names: vec!["收藏夹".into()],
        backup_id: first_backup.clone(),
    })
    .unwrap();
    assert_eq!(rolled.restored_from, first_backup);
    assert_eq!(names_in(&f.main_path), vec!["G1:1,2", "G2:3"]);

    // 有余后 restore 记录后，旧采用记录不能再单次撤销
    let blocked = undo_apply(&UndoOptions {
        paths: f.paths(),
        data_dir: f.data_dir.clone(),
        backup_root: f.backup_root.clone(),
        preserve_names: vec!["收藏夹".into()],
        apply_id: second_id_or_first(&f),
        now_seconds: None,
    })
    .unwrap_err();
    assert_eq!(blocked.code, "NOT_UNDOABLE");
}

/// 找到最近一条未撤销的 suggestions 记录 id（用于上面的阻止校验）。
fn second_id_or_first(f: &Fixture) -> Option<String> {
    let store = load_store(&f.data_dir).unwrap();
    store
        .applies
        .iter()
        .find(|e| e.kind == "suggestions" && e.undone.is_none())
        .map(|e| e.id.clone())
}
