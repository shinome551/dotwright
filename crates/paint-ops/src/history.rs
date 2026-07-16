//! 履歴操作(undo / redo / checkpoint)。
//! いずれも履歴スタック自身を操作するため、フロントエンドは
//! これらをundo履歴に乗せないラッパーの中で呼ぶこと。

use paint_core::{Project, Result};
use serde_json::{json, Value};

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
