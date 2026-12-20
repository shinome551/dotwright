//! 読み取り系の観察操作(get.pixel / analyze / diff統計 / preview 画像)。

use paint_core::overlay::Projection;
use paint_core::{analyze, diff, draw, grid, motion, render, Color, PaintError, Project, Result};
use serde_json::{json, Value};

use crate::args::{AnalyzeArgs, Axis, GetPixelArgs};
use crate::util::background_spec;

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
    let mut data = json!({
        "x": a.x,
        "y": a.y,
        "target": target,
        "color": color.to_hex(),
        "palette_name": paint_core::palette::name_of(&p.palette, color),
        "palette_index": paint_core::palette::index_of(&p.palette, color),
    });
    if let Some(name) = &a.layer {
        if let Some(d) = &p.layer_by_name(name)?.depth {
            data["depth"] = crate::depth::to_json(d.0[(a.y * p.width as i64 + a.x) as usize]);
        }
    }
    Ok(data)
}

pub fn analyze(p: &Project, a: AnalyzeArgs) -> Result<Value> {
    let background = background_spec(p, a.background.as_deref())?;
    let line_color = a
        .line_color
        .as_deref()
        .map(|c| p.resolve_color(c))
        .transpose()?;
    let named = |field: &str| a.fields.iter().any(|f| f.trim() == field);
    let data = analyze::analyze_with(
        p,
        &analyze::AnalyzeOptions {
            layer: a.layer.as_deref(),
            top_colors: a.top_colors,
            region: a.region.as_deref(),
            exclude_layers: &a.exclude_layer,
            background,
            guide: a.guide,
            // フィールドとして名指しされたときも計算する
            bands: a.bands || named("frequency_bands"),
            lines: a.lines || line_color.is_some() || named("lines"),
            line_color,
        },
    )?;
    let mut data = serde_json::to_value(data).expect("serializable");
    if let Some(name) = &a.layer {
        let rect = p.resolve_region(a.region.as_deref())?;
        if let Some(depth) = crate::depth::stats(p.layer_by_name(name)?, p.width, rect) {
            data["depth"] = depth;
        }
    }
    select_fields(data, &a.fields)
}

/// 応答オブジェクトを指定フィールドだけに絞る(空なら全部)。未知の名前は有効な名前を添えてエラー。
pub fn select_fields(data: Value, fields: &[String]) -> Result<Value> {
    if fields.is_empty() {
        return Ok(data);
    }
    let Value::Object(mut map) = data else {
        return Ok(data);
    };
    let unknown: Vec<&str> = fields
        .iter()
        .map(|f| f.trim())
        .filter(|f| !map.contains_key(*f))
        .collect();
    if !unknown.is_empty() {
        let valid: Vec<&str> = map.keys().map(String::as_str).collect();
        return Err(PaintError::invalid_argument(format!(
            "unknown field(s): {} (valid: {})",
            unknown.join(", "),
            valid.join(", ")
        )));
    }
    let mut out = serde_json::Map::new();
    for f in fields {
        if let Some(v) = map.remove(f.trim()) {
            out.insert(f.trim().to_string(), v);
        }
    }
    Ok(Value::Object(out))
}

/// checkpoint 間(to 省略時は現在まで)の差分統計とレイヤー別内訳。画像化(ファイル出力 / base64)はフロントエンド側で
/// DiffResult から行う。
pub fn diff_stats(
    p: &Project,
    from: &str,
    to: Option<&str>,
    region: Option<&str>,
) -> Result<(diff::DiffResult, Value)> {
    let result = diff::diff_checkpoints(p, from, to, region)?;
    let mut data = serde_json::to_value(&result.stats).expect("serializable");
    data["from"] = json!(from);
    if let Some(to) = to {
        data["to"] = json!(to);
    }
    data["layers"] = json!(result.layers);
    if let Some(region) = region {
        data["region"] = json!(region);
    }
    Ok((result, data))
}

/// 出力画像 (pixels, width, height)。
pub type Image = (Vec<Color>, u32, u32);

