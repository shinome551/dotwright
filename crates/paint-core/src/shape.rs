//! 図形プリミティブ(楕円・多角形・太線・ベジェ曲線・破線)とアウトライン。
//!
//! 座標系: 整数座標 (x, y) はピクセル (x, y) の中心を指す。塗りはピクセル中心の
//! 標本化で決め、境界は半開区間(左/上を含み右/下を含まない)で判定する。
//! 描画対象をいったん `Mask` に集めてから1回だけ書き込むため、図形が自分自身と
//! 重なっても `--blend` が二重に掛からない。

use crate::canvas::Layer;
use crate::color::Color;
use crate::draw::{check_coord_range, idx, put, PaintMode, MAX_COORD};
use crate::error::{PaintError, Result};

/// キャンバス大のビットマスク。範囲外の set は黙って捨てる(クリップ)。
pub struct Mask {
    width: u32,
    height: u32,
    bits: Vec<bool>,
}

impl Mask {
    pub fn new(width: u32, height: u32) -> Self {
        Mask {
            width,
            height,
            bits: vec![false; (width as usize) * (height as usize)],
        }
    }

    fn in_bounds(&self, x: i64, y: i64) -> bool {
        x >= 0 && y >= 0 && x < self.width as i64 && y < self.height as i64
    }

    pub fn set(&mut self, x: i64, y: i64) {
        if self.in_bounds(x, y) {
            self.bits[idx(self.width, x, y)] = true;
        }
    }

    pub fn get(&self, x: i64, y: i64) -> bool {
        self.in_bounds(x, y) && self.bits[idx(self.width, x, y)]
    }

    /// 行 y の [x0, x1](両端含む)を立てる。キャンバス外は切り詰める。
    fn set_span(&mut self, y: i64, x0: i64, x1: i64) {
        if y < 0 || y >= self.height as i64 {
            return;
        }
        for x in x0.max(0)..=x1.min(self.width as i64 - 1) {
            self.bits[idx(self.width, x, y)] = true;
        }
    }

    /// `other` で立っているピクセルを落とす(塗りから輪郭を除くなど)。同じキャンバス大であること。
    pub fn subtract(&mut self, other: &Mask) {
        for (bit, &o) in self.bits.iter_mut().zip(&other.bits) {
            *bit &= !o;
        }
    }

    /// 立っているピクセルへ色を書き込み、実際に変わった数を返す。
    pub fn paint(&self, layer: &mut Layer, color: Color, mode: PaintMode) -> u64 {
        let mut changed = 0;
        for y in 0..self.height as i64 {
            for x in 0..self.width as i64 {
                if self.bits[idx(self.width, x, y)] && put(layer, self.width, x, y, color, mode) {
                    changed += 1;
                }
            }
        }
        changed
    }
}

pub type Point = (f64, f64);

/// `"x,y x,y ..."` 形式の座標列を解釈する(小数可)。
pub fn parse_points(spec: &str) -> Result<Vec<Point>> {
    spec.split_whitespace()
        .map(|pair| {
            let bad = || {
                PaintError::invalid_argument(format!(
                    "invalid point '{pair}' (expected 'x,y', e.g. \"4,14 10,6 19,3\")"
                ))
            };
            let mut it = pair.split(',');
            let (Some(xs), Some(ys), None) = (it.next(), it.next(), it.next()) else {
                return Err(bad());
            };
            let x: f64 = xs.trim().parse().map_err(|_| bad())?;
            let y: f64 = ys.trim().parse().map_err(|_| bad())?;
            let limit = MAX_COORD as f64;
            if !x.is_finite() || !y.is_finite() || x.abs() > limit || y.abs() > limit {
                return Err(PaintError::invalid_argument(format!(
                    "point '{pair}' exceeds allowed range +-{MAX_COORD}"
                )));
            }
            Ok((x, y))
        })
        .collect()
}

/// 破線パターン `"on,off"`(ピクセル単位、on >= 1)。
pub fn parse_dash(spec: &str) -> Result<(u32, u32)> {
    let bad = || {
        PaintError::invalid_argument(format!(
            "invalid dash '{spec}' (expected 'on,off' in pixels with on >= 1, e.g. \"2,1\")"
        ))
    };
    let mut it = spec.split(',');
    let (Some(on), Some(off), None) = (it.next(), it.next(), it.next()) else {
        return Err(bad());
    };
    let on: u32 = on.trim().parse().map_err(|_| bad())?;
    let off: u32 = off.trim().parse().map_err(|_| bad())?;
    if on == 0 {
        return Err(bad());
    }
    Ok((on, off))
}

