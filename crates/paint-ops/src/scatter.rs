//! 散布 `draw scatter`(issue #19): スタンプを領域内へシード固定の乱数で散らす。
//! `--grid` 指定時は乱数で散らさず、格子状に敷き詰める(模様塗り)。

use std::collections::BTreeMap;

use paint_core::canvas::Layer;
use paint_core::draw::{self, PaintMode};
use paint_core::region::Rect;
use paint_core::scatter::{pick_points, Rng};
use paint_core::{Color, PaintError, Project, Result};
use serde_json::{json, Value};

use crate::args::DrawScatterArgs;
use crate::mirror::draw_mirrored;
use crate::pixelmap::{split_rows, SKIP_CHAR};
use crate::util::{changed_data, paint_mode, resolve_draw_color};

/// 1回で散らせる数の上限。
const MAX_COUNT: usize = 100_000;
/// 格子配置で描く画素数(升目の数 × 型の画素数)の上限。
const MAX_GRID_COST: u64 = 400_000_000;
/// スタンプの縦横の上限。
const MAX_STAMP_SIZE: usize = 64;
/// 凡例で候補の色を区切る文字。
const COLOR_SEPARATOR: char = '|';

/// 描く画素だけを持つスタンプ(位置と、凡例の色の候補)。
struct Stamp<'a> {
    width: i64,
    height: i64,
    cells: Vec<(i64, i64, &'a [Color])>,
}

/// 引数をすべて検証してから描くので、エラー時はレイヤーを変えない。
pub fn scatter(p: &mut Project, a: DrawScatterArgs, warnings: &mut Vec<String>) -> Result<Value> {
    let colors = legend_colors(p, &a, warnings)?;
    let variants = color_variants(&colors)?;
    let stamps = a
        .stamp
        .iter()
        .enumerate()
        .map(|(i, map)| parse_stamp(i, map, &colors))
        .collect::<Result<Vec<_>>>()?;
    // 何も描かない型は、ほかの型に混ぜて隙間を作る用途で許す
    if stamps.iter().all(|s| s.cells.is_empty()) {
        return Err(PaintError::invalid_argument(
            "specify at least one stamp that draws something",
        ));
    }

    let (w, h) = (p.width, p.height);
    let rect = match &a.region {
        Some(spec) => p.named_region(spec)?.rect(),
        None => Rect::new(0, 0, w, h),
    };
    let mask_layer = match &a.mask_layer {
        Some(name) => Some(&p.layers[p.layer_index_by_name(name)?]),
        None => None,
    };
    let mut allowed = vec![false; w as usize * h as usize];
    let mut area = Vec::new();
    for y in rect.y as u32..rect.y as u32 + rect.height {
        for x in rect.x as u32..rect.x as u32 + rect.width {
            let i = (y * w + x) as usize;
            if mask_layer.is_none_or(|l| !l.pixels[i].is_transparent()) {
                allowed[i] = true;
                area.push((x, y));
            }
        }
    }

    let grid = Grid::resolve(&a)?;
    if area.is_empty() {
        warnings.push("the target area is empty (mask layer has no opaque pixels there)".into());
    }
    let brush = Brush {
        stamps: &stamps,
        variants,
        flip_x: a.flip_x,
        flip_y: a.flip_y,
        rotate: a.rotate,
        mode: paint_mode(a.blend),
        width: w,
        height: h,
        allowed: &allowed,
    };
    // 描く範囲は上で決めてあるので、深度つきの描画が一時バッファに描いても変わらない
    // (mask_layer も上で反映済みなので渡さない)
    draw_mirrored(
        p,
        None,
        &None,
        &a.depth,
        a.blend,
        warnings,
        |p, warnings| {
            let (placed, requested, changed);
            if let Some(grid) = &grid {
                let tiles = grid.tiles(rect, &stamps)?;
                let layer = p.active_layer_mut();
                let before = layer.pixels.clone();
                let mut n = 0;
                for (col, row) in tiles {
                    // 升目の番号から乱数を作る。塗る範囲を変えても、同じ升目には同じ型と色が出る
                    let mut rng = Rng::new(
                        !a.seed
                            ^ (col as u64).wrapping_mul(0xD6E8_FEB8_6659_FD93)
                            ^ (row as u64).wrapping_mul(0xA076_1D64_78BD_642F),
                    );
                    n += brush.paint(layer, &mut rng, Anchor::TopLeft(grid.position(col, row)))?
                        as usize;
                }
                (placed, requested) = (n, None);
                changed = count_changes(&before, &layer.pixels);
            } else {
                let count = requested_count(&a, &stamps, area.len())?;
                // 配置と見た目で乱数を分け、スタンプや色を変えても配置が変わらないようにする
                let points = pick_points(&area, count, a.spacing, &mut Rng::new(a.seed));
                if !area.is_empty() && points.len() < count {
                    warnings.push(format!(
                        "placed {} of {count} stamps: no room left with spacing {}",
                        points.len(),
                        a.spacing
                    ));
                }
                let layer = p.active_layer_mut();
                let before = layer.pixels.clone();
                let mut rng = Rng::new(!a.seed);
                for &(x, y) in &points {
                    brush.paint(layer, &mut rng, Anchor::Center((x as i64, y as i64)))?;
                }
                (placed, requested) = (points.len(), Some(count));
                changed = count_changes(&before, &layer.pixels);
            }
            let mut data = changed_data(p, changed);
            data["placed"] = json!(placed);
            if let Some(n) = requested {
                data["requested"] = json!(n);
            }
            data["area_pixels"] = json!(area.len());
            data["seed"] = json!(a.seed);
            Ok(data)
        },
    )
}

