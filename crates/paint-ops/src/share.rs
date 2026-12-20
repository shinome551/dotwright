//! 素材間の共有: パレットの取り込み/書き出し、他プロジェクトからの stamp、PNG の取り込み。

use std::collections::BTreeSet;
use std::path::Path;

use paint_core::analyze::{self, BackgroundInfo, BackgroundMatch};
use paint_core::canvas::Layer;
use paint_core::depth::DepthTally;
use paint_core::draw::{check_coord_range, PaintMode};
use paint_core::resample::{self, Resample};
use paint_core::{interchange, render, Color, PaintError, PaletteMode, Project, Result};
use serde_json::{json, Value};

use crate::args::{ImportPngArgs, PaletteExportArgs, PaletteImportArgs, ResampleArg, StampArgs};
use crate::depth;
use crate::util::{
    background_spec, changed_data, check_tolerance, paint_mode, push_palette_warnings,
};

pub fn palette_import(p: &mut Project, a: PaletteImportArgs) -> Result<Value> {
    let entries = interchange::read_palette_file(Path::new(&a.from))?;
    let (added, updated) = interchange::import_palette(p, entries, a.replace);
    Ok(json!({
        "from": a.from,
        "added": added,
        "updated": updated,
        "replaced": a.replace,
        "palette_size": p.palette.len(),
    }))
}

pub fn palette_export(p: &Project, a: PaletteExportArgs) -> Result<Value> {
    interchange::write_palette_file(Path::new(&a.output), &p.palette)?;
    Ok(json!({ "output": a.output, "colors": p.palette.len() }))
}

/// 貼り込む色をパレット制約で検証する(locked=エラー / limited=警告1件にまとめる)。
fn check_colors(p: &Project, pixels: &[Color], warnings: &mut Vec<String>) -> Result<()> {
    let colors: BTreeSet<(u8, u8, u8, u8)> = pixels
        .iter()
        .filter(|c| !c.is_transparent())
        .map(|c| (c.r, c.g, c.b, c.a))
        .collect();
    let mut outside = Vec::new();
    for (r, g, b, al) in colors {
        if let Some(w) = p.check_palette_constraint(Color::rgba(r, g, b, al))? {
            outside.push(w);
        }
    }
    push_palette_warnings(&outside, warnings);
    Ok(())
}

/// src(sw x sh)を dst の (x, y) へ貼る。完全透明は貼らない。キャンバス外はクリップ。
/// (変化したピクセル数, はみ出しがあったか) を返す。
#[allow(clippy::too_many_arguments)]
pub(crate) fn paste(
    dst: &mut Layer,
    cw: u32,
    ch: u32,
    src: &[Color],
    sw: u32,
    sh: u32,
    x: i64,
    y: i64,
    mode: PaintMode,
) -> (u64, bool) {
    let mut changed = 0;
    let mut clipped = false;
    for sy in 0..sh as i64 {
        for sx in 0..sw as i64 {
            let (dx, dy) = (x + sx, y + sy);
            let c = src[(sy * sw as i64 + sx) as usize];
            if dx < 0 || dy < 0 || dx >= cw as i64 || dy >= ch as i64 {
                clipped = true;
                continue;
            }
            if c.a == 0 {
                continue;
            }
            let i = (dy * cw as i64 + dx) as usize;
            let old = dst.pixels[i];
            let new = match mode {
                PaintMode::Replace => c,
                PaintMode::Blend => c.over(old, 255),
            };
            if new != old {
                dst.pixels[i] = new;
                changed += 1;
            }
        }
    }
    (changed, clipped)
}