// ------------------------------------------------------------------ 楕円

/// bbox 指定の楕円。ピクセル中心が楕円内にあるものを内部とし、
/// そのうち4近傍のどれかが楕円外のピクセルを縁(edge)とする。
/// 判定はピクセル中心で行うため、偶数幅でも左右・上下対称になる。
pub fn ellipse_masks(
    canvas_w: u32,
    canvas_h: u32,
    x: i64,
    y: i64,
    width: u32,
    height: u32,
) -> Result<(Mask, Mask)> {
    if width == 0 || height == 0 {
        return Err(PaintError::invalid_argument(
            "ellipse width/height must be >= 1",
        ));
    }
    check_coord_range(&[x, y, x + width as i64, y + height as i64])?;
    let (a, b) = (width as f64 / 2.0, height as f64 / 2.0);
    let (cx, cy) = (x as f64 + a, y as f64 + b);
    let inside = |px: i64, py: i64| {
        let dx = (px as f64 + 0.5 - cx) / a;
        let dy = (py as f64 + 0.5 - cy) / b;
        dx * dx + dy * dy <= 1.0 + 1e-9
    };
    let mut edge = Mask::new(canvas_w, canvas_h);
    let mut interior = Mask::new(canvas_w, canvas_h);
    let x_end = (x + width as i64).min(canvas_w as i64);
    let y_end = (y + height as i64).min(canvas_h as i64);
    for py in y.max(0)..y_end {
        for px in x.max(0)..x_end {
            if !inside(px, py) {
                continue;
            }
            let on_edge = !inside(px - 1, py)
                || !inside(px + 1, py)
                || !inside(px, py - 1)
                || !inside(px, py + 1);
            if on_edge {
                edge.set(px, py);
            } else {
                interior.set(px, py);
            }
        }
    }
    Ok((edge, interior))
}

// ------------------------------------------------------------------ 多角形

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum FillRule {
    /// 偶奇規則(自己交差の重なり部分は穴になる)
    #[default]
    EvenOdd,
    /// 非ゼロ巻き数規則(重なり部分も塗る)
    NonZero,
}

/// 多角形内部をピクセル中心で標本化して塗る(半開区間。辺上の右/下側は含まない)。
fn scan_polygon(mask: &mut Mask, pts: &[Point], rule: FillRule) {
    // ベジェ評価などの丸め誤差で整数境界が 4.0000001 になると、半開区間の判定が
    // 1px ずれて太さが変わる。1e-6 格子へ寄せて整数座標を厳密に整数へ戻す。
    let snap = |v: f64| (v * 1e6).round() / 1e6;
    let pts: Vec<Point> = pts.iter().map(|p| (snap(p.0), snap(p.1))).collect();
    let pts = pts.as_slice();
    let (ymin, ymax) = pts
        .iter()
        .fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), p| {
            (lo.min(p.1), hi.max(p.1))
        });
    let y0 = (ymin.ceil() as i64).max(0);
    let y1 = (ymax.ceil() as i64 - 1).min(mask.height as i64 - 1);
    let mut crossings: Vec<(f64, i32)> = Vec::new();
    for py in y0..=y1 {
        let sy = py as f64;
        crossings.clear();
        for (i, &a) in pts.iter().enumerate() {
            let b = pts[(i + 1) % pts.len()];
            let dir = if a.1 <= sy && b.1 > sy {
                1
            } else if b.1 <= sy && a.1 > sy {
                -1
            } else {
                continue;
            };
            crossings.push((a.0 + (sy - a.1) * (b.0 - a.0) / (b.1 - a.1), dir));
        }
        crossings.sort_by(|l, r| l.0.total_cmp(&r.0));
        let mut winding = 0;
        for (i, &(xa, dir)) in crossings.iter().enumerate() {
            winding += dir;
            let filled = match rule {
                FillRule::EvenOdd => i % 2 == 0,
                FillRule::NonZero => winding != 0,
            };
            if filled {
                if let Some(&(xb, _)) = crossings.get(i + 1) {
                    mask.set_span(py, xa.ceil() as i64, xb.ceil() as i64 - 1);
                }
            }
        }
    }
}

fn round_pt(p: Point) -> (i64, i64) {
    (p.0.round() as i64, p.1.round() as i64)
}

