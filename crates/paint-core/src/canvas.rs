use serde::{Deserialize, Serialize};

use crate::color::Color;
use crate::depth::{DepthBuffer, EMPTY};
use crate::error::{PaintError, Result};
use crate::project::{pixel_codec, Project};
use crate::region::Rect;

pub type LayerId = u32;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Layer {
    pub id: LayerId,
    pub name: String,
    pub visible: bool,
    pub opacity: u8,
    #[serde(default)]
    pub semantic_tag: Option<String>,
    #[serde(default)]
    pub description: Option<String>,
    /// 全フレームで共有するか(shared.rs)。共有のときだけ保存する。
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub shared: bool,
    /// width * height 固定長、行優先(y=0 の行から x 昇順)。
    #[serde(with = "pixel_codec")]
    pub pixels: Vec<Color>,
    /// 深度。深度付きレイヤーだけが持つ。旧版は読み飛ばすので、旧版で保存し直すと失われる。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub depth: Option<DepthBuffer>,
    /// 定義の配置用の一時レイヤーだけが持つ、半透明の画素を描いた深度。保存しない。
    #[serde(skip)]
    pub soft_depth: Option<Vec<f32>>,
}

impl Layer {
    /// 全面透明のレイヤーを作る。
    pub fn new(id: LayerId, name: impl Into<String>, width: u32, height: u32) -> Self {
        Self::filled(id, name, width, height, Color::TRANSPARENT)
    }

    pub fn filled(
        id: LayerId,
        name: impl Into<String>,
        width: u32,
        height: u32,
        color: Color,
    ) -> Self {
        Layer {
            id,
            name: name.into(),
            visible: true,
            opacity: 255,
            semantic_tag: None,
            description: None,
            shared: false,
            pixels: vec![color; (width * height) as usize],
            depth: None,
            soft_depth: None,
        }
    }
}

fn no_depth_buffer(name: &str) -> PaintError {
    PaintError::invalid_argument(format!(
        "layer '{name}' has no depth buffer (create one with layer add --depth-buffer)"
    ))
}

impl Layer {
    /// 色と深度が食い違う操作 `what` を、深度付きレイヤーでは拒む。
    pub fn require_no_depth(&self, what: &str) -> Result<()> {
        if self.depth.is_none() {
            return Ok(());
        }
        Err(PaintError::invalid_argument(format!(
            "layer '{}' has a depth buffer, so {what} is not available \
             (finish drawing with depth, then use layer depth-remove to edit it as a normal layer)",
            self.name
        )))
    }

    /// 深度の指定がレイヤーに合うか: 深度付きレイヤーでは必須、通常のレイヤーでは使えない。
    pub fn check_depth(&self, given: bool) -> Result<()> {
        match (self.depth.is_some(), given) {
            (false, true) => Err(no_depth_buffer(&self.name)),
            (true, false) => Err(PaintError::invalid_argument(format!(
                "layer '{}' has a depth buffer, so depth is required (a number, or three points \
                 \"x,y,depth x,y,depth x,y,depth\"; layer depth-remove makes it a normal layer)",
                self.name
            ))),
            _ => Ok(()),
        }
    }
}

/// レイヤー操作(layer add / select / show / hide / describe / remove / merge)
impl Project {
    /// 透明レイヤーを追加してアクティブにする。`index` 省略時は最上層。
    pub fn add_layer(&mut self, name: &str, index: Option<usize>) -> Result<&Layer> {
        self.check_new_layer(name, index)?;
        let index = index.unwrap_or(self.layers.len());
        let layer = Layer::new(self.next_layer_id(), name, self.width, self.height);
        self.active_layer = layer.id;
        self.layers.insert(index, layer);
        Ok(&self.layers[index])
    }

    /// アクティブフレームに `name` のレイヤーを追加できるか。
    pub(crate) fn check_new_layer(&self, name: &str, index: Option<usize>) -> Result<()> {
        if name.is_empty() {
            return Err(PaintError::invalid_argument("layer name must not be empty"));
        }
        if self.layers.iter().any(|l| l.name == name) {
            return Err(PaintError::DuplicateName { name: name.into() });
        }
        match index {
            Some(index) if index > self.layers.len() => Err(PaintError::invalid_argument(format!(
                "layer index {index} exceeds layer count {}",
                self.layers.len()
            ))),
            _ => Ok(()),
        }
    }

