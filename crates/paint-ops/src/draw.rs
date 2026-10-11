//! 描画系操作(draw.pixel / line / rect / ellipse / polygon / curve / fill / outline)。

use paint_core::draw::{self, PaintMode};
use paint_core::shape::{self, FillRule, Stroke};
use paint_core::{Project, Result};
use serde_json::{json, Value};

use crate::args::{
    DrawCurveArgs, DrawEllipseArgs, DrawLineArgs, DrawPixelArgs, DrawPolygonArgs, DrawRectArgs,
    FillArgs, FillRuleArg, OutlineArgs,
};
use crate::util::{changed_data, resolve_draw_color};

fn paint_mode(blend: bool) -> PaintMode {
    if blend {
        PaintMode::Blend
    } else {
        PaintMode::Replace
    }
}

fn stroke(width: u32, dash: Option<&str>) -> Result<Stroke> {
    Ok(Stroke {
        width,
        dash: dash.map(shape::parse_dash).transpose()?,
    })
}

pub fn pixel(p: &mut Project, a: DrawPixelArgs, warnings: &mut Vec<String>) -> Result<Value> {
    let color = resolve_draw_color(p, &a.color, warnings)?;
    let (w, h) = (p.width, p.height);
    let changed = draw::set_pixel(
        p.active_layer_mut(),
        w,
        h,
        a.x,
        a.y,
        color,
        paint_mode(a.blend),
    )?;
    Ok(changed_data(p, changed))
}

pub fn line(p: &mut Project, a: DrawLineArgs, warnings: &mut Vec<String>) -> Result<Value> {
    let color = resolve_draw_color(p, &a.color, warnings)?;
    let (w, h) = (p.width, p.height);
    let changed = if a.width == 1 && a.dash.is_none() {
        draw::draw_line(
            p.active_layer_mut(),
            w,
            h,
            a.x1,
            a.y1,
            a.x2,
            a.y2,
            color,
            paint_mode(a.blend),
        )?
    } else {
        draw::check_coord_range(&[a.x1, a.y1, a.x2, a.y2])?;
        let pts = [(a.x1 as f64, a.y1 as f64), (a.x2 as f64, a.y2 as f64)];
        let mask = shape::stroke_polyline(w, h, &pts, stroke(a.width, a.dash.as_deref())?, false)?;
        mask.paint(p.active_layer_mut(), color, paint_mode(a.blend))
    };
    Ok(changed_data(p, changed))
}

pub fn rect(p: &mut Project, a: DrawRectArgs, warnings: &mut Vec<String>) -> Result<Value> {
    let color = resolve_draw_color(p, &a.color, warnings)?;
    let (w, h) = (p.width, p.height);
    let changed = draw::draw_rect(
        p.active_layer_mut(),
        w,
        h,
        a.x,
        a.y,
        a.width,
        a.height,
        color,
        a.fill,
        paint_mode(a.blend),
    )?;
    Ok(changed_data(p, changed))
}

pub fn ellipse(p: &mut Project, a: DrawEllipseArgs, warnings: &mut Vec<String>) -> Result<Value> {
    let color = resolve_draw_color(p, &a.color, warnings)?;
    let stroke_color = match &a.stroke {
        Some(spec) => resolve_draw_color(p, spec, warnings)?,
        None => color,
    };
    let (w, h) = (p.width, p.height);
    let (edge, interior) = shape::ellipse_masks(w, h, a.x, a.y, a.width, a.height)?;
    let mode = paint_mode(a.blend);
    let layer = p.active_layer_mut();
    let mut changed = edge.paint(layer, stroke_color, mode);
    if a.fill {
        changed += interior.paint(layer, color, mode);
    }
    Ok(changed_data(p, changed))
}

pub fn polygon(p: &mut Project, a: DrawPolygonArgs, warnings: &mut Vec<String>) -> Result<Value> {
    let color = resolve_draw_color(p, &a.color, warnings)?;
    let pts = shape::parse_points(&a.points)?;
    let rule = match a.rule {
        FillRuleArg::Evenodd => FillRule::EvenOdd,
        FillRuleArg::Nonzero => FillRule::NonZero,
    };
    let (w, h) = (p.width, p.height);
    let mask = shape::polygon_mask(w, h, &pts, a.fill, rule)?;
    let changed = mask.paint(p.active_layer_mut(), color, paint_mode(a.blend));
    Ok(changed_data(p, changed))
}

pub fn curve(p: &mut Project, a: DrawCurveArgs, warnings: &mut Vec<String>) -> Result<Value> {
    let color = resolve_draw_color(p, &a.color, warnings)?;
    let ctrl = shape::parse_points(&a.points)?;
    let path = shape::bezier_points(&ctrl)?;
    let (w, h) = (p.width, p.height);
    let mask = shape::stroke_polyline(w, h, &path, stroke(a.width, a.dash.as_deref())?, true)?;
    let changed = mask.paint(p.active_layer_mut(), color, paint_mode(a.blend));
    Ok(changed_data(p, changed))
}

pub fn fill(p: &mut Project, a: FillArgs, warnings: &mut Vec<String>) -> Result<Value> {
    let color = resolve_draw_color(p, &a.color, warnings)?;
    let (w, h) = (p.width, p.height);
    let changed = draw::flood_fill(p.active_layer_mut(), w, h, a.x, a.y, color)?;
    Ok(changed_data(p, changed))
}

/// 対象レイヤー(省略時はアクティブ)の不透明部の外周を1px縁取る。
pub fn outline(p: &mut Project, a: OutlineArgs, warnings: &mut Vec<String>) -> Result<Value> {
    let color = resolve_draw_color(p, &a.color, warnings)?;
    let (w, h) = (p.width, p.height);
    let name = match a.layer {
        Some(name) => name,
        None => p.active_layer_ref().name.clone(),
    };
    let i = p.layer_index_by_name(&name)?;
    let layer = &mut p.layers[i];
    let mask = shape::outline_mask(layer, w, h, a.corners);
    let changed = mask.paint(layer, color, paint_mode(a.blend));
    Ok(json!({ "changed_pixels": changed, "layer": name }))
}
