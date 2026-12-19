//! ランドマークの登録と比率の計測(issue #28)。座標と保存先の定義は paint_core::landmark を参照。

use paint_core::landmark::{Pair, Point, Ratio, Side, Span};
use paint_core::overlay::{Overlay, Projection};
use paint_core::{font, Color, PaintError, Project, Result};
use serde_json::{json, Value};

use crate::args::{LandmarkAddArgs, LandmarkRemoveArgs, LandmarkSide, MeasureArgs};

impl From<LandmarkSide> for Side {
    fn from(side: LandmarkSide) -> Self {
        match side {
            LandmarkSide::Canvas => Side::Canvas,
            LandmarkSide::Guide => Side::Guide,
        }
    }
}

/// 小数を digits 桁に丸める(-0 は 0 にする)。
fn round(v: f64, digits: i32) -> f64 {
    let unit = 10f64.powi(digits);
    (v * unit).round() / unit + 0.0
}

fn px(v: f64) -> f64 {
    round(v, 3)
}

/// ガイドの値に対するずれの割合(%)。ガイドの値が 0 なら None。
fn percent(canvas: f64, guide: f64) -> Option<f64> {
    (guide.abs() > 1e-9).then(|| round((canvas - guide) / guide.abs() * 100.0, 2))
}

fn describe_pair(pair: &Pair) -> Value {
    let at = |p: Point| json!({ "x": px(p.0), "y": px(p.1) });
    let mut data = json!({
        "name": pair.name,
        "canvas": pair.canvas.map(at),
        "guide": pair.guide.map(at),
    });
    if let Some((x, y)) = pair.source {
        data["guide"]["source_x"] = json!(px(x));
        data["guide"]["source_y"] = json!(px(y));
    }
    if let (Some(c), Some(g)) = (pair.canvas, pair.guide) {
        data["delta"] = at((c.0 - g.0, c.1 - g.1));
    }
    data
}

pub fn add(p: &mut Project, a: LandmarkAddArgs) -> Result<Value> {
    p.landmark_add(a.on.into(), &a.name, (a.x, a.y), a.source_coords)?;
    Ok(json!({ "landmark": describe_pair(&p.landmark_pair(&a.name)?) }))
}

pub fn remove(p: &mut Project, a: LandmarkRemoveArgs) -> Result<Value> {
    p.landmark_remove(a.on.map(Side::from), &a.name)?;
    let mut data = json!({ "removed": a.name });
    data["landmarks"] = describe(p);
    Ok(data)
}

/// 両側の点を名前で組にした一覧。
pub fn describe(p: &Project) -> Value {
    p.landmark_pairs().iter().map(describe_pair).collect()
}

pub fn list(p: &Project) -> Value {
    json!({ "landmarks": describe(p) })
}

/// 片側だけに登録がある点の知らせ(同じ点は1回だけ)。その側に1点も無いときは比べる気が無いとみなす。
struct Missing {
    canvas_used: bool,
    guide_used: bool,
    warnings: Vec<String>,
}

impl Missing {
    fn check(&mut self, pair: &Pair) {
        for (used, found, side) in [
            (self.canvas_used, pair.canvas.is_some(), "canvas"),
            (self.guide_used, pair.guide.is_some(), "guide"),
        ] {
            let warning = format!("landmark '{}' is not registered on the {side}", pair.name);
            if used && !found && !self.warnings.contains(&warning) {
                self.warnings.push(warning);
            }
        }
    }
}

