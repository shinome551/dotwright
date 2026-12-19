use std::collections::HashMap;
use std::path::Path;

use serde::Serialize;

use crate::canvas::Layer;
use crate::color::Color;
use crate::error::{PaintError, Result};
use crate::frame::Frame;
use crate::project::Project;
use crate::region::{MirrorAxis, Rect};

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
    let (pixels, w, h, scale) = preview_pixels(project, scale, region)?;
    write_png(path, &pixels, w, h)?;
    Ok((w, h, scale))
}

/// 観察系コマンドが対象にする画素列を選ぶ。返り値は (対象名, キャンバス全体の画素列)。
/// `layer` は単一レイヤーの生の画素(表示状態・不透明度に依らない)、
/// `exclude_layers` は指定レイヤーを外した合成結果。どちらも無ければ通常の合成結果。
pub fn select_pixels(
    project: &Project,
    layer: Option<&str>,
    exclude_layers: &[String],
) -> Result<(String, Vec<Color>)> {
    if layer.is_some() && !exclude_layers.is_empty() {
        return Err(PaintError::invalid_argument(
            "exclude-layer cannot be combined with layer",
        ));
    }
    for name in exclude_layers {
        project.layer_by_name(name)?;
    }
    if let Some(name) = layer {
        project.layer_by_name(name)?;
    }
    let target = layer.unwrap_or("composite").to_string();
    let frame = project.active_frame_ref();
    Ok((target, frame_pixels(project, frame, layer, exclude_layers)))
}

/// 1フレームから `select_pixels` と同じ規則で画素列を選ぶ。
/// フレームに無いレイヤー名は、`layer` なら透明、`exclude_layers` なら外すものが無いとみなす。
pub fn frame_pixels(
    project: &Project,
    frame: &Frame,
    layer: Option<&str>,
    exclude_layers: &[String],
) -> Vec<Color> {
    let (width, height) = (project.width, project.height);
    if let Some(name) = layer {
        return frame.layers.iter().find(|l| l.name == name).map_or_else(
            || vec![Color::TRANSPARENT; (width * height) as usize],
            |l| l.pixels.clone(),
        );
    }
    if exclude_layers.is_empty() {
        return composite_layers(&frame.layers, width, height);
    }
    let kept: Vec<_> = frame
        .layers
        .iter()
        .filter(|l| !exclude_layers.contains(&l.name))
        .cloned()
        .collect();
    composite_layers(&kept, width, height)
}

/// 表示対象の画素列。region で切り抜いた場合も左上の絶対座標を持つ。
#[derive(Debug, Clone)]
pub struct View {
    pub pixels: Vec<Color>,
    pub width: u32,
    pub height: u32,
    pub x: u32,
    pub y: u32,
    /// 左右 / 上下に反転済みか(座標ラベルを元の座標で出すため)
    pub flip_x: bool,
    pub flip_y: bool,
}

impl View {
    /// 表示を反転する。元の座標は `column_coord` / `row_coord` で引ける。
    pub fn flip(&mut self, axis: MirrorAxis) {
        let w = self.width as usize;
        match axis {
            MirrorAxis::Horizontal => {
                self.pixels.chunks_mut(w).for_each(|row| row.reverse());
                self.flip_x = !self.flip_x;
            }
            MirrorAxis::Vertical => {
                self.pixels = self.pixels.chunks(w).rev().flatten().copied().collect();
                self.flip_y = !self.flip_y;
            }
        }
    }

    /// 表示の列 `i` に対応するキャンバスの x 座標。
    pub fn column_coord(&self, i: u32) -> u32 {
        self.x + if self.flip_x { self.width - 1 - i } else { i }
    }

    /// 表示の行 `j` に対応するキャンバスの y 座標。
    pub fn row_coord(&self, j: u32) -> u32 {
        self.y + if self.flip_y { self.height - 1 - j } else { j }
    }

