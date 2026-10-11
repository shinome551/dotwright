//! 読み取り系の観察操作(get.pixel / analyze / diff統計 / preview 画像)。

use paint_core::{analyze, diff, draw, grid, render, Color, PaintError, Project, Result};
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

/// preview 画像の指定(CLI / MCP 共通)。
pub struct PreviewSpec<'a> {
    pub region: Option<&'a str>,
    pub scale: Option<u32>,
    pub max_side: Option<u32>,
    pub grid: bool,
    pub background: Option<&'a str>,
}

/// preview の画素列と応答データ(出力先は呼び出し側が付ける)を作る。
pub fn preview_image(p: &Project, spec: PreviewSpec) -> Result<(Vec<Color>, u32, u32, Value)> {
    let background = spec.background.map(Color::parse).transpose()?;
    if spec.max_side.is_some() && (spec.scale.is_some() || spec.grid) {
        return Err(PaintError::invalid_argument(
            "max-side cannot be combined with scale or grid",
        ));
    }
    let (mut pixels, w, h, scale, downscale) = match spec.max_side {
        Some(max_side) => render::preview_fit(p, max_side, spec.region)?,
        None => {
            let (px, w, h, s) = if spec.grid {
                grid::grid_preview(p, spec.scale, spec.region)?
            } else {
                render::preview_pixels(p, spec.scale, spec.region)?
            };
            (px, w, h, s, 1)
        }
    };
    if let Some(bg) = background {
        render::flatten(&mut pixels, bg);
    }
    let mut data = json!({ "width": w, "height": h, "scale": scale, "grid": spec.grid });
    if downscale > 1 {
        data["downscale"] = json!(downscale);
    }
    if let Some(name) = spec.region {
        data["region"] = json!(name);
    }
    if let Some(bg) = background {
        data["background"] = json!(bg.to_hex());
    }
    Ok((pixels, w, h, data))
}
