//! .paint プロジェクトの列挙とid解決。
//! idは相対パス(スラッシュ区切り)のURL-safe base64。パスセグメント1個に収まり、
//! デコード後にroot配下であることを検証してトラバーサルを防ぐ。

use std::path::{Path, PathBuf};

use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine as _;
use paint_core::{oplog, PaintError, Project, Result};

const MAX_DEPTH: usize = 6;

/// スキャン結果1件。
pub struct ProjectHit {
    pub id: String,
    /// root からの相対パス(スラッシュ区切り)
    pub rel: String,
    pub path: PathBuf,
}

/// 一覧に出すプロジェクトの概要。
pub struct ProjectSummary {
    /// キャンバスの (幅, 高さ)。読み込めなければ None
    pub size: Option<(u32, u32)>,
    /// ログが無ければ None
    pub log: Option<LogSummary>,
}

pub struct LogSummary {
    /// 空行を除く行数
    pub entry_count: usize,
    /// 更新時刻(UNIX 秒)
    pub mtime: Option<u64>,
}

impl ProjectHit {
    /// ファイルを読んで概要を作る。読めないファイルがあっても一覧全体は失敗させない。
    pub fn summary(&self) -> ProjectSummary {
        ProjectSummary {
            log: log_summary(&log_file(&self.path)),
            size: Project::load(&self.path).ok().map(|p| (p.width, p.height)),
        }
    }
}

fn log_summary(path: &Path) -> Option<LogSummary> {
    let meta = std::fs::metadata(path).ok()?;
    let entry_count = std::fs::read_to_string(path)
        .map(|t| t.lines().filter(|l| !l.trim().is_empty()).count())
        .unwrap_or(0);
    let mtime = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_secs());
    Some(LogSummary { entry_count, mtime })
}

/// root以下の .paint ファイルを列挙する(target/・ドットで始まるディレクトリは除外)。
pub fn scan(root: &Path) -> Vec<ProjectHit> {
    let mut hits = Vec::new();
    walk(root, root, 0, &mut hits);
    hits.sort_by(|a, b| a.rel.cmp(&b.rel));
    hits
}

fn walk(root: &Path, dir: &Path, depth: usize, hits: &mut Vec<ProjectHit>) {
    if depth > MAX_DEPTH {
        return;
    }
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let name = entry.file_name().to_string_lossy().into_owned();
        if path.is_dir() {
            if name == "target" || name.starts_with('.') {
                continue;
            }
            walk(root, &path, depth + 1, hits);
        } else if name.ends_with(".paint") {
            let Ok(rel_path) = path.strip_prefix(root) else {
                continue;
            };
            let rel = rel_path
                .components()
                .map(|c| c.as_os_str().to_string_lossy())
                .collect::<Vec<_>>()
                .join("/");
            hits.push(ProjectHit {
                id: encode_id(&rel),
                rel,
                path,
            });
        }
    }
}

pub fn encode_id(rel: &str) -> String {
    URL_SAFE_NO_PAD.encode(rel.as_bytes())
}

/// idを検証済みの絶対パスへ解決する。root外・不正idはエラー。
pub fn resolve(root: &Path, id: &str) -> Result<PathBuf> {
    let bytes = URL_SAFE_NO_PAD
        .decode(id)
        .map_err(|_| PaintError::invalid_argument("invalid project id"))?;
    let rel =
        String::from_utf8(bytes).map_err(|_| PaintError::invalid_argument("invalid project id"))?;
    let path = root.join(&rel);
    let canonical = path.canonicalize().map_err(|_| PaintError::FileNotFound {
        path: path.display().to_string(),
    })?;
    if !canonical.starts_with(root) {
        return Err(PaintError::invalid_argument("project id escapes root"));
    }
    Ok(canonical)
}

/// プロジェクトのログファイルパス。
pub fn log_file(project_path: &Path) -> PathBuf {
    oplog::log_path(project_path)
}