    /// キャンバス全体の画素列から作る。`region` 指定時はその矩形に切り抜く。
    pub fn new(project: &Project, pixels: Vec<Color>, region: Option<&str>) -> Result<View> {
        Ok(match project.resolve_region(region)? {
            Some(r) => View {
                pixels: crop_pixels(&pixels, project.width, r),
                width: r.width,
                height: r.height,
                x: r.x as u32,
                y: r.y as u32,
                flip_x: false,
                flip_y: false,
            },
            None => View {
                pixels,
                width: project.width,
                height: project.height,
                x: 0,
                y: 0,
                flip_x: false,
                flip_y: false,
            },
        })
    }
}

/// preview の画素列。返り値は (pixels, out_w, out_h, scale)。
pub fn preview_pixels(
    project: &Project,
    scale: Option<u32>,
    region: Option<&str>,
) -> Result<(Vec<Color>, u32, u32, u32)> {
    preview_view(&View::new(project, composite(project), region)?, scale)
}

/// 拡大表示。返り値は (pixels, out_w, out_h, scale)。
pub fn preview_view(view: &View, scale: Option<u32>) -> Result<(Vec<Color>, u32, u32, u32)> {
    let (w, h) = (view.width, view.height);
    let scale = match scale {
        Some(s) => validate_scale(w, h, s)?,
        None => default_preview_scale(w, h),
    };
    let scaled = scale_pixels(&view.pixels, w, h, scale);
    Ok((scaled, w * scale, h * scale, scale))
}

/// preview --max-side: 長辺が max_side 以下に収まる表示を作る。小さければ収まる最大の整数倍で拡大し、
/// 大きければ整数分の1へ縮小する(確認用で export には使わない)。
/// 返り値は (pixels, out_w, out_h, scale, downscale)。
pub fn preview_fit(view: &View, max_side: u32) -> Result<(Vec<Color>, u32, u32, u32, u32)> {
    if max_side == 0 {
        return Err(PaintError::invalid_argument("max-side must be >= 1"));
    }
    let long = view.width.max(view.height);
    if long <= max_side {
        let (pixels, ow, oh, scale) = preview_view(view, Some(max_side / long))?;
        return Ok((pixels, ow, oh, scale, 1));
    }
    let d = long.div_ceil(max_side);
    let (out, ow, oh) = shrink_pixels(&view.pixels, view.width, view.height, d);
    Ok((out, ow, oh, 1, d))
}

/// 整数分の1への縮小(d×d ブロックの alpha 加重平均。端数のブロックは含む画素だけで平均する)。
/// 返り値は (pixels, out_w, out_h)。
pub fn shrink_pixels(pixels: &[Color], w: u32, h: u32, d: u32) -> (Vec<Color>, u32, u32) {
    let (ow, oh) = (w.div_ceil(d), h.div_ceil(d));
    if d == 1 {
        return (pixels.to_vec(), ow, oh);
    }
    let mut out = Vec::with_capacity((ow * oh) as usize);
    for oy in 0..oh {
        for ox in 0..ow {
            let (mut r, mut g, mut b, mut a, mut n) = (0u64, 0u64, 0u64, 0u64, 0u64);
            for y in oy * d..((oy + 1) * d).min(h) {
                for x in ox * d..((ox + 1) * d).min(w) {
                    let c = pixels[(y * w + x) as usize];
                    let ca = c.a as u64;
                    r += c.r as u64 * ca;
                    g += c.g as u64 * ca;
                    b += c.b as u64 * ca;
                    a += ca;
                    n += 1;
                }
            }
            out.push(if a == 0 {
                Color::TRANSPARENT
            } else {
                let ch = |v: u64| ((v + a / 2) / a) as u8;
                Color::rgba(ch(r), ch(g), ch(b), ((a + n / 2) / n) as u8)
            });
        }
    }
    (out, ow, oh)
}

