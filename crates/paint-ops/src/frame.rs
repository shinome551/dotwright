//! アニメーションフレーム操作(add / select / remove / move / duration / list)。

use paint_core::{motion, Project, Result};
use serde_json::{json, Value};

use crate::args::{FrameAddArgs, FrameDiffArgs, FrameDurationArgs, FrameIndexArgs, FrameMoveArgs};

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

fn round(v: f64, digits: i32) -> f64 {
    let unit = 10f64.powi(digits);
    (v * unit).round() / unit
}

/// 隣り合うフレームの差の一覧と、最大の箇所。1フレームだけなら空の一覧に知らせを添える。
pub fn diff(p: &Project, a: &FrameDiffArgs) -> Result<Value> {
    let mut pairs = motion::frame_pairs(
        p,
        a.region.as_deref(),
        a.layer.as_deref(),
        &a.exclude_layer,
        !a.no_loop,
    )?;
    let mut sorted: Vec<f64> = pairs.iter().map(|p| p.mean_difference).collect();
    sorted.sort_by(f64::total_cmp);
    let n = sorted.len();
    let median = (n > 0).then(|| (sorted[(n - 1) / 2] + sorted[n / 2]) / 2.0);
    // 同じ大きさなら先に現れる組
    let largest = pairs
        .iter()
        .rev()
        .max_by(|a, b| a.mean_difference.total_cmp(&b.mean_difference))
        .filter(|p| p.mean_difference > 0.0)
        .map(|p| {
            let times = median
                .filter(|m| *m > 0.0)
                .map(|m| round(p.mean_difference / m, 2));
            json!({
                "from": p.from,
                "to": p.to,
                "loop": p.wraps,
                "mean_difference": round(p.mean_difference, 4),
                "times_median": times,
            })
        });
    for pair in &mut pairs {
        pair.changed_ratio = round(pair.changed_ratio, 6);
        pair.mean_difference = round(pair.mean_difference, 4);
        pair.mean_changed_difference = pair.mean_changed_difference.map(|v| round(v, 4));
    }
    let mut data = json!({
        "frame_count": p.frames.len(),
        "pairs": pairs,
        "median_difference": median.map(|m| round(m, 4)),
        "largest": largest,
    });
    if let Some(region) = &a.region {
        data["region"] = json!(region);
    }
    if let Some(layer) = &a.layer {
        data["layer"] = json!(layer);
    }
    if !a.exclude_layer.is_empty() {
        data["excluded_layers"] = json!(a.exclude_layer);
    }
    if p.frames.len() < 2 {
        data["warnings"] =
            json!(["the project has only one frame, so there is nothing to compare"]);
    }
    Ok(data)
}

/// フレーム一覧の応答データ。
pub fn list(p: &Project) -> Value {
    json!({
        "frames": p.frame_list(),
        "active_frame": p.active_frame_index(),
    })
}
