//! 細かさの指標: 周波数帯域比と色面クラスタ統計(issue #12 項目4)。
//!
//! 帯域比の定義(値の互換性のため変えないこと。変える場合は docs/design.md §3.4 も更新する):
//! * 対象は BT.601 輝度(0〜255、丸めない)。キャンバスの等倍の画素で測る。
//! * 標準偏差 σ=1, 2, 4 画素のガウスぼかし G1, G2, G4 を元画像からそれぞれ作り、
//!   超高 = 元 − G1、高 = G1 − G2、中 = G2 − G4、低 = G4 − (G4 の平均) に分ける。
//!   ガウスの応答が半分になる周期は約 5.34σ なので、境界は約 5.3 / 10.7 / 21.3 画素周期。
//! * ぼかし・平均は alpha を重みとする正規化畳み込み。透明画素と分析範囲外は計算に入らないため、
//!   シルエットの段差は帯域に混ざらず、窓関数も要らない。ぼかしの半径は 3σ で打ち切る。
//! * 各帯域のエネルギーは alpha 加重の二乗平均。比は4帯域の合計に対する割合。

use serde::Serialize;

use crate::color::Color;
use crate::render;

/// 4帯域の境界を作るぼかしの標準偏差(画素)。
const SIGMAS: [f64; 3] = [1.0, 2.0, 4.0];

/// これ未満の合計エネルギー(輝度²)は丸め誤差とみなし、平坦な絵として比を出さない。
const FLAT_ENERGY: f64 = 1e-6;

#[derive(Debug, Clone, Copy, Serialize, PartialEq)]
pub struct Band {
    /// 4帯域の合計エネルギーに対する割合(合計1)。平坦な絵では None
    pub ratio: Option<f64>,
    /// その帯域の振れ幅(輝度 0〜255 の二乗平均平方根)
    pub rms: f64,
}

#[derive(Debug, Clone, Copy, Serialize, PartialEq)]
pub struct FrequencyBands {
    /// 約21画素周期より長い(大きな明暗の塊)
    pub low: Band,
    /// 約11〜21画素周期
    pub mid: Band,
    /// 約5〜11画素周期
    pub high: Band,
    /// 約5画素周期より短い(ドット単位のディテールやノイズ)
    pub ultra_high: Band,
}

/// 周波数帯域比。すべて透明なら None。
pub fn frequency_bands(pixels: &[Color], w: u32, h: u32) -> Option<FrequencyBands> {
    let weight: f64 = pixels.iter().map(|c| c.a as f64).sum();
    if weight == 0.0 {
        return None;
    }
    let luma = |c: &Color| c.r as f64 * 0.299 + c.g as f64 * 0.587 + c.b as f64 * 0.114;
    let src: Vec<[f64; 2]> = pixels
        .iter()
        .map(|c| [luma(c) * c.a as f64, c.a as f64])
        .collect();
    let mean_square = |f: &dyn Fn(usize) -> f64| {
        let sum: f64 = pixels
            .iter()
            .enumerate()
            .filter(|(_, c)| c.a > 0)
            .map(|(i, c)| f(i).powi(2) * c.a as f64)
            .sum();
        sum / weight
    };
    // 細かい側から順に「一段弱いぼかし − 一段強いぼかし」のエネルギーを取る
    let mut finer: Vec<f64> = pixels.iter().map(luma).collect();
    let mut energy = [0.0; 4];
    for (e, sigma) in energy.iter_mut().zip(SIGMAS) {
        let blurred: Vec<f64> = render::gaussian(&src, w, h, sigma)
            .into_iter()
            .map(|[l, a]| if a > 0.0 { l / a } else { 0.0 })
            .collect();
        *e = mean_square(&|i| finer[i] - blurred[i]);
        finer = blurred;
    }
    let mean = finer
        .iter()
        .zip(pixels)
        .map(|(l, c)| l * c.a as f64)
        .sum::<f64>()
        / weight;
    energy[3] = mean_square(&|i| finer[i] - mean);

    let total: f64 = energy.iter().sum();
    let [ultra_high, high, mid, low] = energy.map(|e| Band {
        ratio: (total >= FLAT_ENERGY).then(|| e / total),
        rms: e.sqrt(),
    });
    Some(FrequencyBands {
        low,
        mid,
        high,
        ultra_high,
    })
}

