use serde::{Deserialize, Serialize};

use crate::canvas::Layer;
use crate::color::Color;
use crate::draw::idx;
use crate::error::{PaintError, Result};
use crate::project::Project;
use crate::region::{check_rect, Rect};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct PaletteEntry {
    pub name: String,
    pub color: Color,
}

/// パレット制約モード(Phase 2)。format_version 1 の省略可能フィールド。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PaletteMode {
    /// チェックなし(既定)
    #[default]
    Free,
    /// パレット外の色使用を許可するが応答に warnings を付す
    Limited,
    /// パレット外の色指定を PALETTE_VIOLATION エラーにする
    Locked,
}

impl PaletteMode {
    pub fn as_str(&self) -> &'static str {
        match self {
            PaletteMode::Free => "free",
            PaletteMode::Limited => "limited",
            PaletteMode::Locked => "locked",
        }
    }
}

/// パレットから名前で色を探す。
pub fn find<'a>(palette: &'a [PaletteEntry], name: &str) -> Option<&'a PaletteEntry> {
    palette.iter().find(|e| e.name == name)
}

/// 色からパレット名を逆引きする(analyze 用)。
pub fn name_of(palette: &[PaletteEntry], color: Color) -> Option<&str> {
    palette
        .iter()
        .find(|e| e.color == color)
        .map(|e| e.name.as_str())
}

/// 色からパレットインデックス(登録順の位置)を逆引きする(観察系出力用)。
pub fn index_of(palette: &[PaletteEntry], color: Color) -> Option<usize> {
    palette.iter().position(|e| e.color == color)
}

/// RGBユークリッド距離(の2乗)で最も近いパレット色を返す。同距離なら登録順の先勝ち。
/// alpha は距離に含めない(減色はRGB空間で行い、結果はエントリの色をそのまま使う)。
fn nearest_entry(palette: &[PaletteEntry], color: Color) -> Color {
    let dist = |e: &PaletteEntry| -> u32 {
        let dr = e.color.r as i32 - color.r as i32;
        let dg = e.color.g as i32 - color.g as i32;
        let db = e.color.b as i32 - color.b as i32;
        (dr * dr + dg * dg + db * db) as u32
    };
    palette
        .iter()
        .min_by_key(|e| dist(e))
        .expect("palette must not be empty")
        .color
}

/// `quantize`: 領域内(省略時はレイヤー全体)の不透明ピクセルを
/// パレット最近傍色へ置換する減色処理。完全透明(a=0)は保持する。
pub fn quantize(
    layer: &mut Layer,
    canvas_w: u32,
    canvas_h: u32,
    palette: &[PaletteEntry],
    region: Option<Rect>,
) -> Result<u64> {
    if palette.is_empty() {
        return Err(PaintError::invalid_argument(
            "palette is empty: add colors with 'palette add' before quantize",
        ));
    }
    let rect = region.unwrap_or(Rect::new(0, 0, canvas_w, canvas_h));
    check_rect(canvas_w, canvas_h, rect, "quantize rect")?;
    // 同一色は毎回同じ結果になるためメモ化する(1024x1024でも色数は高々パレット照合分)
    let mut memo: std::collections::HashMap<Color, Color> = std::collections::HashMap::new();
    let mut changed = 0u64;
    for dy in 0..rect.height as i64 {
        for dx in 0..rect.width as i64 {
            let i = idx(canvas_w, rect.x + dx, rect.y + dy);
            let p = layer.pixels[i];
            if p.is_transparent() {
                continue;
            }
            let new = *memo.entry(p).or_insert_with(|| nearest_entry(palette, p));
            if layer.pixels[i] != new {
                layer.pixels[i] = new;
                changed += 1;
            }
        }
    }
    Ok(changed)
}

/// CLI の色指定文字列を解決する。
/// `transparent` / `#` 付きリテラルは即決。それ以外はパレット名を優先し、
/// 未登録なら `#` 省略の hex リテラルとして解釈を試みる。
pub fn resolve_color(palette: &[PaletteEntry], spec: &str) -> Result<Color> {
    if spec.eq_ignore_ascii_case("transparent") || spec.starts_with('#') {
        return Color::parse(spec);
    }
    if let Some(entry) = find(palette, spec) {
        return Ok(entry.color);
    }
    Color::parse(spec).map_err(|_| PaintError::UnknownColor { name: spec.into() })
}

