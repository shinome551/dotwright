//! CLI(clap)とMCP(serde + schemars)が共有する引数定義。
//! doc commentはCLIヘルプとMCPツールスキーマの両方の説明文になる。
//! 未知フィールドはCLIの未知フラグ同様エラーにする(deny_unknown_fields)。

use clap::{Args, ValueEnum};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

fn one() -> usize {
    1
}

fn sixteen() -> usize {
    16
}

#[derive(Args, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct NewArgs {
    #[arg(long)]
    pub width: u32,
    #[arg(long)]
    pub height: u32,
    /// 背景レイヤーの初期色(省略時は透明)
    #[arg(long)]
    #[serde(default)]
    pub background: Option<String>,
    /// 既存ファイルがあっても上書きする
    #[arg(long)]
    #[serde(default)]
    pub force: bool,
}

/// レイヤー・パレット・region・checkpointなど、名前1つだけを取る操作の引数。
#[derive(Args, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct NameArgs {
    #[arg(long)]
    pub name: String,
}

#[derive(Args, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct LayerAddArgs {
    #[arg(long)]
    pub name: String,
    /// 挿入位置(0=最下層。省略時は最上層)
    #[arg(long)]
    #[serde(default)]
    pub index: Option<usize>,
}

#[derive(Args, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct LayerDescribeArgs {
    #[arg(long)]
    pub name: String,
    /// VLM向け意味タグ(例: character_head。空文字でクリア)
    #[arg(long)]
    #[serde(default)]
    pub tag: Option<String>,
    /// VLM向け自由記述(空文字でクリア)
    #[arg(long)]
    #[serde(default)]
    pub description: Option<String>,
}

#[derive(Args, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct LayerMergeArgs {
    /// 合成元(上のレイヤー)
    #[arg(long)]
    pub name: String,
    /// 合成先(下のレイヤー)
    #[arg(long)]
    pub into: String,
}

#[derive(Args, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DrawPixelArgs {
    #[arg(long, allow_negative_numbers = true)]
    pub x: i64,
    #[arg(long, allow_negative_numbers = true)]
    pub y: i64,
    /// 色(#RRGGBB / #RRGGBBAA / パレット名 / transparent)
    #[arg(long)]
    pub color: String,
    /// 置換ではなくalpha over合成で描画する
    #[arg(long)]
    #[serde(default)]
    pub blend: bool,
}

#[derive(Args, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DrawLineArgs {
    #[arg(long, allow_negative_numbers = true)]
    pub x1: i64,
    #[arg(long, allow_negative_numbers = true)]
    pub y1: i64,
    #[arg(long, allow_negative_numbers = true)]
    pub x2: i64,
    #[arg(long, allow_negative_numbers = true)]
    pub y2: i64,
    /// 色(#RRGGBB / #RRGGBBAA / パレット名 / transparent)
    #[arg(long)]
    pub color: String,
    /// 置換ではなくalpha over合成で描画する
    #[arg(long)]
    #[serde(default)]
    pub blend: bool,
}

#[derive(Args, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DrawRectArgs {
    #[arg(long, allow_negative_numbers = true)]
    pub x: i64,
    #[arg(long, allow_negative_numbers = true)]
    pub y: i64,
    #[arg(long)]
    pub width: u32,
    #[arg(long)]
    pub height: u32,
    /// 色(#RRGGBB / #RRGGBBAA / パレット名 / transparent)
    #[arg(long)]
    pub color: String,
    /// 内部も塗りつぶす(省略時は枠線のみ)
    #[arg(long)]
    #[serde(default)]
    pub fill: bool,
    /// 置換ではなくalpha over合成で描画する
    #[arg(long)]
    #[serde(default)]
    pub blend: bool,
}

#[derive(Args, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct FillArgs {
    #[arg(long, allow_negative_numbers = true)]
    pub x: i64,
    #[arg(long, allow_negative_numbers = true)]
    pub y: i64,
    /// 色(#RRGGBB / #RRGGBBAA / パレット名 / transparent)
    #[arg(long)]
    pub color: String,
}

