use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::canvas::{Layer, LayerId};
use crate::error::{PaintError, Result};
use crate::palette::PaletteEntry;
use crate::project::Project;

pub const DEFAULT_HISTORY_LIMIT: usize = 50;

/// 復元対象となる編集状態の完全スナップショット。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Snapshot {
    pub layers: Vec<Layer>,
    pub active_layer: LayerId,
    pub palette: Vec<PaletteEntry>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct History {
    #[serde(rename = "limit")]
    pub history_limit: usize,
    pub undo: Vec<Snapshot>,
    pub redo: Vec<Snapshot>,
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
    /// 変更系操作の実行前に呼ぶ: 現在状態を undo へ積み、redo をクリアする。
    /// 上限超過時は最古のスナップショットを破棄する。
    pub fn push(&mut self, snapshot: Snapshot) {
        self.undo.push(snapshot);
        self.redo.clear();
        if self.undo.len() > self.history_limit {
            let overflow = self.undo.len() - self.history_limit;
            self.undo.drain(..overflow);
        }
    }
}

/// 履歴操作(undo / redo / checkpoint)
impl Project {
    /// 現在の編集状態のスナップショットを作る。
    pub fn take_snapshot(&self) -> Snapshot {
        Snapshot {
            layers: self.layers.clone(),
            active_layer: self.active_layer,
            palette: self.palette.clone(),
        }
    }

    /// 変更系操作の直前に呼ぶフック。undo へ積み redo をクリアする。
    pub fn push_history(&mut self) {
        let snap = self.take_snapshot();
        self.history.push(snap);
    }

    fn apply_snapshot(&mut self, snap: Snapshot) {
        self.layers = snap.layers;
        self.active_layer = snap.active_layer;
        self.palette = snap.palette;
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
            let Some(snap) = self.history.undo.pop() else { break };
            let current = self.take_snapshot();
            self.history.redo.push(current);
            self.apply_snapshot(snap);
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
            let Some(snap) = self.history.redo.pop() else { break };
            let current = self.take_snapshot();
            self.history.undo.push(current);
            self.apply_snapshot(snap);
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
        self.push_history();
        self.apply_snapshot(snap);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::color::Color;

    const R: Color = Color::rgb(255, 0, 0);
    const B: Color = Color::rgb(0, 0, 255);

    fn draw_marker(p: &mut Project, color: Color) {
        p.push_history();
        p.active_layer_mut().pixels[0] = color;
    }

    fn marker(p: &Project) -> Color {
        p.active_layer_ref().pixels[0]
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
        p.push_history();
        p.palette_add("black", Color::rgb(0, 0, 0)).unwrap();
        p.add_layer("top", None).unwrap();
        assert_eq!(p.undo(1).unwrap(), 1);
        assert!(p.palette.is_empty());
        assert_eq!(p.layers.len(), 1);
        assert_eq!(p.active_layer_ref().name, "background");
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
}
