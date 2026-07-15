//! paint MCPサーバ本体。CLIと同じコマンド体系をツールとして公開する。
//!
//! 状態管理(design.md §6.4 / extend.md §10):
//! * Projectはメモリ保持し、変更系操作の成功ごとにファイルへ保存する。
//! * 操作が失敗したときはメモリ上のProjectを破棄し、次の操作でディスクの
//!   最終保存状態から再読込する(CLIの「失敗時は保存しない」と同じ意味論)。
//! * preview / diff の画像はファイルを介さずbase64 PNGで返す。

use std::path::PathBuf;
use std::sync::{Mutex, MutexGuard};

use base64::Engine as _;
use paint_core::analyze::{self, layer_infos};
use paint_core::draw::{self, PaintMode};
use paint_core::oplog::{self, LogEntry};
use paint_core::project::FORMAT_VERSION;
use paint_core::region::{self, MirrorAxis, Rect, Rotation};
use paint_core::{diff, render, Color, PaintError, PaletteMode, Project};
use rmcp::handler::server::wrapper::Parameters;
use rmcp::model::{CallToolResult, ContentBlock};
use rmcp::{tool, tool_handler, tool_router, ErrorData, ServerHandler};
use serde_json::{json, Value};

use crate::args::*;

pub struct PaintServer {
    file: PathBuf,
    project: Mutex<Option<Project>>,
}

/// ツール応答: 成功。CLIの `data` 相当をstructured contentとして返す。
fn ok(data: Value) -> CallToolResult {
    CallToolResult::structured(data)
}

/// ツール応答: 失敗。CLIの `error` 相当(code / message)を返す。
fn err(e: PaintError) -> CallToolResult {
    CallToolResult::structured_error(json!({ "code": e.code(), "message": e.to_string() }))
}

/// 成功応答にbase64 PNG画像を添付する。
fn ok_with_png(data: Value, png: Vec<u8>) -> CallToolResult {
    let mut result = ok(data);
    let b64 = base64::engine::general_purpose::STANDARD.encode(png);
    result.content.push(ContentBlock::image(b64, "image/png"));
    result
}

impl PaintServer {
    pub fn new(file: PathBuf) -> Self {
        Self {
            file,
            project: Mutex::new(None),
        }
    }

    /// ロック取得。パニックでポイズンされていたらメモリ状態を信用せず破棄する
    /// (次の操作でディスクから再読込される)。
    fn lock(&self) -> MutexGuard<'_, Option<Project>> {
        match self.project.lock() {
            Ok(guard) => guard,
            Err(poisoned) => {
                self.project.clear_poison();
                let mut guard = poisoned.into_inner();
                *guard = None;
                guard
            }
        }
    }

    /// メモリ上のProjectを返す。未ロードならファイルから読み込む。
    fn ensure<'a>(&self, guard: &'a mut Option<Project>) -> paint_core::Result<&'a mut Project> {
        if guard.is_none() {
            if !self.file.exists() {
                return Err(PaintError::FileNotFound {
                    path: format!("{} (use the 'new' tool to create it)", self.file.display()),
                });
            }
            *guard = Some(Project::load(&self.file)?);
        }
        Ok(guard.as_mut().expect("loaded above"))
    }

    /// 読み取り専用ツール: 保存せず、undo履歴にも乗せない。
    fn read<F>(&self, f: F) -> Result<CallToolResult, ErrorData>
    where
        F: FnOnce(&Project) -> paint_core::Result<CallToolResult>,
    {
        let mut guard = self.lock();
        let project = match self.ensure(&mut guard) {
            Ok(p) => p,
            Err(e) => return Ok(err(e)),
        };
        Ok(f(project).unwrap_or_else(err))
    }

    /// 変更系ツール: 操作前スナップショットとの差分をundoへ積み、成功時のみ保存する。
    /// 失敗時(保存失敗含む)はメモリを破棄してディスクの最終保存状態へ戻す。
    fn mutate<F>(&self, f: F) -> Result<CallToolResult, ErrorData>
    where
        F: FnOnce(&mut Project, &mut Vec<String>) -> paint_core::Result<Value>,
    {
        let mut guard = self.lock();
        let project = match self.ensure(&mut guard) {
            Ok(p) => p,
            Err(e) => return Ok(err(e)),
        };
        let before = project.take_snapshot();
        let mut warnings = Vec::new();
        let result = f(project, &mut warnings).and_then(|data| {
            project.record_history(before);
            project.save(&self.file)?;
            Ok(data)
        });
        match result {
            Ok(mut data) => {
                if let Value::Object(map) = &mut data {
                    map.insert("undo_depth".into(), json!(project.history.undo.len()));
                    if !warnings.is_empty() {
                        map.insert("warnings".into(), json!(warnings));
                    }
                }
                Ok(ok(data))
            }
            Err(e) => {
                *guard = None;
                Ok(err(e))
            }
        }
    }

    /// undo / redo / checkpoint など履歴スタック自身を操作するツール:
    /// undo履歴には乗せず、成功時のみ保存する。失敗時はメモリを破棄する。
    fn mutate_no_history<F>(&self, f: F) -> Result<CallToolResult, ErrorData>
    where
        F: FnOnce(&mut Project) -> paint_core::Result<Value>,
    {
        let mut guard = self.lock();
        let project = match self.ensure(&mut guard) {
            Ok(p) => p,
            Err(e) => return Ok(err(e)),
        };
        let result = f(project).and_then(|data| {
            project.save(&self.file)?;
            Ok(data)
        });
        match result {
            Ok(data) => Ok(ok(data)),
            Err(e) => {
                *guard = None;
                Ok(err(e))
            }
        }
    }
}

