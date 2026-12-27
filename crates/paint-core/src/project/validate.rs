//! 読み込んだプロジェクトの整合検査。

use super::{Project, MAX_CANVAS_SIZE};
use crate::canvas::Layer;
use crate::depth::DepthBuffer;
use crate::error::{PaintError, Result};
use crate::frame::{Frame, FrameId};
use crate::history::{
    DepthDelta, FrameChange, FramesDelta, HistoryEntry, LayerChange, LayersDelta, PixelDelta,
};

impl Project {
    /// 読み込んだ内容がそのまま操作できる状態かを確認する。
    pub(super) fn validate(&self) -> Result<()> {
        if self.width == 0
            || self.height == 0
            || self.width > MAX_CANVAS_SIZE
            || self.height > MAX_CANVAS_SIZE
        {
            return Err(PaintError::invalid_format(format!(
                "invalid canvas size {}x{}",
                self.width, self.height
            )));
        }
        let expected = (self.width * self.height) as usize;
        check_frames(&self.frames, self.active_frame, expected, "frames")?;
        for entry in self.history.undo.iter().chain(self.history.redo.iter()) {
            check_history_entry(entry, expected, "history")?;
        }
        for (name, snap) in &self.history.checkpoints {
            check_frames(
                &snap.frames,
                snap.active_frame,
                expected,
                &format!("checkpoint '{name}'"),
            )?;
        }
        self.check_palette()?;
        if let Some(guide) = &self.guide {
            guide.validate()?;
        }
        crate::landmark::validate(&self.landmarks)?;
        if let Some(perspective) = &self.perspective {
            perspective.validate()?;
        }
        for (name, definition) in &self.definitions {
            definition.validate(name)?;
        }
        self.check_regions()
    }

    fn check_palette(&self) -> Result<()> {
        for (i, e) in self.palette.iter().enumerate() {
            if self.palette[..i].iter().any(|o| o.name == e.name) {
                return Err(PaintError::invalid_format(format!(
                    "duplicate palette name '{}'",
                    e.name
                )));
            }
        }
        Ok(())
    }

    fn check_regions(&self) -> Result<()> {
        for (i, r) in self.regions.iter().enumerate() {
            if self.regions[..i].iter().any(|o| o.name == r.name) {
                return Err(PaintError::invalid_format(format!(
                    "duplicate region name '{}'",
                    r.name
                )));
            }
            if crate::region::check_rect(self.width, self.height, r.rect(), "region").is_err() {
                return Err(PaintError::invalid_format(format!(
                    "region '{}' ({}, {}) {}x{} does not fit in canvas",
                    r.name, r.x, r.y, r.width, r.height
                )));
            }
        }
        Ok(())
    }
}

/// 各レイヤーの画素数がキャンバスの画素数 `expected` と一致するか。
fn check_layers(layers: &[Layer], expected: usize, ctx: &str) -> Result<()> {
    // 履歴の中の共有レイヤーは、実体を持つフレーム以外では画素を持たない
    for layer in layers.iter().filter(|l| !l.is_placeholder()) {
        if layer.pixels.len() != expected {
            return Err(PaintError::invalid_format(format!(
                "{ctx}: layer '{}' has {} pixels, expected {expected}",
                layer.name,
                layer.pixels.len()
            )));
        }
        check_depth(
            &layer.depth,
            expected,
            &format!("{ctx}: layer '{}'", layer.name),
        )?;
    }
    Ok(())
}

fn check_depth(depth: &Option<DepthBuffer>, expected: usize, ctx: &str) -> Result<()> {
    match depth {
        Some(d) if d.0.len() != expected => Err(PaintError::invalid_format(format!(
            "{ctx} has {} depth values, expected {expected}",
            d.0.len()
        ))),
        _ => Ok(()),
    }
}

/// フレーム列の整合(レイヤー数・active_layer・名前/id の一意性)。
/// checkpoint restore でそのまま現在状態になるスナップショットにも同じ検証を掛ける。
fn check_frames(frames: &[Frame], active: FrameId, expected: usize, ctx: &str) -> Result<()> {
    if frames.is_empty() {
        return Err(PaintError::invalid_format(format!("{ctx}: no frames")));
    }
    if !frames.iter().any(|f| f.id == active) {
        return Err(PaintError::invalid_format(format!(
            "{ctx}: active_frame id {active} does not exist"
        )));
    }
    for (i, f) in frames.iter().enumerate() {
        if frames[..i].iter().any(|o| o.id == f.id) {
            return Err(PaintError::invalid_format(format!(
                "{ctx}: duplicate frame id {}",
                f.id
            )));
        }
        let fctx = format!("{ctx}: frame {i}");
        check_layers(&f.layers, expected, &fctx)?;
        check_layer_stack(f, &fctx)?;
    }
    crate::shared::validate(frames, ctx)
}

