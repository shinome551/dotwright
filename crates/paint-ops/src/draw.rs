//! 描画系操作(draw.pixel / draw.line / draw.rect / fill)。

use paint_core::draw::{self, PaintMode};
use paint_core::{Project, Result};
use serde_json::Value;

use crate::args::{DrawLineArgs, DrawPixelArgs, DrawRectArgs, FillArgs};
use crate::util::{changed_data, resolve_draw_color};

fn paint_mode(blend: bool) -> PaintMode {
    if blend {
        PaintMode::Blend
    } else {
        PaintMode::Replace
    }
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
    let changed = draw::draw_line(
        p.active_layer_mut(),
        w,
        h,
        a.x1,
        a.y1,
        a.x2,
        a.y2,
        color,
        paint_mode(a.blend),
    )?;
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

pub fn fill(p: &mut Project, a: FillArgs, warnings: &mut Vec<String>) -> Result<Value> {
    let color = resolve_draw_color(p, &a.color, warnings)?;
    let (w, h) = (p.width, p.height);
    let changed = draw::flood_fill(p.active_layer_mut(), w, h, a.x, a.y, color)?;
    Ok(changed_data(p, changed))
}