/// パレット操作(palette add / remove)
impl Project {
    pub fn palette_add(&mut self, name: &str, color: Color) -> Result<()> {
        if name.is_empty() {
            return Err(PaintError::invalid_argument(
                "palette name must not be empty",
            ));
        }
        if name.eq_ignore_ascii_case("transparent") {
            return Err(PaintError::invalid_argument(
                "'transparent' is a reserved color name",
            ));
        }
        if find(&self.palette, name).is_some() {
            return Err(PaintError::DuplicateName { name: name.into() });
        }
        self.palette.push(PaletteEntry {
            name: name.into(),
            color,
        });
        Ok(())
    }

    pub fn palette_remove(&mut self, name: &str) -> Result<()> {
        let i = self
            .palette
            .iter()
            .position(|e| e.name == name)
            .ok_or_else(|| PaintError::UnknownColor { name: name.into() })?;
        self.palette.remove(i);
        Ok(())
    }

    /// 描画コマンドの色引数を解決する。
    pub fn resolve_color(&self, spec: &str) -> Result<Color> {
        resolve_color(&self.palette, spec)
    }

    /// パレット制約モードに従って描画色を検証する。透明(消去)は常に許可。
    /// limited でパレット外なら警告文字列を返し、locked ならエラー。
    pub fn check_palette_constraint(&self, color: Color) -> Result<Option<String>> {
        if self.palette_mode == PaletteMode::Free
            || color.is_transparent()
            || self.palette.iter().any(|e| e.color == color)
        {
            return Ok(None);
        }
        match self.palette_mode {
            PaletteMode::Limited => Ok(Some(format!(
                "color {} is not in the palette",
                color.to_hex()
            ))),
            PaletteMode::Locked => Err(PaintError::PaletteViolation {
                color: color.to_hex(),
            }),
            PaletteMode::Free => unreachable!(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn project_with_palette() -> Project {
        let mut p = Project::new(2, 2, None).unwrap();
        p.palette_add("black", Color::rgb(0, 0, 0)).unwrap();
        p.palette_add("accent", Color::rgba(10, 20, 30, 40))
            .unwrap();
        p
    }

    #[test]
    fn add_and_remove() {
        let mut p = project_with_palette();
        assert_eq!(p.palette.len(), 2);
        assert_eq!(
            p.palette_add("black", Color::rgb(1, 1, 1))
                .unwrap_err()
                .code(),
            "DUPLICATE_NAME"
        );
        p.palette_remove("black").unwrap();
        assert_eq!(p.palette.len(), 1);
        assert_eq!(
            p.palette_remove("black").unwrap_err().code(),
            "UNKNOWN_COLOR"
        );
    }

    #[test]
    fn reserved_name_rejected() {
        let mut p = Project::new(2, 2, None).unwrap();
        assert_eq!(
            p.palette_add("transparent", Color::TRANSPARENT)
                .unwrap_err()
                .code(),
            "INVALID_ARGUMENT"
        );
    }

    #[test]
    fn resolve_palette_name() {
        let p = project_with_palette();
        assert_eq!(
            p.resolve_color("accent").unwrap(),
            Color::rgba(10, 20, 30, 40)
        );
    }

    #[test]
    fn resolve_literals() {
        let p = project_with_palette();
        assert_eq!(p.resolve_color("#ff0000").unwrap(), Color::rgb(255, 0, 0));
        assert_eq!(p.resolve_color("00ff00").unwrap(), Color::rgb(0, 255, 0));
        assert_eq!(p.resolve_color("transparent").unwrap(), Color::TRANSPARENT);
    }

    #[test]
    fn unknown_name_is_unknown_color() {
        let p = project_with_palette();
        assert_eq!(p.resolve_color("red").unwrap_err().code(), "UNKNOWN_COLOR");
    }

    #[test]
    fn palette_mode_constraints() {
        let mut p = project_with_palette(); // black, accent 登録済み
        let registered = Color::rgb(0, 0, 0);
        let outside = Color::rgb(200, 200, 200);

        // free: 何も返さない
        assert_eq!(p.check_palette_constraint(outside).unwrap(), None);

        p.palette_mode = PaletteMode::Limited;
        assert_eq!(p.check_palette_constraint(registered).unwrap(), None);
        assert!(p.check_palette_constraint(outside).unwrap().is_some());
        // 透明(消去)は常に許可
        assert_eq!(
            p.check_palette_constraint(Color::TRANSPARENT).unwrap(),
            None
        );

        p.palette_mode = PaletteMode::Locked;
        assert_eq!(p.check_palette_constraint(registered).unwrap(), None);
        assert_eq!(
            p.check_palette_constraint(outside).unwrap_err().code(),
            "PALETTE_VIOLATION"
        );
    }

    #[test]
    fn palette_mode_default_on_old_files() {
        // palette_mode を持たない既存ファイルは free として読める
        let p = Project::new(2, 2, None).unwrap();
        let mut v = serde_json::to_value(&p).unwrap();
        v.as_object_mut().unwrap().remove("palette_mode");
        let restored: Project = serde_json::from_value(v).unwrap();
        assert_eq!(restored.palette_mode, PaletteMode::Free);
    }

    #[test]
    fn name_lookup_helpers() {
        let p = project_with_palette();
        assert_eq!(name_of(&p.palette, Color::rgb(0, 0, 0)), Some("black"));
        assert_eq!(name_of(&p.palette, Color::rgb(9, 9, 9)), None);
        assert_eq!(index_of(&p.palette, Color::rgb(0, 0, 0)), Some(0));
        assert_eq!(index_of(&p.palette, Color::rgba(10, 20, 30, 40)), Some(1));
        assert_eq!(index_of(&p.palette, Color::rgb(9, 9, 9)), None);
    }

    fn two_color_palette() -> Vec<PaletteEntry> {
        vec![
            PaletteEntry {
                name: "black".into(),
                color: Color::rgb(0, 0, 0),
            },
            PaletteEntry {
                name: "white".into(),
                color: Color::rgb(255, 255, 255),
            },
        ]
    }

    #[test]
    fn quantize_maps_to_nearest_and_keeps_transparent() {
        let palette = two_color_palette();
        let mut l = Layer::new(0, "t", 2, 2);
        l.pixels = vec![
            Color::rgb(10, 10, 10),    // black寄り
            Color::rgb(200, 200, 200), // white寄り
            Color::TRANSPARENT,        // 保持
            Color::rgb(0, 0, 0),       // 既にパレット色 → 変更なし
        ];
        let changed = quantize(&mut l, 2, 2, &palette, None).unwrap();
        assert_eq!(changed, 2);
        assert_eq!(l.pixels[0], Color::rgb(0, 0, 0));
        assert_eq!(l.pixels[1], Color::rgb(255, 255, 255));
        assert_eq!(l.pixels[2], Color::TRANSPARENT);
        assert_eq!(l.pixels[3], Color::rgb(0, 0, 0));
    }

    #[test]
    fn quantize_region_only() {
        let palette = two_color_palette();
        let mut l = Layer::new(0, "t", 2, 1);
        l.pixels = vec![Color::rgb(10, 10, 10), Color::rgb(10, 10, 10)];
        let changed = quantize(&mut l, 2, 1, &palette, Some(Rect::new(0, 0, 1, 1))).unwrap();
        assert_eq!(changed, 1);
        assert_eq!(l.pixels[0], Color::rgb(0, 0, 0));
        assert_eq!(l.pixels[1], Color::rgb(10, 10, 10)); // region外は不変
    }

    #[test]
    fn quantize_tie_prefers_first_entry_and_maps_semi_transparent() {
        let palette = vec![
            PaletteEntry {
                name: "a".into(),
                color: Color::rgb(0, 0, 0),
            },
            PaletteEntry {
                name: "b".into(),
                color: Color::rgb(2, 0, 0),
            },
        ];
        let mut l = Layer::new(0, "t", 2, 1);
        l.pixels = vec![
            Color::rgb(1, 0, 0),       // 両エントリから等距離 → 登録順で a
            Color::rgba(3, 0, 0, 128), // 半透明も置換対象(alphaはエントリの値になる)
        ];
        quantize(&mut l, 2, 1, &palette, None).unwrap();
        assert_eq!(l.pixels[0], Color::rgb(0, 0, 0));
        assert_eq!(l.pixels[1], Color::rgb(2, 0, 0));
    }

    #[test]
    fn quantize_empty_palette_and_oob_region() {
        let mut l = Layer::new(0, "t", 2, 1);
        l.pixels = vec![Color::rgb(1, 1, 1), Color::rgb(2, 2, 2)];
        let e = quantize(&mut l, 2, 1, &[], None).unwrap_err();
        assert_eq!(e.code(), "INVALID_ARGUMENT");
        let e = quantize(
            &mut l,
            2,
            1,
            &two_color_palette(),
            Some(Rect::new(1, 0, 2, 1)),
        )
        .unwrap_err();
        assert_eq!(e.code(), "OUT_OF_BOUNDS");
        assert_eq!(l.pixels[0], Color::rgb(1, 1, 1)); // 失敗時は不変
    }
}
