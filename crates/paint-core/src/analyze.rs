use std::collections::HashMap;

use serde::Serialize;

use crate::color::Color;
use crate::error::{PaintError, Result};
use crate::lines::{self, LineStats};
use crate::palette;
use crate::project::Project;
use crate::region::NamedRegion;
use crate::render;
use crate::texture::{self, ClusterStats, FrequencyBands};

pub const DEFAULT_TOP_COLORS: usize = 16;
pub const DEFAULT_TOP_REGIONS: usize = 5;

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
    /// パレット登録順の位置(未登録色は None)
    pub palette_index: Option<usize>,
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
    /// 深度付きレイヤーのときだけ true を載せる
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub depth_buffer: bool,
    /// 全フレームで共有するレイヤーのときだけ true を載せる
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub shared: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct EdgeStats {
    /// 透明ピクセルまたは分析範囲外に4近傍で接する不透明ピクセル数(シルエット輪郭)
    pub outline_pixels: u64,
    /// 異なる色の不透明ピクセルに4近傍で接する不透明ピクセル数(色境界)。
    /// 輪郭と両方に該当するピクセルは両方に数える。
    pub color_boundary_pixels: u64,
}

#[derive(Debug, Clone, Copy, Serialize, PartialEq)]
pub struct AxisSymmetry {
    /// 完全色一致率(透明同士は一致扱い)0.0〜1.0
    pub color: f64,
    /// シルエット(不透明/透明)一致率 0.0〜1.0
    pub silhouette: f64,
}

/// 不透明領域bboxの中心軸を基準とした対称性スコア。
#[derive(Debug, Clone, Copy, Serialize, PartialEq)]
pub struct SymmetryStats {
    /// 左右対称(bbox中心の垂直軸でミラー)
    pub left_right: AxisSymmetry,
    /// 上下対称(bbox中心の水平軸でミラー)
    pub top_bottom: AxisSymmetry,
}

/// 同色4連結成分(主要領域)。
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct DominantRegion {
    pub color: Color,
    pub palette_name: Option<String>,
    /// パレット登録順の位置(未登録色は None)
    pub palette_index: Option<usize>,
    pub pixel_count: u64,
    pub bbox: BBox,
}

