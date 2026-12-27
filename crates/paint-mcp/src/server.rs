//! paint MCPサーバ本体。CLIと同じコマンド体系をツールとして公開する。
//! 操作本体とJSON応答構築はpaint-opsでCLIと共有しており、ここでは
//! 状態管理(メモリ保持・保存)とMCP応答形式(base64画像など)だけを担う。
//!
//! 状態管理(design.md §6.4 / extend.md §10):
//! * Projectはメモリ保持し、変更系操作の成功ごとにファイルへ保存する。
//! * 操作が失敗したときはメモリ上のProjectを破棄し、次の操作でディスクの
//!   最終保存状態から再読込する(CLIの「失敗時は保存しない」と同じ意味論)。
//! * preview / diff の画像はファイルを介さずbase64 PNGで返す。

use std::path::PathBuf;
use std::sync::{Mutex, MutexGuard};

use base64::Engine as _;
use paint_core::oplog::{self, LogEntry};
use paint_core::{diff, render, PaintError, Project};
use paint_ops::args::*;
use paint_ops::{
    batch, definition, draw as ops_draw, frame, guide, history, landmark, layer, observe, palette,
    perspective, pixelmap, region, share,
};
use rmcp::handler::server::wrapper::Parameters;
use rmcp::model::{CallToolResult, ContentBlock};
use rmcp::{tool, tool_handler, tool_router, ErrorData, ServerHandler};
use serde_json::{json, Value};

