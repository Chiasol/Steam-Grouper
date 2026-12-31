use std::path::PathBuf;
use std::process::ExitCode;

use serde_json::{json, Value};
use sg_core::apply::{apply_games, ApplyMode, ApplyOp, ApplyOptions};
use sg_core::backups::{backup_root_of, list_backups};
use sg_core::collection::extract_editable_collections;
use sg_core::error::SgError;
use sg_core::paths::{cloud_storage_paths, normalize_name};
use sg_core::steam_write::read_cloud_storage_state;
use sg_core::store::load_store;
use sg_core::undo::{restore_from_backup, undo_apply, RestoreChainOptions, UndoOptions};

const HELP: &str = "\
Steam 分组 AI 助手 · Rust 垂直切片（状态 / 写入 / 撤销）

用法：sg-cli [全局选项] <命令> [命令选项]

全局选项：
  --steam-path <目录>     Steam 安装目录（默认自动探测，或 SG_STEAM_PATH）
  --account-id <数字>     Steam 账户 ID（userdata 目录名；与 --steam-id64 二选一）
  --steam-id64 <17 位>    SteamID64（用于推导账户 ID）
  --data-dir <目录>       本地数据目录（默认 ./data 或 SG_DATA_DIR）
  --backup-root <目录>    备份目录（默认 <data-dir>/backups）
  --preserve <名称,名称>  忽略的分组名（默认：收藏夹,已隐藏；传空串表示无）
  --json                  以 JSON 输出结果

命令：
  status                                  查看 Steam 路径、账户与当前分组
  apply --appid <id[,id]> --group <分组>  采用建议并写入 Steam
        [--move] [--name <游戏名>] [--reason <说明>]
                                         默认加组（add）；--move 先从其它分组移出
  applies                                 列出写入 / 撤销 / 恢复记录
  undo [--apply <记录ID>]                 撤销最近一次采用（或指定记录）
  restore [<备份ID>|latest]               整体恢复到某份备份（默认最新）
  backups                                 列出备份
";

#[derive(Default)]
struct Args {
    steam_path: Option<PathBuf>,
    account_id: Option<String>,
    steam_id64: Option<String>,
    data_dir: Option<PathBuf>,
    backup_root: Option<PathBuf>,
    preserve: Option<Vec<String>>,
    json: bool,
    help: bool,
    command: Option<String>,
    positionals: Vec<String>,
    appids: Vec<i64>,
    group: Option<String>,
    name: Option<String>,
    move_mode: bool,
    apply_id: Option<String>,
    backup_id: Option<String>,
    reason: Option<String>,
}

fn next_val(it: &mut impl Iterator<Item = String>, flag: &str) -> Result<String, SgError> {
    it.next()
        .ok_or_else(|| SgError::new("BAD_ARGS", format!("参数 {} 缺少取值", flag)))
}

fn parse_args() -> Result<Args, SgError> {
    let mut a = Args::default();
    let mut it = std::env::args_os()
        .skip(1)
        .map(|s| s.to_string_lossy().to_string());
    while let Some(tok) = it.next() {
        match tok.as_str() {
            "--steam-path" => a.steam_path = Some(PathBuf::from(next_val(&mut it, "--steam-path")?)),
            "--account-id" => a.account_id = Some(next_val(&mut it, "--account-id")?),
            "--steam-id64" => a.steam_id64 = Some(next_val(&mut it, "--steam-id64")?),
            "--data-dir" => a.data_dir = Some(PathBuf::from(next_val(&mut it, "--data-dir")?)),
            "--backup-root" => {
                a.backup_root = Some(PathBuf::from(next_val(&mut it, "--backup-root")?))
            }
            "--preserve" => {
                let raw = next_val(&mut it, "--preserve")?;
                a.preserve = Some(
                    raw.split(',')
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(String::from)
                        .collect(),
                );
            }
            "--appid" => {
                let raw = next_val(&mut it, "--appid")?;
                for part in raw.split(',') {
                    let p = part.trim();
                    if p.is_empty() {
                        continue;
                    }
                    let n: i64 = p.parse().map_err(|_| {
                        SgError::new("BAD_ARGS", format!("appid 不是数字：{}", p))
                    })?;
                    a.appids.push(n);
                }
            }
            "--group" => a.group = Some(next_val(&mut it, "--group")?),
            "--name" => a.name = Some(next_val(&mut it, "--name")?),
            "--move" => a.move_mode = true,
            "--apply" => a.apply_id = Some(next_val(&mut it, "--apply")?),
            "--backup" => a.backup_id = Some(next_val(&mut it, "--backup")?),
            "--reason" => a.reason = Some(next_val(&mut it, "--reason")?),
            "--json" => a.json = true,
            "--help" | "-h" => a.help = true,
            other if other.starts_with("--") => {
                return Err(SgError::new("BAD_ARGS", format!("未知参数：{}", other)));
            }
            other => {
                if a.command.is_none() {
                    a.command = Some(other.to_string());
                } else {
                    a.positionals.push(other.to_string());
                }
            }
        }
    }
    Ok(a)
}

