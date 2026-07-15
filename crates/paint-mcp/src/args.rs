//! MCPツールのパラメータ定義。CLI(paint-cli/src/cli.rs)と同じ引数体系を
//! serde + schemars で表現する。未知フィールドはCLIの未知フラグ同様エラーにする。

use schemars::JsonSchema;
use serde::Deserialize;

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct NewArgs {
    pub width: u32,
    pub height: u32,
    /// 背景レイヤーの初期色(省略時は透明)
    #[serde(default)]
    pub background: Option<String>,
    /// 既存ファイルがあっても上書きする
    #[serde(default)]
    pub force: bool,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct LayerAddArgs {
    pub name: String,
    /// 挿入位置(0=最下層。省略時は最上層)
    #[serde(default)]
    pub index: Option<usize>,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct NameArgs {
    pub name: String,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct LayerDescribeArgs {
    pub name: String,
    /// VLM向け意味タグ(例: character_head。空文字でクリア)
    #[serde(default)]
    pub tag: Option<String>,
    /// VLM向け自由記述(空文字でクリア)
    #[serde(default)]
    pub description: Option<String>,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct LayerMergeArgs {
    /// 合成元(上のレイヤー)
    pub name: String,
    /// 合成先(下のレイヤー)
    pub into: String,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DrawPixelArgs {
    pub x: i64,
    pub y: i64,
    /// 色(#RRGGBB / #RRGGBBAA / パレット名 / transparent)
    pub color: String,
    /// 置換ではなくalpha over合成で描画する
    #[serde(default)]
    pub blend: bool,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DrawLineArgs {
    pub x1: i64,
    pub y1: i64,
    pub x2: i64,
    pub y2: i64,
    /// 色(#RRGGBB / #RRGGBBAA / パレット名 / transparent)
    pub color: String,
    /// 置換ではなくalpha over合成で描画する
    #[serde(default)]
    pub blend: bool,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DrawRectArgs {
    pub x: i64,
    pub y: i64,
    pub width: u32,
    pub height: u32,
    /// 色(#RRGGBB / #RRGGBBAA / パレット名 / transparent)
    pub color: String,
    /// 内部も塗りつぶす(省略時は枠線のみ)
    #[serde(default)]
    pub fill: bool,
    /// 置換ではなくalpha over合成で描画する
    #[serde(default)]
    pub blend: bool,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct FillArgs {
    pub x: i64,
    pub y: i64,
    /// 色(#RRGGBB / #RRGGBBAA / パレット名 / transparent)
    pub color: String,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RegionCopyArgs {
    /// 対象矩形を名前付きregionで指定する(x等の座標指定と排他)
    #[serde(default)]
    pub region: Option<String>,
    #[serde(default)]
    pub x: Option<i64>,
    #[serde(default)]
    pub y: Option<i64>,
    #[serde(default)]
    pub width: Option<u32>,
    #[serde(default)]
    pub height: Option<u32>,
    pub to_x: i64,
    pub to_y: i64,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RegionDefineArgs {
    /// region名(例: head)。同名は上書き
    pub name: String,
    pub x: i64,
    pub y: i64,
    pub width: u32,
    pub height: u32,
}

#[derive(Clone, Copy, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum AxisArg {
    /// 左右反転
    H,
    /// 上下反転
    V,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RegionMirrorArgs {
    /// 反転軸(h=左右 / v=上下)
    pub axis: AxisArg,
    /// 対象矩形を名前付きregionで指定する(x等の座標指定と排他)
    #[serde(default)]
    pub region: Option<String>,
    #[serde(default)]
    pub x: Option<i64>,
    #[serde(default)]
    pub y: Option<i64>,
    #[serde(default)]
    pub width: Option<u32>,
    #[serde(default)]
    pub height: Option<u32>,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RegionRecolorArgs {
    /// 置換対象の色(完全一致)
    pub from_color: String,
    /// 置換後の色
    pub to_color: String,
    /// 対象矩形を名前付きregionで指定する(x等の座標指定と排他)
    #[serde(default)]
    pub region: Option<String>,
    #[serde(default)]
    pub x: Option<i64>,
    #[serde(default)]
    pub y: Option<i64>,
    #[serde(default)]
    pub width: Option<u32>,
    #[serde(default)]
    pub height: Option<u32>,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RegionRotateArgs {
    /// 時計回りの回転角度(90 / 180 / 270)
    pub degrees: u32,
    /// 対象矩形を名前付きregionで指定する(x等の座標指定と排他)
    #[serde(default)]
    pub region: Option<String>,
    #[serde(default)]
    pub x: Option<i64>,
    #[serde(default)]
    pub y: Option<i64>,
    #[serde(default)]
    pub width: Option<u32>,
    #[serde(default)]
    pub height: Option<u32>,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RegionScaleArgs {
    /// 拡縮元の矩形を名前付きregionで指定する(x等の座標指定と排他)
    #[serde(default)]
    pub region: Option<String>,
    #[serde(default)]
    pub x: Option<i64>,
    #[serde(default)]
    pub y: Option<i64>,
    #[serde(default)]
    pub width: Option<u32>,
    #[serde(default)]
    pub height: Option<u32>,
    /// 配置先左上のX座標
    pub to_x: i64,
    /// 配置先左上のY座標
    pub to_y: i64,
    /// 拡縮後の幅
    pub to_width: u32,
    /// 拡縮後の高さ
    pub to_height: u32,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct QuantizeArgs {
    /// 対象矩形を名前付きregionで指定する(x等の座標指定と排他。省略時はレイヤー全体)
    #[serde(default)]
    pub region: Option<String>,
    #[serde(default)]
    pub x: Option<i64>,
    #[serde(default)]
    pub y: Option<i64>,
    #[serde(default)]
    pub width: Option<u32>,
    #[serde(default)]
    pub height: Option<u32>,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct GetPixelArgs {
    pub x: i64,
    pub y: i64,
    /// 対象レイヤー(省略時は合成結果)
    #[serde(default)]
    pub layer: Option<String>,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AnalyzeArgs {
    /// 分析対象レイヤー(省略時は可視レイヤーの合成結果)
    #[serde(default)]
    pub layer: Option<String>,
    /// 名前付きregionの矩形内だけを分析する
    #[serde(default)]
    pub region: Option<String>,
    /// 色分布の上位件数(省略時は16)
    #[serde(default)]
    pub top_colors: Option<usize>,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DiffArgs {
    /// 比較元checkpoint名
    pub from: String,
    /// 名前付きregionの矩形内だけを比較する
    #[serde(default)]
    pub region: Option<String>,
    /// 差分可視化PNG(base64)を応答に含める(省略時はtrue)
    #[serde(default)]
    pub image: Option<bool>,
    /// 差分画像の拡大倍率(省略時は長辺256px以上になる最小整数倍率)
    #[serde(default)]
    pub scale: Option<u32>,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ExportArgs {
    /// 出力先PNGファイルパス
    pub output: String,
    /// 拡大倍率(省略時は1)
    #[serde(default)]
    pub scale: Option<u32>,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PreviewArgs {
    /// 名前付きregionの矩形に切り抜いて出力する(grid時のラベルは絶対座標)
    #[serde(default)]
    pub region: Option<String>,
    /// 拡大倍率(省略時は長辺256px以上になる最小整数倍率。grid時は最低8)
    #[serde(default)]
    pub scale: Option<u32>,
    /// ピクセル境界線と座標ラベルを焼き込む(省略時はfalse)
    #[serde(default)]
    pub grid: Option<bool>,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PaletteAddArgs {
    pub name: String,
    /// 色(#RRGGBB / #RRGGBBAA)
    pub color: String,
}

#[derive(Clone, Copy, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum PaletteModeArg {
    /// チェックなし(既定)
    Free,
    /// パレット外の色使用時に警告を付す
    Limited,
    /// パレット外の色指定をエラーにする
    Locked,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PaletteModeArgs {
    /// 設定するモード(省略時は現在のモードを表示)
    #[serde(default)]
    pub set: Option<PaletteModeArg>,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct StepsArgs {
    /// 適用ステップ数(省略時は1)
    #[serde(default)]
    pub steps: Option<usize>,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct BatchArgs {
    /// 操作列(形式: [{"command": "draw.pixel", "args": {"x": 1, "y": 2, "color": "#ff0000"}}, ...])
    pub operations: Vec<BatchOpSpec>,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct BatchOpSpec {
    /// CLIのbatchスクリプトと同じドット区切りコマンド名(draw.pixel / region.move / layer.add など)
    pub command: String,
    #[serde(default)]
    pub args: serde_json::Map<String, serde_json::Value>,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct FrameAddArgs {
    /// 挿入位置(0起点。省略時は末尾)
    #[serde(default)]
    pub index: Option<usize>,
    /// 指定フレームの完全な複製(ピクセル込み)を作る
    #[serde(default)]
    pub copy_from: Option<usize>,
    /// 表示時間ミリ秒(省略時は複製元/アクティブフレームの値を引き継ぐ)
    #[serde(default)]
    pub duration_ms: Option<u32>,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct FrameIndexArgs {
    /// フレーム番号(0起点)
    pub index: usize,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct FrameMoveArgs {
    /// 移動するフレーム番号(0起点)
    pub index: usize,
    /// 移動先の番号
    pub to: usize,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct FrameDurationArgs {
    /// 表示時間(ミリ秒、1〜65535)
    pub ms: u32,
    /// 対象フレーム番号(省略時はアクティブフレーム)
    #[serde(default)]
    pub index: Option<usize>,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SheetExportArgs {
    /// 出力先PNGパス(省略時はファイル出力せずbase64画像で返す)
    #[serde(default)]
    pub output: Option<String>,
    /// 1行あたりのフレーム数(省略時は全フレーム横一列)
    #[serde(default)]
    pub columns: Option<u32>,
    /// 拡大倍率(省略時は1)
    #[serde(default)]
    pub scale: Option<u32>,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AnimateExportArgs {
    /// 出力先APNGパス
    pub output: String,
    /// 拡大倍率(省略時は1)
    #[serde(default)]
    pub scale: Option<u32>,
    /// 再生回数(省略時は0=無限ループ)
    #[serde(default)]
    pub loops: Option<u32>,
}
