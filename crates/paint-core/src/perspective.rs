//! パース(一点・二点透視)の座標変換(issue #17)。
//!
//! 空間の座標は、地面上の基準点 origin を (0, 0, 0) として x=横、y=高さ(上が正)、z=奥行き。
//! 1単位は、基準点での1画素。縦の線は常に垂直に写る(視線は水平)。
//!
//! 無限遠の消失点を含む軸を、同次座標でそのまま足し合わせる:
//!   w  = 1 + z / Lz [+ x / Lx]
//!   (X, Y) = (origin + (z / Lz) * vp [+ (x / Lx) * vp2] または [+ (x, 0)] - (0, y)) / w
//! L は、その軸に沿って進んで見かけの大きさが半分になる距離。
//! * 一点透視: Lz = distance(視点から基準点までの距離)。x 軸は画面と平行。
//! * 二点透視: x 軸と z 軸が直角になる視点は、視線の中心 center を決めると1つに定まる。
//!   distance^2 = (center - vp)(vp2 - center)、L = hypot(消失点 - center, distance)。

use serde::{Deserialize, Serialize};

use crate::draw::MAX_COORD;
use crate::error::{PaintError, Result};
use crate::project::Project;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Perspective {
    /// 地平線の Y(消失点はすべてこの上にある)
    pub horizon: f64,
    /// z 軸(奥行き)の消失点の X
    pub vp: f64,
    /// x 軸の消失点の X(二点透視のみ)
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vp2: Option<f64>,
    /// 基準点の画面座標
    pub origin: (f64, f64),
    /// 視点から基準点までの距離
    pub distance: f64,
    /// 視線の中心の X
    pub center: f64,
}

/// 空間の点の写り方。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Projected {
    pub x: f64,
    pub y: f64,
    /// 基準点での大きさを1とした見かけの倍率
    pub scale: f64,
}

/// 画面の点から空間の点を求めるときに固定する座標。
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Plane {
    X(f64),
    Y(f64),
    Z(f64),
}

impl Perspective {
    /// `distance` は一点透視の視点までの距離(省略時はキャンバスの幅)。二点透視では消失点から決まる。
    pub fn new(
        canvas_width: u32,
        horizon: f64,
        vp: f64,
        vp2: Option<f64>,
        origin: (f64, f64),
        distance: Option<f64>,
    ) -> Result<Perspective> {
        let center = (canvas_width as f64 - 1.0) / 2.0;
        let distance = match (vp2, distance) {
            (None, d) => d.unwrap_or(canvas_width as f64),
            (Some(_), Some(_)) => {
                return Err(PaintError::invalid_argument(
                    "distance is determined by the two vanishing points; omit it with vp2",
                ))
            }
            (Some(vp2), None) => {
                let squared = (center - vp) * (vp2 - center);
                if squared <= 0.0 {
                    return Err(PaintError::invalid_argument(format!(
                        "vp and vp2 must lie on opposite sides of the canvas center x={center}"
                    )));
                }
                squared.sqrt()
            }
        };
        let p = Perspective {
            horizon,
            vp,
            vp2,
            origin,
            distance,
            center,
        };
        p.validate()?;
        Ok(p)
    }

    /// 画面上で (dx, dy) だけずらしたもの。
    pub fn moved(&self, dx: i64, dy: i64) -> Perspective {
        let (dx, dy) = (dx as f64, dy as f64);
        Perspective {
            horizon: self.horizon + dy,
            vp: self.vp + dx,
            vp2: self.vp2.map(|v| v + dx),
            origin: (self.origin.0 + dx, self.origin.1 + dy),
            distance: self.distance,
            center: self.center + dx,
        }
    }

    pub fn validate(&self) -> Result<()> {
        let limit = MAX_COORD as f64;
        let coords = [
            self.horizon,
            self.vp,
            self.vp2.unwrap_or(0.0),
            self.origin.0,
            self.origin.1,
            self.center,
        ];
        if coords.iter().any(|v| !v.is_finite() || v.abs() > limit) {
            return Err(PaintError::invalid_argument(format!(
                "perspective coordinates exceed allowed range +-{MAX_COORD}"
            )));
        }
        if !(self.distance > 0.0 && self.distance <= limit) {
            return Err(PaintError::invalid_argument(format!(
                "perspective distance must be greater than 0 and at most {MAX_COORD}"
            )));
        }
        Ok(())
    }

    /// 消失点へ向かう軸に沿って、見かけの大きさが半分になる距離。
    fn half_length(&self, vp: f64) -> f64 {
        match self.vp2 {
            None => self.distance,
            Some(_) => (vp - self.center).hypot(self.distance),
        }
    }

    /// x 軸方向に1進んだときの同次座標 (X, Y, w) の増分。
    fn x_axis(&self) -> [f64; 3] {
        match self.vp2 {
            None => [1.0, 0.0, 0.0],
            Some(vp2) => self.axis_to(vp2),
        }
    }

    fn axis_to(&self, vp: f64) -> [f64; 3] {
        let l = self.half_length(vp);
        [vp / l, self.horizon / l, 1.0 / l]
    }

    /// 見かけの大きさが半分になる距離 (x 軸、z 軸)。一点透視の x 軸は縮まないので None。
    pub fn half_lengths(&self) -> (Option<f64>, f64) {
        (
            self.vp2.map(|v| self.half_length(v)),
            self.half_length(self.vp),
        )
    }

