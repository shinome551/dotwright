//! アニメーションの観測(issue #31): 前後フレームの重ね表示と、フレーム間の差の計測。
//!
//! どちらもフレームを変えず、動きの良し悪しも判定しない。数値と位置関係を見せるだけ。

use serde::Serialize;

use crate::analyze::BBox;
use crate::color::Color;
use crate::diff;
use crate::error::{PaintError, Result};
use crate::project::Project;
use crate::render::{self, View};

pub const MAX_ONION_RANGE: u32 = 8;
pub const DEFAULT_ONION_OPACITY: u8 = 128;

/// 重ねて見せる前後のフレーム(近い順)。
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct Neighbors {
    pub before: Vec<usize>,
    pub after: Vec<usize>,
}

/// アクティブフレームの前後 `range` 枚。`wrap` なら先頭と末尾をつなぐ。
/// 同じフレームは1回だけ、近い側に使う(同じ近さなら、つながずに届く側)。
pub fn neighbors(project: &Project, range: u32, wrap: bool) -> Result<Neighbors> {
    if range == 0 || range > MAX_ONION_RANGE {
        return Err(PaintError::invalid_argument(format!(
            "onion must be within 1..={MAX_ONION_RANGE}, got {range}"
        )));
    }
    let (active, count) = (project.active_frame_index(), project.frames.len());
    let mut out = Neighbors::default();
    let mut used = vec![active];
    for k in 1..=range as usize {
        let mut candidates = [
            (true, active < k, (active + count * k - k) % count),
            (false, active + k >= count, (active + k) % count),
        ];
        candidates.sort_by_key(|(_, wrapped, _)| *wrapped);
        for (is_before, wrapped, i) in candidates {
            if used.contains(&i) || (wrapped && !wrap) {
                continue;
            }
            used.push(i);
            if is_before {
                out.before.push(i);
            } else {
                out.after.push(i);
            }
        }
    }
    Ok(out)
}

#[derive(Clone, Copy)]
enum Tint {
    Before,
    After,
    Both,
}

/// 明暗を残して色みだけを置き換える(前=赤、後=青、両方=紫)。
fn tinted(c: Color, tint: Tint) -> Color {
    let l = c.luma() / 2;
    let (r, b) = match tint {
        Tint::Before => (128 + l, l),
        Tint::After => (l, 128 + l),
        Tint::Both => (64 + l, 64 + l),
    };
    Color::rgba(r, l, b, c.a)
}

/// 前後のフレームのうち、今のフレームと違う画素だけを染めて `canvas` に重ねる。遠いフレームほど薄い。
/// `current` は今のフレームの画素(`canvas` に別の重ね合わせがあっても、比べる相手はこちら)。
pub fn draw_onion(
    project: &Project,
    canvas: &mut [Color],
    current: &[Color],
    neighbors: &Neighbors,
    opacity: u8,
    layer: Option<&str>,
    exclude_layers: &[String],
) {
    let pixels = |i: Option<&usize>| {
        i.map(|i| render::frame_pixels(project, &project.frames[*i], layer, exclude_layers))
    };
    let depth = neighbors.before.len().max(neighbors.after.len());
    for k in (0..depth).rev() {
        let faded = (opacity as usize * (depth - k) / depth) as u8;
        let (before, after) = (
            pixels(neighbors.before.get(k)),
            pixels(neighbors.after.get(k)),
        );
        for (i, (dst, now)) in canvas.iter_mut().zip(current).enumerate() {
            let ghost = |frame: &Option<Vec<Color>>| {
                let c = frame.as_ref()?[i];
                (!c.is_transparent() && c.distance(*now) > 0.0).then_some(c)
            };
            let ghost = match (ghost(&before), ghost(&after)) {
                (Some(b), Some(a)) => tinted(mix(b, a), Tint::Both),
                (Some(b), None) => tinted(b, Tint::Before),
                (None, Some(a)) => tinted(a, Tint::After),
                (None, None) => continue,
            };
            *dst = ghost.over(*dst, faded);
        }
    }
}

fn mix(a: Color, b: Color) -> Color {
    let m = |a: u8, b: u8| ((a as u16 + b as u16) / 2) as u8;
    Color::rgba(m(a.r, b.r), m(a.g, b.g), m(a.b, b.b), a.a.max(b.a))
}

/// 隣り合う2フレームの差。色差は `Color::distance`(RGBA、0〜510)。
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct FramePair {
    pub from: usize,
    pub to: usize,
    /// 最終フレームから先頭へ戻る継ぎ目か
    #[serde(rename = "loop")]
    pub wraps: bool,
    pub changed_pixels: u64,
    /// 変わった画素の割合(比べた範囲に対して)
    pub changed_ratio: f64,
    /// 範囲全体での色差の平均(変わっていない画素は 0 として数える)
    pub mean_difference: f64,
    /// 変わった画素だけでの色差の平均
    pub mean_changed_difference: Option<f64>,
    /// 変わった範囲(キャンバスの絶対座標)
    pub bbox: Option<BBox>,
}

/// 全フレームの隣どうし(`wrap` なら最終→先頭も)の差。1フレームだけなら空。
/// `layer` を持たないフレームは、そのレイヤーが透明なものとして比べる。
pub fn frame_pairs(
    project: &Project,
    region: Option<&str>,
    layer: Option<&str>,
    exclude_layers: &[String],
    wrap: bool,
) -> Result<Vec<FramePair>> {
    if layer.is_some() && !exclude_layers.is_empty() {
        return Err(PaintError::invalid_argument(
            "exclude-layer cannot be combined with layer",
        ));
    }
    for name in layer
        .iter()
        .copied()
        .chain(exclude_layers.iter().map(String::as_str))
    {
        let known = |l: &crate::canvas::Layer| l.name == name;
        if !project.frames.iter().any(|f| f.layers.iter().any(known)) {
            return Err(PaintError::UnknownLayer { name: name.into() });
        }
    }
    let view = |i: usize| {
        let pixels = render::frame_pixels(project, &project.frames[i], layer, exclude_layers);
        View::new(project, pixels, region)
    };
    let first = view(0)?;
    let count = project.frames.len();
    let mut pairs = Vec::new();
    if count < 2 {
        return Ok(pairs);
    }
    // 大判でも全フレームを同時に持たないよう、1つ前と先頭だけを残す
    let mut previous = first.clone();
    for to in 1..count {
        let next = view(to)?;
        pairs.push(pair(&previous, &next, to - 1, to));
        previous = next;
    }
    if wrap {
        pairs.push(pair(&previous, &first, count - 1, 0));
    }
    Ok(pairs)
}

fn pair(a: &View, b: &View, from: usize, to: usize) -> FramePair {
    let stats = diff::diff_stats(&a.pixels, &b.pixels, a.width);
    let sum: f64 = a
        .pixels
        .iter()
        .zip(&b.pixels)
        .map(|(a, b)| a.distance(*b))
        .sum();
    let total = a.pixels.len() as f64;
    let changed = stats.changed_pixels;
    FramePair {
        from,
        to,
        wraps: to == 0,
        changed_pixels: changed,
        changed_ratio: changed as f64 / total,
        mean_difference: sum / total,
        mean_changed_difference: (changed > 0).then(|| sum / changed as f64),
        bbox: stats.bbox.map(|b| BBox {
            x: b.x + a.x,
            y: b.y + a.y,
            ..b
        }),
    }
}
