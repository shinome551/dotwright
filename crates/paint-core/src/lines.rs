//! 線の質の検出(issue #18): 角の余分な画素(doubles)と段の長さの乱れ(jaggies)。
//!
//! 「線」は同じ色が1画素幅でつながる部分。同色の 2x2 の塊に含まれる画素は面とみなして調べない。
//!
//! * doubles の候補: 同色の4近傍がちょうど2つで、その2つが直角をなす画素(L字の角)。
//!   除いても残りの2つは斜めにつながる。単独の候補は意図した角や先端のことが多いので、
//!   候補どうしが上下左右に隣り合う「連なり」の長さを併せて返す。
//! * jaggies: 同じ向きに進む水平な段(急な線では垂直な段)の並びで、長さが前後の段の両方より
//!   長い、または両方より短い段。同じ長さが続く段は1つとして比べる。一定の長さの直線と、
//!   長さが単調に変わる曲線は数えない。段の長さは次の段の始点までの距離で測るので、
//!   斜めにつながる線と角の埋まった線で同じ値になる。並びの両端は線の途中で切れた長さの
//!   可能性があるため評価しない。

use std::collections::HashMap;

use serde::Serialize;

use crate::analyze::BBox;
use crate::color::Color;

/// 連なり・並びの一覧に載せる上限。
const TOP: usize = 5;
/// 評価する段(両端を除く)がこれより少ない並びは、規則性を判断できないので数えない。
const MIN_STEPS: usize = 3;
/// 一覧に載せる段の長さの上限(長い線で応答が膨らまないように)。
const MAX_LISTED_STEPS: usize = 32;

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct LineStats {
    /// 調べた色(None は全色)
    pub color: Option<Color>,
    pub doubles: Doubles,
    pub jaggies: Jaggies,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Doubles {
    /// L字の角の画素数
    pub candidates: u64,
    /// 連なりの数(長さ1を含む)
    pub chains: u64,
    /// 最も長い連なりの画素数
    pub longest_chain: u64,
    /// 連なりの長さの分布。区間は固定(0件の区間も載せる)
    pub length_distribution: Vec<ChainBucket>,
    /// 長い順に上位5件
    pub top_chains: Vec<Chain>,
}

#[derive(Debug, Clone, Copy, Serialize, PartialEq)]
pub struct ChainBucket {
    pub min_length: u64,
    /// None は上限なし
    pub max_length: Option<u64>,
    pub chains: u64,
    pub pixels: u64,
}

#[derive(Debug, Clone, Copy, Serialize, PartialEq)]
pub struct Chain {
    pub color: Color,
    pub length: u64,
    pub bbox: BBox,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Jaggies {
    /// 規則性を調べた段の並びの数
    pub staircases: u64,
    /// そのうち乱れのあった並びの数
    pub uneven_staircases: u64,
    /// 前後より長い、または短い段の数
    pub uneven_steps: u64,
    /// 乱れの多い順に上位5件
    pub top_staircases: Vec<Staircase>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum StepAxis {
    Horizontal,
    Vertical,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Staircase {
    pub color: Color,
    /// 段の向き(緩い線は horizontal、急な線は vertical)
    pub axis: StepAxis,
    pub uneven_steps: u64,
    /// 評価した段(両端を除く)の数
    pub step_count: u64,
    /// 段の長さ。32段を超える並びでは、最初の乱れの直前から32段だけを載せる。horizontal は上から下、vertical は左から右の順
    pub steps: Vec<u32>,
    pub bbox: BBox,
}

const BUCKETS: [(u64, Option<u64>); 5] = [
    (1, Some(1)),
    (2, Some(2)),
    (3, Some(7)),
    (8, Some(15)),
    (16, None),
];

/// `color` を指定するとその色の線だけを調べる。bbox はバッファ相対座標。
pub fn line_stats(pixels: &[Color], width: u32, color: Option<Color>) -> LineStats {
    let w = width as usize;
    let h = pixels.len().checked_div(w).unwrap_or(0);
    let thin = thin_pixels(pixels, w, h, color);
    let mut staircases = trace_staircases(pixels, &thin, w, h, StepAxis::Horizontal);
    // 45度の並びは両方向で見つかるので、垂直側では長さ1だけの並びを捨てる
    staircases.extend(
        trace_staircases(pixels, &thin, w, h, StepAxis::Vertical)
            .into_iter()
            .filter(|s| s.steps.iter().any(|&n| n > 1)),
    );
    let total = staircases.len() as u64;
    staircases.retain(|s| s.uneven_steps > 0);
    let jaggies = Jaggies {
        staircases: total,
        uneven_staircases: staircases.len() as u64,
        uneven_steps: staircases.iter().map(|s| s.uneven_steps).sum(),
        top_staircases: {
            // 安定ソートなので同数なら走査順
            staircases.sort_by_key(|s| std::cmp::Reverse(s.uneven_steps));
            staircases.truncate(TOP);
            staircases.iter_mut().for_each(|s| clip_steps(&mut s.steps));
            staircases
        },
    };
    LineStats {
        color,
        doubles: doubles(pixels, &thin, w, h),
        jaggies,
    }
}

/// 線とみなす画素(不透明・対象の色・同色の 2x2 に含まれない)。
fn thin_pixels(pixels: &[Color], w: usize, h: usize, color: Option<Color>) -> Vec<bool> {
    let mut thin: Vec<bool> = pixels
        .iter()
        .map(|c| !c.is_transparent() && color.is_none_or(|t| t == *c))
        .collect();
    for y in 1..h {
        for x in 1..w {
            let i = y * w + x;
            let block = [i, i - 1, i - w, i - w - 1];
            if block.iter().all(|&j| pixels[j] == pixels[i]) {
                block.iter().for_each(|&j| thin[j] = false);
            }
        }
    }
    thin
}

fn doubles(pixels: &[Color], thin: &[bool], w: usize, h: usize) -> Doubles {
    let neighbors = |i: usize| {
        let (x, y) = (i % w, i / w);
        // 左, 右, 上, 下
        [
            (x > 0).then(|| i - 1),
            (x + 1 < w).then(|| i + 1),
            (y > 0).then(|| i - w),
            (y + 1 < h).then(|| i + w),
        ]
    };
    let candidate: Vec<bool> = (0..pixels.len())
        .map(|i| {
            thin[i] && {
                let [l, r, u, d] = neighbors(i).map(|n| n.is_some_and(|j| pixels[j] == pixels[i]));
                l != r && u != d
            }
        })
        .collect();

    let mut visited = vec![false; pixels.len()];
    let mut chains = Vec::new();
    for start in 0..pixels.len() {
        if !candidate[start] || visited[start] {
            continue;
        }
        visited[start] = true;
        let mut stack = vec![start];
        let mut points = Vec::new();
        while let Some(i) = stack.pop() {
            points.push((i % w, i / w));
            for j in neighbors(i).into_iter().flatten() {
                if candidate[j] && !visited[j] && pixels[j] == pixels[i] {
                    visited[j] = true;
                    stack.push(j);
                }
            }
        }
        chains.push(Chain {
            color: pixels[start],
            length: points.len() as u64,
            bbox: bbox_of(&points),
        });
    }
    chains.sort_by_key(|c| std::cmp::Reverse(c.length));
    Doubles {
        candidates: chains.iter().map(|c| c.length).sum(),
        chains: chains.len() as u64,
        longest_chain: chains.first().map_or(0, |c| c.length),
        length_distribution: BUCKETS
            .iter()
            .map(|&(min_length, max_length)| {
                let range = min_length..=max_length.unwrap_or(u64::MAX);
                let hits = chains.iter().filter(|c| range.contains(&c.length));
                ChainBucket {
                    min_length,
                    max_length,
                    chains: hits.clone().count() as u64,
                    pixels: hits.map(|c| c.length).sum(),
                }
            })
            .collect(),
        top_chains: chains.into_iter().take(TOP).collect(),
    }
}

/// 段1つ。`start..=end` は段の伸びる方向、`row` はそれに直交する方向の座標。
struct Run {
    start: usize,
    end: usize,
    row: usize,
    color: Color,
}

fn trace_staircases(
    pixels: &[Color],
    thin: &[bool],
    w: usize,
    h: usize,
    axis: StepAxis,
) -> Vec<Staircase> {
    // 垂直な段は、縦横を入れ替えて水平な段として扱う
    let (len, rows) = match axis {
        StepAxis::Horizontal => (w, h),
        StepAxis::Vertical => (h, w),
    };
    let point = |along: usize, row: usize| match axis {
        StepAxis::Horizontal => (along, row),
        StepAxis::Vertical => (row, along),
    };
    let index = |along: usize, row: usize| {
        let (x, y) = point(along, row);
        y * w + x
    };

    let mut runs: Vec<Run> = Vec::new();
    for row in 0..rows {
        let mut start = 0;
        while start < len {
            let color = pixels[index(start, row)];
            let mut end = start;
            while end + 1 < len && pixels[index(end + 1, row)] == color {
                end += 1;
            }
            // 途中で面に入る段は線ではない
            if (start..=end).all(|a| thin[index(a, row)]) {
                runs.push(Run {
                    start,
                    end,
                    row,
                    color,
                });
            }
            start = end + 1;
        }
    }

    let mut found = Vec::new();
    for forward in [true, false] {
        // 進む向きに見た手前側の端 → 段
        let near = |r: &Run| if forward { r.start } else { r.end };
        let far = |r: &Run| if forward { r.end } else { r.start };
        let by_near: HashMap<(usize, usize), usize> = runs
            .iter()
            .enumerate()
            .map(|(i, r)| ((r.row, near(r)), i))
            .collect();
        let next: Vec<Option<usize>> = runs
            .iter()
            .map(|r| {
                let diagonal = if forward {
                    Some(far(r) + 1)
                } else {
                    far(r).checked_sub(1)
                };
                let linked = |at: usize| {
                    by_near
                        .get(&(r.row + 1, at))
                        .copied()
                        .filter(|&j| runs[j].color == r.color)
                };
                diagonal.and_then(linked).or_else(|| {
                    // 角が埋まったつながり。長さ1どうしは直交方向の直線なので段ではない
                    linked(far(r)).filter(|&j| r.end > r.start && runs[j].end > runs[j].start)
                })
            })
            .collect();
        let mut has_previous = vec![false; runs.len()];
        for &j in next.iter().flatten() {
            has_previous[j] = true;
        }
        for first in (0..runs.len()).filter(|&i| !has_previous[i]) {
            let seq: Vec<&Run> = std::iter::successors(Some(first), |&i| next[i])
                .map(|i| &runs[i])
                .collect();
            if seq.len() < MIN_STEPS + 2 {
                continue;
            }
            let steps: Vec<u32> = seq[1..]
                .windows(2)
                .map(|p| near(p[0]).abs_diff(near(p[1])) as u32)
                .collect();
            let points: Vec<_> = seq
                .iter()
                .flat_map(|r| [point(r.start, r.row), point(r.end, r.row)])
                .collect();
            found.push(Staircase {
                color: seq[0].color,
                axis,
                uneven_steps: uneven_steps(&steps),
                step_count: steps.len() as u64,
                steps,
                bbox: bbox_of(&points),
            });
        }
    }
    found
}

/// 同じ長さの続きを1つにまとめ、前後の両方より長い、または短いものを数える。
fn uneven_steps(steps: &[u32]) -> u64 {
    let mut levels = steps.to_vec();
    levels.dedup();
    levels
        .windows(3)
        .filter(|l| (l[1] > l[0]) == (l[1] > l[2]))
        .count() as u64
}

/// 最初の乱れとその直前の段が残るように、載せる段を絞る。
fn clip_steps(steps: &mut Vec<u32>) {
    if steps.len() <= MAX_LISTED_STEPS {
        return;
    }
    let first_uneven = (1..=steps.len())
        .find(|&n| uneven_steps(&steps[..n]) > 0)
        .unwrap_or(0);
    // first_uneven は乱れの次の段までの数。乱れの段が続いていれば、その先頭の1つ前まで戻る
    let mut start = first_uneven.saturating_sub(2);
    while start > 0 && steps[start] == steps[first_uneven - 2] {
        start -= 1;
    }
    steps.drain(..start);
    steps.truncate(MAX_LISTED_STEPS);
}

fn bbox_of(points: &[(usize, usize)]) -> BBox {
    let range = |values: &mut dyn Iterator<Item = usize>| {
        values.fold((usize::MAX, 0), |(lo, hi), v| (lo.min(v), hi.max(v)))
    };
    let (x0, x1) = range(&mut points.iter().map(|p| p.0));
    let (y0, y1) = range(&mut points.iter().map(|p| p.1));
    BBox {
        x: x0 as u32,
        y: y0 as u32,
        width: (x1 - x0 + 1) as u32,
        height: (y1 - y0 + 1) as u32,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const W: usize = 48;

    /// 長さ `steps` の段を右下へ並べる。`filled` なら角を埋めて上下左右でつなぐ。
    fn stairs(
        steps: &[usize],
        filled: bool,
        transform: impl Fn(usize, usize) -> usize,
    ) -> LineStats {
        let mut px = vec![Color::TRANSPARENT; W * W];
        let mut x = 2;
        for (row, n) in steps.iter().enumerate() {
            for dx in 0..n + (filled && row + 1 < steps.len()) as usize {
                px[transform(x + dx, row + 2)] = Color::rgb(0, 0, 0);
            }
            x += n;
        }
        line_stats(&px, W as u32, None)
    }

    #[test]
    fn jaggies_are_orientation_and_corner_independent() {
        // (段の長さ, 乱れの数)。両端の段は評価に入らない
        let cases: [(&[usize], u64); 7] = [
            (&[2, 2, 2, 2, 2, 2], 0),       // 規則的な直線
            (&[1, 1, 1, 1, 1, 1], 0),       // 45度
            (&[7, 5, 4, 3, 2, 2, 1, 1], 0), // 曲線
            (&[2, 4, 4, 4, 2], 0),          // 端は途中で切れた長さかもしれない
            (&[3, 3, 2, 3, 2, 3, 3], 3),
            (&[2, 2, 2, 5, 5, 2, 2, 2], 1), // 続く段は1つに数える
            (&[4, 4, 1, 4, 4], 1),
        ];
        let transforms: [fn(usize, usize) -> usize; 4] = [
            |x, y| y * W + x,
            |x, y| y * W + (W - 1 - x),
            |x, y| x * W + y,
            |x, y| (W - 1 - x) * W + y,
        ];
        for (steps, want) in cases {
            for (t, transform) in transforms.iter().enumerate() {
                for filled in [false, true] {
                    let s = stairs(steps, filled, transform);
                    let label = format!("{steps:?} transform {t} filled {filled}: {s:?}");
                    assert_eq!(s.jaggies.staircases, 1, "{label}");
                    assert_eq!(s.jaggies.uneven_steps, want, "{label}");
                    // 斜めにつながる線には余分な角がなく、埋めた線は段差ごとに2つ
                    // (末尾の段が長さ1なら、そこは線の端なので角にならない)
                    let joints = 2 * (steps.len() as u64 - 1) - (steps.last() == Some(&1)) as u64;
                    let corners = if filled { joints } else { 0 };
                    assert_eq!(s.doubles.candidates, corners, "{label}");
                }
            }
        }
    }
}