/// 描画色の解決 + パレット制約チェック(limited=警告 / locked=エラー)。
fn resolve_draw_color(
    project: &Project,
    spec: &str,
    warnings: &mut Vec<String>,
) -> paint_core::Result<Color> {
    let color = project.resolve_color(spec)?;
    if let Some(w) = project.check_palette_constraint(color)? {
        warnings.push(w);
    }
    Ok(color)
}

/// 変更系描画コマンドの共通応答データ。
fn changed_data(project: &Project, changed: u64) -> Value {
    json!({
        "changed_pixels": changed,
        "layer": project.active_layer_ref().name,
    })
}

fn paint_mode(blend: bool) -> PaintMode {
    if blend {
        PaintMode::Blend
    } else {
        PaintMode::Replace
    }
}

/// mirror / recolor / rotate の領域引数: 4つ全部指定か全部省略のみ許す。
fn optional_rect(
    x: Option<i64>,
    y: Option<i64>,
    width: Option<u32>,
    height: Option<u32>,
) -> paint_core::Result<Option<Rect>> {
    match (x, y, width, height) {
        (Some(x), Some(y), Some(w), Some(h)) => Ok(Some(Rect::new(x, y, w, h))),
        (None, None, None, None) => Ok(None),
        _ => Err(PaintError::invalid_argument(
            "specify all of x / y / width / height, or none of them",
        )),
    }
}

/// `region: <名前>` と座標指定の排他解決。どちらも省略可(None)。
fn named_or_coords_rect(
    project: &Project,
    region: Option<&str>,
    x: Option<i64>,
    y: Option<i64>,
    width: Option<u32>,
    height: Option<u32>,
) -> paint_core::Result<Option<Rect>> {
    match (region, optional_rect(x, y, width, height)?) {
        (Some(name), None) => Ok(Some(project.named_region(name)?.rect())),
        (Some(_), Some(_)) => Err(PaintError::invalid_argument(
            "region cannot be combined with x / y / width / height",
        )),
        (None, rect) => Ok(rect),
    }
}

// ---- 操作本体(直接ツールと batch の両方から呼ぶ) ----

fn op_draw_pixel(
    p: &mut Project,
    a: DrawPixelArgs,
    warnings: &mut Vec<String>,
) -> paint_core::Result<Value> {
    let color = resolve_draw_color(p, &a.color, warnings)?;
    let (w, h) = (p.width, p.height);
    let changed = draw::set_pixel(
        p.active_layer_mut(),
        w,
        h,
        a.x,
        a.y,
        color,
        paint_mode(a.blend),
    )?;
    Ok(changed_data(p, changed))
}

fn op_draw_line(
    p: &mut Project,
    a: DrawLineArgs,
    warnings: &mut Vec<String>,
) -> paint_core::Result<Value> {
    let color = resolve_draw_color(p, &a.color, warnings)?;
    let (w, h) = (p.width, p.height);
    let changed = draw::draw_line(
        p.active_layer_mut(),
        w,
        h,
        a.x1,
        a.y1,
        a.x2,
        a.y2,
        color,
        paint_mode(a.blend),
    )?;
    Ok(changed_data(p, changed))
}

fn op_draw_rect(
    p: &mut Project,
    a: DrawRectArgs,
    warnings: &mut Vec<String>,
) -> paint_core::Result<Value> {
    let color = resolve_draw_color(p, &a.color, warnings)?;
    let (w, h) = (p.width, p.height);
    let changed = draw::draw_rect(
        p.active_layer_mut(),
        w,
        h,
        a.x,
        a.y,
        a.width,
        a.height,
        color,
        a.fill,
        paint_mode(a.blend),
    )?;
    Ok(changed_data(p, changed))
}

fn op_fill(p: &mut Project, a: FillArgs, warnings: &mut Vec<String>) -> paint_core::Result<Value> {
    let color = resolve_draw_color(p, &a.color, warnings)?;
    let (w, h) = (p.width, p.height);
    let changed = draw::flood_fill(p.active_layer_mut(), w, h, a.x, a.y, color)?;
    Ok(changed_data(p, changed))
}

fn op_region_copy(p: &mut Project, a: RegionCopyArgs, mv: bool) -> paint_core::Result<Value> {
    let (w, h) = (p.width, p.height);
    let rect = named_or_coords_rect(p, a.region.as_deref(), a.x, a.y, a.width, a.height)?
        .ok_or_else(|| {
            PaintError::invalid_argument("specify region or all of x / y / width / height")
        })?;
    let changed = if mv {
        region::move_rect(p.active_layer_mut(), w, h, rect, a.to_x, a.to_y)?
    } else {
        region::copy(p.active_layer_mut(), w, h, rect, a.to_x, a.to_y)?
    };
    Ok(changed_data(p, changed))
}

fn op_region_mirror(p: &mut Project, a: RegionMirrorArgs) -> paint_core::Result<Value> {
    let rect = named_or_coords_rect(p, a.region.as_deref(), a.x, a.y, a.width, a.height)?;
    let axis = match a.axis {
        AxisArg::H => MirrorAxis::Horizontal,
        AxisArg::V => MirrorAxis::Vertical,
    };
    let (w, h) = (p.width, p.height);
    let changed = region::mirror(p.active_layer_mut(), w, h, axis, rect)?;
    Ok(changed_data(p, changed))
}

fn op_region_recolor(
    p: &mut Project,
    a: RegionRecolorArgs,
    warnings: &mut Vec<String>,
) -> paint_core::Result<Value> {
    let rect = named_or_coords_rect(p, a.region.as_deref(), a.x, a.y, a.width, a.height)?;
    // from は既存ピクセルの照合対象なので制約チェックは to のみ
    let from = p.resolve_color(&a.from_color)?;
    let to = resolve_draw_color(p, &a.to_color, warnings)?;
    let (w, h) = (p.width, p.height);
    let changed = region::recolor(p.active_layer_mut(), w, h, from, to, rect)?;
    Ok(changed_data(p, changed))
}

