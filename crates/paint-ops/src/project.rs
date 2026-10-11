//! プロジェクトの作成(new)と概要(info)。

use std::path::Path;

use paint_core::analyze::layer_infos;
use paint_core::interchange;
use paint_core::project::FORMAT_VERSION;
use paint_core::{Color, PaintError, Project, Result};
use serde_json::{json, Value};

use crate::args::NewArgs;

/// プロジェクトを新規作成してファイルへ保存し、生成したProjectと応答データを返す。
pub fn create(file: &Path, a: NewArgs) -> Result<(Project, Value)> {
    if file.exists() && !a.force {
        return Err(PaintError::invalid_argument(format!(
            "file already exists: {} (use force to overwrite)",
            file.display()
        )));
    }
    let background = a.background.as_deref().map(Color::parse).transpose()?;
    let mut project = Project::new(a.width, a.height, background)?;
    // パレットの読み込みに失敗したらファイルを作らない
    if let Some(path) = &a.palette {
        let entries = interchange::read_palette_file(Path::new(path))?;
        interchange::import_palette(&mut project, entries, true);
    }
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
pub fn info(p: &Project, file: &Path) -> Value {
    json!({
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
        "history": {
            "undo_depth": p.history.undo.len(),
            "redo_depth": p.history.redo.len(),
            "limit": p.history.history_limit,
            "checkpoints": p.history.checkpoints.keys().collect::<Vec<_>>(),
        },
        "metadata": p.metadata,
    })
}
