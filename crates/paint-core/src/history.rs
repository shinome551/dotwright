//! undo/redo履歴とcheckpoint。
//!
//! * `delta` — 可逆差分(HistoryEntry)の型定義と差分計算
//! * `apply` — 差分の適用と Project の undo / redo / checkpoint 操作
//!
//! undo/redo は操作ごとの差分を保持し、checkpoint は名前でランダムアクセスされる
//! 完全スナップショット(Snapshot)を保持する。

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::frame::{Frame, FrameId};
use crate::palette::PaletteEntry;

mod apply;
mod delta;
#[cfg(test)]
mod tests;

pub use delta::{
    DepthDelta, FieldChange, FrameChange, FramesDelta, HistoryEntry, LayerAttrs, LayerChange,
    LayersDelta, PixelDelta, PixelEdit,
};

pub const DEFAULT_HISTORY_LIMIT: usize = 50;

/// checkpoint 用の完全スナップショット。
/// 名前でランダムアクセスされ、undo 履歴の切り詰めと独立に復元できる必要が
/// あるため、undo/redo と違い差分化しない。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Snapshot {
    #[serde(with = "crate::shared::frames_codec")]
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
