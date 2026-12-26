//! 全フレームの出力: スプライトシート・APNG・GIF。

use std::collections::HashMap;
use std::path::Path;

use serde::Serialize;

use super::{composite_layers, crop_pixels, encode_png, scale_pixels, validate_scale, write_file};
use crate::color::{rgba_bytes, Color};
use crate::error::{PaintError, Result};
use crate::project::Project;
use crate::region::Rect;

/// スプライトシートの指定。すべて省略すると、全フレームの全画面を横一列に並べる。
#[derive(Debug, Clone, Copy, Default)]
pub struct SheetSpec<'a> {
    /// 1行あたりのコマ数。並べるコマ数を超える値は切り詰める。
    pub columns: Option<u32>,
    pub scale: Option<u32>,
    /// 各コマから切り抜く範囲(登録名または `x,y,width,height`)。
    pub region: Option<&'a str>,
    /// 並べるコマ(`0-11` / `0-47:4` / `46,47,0,1`)。書いた順に並ぶ。
    pub frames: Option<&'a str>,
}

/// スプライトシートの配置情報。
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct SheetLayout {
    /// 並べたコマ数。
    pub frame_count: usize,
    pub columns: u32,
    pub rows: u32,
    /// 出力画像サイズ(scale適用後)。
    pub width: u32,
    pub height: u32,
    pub scale: u32,
    /// 並べたコマの番号。左上から行優先(`frames` 指定時のみ)。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub frames: Option<Vec<usize>>,
    /// 切り抜いた範囲(`region` 指定時のみ)。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub region: Option<Rect>,
}

/// コマの指定を番号の列にする。`3`(1枚)/ `0-11`(両端を含む)/ `0-47:4`(4枚おき)をカンマで並べる。
/// 同じコマは2度指定できない。
fn parse_frames(spec: &str, frame_count: usize) -> Result<Vec<usize>> {
    let mut used = vec![false; frame_count];
    let mut out = Vec::new();
    for part in spec.split(',').map(str::trim) {
        let malformed = || {
            PaintError::invalid_argument(format!(
                "invalid frames '{part}': use N, A-B or A-B:STEP separated by commas (e.g. 0-11, 0-47:4, 46,47,0,1)"
            ))
        };
        let number = |s: &str| s.trim().parse::<usize>().map_err(|_| malformed());
        let (first, last, step) = match part.split_once('-') {
            None => {
                let n = number(part)?;
                (n, n, 1)
            }
            Some((a, rest)) => {
                let (b, step) = rest.split_once(':').unwrap_or((rest, "1"));
                (number(a)?, number(b)?, number(step)?)
            }
        };
        if step == 0 {
            return Err(PaintError::invalid_argument(format!(
                "invalid frames '{part}': step must be >= 1"
            )));
        }
        if first > last {
            return Err(PaintError::invalid_argument(format!(
                "invalid frames '{part}': start is after end (to cross the loop seam, list both sides, e.g. 46-47,0-1)"
            )));
        }
        if last >= frame_count {
            return Err(PaintError::invalid_argument(format!(
                "frame index {last} does not exist (frame count {frame_count})"
            )));
        }
        for i in (first..=last).step_by(step) {
            if std::mem::replace(&mut used[i], true) {
                return Err(PaintError::invalid_argument(format!(
                    "frame index {i} is listed twice in frames '{spec}'"
                )));
            }
            out.push(i);
        }
    }
    Ok(out)
}

/// 各コマの合成結果を左上から行優先で並べたスプライトシートを作る(拡大前の画素列)。
/// 端数セルは透明のまま。
pub fn sheet_pixels(project: &Project, spec: SheetSpec) -> Result<(Vec<Color>, SheetLayout)> {
    let region = project.resolve_region(spec.region)?;
    let frames = spec
        .frames
        .map(|f| parse_frames(f, project.frames.len()))
        .transpose()?;
    let indices = match &frames {
        Some(f) => f.clone(),
        None => (0..project.frames.len()).collect(),
    };
    let count = indices.len() as u32;
    let columns = match spec.columns {
        Some(0) => return Err(PaintError::invalid_argument("columns must be >= 1")),
        Some(c) => c.min(count),
        None => count,
    };
    let rows = count.div_ceil(columns);
    let (cell_w, cell_h) = region.map_or((project.width, project.height), |r| (r.width, r.height));
    let (sheet_w, sheet_h) = (cell_w * columns, cell_h * rows);
    let scale = validate_scale(sheet_w, sheet_h, spec.scale.unwrap_or(1))?;

    let mut out = vec![Color::TRANSPARENT; (sheet_w as u64 * sheet_h as u64) as usize];
    let (cw, ch, columns_usize) = (cell_w as usize, cell_h as usize, columns as usize);
    for (cell, &i) in indices.iter().enumerate() {
        let mut composed =
            composite_layers(&project.frames[i].layers, project.width, project.height);
        if let Some(r) = region {
            composed = crop_pixels(&composed, project.width, r);
        }
        let (cell_x, cell_y) = (cell % columns_usize, cell / columns_usize);
        for (y, row) in composed.chunks_exact(cw).enumerate() {
            let dst = (cell_y * ch + y) * sheet_w as usize + cell_x * cw;
            out[dst..dst + cw].copy_from_slice(row);
        }
    }
    let layout = SheetLayout {
        frame_count: indices.len(),
        columns,
        rows,
        width: sheet_w * scale,
        height: sheet_h * scale,
        scale,
        frames,
        region,
    };
    Ok((out, layout))
}