#[derive(Args, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RegionDefineArgs {
    /// region名(例: head)。同名は上書き
    #[arg(long)]
    pub name: String,
    #[arg(long, allow_negative_numbers = true)]
    pub x: i64,
    #[arg(long, allow_negative_numbers = true)]
    pub y: i64,
    #[arg(long)]
    pub width: u32,
    #[arg(long)]
    pub height: u32,
}

#[derive(Args, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RegionCopyArgs {
    /// 対象矩形を名前付きregionで指定する(x等の座標指定と排他)
    #[arg(long)]
    #[serde(default)]
    pub region: Option<String>,
    #[arg(long, allow_negative_numbers = true)]
    #[serde(default)]
    pub x: Option<i64>,
    #[arg(long, allow_negative_numbers = true)]
    #[serde(default)]
    pub y: Option<i64>,
    #[arg(long)]
    #[serde(default)]
    pub width: Option<u32>,
    #[arg(long)]
    #[serde(default)]
    pub height: Option<u32>,
    /// 配置先左上のX座標
    #[arg(long, allow_negative_numbers = true)]
    pub to_x: i64,
    /// 配置先左上のY座標
    #[arg(long, allow_negative_numbers = true)]
    pub to_y: i64,
}

#[derive(Args, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RegionScaleArgs {
    /// 拡縮元の矩形を名前付きregionで指定する(x等の座標指定と排他)
    #[arg(long)]
    #[serde(default)]
    pub region: Option<String>,
    #[arg(long, allow_negative_numbers = true)]
    #[serde(default)]
    pub x: Option<i64>,
    #[arg(long, allow_negative_numbers = true)]
    #[serde(default)]
    pub y: Option<i64>,
    #[arg(long)]
    #[serde(default)]
    pub width: Option<u32>,
    #[arg(long)]
    #[serde(default)]
    pub height: Option<u32>,
    /// 配置先左上のX座標
    #[arg(long, allow_negative_numbers = true)]
    pub to_x: i64,
    /// 配置先左上のY座標
    #[arg(long, allow_negative_numbers = true)]
    pub to_y: i64,
    /// 拡縮後の幅
    #[arg(long)]
    pub to_width: u32,
    /// 拡縮後の高さ
    #[arg(long)]
    pub to_height: u32,
}

#[derive(Clone, Copy, ValueEnum, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum Axis {
    /// 左右反転
    H,
    /// 上下反転
    V,
}

#[derive(Args, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RegionMirrorArgs {
    /// 反転軸(h=左右 / v=上下)
    #[arg(long, value_enum)]
    pub axis: Axis,
    /// 対象矩形を名前付きregionで指定する(x等の座標指定と排他)
    #[arg(long)]
    #[serde(default)]
    pub region: Option<String>,
    #[arg(long, allow_negative_numbers = true)]
    #[serde(default)]
    pub x: Option<i64>,
    #[arg(long, allow_negative_numbers = true)]
    #[serde(default)]
    pub y: Option<i64>,
    #[arg(long)]
    #[serde(default)]
    pub width: Option<u32>,
    #[arg(long)]
    #[serde(default)]
    pub height: Option<u32>,
}

#[derive(Args, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RegionRecolorArgs {
    /// 置換対象の色(完全一致)
    #[arg(long)]
    pub from_color: String,
    /// 置換後の色
    #[arg(long)]
    pub to_color: String,
    /// 対象矩形を名前付きregionで指定する(x等の座標指定と排他)
    #[arg(long)]
    #[serde(default)]
    pub region: Option<String>,
    #[arg(long, allow_negative_numbers = true)]
    #[serde(default)]
    pub x: Option<i64>,
    #[arg(long, allow_negative_numbers = true)]
    #[serde(default)]
    pub y: Option<i64>,
    #[arg(long)]
    #[serde(default)]
    pub width: Option<u32>,
    #[arg(long)]
    #[serde(default)]
    pub height: Option<u32>,
}

