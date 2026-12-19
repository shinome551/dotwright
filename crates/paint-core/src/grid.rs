//! grid付きpreview: ピクセル境界線と座標ラベルを焼き込んだ拡大画像を生成する。
//!
//! レイアウト(spec §9.3):
//! * 各ピクセルを scale×scale のセルとして描き、セル間と外周に1pxのグリッド線を挿入する
//!   (セル自体の色情報は欠けない)。
//! * 上端・左端に余白を設け、座標ラベル(数字)を焼き込む。ラベルはセル左上に揃え、
//!   隣と重ならない最小の2冪間隔で間引く。ラベル位置のグリッド線と外周は濃色にする。

use crate::color::Color;
use crate::error::{PaintError, Result};
use crate::project::Project;
use crate::render;

/// grid preview の既定スケールの下限(セルとラベルが視認できる大きさを保証する)。
pub const GRID_MIN_DEFAULT_SCALE: u32 = 8;

const MARGIN_BG: Color = Color::rgb(255, 255, 255);
const LABEL_FG: Color = Color::rgb(32, 32, 32);
const LINE_MINOR: Color = Color::rgb(200, 200, 200);
const LINE_MAJOR: Color = Color::rgb(96, 96, 96);

/// 3x5 ビットマップ数字フォント。各要素は上から5行、下位3bitが右端(MSB側が左)。
const DIGIT_W: u32 = 3;
const DIGIT_H: u32 = 5;
#[rustfmt::skip]
const DIGITS: [[u8; 5]; 10] = [
    [0b111, 0b101, 0b101, 0b101, 0b111], // 0
    [0b010, 0b110, 0b010, 0b010, 0b111], // 1
    [0b111, 0b001, 0b111, 0b100, 0b111], // 2
    [0b111, 0b001, 0b111, 0b001, 0b111], // 3
    [0b101, 0b101, 0b111, 0b001, 0b001], // 4
    [0b111, 0b100, 0b111, 0b001, 0b111], // 5
    [0b111, 0b100, 0b111, 0b101, 0b111], // 6
    [0b111, 0b001, 0b010, 0b010, 0b010], // 7
    [0b111, 0b101, 0b111, 0b101, 0b111], // 8
    [0b111, 0b101, 0b111, 0b001, 0b111], // 9
];

/// グリッド・ラベル込みの出力レイアウト。
/// region切り抜き時も座標ラベルはキャンバス絶対座標を表示する。
struct Layout {
    scale: u32,
    /// セル1個+グリッド線1本ぶんの周期
    pitch: u32,
    margin_left: u32,
    margin_top: u32,
    /// 座標ラベル(=濃色グリッド線)の間隔。絶対座標の倍数位置に付く。
    label_step: u32,
    out_w: u32,
    out_h: u32,
}

impl Layout {
    fn new(width: u32, height: u32, scale: u32, origin_x: u32, origin_y: u32) -> Self {
        let pitch = scale + 1;
        // ラベルが隣と重ならない最小の2冪間隔。横は最大座標の桁幅+余白、縦はフォント高+余白。
        let max_coord =
            (origin_x + width.saturating_sub(1)).max(origin_y + height.saturating_sub(1));
        let needed = text_width(max_coord).max(DIGIT_H) + 2;
        let mut label_step = 1u32;
        while label_step * pitch < needed {
            label_step *= 2;
        }
        let (margin_left, margin_top) = margins_at(height, origin_y);
        Layout {
            scale,
            pitch,
            margin_left,
            margin_top,
            label_step,
            out_w: margin_left + width * pitch + 1,
            out_h: margin_top + height * pitch + 1,
        }
    }
}

fn margins_at(height: u32, origin_y: u32) -> (u32, u32) {
    (
        text_width(origin_y + height.saturating_sub(1)) + 4,
        DIGIT_H + 2,
    )
}

/// グリッド表示の左・上の余白。セル (cx, cy) の左上は 余白 + 1 + c * (scale + 1)。
pub fn margins(view: &render::View) -> (u32, u32) {
    margins_at(view.height, view.y)
}

