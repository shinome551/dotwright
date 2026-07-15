use std::path::Path;

use clap::Parser;
use paint_core::analyze::{self, layer_infos};
use paint_core::draw::{self, PaintMode};
use paint_core::project::FORMAT_VERSION;
use paint_core::oplog::{self, LogEntry};
use paint_core::region::{self, MirrorAxis, Rect, Rotation};
use paint_core::{diff, grid, render};
use paint_core::{Color, PaintError, PaletteMode, Project, Result};
use serde_json::{json, Value};

use crate::cli::*;

/// 全コマンドを操作ログ(JSONL)へ記録して実行する。
/// log系コマンドはログ自身の観察なので記録しない。
pub fn run(cli: Cli) -> Result<Value> {
    if matches!(cli.command, Command::Log { .. }) {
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
        Command::New(args) => cmd_new(file, args),
        Command::Info => read_only(file, cmd_info),
        Command::Layer { cmd } => match cmd {
            LayerCmd::List => read_only(file, |p| Ok(json!({ "layers": layer_infos(p) }))),
            cmd => mutate(file, |p, _| cmd_layer(p, cmd)),
        },
        Command::Draw { cmd } => mutate(file, |p, warnings| cmd_draw(p, cmd, warnings)),
        Command::Fill(args) => mutate(file, |p, warnings| {
            let color = resolve_draw_color(p, &args.color, warnings)?;
            let (w, h) = (p.width, p.height);
            let changed = draw::flood_fill(p.active_layer_mut(), w, h, args.x, args.y, color)?;
            Ok(changed_data(p, changed))
        }),
        Command::Region { cmd } => match cmd {
            RegionCmd::List => read_only(file, |p| Ok(json!({ "regions": p.regions }))),
            // define / undefine は checkpoint save と同様の履歴外メタデータ操作
            cmd @ (RegionCmd::Define(_) | RegionCmd::Undefine(_)) => {
                let mut project = Project::load(file)?;
                let data = cmd_region(&mut project, cmd, &mut Vec::new())?;
                project.save(file)?;
                Ok(data)
            }
            cmd => mutate(file, |p, warnings| cmd_region(p, cmd, warnings)),
        },
        Command::Get { cmd: GetCmd::Pixel(args) } => read_only(file, |p| cmd_get_pixel(p, args)),
        Command::Analyze(args) => read_only(file, |p| {
            let data = analyze::analyze(
                p,
                args.layer.as_deref(),
                args.top_colors,
                args.region.as_deref(),
            )?;
            Ok(serde_json::to_value(data).expect("serializable"))
        }),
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
            let region = args.region.as_deref();
            let (w, h, scale) = if args.grid {
                let (pixels, w, h, scale) = grid::grid_preview(p, args.scale, region)?;
                render::write_png(&args.output, &pixels, w, h)?;
                (w, h, scale)
            } else {
                render::preview_png(p, &args.output, args.scale, region)?
            };
            let mut data = json!({
                "output": args.output.display().to_string(),
                "width": w, "height": h, "scale": scale, "grid": args.grid,
            });
            if let Some(name) = region {
                data["region"] = json!(name);
            }
            Ok(data)
        }),
        Command::Palette { cmd } => match cmd {
            PaletteCmd::List => read_only(file, |p| Ok(json!({ "palette": p.palette }))),
            PaletteCmd::Mode(args) => cmd_palette_mode(file, args),
            cmd => mutate(file, |p, _| cmd_palette(p, cmd)),
        },
        Command::Undo(args) => cmd_undo_redo(file, args.steps, true),
        Command::Redo(args) => cmd_undo_redo(file, args.steps, false),
        Command::Checkpoint { cmd } => cmd_checkpoint(file, cmd),
        Command::Frame { cmd } => match cmd {
            FrameCmd::List => read_only(file, |p| {
                Ok(json!({
                    "frames": p.frame_list(),
                    "active_frame": p.active_frame_index(),
                }))
            }),
            cmd => mutate(file, |p, _| cmd_frame(p, cmd)),
        },
        Command::Sheet { cmd: SheetCmd::Export(args) } => read_only(file, |p| {
            let layout = render::sheet_export_png(p, &args.output, args.columns, args.scale)?;
            let mut data = serde_json::to_value(layout).expect("serializable");
            data["output"] = json!(args.output.display().to_string());
            Ok(data)
        }),
        Command::Animate { cmd: AnimateCmd::Export(args) } => read_only(file, |p| {
            let (w, h) = render::animate_export_png(p, &args.output, args.scale, args.loops)?;
            Ok(json!({
                "output": args.output.display().to_string(),
                "width": w, "height": h,
                "scale": args.scale.unwrap_or(1),
                "frame_count": p.frames.len(),
                "loops": args.loops,
            }))
        }),
        Command::Batch(args) => {
            let batch_id = batch_id.expect("run() generates a batch_id for batch");
            cmd_batch(file, args, batch_id)
        }
        Command::Quantize(args) => mutate(file, |p, _| cmd_quantize(p, args)),
        Command::Log { cmd: LogCmd::Analyze(args) } => cmd_log_analyze(file, args),
    }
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

