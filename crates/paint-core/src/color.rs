use serde::de::Error as _;
use serde::{Deserialize, Deserializer, Serialize, Serializer};

use crate::error::{PaintError, Result};

/// RGBA8888。JSON上は `#rrggbbaa` 文字列として表現する。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Color {
    pub r: u8,
    pub g: u8,
    pub b: u8,
    pub a: u8,
}

impl Color {
    pub const TRANSPARENT: Color = Color {
        r: 0,
        g: 0,
        b: 0,
        a: 0,
    };

    pub const fn rgba(r: u8, g: u8, b: u8, a: u8) -> Self {
        Color { r, g, b, a }
    }

    pub const fn rgb(r: u8, g: u8, b: u8) -> Self {
        Color { r, g, b, a: 255 }
    }

    pub fn is_transparent(&self) -> bool {
        self.a == 0
    }

    /// 色の距離: RGBA 各成分の差の二乗和の平方根(0〜510)。完全透明どうしは 0。
    pub fn distance(&self, other: Color) -> f64 {
        if self.a == 0 && other.a == 0 {
            return 0.0;
        }
        let d = |a: u8, b: u8| (a as f64 - b as f64).powi(2);
        (d(self.r, other.r) + d(self.g, other.g) + d(self.b, other.b) + d(self.a, other.a)).sqrt()
    }

    /// ITU-R BT.601 の輝度。
    pub fn luma(&self) -> u8 {
        ((self.r as u32 * 299 + self.g as u32 * 587 + self.b as u32 * 114) / 1000) as u8
    }

    /// `#RRGGBB` / `#RRGGBBAA`(`#`省略可)/ `transparent` をパースする。
    /// パレット色名の解決は palette 側で行い、ここでは扱わない。
    pub fn parse(s: &str) -> Result<Color> {
        if s.eq_ignore_ascii_case("transparent") {
            return Ok(Color::TRANSPARENT);
        }
        let hex = s.strip_prefix('#').unwrap_or(s);
        if !hex.chars().all(|c| c.is_ascii_hexdigit()) {
            return Err(PaintError::invalid_argument(format!(
                "invalid color literal: {s}"
            )));
        }
        let byte = |i: usize| u8::from_str_radix(&hex[i * 2..i * 2 + 2], 16).unwrap();
        match hex.len() {
            6 => Ok(Color::rgb(byte(0), byte(1), byte(2))),
            8 => Ok(Color::rgba(byte(0), byte(1), byte(2), byte(3))),
            _ => Err(PaintError::invalid_argument(format!(
                "invalid color literal: {s} (expected #RRGGBB or #RRGGBBAA)"
            ))),
        }
    }

    /// `#rrggbbaa` 形式(常に8桁)。
    pub fn to_hex(&self) -> String {
        format!("#{:02x}{:02x}{:02x}{:02x}", self.r, self.g, self.b, self.a)
    }

    /// alpha over 合成: self を dst の上に重ねた結果を返す。
    /// `opacity`(0-255)は self のアルファに乗算される。
    pub fn over(&self, dst: Color, opacity: u8) -> Color {
        // 切り捨てると、薄い色を重ねるたびに暗い側へずれていくので、四捨五入する
        let div_round = |n: u32, d: u32| (n + d / 2) / d;
        let sa = div_round(self.a as u32 * opacity as u32, 255);
        if sa == 0 {
            return dst;
        }
        if sa == 255 {
            return Color::rgba(self.r, self.g, self.b, 255);
        }
        // それぞれの色の重み。途中で丸めないよう、アルファの 255 倍のまま使う
        let (ws, wd) = (sa * 255, dst.a as u32 * (255 - sa));
        let blend =
            |s: u8, d: u8| -> u8 { div_round(s as u32 * ws + d as u32 * wd, ws + wd) as u8 };
        Color::rgba(
            blend(self.r, dst.r),
            blend(self.g, dst.g),
            blend(self.b, dst.b),
            div_round(ws + wd, 255) as u8,
        )
    }
}

impl Serialize for Color {
    fn serialize<S: Serializer>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error> {
        serializer.serialize_str(&self.to_hex())
    }
}