fn op_region_rotate(p: &mut Project, a: RegionRotateArgs) -> paint_core::Result<Value> {
    let rect = named_or_coords_rect(p, a.region.as_deref(), a.x, a.y, a.width, a.height)?;
    let rotation = Rotation::from_degrees(a.degrees)?;
    let (w, h) = (p.width, p.height);
    let changed = region::rotate(p.active_layer_mut(), w, h, rotation, rect)?;
    Ok(changed_data(p, changed))
}

fn op_region_scale(p: &mut Project, a: RegionScaleArgs) -> paint_core::Result<Value> {
    let src = named_or_coords_rect(p, a.region.as_deref(), a.x, a.y, a.width, a.height)?
        .ok_or_else(|| {
            PaintError::invalid_argument("specify region or all of x / y / width / height")
        })?;
    let (w, h) = (p.width, p.height);
    let changed = region::scale(
        p.active_layer_mut(),
        w,
        h,
        src,
        a.to_x,
        a.to_y,
        a.to_width,
        a.to_height,
    )?;
    Ok(changed_data(p, changed))
}

fn op_quantize(p: &mut Project, a: QuantizeArgs) -> paint_core::Result<Value> {
    let rect = named_or_coords_rect(p, a.region.as_deref(), a.x, a.y, a.width, a.height)?;
    let (w, h) = (p.width, p.height);
    let palette = p.palette.clone();
    let changed = paint_core::palette::quantize(p.active_layer_mut(), w, h, &palette, rect)?;
    let mut data = changed_data(p, changed);
    data["palette_size"] = json!(palette.len());
    Ok(data)
}

fn op_region_define(p: &mut Project, a: RegionDefineArgs) -> paint_core::Result<Value> {
    let region = p.region_define(&a.name, a.x, a.y, a.width, a.height)?;
    Ok(json!({ "region": region }))
}

fn op_region_undefine(p: &mut Project, a: NameArgs) -> paint_core::Result<Value> {
    p.region_undefine(&a.name)?;
    Ok(json!({
        "removed": a.name,
        "regions": p.regions.iter().map(|r| &r.name).collect::<Vec<_>>(),
    }))
}

fn op_layer_add(p: &mut Project, a: LayerAddArgs) -> paint_core::Result<Value> {
    let layer = p.add_layer(&a.name, a.index)?;
    let (id, name) = (layer.id, layer.name.clone());
    let index = p.layer_index_by_name(&name)?;
    Ok(json!({ "layer": name, "id": id, "index": index, "active": true }))
}

fn op_layer_select(p: &mut Project, a: NameArgs) -> paint_core::Result<Value> {
    p.select_layer(&a.name)?;
    Ok(json!({ "active_layer": a.name }))
}

fn op_layer_visible(p: &mut Project, a: NameArgs, visible: bool) -> paint_core::Result<Value> {
    p.set_layer_visible(&a.name, visible)?;
    Ok(json!({ "layer": a.name, "visible": visible }))
}