/// 距離と比率。両側に点があれば差も返す。
pub fn measure(p: &Project, a: &MeasureArgs) -> Result<Value> {
    if a.pair.is_empty() && a.ratio.is_empty() {
        return Err(PaintError::invalid_argument(
            "specify at least one pair or ratio",
        ));
    }
    let pairs = p.landmark_pairs();
    let mut missing = Missing {
        canvas_used: pairs.iter().any(|p| p.canvas.is_some()),
        guide_used: pairs.iter().any(|p| p.guide.is_some()),
        warnings: Vec::new(),
    };
    // (絵の側, ガイドの側) の長さ
    let mut lengths = |span: &Span| -> Result<(Option<f64>, Option<f64>)> {
        let (from, to) = (p.landmark_pair(&span.from)?, p.landmark_pair(&span.to)?);
        missing.check(&from);
        missing.check(&to);
        let length = |a: Option<Point>, b: Option<Point>| Some(span.length(a?, b?));
        Ok((length(from.canvas, to.canvas), length(from.guide, to.guide)))
    };

    let mut distances = Vec::new();
    for spec in &a.pair {
        let (canvas, guide) = lengths(&Span::parse(spec)?)?;
        let mut data = json!({ "pair": spec, "canvas": canvas.map(px), "guide": guide.map(px) });
        if let (Some(c), Some(g)) = (canvas, guide) {
            data["delta"] = json!(px(c - g));
            data["delta_percent"] = json!(percent(c, g));
        }
        distances.push(data);
    }

    let mut ratios = Vec::new();
    let mut zero = Vec::new();
    for spec in &a.ratio {
        let ratio = Ratio::parse(spec)?;
        let numerator = lengths(&ratio.numerator)?;
        let denominator = lengths(&ratio.denominator)?;
        let mut divide = |n: Option<f64>, d: Option<f64>, side: &str| {
            let (n, d) = (n?, d?);
            if d.abs() < 1e-9 {
                zero.push(format!(
                    "ratio '{spec}': the denominator is 0 on the {side}"
                ));
                return None;
            }
            Some(n / d)
        };
        let canvas = divide(numerator.0, denominator.0, "canvas");
        let guide = divide(numerator.1, denominator.1, "guide");
        let mut data = json!({
            "ratio": spec,
            "canvas": canvas.map(|v| round(v, 4)),
            "guide": guide.map(|v| round(v, 4)),
        });
        if let Some(name) = ratio.name {
            data["name"] = json!(name);
        }
        if let (Some(c), Some(g), Some(n), Some(d)) = (canvas, guide, numerator.0, denominator.0) {
            data["delta"] = json!(round(c - g, 4));
            data["delta_percent"] = json!(percent(c, g));
            // 絵の分母をそのままにして、ガイドと同じ比率にするための分子の長さ
            data["numerator"] = json!({
                "canvas": px(n),
                "expected": px(d * g),
                "delta": px(n - d * g),
            });
        }
        ratios.push(data);
    }

    let mut data = json!({ "distances": distances, "ratios": ratios });
    missing.warnings.append(&mut zero);
    if !missing.warnings.is_empty() {
        data["warnings"] = json!(missing.warnings);
    }
    Ok(data)
}

/// preview の出力画像に印と補助線を重ね、応答用の一覧(印の名前・位置・見えているか)を返す。
pub fn overlay(
    p: &Project,
    lines: &[String],
    projection: &Projection,
    (pixels, out_w, out_h): (&mut [Color], u32, u32),
) -> Result<Value> {
    let mut overlay = Overlay::default();
    for spec in lines {
        let (from, to) = spec
            .split_once(':')
            .filter(|(_, to)| !to.contains(':'))
            .ok_or_else(|| {
                PaintError::invalid_argument(format!(
                    "invalid landmark line '{spec}' (expected 'a:b')"
                ))
            })?;
        let (from, to) = (p.landmark_pair(from.trim())?, p.landmark_pair(to.trim())?);
        let mut drawn = false;
        for (side, a, b) in [
            (Side::Guide, from.guide, to.guide),
            (Side::Canvas, from.canvas, to.canvas),
        ] {
            if let (Some(a), Some(b)) = (a, b) {
                overlay.line(side, projection.pixel(a), projection.pixel(b), out_w, out_h);
                drawn = true;
            }
        }
        if !drawn {
            return Err(PaintError::invalid_argument(format!(
                "landmark line '{spec}' has no side where both landmarks are registered"
            )));
        }
    }
    let mut list = Vec::new();
    for (i, pair) in p.landmark_pairs().iter().enumerate() {
        // 内蔵フォントに無い文字の名前は番号で示す
        let style = font::TextStyle {
            font: font::Font::F5x7,
            scale: 1,
            spacing: 1,
        };
        let label = match font::measure(&pair.name, style) {
            Ok(_) => pair.name.clone(),
            Err(_) => format!("#{}", i + 1),
        };
        let mut data = describe_pair(pair);
        data["label"] = json!(label);
        for (side, key, at) in [
            (Side::Guide, "guide", pair.guide),
            (Side::Canvas, "canvas", pair.canvas),
        ] {
            let Some(at) = at else { continue };
            let visible = projection.visible(at);
            data[key]["visible"] = json!(visible);
            if visible {
                overlay.mark(side, projection.pixel(at), &label, out_w, out_h);
            }
        }
        list.push(data);
    }
    overlay.draw(pixels, out_w, out_h);
    Ok(json!(list))
}