/// 凡例の文字ごとの色の候補(null は候補なし)。
fn legend_colors(
    p: &Project,
    a: &DrawScatterArgs,
    warnings: &mut Vec<String>,
) -> Result<BTreeMap<char, Vec<Color>>> {
    let mut colors: BTreeMap<char, Vec<Color>> = BTreeMap::new();
    for (c, spec) in a.legend.entries()? {
        let list = spec
            .iter()
            .flat_map(|s| s.split(COLOR_SEPARATOR))
            .map(|s| resolve_draw_color(p, s.trim(), warnings))
            .collect::<Result<_>>()?;
        colors.insert(*c, list);
    }
    Ok(colors)
}

/// 色の組の数。候補が複数ある文字どうしで数が違えばエラー。
fn color_variants(colors: &BTreeMap<char, Vec<Color>>) -> Result<usize> {
    // 色の組は文字をまたいで揃える(明るい葉には明るい影、のように)
    let mut variants = 1;
    for (c, n) in colors.iter().map(|(c, l)| (c, l.len())).filter(|x| x.1 > 1) {
        if variants > 1 && variants != n {
            return Err(PaintError::invalid_argument(format!(
                "legend entries with several colors must list the same number of colors \
                 ('{c}' has {n}, another has {variants})"
            )));
        }
        variants = n;
    }
    Ok(variants)
}

fn count_changes(before: &[Color], after: &[Color]) -> u64 {
    before.iter().zip(after).filter(|(a, b)| a != b).count() as u64
}

/// スタンプの置き方の基準点。
enum Anchor {
    Center((i64, i64)),
    TopLeft((i64, i64)),
}

/// スタンプ1つの選び方と描き方。
struct Brush<'a> {
    stamps: &'a [Stamp<'a>],
    variants: usize,
    flip_x: bool,
    flip_y: bool,
    rotate: bool,
    mode: PaintMode,
    width: u32,
    height: u32,
    /// 描いてよい画素
    allowed: &'a [bool],
}

impl Brush<'_> {
    /// 乱数で選んだ型・色・向きで1つ描く。範囲内に1画素でも入れば true。
    fn paint(&self, layer: &mut Layer, rng: &mut Rng, anchor: Anchor) -> Result<bool> {
        // 使わない項目も必ず引き、指定の有無でほかの選択が変わらないようにする
        let stamp = &self.stamps[rng.below(self.stamps.len())];
        let variant = rng.below(self.variants);
        let (flip_x, flip_y) = (rng.below(2) == 1, rng.below(2) == 1);
        let turns = rng.below(4);
        let (w, h) = (self.width, self.height);
        let mut inside = false;
        for &(x, y, list) in &stamp.cells {
            let (mut x, mut y, mut sw, mut sh) = (x, y, stamp.width, stamp.height);
            if self.flip_x && flip_x {
                x = sw - 1 - x;
            }
            if self.flip_y && flip_y {
                y = sh - 1 - y;
            }
            for _ in 0..if self.rotate { turns } else { 0 } {
                (x, y, sw, sh) = (sh - 1 - y, x, sh, sw);
            }
            let (x, y) = match anchor {
                Anchor::Center((cx, cy)) => (cx + x - sw / 2, cy + y - sh / 2),
                Anchor::TopLeft((left, top)) => (left + x, top + y),
            };
            if draw::check_point(w, h, x, y).is_ok() && self.allowed[(y * w as i64 + x) as usize] {
                inside = true;
                let color = list[if list.len() > 1 { variant } else { 0 }];
                draw::set_pixel(layer, w, h, x, y, color, self.mode)?;
            }
        }
        Ok(inside)
    }
}

/// 格子配置。升目 (col, row) の左上に型の左上を合わせる。
struct Grid {
    pitch: (i64, i64),
    origin: (i64, i64),
    row_shift: i64,
}

impl Grid {
    fn resolve(a: &DrawScatterArgs) -> Result<Option<Grid>> {
        let Some(spec) = &a.grid else {
            if a.origin.is_some() || a.row_shift != 0 {
                return Err(PaintError::invalid_argument(
                    "origin and row-shift require grid",
                ));
            }
            return Ok(None);
        };
        if a.count.is_some() || a.density.is_some() || a.spacing > 0 {
            return Err(PaintError::invalid_argument(
                "grid cannot be combined with count, density or spacing",
            ));
        }
        let pitch = parse_pair("grid", spec)?;
        if pitch.0 < 1 || pitch.1 < 1 {
            return Err(PaintError::invalid_argument(format!(
                "grid '{spec}' must be at least 1,1"
            )));
        }
        let origin = match &a.origin {
            Some(spec) => parse_pair("origin", spec)?,
            None => (0, 0),
        };
        draw::check_coord_range(&[pitch.0, pitch.1, origin.0, origin.1, a.row_shift])?;
        Ok(Some(Grid {
            pitch,
            origin,
            row_shift: a.row_shift,
        }))
    }