#[derive(Debug, Clone, Serialize)]
pub struct AnalyzeData {
    pub canvas: CanvasSize,
    /// "composite" またはレイヤー名
    pub target: String,
    /// 分析対象を絞った名前付きregion(--region 指定時のみ)。座標は絶対座標。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub region: Option<NamedRegion>,
    /// 合成から外したレイヤー(--exclude-layer 指定時のみ)
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub excluded_layers: Vec<String>,
    /// 透明扱いにした背景(--background 指定時のみ)。以降の統計はこれを除いた値
    #[serde(skip_serializing_if = "Option::is_none")]
    pub background: Option<BackgroundInfo>,
    /// 分析対象はアクティブフレーム(のレイヤー/合成結果)
    pub active_frame: usize,
    pub frame_count: usize,
    pub active_layer: String,
    pub layers: Vec<LayerInfo>,
    /// 登録済みの名前付きregion一覧
    pub regions: Vec<NamedRegion>,
    pub non_transparent_bbox: Option<BBox>,
    pub transparent_ratio: f64,
    pub color_count: usize,
    pub color_distribution: Vec<ColorStat>,
    pub other_colors_count: usize,
    pub edges: EdgeStats,
    /// 全透明(bboxなし)の場合 None
    pub symmetry: Option<SymmetryStats>,
    /// 同色4連結成分の総数
    pub dominant_region_count: usize,
    /// ピクセル数上位の同色4連結成分(既定5件)。bboxは絶対座標。
    pub dominant_regions: Vec<DominantRegion>,
    /// 同色4連結成分の大きさの分布と孤立ピクセル
    pub clusters: ClusterStats,
    /// 周波数帯域比(bands 指定時のみ。全透明なら null)
    #[serde(skip_serializing_if = "Option::is_none")]
    pub frequency_bands: Option<Option<FrequencyBands>>,
    /// 線の質(lines 指定時のみ)
    #[serde(skip_serializing_if = "Option::is_none")]
    pub lines: Option<LineStats>,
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
            depth_buffer: l.depth.is_some(),
            shared: l.shared,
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

/// エッジ統計。分析範囲(バッファ)の外は透明とみなす。
pub fn edge_stats(pixels: &[Color], width: u32) -> EdgeStats {
    let w = width as usize;
    let mut stats = EdgeStats {
        outline_pixels: 0,
        color_boundary_pixels: 0,
    };
    if w == 0 || pixels.is_empty() {
        return stats;
    }
    let h = pixels.len() / w;
    for y in 0..h {
        for x in 0..w {
            let p = pixels[y * w + x];
            if p.is_transparent() {
                continue;
            }
            let mut outline = false;
            let mut boundary = false;
            let neighbors = [
                (x.wrapping_sub(1), y),
                (x + 1, y),
                (x, y.wrapping_sub(1)),
                (x, y + 1),
            ];
            for (nx, ny) in neighbors {
                if nx >= w || ny >= h {
                    outline = true;
                    continue;
                }
                let q = pixels[ny * w + nx];
                if q.is_transparent() {
                    outline = true;
                } else if q != p {
                    boundary = true;
                }
            }
            stats.outline_pixels += outline as u64;
            stats.color_boundary_pixels += boundary as u64;
        }
    }
    stats
}

/// 透明同士は色一致とみなす(透明ピクセルのRGB値は意味を持たないため)。
fn colors_match(a: Color, b: Color) -> bool {
    (a.is_transparent() && b.is_transparent()) || a == b
}

/// bbox(バッファ相対座標)の中心軸を基準に対称性を計算する。
/// スコア = ミラー位置と一致するピクセル数 / bbox内総ピクセル数。
/// 幅・高さが奇数のとき中心軸上のピクセルは自分自身と比較され常に一致する。
pub fn symmetry_stats(pixels: &[Color], width: u32, bbox: BBox) -> SymmetryStats {
    let w = width as usize;
    let total = (bbox.width as u64 * bbox.height as u64) as f64;
    let mut lr_color = 0u64;
    let mut lr_sil = 0u64;
    let mut tb_color = 0u64;
    let mut tb_sil = 0u64;
    for y in bbox.y..bbox.y + bbox.height {
        for x in bbox.x..bbox.x + bbox.width {
            let p = pixels[y as usize * w + x as usize];
            let mx = bbox.x + bbox.width - 1 - (x - bbox.x);
            let my = bbox.y + bbox.height - 1 - (y - bbox.y);
            let q = pixels[y as usize * w + mx as usize];
            let r = pixels[my as usize * w + x as usize];
            lr_color += colors_match(p, q) as u64;
            lr_sil += (p.is_transparent() == q.is_transparent()) as u64;
            tb_color += colors_match(p, r) as u64;
            tb_sil += (p.is_transparent() == r.is_transparent()) as u64;
        }
    }
    SymmetryStats {
        left_right: AxisSymmetry {
            color: lr_color as f64 / total,
            silhouette: lr_sil as f64 / total,
        },
        top_bottom: AxisSymmetry {
            color: tb_color as f64 / total,
            silhouette: tb_sil as f64 / total,
        },
    }
}

/// 同色4連結成分を検出し、(ピクセル数降順・同数なら走査順の上位top件, 全成分のピクセル数の降順) を返す。
/// bboxはバッファ相対座標、palette_nameは未設定(呼び出し側で付与)。
pub fn dominant_regions(
    pixels: &[Color],
    width: u32,
    top: usize,
) -> (Vec<DominantRegion>, Vec<u64>) {
    let w = width as usize;
    if w == 0 || pixels.is_empty() {
        return (Vec::new(), Vec::new());
    }
    let h = pixels.len() / w;
    let mut visited = vec![false; pixels.len()];
    let mut regions: Vec<DominantRegion> = Vec::new();
    for start in 0..pixels.len() {
        if visited[start] || pixels[start].is_transparent() {
            continue;
        }
        let color = pixels[start];
        let mut stack = vec![start];
        visited[start] = true;
        let (mut min_x, mut min_y, mut max_x, mut max_y) = (usize::MAX, usize::MAX, 0usize, 0usize);
        let mut count = 0u64;
        while let Some(i) = stack.pop() {
            count += 1;
            let (x, y) = (i % w, i / w);
            min_x = min_x.min(x);
            min_y = min_y.min(y);
            max_x = max_x.max(x);
            max_y = max_y.max(y);
            let mut push = |j: usize| {
                if !visited[j] && pixels[j] == color {
                    visited[j] = true;
                    stack.push(j);
                }
            };
            if x > 0 {
                push(i - 1);
            }
            if x + 1 < w {
                push(i + 1);
            }
            if y > 0 {
                push(i - w);
            }
            if y + 1 < h {
                push(i + w);
            }
        }
        regions.push(DominantRegion {
            color,
            palette_name: None,
            palette_index: None,
            pixel_count: count,
            bbox: BBox {
                x: min_x as u32,
                y: min_y as u32,
                width: (max_x - min_x + 1) as u32,
                height: (max_y - min_y + 1) as u32,
            },
        });
    }
    // 安定ソートなので同数時は走査順(左上優先)が保たれ決定的
    regions.sort_by_key(|r| std::cmp::Reverse(r.pixel_count));
    let sizes = regions.iter().map(|r| r.pixel_count).collect();
    regions.truncate(top);
    (regions, sizes)
}

/// 背景とみなす色の指定。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BackgroundSpec {
    /// 四隅のうち3つ以上が同じ不透明色ならその色
    Auto,
    Color(Color),
}

