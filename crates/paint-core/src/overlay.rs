//! preview の出力画像にランドマークの印と補助線を重ねる(issue #28)。
//!
//! 拡大後の画像へ描くので、印の大きさは倍率に依らず、絵の画素を塗り替えない。
//! 絵の側は赤の + と実線、ガイドの側は青の x と破線(グレースケールの画面でも形で区別できる)。

use crate::color::Color;
use crate::font::{self, Font, TextStyle};
use crate::landmark::{Point, Side};

pub const CANVAS_MARK: Color = Color::rgb(255, 0, 0);
pub const GUIDE_MARK: Color = Color::rgb(0, 96, 255);
const HALO: Color = Color::rgb(255, 255, 255);

/// 印の中心から腕の先までの長さ(出力ピクセル)
const ARM: i64 = 4;
const DASH: i64 = 4;
const LABEL: TextStyle = TextStyle {
    font: Font::F5x7,
    scale: 1,
    spacing: 1,
};

/// キャンバス座標から出力画像の画素への対応。preview の変換と同じ順に適用する。
#[derive(Debug, Clone)]
pub struct Projection {
    /// 表示した矩形(キャンバス座標)
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
    /// 反転の前の縮小(1=なし)
    pub shrink: u32,
    pub flip_x: bool,
    pub flip_y: bool,
    /// 反転の後の縮小(1=なし)
    pub fit: u32,
    pub scale: u32,
    /// グリッド表示の左・上の余白(グリッドなしは None)
    pub margin: Option<(u32, u32)>,
}

impl Projection {
    pub fn visible(&self, (x, y): Point) -> bool {
        let inside =
            |v: f64, start: u32, size: u32| (0.0..size as f64).contains(&(v + 0.5 - start as f64));
        inside(x, self.x, self.width) && inside(y, self.y, self.height)
    }

    pub fn pixel(&self, (x, y): Point) -> Point {
        let axis = |v: f64, start: u32, size: u32, flip: bool, margin: Option<u32>| {
            let mut t = (v + 0.5 - start as f64) / self.shrink as f64;
            if flip {
                t = size.div_ceil(self.shrink) as f64 - t;
            }
            t /= self.fit as f64;
            let scale = self.scale as f64;
            match margin {
                // 各セルの手前にグリッド線が1本ある
                Some(m) => m as f64 + 1.0 + t.floor() * (scale + 1.0) + t.fract().abs() * scale,
                None => t * scale,
            }
        };
        (
            axis(x, self.x, self.width, self.flip_x, self.margin.map(|m| m.0)).floor(),
            axis(
                y,
                self.y,
                self.height,
                self.flip_y,
                self.margin.map(|m| m.1),
            )
            .floor(),
        )
    }
}

/// 重ねる図形の集まり。下の絵の色に紛れないよう、白で縁取ってから色を置く。
#[derive(Default)]
pub struct Overlay {
    dots: Vec<(i64, i64, Color)>,
}

fn color(side: Side) -> Color {
    match side {
        Side::Canvas => CANVAS_MARK,
        Side::Guide => GUIDE_MARK,
    }
}

impl Overlay {
    /// 印と名前。名前は印の右(画像からはみ出すなら左)、絵の側は上寄り・ガイドの側は下寄りに置く。
    pub fn mark(&mut self, side: Side, (x, y): Point, label: &str, out_w: u32, out_h: u32) {
        let (x, y, c) = (x as i64, y as i64, color(side));
        for d in -ARM..=ARM {
            let arms = match side {
                Side::Canvas => [(d, 0), (0, d)],
                Side::Guide => [(d, d), (d, -d)],
            };
            self.dots.extend(arms.map(|(dx, dy)| (x + dx, y + dy, c)));
        }
        let Ok((w, h)) = font::measure(label, LABEL) else {
            return;
        };
        let gap = ARM + 3;
        let tx = if x + gap + w as i64 <= out_w as i64 {
            x + gap
        } else {
            (x - gap - w as i64).max(0)
        };
        let ty = match side {
            Side::Canvas => y - h as i64,
            Side::Guide => y + 1,
        }
        .clamp(0, (out_h as i64 - h as i64).max(0));
        if let Ok((mask, _, _)) = font::text_mask(w as u32, h as u32, 0, 0, label, LABEL) {
            for dy in 0..h as i64 {
                for dx in 0..w as i64 {
                    if mask.get(dx, dy) {
                        self.dots.push((tx + dx, ty + dy, c));
                    }
                }
            }
        }
    }

    /// 2点を結ぶ補助線。画像の外の部分は描かない。
    pub fn line(&mut self, side: Side, from: Point, to: Point, out_w: u32, out_h: u32) {
        let (dx, dy) = (to.0 - from.0, to.1 - from.1);
        let steps = dx.abs().max(dy.abs());
        if steps == 0.0 {
            return;
        }
        // 画像の外を含む長い線でも、画像に入る区間だけを歩く
        let (mut start, mut end) = (0.0f64, steps);
        for (origin, delta, size) in [(from.0, dx, out_w), (from.1, dy, out_h)] {
            let (lo, hi) = (-1.0, size as f64);
            if delta == 0.0 {
                if origin < lo || origin > hi {
                    return;
                }
                continue;
            }
            let (a, b) = ((lo - origin) / delta * steps, (hi - origin) / delta * steps);
            start = start.max(a.min(b));
            end = end.min(a.max(b));
        }
        let mut i = start.ceil();
        while i <= end {
            if side == Side::Canvas || (i as i64 / DASH) % 2 == 0 {
                let t = i / steps;
                self.dots.push((
                    (from.0 + dx * t).round() as i64,
                    (from.1 + dy * t).round() as i64,
                    color(side),
                ));
            }
            i += 1.0;
        }
    }

    pub fn draw(&self, pixels: &mut [Color], out_w: u32, out_h: u32) {
        let (w, h) = (out_w as i64, out_h as i64);
        let mut put = |x: i64, y: i64, c: Color| {
            if (0..w).contains(&x) && (0..h).contains(&y) {
                pixels[(y * w + x) as usize] = c;
            }
        };
        for (x, y, _) in &self.dots {
            for dy in -1..=1 {
                for dx in -1..=1 {
                    put(x + dx, y + dy, HALO);
                }
            }
        }
        for (x, y, c) in &self.dots {
            put(*x, *y, *c);
        }
    }
}
