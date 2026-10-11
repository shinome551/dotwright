//! 外部ファイルとのやり取り: パレットファイル(.gpl / .hex / .paint)の読み書きと PNG の読み込み。

use std::path::Path;

use crate::color::Color;
use crate::error::{PaintError, Result};
use crate::palette::PaletteEntry;
use crate::project::Project;

fn read_text(path: &Path) -> Result<String> {
    match std::fs::read_to_string(path) {
        Ok(s) => Ok(s),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Err(PaintError::FileNotFound {
            path: path.display().to_string(),
        }),
        Err(e) => Err(e.into()),
    }
}

fn extension(path: &Path) -> String {
    path.extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase()
}

/// パレットファイルを読む。形式は拡張子で決める:
/// `.gpl`(GIMP。名前なしの行は `c<位置>`)/ `.hex`(1行1色、名前は `c<位置>`)/ `.paint`(他プロジェクトのパレット)。
pub fn read_palette_file(path: &Path) -> Result<Vec<PaletteEntry>> {
    if !path.exists() {
        return Err(PaintError::FileNotFound {
            path: path.display().to_string(),
        });
    }
    let entries = match extension(path).as_str() {
        "gpl" => parse_gpl(&read_text(path)?)?,
        "hex" => parse_hex(&read_text(path)?)?,
        "paint" => Project::load(path)?.palette,
        other => {
            return Err(PaintError::invalid_argument(format!(
                "unsupported palette file extension '.{other}' (use .gpl / .hex / .paint)"
            )))
        }
    };
    validate_names(&entries)?;
    Ok(entries)
}

fn parse_gpl(text: &str) -> Result<Vec<PaletteEntry>> {
    let mut lines = text.lines();
    if lines.next().map(|l| l.trim()) != Some("GIMP Palette") {
        return Err(PaintError::invalid_argument(
            "not a GIMP palette: first line must be 'GIMP Palette'",
        ));
    }
    let mut entries = Vec::new();
    for (lineno, line) in lines.enumerate() {
        let line = line.trim();
        if line.is_empty()
            || line.starts_with('#')
            || line.starts_with("Name:")
            || line.starts_with("Columns:")
        {
            continue;
        }
        let bad = |why: &str| {
            PaintError::invalid_argument(format!("gpl line {}: {why}: '{line}'", lineno + 2))
        };
        let mut rest = line;
        let mut rgb = [0u8; 3];
        for c in rgb.iter_mut() {
            rest = rest.trim_start();
            let end = rest.find(char::is_whitespace).unwrap_or(rest.len());
            let v: u32 = rest[..end]
                .parse()
                .map_err(|_| bad("expected 'R G B [name]'"))?;
            *c = u8::try_from(v).map_err(|_| bad("component out of range 0-255"))?;
            rest = &rest[end..];
        }
        let name = rest.trim();
        let name = if name.is_empty() {
            format!("c{}", entries.len())
        } else {
            name.to_string()
        };
        entries.push(PaletteEntry {
            name,
            color: Color::rgb(rgb[0], rgb[1], rgb[2]),
        });
    }
    Ok(entries)
}

fn parse_hex(text: &str) -> Result<Vec<PaletteEntry>> {
    let mut entries = Vec::new();
    for line in text.lines().map(str::trim).filter(|l| !l.is_empty()) {
        let hex = line.trim_start_matches('#');
        let color = Color::parse(&format!("#{hex}"))
            .map_err(|_| PaintError::invalid_argument(format!("invalid hex color '{line}'")))?;
        entries.push(PaletteEntry {
            name: format!("c{}", entries.len()),
            color,
        });
    }
    Ok(entries)
}

fn validate_names(entries: &[PaletteEntry]) -> Result<()> {
    for (i, e) in entries.iter().enumerate() {
        if e.name.eq_ignore_ascii_case("transparent") || e.name.starts_with('#') {
            return Err(PaintError::invalid_argument(format!(
                "palette name '{}' is reserved (transparent / names starting with '#')",
                e.name
            )));
        }
        if entries[..i].iter().any(|o| o.name == e.name) {
            return Err(PaintError::invalid_argument(format!(
                "duplicate palette name '{}' in file",
                e.name
            )));
        }
    }
    Ok(())
}

