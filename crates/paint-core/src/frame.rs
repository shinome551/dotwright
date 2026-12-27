use serde::{Deserialize, Serialize};

use crate::canvas::{Layer, LayerId};
use crate::color::Color;
use crate::error::{PaintError, Result};
use crate::project::Project;

pub type FrameId = u32;

/// アニメーションフレームの既定表示時間(ミリ秒)。
pub const DEFAULT_FRAME_DURATION_MS: u32 = 100;

pub(crate) fn default_duration_ms() -> u32 {
    DEFAULT_FRAME_DURATION_MS
}

/// アニメーションの1フレーム。フレームごとに独立したレイヤースタックを持つ(共有レイヤーだけは全フレームで同じ)。
/// パレット・named region・履歴はプロジェクト全体で共有する。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Frame {
    /// 連番u32。並べ替えに影響されない参照用(履歴の対応付けに使う)。
    pub id: FrameId,
    /// アニメーション再生時の表示時間(ミリ秒)。
    #[serde(default = "default_duration_ms")]
    pub duration_ms: u32,
    pub active_layer: LayerId,
    pub layers: Vec<Layer>,
}

impl Frame {
    /// `background` レイヤー1枚を持つフレームを作る。
    pub fn new(id: FrameId, width: u32, height: u32, background: Option<Color>) -> Frame {
        Frame {
            id,
            duration_ms: DEFAULT_FRAME_DURATION_MS,
            active_layer: 0,
            layers: vec![Layer::filled(
                0,
                "background",
                width,
                height,
                background.unwrap_or(Color::TRANSPARENT),
            )],
        }
    }
}

impl Frame {
    /// レイヤーを取り除く。アクティブだった場合は直下(なければ最下層)へ切替える。
    /// 最後の1枚でないことは呼び出し側で確かめる。
    pub(crate) fn take_layer(&mut self, index: usize) {
        let removed = self.layers.remove(index);
        if self.active_layer == removed.id {
            self.active_layer = self.layers[index.saturating_sub(1)].id;
        }
    }
}

/// `frame list` 1件分の情報。
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct FrameInfo {
    pub index: usize,
    pub duration_ms: u32,
    pub active: bool,
    pub layer_count: usize,
}

/// フレーム操作(frame add / select / list / remove / move / duration)
impl Project {
    fn check_frame_index(&self, index: usize) -> Result<usize> {
        if index >= self.frames.len() {
            return Err(PaintError::invalid_argument(format!(
                "frame index {index} does not exist (frame count {})",
                self.frames.len()
            )));
        }
        Ok(index)
    }

    pub fn active_frame_index(&self) -> usize {
        self.frames
            .iter()
            .position(|f| f.id == self.active_frame)
            .expect("active frame must exist")
    }

    pub fn next_frame_id(&self) -> FrameId {
        self.frames
            .iter()
            .map(|f| f.id.saturating_add(1))
            .max()
            .unwrap_or(0)
    }

    /// フレームを追加してアクティブにし、挿入位置の index を返す。
    ///
    /// * `index` 省略時は末尾に追加。
    /// * `copy_from` 指定時はそのフレームの完全な複製(ピクセル込み)。
    ///   省略時はアクティブフレームと同じレイヤー構造(名前・表示状態・メタデータ)で
    ///   全レイヤー透明のフレームを作る。共有レイヤーは絵もそのまま現れる。
    /// * `duration_ms` 省略時は複製元(または アクティブフレーム)の値を引き継ぐ。
    pub fn frame_add(
        &mut self,
        index: Option<usize>,
        copy_from: Option<usize>,
        duration_ms: Option<u32>,
    ) -> Result<usize> {
        let index = index.unwrap_or(self.frames.len());
        if index > self.frames.len() {
            return Err(PaintError::invalid_argument(format!(
                "frame index {index} exceeds frame count {}",
                self.frames.len()
            )));
        }
        self.sync_shared();
        let source = match copy_from {
            Some(i) => &self.frames[self.check_frame_index(i)?],
            None => self.active_frame_ref(),
        };
        let mut frame = source.clone();
        if copy_from.is_none() {
            for layer in frame.layers.iter_mut().filter(|l| !l.shared) {
                layer.pixels.fill(Color::TRANSPARENT);
                if let Some(depth) = &mut layer.depth {
                    depth.0.fill(crate::depth::EMPTY);
                }
            }
        }
        if let Some(ms) = duration_ms {
            frame.duration_ms = validate_duration(ms)?;
        }
        frame.id = self.next_frame_id();
        self.active_frame = frame.id;
        self.frames.insert(index, frame);
        Ok(index)
    }

