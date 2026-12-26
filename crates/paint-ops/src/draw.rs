//! 描画系操作(draw.pixel / line / rect / ellipse / polygon / curve / text / gradient / fill / outline)。
//!
//! outline 以外は `--mirror-x` / `--mirror-y` で対称描画、`--mask-layer` で描く範囲の制限ができる(mirror.rs)。

use paint_core::depth::{DepthSpec, DepthTally};
use paint_core::draw;
use paint_core::font::{self, Font, TextStyle};
use paint_core::gradient::{Dither, Gradient, GradientAxis};
use paint_core::region::Rect;
use paint_core::shape::{self, Cap, FillRule, Mask, Point, Stroke, Taper};
use paint_core::{Color, Layer, PaintError, Project, Result};
use serde_json::{json, Value};

use crate::args::{
    CapArg, DitherArg, DrawCurveArgs, DrawEllipseArgs, DrawGradientArgs, DrawLineArgs,
    DrawPixelArgs, DrawPolygonArgs, DrawRectArgs, DrawTextArgs, FillArgs, FillRuleArg, FontArg,
    GradientAxisArg, OutlineArgs,
};
use crate::depth;
use crate::mirror::{draw_mirrored, Mirror};
use crate::perspective::space_points;
use crate::util::{
    changed_data, check_tolerance, paint_mode, push_palette_warnings, resolve_draw_color,
};

fn stroke(width: u32, dash: Option<&str>) -> Result<Stroke> {
    Ok(Stroke {
        width,
        dash: dash.map(shape::parse_dash).transpose()?,
    })
}

/// 太さ・端の形・破線の指定。`line` と `curve` で共通。
struct StrokeSpec<'a> {
    width: u32,
    width_start: Option<f64>,
    width_end: Option<f64>,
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
            start: self.width_start.unwrap_or(self.width as f64),
            end: self.width_end.unwrap_or(self.width as f64),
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
    draw_mirrored(
        p,
        mirror,
        &a.mask_layer,
        &a.depth,
        a.blend,
        warnings,
        |p, warnings| {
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
        },
    )
}

pub fn line(p: &mut Project, a: DrawLineArgs, warnings: &mut Vec<String>) -> Result<Value> {
    let mirror = Mirror::resolve(p, a.mirror_x, a.mirror_y)?;
    draw_mirrored(
        p,
        mirror,
        &a.mask_layer,
        &a.depth,
        a.blend,
        warnings,
        |p, warnings| {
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
        },
    )
}

/// 矩形。`stroke` 指定時は枠線をその色で描き、fill なら内側(枠線を除く)を color で塗る。
pub fn rect(p: &mut Project, a: DrawRectArgs, warnings: &mut Vec<String>) -> Result<Value> {
    let mirror = Mirror::resolve(p, a.mirror_x, a.mirror_y)?;
    draw_mirrored(
        p,
        mirror,
        &a.mask_layer,
        &a.depth,
        a.blend,
        warnings,
        |p, warnings| {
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
        },
    )
}

pub fn ellipse(p: &mut Project, a: DrawEllipseArgs, warnings: &mut Vec<String>) -> Result<Value> {
    let mirror = Mirror::resolve(p, a.mirror_x, a.mirror_y)?;
    draw_mirrored(
        p,
        mirror,
        &a.mask_layer,
        &a.depth,
        a.blend,
        warnings,
        |p, warnings| {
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
        },
    )
}

/// 多角形。`stroke` 指定時は輪郭をその色で描き、fill なら内側(輪郭を除く)を color で塗る。
pub fn polygon(p: &mut Project, a: DrawPolygonArgs, warnings: &mut Vec<String>) -> Result<Value> {
    let mirror = Mirror::resolve(p, a.mirror_x, a.mirror_y)?;
    draw_mirrored(
        p,
        mirror,
        &a.mask_layer,
        &a.depth,
        a.blend,
        warnings,
        |p, warnings| {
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
                _ if a.smooth => {
                    let stroke_color = match &a.stroke {
                        Some(spec) => resolve_draw_color(p, spec, warnings)?,
                        None => color,
                    };
                    let (edge, interior) = shape::smooth_polygon_masks(w, h, &pts, rule)?;
                    let layer = p.active_layer_mut();
                    let mut changed = edge.paint(layer, stroke_color, mode);
                    if a.fill {
                        changed += interior.paint(layer, color, mode);
                    }
                    changed
                }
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
        },
    )
}

