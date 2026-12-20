//! 深度バッファ(issue #40): 深度の指定、レイヤーが持つ深度、深度つきの書き込み。
//!
//! 深度は大きいほど手前。保存済みの深度以上の画素だけを書くので、同じ深度なら後から描いた方が残る。
//! 面の深度は、頂点ではなく画面上の平面で表す。壁と窓に同じ平面を渡せば、どの画素でも
//! 深度が一致し、窓が壁に負けない(頂点ごとに補間すると、座標の丸めでずれる)。

use serde::de::Error as _;
use serde::{Deserialize, Deserializer, Serialize, Serializer};

use crate::canvas::Layer;
use crate::color::Color;
use crate::draw::{PaintMode, MAX_COORD};
use crate::error::{PaintError, Result};
use crate::project::pixel_codec;

/// 何も描かれていない画素の深度(最も奥)。
pub const EMPTY: f32 = f32::NEG_INFINITY;

/// 指定できる深度の絶対値の上限。
pub const MAX_DEPTH: f64 = (1u32 << 20) as f64;

/// 深度の指定。
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum DepthSpec {
    Constant(f64),
    /// 画面座標 (x, y) での深度が base + dx * x + dy * y
    Plane {
        base: f64,
        dx: f64,
        dy: f64,
    },
}

impl DepthSpec {
    /// 一定値 `"5"` か、平面を決める3点 `"x,y,深度 x,y,深度 x,y,深度"` を読む。
    pub fn parse(spec: &str) -> Result<DepthSpec> {
        let invalid = || {
            PaintError::invalid_argument(format!(
                "invalid depth '{spec}' (expected a number, or a plane given by three points \
                 \"x,y,depth x,y,depth x,y,depth\"; depth within +-{MAX_DEPTH}, x / y within +-{MAX_COORD})"
            ))
        };
        let number = |s: &str, limit: f64| {
            s.trim()
                .parse::<f64>()
                .ok()
                .filter(|v| v.abs() <= limit)
                .ok_or_else(invalid)
        };
        let items: Vec<&str> = spec.split_whitespace().collect();
        if let [one] = items[..] {
            return Ok(DepthSpec::Constant(number(one, MAX_DEPTH)?));
        }
        let points = items
            .iter()
            .map(|item| {
                let parts: Vec<&str> = item.split(',').collect();
                let [x, y, d] = parts[..] else {
                    return Err(invalid());
                };
                Ok([
                    number(x, MAX_COORD as f64)?,
                    number(y, MAX_COORD as f64)?,
                    number(d, MAX_DEPTH)?,
                ])
            })
            .collect::<Result<Vec<_>>>()?;
        let [[x0, y0, d0], [x1, y1, d1], [x2, y2, d2]] = points[..] else {
            return Err(invalid());
        };
        let det = (x1 - x0) * (y2 - y0) - (x2 - x0) * (y1 - y0);
        if det.abs() < 1e-9 {
            return Err(PaintError::invalid_argument(format!(
                "the three depth points '{spec}' lie on one line, so they do not define a plane"
            )));
        }
        let dx = ((d1 - d0) * (y2 - y0) - (d2 - d0) * (y1 - y0)) / det;
        let dy = ((x1 - x0) * (d2 - d0) - (x2 - x0) * (d1 - d0)) / det;
        Ok(DepthSpec::Plane {
            base: d0 - dx * x0 - dy * y0,
            dx,
            dy,
        })
    }

    /// 画面の画素 (x, y) の深度。
    pub fn at(&self, x: i64, y: i64) -> f32 {
        match *self {
            DepthSpec::Constant(d) => store(d),
            DepthSpec::Plane { base, dx, dy } => store(base + dx * x as f64 + dy * y as f64),
        }
    }
}

/// 保存する精度に丸める(-0 は 0 にする)。
pub fn store(d: f64) -> f32 {
    d as f32 + 0.0
}

/// レイヤーの深度。画素と同じ並びで、描かれていない画素は `EMPTY`。
#[derive(Debug, Clone, PartialEq)]
pub struct DepthBuffer(pub Vec<f32>);

impl DepthBuffer {
    pub fn new(len: usize) -> DepthBuffer {
        DepthBuffer(vec![EMPTY; len])
    }

    /// 差分と保存で画素と同じ形式を使うため、4バイトの並びを色の並びに読み替える。
    pub(crate) fn to_cells(&self) -> Vec<Color> {
        self.0
            .iter()
            .map(|d| {
                let [r, g, b, a] = d.to_le_bytes();
                Color::rgba(r, g, b, a)
            })
            .collect()
    }

    pub(crate) fn from_cells(cells: &[Color]) -> DepthBuffer {
        DepthBuffer(
            cells
                .iter()
                .map(|c| f32::from_le_bytes([c.r, c.g, c.b, c.a]))
                .collect(),
        )
    }
}

impl Serialize for DepthBuffer {
    fn serialize<S: Serializer>(&self, s: S) -> std::result::Result<S::Ok, S::Error> {
        pixel_codec::serialize(&self.to_cells(), s)
    }
}

impl<'de> Deserialize<'de> for DepthBuffer {
    fn deserialize<D: Deserializer<'de>>(d: D) -> std::result::Result<Self, D::Error> {
        let depth = DepthBuffer::from_cells(&pixel_codec::deserialize(d)?);
        if depth.0.iter().any(|d| d.is_nan() || *d == f32::INFINITY) {
            return Err(D::Error::custom("depth buffer has an invalid value"));
        }
        Ok(depth)
    }
}

/// 深度つきで書いた結果の集計。
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct DepthTally {
    /// 色が変わった画素数
    pub changed: u64,
    /// 手前の物に隠れて書かれなかった画素数
    pub hidden: u64,
    /// 深度が変わった画素数
    pub depth_changed: u64,
}

impl Layer {
    /// 深度 `d` で1画素書く。隠れていれば何もしない。
    /// 半透明の色は比較だけして深度を変えない(後から描く奥の物を遮らない)。
    pub fn put_depth(
        &mut self,
        i: usize,
        color: Color,
        d: f32,
        mode: PaintMode,
        tally: &mut DepthTally,
    ) {
        if let Some(depth) = &mut self.depth {
            let stored = &mut depth.0[i];
            if d < *stored {
                tally.hidden += 1;
                return;
            }
            if color.a == 255 {
                tally.depth_changed += (*stored != d) as u64;
                *stored = d;
            } else if let Some(soft) = &mut self.soft_depth {
                soft[i] = d;
            }
        }
        let old = self.pixels[i];
        let new = match mode {
            PaintMode::Replace => color,
            PaintMode::Blend => color.over(old, 255),
        };
        self.pixels[i] = new;
        tally.changed += (old != new) as u64;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plane_passes_through_its_points_and_rejects_bad_specs() {
        let p = DepthSpec::parse("10,20,3 42,36,7 10,4,3").unwrap();
        assert_eq!((p.at(10, 20), p.at(42, 36), p.at(10, 4)), (3.0, 7.0, 3.0));
        // 3点の外側にも同じ傾きで延びる
        assert_eq!(p.at(74, 0), 11.0);
        for bad in [
            "",
            "a",
            "nan",
            "inf",
            "1,2",
            "0,0,1 1,1,2",
            "0,0,1 1,1,2 2,2,3",
            "2000000",
        ] {
            assert!(DepthSpec::parse(bad).is_err(), "{bad}");
        }
    }
}
