//! 文字グリッド(ピクセルマップ)の入出力: `draw grid` と `get grid`(issue #3)。
//!
//! 1文字=1ピクセルの行の並びと、文字→色の凡例で小さなモチーフを1操作で描き、
//! また領域を同じ形式で書き出す。`get grid` の出力(rows / legend)はそのまま
//! `draw grid` の入力になる(同じ絵が再現される)。

use std::borrow::Cow;
use std::collections::{BTreeMap, HashMap};
use std::str::FromStr;

use paint_core::draw;
use paint_core::region::Rect;
use paint_core::{palette, render, Color, PaintError, Project, Result};
use schemars::{json_schema, JsonSchema, Schema, SchemaGenerator};
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use serde_json::{json, Map, Value};

use crate::args::{DrawGridArgs, GetGridArgs};
use crate::mirror::{draw_mirrored, Mirror};
use crate::util::{changed_data, optional_rect, paint_mode, resolve_draw_color};

/// 凡例に無いときに「描かない(下地を残す)」として扱う文字。
pub const SKIP_CHAR: char = ' ';
/// `get grid` で透明に割り当てる文字。
pub const TRANSPARENT_CHAR: char = '.';
/// `get grid` が一度に返せるセル数の上限(応答の肥大化を防ぐ。128x128 相当)。
pub const MAX_GET_CELLS: u64 = 16_384;
/// `get grid` が自動で割り当てる文字の候補(`.` と空白、JSON でエスケープが要る文字を除く)。
const AUTO_CHARS: &str =
    "#ox+*=@%&$~:;!?^0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnpqrstuvwyz<>[](){}|/_,`'-";

/// 文字→色(パレット名 / #RRGGBB(AA) / transparent)の凡例。値 null は「描かない」。
/// CLI の引数解析では失敗させず、不正な内容は実行時に INVALID_ARGUMENT として JSON で返す
/// (`--points` などと同じ扱い。引数解析エラーは JSON 応答にならないため)。
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Legend {
    entries: BTreeMap<char, Option<String>>,
    invalid: Option<String>,
}

impl Legend {
    /// 解釈済みの凡例。CLI で不正な JSON が渡されていればここでエラーになる。
    pub fn entries(&self) -> Result<&BTreeMap<char, Option<String>>> {
        match &self.invalid {
            Some(msg) => Err(PaintError::invalid_argument(msg.clone())),
            None => Ok(&self.entries),
        }
    }

    fn from_value(v: Value) -> std::result::Result<Self, String> {
        let obj = match v {
            Value::Object(obj) => obj,
            Value::String(s) => return Self::parse_json(&s),
            _ => return Err("legend must be a JSON object like {\"#\": \"outline\"}".into()),
        };
        let mut map = BTreeMap::new();
        for (k, v) in obj {
            let mut chars = k.chars();
            let (Some(c), None) = (chars.next(), chars.next()) else {
                return Err(format!("legend key must be a single character, got '{k}'"));
            };
            let color = match v {
                Value::Null => None,
                Value::String(s) => Some(s),
                other => {
                    return Err(format!(
                        "legend value for '{k}' must be a string or null, got {other}"
                    ))
                }
            };
            map.insert(c, color);
        }
        Ok(Legend {
            entries: map,
            invalid: None,
        })
    }

    fn parse_json(s: &str) -> std::result::Result<Self, String> {
        let v: Value =
            serde_json::from_str(s).map_err(|e| format!("legend is not valid JSON: {e}"))?;
        Legend::from_value(v)
    }
}

impl FromStr for Legend {
    type Err = String;
    fn from_str(s: &str) -> std::result::Result<Self, String> {
        Ok(Self::parse_json(s).unwrap_or_else(|msg| Legend {
            entries: BTreeMap::new(),
            invalid: Some(msg),
        }))
    }
}

impl Serialize for Legend {
    fn serialize<S: Serializer>(&self, s: S) -> std::result::Result<S::Ok, S::Error> {
        let map: BTreeMap<String, &Option<String>> = self
            .entries
            .iter()
            .map(|(k, v)| (k.to_string(), v))
            .collect();
        map.serialize(s)
    }
}

impl<'de> Deserialize<'de> for Legend {
    fn deserialize<D: Deserializer<'de>>(d: D) -> std::result::Result<Self, D::Error> {
        Legend::from_value(Value::deserialize(d)?).map_err(serde::de::Error::custom)
    }
}

