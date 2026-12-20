//! 操作列の定義と配置(issue #20)。
//!
//! 配置は、定義の大きさの透明なキャンバスに操作列を描き、その結果を(反転して)アクティブレイヤーへ
//! 貼る。描いた時点で通常のピクセルになり、定義への参照は残らない。

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use paint_core::definition::{unknown, DefinedOp, Definition, Scope};
use paint_core::depth::{self as core_depth, DepthBuffer, DepthSpec, DepthTally, EMPTY};
use paint_core::{PaintError, Project, Result};
use serde_json::{json, Map, Value};

use crate::args::{DefineArgs, DefinitionsArgs, NameArgs, PlaceArgs};
use crate::depth;
use crate::util::{changed_data, paint_mode, parse_args};

/// 配置の入れ子(再帰)の深さの上限。
const MAX_DEPTH: usize = 64;
/// 1回の配置で実行する操作数の上限(入れ子を含む)。
const MAX_OPERATIONS: u64 = 100_000;
/// 1回の配置で扱う画素数(配置ごと・操作ごとの範囲の面積の合計)の上限。
const MAX_COST: u64 = 400_000_000;
/// 応答に載せる警告の種類の上限。
const MAX_WARNINGS: usize = 10;

/// 定義の中で使える操作。1枚の透明なキャンバスの中で完結するものに限る。
const ALLOWED: [&str; 22] = [
    "draw.pixel",
    "draw.line",
    "draw.rect",
    "draw.ellipse",
    "draw.polygon",
    "draw.curve",
    "draw.text",
    "draw.gradient",
    "draw.grid",
    "draw.scatter",
    "fill",
    "outline",
    "region.copy",
    "region.move",
    "region.mirror",
    "region.recolor",
    "region.rotate",
    "region.scale",
    "region.warp",
    "quantize",
    "stamp",
    "place",
];

fn check_command(command: &str) -> Result<()> {
    if ALLOWED.contains(&command) {
        return Ok(());
    }
    Err(PaintError::invalid_argument(format!(
        "'{command}' cannot be used in a definition (allowed: {})",
        ALLOWED.join(" / ")
    )))
}

/// 定義を書いた JSON ファイルを読む(CLI 用)。
pub fn read(path: &Path) -> Result<DefineArgs> {
    let text = std::fs::read_to_string(path).map_err(|e| {
        PaintError::invalid_argument(format!("cannot read definition {}: {e}", path.display()))
    })?;
    serde_json::from_str(&text)
        .map_err(|e| PaintError::invalid_argument(format!("invalid definition JSON: {e}")))
}

pub fn define(p: &mut Project, a: DefineArgs) -> Result<Value> {
    let def = Definition {
        width: a.width,
        height: a.height,
        params: a.params.0.into_iter().collect(),
        operations: a
            .operations
            .into_iter()
            .map(|op| DefinedOp {
                when: op.when,
                command: op.command,
                args: op.args,
            })
            .collect(),
    };
    for (index, op) in def.operations.iter().enumerate() {
        check_command(&op.command).map_err(|e| op.failed(&a.name, index, e))?;
    }
    def.validate(&a.name)?;
    let mut data = describe_one(&a.name, &def);
    data["replaced"] = json!(p.definitions.insert(a.name, def).is_some());
    Ok(data)
}

pub fn undefine(p: &mut Project, a: NameArgs) -> Result<Value> {
    p.definitions
        .remove(&a.name)
        .ok_or_else(|| unknown(&a.name))?;
    Ok(json!({ "undefined": a.name }))
}

fn describe_one(name: &str, d: &Definition) -> Value {
    json!({
        "name": name,
        "width": d.width,
        "height": d.height,
        "params": d.params,
        "operation_count": d.operations.len(),
    })
}

/// 登録済みの定義の一覧(操作列は件数だけ)。
pub fn describe(p: &Project) -> Value {
    p.definitions
        .iter()
        .map(|(name, d)| describe_one(name, d))
        .collect()
}

/// 一覧。名前を指定したときは、そのまま `define` に渡せる形で1つを返す。
pub fn list(p: &Project, a: &DefinitionsArgs) -> Result<Value> {
    let Some(name) = &a.name else {
        return Ok(json!({ "definitions": describe(p) }));
    };
    let mut definition = serde_json::to_value(p.definition(name)?)
        .map_err(|e| PaintError::invalid_format(e.to_string()))?;
    definition["name"] = json!(name);
    Ok(json!({ "definition": definition }))
}

