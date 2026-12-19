//! 描画系操作(draw.pixel / line / rect / ellipse / polygon / curve / text / gradient / fill / outline)。
//!
//! outline 以外は `--mirror-x` / `--mirror-y` で対称描画できる(mirror.rs)。

use paint_core::draw::{self, PaintMode};
use paint_core::font::{self, Font, TextStyle};
use paint_core::gradient::{Dither, Gradient, GradientAxis};
use paint_core::region::Rect;
use paint_core::shape::{self, Cap, FillRule, Mask, Point, Stroke, Taper};
use paint_core::{PaintError, Project, Result};
use serde_json::{json, Value};

use crate::args::{
    CapArg, DitherArg, DrawCurveArgs, DrawEllipseArgs, DrawGradientArgs, DrawLineArgs,
    DrawPixelArgs, DrawPolygonArgs, DrawRectArgs, DrawTextArgs, FillArgs, FillRuleArg, FontArg,
    GradientAxisArg, OutlineArgs,
};
use crate::mirror::{draw_mirrored, Mirror};
use crate::perspective::space_points;
use crate::util::{changed_data, check_tolerance, resolve_draw_color};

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

/// 太さ・端の形・破線の指定。`line` と `curve` で共通。
struct StrokeSpec<'a> {
    width: u32,
    width_start: Option<u32>,
    width_end: Option<u32>,
    cap_start: Option<CapArg>,
    cap_end: Option<CapArg>,
    dash: Option<&'a str>,
}

impl StrokeSpec<'_> {
    /// 先細りか端の形が指定されていれば、その帯の描き方を返す。
    fn taper(&self) -> Result<Option<Taper>> {
        if self.width_start.is_none()
            && self.width_end.is_none()
            && self.cap_start.is_none()
            && self.cap_end.is_none()
        {
            return Ok(None);
        }
        if self.dash.is_some() {
            return Err(PaintError::invalid_argument(
                "dash cannot be combined with width-start / width-end / cap-start / cap-end",
            ));
        }
        let cap = |c: Option<CapArg>| match c {
            None | Some(CapArg::Flat) => Cap::Flat,
            Some(CapArg::Round) => Cap::Round,
            Some(CapArg::Pointed) => Cap::Pointed,
        };
        Ok(Some(Taper {
            start: self.width_start.unwrap_or(self.width),
            end: self.width_end.unwrap_or(self.width),
            cap_start: cap(self.cap_start),
            cap_end: cap(self.cap_end),
        }))
    }

    fn mask(&self, w: u32, h: u32, pts: &[Point], pixel_perfect: bool) -> Result<Mask> {
        match self.taper()? {
            Some(taper) => shape::taper_polyline(w, h, pts, taper),
            None => {
                shape::stroke_polyline(w, h, pts, stroke(self.width, self.dash)?, pixel_perfect)
            }
        }
    }
}

pub fn pixel(p: &mut Project, a: DrawPixelArgs, warnings: &mut Vec<String>) -> Result<Value> {
    let mirror = Mirror::resolve(p, a.mirror_x, a.mirror_y)?;
    draw_mirrored(p, mirror, a.blend, warnings, |p, warnings| {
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
    })
}

