//! 描画コマンド共通の対称描画(`--mirror-x` / `--mirror-y`)と描く範囲の制限(`--mask-layer`)。
//!
//! 描画本体を一時バッファで実行して「描いたピクセルとその色」を取り出し、
//! 実レイヤーへ本体と鏡写しをまとめて1回ずつ書き込む。図形ごとに座標変換を
//! 持たずに済み、軸をまたぐ図形でも `--blend` が二重に掛からない。
//! 本体と鏡写しが同じピクセルに重なる場合は本体の色を優先する。
//!
//! `--mask-layer` は、本体と鏡写しを合わせた後の画素を、そのレイヤーの不透明な部分だけに絞る。
//! 深度つきの描画(`--depth`)も、同じ方法で取り出した画素を深度と比べながら書き込む。

use std::borrow::Cow;
use std::str::FromStr;

use paint_core::depth::{DepthSpec, DepthTally};
use paint_core::{Color, PaintError, Project, Result};
use schemars::{json_schema, JsonSchema, Schema, SchemaGenerator};
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use serde_json::{json, Value};

use crate::depth::{self, DepthArg};
use crate::util::paint_mode;

/// 対称軸の指定。`center`(CLIで値省略時 / JSONの `true`)はキャンバス中央、
/// 数値は軸の座標(ピクセル中心が整数、0.5刻み。例: 幅64の中央は 31.5)。
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MirrorAxis(Option<f64>);

impl FromStr for MirrorAxis {
    type Err = String;
    fn from_str(s: &str) -> std::result::Result<Self, String> {
        match s.trim() {
            "center" | "true" => Ok(MirrorAxis(None)),
            v => v
                .parse::<f64>()
                .map(|f| MirrorAxis(Some(f)))
                .map_err(|_| format!("mirror axis must be 'center' or a number, got '{v}'")),
        }
    }
}

impl Serialize for MirrorAxis {
    fn serialize<S: Serializer>(&self, s: S) -> std::result::Result<S::Ok, S::Error> {
        match self.0 {
            None => s.serialize_str("center"),
            Some(v) => s.serialize_f64(v),
        }
    }
}

impl<'de> Deserialize<'de> for MirrorAxis {
    fn deserialize<D: Deserializer<'de>>(d: D) -> std::result::Result<Self, D::Error> {
        #[derive(Deserialize)]
        #[serde(untagged)]
        enum Raw {
            Bool(bool),
            Num(f64),
            Str(String),
        }
        match Raw::deserialize(d)? {
            Raw::Bool(true) => Ok(MirrorAxis(None)),
            Raw::Bool(false) => Err(serde::de::Error::custom(
                "mirror axis false is not allowed (omit the field instead)",
            )),
            Raw::Num(v) => Ok(MirrorAxis(Some(v))),
            Raw::Str(s) => s.parse().map_err(serde::de::Error::custom),
        }
    }
}

impl JsonSchema for MirrorAxis {
    fn schema_name() -> Cow<'static, str> {
        "MirrorAxis".into()
    }
    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        json_schema!({
            "description": "対称軸: \"center\" または true でキャンバス中央、数値は軸の座標(0.5刻み)",
            "anyOf": [
                { "type": "number" },
                { "const": "center" },
                { "const": true }
            ]
        })
    }
}

/// 解決済みの対称軸。座標は2倍値で持つ(鏡像 x' = axis2 - x)。
#[derive(Clone, Copy, Debug)]
pub struct Mirror {
    x2: Option<i64>,
    y2: Option<i64>,
}

fn resolve_axis(axis: MirrorAxis, size: u32, name: &str) -> Result<i64> {
    let doubled = match axis.0 {
        None => return Ok(size as i64 - 1),
        Some(v) => v * 2.0,
    };
    if !doubled.is_finite() || doubled.fract() != 0.0 {
        return Err(PaintError::invalid_argument(format!(
            "{name} axis must be a multiple of 0.5"
        )));
    }
    let max = 2 * (size as i64 - 1);
    if doubled < 0.0 || doubled > max as f64 {
        return Err(PaintError::invalid_argument(format!(
            "{name} axis must be within 0..={} (canvas size {size})",
            size - 1
        )));
    }
    Ok(doubled as i64)
}

impl Mirror {
    pub fn resolve(
        p: &Project,
        mirror_x: Option<MirrorAxis>,
        mirror_y: Option<MirrorAxis>,
    ) -> Result<Option<Mirror>> {
        if mirror_x.is_none() && mirror_y.is_none() {
            return Ok(None);
        }
        Ok(Some(Mirror {
            x2: mirror_x
                .map(|a| resolve_axis(a, p.width, "mirror-x"))
                .transpose()?,
            y2: mirror_y
                .map(|a| resolve_axis(a, p.height, "mirror-y"))
                .transpose()?,
        }))
    }

    /// (x, y) の鏡像(自身を除く。キャンバス外も含む)。
    pub fn images(&self, x: i64, y: i64) -> Vec<(i64, i64)> {
        let mut out = Vec::with_capacity(3);
        if let Some(a) = self.x2 {
            out.push((a - x, y));
        }
        if let Some(b) = self.y2 {
            out.push((x, b - y));
            if let Some(a) = self.x2 {
                out.push((a - x, b - y));
            }
        }
        out
    }

    pub fn to_json(self) -> Value {
        let axis = |v: Option<i64>| v.map(|d| d as f64 / 2.0);
        json!({ "x": axis(self.x2), "y": axis(self.y2) })
    }
}