/// 描画色の解決 + パレット制約チェック(limited=警告 / locked=エラー)。
fn resolve_draw_color(
    project: &Project,
    spec: &str,
    warnings: &mut Vec<String>,
) -> Result<Color> {
    let color = project.resolve_color(spec)?;
    if let Some(w) = project.check_palette_constraint(color)? {
        warnings.push(w);
    }
    Ok(color)
}

/// 変更系描画コマンドの共通応答データ。
fn changed_data(project: &Project, changed: u64) -> Value {
    json!({
        "changed_pixels": changed,
        "layer": project.active_layer_ref().name,
    })
}

fn cmd_new(file: &Path, args: NewArgs) -> Result<Value> {
    if file.exists() && !args.force {
        return Err(PaintError::invalid_argument(format!(
            "file already exists: {} (use --force to overwrite)",
            file.display()
        )));
    }
    let background = args
        .background
        .as_deref()
        .map(Color::parse)
        .transpose()?;
    let mut project = Project::new(args.width, args.height, background)?;
    project.save(file)?;
    Ok(json!({
        "file": file.display().to_string(),
        "width": project.width,
        "height": project.height,
        "layers": ["background"],
    }))
}

fn cmd_info(project: &Project) -> Result<Value> {
    Ok(json!({
        "format_version": FORMAT_VERSION,
        "width": project.width,
        "height": project.height,
        "frame_count": project.frames.len(),
        "active_frame": project.active_frame_index(),
        "frames": project.frame_list(),
        "active_layer": project.active_layer_ref().name,
        "layers": layer_infos(project),
        "palette": project.palette,
        "regions": project.regions,
        "history": {
            "undo_depth": project.history.undo.len(),
            "redo_depth": project.history.redo.len(),
            "limit": project.history.history_limit,
            "checkpoints": project.history.checkpoints.keys().collect::<Vec<_>>(),
        },
        "metadata": project.metadata,
    }))
}

fn cmd_layer(project: &mut Project, cmd: LayerCmd) -> Result<Value> {
    match cmd {
        LayerCmd::Add(args) => {
            let layer = project.add_layer(&args.name, args.index)?;
            let (id, name) = (layer.id, layer.name.clone());
            let index = project.layer_index_by_name(&name)?;
            Ok(json!({ "layer": name, "id": id, "index": index, "active": true }))
        }
        LayerCmd::Select(args) => {
            project.select_layer(&args.name)?;
            Ok(json!({ "active_layer": args.name }))
        }
        LayerCmd::Show(args) => {
            project.set_layer_visible(&args.name, true)?;
            Ok(json!({ "layer": args.name, "visible": true }))
        }
        LayerCmd::Hide(args) => {
            project.set_layer_visible(&args.name, false)?;
            Ok(json!({ "layer": args.name, "visible": false }))
        }
        LayerCmd::Describe(args) => {
            if args.tag.is_none() && args.description.is_none() {
                return Err(PaintError::invalid_argument(
                    "specify --tag and/or --description",
                ));
            }
            project.describe_layer(&args.name, args.tag.as_deref(), args.description.as_deref())?;
            let layer = project.layer_by_name(&args.name)?;
            Ok(json!({
                "layer": args.name,
                "semantic_tag": layer.semantic_tag,
                "description": layer.description,
            }))
        }
        LayerCmd::Remove(args) => {
            project.remove_layer(&args.name)?;
            Ok(json!({
                "removed": args.name,
                "active_layer": project.active_layer_ref().name,
            }))
        }
        LayerCmd::Merge(args) => {
            project.merge_layer(&args.name, &args.into)?;
            Ok(json!({
                "merged": args.name,
                "into": args.into,
                "active_layer": project.active_layer_ref().name,
            }))
        }
        LayerCmd::List => unreachable!("handled as read-only"),
    }
}