/// パレットを書き出す(`.gpl` / `.hex`)。`.gpl` は alpha を持てないため半透明色があればエラー。
pub fn write_palette_file(path: &Path, entries: &[PaletteEntry]) -> Result<()> {
    let text = match extension(path).as_str() {
        "gpl" => {
            if let Some(e) = entries.iter().find(|e| e.color.a != 255) {
                return Err(PaintError::invalid_argument(format!(
                    "'{}' ({}) has alpha; .gpl cannot store alpha (use .hex)",
                    e.name,
                    e.color.to_hex()
                )));
            }
            let mut s = String::from("GIMP Palette\n");
            if let Some(stem) = path.file_stem().and_then(|s| s.to_str()) {
                s.push_str(&format!("Name: {stem}\n"));
            }
            s.push_str("#\n");
            for e in entries {
                let c = e.color;
                s.push_str(&format!("{:3} {:3} {:3}\t{}\n", c.r, c.g, c.b, e.name));
            }
            s
        }
        "hex" => entries
            .iter()
            .map(|e| {
                let h = e.color.to_hex();
                let h = h.trim_start_matches('#');
                let h = if e.color.a == 255 { &h[..6] } else { h };
                format!("{h}\n")
            })
            .collect(),
        other => {
            return Err(PaintError::invalid_argument(format!(
                "unsupported palette file extension '.{other}' (use .gpl / .hex)"
            )))
        }
    };
    if let Some(dir) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
        std::fs::create_dir_all(dir)?;
    }
    std::fs::write(path, text)?;
    Ok(())
}

/// パレットを取り込む。同名は色を更新、未登録は末尾へ追加。`replace` なら既存を捨てる。
/// (追加数, 更新数) を返す。
pub fn import_palette(
    project: &mut Project,
    entries: Vec<PaletteEntry>,
    replace: bool,
) -> (usize, usize) {
    if replace {
        project.palette.clear();
    }
    let (mut added, mut updated) = (0, 0);
    for e in entries {
        match project.palette.iter_mut().find(|o| o.name == e.name) {
            Some(existing) => {
                if existing.color != e.color {
                    existing.color = e.color;
                    updated += 1;
                }
            }
            None => {
                project.palette.push(e);
                added += 1;
            }
        }
    }
    (added, updated)
}

/// PNG を RGBA8 のピクセル列として読む(RGB / インデックス / グレー / 16bit を正規化)。
pub fn read_png(path: &Path) -> Result<(u32, u32, Vec<Color>)> {
    let file = match std::fs::File::open(path) {
        Ok(f) => f,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            return Err(PaintError::FileNotFound {
                path: path.display().to_string(),
            })
        }
        Err(e) => return Err(e.into()),
    };
    let bad = |e: png::DecodingError| {
        PaintError::invalid_argument(format!("cannot decode PNG {}: {e}", path.display()))
    };
    let mut decoder = png::Decoder::new(std::io::BufReader::new(file));
    decoder.set_transformations(png::Transformations::normalize_to_color8());
    let mut reader = decoder.read_info().map_err(bad)?;
    let (w, h) = (reader.info().width, reader.info().height);
    if w as u64 * h as u64 > 1 << 26 {
        return Err(PaintError::invalid_argument(format!(
            "PNG {}x{} is too large",
            w, h
        )));
    }
    let mut buf = vec![0; reader.output_buffer_size()];
    let info = reader.next_frame(&mut buf).map_err(bad)?;
    let data = &buf[..info.buffer_size()];
    let pixels: Vec<Color> = match info.color_type {
        png::ColorType::Rgba => data
            .chunks_exact(4)
            .map(|c| Color::rgba(c[0], c[1], c[2], c[3]))
            .collect(),
        png::ColorType::Rgb => data
            .chunks_exact(3)
            .map(|c| Color::rgb(c[0], c[1], c[2]))
            .collect(),
        png::ColorType::GrayscaleAlpha => data
            .chunks_exact(2)
            .map(|c| Color::rgba(c[0], c[0], c[0], c[1]))
            .collect(),
        png::ColorType::Grayscale => data.iter().map(|&g| Color::rgb(g, g, g)).collect(),
        png::ColorType::Indexed => {
            return Err(PaintError::invalid_argument(
                "indexed PNG was not expanded by the decoder",
            ))
        }
    };
    // 完全透明は色成分を正規化する(#00000000)。描画の透明と同一視するため
    let pixels = pixels
        .into_iter()
        .map(|c| if c.a == 0 { Color::TRANSPARENT } else { c })
        .collect();
    Ok((w, h, pixels))
}