/// 数字 `n` の描画幅(3px/桁 + 桁間1px)。
fn text_width(n: u32) -> u32 {
    let digits = if n == 0 { 1 } else { n.ilog10() + 1 };
    digits * (DIGIT_W + 1) - 1
}

/// grid preview の既定スケール: 通常previewの既定と GRID_MIN_DEFAULT_SCALE の大きい方。
/// 出力長辺が上限を超える場合は収まる最大値まで下げる(最低1)。
pub fn default_grid_scale(width: u32, height: u32) -> u32 {
    default_grid_scale_at(width, height, 0, 0)
}

fn default_grid_scale_at(width: u32, height: u32, ox: u32, oy: u32) -> u32 {
    let mut scale = render::default_preview_scale(width, height).max(GRID_MIN_DEFAULT_SCALE);
    while scale > 1 && !fits_limit(width, height, scale, ox, oy) {
        scale -= 1;
    }
    scale
}

fn fits_limit(width: u32, height: u32, scale: u32, ox: u32, oy: u32) -> bool {
    let l = Layout::new(width, height, scale, ox, oy);
    l.out_w.max(l.out_h) as u64 <= render::MAX_OUTPUT_LONG_EDGE
}

/// 合成結果からグリッド・座標ラベル込みのプレビュー画像を生成する。
/// `region` 指定時は名前付きregionの矩形に切り抜き、ラベルは絶対座標を表示する。
/// scale 省略時は `default_grid_scale`。返り値は (pixels, out_w, out_h, scale)。
pub fn grid_preview(
    project: &Project,
    scale: Option<u32>,
    region: Option<&str>,
) -> Result<(Vec<Color>, u32, u32, u32)> {
    grid_view(
        &render::View::new(project, render::composite(project), region)?,
        scale,
    )
}

/// 表示対象にグリッド・座標ラベルを焼き込む。返り値は (pixels, out_w, out_h, scale)。
pub fn grid_view(view: &render::View, scale: Option<u32>) -> Result<(Vec<Color>, u32, u32, u32)> {
    let (w, h, ox, oy) = (view.width, view.height, view.x, view.y);
    let scale = match scale {
        Some(0) => return Err(PaintError::invalid_argument("scale must be >= 1")),
        Some(s) => {
            // 先に scale 単体で上限判定し、Layout 計算での u32 オーバーフローを防ぐ
            if s as u64 > render::MAX_OUTPUT_LONG_EDGE || !fits_limit(w, h, s, ox, oy) {
                return Err(PaintError::invalid_argument(format!(
                    "grid preview at scale {s} exceeds output long edge limit {}px",
                    render::MAX_OUTPUT_LONG_EDGE
                )));
            }
            s
        }
        None => default_grid_scale_at(w, h, ox, oy),
    };
    let layout = Layout::new(w, h, scale, ox, oy);
    let pixels = draw_grid(view, &layout);
    Ok((pixels, layout.out_w, layout.out_h, scale))
}