/// 分離型ガウス畳み込み(半径 3σ で打ち切り)。画像の外は計算に含めず、重みの合計で割る。
pub(crate) fn gaussian<const N: usize>(
    src: &[[f64; N]],
    w: u32,
    h: u32,
    sigma: f64,
) -> Vec<[f64; N]> {
    let radius = (sigma * 3.0).ceil() as usize;
    let kernel: Vec<f64> = (0..=radius)
        .map(|d| (-((d * d) as f64) / (2.0 * sigma * sigma)).exp())
        .collect();
    let (w, h) = (w as usize, h as usize);
    // 1軸ぶんの畳み込み。stride は軸方向の隣への距離、n は軸の長さ、pos は軸上の位置
    let pass = |src: &[[f64; N]], stride: usize, n: usize, pos: &dyn Fn(usize) -> usize| {
        let mut out = Vec::with_capacity(src.len());
        for i in 0..src.len() {
            let p = pos(i);
            let start = i - p * stride;
            let (mut sum, mut total) = ([0.0f64; N], 0.0);
            for q in p.saturating_sub(radius)..(p + radius + 1).min(n) {
                let k = kernel[p.abs_diff(q)];
                let s = &src[start + q * stride];
                for (acc, v) in sum.iter_mut().zip(s) {
                    *acc += v * k;
                }
                total += k;
            }
            out.push(sum.map(|v| v / total));
        }
        out
    };
    let tmp = pass(src, 1, w, &|i| i % w);
    pass(&tmp, w, h, &|i| i / w)
}

/// ぼかしの強さの上限。
pub const MAX_BLUR: f64 = 32.0;

/// ガウスぼかし(`sigma` は画素単位の標準偏差)。透明画素の色は混ざらず、画像の外は計算に含めない。
pub fn blur(pixels: &[Color], w: u32, h: u32, sigma: f64) -> Result<Vec<Color>> {
    if !(sigma > 0.0 && sigma <= MAX_BLUR) {
        return Err(PaintError::invalid_argument(format!(
            "blur must be greater than 0 and at most {MAX_BLUR}, got {sigma}"
        )));
    }
    // alpha を掛けた値で平均する
    let src: Vec<[f64; 4]> = pixels
        .iter()
        .map(|c| {
            let a = c.a as f64;
            [c.r as f64 * a, c.g as f64 * a, c.b as f64 * a, a]
        })
        .collect();
    Ok(gaussian(&src, w, h, sigma)
        .into_iter()
        .map(|[r, g, b, a]| {
            let alpha = a.round() as u8;
            if alpha == 0 {
                return Color::TRANSPARENT;
            }
            let ch = |v: f64| (v / a).round() as u8;
            Color::rgba(ch(r), ch(g), ch(b), alpha)
        })
        .collect())
}

/// 画素列を輝度だけのグレーにする(alpha は保つ)。
pub fn grayscale(pixels: &mut [Color]) {
    for p in pixels {
        let l = p.luma();
        *p = Color::rgba(l, l, l, p.a);
    }
}

/// 画素列を不透明な背景色の上へ合成する(UI の背景色上での見え方を確認する用途)。
pub fn flatten(pixels: &mut [Color], background: Color) {
    for p in pixels {
        *p = p.over(background, 255);
    }
}

/// montage の配置指定。
#[derive(Debug, Clone, Copy)]
pub struct MontageLayout {
    pub scale: u32,
    /// 拡大した行の下に等倍の行を添える
    pub with_1x: bool,
    /// 1行あたりの枚数(省略時は全部を横一列)
    pub columns: Option<u32>,
    pub padding: u32,
    pub background: Option<Color>,
}

