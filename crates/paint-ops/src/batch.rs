//! batch: 操作列の一括実行。
//!
//! CLI(スクリプトファイル)とMCP(operations引数)の両方から同じ実装を使う。
//! フロントエンドの mutate ラッパー内で `run` を呼ぶことで、全成功時のみ保存・
//! 単一undoエントリの意味論になる。各操作は `source: "batch"` + 共通の batch_id で
//! 操作ログに記録する(途中失敗時、成功として記録済みの先行操作はロールバックされている)。

use std::path::Path;

use paint_core::oplog::{self, LogEntry};
use paint_core::{PaintError, Project, Result};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};

use crate::util::parse_args;

#[derive(Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct BatchOpSpec {
    /// ドット区切りコマンド名(draw.pixel / region.move / layer.add など)
    pub command: String,
    #[serde(default)]
    pub args: Map<String, Value>,
}

/// batch内の1操作をディスパッチする。変更系操作のみ許可する。
pub fn exec_op(
    p: &mut Project,
    command: &str,
    args: Map<String, Value>,
    warnings: &mut Vec<String>,
) -> Result<Value> {
    match command {
        "draw.pixel" => crate::draw::pixel(p, parse_args(args)?, warnings),
        "draw.line" => crate::draw::line(p, parse_args(args)?, warnings),
        "draw.rect" => crate::draw::rect(p, parse_args(args)?, warnings),
        "draw.ellipse" => crate::draw::ellipse(p, parse_args(args)?, warnings),
        "draw.polygon" => crate::draw::polygon(p, parse_args(args)?, warnings),
        "draw.curve" => crate::draw::curve(p, parse_args(args)?, warnings),
        "draw.text" => crate::draw::text(p, parse_args(args)?, warnings),
        "draw.gradient" => crate::draw::gradient(p, parse_args(args)?, warnings),
        "draw.grid" => crate::pixelmap::draw_grid(p, parse_args(args)?, warnings),
        "draw.scatter" => crate::scatter::scatter(p, parse_args(args)?, warnings),
        "outline" => crate::draw::outline(p, parse_args(args)?, warnings),
        "fill" => crate::draw::fill(p, parse_args(args)?, warnings),
        "region.copy" => crate::region::copy_or_move(p, parse_args(args)?, false),
        "region.move" => crate::region::copy_or_move(p, parse_args(args)?, true),
        "region.mirror" => crate::region::mirror(p, parse_args(args)?),
        "region.recolor" => crate::region::recolor(p, parse_args(args)?, warnings),
        "region.rotate" => crate::region::rotate(p, parse_args(args)?),
        "region.scale" => crate::region::scale(p, parse_args(args)?),
        "region.warp" => crate::region::warp(p, parse_args(args)?),
        "region.define" => crate::region::define(p, parse_args(args)?),
        "region.undefine" => crate::region::undefine(p, parse_args(args)?),
        // perspective・landmark・define は region と同じく undo 履歴の対象外だが、batch 内では途中失敗時に他の操作と一緒に戻る
        "perspective.set" => crate::perspective::set(p, parse_args(args)?),
        "perspective.clear" => crate::perspective::clear(p),
        "landmark.add" => crate::landmark::add(p, parse_args(args)?),
        "landmark.remove" => crate::landmark::remove(p, parse_args(args)?),
        "define" => crate::definition::define(p, parse_args(args)?),
        "undefine" => crate::definition::undefine(p, parse_args(args)?),
        "place" => crate::definition::place(p, parse_args(args)?, warnings),
        "quantize" => crate::palette::quantize(p, parse_args(args)?),
        "layer.add" => crate::layer::add(p, parse_args(args)?),
        "layer.share" => crate::layer::share(p, parse_args(args)?, warnings),
        "layer.unshare" => crate::layer::unshare(p, parse_args(args)?),
        "layer.select" => crate::layer::select(p, parse_args(args)?),
        "layer.show" => crate::layer::set_visible(p, parse_args(args)?, true),
        "layer.hide" => crate::layer::set_visible(p, parse_args(args)?, false),
        "layer.opacity" => crate::layer::set_opacity(p, parse_args(args)?),
        "layer.describe" => crate::layer::describe(p, parse_args(args)?),
        "layer.depth_reset" => crate::layer::depth_reset(p, parse_args(args)?),
        "layer.depth_remove" => crate::layer::depth_remove(p, parse_args(args)?),
        "layer.remove" => crate::layer::remove(p, parse_args(args)?),
        "layer.merge" => crate::layer::merge(p, parse_args(args)?),
        "palette.add" => crate::palette::add(p, parse_args(args)?),
        "palette.remove" => crate::palette::remove(p, parse_args(args)?),
        "palette.import" => crate::share::palette_import(p, parse_args(args)?),
        // 単発の palette mode は undo 履歴外だが、batch 内では途中失敗時に他の操作と一緒に戻る
        "palette.mode" => crate::palette::mode(p, parse_args(args)?),
        "stamp" => crate::share::stamp(p, parse_args(args)?, warnings),
        "import.png" => crate::share::import_png(p, parse_args(args)?, warnings),
        "frame.add" => crate::frame::add(p, parse_args(args)?),
        "frame.select" => crate::frame::select(p, parse_args(args)?),
        "frame.remove" => crate::frame::remove(p, parse_args(args)?),
        "frame.move" => crate::frame::reorder(p, parse_args(args)?),
        "frame.duration" => crate::frame::duration(p, parse_args(args)?),
        _ => Err(PaintError::invalid_argument(format!(
            "unknown or not allowed batch command: {command} \
             (only draw / fill / outline / stamp / define / undefine / place / import.png / region / layer / palette.add / palette.remove / palette.import / palette.mode / perspective.set / perspective.clear / landmark.add / landmark.remove / frame / quantize)"
        ))),
    }
}