pub fn curve(p: &mut Project, a: DrawCurveArgs, warnings: &mut Vec<String>) -> Result<Value> {
    let mirror = Mirror::resolve(p, a.mirror_x, a.mirror_y)?;
    draw_mirrored(
        p,
        mirror,
        &a.mask_layer,
        &a.depth,
        a.blend,
        warnings,
        |p, warnings| {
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
        },
    )
}

/// 塗りを外側へ広げる幅の上限。
const MAX_GROW: u32 = 64;

/// flood fill で塗ってよい範囲。
struct FillBounds<'a> {
    width: u32,
    height: u32,
    limit: Rect,
    /// 不透明な画素を壁とみなすレイヤー
    walls: Vec<&'a Layer>,
    /// 塗ってよい画素(不透明な部分)を決めるレイヤー
    mask: Option<&'a Layer>,
}

impl FillBounds<'_> {
    /// 画素の番号に対応する座標。
    fn position(&self, i: usize) -> (i64, i64) {
        let w = self.width as i64;
        (i as i64 % w, i as i64 / w)
    }

    fn index(&self, x: i64, y: i64) -> usize {
        (y * self.width as i64 + x) as usize
    }

    /// `limit` の右下の画素。
    fn last(&self) -> (i64, i64) {
        (
            self.limit.x + self.limit.width as i64 - 1,
            self.limit.y + self.limit.height as i64 - 1,
        )
    }

    fn in_limit(&self, (x, y): (i64, i64)) -> bool {
        let (x1, y1) = self.last();
        x >= self.limit.x && y >= self.limit.y && x <= x1 && y <= y1
    }

    fn is_wall(&self, i: usize) -> bool {
        self.walls.iter().any(|l| !l.pixels[i].is_transparent())
    }

    fn in_mask(&self, i: usize) -> bool {
        self.mask.is_none_or(|l| !l.pixels[i].is_transparent())
    }

    /// 開始点にできない理由。できるなら None。座標はキャンバス内であること。
    fn blocked(&self, x: i64, y: i64) -> Option<&'static str> {
        if !self.in_limit((x, y)) {
            Some("outside the region")
        } else if self.is_wall(self.index(x, y)) {
            Some("on the boundary layer")
        } else if !self.in_mask(self.index(x, y)) {
            Some("outside the mask layer's opaque pixels")
        } else {
            None
        }
    }

    /// 開始点と同じ色(許容差以内)でつながる範囲。
    fn flood(&self, pixels: &[Color], x: i64, y: i64, tolerance: f64) -> Result<Vec<bool>> {
        let target = pixels[self.index(x, y)];
        draw::flood_region(self.width, self.height, x, y, |i| {
            let same = if tolerance == 0.0 {
                pixels[i] == target
            } else {
                pixels[i].distance(target) <= tolerance
            };
            same && self.in_limit(self.position(i)) && !self.is_wall(i) && self.in_mask(i)
        })
    }

    /// 漏れの手がかり: 範囲の画素数・外接矩形の応答データと、塗れる範囲の端に触れた辺。
    fn describe(&self, region: &[bool]) -> (Value, Vec<&'static str>) {
        let mut count = 0u64;
        let (mut min, mut max) = ((i64::MAX, i64::MAX), (0, 0));
        for (x, y) in (0..region.len())
            .filter(|&i| region[i])
            .map(|i| self.position(i))
        {
            count += 1;
            min = (min.0.min(x), min.1.min(y));
            max = (max.0.max(x), max.1.max(y));
        }
        let (x1, y1) = self.last();
        let edges: Vec<&str> = [
            ("left", min.0 == self.limit.x),
            ("top", min.1 == self.limit.y),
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
        (filled, edges)
    }
}