pub fn line(p: &mut Project, a: DrawLineArgs, warnings: &mut Vec<String>) -> Result<Value> {
    let mirror = Mirror::resolve(p, a.mirror_x, a.mirror_y)?;
    draw_mirrored(p, mirror, a.blend, warnings, |p, warnings| {
        let color = resolve_draw_color(p, &a.color, warnings)?;
        let (w, h) = (p.width, p.height);
        let spec = StrokeSpec {
            width: a.width,
            width_start: a.width_start,
            width_end: a.width_end,
            cap_start: a.cap_start,
            cap_end: a.cap_end,
            dash: a.dash.as_deref(),
        };
        let (x1, y1, x2, y2) = match (&a.space, a.x1, a.y1, a.x2, a.y2) {
            (None, Some(x1), Some(y1), Some(x2), Some(y2)) => (x1, y1, x2, y2),
            (Some(space), None, None, None, None) => {
                let pts = space_points(p, space)?;
                if pts.len() < 2 {
                    return Err(PaintError::invalid_argument(
                        "space line needs at least 2 points",
                    ));
                }
                let mask = spec.mask(w, h, &pts, false)?;
                let changed = mask.paint(p.active_layer_mut(), color, paint_mode(a.blend));
                return Ok(changed_data(p, changed));
            }
            _ => {
                return Err(PaintError::invalid_argument(
                    "specify either x1 / y1 / x2 / y2 (all four) or space",
                ))
            }
        };
        let changed = if a.width == 1 && a.dash.is_none() && spec.taper()?.is_none() {
            draw::draw_line(
                p.active_layer_mut(),
                w,
                h,
                x1,
                y1,
                x2,
                y2,
                color,
                paint_mode(a.blend),
            )?
        } else {
            draw::check_coord_range(&[x1, y1, x2, y2])?;
            let pts = [(x1 as f64, y1 as f64), (x2 as f64, y2 as f64)];
            let mask = spec.mask(w, h, &pts, false)?;
            mask.paint(p.active_layer_mut(), color, paint_mode(a.blend))
        };
        Ok(changed_data(p, changed))
    })
}

/// 矩形。`stroke` 指定時は枠線をその色で描き、fill なら内側(枠線を除く)を color で塗る。
pub fn rect(p: &mut Project, a: DrawRectArgs, warnings: &mut Vec<String>) -> Result<Value> {
    let mirror = Mirror::resolve(p, a.mirror_x, a.mirror_y)?;
    draw_mirrored(p, mirror, a.blend, warnings, |p, warnings| {
        let color = resolve_draw_color(p, &a.color, warnings)?;
        let (w, h) = (p.width, p.height);
        let mode = paint_mode(a.blend);
        let changed = match &a.stroke {
            None => draw::draw_rect(
                p.active_layer_mut(),
                w,
                h,
                a.x,
                a.y,
                a.width,
                a.height,
                color,
                a.fill,
                mode,
            )?,
            Some(spec) => {
                let stroke_color = resolve_draw_color(p, spec, warnings)?;
                let layer = p.active_layer_mut();
                let mut changed = draw::draw_rect(
                    layer,
                    w,
                    h,
                    a.x,
                    a.y,
                    a.width,
                    a.height,
                    stroke_color,
                    false,
                    mode,
                )?;
                if a.fill && a.width > 2 && a.height > 2 {
                    changed += draw::draw_rect(
                        layer,
                        w,
                        h,
                        a.x.saturating_add(1),
                        a.y.saturating_add(1),
                        a.width - 2,
                        a.height - 2,
                        color,
                        true,
                        mode,
                    )?;
                }
                changed
            }
        };
        Ok(changed_data(p, changed))
    })
}

pub fn ellipse(p: &mut Project, a: DrawEllipseArgs, warnings: &mut Vec<String>) -> Result<Value> {
    let mirror = Mirror::resolve(p, a.mirror_x, a.mirror_y)?;
    draw_mirrored(p, mirror, a.blend, warnings, |p, warnings| {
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
    })
}

