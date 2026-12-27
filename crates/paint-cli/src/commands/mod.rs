//! CLIコマンドのディスパッチ。操作本体とJSON応答構築はpaint-opsに集約されており、
//! ここではロード/保存・履歴に乗せるかの選択・操作ログの記録だけを担う。

mod batch;
mod images;
mod log;
mod montage;
mod session;

use paint_core::oplog::{self, LogEntry};
use paint_core::Result;
use paint_ops::{
    definition, draw as ops_draw, frame, guide, history, landmark, layer, observe, palette,
    perspective, pixelmap, region, share,
};
use serde_json::{json, Value};

use crate::cli::*;
use session::{mutate, mutate_no_history, read_only};

/// 全コマンドを操作ログ(JSONL)へ記録して実行する。
/// log系コマンドはログ自身の観察なので、montage は --file と無関係なので記録しない。
pub fn run(cli: Cli) -> Result<Value> {
    if matches!(cli.command, Command::Log { .. } | Command::Montage(_)) {
        return dispatch(cli, None);
    }
    let file = cli.file.clone();
    // batchは内部操作のエントリと外側のエントリを同じbatch_idで関連付ける
    let batch_id = matches!(cli.command, Command::Batch(_)).then(oplog::new_batch_id);
    let mut entry = LogEntry::new(
        oplog::SOURCE_CLI,
        cli.command.name(),
        cli.command.log_args(),
    );
    let result = dispatch(cli, batch_id.as_deref());
    match &result {
        Ok(data) => entry.note_success(data),
        Err(e) => entry.note_failure(e.code(), e.to_string()),
    }
    entry.batch_id = batch_id;
    oplog::append_best_effort(&file, &entry);
    result
}