fn cmd_frame(project: &mut Project, cmd: FrameCmd) -> Result<Value> {
    match cmd {
        FrameCmd::Add(args) => {
            let index = project.frame_add(args.index, args.copy_from, args.duration_ms)?;
            Ok(json!({
                "frame": index,
                "frame_count": project.frames.len(),
                "duration_ms": project.frames[index].duration_ms,
                "copied_from": args.copy_from,
                "active": true,
            }))
        }
        FrameCmd::Select(args) => {
            project.frame_select(args.index)?;
            Ok(json!({ "active_frame": args.index }))
        }
        FrameCmd::Remove(args) => {
            project.frame_remove(args.index)?;
            Ok(json!({
                "removed": args.index,
                "frame_count": project.frames.len(),
                "active_frame": project.active_frame_index(),
            }))
        }
        FrameCmd::Move(args) => {
            project.frame_move(args.index, args.to)?;
            Ok(json!({
                "moved": args.index,
                "to": args.to,
                "active_frame": project.active_frame_index(),
            }))
        }
        FrameCmd::Duration(args) => {
            project.frame_set_duration(args.index, args.ms)?;
            let index = args.index.unwrap_or_else(|| project.active_frame_index());
            Ok(json!({ "frame": index, "duration_ms": args.ms }))
        }
        FrameCmd::List => unreachable!("handled as read-only"),
    }
}

fn paint_mode(blend: bool) -> PaintMode {
    if blend {
        PaintMode::Blend
    } else {
        PaintMode::Replace
    }
}

fn cmd_draw(project: &mut Project, cmd: DrawCmd, warnings: &mut Vec<String>) -> Result<Value> {
    let (w, h) = (project.width, project.height);
    let changed = match cmd {
        DrawCmd::Pixel(args) => {
            let color = resolve_draw_color(project, &args.color, warnings)?;
            let mode = paint_mode(args.blend);
            draw::set_pixel(project.active_layer_mut(), w, h, args.x, args.y, color, mode)?
        }
        DrawCmd::Line(args) => {
            let color = resolve_draw_color(project, &args.color, warnings)?;
            let mode = paint_mode(args.blend);
            draw::draw_line(
                project.active_layer_mut(),
                w,
                h,
                args.x1,
                args.y1,
                args.x2,
                args.y2,
                color,
                mode,
            )?
        }
        DrawCmd::Rect(args) => {
            let color = resolve_draw_color(project, &args.color, warnings)?;
            let mode = paint_mode(args.blend);
            draw::draw_rect(
                project.active_layer_mut(),
                w,
                h,
                args.x,
                args.y,
                args.width,
                args.height,
                color,
                args.fill,
                mode,
            )?
        }
    };
    Ok(changed_data(project, changed))
}

/// mirror / recolor の領域引数: 4つ全部指定か全部省略のみ許す。
fn optional_rect(
    x: Option<i64>,
    y: Option<i64>,
    width: Option<u32>,
    height: Option<u32>,
) -> Result<Option<Rect>> {
    match (x, y, width, height) {
        (Some(x), Some(y), Some(w), Some(h)) => Ok(Some(Rect::new(x, y, w, h))),
        (None, None, None, None) => Ok(None),
        _ => Err(PaintError::invalid_argument(
            "specify all of --x --y --width --height, or none of them",
        )),
    }
}

/// `--region <名前>` と座標指定の排他解決。どちらも省略可(None)。
fn named_or_coords_rect(
    project: &Project,
    region: Option<&str>,
    x: Option<i64>,
    y: Option<i64>,
    width: Option<u32>,
    height: Option<u32>,
) -> Result<Option<Rect>> {
    match (region, optional_rect(x, y, width, height)?) {
        (Some(name), None) => Ok(Some(project.named_region(name)?.rect())),
        (Some(_), Some(_)) => Err(PaintError::invalid_argument(
            "--region cannot be combined with --x/--y/--width/--height",
        )),
        (None, rect) => Ok(rect),
    }
}