/// 操作列を順に実行し、各操作を操作ログへ記録する。
/// 失敗時は BatchFailed を返す(呼び出し側の mutate ラッパーがロールバックする)。
pub fn run(p: &mut Project, file: &Path, ops: Vec<BatchOpSpec>, batch_id: &str) -> Result<Value> {
    run_logged(p, ops, batch_id, &mut |entry| {
        oplog::append_best_effort(file, entry)
    })
}

/// `run` の本体。各操作のログエントリを `log` へ渡す(batch --create は成功するまで書き出さない)。
pub fn run_logged(
    p: &mut Project,
    ops: Vec<BatchOpSpec>,
    batch_id: &str,
    log: &mut dyn FnMut(&LogEntry),
) -> Result<Value> {
    if ops.is_empty() {
        return Err(PaintError::invalid_argument("batch has no operations"));
    }
    let mut results = Vec::with_capacity(ops.len());
    for (index, op) in ops.into_iter().enumerate() {
        let mut entry = LogEntry::new(
            oplog::SOURCE_BATCH,
            op.command.clone(),
            Value::Object(op.args.clone()),
        );
        entry.batch_id = Some(batch_id.to_string());
        let mut warnings = Vec::new();
        match exec_op(p, &op.command, op.args, &mut warnings) {
            Ok(mut data) => {
                entry.note_success(&data);
                log(&entry);
                if let Value::Object(map) = &mut data {
                    if !warnings.is_empty() {
                        map.insert("warnings".into(), json!(warnings));
                    }
                }
                results.push(json!({ "command": op.command, "data": data }));
            }
            Err(source) => {
                entry.note_failure(source.code(), source.to_string());
                log(&entry);
                return Err(PaintError::BatchFailed {
                    index,
                    command: op.command,
                    source: Box::new(source),
                });
            }
        }
    }
    Ok(json!({
        "operations_applied": results.len(),
        "results": results,
        "batch_id": batch_id,
    }))
}
