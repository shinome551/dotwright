//! レイヤー操作(add / select / show / hide / opacity / describe / remove / merge / list)。

use paint_core::analyze::layer_infos;
use paint_core::{PaintError, Project, Result};
use serde_json::{json, Value};

use crate::args::{LayerAddArgs, LayerDescribeArgs, LayerMergeArgs, LayerOpacityArgs, NameArgs};

pub fn add(p: &mut Project, a: LayerAddArgs) -> Result<Value> {
    let layer = p.add_layer(&a.name, a.index)?;
    let (id, name) = (layer.id, layer.name.clone());
    let index = p.layer_index_by_name(&name)?;
    Ok(json!({ "layer": name, "id": id, "index": index, "active": true }))
}

pub fn select(p: &mut Project, a: NameArgs) -> Result<Value> {
    p.select_layer(&a.name)?;
    Ok(json!({ "active_layer": a.name }))
}

pub fn set_visible(p: &mut Project, a: NameArgs, visible: bool) -> Result<Value> {
    p.set_layer_visible(&a.name, visible)?;
    Ok(json!({ "layer": a.name, "visible": visible }))
}

pub fn set_opacity(p: &mut Project, a: LayerOpacityArgs) -> Result<Value> {
    p.set_layer_opacity(&a.name, a.opacity)?;
    Ok(json!({ "layer": a.name, "opacity": a.opacity }))
}

pub fn describe(p: &mut Project, a: LayerDescribeArgs) -> Result<Value> {
    if a.tag.is_none() && a.description.is_none() {
        return Err(PaintError::invalid_argument(
            "specify tag and/or description",
        ));
    }
    p.describe_layer(&a.name, a.tag.as_deref(), a.description.as_deref())?;
    let layer = p.layer_by_name(&a.name)?;
    Ok(json!({
        "layer": a.name,
        "semantic_tag": layer.semantic_tag,
        "description": layer.description,
    }))
}

pub fn remove(p: &mut Project, a: NameArgs) -> Result<Value> {
    p.remove_layer(&a.name)?;
    Ok(json!({ "removed": a.name, "active_layer": p.active_layer_ref().name }))
}

pub fn merge(p: &mut Project, a: LayerMergeArgs) -> Result<Value> {
    p.merge_layer(&a.name, &a.into)?;
    Ok(json!({
        "merged": a.name,
        "into": a.into,
        "active_layer": p.active_layer_ref().name,
    }))
}

/// レイヤー一覧の応答データ。
pub fn list(p: &Project) -> Value {
    json!({ "layers": layer_infos(p) })
}
