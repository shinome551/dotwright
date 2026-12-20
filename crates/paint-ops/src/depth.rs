//! 深度付きレイヤー(issue #40)の引数と応答。比較の規則は paint_core::depth を参照。

use std::borrow::Cow;
use std::str::FromStr;

use paint_core::depth::{DepthSpec, DepthTally, EMPTY};
use paint_core::region::Rect;
use paint_core::{Color, Layer, PaintError, Project, Result};
use schemars::{json_schema, JsonSchema, Schema, SchemaGenerator};
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use serde_json::{json, Value};

/// `--depth` の値。JSON では数値でも文字列でもよい。形式の検査は `resolve` で行う。
#[derive(Clone, Debug, PartialEq)]
pub struct DepthArg(String);

impl DepthArg {
    pub fn spec(&self) -> Result<DepthSpec> {
        DepthSpec::parse(&self.0)
    }
}

impl FromStr for DepthArg {
    type Err = std::convert::Infallible;
    fn from_str(s: &str) -> std::result::Result<Self, Self::Err> {
        Ok(DepthArg(s.to_string()))
    }
}

impl Serialize for DepthArg {
    fn serialize<S: Serializer>(&self, s: S) -> std::result::Result<S::Ok, S::Error> {
        s.serialize_str(&self.0)
    }
}

impl<'de> Deserialize<'de> for DepthArg {
    fn deserialize<D: Deserializer<'de>>(d: D) -> std::result::Result<Self, D::Error> {
        match Value::deserialize(d)? {
            Value::Number(n) => Ok(DepthArg(n.to_string())),
            Value::String(s) => Ok(DepthArg(s)),
            v => Err(serde::de::Error::custom(format!(
                "depth must be a number or a string with three points, got {v}"
            ))),
        }
    }
}

impl JsonSchema for DepthArg {
    fn schema_name() -> Cow<'static, str> {
        "DepthArg".into()
    }
    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        json_schema!({
            "description": "深度(大きいほど手前)。一定値、または平面を決める3点 \"x,y,深度 x,y,深度 x,y,深度\"(画面座標)",
            "anyOf": [{ "type": "number" }, { "type": "string" }]
        })
    }
}

/// アクティブレイヤーに描く操作の `depth` を解決する。レイヤーの種類と合わなければエラー。
pub(crate) fn resolve(p: &Project, depth: &Option<DepthArg>) -> Result<Option<DepthSpec>> {
    p.active_layer_ref().check_depth(depth.is_some())?;
    depth.as_ref().map(DepthArg::spec).transpose()
}

/// 深度つきで描く色は、完全な透明であってはならない(消した跡に深度だけが残るため)。
pub(crate) fn check_visible(color: Color) -> Result<()> {
    if color.is_transparent() {
        return Err(PaintError::invalid_argument(
            "transparent cannot be drawn with depth (in a legend, use null to skip pixels)",
        ));
    }
    Ok(())
}

/// 深度つきで描いた結果を応答へ書く。
pub(crate) fn note_tally(data: &mut Value, tally: &DepthTally) {
    data["changed_pixels"] = json!(tally.changed);
    data["hidden_pixels"] = json!(tally.hidden);
    data["depth_changed_pixels"] = json!(tally.depth_changed);
}

/// 応答に載せる深度。描かれていなければ null。
pub(crate) fn to_json(d: f32) -> Value {
    if d == EMPTY {
        Value::Null
    } else {
        json!(d)
    }
}

/// 矩形(省略時は全体)に描かれている深度の範囲。レイヤーに深度が無ければ None。
pub(crate) fn stats(layer: &Layer, width: u32, rect: Option<Rect>) -> Option<Value> {
    let depth = layer.depth.as_ref()?;
    let inside = |i: usize| {
        let (x, y) = (i as i64 % width as i64, i as i64 / width as i64);
        rect.is_none_or(|r| {
            x >= r.x && y >= r.y && x < r.x + r.width as i64 && y < r.y + r.height as i64
        })
    };
    let (mut min, mut max, mut pixels) = (f32::INFINITY, EMPTY, 0u64);
    for (i, &d) in depth.0.iter().enumerate() {
        if d != EMPTY && inside(i) {
            (min, max) = (min.min(d), max.max(d));
            pixels += 1;
        }
    }
    Some(if pixels == 0 {
        json!({ "min": null, "max": null, "pixels": 0 })
    } else {
        json!({ "min": min, "max": max, "pixels": pixels })
    })
}

/// 最も奥の明るさ。描かれていない画素(透明)や黒い背景と見分けられるよう、黒にはしない。
const FAR_LEVEL: f32 = 48.0;

/// 深度を明るさで表した画素列(手前ほど明るい。描かれていない画素は透明)。
pub(crate) fn image(layer: &Layer) -> Result<Vec<Color>> {
    let depth = layer.depth.as_ref().ok_or_else(|| {
        PaintError::invalid_argument(format!(
            "layer '{}' has no depth buffer to show",
            layer.name
        ))
    })?;
    let drawn = || depth.0.iter().copied().filter(|d| *d != EMPTY);
    let (min, max) = drawn().fold((f32::INFINITY, EMPTY), |(a, b), d| (a.min(d), b.max(d)));
    Ok(depth
        .0
        .iter()
        .map(|&d| {
            if d == EMPTY {
                return Color::TRANSPARENT;
            }
            let t = if max > min {
                (d - min) / (max - min)
            } else {
                1.0
            };
            let v = (FAR_LEVEL + t * (255.0 - FAR_LEVEL)).round() as u8;
            Color::rgb(v, v, v)
        })
        .collect())
}