/// 複数の画像 (pixels, w, h) を格子状に並べる。セルは最大の幅・高さに揃え、各画像はセル左上に置く。
/// 返り値は (pixels, out_w, out_h, columns, rows)。
pub fn montage(
    items: &[(Vec<Color>, u32, u32)],
    layout: MontageLayout,
) -> Result<(Vec<Color>, u32, u32, u32, u32)> {
    if items.is_empty() {
        return Err(PaintError::invalid_argument("montage has no images"));
    }
    if layout.scale == 0 {
        return Err(PaintError::invalid_argument("scale must be >= 1"));
    }
    let n = items.len() as u64;
    let columns = match layout.columns {
        Some(0) => return Err(PaintError::invalid_argument("columns must be >= 1")),
        Some(c) => (c as u64).min(n),
        None => n,
    };
    let rows = n.div_ceil(columns);
    let max_w = items.iter().map(|i| i.1).max().unwrap_or(0) as u64;
    let max_h = items.iter().map(|i| i.2).max().unwrap_or(0) as u64;
    let (s, pad) = (layout.scale as u64, layout.padding as u64);
    let cell_w = max_w * s;
    let block_h = max_h * s + pad + if layout.with_1x { max_h + pad } else { 0 };
    let out_w = pad + columns * (cell_w + pad);
    let out_h = pad + rows * block_h;
    if out_w.max(out_h) > MAX_OUTPUT_LONG_EDGE {
        return Err(PaintError::invalid_argument(format!(
            "montage output {out_w}x{out_h}px exceeds long edge limit {MAX_OUTPUT_LONG_EDGE}px"
        )));
    }
    let bg = layout.background.unwrap_or(Color::TRANSPARENT);
    let mut out = vec![bg; (out_w * out_h) as usize];
    let mut put = |src: &[Color], w: u32, h: u32, ox: u64, oy: u64| {
        for y in 0..h as u64 {
            for x in 0..w as u64 {
                let c = src[(y * w as u64 + x) as usize];
                let o = ((oy + y) * out_w + ox + x) as usize;
                out[o] = c.over(out[o], 255);
            }
        }
    };
    for (i, (pixels, w, h)) in items.iter().enumerate() {
        let (col, row) = (i as u64 % columns, i as u64 / columns);
        let ox = pad + col * (cell_w + pad);
        let oy = pad + row * block_h;
        let scaled = scale_pixels(pixels, *w, *h, layout.scale);
        put(&scaled, w * layout.scale, h * layout.scale, ox, oy);
        if layout.with_1x {
            put(pixels, *w, *h, ox, oy + max_h * s + pad);
        }
    }
    Ok((out, out_w as u32, out_h as u32, columns as u32, rows as u32))
}

/// スプライトシートの配置情報。
#[derive(Debug, Clone, Copy, Serialize, PartialEq)]
pub struct SheetLayout {
    pub frame_count: usize,
    pub columns: u32,
    pub rows: u32,
    /// 出力画像サイズ(scale適用後)。
    pub width: u32,
    pub height: u32,
    pub scale: u32,
}

/// 全フレームの合成結果を左上から行優先で並べたスプライトシートを作る。
/// `columns` 省略時は全フレーム横一列。フレーム数を超える `columns` は切り詰める。
/// 端数セルは透明のまま。
pub fn sheet_pixels(project: &Project, columns: Option<u32>) -> Result<(Vec<Color>, u32, u32)> {
    let frame_count = project.frames.len() as u32;
    let columns = match columns {
        Some(0) => return Err(PaintError::invalid_argument("columns must be >= 1")),
        Some(c) => c.min(frame_count),
        None => frame_count,
    };
    let rows = frame_count.div_ceil(columns);
    let (fw, fh) = (project.width, project.height);
    let (sheet_w, sheet_h) = (fw * columns, fh * rows);
    let mut out = vec![Color::TRANSPARENT; (sheet_w as u64 * sheet_h as u64) as usize];
    for (i, frame) in project.frames.iter().enumerate() {
        let composed = composite_layers(&frame.layers, fw, fh);
        let (cell_x, cell_y) = (i as u32 % columns, i as u32 / columns);
        for y in 0..fh as usize {
            let src = y * fw as usize;
            let dst = (cell_y as usize * fh as usize + y) * sheet_w as usize
                + cell_x as usize * fw as usize;
            out[dst..dst + fw as usize].copy_from_slice(&composed[src..src + fw as usize]);
        }
    }
    Ok((out, columns, rows))
}