/// 描画本体 `op` を対称描画・マスク・深度付きで実行する。どれも無ければ `op` をそのまま呼ぶ。
/// 深度は描く画素の位置で決まり、鏡写しの画素は元の画素の深度を持つ。
/// `op` は一時バッファ上で2回(置換)または1回(blend)呼ばれる。警告は1回目の分だけ残す。
pub fn draw_mirrored<F>(
    p: &mut Project,
    mirror: Option<Mirror>,
    mask_layer: &Option<String>,
    depth: &Option<DepthArg>,
    blend: bool,
    warnings: &mut Vec<String>,
    mut op: F,
) -> Result<Value>
where
    F: FnMut(&mut Project, &mut Vec<String>) -> Result<Value>,
{
    let depth = depth::resolve(p, depth)?;
    // マスクはアクティブレイヤーでもよいので、一時バッファに差し替える前に写し取る
    let allowed: Option<Vec<bool>> = match mask_layer {
        Some(name) => {
            let layer = p.layer_by_name(name)?;
            Some(layer.pixels.iter().map(|c| !c.is_transparent()).collect())
        }
        None => None,
    };
    if mirror.is_none() && depth.is_none() && allowed.is_none() {
        return op(p, warnings);
    }
    let original = std::mem::take(&mut p.active_layer_mut().pixels);
    let n = original.len();
    // 描いたピクセルとその色を一時バッファから取り出す(失敗時もレイヤーは必ず戻す)
    let probed = probe(p, n, blend, warnings, &mut op);
    p.active_layer_mut().pixels = original;
    let (mut data, painted) = probed?;

    let (w, h) = (p.width as i64, p.height as i64);
    // 書き込む色と、その元になった画素の番号
    let mut targets: Vec<Option<(Color, usize)>> = vec![None; n];
    // 鏡写しを先に置き、本体で上書きする(重なりは本体優先)
    for (i, c) in painted.iter().enumerate() {
        let Some(c) = *c else { continue };
        let (x, y) = ((i as i64) % w, (i as i64) / w);
        for (mx, my) in mirror.map_or(Vec::new(), |m| m.images(x, y)) {
            if mx >= 0 && my >= 0 && mx < w && my < h {
                targets[(my * w + mx) as usize] = Some((c, i));
            }
        }
    }
    for (i, c) in painted.iter().enumerate() {
        if let Some(c) = *c {
            targets[i] = Some((c, i));
        }
    }
    if let Some(allowed) = &allowed {
        let (mut kept, mut masked) = (0u64, 0u64);
        for (target, &ok) in targets.iter_mut().zip(allowed) {
            if target.is_some() {
                if ok {
                    kept += 1;
                } else {
                    *target = None;
                    masked += 1;
                }
            }
        }
        data["masked_pixels"] = json!(masked);
        if kept == 0 && masked > 0 {
            warnings.push(
                "nothing was drawn: the shape is entirely outside the mask layer's opaque pixels"
                    .into(),
            );
        }
    }
    if let Some(mirror) = mirror {
        data["mirror"] = mirror.to_json();
    }
    if let Some(spec) = depth {
        depth::note_tally(&mut data, &write_depth(p, &targets, spec, blend)?);
        return Ok(data);
    }
    let layer = p.active_layer_mut();
    let mut changed = 0u64;
    for (i, c) in targets.into_iter().enumerate() {
        let Some((c, _)) = c else { continue };
        let old = layer.pixels[i];
        let new = if blend { c.over(old, 255) } else { c };
        layer.pixels[i] = new;
        changed += (old != new) as u64;
    }
    data["changed_pixels"] = json!(changed);
    Ok(data)
}

/// 取り出した画素を、深度と比べながら実レイヤーへ書く。
fn write_depth(
    p: &mut Project,
    targets: &[Option<(Color, usize)>],
    spec: DepthSpec,
    blend: bool,
) -> Result<DepthTally> {
    for (color, _) in targets.iter().flatten() {
        depth::check_visible(*color)?;
    }
    let w = p.width as i64;
    let layer = p.active_layer_mut();
    let mut tally = DepthTally::default();
    for (i, target) in targets.iter().enumerate() {
        let Some((color, from)) = *target else {
            continue;
        };
        let d = spec.at(from as i64 % w, from as i64 / w);
        layer.put_depth(i, color, d, paint_mode(blend), &mut tally);
    }
    Ok(tally)
}

/// 一時バッファ上で描画し、(1回目の応答, ピクセルごとの描画色)を返す。
/// 置換は異なる2色の下地で2回描いて「書いたが下地と同色」の取りこぼしを防ぐ。
/// blend は透明の下地に描けば描画色そのものが得られる(透明色の blend は描画なし)。
fn probe<F>(
    p: &mut Project,
    n: usize,
    blend: bool,
    warnings: &mut Vec<String>,
    op: &mut F,
) -> Result<(Value, Vec<Option<Color>>)>
where
    F: FnMut(&mut Project, &mut Vec<String>) -> Result<Value>,
{
    let mut run = |p: &mut Project, base: Color, warnings: &mut Vec<String>| {
        p.active_layer_mut().pixels = vec![base; n];
        let data = op(p, warnings)?;
        Ok::<_, PaintError>((data, std::mem::take(&mut p.active_layer_mut().pixels)))
    };
    if blend {
        let (data, out) = run(p, Color::TRANSPARENT, warnings)?;
        let painted = out.into_iter().map(|c| (c.a > 0).then_some(c)).collect();
        return Ok((data, painted));
    }
    let (s1, s2) = (Color::rgba(1, 2, 3, 4), Color::rgba(5, 6, 7, 8));
    let (data, a) = run(p, s1, warnings)?;
    let (_, b) = run(p, s2, &mut Vec::new())?;
    let painted = a
        .into_iter()
        .zip(b)
        .map(|(a, b)| {
            if a != s1 {
                Some(a)
            } else if b != s2 {
                Some(b)
            } else {
                None
            }
        })
        .collect();
    Ok((data, painted))
}
