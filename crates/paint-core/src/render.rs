use std::path::Path;

use crate::canvas::Layer;
use crate::color::Color;
use crate::error::{PaintError, Result};
use crate::project::Project;
use crate::region::Rect;

/// preview の既定倍率の基準: 長辺がこのピクセル数以上になる最小の整数倍率。
pub const PREVIEW_TARGET_LONG_EDGE: u32 = 256;

/// PNG出力の長辺上限(出力サイズの暴走防止)。
pub const MAX_OUTPUT_LONG_EDGE: u64 = 16_384;

/// 可視レイヤーを下層から opacity 乗算込みの alpha over で合成する。背景は透明。
pub fn composite_layers(layers: &[Layer], width: u32, height: u32) -> Vec<Color> {
    let mut out = vec![Color::TRANSPARENT; (width * height) as usize];
    for layer in layers.iter().filter(|l| l.visible) {
        for (dst, src) in out.iter_mut().zip(layer.pixels.iter()) {
            *dst = src.over(*dst, layer.opacity);
        }
    }
    out
}

pub fn composite(project: &Project) -> Vec<Color> {
    composite_layers(&project.layers, project.width, project.height)
}

/// 合成結果の1ピクセルだけを計算する(`get pixel` 用。全面合成を避ける)。
/// 座標は呼び出し側で境界チェック済みであること。
pub fn composite_pixel(layers: &[Layer], width: u32, x: u32, y: u32) -> Color {
    let i = (y as u64 * width as u64 + x as u64) as usize;
    let mut out = Color::TRANSPARENT;
    for layer in layers.iter().filter(|l| l.visible) {
        out = layer.pixels[i].over(out, layer.opacity);
    }
    out
}

/// 行優先バッファから矩形領域を切り出す。rect はキャンバス内に収まっていること。
pub fn crop_pixels(pixels: &[Color], canvas_w: u32, rect: Rect) -> Vec<Color> {
    let mut out = Vec::with_capacity((rect.width * rect.height) as usize);
    for dy in 0..rect.height as usize {
        let start = (rect.y as usize + dy) * canvas_w as usize + rect.x as usize;
        out.extend_from_slice(&pixels[start..start + rect.width as usize]);
    }
    out
}

/// nearest neighbor 整数倍拡大。
pub fn scale_pixels(pixels: &[Color], width: u32, height: u32, scale: u32) -> Vec<Color> {
    assert!(scale >= 1);
    if scale == 1 {
        return pixels.to_vec();
    }
    let out_w = (width * scale) as usize;
    let mut out = Vec::with_capacity(out_w * (height * scale) as usize);
    for y in 0..(height * scale) as usize {
        let src_row = y / scale as usize * width as usize;
        for x in 0..out_w {
            out.push(pixels[src_row + x / scale as usize]);
        }
    }
    out
}

/// 長辺が PREVIEW_TARGET_LONG_EDGE 以上になる最小の整数倍率(最低1)。
pub fn default_preview_scale(width: u32, height: u32) -> u32 {
    let long_edge = width.max(height);
    PREVIEW_TARGET_LONG_EDGE.div_ceil(long_edge).max(1)
}

/// RGBA ピクセル列を PNG バイト列にエンコードする(MCPのbase64返却など、ファイルを介さない用途)。
pub fn encode_png(pixels: &[Color], width: u32, height: u32) -> Result<Vec<u8>> {
    debug_assert_eq!(pixels.len(), (width * height) as usize);
    let mut out = Vec::new();
    let mut encoder = png::Encoder::new(&mut out, width, height);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    let mut writer = encoder
        .write_header()
        .map_err(|e| PaintError::invalid_argument(format!("png encode failed: {e}")))?;
    let mut raw = Vec::with_capacity(pixels.len() * 4);
    for p in pixels {
        raw.extend_from_slice(&[p.r, p.g, p.b, p.a]);
    }
    writer
        .write_image_data(&raw)
        .map_err(|e| PaintError::invalid_argument(format!("png encode failed: {e}")))?;
    drop(writer);
    Ok(out)
}

