use serde::{Deserialize, Serialize};

use crate::canvas::Layer;
use crate::color::Color;
use crate::draw::{idx, MAX_COORD};
use crate::error::{PaintError, Result};
use crate::project::Project;

/// region 系コマンドの対象矩形。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct Rect {
    pub x: i64,
    pub y: i64,
    pub width: u32,
    pub height: u32,
}

impl Rect {
    pub fn new(x: i64, y: i64, width: u32, height: u32) -> Rect {
        Rect {
            x,
            y,
            width,
            height,
        }
    }
}

/// 名前付きregion(semantic region): エージェントが意味的領域(頭・体など)を
/// bboxとして登録し、以後は座標の代わりに名前で参照する。
/// 自動認識は行わず、登録は常にエージェント側の責任(extend.md §9.3)。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct NamedRegion {
    pub name: String,
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
}

impl NamedRegion {
    pub fn rect(&self) -> Rect {
        Rect::new(self.x as i64, self.y as i64, self.width, self.height)
    }
}

/// 名前付きregionの登録・参照。undo履歴外のメタデータであり、
/// checkpoint restore でも変化しない。ピクセルを動かしてもbboxは追従しない(静的)。
impl Project {
    /// 登録する。checkpoint save と同様に同名は上書き。矩形はキャンバス内必須。
    pub fn region_define(
        &mut self,
        name: &str,
        x: i64,
        y: i64,
        width: u32,
        height: u32,
    ) -> Result<&NamedRegion> {
        if name.is_empty() {
            return Err(PaintError::invalid_argument(
                "region name must not be empty",
            ));
        }
        check_rect(
            self.width,
            self.height,
            Rect::new(x, y, width, height),
            &format!("region '{name}'"),
        )?;
        let region = NamedRegion {
            name: name.to_string(),
            x: x as u32,
            y: y as u32,
            width,
            height,
        };
        match self.regions.iter().position(|r| r.name == name) {
            Some(i) => {
                self.regions[i] = region;
                Ok(&self.regions[i])
            }
            None => {
                self.regions.push(region);
                Ok(self.regions.last().expect("just pushed"))
            }
        }
    }

    pub fn region_undefine(&mut self, name: &str) -> Result<()> {
        let i = self
            .regions
            .iter()
            .position(|r| r.name == name)
            .ok_or_else(|| PaintError::UnknownRegion { name: name.into() })?;
        self.regions.remove(i);
        Ok(())
    }

    /// `--region` の値を解決する。登録名が優先で、無ければ座標 `x,y,width,height` とみなす
    /// (登録せずにその場の矩形を指定する用途)。
    pub fn named_region(&self, spec: &str) -> Result<NamedRegion> {
        if let Some(r) = self.regions.iter().find(|r| r.name == spec) {
            return Ok(r.clone());
        }
        let rect =
            parse_rect(spec).ok_or_else(|| PaintError::UnknownRegion { name: spec.into() })?;
        check_rect(self.width, self.height, rect, &format!("region '{spec}'"))?;
        Ok(NamedRegion {
            name: spec.to_string(),
            x: rect.x as u32,
            y: rect.y as u32,
            width: rect.width,
            height: rect.height,
        })
    }

    /// `--region <名前 | x,y,w,h>` 型の省略可能引数を Rect へ解決する共通ヘルパー。
    pub fn resolve_region(&self, name: Option<&str>) -> Result<Option<Rect>> {
        name.map(|n| self.named_region(n).map(|r| r.rect()))
            .transpose()
    }
}

/// `x,y,width,height` 形式を矩形として読む。形式が違えば None。
fn parse_rect(spec: &str) -> Option<Rect> {
    let mut parts = spec.split(',').map(str::trim);
    let rect = Rect::new(
        parts.next()?.parse().ok()?,
        parts.next()?.parse().ok()?,
        parts.next()?.parse().ok()?,
        parts.next()?.parse().ok()?,
    );
    parts.next().is_none().then_some(rect)
}

