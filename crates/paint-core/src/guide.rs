//! 参照ガイド: 見本の画像をプロジェクトに埋め込み、preview の重ね合わせと差分測定に使う。
//!
//! レイヤーではないので export / analyze / diff には現れず、undo 履歴・checkpoint の対象にもならない
//! (名前付きregionと同じメタデータ扱い)。画像は原寸基準の位置・倍率でキャンバスへ写す。

use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::analyze::{self, BBox, BackgroundInfo, BackgroundSpec};
use crate::color::Color;
use crate::error::{PaintError, Result};
use crate::interchange;
use crate::project::{pixel_codec, Project};
use crate::render;

/// 埋め込む画像の長辺の上限(キャンバスの長辺がこれより大きければそちら)。
/// 画像は操作のたびにプロジェクトごと読み書きされるため、超える分は整数分の1へ縮小して持つ。
pub const MAX_STORED_LONG_EDGE: u32 = 1024;
pub const DEFAULT_OPACITY: u8 = 128;
const MAX_SCALE: f64 = 1000.0;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Guide {
    /// 取り込んだファイル名(表示用。以後このファイルは読まない)
    pub source: String,
    /// 元画像のサイズ。scale はこのサイズに対する倍率
    pub source_width: u32,
    pub source_height: u32,
    /// 元画像の左上を置くキャンバス座標(キャンバス外も可)
    pub x: i64,
    pub y: i64,
    pub scale: f64,
    /// 重ね合わせ表示の不透明度(差分測定には影響しない)
    pub opacity: u8,
    /// 埋め込み時の縮小率(元画像の reduction×reduction ピクセルが1ピクセル)
    pub reduction: u32,
    pub width: u32,
    pub height: u32,
    #[serde(with = "pixel_codec")]
    pub pixels: Vec<Color>,
}

/// 配置の指定。省略した項目は set では既定値、adjust では現在値のまま。
#[derive(Debug, Clone, Copy, Default)]
pub struct Placement {
    pub x: Option<i64>,
    pub y: Option<i64>,
    pub scale: Option<f64>,
    pub opacity: Option<u8>,
}

fn check_scale(scale: f64) -> Result<f64> {
    if scale.is_finite() && scale > 0.0 && scale <= MAX_SCALE {
        Ok(scale)
    } else {
        Err(PaintError::invalid_argument(format!(
            "guide scale must be greater than 0 and at most {MAX_SCALE}, got {scale}"
        )))
    }
}

impl Guide {
    /// PNG を読み込む。倍率の既定はキャンバスに収まる最大、位置の既定は中央。
    pub fn load(
        path: &Path,
        canvas_w: u32,
        canvas_h: u32,
        placement: Placement,
        background: Option<BackgroundSpec>,
    ) -> Result<(Guide, Option<BackgroundInfo>)> {
        let (sw, sh, mut pixels) = interchange::read_png(path)?;
        let background = background
            .map(|spec| analyze::clear_background(&mut pixels, sw, sh, spec))
            .transpose()?;
        let scale =
            check_scale(placement.scale.unwrap_or_else(|| {
                (canvas_w as f64 / sw as f64).min(canvas_h as f64 / sh as f64)
            }))?;
        let center =
            |canvas: u32, size: u32| ((canvas as f64 - size as f64 * scale) / 2.0).round() as i64;
        let limit = MAX_STORED_LONG_EDGE.max(canvas_w).max(canvas_h);
        let reduction = sw.max(sh).div_ceil(limit);
        let (pixels, width, height) = render::shrink_pixels(&pixels, sw, sh, reduction);
        let guide = Guide {
            source: path
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default(),
            source_width: sw,
            source_height: sh,
            x: placement.x.unwrap_or_else(|| center(canvas_w, sw)),
            y: placement.y.unwrap_or_else(|| center(canvas_h, sh)),
            scale,
            opacity: placement.opacity.unwrap_or(DEFAULT_OPACITY),
            reduction,
            width,
            height,
            pixels,
        };
        Ok((guide, background))
    }

    pub fn adjust(&mut self, p: Placement) -> Result<()> {
        if let Some(scale) = p.scale {
            self.scale = check_scale(scale)?;
        }
        self.x = p.x.unwrap_or(self.x);
        self.y = p.y.unwrap_or(self.y);
        self.opacity = p.opacity.unwrap_or(self.opacity);
        Ok(())
    }