    pub fn select_layer(&mut self, name: &str) -> Result<()> {
        self.active_layer = self.layer_by_name(name)?.id;
        Ok(())
    }

    pub fn set_layer_visible(&mut self, name: &str, visible: bool) -> Result<()> {
        let i = self.layer_index_by_name(name)?;
        self.layers[i].visible = visible;
        Ok(())
    }

    /// レイヤー不透明度(0-255)。合成・export・merge 時にピクセルのアルファへ乗算される。
    pub fn set_layer_opacity(&mut self, name: &str, opacity: u8) -> Result<()> {
        let i = self.layer_index_by_name(name)?;
        self.layers[i].opacity = opacity;
        Ok(())
    }

    /// semantic_tag / description の登録・更新。空文字列指定でクリア。
    /// `None` のフィールドは変更しない。
    pub fn describe_layer(
        &mut self,
        name: &str,
        tag: Option<&str>,
        description: Option<&str>,
    ) -> Result<()> {
        let i = self.layer_index_by_name(name)?;
        if let Some(tag) = tag {
            self.layers[i].semantic_tag = (!tag.is_empty()).then(|| tag.to_string());
        }
        if let Some(desc) = description {
            self.layers[i].description = (!desc.is_empty()).then(|| desc.to_string());
        }
        Ok(())
    }

    /// 深度を「何も描かれていない」状態に戻す。色は残す。`rect` 省略時はレイヤー全体。
    /// 戻した画素数を返す。
    pub fn reset_layer_depth(&mut self, name: &str, rect: Option<Rect>) -> Result<u64> {
        let i = self.layer_index_by_name(name)?;
        let (w, h) = (self.width, self.height);
        let rect = rect.unwrap_or(Rect::new(0, 0, w, h));
        crate::region::check_rect(w, h, rect, "region")?;
        let depth = self.layers[i]
            .depth
            .as_mut()
            .ok_or_else(|| no_depth_buffer(name))?;
        let mut changed = 0;
        for y in rect.y..rect.y + rect.height as i64 {
            for x in rect.x..rect.x + rect.width as i64 {
                let d = &mut depth.0[crate::draw::idx(w, x, y)];
                changed += (*d != EMPTY) as u64;
                *d = EMPTY;
            }
        }
        Ok(changed)
    }

    /// 深度を捨てて通常のレイヤーにする。色は残す。
    pub fn remove_layer_depth(&mut self, name: &str) -> Result<()> {
        let i = self.layer_index_by_name(name)?;
        self.layers[i]
            .depth
            .take()
            .map(|_| ())
            .ok_or_else(|| no_depth_buffer(name))
    }

    /// レイヤー削除。最後の1枚は削除不可。
    /// アクティブレイヤーを消した場合は直下(なければ最下層)へ切替える。
    /// 共有レイヤーは全フレームから消す。
    pub fn remove_layer(&mut self, name: &str) -> Result<()> {
        let i = self.layer_index_by_name(name)?;
        if self.layers.len() == 1 {
            return Err(PaintError::invalid_argument(
                "cannot remove the last remaining layer",
            ));
        }
        if !self.layers[i].shared {
            self.active_frame_mut().take_layer(i);
            return Ok(());
        }
        if let Some(i) = self.frames.iter().position(|f| f.layers.len() == 1) {
            return Err(PaintError::invalid_argument(format!(
                "cannot remove shared layer '{name}': it is the last remaining layer of frame {i}"
            )));
        }
        self.remove_from_all_frames(self.layers[i].id);
        Ok(())
    }

    fn remove_from_all_frames(&mut self, id: LayerId) {
        for f in &mut self.frames {
            if let Some(i) = f.layers.iter().position(|l| l.id == id) {
                f.take_layer(i);
            }
        }
    }

