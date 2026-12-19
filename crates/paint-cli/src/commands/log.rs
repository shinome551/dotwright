//! 操作ログ自身を扱うコマンド。

use std::path::Path;

use paint_core::{oplog, Project, Result};
use serde_json::{json, Value};

use crate::cli::LogAnalyzeArgs;

/// log analyze: 操作ログからコマンド頻度と頻出シーケンスを集計する(プロジェクトは読まない)。
pub fn analyze(file: &Path, args: LogAnalyzeArgs) -> Result<Value> {
    let path = oplog::log_path(file);
    let log = oplog::read_entries(&path)?;
    let analysis = oplog::analyze_log(
        &log.entries,
        &oplog::AnalyzeOptions {
            max_length: args.max_length,
            top: args.top,
            min_count: args.min_count,
        },
    )?;
    let mut data = serde_json::to_value(analysis).expect("serializable");
    data["log_file"] = json!(path.display().to_string());
    if log.skipped_lines > 0 {
        data["skipped_lines"] = json!(log.skipped_lines);
    }
    Ok(data)
}

/// log seed: 現在状態をリプレイ起点としてログへ強制追記する
/// (シード以前から存在するログの救済手段。ensure と違い既存ログにも書く)。
pub fn seed(file: &Path) -> Result<Value> {
    let project = Project::load(file)?;
    let entry = oplog::seed_entry(oplog::SOURCE_CLI, &project)?;
    let path = oplog::log_path(file);
    oplog::append(&path, &entry)?;
    Ok(json!({
        "log_file": path.display().to_string(),
        "seeded": true,
    }))
}
