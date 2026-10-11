//! montage: 複数の .paint / .png を並べた一覧画像を出力する。観察系なので --file のプロジェクトは読まない。

use std::path::{Path, PathBuf};

use paint_core::render::{self, MontageLayout};
use paint_core::{interchange, Color, PaintError, Project, Result};
use serde_json::{json, Value};

use crate::cli::MontageArgs;

pub fn run(args: MontageArgs) -> Result<Value> {
    let background = args.background.as_deref().map(Color::parse).transpose()?;
    let mut files = Vec::new();
    for pattern in &args.files {
        let matched = expand(pattern)?;
        if matched.is_empty() {
            return Err(PaintError::invalid_argument(format!(
                "no file matches {pattern}"
            )));
        }
        files.extend(matched);
    }
    let items = files.iter().map(|f| load(f)).collect::<Result<Vec<_>>>()?;
    let layout = MontageLayout {
        scale: args.scale,
        with_1x: args.with_1x,
        columns: args.columns,
        padding: args.padding,
        background,
    };
    let (pixels, w, h, columns, rows) = render::montage(&items, layout)?;
    render::write_png(&args.output, &pixels, w, h)?;
    Ok(json!({
        "output": args.output.display().to_string(),
        "width": w,
        "height": h,
        "count": files.len(),
        "columns": columns,
        "rows": rows,
        "scale": args.scale,
        "files": files.iter().map(|f| f.display().to_string()).collect::<Vec<_>>(),
    }))
}

/// .png はそのまま、それ以外は .paint として読み、可視レイヤーの合成結果を返す。
fn load(path: &Path) -> Result<(Vec<Color>, u32, u32)> {
    let is_png = path
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("png"));
    if is_png {
        let (w, h, pixels) = interchange::read_png(path)?;
        return Ok((pixels, w, h));
    }
    let project = Project::load(path)?;
    Ok((render::composite(&project), project.width, project.height))
}

/// `*` / `?` を含むパスを展開する(ワイルドカードは1つのパス要素の中だけで効く)。
/// ワイルドカードを含まないパスはそのまま返す(存在しなければ読み込み時にエラー)。
/// 一致したファイルは名前順。
fn expand(pattern: &str) -> Result<Vec<PathBuf>> {
    let normalized = pattern.replace('\\', "/");
    if !normalized.contains(['*', '?']) {
        return Ok(vec![PathBuf::from(pattern)]);
    }
    let mut parts = normalized.split('/').peekable();
    // 絶対パスの根(/ や C:/)は1要素として扱う
    let mut candidates = match parts.peek() {
        Some(&"") => {
            parts.next();
            vec![PathBuf::from("/")]
        }
        Some(p) if p.len() == 2 && p.ends_with(':') => {
            let root = format!("{p}/");
            parts.next();
            vec![PathBuf::from(root)]
        }
        _ => vec![PathBuf::new()],
    };
    let parts: Vec<&str> = parts.filter(|p| !p.is_empty() && *p != ".").collect();
    for (i, part) in parts.iter().enumerate() {
        let last = i + 1 == parts.len();
        let mut next = Vec::new();
        for dir in &candidates {
            if !part.contains(['*', '?']) {
                next.push(dir.join(part));
                continue;
            }
            let read_from = if dir.as_os_str().is_empty() {
                Path::new(".")
            } else {
                dir.as_path()
            };
            let Ok(entries) = std::fs::read_dir(read_from) else {
                continue;
            };
            let mut names: Vec<String> = entries
                .flatten()
                .filter(|e| {
                    e.file_type()
                        .is_ok_and(|t| if last { t.is_file() } else { t.is_dir() })
                })
                .filter_map(|e| e.file_name().into_string().ok())
                .filter(|n| wildcard_match(part.as_bytes(), n.as_bytes()))
                .collect();
            names.sort();
            next.extend(names.into_iter().map(|n| dir.join(n)));
        }
        candidates = next;
    }
    Ok(candidates.into_iter().filter(|p| p.is_file()).collect())
}

fn wildcard_match(pattern: &[u8], name: &[u8]) -> bool {
    match (pattern.first(), name.first()) {
        (None, None) => true,
        (Some(b'*'), _) => {
            wildcard_match(&pattern[1..], name)
                || (!name.is_empty() && wildcard_match(pattern, &name[1..]))
        }
        (Some(b'?'), Some(_)) => wildcard_match(&pattern[1..], &name[1..]),
        (Some(p), Some(n)) if p == n => wildcard_match(&pattern[1..], &name[1..]),
        _ => false,
    }
}