    /// 読み込んだファイルの整合検証。
    pub fn validate(&self) -> Result<()> {
        if self.reduction == 0
            || self.width == 0
            || self.height == 0
            || self.width != self.source_width.div_ceil(self.reduction)
            || self.height != self.source_height.div_ceil(self.reduction)
            || self.pixels.len() as u64 != self.width as u64 * self.height as u64
            || check_scale(self.scale).is_err()
        {
            return Err(PaintError::invalid_format("invalid guide image"));
        }
        Ok(())
    }

    /// キャンバスの各ピクセルに対応する色を求める。縮小時は覆う範囲の alpha 加重平均、
    /// 拡大時は中心の最近傍。画像の外は透明。
    pub fn sample(&self, canvas_w: u32, canvas_h: u32) -> Vec<Color> {
        let step = 1.0 / (self.scale * self.reduction as f64);
        // 端数のブロックは覆っている幅だけを画像の範囲とする
        let spans = |canvas: u32, origin: i64, source: u32| -> Vec<Vec<(usize, f64)>> {
            let size = source as f64 / self.reduction as f64;
            (0..canvas)
                .map(|c| axis_span((c as f64 - origin as f64) * step, step, size))
                .collect()
        };
        let cols = spans(canvas_w, self.x, self.source_width);
        let rows = spans(canvas_h, self.y, self.source_height);
        // 縮小時は1ピクセルが step×step の範囲を覆う。画像の端では覆う割合だけ不透明になる
        let area = if step > 1.0 { step * step } else { 1.0 };
        let mut out = Vec::with_capacity((canvas_w * canvas_h) as usize);
        for row in &rows {
            for col in &cols {
                let (mut r, mut g, mut b, mut a) = (0.0, 0.0, 0.0, 0.0);
                for &(sy, wy) in row {
                    for &(sx, wx) in col {
                        let c = self.pixels[sy * self.width as usize + sx];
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
}

/// 1軸ぶんの対応範囲: 画像座標 [start, start+step) に重なる画素と重なりの長さ。
fn axis_span(start: f64, step: f64, size: f64) -> Vec<(usize, f64)> {
    if step <= 1.0 {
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

impl Project {
    pub fn guide_ref(&self) -> Result<&Guide> {
        self.guide.as_ref().ok_or_else(no_guide)
    }

    pub fn guide_mut(&mut self) -> Result<&mut Guide> {
        self.guide.as_mut().ok_or_else(no_guide)
    }
}

fn no_guide() -> PaintError {
    PaintError::invalid_argument("no guide image is set (use 'guide set' first)")
}

/// ガイドと絵の比較統計。
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct GuideDiff {
    pub silhouette: SilhouetteStats,
    pub color: ColorErrorStats,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct SilhouetteStats {
    pub overlap_pixels: u64,
    /// 絵だけが塗られている(はみ出し)
    pub canvas_only_pixels: u64,
    /// ガイドだけが塗られている(描き足りない)
    pub guide_only_pixels: u64,
    /// overlap / (overlap + canvas_only + guide_only)。どちらも空なら None
    pub iou: Option<f64>,
    pub canvas_bbox: Option<BBox>,
    pub guide_bbox: Option<BBox>,
}

/// 両方が塗られているピクセルの色の差。0(同色)〜1(白と黒)の RGB ユークリッド距離。
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct ColorErrorStats {
    pub compared_pixels: u64,
    pub mean_error: Option<f64>,
    pub max_error: Option<f64>,
}

/// シルエットの内側とみなすか(縮小で生じた輪郭の半透明は半分を境に分ける)。
fn inside(c: Color) -> bool {
    c.a >= 128
}

fn color_error(a: Color, b: Color) -> f64 {
    let d = |x: u8, y: u8| (x as f64 - y as f64).powi(2);
    ((d(a.r, b.r) + d(a.g, b.g) + d(a.b, b.b)) / (3.0 * 255.0 * 255.0)).sqrt()
}

pub fn compare(canvas: &[Color], guide: &[Color], width: u32) -> GuideDiff {
    let (mut overlap, mut canvas_only, mut guide_only) = (0u64, 0u64, 0u64);
    let (mut sum, mut max) = (0.0f64, 0.0f64);
    for (c, g) in canvas.iter().zip(guide) {
        match (inside(*c), inside(*g)) {
            (true, true) => {
                overlap += 1;
                let e = color_error(*c, *g);
                sum += e;
                max = max.max(e);
            }
            (true, false) => canvas_only += 1,
            (false, true) => guide_only += 1,
            (false, false) => {}
        }
    }
    let union = overlap + canvas_only + guide_only;
    let bbox = |pixels: &[Color]| {
        let mask: Vec<Color> = pixels
            .iter()
            .map(|c| if inside(*c) { *c } else { Color::TRANSPARENT })
            .collect();
        analyze::non_transparent_bbox(&mask, width)
    };
    GuideDiff {
        silhouette: SilhouetteStats {
            overlap_pixels: overlap,
            canvas_only_pixels: canvas_only,
            guide_only_pixels: guide_only,
            iou: (union > 0).then(|| overlap as f64 / union as f64),
            canvas_bbox: bbox(canvas),
            guide_bbox: bbox(guide),
        },
        color: ColorErrorStats {
            compared_pixels: overlap,
            mean_error: (overlap > 0).then(|| sum / overlap as f64),
            max_error: (overlap > 0).then_some(max),
        },
    }
}

pub const SILHOUETTE_OVERLAP: Color = Color::rgb(112, 112, 112);
pub const SILHOUETTE_CANVAS_ONLY: Color = Color::rgb(255, 0, 0);
pub const SILHOUETTE_GUIDE_ONLY: Color = Color::rgb(0, 96, 255);

/// シルエットの色分け: 重なり=灰 / 絵だけ=赤 / ガイドだけ=青。
pub fn silhouette_image(canvas: &[Color], guide: &[Color]) -> Vec<Color> {
    canvas
        .iter()
        .zip(guide)
        .map(|(c, g)| match (inside(*c), inside(*g)) {
            (true, true) => SILHOUETTE_OVERLAP,
            (true, false) => SILHOUETTE_CANVAS_ONLY,
            (false, true) => SILHOUETTE_GUIDE_ONLY,
            (false, false) => Color::TRANSPARENT,
        })
        .collect()
}

/// 片方だけが塗られた所(ヒートマップ)。白だと白背景で見たときに透明部と区別できない。
pub const HEATMAP_ONE_SIDED: Color = Color::rgb(255, 0, 255);

/// 色の差のヒートマップ: 黒(同色)→ 赤 → 黄 → 白(最大)。片方だけが塗られた所はマゼンタ。
pub fn heatmap_image(canvas: &[Color], guide: &[Color]) -> Vec<Color> {
    canvas
        .iter()
        .zip(guide)
        .map(|(c, g)| {
            let e = match (inside(*c), inside(*g)) {
                (true, true) => color_error(*c, *g),
                (false, false) => return Color::TRANSPARENT,
                _ => return HEATMAP_ONE_SIDED,
            };
            let ch = |i: f64| ((e * 3.0 - i).clamp(0.0, 1.0) * 255.0).round() as u8;
            Color::rgb(ch(0.0), ch(1.0), ch(2.0))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const R: Color = Color::rgb(255, 0, 0);
    const B: Color = Color::rgb(0, 0, 255);
    const T: Color = Color::TRANSPARENT;

    fn guide(width: u32, pixels: Vec<Color>, x: i64, scale: f64) -> Guide {
        let height = pixels.len() as u32 / width;
        Guide {
            source: String::new(),
            source_width: width,
            source_height: height,
            x,
            y: 0,
            scale,
            opacity: 128,
            reduction: 1,
            width,
            height,
            pixels,
        }
    }

    #[test]
    fn sampling_enlarges_by_nearest_and_shrinks_by_area() {
        // 拡大: にじまず、画像の外は透明
        let g = guide(2, vec![R, B], 1, 2.0);
        assert_eq!(g.sample(6, 1), vec![T, R, R, B, B, T]);
        // 縮小(1.5:1): 重なりの長さで加重する。右端は覆う割合だけ不透明
        let g = guide(2, vec![R, B, R, B], 0, 1.0 / 1.5);
        let px = g.sample(2, 1);
        assert_eq!(px[0], Color::rgb(170, 0, 85));
        assert_eq!(px[1], Color::rgba(0, 0, 255, 85));
        // 透明画素の色は平均に混ざらない
        let g = guide(2, vec![R, T, R, T], 0, 0.5);
        assert_eq!(g.sample(1, 1), vec![Color::rgba(255, 0, 0, 128)]);
    }
}
