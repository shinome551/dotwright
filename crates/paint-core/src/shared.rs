//! 全フレームで共有するレイヤー。
//!
//! 共有レイヤーは全フレームに同じ id・同じ内容で存在する。読み出す側(合成・マスク・シート出力など)が
//! 通常のレイヤーと同じように扱えるよう、メモリ上では各フレームが実体を持ち、アクティブフレームでの
//! 変更を `sync_shared` でほかのフレームへ写す。
//!
//! ファイルと undo 履歴では、実体を1フレーム分だけ残し、ほかは画素の無い「身代わり」に置き換える。

use std::borrow::Cow;

use serde::{Deserialize, Deserializer, Serialize, Serializer};

use crate::canvas::{Layer, LayerId};
use crate::error::{PaintError, Result};
use crate::frame::{Frame, FrameId};
use crate::project::Project;

impl Layer {
    /// 共有レイヤー `id` の身代わり。実体はほかのフレームにある。
    fn placeholder(id: LayerId) -> Layer {
        Layer {
            shared: true,
            ..Layer::new(id, "", 0, 0)
        }
    }

    /// 身代わりか。キャンバスは1画素以上なので、実体の画素列が空になることはない。
    pub(crate) fn is_placeholder(&self) -> bool {
        self.shared && self.pixels.is_empty()
    }
}

/// `frame` が共有レイヤー `id` を持つか。
fn shares(frame: &Frame, id: LayerId) -> bool {
    frame.layers.iter().any(|l| l.shared && l.id == id)
}

fn shared_ids(frames: &[Frame]) -> Vec<LayerId> {
    let mut ids: Vec<LayerId> = (frames.iter().flat_map(|f| &f.layers))
        .filter(|l| l.shared)
        .map(|l| l.id)
        .collect();
    ids.sort_unstable();
    ids.dedup();
    ids
}

/// 共有レイヤーの実体を `keeper` が選んだフレームにだけ残した写し。
fn strip(frames: &[Frame], keeper: impl Fn(LayerId) -> Option<FrameId>) -> Vec<Frame> {
    let strip_layer = |frame: &Frame, l: &Layer| {
        if l.shared && keeper(l.id) != Some(frame.id) {
            Layer::placeholder(l.id)
        } else {
            l.clone()
        }
    };
    (frames.iter())
        .map(|f| Frame {
            id: f.id,
            duration_ms: f.duration_ms,
            active_layer: f.active_layer,
            layers: f.layers.iter().map(|l| strip_layer(f, l)).collect(),
        })
        .collect()
}

/// 差分を取る前後のフレーム列から、重複する共有レイヤーの実体を除く。
///
/// 前後の両方で共有しているフレームがあれば、両側ともそのフレームに実体を残す。
/// 変更がそのフレーム1つの差分として表れ、フレーム数だけ重複しない。
pub(crate) fn strip_pair<'a>(
    before: &'a [Frame],
    after: &'a [Frame],
) -> (Cow<'a, [Frame]>, Cow<'a, [Frame]>) {
    if shared_ids(before).is_empty() && shared_ids(after).is_empty() {
        return (Cow::Borrowed(before), Cow::Borrowed(after));
    }
    let keeper = |own: &'a [Frame], other: &'a [Frame]| {
        move |id: LayerId| {
            let both =
                |f: &&Frame| shares(f, id) && other.iter().any(|o| o.id == f.id && shares(o, id));
            // 前後で同じフレームを選ぶため、並び順ではなく id で決める
            (own.iter().filter(both).map(|f| f.id).min())
                .or_else(|| own.iter().find(|f| shares(f, id)).map(|f| f.id))
        }
    };
    (
        Cow::Owned(strip(before, keeper(before, after))),
        Cow::Owned(strip(after, keeper(after, before))),
    )
}

/// `frame` 以外のフレームの共有レイヤー `id` を身代わりにする(`frame` の側だけが新しい内容になるとき)。
pub(crate) fn strip_others(frames: &mut [Frame], frame: FrameId, id: LayerId) {
    for f in frames.iter_mut().filter(|f| f.id != frame) {
        for l in f.layers.iter_mut().filter(|l| l.shared && l.id == id) {
            *l = Layer::placeholder(id);
        }
    }
}

/// 身代わりを、同じ id の実体で埋める。実体がどこにも無ければエラー。
pub(crate) fn hydrate(frames: &mut [Frame]) -> Result<()> {
    for id in shared_ids(frames) {
        let is_target = |l: &&mut Layer| l.id == id && l.is_placeholder();
        let layers = || frames.iter().flat_map(|f| &f.layers);
        if !layers().any(|l| l.id == id && l.is_placeholder()) {
            continue;
        }
        let full = layers()
            .find(|l| l.shared && l.id == id && !l.is_placeholder())
            .cloned()
            .ok_or_else(|| {
                PaintError::invalid_format(format!("shared layer id {id} has no pixel data"))
            })?;
        for l in (frames.iter_mut().flat_map(|f| &mut f.layers)).filter(is_target) {
            *l = full.clone();
        }
    }
    Ok(())
}

