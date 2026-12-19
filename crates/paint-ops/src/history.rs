//! 履歴操作(undo / redo / checkpoint)。
//! `recorded` 以外は履歴スタック自身を操作するため、フロントエンドは
//! それらを `recorded` を通さずに(undo履歴に乗せずに)呼ぶこと。

use paint_core::{Project, Result};
use serde_json::{json, Value};

/// 変更系操作 `f` を実行し、前後の差分を1エントリとして undo 履歴に積む。
/// 応答には `undo_depth` と、あれば `warnings` を足す。
/// 失敗時はプロジェクトが途中の状態で残りうるので、呼び出し側で破棄すること。
pub fn recorded<F>(p: &mut Project, f: F) -> Result<Value>
where
    F: FnOnce(&mut Project, &mut Vec<String>) -> Result<Value>,
{
    let before = p.take_snapshot();
    let mut warnings = Vec::new();
    let mut data = f(p, &mut warnings)?;
    p.record_history(before);
    if let Value::Object(map) = &mut data {
        map.insert("undo_depth".into(), json!(p.history.undo.len()));
        if !warnings.is_empty() {
            map.insert("warnings".into(), json!(warnings));
        }
    }
    Ok(data)
}

pub fn undo_redo(p: &mut Project, steps: usize, is_undo: bool) -> Result<Value> {
    let applied = if is_undo {
        p.undo(steps)?
    } else {
        p.redo(steps)?
    };
    Ok(json!({
        "steps_applied": applied,
        "undo_depth": p.history.undo.len(),
        "redo_depth": p.history.redo.len(),
    }))
}

/// checkpoint保存はキャンバス内容の変更ではないのでundo履歴に乗せない。
pub fn checkpoint_save(p: &mut Project, name: &str) -> Result<Value> {
    p.checkpoint_save(name)?;
    Ok(json!({
        "saved": name,
        "checkpoints": p.history.checkpoints.keys().collect::<Vec<_>>(),
    }))
}

/// restore は checkpoint_restore() 内部で undo 履歴に乗る。
pub fn checkpoint_restore(p: &mut Project, name: &str) -> Result<Value> {
    p.checkpoint_restore(name)?;
    Ok(json!({
        "restored": name,
        "undo_depth": p.history.undo.len(),
    }))
}

/// checkpoint一覧の応答データ。
pub fn checkpoint_list(p: &Project) -> Value {
    json!({
        "checkpoints": p.history.checkpoints.keys().collect::<Vec<_>>(),
    })
}
