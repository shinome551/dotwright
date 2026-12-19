use crate::canvas::Layer;
use crate::color::Color;
use crate::error::{PaintError, Result};

/// 描画モード。既定は置換(透明色での消去を可能にするため)。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PaintMode {
    #[default]
    Replace,
    /// alpha over 合成
    Blend,
}

#[inline]
fn in_bounds(width: u32, height: u32, x: i64, y: i64) -> bool {
    x >= 0 && y >= 0 && x < width as i64 && y < height as i64
}

/// 行優先ピクセルバッファのインデックス。境界チェック済みの座標にのみ使う。
#[inline]
pub(crate) fn idx(width: u32, x: i64, y: i64) -> usize {
    (y as u64 * width as u64 + x as u64) as usize
}

/// 1ピクセル書き込み(境界チェックなし)。実際に値が変わったら true。
#[inline]
pub(crate) fn put(
    layer: &mut Layer,
    width: u32,
    x: i64,
    y: i64,
    color: Color,
    mode: PaintMode,
) -> bool {
    let i = idx(width, x, y);
    let old = layer.pixels[i];
    let new = match mode {
        PaintMode::Replace => color,
        PaintMode::Blend => color.over(old, 255),
    };
    layer.pixels[i] = new;
    old != new
}

/// `draw pixel`。範囲外は OUT_OF_BOUNDS。
pub fn set_pixel(
    layer: &mut Layer,
    width: u32,
    height: u32,
    x: i64,
    y: i64,
    color: Color,
    mode: PaintMode,
) -> Result<u64> {
    check_point(width, height, x, y)?;
    Ok(put(layer, width, x, y, color, mode) as u64)
}

/// `get pixel`(単一レイヤー)。範囲外は OUT_OF_BOUNDS。
pub fn get_pixel(layer: &Layer, width: u32, height: u32, x: i64, y: i64) -> Result<Color> {
    check_point(width, height, x, y)?;
    Ok(layer.pixels[idx(width, x, y)])
}

pub fn check_point(width: u32, height: u32, x: i64, y: i64) -> Result<()> {
    if !in_bounds(width, height, x, y) {
        return Err(PaintError::out_of_bounds(format!(
            "point ({x}, {y}) is outside canvas {width}x{height}"
        )));
    }
    Ok(())
}

/// 座標指定の許容範囲。これを超える値は i64 演算のオーバーフローや
/// 事実上終了しない走査を招くため INVALID_ARGUMENT で拒否する。
pub const MAX_COORD: i64 = 1 << 20;

pub fn check_coord_range(coords: &[i64]) -> Result<()> {
    for &c in coords {
        if !(-MAX_COORD..=MAX_COORD).contains(&c) {
            return Err(PaintError::invalid_argument(format!(
                "coordinate {c} exceeds allowed range +-{MAX_COORD}"
            )));
        }
    }
    Ok(())
}

/// Bresenham 線分。始点・終点を含む。キャンバス外の部分はクリップする。
#[allow(clippy::too_many_arguments)]
pub fn draw_line(
    layer: &mut Layer,
    width: u32,
    height: u32,
    x1: i64,
    y1: i64,
    x2: i64,
    y2: i64,
    color: Color,
    mode: PaintMode,
) -> Result<u64> {
    check_coord_range(&[x1, y1, x2, y2])?;
    let (mut x, mut y) = (x1, y1);
    let dx = (x2 - x1).abs();
    let dy = -(y2 - y1).abs();
    let sx = if x1 < x2 { 1 } else { -1 };
    let sy = if y1 < y2 { 1 } else { -1 };
    let mut err = dx + dy;
    let mut changed = 0u64;
    loop {
        if in_bounds(width, height, x, y) && put(layer, width, x, y, color, mode) {
            changed += 1;
        }
        if x == x2 && y == y2 {
            break;
        }
        let e2 = 2 * err;
        if e2 >= dy {
            err += dy;
            x += sx;
        }
        if e2 <= dx {
            err += dx;
            y += sy;
        }
    }
    Ok(changed)
}

