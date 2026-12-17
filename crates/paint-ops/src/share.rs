//! 素材間の共有: パレットの取り込み/書き出し、他プロジェクトからの stamp、PNG の取り込み。

use std::collections::BTreeSet;
use std::path::Path;

use paint_core::canvas::Layer;
use paint_core::draw::{check_coord_range, PaintMode};
use paint_core::{interchange, render, Color, PaintError, PaletteMode, Project, Result};
use serde_json::{json, Value};

use crate::args::{ImportPngArgs, PaletteExportArgs, PaletteImportArgs, StampArgs};
use crate::util::changed_data;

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
    if let Some(first) = outside.first() {
        warnings.push(if outside.len() == 1 {
            first.clone()
        } else {
            format!(
                "{} colors are not in the palette (e.g. {first})",
                outside.len()
            )
        });
    }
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

/// 他の .paint の合成結果(または指定レイヤー)をアクティブレイヤーへコピーして貼る。
pub fn stamp(p: &mut Project, a: StampArgs, warnings: &mut Vec<String>) -> Result<Value> {
    check_coord_range(&[a.x, a.y])?;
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
    let mode = if a.blend {
        PaintMode::Blend
    } else {
        PaintMode::Replace
    };
    let (changed, _) = paste(
        p.active_layer_mut(),
        w,
        h,
        &pixels,
        src.width,
        src.height,
        a.x,
        a.y,
        mode,
    );
    let mut data = changed_data(p, changed);
    data["from"] = json!(a.from);
    data["source_width"] = json!(src.width);
    data["source_height"] = json!(src.height);
    Ok(data)
}

/// PNG を新規レイヤーとして取り込む(最上層に追加してアクティブにする)。
pub fn import_png(p: &mut Project, a: ImportPngArgs, warnings: &mut Vec<String>) -> Result<Value> {
    check_coord_range(&[a.x, a.y])?;
    if p.layers.iter().any(|l| l.name == a.layer) {
        return Err(PaintError::DuplicateName { name: a.layer });
    }
    let (iw, ih, mut pixels) = interchange::read_png(Path::new(&a.input))?;
    if a.quantize {
        let mut tmp = Layer::new(0, "import", iw, ih);
        tmp.pixels = pixels;
        let palette = p.palette.clone();
        paint_core::palette::quantize(&mut tmp, iw, ih, &palette, None)?;
        pixels = tmp.pixels;
    } else if p.palette_mode == PaletteMode::Locked {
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
    let (w, h) = (p.width, p.height);
    p.add_layer(&a.layer, None)?;
    let (changed, clipped) = paste(
        p.active_layer_mut(),
        w,
        h,
        &pixels,
        iw,
        ih,
        a.x,
        a.y,
        PaintMode::Replace,
    );
    let mut data = changed_data(p, changed);
    data["input"] = json!(a.input);
    data["width"] = json!(iw);
    data["height"] = json!(ih);
    data["clipped"] = json!(clipped);
    data["quantized"] = json!(a.quantize);
    Ok(data)
}
