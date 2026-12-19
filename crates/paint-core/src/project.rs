use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::canvas::{Layer, LayerId};
use crate::color::Color;
use crate::error::{PaintError, Result};
use crate::frame::{Frame, FrameId, DEFAULT_FRAME_DURATION_MS};
use crate::history::{
    FrameChange, FramesDelta, History, HistoryEntry, LayerChange, LayersDelta, PixelDelta,
};
use crate::palette::PaletteEntry;

pub const FORMAT_VERSION: u32 = 3;
pub const MAX_CANVAS_SIZE: u32 = 4096;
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
    /// アクティブフレームの id(index ではない。並べ替えに追従する)。
    pub active_frame: FrameId,
    pub frames: Vec<Frame>,
    pub palette: Vec<PaletteEntry>,
    #[serde(default)]
    pub palette_mode: crate::palette::PaletteMode,
    /// 名前付きregion(semantic region)。undo履歴・checkpointの対象外。
    #[serde(default)]
    pub regions: Vec<crate::region::NamedRegion>,
    /// 参照ガイド画像。undo履歴・checkpoint・export の対象外。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub guide: Option<crate::guide::Guide>,
    /// 絵の側のランドマーク(全フレーム共通)。undo履歴・checkpoint・export の対象外。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub landmarks: Vec<crate::landmark::Landmark>,
    /// パース(消失点と地平線)。undo履歴・checkpoint・export の対象外。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub perspective: Option<crate::perspective::Perspective>,
    /// 操作列の定義(名前 → 定義)。undo履歴・checkpoint・export の対象外。
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub definitions: std::collections::BTreeMap<String, crate::definition::Definition>,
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
            active_frame: 0,
            frames: vec![Frame::new(0, width, height, background)],
            palette: Vec::new(),
            palette_mode: crate::palette::PaletteMode::Free,
            regions: Vec::new(),
            guide: None,
            landmarks: Vec::new(),
            perspective: None,
            definitions: Default::default(),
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
            // v1(完全スナップショット履歴)/ v2(単一レイヤースタック)は
            // undo/redo を破棄し、レイヤースタックを1フレームへ包んで移行する。
            // checkpoint は同じ変換で引き継ぐ。
            Some(1) | Some(2) => {
                migrate_pre_v3(&mut head)?;
                serde_json::from_value(head)
                    .map_err(|e| PaintError::invalid_format(e.to_string()))?
            }
            Some(v) => {
                return Err(PaintError::invalid_format(format!(
                    "unsupported format_version {v} (supported: 1..{FORMAT_VERSION})"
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
        let json =
            serde_json::to_string(self).map_err(|e| PaintError::invalid_format(e.to_string()))?;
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
        // フレーム列の整合(レイヤー数・active_layer・名前/id の一意性)。
        // checkpoint restore でそのまま現在状態になるスナップショットにも同じ検証を掛ける。
        let check_frames = |frames: &[Frame], active: FrameId, ctx: &str| -> Result<()> {
            if frames.is_empty() {
                return Err(PaintError::invalid_format(format!("{ctx}: no frames")));
            }
            if !frames.iter().any(|f| f.id == active) {
                return Err(PaintError::invalid_format(format!(
                    "{ctx}: active_frame id {active} does not exist"
                )));
            }
            for (i, f) in frames.iter().enumerate() {
                if frames[..i].iter().any(|o| o.id == f.id) {
                    return Err(PaintError::invalid_format(format!(
                        "{ctx}: duplicate frame id {}",
                        f.id
                    )));
                }
                let fctx = format!("{ctx}: frame {i}");
                check_layers(&f.layers, &fctx)?;
                if f.layers.is_empty() {
                    return Err(PaintError::invalid_format(format!("{fctx}: no layers")));
                }
                if !f.layers.iter().any(|l| l.id == f.active_layer) {
                    return Err(PaintError::invalid_format(format!(
                        "{fctx}: active_layer id {} does not exist",
                        f.active_layer
                    )));
                }
                for (j, a) in f.layers.iter().enumerate() {
                    if f.layers[..j].iter().any(|b| b.name == a.name) {
                        return Err(PaintError::invalid_format(format!(
                            "{fctx}: duplicate layer name '{}'",
                            a.name
                        )));
                    }
                    if f.layers[..j].iter().any(|b| b.id == a.id) {
                        return Err(PaintError::invalid_format(format!(
                            "{fctx}: duplicate layer id {}",
                            a.id
                        )));
                    }
                }
            }
            Ok(())
        };
        check_frames(&self.frames, self.active_frame, "frames")?;
        // 差分エントリは静的に検証できる範囲(バッファ長・ピクセル index)のみ確認する。
        // レイヤー/フレーム id の整合など適用順に依存する破損は適用時にエラーとして検出される。
        let check_layers_delta = |delta: &LayersDelta, ctx: &str| -> Result<()> {
            let changes = match delta {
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
        let check_entry = |entry: &HistoryEntry, ctx: &str| -> Result<()> {
            let changes = match &entry.frames {
                FramesDelta::Replace { before, after } => {
                    for f in before.iter().chain(after) {
                        check_layers(&f.layers, ctx)?;
                    }
                    return Ok(());
                }
                FramesDelta::Patch { changes } => changes,
            };
            for change in changes {
                match change {
                    FrameChange::Added { frame, .. } | FrameChange::Removed { frame, .. } => {
                        check_layers(&frame.layers, ctx)?;
                    }
                    FrameChange::Modified {
                        layers: Some(delta),
                        ..
                    } => {
                        check_layers_delta(delta, ctx)?;
                    }
                    FrameChange::Modified { .. } => {}
                }
            }
            Ok(())
        };
        for entry in self.history.undo.iter().chain(self.history.redo.iter()) {
            check_entry(entry, "history")?;
        }
        for (name, snap) in &self.history.checkpoints {
            check_frames(
                &snap.frames,
                snap.active_frame,
                &format!("checkpoint '{name}'"),
            )?;
        }
        for (i, e) in self.palette.iter().enumerate() {
            if self.palette[..i].iter().any(|o| o.name == e.name) {
                return Err(PaintError::invalid_format(format!(
                    "duplicate palette name '{}'",
                    e.name
                )));
            }
        }
        if let Some(guide) = &self.guide {
            guide.validate()?;
        }
        crate::landmark::validate(&self.landmarks)?;
        if let Some(perspective) = &self.perspective {
            perspective.validate()?;
        }
        for (name, definition) in &self.definitions {
            definition.validate(name)?;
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

    pub fn active_frame_ref(&self) -> &Frame {
        self.frames
            .iter()
            .find(|f| f.id == self.active_frame)
            .expect("active frame must exist")
    }

    pub fn active_frame_mut(&mut self) -> &mut Frame {
        let id = self.active_frame;
        self.frames
            .iter_mut()
            .find(|f| f.id == id)
            .expect("active frame must exist")
    }
}

/// 描画・レイヤー操作はすべてアクティブフレームを対象とするため、
/// `project.layers` / `project.active_layer` をアクティブフレームへ委譲する。
/// フレームをまたぐ処理だけが `project.frames` を直接触る。
impl std::ops::Deref for Project {
    type Target = Frame;
    fn deref(&self) -> &Frame {
        self.active_frame_ref()
    }
}

impl std::ops::DerefMut for Project {
    fn deref_mut(&mut self) -> &mut Frame {
        self.active_frame_mut()
    }
}

/// v1 / v2 のプロジェクトJSONを v3 へ移行する。
/// レイヤースタックを1フレーム(id 0)へ包み、undo/redo は形式非互換のため破棄する。
/// checkpoint(v1/v2 とも `{layers, active_layer, palette}` 形式)は同じ変換で引き継ぐ。
fn migrate_pre_v3(head: &mut serde_json::Value) -> Result<()> {
    let wrap = |obj: &mut serde_json::Value| -> Result<()> {
        let (Some(layers), Some(active_layer)) =
            (obj.get("layers").cloned(), obj.get("active_layer").cloned())
        else {
            return Err(PaintError::invalid_format(
                "missing layers/active_layer in pre-v3 data",
            ));
        };
        let map = obj.as_object_mut().expect("checked above");
        map.remove("layers");
        map.remove("active_layer");
        map.insert(
            "frames".into(),
            serde_json::json!([{
                "id": 0,
                "duration_ms": DEFAULT_FRAME_DURATION_MS,
                "active_layer": active_layer,
                "layers": layers,
            }]),
        );
        map.insert("active_frame".into(), serde_json::json!(0));
        Ok(())
    };
    wrap(head)?;
    head["format_version"] = serde_json::json!(FORMAT_VERSION);
    head["history"]["undo"] = serde_json::json!([]);
    head["history"]["redo"] = serde_json::json!([]);
    if let Some(checkpoints) = head["history"]
        .get_mut("checkpoints")
        .and_then(|c| c.as_object_mut())
    {
        for snap in checkpoints.values_mut() {
            wrap(snap)?;
        }
    }
    Ok(())
}

/// ピクセルバッファの deflate + base64 コーデック。
pub mod pixel_codec {
    use std::io::{Read, Write};

    use base64::engine::general_purpose::STANDARD as BASE64;
    use base64::Engine as _;
    use serde::de::Error as _;
    use serde::{Deserialize, Deserializer, Serializer};

    use crate::color::Color;

    /// 任意バイト列の deflate+base64 圧縮(履歴の edit_codec・oplog のシードとも共用)。
    pub fn compress_b64(raw: &[u8]) -> String {
        let mut encoder =
            flate2::write::DeflateEncoder::new(Vec::new(), flate2::Compression::default());
        encoder.write_all(raw).expect("in-memory deflate");
        BASE64.encode(encoder.finish().expect("in-memory deflate"))
    }

    pub fn decompress_b64(text: &str) -> Result<Vec<u8>, String> {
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
            return Err(format!(
                "pixel byte length {} is not RGBA-aligned",
                raw.len()
            ));
        }
        Ok(raw
            .chunks_exact(4)
            .map(|c| Color::rgba(c[0], c[1], c[2], c[3]))
            .collect())
    }

    pub fn serialize<S: Serializer>(pixels: &[Color], serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&encode(pixels))
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Vec<Color>, D::Error> {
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
        p.history.checkpoints.get_mut("cp").unwrap().frames[0].active_layer = 99;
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
            frames: FramesDelta::Patch {
                changes: vec![FrameChange::Modified {
                    id: 0,
                    duration_ms: None,
                    active_layer: None,
                    layers: Some(LayersDelta::Patch {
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
                    }),
                }],
            },
            active_frame: None,
            palette: None,
        })
        .unwrap();
        v["history"]["undo"] = serde_json::json!([bogus]);
        std::fs::write(&path, v.to_string()).unwrap();
        assert_eq!(Project::load(&path).unwrap_err().code(), "INVALID_FORMAT");
    }

    /// v1/v2 共通の「単一レイヤースタック」形式の JSON を合成する。
    /// v1 と v2 の違いは履歴の中身だけで、移行処理はどちらも同じ経路を通る。
    fn pre_v3_json(version: u32, marker: Color) -> serde_json::Value {
        let mut layer = Layer::new(0, "background", 2, 2);
        layer.pixels[0] = marker;
        let layers = serde_json::json!([{
            "id": 0,
            "name": "background",
            "visible": true,
            "opacity": 255,
            "semantic_tag": null,
            "description": null,
            "pixels": pixel_codec::encode(&layer.pixels),
        }]);
        serde_json::json!({
            "format_version": version,
            "width": 2,
            "height": 2,
            "active_layer": 0,
            "layers": layers,
            "palette": [],
            "history": {
                "limit": 50,
                // 旧形式の undo/redo は破棄されるので中身は読まれない
                "undo": [{ "opaque": "old-entry" }],
                "redo": [],
                "checkpoints": {
                    "cp": { "layers": layers, "active_layer": 0, "palette": [] }
                }
            },
            "metadata": {
                "created_at": "2026-07-12T00:00:00Z",
                "updated_at": "2026-07-12T00:00:00Z",
                "app_version": "0.1.0"
            }
        })
    }

    #[test]
    fn load_migrates_v1_and_v2_to_single_frame() {
        let dir = tempfile::tempdir().unwrap();
        for version in [1u32, 2] {
            let path = dir.path().join(format!("v{version}.paint"));
            let marker = Color::rgb(255, 0, 0);
            std::fs::write(&path, pre_v3_json(version, marker).to_string()).unwrap();
            let loaded = Project::load(&path).unwrap();
            // undo/redo は破棄、キャンバス内容と checkpoint は1フレームに包んで引き継ぐ
            assert_eq!(loaded.format_version, FORMAT_VERSION);
            assert!(loaded.history.undo.is_empty());
            assert!(loaded.history.redo.is_empty());
            assert_eq!(loaded.frames.len(), 1);
            assert_eq!(loaded.frames[0].duration_ms, DEFAULT_FRAME_DURATION_MS);
            assert_eq!(loaded.active_frame_index(), 0);
            assert_eq!(loaded.layers[0].pixels[0], marker);
            let cp = &loaded.history.checkpoints["cp"];
            assert_eq!(cp.frames.len(), 1);
            assert_eq!(cp.frames[0].layers[0].pixels[0], marker);
        }
    }

    #[test]
    fn load_rejects_duplicate_palette_names() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("dup-palette.paint");
        let mut p = Project::new(2, 2, None).unwrap();
        let entry = PaletteEntry {
            name: "skin".into(),
            color: Color::rgb(1, 2, 3),
        };
        p.palette.push(entry.clone());
        p.palette.push(PaletteEntry {
            color: Color::rgb(4, 5, 6),
            ..entry
        });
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
        assert!(Project::new(MAX_CANVAS_SIZE + 1, 8, None).is_err());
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
