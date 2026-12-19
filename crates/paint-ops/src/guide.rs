//! 参照ガイドの操作(set / adjust / info / clear / diff)。

use std::path::Path;

use paint_core::analyze::BackgroundSpec;
use paint_core::guide::{self, Guide, Placement};
use paint_core::render::{self, View};
use paint_core::{PaintError, Project, Result};
use serde_json::{json, Value};

use crate::args::{GuideAdjustArgs, GuideCompareArgs, GuideDiffMode, GuideSetArgs};
use crate::observe::Image;

pub fn set(p: &mut Project, a: GuideSetArgs) -> Result<Value> {
    let background = match a.background.as_deref() {
        None => None,
        Some("auto") => Some(BackgroundSpec::Auto),
        Some(spec) => Some(BackgroundSpec::Color(p.resolve_color(spec)?)),
    };
    let placement = Placement {
        x: a.x,
        y: a.y,
        scale: a.scale,
        opacity: a.opacity,
    };
    let (mut guide, background) = Guide::load(
        Path::new(&a.input),
        p.width,
        p.height,
        placement,
        background,
    )?;
    // 同じ大きさなら同じ絵の入れ直し(背景の透明化だけをやり直すなど)とみなし、ランドマークを引き継ぐ
    let landmarks = p.guide.take().map_or(Vec::new(), |old| {
        let same =
            (old.source_width, old.source_height) == (guide.source_width, guide.source_height);
        let names: Vec<String> = old.landmarks.iter().map(|l| l.name.clone()).collect();
        if same {
            guide.landmarks = old.landmarks;
        }
        names
    });
    let kept = !guide.landmarks.is_empty();
    p.guide = Some(guide);
    let mut data = json!({ "guide": describe(p) });
    if !landmarks.is_empty() {
        let key = if kept {
            "kept_landmarks"
        } else {
            "removed_landmarks"
        };
        data[key] = json!(landmarks);
        data["warnings"] = json!([if kept {
            "guide landmarks were kept because the new image has the same size; check that they still fit"
        } else {
            "guide landmarks were removed because the new image has a different size"
        }]);
    }
    if let Some(background) = background {
        data["background"] = json!(background);
    }
    Ok(data)
}

pub fn adjust(p: &mut Project, a: GuideAdjustArgs) -> Result<Value> {
    if a.x.is_none() && a.y.is_none() && a.scale.is_none() && a.opacity.is_none() {
        return Err(PaintError::invalid_argument(
            "specify at least one of x / y / scale / opacity",
        ));
    }
    p.guide_mut()?.adjust(Placement {
        x: a.x,
        y: a.y,
        scale: a.scale,
        opacity: a.opacity,
    })?;
    Ok(json!({ "guide": describe(p) }))
}

pub fn clear(p: &mut Project) -> Result<Value> {
    let names: Vec<String> = p
        .guide_ref()?
        .landmarks
        .iter()
        .map(|l| l.name.clone())
        .collect();
    p.guide = None;
    let mut data = json!({ "guide": null });
    if !names.is_empty() {
        data["removed_landmarks"] = json!(names);
    }
    Ok(data)
}

/// ガイドの設定(画素列は含めない)。未設定なら null。
pub fn describe(p: &Project) -> Value {
    p.guide.as_ref().map_or(Value::Null, |g| {
        json!({
            "source": g.source,
            "source_width": g.source_width,
            "source_height": g.source_height,
            "x": g.x,
            "y": g.y,
            "scale": g.scale,
            "opacity": g.opacity,
            "reduction": g.reduction,
        })
    })
}

/// ガイドと絵の比較。差分画像は倍率を掛ける前の表示対象として返す。
pub fn diff(p: &Project, a: &GuideCompareArgs) -> Result<(View, Value)> {
    let (target, canvas) = render::select_pixels(p, a.layer.as_deref(), &a.exclude_layer)?;
    let region = a.region.as_deref();
    let guide = View::new(p, p.guide_ref()?.sample(p.width, p.height), region)?;
    let mut view = View::new(p, canvas, region)?;
    let mut stats = guide::compare(&view.pixels, &guide.pixels, view.width);
    for bbox in [
        &mut stats.silhouette.canvas_bbox,
        &mut stats.silhouette.guide_bbox,
    ]
    .into_iter()
    .flatten()
    {
        bbox.x += view.x;
        bbox.y += view.y;
    }
    let mut warnings = Vec::new();
    let total = view.pixels.len() as u64;
    let s = &stats.silhouette;
    for (what, filled, hint) in [
        (
            "guide",
            s.overlap_pixels + s.guide_only_pixels,
            "set the guide with background=auto",
        ),
        (
            "canvas",
            s.overlap_pixels + s.canvas_only_pixels,
            "use exclude-layer for the background layer",
        ),
    ] {
        if filled == total {
            warnings.push(format!(
                "{what} is opaque over the whole compared area, so the silhouette is not \
                 informative ({hint})"
            ));
        }
    }
    let mut data = serde_json::to_value(&stats).expect("serializable");
    data["target"] = json!(target);
    data["mode"] = json!(a.mode);
    if let Some(region) = region {
        data["region"] = json!(region);
    }
    if !warnings.is_empty() {
        data["warnings"] = json!(warnings);
    }
    view.pixels = match a.mode {
        GuideDiffMode::Silhouette => guide::silhouette_image(&view.pixels, &guide.pixels),
        GuideDiffMode::Heatmap => guide::heatmap_image(&view.pixels, &guide.pixels),
    };
    Ok((view, data))
}

/// 差分画像を拡大する(既定倍率は preview と同じ)。倍率は応答にも載せる。
pub fn diff_image(view: &View, scale: Option<u32>, data: &mut Value) -> Result<Image> {
    let (pixels, w, h, scale) = render::preview_view(view, scale)?;
    data["scale"] = json!(scale);
    Ok((pixels, w, h))
}
