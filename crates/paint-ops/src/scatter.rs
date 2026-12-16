//! 散布 `draw scatter`(issue #19): スタンプを領域内へシード固定の乱数で散らす。

use std::collections::BTreeMap;

use paint_core::draw::{self, PaintMode};
use paint_core::region::Rect;
use paint_core::scatter::{pick_points, Rng};
use paint_core::{Color, PaintError, Project, Result};
use serde_json::{json, Value};

use crate::args::DrawScatterArgs;
use crate::pixelmap::{split_rows, SKIP_CHAR};
use crate::util::{changed_data, resolve_draw_color};

/// 1回で散らせる数の上限。
const MAX_COUNT: usize = 100_000;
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
    let mut colors: BTreeMap<char, Vec<Color>> = BTreeMap::new();
    for (c, spec) in a.legend.entries()? {
        let list = spec
            .iter()
            .flat_map(|s| s.split(COLOR_SEPARATOR))
            .map(|s| resolve_draw_color(p, s.trim(), warnings))
            .collect::<Result<_>>()?;
        colors.insert(*c, list);
    }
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
    let stamps = a
        .stamp
        .iter()
        .enumerate()
        .map(|(i, map)| parse_stamp(i, map, &colors))
        .collect::<Result<Vec<_>>>()?;
    if stamps.is_empty() {
        return Err(PaintError::invalid_argument("specify at least one stamp"));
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

    let requested = requested_count(&a, &stamps, area.len())?;
    // 配置と見た目で乱数を分け、スタンプや色を変えても配置が変わらないようにする
    let points = pick_points(&area, requested, a.spacing, &mut Rng::new(a.seed));
    if area.is_empty() {
        warnings.push("the target area is empty (mask layer has no opaque pixels there)".into());
    } else if points.len() < requested {
        warnings.push(format!(
            "placed {} of {requested} stamps: no room left with spacing {}",
            points.len(),
            a.spacing
        ));
    }

    let mode = if a.blend {
        PaintMode::Blend
    } else {
        PaintMode::Replace
    };
    let layer = p.active_layer_mut();
    let before = layer.pixels.clone();
    let mut rng = Rng::new(!a.seed);
    for &(cx, cy) in &points {
        let stamp = &stamps[rng.below(stamps.len())];
        let variant = rng.below(variants);
        let (flip_x, flip_y) = (rng.below(2) == 1, rng.below(2) == 1);
        let turns = rng.below(4);
        for &(x, y, list) in &stamp.cells {
            let (mut x, mut y, mut sw, mut sh) = (x, y, stamp.width, stamp.height);
            if a.flip_x && flip_x {
                x = sw - 1 - x;
            }
            if a.flip_y && flip_y {
                y = sh - 1 - y;
            }
            for _ in 0..if a.rotate { turns } else { 0 } {
                (x, y, sw, sh) = (sh - 1 - y, x, sh, sw);
            }
            let (x, y) = (cx as i64 + x - sw / 2, cy as i64 + y - sh / 2);
            if draw::check_point(w, h, x, y).is_ok() && allowed[(y * w as i64 + x) as usize] {
                let color = list[if list.len() > 1 { variant } else { 0 }];
                draw::set_pixel(layer, w, h, x, y, color, mode)?;
            }
        }
    }
    let changed = before
        .iter()
        .zip(&layer.pixels)
        .filter(|(a, b)| a != b)
        .count() as u64;
    let mut data = changed_data(p, changed);
    data["placed"] = json!(points.len());
    data["requested"] = json!(requested);
    data["area_pixels"] = json!(area.len());
    data["seed"] = json!(a.seed);
    Ok(data)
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
    if cells.is_empty() {
        return Err(PaintError::invalid_argument(format!(
            "stamp {index} draws nothing"
        )));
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
                "specify exactly one of count or density",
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
