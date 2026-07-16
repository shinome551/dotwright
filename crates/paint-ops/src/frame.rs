//! アニメーションフレーム操作(add / select / remove / move / duration / list)。

use paint_core::{Project, Result};
use serde_json::{json, Value};

use crate::args::{FrameAddArgs, FrameDurationArgs, FrameIndexArgs, FrameMoveArgs};

pub fn add(p: &mut Project, a: FrameAddArgs) -> Result<Value> {
    let index = p.frame_add(a.index, a.copy_from, a.duration_ms)?;
    Ok(json!({
        "frame": index,
        "frame_count": p.frames.len(),
        "duration_ms": p.frames[index].duration_ms,
        "copied_from": a.copy_from,
        "active": true,
    }))
}

pub fn select(p: &mut Project, a: FrameIndexArgs) -> Result<Value> {
    p.frame_select(a.index)?;
    Ok(json!({ "active_frame": a.index }))
}

pub fn remove(p: &mut Project, a: FrameIndexArgs) -> Result<Value> {
    p.frame_remove(a.index)?;
    Ok(json!({
        "removed": a.index,
        "frame_count": p.frames.len(),
        "active_frame": p.active_frame_index(),
    }))
}

pub fn reorder(p: &mut Project, a: FrameMoveArgs) -> Result<Value> {
    p.frame_move(a.index, a.to)?;
    Ok(json!({
        "moved": a.index,
        "to": a.to,
        "active_frame": p.active_frame_index(),
    }))
}

pub fn duration(p: &mut Project, a: FrameDurationArgs) -> Result<Value> {
    p.frame_set_duration(a.index, a.ms)?;
    let index = a.index.unwrap_or_else(|| p.active_frame_index());
    Ok(json!({ "frame": index, "duration_ms": a.ms }))
}

/// フレーム一覧の応答データ。
pub fn list(p: &Project) -> Value {
    json!({
        "frames": p.frame_list(),
        "active_frame": p.active_frame_index(),
    })
}