fn op_layer_describe(p: &mut Project, a: LayerDescribeArgs) -> paint_core::Result<Value> {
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

fn op_layer_remove(p: &mut Project, a: NameArgs) -> paint_core::Result<Value> {
    p.remove_layer(&a.name)?;
    Ok(json!({ "removed": a.name, "active_layer": p.active_layer_ref().name }))
}

fn op_layer_merge(p: &mut Project, a: LayerMergeArgs) -> paint_core::Result<Value> {
    p.merge_layer(&a.name, &a.into)?;
    Ok(json!({
        "merged": a.name,
        "into": a.into,
        "active_layer": p.active_layer_ref().name,
    }))
}

fn op_palette_add(p: &mut Project, a: PaletteAddArgs) -> paint_core::Result<Value> {
    let color = Color::parse(&a.color)?;
    p.palette_add(&a.name, color)?;
    Ok(json!({ "name": a.name, "color": color.to_hex() }))
}

fn op_palette_remove(p: &mut Project, a: NameArgs) -> paint_core::Result<Value> {
    p.palette_remove(&a.name)?;
    Ok(json!({ "removed": a.name }))
}

fn op_frame_add(p: &mut Project, a: FrameAddArgs) -> paint_core::Result<Value> {
    let index = p.frame_add(a.index, a.copy_from, a.duration_ms)?;
    Ok(json!({
        "frame": index,
        "frame_count": p.frames.len(),
        "duration_ms": p.frames[index].duration_ms,
        "copied_from": a.copy_from,
        "active": true,
    }))
}

fn op_frame_select(p: &mut Project, a: FrameIndexArgs) -> paint_core::Result<Value> {
    p.frame_select(a.index)?;
    Ok(json!({ "active_frame": a.index }))
}

fn op_frame_remove(p: &mut Project, a: FrameIndexArgs) -> paint_core::Result<Value> {
    p.frame_remove(a.index)?;
    Ok(json!({
        "removed": a.index,
        "frame_count": p.frames.len(),
        "active_frame": p.active_frame_index(),
    }))
}

fn op_frame_move(p: &mut Project, a: FrameMoveArgs) -> paint_core::Result<Value> {
    p.frame_move(a.index, a.to)?;
    Ok(json!({
        "moved": a.index,
        "to": a.to,
        "active_frame": p.active_frame_index(),
    }))
}

fn op_frame_duration(p: &mut Project, a: FrameDurationArgs) -> paint_core::Result<Value> {
    p.frame_set_duration(a.index, a.ms)?;
    let index = a.index.unwrap_or_else(|| p.active_frame_index());
    Ok(json!({ "frame": index, "duration_ms": a.ms }))
}

/// batch内の1操作をディスパッチする。CLIのbatchスクリプトと同じコマンド名を受ける。
fn exec_batch_op(
    p: &mut Project,
    command: &str,
    args: serde_json::Map<String, Value>,
    warnings: &mut Vec<String>,
) -> paint_core::Result<Value> {
    fn de<T: serde::de::DeserializeOwned>(
        args: serde_json::Map<String, Value>,
    ) -> paint_core::Result<T> {
        serde_json::from_value(Value::Object(args))
            .map_err(|e| PaintError::invalid_argument(format!("invalid args: {e}")))
    }
    match command {
        "draw.pixel" => op_draw_pixel(p, de(args)?, warnings),
        "draw.line" => op_draw_line(p, de(args)?, warnings),
        "draw.rect" => op_draw_rect(p, de(args)?, warnings),
        "fill" => op_fill(p, de(args)?, warnings),
        "region.copy" => op_region_copy(p, de(args)?, false),
        "region.move" => op_region_copy(p, de(args)?, true),
        "region.mirror" => op_region_mirror(p, de(args)?),
        "region.recolor" => op_region_recolor(p, de(args)?, warnings),
        "region.rotate" => op_region_rotate(p, de(args)?),
        "region.scale" => op_region_scale(p, de(args)?),
        "quantize" => op_quantize(p, de(args)?),
        "region.define" => op_region_define(p, de(args)?),
        "region.undefine" => op_region_undefine(p, de(args)?),
        "layer.add" => op_layer_add(p, de(args)?),
        "layer.select" => op_layer_select(p, de(args)?),
        "layer.show" => op_layer_visible(p, de(args)?, true),
        "layer.hide" => op_layer_visible(p, de(args)?, false),
        "layer.describe" => op_layer_describe(p, de(args)?),
        "layer.remove" => op_layer_remove(p, de(args)?),
        "layer.merge" => op_layer_merge(p, de(args)?),
        "palette.add" => op_palette_add(p, de(args)?),
        "palette.remove" => op_palette_remove(p, de(args)?),
        "frame.add" => op_frame_add(p, de(args)?),
        "frame.select" => op_frame_select(p, de(args)?),
        "frame.remove" => op_frame_remove(p, de(args)?),
        "frame.move" => op_frame_move(p, de(args)?),
        "frame.duration" => op_frame_duration(p, de(args)?),
        _ => Err(PaintError::invalid_argument(format!(
            "unknown or not allowed batch command: {command} \
             (only draw / fill / region / layer / palette.add / palette.remove / frame / quantize)"
        ))),
    }
}

#[tool_router]
impl PaintServer {
    #[tool(
        name = "new",
        description = "プロジェクトファイルを新規作成する(既存ファイルはforce指定時のみ上書き)"
    )]
    fn new_project(&self, Parameters(a): Parameters<NewArgs>) -> Result<CallToolResult, ErrorData> {
        let mut guard = self.lock();
        let run = || -> paint_core::Result<(Project, Value)> {
            if self.file.exists() && !a.force {
                return Err(PaintError::invalid_argument(format!(
                    "file already exists: {} (use force to overwrite)",
                    self.file.display()
                )));
            }
            let background = a.background.as_deref().map(Color::parse).transpose()?;
            let mut project = Project::new(a.width, a.height, background)?;
            project.save(&self.file)?;
            let data = json!({
                "file": self.file.display().to_string(),
                "width": project.width,
                "height": project.height,
                "layers": ["background"],
            });
            Ok((project, data))
        };
        match run() {
            Ok((project, data)) => {
                *guard = Some(project);
                Ok(ok(data))
            }
            Err(e) => Ok(err(e)),
        }
    }

    #[tool(description = "プロジェクトの概要(サイズ・レイヤー・パレット・履歴)を返す")]
    fn info(&self) -> Result<CallToolResult, ErrorData> {
        self.read(|p| {
            Ok(ok(json!({
                "format_version": FORMAT_VERSION,
                "file": self.file.display().to_string(),
                "width": p.width,
                "height": p.height,
                "frame_count": p.frames.len(),
                "active_frame": p.active_frame_index(),
                "frames": p.frame_list(),
                "active_layer": p.active_layer_ref().name,
                "layers": layer_infos(p),
                "palette": p.palette,
                "palette_mode": p.palette_mode.as_str(),
                "regions": p.regions,
                "history": {
                    "undo_depth": p.history.undo.len(),
                    "redo_depth": p.history.redo.len(),
                    "limit": p.history.history_limit,
                    "checkpoints": p.history.checkpoints.keys().collect::<Vec<_>>(),
                },
                "metadata": p.metadata,
            })))
        })
    }

    #[tool(description = "透明レイヤーを追加してアクティブにする(既定は最上層)")]
    fn layer_add(
        &self,
        Parameters(a): Parameters<LayerAddArgs>,
    ) -> Result<CallToolResult, ErrorData> {
        self.mutate(|p, _| op_layer_add(p, a))
    }

    #[tool(description = "アクティブレイヤーを切り替える")]
    fn layer_select(
        &self,
        Parameters(a): Parameters<NameArgs>,
    ) -> Result<CallToolResult, ErrorData> {
        self.mutate(|p, _| op_layer_select(p, a))
    }

    #[tool(description = "レイヤー一覧(メタデータ含む)を返す")]
    fn layer_list(&self) -> Result<CallToolResult, ErrorData> {
        self.read(|p| Ok(ok(json!({ "layers": layer_infos(p) }))))
    }

    #[tool(description = "レイヤーを表示状態にする")]
    fn layer_show(&self, Parameters(a): Parameters<NameArgs>) -> Result<CallToolResult, ErrorData> {
        self.mutate(|p, _| op_layer_visible(p, a, true))
    }

    #[tool(description = "レイヤーを非表示にする")]
    fn layer_hide(&self, Parameters(a): Parameters<NameArgs>) -> Result<CallToolResult, ErrorData> {
        self.mutate(|p, _| op_layer_visible(p, a, false))
    }

    #[tool(description = "レイヤーの意味タグ・説明を登録/更新する(空文字でクリア)")]
    fn layer_describe(
        &self,
        Parameters(a): Parameters<LayerDescribeArgs>,
    ) -> Result<CallToolResult, ErrorData> {
        self.mutate(|p, _| op_layer_describe(p, a))
    }

    #[tool(description = "レイヤーを削除する(最後の1枚は削除不可)")]
    fn layer_remove(
        &self,
        Parameters(a): Parameters<NameArgs>,
    ) -> Result<CallToolResult, ErrorData> {
        self.mutate(|p, _| op_layer_remove(p, a))
    }

    #[tool(description = "レイヤーを下のレイヤーへ合成して削除する")]
    fn layer_merge(
        &self,
        Parameters(a): Parameters<LayerMergeArgs>,
    ) -> Result<CallToolResult, ErrorData> {
        self.mutate(|p, _| op_layer_merge(p, a))
    }

    #[tool(description = "アクティブレイヤーに1ピクセル描画する")]
    fn draw_pixel(
        &self,
        Parameters(a): Parameters<DrawPixelArgs>,
    ) -> Result<CallToolResult, ErrorData> {
        self.mutate(|p, w| op_draw_pixel(p, a, w))
    }

    #[tool(description = "アクティブレイヤーにBresenham線分を描画する")]
    fn draw_line(
        &self,
        Parameters(a): Parameters<DrawLineArgs>,
    ) -> Result<CallToolResult, ErrorData> {
        self.mutate(|p, w| op_draw_line(p, a, w))
    }

    #[tool(description = "アクティブレイヤーに矩形を描画する(既定は1px枠線)")]
    fn draw_rect(
        &self,
        Parameters(a): Parameters<DrawRectArgs>,
    ) -> Result<CallToolResult, ErrorData> {
        self.mutate(|p, w| op_draw_rect(p, a, w))
    }

    #[tool(description = "flood fill(開始点と同色の4連結領域を置換)")]
    fn fill(&self, Parameters(a): Parameters<FillArgs>) -> Result<CallToolResult, ErrorData> {
        self.mutate(|p, w| op_fill(p, a, w))
    }

    #[tool(description = "矩形領域を複製する(重なり安全)")]
    fn region_copy(
        &self,
        Parameters(a): Parameters<RegionCopyArgs>,
    ) -> Result<CallToolResult, ErrorData> {
        self.mutate(|p, _| op_region_copy(p, a, false))
    }

    #[tool(description = "矩形領域を移動する(移動元は透明化)")]
    fn region_move(
        &self,
        Parameters(a): Parameters<RegionCopyArgs>,
    ) -> Result<CallToolResult, ErrorData> {
        self.mutate(|p, _| op_region_copy(p, a, true))
    }

    #[tool(description = "領域を反転する(領域省略時はレイヤー全体)")]
    fn region_mirror(
        &self,
        Parameters(a): Parameters<RegionMirrorArgs>,
    ) -> Result<CallToolResult, ErrorData> {
        self.mutate(|p, _| op_region_mirror(p, a))
    }

    #[tool(description = "領域内の完全一致色を置換する(領域省略時はレイヤー全体)")]
    fn region_recolor(
        &self,
        Parameters(a): Parameters<RegionRecolorArgs>,
    ) -> Result<CallToolResult, ErrorData> {
        self.mutate(|p, w| op_region_recolor(p, a, w))
    }

    #[tool(description = "領域を時計回りに回転する(90/180/270度。領域省略時はレイヤー全体)")]
    fn region_rotate(
        &self,
        Parameters(a): Parameters<RegionRotateArgs>,
    ) -> Result<CallToolResult, ErrorData> {
        self.mutate(|p, _| op_region_rotate(p, a))
    }

    #[tool(
        description = "矩形領域をnearest neighborで任意サイズに拡縮し、to_x/to_yへ配置する(移動元は保持。宛先が収まらない場合はエラー)"
    )]
    fn region_scale(
        &self,
        Parameters(a): Parameters<RegionScaleArgs>,
    ) -> Result<CallToolResult, ErrorData> {
        self.mutate(|p, _| op_region_scale(p, a))
    }

    #[tool(
        description = "領域内(省略時はレイヤー全体)の不透明ピクセルをパレット最近傍色(RGB距離)へ置換する減色。完全透明は保持"
    )]
    fn quantize(&self, Parameters(a): Parameters<QuantizeArgs>) -> Result<CallToolResult, ErrorData> {
        self.mutate(|p, _| op_quantize(p, a))
    }

    #[tool(
        description = "名前付きregion(意味的領域のbbox)を登録する(同名は上書き)。以後 region 引数で参照できる。undo対象外"
    )]
    fn region_define(
        &self,
        Parameters(a): Parameters<RegionDefineArgs>,
    ) -> Result<CallToolResult, ErrorData> {
        // checkpoint_save と同様の履歴外メタデータ操作
        self.mutate_no_history(|p| op_region_define(p, a))
    }

    #[tool(description = "登録済みの名前付きregion一覧を返す")]
    fn region_list(&self) -> Result<CallToolResult, ErrorData> {
        self.read(|p| Ok(ok(json!({ "regions": p.regions }))))
    }

    #[tool(description = "名前付きregionを削除する(undo対象外)")]
    fn region_undefine(
        &self,
        Parameters(a): Parameters<NameArgs>,
    ) -> Result<CallToolResult, ErrorData> {
        self.mutate_no_history(|p| op_region_undefine(p, a))
    }

    #[tool(description = "指定位置の色を返す(layer省略時は合成結果)")]
    fn get_pixel(
        &self,
        Parameters(a): Parameters<GetPixelArgs>,
    ) -> Result<CallToolResult, ErrorData> {
        self.read(|p| {
            let (color, target) = match &a.layer {
                Some(name) => {
                    let layer = p.layer_by_name(name)?;
                    (
                        draw::get_pixel(layer, p.width, p.height, a.x, a.y)?,
                        name.clone(),
                    )
                }
                None => {
                    draw::check_point(p.width, p.height, a.x, a.y)?;
                    let color = render::composite_pixel(&p.layers, p.width, a.x as u32, a.y as u32);
                    (color, "composite".to_string())
                }
            };
            Ok(ok(json!({
                "x": a.x,
                "y": a.y,
                "target": target,
                "color": color.to_hex(),
                "palette_name": paint_core::palette::name_of(&p.palette, color),
                "palette_index": paint_core::palette::index_of(&p.palette, color),
            })))
        })
    }

    #[tool(
        description = "構造化状態分析(bbox・透明率・色分布・輪郭/色境界ピクセル数・対称性スコア・同色連結成分上位・登録済みregion一覧)を返す。色にはpalette_name/palette_indexを付与。region指定でその矩形内のみ分析"
    )]
    fn analyze(&self, Parameters(a): Parameters<AnalyzeArgs>) -> Result<CallToolResult, ErrorData> {
        self.read(|p| {
            let data = analyze::analyze(
                p,
                a.layer.as_deref(),
                a.top_colors.unwrap_or(16),
                a.region.as_deref(),
            )?;
            Ok(ok(serde_json::to_value(data).expect("serializable")))
        })
    }

    #[tool(
        description = "checkpointと現在の合成結果を比較し、統計と差分可視化PNG(base64)を返す。region指定でその矩形内のみ比較"
    )]
    fn diff(&self, Parameters(a): Parameters<DiffArgs>) -> Result<CallToolResult, ErrorData> {
        self.read(|p| {
            let result = diff::diff_from_checkpoint(p, &a.from, a.region.as_deref())?;
            let mut data = serde_json::to_value(&result.stats).expect("serializable");
            data["from"] = json!(a.from);
            if let Some(region) = &a.region {
                data["region"] = json!(region);
            }
            if !a.image.unwrap_or(true) {
                return Ok(ok(data));
            }
            let scale = match a.scale {
                Some(s) => render::validate_scale(result.width, result.height, s)?,
                None => render::default_preview_scale(result.width, result.height),
            };
            let image = diff::diff_image(&result.before, &result.after);
            let scaled = render::scale_pixels(&image, result.width, result.height, scale);
            let png = render::encode_png(&scaled, result.width * scale, result.height * scale)?;
            data["scale"] = json!(scale);
            Ok(ok_with_png(data, png))
        })
    }

    #[tool(description = "合成結果をPNGファイルへ出力する")]
    fn export(&self, Parameters(a): Parameters<ExportArgs>) -> Result<CallToolResult, ErrorData> {
        self.read(|p| {
            let output = PathBuf::from(&a.output);
            let (w, h) = render::export_png(p, &output, a.scale)?;
            Ok(ok(json!({
                "output": a.output,
                "width": w, "height": h,
                "scale": a.scale.unwrap_or(1),
            })))
        })
    }

    #[tool(
        description = "合成結果の拡大PNGプレビューをbase64画像で返す。grid=trueでピクセル境界線と座標ラベルを焼き込む。region指定でその矩形に切り抜き(gridラベルは絶対座標)"
    )]
    fn preview(&self, Parameters(a): Parameters<PreviewArgs>) -> Result<CallToolResult, ErrorData> {
        self.read(|p| {
            let grid = a.grid.unwrap_or(false);
            let region = a.region.as_deref();
            let (pixels, w, h, scale) = if grid {
                paint_core::grid::grid_preview(p, a.scale, region)?
            } else {
                let rect = p.resolve_region(region)?;
                let (vw, vh) = rect.map_or((p.width, p.height), |r| (r.width, r.height));
                let scale = match a.scale {
                    Some(s) => render::validate_scale(vw, vh, s)?,
                    None => render::default_preview_scale(vw, vh),
                };
                let composed = render::composite(p);
                let view = match rect {
                    Some(r) => render::crop_pixels(&composed, p.width, r),
                    None => composed,
                };
                let scaled = render::scale_pixels(&view, vw, vh, scale);
                (scaled, vw * scale, vh * scale, scale)
            };
            let png = render::encode_png(&pixels, w, h)?;
            let mut data = json!({ "width": w, "height": h, "scale": scale, "grid": grid });
            if let Some(name) = region {
                data["region"] = json!(name);
            }
            Ok(ok_with_png(data, png))
        })
    }

    #[tool(description = "パレットに色を登録する")]
    fn palette_add(
        &self,
        Parameters(a): Parameters<PaletteAddArgs>,
    ) -> Result<CallToolResult, ErrorData> {
        self.mutate(|p, _| op_palette_add(p, a))
    }

    #[tool(description = "パレットから色を削除する")]
    fn palette_remove(
        &self,
        Parameters(a): Parameters<NameArgs>,
    ) -> Result<CallToolResult, ErrorData> {
        self.mutate(|p, _| op_palette_remove(p, a))
    }

    #[tool(description = "パレット登録色の一覧を返す")]
    fn palette_list(&self) -> Result<CallToolResult, ErrorData> {
        self.read(|p| Ok(ok(json!({ "palette": p.palette }))))
    }

    #[tool(description = "パレット制約モード(free/limited/locked)の表示/変更")]
    fn palette_mode(
        &self,
        Parameters(a): Parameters<PaletteModeArgs>,
    ) -> Result<CallToolResult, ErrorData> {
        // undo履歴に乗せないメタ設定(set省略時は現在値の表示のみ)
        self.mutate_no_history(|p| {
            if let Some(mode) = a.set {
                p.palette_mode = match mode {
                    PaletteModeArg::Free => PaletteMode::Free,
                    PaletteModeArg::Limited => PaletteMode::Limited,
                    PaletteModeArg::Locked => PaletteMode::Locked,
                };
            }
            Ok(json!({ "palette_mode": p.palette_mode.as_str() }))
        })
    }

    #[tool(description = "直前の変更を取り消す")]
    fn undo(&self, Parameters(a): Parameters<StepsArgs>) -> Result<CallToolResult, ErrorData> {
        self.mutate_no_history(|p| {
            let applied = p.undo(a.steps.unwrap_or(1))?;
            Ok(json!({
                "steps_applied": applied,
                "undo_depth": p.history.undo.len(),
                "redo_depth": p.history.redo.len(),
            }))
        })
    }

    #[tool(description = "取り消した変更をやり直す")]
    fn redo(&self, Parameters(a): Parameters<StepsArgs>) -> Result<CallToolResult, ErrorData> {
        self.mutate_no_history(|p| {
            let applied = p.redo(a.steps.unwrap_or(1))?;
            Ok(json!({
                "steps_applied": applied,
                "undo_depth": p.history.undo.len(),
                "redo_depth": p.history.redo.len(),
            }))
        })
    }

    #[tool(description = "現在状態を名前付きcheckpointとして保存する(同名は上書き)")]
    fn checkpoint_save(
        &self,
        Parameters(a): Parameters<NameArgs>,
    ) -> Result<CallToolResult, ErrorData> {
        self.mutate_no_history(|p| {
            p.checkpoint_save(&a.name)?;
            Ok(json!({
                "saved": a.name,
                "checkpoints": p.history.checkpoints.keys().collect::<Vec<_>>(),
            }))
        })
    }

    #[tool(description = "checkpointの状態に復元する(restore自体もundo可能)")]
    fn checkpoint_restore(
        &self,
        Parameters(a): Parameters<NameArgs>,
    ) -> Result<CallToolResult, ErrorData> {
        // restore は checkpoint_restore() 内部で undo 履歴に乗る
        self.mutate_no_history(|p| {
            p.checkpoint_restore(&a.name)?;
            Ok(json!({
                "restored": a.name,
                "undo_depth": p.history.undo.len(),
            }))
        })
    }

    #[tool(description = "checkpoint一覧を返す")]
    fn checkpoint_list(&self) -> Result<CallToolResult, ErrorData> {
        self.read(|p| {
            Ok(ok(json!({
                "checkpoints": p.history.checkpoints.keys().collect::<Vec<_>>(),
            })))
        })
    }

    #[tool(
        description = "アニメーションフレームを追加してアクティブにする(既定は末尾。レイヤー構造を引き継ぎ全面透明。copy_fromでピクセル込み複製)"
    )]
    fn frame_add(
        &self,
        Parameters(a): Parameters<FrameAddArgs>,
    ) -> Result<CallToolResult, ErrorData> {
        self.mutate(|p, _| op_frame_add(p, a))
    }

    #[tool(description = "アクティブフレームを切り替える(以後の描画・観察はこのフレームが対象)")]
    fn frame_select(
        &self,
        Parameters(a): Parameters<FrameIndexArgs>,
    ) -> Result<CallToolResult, ErrorData> {
        self.mutate(|p, _| op_frame_select(p, a))
    }

    #[tool(description = "フレーム一覧(index・表示時間・レイヤー数)を返す")]
    fn frame_list(&self) -> Result<CallToolResult, ErrorData> {
        self.read(|p| {
            Ok(ok(json!({
                "frames": p.frame_list(),
                "active_frame": p.active_frame_index(),
            })))
        })
    }

    #[tool(description = "フレームを削除する(最後の1枚は削除不可)")]
    fn frame_remove(
        &self,
        Parameters(a): Parameters<FrameIndexArgs>,
    ) -> Result<CallToolResult, ErrorData> {
        self.mutate(|p, _| op_frame_remove(p, a))
    }

    #[tool(description = "フレームを並べ替える")]
    fn frame_move(
        &self,
        Parameters(a): Parameters<FrameMoveArgs>,
    ) -> Result<CallToolResult, ErrorData> {
        self.mutate(|p, _| op_frame_move(p, a))
    }

    #[tool(description = "フレームの表示時間(ミリ秒)を変更する")]
    fn frame_duration(
        &self,
        Parameters(a): Parameters<FrameDurationArgs>,
    ) -> Result<CallToolResult, ErrorData> {
        self.mutate(|p, _| op_frame_duration(p, a))
    }

    #[tool(
        description = "全フレームを1枚のスプライトシートPNGにする。output省略時はbase64画像で返す。columnsで折り返し(省略時は横一列)"
    )]
    fn sheet_export(
        &self,
        Parameters(a): Parameters<SheetExportArgs>,
    ) -> Result<CallToolResult, ErrorData> {
        self.read(|p| match &a.output {
            Some(output) => {
                let layout =
                    render::sheet_export_png(p, &PathBuf::from(output), a.columns, a.scale)?;
                let mut data = serde_json::to_value(layout).expect("serializable");
                data["output"] = json!(output);
                Ok(ok(data))
            }
            None => {
                let (png, layout) = render::sheet_encode_png(p, a.columns, a.scale)?;
                let data = serde_json::to_value(layout).expect("serializable");
                Ok(ok_with_png(data, png))
            }
        })
    }

    #[tool(
        description = "全フレームをAPNG(アニメーションPNG)ファイルへ出力する。フレームごとのduration_msを反映。loops=0で無限ループ"
    )]
    fn animate_export(
        &self,
        Parameters(a): Parameters<AnimateExportArgs>,
    ) -> Result<CallToolResult, ErrorData> {
        self.read(|p| {
            let (w, h) = render::animate_export_png(
                p,
                &PathBuf::from(&a.output),
                a.scale,
                a.loops.unwrap_or(0),
            )?;
            Ok(ok(json!({
                "output": a.output,
                "width": w, "height": h,
                "scale": a.scale.unwrap_or(1),
                "frame_count": p.frames.len(),
                "loops": a.loops.unwrap_or(0),
            })))
        })
    }

    #[tool(description = "操作列を一括実行する(全成功時のみ保存、単一undoエントリ)")]
    fn batch(&self, Parameters(a): Parameters<BatchArgs>) -> Result<CallToolResult, ErrorData> {
        if a.operations.is_empty() {
            return Ok(err(PaintError::invalid_argument("batch has no operations")));
        }
        // 各操作を source: "batch" + 共通の batch_id で操作ログに記録する
        // (途中失敗時、成功として記録済みの先行操作はロールバックされている)。
        let batch_id = oplog::new_batch_id();
        let file = self.file.clone();
        self.mutate(|p, _| {
            let mut results = Vec::with_capacity(a.operations.len());
            for (index, op) in a.operations.into_iter().enumerate() {
                let mut entry =
                    LogEntry::new("batch", op.command.clone(), Value::Object(op.args.clone()));
                entry.batch_id = Some(batch_id.clone());
                let mut warnings = Vec::new();
                match exec_batch_op(p, &op.command, op.args, &mut warnings) {
                    Ok(mut data) => {
                        entry.note_success(&data);
                        oplog::append_best_effort(&file, &entry);
                        if let Value::Object(map) = &mut data {
                            if !warnings.is_empty() {
                                map.insert("warnings".into(), json!(warnings));
                            }
                        }
                        results.push(json!({ "command": op.command, "data": data }));
                    }
                    Err(source) => {
                        entry.note_failure(source.code(), source.to_string());
                        oplog::append_best_effort(&file, &entry);
                        return Err(PaintError::BatchFailed {
                            index,
                            command: op.command,
                            source: Box::new(source),
                        });
                    }
                }
            }
            Ok(json!({
                "operations_applied": results.len(),
                "results": results,
                "batch_id": batch_id,
            }))
        })
    }
}