/// 全フレームが同じ共有レイヤーを同じ内容で持つか。
pub(crate) fn validate(frames: &[Frame], ctx: &str) -> Result<()> {
    for id in shared_ids(frames) {
        let mut copies = (frames.iter()).map(|f| f.layers.iter().find(|l| l.shared && l.id == id));
        let first = copies.next().flatten();
        if first.is_none() || copies.any(|l| l != first) {
            return Err(PaintError::invalid_format(format!(
                "{ctx}: shared layer id {id} is not identical in all frames"
            )));
        }
    }
    Ok(())
}

/// フレーム列の保存形式。共有レイヤーの画素は最初のフレームにだけ書く。
pub(crate) mod frames_codec {
    use super::*;

    pub fn serialize<S: Serializer>(
        frames: &[Frame],
        s: S,
    ) -> std::result::Result<S::Ok, S::Error> {
        if shared_ids(frames).is_empty() {
            return frames.serialize(s);
        }
        let first = frames.first().map(|f| f.id);
        strip(frames, |_| first).serialize(s)
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(
        d: D,
    ) -> std::result::Result<Vec<Frame>, D::Error> {
        let mut frames = Vec::<Frame>::deserialize(d)?;
        hydrate(&mut frames).map_err(serde::de::Error::custom)?;
        Ok(frames)
    }
}

/// 全フレームで共有するレイヤーの操作(layer add --shared / share / unshare)
impl Project {
    /// アクティブフレームの共有レイヤーの内容を、ほかの全フレームへ写す。
    /// アクティブフレームを切り替える前と、履歴への記録・保存の前に呼ぶ。
    pub(crate) fn sync_shared(&mut self) {
        let active = self.active_frame_index();
        if self.frames.len() < 2 || !self.frames[active].layers.iter().any(|l| l.shared) {
            return;
        }
        let source = std::mem::take(&mut self.frames[active].layers);
        for s in source.iter().filter(|l| l.shared) {
            for l in self.frames.iter_mut().flat_map(|f| &mut f.layers) {
                if l.shared && l.id == s.id && l != s {
                    l.clone_from(s);
                }
            }
        }
        self.frames[active].layers = source;
    }

    /// どのフレームでも使われていないレイヤー id。
    fn next_shared_layer_id(&self) -> LayerId {
        (self.frames.iter().flat_map(|f| &f.layers))
            .map(|l| l.id.saturating_add(1))
            .max()
            .unwrap_or(0)
    }

    /// 透明な共有レイヤーを全フレームに追加し、アクティブフレームで選択する。挿入位置を返す。
    /// `index` 省略時は各フレームの最上層。レイヤー数が足りないフレームでは最上層に置く。
    pub fn add_shared_layer(&mut self, name: &str, index: Option<usize>) -> Result<usize> {
        self.check_new_layer(name, index)?;
        let taken = |f: &Frame| f.layers.iter().any(|l| l.name == name);
        if let Some(i) = self.frames.iter().position(taken) {
            return Err(PaintError::invalid_argument(format!(
                "frame {i} already has a layer named '{name}' (use layer share to share an existing layer)"
            )));
        }
        let mut layer = Layer::new(self.next_shared_layer_id(), name, self.width, self.height);
        layer.shared = true;
        self.active_layer = layer.id;
        for f in &mut self.frames {
            let at = index.unwrap_or(usize::MAX).min(f.layers.len());
            f.layers.insert(at, layer.clone());
        }
        self.layer_index_by_name(name)
    }

    /// アクティブフレームのレイヤーを、その内容のまま全フレームの共有にする。
    /// 同名のレイヤーは置き換え、無いフレームには同じ高さに挿入する。
    /// 違う絵が描かれていて置き換えられたフレームの index を返す。
    pub fn share_layer(&mut self, name: &str) -> Result<Vec<usize>> {
        let at = self.layer_index_by_name(name)?;
        if self.layers[at].shared {
            return Err(PaintError::invalid_argument(format!(
                "layer '{name}' is already shared"
            )));
        }
        let mut layer = self.layers[at].clone();
        // 通常のレイヤーの id はフレームごとの連番で、ほかのフレームの別のレイヤーと重なりうる
        layer.id = self.next_shared_layer_id();
        layer.shared = true;
        let mut replaced = Vec::new();
        for (i, f) in self.frames.iter_mut().enumerate() {
            let Some(old) = f.layers.iter_mut().find(|l| l.name == name) else {
                f.layers.insert(at.min(f.layers.len()), layer.clone());
                continue;
            };
            if old.pixels != layer.pixels && old.pixels.iter().any(|c| c.a > 0) {
                replaced.push(i);
            }
            if f.active_layer == old.id {
                f.active_layer = layer.id;
            }
            *old = layer.clone();
        }
        Ok(replaced)
    }

