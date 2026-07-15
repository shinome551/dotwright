use std::collections::HashMap;

use serde::Serialize;

use crate::color::Color;
use crate::error::Result;
use crate::palette;
use crate::project::Project;
use crate::region::NamedRegion;
use crate::render;

pub const DEFAULT_TOP_COLORS: usize = 16;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct BBox {
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct ColorStat {
    pub color: Color,
    pub count: u64,
    pub palette_name: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct LayerInfo {
    pub id: u32,
    pub name: String,
    pub visible: bool,
    pub opacity: u8,
    pub active: bool,
    pub semantic_tag: Option<String>,
    pub description: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct AnalyzeData {
    pub canvas: CanvasSize,
    /// "composite" またはレイヤー名
    pub target: String,
    /// 分析対象を絞った名前付きregion(--region 指定時のみ)。座標は絶対座標。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub region: Option<NamedRegion>,
    pub active_layer: String,
    pub layers: Vec<LayerInfo>,
    /// 登録済みの名前付きregion一覧
    pub regions: Vec<NamedRegion>,
    pub non_transparent_bbox: Option<BBox>,
    pub transparent_ratio: f64,
    pub color_count: usize,
    pub color_distribution: Vec<ColorStat>,
    pub other_colors_count: usize,
}

#[derive(Debug, Clone, Copy, Serialize)]
pub struct CanvasSize {
    pub width: u32,
    pub height: u32,
}

pub fn layer_infos(project: &Project) -> Vec<LayerInfo> {
    project
        .layers
        .iter()
        .map(|l| LayerInfo {
            id: l.id,
            name: l.name.clone(),
            visible: l.visible,
            opacity: l.opacity,
            active: l.id == project.active_layer,
            semantic_tag: l.semantic_tag.clone(),
            description: l.description.clone(),
        })
        .collect()
}

/// 不透明(a>0)ピクセルの外接矩形。全透明なら None。
pub fn non_transparent_bbox(pixels: &[Color], width: u32) -> Option<BBox> {
    let mut min_x = u32::MAX;
    let mut min_y = u32::MAX;
    let mut max_x = 0u32;
    let mut max_y = 0u32;
    let mut found = false;
    for (i, p) in pixels.iter().enumerate() {
        if p.a > 0 {
            let x = (i as u64 % width as u64) as u32;
            let y = (i as u64 / width as u64) as u32;
            min_x = min_x.min(x);
            min_y = min_y.min(y);
            max_x = max_x.max(x);
            max_y = max_y.max(y);
            found = true;
        }
    }
    found.then(|| BBox {
        x: min_x,
        y: min_y,
        width: max_x - min_x + 1,
        height: max_y - min_y + 1,
    })
}

/// `--layer` 指定時は単一レイヤー、省略時は可視レイヤーの合成結果を分析する。
/// `region` 指定時は名前付きregionの矩形内だけを分析する(bboxは絶対座標で返す)。
pub fn analyze(
    project: &Project,
    layer: Option<&str>,
    top_colors: usize,
    region: Option<&str>,
) -> Result<AnalyzeData> {
    let named = region.map(|n| project.named_region(n)).transpose()?.cloned();
    let (target, pixels) = match layer {
        Some(name) => (
            name.to_string(),
            project.layer_by_name(name)?.pixels.clone(),
        ),
        None => ("composite".to_string(), render::composite(project)),
    };
    // region 内に切り抜き。bbox 計算用の幅と絶対座標へのオフセットも region 基準にする。
    let (pixels, bbox_width, off_x, off_y) = match &named {
        Some(r) => (
            render::crop_pixels(&pixels, project.width, r.rect()),
            r.width,
            r.x,
            r.y,
        ),
        None => (pixels, project.width, 0, 0),
    };

    let total = pixels.len() as f64;
    let transparent = pixels.iter().filter(|p| p.is_transparent()).count() as f64;

    let mut counts: HashMap<Color, u64> = HashMap::new();
    for p in pixels.iter().filter(|p| !p.is_transparent()) {
        *counts.entry(*p).or_insert(0) += 1;
    }
    let color_count = counts.len();
    let mut sorted: Vec<(Color, u64)> = counts.into_iter().collect();
    // 出現数降順、同数なら色値昇順で決定的に
    sorted.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
    let other_colors_count = color_count.saturating_sub(top_colors);
    let color_distribution = sorted
        .into_iter()
        .take(top_colors)
        .map(|(color, count)| ColorStat {
            color,
            count,
            palette_name: palette::name_of(&project.palette, color).map(String::from),
        })
        .collect();

    Ok(AnalyzeData {
        canvas: CanvasSize {
            width: project.width,
            height: project.height,
        },
        target,
        region: named,
        active_layer: project.active_layer_ref().name.clone(),
        layers: layer_infos(project),
        regions: project.regions.clone(),
        non_transparent_bbox: non_transparent_bbox(&pixels, bbox_width).map(|b| BBox {
            x: b.x + off_x,
            y: b.y + off_y,
            ..b
        }),
        transparent_ratio: if total > 0.0 { transparent / total } else { 0.0 },
        color_count,
        color_distribution,
        other_colors_count,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::palette::PaletteEntry;

    const R: Color = Color::rgb(255, 0, 0);
    const G: Color = Color::rgb(0, 255, 0);
    const B: Color = Color::rgb(0, 0, 255);

    #[test]
    fn empty_canvas() {
        let p = Project::new(4, 4, None).unwrap();
        let a = analyze(&p, None, DEFAULT_TOP_COLORS, None).unwrap();
        assert_eq!(a.non_transparent_bbox, None);
        assert_eq!(a.transparent_ratio, 1.0);
        assert_eq!(a.color_count, 0);
        assert!(a.color_distribution.is_empty());
        assert_eq!(a.other_colors_count, 0);
        assert_eq!(a.target, "composite");
    }

    #[test]
    fn bbox_and_ratio() {
        let mut p = Project::new(4, 4, None).unwrap();
        // (1,1) と (2,3) に不透明ピクセル
        p.layers[0].pixels[4 + 1] = R;
        p.layers[0].pixels[3 * 4 + 2] = G;
        let a = analyze(&p, None, DEFAULT_TOP_COLORS, None).unwrap();
        assert_eq!(
            a.non_transparent_bbox,
            Some(BBox { x: 1, y: 1, width: 2, height: 3 })
        );
        assert!((a.transparent_ratio - 14.0 / 16.0).abs() < 1e-9);
        assert_eq!(a.color_count, 2);
    }

    #[test]
    fn distribution_order_and_palette_name() {
        let mut p = Project::new(3, 2, None).unwrap();
        p.palette.push(PaletteEntry { name: "red".into(), color: R });
        p.layers[0].pixels = vec![R, R, R, G, G, B];
        let a = analyze(&p, None, DEFAULT_TOP_COLORS, None).unwrap();
        assert_eq!(a.color_distribution.len(), 3);
        assert_eq!(a.color_distribution[0].color, R);
        assert_eq!(a.color_distribution[0].count, 3);
        assert_eq!(a.color_distribution[0].palette_name.as_deref(), Some("red"));
        assert_eq!(a.color_distribution[1].color, G);
        assert_eq!(a.color_distribution[1].palette_name, None);
        assert_eq!(a.color_distribution[2].count, 1);
    }

    #[test]
    fn top_colors_overflow() {
        let mut p = Project::new(4, 1, None).unwrap();
        p.layers[0].pixels = vec![R, G, B, Color::rgb(9, 9, 9)];
        let a = analyze(&p, None, 2, None).unwrap();
        assert_eq!(a.color_count, 4);
        assert_eq!(a.color_distribution.len(), 2);
        assert_eq!(a.other_colors_count, 2);
    }

    #[test]
    fn layer_target_ignores_composite() {
        let mut p = Project::new(2, 1, None).unwrap();
        p.layers[0].pixels = vec![R, R];
        p.add_layer("top", None).unwrap();
        p.layers[1].pixels = vec![G, Color::TRANSPARENT];
        let a = analyze(&p, Some("background"), DEFAULT_TOP_COLORS, None).unwrap();
        assert_eq!(a.target, "background");
        assert_eq!(a.color_distribution[0].color, R);
        assert_eq!(a.color_distribution[0].count, 2);
        assert_eq!(
            analyze(&p, Some("nope"), 16, None).unwrap_err().code(),
            "UNKNOWN_LAYER"
        );
    }

    #[test]
    fn region_restricts_analysis_with_absolute_bbox() {
        let mut p = Project::new(8, 8, None).unwrap();
        p.layers[0].pixels[2 * 8 + 3] = R; // (3,2) region内
        p.layers[0].pixels[7 * 8 + 7] = G; // (7,7) region外
        p.region_define("head", 2, 1, 4, 4).unwrap();
        let a = analyze(&p, None, DEFAULT_TOP_COLORS, Some("head")).unwrap();
        // 統計は region 内のみ、bbox は絶対座標
        assert_eq!(a.color_count, 1);
        assert_eq!(a.color_distribution[0].color, R);
        assert_eq!(
            a.non_transparent_bbox,
            Some(BBox { x: 3, y: 2, width: 1, height: 1 })
        );
        assert!((a.transparent_ratio - 15.0 / 16.0).abs() < 1e-9);
        assert_eq!(a.region.as_ref().unwrap().name, "head");
        assert_eq!(a.regions.len(), 1);
        assert_eq!(
            analyze(&p, None, 16, Some("nope")).unwrap_err().code(),
            "UNKNOWN_REGION"
        );
    }

    #[test]
    fn layer_metadata_in_output() {
        let mut p = Project::new(2, 2, None).unwrap();
        p.describe_layer("background", Some("bg"), Some("desc")).unwrap();
        let a = analyze(&p, None, 16, None).unwrap();
        assert_eq!(a.layers.len(), 1);
        assert_eq!(a.layers[0].semantic_tag.as_deref(), Some("bg"));
        assert!(a.layers[0].active);
        assert_eq!(a.active_layer, "background");
    }
}
