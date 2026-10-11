//! 矩形グラデーション。ディザなしは RGBA を線形補間し、bayer4 は 2 色だけで濃度を表す
//! (パレット locked 下でも中間色を作らない)。

use std::collections::BTreeSet;

use crate::canvas::Layer;
use crate::color::Color;
use crate::draw::{check_coord_range, idx};
use crate::error::{PaintError, Result};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GradientAxis {
    /// 上 = from、下 = to
    Vertical,
    /// 左 = from、右 = to
    Horizontal,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Dither {
    None,
    Bayer4,
}

const BAYER4: [[u8; 4]; 4] = [[0, 8, 2, 10], [12, 4, 14, 6], [3, 11, 1, 9], [15, 7, 13, 5]];

#[derive(Debug, Clone, Copy)]
pub struct Gradient {
    pub x: i64,
    pub y: i64,
    pub width: u32,
    pub height: u32,
    pub from: Color,
    pub to: Color,
    pub axis: GradientAxis,
    pub dither: Dither,
}

impl Gradient {
    fn steps(&self) -> u32 {
        match self.axis {
            GradientAxis::Vertical => self.height,
            GradientAxis::Horizontal => self.width,
        }
    }

    /// 補間位置 i(0 始まり)の割合。1段なら from のみ。
    fn t(&self, i: u32) -> f64 {
        let n = self.steps();
        if n <= 1 {
            0.0
        } else {
            i as f64 / (n - 1) as f64
        }
    }

    fn lerp(&self, t: f64) -> Color {
        let ch = |a: u8, b: u8| (a as f64 + (b as f64 - a as f64) * t).round() as u8;
        let (f, e) = (self.from, self.to);
        Color::rgba(ch(f.r, e.r), ch(f.g, e.g), ch(f.b, e.b), ch(f.a, e.a))
    }

    fn validate(&self) -> Result<()> {
        if self.width == 0 || self.height == 0 {
            return Err(PaintError::invalid_argument(
                "gradient width and height must be >= 1",
            ));
        }
        check_coord_range(&[
            self.x,
            self.y,
            self.x + self.width as i64,
            self.y + self.height as i64,
        ])
    }

    /// 書き込まれうる色の一覧(パレット制約の検査用)。ディザ時は両端の2色だけ。
    pub fn colors(&self) -> Result<Vec<Color>> {
        self.validate()?;
        let colors: Vec<Color> = match self.dither {
            Dither::Bayer4 => vec![self.from, self.to],
            Dither::None => (0..self.steps()).map(|i| self.lerp(self.t(i))).collect(),
        };
        let set: BTreeSet<(u8, u8, u8, u8)> =
            colors.into_iter().map(|c| (c.r, c.g, c.b, c.a)).collect();
        Ok(set
            .into_iter()
            .map(|(r, g, b, a)| Color::rgba(r, g, b, a))
            .collect())
    }

    /// レイヤーへ置換で書き込み、変化したピクセル数を返す。キャンバス外はクリップ。
    pub fn paint(&self, layer: &mut Layer, cw: u32, ch: u32) -> Result<u64> {
        self.validate()?;
        let x0 = self.x.max(0);
        let y0 = self.y.max(0);
        let x1 = (self.x + self.width as i64).min(cw as i64);
        let y1 = (self.y + self.height as i64).min(ch as i64);
        let mut changed = 0;
        for py in y0..y1 {
            for px in x0..x1 {
                let i = match self.axis {
                    GradientAxis::Vertical => py - self.y,
                    GradientAxis::Horizontal => px - self.x,
                } as u32;
                let t = self.t(i);
                let color = match self.dither {
                    Dither::None => self.lerp(t),
                    Dither::Bayer4 => {
                        // 閾値はキャンバス絶対座標で引く(隣接するグラデーションの模様が揃う)
                        let b = BAYER4[(py & 3) as usize][(px & 3) as usize] as f64;
                        if t > (b + 0.5) / 16.0 {
                            self.to
                        } else {
                            self.from
                        }
                    }
                };
                let k = idx(cw, px, py);
                if layer.pixels[k] != color {
                    layer.pixels[k] = color;
                    changed += 1;
                }
            }
        }
        Ok(changed)
    }
}