/// フレーム内のレイヤー構成(1枚以上・active_layer の実在・名前と id の一意性)。
fn check_layer_stack(f: &Frame, ctx: &str) -> Result<()> {
    if f.layers.is_empty() {
        return Err(PaintError::invalid_format(format!("{ctx}: no layers")));
    }
    if !f.layers.iter().any(|l| l.id == f.active_layer) {
        return Err(PaintError::invalid_format(format!(
            "{ctx}: active_layer id {} does not exist",
            f.active_layer
        )));
    }
    for (j, a) in f.layers.iter().enumerate() {
        if f.layers[..j].iter().any(|b| b.name == a.name) {
            return Err(PaintError::invalid_format(format!(
                "{ctx}: duplicate layer name '{}'",
                a.name
            )));
        }
        if f.layers[..j].iter().any(|b| b.id == a.id) {
            return Err(PaintError::invalid_format(format!(
                "{ctx}: duplicate layer id {}",
                a.id
            )));
        }
    }
    Ok(())
}

/// 差分エントリは静的に検証できる範囲(バッファ長・ピクセル index)のみ確認する。
/// レイヤー/フレーム id の整合など適用順に依存する破損は適用時にエラーとして検出される。
fn check_history_entry(entry: &HistoryEntry, expected: usize, ctx: &str) -> Result<()> {
    let changes = match &entry.frames {
        FramesDelta::Replace { before, after } => {
            for f in before.iter().chain(after) {
                check_layers(&f.layers, expected, ctx)?;
            }
            return Ok(());
        }
        FramesDelta::Patch { changes } => changes,
    };
    for change in changes {
        match change {
            FrameChange::Added { frame, .. } | FrameChange::Removed { frame, .. } => {
                check_layers(&frame.layers, expected, ctx)?;
            }
            FrameChange::Modified {
                layers: Some(delta),
                ..
            } => {
                check_layers_delta(delta, expected, ctx)?;
            }
            FrameChange::Modified { .. } => {}
        }
    }
    Ok(())
}

fn check_layers_delta(delta: &LayersDelta, expected: usize, ctx: &str) -> Result<()> {
    let changes = match delta {
        LayersDelta::Replace { before, after } => {
            check_layers(before, expected, ctx)?;
            check_layers(after, expected, ctx)?;
            return Ok(());
        }
        LayersDelta::Patch { changes } => changes,
    };
    for change in changes {
        match change {
            LayerChange::Added { layer, .. } | LayerChange::Removed { layer, .. } => {
                check_layers(std::slice::from_ref(layer), expected, ctx)?;
            }
            LayerChange::Modified { pixels, depth, .. } => {
                if let Some(delta) = pixels {
                    check_pixel_delta(delta, expected, ctx)?;
                }
                match depth {
                    None => {}
                    Some(DepthDelta::Cells(delta)) => check_pixel_delta(delta, expected, ctx)?,
                    Some(DepthDelta::Presence(change)) => {
                        check_depth(&change.before, expected, ctx)?;
                        check_depth(&change.after, expected, ctx)?;
                    }
                }
            }
        }
    }
    Ok(())
}

fn check_pixel_delta(delta: &PixelDelta, expected: usize, ctx: &str) -> Result<()> {
    match delta {
        PixelDelta::Sparse { edits } => {
            for edit in edits {
                if edit.index as usize >= expected {
                    return Err(PaintError::invalid_format(format!(
                        "{ctx}: pixel index {} exceeds {expected}",
                        edit.index
                    )));
                }
            }
        }
        PixelDelta::Dense { before, after } => {
            if before.len() != expected || after.len() != expected {
                return Err(PaintError::invalid_format(format!(
                    "{ctx}: dense buffer length mismatch (expected {expected})"
                )));
            }
        }
    }
    Ok(())
}