#[derive(Args, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RegionRotateArgs {
    /// 時計回りの回転角度(90 / 180 / 270)
    #[arg(long)]
    pub degrees: u32,
    /// 対象矩形を名前付きregionで指定する(x等の座標指定と排他)
    #[arg(long)]
    #[serde(default)]
    pub region: Option<String>,
    #[arg(long, allow_negative_numbers = true)]
    #[serde(default)]
    pub x: Option<i64>,
    #[arg(long, allow_negative_numbers = true)]
    #[serde(default)]
    pub y: Option<i64>,
    #[arg(long)]
    #[serde(default)]
    pub width: Option<u32>,
    #[arg(long)]
    #[serde(default)]
    pub height: Option<u32>,
}

#[derive(Args, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct QuantizeArgs {
    /// 対象矩形を名前付きregionで指定する(x等の座標指定と排他。省略時はレイヤー全体)
    #[arg(long)]
    #[serde(default)]
    pub region: Option<String>,
    #[arg(long, allow_negative_numbers = true)]
    #[serde(default)]
    pub x: Option<i64>,
    #[arg(long, allow_negative_numbers = true)]
    #[serde(default)]
    pub y: Option<i64>,
    #[arg(long)]
    #[serde(default)]
    pub width: Option<u32>,
    #[arg(long)]
    #[serde(default)]
    pub height: Option<u32>,
}

#[derive(Args, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct GetPixelArgs {
    #[arg(long, allow_negative_numbers = true)]
    pub x: i64,
    #[arg(long, allow_negative_numbers = true)]
    pub y: i64,
    /// 対象レイヤー(省略時は合成結果)
    #[arg(long)]
    #[serde(default)]
    pub layer: Option<String>,
}

#[derive(Args, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AnalyzeArgs {
    /// 分析対象レイヤー(省略時は可視レイヤーの合成結果)
    #[arg(long)]
    #[serde(default)]
    pub layer: Option<String>,
    /// 名前付きregionの矩形内だけを分析する
    #[arg(long)]
    #[serde(default)]
    pub region: Option<String>,
    /// 色分布の上位件数(省略時は16)
    #[arg(long, default_value_t = 16)]
    #[serde(default = "sixteen")]
    pub top_colors: usize,
}

#[derive(Args, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PaletteAddArgs {
    #[arg(long)]
    pub name: String,
    /// 色(#RRGGBB / #RRGGBBAA)
    #[arg(long)]
    pub color: String,
}

#[derive(Clone, Copy, ValueEnum, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum PaletteModeArg {
    /// チェックなし(既定)
    Free,
    /// パレット外の色使用時に警告を付す
    Limited,
    /// パレット外の色指定をエラーにする
    Locked,
}

#[derive(Args, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PaletteModeArgs {
    /// 設定するモード(省略時は現在のモードを表示)
    #[arg(long, value_enum)]
    #[serde(default)]
    pub set: Option<PaletteModeArg>,
}

#[derive(Args, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct StepsArgs {
    /// 適用ステップ数(省略時は1)
    #[arg(long, default_value_t = 1)]
    #[serde(default = "one")]
    pub steps: usize,
}

#[derive(Args, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct FrameAddArgs {
    /// 挿入位置(0起点。省略時は末尾)
    #[arg(long)]
    #[serde(default)]
    pub index: Option<usize>,
    /// 指定フレームの完全な複製(ピクセル込み)を作る
    #[arg(long)]
    #[serde(default)]
    pub copy_from: Option<usize>,
    /// 表示時間ミリ秒(省略時は複製元/アクティブフレームの値を引き継ぐ)
    #[arg(long)]
    #[serde(default)]
    pub duration_ms: Option<u32>,
}

#[derive(Args, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct FrameIndexArgs {
    /// フレーム番号(0起点)
    #[arg(long)]
    pub index: usize,
}

#[derive(Args, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct FrameMoveArgs {
    /// 移動するフレーム番号(0起点)
    #[arg(long)]
    pub index: usize,
    /// 移動先の番号
    #[arg(long)]
    pub to: usize,
}

#[derive(Args, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct FrameDurationArgs {
    /// 表示時間(ミリ秒、1〜65535)
    #[arg(long)]
    pub ms: u32,
    /// 対象フレーム番号(省略時はアクティブフレーム)
    #[arg(long)]
    #[serde(default)]
    pub index: Option<usize>,
}