/// `paste` の深度つき版。`depth` は、貼る側の画素の番号と貼り先の座標から深度を返す。
#[allow(clippy::too_many_arguments)]
pub(crate) fn paste_depth(
    dst: &mut Layer,
    cw: u32,
    ch: u32,
    src: &[Color],
    sw: u32,
    x: i64,
    y: i64,
    mode: PaintMode,
    depth: impl Fn(usize, i64, i64) -> f32,
) -> DepthTally {
    let mut tally = DepthTally::default();
    for (s, c) in src.iter().enumerate().filter(|(_, c)| c.a > 0) {
        let (dx, dy) = (x + s as i64 % sw as i64, y + s as i64 / sw as i64);
        if dx >= 0 && dy >= 0 && dx < cw as i64 && dy < ch as i64 {
            let i = (dy * cw as i64 + dx) as usize;
            dst.put_depth(i, *c, depth(s, dx, dy), mode, &mut tally);
        }
    }
    tally
}

/// 他の .paint の合成結果(または指定レイヤー)をアクティブレイヤーへコピーして貼る。
pub fn stamp(p: &mut Project, a: StampArgs, warnings: &mut Vec<String>) -> Result<Value> {
    check_coord_range(&[a.x, a.y])?;
    let depth = depth::resolve(p, &a.depth)?;
    let src = Project::load(Path::new(&a.from))?;
    let frame = match a.frame {
        Some(i) => src.frames.get(i).ok_or_else(|| {
            PaintError::invalid_argument(format!(
                "frame {i} does not exist in {} ({} frames)",
                a.from,
                src.frames.len()
            ))
        })?,
        None => src.active_frame_ref(),
    };
    let pixels = match &a.layer {
        Some(name) => frame
            .layers
            .iter()
            .find(|l| &l.name == name)
            .ok_or_else(|| PaintError::UnknownLayer { name: name.clone() })?
            .pixels
            .clone(),
        None => render::composite_layers(&frame.layers, src.width, src.height),
    };
    check_colors(p, &pixels, warnings)?;
    let (w, h) = (p.width, p.height);
    let mode = paint_mode(a.blend);
    let layer = p.active_layer_mut();
    let mut data = if let Some(spec) = depth {
        let at = |_: usize, x: i64, y: i64| spec.at(x, y);
        let tally = paste_depth(layer, w, h, &pixels, src.width, a.x, a.y, mode, at);
        let mut data = changed_data(p, tally.changed);
        depth::note_tally(&mut data, &tally);
        data
    } else {
        let (changed, _) = paste(layer, w, h, &pixels, src.width, src.height, a.x, a.y, mode);
        changed_data(p, changed)
    };
    data["from"] = json!(a.from);
    data["source_width"] = json!(src.width);
    data["source_height"] = json!(src.height);
    Ok(data)
}

/// 取り込む倍率の上限。
const MAX_IMPORT_SCALE: f64 = 1000.0;

/// `--background` の指定があれば、その色を透明にする。
fn clear_import_background(
    p: &Project,
    a: &ImportPngArgs,
    pixels: &mut [Color],
    w: u32,
    h: u32,
) -> Result<Option<BackgroundInfo>> {
    let Some(spec) = background_spec(p, a.background.as_deref())? else {
        return Ok(None);
    };
    let matching = BackgroundMatch {
        tolerance: check_tolerance(a.background_tolerance.unwrap_or(0.0))?,
        everywhere: a.background_all,
    };
    analyze::clear_background(pixels, w, h, spec, matching).map(Some)
}

/// 取り込む倍率。`--fit` はキャンバスに収まるまで縮小だけを行う。
fn import_scale(a: &ImportPngArgs, source: (u32, u32), canvas: (u32, u32)) -> Result<f64> {
    Ok(match a.scale {
        Some(s) if s.is_finite() && s > 0.0 && s <= MAX_IMPORT_SCALE => s,
        Some(s) => {
            return Err(PaintError::invalid_argument(format!(
                "scale must be greater than 0 and at most {MAX_IMPORT_SCALE}, got {s}"
            )))
        }
        None if a.fit => (canvas.0 as f64 / source.0 as f64)
            .min(canvas.1 as f64 / source.1 as f64)
            .min(1.0),
        None => 1.0,
    })
}

