//! パースの登録と座標変換(issue #17)。座標の定義は paint_core::perspective を参照。

use paint_core::perspective::{parse_space_points, Perspective, Plane};
use paint_core::shape::parse_points;
use paint_core::{PaintError, Project, Result};
use serde_json::{json, Value};

use crate::args::{PerspectiveLocateArgs, PerspectiveProjectArgs, PerspectiveSetArgs};

/// 応答の座標は小数3桁に丸める(-0 は 0 にする)。
fn round(v: f64) -> f64 {
    (v * 1000.0).round() / 1000.0 + 0.0
}

pub fn set(p: &mut Project, a: PerspectiveSetArgs) -> Result<Value> {
    let origin = match parse_points(&a.origin)?[..] {
        [point] => point,
        _ => {
            return Err(PaintError::invalid_argument(format!(
                "origin must be one point like '20,90', got '{}'",
                a.origin
            )))
        }
    };
    let perspective = Perspective::new(p.width, a.horizon, a.vp, a.vp2, origin, a.distance)?;
    p.perspective = Some(perspective);
    Ok(json!({ "perspective": describe(p) }))
}

pub fn clear(p: &mut Project) -> Result<Value> {
    p.perspective_ref()?;
    p.perspective = None;
    Ok(json!({ "perspective": null }))
}

/// 登録内容。未設定なら null。
pub fn describe(p: &Project) -> Value {
    p.perspective.as_ref().map_or(Value::Null, |v| {
        let (half_x, half_z) = v.half_lengths();
        json!({
            "horizon": v.horizon,
            "vp": v.vp,
            "vp2": v.vp2,
            "origin": [v.origin.0, v.origin.1],
            "distance": round(v.distance),
            "half_size_at": { "x": half_x.map(round), "z": round(half_z) },
        })
    })
}

/// `draw --space` の点列を画面の座標にする。`project` の応答の座標で描くのと同じ画素になるよう、同じ桁に丸める。
pub(crate) fn space_points(p: &Project, spec: &str) -> Result<Vec<(f64, f64)>> {
    let perspective = p.perspective_ref()?;
    parse_space_points(spec)?
        .into_iter()
        .map(|at| perspective.project(at).map(|s| (round(s.x), round(s.y))))
        .collect()
}

/// 空間の点 → 画面の点。`polygon` はそのまま `draw polygon --points` に渡せる。
pub fn project(p: &Project, a: &PerspectiveProjectArgs) -> Result<Value> {
    let perspective = p.perspective_ref()?;
    let mut points = Vec::new();
    let mut polygon = Vec::new();
    for at in non_empty(parse_space_points(&a.points)?)? {
        let s = perspective.project(at)?;
        let (x, y) = (round(s.x), round(s.y));
        let (px, py) = (x.round() as i64, y.round() as i64);
        points.push(json!({
            "at": at,
            "x": x,
            "y": y,
            "pixel": [px, py],
            "scale": round(s.scale),
            "inside": paint_core::draw::check_point(p.width, p.height, px, py).is_ok(),
        }));
        polygon.push(format!("{x},{y}"));
    }
    Ok(json!({ "points": points, "polygon": polygon.join(" ") }))
}

/// 画面の点 → 空間の点。x / y / z のうち固定した1つの面(省略時は地面 y=0)の上で求める。
pub fn locate(p: &Project, a: &PerspectiveLocateArgs) -> Result<Value> {
    let perspective = p.perspective_ref()?;
    let plane = match (a.x, a.y, a.z) {
        (None, None, None) => Plane::Y(0.0),
        (Some(v), None, None) => Plane::X(v),
        (None, Some(v), None) => Plane::Y(v),
        (None, None, Some(v)) => Plane::Z(v),
        _ => {
            return Err(PaintError::invalid_argument(
                "fix only one of x / y / z (default: y=0, the ground)",
            ))
        }
    };
    let points = non_empty(parse_points(&a.points)?)?
        .into_iter()
        .map(|screen| {
            let at = perspective.locate(screen, plane)?;
            Ok(json!({
                "screen": [screen.0, screen.1],
                "at": at.map(round),
                "scale": round(perspective.project(at)?.scale),
            }))
        })
        .collect::<Result<Vec<_>>>()?;
    Ok(json!({ "points": points }))
}

fn non_empty<T>(points: Vec<T>) -> Result<Vec<T>> {
    if points.is_empty() {
        return Err(PaintError::invalid_argument("specify at least one point"));
    }
    Ok(points)
}