    pub fn frame_select(&mut self, index: usize) -> Result<()> {
        let index = self.check_frame_index(index)?;
        self.sync_shared();
        self.active_frame = self.frames[index].id;
        Ok(())
    }

    /// フレーム削除。最後の1枚は削除不可。
    /// アクティブフレームを消した場合は直前(なければ先頭)へ切替える。
    pub fn frame_remove(&mut self, index: usize) -> Result<()> {
        let index = self.check_frame_index(index)?;
        if self.frames.len() == 1 {
            return Err(PaintError::invalid_argument(
                "cannot remove the last remaining frame",
            ));
        }
        self.sync_shared();
        let removed = self.frames.remove(index);
        if self.active_frame == removed.id {
            self.active_frame = self.frames[index.saturating_sub(1)].id;
        }
        Ok(())
    }

    /// フレームを `index` から `to` へ並べ替える(他のフレームは詰める)。
    pub fn frame_move(&mut self, index: usize, to: usize) -> Result<()> {
        let index = self.check_frame_index(index)?;
        let to = self.check_frame_index(to)?;
        let frame = self.frames.remove(index);
        self.frames.insert(to, frame);
        Ok(())
    }

    /// 表示時間の変更。`index` 省略時はアクティブフレーム。
    pub fn frame_set_duration(&mut self, index: Option<usize>, ms: u32) -> Result<()> {
        let index = match index {
            Some(i) => self.check_frame_index(i)?,
            None => self.active_frame_index(),
        };
        self.frames[index].duration_ms = validate_duration(ms)?;
        Ok(())
    }

    pub fn frame_list(&self) -> Vec<FrameInfo> {
        self.frames
            .iter()
            .enumerate()
            .map(|(index, f)| FrameInfo {
                index,
                duration_ms: f.duration_ms,
                active: f.id == self.active_frame,
                layer_count: f.layers.len(),
            })
            .collect()
    }
}

fn validate_duration(ms: u32) -> Result<u32> {
    // APNG の fcTL delay は u16 秒分数(ms/1000)で表現するため上限を揃える
    if ms == 0 || ms > u16::MAX as u32 {
        return Err(PaintError::invalid_argument(format!(
            "duration must be within 1..={} ms, got {ms}",
            u16::MAX
        )));
    }
    Ok(ms)
}

#[cfg(test)]
mod tests {
    use super::*;

    const R: Color = Color::rgb(255, 0, 0);

    fn project() -> Project {
        Project::new(2, 2, None).unwrap()
    }

    #[test]
    fn blank_frame_has_no_depth_left() {
        use crate::depth::DepthBuffer;
        let mut p = project();
        let mut drawn = DepthBuffer::new(4);
        drawn.0[0] = 5.0;
        p.layers[0].depth = Some(drawn.clone());
        p.frame_add(None, None, None).unwrap();
        // 深度付きのまま、何も描かれていない状態になる
        assert_eq!(p.layers[0].depth, Some(DepthBuffer::new(4)));
        // 複製は深度ごと写す
        p.frame_add(None, Some(0), None).unwrap();
        assert_eq!(p.layers[0].depth, Some(drawn));
    }

    #[test]
    fn frame_add_clones_structure_without_pixels() {
        let mut p = project();
        p.add_layer("character", None).unwrap();
        p.active_layer_mut().pixels[0] = R;
        p.describe_layer("character", Some("body"), None).unwrap();
        let index = p.frame_add(None, None, None).unwrap();
        assert_eq!(index, 1);
        assert_eq!(p.active_frame_index(), 1);
        // レイヤー構造・メタデータは引き継ぎ、ピクセルは透明
        assert_eq!(p.layers.len(), 2);
        assert_eq!(p.layers[1].name, "character");
        assert_eq!(p.layers[1].semantic_tag.as_deref(), Some("body"));
        assert_eq!(p.layers[1].pixels[0], Color::TRANSPARENT);
        // 元フレームは無傷
        assert_eq!(p.frames[0].layers[1].pixels[0], R);
    }

    #[test]
    fn frame_add_copy_from_duplicates_pixels() {
        let mut p = project();
        p.active_layer_mut().pixels[0] = R;
        p.frame_set_duration(None, 250).unwrap();
        p.frame_add(None, Some(0), None).unwrap();
        assert_eq!(p.layers[0].pixels[0], R);
        assert_eq!(p.frames[1].duration_ms, 250); // duration も引き継ぐ
        p.frame_add(None, Some(0), Some(80)).unwrap();
        assert_eq!(p.frames[2].duration_ms, 80);
    }