    /// 空間の点を画面へ写す。視点の真横から後ろは写らないのでエラー。
    pub fn project(&self, [x, y, z]: [f64; 3]) -> Result<Projected> {
        let (ax, az) = (self.x_axis(), self.axis_to(self.vp));
        let at = |i: usize, base: f64| base + x * ax[i] + z * az[i];
        let w = at(2, 1.0);
        let p = Projected {
            x: at(0, self.origin.0) / w,
            y: (at(1, self.origin.1) - y) / w,
            scale: 1.0 / w,
        };
        let limit = MAX_COORD as f64;
        if w <= 0.0 || !(p.x.abs() <= limit && p.y.abs() <= limit) {
            return Err(PaintError::invalid_argument(format!(
                "point {x},{y},{z} is behind or too close to the viewer (move it farther away)"
            )));
        }
        Ok(p)
    }

    /// 画面の点を、座標の1つを固定した面の上の点に戻す。
    pub fn locate(&self, (sx, sy): (f64, f64), plane: Plane) -> Result<[f64; 3]> {
        let axes = [self.x_axis(), [0.0, -1.0, 0.0], self.axis_to(self.vp)];
        let (fixed, value) = match plane {
            Plane::X(v) => (0, v),
            Plane::Y(v) => (1, v),
            Plane::Z(v) => (2, v),
        };
        let (a, b) = match fixed {
            0 => (1, 2),
            1 => (0, 2),
            _ => (0, 1),
        };
        // (X, Y) = (sx, sy) * w を、未知の2座標についての連立一次方程式として解く
        let row = |v: [f64; 3], i: usize, s: f64| v[i] - s * v[2];
        let base = [self.origin.0, self.origin.1, 1.0];
        let rhs = |i: usize, s: f64| -(row(base, i, s) + value * row(axes[fixed], i, s));
        let (a0, b0, r0) = (row(axes[a], 0, sx), row(axes[b], 0, sx), rhs(0, sx));
        let (a1, b1, r1) = (row(axes[a], 1, sy), row(axes[b], 1, sy), rhs(1, sy));
        let det = a0 * b1 - b0 * a1;
        let mut at = [value; 3];
        at[a] = (r0 * b1 - b0 * r1) / det;
        at[b] = (a0 * r1 - r0 * a1) / det;
        let visible = det.abs() > 1e-9 && at.iter().all(|v| v.abs() <= MAX_COORD as f64);
        if !visible || self.project(at).is_err() {
            return Err(PaintError::invalid_argument(format!(
                "screen point {sx},{sy} does not lie on that plane in front of the viewer \
                 (for the ground, points must be on the ground side of the horizon)"
            )));
        }
        Ok(at)
    }
}

/// `"x,y,z x,y,z ..."` を空間の点の列にする。
pub fn parse_space_points(spec: &str) -> Result<Vec<[f64; 3]>> {
    spec.split_whitespace()
        .map(|item| {
            let values: Option<Vec<f64>> = item.split(',').map(|v| v.parse().ok()).collect();
            values
                .and_then(|v| <[f64; 3]>::try_from(v).ok())
                .filter(|v| v.iter().all(|v| v.abs() <= MAX_COORD as f64))
                .ok_or_else(|| {
                    PaintError::invalid_argument(format!(
                        "invalid point '{item}' (expected 'x,y,z' within +-{MAX_COORD}, \
                         e.g. \"0,0,0 0,40,0 0,40,30\")"
                    ))
                })
        })
        .collect()
}

impl Project {
    pub fn perspective_ref(&self) -> Result<&Perspective> {
        self.perspective.as_ref().ok_or_else(|| {
            PaintError::invalid_argument("no perspective is set (use 'perspective set' first)")
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(a: f64, b: f64) -> bool {
        (a - b).abs() < 1e-6
    }

    /// 3次元のカメラで直接写した結果と一致すること(二点透視の x 軸と z 軸は直交し、縮尺も等しい)。
    #[test]
    fn matches_a_real_camera_and_inverts() {
        let one = Perspective::new(129, 40.0, 70.0, None, (30.0, 90.0), Some(50.0)).unwrap();
        let two = Perspective::new(129, 40.0, -36.0, Some(264.0), (60.0, 100.0), None).unwrap();
        for p in [&one, &two] {
            let f = p.distance;
            // 視線の中心。一点透視では消失点そのもの
            let c = if p.vp2.is_some() { p.center } else { p.vp };
            let direction = |vp: f64| {
                let n = (vp - c).hypot(f);
                [(vp - c) / n, f / n]
            };
            let ez = direction(p.vp);
            let ex = p.vp2.map_or([1.0, 0.0], direction);
            assert!(close(ex[0] * ez[0] + ex[1] * ez[1], 0.0), "直交");
            for at in [
                [0.0, 0.0, 0.0],
                [12.0, 0.0, 0.0],
                [-9.0, 25.0, 40.0],
                [30.0, 70.0, 200.0],
            ] {
                let [x, y, z] = at;
                let side = p.origin.0 - c + x * ex[0] + z * ez[0];
                let depth = f + x * ex[1] + z * ez[1];
                let want = (
                    c + f * side / depth,
                    p.horizon + f * (p.origin.1 - p.horizon - y) / depth,
                );
                let got = p.project(at).unwrap();
                assert!(
                    close(got.x, want.0) && close(got.y, want.1) && close(got.scale, f / depth),
                    "{at:?}: {got:?} {want:?}"
                );
                for plane in [Plane::X(x), Plane::Y(y), Plane::Z(z)] {
                    let back = p.locate((got.x, got.y), plane).unwrap();
                    assert!((0..3).all(|i| close(back[i], at[i])), "{plane:?} {back:?}");
                }
            }
        }
    }
}
