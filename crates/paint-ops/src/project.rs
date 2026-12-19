//! プロジェクトの作成(new)と概要(info)。

use std::path::Path;

use paint_core::analyze::layer_infos;
use paint_core::project::FORMAT_VERSION;
use paint_core::{interchange, oplog};
use paint_core::{Color, PaintError, Project, Result};
use serde_json::{json, Value};

use crate::args::{InfoArgs, NewArgs};

/// 作成先の検査: 既存ファイルは force 指定時のみ上書きを許す。
pub fn check_target(file: &Path, force: bool) -> Result<()> {
    if file.exists() && !force {
        return Err(PaintError::invalid_argument(format!(
            "file already exists: {} (use force to overwrite)",
            file.display()
        )));
    }
    Ok(())
}

/// 引数から未保存の Project を作る(パレットファイルの読み込みを含む)。
/// リプレイ(paint-web)も `new` エントリの引数からこれで状態を再構成する。
pub fn build(a: &NewArgs) -> Result<Project> {
    let background = a.background.as_deref().map(Color::parse).transpose()?;
    let mut project = Project::new(a.width, a.height, background)?;
    if let Some(path) = &a.palette {
        let entries = interchange::read_palette_file(Path::new(path))?;
        interchange::import_palette(&mut project, entries, true);
    }
    Ok(project)
}

/// プロジェクトを新規作成してファイルへ保存し、生成したProjectと応答データを返す。
/// 作り直す場合は既存の操作ログを `.1` へ退避する(作成に失敗したら何も動かさない)。
pub fn create(file: &Path, a: NewArgs) -> Result<(Project, Value)> {
    check_target(file, a.force)?;
    let mut project = build(&a)?;
    oplog::rotate_best_effort(file);
    project.save(file)?;
    let data = json!({
        "file": file.display().to_string(),
        "width": project.width,
        "height": project.height,
        "layers": ["background"],
        "palette_size": project.palette.len(),
    });
    Ok((project, data))
}

/// プロジェクト概要の応答データ。
pub fn info(p: &Project, file: &Path, a: &InfoArgs) -> Value {
    let mut data = json!({
        "format_version": FORMAT_VERSION,
        "file": file.display().to_string(),
        "width": p.width,
        "height": p.height,
        "frame_count": p.frames.len(),
        "active_frame": p.active_frame_index(),
        "frames": p.frame_list(),
        "active_layer": p.active_layer_ref().name,
        "layers": layer_infos(p),
        "palette": p.palette,
        "palette_mode": p.palette_mode.as_str(),
        "regions": p.regions,
        "guide": crate::guide::describe(p),
        "landmarks": crate::landmark::describe(p),
        "perspective": crate::perspective::describe(p),
        "definitions": crate::definition::describe(p),
        "history": {
            "undo_depth": p.history.undo.len(),
            "redo_depth": p.history.redo.len(),
            "limit": p.history.history_limit,
            "checkpoints": p.history.checkpoints.keys().collect::<Vec<_>>(),
        },
        "metadata": p.metadata,
        "palette_size": p.palette.len(),
    });
    if a.no_palette {
        data.as_object_mut().expect("object").remove("palette");
    }
    data
}