/// analyze の対象指定。
#[derive(Debug, Clone, Default)]
pub struct AnalyzeOptions<'a> {
    /// 単一レイヤーを分析する(省略時は可視レイヤーの合成結果)
    pub layer: Option<&'a str>,
    pub top_colors: usize,
    pub region: Option<&'a str>,
    /// 合成から外すレイヤー(layer 指定時は使えない)
    pub exclude_layers: &'a [String],
    /// 画像の外周に接する背景色の連結領域を透明として扱う
    pub background: Option<BackgroundSpec>,
    /// 絵の代わりに参照ガイドを、キャンバスに写した状態で分析する
    pub guide: bool,
    /// 周波数帯域比も計算する(ぼかしを伴うので大判では重い)
    pub bands: bool,
    /// 線の質(余分な角・段の乱れ)も調べる
    pub lines: bool,
    /// 線の質を調べる色(省略時は全色)
    pub line_color: Option<Color>,
}

/// 背景除外の結果。
#[derive(Debug, Clone, Copy, Serialize, PartialEq)]
pub struct BackgroundInfo {
    pub color: Color,
    /// "auto"(四隅から検出)または "explicit"
    pub source: &'static str,
    /// 透明扱いにしたピクセル数(region 指定前のキャンバス全体で数える)
    pub excluded_pixels: u64,
}

/// 四隅のうち3つ以上が同じ不透明色ならその色を返す。
fn detect_corner_background(pixels: &[Color], width: u32, height: u32) -> Option<Color> {
    if width == 0 || height == 0 {
        return None;
    }
    let (w, h) = (width as usize, height as usize);
    let corners = [0, w - 1, (h - 1) * w, (h - 1) * w + w - 1].map(|i| pixels[i]);
    corners
        .iter()
        .filter(|c| !c.is_transparent())
        .find(|c| corners.iter().filter(|d| d == c).count() >= 3)
        .copied()
}

/// 背景を透明にする範囲。
#[derive(Debug, Clone, Copy, Default)]
pub struct BackgroundMatch {
    /// 背景色とみなす色の距離(0 は完全一致)
    pub tolerance: f64,
    /// 外周に接していない部分(輪郭の内側)も透明にする
    pub everywhere: bool,
}

/// 外周に接する `bg` 色の4連結領域を透明にし、置換したピクセル数を返す。
/// 主題の内側にある同色ピクセル(白背景に白目など)は残す(`everywhere` なら残さない)。
fn clear_border_background(
    pixels: &mut [Color],
    width: u32,
    height: u32,
    bg: Color,
    matching: BackgroundMatch,
) -> u64 {
    let (w, h) = (width as usize, height as usize);
    if w == 0 || h == 0 || bg.is_transparent() {
        return 0;
    }
    let is_bg = |c: Color| !c.is_transparent() && c.distance(bg) <= matching.tolerance;
    if matching.everywhere {
        let mut cleared = 0;
        for c in pixels.iter_mut().filter(|c| is_bg(**c)) {
            *c = Color::TRANSPARENT;
            cleared += 1;
        }
        return cleared;
    }
    let mut stack: Vec<usize> = (0..w)
        .flat_map(|x| [x, (h - 1) * w + x])
        .chain((0..h).flat_map(|y| [y * w, y * w + w - 1]))
        .collect();
    let mut cleared = 0u64;
    while let Some(i) = stack.pop() {
        if !is_bg(pixels[i]) {
            continue;
        }
        pixels[i] = Color::TRANSPARENT;
        cleared += 1;
        let (x, y) = (i % w, i / w);
        if x > 0 {
            stack.push(i - 1);
        }
        if x + 1 < w {
            stack.push(i + 1);
        }
        if y > 0 {
            stack.push(i - w);
        }
        if y + 1 < h {
            stack.push(i + w);
        }
    }
    cleared
}