/// 取り込む画素をパレットに合わせる: `--quantize` なら減色し、それ以外はパレット制約を検査する。
fn fit_to_palette(
    p: &Project,
    a: &ImportPngArgs,
    pixels: Vec<Color>,
    w: u32,
    h: u32,
    warnings: &mut Vec<String>,
) -> Result<Vec<Color>> {
    if a.quantize {
        let mut tmp = Layer::new(0, "import", w, h);
        tmp.pixels = pixels;
        let palette = p.palette.clone();
        paint_core::palette::quantize(&mut tmp, w, h, &palette, None)?;
        return Ok(tmp.pixels);
    }
    if p.palette_mode == PaletteMode::Locked {
        // 減色なしの取り込みは locked で大量のパレット外色を持ち込むため、明示を求める
        check_colors(p, &pixels, warnings).map_err(|e| match e {
            PaintError::PaletteViolation { color } => PaintError::PaletteViolation {
                color: format!("{color} (use --quantize to map the image to the palette)"),
            },
            e => e,
        })?;
    } else {
        check_colors(p, &pixels, warnings)?;
    }
    Ok(pixels)
}

/// PNG を新規レイヤーとして取り込む(最上層に追加してアクティブにする)。
/// 背景の透明化 → 拡大縮小 → 減色の順に行う(背景色が線の縁に混ざらないように)。
pub fn import_png(p: &mut Project, a: ImportPngArgs, warnings: &mut Vec<String>) -> Result<Value> {
    check_coord_range(&[a.x.unwrap_or(0), a.y.unwrap_or(0)])?;
    if a.fit && a.scale.is_some() {
        return Err(PaintError::invalid_argument(
            "fit cannot be combined with scale",
        ));
    }
    if a.background.is_none() && (a.background_all || a.background_tolerance.is_some()) {
        return Err(PaintError::invalid_argument(
            "background-all / background-tolerance require background",
        ));
    }
    if p.layers.iter().any(|l| l.name == a.layer) {
        return Err(PaintError::DuplicateName { name: a.layer });
    }
    let (source_w, source_h, mut pixels) = interchange::read_png(Path::new(&a.input))?;
    let (w, h) = (p.width, p.height);
    let background = clear_import_background(p, &a, &mut pixels, source_w, source_h)?;
    let scale = import_scale(&a, (source_w, source_h), (w, h))?;
    let scaled = |size: u32| ((size as f64 * scale).round() as u32).max(1);
    let (placed_w, placed_h) = (scaled(source_w), scaled(source_h));
    let origin = |given: Option<i64>, canvas: u32, size: u32| {
        given.unwrap_or(if a.fit {
            (canvas as i64 - size as i64).div_euclid(2)
        } else {
            0
        })
    };
    let (x, y) = (origin(a.x, w, placed_w), origin(a.y, h, placed_h));
    // 拡大縮小するときはキャンバスに載る分だけを直接求める
    let (iw, ih, to_x, to_y) = if (placed_w, placed_h) == (source_w, source_h) {
        (source_w, source_h, x, y)
    } else {
        let mode = match a.resample {
            ResampleArg::Average => Resample::Average,
            ResampleArg::Nearest => Resample::Nearest,
        };
        pixels = resample::place(
            &pixels,
            source_w,
            source_h,
            (placed_w, placed_h),
            (x, y),
            (w, h),
            mode,
        );
        (w, h, 0, 0)
    };
    let pixels = fit_to_palette(p, &a, pixels, iw, ih, warnings)?;
    p.add_layer(&a.layer, None)?;
    let (changed, _) = paste(
        p.active_layer_mut(),
        w,
        h,
        &pixels,
        iw,
        ih,
        to_x,
        to_y,
        PaintMode::Replace,
    );
    let mut data = changed_data(p, changed);
    data["input"] = json!(a.input);
    data["width"] = json!(source_w);
    data["height"] = json!(source_h);
    data["scale"] = json!(scale);
    data["placed"] = json!({ "x": x, "y": y, "width": placed_w, "height": placed_h });
    data["clipped"] =
        json!(x < 0 || y < 0 || x + placed_w as i64 > w as i64 || y + placed_h as i64 > h as i64);
    if let Some(background) = background {
        data["background"] = json!(background);
    }
    data["quantized"] = json!(a.quantize);
    Ok(data)
}