    /// 共有をやめ、今の内容を持つ通常のレイヤーを各フレームに残す。
    pub fn unshare_layer(&mut self, name: &str) -> Result<()> {
        let at = self.layer_index_by_name(name)?;
        if !self.layers[at].shared {
            return Err(PaintError::invalid_argument(format!(
                "layer '{name}' is not shared"
            )));
        }
        self.sync_shared();
        // 共有だった id のままだと、履歴の差分で共有レイヤーの変更と区別できない
        let id = self.next_shared_layer_id();
        for f in &mut self.frames {
            let l = (f.layers.iter_mut().find(|l| l.name == name))
                .expect("shared layer exists in every frame");
            if f.active_layer == l.id {
                f.active_layer = id;
            }
            l.id = id;
            l.shared = false;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::color::Color;
    use crate::depth::DepthBuffer;
    use crate::history::FramesDelta;

    const R: Color = Color::rgb(255, 0, 0);
    const G: Color = Color::rgb(0, 255, 0);

    fn edit(p: &mut Project, f: impl FnOnce(&mut Project)) {
        let before = p.take_snapshot();
        f(p);
        p.record_history(before);
    }

    /// 3フレームと、最下層の共有レイヤー `bg`。
    fn project() -> Project {
        let mut p = Project::new(2, 2, None).unwrap();
        p.frame_add(None, None, None).unwrap();
        p.frame_add(None, None, None).unwrap();
        p.add_shared_layer("bg", Some(0)).unwrap();
        p
    }

    fn colors(p: &Project) -> Vec<Color> {
        (p.frames.iter())
            .map(|f| f.layers.iter().find(|l| l.name == "bg").unwrap().pixels[0])
            .collect()
    }

    fn reload(p: &Project) -> Project {
        let q: Project = serde_json::from_str(&serde_json::to_string(p).unwrap()).unwrap();
        assert_eq!(&q, p);
        validate(&q.frames, "frames").unwrap();
        q
    }

    /// 全履歴を戻して進め、各段の状態が記録時と一致するか。
    fn check_history(p: &mut Project, states: &[Vec<Frame>]) {
        for want in states.iter().rev().skip(1) {
            p.undo(1).unwrap();
            assert_eq!(&p.frames, want);
            *p = reload(p);
        }
        for want in &states[1..] {
            p.redo(1).unwrap();
            assert_eq!(&p.frames, want);
            *p = reload(p);
        }
    }

    #[test]
    fn edits_reach_all_frames_and_are_stored_once() {
        let mut p = project();
        edit(&mut p, |p| p.active_layer_mut().pixels[0] = R);
        assert_eq!(colors(&p), [R, R, R]);
        let FramesDelta::Patch { changes } = &p.history.undo[0].frames else {
            panic!("expected patch");
        };
        assert_eq!(
            changes.len(),
            1,
            "the change is recorded for one frame only"
        );
        let json = serde_json::to_value(&p).unwrap();
        assert_ne!(json["frames"][0]["layers"][0]["name"], "");
        for i in 1..3 {
            assert_eq!(json["frames"][i]["layers"][0]["name"], "");
        }
        reload(&p);
        p.undo(1).unwrap();
        assert_eq!(colors(&p), [Color::TRANSPARENT; 3]);
    }

    #[test]
    fn history_survives_every_kind_of_change() {
        let mut p = Project::new(2, 2, None).unwrap();
        let mut states = vec![p.frames.clone()];
        type Step = Box<dyn Fn(&mut Project)>;
        let steps: Vec<Step> = vec![
            Box::new(|p| {
                // 1つの記録の中で、フレーム追加と共有レイヤーの追加・描画が混ざる
                p.add_shared_layer("bg", Some(0)).unwrap();
                p.active_layer_mut().pixels[0] = R;
                p.frame_add(None, None, None).unwrap();
                p.frame_add(Some(0), None, None).unwrap();
            }),
            Box::new(|p| p.layers[0].pixels[0] = G),
            Box::new(|p| p.set_layer_opacity("bg", 90).unwrap()),
            Box::new(|p| {
                p.layers[0].pixels[1] = R;
                p.frame_remove(0).unwrap();
            }),
            Box::new(|p| {
                p.layers[0].pixels[2] = R;
                p.frame_move(0, 1).unwrap();
            }),
            Box::new(|p| p.layers[0].depth = Some(DepthBuffer::new(4))),
            Box::new(|p| p.unshare_layer("bg").unwrap()),
            Box::new(|p| p.layers[0].pixels[3] = G),
            Box::new(|p| assert_eq!(p.share_layer("bg").unwrap().len(), 1)),
            Box::new(|p| {
                // 全フレームが入れ替わり、前後に共通のフレームが無い
                p.frame_add(None, None, None).unwrap();
                p.layers[0].pixels[3] = R;
                p.frame_remove(0).unwrap();
                p.frame_remove(0).unwrap();
            }),
            Box::new(|p| {
                p.frame_add(None, None, None).unwrap();
                p.remove_layer("bg").unwrap();
            }),
        ];
        for step in steps {
            edit(&mut p, step);
            validate(&p.frames, "frames").unwrap();
            p = reload(&p);
            states.push(p.frames.clone());
        }
        check_history(&mut p, &states);
    }

    #[test]
    fn checkpoint_restore_with_reused_layer_id_is_undoable() {
        let mut p = project();
        edit(&mut p, |p| p.active_layer_mut().pixels[0] = R);
        p.checkpoint_save("cp").unwrap();
        edit(&mut p, |p| p.remove_layer("bg").unwrap());
        // 消した共有レイヤーと同じ id の通常レイヤーができる
        edit(&mut p, |p| {
            p.add_layer("own", None).unwrap();
        });
        let own = p.frames.clone();
        p.checkpoint_restore("cp").unwrap();
        assert_eq!(colors(&p), [R, R, R]);
        p = reload(&p);
        p.undo(1).unwrap();
        assert_eq!(p.frames, own);
        p.redo(1).unwrap();
        assert_eq!(colors(&p), [R, R, R]);
    }

    #[test]
    fn frame_switch_carries_unsaved_edits() {
        let mut p = project();
        p.active_layer_mut().pixels[0] = R;
        p.frame_select(0).unwrap();
        assert_eq!(p.layer_by_name("bg").unwrap().pixels[0], R);
        // 空のフレームを足しても、共有レイヤーの絵は残る
        p.frame_add(None, None, None).unwrap();
        assert_eq!(colors(&p), [R; 4]);
    }

    #[test]
    fn add_rejects_a_name_used_in_another_frame() {
        let mut p = project();
        p.add_layer("only-here", None).unwrap();
        p.frame_select(0).unwrap();
        let e = p.add_shared_layer("only-here", None).unwrap_err();
        assert_eq!(e.code(), "INVALID_ARGUMENT");
        assert!(e.to_string().contains("layer share"), "{e}");
        // 他フレームにだけある名前でも、通常の追加はこれまでどおりできる
        p.add_layer("only-here", None).unwrap();
    }

    #[test]
    fn share_inserts_where_the_layer_is_missing() {
        let mut p = Project::new(2, 2, None).unwrap();
        p.frame_add(None, None, None).unwrap();
        p.add_layer("top", None).unwrap();
        p.active_layer_mut().pixels[0] = G;
        assert!(p.share_layer("top").unwrap().is_empty());
        assert_eq!(p.frames[0].layers[1].pixels[0], G);
        assert_eq!(p.share_layer("top").unwrap_err().code(), "INVALID_ARGUMENT");
        assert_eq!(
            p.unshare_layer("background").unwrap_err().code(),
            "INVALID_ARGUMENT"
        );
        validate(&p.frames, "frames").unwrap();
    }

    #[test]
    fn remove_and_merge_keep_every_frame_valid() {
        let mut p = project();
        // 共有レイヤーしか残っていないフレームがあれば、消せない
        p.remove_layer("background").unwrap();
        p.frame_select(0).unwrap();
        assert_eq!(p.remove_layer("bg").unwrap_err().code(), "INVALID_ARGUMENT");
        // 共有と通常のレイヤーは合成できない
        let e = p.merge_layer("background", "bg").unwrap_err();
        assert!(e.to_string().contains("unshare"), "{e}");
        // 共有どうしは全フレームで合成する
        p.add_shared_layer("glow", None).unwrap();
        p.active_layer_mut().pixels[0] = R;
        p.merge_layer("glow", "bg").unwrap();
        p.sync_shared();
        assert_eq!(colors(&p), [R, R, R]);
        assert!(p
            .frames
            .iter()
            .flat_map(|f| &f.layers)
            .all(|l| l.name != "glow"));
        validate(&p.frames, "frames").unwrap();
    }

    #[test]
    fn broken_shared_data_is_rejected() {
        let p = project();
        let mut json = serde_json::to_value(&p).unwrap();
        json["frames"][0]["layers"][0] = json["frames"][1]["layers"][0].clone();
        assert!(serde_json::from_value::<Project>(json).is_err());
        let mut q = p.clone();
        q.frames[1].layers[0].pixels[0] = R;
        assert!(validate(&q.frames, "frames").is_err());
        q.frames[1].layers.remove(0);
        assert!(validate(&q.frames, "frames").is_err());
    }
}