/// Bresenham 線分のピクセル列(始点・終点を含む)。
fn bresenham(a: (i64, i64), b: (i64, i64), out: &mut Vec<(i64, i64)>) {
    let (mut x, mut y) = a;
    let dx = (b.0 - a.0).abs();
    let dy = -(b.1 - a.1).abs();
    let sx = if a.0 < b.0 { 1 } else { -1 };
    let sy = if a.1 < b.1 { 1 } else { -1 };
    let mut err = dx + dy;
    loop {
        out.push((x, y));
        if (x, y) == b {
            break;
        }
        let e2 = 2 * err;
        if e2 >= dy {
            err += dy;
            x += sx;
        }
        if e2 <= dx {
            err += dx;
            y += sy;
        }
    }
}

/// 多角形。`fill` 時は内部と辺(Bresenham)を両方塗るため、
/// 矩形 "0,0 4,0 4,4 0,4" は draw rect と同じく 5x5 になる。
pub fn polygon_mask(
    canvas_w: u32,
    canvas_h: u32,
    pts: &[Point],
    fill: bool,
    rule: FillRule,
) -> Result<Mask> {
    if pts.len() < 3 {
        return Err(PaintError::invalid_argument(format!(
            "polygon needs at least 3 points, got {}",
            pts.len()
        )));
    }
    let mut mask = Mask::new(canvas_w, canvas_h);
    if fill {
        scan_polygon(&mut mask, pts, rule);
    }
    let mut edge = Vec::new();
    for (i, &a) in pts.iter().enumerate() {
        bresenham(round_pt(a), round_pt(pts[(i + 1) % pts.len()]), &mut edge);
    }
    for (x, y) in edge {
        mask.set(x, y);
    }
    Ok(mask)
}

// ------------------------------------------------------------------ 線・曲線

/// 線の描き方(太さと破線)。
#[derive(Debug, Clone, Copy)]
pub struct Stroke {
    pub width: u32,
    pub dash: Option<(u32, u32)>,
}

impl Stroke {
    fn validate(&self) -> Result<()> {
        if self.width == 0 {
            return Err(PaintError::invalid_argument("line width must be >= 1"));
        }
        if self.width > 256 {
            return Err(PaintError::invalid_argument("line width must be <= 256"));
        }
        Ok(())
    }
}

/// 折れ線をなぞる。
/// * 太さ1: Bresenham のピクセル列(`pixel_perfect` で L 字の角を除く)。
/// * 太さ2以上・直線(`pixel_perfect` なし): 帯の多角形を塗る(端点は半ピクセル延長した角)。
/// * 太さ2以上・曲線(`pixel_perfect`): 細線のピクセル列の各点に、進行方向と垂直な
///   幅 w のスパンを打つ。帯の多角形だと偶数幅で曲がり目に1pxの「かぎ」が出るため。
///
/// 破線の周期はピクセル単位(ピクセル列の番号、帯の多角形では弧長)。
pub fn stroke_polyline(
    canvas_w: u32,
    canvas_h: u32,
    pts: &[Point],
    stroke: Stroke,
    pixel_perfect: bool,
) -> Result<Mask> {
    stroke.validate()?;
    let mut mask = Mask::new(canvas_w, canvas_h);
    if stroke.width == 1 || pixel_perfect {
        let mut seq: Vec<(i64, i64)> = Vec::new();
        let mut seg = Vec::new();
        for w in pts.windows(2) {
            seg.clear();
            bresenham(round_pt(w[0]), round_pt(w[1]), &mut seg);
            for &p in &seg {
                if seq.last() != Some(&p) {
                    seq.push(p);
                }
            }
        }
        if seq.is_empty() {
            seq.push(round_pt(pts[0]));
        }
        if pixel_perfect {
            seq = remove_l_corners(seq);
        }
        let w = stroke.width as i64;
        // 偶数幅は中心の上/左へ寄せる(帯の多角形と同じ規約)
        let offsets = -(w / 2)..=(w - 1 - w / 2);
        for (i, &(x, y)) in seq.iter().enumerate() {
            let on = match stroke.dash {
                Some((on, off)) => (i as u64 % (on as u64 + off as u64)) < on as u64,
                None => true,
            };
            if !on {
                continue;
            }
            // 前後2点から局所の進行方向を求め、横寄りなら縦スパン、縦寄りなら横スパン
            let a = seq[i.saturating_sub(2)];
            let b = seq[(i + 2).min(seq.len() - 1)];
            let horizontal = (b.0 - a.0).abs() >= (b.1 - a.1).abs();
            for d in offsets.clone() {
                if horizontal {
                    mask.set(x, y + d);
                } else {
                    mask.set(x + d, y);
                }
            }
        }
        return Ok(mask);
    }
    let half = stroke.width as f64 / 2.0;
    let pieces: Vec<Vec<Point>> = match stroke.dash {
        None => vec![pts.to_vec()],
        Some((on, off)) => dash_pieces(pts, on, off),
    };
    for piece in pieces {
        thick_path(&mut mask, &piece, half);
    }
    Ok(mask)
}

