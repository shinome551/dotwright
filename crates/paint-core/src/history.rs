use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::canvas::{Layer, LayerId};
use crate::color::Color;
use crate::error::{PaintError, Result};
use crate::frame::{Frame, FrameId};
use crate::palette::PaletteEntry;
use crate::project::Project;

pub const DEFAULT_HISTORY_LIMIT: usize = 50;

/// checkpoint 用の完全スナップショット。
/// 名前でランダムアクセスされ、undo 履歴の切り詰めと独立に復元できる必要が
/// あるため、undo/redo と違い差分化しない。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Snapshot {
    pub frames: Vec<Frame>,
    pub active_frame: FrameId,
    pub palette: Vec<PaletteEntry>,
}

impl Snapshot {
    /// スナップショット側のアクティブフレーム(diff の比較対象)。
    pub fn active_frame_ref(&self) -> &Frame {
        self.frames
            .iter()
            .find(|f| f.id == self.active_frame)
            .expect("snapshot active frame must exist")
    }
}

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
    fn of(layer: &Layer) -> Self {
        LayerAttrs {
            name: layer.name.clone(),
            visible: layer.visible,
            opacity: layer.opacity,
            semantic_tag: layer.semantic_tag.clone(),
            description: layer.description.clone(),
        }
    }

    fn apply(&self, layer: &mut Layer) {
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
    Replace { before: Vec<Layer>, after: Vec<Layer> },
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
    Replace { before: Vec<Frame>, after: Vec<Frame> },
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
        HistoryEntry {
            frames: diff_frames(&before.frames, &after.frames),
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
            changes.push(FrameChange::Removed { index, frame: b.clone() });
        }
    }
    for (index, a) in after.iter().enumerate() {
        let Some(b) = before.iter().find(|b| b.id == a.id) else {
            changes.push(FrameChange::Added { index, frame: a.clone() });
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
            changes.push(FrameChange::Modified { id: a.id, duration_ms, active_layer, layers });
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
    if common(before, after) != common(after, before) {
        return LayersDelta::Replace {
            before: before.to_vec(),
            after: after.to_vec(),
        };
    }
    let mut changes = Vec::new();
    for (index, b) in before.iter().enumerate() {
        if !after.iter().any(|a| a.id == b.id) {
            changes.push(LayerChange::Removed { index, layer: b.clone() });
        }
    }
    for (index, a) in after.iter().enumerate() {
        let Some(b) = before.iter().find(|b| b.id == a.id) else {
            changes.push(LayerChange::Added { index, layer: a.clone() });
            continue;
        };
        let (attrs_b, attrs_a) = (LayerAttrs::of(b), LayerAttrs::of(a));
        let attrs = (attrs_b != attrs_a).then_some(FieldChange {
            before: attrs_b,
            after: attrs_a,
        });
        let pixels = diff_pixels(&b.pixels, &a.pixels);
        if attrs.is_some() || pixels.is_some() {
            changes.push(LayerChange::Modified { id: a.id, attrs, pixels });
        }
    }
    LayersDelta::Patch { changes }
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

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct History {
    #[serde(rename = "limit")]
    pub history_limit: usize,
    pub undo: Vec<HistoryEntry>,
    pub redo: Vec<HistoryEntry>,
    pub checkpoints: BTreeMap<String, Snapshot>,
}

impl Default for History {
    fn default() -> Self {
        History {
            history_limit: DEFAULT_HISTORY_LIMIT,
            undo: Vec::new(),
            redo: Vec::new(),
            checkpoints: BTreeMap::new(),
        }
    }
}

impl History {
    /// 変更系操作の完了時に呼ぶ: 差分を undo へ積み、redo をクリアする。
    /// 上限超過時は最古の差分を破棄する。
    pub fn push(&mut self, entry: HistoryEntry) {
        self.undo.push(entry);
        self.redo.clear();
        if self.undo.len() > self.history_limit {
            let overflow = self.undo.len() - self.history_limit;
            self.undo.drain(..overflow);
        }
    }
}

/// 差分の適用方向。
#[derive(Debug, Clone, Copy)]
enum Dir {
    Undo,
    Redo,
}

fn pick<T>(dir: Dir, change: &FieldChange<T>) -> &T {
    match dir {
        Dir::Undo => &change.before,
        Dir::Redo => &change.after,
    }
}

fn corrupt(detail: impl std::fmt::Display) -> PaintError {
    PaintError::invalid_format(format!("corrupt history entry: {detail}"))
}

/// 履歴操作(undo / redo / checkpoint)
impl Project {
    /// 現在の編集状態のスナップショットを作る。
    pub fn take_snapshot(&self) -> Snapshot {
        Snapshot {
            frames: self.frames.clone(),
            active_frame: self.active_frame,
            palette: self.palette.clone(),
        }
    }

    /// 変更系操作の完了後に呼ぶフック:
    /// 操作前スナップショットとの差分を undo へ積み、redo をクリアする。
    pub fn record_history(&mut self, before: Snapshot) {
        let entry = HistoryEntry::diff(&before, self);
        self.history.push(entry);
    }

    fn apply_snapshot(&mut self, snap: Snapshot) {
        self.frames = snap.frames;
        self.active_frame = snap.active_frame;
        self.palette = snap.palette;
    }

    /// 差分を適用する。破損した履歴でも中途半端な状態を残さないよう、
    /// 失敗時は適用前の状態へ戻してからエラーを返す。
    fn apply_entry(&mut self, entry: &HistoryEntry, dir: Dir) -> Result<()> {
        let backup = self.take_snapshot();
        if let Err(e) = self.try_apply_entry(entry, dir) {
            self.apply_snapshot(backup);
            return Err(e);
        }
        Ok(())
    }

    fn try_apply_entry(&mut self, entry: &HistoryEntry, dir: Dir) -> Result<()> {
        match &entry.frames {
            FramesDelta::Replace { before, after } => {
                self.frames = match dir {
                    Dir::Undo => before,
                    Dir::Redo => after,
                }
                .clone();
            }
            FramesDelta::Patch { changes } => self.apply_frame_patch(changes, dir)?,
        }
        if let Some(change) = &entry.active_frame {
            self.active_frame = *pick(dir, change);
        }
        if let Some(change) = &entry.palette {
            self.palette = pick(dir, change).clone();
        }
        // 適用後の不変条件。破れていたら履歴が壊れている。
        if self.frames.is_empty() {
            return Err(corrupt("no frames remain after apply"));
        }
        let active_frame = self.active_frame;
        let Some(frame) = self.frames.iter().find(|f| f.id == active_frame) else {
            return Err(corrupt(format!(
                "active_frame id {active_frame} does not exist after apply"
            )));
        };
        if frame.layers.is_empty() {
            return Err(corrupt("no layers remain after apply"));
        }
        if !frame.layers.iter().any(|l| l.id == frame.active_layer) {
            return Err(corrupt(format!(
                "active_layer id {} does not exist after apply",
                frame.active_layer
            )));
        }
        Ok(())
    }

    fn apply_frame_patch(&mut self, changes: &[FrameChange], dir: Dir) -> Result<()> {
        // レイヤーと同じ手順: 削除を先に済ませ、挿入は index の昇順で行う。
        let mut insertions: Vec<(usize, &Frame)> = Vec::new();
        for change in changes {
            let removal = match (change, dir) {
                (FrameChange::Added { frame, .. }, Dir::Undo) => Some(frame.id),
                (FrameChange::Removed { frame, .. }, Dir::Redo) => Some(frame.id),
                (FrameChange::Added { index, frame }, Dir::Redo)
                | (FrameChange::Removed { index, frame }, Dir::Undo) => {
                    insertions.push((*index, frame));
                    None
                }
                (FrameChange::Modified { .. }, _) => None,
            };
            if let Some(id) = removal {
                let pos = self
                    .frames
                    .iter()
                    .position(|f| f.id == id)
                    .ok_or_else(|| corrupt(format!("frame id {id} to remove does not exist")))?;
                self.frames.remove(pos);
            }
        }
        insertions.sort_by_key(|(index, _)| *index);
        for (index, frame) in insertions {
            if index > self.frames.len() {
                return Err(corrupt(format!(
                    "insert index {index} exceeds frame count {}",
                    self.frames.len()
                )));
            }
            self.frames.insert(index, frame.clone());
        }
        for change in changes {
            let FrameChange::Modified { id, duration_ms, active_layer, layers } = change else {
                continue;
            };
            let frame = self
                .frames
                .iter_mut()
                .find(|f| f.id == *id)
                .ok_or_else(|| corrupt(format!("modified frame id {id} does not exist")))?;
            if let Some(change) = duration_ms {
                frame.duration_ms = *pick(dir, change);
            }
            if let Some(change) = active_layer {
                frame.active_layer = *pick(dir, change);
            }
            match layers {
                None => {}
                Some(LayersDelta::Replace { before, after }) => {
                    frame.layers = match dir {
                        Dir::Undo => before,
                        Dir::Redo => after,
                    }
                    .clone();
                }
                Some(LayersDelta::Patch { changes }) => {
                    apply_layer_patch(&mut frame.layers, changes, dir)?;
                }
            }
        }
        Ok(())
    }

    /// `steps` 回 undo する。1回も戻せなければ NOTHING_TO_UNDO。
    /// 履歴が足りない場合は可能な分だけ戻し、実際に戻した回数を返す。
    pub fn undo(&mut self, steps: usize) -> Result<usize> {
        if steps == 0 {
            return Err(PaintError::invalid_argument("steps must be >= 1"));
        }
        if self.history.undo.is_empty() {
            return Err(PaintError::NothingToUndo);
        }
        let mut applied = 0;
        while applied < steps {
            let Some(entry) = self.history.undo.pop() else { break };
            if let Err(e) = self.apply_entry(&entry, Dir::Undo) {
                self.history.undo.push(entry);
                return Err(e);
            }
            self.history.redo.push(entry);
            applied += 1;
        }
        Ok(applied)
    }

    /// `steps` 回 redo する。1回も進められなければ NOTHING_TO_REDO。
    pub fn redo(&mut self, steps: usize) -> Result<usize> {
        if steps == 0 {
            return Err(PaintError::invalid_argument("steps must be >= 1"));
        }
        if self.history.redo.is_empty() {
            return Err(PaintError::NothingToRedo);
        }
        let mut applied = 0;
        while applied < steps {
            let Some(entry) = self.history.redo.pop() else { break };
            if let Err(e) = self.apply_entry(&entry, Dir::Redo) {
                self.history.redo.push(entry);
                return Err(e);
            }
            self.history.undo.push(entry);
            applied += 1;
        }
        Ok(applied)
    }

    /// 名前付きスナップショットを保存する(同名は上書き)。履歴上限の対象外。
    pub fn checkpoint_save(&mut self, name: &str) -> Result<()> {
        if name.is_empty() {
            return Err(PaintError::invalid_argument(
                "checkpoint name must not be empty",
            ));
        }
        let snap = self.take_snapshot();
        self.history.checkpoints.insert(name.to_string(), snap);
        Ok(())
    }

    pub fn checkpoint(&self, name: &str) -> Result<&Snapshot> {
        self.history
            .checkpoints
            .get(name)
            .ok_or_else(|| PaintError::UnknownCheckpoint { name: name.into() })
    }

    /// checkpoint を復元する。restore 自体も変更系操作として undo 履歴に乗る。
    pub fn checkpoint_restore(&mut self, name: &str) -> Result<()> {
        let snap = self.checkpoint(name)?.clone();
        let before = self.take_snapshot();
        self.apply_snapshot(snap);
        self.record_history(before);
        Ok(())
    }
}

/// レイヤー単位の変更列を1フレーム分のレイヤー列へ適用する。
fn apply_layer_patch(layers: &mut Vec<Layer>, changes: &[LayerChange], dir: Dir) -> Result<()> {
    // 削除を先に済ませ、挿入は記録された index の昇順で行うと元の並びが再現できる。
    let mut insertions: Vec<(usize, &Layer)> = Vec::new();
    for change in changes {
        let removal = match (change, dir) {
            (LayerChange::Added { layer, .. }, Dir::Undo) => Some(layer.id),
            (LayerChange::Removed { layer, .. }, Dir::Redo) => Some(layer.id),
            (LayerChange::Added { index, layer }, Dir::Redo)
            | (LayerChange::Removed { index, layer }, Dir::Undo) => {
                insertions.push((*index, layer));
                None
            }
            (LayerChange::Modified { .. }, _) => None,
        };
        if let Some(id) = removal {
            let pos = layers
                .iter()
                .position(|l| l.id == id)
                .ok_or_else(|| corrupt(format!("layer id {id} to remove does not exist")))?;
            layers.remove(pos);
        }
    }
    insertions.sort_by_key(|(index, _)| *index);
    for (index, layer) in insertions {
        if index > layers.len() {
            return Err(corrupt(format!(
                "insert index {index} exceeds layer count {}",
                layers.len()
            )));
        }
        layers.insert(index, layer.clone());
    }
    for change in changes {
        let LayerChange::Modified { id, attrs, pixels } = change else {
            continue;
        };
        let layer = layers
            .iter_mut()
            .find(|l| l.id == *id)
            .ok_or_else(|| corrupt(format!("modified layer id {id} does not exist")))?;
        if let Some(change) = attrs {
            pick(dir, change).apply(layer);
        }
        match pixels {
            None => {}
            Some(PixelDelta::Sparse { edits }) => {
                for edit in edits {
                    let i = edit.index as usize;
                    if i >= layer.pixels.len() {
                        return Err(corrupt(format!(
                            "pixel index {i} exceeds buffer length {}",
                            layer.pixels.len()
                        )));
                    }
                    layer.pixels[i] = match dir {
                        Dir::Undo => edit.before,
                        Dir::Redo => edit.after,
                    };
                }
            }
            Some(PixelDelta::Dense { before, after }) => {
                let src = match dir {
                    Dir::Undo => before,
                    Dir::Redo => after,
                };
                if src.len() != layer.pixels.len() {
                    return Err(corrupt(format!(
                        "dense buffer length {} does not match layer length {}",
                        src.len(),
                        layer.pixels.len()
                    )));
                }
                layer.pixels = src.clone();
            }
        }
    }
    Ok(())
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

    pub fn serialize<S: Serializer>(
        edits: &[PixelEdit],
        serializer: S,
    ) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&encode(edits))
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(
        deserializer: D,
    ) -> Result<Vec<PixelEdit>, D::Error> {
        let text = String::deserialize(deserializer)?;
        decode(&text).map_err(D::Error::custom)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::color::Color;

    const R: Color = Color::rgb(255, 0, 0);
    const B: Color = Color::rgb(0, 0, 255);

    fn draw_marker(p: &mut Project, color: Color) {
        let before = p.take_snapshot();
        p.active_layer_mut().pixels[0] = color;
        p.record_history(before);
    }

    fn marker(p: &Project) -> Color {
        p.active_layer_ref().pixels[0]
    }

    /// 直近の undo エントリの最初のフレーム内レイヤー差分を返すテストヘルパ。
    fn last_layers_delta(p: &Project) -> &LayersDelta {
        let entry = p.history.undo.last().expect("undo entry");
        let FramesDelta::Patch { changes } = &entry.frames else {
            panic!("expected frames patch delta");
        };
        let FrameChange::Modified { layers: Some(delta), .. } = &changes[0] else {
            panic!("expected modified frame with layers delta");
        };
        delta
    }

    /// 直近の undo エントリの最初のレイヤー変更を返すテストヘルパ。
    fn last_layer_change(p: &Project) -> &LayerChange {
        let LayersDelta::Patch { changes } = last_layers_delta(p) else {
            panic!("expected patch delta");
        };
        &changes[0]
    }

    #[test]
    fn undo_redo_single_step() {
        let mut p = Project::new(2, 2, None).unwrap();
        draw_marker(&mut p, R);
        draw_marker(&mut p, B);
        assert_eq!(marker(&p), B);
        assert_eq!(p.undo(1).unwrap(), 1);
        assert_eq!(marker(&p), R);
        assert_eq!(p.redo(1).unwrap(), 1);
        assert_eq!(marker(&p), B);
    }

    #[test]
    fn undo_multi_steps_clamps_to_depth() {
        let mut p = Project::new(2, 2, None).unwrap();
        draw_marker(&mut p, R);
        draw_marker(&mut p, B);
        assert_eq!(p.undo(10).unwrap(), 2); // 2回分しかない
        assert_eq!(marker(&p), Color::TRANSPARENT);
        assert_eq!(p.undo(1).unwrap_err().code(), "NOTHING_TO_UNDO");
    }

    #[test]
    fn new_edit_clears_redo() {
        let mut p = Project::new(2, 2, None).unwrap();
        draw_marker(&mut p, R);
        p.undo(1).unwrap();
        draw_marker(&mut p, B);
        assert_eq!(p.redo(1).unwrap_err().code(), "NOTHING_TO_REDO");
    }

    #[test]
    fn history_limit_drops_oldest() {
        let mut p = Project::new(2, 2, None).unwrap();
        p.history.history_limit = 3;
        for i in 0..5 {
            draw_marker(&mut p, Color::rgb(i, 0, 0));
        }
        assert_eq!(p.history.undo.len(), 3);
        assert_eq!(p.undo(10).unwrap(), 3);
        // 最古2件は破棄済みなので (2,0,0) まで(= 3手目の実行前状態)しか戻れない
        assert_eq!(marker(&p), Color::rgb(1, 0, 0));
    }

    #[test]
    fn undo_restores_palette_and_active_layer() {
        let mut p = Project::new(2, 2, None).unwrap();
        let before = p.take_snapshot();
        p.palette_add("black", Color::rgb(0, 0, 0)).unwrap();
        p.add_layer("top", None).unwrap();
        p.record_history(before);
        assert_eq!(p.undo(1).unwrap(), 1);
        assert!(p.palette.is_empty());
        assert_eq!(p.layers.len(), 1);
        assert_eq!(p.active_layer_ref().name, "background");
    }

    #[test]
    fn single_pixel_edit_stores_sparse_delta() {
        let mut p = Project::new(2, 2, None).unwrap();
        draw_marker(&mut p, R);
        let LayerChange::Modified { pixels: Some(PixelDelta::Sparse { edits }), attrs, .. } =
            last_layer_change(&p)
        else {
            panic!("expected sparse pixel delta");
        };
        assert!(attrs.is_none());
        assert_eq!(
            edits,
            &vec![PixelEdit { index: 0, before: Color::TRANSPARENT, after: R }]
        );
    }

    #[test]
    fn high_change_ratio_falls_back_to_dense() {
        let mut p = Project::new(2, 2, None).unwrap();
        let before = p.take_snapshot();
        // 4ピクセル中3変更 → 疎表現(12B×3)より全置換(8B×4)側の閾値を超える
        for i in 0..3 {
            p.active_layer_mut().pixels[i] = R;
        }
        p.record_history(before);
        assert!(matches!(
            last_layer_change(&p),
            LayerChange::Modified { pixels: Some(PixelDelta::Dense { .. }), .. }
        ));
        p.undo(1).unwrap();
        assert_eq!(p.active_layer_ref().pixels, vec![Color::TRANSPARENT; 4]);
        p.redo(1).unwrap();
        assert_eq!(p.active_layer_ref().pixels[2], R);
    }

    #[test]
    fn no_op_edit_records_empty_entry() {
        let mut p = Project::new(2, 2, None).unwrap();
        let before = p.take_snapshot();
        p.record_history(before); // 変更なしでも1ステップとして数える(従来動作と同じ)
        assert_eq!(p.history.undo.len(), 1);
        assert_eq!(p.undo(1).unwrap(), 1);
        assert_eq!(marker(&p), Color::TRANSPARENT);
    }

    #[test]
    fn layer_remove_undo_restores_position() {
        let mut p = Project::new(2, 2, None).unwrap();
        let before = p.take_snapshot();
        p.add_layer("mid", None).unwrap();
        p.add_layer("top", None).unwrap();
        p.record_history(before);
        let before = p.take_snapshot();
        p.remove_layer("mid").unwrap();
        p.record_history(before);
        assert_eq!(p.layers.len(), 2);
        p.undo(1).unwrap();
        let names: Vec<&str> = p.layers.iter().map(|l| l.name.as_str()).collect();
        assert_eq!(names, ["background", "mid", "top"]);
        p.redo(1).unwrap();
        let names: Vec<&str> = p.layers.iter().map(|l| l.name.as_str()).collect();
        assert_eq!(names, ["background", "top"]);
    }

    #[test]
    fn merge_undo_restores_source_layer_and_pixels() {
        let mut p = Project::new(2, 2, None).unwrap();
        let before = p.take_snapshot();
        p.add_layer("top", None).unwrap();
        p.record_history(before);
        let before = p.take_snapshot();
        p.layers[1].pixels[0] = R;
        p.record_history(before);
        let before = p.take_snapshot();
        p.merge_layer("top", "background").unwrap();
        p.record_history(before);
        assert_eq!(p.layers.len(), 1);
        assert_eq!(p.layers[0].pixels[0], R);
        p.undo(1).unwrap();
        assert_eq!(p.layers.len(), 2);
        assert_eq!(p.layers[0].pixels[0], Color::TRANSPARENT);
        assert_eq!(p.layers[1].pixels[0], R);
        assert_eq!(p.active_layer_ref().name, "top");
    }

    #[test]
    fn attr_only_change_diffs_attrs() {
        let mut p = Project::new(2, 2, None).unwrap();
        let before = p.take_snapshot();
        p.set_layer_visible("background", false).unwrap();
        p.record_history(before);
        let LayerChange::Modified { attrs: Some(_), pixels: None, .. } = last_layer_change(&p)
        else {
            panic!("expected attrs-only change");
        };
        p.undo(1).unwrap();
        assert!(p.layers[0].visible);
    }

    #[test]
    fn reorder_falls_back_to_replace() {
        let mut p = Project::new(2, 2, None).unwrap();
        let before = p.take_snapshot();
        p.add_layer("top", None).unwrap();
        p.record_history(before);
        // 現行コマンドにはないレイヤー並べ替えを直接シミュレートする
        let before = p.take_snapshot();
        p.layers.swap(0, 1);
        p.record_history(before);
        assert!(matches!(last_layers_delta(&p), LayersDelta::Replace { .. }));
        p.undo(1).unwrap();
        assert_eq!(p.layers[0].name, "background");
        p.redo(1).unwrap();
        assert_eq!(p.layers[0].name, "top");
    }

    #[test]
    fn corrupt_entry_fails_without_side_effects() {
        let mut p = Project::new(2, 2, None).unwrap();
        draw_marker(&mut p, R);
        // 存在しないレイヤー id を指す破損エントリを注入
        p.history.undo.push(HistoryEntry {
            frames: FramesDelta::Patch {
                changes: vec![FrameChange::Modified {
                    id: 0,
                    duration_ms: None,
                    active_layer: None,
                    layers: Some(LayersDelta::Patch {
                        changes: vec![LayerChange::Modified { id: 99, attrs: None, pixels: None }],
                    }),
                }],
            },
            active_frame: None,
            palette: None,
        });
        let err = p.undo(1).unwrap_err();
        assert_eq!(err.code(), "INVALID_FORMAT");
        // 状態は無変更のまま、エントリも失われない
        assert_eq!(marker(&p), R);
        assert_eq!(p.history.undo.len(), 2);
    }

    #[test]
    fn checkpoint_save_restore_and_undo_of_restore() {
        let mut p = Project::new(2, 2, None).unwrap();
        draw_marker(&mut p, R);
        p.checkpoint_save("cp").unwrap();
        draw_marker(&mut p, B);
        p.checkpoint_restore("cp").unwrap();
        assert_eq!(marker(&p), R);
        // restore 自体を undo できる
        p.undo(1).unwrap();
        assert_eq!(marker(&p), B);
        assert_eq!(
            p.checkpoint_restore("nope").unwrap_err().code(),
            "UNKNOWN_CHECKPOINT"
        );
    }

    #[test]
    fn checkpoints_not_consumed_by_restore() {
        let mut p = Project::new(2, 2, None).unwrap();
        p.checkpoint_save("cp").unwrap();
        draw_marker(&mut p, R);
        p.checkpoint_restore("cp").unwrap();
        draw_marker(&mut p, B);
        p.checkpoint_restore("cp").unwrap(); // 2回目も使える
        assert_eq!(marker(&p), Color::TRANSPARENT);
    }

    #[test]
    fn frame_add_and_remove_undo_redo() {
        let mut p = Project::new(2, 2, None).unwrap();
        draw_marker(&mut p, R);
        let before = p.take_snapshot();
        p.frame_add(None, None, None).unwrap();
        p.record_history(before);
        draw_marker(&mut p, B);
        assert_eq!(p.frames.len(), 2);
        // フレーム2の描画 → フレーム追加 の順に戻る
        p.undo(2).unwrap();
        assert_eq!(p.frames.len(), 1);
        assert_eq!(p.active_frame_index(), 0);
        assert_eq!(marker(&p), R);
        // redo で追加と描画が復元される
        p.redo(2).unwrap();
        assert_eq!(p.frames.len(), 2);
        assert_eq!(p.active_frame_index(), 1);
        assert_eq!(marker(&p), B);
        // 追加系の差分は FrameChange::Added になっている
        let entry = &p.history.undo[p.history.undo.len() - 2];
        let FramesDelta::Patch { changes } = &entry.frames else {
            panic!("expected frames patch");
        };
        assert!(matches!(changes[0], FrameChange::Added { index: 1, .. }));
    }

    #[test]
    fn frame_remove_undo_restores_pixels() {
        let mut p = Project::new(2, 2, None).unwrap();
        draw_marker(&mut p, R);
        let before = p.take_snapshot();
        p.frame_add(None, Some(0), None).unwrap();
        p.record_history(before);
        let before = p.take_snapshot();
        p.frame_remove(0).unwrap();
        p.record_history(before);
        assert_eq!(p.frames.len(), 1);
        p.undo(1).unwrap();
        assert_eq!(p.frames.len(), 2);
        assert_eq!(p.frames[0].layers[0].pixels[0], R);
    }

    #[test]
    fn frame_move_falls_back_to_replace_and_undoes() {
        let mut p = Project::new(2, 2, None).unwrap();
        draw_marker(&mut p, R); // frame 0 に印
        let before = p.take_snapshot();
        p.frame_add(None, None, None).unwrap();
        p.record_history(before);
        let before = p.take_snapshot();
        p.frame_move(0, 1).unwrap();
        p.record_history(before);
        assert!(matches!(
            p.history.undo.last().unwrap().frames,
            FramesDelta::Replace { .. }
        ));
        assert_eq!(p.frames[1].layers[0].pixels[0], R);
        p.undo(1).unwrap();
        assert_eq!(p.frames[0].layers[0].pixels[0], R);
        p.redo(1).unwrap();
        assert_eq!(p.frames[1].layers[0].pixels[0], R);
    }

    #[test]
    fn frame_duration_and_select_diff_as_modified() {
        let mut p = Project::new(2, 2, None).unwrap();
        let before = p.take_snapshot();
        p.frame_set_duration(None, 250).unwrap();
        p.record_history(before);
        let FramesDelta::Patch { changes } = &p.history.undo.last().unwrap().frames else {
            panic!("expected frames patch");
        };
        assert!(matches!(
            changes[0],
            FrameChange::Modified {
                duration_ms: Some(FieldChange { before: 100, after: 250 }),
                active_layer: None,
                layers: None,
                ..
            }
        ));
        p.undo(1).unwrap();
        assert_eq!(p.duration_ms, 100);
        // frame select は active_frame の FieldChange として記録される
        let before = p.take_snapshot();
        p.frame_add(None, None, None).unwrap();
        p.record_history(before);
        let before = p.take_snapshot();
        p.frame_select(0).unwrap();
        p.record_history(before);
        let entry = p.history.undo.last().unwrap();
        assert!(matches!(entry.frames, FramesDelta::Patch { ref changes } if changes.is_empty()));
        assert_eq!(
            entry.active_frame,
            Some(FieldChange { before: 1, after: 0 })
        );
        p.undo(1).unwrap();
        assert_eq!(p.active_frame_index(), 1);
    }

    #[test]
    fn checkpoint_restores_all_frames() {
        let mut p = Project::new(2, 2, None).unwrap();
        draw_marker(&mut p, R);
        p.frame_add(None, None, None).unwrap();
        p.checkpoint_save("cp").unwrap();
        p.frame_remove(0).unwrap();
        draw_marker(&mut p, B);
        p.checkpoint_restore("cp").unwrap();
        assert_eq!(p.frames.len(), 2);
        assert_eq!(p.frames[0].layers[0].pixels[0], R);
        assert_eq!(p.active_frame_index(), 1);
        assert_eq!(marker(&p), Color::TRANSPARENT);
    }

    #[test]
    fn history_survives_file_roundtrip() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("c.paint");
        let mut p = Project::new(2, 2, None).unwrap();
        draw_marker(&mut p, R);
        p.checkpoint_save("cp").unwrap();
        p.save(&path).unwrap();
        // 別プロセス相当: 読み直して undo / checkpoint が機能する
        let mut p2 = Project::load(&path).unwrap();
        assert_eq!(marker(&p2), R);
        assert_eq!(p2.undo(1).unwrap(), 1);
        assert_eq!(marker(&p2), Color::TRANSPARENT);
        assert!(p2.checkpoint("cp").is_ok());
        p2.save(&path).unwrap();
        let mut p3 = Project::load(&path).unwrap();
        assert_eq!(p3.redo(1).unwrap(), 1);
        assert_eq!(marker(&p3), R);
    }

    #[test]
    fn entry_json_roundtrip_covers_all_variants() {
        let mut p = Project::new(2, 2, None).unwrap();
        let before = p.take_snapshot();
        p.add_layer("top", None).unwrap();
        p.layers[0].pixels[0] = R; // sparse
        for i in 0..4 {
            p.layers[1].pixels[i] = B; // dense
        }
        p.palette_add("blue", B).unwrap();
        p.record_history(before);
        let entry = p.history.undo.last().unwrap();
        let json = serde_json::to_string(entry).unwrap();
        let restored: HistoryEntry = serde_json::from_str(&json).unwrap();
        assert_eq!(&restored, entry);
    }
}