fn draw_grid(view: &render::View, l: &Layout) -> Vec<Color> {
    let (src, width, height) = (&view.pixels, view.width, view.height);
    let (ow, oh) = (l.out_w as usize, l.out_h as usize);
    let mut out = vec![MARGIN_BG; ow * oh];

    // グリッド線(縦横)。ラベル間隔の絶対座標と外周は濃色。
    let labeled = |coord: u32| coord.is_multiple_of(l.label_step);
    for i in 0..=width {
        let x = (l.margin_left + i * l.pitch) as usize;
        let color = if i == 0 || i == width || labeled(view.column_coord(i)) {
            LINE_MAJOR
        } else {
            LINE_MINOR
        };
        for y in l.margin_top as usize..oh {
            out[y * ow + x] = color;
        }
    }
    for j in 0..=height {
        let y = (l.margin_top + j * l.pitch) as usize;
        let color = if j == 0 || j == height || labeled(view.row_coord(j)) {
            LINE_MAJOR
        } else {
            LINE_MINOR
        };
        for x in l.margin_left as usize..ow {
            out[y * ow + x] = color;
        }
    }

    // セル本体(元ピクセルの色をそのまま拡大。透明も保持する)
    for cy in 0..height {
        for cx in 0..width {
            let color = src[(cy * width + cx) as usize];
            let ox = (l.margin_left + 1 + cx * l.pitch) as usize;
            let oy = (l.margin_top + 1 + cy * l.pitch) as usize;
            for dy in 0..l.scale as usize {
                out[(oy + dy) * ow + ox..(oy + dy) * ow + ox + l.scale as usize].fill(color);
            }
        }
    }

    // 座標ラベル: x は上余白、y は左余白。いずれもセル左上端に揃え、絶対座標を表示する
    // (反転表示でも元の座標)。右端で桁が切れて別の数に見えないよう、はみ出す分は左へ寄せる。
    for cx in (0..width).filter(|cx| labeled(view.column_coord(*cx))) {
        let n = view.column_coord(cx);
        let x = l.margin_left + 1 + cx * l.pitch;
        draw_number(
            &mut out,
            l.out_w,
            l.out_h,
            x.min(l.out_w.saturating_sub(text_width(n))),
            1,
            n,
        );
    }
    for cy in (0..height).filter(|cy| labeled(view.row_coord(*cy))) {
        let n = view.row_coord(cy);
        let ty = l.margin_top + 1 + cy * l.pitch;
        // 左余白内で右寄せ(グリッド線から2px空ける)
        let tx = l.margin_left - 2 - text_width(n);
        draw_number(&mut out, l.out_w, l.out_h, tx, ty, n);
    }
    out
}