/// RGBA ピクセル列を PNG として書き出す。
pub fn write_png(path: &Path, pixels: &[Color], width: u32, height: u32) -> Result<()> {
    let bytes = encode_png(pixels, width, height)?;
    if let Some(dir) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
        std::fs::create_dir_all(dir)?;
    }
    std::fs::write(path, bytes)?;
    Ok(())
}

/// 合成結果を `scale` 倍(省略時1)で PNG 出力する。出力サイズを返す。
pub fn export_png(project: &Project, path: &Path, scale: Option<u32>) -> Result<(u32, u32)> {
    let scale = validate_scale(project.width, project.height, scale.unwrap_or(1))?;
    let composed = composite(project);
    let scaled = scale_pixels(&composed, project.width, project.height, scale);
    let (w, h) = (project.width * scale, project.height * scale);
    write_png(path, &scaled, w, h)?;
    Ok((w, h))
}

/// preview: 既定 scale は長辺256px以上になる最小整数倍率。
/// `region` 指定時は名前付きregionの矩形に切り抜いてから拡大する。
pub fn preview_png(
    project: &Project,
    path: &Path,
    scale: Option<u32>,
    region: Option<&str>,
) -> Result<(u32, u32, u32)> {
    let rect = project.resolve_region(region)?;
    let (w, h) = rect.map_or((project.width, project.height), |r| (r.width, r.height));
    let scale = match scale {
        Some(s) => validate_scale(w, h, s)?,
        None => default_preview_scale(w, h),
    };
    let composed = composite(project);
    let view = match rect {
        Some(r) => crop_pixels(&composed, project.width, r),
        None => composed,
    };
    let scaled = scale_pixels(&view, w, h, scale);
    write_png(path, &scaled, w * scale, h * scale)?;
    Ok((w * scale, h * scale, scale))
}

/// PNG を出力する全コマンド(export / preview / diff)共通の scale 検証。
pub fn validate_scale(width: u32, height: u32, scale: u32) -> Result<u32> {
    if scale == 0 {
        return Err(PaintError::invalid_argument("scale must be >= 1"));
    }
    let long_edge = width.max(height) as u64 * scale as u64;
    if long_edge > MAX_OUTPUT_LONG_EDGE {
        return Err(PaintError::invalid_argument(format!(
            "scaled output long edge {long_edge}px exceeds limit {MAX_OUTPUT_LONG_EDGE}px"
        )));
    }
    Ok(scale)
}

#[cfg(test)]
pub(crate) fn read_png(path: &Path) -> (u32, u32, Vec<Color>) {
    let decoder = png::Decoder::new(std::fs::File::open(path).unwrap());
    let mut reader = decoder.read_info().unwrap();
    let mut buf = vec![0; reader.output_buffer_size()];
    let info = reader.next_frame(&mut buf).unwrap();
    assert_eq!(info.color_type, png::ColorType::Rgba);
    let pixels = buf[..info.buffer_size()]
        .chunks_exact(4)
        .map(|c| Color::rgba(c[0], c[1], c[2], c[3]))
        .collect();
    (info.width, info.height, pixels)
}

#[cfg(test)]
mod tests {
    use super::*;

    const R: Color = Color::rgb(255, 0, 0);
    const B: Color = Color::rgb(0, 0, 255);
    const T: Color = Color::TRANSPARENT;

    #[test]
    fn composite_respects_visibility_and_order() {
        let mut p = Project::new(2, 1, None).unwrap();
        p.layers[0].pixels = vec![R, R];
        p.add_layer("top", None).unwrap();
        p.layers[1].pixels = vec![B, T];
        let c = composite(&p);
        assert_eq!(c, vec![B, R]); // 上層が勝ち、透明部は下層が見える
        p.set_layer_visible("top", false).unwrap();
        assert_eq!(composite(&p), vec![R, R]);
    }

    #[test]
    fn composite_multiplies_opacity() {
        let mut p = Project::new(1, 1, Some(Color::rgb(0, 0, 0))).unwrap();
        p.add_layer("top", None).unwrap();
        p.layers[1].pixels = vec![Color::rgb(255, 255, 255)];
        p.layers[1].opacity = 128;
        let c = composite(&p)[0];
        assert!((c.r as i32 - 128).abs() <= 1, "got {c:?}");
        assert_eq!(c.a, 255);
    }