/// スプライトシートを PNG 出力する。
pub fn sheet_export_png(project: &Project, path: &Path, spec: SheetSpec) -> Result<SheetLayout> {
    let (bytes, layout) = sheet_encode_png(project, spec)?;
    write_file(path, &bytes)?;
    Ok(layout)
}

/// スプライトシートを PNG バイト列にエンコードする(MCPのbase64返却用)。
pub fn sheet_encode_png(project: &Project, spec: SheetSpec) -> Result<(Vec<u8>, SheetLayout)> {
    let (pixels, layout) = sheet_pixels(project, spec)?;
    let (w, h, scale) = (layout.width, layout.height, layout.scale);
    let scaled = scale_pixels(&pixels, w / scale, h / scale, scale);
    Ok((encode_png(&scaled, w, h)?, layout))
}

/// 全フレームを APNG として書き出す。フレームごとの duration_ms を反映する。
/// `loops` は再生回数(0 = 無限ループ)。出力サイズを返す。
pub fn animate_export_png(
    project: &Project,
    path: &Path,
    scale: Option<u32>,
    loops: u32,
) -> Result<(u32, u32)> {
    let scale = validate_scale(project.width, project.height, scale.unwrap_or(1))?;
    let (w, h) = (project.width * scale, project.height * scale);
    let apng_err =
        |e: png::EncodingError| PaintError::invalid_argument(format!("apng encode failed: {e}"));
    let mut out = Vec::new();
    let mut encoder = png::Encoder::new(&mut out, w, h);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    encoder
        .set_animated(project.frames.len() as u32, loops)
        .map_err(apng_err)?;
    let mut writer = encoder.write_header().map_err(apng_err)?;
    for frame in &project.frames {
        // fcTL の delay は秒の分数。duration_ms は u16::MAX 以下を保証済み。
        writer
            .set_frame_delay(frame.duration_ms as u16, 1000)
            .map_err(apng_err)?;
        let composed = composite_layers(&frame.layers, project.width, project.height);
        let scaled = scale_pixels(&composed, project.width, project.height, scale);
        writer
            .write_image_data(&rgba_bytes(&scaled))
            .map_err(apng_err)?;
    }
    writer.finish().map_err(apng_err)?;
    write_file(path, &out)?;
    Ok((w, h))
}

/// GIF の透明判定しきい値: これ未満のアルファは透明、以上は不透明として RGB を使う。
pub const GIF_ALPHA_THRESHOLD: u8 = 128;

/// GIF の1パレットに入る不透明色の上限(256 色から透明用の index 0 を除いた数)。
const GIF_MAX_OPAQUE_COLORS: usize = 255;

/// GIF 出力の結果。
#[derive(Debug, Clone, Serialize)]
pub struct GifExportInfo {
    pub width: u32,
    pub height: u32,
    /// グローバルパレットの不透明色数(透明用の1色を除く)
    pub color_count: usize,
    /// GIF の制約で見た目が APNG と変わる点(半透明の二値化・表示時間の丸め)
    pub warnings: Vec<String>,
}

/// 全フレーム共通の GIF パレット。index 0 は透明用。
struct GifPalette {
    /// RGB の並び
    bytes: Vec<u8>,
    index_of: HashMap<[u8; 3], u8>,
}