fn unit(a: Point, b: Point) -> Option<Point> {
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    let len = (dx * dx + dy * dy).sqrt();
    (len > 1e-9).then(|| (dx / len, dy / len))
}

/// 折れ線1本分の帯を1つの多角形(左側の輪郭 + 逆順の右側の輪郭)として塗る。
/// 区間ごとの四角形の和にすると曲がり目で段差が出るため、帯全体を一筆で作る。
/// 両端は接線方向へ半ピクセル延長する(角の端点)。
fn thick_path(mask: &mut Mask, piece: &[Point], half: f64) {
    let n = piece.len();
    let fallback = piece
        .windows(2)
        .find_map(|w| unit(w[0], w[1]))
        .unwrap_or((1.0, 0.0));
    let mut left = Vec::with_capacity(n + 1);
    let mut right = Vec::with_capacity(n + 1);
    for (i, &p) in piece.iter().enumerate() {
        // 頂点の接線は前後の区間方向の平均(長さ0の区間は飛ばす)
        let back = (0..i).rev().find_map(|j| unit(piece[j], p));
        let fwd = (i + 1..n).find_map(|j| unit(p, piece[j]));
        let t = match (back, fwd) {
            (Some(b), Some(f)) => unit((0.0, 0.0), (b.0 + f.0, b.1 + f.1)).unwrap_or(f),
            (Some(t), None) | (None, Some(t)) => t,
            (None, None) => fallback,
        };
        let nv = (-t.1, t.0);
        let mut push = |ext: f64| {
            let c = (p.0 + t.0 * ext, p.1 + t.1 * ext);
            left.push((c.0 + nv.0 * half, c.1 + nv.1 * half));
            right.push((c.0 - nv.0 * half, c.1 - nv.1 * half));
        };
        if i == 0 {
            push(-0.5);
        }
        if i == n - 1 {
            push(0.5);
        } else if i > 0 {
            push(0.0);
        }
    }
    right.reverse();
    left.extend(right);
    scan_polygon(mask, &left, FillRule::NonZero);
}

/// 折れ線を弧長で破線の「on」区間に切り出す。on 区間は [k*L, k*L + on - 1]
/// (L = on + off)で、端点を半ピクセル延長して描くと on ピクセル分の長さになる。
fn dash_pieces(pts: &[Point], on: u32, off: u32) -> Vec<Vec<Point>> {
    let mut cum = vec![0.0];
    for w in pts.windows(2) {
        let (dx, dy) = (w[1].0 - w[0].0, w[1].1 - w[0].1);
        cum.push(cum.last().unwrap() + (dx * dx + dy * dy).sqrt());
    }
    let total = *cum.last().unwrap();
    let at = |s: f64| -> (Point, usize) {
        let i = cum
            .windows(2)
            .position(|c| s <= c[1])
            .unwrap_or(cum.len().saturating_sub(2));
        let seg = cum[i + 1] - cum[i];
        let t = if seg > 1e-12 { (s - cum[i]) / seg } else { 0.0 };
        let (a, b) = (pts[i], pts[(i + 1).min(pts.len() - 1)]);
        ((a.0 + (b.0 - a.0) * t, a.1 + (b.1 - a.1) * t), i)
    };
    let period = (on + off) as f64;
    let mut pieces = Vec::new();
    let mut start = 0.0;
    while start <= total + 1e-9 {
        let end = (start + on as f64 - 1.0).min(total);
        let (p0, i0) = at(start);
        let (p1, i1) = at(end);
        let mut piece = vec![p0];
        if i1 > i0 {
            piece.extend_from_slice(&pts[i0 + 1..=i1]);
        }
        piece.push(p1);
        if unit(p0, p1).is_none() {
            // 長さ0の区間(on=1 や終端): 接線を得るため経路上の微小な隣接点で向きを与える
            let eps = 1e-3;
            piece = if start + eps <= total {
                vec![p0, at(start + eps).0]
            } else {
                vec![at((start - eps).max(0.0)).0, p0]
            };
        }
        pieces.push(piece);
        start += period;
    }
    pieces
}

