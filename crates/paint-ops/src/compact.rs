//! 配布用の .paint の書き出し(compact)。
//!
//! 履歴・チェックポイント・ガイドを常に落とし、ほかの編集情報は指定された物だけ落とす。
//! 見えている絵・フレームの数・表示時間は変えない。

use std::path::{Path, PathBuf};

use paint_core::canvas::Layer;
use paint_core::frame::Frame;
use paint_core::history::History;
use paint_core::palette::PaletteMode;
use paint_core::render::composite_layers;
use paint_core::{oplog, PaintError, Project, Result};
use serde_json::{json, Map, Value};

use crate::args::{CompactArgs, DropItem};
use crate::project::check_target;

/// 落とした物の件数。0件の物は応答に載せない。
#[derive(Default)]
struct Dropped(Map<String, Value>);

impl Dropped {
    fn add(&mut self, key: &str, count: usize) {
        if count > 0 {
            let sum = count as u64 + self.0.get(key).and_then(Value::as_u64).unwrap_or(0);
            self.0.insert(key.into(), json!(sum));
        }
    }
}

/// `file` から読んだ `p` を、指定された範囲を落として別の .paint に書き出す。`p` と `file` は変えない。
pub fn compact(p: &Project, file: &Path, a: CompactArgs) -> Result<Value> {
    let output = PathBuf::from(&a.output);
    if is_same_file(file, &output) {
        return Err(PaintError::invalid_argument(
            "output must differ from the project file (compact never modifies the original)",
        ));
    }
    check_target(&output, a.force)?;

    let drops = |item: DropItem| a.drop.contains(&item);
    let mut dropped = Dropped::default();
    let mut warnings = Vec::new();
    dropped.add("undo", p.history.undo.len());
    dropped.add("redo", p.history.redo.len());
    dropped.add("checkpoints", p.history.checkpoints.len());
    dropped.add("guide", p.guide.is_some() as usize);

    let mut out = Project {
        format_version: p.format_version,
        width: p.width,
        height: p.height,
        active_frame: p.active_frame,
        frames: (p.frames.iter())
            .map(|f| compact_frame(f, p.width, p.height, &a, &mut dropped))
            .collect(),
        palette: p.palette.clone(),
        palette_mode: p.palette_mode,
        regions: p.regions.clone(),
        guide: None,
        landmarks: p.landmarks.clone(),
        perspective: p.perspective.clone(),
        definitions: p.definitions.clone(),
        history: History {
            history_limit: p.history.history_limit,
            ..History::default()
        },
        metadata: p.metadata.clone(),
    };
    if drops(DropItem::Palette) {
        dropped.add("palette", out.palette.len());
        out.palette.clear();
        // 空のパレットで制限モードを残すと、受け取った側で何も描けなくなる
        out.palette_mode = PaletteMode::Free;
    }
    if drops(DropItem::Regions) {
        dropped.add("regions", out.regions.len());
        out.regions.clear();
    }
    if drops(DropItem::Landmarks) {
        dropped.add("landmarks", out.landmarks.len());
        out.landmarks.clear();
    }
    if drops(DropItem::Perspective) {
        dropped.add("perspective", out.perspective.take().is_some() as usize);
    }
    if drops(DropItem::Definitions) {
        dropped.add("definitions", out.definitions.len());
        out.definitions.clear();
    } else if drops(DropItem::Palette) && !p.palette.is_empty() && !out.definitions.is_empty() {
        warnings.push(
            "definitions are kept but the palette is dropped; definitions that use palette color names can no longer be placed"
                .to_string(),
        );
    }

    let mut hidden: Vec<&str> = (out.frames.iter().flat_map(|f| &f.layers))
        .filter(|l| !l.visible)
        .map(|l| l.name.as_str())
        .collect();
    hidden.sort_unstable();
    hidden.dedup();
    if !hidden.is_empty() {
        warnings.push(format!(
            "hidden layers are included: {} (use drop hidden-layers or flatten to leave them out)",
            hidden.join(", ")
        ));
    }

    out.save(&output)?;
    // 上書きした .paint の操作ログは、新しい中身とは無関係になる
    oplog::rotate_best_effort(&output);

    let mut data = json!({
        "output": a.output,
        "input_bytes": std::fs::metadata(file)?.len(),
        "output_bytes": std::fs::metadata(&output)?.len(),
        "frames": out.frames.len(),
        "flattened": a.flatten,
        "dropped": dropped.0,
    });
    if !warnings.is_empty() {
        data["warnings"] = json!(warnings);
    }
    Ok(data)
}

fn compact_frame(
    frame: &Frame,
    width: u32,
    height: u32,
    a: &CompactArgs,
    dropped: &mut Dropped,
) -> Frame {
    let drop_hidden = a.flatten || a.drop.contains(&DropItem::HiddenLayers);
    let drop_depth = a.flatten || a.drop.contains(&DropItem::Depth);
    let mut kept: Vec<&Layer> = Vec::new();
    for layer in &frame.layers {
        if drop_hidden && !layer.visible {
            dropped.add("hidden_layers", 1);
            continue;
        }
        if drop_depth && layer.depth.is_some() {
            dropped.add("depth", 1);
        }
        kept.push(layer);
    }
    let layers = if a.flatten {
        dropped.add("merged_layers", kept.len().saturating_sub(1));
        let mut flat = Layer::new(0, "flattened", width, height);
        flat.pixels = composite_layers(&frame.layers, width, height);
        vec![flat]
    } else if kept.is_empty() {
        // レイヤーは最低1枚必要なので、見えるレイヤーが無いフレームには透明な1枚を置く
        vec![Layer::new(0, "background", width, height)]
    } else {
        kept.into_iter()
            .map(|l| Layer {
                depth: if drop_depth { None } else { l.depth.clone() },
                ..l.clone()
            })
            .collect()
    };
    let active_kept = layers.iter().any(|l| l.id == frame.active_layer);
    Frame {
        id: frame.id,
        duration_ms: frame.duration_ms,
        active_layer: if active_kept {
            frame.active_layer
        } else {
            layers.last().expect("at least one layer").id
        },
        layers,
    }
}

/// 表記の違う同じパス(相対・大文字小文字・リンク)も同じファイルとみなす。
fn is_same_file(a: &Path, b: &Path) -> bool {
    match (a.canonicalize(), b.canonicalize()) {
        (Ok(a), Ok(b)) => a == b,
        _ => a == b,
    }
}