/// スプライトシートを PNG 出力する。
pub fn sheet_export_png(
    project: &Project,
    path: &Path,
    columns: Option<u32>,
    scale: Option<u32>,
) -> Result<SheetLayout> {
    let (bytes, layout) = sheet_encode_png(project, columns, scale)?;
    if let Some(dir) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
        std::fs::create_dir_all(dir)?;
    }
    std::fs::write(path, bytes)?;
    Ok(layout)
}

/// スプライトシートを PNG バイト列にエンコードする(MCPのbase64返却用)。
pub fn sheet_encode_png(
    project: &Project,
    columns: Option<u32>,
    scale: Option<u32>,
) -> Result<(Vec<u8>, SheetLayout)> {
    let (pixels, columns, rows) = sheet_pixels(project, columns)?;
    let (sheet_w, sheet_h) = (project.width * columns, project.height * rows);
    let scale = validate_scale(sheet_w, sheet_h, scale.unwrap_or(1))?;
    let scaled = scale_pixels(&pixels, sheet_w, sheet_h, scale);
    let (w, h) = (sheet_w * scale, sheet_h * scale);
    let bytes = encode_png(&scaled, w, h)?;
    Ok((
        bytes,
        SheetLayout {
            frame_count: project.frames.len(),
            columns,
            rows,
            width: w,
            height: h,
            scale,
        },
    ))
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
        let mut raw = Vec::with_capacity(scaled.len() * 4);
        for p in &scaled {
            raw.extend_from_slice(&[p.r, p.g, p.b, p.a]);
        }
        writer.write_image_data(&raw).map_err(apng_err)?;
    }
    writer.finish().map_err(apng_err)?;
    if let Some(dir) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
        std::fs::create_dir_all(dir)?;
    }
    std::fs::write(path, out)?;
    Ok((w, h))
}