/// エラー応答からログ用の (code, message) を取り出す。
/// 引数デシリアライズ失敗はstructuredでないtext contentで返るのでINVALID_ARGUMENT扱い。
fn error_details(result: &CallToolResult) -> (String, String) {
    if let Some(Value::Object(map)) = &result.structured_content {
        return (
            map.get("code")
                .and_then(Value::as_str)
                .unwrap_or("TOOL_ERROR")
                .to_string(),
            map.get("message")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string(),
        );
    }
    let text = result
        .content
        .first()
        .and_then(|block| block.as_text())
        .map(|t| t.text.clone())
        .unwrap_or_default();
    ("INVALID_ARGUMENT".to_string(), text)
}

#[tool_handler]
impl ServerHandler for PaintServer {
    /// 全ツール呼び出しを操作ログ(JSONL)へ記録して実行する。
    /// (call_tool を手書きすると #[tool_handler] は生成をスキップする)
    async fn call_tool(
        &self,
        request: rmcp::model::CallToolRequestParams,
        context: rmcp::service::RequestContext<rmcp::RoleServer>,
    ) -> Result<CallToolResult, ErrorData> {
        // ツール名をCLIのコマンド名へ正規化(draw_pixel → draw.pixel)。
        // 現行ツールは全て「名前空間_動詞」形式なので最初の '_' の置換で一致する。
        let command = request.name.replacen('_', ".", 1);
        let args = request
            .arguments
            .clone()
            .map(Value::Object)
            .unwrap_or_else(|| json!({}));
        let mut entry = LogEntry::new("mcp", command, args);
        let tcc = rmcp::handler::server::tool::ToolCallContext::new(self, request, context);
        let result = Self::tool_router().call(tcc).await;
        match &result {
            Ok(res) if res.is_error == Some(true) => {
                let (code, message) = error_details(res);
                entry.note_failure(code, message);
            }
            Ok(res) => {
                if let Some(data) = &res.structured_content {
                    entry.note_success(data);
                }
            }
            // ツール名不明などプロトコルレベルの失敗
            Err(e) => entry.note_failure("MCP_ERROR", e.message.clone()),
        }
        oplog::append_best_effort(&self.file, &entry);
        result
    }

    fn get_info(&self) -> rmcp::model::ServerInfo {
        rmcp::model::ServerInfo::new(
            rmcp::model::ServerCapabilities::builder()
                .enable_tools()
                .build(),
        )
        .with_instructions(
            "AIエージェント向けピクセルアート編集サーバ。起動時に指定された \
             .paint ファイル1つを対象とし、状態はメモリ保持しつつ変更系操作ごとに保存する。\
             ファイルが無い場合は最初に 'new' でキャンバスを作成する。\
             典型ワークフロー: checkpoint_save → 編集(draw/fill/region/layer)→ \
             diff で変更確認 → 問題なければ続行、やり直すなら undo / checkpoint_restore。\
             preview / diff は base64 PNG 画像を返す。\
             region_define で意味的領域(頭・体など)を名前付きbboxとして登録すると、\
             region系操作や analyze / diff / preview の region 引数で参照できる。\
             アニメーションは frame_add でフレームを増やし(各フレームが独立した\
             レイヤースタックを持つ)、描画・観察は常にアクティブフレームが対象。\
             sheet_export でスプライトシート、animate_export でAPNGを出力できる。",
        )
    }
}