/// 多角形。`stroke` 指定時は輪郭をその色で描き、fill なら内側(輪郭を除く)を color で塗る。
pub fn polygon(p: &mut Project, a: DrawPolygonArgs, warnings: &mut Vec<String>) -> Result<Value> {
    let mirror = Mirror::resolve(p, a.mirror_x, a.mirror_y)?;
    draw_mirrored(p, mirror, a.blend, warnings, |p, warnings| {
        let color = resolve_draw_color(p, &a.color, warnings)?;
        let pts = match (&a.points, &a.space) {
            (Some(points), None) => shape::parse_points(points)?,
            (None, Some(space)) => space_points(p, space)?,
            _ => {
                return Err(PaintError::invalid_argument(
                    "specify either points or space",
                ))
            }
        };
        let rule = match a.rule {
            FillRuleArg::Evenodd => FillRule::EvenOdd,
            FillRuleArg::Nonzero => FillRule::NonZero,
        };
        let (w, h) = (p.width, p.height);
        let mode = paint_mode(a.blend);
        let changed = match &a.stroke {
            None => {
                let mask = shape::polygon_mask(w, h, &pts, a.fill, rule)?;
                mask.paint(p.active_layer_mut(), color, mode)
            }
            Some(spec) => {
                let stroke_color = resolve_draw_color(p, spec, warnings)?;
                let edge = shape::polygon_mask(w, h, &pts, false, rule)?;
                let layer = p.active_layer_mut();
                let mut changed = edge.paint(layer, stroke_color, mode);
                if a.fill {
                    let mut interior = shape::polygon_mask(w, h, &pts, true, rule)?;
                    interior.subtract(&edge);
                    changed += interior.paint(layer, color, mode);
                }
                changed
            }
        };
        Ok(changed_data(p, changed))
    })
}

pub fn curve(p: &mut Project, a: DrawCurveArgs, warnings: &mut Vec<String>) -> Result<Value> {
    let mirror = Mirror::resolve(p, a.mirror_x, a.mirror_y)?;
    draw_mirrored(p, mirror, a.blend, warnings, |p, warnings| {
        let color = resolve_draw_color(p, &a.color, warnings)?;
        let ctrl = shape::parse_points(&a.points)?;
        let path = shape::bezier_points(&ctrl)?;
        let (w, h) = (p.width, p.height);
        let spec = StrokeSpec {
            width: a.width,
            width_start: a.width_start,
            width_end: a.width_end,
            cap_start: a.cap_start,
            cap_end: a.cap_end,
            dash: a.dash.as_deref(),
        };
        let mask = spec.mask(w, h, &path, true)?;
        let changed = mask.paint(p.active_layer_mut(), color, paint_mode(a.blend));
        Ok(changed_data(p, changed))
    })
}

/// 塗りを外側へ広げる幅の上限。
const MAX_GROW: u32 = 64;

