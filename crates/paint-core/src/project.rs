use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::canvas::{Layer, LayerId};
use crate::color::Color;
use crate::error::{PaintError, Result};
use crate::history::{History, HistoryEntry, LayerChange, LayersDelta, PixelDelta, Snapshot};
use crate::palette::PaletteEntry;

pub const FORMAT_VERSION: u32 = 2;
pub const MAX_CANVAS_SIZE: u32 = 1024;
pub const APP_VERSION: &str = env!("CARGO_PKG_VERSION");

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Metadata {
    pub created_at: String,
    pub updated_at: String,
    pub app_version: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Project {
    pub format_version: u32,
    pub width: u32,
    pub height: u32,
    pub active_layer: LayerId,
    pub layers: Vec<Layer>,
    pub palette: Vec<PaletteEntry>,
    #[serde(default)]
    pub palette_mode: crate::palette::PaletteMode,
    /// 名前付きregion(semantic region)。undo履歴・checkpointの対象外。
    #[serde(default)]
    pub regions: Vec<crate::region::NamedRegion>,
    pub history: History,
    pub metadata: Metadata,
}

impl Project {
    /// `background` レイヤー1枚を持つ新規プロジェクト。
    pub fn new(width: u32, height: u32, background: Option<Color>) -> Result<Project> {
        if width == 0 || height == 0 || width > MAX_CANVAS_SIZE || height > MAX_CANVAS_SIZE {
            return Err(PaintError::invalid_argument(format!(
                "canvas size must be within 1x1 to {MAX_CANVAS_SIZE}x{MAX_CANVAS_SIZE}, got {width}x{height}"
            )));
        }
        let now = iso8601_now();
        Ok(Project {
            format_version: FORMAT_VERSION,
            width,
            height,
            active_layer: 0,
            layers: vec![Layer::filled(
                0,
                "background",
                width,
                height,
                background.unwrap_or(Color::TRANSPARENT),
            )],
            palette: Vec::new(),
            palette_mode: crate::palette::PaletteMode::Free,
            regions: Vec::new(),
            history: History::default(),
            metadata: Metadata {
                created_at: now.clone(),
                updated_at: now,
                app_version: APP_VERSION.to_string(),
            },
        })
    }

    pub fn load(path: &Path) -> Result<Project> {
        let bytes = match std::fs::read(path) {
            Ok(b) => b,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                return Err(PaintError::FileNotFound {
                    path: path.display().to_string(),
                })
            }
            Err(e) => return Err(e.into()),
        };
        // format_version を先に単独で確認し、未知バージョンを明確に区別する。
        let mut head: serde_json::Value = serde_json::from_slice(&bytes)
            .map_err(|e| PaintError::invalid_format(format!("not valid JSON: {e}")))?;
        let project: Project = match head.get("format_version").and_then(|v| v.as_u64()) {
            Some(v) if v == FORMAT_VERSION as u64 => serde_json::from_slice(&bytes)
                .map_err(|e| PaintError::invalid_format(e.to_string()))?,
            // v1(完全スナップショット履歴)は undo/redo のみ破棄して移行する。
            // checkpoint はスナップショット形式のまま互換なので引き継ぐ。
            Some(1) => {
                head["format_version"] = serde_json::json!(FORMAT_VERSION);
                head["history"]["undo"] = serde_json::json!([]);
                head["history"]["redo"] = serde_json::json!([]);
                serde_json::from_value(head)
                    .map_err(|e| PaintError::invalid_format(e.to_string()))?
            }
            Some(v) => {
                return Err(PaintError::invalid_format(format!(
                    "unsupported format_version {v} (supported: 1, {FORMAT_VERSION})"
                )))
            }
            None => {
                return Err(PaintError::invalid_format(
                    "missing format_version".to_string(),
                ))
            }
        };
        project.validate()?;
        Ok(project)
    }

    /// アトミック書き込み: 同一ディレクトリの一時ファイルに書いてから rename する。
    pub fn save(&mut self, path: &Path) -> Result<()> {
        self.metadata.updated_at = iso8601_now();
        let json = serde_json::to_string(self)
            .map_err(|e| PaintError::invalid_format(e.to_string()))?;
        let dir = path.parent().filter(|p| !p.as_os_str().is_empty());
        let tmp = path.with_extension(format!("tmp{}", std::process::id()));
        if let Some(dir) = dir {
            std::fs::create_dir_all(dir)?;
        }
        std::fs::write(&tmp, json)?;
        if let Err(e) = std::fs::rename(&tmp, path) {
            let _ = std::fs::remove_file(&tmp);
            return Err(e.into());
        }
        Ok(())
    }

    fn validate(&self) -> Result<()> {
        if self.width == 0
            || self.height == 0
            || self.width > MAX_CANVAS_SIZE
            || self.height > MAX_CANVAS_SIZE
        {
            return Err(PaintError::invalid_format(format!(
                "invalid canvas size {}x{}",
                self.width, self.height
            )));
        }
        if self.layers.is_empty() {
            return Err(PaintError::invalid_format("project has no layers"));
        }
        let expected = (self.width * self.height) as usize;
        let check_layers = |layers: &[Layer], ctx: &str| -> Result<()> {
            for layer in layers {
                if layer.pixels.len() != expected {
                    return Err(PaintError::invalid_format(format!(
                        "{ctx}: layer '{}' has {} pixels, expected {expected}",
                        layer.name,
                        layer.pixels.len()
                    )));
                }
            }
            Ok(())
        };
        check_layers(&self.layers, "layers")?;
        // スナップショットは checkpoint restore でそのまま現在状態になるため、
        // active_layer の整合もここで検証しないと復元後の操作が panic する。
        let check_snapshot = |snap: &Snapshot, ctx: &str| -> Result<()> {
            check_layers(&snap.layers, ctx)?;
            if snap.layers.is_empty() {
                return Err(PaintError::invalid_format(format!("{ctx}: no layers")));
            }
            if !snap.layers.iter().any(|l| l.id == snap.active_layer) {
                return Err(PaintError::invalid_format(format!(
                    "{ctx}: active_layer id {} does not exist",
                    snap.active_layer
                )));
            }
            Ok(())
        };
        // 差分エントリは静的に検証できる範囲(バッファ長・ピクセル index)のみ確認する。
        // レイヤー id の整合など適用順に依存する破損は適用時にエラーとして検出される。
        let check_entry = |entry: &HistoryEntry, ctx: &str| -> Result<()> {
            let changes = match &entry.layers {
                LayersDelta::Replace { before, after } => {
                    check_layers(before, ctx)?;
                    check_layers(after, ctx)?;
                    return Ok(());
                }
                LayersDelta::Patch { changes } => changes,
            };
            for change in changes {
                match change {
                    LayerChange::Added { layer, .. } | LayerChange::Removed { layer, .. } => {
                        check_layers(std::slice::from_ref(layer), ctx)?;
                    }
                    LayerChange::Modified { pixels, .. } => match pixels {
                        Some(PixelDelta::Sparse { edits }) => {
                            for edit in edits {
                                if edit.index as usize >= expected {
                                    return Err(PaintError::invalid_format(format!(
                                        "{ctx}: pixel index {} exceeds {expected}",
                                        edit.index
                                    )));
                                }
                            }
                        }
                        Some(PixelDelta::Dense { before, after })
                            if before.len() != expected || after.len() != expected =>
                        {
                            return Err(PaintError::invalid_format(format!(
                                "{ctx}: dense buffer length mismatch (expected {expected})"
                            )));
                        }
                        _ => {}
                    },
                }
            }
            Ok(())
        };
        for entry in self.history.undo.iter().chain(self.history.redo.iter()) {
            check_entry(entry, "history")?;
        }
        for (name, snap) in &self.history.checkpoints {
            check_snapshot(snap, &format!("checkpoint '{name}'"))?;
        }
        if !self.layers.iter().any(|l| l.id == self.active_layer) {
            return Err(PaintError::invalid_format(format!(
                "active_layer id {} does not exist",
                self.active_layer
            )));
        }
        for (i, a) in self.layers.iter().enumerate() {
            if self.layers[..i].iter().any(|b| b.name == a.name) {
                return Err(PaintError::invalid_format(format!(
                    "duplicate layer name '{}'",
                    a.name
                )));
            }
            if self.layers[..i].iter().any(|b| b.id == a.id) {
                return Err(PaintError::invalid_format(format!(
                    "duplicate layer id {}",
                    a.id
                )));
            }
        }
        for (i, e) in self.palette.iter().enumerate() {
            if self.palette[..i].iter().any(|o| o.name == e.name) {
                return Err(PaintError::invalid_format(format!(
                    "duplicate palette name '{}'",
                    e.name
                )));
            }
        }
        for (i, r) in self.regions.iter().enumerate() {
            if self.regions[..i].iter().any(|o| o.name == r.name) {
                return Err(PaintError::invalid_format(format!(
                    "duplicate region name '{}'",
                    r.name
                )));
            }
            if crate::region::check_rect(self.width, self.height, r.rect(), "region").is_err() {
                return Err(PaintError::invalid_format(format!(
                    "region '{}' ({}, {}) {}x{} does not fit in canvas",
                    r.name, r.x, r.y, r.width, r.height
                )));
            }
        }
        Ok(())
    }

    pub fn layer_by_name(&self, name: &str) -> Result<&Layer> {
        self.layers
            .iter()
            .find(|l| l.name == name)
            .ok_or_else(|| PaintError::UnknownLayer { name: name.into() })
    }

    pub fn layer_index_by_name(&self, name: &str) -> Result<usize> {
        self.layers
            .iter()
            .position(|l| l.name == name)
            .ok_or_else(|| PaintError::UnknownLayer { name: name.into() })
    }

    pub fn active_layer_ref(&self) -> &Layer {
        self.layers
            .iter()
            .find(|l| l.id == self.active_layer)
            .expect("active layer must exist")
    }

    pub fn active_layer_mut(&mut self) -> &mut Layer {
        let id = self.active_layer;
        self.layers
            .iter_mut()
            .find(|l| l.id == id)
            .expect("active layer must exist")
    }

    pub fn next_layer_id(&self) -> LayerId {
        self.layers
            .iter()
            .map(|l| l.id.saturating_add(1))
            .max()
            .unwrap_or(0)
    }
}