/// 数字 `n` を左上 (x, y) から描く。画像外にはみ出す部分は描かない。
fn draw_number(out: &mut [Color], ow: u32, oh: u32, x: u32, y: u32, n: u32) {
    let digits: Vec<u8> = {
        let mut v = Vec::new();
        let mut m = n;
        loop {
            v.push((m % 10) as u8);
            m /= 10;
            if m == 0 {
                break;
            }
        }
        v.reverse();
        v
    };
    for (i, d) in digits.iter().enumerate() {
        let dx0 = x + i as u32 * (DIGIT_W + 1);
        for (row, bits) in DIGITS[*d as usize].iter().enumerate() {
            for col in 0..DIGIT_W {
                if bits & (1 << (DIGIT_W - 1 - col)) != 0 {
                    let (px, py) = (dx0 + col, y + row as u32);
                    if px < ow && py < oh {
                        out[(py * ow + px) as usize] = LABEL_FG;
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const R: Color = Color::rgb(255, 0, 0);
    const T: Color = Color::TRANSPARENT;

    fn at(pixels: &[Color], ow: u32, x: u32, y: u32) -> Color {
        pixels[(y * ow + x) as usize]
    }

    #[test]
    fn layout_dimensions() {
        // 3x2, scale=8: 左余白 = 1桁(3px)+4 = 7, 上余白 = 7
        let (_, w, h, scale) = grid_preview_of(3, 2, Some(8));
        assert_eq!(scale, 8);
        assert_eq!(w, 7 + 3 * 9 + 1); // 35
        assert_eq!(h, 7 + 2 * 9 + 1); // 26
    }

    fn grid_preview_of(w: u32, h: u32, scale: Option<u32>) -> (Vec<Color>, u32, u32, u32) {
        let p = Project::new(w, h, None).unwrap();
        grid_preview(&p, scale, None).unwrap()
    }

    #[test]
    fn grid_lines_and_cells() {
        let mut p = Project::new(3, 2, None).unwrap();
        p.layers[0].pixels = vec![R, T, R, T, R, T];
        let (px, ow, _, _) = grid_preview(&p, Some(8), None).unwrap();
        let (ml, mt) = (7u32, 7u32);
        // 外周・ラベル位置のグリッド線は濃色
        assert_eq!(at(&px, ow, ml, mt), LINE_MAJOR);
        // 3x2 scale8: pitch=9, needed=max(3,5)+2=7 → label_step=1 → 全線が濃色
        assert_eq!(at(&px, ow, ml + 9, mt), LINE_MAJOR);
        // セル(0,0)=R がグリッド線の内側から scale 幅で並ぶ
        assert_eq!(at(&px, ow, ml + 1, mt + 1), R);
        assert_eq!(at(&px, ow, ml + 8, mt + 8), R);
        // セル(1,0) は透明のまま保持
        assert_eq!(at(&px, ow, ml + 1 + 9, mt + 1), T);
        // 余白は白
        assert_eq!(at(&px, ow, 0, 0), MARGIN_BG);
    }

    #[test]
    fn labels_are_drawn() {
        let (px, ow, _, _) = grid_preview_of(3, 2, Some(8));
        // x=0 ラベル: '0' の左上ドットが (margin_left+1, 1)
        assert_eq!(at(&px, ow, 7 + 1, 1), LABEL_FG);
        // y=0 ラベル: 右寄せで (margin_left-2-3, margin_top+1) が '0' の左上
        assert_eq!(at(&px, ow, 7 - 2 - 3, 7 + 1), LABEL_FG);
    }

    #[test]
    fn label_step_widens_for_multi_digit_coords() {
        // 32x32, scale=8: pitch=9, 最大座標31は2桁 → needed=7+2=9 → step=1
        let p = Project::new(32, 32, None).unwrap();
        let l = Layout::new(p.width, p.height, 8, 0, 0);
        assert_eq!(l.label_step, 1);
        // scale=2: pitch=3, needed=9 → step=4
        let l = Layout::new(p.width, p.height, 2, 0, 0);
        assert_eq!(l.label_step, 4);
    }

    #[test]
    fn default_scale_has_floor_and_limit_clamp() {
        assert_eq!(default_grid_scale(32, 32), 8);
        assert_eq!(default_grid_scale(300, 300), 8); // 通常previewなら1だが下限8
                                                     // 4000px: 8倍では上限超過 → 収まる最大値まで下がる
        let s = default_grid_scale(4000, 4000);
        assert!((1..8).contains(&s), "got {s}");
        assert!(fits_limit(4000, 4000, s, 0, 0));
        assert!(!fits_limit(4000, 4000, s + 1, 0, 0));
    }

    #[test]
    fn invalid_scales_rejected() {
        let p = Project::new(32, 32, None).unwrap();
        assert_eq!(
            grid_preview(&p, Some(0), None).unwrap_err().code(),
            "INVALID_ARGUMENT"
        );
        assert_eq!(
            grid_preview(&p, Some(100_000), None).unwrap_err().code(),
            "INVALID_ARGUMENT"
        );
    }

    #[test]
    fn region_crop_uses_absolute_labels() {
        let mut p = Project::new(32, 32, None).unwrap();
        p.layers[0].pixels[10 * 32 + 20] = R; // (20,10)
        p.region_define("head", 20, 10, 2, 3).unwrap();
        let (px, ow, oh, scale) = grid_preview(&p, Some(8), Some("head")).unwrap();
        assert_eq!(scale, 8);
        // 左余白 = text_width(10+3-1=12)+4 = 7+4 = 11、上余白 = 7
        let (ml, mt) = (11u32, 7u32);
        assert_eq!(ow, ml + 2 * 9 + 1);
        assert_eq!(oh, mt + 3 * 9 + 1);
        // セル(0,0) は元画像の (20,10)=R
        assert_eq!(at(&px, ow, ml + 1, mt + 1), R);
        // x=20 ラベル: '2' の左上ドットが (margin_left+1, 1)
        assert_eq!(at(&px, ow, ml + 1, 1), LABEL_FG);
        // 未登録名はエラー
        assert_eq!(
            grid_preview(&p, None, Some("nope")).unwrap_err().code(),
            "UNKNOWN_REGION"
        );
    }

    #[test]
    fn text_width_by_digits() {
        assert_eq!(text_width(0), 3);
        assert_eq!(text_width(9), 3);
        assert_eq!(text_width(10), 7);
        assert_eq!(text_width(100), 11);
    }
}
