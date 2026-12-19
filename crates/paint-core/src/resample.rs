//! 画像の拡大・縮小。参照ガイドの表示と PNG の取り込みで共有する。

use crate::color::Color;

/// 縮小時の補間。拡大時はどちらも最近傍。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Resample {
    /// 覆う範囲の alpha 加重平均(細い線が消えにくい。中間色と半透明が生まれる)
    #[default]
    Average,
    /// 中心の最近傍(元の色だけを使う)
    Nearest,
}

/// 出力の1画素が対応する元画像の画素と、その重なりの長さ(1軸ぶん)。
pub type Span = Vec<(usize, f64)>;

/// 画像座標 [start, start+step) に重なる画素を求める。`size` は元画像の長さ(端数可)。
pub fn axis_span(start: f64, step: f64, size: f64, mode: Resample) -> Span {
    if step <= 1.0 || mode == Resample::Nearest {
        let center = (start + step / 2.0).floor();
        return if center >= 0.0 && center < size {
            vec![(center as usize, 1.0)]
        } else {
            Vec::new()
        };
    }
    let end = (start + step).min(size);
    let start = start.max(0.0);
    if start >= end {
        return Vec::new();
    }
    (start.floor() as usize..end.ceil() as usize)
        .map(|i| (i, end.min(i as f64 + 1.0) - start.max(i as f64)))
        .collect()
}

/// 行と列の対応範囲から色を求める。`area` は出力の1画素が覆う面積で、
/// 画像の端では覆う割合だけ不透明になる。画像の外は透明。
pub fn sample(pixels: &[Color], width: u32, cols: &[Span], rows: &[Span], area: f64) -> Vec<Color> {
    let mut out = Vec::with_capacity(cols.len() * rows.len());
    for row in rows {
        for col in cols {
            let (mut r, mut g, mut b, mut a) = (0.0, 0.0, 0.0, 0.0);
            for &(sy, wy) in row {
                for &(sx, wx) in col {
                    let c = pixels[sy * width as usize + sx];
                    let w = wx * wy * c.a as f64;
                    r += c.r as f64 * w;
                    g += c.g as f64 * w;
                    b += c.b as f64 * w;
                    a += w;
                }
            }
            let alpha = (a / area).round() as u8;
            out.push(if alpha == 0 {
                Color::TRANSPARENT
            } else {
                let ch = |v: f64| (v / a).round() as u8;
                Color::rgba(ch(r), ch(g), ch(b), alpha)
            });
        }
    }
    out
}

/// 画像を `out_w`×`out_h` に変え、左上を (x, y) に置いたときのキャンバスの内容を返す。
#[allow(clippy::too_many_arguments)]
pub fn place(
    pixels: &[Color],
    width: u32,
    height: u32,
    (out_w, out_h): (u32, u32),
    (x, y): (i64, i64),
    (canvas_w, canvas_h): (u32, u32),
    mode: Resample,
) -> Vec<Color> {
    let axis = |canvas: u32, origin: i64, size: u32, out: u32| -> (Vec<Span>, f64) {
        let step = size as f64 / out as f64;
        let spans = (0..canvas as i64)
            .map(|c| axis_span((c - origin) as f64 * step, step, size as f64, mode))
            .collect();
        let covered = if mode == Resample::Nearest {
            1.0
        } else {
            step.max(1.0)
        };
        (spans, covered)
    };
    let (cols, cover_x) = axis(canvas_w, x, width, out_w);
    let (rows, cover_y) = axis(canvas_h, y, height, out_h);
    sample(pixels, width, &cols, &rows, cover_x * cover_y)
}