/// 矩形(枠線 / fill)。キャンバス外にはみ出す部分はクリップし、
/// 完全に範囲外なら changed_pixels: 0 を返す(エラーにしない)。
#[allow(clippy::too_many_arguments)]
pub fn draw_rect(
    layer: &mut Layer,
    width: u32,
    height: u32,
    x: i64,
    y: i64,
    rect_w: u32,
    rect_h: u32,
    color: Color,
    fill: bool,
    mode: PaintMode,
) -> Result<u64> {
    if rect_w == 0 || rect_h == 0 {
        return Err(PaintError::invalid_argument(
            "rect width/height must be >= 1",
        ));
    }
    // x が i64::MAX 近傍でもクリップ動作(changed 0)を保つため飽和加算にする
    let x2 = x.saturating_add(rect_w as i64 - 1);
    let y2 = y.saturating_add(rect_h as i64 - 1);
    let mut changed = 0u64;
    for py in y.max(0)..=y2.min(height as i64 - 1) {
        for px in x.max(0)..=x2.min(width as i64 - 1) {
            let on_border = px == x || px == x2 || py == y || py == y2;
            if (fill || on_border) && put(layer, width, px, py, color, mode) {
                changed += 1;
            }
        }
    }
    Ok(changed)
}

/// 開始点から4連結でたどれる、`inside` を満たすピクセルのマスク(スキャンライン方式)。
/// 開始点が範囲外なら OUT_OF_BOUNDS。
pub fn flood_region(
    width: u32,
    height: u32,
    x: i64,
    y: i64,
    inside: impl Fn(usize) -> bool,
) -> Result<Vec<bool>> {
    check_point(width, height, x, y)?;
    let (w, h) = (width as i64, height as i64);
    let mut region = vec![false; width as usize * height as usize];
    let mut stack = vec![(x, y)];
    while let Some((sx, sy)) = stack.pop() {
        let open = |region: &[bool], px: i64, py: i64| {
            let i = idx(width, px, py);
            !region[i] && inside(i)
        };
        if !open(&region, sx, sy) {
            continue;
        }
        // 現在行で続く範囲(スパン)を求めて一括で加える
        let mut left = sx;
        while left > 0 && open(&region, left - 1, sy) {
            left -= 1;
        }
        let mut right = sx;
        while right + 1 < w && open(&region, right + 1, sy) {
            right += 1;
        }
        for px in left..=right {
            region[idx(width, px, sy)] = true;
        }
        // 上下の行からスパンに接する連続区間の先頭を積む
        for ny in [sy - 1, sy + 1] {
            if ny < 0 || ny >= h {
                continue;
            }
            let mut px = left;
            while px <= right {
                if open(&region, px, ny) {
                    stack.push((px, ny));
                    while px <= right && open(&region, px, ny) {
                        px += 1;
                    }
                } else {
                    px += 1;
                }
            }
        }
    }
    Ok(region)
}