    #[test]
    fn scale_nearest_neighbor() {
        let pixels = vec![R, B, T, R];
        let scaled = scale_pixels(&pixels, 2, 2, 2);
        #[rustfmt::skip]
        assert_eq!(
            scaled,
            vec![
                R, R, B, B,
                R, R, B, B,
                T, T, R, R,
                T, T, R, R,
            ]
        );
    }

    #[test]
    fn preview_scale_rule() {
        assert_eq!(default_preview_scale(32, 32), 8); // 32*8=256
        assert_eq!(default_preview_scale(32, 100), 3); // 100*3=300 >= 256
        assert_eq!(default_preview_scale(256, 16), 1);
        assert_eq!(default_preview_scale(300, 300), 1);
        assert_eq!(default_preview_scale(1, 1), 256);
    }

    #[test]
    fn export_png_roundtrip() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("out.png");
        let mut p = Project::new(2, 2, None).unwrap();
        p.layers[0].pixels = vec![R, B, T, Color::rgba(1, 2, 3, 4)];
        let (w, h) = export_png(&p, &path, None).unwrap();
        assert_eq!((w, h), (2, 2));
        let (rw, rh, pixels) = read_png(&path);
        assert_eq!((rw, rh), (2, 2));
        assert_eq!(pixels, p.layers[0].pixels);
    }

    #[test]
    fn export_png_scaled() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("out.png");
        let mut p = Project::new(2, 1, None).unwrap();
        p.layers[0].pixels = vec![R, B];
        export_png(&p, &path, Some(3)).unwrap();
        let (w, h, pixels) = read_png(&path);
        assert_eq!((w, h), (6, 3));
        assert_eq!(pixels[0], R);
        assert_eq!(pixels[2], R);
        assert_eq!(pixels[3], B);
        assert_eq!(pixels[17], B);
    }

    #[test]
    fn preview_png_uses_default_scale() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("preview.png");
        let p = Project::new(32, 16, None).unwrap();
        let (w, h, scale) = preview_png(&p, &path, None, None).unwrap();
        assert_eq!(scale, 8);
        assert_eq!((w, h), (256, 128));
        let (rw, rh, _) = read_png(&path);
        assert_eq!((rw, rh), (256, 128));
    }

    #[test]
    fn crop_pixels_extracts_subrect() {
        // 4x3 のバッファから (1,1) 2x2 を切り出す
        let mut pixels = vec![T; 12];
        pixels[5] = R; // (1,1)
        pixels[10] = B; // (2,2)
        let cropped = crop_pixels(&pixels, 4, Rect::new(1, 1, 2, 2));
        assert_eq!(cropped, vec![R, T, T, B]);
    }

    #[test]
    fn preview_png_crops_to_named_region() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("region.png");
        let mut p = Project::new(8, 8, None).unwrap();
        p.layers[0].pixels[2 * 8 + 3] = R; // (3,2)
        p.region_define("head", 3, 2, 2, 2).unwrap();
        let (w, h, scale) = preview_png(&p, &path, Some(1), Some("head")).unwrap();
        assert_eq!((w, h, scale), (2, 2, 1));
        let (_, _, pixels) = read_png(&path);
        assert_eq!(pixels[0], R);
        assert_eq!(pixels[1], T);
        assert_eq!(
            preview_png(&p, &path, None, Some("nope")).unwrap_err().code(),
            "UNKNOWN_REGION"
        );
    }

    #[test]
    fn preview_default_scale_follows_region_size() {
        // region が小さければ既定scaleは region 基準で大きくなる
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("region-scale.png");
        let mut p = Project::new(256, 256, None).unwrap();
        p.region_define("part", 0, 0, 4, 4).unwrap();
        let (w, h, scale) = preview_png(&p, &path, None, Some("part")).unwrap();
        assert_eq!(scale, 64); // 4*64=256
        assert_eq!((w, h), (256, 256));
    }

    #[test]
    fn scale_zero_and_huge_rejected() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("x.png");
        let p = Project::new(32, 32, None).unwrap();
        assert_eq!(
            export_png(&p, &path, Some(0)).unwrap_err().code(),
            "INVALID_ARGUMENT"
        );
        assert_eq!(
            export_png(&p, &path, Some(100_000)).unwrap_err().code(),
            "INVALID_ARGUMENT"
        );
    }
}