fn dispatch(cli: Cli, batch_id: Option<&str>) -> Result<Value> {
    let file = cli.file.as_path();
    match cli.command {
        Command::New(args) => paint_ops::project::create(file, args).map(|(_, data)| data),
        Command::Info(args) => read_only(file, |p| Ok(paint_ops::project::info(p, file, &args))),
        Command::Layer { cmd } => match cmd {
            LayerCmd::List => read_only(file, |p| Ok(layer::list(p))),
            // 選択の切替は内容を変えないので undo 履歴に乗せない(redo も消さない)
            LayerCmd::Select(args) => mutate_no_history(file, |p| layer::select(p, args)),
            LayerCmd::Add(args) => mutate(file, |p, _| layer::add(p, args)),
            LayerCmd::Share(args) => mutate(file, |p, w| layer::share(p, args, w)),
            LayerCmd::Unshare(args) => mutate(file, |p, _| layer::unshare(p, args)),
            LayerCmd::Show(args) => mutate(file, |p, _| layer::set_visible(p, args, true)),
            LayerCmd::Hide(args) => mutate(file, |p, _| layer::set_visible(p, args, false)),
            LayerCmd::Opacity(args) => mutate(file, |p, _| layer::set_opacity(p, args)),
            LayerCmd::Describe(args) => mutate(file, |p, _| layer::describe(p, args)),
            LayerCmd::DepthReset(args) => mutate(file, |p, _| layer::depth_reset(p, args)),
            LayerCmd::DepthRemove(args) => mutate(file, |p, _| layer::depth_remove(p, args)),
            LayerCmd::Remove(args) => mutate(file, |p, _| layer::remove(p, args)),
            LayerCmd::Merge(args) => mutate(file, |p, _| layer::merge(p, args)),
        },
        Command::Draw { cmd } => mutate(file, |p, warnings| match cmd {
            DrawCmd::Pixel(args) => ops_draw::pixel(p, args, warnings),
            DrawCmd::Line(args) => ops_draw::line(p, args, warnings),
            DrawCmd::Rect(args) => ops_draw::rect(p, args, warnings),
            DrawCmd::Ellipse(args) => ops_draw::ellipse(p, args, warnings),
            DrawCmd::Polygon(args) => ops_draw::polygon(p, args, warnings),
            DrawCmd::Curve(args) => ops_draw::curve(p, args, warnings),
            DrawCmd::Text(args) => ops_draw::text(p, args, warnings),
            DrawCmd::Gradient(args) => ops_draw::gradient(p, args, warnings),
            DrawCmd::Grid(args) => pixelmap::draw_grid(p, args, warnings),
            DrawCmd::Scatter(args) => paint_ops::scatter::scatter(p, args, warnings),
        }),
        Command::Fill(args) => mutate(file, |p, warnings| ops_draw::fill(p, args, warnings)),
        Command::Outline(args) => mutate(file, |p, warnings| ops_draw::outline(p, args, warnings)),
        Command::Stamp(args) => mutate(file, |p, warnings| share::stamp(p, args, warnings)),
        Command::Define(args) => {
            let definition = definition::read(&args.input)?;
            mutate_no_history(file, |p| definition::define(p, definition))
        }
        Command::Undefine(args) => mutate_no_history(file, |p| definition::undefine(p, args)),
        Command::Definitions(args) => read_only(file, |p| definition::list(p, &args)),
        Command::Place(args) => mutate(file, |p, warnings| definition::place(p, args, warnings)),
        Command::Import {
            cmd: ImportCmd::Png(args),
        } => mutate(file, |p, warnings| share::import_png(p, args, warnings)),
        Command::Region { cmd } => match cmd {
            RegionCmd::List => read_only(file, |p| Ok(region::list(p))),
            // define / undefine は checkpoint save と同様の履歴外メタデータ操作
            // define / undefine は checkpoint save と同様の履歴外メタデータ操作
            RegionCmd::Define(args) => mutate_no_history(file, |p| region::define(p, args)),
            RegionCmd::Undefine(args) => mutate_no_history(file, |p| region::undefine(p, args)),
            RegionCmd::Copy(args) => mutate(file, |p, _| region::copy_or_move(p, args, false)),
            RegionCmd::Move(args) => mutate(file, |p, _| region::copy_or_move(p, args, true)),
            RegionCmd::Mirror(args) => mutate(file, |p, _| region::mirror(p, args)),
            RegionCmd::Recolor(args) => {
                mutate(file, |p, warnings| region::recolor(p, args, warnings))
            }
            RegionCmd::Rotate(args) => mutate(file, |p, _| region::rotate(p, args)),
            RegionCmd::Scale(args) => mutate(file, |p, _| region::scale(p, args)),
            RegionCmd::Warp(args) => mutate(file, |p, _| region::warp(p, args)),
        },
        Command::Get { cmd } => match cmd {
            GetCmd::Pixel(args) => read_only(file, |p| observe::get_pixel(p, args)),
            GetCmd::Grid(args) => read_only(file, |p| pixelmap::get_grid(p, args)),
        },
        Command::Analyze(args) => read_only(file, |p| observe::analyze(p, args)),
        Command::Diff(args) => read_only(file, |p| images::diff(p, args)),
        Command::Export(args) => read_only(file, |p| images::export(p, args)),
        Command::Compact(args) => read_only(file, |p| paint_ops::compact::compact(p, file, args)),
        Command::Preview(args) => read_only(file, |p| images::preview(p, args)),
        Command::Montage(args) => montage::run(args),
        Command::Palette { cmd } => match cmd {
            PaletteCmd::List => read_only(file, |p| Ok(palette::list(p))),
            // undo履歴に乗せないメタ設定
            PaletteCmd::Mode(args) => mutate_no_history(file, |p| palette::mode(p, args)),
            PaletteCmd::Add(args) => mutate(file, |p, _| palette::add(p, args)),
            PaletteCmd::Remove(args) => mutate(file, |p, _| palette::remove(p, args)),
            PaletteCmd::Import(args) => mutate(file, |p, _| share::palette_import(p, args)),
            PaletteCmd::Export(args) => read_only(file, |p| share::palette_export(p, args)),
        },
        Command::Undo(args) => mutate_no_history(file, |p| history::undo_redo(p, args.steps, true)),
        Command::Redo(args) => {
            mutate_no_history(file, |p| history::undo_redo(p, args.steps, false))
        }
        Command::Checkpoint { cmd } => match cmd {
            CheckpointCmd::List => read_only(file, |p| Ok(history::checkpoint_list(p))),
            CheckpointCmd::Save(args) => {
                mutate_no_history(file, |p| history::checkpoint_save(p, &args.name))
            }
            CheckpointCmd::Restore(args) => {
                mutate_no_history(file, |p| history::checkpoint_restore(p, &args.name))
            }
        },
        Command::Frame { cmd } => match cmd {
            FrameCmd::List => read_only(file, |p| Ok(frame::list(p))),
            FrameCmd::Diff(args) => read_only(file, |p| frame::diff(p, &args)),
            FrameCmd::Select(args) => mutate_no_history(file, |p| frame::select(p, args)),
            FrameCmd::Add(args) => mutate(file, |p, _| frame::add(p, args)),
            FrameCmd::Remove(args) => mutate(file, |p, _| frame::remove(p, args)),
            FrameCmd::Move(args) => mutate(file, |p, _| frame::reorder(p, args)),
            FrameCmd::Duration(args) => mutate(file, |p, _| frame::duration(p, args)),
        },
        Command::Sheet {
            cmd: SheetCmd::Export(args),
        } => read_only(file, |p| images::sheet_export(p, args)),
        Command::Animate {
            cmd: AnimateCmd::Export(args),
        } => read_only(file, |p| {
            observe::animate_export(p, &args.output, args.scale, args.loops, args.format)
        }),
        Command::Batch(args) => {
            let batch_id = batch_id.expect("run() generates a batch_id for batch");
            batch::run(file, args, batch_id)
        }
        Command::Quantize(args) => mutate(file, |p, _| palette::quantize(p, args)),
        // 名前付きregionと同じく、絵の内容ではないメタデータなので undo 履歴に乗せない
        Command::Perspective { cmd } => match cmd {
            PerspectiveCmd::Set(args) => mutate_no_history(file, |p| perspective::set(p, args)),
            PerspectiveCmd::Clear => mutate_no_history(file, perspective::clear),
            PerspectiveCmd::Info => read_only(file, |p| {
                Ok(json!({ "perspective": perspective::describe(p) }))
            }),
            PerspectiveCmd::Project(args) => read_only(file, |p| perspective::project(p, &args)),
            PerspectiveCmd::Locate(args) => read_only(file, |p| perspective::locate(p, &args)),
        },
        Command::Landmark { cmd } => match cmd {
            LandmarkCmd::Add(args) => mutate_no_history(file, |p| landmark::add(p, args)),
            LandmarkCmd::Remove(args) => mutate_no_history(file, |p| landmark::remove(p, args)),
            LandmarkCmd::List => read_only(file, |p| Ok(landmark::list(p))),
        },
        Command::Measure(args) => read_only(file, |p| landmark::measure(p, &args)),
        Command::Guide { cmd } => match cmd {
            GuideCmd::Set(args) => mutate_no_history(file, |p| guide::set(p, args)),
            GuideCmd::Adjust(args) => mutate_no_history(file, |p| guide::adjust(p, args)),
            GuideCmd::Clear => mutate_no_history(file, guide::clear),
            GuideCmd::Info => read_only(file, |p| Ok(json!({ "guide": guide::describe(p) }))),
            GuideCmd::Diff(args) => read_only(file, |p| images::guide_diff(p, args)),
        },
        Command::Log { cmd } => match cmd {
            LogCmd::Analyze(args) => log::analyze(file, args),
            LogCmd::Seed => log::seed(file),
        },
    }
}
