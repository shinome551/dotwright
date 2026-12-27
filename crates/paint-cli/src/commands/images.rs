//! 画像をファイルへ書き出す観察系コマンド。

use paint_core::{diff, render, Project, Result};
use paint_ops::{guide, observe};
use serde_json::{json, Value};

use crate::cli::{DiffArgs, ExportArgs, GuideDiffArgs, PreviewArgs, SheetExportArgs};

/// 合成結果を PNG で書き出す。
pub fn export(p: &Project, args: ExportArgs) -> Result<Value> {
    let (w, h) = render::export_png(p, &args.output, args.scale)?;
    Ok(json!({
        "output": args.output.display().to_string(),
        "width": w, "height": h,
        "scale": args.scale.unwrap_or(1),
    }))
}

/// 確認用の画像を書き出す。
pub fn preview(p: &Project, args: PreviewArgs) -> Result<Value> {
    let spec = observe::PreviewSpec {
        region: args.region.as_deref(),
        scale: args.scale,
        max_side: args.max_side,
        grid: args.grid,
        background: args.background.as_deref(),
        layer: args.layer.as_deref(),
        exclude_layers: &args.exclude_layer,
        guide: args.guide,
        flip: args.flip,
        grayscale: args.grayscale,
        blur: args.blur,
        downscale: args.downscale,
        landmarks: args.landmarks,
        landmark_lines: &args.landmark_line,
        onion: observe::OnionSpec {
            range: args.onion,
            opacity: args.onion_opacity,
            no_loop: args.no_loop,
        },
        depth: args.depth,
    };
    let (pixels, w, h, mut data) = observe::preview_image(p, spec)?;
    render::write_png(&args.output, &pixels, w, h)?;
    data["output"] = json!(args.output.display().to_string());
    Ok(data)
}

/// フレームを並べてスプライトシートで書き出す。
pub fn sheet_export(p: &Project, args: SheetExportArgs) -> Result<Value> {
    let spec = render::SheetSpec {
        columns: args.columns,
        scale: args.scale,
        region: args.region.as_deref(),
        frames: args.frames.as_deref(),
    };
    let layout = render::sheet_export_png(p, &args.output, spec)?;
    let mut data = serde_json::to_value(layout).expect("serializable");
    data["output"] = json!(args.output.display().to_string());
    Ok(data)
}

/// ガイドとの比較。`--output` があれば差分画像も書き出す。
pub fn guide_diff(p: &Project, args: GuideDiffArgs) -> Result<Value> {
    let (view, mut data) = guide::diff(p, &args.compare)?;
    if let Some(output) = &args.output {
        let (pixels, w, h) = guide::diff_image(&view, args.scale, &mut data)?;
        render::write_png(output, &pixels, w, h)?;
        data["output"] = json!(output.display().to_string());
    }
    Ok(data)
}

/// checkpoint 間の差分統計。`--output` があれば差分画像も書き出す。
pub fn diff(p: &Project, args: DiffArgs) -> Result<Value> {
    let (result, mut data) =
        observe::diff_stats(p, &args.from, args.to.as_deref(), args.region.as_deref())?;
    if let Some(output) = &args.output {
        let (pixels, w, h, scale) = diff::scaled_diff_image(
            &result.before,
            &result.after,
            result.width,
            result.height,
            args.scale,
        )?;
        render::write_png(output, &pixels, w, h)?;
        data["output"] = json!(output.display().to_string());
        data["scale"] = json!(scale);
    }
    Ok(data)
}
