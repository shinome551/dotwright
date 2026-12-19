//! CLIコマンドのディスパッチ。操作本体とJSON応答構築はpaint-opsに集約されており、
//! ここではロード/保存・履歴の積み方・操作ログの記録だけを担う。

mod montage;

use std::path::Path;

use paint_core::oplog::{self, LogEntry};
use paint_core::{diff, render, PaintError, Project, Result};
use paint_ops::{
    batch, definition, draw as ops_draw, frame, guide, history, landmark, layer, observe, palette,
    perspective, pixelmap, region, share,
};
use serde_json::{json, Value};

use crate::cli::*;

/// 全コマンドを操作ログ(JSONL)へ記録して実行する。
/// log系コマンドはログ自身の観察なので、montage は --file と無関係なので記録しない。
pub fn run(cli: Cli) -> Result<Value> {
    if matches!(cli.command, Command::Log { .. } | Command::Montage(_)) {
        return dispatch(cli, None);
    }
    let file = cli.file.clone();
    // batchは内部操作のエントリと外側のエントリを同じbatch_idで関連付ける
    let batch_id = matches!(cli.command, Command::Batch(_)).then(oplog::new_batch_id);
    let mut entry = LogEntry::new("cli", cli.command.name(), cli.command.log_args());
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
            cmd => mutate(file, |p, _| cmd_layer(p, cmd)),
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
            cmd @ (RegionCmd::Define(_) | RegionCmd::Undefine(_)) => {
                mutate_no_history(file, |p| cmd_region(p, cmd, &mut Vec::new()))
            }
            cmd => mutate(file, |p, warnings| cmd_region(p, cmd, warnings)),
        },
        Command::Get { cmd } => match cmd {
            GetCmd::Pixel(args) => read_only(file, |p| observe::get_pixel(p, args)),
            GetCmd::Grid(args) => read_only(file, |p| pixelmap::get_grid(p, args)),
        },
        Command::Analyze(args) => read_only(file, |p| observe::analyze(p, args)),
        Command::Diff(args) => read_only(file, |p| cmd_diff(p, args)),
        Command::Export(args) => read_only(file, |p| {
            let (w, h) = render::export_png(p, &args.output, args.scale)?;
            Ok(json!({
                "output": args.output.display().to_string(),
                "width": w, "height": h,
                "scale": args.scale.unwrap_or(1),
            }))
        }),
        Command::Preview(args) => read_only(file, |p| {
            let spec = observe::PreviewSpec {
                region: args.region.as_deref(),
                scale: args.scale,
                max_side: args.max_side,
                grid: args.grid,
                background: args.background.as_deref(),
                layer: args.layer.as_deref(),
                exclude_layers: &args.exclude_layer,
                guide: args.guide,
                flip: args.flip,
                grayscale: args.grayscale,
                blur: args.blur,
                downscale: args.downscale,
                landmarks: args.landmarks,
                landmark_lines: &args.landmark_line,
                onion: observe::OnionSpec {
                    range: args.onion,
                    opacity: args.onion_opacity,
                    no_loop: args.no_loop,
                },
            };
            let (pixels, w, h, mut data) = observe::preview_image(p, spec)?;
            render::write_png(&args.output, &pixels, w, h)?;
            data["output"] = json!(args.output.display().to_string());
            Ok(data)
        }),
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
            cmd => mutate(file, |p, _| cmd_frame(p, cmd)),
        },
        Command::Sheet {
            cmd: SheetCmd::Export(args),
        } => read_only(file, |p| {
            let layout = render::sheet_export_png(p, &args.output, args.columns, args.scale)?;
            let mut data = serde_json::to_value(layout).expect("serializable");
            data["output"] = json!(args.output.display().to_string());
            Ok(data)
        }),
        Command::Animate {
            cmd: AnimateCmd::Export(args),
        } => read_only(file, |p| {
            observe::animate_export(p, &args.output, args.scale, args.loops, args.format)
        }),
        Command::Batch(args) => {
            let batch_id = batch_id.expect("run() generates a batch_id for batch");
            cmd_batch(file, args, batch_id)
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
            GuideCmd::Diff(args) => read_only(file, |p| {
                let (view, mut data) = guide::diff(p, &args.compare)?;
                if let Some(output) = &args.output {
                    let (pixels, w, h) = guide::diff_image(&view, args.scale, &mut data)?;
                    render::write_png(output, &pixels, w, h)?;
                    data["output"] = json!(output.display().to_string());
                }
                Ok(data)
            }),
        },
        Command::Log { cmd } => match cmd {
            LogCmd::Analyze(args) => cmd_log_analyze(file, args),
            LogCmd::Seed => cmd_log_seed(file),
        },
    }
}

