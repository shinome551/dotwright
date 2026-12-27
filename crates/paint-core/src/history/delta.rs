//! 可逆差分の型定義と差分計算。
//! undo/redo は完全スナップショットではなく、この差分(HistoryEntry)を保持する。

use serde::{Deserialize, Serialize};

use crate::canvas::{Layer, LayerId};
use crate::color::Color;
use crate::depth::DepthBuffer;
use crate::frame::{Frame, FrameId};
use crate::palette::PaletteEntry;
use crate::project::Project;

use super::Snapshot;

/// 変更されたフィールドの両方向の値。undo は before、redo は after を適用する。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct FieldChange<T> {
    pub before: T,
    pub after: T,
}

/// ピクセル以外のレイヤー属性。差分の比較・適用単位。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct LayerAttrs {
    pub name: String,
    pub visible: bool,
    pub opacity: u8,
    pub semantic_tag: Option<String>,
    pub description: Option<String>,
}

impl LayerAttrs {
    pub(super) fn of(layer: &Layer) -> Self {
        LayerAttrs {
            name: layer.name.clone(),
            visible: layer.visible,
            opacity: layer.opacity,
            semantic_tag: layer.semantic_tag.clone(),
            description: layer.description.clone(),
        }
    }

    pub(super) fn apply(&self, layer: &mut Layer) {
        layer.name = self.name.clone();
        layer.visible = self.visible;
        layer.opacity = self.opacity;
        layer.semantic_tag = self.semantic_tag.clone();
        layer.description = self.description.clone();
    }
}

/// 1ピクセルの変更。edit_codec でバイナリ化して保持する。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PixelEdit {
    pub index: u32,
    pub before: Color,
    pub after: Color,
}

/// レイヤー1枚分のピクセル差分。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum PixelDelta {
    /// 変更ピクセルのみ (index, before, after)。
    Sparse {
        #[serde(with = "edit_codec")]
        edits: Vec<PixelEdit>,
    },
    /// 変更率が高い場合のフォールバック: バッファ全体を両方向保持する。
    Dense {
        #[serde(with = "crate::project::pixel_codec")]
        before: Vec<Color>,
        #[serde(with = "crate::project::pixel_codec")]
        after: Vec<Color>,
    },
}

/// レイヤー1枚分の深度の差分。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum DepthDelta {
    /// 値の変更。画素と同じ形式で持つ(4バイトの並びを色に読み替える)。
    Cells(PixelDelta),
    /// 深度を外した、または付けた。
    Presence(FieldChange<Option<DepthBuffer>>),
}

/// レイヤー1枚に対する変更。id で対応付ける。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum LayerChange {
    /// 操作で追加された(undo: id で削除 / redo: index へ挿入)。
    Added { index: usize, layer: Layer },
    /// 操作で削除された(undo: index へ挿入 / redo: id で削除)。
    Removed { index: usize, layer: Layer },
    /// 同一 id レイヤーの属性・ピクセル変更。
    Modified {
        id: LayerId,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        attrs: Option<FieldChange<LayerAttrs>>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pixels: Option<PixelDelta>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        depth: Option<DepthDelta>,
    },
}

/// レイヤー列全体の差分。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum LayersDelta {
    /// レイヤー単位の変更列(空 = レイヤー変更なし)。
    Patch { changes: Vec<LayerChange> },
    /// 両側に存在するレイヤーの相対順序が変わった場合のフォールバック。
    /// 現行コマンドでは発生しないが、将来の並べ替え操作でも差分が壊れないよう全置換で持つ。
    Replace {
        before: Vec<Layer>,
        after: Vec<Layer>,
    },
}

/// フレーム1枚に対する変更。id で対応付ける。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum FrameChange {
    /// 操作で追加された(undo: id で削除 / redo: index へ挿入)。
    Added { index: usize, frame: Frame },
    /// 操作で削除された(undo: index へ挿入 / redo: id で削除)。
    Removed { index: usize, frame: Frame },
    /// 同一 id フレームの属性・レイヤー変更。
    Modified {
        id: FrameId,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        duration_ms: Option<FieldChange<u32>>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        active_layer: Option<FieldChange<LayerId>>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        layers: Option<LayersDelta>,
    },
}