/// flood fill。塗る範囲がレイヤーの内容で決まるため、対称描画は鏡像の開始点からも
/// 範囲を求める(鏡像の開始点がキャンバス外・範囲外・壁の上ならその分は塗らない)。
/// 範囲はすべて描く前の状態で決め、まとめて1回で塗る。
pub fn fill(p: &mut Project, a: FillArgs, warnings: &mut Vec<String>) -> Result<Value> {
    let mirror = Mirror::resolve(p, a.mirror_x, a.mirror_y)?;
    let color = resolve_draw_color(p, &a.color, warnings)?;
    let tolerance = check_tolerance(a.tolerance)?;
    if a.grow > MAX_GROW {
        return Err(PaintError::invalid_argument(format!(
            "grow must be <= {MAX_GROW}"
        )));
    }
    let (w, h) = (p.width, p.height);
    draw::check_point(w, h, a.x, a.y)?;
    let limit = p
        .resolve_region(a.region.as_deref())?
        .unwrap_or(Rect::new(0, 0, w, h));
    let (x1, y1) = (
        limit.x + limit.width as i64 - 1,
        limit.y + limit.height as i64 - 1,
    );
    let position = |i: usize| (i as i64 % w as i64, i as i64 / w as i64);
    let in_limit = |x: i64, y: i64| x >= limit.x && y >= limit.y && x <= x1 && y <= y1;
    let walls = a
        .boundary_layer
        .iter()
        .map(|name| Ok(&p.layers[p.layer_index_by_name(name)?]))
        .collect::<Result<Vec<_>>>()?;
    let is_wall = |i: usize| walls.iter().any(|l| !l.pixels[i].is_transparent());
    let blocked = |x: i64, y: i64| {
        if !in_limit(x, y) {
            Some("outside the region")
        } else if is_wall((y * w as i64 + x) as usize) {
            Some("on the boundary layer")
        } else {
            None
        }
    };
    if let Some(reason) = blocked(a.x, a.y) {
        return Err(PaintError::invalid_argument(format!(
            "fill start point ({}, {}) is {reason}",
            a.x, a.y
        )));
    }

    let pixels = &p.active_layer_ref().pixels;
    let flood = |x: i64, y: i64| {
        let target = pixels[(y * w as i64 + x) as usize];
        draw::flood_region(w, h, x, y, |i| {
            let (px, py) = position(i);
            let same = if tolerance == 0.0 {
                pixels[i] == target
            } else {
                pixels[i].distance(target) <= tolerance
            };
            same && in_limit(px, py) && !is_wall(i)
        })
    };
    let mut region = flood(a.x, a.y)?;
    let mut skipped = Vec::new();
    if let Some(m) = mirror {
        for (mx, my) in m.images(a.x, a.y) {
            if draw::check_point(w, h, mx, my).is_err() || blocked(mx, my).is_some() {
                skipped.push(json!([mx, my]));
                continue;
            }
            for (r, f) in region.iter_mut().zip(flood(mx, my)?) {
                *r |= f;
            }
        }
    }

    // 漏れの手がかり: 広げる前の範囲の外接矩形と、塗れる範囲の端に触れた辺
    let mut count = 0u64;
    let (mut min, mut max) = ((i64::MAX, i64::MAX), (0, 0));
    for (x, y) in (0..region.len()).filter(|&i| region[i]).map(position) {
        count += 1;
        min = (min.0.min(x), min.1.min(y));
        max = (max.0.max(x), max.1.max(y));
    }
    let edges: Vec<&str> = [
        ("left", min.0 == limit.x),
        ("top", min.1 == limit.y),
        ("right", max.0 == x1),
        ("bottom", max.1 == y1),
    ]
    .into_iter()
    .filter_map(|(name, touched)| touched.then_some(name))
    .collect();
    let filled = json!({
        "pixels": count,
        "bbox": { "x": min.0, "y": min.1, "width": max.0 - min.0 + 1, "height": max.1 - min.1 + 1 },
        "touches_edge": edges,
    });
    // 囲まれた領域を塗る意図が明らかなときだけ警告する(背景を塗る普通の fill は端に触れて当然)
    if !edges.is_empty() && (!walls.is_empty() || a.region.is_some()) {
        let what = if a.region.is_some() {
            "region"
        } else {
            "canvas"
        };
        warnings.push(format!(
            "fill reached the {} edge of the {what}: if the area should be enclosed, \
             the outline has a gap",
            edges.join(" / ")
        ));
    }
    if !skipped.is_empty() {
        warnings.push(format!(
            "mirrored fill start points outside the canvas / region or on the boundary \
             were skipped: {}",
            Value::Array(skipped)
        ));
    }

    draw::grow_region(&mut region, w, h, a.grow, |i| {
        let (x, y) = position(i);
        in_limit(x, y) && (walls.is_empty() || is_wall(i))
    });
    let mut changed = 0;
    let layer = p.active_layer_mut();
    for (pixel, _) in layer.pixels.iter_mut().zip(&region).filter(|(_, r)| **r) {
        changed += (*pixel != color) as u64;
        *pixel = color;
    }
    let mut data = changed_data(p, changed);
    data["filled"] = filled;
    if let Some(m) = mirror {
        data["mirror"] = m.to_json();
    }
    Ok(data)
}

/// 縁のこの割合以上が縁取りの色なら、縁取り済みの形への重ねがけとみなして警告する。
/// 縁取り後に一部を描き直した絵でも気づけるよう、全部一致は求めない。
const REOUTLINE_RATIO: f64 = 0.5;

