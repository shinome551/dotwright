//! 旧 format_version のプロジェクトJSONの移行。

use super::FORMAT_VERSION;
use crate::error::{PaintError, Result};
use crate::frame::DEFAULT_FRAME_DURATION_MS;

/// v1 / v2 のプロジェクトJSONを v3 へ移行する。
/// レイヤースタックを1フレーム(id 0)へ包み、undo/redo は形式非互換のため破棄する。
/// checkpoint(v1/v2 とも `{layers, active_layer, palette}` 形式)は同じ変換で引き継ぐ。
pub(super) fn migrate_pre_v3(head: &mut serde_json::Value) -> Result<()> {
    let wrap = |obj: &mut serde_json::Value| -> Result<()> {
        let (Some(layers), Some(active_layer)) =
            (obj.get("layers").cloned(), obj.get("active_layer").cloned())
        else {
            return Err(PaintError::invalid_format(
                "missing layers/active_layer in pre-v3 data",
            ));
        };
        let map = obj.as_object_mut().expect("checked above");
        map.remove("layers");
        map.remove("active_layer");
        map.insert(
            "frames".into(),
            serde_json::json!([{
                "id": 0,
                "duration_ms": DEFAULT_FRAME_DURATION_MS,
                "active_layer": active_layer,
                "layers": layers,
            }]),
        );
        map.insert("active_frame".into(), serde_json::json!(0));
        Ok(())
    };
    wrap(head)?;
    head["format_version"] = serde_json::json!(FORMAT_VERSION);
    head["history"]["undo"] = serde_json::json!([]);
    head["history"]["redo"] = serde_json::json!([]);
    if let Some(checkpoints) = head["history"]
        .get_mut("checkpoints")
        .and_then(|c| c.as_object_mut())
    {
        for snap in checkpoints.values_mut() {
            wrap(snap)?;
        }
    }
    Ok(())
}