/// preview 画像の指定(CLI / MCP 共通)。
pub struct PreviewSpec<'a> {
    pub region: Option<&'a str>,
    pub scale: Option<u32>,
    pub max_side: Option<u32>,
    pub grid: bool,
    pub background: Option<&'a str>,
    pub layer: Option<&'a str>,
    pub exclude_layers: &'a [String],
    /// 参照ガイドを半透明で重ねる
    pub guide: bool,
    pub flip: Option<Axis>,
    pub grayscale: bool,
    /// ガウスぼかしの標準偏差(キャンバスの画素単位)
    pub blur: Option<f64>,
    /// 整数分の1へ平均縮小してから表示する
    pub downscale: Option<u32>,
    /// ランドマークの印を重ねる
    pub landmarks: bool,
    /// ランドマークを結ぶ補助線(`a:b`)。指定すると印も重ねる
    pub landmark_lines: &'a [String],
    pub onion: OnionSpec,
    /// 色の代わりに深度を明るさで表示する
    pub depth: bool,
}

/// 前後フレームの重ね表示の指定。
#[derive(Default)]
pub struct OnionSpec {
    /// 前後それぞれの枚数(省略時は重ねない)
    pub range: Option<u32>,
    pub opacity: Option<u8>,
    /// 先頭と末尾をつながない
    pub no_loop: bool,
}

/// 同時に使えない指定の検査。
fn check_preview_options(spec: &PreviewSpec) -> Result<()> {
    if spec.max_side.is_some() && (spec.scale.is_some() || spec.grid) {
        return Err(PaintError::invalid_argument(
            "max-side cannot be combined with scale or grid",
        ));
    }
    if spec.downscale.is_some() && (spec.max_side.is_some() || spec.grid) {
        return Err(PaintError::invalid_argument(
            "downscale cannot be combined with max-side or grid",
        ));
    }
    if spec.depth && (spec.guide || spec.onion.range.is_some() || !spec.exclude_layers.is_empty()) {
        return Err(PaintError::invalid_argument(
            "depth cannot be combined with guide, onion or exclude-layer",
        ));
    }
    if spec.downscale == Some(0) {
        return Err(PaintError::invalid_argument("downscale must be >= 1"));
    }
    Ok(())
}

/// 重ねる前後のフレームと濃さ。`onion` の指定が無ければ None。
fn resolve_onion(p: &Project, spec: &OnionSpec) -> Result<Option<(motion::Neighbors, u8)>> {
    Ok(match spec {
        OnionSpec {
            range: Some(range),
            opacity,
            no_loop,
        } => Some((
            motion::neighbors(p, *range, !no_loop)?,
            opacity.unwrap_or(motion::DEFAULT_ONION_OPACITY),
        )),
        OnionSpec {
            opacity: None,
            no_loop: false,
            ..
        } => None,
        _ => {
            return Err(PaintError::invalid_argument(
                "onion-opacity and no-loop require onion",
            ))
        }
    })
}

