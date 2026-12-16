//! 散布(issue #19): シード固定の乱数と配置点の選び方。
//!
//! 同じ引数で同じ絵になることを保証するため、乱数は外部クレートに頼らず固定する。
//! 生成法や引く順番を変えると、既存のログのリプレイ結果が変わる。

use std::collections::HashMap;

/// SplitMix64。
pub struct Rng(u64);

impl Rng {
    pub fn new(seed: u64) -> Self {
        Rng(seed)
    }

    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    /// 0 以上 n 未満(n > 0)。
    pub fn below(&mut self, n: usize) -> usize {
        ((self.next() as u128 * n as u128) >> 64) as usize
    }
}

/// 1点あたりの置き直しの上限。超えたら「もう空きがない」とみなして打ち切る。
const MAX_TRIES: usize = 200;

/// `candidates` から最大 `count` 点を選ぶ。点どうしは `spacing` 画素以上離す(0 なら重複も許す)。
/// 空きが見つからなくなったら、そこまでの点を返す。
pub fn pick_points(
    candidates: &[(u32, u32)],
    count: usize,
    spacing: u32,
    rng: &mut Rng,
) -> Vec<(u32, u32)> {
    let mut points = Vec::new();
    if candidates.is_empty() {
        return points;
    }
    // 一辺 spacing の升目に分け、周囲9升だけを調べる
    let cell = |v: u32| v / spacing.max(1);
    let mut cells: HashMap<(u32, u32), Vec<(u32, u32)>> = HashMap::new();
    let limit = spacing as u64 * spacing as u64;
    while points.len() < count {
        let free = (0..MAX_TRIES).find_map(|_| {
            let (x, y) = candidates[rng.below(candidates.len())];
            let (cx, cy) = (cell(x), cell(y));
            let crowded = spacing > 0
                && (cy.saturating_sub(1)..=cy + 1)
                    .flat_map(|gy| (cx.saturating_sub(1)..=cx + 1).map(move |gx| (gx, gy)))
                    .filter_map(|key| cells.get(&key))
                    .flatten()
                    .any(|&(px, py)| {
                        let (dx, dy) = (x.abs_diff(px) as u64, y.abs_diff(py) as u64);
                        dx * dx + dy * dy < limit
                    });
            (!crowded).then_some((x, y))
        });
        let Some((x, y)) = free else { break };
        if spacing > 0 {
            cells.entry((cell(x), cell(y))).or_default().push((x, y));
        }
        points.push((x, y));
    }
    points
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn points_keep_spacing_and_fill_the_area_evenly() {
        let area: Vec<(u32, u32)> = (0..64 * 64).map(|i| (i % 64, i / 64)).collect();
        let points = pick_points(&area, usize::MAX, 5, &mut Rng::new(7));
        // 一辺5の正方格子なら約169点。空きを残さず、詰め込みすぎもしない
        assert!((100..=200).contains(&points.len()), "{}", points.len());
        for (i, a) in points.iter().enumerate() {
            for b in &points[i + 1..] {
                let (dx, dy) = (a.0.abs_diff(b.0), a.1.abs_diff(b.1));
                assert!(dx * dx + dy * dy >= 25, "{a:?} {b:?}");
            }
        }
        // 間隔なしなら指定数をすべて置き、四分割のどこにも偏らない
        let points = pick_points(&area, 4000, 0, &mut Rng::new(7));
        assert_eq!(points.len(), 4000);
        for q in 0..4 {
            let n = points
                .iter()
                .filter(|p| (p.0 / 32 + p.1 / 32 * 2) == q)
                .count();
            assert!((900..=1100).contains(&n), "quadrant {q}: {n}");
        }
    }
}