impl JsonSchema for Legend {
    fn schema_name() -> Cow<'static, str> {
        "Legend".into()
    }
    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        json_schema!({
            "description": "1文字のキー → 色(パレット名 / #RRGGBB / #RRGGBBAA / transparent)。null は描かない",
            "type": "object",
            "additionalProperties": { "type": ["string", "null"] }
        })
    }
}

/// `--map` を行に分ける。改行のほか、2文字の `\n` も行区切りとして扱う(CLI で書きやすくするため)。
/// 末尾の改行1つは無視する。
pub(crate) fn split_rows(map: &str) -> Vec<Vec<char>> {
    let normalized = map.replace("\\n", "\n");
    let mut rows: Vec<Vec<char>> = normalized
        .split('\n')
        .map(|r| r.strip_suffix('\r').unwrap_or(r).chars().collect())
        .collect();
    if rows.len() > 1 && rows.last().is_some_and(|r| r.is_empty()) {
        rows.pop();
    }
    rows
}

/// 文字グリッドをアクティブレイヤーへ描く。凡例に無い文字はエラー(空白は凡例に無ければ描かない)。
/// 全文字を検証してから描くので、エラー時はレイヤーを変えない。キャンバス外はクリップする。
/// `--mirror-x` / `--mirror-y` 指定時は、他の描画コマンドと同じく鏡写しを描き足す(重なりは本体優先)。
pub fn draw_grid(p: &mut Project, a: DrawGridArgs, warnings: &mut Vec<String>) -> Result<Value> {
    let mirror = Mirror::resolve(p, a.mirror_x, a.mirror_y)?;
    draw_mirrored(
        p,
        mirror,
        &a.mask_layer,
        &a.depth,
        a.blend,
        warnings,
        |p, warnings| draw_grid_body(p, &a, warnings),
    )
}

fn draw_grid_body(p: &mut Project, a: &DrawGridArgs, warnings: &mut Vec<String>) -> Result<Value> {
    draw::check_coord_range(&[a.x, a.y])?;
    let rows = split_rows(&a.map);
    let mut colors: HashMap<char, Option<Color>> = HashMap::new();
    for (c, spec) in a.legend.entries()? {
        let color = spec
            .as_deref()
            .map(|s| resolve_draw_color(p, s, warnings))
            .transpose()?;
        colors.insert(*c, color);
    }
    for (r, row) in rows.iter().enumerate() {
        for (col, ch) in row.iter().enumerate() {
            if !colors.contains_key(ch) && *ch != SKIP_CHAR {
                return Err(PaintError::invalid_argument(format!(
                    "character '{ch}' at row {r}, column {col} is not in the legend"
                )));
            }
        }
    }
    let mode = paint_mode(a.blend);
    let (w, h) = (p.width, p.height);
    let layer = p.active_layer_mut();
    let mut changed = 0u64;
    for (r, row) in rows.iter().enumerate() {
        for (col, ch) in row.iter().enumerate() {
            let Some(Some(color)) = colors.get(ch) else {
                continue;
            };
            let (x, y) = (a.x + col as i64, a.y + r as i64);
            if draw::check_point(w, h, x, y).is_ok() {
                changed += draw::set_pixel(layer, w, h, x, y, *color, mode)?;
            }
        }
    }
    let mut data = changed_data(p, changed);
    data["width"] = json!(rows.iter().map(Vec::len).max().unwrap_or(0));
    data["height"] = json!(rows.len());
    Ok(data)
}

/// 書き出す矩形(省略時はキャンバス全体)。キャンバスに収まり、セル数の上限以内であること。
fn grid_rect(p: &Project, a: &GetGridArgs) -> Result<Rect> {
    let explicit = optional_rect(a.x, a.y, a.width, a.height)?;
    let rect = match (&a.region, explicit) {
        (Some(_), Some(_)) => {
            return Err(PaintError::invalid_argument(
                "specify either region or x / y / width / height, not both",
            ))
        }
        (Some(name), None) => p.named_region(name)?.rect(),
        (None, Some(r)) => r,
        (None, None) => Rect::new(0, 0, p.width, p.height),
    };
    if rect.width == 0 || rect.height == 0 {
        return Err(PaintError::invalid_argument("width/height must be >= 1"));
    }
    if rect.x < 0
        || rect.y < 0
        || rect.x + rect.width as i64 > p.width as i64
        || rect.y + rect.height as i64 > p.height as i64
    {
        return Err(PaintError::OutOfBounds {
            message: format!(
                "rect ({}, {}) {}x{} is outside canvas {}x{}",
                rect.x, rect.y, rect.width, rect.height, p.width, p.height
            ),
        });
    }
    let cells = rect.width as u64 * rect.height as u64;
    if cells > MAX_GET_CELLS {
        return Err(PaintError::invalid_argument(format!(
            "grid of {}x{} is too large (max {MAX_GET_CELLS} cells); narrow it with region or x / y / width / height",
            rect.width, rect.height
        )));
    }
    Ok(rect)
}

