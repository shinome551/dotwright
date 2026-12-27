//! 差分(HistoryEntry)の適用と、Projectのundo / redo / checkpoint操作。

use crate::canvas::{Layer, LayerId};
use crate::color::Color;
use crate::depth::DepthBuffer;
use crate::error::{PaintError, Result};
use crate::frame::{Frame, FrameId};
use crate::project::Project;
use crate::shared;

use super::{
    DepthDelta, FieldChange, FrameChange, FramesDelta, HistoryEntry, LayerChange, LayersDelta,
    PixelDelta, Snapshot,
};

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
        self.sync_shared();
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
        self.sync_shared();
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
        shared::hydrate(&mut self.frames)?;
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
                let pos =
                    self.frames.iter().position(|f| f.id == id).ok_or_else(|| {
                        corrupt(format!("frame id {id} to remove does not exist"))
                    })?;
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
        // 共有レイヤーの変更は1フレーム分だけ記録されているので、ほかのフレームの古い写しを先に外す
        for change in changes {
            for (frame, layer) in shared_changes(change, dir) {
                shared::strip_others(&mut self.frames, frame, layer);
            }
        }
        for change in changes {
            let FrameChange::Modified {
                id,
                duration_ms,
                active_layer,
                layers,
            } = change
            else {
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
            let Some(entry) = self.history.undo.pop() else {
                break;
            };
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
            let Some(entry) = self.history.redo.pop() else {
                break;
            };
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
        self.sync_shared();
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

/// `change` を適用したフレームだけが新しい内容になりうるレイヤー。共有でない id も含む。
fn shared_changes(change: &FrameChange, dir: Dir) -> Vec<(FrameId, LayerId)> {
    let full = |layers: &[Layer]| -> Vec<LayerId> {
        (layers.iter().filter(|l| l.shared && !l.is_placeholder()))
            .map(|l| l.id)
            .collect()
    };
    let (frame, layers) = match change {
        FrameChange::Modified {
            id,
            layers: Some(LayersDelta::Patch { changes }),
            ..
        } => {
            let modified = changes.iter().filter_map(|c| match c {
                LayerChange::Modified { id, .. } => Some(*id),
                _ => None,
            });
            (*id, modified.collect())
        }
        FrameChange::Modified {
            id,
            layers: Some(LayersDelta::Replace { before, after }),
            ..
        } => match dir {
            Dir::Undo => (*id, full(before)),
            Dir::Redo => (*id, full(after)),
        },
        _ => return Vec::new(),
    };
    layers.into_iter().map(|l| (frame, l)).collect()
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
        let LayerChange::Modified {
            id,
            attrs,
            pixels,
            depth,
        } = change
        else {
            continue;
        };
        let layer = layers
            .iter_mut()
            .find(|l| l.id == *id)
            .ok_or_else(|| corrupt(format!("modified layer id {id} does not exist")))?;
        if let Some(change) = attrs {
            pick(dir, change).apply(layer);
        }
        if let Some(delta) = pixels {
            apply_pixels(&mut layer.pixels, delta, dir)?;
        }
        match depth {
            None => {}
            Some(DepthDelta::Presence(change)) => layer.depth = pick(dir, change).clone(),
            Some(DepthDelta::Cells(delta)) => {
                let current = layer
                    .depth
                    .as_ref()
                    .ok_or_else(|| corrupt(format!("layer id {id} has no depth buffer")))?;
                let mut cells = current.to_cells();
                apply_pixels(&mut cells, delta, dir)?;
                layer.depth = Some(DepthBuffer::from_cells(&cells));
            }
        }
    }
    Ok(())
}

fn apply_pixels(pixels: &mut Vec<Color>, delta: &PixelDelta, dir: Dir) -> Result<()> {
    match delta {
        PixelDelta::Sparse { edits } => {
            for edit in edits {
                let i = edit.index as usize;
                if i >= pixels.len() {
                    return Err(corrupt(format!(
                        "pixel index {i} exceeds buffer length {}",
                        pixels.len()
                    )));
                }
                pixels[i] = match dir {
                    Dir::Undo => edit.before,
                    Dir::Redo => edit.after,
                };
            }
        }
        PixelDelta::Dense { before, after } => {
            let src = match dir {
                Dir::Undo => before,
                Dir::Redo => after,
            };
            if src.len() != pixels.len() {
                return Err(corrupt(format!(
                    "dense buffer length {} does not match layer length {}",
                    src.len(),
                    pixels.len()
                )));
            }
            *pixels = src.clone();
        }
    }
    Ok(())
}