/// フレーム列全体の差分。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum FramesDelta {
    /// フレーム単位の変更列(空 = フレーム変更なし)。
    Patch { changes: Vec<FrameChange> },
    /// 両側に存在するフレームの相対順序が変わった場合(frame move)のフォールバック。
    Replace {
        before: Vec<Frame>,
        after: Vec<Frame>,
    },
}

/// 1操作分の可逆差分。undo は before 側、redo は after 側を適用する。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct HistoryEntry {
    pub frames: FramesDelta,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub active_frame: Option<FieldChange<FrameId>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub palette: Option<FieldChange<Vec<PaletteEntry>>>,
}

impl HistoryEntry {
    /// 操作前スナップショットと操作後の現在状態から差分を計算する。
    pub fn diff(before: &Snapshot, after: &Project) -> HistoryEntry {
        let (frames_b, frames_a) = crate::shared::strip_pair(&before.frames, &after.frames);
        HistoryEntry {
            frames: diff_frames(&frames_b, &frames_a),
            active_frame: (before.active_frame != after.active_frame).then_some(FieldChange {
                before: before.active_frame,
                after: after.active_frame,
            }),
            palette: (before.palette != after.palette).then(|| FieldChange {
                before: before.palette.clone(),
                after: after.palette.clone(),
            }),
        }
    }
}

fn diff_frames(before: &[Frame], after: &[Frame]) -> FramesDelta {
    let common = |xs: &[Frame], ys: &[Frame]| -> Vec<FrameId> {
        xs.iter()
            .map(|f| f.id)
            .filter(|id| ys.iter().any(|y| y.id == *id))
            .collect()
    };
    if common(before, after) != common(after, before) {
        return FramesDelta::Replace {
            before: before.to_vec(),
            after: after.to_vec(),
        };
    }
    let mut changes = Vec::new();
    for (index, b) in before.iter().enumerate() {
        if !after.iter().any(|a| a.id == b.id) {
            changes.push(FrameChange::Removed {
                index,
                frame: b.clone(),
            });
        }
    }
    for (index, a) in after.iter().enumerate() {
        let Some(b) = before.iter().find(|b| b.id == a.id) else {
            changes.push(FrameChange::Added {
                index,
                frame: a.clone(),
            });
            continue;
        };
        let duration_ms = (b.duration_ms != a.duration_ms).then_some(FieldChange {
            before: b.duration_ms,
            after: a.duration_ms,
        });
        let active_layer = (b.active_layer != a.active_layer).then_some(FieldChange {
            before: b.active_layer,
            after: a.active_layer,
        });
        let layers = match diff_layers(&b.layers, &a.layers) {
            LayersDelta::Patch { changes } if changes.is_empty() => None,
            delta => Some(delta),
        };
        if duration_ms.is_some() || active_layer.is_some() || layers.is_some() {
            changes.push(FrameChange::Modified {
                id: a.id,
                duration_ms,
                active_layer,
                layers,
            });
        }
    }
    FramesDelta::Patch { changes }
}

