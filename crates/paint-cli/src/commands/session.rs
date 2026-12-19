//! プロジェクトファイルの読み込み・保存と、操作を undo 履歴に乗せるかの使い分け。

use std::path::Path;

use paint_core::{oplog, Project, Result};
use paint_ops::history;
use serde_json::Value;

/// 読み取り専用コマンド: 保存せず、undo履歴にも乗せない。
pub fn read_only<F>(file: &Path, f: F) -> Result<Value>
where
    F: FnOnce(&Project) -> Result<Value>,
{
    let project = Project::load(file)?;
    f(&project)
}

/// 変更系コマンド: 操作前スナップショットとの差分をundoへ積み、成功時のみ保存する。
/// palette limited モードの警告は `warnings` 経由で応答に載る。
pub fn mutate<F>(file: &Path, f: F) -> Result<Value>
where
    F: FnOnce(&mut Project, &mut Vec<String>) -> Result<Value>,
{
    mutate_no_history(file, |p| history::recorded(p, f))
}

/// undo / redo / checkpoint / palette mode / region define / layer・frame select など、
/// undo履歴に乗せない変更系コマンド: 成功時のみ保存する。
pub fn mutate_no_history<F>(file: &Path, f: F) -> Result<Value>
where
    F: FnOnce(&mut Project) -> Result<Value>,
{
    let mut project = Project::load(file)?;
    // 既存 .paint がログを持たない場合、操作前の状態をリプレイ起点として記録する
    oplog::ensure_seed_best_effort(file, oplog::SOURCE_CLI, &project);
    let data = f(&mut project)?;
    project.save(file)?;
    Ok(data)
}