/// 凡例の上で同じ文字にまとめる色。透明は RGB 値によらず1つとみなす。
fn legend_key(color: Color) -> Color {
    if color.is_transparent() {
        Color::TRANSPARENT
    } else {
        color
    }
}

/// 色ごとの文字。`order` は (色, 画素数) を割り当てる順に並べたもの。
fn assign_chars(
    p: &Project,
    legend: Option<&Legend>,
    order: &[(Color, u64)],
) -> Result<HashMap<Color, char>> {
    let mut char_of: HashMap<Color, char> = HashMap::new();
    let mut used: Vec<char> = Vec::new();
    // 呼び出し側の凡例にある色はその文字を使う
    if let Some(legend) = legend {
        for (ch, spec) in legend.entries()? {
            let Some(spec) = spec else { continue };
            let key = legend_key(p.resolve_color(spec)?);
            if order.iter().any(|(c, _)| *c == key) && !char_of.contains_key(&key) {
                char_of.insert(key, *ch);
                used.push(*ch);
            }
        }
    }
    if !char_of.contains_key(&Color::TRANSPARENT) && !used.contains(&TRANSPARENT_CHAR) {
        char_of.insert(Color::TRANSPARENT, TRANSPARENT_CHAR);
        used.push(TRANSPARENT_CHAR);
    }
    used.push(SKIP_CHAR);
    let mut pool = AUTO_CHARS.chars();
    for (color, _) in order {
        if char_of.contains_key(color) {
            continue;
        }
        // パレット名の頭文字が空いていれば使う(凡例を読まなくても推測しやすい)
        let hint = palette::name_of(&p.palette, *color)
            .and_then(|n| n.chars().next())
            .filter(|c| c.is_ascii_graphic() && !used.contains(c) && !"\"\\".contains(*c));
        let ch = match hint {
            Some(c) => c,
            None => pool.find(|c| !used.contains(c)).ok_or_else(|| {
                PaintError::invalid_argument(format!(
                    "too many colors ({}) to map to characters; narrow the area or reduce colors",
                    order.len()
                ))
            })?,
        };
        char_of.insert(*color, ch);
        used.push(ch);
    }
    Ok(char_of)
}

/// 領域(省略時はキャンバス全体)を文字グリッドと凡例で返す。
pub fn get_grid(p: &Project, a: GetGridArgs) -> Result<Value> {
    let rect = grid_rect(p, &a)?;
    let (target, pixels) = match &a.layer {
        Some(name) => (name.clone(), p.layer_by_name(name)?.pixels.clone()),
        None => ("composite".to_string(), render::composite(p)),
    };
    let pixels = render::crop_pixels(&pixels, p.width, rect);

    // 出現数の多い順に文字を割り当てる(同数は色値順で決定的)
    let mut counts: HashMap<Color, u64> = HashMap::new();
    for c in &pixels {
        *counts.entry(legend_key(*c)).or_insert(0) += 1;
    }
    let mut order: Vec<(Color, u64)> = counts.into_iter().collect();
    order.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));

    let char_of = assign_chars(p, a.legend.as_ref(), &order)?;

    let w = rect.width as usize;
    let rows: Vec<String> = pixels
        .chunks(w)
        .map(|row| row.iter().map(|c| char_of[&legend_key(*c)]).collect())
        .collect();
    let mut legend = Map::new();
    let mut colors = Vec::new();
    for (color, count) in &order {
        let ch = char_of[color];
        let name = palette::name_of(&p.palette, *color);
        let spec = if color.is_transparent() {
            "transparent".to_string()
        } else if a.hex {
            color.to_hex()
        } else {
            name.map_or_else(|| color.to_hex(), String::from)
        };
        legend.insert(ch.to_string(), json!(spec));
        colors.push(json!({
            "char": ch.to_string(),
            "color": color.to_hex(),
            "palette_name": name,
            "count": count,
        }));
    }
    Ok(json!({
        "target": target,
        "x": rect.x,
        "y": rect.y,
        "width": rect.width,
        "height": rect.height,
        "rows": rows,
        "legend": legend,
        "colors": colors,
    }))
}
