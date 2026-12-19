//! batch: 操作列の一括実行(既存プロジェクトへの適用と、`--create` による新規作成)。

use std::path::Path;

use paint_core::{oplog, PaintError, Result};
use paint_ops::args::NewArgs;
use paint_ops::batch::{self, BatchOpSpec};
use serde_json::{json, Value};

use super::session::mutate;
use crate::cli::BatchArgs;

/// batch: JSONスクリプトの操作列を一括実行。全成功時のみ保存し、
/// undo 履歴にはバッチ全体を1エントリとして積む。
pub fn run(file: &Path, args: BatchArgs, batch_id: &str) -> Result<Value> {
    let create = creation_args(file, &args)?;
    let script = std::fs::read_to_string(&args.script).map_err(|e| {
        PaintError::invalid_argument(format!(
            "cannot read batch script {}: {e}",
            args.script.display()
        ))
    })?;
    let ops: Vec<BatchOpSpec> = serde_json::from_str(&script)
        .map_err(|e| PaintError::invalid_argument(format!("invalid batch script JSON: {e}")))?;
    match create {
        Some(new_args) => create_and_run(file, &new_args, ops, batch_id),
        None => mutate(file, |p, _| batch::run(p, file, ops, batch_id)),
    }
}

/// batch --create: 新規 Project 上で操作列を実行し、全成功時だけファイルを作る(既存ファイル・ログは
/// 失敗時に一切触らない)。成功時は既存ログを退避し、作成直後の状態をリプレイ起点(seed)として
/// 書いてから各操作のエントリを書き出す。
fn create_and_run(
    file: &Path,
    new_args: &NewArgs,
    ops: Vec<BatchOpSpec>,
    batch_id: &str,
) -> Result<Value> {
    let mut project = paint_ops::project::build(new_args)?;
    let seed = oplog::seed_entry(oplog::SOURCE_CLI, &project)?;
    let before = project.take_snapshot();
    let mut entries = Vec::new();
    let mut data = batch::run_logged(&mut project, ops, batch_id, &mut |e| {
        entries.push(e.clone())
    })?;
    project.record_history(before);
    oplog::rotate_best_effort(file);
    project.save(file)?;
    let log = oplog::log_path(file);
    if oplog::enabled() {
        for entry in std::iter::once(&seed).chain(&entries) {
            if let Err(e) = oplog::append(&log, entry) {
                eprintln!("warning: cannot write operation log {}: {e}", log.display());
                break;
            }
        }
    }
    data["created"] = json!(true);
    data["width"] = json!(project.width);
    data["height"] = json!(project.height);
    data["palette_size"] = json!(project.palette.len());
    data["undo_depth"] = json!(project.history.undo.len());
    Ok(data)
}

/// `--create` の引数を検査して作成用の引数にする。`--create` なしなら None(作成用の引数があればエラー)。
fn creation_args(file: &Path, args: &BatchArgs) -> Result<Option<NewArgs>> {
    if !args.create {
        let given = [
            ("--width", args.width.is_some()),
            ("--height", args.height.is_some()),
            ("--background", args.background.is_some()),
            ("--palette", args.palette.is_some()),
            ("--force", args.force),
        ];
        return match given.iter().find(|(_, set)| *set) {
            Some((flag, _)) => Err(PaintError::invalid_argument(format!(
                "{flag} is only valid with batch --create"
            ))),
            None => Ok(None),
        };
    }
    let (Some(width), Some(height)) = (args.width, args.height) else {
        return Err(PaintError::invalid_argument(
            "batch --create requires --width and --height",
        ));
    };
    paint_ops::project::check_target(file, args.force)?;
    Ok(Some(NewArgs {
        width,
        height,
        background: args.background.clone(),
        force: args.force,
        palette: args.palette.clone(),
    }))
}
