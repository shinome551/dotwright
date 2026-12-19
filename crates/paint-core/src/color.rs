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
        let sa = self.a as u32 * opacity as u32 / 255;
        if sa == 0 {
            return dst;
        }
        if sa == 255 {
            return Color::rgba(self.r, self.g, self.b, 255);
        }
        let da = dst.a as u32;
        let out_a = sa + da * (255 - sa) / 255;
        if out_a == 0 {
            return Color::TRANSPARENT;
        }
        let blend = |s: u8, d: u8| -> u8 {
            let s = s as u32;
            let d = d as u32;
            ((s * sa + d * da * (255 - sa) / 255) / out_a) as u8
        };
        Color::rgba(
            blend(self.r, dst.r),
            blend(self.g, dst.g),
            blend(self.b, dst.b),
            out_a as u8,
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
    fn over_opacity_scales_alpha() {
        let dst = Color::rgb(0, 0, 0);
        let src = Color::rgb(255, 255, 255);
        let out = src.over(dst, 128);
        assert_eq!(out.a, 255);
        assert!((out.r as i32 - 128).abs() <= 1);
    }
}
