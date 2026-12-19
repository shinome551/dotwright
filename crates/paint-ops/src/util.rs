//! 操作関数間で共有する引数解決・応答構築ヘルパー。

use paint_core::analyze::BackgroundSpec;
use paint_core::draw::PaintMode;
use paint_core::region::Rect;
use paint_core::{Color, PaintError, Project, Result};
use serde::de::DeserializeOwned;
use serde_json::{json, Map, Value};

/// JSON で渡された操作の引数を、その操作の引数型へ変換する。
pub(crate) fn parse_args<T: DeserializeOwned>(args: Map<String, Value>) -> Result<T> {
    serde_json::from_value(Value::Object(args))
        .map_err(|e| PaintError::invalid_argument(format!("invalid args: {e}")))
}

/// `--blend` の有無に対応する描き方。
pub(crate) fn paint_mode(blend: bool) -> PaintMode {
    if blend {
        PaintMode::Blend
    } else {
        PaintMode::Replace
    }
}

/// `--background` の値(`auto` または色)の解決。
pub(crate) fn background_spec(
    project: &Project,
    spec: Option<&str>,
) -> Result<Option<BackgroundSpec>> {
    Ok(match spec {
        None => None,
        Some("auto") => Some(BackgroundSpec::Auto),
        Some(color) => Some(BackgroundSpec::Color(project.resolve_color(color)?)),
    })
}

/// 描画色の解決 + パレット制約チェック(limited=警告 / locked=エラー)。
pub(crate) fn resolve_draw_color(
    project: &Project,
    spec: &str,
    warnings: &mut Vec<String>,
) -> Result<Color> {
    let color = project.resolve_color(spec)?;
    if let Some(w) = project.check_palette_constraint(color)? {
        warnings.push(w);
    }
    Ok(color)
}

/// 1操作で多数の色を使うときのパレット外の警告 `outside` を、1件にまとめて `warnings` へ足す。
pub(crate) fn push_palette_warnings(outside: &[String], warnings: &mut Vec<String>) {
    match outside {
        [] => {}
        [only] => warnings.push(only.clone()),
        [first, ..] => warnings.push(format!(
            "{} colors are not in the palette (e.g. {first})",
            outside.len()
        )),
    }
}

/// 色の距離の許容差(`Color::distance` の値域)を検証する。
pub(crate) fn check_tolerance(tolerance: f64) -> Result<f64> {
    if (0.0..=510.0).contains(&tolerance) {
        Ok(tolerance)
    } else {
        Err(PaintError::invalid_argument(format!(
            "tolerance must be within 0..=510, got {tolerance}"
        )))
    }
}

/// 変更系描画コマンドの共通応答データ。
pub(crate) fn changed_data(project: &Project, changed: u64) -> Value {
    json!({
        "changed_pixels": changed,
        "layer": project.active_layer_ref().name,
    })
}

/// mirror / recolor / rotate の領域引数: 4つ全部指定か全部省略のみ許す。
pub(crate) fn optional_rect(
    x: Option<i64>,
    y: Option<i64>,
    width: Option<u32>,
    height: Option<u32>,
) -> Result<Option<Rect>> {
    match (x, y, width, height) {
        (Some(x), Some(y), Some(w), Some(h)) => Ok(Some(Rect::new(x, y, w, h))),
        (None, None, None, None) => Ok(None),
        _ => Err(PaintError::invalid_argument(
            "specify all of x / y / width / height, or none of them",
        )),
    }
}

/// `region: <名前>` と座標指定の排他解決。どちらも省略可(None)。
pub(crate) fn named_or_coords_rect(
    project: &Project,
    region: Option<&str>,
    x: Option<i64>,
    y: Option<i64>,
    width: Option<u32>,
    height: Option<u32>,
) -> Result<Option<Rect>> {
    match (region, optional_rect(x, y, width, height)?) {
        (Some(name), None) => Ok(Some(project.named_region(name)?.rect())),
        (Some(_), Some(_)) => Err(PaintError::invalid_argument(
            "region cannot be combined with x / y / width / height",
        )),
        (None, rect) => Ok(rect),
    }
}

/// copy / move / scale の対象矩形: region か座標4点のどちらか一方が必須。
pub(crate) fn required_rect(
    project: &Project,
    region: Option<&str>,
    x: Option<i64>,
    y: Option<i64>,
    width: Option<u32>,
    height: Option<u32>,
) -> Result<Rect> {
    named_or_coords_rect(project, region, x, y, width, height)?.ok_or_else(|| {
        PaintError::invalid_argument("specify region or all of x / y / width / height")
    })
}