/// 領域を `steps` ピクセル(斜めを含む)広げる。`allowed` を満たすピクセルだけをたどる。
pub fn grow_region(
    region: &mut [bool],
    width: u32,
    height: u32,
    steps: u32,
    allowed: impl Fn(usize) -> bool,
) {
    let (w, h) = (width as i64, height as i64);
    let mut front: Vec<usize> = (0..region.len()).filter(|&i| region[i]).collect();
    for _ in 0..steps {
        let mut next = Vec::new();
        for &i in &front {
            let (x, y) = (i as i64 % w, i as i64 / w);
            for ny in (y - 1).max(0)..=(y + 1).min(h - 1) {
                for nx in (x - 1).max(0)..=(x + 1).min(w - 1) {
                    let n = idx(width, nx, ny);
                    if !region[n] && allowed(n) {
                        region[n] = true;
                        next.push(n);
                    }
                }
            }
        }
        front = next;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const R: Color = Color::rgb(255, 0, 0);
    const B: Color = Color::rgb(0, 0, 255);
    const T: Color = Color::TRANSPARENT;

    fn layer(w: u32, h: u32) -> Layer {
        Layer::new(0, "test", w, h)
    }

    fn grid(layer: &Layer, w: u32) -> Vec<Vec<Color>> {
        layer
            .pixels
            .chunks(w as usize)
            .map(|r| r.to_vec())
            .collect()
    }

    #[test]
    fn set_and_get_pixel() {
        let mut l = layer(4, 4);
        assert_eq!(
            set_pixel(&mut l, 4, 4, 1, 2, R, PaintMode::Replace).unwrap(),
            1
        );
        assert_eq!(get_pixel(&l, 4, 4, 1, 2).unwrap(), R);
        // 同色再描画は changed 0
        assert_eq!(
            set_pixel(&mut l, 4, 4, 1, 2, R, PaintMode::Replace).unwrap(),
            0
        );
    }

    #[test]
    fn pixel_out_of_bounds() {
        let mut l = layer(4, 4);
        for (x, y) in [(4, 0), (0, 4), (-1, 0), (0, -1)] {
            let e = set_pixel(&mut l, 4, 4, x, y, R, PaintMode::Replace).unwrap_err();
            assert_eq!(e.code(), "OUT_OF_BOUNDS");
        }
        assert_eq!(
            get_pixel(&l, 4, 4, 9, 0).unwrap_err().code(),
            "OUT_OF_BOUNDS"
        );
    }

    #[test]
    fn blend_mode_composites() {
        let mut l = layer(2, 1);
        set_pixel(&mut l, 2, 1, 0, 0, Color::rgb(0, 0, 0), PaintMode::Replace).unwrap();
        set_pixel(
            &mut l,
            2,
            1,
            0,
            0,
            Color::rgba(255, 255, 255, 128),
            PaintMode::Blend,
        )
        .unwrap();
        let c = get_pixel(&l, 2, 1, 0, 0).unwrap();
        assert!(c.r > 100 && c.r < 160, "blended value, got {c:?}");
        // Replace なら半透明色がそのまま入る
        set_pixel(
            &mut l,
            2,
            1,
            1,
            0,
            Color::rgba(255, 255, 255, 128),
            PaintMode::Replace,
        )
        .unwrap();
        assert_eq!(get_pixel(&l, 2, 1, 1, 0).unwrap().a, 128);
    }

    #[test]
    fn line_horizontal() {
        let mut l = layer(5, 3);
        let changed = draw_line(&mut l, 5, 3, 0, 1, 4, 1, R, PaintMode::Replace).unwrap();
        assert_eq!(changed, 5);
        let g = grid(&l, 5);
        assert_eq!(g[1], vec![R; 5]);
        assert_eq!(g[0], vec![T; 5]);
    }

    #[test]
    fn line_diagonal() {
        let mut l = layer(4, 4);
        let changed = draw_line(&mut l, 4, 4, 0, 0, 3, 3, R, PaintMode::Replace).unwrap();
        assert_eq!(changed, 4);
        for i in 0..4 {
            assert_eq!(get_pixel(&l, 4, 4, i, i).unwrap(), R);
        }
    }

    #[test]
    fn line_single_point_and_clip() {
        let mut l = layer(4, 4);
        assert_eq!(
            draw_line(&mut l, 4, 4, 2, 2, 2, 2, R, PaintMode::Replace).unwrap(),
            1
        );
        // 範囲外へ伸びる線はクリップ
        let changed = draw_line(&mut l, 4, 4, 0, 0, 7, 0, B, PaintMode::Replace).unwrap();
        assert_eq!(changed, 4);
    }

    #[test]
    fn rect_outline() {
        let mut l = layer(5, 5);
        let changed = draw_rect(&mut l, 5, 5, 1, 1, 3, 3, R, false, PaintMode::Replace).unwrap();
        assert_eq!(changed, 8);
        assert_eq!(get_pixel(&l, 5, 5, 2, 2).unwrap(), T); // 中央は塗らない
        assert_eq!(get_pixel(&l, 5, 5, 1, 1).unwrap(), R);
        assert_eq!(get_pixel(&l, 5, 5, 3, 3).unwrap(), R);
    }

    #[test]
    fn rect_fill_and_clip() {
        let mut l = layer(4, 4);
        let changed = draw_rect(&mut l, 4, 4, 2, 2, 4, 4, R, true, PaintMode::Replace).unwrap();
        assert_eq!(changed, 4); // 右下 2x2 のみキャンバス内
        assert_eq!(get_pixel(&l, 4, 4, 3, 3).unwrap(), R);
        assert_eq!(get_pixel(&l, 4, 4, 1, 1).unwrap(), T);
    }

    #[test]
    fn rect_fully_outside_is_zero() {
        let mut l = layer(4, 4);
        let changed = draw_rect(&mut l, 4, 4, 10, 10, 2, 2, R, true, PaintMode::Replace).unwrap();
        assert_eq!(changed, 0);
        let changed = draw_rect(&mut l, 4, 4, -5, -5, 3, 3, R, true, PaintMode::Replace).unwrap();
        assert_eq!(changed, 0);
    }

    #[test]
    fn rect_outline_clipped_draws_only_border() {
        let mut l = layer(4, 4);
        // 枠線矩形が右へはみ出す: キャンバス内に残るのは上下辺の一部と左辺
        let changed = draw_rect(&mut l, 4, 4, 2, 0, 4, 4, R, false, PaintMode::Replace).unwrap();
        // 上辺 y=0: x=2,3 / 下辺 y=3: x=2,3 / 左辺 x=2: y=1,2
        assert_eq!(changed, 6);
        assert_eq!(get_pixel(&l, 4, 4, 3, 1).unwrap(), T); // 枠内部
    }

    #[test]
    fn line_rejects_extreme_coordinates() {
        // MAX_COORD 超えはオーバーフローや事実上無限の走査を招くため拒否
        let mut l = layer(4, 4);
        for (x1, y1, x2, y2) in [
            (0, 0, i64::MAX, 0),
            (0, 0, i64::MIN, 5),
            (MAX_COORD + 1, 0, 0, 0),
        ] {
            let e = draw_line(&mut l, 4, 4, x1, y1, x2, y2, R, PaintMode::Replace).unwrap_err();
            assert_eq!(e.code(), "INVALID_ARGUMENT");
        }
        // 境界値は許可(全域キャンバス外なので changed 0)
        let changed = draw_line(
            &mut l,
            4,
            4,
            MAX_COORD,
            MAX_COORD,
            MAX_COORD,
            MAX_COORD,
            R,
            PaintMode::Replace,
        )
        .unwrap();
        assert_eq!(changed, 0);
    }

    #[test]
    fn rect_extreme_origin_clips_without_overflow() {
        // x + width が i64::MAX を超えてもパニックせずクリップ(changed 0)
        let mut l = layer(4, 4);
        let changed = draw_rect(
            &mut l,
            4,
            4,
            i64::MAX,
            0,
            1000,
            1,
            R,
            true,
            PaintMode::Replace,
        )
        .unwrap();
        assert_eq!(changed, 0);
    }

    #[test]
    fn rect_zero_size_is_error() {
        let mut l = layer(4, 4);
        let e = draw_rect(&mut l, 4, 4, 0, 0, 0, 2, R, true, PaintMode::Replace).unwrap_err();
        assert_eq!(e.code(), "INVALID_ARGUMENT");
    }

    /// 開始点と同色の領域を塗り、変わった数を返す。
    fn flood_fill(l: &mut Layer, w: u32, h: u32, x: i64, y: i64, c: Color) -> Result<u64> {
        let target = get_pixel(l, w, h, x, y)?;
        let region = flood_region(w, h, x, y, |i| l.pixels[i] == target)?;
        let mut changed = 0;
        for (p, _) in l.pixels.iter_mut().zip(&region).filter(|(_, r)| **r) {
            changed += (*p != c) as u64;
            *p = c;
        }
        Ok(changed)
    }

    #[test]
    fn flood_fill_basic() {
        let mut l = layer(4, 4);
        // 縦の仕切り線を引いて左右に分割
        draw_line(&mut l, 4, 4, 2, 0, 2, 3, R, PaintMode::Replace).unwrap();
        let changed = flood_fill(&mut l, 4, 4, 0, 0, B).unwrap();
        assert_eq!(changed, 8); // 左側 2x4
        assert_eq!(get_pixel(&l, 4, 4, 1, 3).unwrap(), B);
        assert_eq!(get_pixel(&l, 4, 4, 3, 0).unwrap(), T); // 右側は不変
        assert_eq!(get_pixel(&l, 4, 4, 2, 1).unwrap(), R); // 仕切りは不変
    }

    #[test]
    fn flood_fill_is_4_connected() {
        let mut l = layer(3, 3);
        // 斜めだけ接する2マス: (0,0) と (1,1)。斜めは連結しない
        set_pixel(&mut l, 3, 3, 0, 0, R, PaintMode::Replace).unwrap();
        set_pixel(&mut l, 3, 3, 1, 1, R, PaintMode::Replace).unwrap();
        let changed = flood_fill(&mut l, 3, 3, 0, 0, B).unwrap();
        assert_eq!(changed, 1);
        assert_eq!(get_pixel(&l, 3, 3, 1, 1).unwrap(), R);
    }

    #[test]
    fn flood_fill_same_color_is_zero() {
        let mut l = layer(3, 3);
        assert_eq!(flood_fill(&mut l, 3, 3, 0, 0, T).unwrap(), 0);
    }

    #[test]
    fn flood_fill_out_of_bounds() {
        let mut l = layer(3, 3);
        assert_eq!(
            flood_fill(&mut l, 3, 3, 3, 0, B).unwrap_err().code(),
            "OUT_OF_BOUNDS"
        );
    }

    #[test]
    fn flood_fill_u_shape() {
        // スキャンラインが折り返し形状を正しく埋めるか
        let mut l = layer(5, 3);
        // 中央に壁: (2,0), (2,1)。下段はつながる
        set_pixel(&mut l, 5, 3, 2, 0, R, PaintMode::Replace).unwrap();
        set_pixel(&mut l, 5, 3, 2, 1, R, PaintMode::Replace).unwrap();
        let changed = flood_fill(&mut l, 5, 3, 0, 0, B).unwrap();
        assert_eq!(changed, 13); // 15 - 壁2
        assert_eq!(get_pixel(&l, 5, 3, 4, 0).unwrap(), B); // 壁の向こう側も下経由で到達
    }
}