/// 塊の大きさの区間ごとの集計。
#[derive(Debug, Clone, Copy, Serialize, PartialEq)]
pub struct ClusterBucket {
    pub min_size: u64,
    /// None は上限なし
    pub max_size: Option<u64>,
    pub clusters: u64,
    pub pixels: u64,
}

/// 色面クラスタ(同色4連結の塊)の統計。総数は `dominant_region_count`。
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct ClusterStats {
    /// 周囲8画素に同じ色がない不透明画素の数(1px 幅の斜め線は含まない)
    pub isolated_pixels: u64,
    /// 塊の大きさ(画素数)の中央値。塊が偶数個なら小さい方。塊がなければ None
    pub median_size: Option<u64>,
    /// 大きさの分布。区間は固定(0件の区間も載せる)
    pub size_distribution: Vec<ClusterBucket>,
}

const BUCKETS: [(u64, Option<u64>); 6] = [
    (1, Some(1)),
    (2, Some(4)),
    (5, Some(16)),
    (17, Some(64)),
    (65, Some(256)),
    (257, None),
];

/// `sizes` は全クラスタの画素数の降順。
pub fn cluster_stats(pixels: &[Color], width: u32, sizes: &[u64]) -> ClusterStats {
    ClusterStats {
        isolated_pixels: isolated_pixels(pixels, width as usize),
        median_size: sizes.get(sizes.len() / 2).copied(),
        size_distribution: BUCKETS
            .iter()
            .map(|&(min_size, max_size)| {
                let range = min_size..=max_size.unwrap_or(u64::MAX);
                let hits = sizes.iter().filter(|s| range.contains(s));
                ClusterBucket {
                    min_size,
                    max_size,
                    clusters: hits.clone().count() as u64,
                    pixels: hits.sum(),
                }
            })
            .collect(),
    }
}

fn isolated_pixels(pixels: &[Color], w: usize) -> u64 {
    let h = pixels.len().checked_div(w).unwrap_or(0);
    let mut n = 0;
    for y in 0..h {
        for x in 0..w {
            let c = pixels[y * w + x];
            let same = || {
                (y.saturating_sub(1)..(y + 2).min(h))
                    .flat_map(|ny| (x.saturating_sub(1)..(x + 2).min(w)).map(move |nx| (nx, ny)))
                    .any(|(nx, ny)| (nx, ny) != (x, y) && pixels[ny * w + nx] == c)
            };
            if !c.is_transparent() && !same() {
                n += 1;
            }
        }
    }
    n
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 輝度が x 方向に周期 `period` の正弦波で変わる絵。
    fn wave(period: f64) -> Vec<Color> {
        (0..128 * 32)
            .map(|i| {
                let v = ((i % 128) as f64 / period * std::f64::consts::TAU).sin() * 100.0 + 128.0;
                let v = v.round() as u8;
                Color::rgb(v, v, v)
            })
            .collect()
    }

    #[test]
    fn each_band_dominates_at_its_documented_period() {
        let ratios = |period: f64| {
            let b = frequency_bands(&wave(period), 128, 32).unwrap();
            [b.ultra_high, b.high, b.mid, b.low].map(|b| b.ratio.unwrap())
        };
        for (period, band) in [(3.0, 0), (7.5, 1), (15.0, 2), (64.0, 3)] {
            let r = ratios(period);
            assert!((r.iter().sum::<f64>() - 1.0).abs() < 1e-9);
            let top = (0..4).max_by(|a, b| r[*a].total_cmp(&r[*b])).unwrap();
            assert_eq!(top, band, "period {period}: {r:?}");
        }
    }

    #[test]
    fn silhouette_and_transparent_colors_do_not_count_as_detail() {
        // 中央の円だけ不透明な単色。透明側の RGB が何であっても平坦とみなす
        let px: Vec<Color> = (0..32 * 32i32)
            .map(|i| {
                let (x, y) = (i % 32 - 16, i / 32 - 16);
                if x * x + y * y < 100 {
                    Color::rgb(200, 180, 40)
                } else {
                    Color::rgba(255, 255, 255, 0)
                }
            })
            .collect();
        let b = frequency_bands(&px, 32, 32).unwrap();
        for band in [b.low, b.mid, b.high, b.ultra_high] {
            assert_eq!(band.ratio, None);
            assert!(band.rms < 1e-6);
        }
        assert_eq!(frequency_bands(&[Color::TRANSPARENT; 4], 2, 2), None);
    }
}
