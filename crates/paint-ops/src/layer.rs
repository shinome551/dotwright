//! レイヤー操作(add / select / show / hide / opacity / describe / remove / merge / list)。

use paint_core::analyze::layer_infos;
use paint_core::depth::DepthBuffer;
use paint_core::{PaintError, Project, Result};
use serde_json::{json, Value};

use crate::args::{
    LayerAddArgs, LayerDepthResetArgs, LayerDescribeArgs, LayerMergeArgs, LayerOpacityArgs,
    NameArgs,
};

pub fn add(p: &mut Project, a: LayerAddArgs) -> Result<Value> {
    let layer = p.add_layer(&a.name, a.index)?;
    let (id, name) = (layer.id, layer.name.clone());
    let index = p.layer_index_by_name(&name)?;
    let mut data = json!({ "layer": name, "id": id, "index": index, "active": true });
    if a.depth_buffer {
        let len = p.layers[index].pixels.len();
        p.layers[index].depth = Some(DepthBuffer::new(len));
        data["depth_buffer"] = json!(true);
    }
    Ok(data)
}

pub fn depth_reset(p: &mut Project, a: LayerDepthResetArgs) -> Result<Value> {
    let rect = p.resolve_region(a.region.as_deref())?;
    let changed = p.reset_layer_depth(&a.name, rect)?;
    Ok(json!({ "layer": a.name, "depth_changed_pixels": changed }))
}

pub fn depth_remove(p: &mut Project, a: NameArgs) -> Result<Value> {
    p.remove_layer_depth(&a.name)?;
    Ok(json!({ "layer": a.name, "depth_buffer": false }))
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