/// ピクセルバッファの deflate + base64 コーデック。
pub mod pixel_codec {
    use std::io::{Read, Write};

    use base64::engine::general_purpose::STANDARD as BASE64;
    use base64::Engine as _;
    use serde::de::Error as _;
    use serde::{Deserialize, Deserializer, Serializer};

    use crate::color::Color;

    /// 任意バイト列の deflate+base64 圧縮(履歴の edit_codec とも共用)。
    pub(crate) fn compress_b64(raw: &[u8]) -> String {
        let mut encoder =
            flate2::write::DeflateEncoder::new(Vec::new(), flate2::Compression::default());
        encoder.write_all(raw).expect("in-memory deflate");
        BASE64.encode(encoder.finish().expect("in-memory deflate"))
    }

    pub(crate) fn decompress_b64(text: &str) -> Result<Vec<u8>, String> {
        let compressed = BASE64
            .decode(text)
            .map_err(|e| format!("invalid base64 data: {e}"))?;
        let mut raw = Vec::new();
        flate2::read::DeflateDecoder::new(compressed.as_slice())
            .read_to_end(&mut raw)
            .map_err(|e| format!("invalid deflate data: {e}"))?;
        Ok(raw)
    }

    pub fn encode(pixels: &[Color]) -> String {
        let mut raw = Vec::with_capacity(pixels.len() * 4);
        for p in pixels {
            raw.extend_from_slice(&[p.r, p.g, p.b, p.a]);
        }
        compress_b64(&raw)
    }