/// copy / move の対象矩形: `--region` か座標4点のどちらか一方が必須。
fn required_rect(project: &Project, args: &RegionCopyArgs) -> Result<Rect> {
    named_or_coords_rect(
        project,
        args.region.as_deref(),
        args.x,
        args.y,
        args.width,
        args.height,
    )?
    .ok_or_else(|| {
        PaintError::invalid_argument("specify --region or all of --x --y --width --height")
    })
}

fn cmd_region(
    project: &mut Project,
    cmd: RegionCmd,
    warnings: &mut Vec<String>,
) -> Result<Value> {
    let (w, h) = (project.width, project.height);
    let changed = match cmd {
        RegionCmd::Define(args) => {
            let region =
                project.region_define(&args.name, args.x, args.y, args.width, args.height)?;
            return Ok(json!({ "region": region }));
        }
        RegionCmd::Undefine(args) => {
            project.region_undefine(&args.name)?;
            return Ok(json!({
                "removed": args.name,
                "regions": project.regions.iter().map(|r| &r.name).collect::<Vec<_>>(),
            }));
        }
        RegionCmd::Copy(args) => {
            let src = required_rect(project, &args)?;
            region::copy(project.active_layer_mut(), w, h, src, args.to_x, args.to_y)?
        }
        RegionCmd::Move(args) => {
            let src = required_rect(project, &args)?;
            region::move_rect(project.active_layer_mut(), w, h, src, args.to_x, args.to_y)?
        }
        RegionCmd::Mirror(args) => {
            let rect = named_or_coords_rect(
                project,
                args.region.as_deref(),
                args.x,
                args.y,
                args.width,
                args.height,
            )?;
            let axis = match args.axis {
                Axis::H => MirrorAxis::Horizontal,
                Axis::V => MirrorAxis::Vertical,
            };
            region::mirror(project.active_layer_mut(), w, h, axis, rect)?
        }
        RegionCmd::Recolor(args) => {
            let rect = named_or_coords_rect(
                project,
                args.region.as_deref(),
                args.x,
                args.y,
                args.width,
                args.height,
            )?;
            // from は既存ピクセルの照合対象なので制約チェックは to のみ
            let from = project.resolve_color(&args.from_color)?;
            let to = resolve_draw_color(project, &args.to_color, warnings)?;
            region::recolor(project.active_layer_mut(), w, h, from, to, rect)?
        }
        RegionCmd::Rotate(args) => {
            let rect = named_or_coords_rect(
                project,
                args.region.as_deref(),
                args.x,
                args.y,
                args.width,
                args.height,
            )?;
            let rotation = Rotation::from_degrees(args.degrees)?;
            region::rotate(project.active_layer_mut(), w, h, rotation, rect)?
        }
        RegionCmd::Scale(args) => {
            let src = required_rect(project, &args.target)?;
            region::scale(
                project.active_layer_mut(),
                w,
                h,
                src,
                args.target.to_x,
                args.target.to_y,
                args.to_width,
                args.to_height,
            )?
        }
        RegionCmd::List => unreachable!("handled as read-only"),
    };
    Ok(changed_data(project, changed))
}

/// quantize: 領域内(省略時はレイヤー全体)の不透明ピクセルをパレット最近傍色へ減色する。
fn cmd_quantize(project: &mut Project, args: QuantizeArgs) -> Result<Value> {
    let rect = named_or_coords_rect(
        project,
        args.region.as_deref(),
        args.x,
        args.y,
        args.width,
        args.height,
    )?;
    let (w, h) = (project.width, project.height);
    let palette = project.palette.clone();
    let changed = paint_core::palette::quantize(project.active_layer_mut(), w, h, &palette, rect)?;
    let mut data = changed_data(project, changed);
    data["palette_size"] = json!(palette.len());
    Ok(data)
}