    #[test]
    fn frame_add_at_index_and_bounds() {
        let mut p = project();
        p.frame_add(None, None, None).unwrap();
        let index = p.frame_add(Some(0), None, None).unwrap();
        assert_eq!(index, 0);
        assert_eq!(p.frames.len(), 3);
        assert_eq!(p.active_frame_index(), 0);
        assert_eq!(
            p.frame_add(Some(9), None, None).unwrap_err().code(),
            "INVALID_ARGUMENT"
        );
        assert_eq!(
            p.frame_add(None, Some(9), None).unwrap_err().code(),
            "INVALID_ARGUMENT"
        );
    }

    #[test]
    fn frame_ids_are_unique_after_remove_and_add() {
        let mut p = project();
        p.frame_add(None, None, None).unwrap(); // id 1
        p.frame_remove(0).unwrap(); // id 0 を削除
        let index = p.frame_add(None, None, None).unwrap();
        assert_eq!(p.frames[index].id, 2); // 最大+1 で払い出し
        let ids: Vec<_> = p.frames.iter().map(|f| f.id).collect();
        assert_eq!(ids, vec![1, 2]);
    }

    #[test]
    fn frame_select_and_draw_targets_frame() {
        let mut p = project();
        p.frame_add(None, None, None).unwrap();
        p.active_layer_mut().pixels[0] = R;
        p.frame_select(0).unwrap();
        assert_eq!(p.layers[0].pixels[0], Color::TRANSPARENT);
        p.frame_select(1).unwrap();
        assert_eq!(p.layers[0].pixels[0], R);
        assert_eq!(p.frame_select(5).unwrap_err().code(), "INVALID_ARGUMENT");
    }

    #[test]
    fn frame_remove_rules() {
        let mut p = project();
        assert_eq!(p.frame_remove(0).unwrap_err().code(), "INVALID_ARGUMENT");
        p.frame_add(None, None, None).unwrap();
        p.frame_add(None, None, None).unwrap();
        assert_eq!(p.active_frame_index(), 2);
        p.frame_remove(2).unwrap(); // アクティブを削除 → 直前へ
        assert_eq!(p.active_frame_index(), 1);
        p.frame_remove(0).unwrap(); // 先頭(非アクティブ)を削除
        assert_eq!(p.frames.len(), 1);
        assert_eq!(p.active_frame_index(), 0);
    }

    #[test]
    fn frame_remove_active_head_switches_to_new_head() {
        let mut p = project();
        p.frame_add(None, None, None).unwrap();
        p.frame_select(0).unwrap();
        p.frame_remove(0).unwrap();
        assert_eq!(p.active_frame_index(), 0);
        assert_eq!(p.frames.len(), 1);
    }

    #[test]
    fn frame_move_reorders_and_keeps_active() {
        let mut p = project();
        p.active_layer_mut().pixels[0] = R; // frame 0 に印
        p.frame_add(None, None, None).unwrap();
        p.frame_add(None, None, None).unwrap();
        p.frame_select(0).unwrap();
        p.frame_move(0, 2).unwrap();
        // アクティブは id 追従で移動先 index 2 のまま
        assert_eq!(p.active_frame_index(), 2);
        assert_eq!(p.layers[0].pixels[0], R);
        assert_eq!(p.frame_move(0, 9).unwrap_err().code(), "INVALID_ARGUMENT");
    }

    #[test]
    fn frame_duration_bounds() {
        let mut p = project();
        p.frame_set_duration(None, 500).unwrap();
        assert_eq!(p.frames[0].duration_ms, 500);
        assert_eq!(
            p.frame_set_duration(None, 0).unwrap_err().code(),
            "INVALID_ARGUMENT"
        );
        assert_eq!(
            p.frame_set_duration(None, 70_000).unwrap_err().code(),
            "INVALID_ARGUMENT"
        );
        assert_eq!(
            p.frame_set_duration(Some(9), 100).unwrap_err().code(),
            "INVALID_ARGUMENT"
        );
    }

    #[test]
    fn frame_list_reports_indices() {
        let mut p = project();
        p.add_layer("top", None).unwrap();
        p.frame_add(None, None, Some(200)).unwrap();
        let list = p.frame_list();
        assert_eq!(list.len(), 2);
        assert_eq!(list[0].index, 0);
        assert!(!list[0].active);
        assert_eq!(list[0].layer_count, 2);
        assert_eq!(list[1].duration_ms, 200);
        assert!(list[1].active);
    }
}