/// flood fill。塗る範囲がレイヤーの内容で決まるため、対称描画は鏡像の開始点からも
/// 範囲を求める(鏡像の開始点がキャンバス外・範囲外・壁の上ならその分は塗らない)。
/// 範囲はすべて描く前の状態で決め、まとめて1回で塗る。
pub fn fill(p: &mut Project, a: FillArgs, warnings: &mut Vec<String>) -> Result<Value> {
    let mirror = Mirror::resolve(p, a.mirror_x, a.mirror_y)?;
    let depth = depth::resolve(p, &a.depth)?;
    if mirror.is_some() && matches!(depth, Some(DepthSpec::Plane { .. })) {
        return Err(PaintError::invalid_argument(
            "fill with mirror-x / mirror-y accepts only a constant depth (fill each side separately)",
        ));
    }
    let color = resolve_draw_color(p, &a.color, warnings)?;
    if depth.is_some() {
        depth::check_visible(color)?;
    }
    let tolerance = check_tolerance(a.tolerance)?;
    if a.grow > MAX_GROW {
        return Err(PaintError::invalid_argument(format!(
            "grow must be <= {MAX_GROW}"
        )));
    }
    let (w, h) = (p.width, p.height);
    draw::check_point(w, h, a.x, a.y)?;
    let bounds = FillBounds {
        width: w,
        height: h,
        limit: p
            .resolve_region(a.region.as_deref())?
            .unwrap_or(Rect::new(0, 0, w, h)),
        walls: a
            .boundary_layer
            .iter()
            .map(|name| p.layer_by_name(name))
            .collect::<Result<_>>()?,
        mask: a
            .mask_layer
            .as_deref()
            .map(|name| p.layer_by_name(name))
            .transpose()?,
    };
    if let Some(reason) = bounds.blocked(a.x, a.y) {
        return Err(PaintError::invalid_argument(format!(
            "fill start point ({}, {}) is {reason}",
            a.x, a.y
        )));
    }

    let pixels = &p.active_layer_ref().pixels;
    let mut region = bounds.flood(pixels, a.x, a.y, tolerance)?;
    let mut skipped = Vec::new();
    for (mx, my) in mirror.map_or(Vec::new(), |m| m.images(a.x, a.y)) {
        if draw::check_point(w, h, mx, my).is_err() || bounds.blocked(mx, my).is_some() {
            skipped.push(json!([mx, my]));
            continue;
        }
        for (r, f) in region
            .iter_mut()
            .zip(bounds.flood(pixels, mx, my, tolerance)?)
        {
            *r |= f;
        }
    }

    // 応答には広げる前の範囲を載せる
    let (filled, edges) = bounds.describe(&region);
    // 囲まれた領域を塗る意図が明らかなときだけ警告する(背景を塗る普通の fill は端に触れて当然)
    if !edges.is_empty() && (!bounds.walls.is_empty() || a.region.is_some()) {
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
            "mirrored fill start points outside the canvas / region / mask or on the boundary \
             were skipped: {}",
            Value::Array(skipped)
        ));
    }

    draw::grow_region(&mut region, w, h, a.grow, |i| {
        bounds.in_limit(bounds.position(i))
            && bounds.in_mask(i)
            && (bounds.walls.is_empty() || bounds.is_wall(i))
    });
    let mut tally = DepthTally::default();
    let layer = p.active_layer_mut();
    for i in (0..region.len()).filter(|&i| region[i]) {
        // 通常のレイヤーでは深度の値は使われない
        let d = depth.map_or(0.0, |s| s.at(i as i64 % w as i64, i as i64 / w as i64));
        layer.put_depth(i, color, d, paint_mode(false), &mut tally);
    }
    let mut data = changed_data(p, tally.changed);
    if depth.is_some() {
        depth::note_tally(&mut data, &tally);
    }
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
    layer.require_no_depth("outline")?;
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
    draw_mirrored(
        p,
        mirror,
        &a.mask_layer,
        &a.depth,
        a.blend,
        warnings,
        |p, warnings| {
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
        },
    )
}

/// 矩形グラデーション(置換)。ディザなしの中間色はパレット制約で検査する。
/// 対称描画では色の並びも鏡写しになる。
pub fn gradient(p: &mut Project, a: DrawGradientArgs, warnings: &mut Vec<String>) -> Result<Value> {
    let mirror = Mirror::resolve(p, a.mirror_x, a.mirror_y)?;
    draw_mirrored(
        p,
        mirror,
        &a.mask_layer,
        &a.depth,
        false,
        warnings,
        |p, warnings| gradient_body(p, &a, warnings),
    )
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
    push_palette_warnings(&outside, warnings);
    let (w, h) = (p.width, p.height);
    let changed = g.paint(p.active_layer_mut(), w, h)?;
    Ok(changed_data(p, changed))
}
