//! 矩形領域操作(copy / move / mirror / recolor / rotate / scale / warp / define / undefine)。

use paint_core::region::{self, Falloff, MirrorAxis, Rotation, Warp};
use paint_core::{Project, Result};
use serde_json::{json, Value};

use crate::args::{
    Axis, FalloffArg, NameArgs, RegionCopyArgs, RegionDefineArgs, RegionMirrorArgs,
    RegionRecolorArgs, RegionRotateArgs, RegionScaleArgs, RegionWarpArgs,
};
use crate::util::{changed_data, named_or_coords_rect, required_rect, resolve_draw_color};

impl From<Axis> for MirrorAxis {
    fn from(axis: Axis) -> Self {
        match axis {
            Axis::H => MirrorAxis::Horizontal,
            Axis::V => MirrorAxis::Vertical,
        }
    }
}

/// copy(mv=false)と move(mv=true)。移動時は移動元を透明化する。
pub fn copy_or_move(p: &mut Project, a: RegionCopyArgs, mv: bool) -> Result<Value> {
    let (w, h) = (p.width, p.height);
    let rect = required_rect(p, a.region.as_deref(), a.x, a.y, a.width, a.height)?;
    let what = if mv { "region move" } else { "region copy" };
    p.active_layer_ref().require_no_depth(what)?;
    let changed = if mv {
        region::move_rect(p.active_layer_mut(), w, h, rect, a.to_x, a.to_y)?
    } else {
        region::copy(p.active_layer_mut(), w, h, rect, a.to_x, a.to_y)?
    };
    Ok(changed_data(p, changed))
}

pub fn mirror(p: &mut Project, a: RegionMirrorArgs) -> Result<Value> {
    let rect = named_or_coords_rect(p, a.region.as_deref(), a.x, a.y, a.width, a.height)?;
    let (w, h) = (p.width, p.height);
    p.active_layer_ref().require_no_depth("region mirror")?;
    let changed = region::mirror(p.active_layer_mut(), w, h, a.axis.into(), rect)?;
    Ok(changed_data(p, changed))
}

pub fn recolor(p: &mut Project, a: RegionRecolorArgs, warnings: &mut Vec<String>) -> Result<Value> {
    let rect = named_or_coords_rect(p, a.region.as_deref(), a.x, a.y, a.width, a.height)?;
    // from は既存ピクセルの照合対象なので制約チェックは to のみ
    let from = p.resolve_color(&a.from_color)?;
    let to = resolve_draw_color(p, &a.to_color, warnings)?;
    if to.is_transparent() {
        p.active_layer_ref()
            .require_no_depth("region recolor to transparent")?;
    }
    let (w, h) = (p.width, p.height);
    let changed = region::recolor(p.active_layer_mut(), w, h, from, to, rect)?;
    Ok(changed_data(p, changed))
}

pub fn rotate(p: &mut Project, a: RegionRotateArgs) -> Result<Value> {
    let rect = named_or_coords_rect(p, a.region.as_deref(), a.x, a.y, a.width, a.height)?;
    let rotation = Rotation::from_degrees(a.degrees)?;
    let (w, h) = (p.width, p.height);
    p.active_layer_ref().require_no_depth("region rotate")?;
    let changed = region::rotate(p.active_layer_mut(), w, h, rotation, rect)?;
    Ok(changed_data(p, changed))
}

pub fn scale(p: &mut Project, a: RegionScaleArgs) -> Result<Value> {
    let src = required_rect(p, a.region.as_deref(), a.x, a.y, a.width, a.height)?;
    let (w, h) = (p.width, p.height);
    p.active_layer_ref().require_no_depth("region scale")?;
    let changed = region::scale(
        p.active_layer_mut(),
        w,
        h,
        src,
        a.to_x,
        a.to_y,
        a.to_width,
        a.to_height,
    )?;
    Ok(changed_data(p, changed))
}

pub fn warp(p: &mut Project, a: RegionWarpArgs) -> Result<Value> {
    let warp = Warp {
        x: a.x,
        y: a.y,
        radius: a.radius,
        dx: a.dx,
        dy: a.dy,
        falloff: match a.falloff {
            FalloffArg::Smooth => Falloff::Smooth,
            FalloffArg::Linear => Falloff::Linear,
        },
    };
    let (w, h) = (p.width, p.height);
    p.active_layer_ref().require_no_depth("region warp")?;
    let changed = region::warp(p.active_layer_mut(), w, h, warp)?;
    Ok(changed_data(p, changed))
}

pub fn define(p: &mut Project, a: RegionDefineArgs) -> Result<Value> {
    let region = p.region_define(&a.name, a.x, a.y, a.width, a.height)?;
    Ok(json!({ "region": region }))
}

pub fn undefine(p: &mut Project, a: NameArgs) -> Result<Value> {
    p.region_undefine(&a.name)?;
    Ok(json!({
        "removed": a.name,
        "regions": p.regions.iter().map(|r| &r.name).collect::<Vec<_>>(),
    }))
}

/// region一覧の応答データ。
pub fn list(p: &Project) -> Value {
    json!({ "regions": p.regions })
}
