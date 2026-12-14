use serde::{Deserialize, Serialize};

use crate::color::Color;
use crate::error::{PaintError, Result};
use crate::project::{pixel_codec, Project};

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
    /// width * height 固定長、行優先(y=0 の行から x 昇順)。
    #[serde(with = "pixel_codec")]
    pub pixels: Vec<Color>,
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
            pixels: vec![color; (width * height) as usize],
        }
    }
}

/// レイヤー操作(layer add / select / show / hide / describe / remove / merge)
impl Project {
    /// 透明レイヤーを追加してアクティブにする。`index` 省略時は最上層。
    pub fn add_layer(&mut self, name: &str, index: Option<usize>) -> Result<&Layer> {
        if name.is_empty() {
            return Err(PaintError::invalid_argument("layer name must not be empty"));
        }
        if self.layers.iter().any(|l| l.name == name) {
            return Err(PaintError::DuplicateName { name: name.into() });
        }
        let index = index.unwrap_or(self.layers.len());
        if index > self.layers.len() {
            return Err(PaintError::invalid_argument(format!(
                "layer index {index} exceeds layer count {}",
                self.layers.len()
            )));
        }
        let layer = Layer::new(self.next_layer_id(), name, self.width, self.height);
        self.active_layer = layer.id;
        self.layers.insert(index, layer);
        Ok(&self.layers[index])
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

    /// レイヤー削除。最後の1枚は削除不可。
    /// アクティブレイヤーを消した場合は直下(なければ最下層)へ切替える。
    pub fn remove_layer(&mut self, name: &str) -> Result<()> {
        let i = self.layer_index_by_name(name)?;
        if self.layers.len() == 1 {
            return Err(PaintError::invalid_argument(
                "cannot remove the last remaining layer",
            ));
        }
        let removed = self.layers.remove(i);
        if self.active_layer == removed.id {
            self.active_layer = self.layers[i.saturating_sub(1)].id;
        }
        Ok(())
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
        let opacity = self.layers[src].opacity;
        let src_pixels = std::mem::take(&mut self.layers[src].pixels);
        for (i, s) in src_pixels.into_iter().enumerate() {
            let d = self.layers[dst].pixels[i];
            self.layers[dst].pixels[i] = s.over(d, opacity);
        }
        let removed = self.layers.remove(src);
        if self.active_layer == removed.id {
            self.active_layer = self.layers[dst].id;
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