/// L字の角(直交2歩で斜め1歩を代替している中間ピクセル)を除く(pixel perfect)。
fn remove_l_corners(seq: Vec<(i64, i64)>) -> Vec<(i64, i64)> {
    let mut out: Vec<(i64, i64)> = Vec::with_capacity(seq.len());
    for (i, &p) in seq.iter().enumerate() {
        if let (Some(&prev), Some(&next)) = (out.last(), seq.get(i + 1)) {
            let diag = (prev.0 - next.0).abs() == 1 && (prev.1 - next.1).abs() == 1;
            let ortho = |a: (i64, i64), b: (i64, i64)| (a.0 - b.0).abs() + (a.1 - b.1).abs() == 1;
            if diag && ortho(prev, p) && ortho(p, next) {
                continue;
            }
        }
        out.push(p);
    }
    out
}

/// 2次(3点)/ 3次(4点)ベジェを折れ線に展開する。分割数は制御多角形の長さから決める。
pub fn bezier_points(ctrl: &[Point]) -> Result<Vec<Point>> {
    if !(3..=4).contains(&ctrl.len()) {
        return Err(PaintError::invalid_argument(format!(
            "curve needs 3 points (quadratic) or 4 points (cubic), got {}",
            ctrl.len()
        )));
    }
    let length: f64 = ctrl
        .windows(2)
        .map(|w| ((w[1].0 - w[0].0).powi(2) + (w[1].1 - w[0].1).powi(2)).sqrt())
        .sum();
    let steps = ((length * 4.0).ceil() as usize).clamp(4, 1 << 16);
    let eval = |t: f64| -> Point {
        let u = 1.0 - t;
        if ctrl.len() == 3 {
            let (a, b, c) = (u * u, 2.0 * u * t, t * t);
            (
                a * ctrl[0].0 + b * ctrl[1].0 + c * ctrl[2].0,
                a * ctrl[0].1 + b * ctrl[1].1 + c * ctrl[2].1,
            )
        } else {
            let (a, b, c, d) = (u * u * u, 3.0 * u * u * t, 3.0 * u * t * t, t * t * t);
            (
                a * ctrl[0].0 + b * ctrl[1].0 + c * ctrl[2].0 + d * ctrl[3].0,
                a * ctrl[0].1 + b * ctrl[1].1 + c * ctrl[2].1 + d * ctrl[3].1,
            )
        }
    };
    Ok((0..=steps).map(|i| eval(i as f64 / steps as f64)).collect())
}

// ------------------------------------------------------------------ outline

/// レイヤーの不透明部(alpha > 0)の外周1pxのマスク。4近傍(`corners` で8近傍)。
/// 不透明部を外側へ広げるため、同じレイヤーへ繰り返すと太り続ける(冪等ではない)。
pub fn outline_mask(layer: &Layer, width: u32, height: u32, corners: bool) -> Mask {
    let mut mask = Mask::new(width, height);
    let opaque = |x: i64, y: i64| {
        x >= 0
            && y >= 0
            && x < width as i64
            && y < height as i64
            && layer.pixels[idx(width, x, y)].a > 0
    };
    const ORTHO: [(i64, i64); 4] = [(1, 0), (-1, 0), (0, 1), (0, -1)];
    const DIAG: [(i64, i64); 4] = [(1, 1), (-1, 1), (1, -1), (-1, -1)];
    for y in 0..height as i64 {
        for x in 0..width as i64 {
            if opaque(x, y) {
                continue;
            }
            let near = ORTHO.iter().any(|d| opaque(x + d.0, y + d.1))
                || (corners && DIAG.iter().any(|d| opaque(x + d.0, y + d.1)));
            if near {
                mask.set(x, y);
            }
        }
    }
    mask
}

/// 不透明部の縁(透明に4近傍で接する画素)のうち `color` のものの割合。縁がなければ 0。
/// 縁取りが済んだ形かどうかの目安に使う。
pub fn rim_color_ratio(layer: &Layer, width: u32, height: u32, color: Color) -> f64 {
    let (w, h) = (width as usize, height as usize);
    let clear = |x: usize, y: usize| layer.pixels[y * w + x].is_transparent();
    let (mut rim, mut same) = (0u64, 0u64);
    for y in 0..h {
        for x in 0..w {
            let on_rim = !clear(x, y)
                && ((x > 0 && clear(x - 1, y))
                    || (x + 1 < w && clear(x + 1, y))
                    || (y > 0 && clear(x, y - 1))
                    || (y + 1 < h && clear(x, y + 1)));
            if on_rim {
                rim += 1;
                same += (layer.pixels[y * w + x] == color) as u64;
            }
        }
    }
    if rim == 0 {
        0.0
    } else {
        same as f64 / rim as f64
    }
}