/// 対象レイヤー(省略時はアクティブ)の不透明部の外周を1px縁取る。
/// 同じ色で縁取り済みなら、描いたうえで警告する(意図して太らせる使い方は妨げない)。
pub fn outline(p: &mut Project, a: OutlineArgs, warnings: &mut Vec<String>) -> Result<Value> {
    let color = resolve_draw_color(p, &a.color, warnings)?;
    let (w, h) = (p.width, p.height);
    let name = match a.layer {
        Some(name) => name,
        None => p.active_layer_ref().name.clone(),
    };
    let i = p.layer_index_by_name(&name)?;
    let layer = &mut p.layers[i];
    let outlined = shape::rim_color_ratio(layer, w, h, color) >= REOUTLINE_RATIO;
    let mask = shape::outline_mask(layer, w, h, a.corners);
    let changed = mask.paint(layer, color, paint_mode(a.blend));
    if outlined && changed > 0 {
        warnings.push(format!(
            "the edge of layer '{name}' was already {}; this outline made it thicker \
             (undo it if the layer had been outlined before)",
            color.to_hex()
        ));
    }
    Ok(json!({ "changed_pixels": changed, "layer": name }))
}

/// 内蔵ビットマップフォントで文字列を描く。応答に外接矩形の幅・高さを含める。
/// 対称描画では字形ごと鏡写しになる(鏡文字)。
pub fn text(p: &mut Project, a: DrawTextArgs, warnings: &mut Vec<String>) -> Result<Value> {
    let mirror = Mirror::resolve(p, a.mirror_x, a.mirror_y)?;
    draw_mirrored(p, mirror, a.blend, warnings, |p, warnings| {
        let color = resolve_draw_color(p, &a.color, warnings)?;
        let style = TextStyle {
            font: match a.font {
                FontArg::F5x7 => Font::F5x7,
                FontArg::F3x5 => Font::F3x5,
            },
            scale: a.scale,
            spacing: a.spacing,
        };
        let (w, h) = (p.width, p.height);
        let (mask, tw, th) = font::text_mask(w, h, a.x, a.y, &a.text, style)?;
        let changed = mask.paint(p.active_layer_mut(), color, paint_mode(a.blend));
        let mut data = changed_data(p, changed);
        data["width"] = json!(tw);
        data["height"] = json!(th);
        Ok(data)
    })
}

/// 矩形グラデーション(置換)。ディザなしの中間色はパレット制約で検査する。
/// 対称描画では色の並びも鏡写しになる。
pub fn gradient(p: &mut Project, a: DrawGradientArgs, warnings: &mut Vec<String>) -> Result<Value> {
    let mirror = Mirror::resolve(p, a.mirror_x, a.mirror_y)?;
    draw_mirrored(p, mirror, false, warnings, |p, warnings| {
        gradient_body(p, &a, warnings)
    })
}

fn gradient_body(
    p: &mut Project,
    a: &DrawGradientArgs,
    warnings: &mut Vec<String>,
) -> Result<Value> {
    let g = Gradient {
        x: a.x,
        y: a.y,
        width: a.width,
        height: a.height,
        from: p.resolve_color(&a.from)?,
        to: p.resolve_color(&a.to)?,
        axis: match a.axis {
            GradientAxisArg::V => GradientAxis::Vertical,
            GradientAxisArg::H => GradientAxis::Horizontal,
        },
        dither: match a.dither {
            DitherArg::None => Dither::None,
            DitherArg::Bayer4 => Dither::Bayer4,
        },
    };
    let mut outside = Vec::new();
    for c in g.colors()? {
        if let Some(w) = p.check_palette_constraint(c).map_err(|e| match e {
            PaintError::PaletteViolation { color } if g.dither == Dither::None => {
                PaintError::PaletteViolation {
                    color: format!(
                        "{color} (interpolated; use dither bayer4 to keep palette colors)"
                    ),
                }
            }
            e => e,
        })? {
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
    let (w, h) = (p.width, p.height);
    let changed = g.paint(p.active_layer_mut(), w, h)?;
    Ok(changed_data(p, changed))
}