/// GIF の透明判定しきい値: これ未満のアルファは透明、以上は不透明として RGB を使う。
pub const GIF_ALPHA_THRESHOLD: u8 = 128;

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
    // 出現順に色を登録して決定的なパレットにする
    let mut index_of: HashMap<[u8; 3], u8> = HashMap::new();
    let mut palette = vec![0u8, 0, 0];
    let mut color_count = 0usize;
    for p in composed.iter().flatten() {
        if p.a < GIF_ALPHA_THRESHOLD || index_of.contains_key(&[p.r, p.g, p.b]) {
            continue;
        }
        color_count += 1;
        if color_count <= 255 {
            index_of.insert([p.r, p.g, p.b], color_count as u8);
            palette.extend_from_slice(&[p.r, p.g, p.b]);
        } else {
            // 超過分も数えて報告するため、登録はせず重複判定用にだけ入れる
            index_of.insert([p.r, p.g, p.b], 0);
        }
    }
    if color_count > 255 {
        return Err(PaintError::invalid_argument(format!(
            "gif supports at most 255 opaque colors, but the frames use {color_count} \
             (reduce colors with quantize, or export as apng)"
        )));
    }

    let gif_err =
        |e: gif::EncodingError| PaintError::invalid_argument(format!("gif encode failed: {e}"));
    let mut out = Vec::new();
    {
        let mut encoder = gif::Encoder::new(&mut out, gw, gh, &palette).map_err(gif_err)?;
        if let Some(repeat) = repeat {
            encoder.set_repeat(repeat).map_err(gif_err)?;
        }
        for (i, (frame, pixels)) in project.frames.iter().zip(&composed).enumerate() {
            let scaled = scale_pixels(pixels, project.width, project.height, scale);
            let buffer: Vec<u8> = scaled
                .iter()
                .map(|p| {
                    if p.a < GIF_ALPHA_THRESHOLD {
                        0
                    } else {
                        index_of[&[p.r, p.g, p.b]]
                    }
                })
                .collect();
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
    if let Some(dir) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
        std::fs::create_dir_all(dir)?;
    }
    std::fs::write(path, out)?;
    Ok(GifExportInfo {
        width: w,
        height: h,
        color_count,
        warnings,
    })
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
            preview_png(&p, &path, None, Some("nope"))
                .unwrap_err()
                .code(),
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
    fn sheet_lays_frames_row_major() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("sheet.png");
        let mut p = Project::new(2, 1, None).unwrap();
        p.layers[0].pixels[0] = R; // frame 0
        p.frame_add(None, None, None).unwrap();
        p.layers[0].pixels[0] = B; // frame 1
        p.frame_add(None, None, None).unwrap(); // frame 2 (透明)
                                                // 2列 → 2行、最終セルは空き(透明)
        let layout = sheet_export_png(&p, &path, Some(2), None).unwrap();
        assert_eq!(layout.frame_count, 3);
        assert_eq!((layout.columns, layout.rows), (2, 2));
        assert_eq!((layout.width, layout.height), (4, 2));
        let (w, h, pixels) = read_png(&path);
        assert_eq!((w, h), (4, 2));
        assert_eq!(pixels[0], R); // frame 0 左上
        assert_eq!(pixels[2], B); // frame 1 左上
        assert_eq!(pixels[4], T); // frame 2 左上(2行目)
        assert_eq!(pixels[6], T); // 空きセル
    }

    #[test]
    fn sheet_defaults_to_single_row_and_clamps_columns() {
        let mut p = Project::new(2, 1, None).unwrap();
        p.frame_add(None, None, None).unwrap();
        let (_, columns, rows) = sheet_pixels(&p, None).unwrap();
        assert_eq!((columns, rows), (2, 1));
        let (_, columns, rows) = sheet_pixels(&p, Some(10)).unwrap();
        assert_eq!((columns, rows), (2, 1)); // フレーム数へ切り詰め
        assert_eq!(
            sheet_pixels(&p, Some(0)).unwrap_err().code(),
            "INVALID_ARGUMENT"
        );
    }

    #[test]
    fn sheet_scale_applies_to_whole_sheet() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("sheet-scaled.png");
        let mut p = Project::new(2, 2, None).unwrap();
        p.frame_add(None, None, None).unwrap();
        let layout = sheet_export_png(&p, &path, None, Some(3)).unwrap();
        assert_eq!((layout.width, layout.height), (12, 6));
        assert_eq!(layout.scale, 3);
    }

    #[test]
    fn apng_holds_all_frames_with_delay() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("anim.png");
        let mut p = Project::new(2, 1, None).unwrap();
        p.layers[0].pixels[0] = R;
        p.frame_add(None, None, Some(200)).unwrap();
        p.layers[0].pixels[0] = B;
        let (w, h) = animate_export_png(&p, &path, Some(2), 0).unwrap();
        assert_eq!((w, h), (4, 2));
        // デコードして2フレーム・delay・ピクセルを確認する
        let decoder = png::Decoder::new(std::fs::File::open(&path).unwrap());
        let mut reader = decoder.read_info().unwrap();
        let actl = reader.info().animation_control.expect("animated png");
        assert_eq!(actl.num_frames, 2);
        assert_eq!(actl.num_plays, 0); // 無限ループ
        let mut buf = vec![0; reader.output_buffer_size()];
        reader.next_frame(&mut buf).unwrap();
        assert_eq!(&buf[0..4], &[255, 0, 0, 255]); // frame 0 = R
        let fctl = reader.info().frame_control.expect("frame control");
        assert_eq!(fctl.delay_num, 100); // frame 0 は既定 100ms
        assert_eq!(fctl.delay_den, 1000);
        reader.next_frame(&mut buf).unwrap();
        assert_eq!(&buf[0..4], &[0, 0, 255, 255]); // frame 1 = B
        let fctl = reader.info().frame_control.expect("frame control");
        assert_eq!(fctl.delay_num, 200);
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