    pub fn decode(text: &str) -> Result<Vec<Color>, String> {
        let raw = decompress_b64(text)?;
        if raw.len() % 4 != 0 {
            return Err(format!("pixel byte length {} is not RGBA-aligned", raw.len()));
        }
        Ok(raw
            .chunks_exact(4)
            .map(|c| Color::rgba(c[0], c[1], c[2], c[3]))
            .collect())
    }

    pub fn serialize<S: Serializer>(
        pixels: &[Color],
        serializer: S,
    ) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&encode(pixels))
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(
        deserializer: D,
    ) -> Result<Vec<Color>, D::Error> {
        let text = String::deserialize(deserializer)?;
        decode(&text).map_err(D::Error::custom)
    }
}

/// 現在時刻の ISO 8601 UTC 表現(例: 2026-07-12T00:00:00Z)。依存を増やさないため自前計算。
pub fn iso8601_now() -> String {
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let days = (secs / 86_400) as i64;
    let rem = secs % 86_400;
    let (h, m, s) = (rem / 3600, rem % 3600 / 60, rem % 60);
    // Howard Hinnant の civil_from_days
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let mo = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = if mo <= 2 { y + 1 } else { y };
    format!("{y:04}-{mo:02}-{d:02}T{h:02}:{m:02}:{s:02}Z")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pixel_codec_roundtrip() {
        let pixels = vec![
            Color::rgba(1, 2, 3, 4),
            Color::TRANSPARENT,
            Color::rgb(255, 128, 0),
        ];
        let encoded = pixel_codec::encode(&pixels);
        assert_eq!(pixel_codec::decode(&encoded).unwrap(), pixels);
    }

    #[test]
    fn project_json_roundtrip() {
        let mut p = Project::new(4, 3, Some(Color::rgb(10, 20, 30))).unwrap();
        p.palette.push(PaletteEntry {
            name: "black".into(),
            color: Color::rgb(0, 0, 0),
        });
        p.layers[0].pixels[5] = Color::rgba(9, 8, 7, 6);
        p.layers[0].semantic_tag = Some("bg".into());
        let json = serde_json::to_string(&p).unwrap();
        let restored: Project = serde_json::from_str(&json).unwrap();
        assert_eq!(restored, p);
    }

    #[test]
    fn save_and_load() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("canvas.paint");
        let mut p = Project::new(8, 8, None).unwrap();
        p.layers[0].pixels[0] = Color::rgb(255, 0, 0);
        p.save(&path).unwrap();
        let loaded = Project::load(&path).unwrap();
        assert_eq!(loaded.width, 8);
        assert_eq!(loaded.layers[0].pixels[0], Color::rgb(255, 0, 0));
    }

    #[test]
    fn save_overwrites_existing() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("canvas.paint");
        let mut p = Project::new(2, 2, None).unwrap();
        p.save(&path).unwrap();
        p.layers[0].pixels[0] = Color::rgb(1, 1, 1);
        p.save(&path).unwrap();
        assert_eq!(
            Project::load(&path).unwrap().layers[0].pixels[0],
            Color::rgb(1, 1, 1)
        );
    }

    #[test]
    fn load_missing_file() {
        let err = Project::load(Path::new("no-such-file.paint")).unwrap_err();
        assert_eq!(err.code(), "FILE_NOT_FOUND");
    }

    #[test]
    fn load_rejects_unknown_version() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("v99.paint");
        let mut p = Project::new(2, 2, None).unwrap();
        p.save(&path).unwrap();
        let mut v: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        v["format_version"] = serde_json::json!(99);
        std::fs::write(&path, v.to_string()).unwrap();
        let err = Project::load(&path).unwrap_err();
        assert_eq!(err.code(), "INVALID_FORMAT");
        assert!(err.to_string().contains("format_version 99"));
    }

    #[test]
    fn load_rejects_broken_json() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("broken.paint");
        std::fs::write(&path, "{ not json").unwrap();
        assert_eq!(Project::load(&path).unwrap_err().code(), "INVALID_FORMAT");
    }

    #[test]
    fn load_rejects_wrong_pixel_length() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("short.paint");
        let mut p = Project::new(4, 4, None).unwrap();
        p.layers[0].pixels.pop();
        let json = serde_json::to_string(&p).unwrap();
        std::fs::write(&path, json).unwrap();
        assert_eq!(Project::load(&path).unwrap_err().code(), "INVALID_FORMAT");
    }

    #[test]
    fn load_rejects_checkpoint_with_bogus_active_layer() {
        // checkpoint 内の active_layer 不整合を検出しないと restore 後に panic する
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("bad-snap.paint");
        let mut p = Project::new(2, 2, None).unwrap();
        p.checkpoint_save("cp").unwrap();
        p.history.checkpoints.get_mut("cp").unwrap().active_layer = 99;
        std::fs::write(&path, serde_json::to_string(&p).unwrap()).unwrap();
        assert_eq!(Project::load(&path).unwrap_err().code(), "INVALID_FORMAT");
    }

    #[test]
    fn load_rejects_history_entry_with_out_of_range_pixel_index() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("bad-entry.paint");
        let mut p = Project::new(2, 2, None).unwrap();
        let before = p.take_snapshot();
        p.layers[0].pixels[0] = Color::rgb(1, 2, 3);
        p.record_history(before);
        // 疎差分の index をキャンバス外に書き換える
        let mut v = serde_json::to_value(&p).unwrap();
        let bogus = serde_json::to_value(HistoryEntry {
            layers: LayersDelta::Patch {
                changes: vec![LayerChange::Modified {
                    id: 0,
                    attrs: None,
                    pixels: Some(PixelDelta::Sparse {
                        edits: vec![crate::history::PixelEdit {
                            index: 999,
                            before: Color::TRANSPARENT,
                            after: Color::rgb(1, 2, 3),
                        }],
                    }),
                }],
            },
            active_layer: None,
            palette: None,
        })
        .unwrap();
        v["history"]["undo"] = serde_json::json!([bogus]);
        std::fs::write(&path, v.to_string()).unwrap();
        assert_eq!(Project::load(&path).unwrap_err().code(), "INVALID_FORMAT");
    }

    #[test]
    fn load_migrates_v1_dropping_undo_history() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("v1.paint");
        let mut p = Project::new(2, 2, None).unwrap();
        p.layers[0].pixels[0] = Color::rgb(255, 0, 0);
        p.checkpoint_save("cp").unwrap();
        // v1 相当の JSON を合成: 履歴は完全スナップショットの配列
        let mut v = serde_json::to_value(&p).unwrap();
        v["format_version"] = serde_json::json!(1);
        v["history"]["undo"] =
            serde_json::json!([serde_json::to_value(p.take_snapshot()).unwrap()]);
        v["history"]["redo"] =
            serde_json::json!([serde_json::to_value(p.take_snapshot()).unwrap()]);
        std::fs::write(&path, v.to_string()).unwrap();
        let loaded = Project::load(&path).unwrap();
        // undo/redo は破棄、キャンバス内容と checkpoint は引き継ぐ
        assert_eq!(loaded.format_version, FORMAT_VERSION);
        assert!(loaded.history.undo.is_empty());
        assert!(loaded.history.redo.is_empty());
        assert_eq!(loaded.layers[0].pixels[0], Color::rgb(255, 0, 0));
        assert!(loaded.history.checkpoints.contains_key("cp"));
    }

    #[test]
    fn load_rejects_duplicate_palette_names() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("dup-palette.paint");
        let mut p = Project::new(2, 2, None).unwrap();
        let entry = PaletteEntry { name: "skin".into(), color: Color::rgb(1, 2, 3) };
        p.palette.push(entry.clone());
        p.palette.push(PaletteEntry { color: Color::rgb(4, 5, 6), ..entry });
        std::fs::write(&path, serde_json::to_string(&p).unwrap()).unwrap();
        assert_eq!(Project::load(&path).unwrap_err().code(), "INVALID_FORMAT");
    }

    #[test]
    fn regions_roundtrip_and_v1_default() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("regions.paint");
        let mut p = Project::new(8, 8, None).unwrap();
        p.region_define("head", 2, 1, 4, 3).unwrap();
        p.save(&path).unwrap();
        let loaded = Project::load(&path).unwrap();
        assert_eq!(loaded.regions, p.regions);
        // regions フィールドのない既存ファイルは空として読める
        let mut v: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        v.as_object_mut().unwrap().remove("regions");
        std::fs::write(&path, v.to_string()).unwrap();
        assert!(Project::load(&path).unwrap().regions.is_empty());
    }

    #[test]
    fn load_rejects_invalid_regions() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("bad-regions.paint");
        let mut p = Project::new(4, 4, None).unwrap();
        p.region_define("head", 0, 0, 2, 2).unwrap();
        // 重複名
        let mut dup = p.clone();
        dup.regions.push(dup.regions[0].clone());
        std::fs::write(&path, serde_json::to_string(&dup).unwrap()).unwrap();
        assert_eq!(Project::load(&path).unwrap_err().code(), "INVALID_FORMAT");
        // キャンバス外
        let mut oob = p.clone();
        oob.regions[0].width = 100;
        std::fs::write(&path, serde_json::to_string(&oob).unwrap()).unwrap();
        assert_eq!(Project::load(&path).unwrap_err().code(), "INVALID_FORMAT");
    }

    #[test]
    fn load_rejects_duplicate_layer_ids() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("dup-id.paint");
        let mut p = Project::new(2, 2, None).unwrap();
        let mut extra = p.layers[0].clone();
        extra.name = "copy".into(); // 名前は変えて id 重複のみを検出させる
        p.layers.push(extra);
        std::fs::write(&path, serde_json::to_string(&p).unwrap()).unwrap();
        assert_eq!(Project::load(&path).unwrap_err().code(), "INVALID_FORMAT");
    }

    #[test]
    fn new_rejects_oversized_canvas() {
        assert!(Project::new(1025, 8, None).is_err());
        assert!(Project::new(0, 8, None).is_err());
    }

    #[test]
    fn iso8601_format_shape() {
        let s = iso8601_now();
        assert_eq!(s.len(), 20);
        assert!(s.ends_with('Z'));
        assert_eq!(&s[4..5], "-");
        assert_eq!(&s[10..11], "T");
    }
}