pub fn place(p: &mut Project, a: PlaceArgs, warnings: &mut Vec<String>) -> Result<Value> {
    let definitions = std::mem::take(&mut p.definitions);
    let mut run = Run {
        definitions: &definitions,
        with_depth: definitions_with_depth(&definitions),
        placements: 0,
        operations: 0,
        cost: 0,
        warnings: Vec::new(),
    };
    let result = run.place(p, &a, 1, false);
    let (placements, operations, found) = (run.placements, run.operations, run.warnings);
    p.definitions = definitions;
    let tally = result?;
    warnings.extend(found);
    let mut data = changed_data(p, tally.changed);
    if p.active_layer_ref().depth.is_some() {
        depth::note_tally(&mut data, &tally);
    }
    data["name"] = json!(a.name);
    data["placements"] = json!(placements);
    data["operations"] = json!(operations);
    Ok(data)
}

/// 中で深度を使う定義の名前(入れ子の配置先で使う場合を含む)。
fn definitions_with_depth(definitions: &BTreeMap<String, Definition>) -> BTreeSet<String> {
    let mut found: BTreeSet<String> = BTreeSet::new();
    loop {
        let before = found.len();
        for (name, def) in definitions {
            let uses = def.operations.iter().any(|op| {
                if op.args.get("depth").is_some_and(|v| !v.is_null()) {
                    return true;
                }
                // 配置先の名前を式で決める場合は、どれにもなりうるとみなす
                match op.args.get("name").and_then(Value::as_str) {
                    Some(target) if op.command == "place" => {
                        found.contains(target) || (target.contains('{') && !found.is_empty())
                    }
                    _ => false,
                }
            });
            if uses {
                found.insert(name.clone());
            }
        }
        if found.len() == before {
            return found;
        }
    }
}

/// 1回の配置(入れ子を含む)の実行状態。
struct Run<'a> {
    definitions: &'a BTreeMap<String, Definition>,
    /// 中で深度を使う定義の名前
    with_depth: BTreeSet<String>,
    placements: u64,
    operations: u64,
    cost: u64,
    warnings: Vec<String>,
}

impl Run<'_> {
    fn spend(&mut self, area: u64) -> Result<()> {
        self.cost += area;
        if self.cost > MAX_COST || self.operations > MAX_OPERATIONS {
            return Err(PaintError::invalid_argument(format!(
                "place is too large (limits: {MAX_OPERATIONS} operations, {MAX_COST} pixels in total); \
                 reduce the recursion depth or the size of the definition"
            )));
        }
        Ok(())
    }

    /// `p` のアクティブレイヤーに配置し、書いた結果の集計を返す。
    fn place(
        &mut self,
        p: &mut Project,
        a: &PlaceArgs,
        depth: usize,
        flipped: bool,
    ) -> Result<DepthTally> {
        paint_core::draw::check_coord_range(&[a.x, a.y])?;
        let definitions = self.definitions;
        let def = definitions.get(&a.name).ok_or_else(|| unknown(&a.name))?;
        if depth > MAX_DEPTH {
            return Err(PaintError::invalid_argument(format!(
                "definition '{}' is nested more than {MAX_DEPTH} levels deep \
                 (stop the recursion with a 'when' condition)",
                a.name
            )));
        }
        let with_depth = self.with_depth.contains(&a.name);
        let shift = place_depth(p, a, with_depth)?;
        let scope = Scope::new(def, &a.params.0)?;
        let (w, h) = (
            scope.size(&def.width, "width")?,
            scope.size(&def.height, "height")?,
        );
        let area = w as u64 * h as u64;
        self.placements += 1;
        self.spend(area)?;

        let flipped = flipped || a.flip_x || a.flip_y;
        let mut canvas = Project::new(w, h, None)?;
        canvas.palette = p.palette.clone();
        canvas.palette_mode = p.palette_mode;
        if with_depth {
            let layer = canvas.active_layer_mut();
            layer.depth = Some(DepthBuffer::new(area as usize));
            layer.soft_depth = Some(vec![EMPTY; area as usize]);
        }
        // 空間の座標は、どこに配置しても元のキャンバスのパースで写るようにする
        canvas.perspective = p.perspective.as_ref().map(|v| v.moved(-a.x, -a.y));
        for (index, op) in def.operations.iter().enumerate() {
            self.step(&mut canvas, op, &scope, area, depth, flipped)
                .map_err(|e| op.failed(&a.name, index, e))?;
        }
        Ok(paste(p, &canvas, a, shift))
    }

    fn step(
        &mut self,
        canvas: &mut Project,
        op: &DefinedOp,
        scope: &Scope,
        area: u64,
        depth: usize,
        flipped: bool,
    ) -> Result<()> {
        check_command(&op.command)?;
        if !scope.condition(&op.when)? {
            return Ok(());
        }
        self.operations += 1;
        self.spend(area)?;
        let args = scope.args(&op.args)?;
        if op.command == "place" {
            self.place(canvas, &parse_args(args)?, depth + 1, flipped)?;
            return Ok(());
        }
        if flipped && args.get("space").is_some_and(|v| !v.is_null()) {
            return Err(PaintError::invalid_argument(
                "space cannot be used in a flipped placement (the perspective would not match)",
            ));
        }
        self.draw(canvas, &op.command, args)
    }

    /// 再帰のたびに積まれるスタックを減らすため、描画の呼び出しは別の関数に分ける。
    #[inline(never)]
    fn draw(
        &mut self,
        canvas: &mut Project,
        command: &str,
        args: Map<String, Value>,
    ) -> Result<()> {
        let mut warnings = Vec::new();
        crate::batch::exec_op(canvas, command, args, &mut warnings)?;
        for w in warnings {
            if self.warnings.len() < MAX_WARNINGS && !self.warnings.contains(&w) {
                self.warnings.push(w);
            }
        }
        Ok(())
    }
}