    fn shift(&self, row: i64) -> i64 {
        (row * self.row_shift).rem_euclid(self.pitch.0)
    }

    fn position(&self, col: i64, row: i64) -> (i64, i64) {
        (
            self.origin.0 + col * self.pitch.0 + self.shift(row),
            self.origin.1 + row * self.pitch.1,
        )
    }

    /// 範囲にかかりうる升目を上の段から、段の中は左から返す(型が重なるときは後の升目が上になる)。
    fn tiles(&self, rect: Rect, stamps: &[Stamp]) -> Result<impl Iterator<Item = (i64, i64)>> {
        // 回転しても収まるよう、型の縦横の長い方だけ手前の升目から始める
        let reach = stamps.iter().map(|s| s.width.max(s.height)).max();
        let reach = reach.unwrap_or(1) - 1;
        let span = |start: i64, len: u32, origin: i64, pitch: i64| {
            (start - reach - origin).div_euclid(pitch)
                ..=(start + len as i64 - 1 - origin).div_euclid(pitch)
        };
        let rows = span(rect.y, rect.height, self.origin.1, self.pitch.1);
        let cols_of = |row: i64| {
            span(
                rect.x,
                rect.width,
                self.origin.0 + self.shift(row),
                self.pitch.0,
            )
        };
        let cells = stamps.iter().map(|s| s.cells.len() as u64).max();
        let cost = rows.clone().count() as u64
            * cols_of(*rows.start()).count() as u64
            * cells.unwrap_or(1);
        if cost > MAX_GRID_COST {
            return Err(PaintError::invalid_argument(format!(
                "grid {},{} is too fine for these stamps and this area",
                self.pitch.0, self.pitch.1
            )));
        }
        let ranges: Vec<_> = rows.map(|row| (row, cols_of(row))).collect();
        Ok(ranges
            .into_iter()
            .flat_map(|(row, cols)| cols.map(move |col| (col, row))))
    }
}

/// "x,y" 形式の整数の組。
fn parse_pair(name: &str, spec: &str) -> Result<(i64, i64)> {
    spec.split_once(',')
        .and_then(|(x, y)| Some((x.trim().parse().ok()?, y.trim().parse().ok()?)))
        .ok_or_else(|| {
            PaintError::invalid_argument(format!(
                "{name} must be two integers like '16,8', got '{spec}'"
            ))
        })
}

fn parse_stamp<'a>(
    index: usize,
    map: &str,
    colors: &'a BTreeMap<char, Vec<Color>>,
) -> Result<Stamp<'a>> {
    let rows = split_rows(map);
    let width = rows.iter().map(Vec::len).max().unwrap_or(0);
    if width > MAX_STAMP_SIZE || rows.len() > MAX_STAMP_SIZE {
        return Err(PaintError::invalid_argument(format!(
            "stamp {index} is {width}x{} (max {MAX_STAMP_SIZE}x{MAX_STAMP_SIZE})",
            rows.len()
        )));
    }
    let mut cells = Vec::new();
    for (y, row) in rows.iter().enumerate() {
        for (x, ch) in row.iter().enumerate() {
            match colors.get(ch) {
                Some(list) if !list.is_empty() => cells.push((x as i64, y as i64, &list[..])),
                Some(_) => {}
                None if *ch == SKIP_CHAR => {}
                None => {
                    return Err(PaintError::invalid_argument(format!(
                        "character '{ch}' at row {y}, column {x} of stamp {index} \
                         is not in the legend"
                    )))
                }
            }
        }
    }
    Ok(Stamp {
        width: width as i64,
        height: rows.len() as i64,
        cells,
    })
}

fn requested_count(a: &DrawScatterArgs, stamps: &[Stamp], area: usize) -> Result<usize> {
    let count = match (a.count, a.density) {
        (Some(n), None) => n as f64,
        (None, Some(d)) if d.is_finite() && d > 0.0 => {
            let cells: usize = stamps.iter().map(|s| s.cells.len()).sum();
            (d * area as f64 * stamps.len() as f64 / cells as f64).round()
        }
        (None, Some(_)) => {
            return Err(PaintError::invalid_argument(
                "density must be greater than 0",
            ))
        }
        _ => {
            return Err(PaintError::invalid_argument(
                "specify exactly one of count, density or grid",
            ))
        }
    };
    if count > MAX_COUNT as f64 {
        return Err(PaintError::invalid_argument(format!(
            "{count} stamps requested (max {MAX_COUNT} per operation)"
        )));
    }
    Ok(count as usize)
}