impl<'de> Deserialize<'de> for Color {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> std::result::Result<Self, D::Error> {
        let s = String::deserialize(deserializer)?;
        Color::parse(&s).map_err(D::Error::custom)
    }
}

/// 画素列を RGBA 順のバイト列にする。
pub(crate) fn rgba_bytes(pixels: &[Color]) -> Vec<u8> {
    let mut raw = Vec::with_capacity(pixels.len() * 4);
    for c in pixels {
        raw.extend_from_slice(&[c.r, c.g, c.b, c.a]);
    }
    raw
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_rrggbb() {
        assert_eq!(Color::parse("#ff0080").unwrap(), Color::rgb(255, 0, 128));
        assert_eq!(Color::parse("ff0080").unwrap(), Color::rgb(255, 0, 128));
    }

    #[test]
    fn parse_rrggbbaa() {
        assert_eq!(
            Color::parse("#11223344").unwrap(),
            Color::rgba(0x11, 0x22, 0x33, 0x44)
        );
    }

    #[test]
    fn parse_transparent() {
        assert_eq!(Color::parse("transparent").unwrap(), Color::TRANSPARENT);
        assert_eq!(Color::parse("Transparent").unwrap(), Color::TRANSPARENT);
    }

    #[test]
    fn parse_invalid() {
        assert!(Color::parse("#12345").is_err());
        assert!(Color::parse("red").is_err());
        assert!(Color::parse("#gg0000").is_err());
    }

    #[test]
    fn hex_roundtrip() {
        let c = Color::rgba(1, 2, 3, 4);
        assert_eq!(Color::parse(&c.to_hex()).unwrap(), c);
    }

    #[test]
    fn over_opaque_replaces() {
        let dst = Color::rgb(0, 0, 255);
        let src = Color::rgb(255, 0, 0);
        assert_eq!(src.over(dst, 255), Color::rgb(255, 0, 0));
    }

    #[test]
    fn over_transparent_keeps_dst() {
        let dst = Color::rgb(0, 0, 255);
        assert_eq!(Color::TRANSPARENT.over(dst, 255), dst);
    }

    #[test]
    fn over_half_alpha() {
        let dst = Color::rgb(0, 0, 0);
        let src = Color::rgba(255, 255, 255, 128);
        let out = src.over(dst, 255);
        assert_eq!(out.a, 255);
        assert!((out.r as i32 - 128).abs() <= 1);
    }

    #[test]
    fn over_repeated_thin_layers_keep_the_color() {
        // 同じ色を何度重ねても、透明な下地でも不透明な下地でも、その色から離れていかない
        for a in 1..=40 {
            let src = Color::rgba(216, 240, 230, a);
            let mut out = Color::TRANSPARENT;
            for _ in 0..300 {
                out = src.over(out, 255);
                assert_eq!((out.r, out.g, out.b), (216, 240, 230), "alpha {a}: {out:?}");
            }
            let same = Color::rgb(216, 240, 230);
            assert_eq!(src.over(same, 255), same);
        }
    }

    #[test]
    fn over_rounds_to_nearest() {
        for sa in 1..255u8 {
            for (s, d, da) in [(255, 0, 255), (0, 255, 255), (200, 37, 90), (13, 250, 3)] {
                let out = Color::rgba(s, s, s, sa).over(Color::rgba(d, d, d, da), 255);
                let (fs, fd) = (sa as f64 / 255.0, da as f64 / 255.0);
                let a = fs + fd * (1.0 - fs);
                let c = (s as f64 * fs + d as f64 * fd * (1.0 - fs)) / a;
                assert!((out.a as f64 - a * 255.0).abs() <= 0.5001, "{out:?}");
                assert!((out.r as f64 - c).abs() <= 0.5001, "{out:?} expected {c}");
            }
        }
    }

    #[test]
    fn over_opacity_scales_alpha() {
        let dst = Color::rgb(0, 0, 0);
        let src = Color::rgb(255, 255, 255);
        let out = src.over(dst, 128);
        assert_eq!(out.a, 255);
        assert!((out.r as i32 - 128).abs() <= 1);
    }
}