    /// `name` のレイヤーを `into`(より下層)へ alpha over 合成して削除する。
    /// 上層の opacity は合成時に焼き込まれる。
    pub fn merge_layer(&mut self, name: &str, into: &str) -> Result<()> {
        let src = self.layer_index_by_name(name)?;
        let dst = self.layer_index_by_name(into)?;
        if src == dst {
            return Err(PaintError::invalid_argument(
                "cannot merge a layer into itself",
            ));
        }
        if src < dst {
            return Err(PaintError::invalid_argument(format!(
                "layer '{name}' must be above '{into}' to merge down"
            )));
        }
        self.layers[dst].require_no_depth("layer merge into it")?;
        let shared = self.layers[src].shared;
        if shared != self.layers[dst].shared {
            return Err(PaintError::invalid_argument(format!(
                "cannot merge '{name}' into '{into}': only one of them is shared by all frames \
                 (make them the same with layer share / layer unshare first)"
            )));
        }
        let opacity = self.layers[src].opacity;
        let src_pixels = std::mem::take(&mut self.layers[src].pixels);
        for (i, s) in src_pixels.into_iter().enumerate() {
            let d = self.layers[dst].pixels[i];
            self.layers[dst].pixels[i] = s.over(d, opacity);
        }
        let (src_id, dst_id) = (self.layers[src].id, self.layers[dst].id);
        if self.active_layer == src_id {
            self.active_layer = dst_id;
        }
        if shared {
            self.remove_from_all_frames(src_id);
        } else {
            self.layers.remove(src);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn project() -> Project {
        Project::new(4, 4, None).unwrap()
    }

    #[test]
    fn add_layer_activates_topmost() {
        let mut p = project();
        p.add_layer("character", None).unwrap();
        assert_eq!(p.layers.len(), 2);
        assert_eq!(p.layers[1].name, "character");
        assert_eq!(p.active_layer_ref().name, "character");
    }

    #[test]
    fn add_layer_at_index() {
        let mut p = project();
        p.add_layer("mid", Some(0)).unwrap();
        assert_eq!(p.layers[0].name, "mid");
        assert_eq!(p.layers[1].name, "background");
    }

    #[test]
    fn add_layer_duplicate_name() {
        let mut p = project();
        let e = p.add_layer("background", None).unwrap_err();
        assert_eq!(e.code(), "DUPLICATE_NAME");
    }

    #[test]
    fn select_and_visibility() {
        let mut p = project();
        p.add_layer("top", None).unwrap();
        p.select_layer("background").unwrap();
        assert_eq!(p.active_layer_ref().name, "background");
        p.set_layer_visible("top", false).unwrap();
        assert!(!p.layer_by_name("top").unwrap().visible);
        assert_eq!(p.select_layer("nope").unwrap_err().code(), "UNKNOWN_LAYER");
    }

    #[test]
    fn describe_layer_set_and_clear() {
        let mut p = project();
        p.describe_layer("background", Some("bg"), Some("空の背景"))
            .unwrap();
        let l = p.layer_by_name("background").unwrap();
        assert_eq!(l.semantic_tag.as_deref(), Some("bg"));
        assert_eq!(l.description.as_deref(), Some("空の背景"));
        // tag のみクリア、description は変更しない
        p.describe_layer("background", Some(""), None).unwrap();
        let l = p.layer_by_name("background").unwrap();
        assert_eq!(l.semantic_tag, None);
        assert_eq!(l.description.as_deref(), Some("空の背景"));
    }

    #[test]
    fn remove_layer_rules() {
        let mut p = project();
        assert_eq!(
            p.remove_layer("background").unwrap_err().code(),
            "INVALID_ARGUMENT"
        );
        p.add_layer("top", None).unwrap();
        p.remove_layer("top").unwrap(); // アクティブを削除 → 下へ切替
        assert_eq!(p.active_layer_ref().name, "background");
        assert_eq!(p.layers.len(), 1);
    }

    #[test]
    fn merge_bakes_opacity_and_removes_top() {
        let mut p = project();
        p.add_layer("top", None).unwrap();
        p.layers[1].pixels[0] = Color::rgb(255, 255, 255);
        p.layers[1].opacity = 128;
        p.layers[0].pixels[0] = Color::rgb(0, 0, 0);
        p.merge_layer("top", "background").unwrap();
        assert_eq!(p.layers.len(), 1);
        let c = p.layers[0].pixels[0];
        assert!((c.r as i32 - 128).abs() <= 1, "opacity baked, got {c:?}");
        assert_eq!(p.active_layer_ref().name, "background");
    }

    #[test]
    fn merge_direction_enforced() {
        let mut p = project();
        p.add_layer("top", None).unwrap();
        let e = p.merge_layer("background", "top").unwrap_err();
        assert_eq!(e.code(), "INVALID_ARGUMENT");
        let e = p.merge_layer("top", "top").unwrap_err();
        assert_eq!(e.code(), "INVALID_ARGUMENT");
    }
}