/// region 系共通の境界チェック: 矩形全体がキャンバス内に収まらなければ OUT_OF_BOUNDS。
/// 部分クリップはしない(エージェントに座標間違いを明示するため)。
pub fn check_rect(canvas_w: u32, canvas_h: u32, rect: Rect, what: &str) -> Result<()> {
    if rect.width == 0 || rect.height == 0 {
        return Err(PaintError::invalid_argument(format!(
            "{what} width/height must be >= 1"
        )));
    }
    // 加算だと rect.x が i64::MAX 近傍のときオーバーフローするため減算形で比較する
    if rect.x < 0
        || rect.y < 0
        || rect.x > canvas_w as i64 - rect.width as i64
        || rect.y > canvas_h as i64 - rect.height as i64
    {
        return Err(PaintError::out_of_bounds(format!(
            "{what} ({}, {}) {}x{} does not fit in canvas {canvas_w}x{canvas_h}",
            rect.x, rect.y, rect.width, rect.height
        )));
    }
    Ok(())
}

/// 矩形内のピクセルを読み出して行優先バッファにする。
fn read_rect(layer: &Layer, canvas_w: u32, rect: Rect) -> Vec<Color> {
    let mut buf = Vec::with_capacity((rect.width * rect.height) as usize);
    for dy in 0..rect.height as i64 {
        for dx in 0..rect.width as i64 {
            buf.push(layer.pixels[idx(canvas_w, rect.x + dx, rect.y + dy)]);
        }
    }
    buf
}

fn write_rect(
    layer: &mut Layer,
    canvas_w: u32,
    to_x: i64,
    to_y: i64,
    rect_w: u32,
    rect_h: u32,
    buf: &[Color],
) -> u64 {
    let mut changed = 0u64;
    for dy in 0..rect_h as i64 {
        for dx in 0..rect_w as i64 {
            let i = idx(canvas_w, to_x + dx, to_y + dy);
            let new = buf[(dy * rect_w as i64 + dx) as usize];
            if layer.pixels[i] != new {
                layer.pixels[i] = new;
                changed += 1;
            }
        }
    }
    changed
}

/// `region copy`: 矩形を同一レイヤー内で複製。重なりは事前バッファ経由で安全。
pub fn copy(
    layer: &mut Layer,
    canvas_w: u32,
    canvas_h: u32,
    src: Rect,
    to_x: i64,
    to_y: i64,
) -> Result<u64> {
    check_rect(canvas_w, canvas_h, src, "source rect")?;
    check_rect(
        canvas_w,
        canvas_h,
        Rect::new(to_x, to_y, src.width, src.height),
        "destination rect",
    )?;
    let buf = read_rect(layer, canvas_w, src);
    Ok(write_rect(
        layer, canvas_w, to_x, to_y, src.width, src.height, &buf,
    ))
}

