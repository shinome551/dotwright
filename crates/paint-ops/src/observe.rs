//! 読み取り系の観察操作(get.pixel / analyze / diff統計)。

use paint_core::{analyze, diff, draw, render, Project, Result};
use serde_json::{json, Value};

use crate::args::{AnalyzeArgs, GetPixelArgs};

pub fn get_pixel(p: &Project, a: GetPixelArgs) -> Result<Value> {
    let (color, target) = match &a.layer {
        Some(name) => {
            let layer = p.layer_by_name(name)?;
            (
                draw::get_pixel(layer, p.width, p.height, a.x, a.y)?,
                name.clone(),
            )
        }
        None => {
            draw::check_point(p.width, p.height, a.x, a.y)?;
            let color = render::composite_pixel(&p.layers, p.width, a.x as u32, a.y as u32);
            (color, "composite".to_string())
        }
    };
    Ok(json!({
        "x": a.x,
        "y": a.y,
        "target": target,
        "color": color.to_hex(),
        "palette_name": paint_core::palette::name_of(&p.palette, color),
        "palette_index": paint_core::palette::index_of(&p.palette, color),
    }))
}

pub fn analyze(p: &Project, a: AnalyzeArgs) -> Result<Value> {
    let data = analyze::analyze(p, a.layer.as_deref(), a.top_colors, a.region.as_deref())?;
    Ok(serde_json::to_value(data).expect("serializable"))
}

/// checkpointとの差分統計。画像化(ファイル出力 / base64)はフロントエンド側で
/// DiffResult から行う。
pub fn diff_stats(
    p: &Project,
    from: &str,
    region: Option<&str>,
) -> Result<(diff::DiffResult, Value)> {
    let result = diff::diff_from_checkpoint(p, from, region)?;
    let mut data = serde_json::to_value(&result.stats).expect("serializable");
    data["from"] = json!(from);
    if let Some(region) = region {
        data["region"] = json!(region);
    }
    Ok((result, data))
}