fn cmd_get_pixel(project: &Project, args: GetPixelArgs) -> Result<Value> {
    let (color, target) = match &args.layer {
        Some(name) => {
            let layer = project.layer_by_name(name)?;
            (
                draw::get_pixel(layer, project.width, project.height, args.x, args.y)?,
                name.clone(),
            )
        }
        None => {
            draw::check_point(project.width, project.height, args.x, args.y)?;
            let color = render::composite_pixel(
                &project.layers,
                project.width,
                args.x as u32,
                args.y as u32,
            );
            (color, "composite".to_string())
        }
    };
    Ok(json!({
        "x": args.x,
        "y": args.y,
        "target": target,
        "color": color.to_hex(),
        "palette_name": paint_core::palette::name_of(&project.palette, color),
        "palette_index": paint_core::palette::index_of(&project.palette, color),
    }))
}

fn cmd_diff(project: &Project, args: DiffArgs) -> Result<Value> {
    let result = diff::diff_from_checkpoint(project, &args.from, args.region.as_deref())?;
    let mut data = serde_json::to_value(&result.stats).expect("serializable");
    data["from"] = json!(args.from);
    if let Some(region) = &args.region {
        data["region"] = json!(region);
    }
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

fn cmd_palette(project: &mut Project, cmd: PaletteCmd) -> Result<Value> {
    match cmd {
        PaletteCmd::Add(args) => {
            let color = Color::parse(&args.color)?;
            project.palette_add(&args.name, color)?;
            Ok(json!({ "name": args.name, "color": color.to_hex() }))
        }
        PaletteCmd::Remove(args) => {
            project.palette_remove(&args.name)?;
            Ok(json!({ "removed": args.name }))
        }
        PaletteCmd::List | PaletteCmd::Mode(_) => unreachable!("handled separately"),
    }
}

/// palette mode: undo履歴に乗せないメタ設定(--set 省略時は現在値の表示のみ)。
fn cmd_palette_mode(file: &Path, args: PaletteModeArgs) -> Result<Value> {
    let mut project = Project::load(file)?;
    if let Some(mode) = args.set {
        project.palette_mode = match mode {
            PaletteModeArg::Free => PaletteMode::Free,
            PaletteModeArg::Limited => PaletteMode::Limited,
            PaletteModeArg::Locked => PaletteMode::Locked,
        };
        project.save(file)?;
    }
    Ok(json!({ "palette_mode": project.palette_mode.as_str() }))
}

/// undo / redo: 履歴スタック自身を操作するので mutate() は使わない。
fn cmd_undo_redo(file: &Path, steps: usize, is_undo: bool) -> Result<Value> {
    let mut project = Project::load(file)?;
    let applied = if is_undo {
        project.undo(steps)?
    } else {
        project.redo(steps)?
    };
    project.save(file)?;
    Ok(json!({
        "steps_applied": applied,
        "undo_depth": project.history.undo.len(),
        "redo_depth": project.history.redo.len(),
    }))
}

fn cmd_checkpoint(file: &Path, cmd: CheckpointCmd) -> Result<Value> {
    match cmd {
        CheckpointCmd::List => read_only(file, |p| {
            Ok(json!({
                "checkpoints": p.history.checkpoints.keys().collect::<Vec<_>>(),
            }))
        }),
        // save は undo 履歴に乗せない(キャンバス内容の変更ではないため)
        CheckpointCmd::Save(args) => {
            let mut project = Project::load(file)?;
            project.checkpoint_save(&args.name)?;
            project.save(file)?;
            Ok(json!({
                "saved": args.name,
                "checkpoints": project.history.checkpoints.keys().collect::<Vec<_>>(),
            }))
        }
        // restore は checkpoint_restore() 内部で undo 履歴に乗る
        CheckpointCmd::Restore(args) => {
            let mut project = Project::load(file)?;
            project.checkpoint_restore(&args.name)?;
            project.save(file)?;
            Ok(json!({
                "restored": args.name,
                "undo_depth": project.history.undo.len(),
            }))
        }
    }
}

/// batch: JSONスクリプトの操作列を一括実行。全成功時のみ保存し、
/// undo 履歴にはバッチ全体を1エントリとして積む。
/// 各操作は `source: "batch"` + 共通の batch_id で操作ログに記録する
/// (途中失敗時、成功として記録済みの先行操作はロールバックされている)。
fn cmd_batch(file: &Path, args: BatchArgs, batch_id: &str) -> Result<Value> {
    let script = std::fs::read_to_string(&args.script).map_err(|e| {
        PaintError::invalid_argument(format!(
            "cannot read batch script {}: {e}",
            args.script.display()
        ))
    })?;
    let ops: Vec<BatchOpSpec> = serde_json::from_str(&script).map_err(|e| {
        PaintError::invalid_argument(format!("invalid batch script JSON: {e}"))
    })?;
    if ops.is_empty() {
        return Err(PaintError::invalid_argument("batch script has no operations"));
    }

    mutate(file, |project, _| {
        let mut results = Vec::with_capacity(ops.len());
        for (index, op) in ops.into_iter().enumerate() {
            let mut entry =
                LogEntry::new("batch", op.command.clone(), Value::Object(op.args.clone()));
            entry.batch_id = Some(batch_id.to_string());
            let executed = parse_batch_op(&op).and_then(|parsed| {
                let mut warnings = Vec::new();
                exec_batch_op(project, parsed, &mut warnings).map(|data| (data, warnings))
            });
            match executed {
                Ok((mut data, warnings)) => {
                    entry.note_success(&data);
                    oplog::append_best_effort(file, &entry);
                    if let Value::Object(map) = &mut data {
                        if !warnings.is_empty() {
                            map.insert("warnings".into(), json!(warnings));
                        }
                    }
                    results.push(json!({ "command": op.command, "data": data }));
                }
                Err(source) => {
                    entry.note_failure(source.code(), source.to_string());
                    oplog::append_best_effort(file, &entry);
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
    })
}

#[derive(serde::Deserialize)]
struct BatchOpSpec {
    command: String,
    #[serde(default)]
    args: serde_json::Map<String, Value>,
}

/// {"command": "draw.rect", "args": {"x": 1, "fill": true}} をCLI引数列に変換し、
/// clap で通常コマンドと同一の検証を通す。
fn parse_batch_op(op: &BatchOpSpec) -> Result<Command> {
    let mut argv: Vec<String> = op.command.split('.').map(String::from).collect();
    for (key, value) in &op.args {
        let flag = format!("--{}", key.replace('_', "-"));
        match value {
            Value::Bool(true) => argv.push(flag),
            Value::Bool(false) => {}
            Value::String(s) => {
                argv.push(flag);
                argv.push(s.clone());
            }
            Value::Number(n) => {
                argv.push(flag);
                argv.push(n.to_string());
            }
            _ => {
                return Err(PaintError::invalid_argument(format!(
                    "argument '{key}' must be a string, number or boolean"
                )))
            }
        }
    }
    let parsed = BatchOp::try_parse_from(&argv)
        .map_err(|e| PaintError::invalid_argument(format!("cannot parse operation: {e}")))?;
    Ok(parsed.command)
}

/// batch 内で許可するのは1ファイル内で完結する変更系操作のみ。
fn exec_batch_op(
    project: &mut Project,
    command: Command,
    warnings: &mut Vec<String>,
) -> Result<Value> {
    match command {
        Command::Draw { cmd } => cmd_draw(project, cmd, warnings),
        Command::Fill(args) => {
            let color = resolve_draw_color(project, &args.color, warnings)?;
            let (w, h) = (project.width, project.height);
            let changed =
                draw::flood_fill(project.active_layer_mut(), w, h, args.x, args.y, color)?;
            Ok(changed_data(project, changed))
        }
        Command::Region { cmd: RegionCmd::List }
        | Command::Layer { cmd: LayerCmd::List }
        | Command::Palette { cmd: PaletteCmd::List }
        | Command::Frame { cmd: FrameCmd::List } => Err(PaintError::invalid_argument(
            "read-only commands are not allowed in batch",
        )),
        Command::Region { cmd } => cmd_region(project, cmd, warnings),
        Command::Layer { cmd } => cmd_layer(project, cmd),
        Command::Palette { cmd: PaletteCmd::Mode(_) } => Err(PaintError::invalid_argument(
            "'palette.mode' is not allowed in batch",
        )),
        Command::Palette { cmd } => cmd_palette(project, cmd),
        Command::Frame { cmd } => cmd_frame(project, cmd),
        Command::Quantize(args) => cmd_quantize(project, args),
        _ => Err(PaintError::invalid_argument(
            "only draw / fill / region / layer / palette / frame / quantize commands are allowed in batch",
        )),
    }
}