fn diff_layers(before: &[Layer], after: &[Layer]) -> LayersDelta {
    let common = |xs: &[Layer], ys: &[Layer]| -> Vec<LayerId> {
        xs.iter()
            .map(|l| l.id)
            .filter(|id| ys.iter().any(|y| y.id == *id))
            .collect()
    };
    // checkpoint の復元では、同じ id が通常のレイヤーと共有レイヤーに使われていることがある
    let kind_changed =
        (before.iter()).any(|b| (after.iter()).any(|a| a.id == b.id && a.shared != b.shared));
    if kind_changed || common(before, after) != common(after, before) {
        return LayersDelta::Replace {
            before: before.to_vec(),
            after: after.to_vec(),
        };
    }
    let mut changes = Vec::new();
    for (index, b) in before.iter().enumerate() {
        if !after.iter().any(|a| a.id == b.id) {
            changes.push(LayerChange::Removed {
                index,
                layer: b.clone(),
            });
        }
    }
    for (index, a) in after.iter().enumerate() {
        let Some(b) = before.iter().find(|b| b.id == a.id) else {
            changes.push(LayerChange::Added {
                index,
                layer: a.clone(),
            });
            continue;
        };
        let (attrs_b, attrs_a) = (LayerAttrs::of(b), LayerAttrs::of(a));
        let attrs = (attrs_b != attrs_a).then_some(FieldChange {
            before: attrs_b,
            after: attrs_a,
        });
        let pixels = diff_pixels(&b.pixels, &a.pixels);
        let depth = diff_depth(&b.depth, &a.depth);
        if attrs.is_some() || pixels.is_some() || depth.is_some() {
            changes.push(LayerChange::Modified {
                id: a.id,
                attrs,
                pixels,
                depth,
            });
        }
    }
    LayersDelta::Patch { changes }
}

fn diff_depth(before: &Option<DepthBuffer>, after: &Option<DepthBuffer>) -> Option<DepthDelta> {
    match (before, after) {
        (Some(b), Some(a)) if b != a => {
            diff_pixels(&b.to_cells(), &a.to_cells()).map(DepthDelta::Cells)
        }
        (Some(_), None) | (None, Some(_)) => Some(DepthDelta::Presence(FieldChange {
            before: before.clone(),
            after: after.clone(),
        })),
        _ => None,
    }
}

fn diff_pixels(before: &[Color], after: &[Color]) -> Option<PixelDelta> {
    debug_assert_eq!(before.len(), after.len());
    let edits: Vec<PixelEdit> = before
        .iter()
        .zip(after)
        .enumerate()
        .filter(|(_, (b, a))| b != a)
        .map(|(i, (b, a))| PixelEdit {
            index: i as u32,
            before: *b,
            after: *a,
        })
        .collect();
    if edits.is_empty() {
        return None;
    }
    // 疎表現は1件12B、全置換は1ピクセル8B(両方向)。変更率 2/3 を境に切替える。
    if edits.len() * 3 > before.len() * 2 {
        Some(PixelDelta::Dense {
            before: before.to_vec(),
            after: after.to_vec(),
        })
    } else {
        Some(PixelDelta::Sparse { edits })
    }
}

/// PixelEdit 列の deflate+base64 コーデック。
/// 1件 = LE index 4B + before RGBA 4B + after RGBA 4B の12バイト。
mod edit_codec {
    use serde::de::Error as _;
    use serde::{Deserialize, Deserializer, Serializer};

    use super::PixelEdit;
    use crate::color::Color;
    use crate::project::pixel_codec;

    pub fn encode(edits: &[PixelEdit]) -> String {
        let mut raw = Vec::with_capacity(edits.len() * 12);
        for e in edits {
            raw.extend_from_slice(&e.index.to_le_bytes());
            raw.extend_from_slice(&[e.before.r, e.before.g, e.before.b, e.before.a]);
            raw.extend_from_slice(&[e.after.r, e.after.g, e.after.b, e.after.a]);
        }
        pixel_codec::compress_b64(&raw)
    }

    pub fn decode(text: &str) -> Result<Vec<PixelEdit>, String> {
        let raw = pixel_codec::decompress_b64(text)?;
        if raw.len() % 12 != 0 {
            return Err(format!("edit byte length {} is not 12-aligned", raw.len()));
        }
        Ok(raw
            .chunks_exact(12)
            .map(|c| PixelEdit {
                index: u32::from_le_bytes([c[0], c[1], c[2], c[3]]),
                before: Color::rgba(c[4], c[5], c[6], c[7]),
                after: Color::rgba(c[8], c[9], c[10], c[11]),
            })
            .collect())
    }

    pub fn serialize<S: Serializer>(edits: &[PixelEdit], serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&encode(edits))
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(
        deserializer: D,
    ) -> Result<Vec<PixelEdit>, D::Error> {
        let text = String::deserialize(deserializer)?;
        decode(&text).map_err(D::Error::custom)
    }
}