fn cmd_layer(p: &mut Project, cmd: LayerCmd) -> Result<Value> {
    match cmd {
        LayerCmd::Add(args) => layer::add(p, args),
        LayerCmd::Select(_) => unreachable!("handled outside undo history"),
        LayerCmd::Show(args) => layer::set_visible(p, args, true),
        LayerCmd::Hide(args) => layer::set_visible(p, args, false),
        LayerCmd::Opacity(args) => layer::set_opacity(p, args),
        LayerCmd::Describe(args) => layer::describe(p, args),
        LayerCmd::Remove(args) => layer::remove(p, args),
        LayerCmd::Merge(args) => layer::merge(p, args),
        LayerCmd::List => unreachable!("handled as read-only"),
    }
}

fn cmd_region(p: &mut Project, cmd: RegionCmd, warnings: &mut Vec<String>) -> Result<Value> {
    match cmd {
        RegionCmd::Copy(args) => region::copy_or_move(p, args, false),
        RegionCmd::Move(args) => region::copy_or_move(p, args, true),
        RegionCmd::Mirror(args) => region::mirror(p, args),
        RegionCmd::Recolor(args) => region::recolor(p, args, warnings),
        RegionCmd::Rotate(args) => region::rotate(p, args),
        RegionCmd::Scale(args) => region::scale(p, args),
        RegionCmd::Warp(args) => region::warp(p, args),
        RegionCmd::Define(args) => region::define(p, args),
        RegionCmd::Undefine(args) => region::undefine(p, args),
        RegionCmd::List => unreachable!("handled as read-only"),
    }
}

fn cmd_frame(p: &mut Project, cmd: FrameCmd) -> Result<Value> {
    match cmd {
        FrameCmd::Add(args) => frame::add(p, args),
        FrameCmd::Select(_) => unreachable!("handled outside undo history"),
        FrameCmd::Remove(args) => frame::remove(p, args),
        FrameCmd::Move(args) => frame::reorder(p, args),
        FrameCmd::Duration(args) => frame::duration(p, args),
        FrameCmd::List | FrameCmd::Diff(_) => unreachable!("handled as read-only"),
    }
}

fn cmd_diff(p: &Project, args: DiffArgs) -> Result<Value> {
    let (result, mut data) =
        observe::diff_stats(p, &args.from, args.to.as_deref(), args.region.as_deref())?;
    if let Some(output) = &args.output {
        // export / preview と同じ検証を通す(scale 0 の panic と巨大出力を防ぐ)
        let scale = match args.scale {
            Some(s) => render::validate_scale(result.width, result.height, s)?,
            None => render::default_preview_scale(result.width, result.height),
        };
        let image = diff::diff_image(&result.before, &result.after);
        let scaled = render::scale_pixels(&image, result.width, result.height, scale);
        render::write_png(output, &scaled, result.width * scale, result.height * scale)?;
        data["output"] = json!(output.display().to_string());
        data["scale"] = json!(scale);
    }
    Ok(data)
}

/// batch: JSONスクリプトの操作列を一括実行。全成功時のみ保存し、
/// undo 履歴にはバッチ全体を1エントリとして積む。
fn cmd_batch(file: &Path, args: BatchArgs, batch_id: &str) -> Result<Value> {
    let create = if args.create {
        let (Some(width), Some(height)) = (args.width, args.height) else {
            return Err(PaintError::invalid_argument(
                "batch --create requires --width and --height",
            ));
        };
        paint_ops::project::check_target(file, args.force)?;
        Some(NewArgs {
            width,
            height,
            background: args.background.clone(),
            force: args.force,
            palette: args.palette.clone(),
        })
    } else {
        let given = [
            ("--width", args.width.is_some()),
            ("--height", args.height.is_some()),
            ("--background", args.background.is_some()),
            ("--palette", args.palette.is_some()),
            ("--force", args.force),
        ];
        if let Some((flag, _)) = given.iter().find(|(_, set)| *set) {
            return Err(PaintError::invalid_argument(format!(
                "{flag} is only valid with batch --create"
            )));
        }
        None
    };
    let script = std::fs::read_to_string(&args.script).map_err(|e| {
        PaintError::invalid_argument(format!(
            "cannot read batch script {}: {e}",
            args.script.display()
        ))
    })?;
    let ops: Vec<BatchOpSpec> = serde_json::from_str(&script)
        .map_err(|e| PaintError::invalid_argument(format!("invalid batch script JSON: {e}")))?;
    match create {
        Some(new_args) => batch_create(file, &new_args, ops, batch_id),
        None => mutate(file, |p, _| batch::run(p, file, ops, batch_id)),
    }
}

