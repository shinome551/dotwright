//! プロジェクト全体の状態と .paint ファイルの読み書き。
//!
//! * `validate` — 読み込んだ内容の整合検査
//! * `migrate` — 旧 format_version からの移行
//! * `pixel_codec` — ピクセルバッファの圧縮表現

use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::canvas::{Layer, LayerId};
use crate::color::Color;
use crate::error::{PaintError, Result};
use crate::frame::{Frame, FrameId};
use crate::history::History;
use crate::palette::PaletteEntry;

mod migrate;
pub mod pixel_codec;
mod validate;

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
    #[serde(with = "crate::shared::frames_codec")]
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
                migrate::migrate_pre_v3(&mut head)?;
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
        self.sync_shared();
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
    use crate::frame::DEFAULT_FRAME_DURATION_MS;
    use crate::history::{
        FrameChange, FramesDelta, HistoryEntry, LayerChange, LayersDelta, PixelDelta,
    };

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
                            depth: None,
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