fn print_json(v: &Value) {
    println!("{}", serde_json::to_string_pretty(v).unwrap_or_else(|_| "{}".into()));
}

fn cmd_status(a: &Args, paths: &sg_core::paths::StoragePaths, preserve: &[String], backup_root: &PathBuf, data_dir: &PathBuf) -> Result<(), SgError> {
    let state = read_cloud_storage_state(paths)?;
    let editable = extract_editable_collections(&state.pairs);
    let preserve_set: Vec<String> = preserve.iter().map(|n| normalize_name(n)).collect();
    let store = load_store(data_dir)?;
    let backups = list_backups(backup_root);
    if a.json {
        let groups: Vec<Value> = editable
            .iter()
            .map(|c| {
                json!({
                    "id": c.id,
                    "name": c.name,
                    "appids": c.appids,
                    "preserved": preserve_set.contains(&normalize_name(&c.name)),
                })
            })
            .collect();
        print_json(&json!({
            "ok": true,
            "steamPath": paths.steam_path,
            "accountId": paths.account_id,
            "mainPath": paths.main_path,
            "groups": groups,
            "backups": backups.iter().map(|b| b.id.clone()).collect::<Vec<_>>(),
            "applies": store.applies.iter().map(|e| json!({
                "id": e.id, "kind": e.kind, "summary": e.summary,
                "undone": e.undone.is_some(),
            })).collect::<Vec<_>>(),
        }));
        return Ok(());
    }
    println!("Steam 路径：{}", paths.steam_path.display());
    println!("账户 ID：{}", paths.account_id);
    println!("分组文件：{}", paths.main_path.display());
    println!("分组（{} 个）：", editable.len());
    for c in &editable {
        let mark = if preserve_set.contains(&normalize_name(&c.name)) {
            "（忽略）"
        } else {
            ""
        };
        println!("  - {}{}  [{} 款]", c.name, mark, c.appids.len());
    }
    println!("备份：{} 份；本地记录：{} 条", backups.len(), store.applies.len());
    Ok(())
}

fn cmd_apply(a: &Args, paths: &sg_core::paths::StoragePaths, preserve: &[String], backup_root: &PathBuf, data_dir: &PathBuf) -> Result<(), SgError> {
    if a.appids.is_empty() {
        return Err(SgError::new("BAD_ARGS", "--appid 不能为空"));
    }
    let group = a
        .group
        .clone()
        .ok_or_else(|| SgError::new("BAD_ARGS", "缺少 --group <分组名>"))?;
    let mode = if a.move_mode {
        ApplyMode::Move
    } else {
        ApplyMode::Add
    };
    let ops: Vec<ApplyOp> = a
        .appids
        .iter()
        .map(|&appid| ApplyOp {
            appid,
            name: if a.appids.len() == 1 {
                a.name.clone().unwrap_or_default()
            } else {
                String::new()
            },
            mode,
            to_group: group.clone(),
        })
        .collect();
    let res = apply_games(&ApplyOptions {
        paths: paths.clone(),
        data_dir: data_dir.clone(),
        backup_root: backup_root.clone(),
        preserve_names: preserve.to_vec(),
        ops,
        reason: a.reason.clone(),
        now_seconds: None,
    })?;
    if a.json {
        print_json(&serde_json::to_value(&res).map_err(|e| SgError::new("JSON", e.to_string()))?);
    } else {
        println!("{}", res.message);
        println!("记录 ID：{}；备份 ID：{}", res.apply_id, res.summary.backup_id);
        println!(
            "统计：新建 {} 个分组，更新 {} 个，删除 {} 个，未变 {} 个",
            res.write.stats.created.len(),
            res.write.stats.updated.len(),
            res.write.stats.deleted.len(),
            res.write.stats.unchanged.len()
        );
    }
    Ok(())
}

fn cmd_applies(a: &Args, data_dir: &PathBuf) -> Result<(), SgError> {
    let store = load_store(data_dir)?;
    if a.json {
        print_json(&serde_json::to_value(&store.applies).map_err(|e| SgError::new("JSON", e.to_string()))?);
        return Ok(());
    }
    if store.applies.is_empty() {
        println!("暂无记录");
        return Ok(());
    }
    for e in &store.applies {
        let undone = if e.undone.is_some() { "（已撤销）" } else { "" };
        println!("{}  [{}]{}  {}", e.id, e.kind, undone, e.summary);
    }
    Ok(())
}