/// 背景色を決め、外周に接するその色の連結領域を透明にする。
pub fn clear_background(
    pixels: &mut [Color],
    width: u32,
    height: u32,
    spec: BackgroundSpec,
    matching: BackgroundMatch,
) -> Result<BackgroundInfo> {
    let (color, source) = match spec {
        BackgroundSpec::Color(c) => (c, "explicit"),
        BackgroundSpec::Auto => (
            detect_corner_background(pixels, width, height).ok_or_else(|| {
                PaintError::invalid_argument(
                    "cannot detect background: fewer than 3 corners share an opaque \
                     color (specify --background <color>)",
                )
            })?,
            "auto",
        ),
    };
    Ok(BackgroundInfo {
        color,
        source,
        excluded_pixels: clear_border_background(pixels, width, height, color, matching),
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
    analyze_with(
        project,
        &AnalyzeOptions {
            layer,
            top_colors,
            region,
            ..Default::default()
        },
    )
}

pub fn analyze_with(project: &Project, opts: &AnalyzeOptions) -> Result<AnalyzeData> {
    let (layer, top_colors, region) = (opts.layer, opts.top_colors, opts.region);
    let named = region.map(|n| project.named_region(n)).transpose()?;
    let (target, mut pixels) = if opts.guide {
        if layer.is_some() || !opts.exclude_layers.is_empty() {
            return Err(PaintError::invalid_argument(
                "guide cannot be combined with layer or exclude-layer",
            ));
        }
        let guide = project.guide_ref()?;
        (
            "guide".to_string(),
            guide.sample(project.width, project.height),
        )
    } else {
        render::select_pixels(project, layer, opts.exclude_layers)?
    };
    let background = opts
        .background
        .map(|spec| {
            clear_background(
                &mut pixels,
                project.width,
                project.height,
                spec,
                BackgroundMatch::default(),
            )
        })
        .transpose()?;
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

    let clusters_of = |sizes: &[u64]| texture::cluster_stats(&pixels, bbox_width, sizes);
    let lines = opts.lines.then(|| {
        let mut stats = lines::line_stats(&pixels, bbox_width, opts.line_color);
        let chains = stats.doubles.top_chains.iter_mut().map(|c| &mut c.bbox);
        let stairs = stats.jaggies.top_staircases.iter_mut().map(|s| &mut s.bbox);
        for b in chains.chain(stairs) {
            b.x += off_x;
            b.y += off_y;
        }
        stats
    });
    let frequency_bands = opts.bands.then(|| {
        let height = pixels.len() as u32 / bbox_width;
        texture::frequency_bands(&pixels, bbox_width, height)
    });

    let total = pixels.len() as f64;
    let transparent = pixels.iter().filter(|p| p.is_transparent()).count() as f64;

    let rel_bbox = non_transparent_bbox(&pixels, bbox_width);
    let edges = edge_stats(&pixels, bbox_width);
    let symmetry = rel_bbox.map(|b| symmetry_stats(&pixels, bbox_width, b));
    let (mut dominant_regions, cluster_sizes) =
        dominant_regions(&pixels, bbox_width, DEFAULT_TOP_REGIONS);
    for r in &mut dominant_regions {
        r.palette_name = palette::name_of(&project.palette, r.color).map(String::from);
        r.palette_index = palette::index_of(&project.palette, r.color);
        r.bbox.x += off_x;
        r.bbox.y += off_y;
    }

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
            palette_index: palette::index_of(&project.palette, color),
        })
        .collect();

    Ok(AnalyzeData {
        canvas: CanvasSize {
            width: project.width,
            height: project.height,
        },
        target,
        region: named,
        excluded_layers: opts.exclude_layers.to_vec(),
        background,
        active_frame: project.active_frame_index(),
        frame_count: project.frames.len(),
        active_layer: project.active_layer_ref().name.clone(),
        layers: layer_infos(project),
        regions: project.regions.clone(),
        non_transparent_bbox: rel_bbox.map(|b| BBox {
            x: b.x + off_x,
            y: b.y + off_y,
            ..b
        }),
        transparent_ratio: if total > 0.0 {
            transparent / total
        } else {
            0.0
        },
        color_count,
        color_distribution,
        other_colors_count,
        edges,
        symmetry,
        dominant_region_count: cluster_sizes.len(),
        dominant_regions,
        clusters: clusters_of(&cluster_sizes),
        frequency_bands,
        lines,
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
            Some(BBox {
                x: 1,
                y: 1,
                width: 2,
                height: 3
            })
        );
        assert!((a.transparent_ratio - 14.0 / 16.0).abs() < 1e-9);
        assert_eq!(a.color_count, 2);
    }

    #[test]
    fn distribution_order_and_palette_name() {
        let mut p = Project::new(3, 2, None).unwrap();
        p.palette.push(PaletteEntry {
            name: "red".into(),
            color: R,
        });
        p.layers[0].pixels = vec![R, R, R, G, G, B];
        let a = analyze(&p, None, DEFAULT_TOP_COLORS, None).unwrap();
        assert_eq!(a.color_distribution.len(), 3);
        assert_eq!(a.color_distribution[0].color, R);
        assert_eq!(a.color_distribution[0].count, 3);
        assert_eq!(a.color_distribution[0].palette_name.as_deref(), Some("red"));
        assert_eq!(a.color_distribution[0].palette_index, Some(0));
        assert_eq!(a.color_distribution[1].color, G);
        assert_eq!(a.color_distribution[1].palette_name, None);
        assert_eq!(a.color_distribution[1].palette_index, None);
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
            Some(BBox {
                x: 3,
                y: 2,
                width: 1,
                height: 1
            })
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
    fn empty_canvas_extended_stats() {
        let p = Project::new(4, 4, None).unwrap();
        let a = analyze(&p, None, DEFAULT_TOP_COLORS, None).unwrap();
        assert_eq!(
            a.edges,
            EdgeStats {
                outline_pixels: 0,
                color_boundary_pixels: 0
            }
        );
        assert_eq!(a.symmetry, None);
        assert_eq!(a.dominant_region_count, 0);
        assert!(a.dominant_regions.is_empty());
    }

    #[test]
    fn edge_stats_outline_and_boundary() {
        // 4x4キャンバス中央に2x2の赤+右隣に縦2の緑
        // .RRG
        // .RRG
        let mut p = Project::new(4, 4, None).unwrap();
        for y in 0..2 {
            p.layers[0].pixels[y * 4 + 1] = R;
            p.layers[0].pixels[y * 4 + 2] = R;
            p.layers[0].pixels[y * 4 + 3] = G;
        }
        let a = analyze(&p, None, DEFAULT_TOP_COLORS, None).unwrap();
        // 全6ピクセルが透明かキャンバス端に接する
        assert_eq!(a.edges.outline_pixels, 6);
        // 色境界: x=2の赤2つとx=3の緑2つ
        assert_eq!(a.edges.color_boundary_pixels, 4);
    }

    #[test]
    fn edge_stats_interior_pixel_not_outline() {
        // 3x3全面同色: 周囲8が輪郭、中心は非輪郭、色境界なし
        let mut p = Project::new(3, 3, None).unwrap();
        p.layers[0].pixels = vec![R; 9];
        let a = analyze(&p, None, DEFAULT_TOP_COLORS, None).unwrap();
        assert_eq!(
            a.edges,
            EdgeStats {
                outline_pixels: 8,
                color_boundary_pixels: 0
            }
        );
    }

    #[test]
    fn symmetry_perfect_off_center() {
        // 左右対称な形をキャンバス右下に寄せて配置(bbox基準なので1.0になる)
        // .G.
        // GGG
        let mut p = Project::new(8, 8, None).unwrap();
        p.layers[0].pixels[5 * 8 + 5] = G;
        for x in 4..7 {
            p.layers[0].pixels[6 * 8 + x] = G;
        }
        let s = analyze(&p, None, DEFAULT_TOP_COLORS, None)
            .unwrap()
            .symmetry
            .unwrap();
        assert_eq!(s.left_right.color, 1.0);
        assert_eq!(s.left_right.silhouette, 1.0);
        // 上下は非対称: 6ピクセル中、一致は G/G の中央列2つ + 透明/透明 0 = 2/6
        assert!((s.top_bottom.silhouette - 2.0 / 6.0).abs() < 1e-9);
        assert!((s.top_bottom.color - 2.0 / 6.0).abs() < 1e-9);
    }

    #[test]
    fn symmetry_silhouette_vs_color() {
        // シルエットは左右対称だが色が異なる: RG → silhouette 1.0, color 0.0
        let mut p = Project::new(2, 1, None).unwrap();
        p.layers[0].pixels = vec![R, G];
        let s = analyze(&p, None, DEFAULT_TOP_COLORS, None)
            .unwrap()
            .symmetry
            .unwrap();
        assert_eq!(s.left_right.silhouette, 1.0);
        assert_eq!(s.left_right.color, 0.0);
        // 高さ1なので上下は自明に対称
        assert_eq!(s.top_bottom.color, 1.0);
    }

    #[test]
    fn dominant_regions_order_and_split() {
        // 同色でも非連結なら別領域。サイズ降順で返る
        // RR.G
        // RR.G
        // ....
        // R...
        let mut p = Project::new(4, 4, None).unwrap();
        for y in 0..2 {
            p.layers[0].pixels[y * 4] = R;
            p.layers[0].pixels[y * 4 + 1] = R;
            p.layers[0].pixels[y * 4 + 3] = G;
        }
        p.layers[0].pixels[3 * 4] = R;
        p.palette.push(PaletteEntry {
            name: "red".into(),
            color: R,
        });
        let a = analyze(&p, None, DEFAULT_TOP_COLORS, None).unwrap();
        assert_eq!(a.dominant_region_count, 3);
        assert_eq!(a.dominant_regions.len(), 3);
        let r0 = &a.dominant_regions[0];
        assert_eq!(r0.color, R);
        assert_eq!(r0.pixel_count, 4);
        assert_eq!(
            r0.bbox,
            BBox {
                x: 0,
                y: 0,
                width: 2,
                height: 2
            }
        );
        assert_eq!(r0.palette_name.as_deref(), Some("red"));
        assert_eq!(r0.palette_index, Some(0));
        assert_eq!(a.dominant_regions[1].palette_index, None);
        assert_eq!(a.dominant_regions[1].color, G);
        assert_eq!(a.dominant_regions[1].pixel_count, 2);
        assert_eq!(a.dominant_regions[2].pixel_count, 1);
        assert_eq!(
            a.dominant_regions[2].bbox,
            BBox {
                x: 0,
                y: 3,
                width: 1,
                height: 1
            }
        );
    }

    #[test]
    fn dominant_regions_truncated_to_top_n() {
        // 6色バラバラ → 総数6、上位5件のみ
        let mut p = Project::new(6, 1, None).unwrap();
        for i in 0..6 {
            p.layers[0].pixels[i] = Color::rgb(i as u8 * 40, 0, 0);
        }
        let a = analyze(&p, None, DEFAULT_TOP_COLORS, None).unwrap();
        assert_eq!(a.dominant_region_count, 6);
        assert_eq!(a.dominant_regions.len(), DEFAULT_TOP_REGIONS);
    }

    #[test]
    fn extended_stats_respect_region_crop() {
        // region外のピクセルは無視され、bboxは絶対座標
        let mut p = Project::new(8, 8, None).unwrap();
        p.layers[0].pixels[2 * 8 + 3] = R; // (3,2) region内
        p.layers[0].pixels[7 * 8 + 7] = G; // (7,7) region外
        p.region_define("head", 2, 1, 4, 4).unwrap();
        let a = analyze(&p, None, DEFAULT_TOP_COLORS, Some("head")).unwrap();
        assert_eq!(a.edges.outline_pixels, 1);
        assert_eq!(a.dominant_region_count, 1);
        assert_eq!(
            a.dominant_regions[0].bbox,
            BBox {
                x: 3,
                y: 2,
                width: 1,
                height: 1
            }
        );
        // bboxが1x1なので対称性は自明に1.0
        let s = a.symmetry.unwrap();
        assert_eq!(s.left_right.color, 1.0);
        assert_eq!(s.top_bottom.color, 1.0);
    }

    #[test]
    fn layer_metadata_in_output() {
        let mut p = Project::new(2, 2, None).unwrap();
        p.describe_layer("background", Some("bg"), Some("desc"))
            .unwrap();
        let a = analyze(&p, None, 16, None).unwrap();
        assert_eq!(a.layers.len(), 1);
        assert_eq!(a.layers[0].semantic_tag.as_deref(), Some("bg"));
        assert!(a.layers[0].active);
        assert_eq!(a.active_layer, "background");
    }
}