/// `region move`: 複製→移動元透明化の順で処理し、重なりも正しく扱う。
pub fn move_rect(
    layer: &mut Layer,
    canvas_w: u32,
    canvas_h: u32,
    src: Rect,
    to_x: i64,
    to_y: i64,
) -> Result<u64> {
    check_rect(canvas_w, canvas_h, src, "source rect")?;
    check_rect(
        canvas_w,
        canvas_h,
        Rect::new(to_x, to_y, src.width, src.height),
        "destination rect",
    )?;
    let buf = read_rect(layer, canvas_w, src);
    let before = layer.pixels.clone();
    // 移動元を透明化してから移動先に書く(重複領域では移動先の内容が勝つ)
    for dy in 0..src.height as i64 {
        for dx in 0..src.width as i64 {
            layer.pixels[idx(canvas_w, src.x + dx, src.y + dy)] = Color::TRANSPARENT;
        }
    }
    write_rect(layer, canvas_w, to_x, to_y, src.width, src.height, &buf);
    Ok(count_diff(&before, &layer.pixels))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MirrorAxis {
    /// 左右反転
    Horizontal,
    /// 上下反転
    Vertical,
}

/// `region mirror`: 領域省略時はレイヤー全体を反転。
pub fn mirror(
    layer: &mut Layer,
    canvas_w: u32,
    canvas_h: u32,
    axis: MirrorAxis,
    region: Option<Rect>,
) -> Result<u64> {
    let rect = region.unwrap_or(Rect::new(0, 0, canvas_w, canvas_h));
    check_rect(canvas_w, canvas_h, rect, "mirror rect")?;
    let buf = read_rect(layer, canvas_w, rect);
    let (w, h) = (rect.width as i64, rect.height as i64);
    let mut changed = 0u64;
    for dy in 0..h {
        for dx in 0..w {
            let (sx, sy) = match axis {
                MirrorAxis::Horizontal => (w - 1 - dx, dy),
                MirrorAxis::Vertical => (dx, h - 1 - dy),
            };
            let i = idx(canvas_w, rect.x + dx, rect.y + dy);
            let new = buf[(sy * w + sx) as usize];
            if layer.pixels[i] != new {
                layer.pixels[i] = new;
                changed += 1;
            }
        }
    }
    Ok(changed)
}

/// `region recolor`: from に完全一致するピクセルを to に置換。領域省略時はレイヤー全体。
pub fn recolor(
    layer: &mut Layer,
    canvas_w: u32,
    canvas_h: u32,
    from: Color,
    to: Color,
    region: Option<Rect>,
) -> Result<u64> {
    let rect = region.unwrap_or(Rect::new(0, 0, canvas_w, canvas_h));
    check_rect(canvas_w, canvas_h, rect, "recolor rect")?;
    if from == to {
        return Ok(0);
    }
    let mut changed = 0u64;
    for dy in 0..rect.height as i64 {
        for dx in 0..rect.width as i64 {
            let i = idx(canvas_w, rect.x + dx, rect.y + dy);
            if layer.pixels[i] == from {
                layer.pixels[i] = to;
                changed += 1;
            }
        }
    }
    Ok(changed)
}

/// `region scale`: 矩形をnearest neighborで任意サイズに拡縮し、(to_x, to_y) 起点に書き込む。
/// copy と同じく移動元は保持する(不要なら後から透明化する)。重なりは事前バッファ経由で安全。
#[allow(clippy::too_many_arguments)]
pub fn scale(
    layer: &mut Layer,
    canvas_w: u32,
    canvas_h: u32,
    src: Rect,
    to_x: i64,
    to_y: i64,
    to_width: u32,
    to_height: u32,
) -> Result<u64> {
    check_rect(canvas_w, canvas_h, src, "source rect")?;
    check_rect(
        canvas_w,
        canvas_h,
        Rect::new(to_x, to_y, to_width, to_height),
        "destination rect",
    )?;
    let buf = read_rect(layer, canvas_w, src);
    let mut scaled = Vec::with_capacity((to_width as usize) * (to_height as usize));
    for dy in 0..to_height as u64 {
        let sy = dy * src.height as u64 / to_height as u64;
        for dx in 0..to_width as u64 {
            let sx = dx * src.width as u64 / to_width as u64;
            scaled.push(buf[(sy * src.width as u64 + sx) as usize]);
        }
    }
    Ok(write_rect(
        layer, canvas_w, to_x, to_y, to_width, to_height, &scaled,
    ))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Rotation {
    /// 時計回り90度
    R90,
    /// 180度
    R180,
    /// 時計回り270度
    R270,
}

impl Rotation {
    pub fn from_degrees(deg: u32) -> Result<Rotation> {
        match deg {
            90 => Ok(Rotation::R90),
            180 => Ok(Rotation::R180),
            270 => Ok(Rotation::R270),
            _ => Err(PaintError::invalid_argument(format!(
                "rotation must be 90, 180 or 270, got {deg}"
            ))),
        }
    }
}

/// `region rotate`: 時計回りに回転する。領域省略時はレイヤー全体。
/// 90/270度は幅高さが入れ替わるため、回転結果を元矩形の左上起点で配置し、
/// キャンバスに収まらない場合は OUT_OF_BOUNDS。元矩形の残り部分は透明化する。
pub fn rotate(
    layer: &mut Layer,
    canvas_w: u32,
    canvas_h: u32,
    rotation: Rotation,
    region: Option<Rect>,
) -> Result<u64> {
    let rect = region.unwrap_or(Rect::new(0, 0, canvas_w, canvas_h));
    check_rect(canvas_w, canvas_h, rect, "rotate rect")?;
    let (dst_w, dst_h) = match rotation {
        Rotation::R180 => (rect.width, rect.height),
        Rotation::R90 | Rotation::R270 => (rect.height, rect.width),
    };
    check_rect(
        canvas_w,
        canvas_h,
        Rect::new(rect.x, rect.y, dst_w, dst_h),
        "rotated rect",
    )?;
    let buf = read_rect(layer, canvas_w, rect);
    let before = layer.pixels.clone();
    // 元矩形を透明化してから回転結果を左上起点で書き込む
    for dy in 0..rect.height as i64 {
        for dx in 0..rect.width as i64 {
            layer.pixels[idx(canvas_w, rect.x + dx, rect.y + dy)] = Color::TRANSPARENT;
        }
    }
    let (sw, sh) = (rect.width as i64, rect.height as i64);
    for dy in 0..dst_h as i64 {
        for dx in 0..dst_w as i64 {
            let (sx, sy) = match rotation {
                Rotation::R90 => (dy, sh - 1 - dx),
                Rotation::R180 => (sw - 1 - dx, sh - 1 - dy),
                Rotation::R270 => (sw - 1 - dy, dx),
            };
            layer.pixels[idx(canvas_w, rect.x + dx, rect.y + dy)] = buf[(sy * sw + sx) as usize];
        }
    }
    Ok(count_diff(&before, &layer.pixels))
}

/// 中心から離れるにつれて移動量が減る割合の形。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Falloff {
    /// 中心付近と円の縁でなだらかに変わる(smoothstep)
    #[default]
    Smooth,
    /// 距離に比例して減る
    Linear,
}

impl Falloff {
    /// 中心からの距離の割合 `t`(0〜1)での移動量の割合。
    fn weight(self, t: f64) -> f64 {
        let u = (1.0 - t).clamp(0.0, 1.0);
        match self {
            Falloff::Smooth => u * u * (3.0 - 2.0 * u),
            Falloff::Linear => u,
        }
    }
}

/// `region warp` の指定。座標は整数がピクセルの中心。
#[derive(Debug, Clone, Copy)]
pub struct Warp {
    pub x: f64,
    pub y: f64,
    pub radius: f64,
    pub dx: f64,
    pub dy: f64,
    pub falloff: Falloff,
}

/// `region warp`: 円の中の絵を、中心でちょうど (dx, dy)、円の縁で 0 になるように動かす。
///
/// 元の位置 q は q + d * weight(|q - c| / r) へ移る。移動量を半径の半分までに抑えると
/// weight の傾き(最大 1.5 / r)と合わせて縮小写像になり、折り重なりが起きず、
/// 逆写像が反復で求まる。色は最寄りのピクセルからそのまま取るので新しい色は生まれない。
/// 元の位置がキャンバスの外になる所は端のピクセルを延ばす。
pub fn warp(layer: &mut Layer, canvas_w: u32, canvas_h: u32, warp: Warp) -> Result<u64> {
    let Warp {
        x: cx,
        y: cy,
        radius,
        dx,
        dy,
        falloff,
    } = warp;
    let limit = MAX_COORD as f64;
    if [cx, cy, radius, dx, dy]
        .iter()
        .any(|v| !v.is_finite() || v.abs() > limit)
    {
        return Err(PaintError::invalid_argument(format!(
            "warp values must be finite and within +-{MAX_COORD}"
        )));
    }
    if radius <= 0.0 {
        return Err(PaintError::invalid_argument("warp radius must be > 0"));
    }
    let distance = dx.hypot(dy);
    if distance > radius / 2.0 {
        return Err(PaintError::invalid_argument(format!(
            "warp moves {distance:.1}px but radius {radius} allows at most {:.1}px \
             (half the radius, to avoid folding): use radius >= {} or split the move",
            radius / 2.0,
            (distance * 2.0).ceil()
        )));
    }
    let (max_x, max_y) = (canvas_w as i64 - 1, canvas_h as i64 - 1);
    let (x0, x1) = (
        ((cx - radius).ceil() as i64).max(0),
        ((cx + radius).floor() as i64).min(max_x),
    );
    let (y0, y1) = (
        ((cy - radius).ceil() as i64).max(0),
        ((cy + radius).floor() as i64).min(max_y),
    );
    let mut writes = Vec::new();
    for y in y0..=y1 {
        for x in x0..=x1 {
            let p = (x as f64, y as f64);
            if (p.0 - cx).hypot(p.1 - cy) >= radius {
                continue;
            }
            let mut q = p;
            for _ in 0..64 {
                let w = falloff.weight((q.0 - cx).hypot(q.1 - cy) / radius);
                let next = (p.0 - dx * w, p.1 - dy * w);
                let step = (next.0 - q.0).abs().max((next.1 - q.1).abs());
                q = next;
                if step < 1e-6 {
                    break;
                }
            }
            let sx = (q.0.round() as i64).clamp(0, max_x);
            let sy = (q.1.round() as i64).clamp(0, max_y);
            let to = idx(canvas_w, x, y);
            let color = layer.pixels[idx(canvas_w, sx, sy)];
            if layer.pixels[to] != color {
                writes.push((to, color));
            }
        }
    }
    for &(i, color) in &writes {
        layer.pixels[i] = color;
    }
    Ok(writes.len() as u64)
}

fn count_diff(before: &[Color], after: &[Color]) -> u64 {
    before.iter().zip(after).filter(|(a, b)| a != b).count() as u64
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::draw::{draw_rect, get_pixel, PaintMode};

    const R: Color = Color::rgb(255, 0, 0);
    const B: Color = Color::rgb(0, 0, 255);
    const T: Color = Color::TRANSPARENT;

    fn layer_with_rect(w: u32, h: u32, rect: Rect, color: Color) -> Layer {
        let mut l = Layer::new(0, "test", w, h);
        draw_rect(
            &mut l,
            w,
            h,
            rect.x,
            rect.y,
            rect.width,
            rect.height,
            color,
            true,
            PaintMode::Replace,
        )
        .unwrap();
        l
    }

    fn px(l: &Layer, w: u32, h: u32, x: i64, y: i64) -> Color {
        get_pixel(l, w, h, x, y).unwrap()
    }

    #[test]
    fn named_region_define_resolve_undefine() {
        let mut p = Project::new(8, 8, None).unwrap();
        p.region_define("head", 2, 1, 4, 3).unwrap();
        assert_eq!(
            p.named_region("head").unwrap().rect(),
            Rect::new(2, 1, 4, 3)
        );
        assert_eq!(
            p.resolve_region(Some("head")).unwrap(),
            Some(Rect::new(2, 1, 4, 3))
        );
        assert_eq!(p.resolve_region(None).unwrap(), None);
        // 同名は上書き
        p.region_define("head", 0, 0, 2, 2).unwrap();
        assert_eq!(p.regions.len(), 1);
        assert_eq!(
            p.named_region("head").unwrap().rect(),
            Rect::new(0, 0, 2, 2)
        );
        p.region_undefine("head").unwrap();
        assert!(p.regions.is_empty());
        assert_eq!(p.named_region("head").unwrap_err().code(), "UNKNOWN_REGION");
        assert_eq!(
            p.region_undefine("head").unwrap_err().code(),
            "UNKNOWN_REGION"
        );
    }

    #[test]
    fn named_region_define_validates() {
        let mut p = Project::new(8, 8, None).unwrap();
        assert_eq!(
            p.region_define("", 0, 0, 1, 1).unwrap_err().code(),
            "INVALID_ARGUMENT"
        );
        assert_eq!(
            p.region_define("head", 5, 5, 4, 4).unwrap_err().code(),
            "OUT_OF_BOUNDS"
        );
        assert_eq!(
            p.region_define("head", -1, 0, 2, 2).unwrap_err().code(),
            "OUT_OF_BOUNDS"
        );
        assert_eq!(
            p.region_define("head", 0, 0, 0, 1).unwrap_err().code(),
            "INVALID_ARGUMENT"
        );
        assert!(p.regions.is_empty());
    }

    #[test]
    fn copy_basic() {
        let mut l = layer_with_rect(6, 6, Rect::new(0, 0, 2, 2), R);
        let changed = copy(&mut l, 6, 6, Rect::new(0, 0, 2, 2), 3, 3).unwrap();
        assert_eq!(changed, 4);
        assert_eq!(px(&l, 6, 6, 0, 0), R); // 元は残る
        assert_eq!(px(&l, 6, 6, 3, 3), R);
        assert_eq!(px(&l, 6, 6, 4, 4), R);
    }

    #[test]
    fn copy_overlapping_is_safe() {
        // 2x1 の R,B を1つ右へコピー: [R B T] → [R R B]
        let mut l = Layer::new(0, "t", 3, 1);
        l.pixels = vec![R, B, T];
        copy(&mut l, 3, 1, Rect::new(0, 0, 2, 1), 1, 0).unwrap();
        assert_eq!(l.pixels, vec![R, R, B]);
    }

    #[test]
    fn copy_out_of_bounds() {
        let mut l = Layer::new(0, "t", 4, 4);
        // ソースがはみ出す
        let e = copy(&mut l, 4, 4, Rect::new(3, 3, 2, 2), 0, 0).unwrap_err();
        assert_eq!(e.code(), "OUT_OF_BOUNDS");
        // 宛先がはみ出す
        let e = copy(&mut l, 4, 4, Rect::new(0, 0, 2, 2), 3, 3).unwrap_err();
        assert_eq!(e.code(), "OUT_OF_BOUNDS");
    }

    #[test]
    fn copy_extreme_coordinates_are_out_of_bounds() {
        // x + width の加算オーバーフローで境界チェックをすり抜けないこと
        let mut l = Layer::new(0, "t", 4, 4);
        let e = copy(&mut l, 4, 4, Rect::new(i64::MAX, 0, 2, 2), 0, 0).unwrap_err();
        assert_eq!(e.code(), "OUT_OF_BOUNDS");
        let e = copy(&mut l, 4, 4, Rect::new(0, 0, 2, 2), i64::MAX, 0).unwrap_err();
        assert_eq!(e.code(), "OUT_OF_BOUNDS");
    }

    #[test]
    fn move_clears_source() {
        let mut l = layer_with_rect(6, 6, Rect::new(0, 0, 2, 2), R);
        let changed = move_rect(&mut l, 6, 6, Rect::new(0, 0, 2, 2), 4, 4).unwrap();
        assert_eq!(changed, 8); // 元4消滅 + 先4出現
        assert_eq!(px(&l, 6, 6, 0, 0), T);
        assert_eq!(px(&l, 6, 6, 4, 4), R);
        assert_eq!(px(&l, 6, 6, 5, 5), R);
    }

    #[test]
    fn move_overlapping_is_safe() {
        // [R B T] を1つ右へ移動 → [T R B]
        let mut l = Layer::new(0, "t", 3, 1);
        l.pixels = vec![R, B, T];
        move_rect(&mut l, 3, 1, Rect::new(0, 0, 2, 1), 1, 0).unwrap();
        assert_eq!(l.pixels, vec![T, R, B]);
    }

    #[test]
    fn move_to_same_place_changes_nothing() {
        let mut l = layer_with_rect(4, 4, Rect::new(1, 1, 2, 2), R);
        let changed = move_rect(&mut l, 4, 4, Rect::new(1, 1, 2, 2), 1, 1).unwrap();
        assert_eq!(changed, 0);
        assert_eq!(px(&l, 4, 4, 1, 1), R);
    }

    #[test]
    fn mirror_horizontal_whole_layer() {
        // [R B T] → [T B R]
        let mut l = Layer::new(0, "t", 3, 1);
        l.pixels = vec![R, B, T];
        let changed = mirror(&mut l, 3, 1, MirrorAxis::Horizontal, None).unwrap();
        assert_eq!(changed, 2); // 中央は不変
        assert_eq!(l.pixels, vec![T, B, R]);
    }

    #[test]
    fn mirror_vertical_whole_layer() {
        let mut l = Layer::new(0, "t", 1, 3);
        l.pixels = vec![R, B, T];
        mirror(&mut l, 1, 3, MirrorAxis::Vertical, None).unwrap();
        assert_eq!(l.pixels, vec![T, B, R]);
    }

    #[test]
    fn mirror_region_only() {
        // 4x1 のうち左2つだけ反転: [R B T T] → [B R T T]
        let mut l = Layer::new(0, "t", 4, 1);
        l.pixels = vec![R, B, T, T];
        mirror(
            &mut l,
            4,
            1,
            MirrorAxis::Horizontal,
            Some(Rect::new(0, 0, 2, 1)),
        )
        .unwrap();
        assert_eq!(l.pixels, vec![B, R, T, T]);
    }

    #[test]
    fn mirror_region_out_of_bounds() {
        let mut l = Layer::new(0, "t", 4, 4);
        let e = mirror(
            &mut l,
            4,
            4,
            MirrorAxis::Horizontal,
            Some(Rect::new(2, 0, 3, 2)),
        )
        .unwrap_err();
        assert_eq!(e.code(), "OUT_OF_BOUNDS");
    }

    #[test]
    fn recolor_whole_layer() {
        let mut l = Layer::new(0, "t", 3, 1);
        l.pixels = vec![R, B, R];
        let changed = recolor(&mut l, 3, 1, R, B, None).unwrap();
        assert_eq!(changed, 2);
        assert_eq!(l.pixels, vec![B, B, B]);
    }

    #[test]
    fn recolor_region_only_and_exact_match() {
        let mut l = Layer::new(0, "t", 4, 1);
        let half_r = Color::rgba(255, 0, 0, 128);
        l.pixels = vec![R, half_r, R, R];
        // 左3つの領域のみ、完全一致(alpha込み)のみ置換
        let changed = recolor(&mut l, 4, 1, R, B, Some(Rect::new(0, 0, 3, 1))).unwrap();
        assert_eq!(changed, 2);
        assert_eq!(l.pixels, vec![B, half_r, B, R]);
    }

    #[test]
    fn rotate_90_square() {
        // [R B]      [T R]
        // [T T]  →   [T B]
        let mut l = Layer::new(0, "t", 2, 2);
        l.pixels = vec![R, B, T, T];
        let changed = rotate(&mut l, 2, 2, Rotation::R90, None).unwrap();
        assert_eq!(l.pixels, vec![T, R, T, B]);
        assert!(changed > 0);
    }

    #[test]
    fn rotate_180() {
        let mut l = Layer::new(0, "t", 3, 1);
        l.pixels = vec![R, B, T];
        rotate(&mut l, 3, 1, Rotation::R180, None).unwrap();
        assert_eq!(l.pixels, vec![T, B, R]);
    }

    #[test]
    fn rotate_270_square() {
        // [R B]      [B T]
        // [T T]  →   [R T]
        let mut l = Layer::new(0, "t", 2, 2);
        l.pixels = vec![R, B, T, T];
        rotate(&mut l, 2, 2, Rotation::R270, None).unwrap();
        assert_eq!(l.pixels, vec![B, T, R, T]);
    }

    #[test]
    fn rotate_90_non_square_region_repositions() {
        // 4x4キャンバスに 2x1 の [R B] を (0,0) に置き、90度回転 → 1x2 が左上起点
        let mut l = Layer::new(0, "t", 4, 4);
        l.pixels[0] = R;
        l.pixels[1] = B;
        let changed = rotate(&mut l, 4, 4, Rotation::R90, Some(Rect::new(0, 0, 2, 1))).unwrap();
        // dst(0,0)=src(0,0)=R, dst(0,1)=src(1,0)=B、元の(1,0)は透明化
        assert_eq!(l.pixels[0], R);
        assert_eq!(l.pixels[4], B);
        assert_eq!(l.pixels[1], T);
        assert_eq!(changed, 2); // (1,0): B→T, (0,1): T→B
    }

    #[test]
    fn rotate_90_not_fitting_is_error() {
        // 3x2 キャンバス全体の90度回転は 2x3 が必要 → 収まらない
        let mut l = Layer::new(0, "t", 3, 2);
        let e = rotate(&mut l, 3, 2, Rotation::R90, None).unwrap_err();
        assert_eq!(e.code(), "OUT_OF_BOUNDS");
        // 右端の 1x2 領域を90度回転 → 2x1 が右へはみ出す
        let mut l = Layer::new(0, "t", 3, 2);
        let e = rotate(&mut l, 3, 2, Rotation::R90, Some(Rect::new(2, 0, 1, 2))).unwrap_err();
        assert_eq!(e.code(), "OUT_OF_BOUNDS");
    }

    #[test]
    fn rotation_from_degrees() {
        assert_eq!(Rotation::from_degrees(90).unwrap(), Rotation::R90);
        assert_eq!(
            Rotation::from_degrees(45).unwrap_err().code(),
            "INVALID_ARGUMENT"
        );
    }

    #[test]
    fn scale_up_integer_factor() {
        // 2x1 の [R B] を (0,2) へ 4x2 に拡大 → 各ピクセルが2x2ブロックになる
        let mut l = Layer::new(0, "t", 4, 4);
        l.pixels[0] = R;
        l.pixels[1] = B;
        let changed = scale(&mut l, 4, 4, Rect::new(0, 0, 2, 1), 0, 2, 4, 2).unwrap();
        assert_eq!(changed, 8);
        // 移動元は保持される(copy型)
        assert_eq!(px(&l, 4, 4, 0, 0), R);
        assert_eq!(px(&l, 4, 4, 1, 0), B);
        for y in 2..4 {
            assert_eq!(px(&l, 4, 4, 0, y), R);
            assert_eq!(px(&l, 4, 4, 1, y), R);
            assert_eq!(px(&l, 4, 4, 2, y), B);
            assert_eq!(px(&l, 4, 4, 3, y), B);
        }
    }

    #[test]
    fn scale_down_picks_nearest() {
        // 4x1 の [R R B B] を 2x1 に縮小 → sx = dx*4/2 = 0,2 → [R B]
        let mut l = Layer::new(0, "t", 4, 2);
        l.pixels[0] = R;
        l.pixels[1] = R;
        l.pixels[2] = B;
        l.pixels[3] = B;
        scale(&mut l, 4, 2, Rect::new(0, 0, 4, 1), 0, 1, 2, 1).unwrap();
        assert_eq!(px(&l, 4, 2, 0, 1), R);
        assert_eq!(px(&l, 4, 2, 1, 1), B);
        assert_eq!(px(&l, 4, 2, 2, 1), T);
    }

    #[test]
    fn scale_non_uniform_and_overlap_is_safe() {
        // 自身と重なる宛先でも事前バッファで正しく処理される
        // 2x2 の左上Rのみ → 同位置に4x4へ拡大: 全域が元(0,0)〜(1,1)の複製
        let mut l = Layer::new(0, "t", 4, 4);
        l.pixels[0] = R;
        scale(&mut l, 4, 4, Rect::new(0, 0, 2, 2), 0, 0, 4, 4).unwrap();
        // sx,sy = d*2/4 = 0,0,1,1 → 左上2x2がR、他は元の透明
        for y in 0..4i64 {
            for x in 0..4i64 {
                let expect = if x < 2 && y < 2 { R } else { T };
                assert_eq!(px(&l, 4, 4, x, y), expect, "({x},{y})");
            }
        }
    }

    #[test]
    fn scale_out_of_bounds_and_zero_size() {
        let mut l = Layer::new(0, "t", 4, 4);
        // 宛先がはみ出す
        let e = scale(&mut l, 4, 4, Rect::new(0, 0, 2, 2), 2, 2, 3, 3).unwrap_err();
        assert_eq!(e.code(), "OUT_OF_BOUNDS");
        // 宛先サイズ0
        let e = scale(&mut l, 4, 4, Rect::new(0, 0, 2, 2), 0, 0, 0, 2).unwrap_err();
        assert_eq!(e.code(), "INVALID_ARGUMENT");
        // ソースがはみ出す
        let e = scale(&mut l, 4, 4, Rect::new(3, 3, 2, 2), 0, 0, 2, 2).unwrap_err();
        assert_eq!(e.code(), "OUT_OF_BOUNDS");
    }

    #[test]
    fn recolor_transparent_pixels() {
        // 透明→色 の置換も可能(消しすぎた部分の復元用途)
        let mut l = Layer::new(0, "t", 2, 1);
        l.pixels = vec![T, R];
        let changed = recolor(&mut l, 2, 1, T, B, None).unwrap();
        assert_eq!(changed, 1);
        assert_eq!(l.pixels, vec![B, R]);
    }
}