impl GifPalette {
    /// 出現順に色を登録して決定的なパレットにする。不透明色が多すぎればエラー。
    fn build<'a>(pixels: impl Iterator<Item = &'a Color>) -> Result<GifPalette> {
        let mut index_of: HashMap<[u8; 3], u8> = HashMap::new();
        let mut bytes = vec![0u8, 0, 0];
        for p in pixels.filter(|p| p.a >= GIF_ALPHA_THRESHOLD) {
            let rgb = [p.r, p.g, p.b];
            if index_of.contains_key(&rgb) {
                continue;
            }
            let number = index_of.len() + 1;
            if number <= GIF_MAX_OPAQUE_COLORS {
                index_of.insert(rgb, number as u8);
                bytes.extend_from_slice(&rgb);
            } else {
                // 超過分も数えて報告するため、登録はせず重複判定用にだけ入れる
                index_of.insert(rgb, 0);
            }
        }
        let color_count = index_of.len();
        if color_count > GIF_MAX_OPAQUE_COLORS {
            return Err(PaintError::invalid_argument(format!(
                "gif supports at most {GIF_MAX_OPAQUE_COLORS} opaque colors, but the frames use {color_count} \
                 (reduce colors with quantize, or export as apng)"
            )));
        }
        Ok(GifPalette { bytes, index_of })
    }

    fn color_count(&self) -> usize {
        self.index_of.len()
    }

    fn index(&self, p: &Color) -> u8 {
        if p.a < GIF_ALPHA_THRESHOLD {
            0
        } else {
            self.index_of[&[p.r, p.g, p.b]]
        }
    }
}

/// 全フレームをアニメーションGIFへ出力する。ドット絵の色を保つため減色はせず、
/// 全フレームの不透明色が255色を超える場合はエラーにする(index 0 は透明用)。
/// loops は APNG と同じく総再生回数(0=無限)。
pub fn animate_export_gif(
    project: &Project,
    path: &Path,
    scale: Option<u32>,
    loops: u32,
) -> Result<GifExportInfo> {
    let scale = validate_scale(project.width, project.height, scale.unwrap_or(1))?;
    let (w, h) = (project.width * scale, project.height * scale);
    let (gw, gh) = match (u16::try_from(w), u16::try_from(h)) {
        (Ok(gw), Ok(gh)) => (gw, gh),
        _ => return Err(PaintError::invalid_argument("gif size exceeds 65535 px")),
    };
    let repeat = match loops {
        0 => Some(gif::Repeat::Infinite),
        1 => None, // ループ拡張なし = 1回再生
        // NETSCAPE 拡張の値は「追加の繰り返し回数」
        n => Some(gif::Repeat::Finite(u16::try_from(n - 1).map_err(|_| {
            PaintError::invalid_argument("gif loops must be at most 65536")
        })?)),
    };

    let composed: Vec<Vec<Color>> = project
        .frames
        .iter()
        .map(|f| composite_layers(&f.layers, project.width, project.height))
        .collect();
    let mut warnings = Vec::new();
    if composed.iter().flatten().any(|p| p.a > 0 && p.a < 255) {
        warnings.push(format!(
            "semi-transparent pixels were thresholded at alpha {GIF_ALPHA_THRESHOLD} \
             (GIF has 1-bit transparency)"
        ));
    }
    let palette = GifPalette::build(composed.iter().flatten())?;

    let gif_err =
        |e: gif::EncodingError| PaintError::invalid_argument(format!("gif encode failed: {e}"));
    let mut out = Vec::new();
    {
        let mut encoder = gif::Encoder::new(&mut out, gw, gh, &palette.bytes).map_err(gif_err)?;
        if let Some(repeat) = repeat {
            encoder.set_repeat(repeat).map_err(gif_err)?;
        }
        for (i, (frame, pixels)) in project.frames.iter().zip(&composed).enumerate() {
            let scaled = scale_pixels(pixels, project.width, project.height, scale);
            let buffer = scaled.iter().map(|p| palette.index(p)).collect();
            // GIF の表示時間は 1/100 秒単位。2 未満は多くのビューアが 100ms に引き延ばす
            let centis = ((frame.duration_ms + 5) / 10).max(2);
            if centis * 10 != frame.duration_ms {
                warnings.push(format!(
                    "frame {} duration {}ms was rounded to {}ms (GIF uses 10ms units, minimum 20ms)",
                    i,
                    frame.duration_ms,
                    centis * 10
                ));
            }
            let gif_frame = gif::Frame {
                width: gw,
                height: gh,
                delay: centis as u16,
                dispose: gif::DisposalMethod::Background,
                transparent: Some(0),
                buffer: std::borrow::Cow::Owned(buffer),
                ..Default::default()
            };
            encoder.write_frame(&gif_frame).map_err(gif_err)?;
        }
    }
    write_file(path, &out)?;
    Ok(GifExportInfo {
        width: w,
        height: h,
        color_count: palette.color_count(),
        warnings,
    })
}