/// batch --create: 新規 Project 上で操作列を実行し、全成功時だけファイルを作る(既存ファイル・ログは
/// 失敗時に一切触らない)。成功時は既存ログを退避し、作成直後の状態をリプレイ起点(seed)として
/// 書いてから各操作のエントリを書き出す。
fn batch_create(
    file: &Path,
    new_args: &NewArgs,
    ops: Vec<BatchOpSpec>,
    batch_id: &str,
) -> Result<Value> {
    let mut project = paint_ops::project::build(new_args)?;
    let seed = oplog::seed_entry("cli", &project)?;
    let before = project.take_snapshot();
    let mut entries = Vec::new();
    let mut data = batch::run_logged(&mut project, ops, batch_id, &mut |e| {
        entries.push(e.clone())
    })?;
    project.record_history(before);
    oplog::rotate_best_effort(file);
    project.save(file)?;
    let log = oplog::log_path(file);
    let to_write = if oplog::enabled() {
        entries.len() + 1
    } else {
        0
    };
    for entry in std::iter::once(&seed).chain(&entries).take(to_write) {
        if let Err(e) = oplog::append(&log, entry) {
            eprintln!("warning: cannot write operation log {}: {e}", log.display());
            break;
        }
    }
    data["created"] = json!(true);
    data["width"] = json!(project.width);
    data["height"] = json!(project.height);
    data["palette_size"] = json!(project.palette.len());
    data["undo_depth"] = json!(project.history.undo.len());
    Ok(data)
}

/// log analyze: 操作ログからコマンド頻度と頻出シーケンスを集計する(プロジェクトは読まない)。
fn cmd_log_analyze(file: &Path, args: LogAnalyzeArgs) -> Result<Value> {
    let path = oplog::log_path(file);
    let log = oplog::read_entries(&path)?;
    let analysis = oplog::analyze_log(
        &log.entries,
        &oplog::AnalyzeOptions {
            max_length: args.max_length,
            top: args.top,
            min_count: args.min_count,
        },
    )?;
    let mut data = serde_json::to_value(analysis).expect("serializable");
    data["log_file"] = json!(path.display().to_string());
    if log.skipped_lines > 0 {
        data["skipped_lines"] = json!(log.skipped_lines);
    }
    Ok(data)
}

/// log seed: 現在状態をリプレイ起点としてログへ強制追記する
/// (シード以前から存在するログの救済手段。ensure と違い既存ログにも書く)。
fn cmd_log_seed(file: &Path) -> Result<Value> {
    let project = Project::load(file)?;
    let entry = oplog::seed_entry("cli", &project)?;
    let path = oplog::log_path(file);
    oplog::append(&path, &entry)?;
    Ok(json!({
        "log_file": path.display().to_string(),
        "seeded": true,
    }))
}

/// 読み取り専用コマンド: 保存せず、undo履歴にも乗せない。
fn read_only<F>(file: &Path, f: F) -> Result<Value>
where
    F: FnOnce(&Project) -> Result<Value>,
{
    let project = Project::load(file)?;
    f(&project)
}

/// 変更系コマンド: 操作前スナップショットとの差分をundoへ積み、成功時のみ保存する。
/// palette limited モードの警告は `warnings` 経由で応答に載る。
fn mutate<F>(file: &Path, f: F) -> Result<Value>
where
    F: FnOnce(&mut Project, &mut Vec<String>) -> Result<Value>,
{
    let mut project = Project::load(file)?;
    // 既存 .paint がログを持たない場合、操作前の状態をリプレイ起点として記録する
    oplog::ensure_seed_best_effort(file, "cli", &project);
    let before = project.take_snapshot();
    let mut warnings = Vec::new();
    let mut data = f(&mut project, &mut warnings)?;
    project.record_history(before);
    project.save(file)?;
    if let Value::Object(map) = &mut data {
        map.insert("undo_depth".into(), json!(project.history.undo.len()));
        if !warnings.is_empty() {
            map.insert("warnings".into(), json!(warnings));
        }
    }
    Ok(data)
}

/// undo / redo / checkpoint / palette mode / region define / layer・frame select など、
/// undo履歴に乗せない変更系コマンド: 成功時のみ保存する。
fn mutate_no_history<F>(file: &Path, f: F) -> Result<Value>
where
    F: FnOnce(&mut Project) -> Result<Value>,
{
    let mut project = Project::load(file)?;
    oplog::ensure_seed_best_effort(file, "cli", &project);
    let data = f(&mut project)?;
    project.save(file)?;
    Ok(data)
}
