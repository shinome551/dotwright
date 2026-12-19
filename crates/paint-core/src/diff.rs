use serde::Serialize;

use crate::analyze::BBox;
use crate::color::Color;
use crate::error::Result;
use crate::project::Project;
use crate::render;

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct DiffStats {
    pub changed_pixels: u64,
    pub added_pixels: u64,
    pub removed_pixels: u64,
    pub recolored_pixels: u64,
    pub bbox: Option<BBox>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PixelChange {
    Unchanged,
    /// 透明 → 不透明
    Added,
    /// 不透明 → 透明
    Removed,
    /// 不透明同士で色が異なる
    Recolored,
}

fn classify(before: Color, after: Color) -> PixelChange {
    match (before.a > 0, after.a > 0) {
        (false, true) => PixelChange::Added,
        (true, false) => PixelChange::Removed,
        (true, true) if before != after => PixelChange::Recolored,
        // 両方透明は RGB 値が違っても「変化なし」とみなす
        _ => PixelChange::Unchanged,
    }
}

/// 2つの合成結果(同サイズ)をピクセル単位で比較する。
pub fn diff_stats(before: &[Color], after: &[Color], width: u32) -> DiffStats {
    debug_assert_eq!(before.len(), after.len());
    let mut stats = DiffStats {
        changed_pixels: 0,
        added_pixels: 0,
        removed_pixels: 0,
        recolored_pixels: 0,
        bbox: None,
    };
    let mut min_x = u32::MAX;
    let mut min_y = u32::MAX;
    let mut max_x = 0u32;
    let mut max_y = 0u32;
    for (i, (b, a)) in before.iter().zip(after).enumerate() {
        let change = classify(*b, *a);
        if change == PixelChange::Unchanged {
            continue;
        }
        match change {
            PixelChange::Added => stats.added_pixels += 1,
            PixelChange::Removed => stats.removed_pixels += 1,
            PixelChange::Recolored => stats.recolored_pixels += 1,
            PixelChange::Unchanged => unreachable!(),
        }
        let x = (i as u64 % width as u64) as u32;
        let y = (i as u64 / width as u64) as u32;
        min_x = min_x.min(x);
        min_y = min_y.min(y);
        max_x = max_x.max(x);
        max_y = max_y.max(y);
    }
    stats.changed_pixels = stats.added_pixels + stats.removed_pixels + stats.recolored_pixels;
    if stats.changed_pixels > 0 {
        stats.bbox = Some(BBox {
            x: min_x,
            y: min_y,
            width: max_x - min_x + 1,
            height: max_y - min_y + 1,
        });
    }
    stats
}

pub const DIFF_ADDED: Color = Color::rgb(0, 255, 0);
pub const DIFF_REMOVED: Color = Color::rgb(255, 0, 0);
pub const DIFF_RECOLORED: Color = Color::rgb(255, 255, 0);

/// 差分可視化画像: 変更なし=現在色を減光グレースケール、
/// added=緑 / removed=赤 / recolored=黄。
pub fn diff_image(before: &[Color], after: &[Color]) -> Vec<Color> {
    before
        .iter()
        .zip(after)
        .map(|(b, a)| match classify(*b, *a) {
            PixelChange::Added => DIFF_ADDED,
            PixelChange::Removed => DIFF_REMOVED,
            PixelChange::Recolored => DIFF_RECOLORED,
            PixelChange::Unchanged => {
                if a.is_transparent() {
                    Color::TRANSPARENT
                } else {
                    // 輝度を 40% に減光
                    let dim = (a.luma() as u32 * 2 / 5) as u8;
                    Color::rgb(dim, dim, dim)
                }
            }
        })
        .collect()
}

/// 差分可視化画像を確認用の倍率(省略時は preview と同じ既定)で拡大する。
/// 返り値は (pixels, out_w, out_h, scale)。
pub fn scaled_diff_image(
    before: &[Color],
    after: &[Color],
    width: u32,
    height: u32,
    scale: Option<u32>,
) -> Result<(Vec<Color>, u32, u32, u32)> {
    render::enlarge(&diff_image(before, after), width, height, scale)
}

/// レイヤー1枚ぶんの変更。統計は不透明度・表示状態を掛けない生の画素の比較なので、
/// 非表示レイヤーや上のレイヤーに隠れた変更も数える。
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct LayerDiff {
    pub name: String,
    /// "added" / "removed" / "modified"
    pub status: &'static str,
    #[serde(flatten)]
    pub stats: DiffStats,
    /// 表示状態が変わったときだけ [変更前, 変更後]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub visible: Option<[bool; 2]>,
    /// 不透明度が変わったときだけ [変更前, 変更後]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub opacity: Option<[u8; 2]>,
}

/// `diff_checkpoints` の結果。region指定時、合成バッファは切り抜き済みで
/// width/height はその矩形サイズになる。
#[derive(Debug)]
pub struct DiffResult {
    pub stats: DiffStats,
    /// 変更のあったレイヤーだけ(比較先の並び順。削除されたレイヤーは末尾)
    pub layers: Vec<LayerDiff>,
    /// 比較元の合成結果
    pub before: Vec<Color>,
    /// 比較先の合成結果
    pub after: Vec<Color>,
    pub width: u32,
    pub height: u32,
}

/// checkpoint `from` と `to`(省略時は現在)の可視レイヤー合成結果を比較する。
/// 比較対象は双方とも「それぞれの時点のアクティブフレーム」。
/// `region` 指定時はその矩形内だけを比較し、bboxは絶対座標で返す。
pub fn diff_checkpoints(
    project: &Project,
    from: &str,
    to: Option<&str>,
    region: Option<&str>,
) -> Result<DiffResult> {
    let rect = project.resolve_region(region)?;
    let from = project.checkpoint(from)?.active_frame_ref();
    let to = match to {
        Some(name) => project.checkpoint(name)?.active_frame_ref(),
        None => project.active_frame_ref(),
    };
    let (w, h) = (project.width, project.height);
    let crop = |pixels: Vec<Color>| match rect {
        Some(r) => render::crop_pixels(&pixels, w, r),
        None => pixels,
    };
    let (width, height) = rect.map_or((w, h), |r| (r.width, r.height));
    let stats_of = |before: &[Color], after: &[Color]| {
        let mut stats = diff_stats(before, after, width);
        if let (Some(r), Some(bbox)) = (rect, &mut stats.bbox) {
            bbox.x += r.x as u32;
            bbox.y += r.y as u32;
        }
        stats
    };

    // レイヤー名はフレーム内で一意で改名操作も無いため、名前で対応づける(id は削除後に再利用されうる)
    let blank = vec![Color::TRANSPARENT; (width * height) as usize];
    let mut layers = Vec::new();
    for after in &to.layers {
        let before = from.layers.iter().find(|l| l.name == after.name);
        let before_pixels = before.map_or_else(|| blank.clone(), |l| crop(l.pixels.clone()));
        let stats = stats_of(&before_pixels, &crop(after.pixels.clone()));
        let visible = before
            .filter(|b| b.visible != after.visible)
            .map(|b| [b.visible, after.visible]);
        let opacity = before
            .filter(|b| b.opacity != after.opacity)
            .map(|b| [b.opacity, after.opacity]);
        if before.is_none() || stats.changed_pixels > 0 || visible.is_some() || opacity.is_some() {
            layers.push(LayerDiff {
                name: after.name.clone(),
                status: if before.is_none() {
                    "added"
                } else {
                    "modified"
                },
                stats,
                visible,
                opacity,
            });
        }
    }
    for before in &from.layers {
        if !to.layers.iter().any(|l| l.name == before.name) {
            layers.push(LayerDiff {
                name: before.name.clone(),
                status: "removed",
                stats: stats_of(&crop(before.pixels.clone()), &blank),
                visible: None,
                opacity: None,
            });
        }
    }

    let before = crop(render::composite_layers(&from.layers, w, h));
    let after = crop(render::composite_layers(&to.layers, w, h));
    Ok(DiffResult {
        stats: stats_of(&before, &after),
        layers,
        before,
        after,
        width,
        height,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const R: Color = Color::rgb(255, 0, 0);
    const G: Color = Color::rgb(0, 255, 0);
    const T: Color = Color::TRANSPARENT;

    #[test]
    fn classify_counts() {
        // [T→R 追加, R→T 削除, R→G 変色, G→G 不変, T→T 不変]
        let before = vec![T, R, R, G, T];
        let after = vec![R, T, G, G, T];
        let s = diff_stats(&before, &after, 5);
        assert_eq!(s.added_pixels, 1);
        assert_eq!(s.removed_pixels, 1);
        assert_eq!(s.recolored_pixels, 1);
        assert_eq!(s.changed_pixels, 3);
        assert_eq!(
            s.bbox,
            Some(BBox {
                x: 0,
                y: 0,
                width: 3,
                height: 1
            })
        );
    }

    #[test]
    fn alpha_only_change_is_recolored() {
        let before = vec![Color::rgba(255, 0, 0, 255)];
        let after = vec![Color::rgba(255, 0, 0, 128)];
        let s = diff_stats(&before, &after, 1);
        assert_eq!(s.recolored_pixels, 1);
    }

    #[test]
    fn no_change_has_null_bbox() {
        let pixels = vec![R, T, G];
        let s = diff_stats(&pixels, &pixels.clone(), 3);
        assert_eq!(s.changed_pixels, 0);
        assert_eq!(s.bbox, None);
    }

    #[test]
    fn bbox_covers_changed_area() {
        let mut before = vec![T; 16];
        let mut after = vec![T; 16];
        after[4 + 1] = R; // (1,1) added
        before[3 * 4 + 2] = G; // (2,3) removed
        let s = diff_stats(&before, &after, 4);
        assert_eq!(
            s.bbox,
            Some(BBox {
                x: 1,
                y: 1,
                width: 2,
                height: 3
            })
        );
    }

    #[test]
    fn image_colors() {
        let before = vec![T, R, R, Color::rgb(255, 255, 255), T];
        let after = vec![R, T, G, Color::rgb(255, 255, 255), T];
        let img = diff_image(&before, &after);
        assert_eq!(img[0], DIFF_ADDED);
        assert_eq!(img[1], DIFF_REMOVED);
        assert_eq!(img[2], DIFF_RECOLORED);
        // 不変の白 → 減光グレー(255 * 0.4 = 102)
        assert_eq!(img[3], Color::rgb(102, 102, 102));
        assert_eq!(img[4], T);
    }

    #[test]
    fn diff_checkpoint_composites() {
        let mut p = Project::new(2, 1, None).unwrap();
        p.checkpoint_save("cp").unwrap();
        p.layers[0].pixels[0] = R;
        // 非表示レイヤーは合成に入らないことも確認
        p.add_layer("hidden", None).unwrap();
        p.layers[1].pixels[1] = G;
        p.set_layer_visible("hidden", false).unwrap();
        let r = diff_checkpoints(&p, "cp", None, None).unwrap();
        assert_eq!((r.width, r.height), (2, 1));
        assert_eq!(r.before, vec![T, T]);
        assert_eq!(r.after, vec![R, T]);
        assert_eq!(r.stats.added_pixels, 1);
        assert_eq!(r.stats.changed_pixels, 1);
        assert_eq!(
            diff_checkpoints(&p, "nope", None, None).unwrap_err().code(),
            "UNKNOWN_CHECKPOINT"
        );
    }

    #[test]
    fn diff_region_restricts_and_offsets_bbox() {
        let mut p = Project::new(8, 8, None).unwrap();
        p.region_define("head", 2, 2, 3, 3).unwrap();
        p.checkpoint_save("cp").unwrap();
        p.layers[0].pixels[3 * 8 + 3] = R; // (3,3) region内
        p.layers[0].pixels[7 * 8 + 7] = G; // (7,7) region外
        let r = diff_checkpoints(&p, "cp", None, Some("head")).unwrap();
        assert_eq!((r.width, r.height), (3, 3));
        assert_eq!(r.before.len(), 9);
        assert_eq!(r.after.len(), 9);
        assert_eq!(r.stats.changed_pixels, 1); // region外の変更は数えない
        assert_eq!(
            r.stats.bbox,
            Some(BBox {
                x: 3,
                y: 3,
                width: 1,
                height: 1
            })
        );
        assert_eq!(
            diff_checkpoints(&p, "cp", None, Some("nope"))
                .unwrap_err()
                .code(),
            "UNKNOWN_REGION"
        );
    }
}