/// 配置の `depth` を、定義と貼り先のレイヤーに合わせて解決する。
fn place_depth(p: &Project, a: &PlaceArgs, with_depth: bool) -> Result<Option<DepthSpec>> {
    if with_depth && a.depth.is_none() {
        let target = p.active_layer_ref().depth.is_some();
        return Ok(target.then_some(DepthSpec::Constant(0.0)));
    }
    let spec = depth::resolve(p, &a.depth)?;
    if with_depth && matches!(spec, Some(DepthSpec::Plane { .. })) {
        return Err(PaintError::invalid_argument(format!(
            "definition '{}' draws with depth itself, so depth of place must be a number \
             that shifts the whole definition",
            a.name
        )));
    }
    Ok(spec)
}

/// 描き終えた定義を、反転して貼る。深度付きレイヤーへは、定義の中の深度に `depth` を足して
/// (定義が深度を使っていなければ `depth` をそのまま使い)比べながら貼る。
fn paste(p: &mut Project, canvas: &Project, a: &PlaceArgs, depth: Option<DepthSpec>) -> DepthTally {
    let (w, h) = (canvas.width, canvas.height);
    let layer = canvas.active_layer_ref();
    let pixels = oriented(&layer.pixels, w, h, a);
    let mode = paint_mode(a.blend);
    let (cw, ch) = (p.width, p.height);
    let target = p.active_layer_mut();
    let Some(spec) = depth else {
        let (changed, _) = crate::share::paste(target, cw, ch, &pixels, w, h, a.x, a.y, mode);
        return DepthTally {
            changed,
            ..DepthTally::default()
        };
    };
    let own = layer.depth.as_ref().map(|d| oriented(&d.0, w, h, a));
    let soft = layer.soft_depth.as_ref().map(|d| oriented(d, w, h, a));
    let at = |i: usize, x: i64, y: i64| {
        let base = spec.at(x, y);
        match (&own, &soft) {
            // 不透明な物が無い画素では、そこに描いた半透明の色の深度を使う
            (Some(own), Some(soft)) => {
                let local = if own[i] == EMPTY { soft[i] } else { own[i] };
                core_depth::store(local as f64 + base as f64)
            }
            _ => base,
        }
    };
    crate::share::paste_depth(target, cw, ch, &pixels, w, a.x, a.y, mode, at)
}

/// 配置の反転を反映した並び。
fn oriented<'a, T: Copy>(src: &'a [T], w: u32, h: u32, a: &PlaceArgs) -> Cow<'a, [T]> {
    if a.flip_x || a.flip_y {
        (0..h * w)
            .map(|i| {
                let (x, y) = (i % w, i / w);
                let x = if a.flip_x { w - 1 - x } else { x };
                let y = if a.flip_y { h - 1 - y } else { y };
                src[(y * w + x) as usize]
            })
            .collect::<Vec<T>>()
            .into()
    } else {
        src.into()
    }
}
