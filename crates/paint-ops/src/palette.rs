//! パレット操作(add / remove / list / mode)と減色(quantize)。

use paint_core::{Color, PaletteMode, Project, Result};
use serde_json::{json, Value};

use crate::args::{NameArgs, PaletteAddArgs, PaletteModeArg, PaletteModeArgs, QuantizeArgs};
use crate::util::{changed_data, named_or_coords_rect};

impl From<PaletteModeArg> for PaletteMode {
    fn from(mode: PaletteModeArg) -> Self {
        match mode {
            PaletteModeArg::Free => PaletteMode::Free,
            PaletteModeArg::Limited => PaletteMode::Limited,
            PaletteModeArg::Locked => PaletteMode::Locked,
        }
    }
}

pub fn add(p: &mut Project, a: PaletteAddArgs) -> Result<Value> {
    let color = Color::parse(&a.color)?;
    p.palette_add(&a.name, color)?;
    Ok(json!({ "name": a.name, "color": color.to_hex() }))
}

pub fn remove(p: &mut Project, a: NameArgs) -> Result<Value> {
    p.palette_remove(&a.name)?;
    Ok(json!({ "removed": a.name }))
}

/// パレット一覧の応答データ。
pub fn list(p: &Project) -> Value {
    json!({ "palette": p.palette })
}

/// パレット制約モードの表示/変更(set省略時は現在値の表示のみ)。
pub fn mode(p: &mut Project, a: PaletteModeArgs) -> Result<Value> {
    if let Some(mode) = a.set {
        p.palette_mode = mode.into();
    }
    Ok(json!({ "palette_mode": p.palette_mode.as_str() }))
}

/// 領域内(省略時はレイヤー全体)の不透明ピクセルをパレット最近傍色へ減色する。
pub fn quantize(p: &mut Project, a: QuantizeArgs) -> Result<Value> {
    let rect = named_or_coords_rect(p, a.region.as_deref(), a.x, a.y, a.width, a.height)?;
    let (w, h) = (p.width, p.height);
    let palette = p.palette.clone();
    let changed = paint_core::palette::quantize(p.active_layer_mut(), w, h, &palette, rect)?;
    let mut data = changed_data(p, changed);
    data["palette_size"] = json!(palette.len());
    Ok(data)
}