/// preview の画素列と応答データ(出力先は呼び出し側が付ける)を作る。
pub fn preview_image(p: &Project, spec: PreviewSpec) -> Result<(Vec<Color>, u32, u32, Value)> {
    let background = spec.background.map(Color::parse).transpose()?;
    check_preview_options(&spec)?;
    let (target, mut canvas) = render::select_pixels(p, spec.layer, spec.exclude_layers)?;
    let depth_layer = match (spec.depth, spec.layer) {
        (false, _) => None,
        (true, Some(name)) => Some(p.layer_by_name(name)?),
        (true, None) => Some(p.active_layer_ref()),
    };
    if let Some(layer) = depth_layer {
        canvas = crate::depth::image(layer)?;
    }
    let onion = resolve_onion(p, &spec.onion)?;
    let current = onion.is_some().then(|| canvas.clone());
    if spec.guide {
        let guide = p.guide_ref()?;
        for (dst, g) in canvas.iter_mut().zip(guide.sample(p.width, p.height)) {
            *dst = g.over(*dst, guide.opacity);
        }
    }
    if let (Some((neighbors, opacity)), Some(current)) = (&onion, &current) {
        motion::draw_onion(
            p,
            &mut canvas,
            current,
            neighbors,
            *opacity,
            spec.layer,
            spec.exclude_layers,
        );
    }
    // 切り抜きの前にぼかし、矩形の端にも周囲の色が効くようにする
    if let Some(sigma) = spec.blur {
        canvas = render::blur(&canvas, p.width, p.height, sigma)?;
    }
    let mut view = render::View::new(p, canvas, spec.region)?;
    let shown = (view.x, view.y, view.width, view.height);
    if let Some(d) = spec.downscale {
        (view.pixels, view.width, view.height) =
            render::shrink_pixels(&view.pixels, view.width, view.height, d);
    }
    if let Some(axis) = spec.flip {
        view.flip(axis.into());
    }
    let (mut pixels, w, h, scale, downscale) = match spec.max_side {
        Some(max_side) => render::preview_fit(&view, max_side)?,
        None => {
            let (px, w, h, s) = if spec.grid {
                grid::grid_view(&view, spec.scale)?
            } else {
                render::preview_view(&view, spec.scale)?
            };
            (px, w, h, s, spec.downscale.unwrap_or(1))
        }
    };
    if let Some(bg) = background {
        render::flatten(&mut pixels, bg);
    }
    if spec.grayscale {
        render::grayscale(&mut pixels);
    }
    let mut data = json!({ "width": w, "height": h, "scale": scale, "grid": spec.grid });
    if spec.landmarks || !spec.landmark_lines.is_empty() {
        // 印の色が変わらないよう、画面全体に掛ける変換の後に重ねる
        let projection = Projection {
            x: shown.0,
            y: shown.1,
            width: shown.2,
            height: shown.3,
            shrink: spec.downscale.unwrap_or(1),
            flip_x: view.flip_x,
            flip_y: view.flip_y,
            fit: if spec.max_side.is_some() {
                downscale
            } else {
                1
            },
            scale,
            margin: spec.grid.then(|| grid::margins(&view)),
        };
        data["landmarks"] =
            crate::landmark::overlay(p, spec.landmark_lines, &projection, (&mut pixels, w, h))?;
    }
    if let Some(layer) = depth_layer {
        let mut depth = crate::depth::stats(layer, p.width, None).unwrap_or_default();
        depth["layer"] = json!(layer.name);
        data["depth"] = depth;
    }
    if downscale > 1 {
        data["downscale"] = json!(downscale);
    }
    if let Some(name) = spec.region {
        data["region"] = json!(name);
    }
    if spec.layer.is_some() {
        data["layer"] = json!(target);
    }
    if !spec.exclude_layers.is_empty() {
        data["excluded_layers"] = json!(spec.exclude_layers);
    }
    if spec.guide {
        data["guide"] = crate::guide::describe(p);
    }
    if let Some((neighbors, opacity)) = onion {
        data["onion"] = json!(neighbors);
        data["onion"]["opacity"] = json!(opacity);
        if p.frames.len() < 2 {
            data["warnings"] = json!(["the project has only one frame, so no onion skin is drawn"]);
        }
    }
    if let Some(axis) = spec.flip {
        data["flip"] = json!(axis);
    }
    if spec.grayscale {
        data["grayscale"] = json!(true);
    }
    if let Some(sigma) = spec.blur {
        data["blur"] = json!(sigma);
    }
    if let Some(bg) = background {
        data["background"] = json!(bg.to_hex());
    }
    Ok((pixels, w, h, data))
}

/// animate export(CLI / MCP 共通)。形式の省略時は出力先の拡張子 `.gif` なら GIF、それ以外は APNG。
pub fn animate_export(
    p: &Project,
    output: &std::path::Path,
    scale: Option<u32>,
    loops: u32,
    format: Option<crate::args::AnimateFormat>,
) -> Result<Value> {
    use crate::args::AnimateFormat;
    let format = format.unwrap_or_else(|| {
        let is_gif = output
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("gif"));
        if is_gif {
            AnimateFormat::Gif
        } else {
            AnimateFormat::Apng
        }
    });
    let mut data = json!({
        "output": output.display().to_string(),
        "scale": scale.unwrap_or(1),
        "frame_count": p.frames.len(),
        "loops": loops,
    });
    match format {
        AnimateFormat::Apng => {
            let (w, h) = render::animate_export_png(p, output, scale, loops)?;
            data["format"] = json!("apng");
            data["width"] = json!(w);
            data["height"] = json!(h);
        }
        AnimateFormat::Gif => {
            let info = render::animate_export_gif(p, output, scale, loops)?;
            data["format"] = json!("gif");
            data["width"] = json!(info.width);
            data["height"] = json!(info.height);
            data["color_count"] = json!(info.color_count);
            if !info.warnings.is_empty() {
                data["warnings"] = json!(info.warnings);
            }
        }
    }
    Ok(data)
}