fn cmd_undo(a: &Args, paths: &sg_core::paths::StoragePaths, preserve: &[String], backup_root: &PathBuf, data_dir: &PathBuf) -> Result<(), SgError> {
    let res = undo_apply(&UndoOptions {
        paths: paths.clone(),
        data_dir: data_dir.clone(),
        backup_root: backup_root.clone(),
        preserve_names: preserve.to_vec(),
        apply_id: a.apply_id.clone(),
        now_seconds: None,
    })?;
    if a.json {
        print_json(&serde_json::to_value(&res).map_err(|e| SgError::new("JSON", e.to_string()))?);
    } else {
        println!("{}", res.message);
        println!("原记录：{}；撤销记录：{}", res.apply_id, res.undo_id);
    }
    Ok(())
}

fn cmd_restore(a: &Args, paths: &sg_core::paths::StoragePaths, preserve: &[String], backup_root: &PathBuf, data_dir: &PathBuf) -> Result<(), SgError> {
    let target = a
        .backup_id
        .clone()
        .or_else(|| a.positionals.first().cloned())
        .unwrap_or_else(|| "latest".to_string());
    let res = restore_from_backup(&RestoreChainOptions {
        paths: paths.clone(),
        data_dir: data_dir.clone(),
        backup_root: backup_root.clone(),
        preserve_names: preserve.to_vec(),
        backup_id: target,
    })?;
    if a.json {
        print_json(&serde_json::to_value(&res).map_err(|e| SgError::new("JSON", e.to_string()))?);
    } else {
        println!("{}", res.message);
        println!("恢复自：{}；恢复前备份：{}", res.restored_from, res.backup_id);
    }
    Ok(())
}

fn cmd_backups(a: &Args, backup_root: &PathBuf) -> Result<(), SgError> {
    let list = list_backups(backup_root);
    if a.json {
        print_json(&serde_json::to_value(&list).map_err(|e| SgError::new("JSON", e.to_string()))?);
        return Ok(());
    }
    if list.is_empty() {
        println!("暂无备份");
        return Ok(());
    }
    for b in &list {
        println!("{}  {}  {}", b.id, b.created_at, b.reason);
    }
    Ok(())
}

fn run() -> Result<(), SgError> {
    let a = parse_args()?;
    let cmd = a.command.clone().unwrap_or_default();
    if a.help || cmd.is_empty() || cmd == "help" {
        print!("{}", HELP);
        return Ok(());
    }

    let data_dir = a
        .data_dir
        .clone()
        .or_else(|| std::env::var("SG_DATA_DIR").ok().map(PathBuf::from))
        .unwrap_or_else(|| {
            std::env::current_dir()
                .unwrap_or_else(|_| PathBuf::from("."))
                .join("data")
        });
    let backup_root = a
        .backup_root
        .clone()
        .unwrap_or_else(|| backup_root_of(&data_dir));
    let preserve: Vec<String> = match &a.preserve {
        Some(v) => v.clone(),
        None => vec!["收藏夹".to_string(), "已隐藏".to_string()],
    };

    match cmd.as_str() {
        "applies" => cmd_applies(&a, &data_dir),
        "backups" => cmd_backups(&a, &backup_root),
        "status" | "apply" | "undo" | "restore" => {
            if a.account_id.is_none() && a.steam_id64.is_none() {
                return Err(SgError::new(
                    "BAD_ACCOUNT",
                    "请用 --account-id 或 --steam-id64 指定 Steam 账户。",
                ));
            }
            let paths = cloud_storage_paths(
                a.steam_path.as_deref(),
                a.steam_id64.as_deref(),
                a.account_id.as_deref(),
            )?;
            match cmd.as_str() {
                "status" => cmd_status(&a, &paths, &preserve, &backup_root, &data_dir),
                "apply" => cmd_apply(&a, &paths, &preserve, &backup_root, &data_dir),
                "undo" => cmd_undo(&a, &paths, &preserve, &backup_root, &data_dir),
                "restore" => cmd_restore(&a, &paths, &preserve, &backup_root, &data_dir),
                _ => unreachable!(),
            }
        }
        other => Err(SgError::new("BAD_ARGS", format!("未知命令：{}", other))),
    }
}

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("[{code}] {message}", code = e.code, message = e.message);
            ExitCode::FAILURE
        }
    }
}