use crate::args::{
    AnimateExportArgs, BatchArgs, DiffArgs, ExportArgs, GuideDiffArgs, PreviewArgs, SheetExportArgs,
};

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
    fn mutate<F>(&self, f: F) -> Result<CallToolResult, ErrorData>
    where
        F: FnOnce(&mut Project, &mut Vec<String>) -> paint_core::Result<Value>,
    {
        self.mutate_no_history(|p| history::recorded(p, f))
    }

    /// undo / redo / checkpoint など履歴スタック自身を操作するツール:
    /// undo履歴には乗せず、成功時のみ保存する。
    /// 失敗時(保存失敗含む)はメモリを破棄してディスクの最終保存状態へ戻す。
    fn mutate_no_history<F>(&self, f: F) -> Result<CallToolResult, ErrorData>
    where
        F: FnOnce(&mut Project) -> paint_core::Result<Value>,
    {
        let mut guard = self.lock();
        let project = match self.ensure(&mut guard) {
            Ok(p) => p,
            Err(e) => return Ok(err(e)),
        };
        // 既存 .paint がログを持たない場合、操作前の状態をリプレイ起点として記録する
        oplog::ensure_seed_best_effort(&self.file, oplog::SOURCE_MCP, project);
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

#[tool_router]
impl PaintServer {
    #[tool(
        name = "new",
        description = "プロジェクトファイルを新規作成する(既存ファイルはforce指定時のみ上書き)"
    )]
    fn new_project(&self, Parameters(a): Parameters<NewArgs>) -> Result<CallToolResult, ErrorData> {
        let mut guard = self.lock();
        match paint_ops::project::create(&self.file, a) {
            Ok((project, data)) => {
                *guard = Some(project);
                Ok(ok(data))
            }
            Err(e) => Ok(err(e)),
        }
    }

    #[tool(
        description = "プロジェクトの概要(サイズ・レイヤー・パレット・履歴)を返す。no_palette=true でパレット一覧を省く(件数は palette_size)"
    )]
    fn info(&self, Parameters(a): Parameters<InfoArgs>) -> Result<CallToolResult, ErrorData> {
        self.read(|p| Ok(ok(paint_ops::project::info(p, &self.file, &a))))
    }

    #[tool(
        description = "透明レイヤーを追加してアクティブにする(既定は最上層)。depth_buffer=true で深度付きレイヤーにすると、描画に depth が必須になり、描く順番によらず手前の画素が残る(クォータービューの街など、重なりの多い場面向き)"
    )]
    fn layer_add(
        &self,
        Parameters(a): Parameters<LayerAddArgs>,
    ) -> Result<CallToolResult, ErrorData> {
        self.mutate(|p, _| layer::add(p, a))
    }

    #[tool(
        description = "アクティブフレームのレイヤーを、今の絵のまま全フレームの共有にする。以後はどのフレームで描いても全フレームに現れる。同名のレイヤーは置き換わる"
    )]
    fn layer_share(
        &self,
        Parameters(a): Parameters<NameArgs>,
    ) -> Result<CallToolResult, ErrorData> {
        self.mutate(|p, w| layer::share(p, a, w))
    }

    #[tool(description = "レイヤーの共有をやめ、今の絵を持つ通常のレイヤーを各フレームに残す")]
    fn layer_unshare(
        &self,
        Parameters(a): Parameters<NameArgs>,
    ) -> Result<CallToolResult, ErrorData> {
        self.mutate(|p, _| layer::unshare(p, a))
    }

    #[tool(description = "アクティブレイヤーを切り替える")]
    fn layer_select(
        &self,
        Parameters(a): Parameters<NameArgs>,
    ) -> Result<CallToolResult, ErrorData> {
        self.mutate_no_history(|p| layer::select(p, a))
    }

    #[tool(description = "レイヤー一覧(メタデータ含む)を返す")]
    fn layer_list(&self) -> Result<CallToolResult, ErrorData> {
        self.read(|p| Ok(ok(layer::list(p))))
    }

    #[tool(description = "レイヤーを表示状態にする")]
    fn layer_show(&self, Parameters(a): Parameters<NameArgs>) -> Result<CallToolResult, ErrorData> {
        self.mutate(|p, _| layer::set_visible(p, a, true))
    }

    #[tool(description = "レイヤーを非表示にする")]
    fn layer_hide(&self, Parameters(a): Parameters<NameArgs>) -> Result<CallToolResult, ErrorData> {
        self.mutate(|p, _| layer::set_visible(p, a, false))
    }

    #[tool(
        description = "レイヤー不透明度(0-255)を設定する。合成時にピクセルのアルファへ乗算される"
    )]
    fn layer_opacity(
        &self,
        Parameters(a): Parameters<LayerOpacityArgs>,
    ) -> Result<CallToolResult, ErrorData> {
        self.mutate(|p, _| layer::set_opacity(p, a))
    }

    #[tool(description = "レイヤーの意味タグ・説明を登録/更新する(空文字でクリア)")]
    fn layer_describe(
        &self,
        Parameters(a): Parameters<LayerDescribeArgs>,
    ) -> Result<CallToolResult, ErrorData> {
        self.mutate(|p, _| layer::describe(p, a))
    }

    #[tool(
        description = "深度付きレイヤーの深度を「何も描かれていない」状態に戻す(色は残る)。region で範囲を絞れる"
    )]
    fn layer_depth_reset(
        &self,
        Parameters(a): Parameters<LayerDepthResetArgs>,
    ) -> Result<CallToolResult, ErrorData> {
        self.mutate(|p, _| layer::depth_reset(p, a))
    }

    #[tool(
        description = "深度を捨てて通常のレイヤーにする(色は残る)。region_move や outline などの仕上げに使う"
    )]
    fn layer_depth_remove(
        &self,
        Parameters(a): Parameters<NameArgs>,
    ) -> Result<CallToolResult, ErrorData> {
        self.mutate(|p, _| layer::depth_remove(p, a))
    }

    #[tool(description = "レイヤーを削除する(最後の1枚は削除不可)")]
    fn layer_remove(
        &self,
        Parameters(a): Parameters<NameArgs>,
    ) -> Result<CallToolResult, ErrorData> {
        self.mutate(|p, _| layer::remove(p, a))
    }

    #[tool(description = "レイヤーを下のレイヤーへ合成して削除する")]
    fn layer_merge(
        &self,
        Parameters(a): Parameters<LayerMergeArgs>,
    ) -> Result<CallToolResult, ErrorData> {
        self.mutate(|p, _| layer::merge(p, a))
    }

    #[tool(description = "アクティブレイヤーに1ピクセル描画する")]
    fn draw_pixel(
        &self,
        Parameters(a): Parameters<DrawPixelArgs>,
    ) -> Result<CallToolResult, ErrorData> {
        self.mutate(|p, w| ops_draw::pixel(p, a, w))
    }

    #[tool(
        description = "アクティブレイヤーにBresenham線分を描画する。x1 / y1 / x2 / y2 の代わりに space で、perspective_set で登録したパースの空間の点(横,高さ,奥行き。3点以上は折れ線)も指定できる"
    )]
    fn draw_line(
        &self,
        Parameters(a): Parameters<DrawLineArgs>,
    ) -> Result<CallToolResult, ErrorData> {
        self.mutate(|p, w| ops_draw::line(p, a, w))
    }

    #[tool(description = "アクティブレイヤーに矩形を描画する(既定は1px枠線)")]
    fn draw_rect(
        &self,
        Parameters(a): Parameters<DrawRectArgs>,
    ) -> Result<CallToolResult, ErrorData> {
        self.mutate(|p, w| ops_draw::rect(p, a, w))
    }

    #[tool(
        description = "flood fill(開始点と同色の4連結領域を置換)。boundary_layer で線画など別レイヤーの色がある画素を壁にし、grow でその下へ塗りを食い込ませる。応答の filled.touches_edge と warnings で輪郭の隙間からの漏れが分かる"
    )]
    fn fill(&self, Parameters(a): Parameters<FillArgs>) -> Result<CallToolResult, ErrorData> {
        self.mutate(|p, w| ops_draw::fill(p, a, w))
    }

    #[tool(
        description = "アクティブレイヤーに外接矩形指定の楕円を描画する(既定は1px輪郭。fill / strokeで塗りと縁取りを1操作で)"
    )]
    fn draw_ellipse(
        &self,
        Parameters(a): Parameters<DrawEllipseArgs>,
    ) -> Result<CallToolResult, ErrorData> {
        self.mutate(|p, w| ops_draw::ellipse(p, a, w))
    }

    #[tool(
        description = "アクティブレイヤーに多角形を描画する(既定は閉じた輪郭。fillで辺を含めて塗る)。smooth で頂点を通る滑らかな閉曲線になる(果物・顔・雲・葉。同じ頂点を2回続けるとそこは角)。mask_layer(ほかの draw_* と fill も同じ)で別レイヤーの絵の内側だけに描ける。points の代わりに space で、perspective_set で登録したパースの空間の頂点(横,高さ,奥行き)を渡すと、奥へ収束する形(壁・窓・道路)を直接描ける"
    )]
    fn draw_polygon(
        &self,
        Parameters(a): Parameters<DrawPolygonArgs>,
    ) -> Result<CallToolResult, ErrorData> {
        self.mutate(|p, w| ops_draw::polygon(p, a, w))
    }

    #[tool(
        description = "アクティブレイヤーに2次/3次ベジェ曲線を描画する(width / dash 対応)。width_start / width_end で先細りの帯(毛束・羽根・草・尻尾)、cap_start / cap_end で端の形(flat / round / pointed)を指定できる"
    )]
    fn draw_curve(
        &self,
        Parameters(a): Parameters<DrawCurveArgs>,
    ) -> Result<CallToolResult, ErrorData> {
        self.mutate(|p, w| ops_draw::curve(p, a, w))
    }

    #[tool(
        description = "内蔵ビットマップフォント(5x7 / 3x5、ASCII の数字・英字・記号)で文字列を描く。応答に外接矩形の width / height"
    )]
    fn draw_text(
        &self,
        Parameters(a): Parameters<DrawTextArgs>,
    ) -> Result<CallToolResult, ErrorData> {
        self.mutate(|p, w| ops_draw::text(p, a, w))
    }

    #[tool(
        description = "矩形グラデーション(axis v/h)。dither=bayer4 で from / to の2色だけを並べる(palette locked でも使える)"
    )]
    fn draw_gradient(
        &self,
        Parameters(a): Parameters<DrawGradientArgs>,
    ) -> Result<CallToolResult, ErrorData> {
        self.mutate(|p, w| ops_draw::gradient(p, a, w))
    }

    #[tool(
        description = "文字グリッド(1文字=1ピクセル、行は改行区切り)と凡例(文字→色、null は描かない)で一括描画する。凡例に無い空白は描かない。get_grid の rows / legend をそのまま渡すと同じ絵になる"
    )]
    fn draw_grid(
        &self,
        Parameters(a): Parameters<DrawGridArgs>,
    ) -> Result<CallToolResult, ErrorData> {
        self.mutate(|p, w| pixelmap::draw_grid(p, a, w))
    }

    #[tool(
        description = "スタンプ(draw_grid と同じ文字グリッド、複数可)を領域内へ乱数で散らす。葉・草・花・星など不規則なもの向き。count か density で量を指定し、region / mask_layer の外には描かない。凡例の色を | で区切るとスタンプごとに色が変わる。同じ seed なら同じ結果。count / density の代わりに grid=\"16,8\" を渡すと格子状に敷き詰める(タイル・チェック柄。row_shift で段ごとにずらすとレンガ・瓦)"
    )]
    fn draw_scatter(
        &self,
        Parameters(a): Parameters<DrawScatterArgs>,
    ) -> Result<CallToolResult, ErrorData> {
        self.mutate(|p, w| paint_ops::scatter::scatter(p, a, w))
    }

    #[tool(description = "レイヤーの不透明部の外周を1px縁取る(外側へ広げる。繰り返すと太り続ける)")]
    fn outline(&self, Parameters(a): Parameters<OutlineArgs>) -> Result<CallToolResult, ErrorData> {
        self.mutate(|p, w| ops_draw::outline(p, a, w))
    }

    #[tool(
        description = "他の .paint の合成結果(またはlayer指定のレイヤー)をアクティブレイヤーへコピーして貼る(完全透明は貼らない)"
    )]
    fn stamp(&self, Parameters(a): Parameters<StampArgs>) -> Result<CallToolResult, ErrorData> {
        self.mutate(|p, w| share::stamp(p, a, w))
    }

    #[tool(
        description = "操作列に名前とパラメータを付けて登録する(同名は置き換え。undo対象外)。width / height は描く範囲、座標はその左上が 0,0。引数の文字列の中の {式} は配置時に計算される(四則・比較・floor など)。操作に when(例: \"n > 0\")を付けて自分自身を place すると再帰になる。描くのは place"
    )]
    fn define(&self, Parameters(a): Parameters<DefineArgs>) -> Result<CallToolResult, ErrorData> {
        self.mutate_no_history(|p| definition::define(p, a))
    }

    #[tool(description = "定義を外す(undo対象外。配置済みの絵は変わらない)")]
    fn undefine(&self, Parameters(a): Parameters<NameArgs>) -> Result<CallToolResult, ErrorData> {
        self.mutate_no_history(|p| definition::undefine(p, a))
    }

    #[tool(
        description = "登録済みの定義の一覧(大きさ・パラメータの既定値・操作数)を返す。name を指定すると、その定義の全内容を define に渡せる形で返す"
    )]
    fn definitions(
        &self,
        Parameters(a): Parameters<DefinitionsArgs>,
    ) -> Result<CallToolResult, ErrorData> {
        self.read(|p| definition::list(p, &a).map(ok))
    }

    #[tool(
        description = "define で登録した操作列を、左上を x,y に合わせてアクティブレイヤーに描く。params で既定値を上書きし、flip_x / flip_y で反転できる。描いたあとは通常のピクセルになる(定義を直しても変わらないので、反映するには undo などで戻して配置し直す)"
    )]
    fn place(&self, Parameters(a): Parameters<PlaceArgs>) -> Result<CallToolResult, ErrorData> {
        self.mutate(|p, w| definition::place(p, a, w))
    }

    #[tool(
        description = "PNGを新規レイヤーとして取り込む(quantizeでパレットへ減色。locked時は必須)。scale / fit で大きさを変え、background で背景色を透明にする。線画の下に色を敷くときは background_all も付ける"
    )]
    fn import_png(
        &self,
        Parameters(a): Parameters<ImportPngArgs>,
    ) -> Result<CallToolResult, ErrorData> {
        self.mutate(|p, w| share::import_png(p, a, w))
    }

    #[tool(
        description = "パレットファイル(.gpl / .hex / .paint)を取り込む(同名は色を更新、replaceで置換)"
    )]
    fn palette_import(
        &self,
        Parameters(a): Parameters<PaletteImportArgs>,
    ) -> Result<CallToolResult, ErrorData> {
        self.mutate(|p, _| share::palette_import(p, a))
    }

    #[tool(description = "パレットをファイル(.gpl / .hex)へ書き出す")]
    fn palette_export(
        &self,
        Parameters(a): Parameters<PaletteExportArgs>,
    ) -> Result<CallToolResult, ErrorData> {
        self.read(|p| share::palette_export(p, a).map(ok))
    }

    #[tool(description = "矩形領域を複製する(重なり安全)")]
    fn region_copy(
        &self,
        Parameters(a): Parameters<RegionCopyArgs>,
    ) -> Result<CallToolResult, ErrorData> {
        self.mutate(|p, _| region::copy_or_move(p, a, false))
    }

    #[tool(description = "矩形領域を移動する(移動元は透明化)")]
    fn region_move(
        &self,
        Parameters(a): Parameters<RegionCopyArgs>,
    ) -> Result<CallToolResult, ErrorData> {
        self.mutate(|p, _| region::copy_or_move(p, a, true))
    }

    #[tool(description = "領域を反転する(領域省略時はレイヤー全体)")]
    fn region_mirror(
        &self,
        Parameters(a): Parameters<RegionMirrorArgs>,
    ) -> Result<CallToolResult, ErrorData> {
        self.mutate(|p, _| region::mirror(p, a))
    }

    #[tool(description = "領域内の完全一致色を置換する(領域省略時はレイヤー全体)")]
    fn region_recolor(
        &self,
        Parameters(a): Parameters<RegionRecolorArgs>,
    ) -> Result<CallToolResult, ErrorData> {
        self.mutate(|p, w| region::recolor(p, a, w))
    }

    #[tool(description = "領域を時計回りに回転する(90/180/270度。領域省略時はレイヤー全体)")]
    fn region_rotate(
        &self,
        Parameters(a): Parameters<RegionRotateArgs>,
    ) -> Result<CallToolResult, ErrorData> {
        self.mutate(|p, _| region::rotate(p, a))
    }

    #[tool(
        description = "矩形領域をnearest neighborで任意サイズに拡縮し、to_x/to_yへ配置する(移動元は保持。宛先が収まらない場合はエラー)"
    )]
    fn region_scale(
        &self,
        Parameters(a): Parameters<RegionScaleArgs>,
    ) -> Result<CallToolResult, ErrorData> {
        self.mutate(|p, _| region::scale(p, a))
    }

    #[tool(
        description = "円(中心 x/y・半径 radius)の中の絵をつまんで dx/dy だけ動かす。描いた後に輪郭の一部を押す・引くのに使う。移動量は中心で最大、円の縁で0。円の外は不変。移動距離は半径の半分まで"
    )]
    fn region_warp(
        &self,
        Parameters(a): Parameters<RegionWarpArgs>,
    ) -> Result<CallToolResult, ErrorData> {
        self.mutate(|p, _| region::warp(p, a))
    }

    #[tool(
        description = "領域内(省略時はレイヤー全体)の不透明ピクセルをパレット最近傍色(RGB距離)へ置換する減色。完全透明は保持"
    )]
    fn quantize(
        &self,
        Parameters(a): Parameters<QuantizeArgs>,
    ) -> Result<CallToolResult, ErrorData> {
        self.mutate(|p, _| palette::quantize(p, a))
    }

    #[tool(
        description = "名前付きregion(意味的領域のbbox)を登録する(同名は上書き)。以後 region 引数で参照できる。undo対象外"
    )]
    fn region_define(
        &self,
        Parameters(a): Parameters<RegionDefineArgs>,
    ) -> Result<CallToolResult, ErrorData> {
        // checkpoint_save と同様の履歴外メタデータ操作
        self.mutate_no_history(|p| region::define(p, a))
    }

    #[tool(description = "登録済みの名前付きregion一覧を返す")]
    fn region_list(&self) -> Result<CallToolResult, ErrorData> {
        self.read(|p| Ok(ok(region::list(p))))
    }

    #[tool(description = "名前付きregionを削除する(undo対象外)")]
    fn region_undefine(
        &self,
        Parameters(a): Parameters<NameArgs>,
    ) -> Result<CallToolResult, ErrorData> {
        self.mutate_no_history(|p| region::undefine(p, a))
    }

    #[tool(description = "指定位置の色を返す(layer省略時は合成結果)")]
    fn get_pixel(
        &self,
        Parameters(a): Parameters<GetPixelArgs>,
    ) -> Result<CallToolResult, ErrorData> {
        self.read(|p| Ok(ok(observe::get_pixel(p, a)?)))
    }

    #[tool(
        description = "領域(省略時はキャンバス全体、最大16384セル)を文字グリッド(rows)と凡例(legend: 文字→色)で返す。透明は '.'、他の色は出現数順に文字を割り当てる(legend で文字を指定可)。hex=true で凡例の色をパレット名ではなく #RRGGBBAA で返す(別キャンバスへ移すとき)。layer省略時は合成結果"
    )]
    fn get_grid(
        &self,
        Parameters(a): Parameters<GetGridArgs>,
    ) -> Result<CallToolResult, ErrorData> {
        self.read(|p| Ok(ok(pixelmap::get_grid(p, a)?)))
    }

    #[tool(
        description = "構造化状態分析(bbox・透明率・色分布・輪郭/色境界ピクセル数・対称性スコア・同色連結成分上位・色面クラスタの大きさの分布と孤立ピクセル・登録済みregion一覧)を返す。色にはpalette_name/palette_indexを付与。region指定でその矩形内のみ分析。bands=trueで周波数帯域比(低/中/高/超高。ディテールやノイズの量)も返し、guide=trueで参照ガイドを同じ定義で測る。lines=true(またはline_color指定)で1px線の余分な角と段の長さの乱れを検出"
    )]
    fn analyze(&self, Parameters(a): Parameters<AnalyzeArgs>) -> Result<CallToolResult, ErrorData> {
        self.read(|p| Ok(ok(observe::analyze(p, a)?)))
    }

    #[tool(
        description = "checkpointと現在(toを指定すれば別のcheckpoint)の合成結果を比較し、統計・変更のあったレイヤー別の内訳・差分可視化PNG(base64)を返す。region(名前 または x,y,width,height)でその矩形内のみ比較"
    )]
    fn diff(&self, Parameters(a): Parameters<DiffArgs>) -> Result<CallToolResult, ErrorData> {
        self.read(|p| {
            let (result, mut data) =
                observe::diff_stats(p, &a.from, a.to.as_deref(), a.region.as_deref())?;
            if !a.image.unwrap_or(true) {
                return Ok(ok(data));
            }
            let (pixels, w, h, scale) = diff::scaled_diff_image(
                &result.before,
                &result.after,
                result.width,
                result.height,
                a.scale,
            )?;
            let png = render::encode_png(&pixels, w, h)?;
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
        description = "履歴・checkpoint・ガイドを落とした配布用の .paint を別ファイルへ書き出す(編集中のファイルは変えない)。ほかの編集情報は残り、drop に挙げた物(palette / regions / definitions / landmarks / perspective / hidden-layers / depth)だけ落とす。flatten=true でフレームごとに1枚のレイヤーへ統合する。元と書き出し後のサイズ、落とした件数を返す"
    )]
    fn compact(&self, Parameters(a): Parameters<CompactArgs>) -> Result<CallToolResult, ErrorData> {
        self.read(|p| paint_ops::compact::compact(p, &self.file, a).map(ok))
    }

    #[tool(
        description = "合成結果の拡大PNGプレビューをbase64画像で返す。grid=trueでピクセル境界線と座標ラベルを焼き込む。region(名前 または x,y,width,height)でその矩形に切り抜き(gridラベルは絶対座標)。layer / exclude_layerで表示レイヤーを選び、guide=trueで参照ガイドを半透明で重ねる。landmarks=true / landmark_lineでランドマークの印と補助線を重ねる。onion=1 で前後フレームの動いた画素を赤・青に染めて重ねる。見慣れを防ぐ評価用に flip(h/v)・grayscale・blur・downscale で変換して見られる(ファイルは変わらない)。max_sideで長辺を収め(大判は平均縮小)、backgroundで透明部を埋める"
    )]
    fn preview(&self, Parameters(a): Parameters<PreviewArgs>) -> Result<CallToolResult, ErrorData> {
        self.read(|p| {
            let spec = observe::PreviewSpec {
                region: a.region.as_deref(),
                scale: a.scale,
                max_side: a.max_side,
                grid: a.grid.unwrap_or(false),
                background: a.background.as_deref(),
                layer: a.layer.as_deref(),
                exclude_layers: &a.exclude_layer,
                guide: a.guide.unwrap_or(false),
                flip: a.flip,
                grayscale: a.grayscale.unwrap_or(false),
                blur: a.blur,
                downscale: a.downscale,
                landmarks: a.landmarks.unwrap_or(false),
                landmark_lines: &a.landmark_line,
                onion: observe::OnionSpec {
                    range: a.onion,
                    opacity: a.onion_opacity,
                    no_loop: a.no_loop,
                },
                depth: a.depth,
            };
            let (pixels, w, h, data) = observe::preview_image(p, spec)?;
            let png = render::encode_png(&pixels, w, h)?;
            Ok(ok_with_png(data, png))
        })
    }

    #[tool(
        description = "パース(一点・二点透視)を登録する。horizon=地平線のY、vp=奥行き方向の消失点のX、vp2 を足すと二点透視、origin=地面上の基準点の画面座標 \"x,y\"(空間の 0,0,0。ここでの1画素が長さの単位)。distance は一点透視で見かけの大きさが半分になる奥行き。undo 対象外"
    )]
    fn perspective_set(
        &self,
        Parameters(a): Parameters<PerspectiveSetArgs>,
    ) -> Result<CallToolResult, ErrorData> {
        self.mutate_no_history(|p| perspective::set(p, a))
    }

    #[tool(description = "登録したパースを返す(未設定なら null)")]
    fn perspective_info(&self) -> Result<CallToolResult, ErrorData> {
        self.read(|p| Ok(ok(json!({ "perspective": perspective::describe(p) }))))
    }

    #[tool(description = "パースの登録を外す(undo対象外)")]
    fn perspective_clear(&self) -> Result<CallToolResult, ErrorData> {
        self.mutate_no_history(perspective::clear)
    }

    #[tool(
        description = "空間の点(横,高さ,奥行き。空白区切り)を画面の座標に変換する。建物の壁・窓・街灯・道路など、奥へ収束する形の頂点計算に使う。描くだけなら draw_polygon / draw_line の space を使う(変換は不要)。scale はその位置での大きさの倍率"
    )]
    fn perspective_project(
        &self,
        Parameters(a): Parameters<PerspectiveProjectArgs>,
    ) -> Result<CallToolResult, ErrorData> {
        self.read(|p| perspective::project(p, &a).map(ok))
    }

    #[tool(
        description = "画面の点(x,y。空白区切り)を空間の座標(横,高さ,奥行き)に戻す。既定は地面の上の点とみなし、x / y / z のどれか1つを指定するとその面の上で求める"
    )]
    fn perspective_locate(
        &self,
        Parameters(a): Parameters<PerspectiveLocateArgs>,
    ) -> Result<CallToolResult, ErrorData> {
        self.read(|p| perspective::locate(p, &a).map(ok))
    }

    #[tool(
        description = "参照画像(PNG)をガイドとして .paint に埋め込む(置き換え)。既定はキャンバスに収まる最大倍率で中央。export / analyze には現れず undo 対象外。background=autoで単色背景を透明にする。preview の guide=true と guide_diff で使う"
    )]
    fn guide_set(
        &self,
        Parameters(a): Parameters<GuideSetArgs>,
    ) -> Result<CallToolResult, ErrorData> {
        self.mutate_no_history(|p| guide::set(p, a))
    }

    #[tool(description = "参照ガイドの位置・倍率・不透明度を変える(指定した項目だけ。undo対象外)")]
    fn guide_adjust(
        &self,
        Parameters(a): Parameters<GuideAdjustArgs>,
    ) -> Result<CallToolResult, ErrorData> {
        self.mutate_no_history(|p| guide::adjust(p, a))
    }

    #[tool(description = "参照ガイドの設定を返す(未設定なら null)")]
    fn guide_info(&self) -> Result<CallToolResult, ErrorData> {
        self.read(|p| Ok(ok(json!({ "guide": guide::describe(p) }))))
    }

    #[tool(description = "参照ガイドを外す(undo対象外)")]
    fn guide_clear(&self) -> Result<CallToolResult, ErrorData> {
        self.mutate_no_history(guide::clear)
    }

    #[tool(
        description = "参照ガイドと絵を比べ、形の重なり(はみ出し・不足・IoU)と色の差の統計、差分画像(base64)を返す。mode=silhouette は 灰=重なり/赤=はみ出し/青=不足、heatmap は色の差(黒→赤→黄→白。片方だけの所はマゼンタ)"
    )]
    fn guide_diff(
        &self,
        Parameters(a): Parameters<GuideDiffArgs>,
    ) -> Result<CallToolResult, ErrorData> {
        self.read(|p| {
            let compare = GuideCompareArgs {
                mode: a.mode,
                region: a.region,
                layer: a.layer,
                exclude_layer: a.exclude_layer,
            };
            let (view, mut data) = guide::diff(p, &compare)?;
            if !a.image.unwrap_or(true) {
                return Ok(ok(data));
            }
            let (pixels, w, h) = guide::diff_image(&view, a.scale, &mut data)?;
            let png = render::encode_png(&pixels, w, h)?;
            Ok(ok_with_png(data, png))
        })
    }

    #[tool(
        description = "ランドマーク(頭頂・顎・目など、名前付きの点)を登録する。on=canvas は描いている絵、on=guide は参照ガイドの上の点で、同じ名前で両方に置くと measure で比べられる。座標はキャンバス座標(小数可)。on=guide で source_coords=true なら元画像の画素座標。ガイド側の点はガイドの位置・倍率に追随する。同名は上書き、undo対象外、exportには出ない"
    )]
    fn landmark_add(
        &self,
        Parameters(a): Parameters<LandmarkAddArgs>,
    ) -> Result<CallToolResult, ErrorData> {
        self.mutate_no_history(|p| landmark::add(p, a))
    }

    #[tool(
        description = "登録済みランドマークの一覧。絵とガイドの点を名前で組にし、両方にあればずれ(delta = 絵 - ガイド)も返す"
    )]
    fn landmark_list(&self) -> Result<CallToolResult, ErrorData> {
        self.read(|p| Ok(ok(landmark::list(p))))
    }

    #[tool(description = "ランドマークを削除する(on の省略時は絵とガイドの両方から。undo対象外)")]
    fn landmark_remove(
        &self,
        Parameters(a): Parameters<LandmarkRemoveArgs>,
    ) -> Result<CallToolResult, ErrorData> {
        self.mutate_no_history(|p| landmark::remove(p, a))
    }

    #[tool(
        description = "ランドマーク間の距離(pair)と比率(ratio)を、絵と参照ガイドの両方で測り、ずれを px と % で返す。組は \"a:b\"=直線距離、\"x:a:b\" / \"y:a:b\"=横 / 縦の差。比率は \"eye=y:top:eye/y:top:chin\" のように書く。比率はガイドの位置・倍率に依らず、numerator.delta が絵の側で直すべき長さ(px)"
    )]
    fn measure(&self, Parameters(a): Parameters<MeasureArgs>) -> Result<CallToolResult, ErrorData> {
        self.read(|p| landmark::measure(p, &a).map(ok))
    }

    #[tool(description = "パレットに色を登録する")]
    fn palette_add(
        &self,
        Parameters(a): Parameters<PaletteAddArgs>,
    ) -> Result<CallToolResult, ErrorData> {
        self.mutate(|p, _| palette::add(p, a))
    }

    #[tool(description = "パレットから色を削除する")]
    fn palette_remove(
        &self,
        Parameters(a): Parameters<NameArgs>,
    ) -> Result<CallToolResult, ErrorData> {
        self.mutate(|p, _| palette::remove(p, a))
    }

    #[tool(description = "パレット登録色の一覧を返す")]
    fn palette_list(&self) -> Result<CallToolResult, ErrorData> {
        self.read(|p| Ok(ok(palette::list(p))))
    }

    #[tool(description = "パレット制約モード(free/limited/locked)の表示/変更")]
    fn palette_mode(
        &self,
        Parameters(a): Parameters<PaletteModeArgs>,
    ) -> Result<CallToolResult, ErrorData> {
        // undo履歴に乗せないメタ設定(set省略時は現在値の表示のみ)
        self.mutate_no_history(|p| palette::mode(p, a))
    }

    #[tool(description = "直前の変更を取り消す")]
    fn undo(&self, Parameters(a): Parameters<StepsArgs>) -> Result<CallToolResult, ErrorData> {
        self.mutate_no_history(|p| history::undo_redo(p, a.steps, true))
    }

    #[tool(description = "取り消した変更をやり直す")]
    fn redo(&self, Parameters(a): Parameters<StepsArgs>) -> Result<CallToolResult, ErrorData> {
        self.mutate_no_history(|p| history::undo_redo(p, a.steps, false))
    }

    #[tool(description = "現在状態を名前付きcheckpointとして保存する(同名は上書き)")]
    fn checkpoint_save(
        &self,
        Parameters(a): Parameters<NameArgs>,
    ) -> Result<CallToolResult, ErrorData> {
        self.mutate_no_history(|p| history::checkpoint_save(p, &a.name))
    }

    #[tool(description = "checkpointの状態に復元する(restore自体もundo可能)")]
    fn checkpoint_restore(
        &self,
        Parameters(a): Parameters<NameArgs>,
    ) -> Result<CallToolResult, ErrorData> {
        self.mutate_no_history(|p| history::checkpoint_restore(p, &a.name))
    }

    #[tool(description = "checkpoint一覧を返す")]
    fn checkpoint_list(&self) -> Result<CallToolResult, ErrorData> {
        self.read(|p| Ok(ok(history::checkpoint_list(p))))
    }

    #[tool(
        description = "アニメーションフレームを追加してアクティブにする(既定は末尾。レイヤー構造を引き継ぎ全面透明。copy_fromでピクセル込み複製)"
    )]
    fn frame_add(
        &self,
        Parameters(a): Parameters<FrameAddArgs>,
    ) -> Result<CallToolResult, ErrorData> {
        self.mutate(|p, _| frame::add(p, a))
    }

    #[tool(description = "アクティブフレームを切り替える(以後の描画・観察はこのフレームが対象)")]
    fn frame_select(
        &self,
        Parameters(a): Parameters<FrameIndexArgs>,
    ) -> Result<CallToolResult, ErrorData> {
        self.mutate_no_history(|p| frame::select(p, a))
    }

    #[tool(description = "フレーム一覧(index・表示時間・レイヤー数)を返す")]
    fn frame_list(&self) -> Result<CallToolResult, ErrorData> {
        self.read(|p| Ok(ok(frame::list(p))))
    }

    #[tool(
        description = "隣り合うフレームの差(変化ピクセル数・割合・平均色差・範囲)を、最終→先頭のループ継ぎ目も含めて一覧で返す。largest が最も大きく変わる箇所で、times_median は中央値の何倍か。動きが跳んでいる箇所の検出に使う。no_loop=true で継ぎ目を除く"
    )]
    fn frame_diff(
        &self,
        Parameters(a): Parameters<FrameDiffArgs>,
    ) -> Result<CallToolResult, ErrorData> {
        self.read(|p| frame::diff(p, &a).map(ok))
    }

    #[tool(description = "フレームを削除する(最後の1枚は削除不可)")]
    fn frame_remove(
        &self,
        Parameters(a): Parameters<FrameIndexArgs>,
    ) -> Result<CallToolResult, ErrorData> {
        self.mutate(|p, _| frame::remove(p, a))
    }

    #[tool(description = "フレームを並べ替える")]
    fn frame_move(
        &self,
        Parameters(a): Parameters<FrameMoveArgs>,
    ) -> Result<CallToolResult, ErrorData> {
        self.mutate(|p, _| frame::reorder(p, a))
    }

    #[tool(description = "フレームの表示時間(ミリ秒)を変更する")]
    fn frame_duration(
        &self,
        Parameters(a): Parameters<FrameDurationArgs>,
    ) -> Result<CallToolResult, ErrorData> {
        self.mutate(|p, _| frame::duration(p, a))
    }

    #[tool(
        description = "全フレームを1枚のスプライトシートPNGにする。output省略時はbase64画像で返す。columnsで折り返し(省略時は横一列)。regionで各フレームの一部だけを切り抜き、framesで並べるフレームを選ぶ(小さな動きをコマ順に拡大して見比べる用途)"
    )]
    fn sheet_export(
        &self,
        Parameters(a): Parameters<SheetExportArgs>,
    ) -> Result<CallToolResult, ErrorData> {
        let spec = render::SheetSpec {
            columns: a.columns,
            scale: a.scale,
            region: a.region.as_deref(),
            frames: a.frames.as_deref(),
        };
        self.read(|p| match &a.output {
            Some(output) => {
                let layout = render::sheet_export_png(p, &PathBuf::from(output), spec)?;
                let mut data = serde_json::to_value(layout).expect("serializable");
                data["output"] = json!(output);
                Ok(ok(data))
            }
            None => {
                let (png, layout) = render::sheet_encode_png(p, spec)?;
                let data = serde_json::to_value(layout).expect("serializable");
                Ok(ok_with_png(data, png))
            }
        })
    }

    #[tool(
        description = "全フレームをAPNGまたはGIFファイルへ出力する。フレームごとのduration_msを反映。loops=0で無限ループ。GIFは255色まで(超過はエラー)・透明は二値・表示時間は10ms単位"
    )]
    fn animate_export(
        &self,
        Parameters(a): Parameters<AnimateExportArgs>,
    ) -> Result<CallToolResult, ErrorData> {
        self.read(|p| {
            let data = observe::animate_export(
                p,
                &PathBuf::from(&a.output),
                a.scale,
                a.loops.unwrap_or(0),
                a.format,
            )?;
            Ok(ok(data))
        })
    }

    #[tool(
        description = "操作列を一括実行する(全成功時のみ保存、単一undoエントリ)。summary=true で操作ごとの結果を省き、効かなかった操作(changed_pixels: 0)と警告だけを返す"
    )]
    fn batch(&self, Parameters(a): Parameters<BatchArgs>) -> Result<CallToolResult, ErrorData> {
        let batch_id = oplog::new_batch_id();
        let file = self.file.clone();
        let summary = a.summary;
        self.mutate(|p, _| {
            let data = batch::run(p, &file, a.operations, &batch_id)?;
            Ok(if summary {
                paint_ops::summary::summarize("batch", data)
            } else {
                data
            })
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
        let mut entry = LogEntry::new(oplog::SOURCE_MCP, command, args);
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
