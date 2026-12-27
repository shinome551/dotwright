//! CLI(clap)とMCP(serde + schemars)が共有する引数定義。
//! doc commentはCLIヘルプとMCPツールスキーマの両方の説明文になる。
//! 未知フィールドはCLIの未知フラグ同様エラーにする(deny_unknown_fields)。

use clap::{Args, ValueEnum};

pub use crate::depth::DepthArg;
pub use crate::mirror::MirrorAxis;
pub use crate::pixelmap::Legend;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

fn one() -> usize {
    1
}

fn sixteen() -> usize {
    16
}

fn one_u32() -> u32 {
    1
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
    /// 作成時に取り込むパレットファイル(.gpl / .hex / .paint)
    #[arg(long)]
    #[serde(default)]
    pub palette: Option<String>,
}

/// compact で落とす編集情報。
#[derive(Clone, Copy, PartialEq, ValueEnum, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub enum DropItem {
    /// パレット(パレット外の色の制限も解除する)
    Palette,
    /// 名前付きregion
    Regions,
    /// 操作列の定義(define)
    Definitions,
    /// 絵の側のランドマーク
    Landmarks,
    /// パース(消失点と地平線)
    Perspective,
    /// 非表示レイヤー
    HiddenLayers,
    /// 深度付きレイヤーの深度(通常のレイヤーになる)
    Depth,
}

#[derive(Args, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CompactArgs {
    /// 出力先の .paint(編集中のファイル自身は指定できない)
    #[arg(long)]
    pub output: String,
    /// 履歴・checkpoint・ガイドに加えて落とす物(コンマ区切りで複数可。省略時はすべて残す)
    #[arg(long, value_delimiter = ',')]
    #[serde(default)]
    pub drop: Vec<DropItem>,
    /// フレームごとに、見えている絵を1枚のレイヤーに統合する(非表示レイヤーと深度は落ちる)
    #[arg(long)]
    #[serde(default)]
    pub flatten: bool,
    /// 出力先に既存ファイルがあっても上書きする(古い操作ログは .1 へ退避)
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
    /// 深度付きレイヤーにする。描画に depth が必須になり、描く順番によらず手前の画素が残る
    #[arg(long)]
    #[serde(default)]
    pub depth_buffer: bool,
    /// 全フレームで共有するレイヤーにする。どのフレームで描いても全フレームに現れる(背景・マスクなど)
    #[arg(long)]
    #[serde(default)]
    pub shared: bool,
}

#[derive(Args, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct LayerDepthResetArgs {
    #[arg(long)]
    pub name: String,
    /// 戻す範囲(名前付きregion または座標 x,y,width,height。省略時はレイヤー全体)
    #[arg(long)]
    #[serde(default)]
    pub region: Option<String>,
}

#[derive(Args, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct LayerOpacityArgs {
    #[arg(long)]
    pub name: String,
    /// 不透明度 0-255(255=不透明、0=完全に透明)。合成時にピクセルのアルファへ乗算される
    #[arg(long)]
    pub opacity: u8,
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
    /// このレイヤーの不透明な部分だけに描く(アクティブレイヤーも可。描く前の状態で判定する。鏡写しにも効く)
    #[arg(long)]
    #[serde(default)]
    pub mask_layer: Option<String>,
    /// 深度(大きいほど手前)。一定値、または平面を決める3点 "x,y,深度 x,y,深度 x,y,深度"(画面座標)。深度付きレイヤーでは必須、ほかのレイヤーでは使えない
    #[arg(long, allow_hyphen_values = true)]
    #[serde(default)]
    pub depth: Option<DepthArg>,
    /// 左右対称に描く: 縦の軸で鏡写しを描き足す(値省略で中央、数値は軸のX座標で0.5刻み。例: 幅64の中央は31.5)
    #[arg(long, num_args = 0..=1, default_missing_value = "center", allow_negative_numbers = true)]
    #[serde(default)]
    pub mirror_x: Option<MirrorAxis>,
    /// 上下対称に描く: 横の軸で鏡写しを描き足す(値省略で中央、数値は軸のY座標で0.5刻み)
    #[arg(long, num_args = 0..=1, default_missing_value = "center", allow_negative_numbers = true)]
    #[serde(default)]
    pub mirror_y: Option<MirrorAxis>,
}

#[derive(Args, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DrawLineArgs {
    /// 始点と終点の画面座標(space を使わないときは x1 / y1 / x2 / y2 をすべて指定する)
    #[arg(long, allow_negative_numbers = true)]
    #[serde(default)]
    pub x1: Option<i64>,
    #[arg(long, allow_negative_numbers = true)]
    #[serde(default)]
    pub y1: Option<i64>,
    #[arg(long, allow_negative_numbers = true)]
    #[serde(default)]
    pub x2: Option<i64>,
    #[arg(long, allow_negative_numbers = true)]
    #[serde(default)]
    pub y2: Option<i64>,
    /// 画面座標の代わりに、登録したパースの空間の点 "横,高さ,奥行き" を2点以上並べる(3点以上は折れ線)。線の太さは画面上の画素数
    #[arg(long, allow_hyphen_values = true)]
    #[serde(default)]
    pub space: Option<String>,
    /// 色(#RRGGBB / #RRGGBBAA / パレット名 / transparent)
    #[arg(long)]
    pub color: String,
    /// 線の太さ(省略時は1。2以上は帯として塗り、端点は角。偶数幅は中心線の上/左へ寄る)
    #[arg(long, default_value_t = 1)]
    #[serde(default = "one_u32")]
    pub width: u32,
    /// 始点の太さ(0〜256、小数可。省略時は width)。指定すると終点の太さまで経路に沿って直線的に変わる。dash とは併用できない
    #[arg(long)]
    #[serde(default)]
    pub width_start: Option<f64>,
    /// 終点の太さ(0〜256、小数可。省略時は width)。0 で先端が尖る
    #[arg(long)]
    #[serde(default)]
    pub width_end: Option<f64>,
    /// 始点の端の形(省略時は flat)。太さが一定の線にも使える。dash とは併用できない
    #[arg(long, value_enum)]
    #[serde(default)]
    pub cap_start: Option<CapArg>,
    /// 終点の端の形(省略時は flat)。太さが一定の線にも使える。dash とは併用できない
    #[arg(long, value_enum)]
    #[serde(default)]
    pub cap_end: Option<CapArg>,
    /// 破線パターン "on,off"(ピクセル単位。例: 2,1)
    #[arg(long)]
    #[serde(default)]
    pub dash: Option<String>,
    /// 置換ではなくalpha over合成で描画する
    #[arg(long)]
    #[serde(default)]
    pub blend: bool,
    /// このレイヤーの不透明な部分だけに描く(アクティブレイヤーも可。描く前の状態で判定する。鏡写しにも効く)
    #[arg(long)]
    #[serde(default)]
    pub mask_layer: Option<String>,
    /// 深度(大きいほど手前)。一定値、または平面を決める3点 "x,y,深度 x,y,深度 x,y,深度"(画面座標)。深度付きレイヤーでは必須、ほかのレイヤーでは使えない
    #[arg(long, allow_hyphen_values = true)]
    #[serde(default)]
    pub depth: Option<DepthArg>,
    /// 左右対称に描く: 縦の軸で鏡写しを描き足す(値省略で中央、数値は軸のX座標で0.5刻み。例: 幅64の中央は31.5)
    #[arg(long, num_args = 0..=1, default_missing_value = "center", allow_negative_numbers = true)]
    #[serde(default)]
    pub mirror_x: Option<MirrorAxis>,
    /// 上下対称に描く: 横の軸で鏡写しを描き足す(値省略で中央、数値は軸のY座標で0.5刻み)
    #[arg(long, num_args = 0..=1, default_missing_value = "center", allow_negative_numbers = true)]
    #[serde(default)]
    pub mirror_y: Option<MirrorAxis>,
}

#[derive(Args, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DrawEllipseArgs {
    /// 外接矩形の左上X
    #[arg(long, allow_negative_numbers = true)]
    pub x: i64,
    /// 外接矩形の左上Y
    #[arg(long, allow_negative_numbers = true)]
    pub y: i64,
    /// 外接矩形の幅(直径)
    #[arg(long)]
    pub width: u32,
    /// 外接矩形の高さ(直径)
    #[arg(long)]
    pub height: u32,
    /// 色(fill時は内部の色、それ以外は輪郭の色)
    #[arg(long)]
    pub color: String,
    /// 内部も塗りつぶす(省略時は1px輪郭のみ)
    #[arg(long)]
    #[serde(default)]
    pub fill: bool,
    /// 輪郭の色(省略時はcolor)。fillと併用すると塗りと縁取りを1操作で描く
    #[arg(long)]
    #[serde(default)]
    pub stroke: Option<String>,
    /// 置換ではなくalpha over合成で描画する
    #[arg(long)]
    #[serde(default)]
    pub blend: bool,
    /// このレイヤーの不透明な部分だけに描く(アクティブレイヤーも可。描く前の状態で判定する。鏡写しにも効く)
    #[arg(long)]
    #[serde(default)]
    pub mask_layer: Option<String>,
    /// 深度(大きいほど手前)。一定値、または平面を決める3点 "x,y,深度 x,y,深度 x,y,深度"(画面座標)。深度付きレイヤーでは必須、ほかのレイヤーでは使えない
    #[arg(long, allow_hyphen_values = true)]
    #[serde(default)]
    pub depth: Option<DepthArg>,
    /// 左右対称に描く: 縦の軸で鏡写しを描き足す(値省略で中央、数値は軸のX座標で0.5刻み。例: 幅64の中央は31.5)
    #[arg(long, num_args = 0..=1, default_missing_value = "center", allow_negative_numbers = true)]
    #[serde(default)]
    pub mirror_x: Option<MirrorAxis>,
    /// 上下対称に描く: 横の軸で鏡写しを描き足す(値省略で中央、数値は軸のY座標で0.5刻み)
    #[arg(long, num_args = 0..=1, default_missing_value = "center", allow_negative_numbers = true)]
    #[serde(default)]
    pub mirror_y: Option<MirrorAxis>,
}

#[derive(Clone, Copy, Default, ValueEnum, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum FillRuleArg {
    /// 偶奇規則(自己交差の重なりは穴。既定)
    #[default]
    Evenodd,
    /// 非ゼロ巻き数規則(重なりも塗る)
    Nonzero,
}

#[derive(Args, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DrawPolygonArgs {
    /// 頂点列 "x,y x,y ..."(3点以上。小数可、整数はピクセル中心)。points と space はどちらか一方を指定する
    #[arg(long, allow_hyphen_values = true)]
    #[serde(default)]
    pub points: Option<String>,
    /// 登録したパースの空間の頂点列 "横,高さ,奥行き ..."(例: "0,0,0 0,40,0 0,40,30 0,0,30")
    #[arg(long, allow_hyphen_values = true)]
    #[serde(default)]
    pub space: Option<String>,
    /// 頂点を通る滑らかな閉曲線にする(果物・顔・雲など丸みのある形)。同じ頂点を2回続けて書くと、そこは角のまま残る
    #[arg(long)]
    #[serde(default)]
    pub smooth: bool,
    /// 色(#RRGGBB / #RRGGBBAA / パレット名 / transparent)
    #[arg(long)]
    pub color: String,
    /// 内部も塗りつぶす(辺上のピクセルも含む。省略時は閉じた輪郭のみ)
    #[arg(long)]
    #[serde(default)]
    pub fill: bool,
    /// 輪郭の色(省略時はcolor)。fillと併用すると塗りと縁取りを1操作で描く
    #[arg(long)]
    #[serde(default)]
    pub stroke: Option<String>,
    /// 自己交差時の塗り規則(evenodd / nonzero。省略時はevenodd)
    #[arg(long, value_enum, default_value_t = FillRuleArg::Evenodd)]
    #[serde(default)]
    pub rule: FillRuleArg,
    /// 置換ではなくalpha over合成で描画する
    #[arg(long)]
    #[serde(default)]
    pub blend: bool,
    /// このレイヤーの不透明な部分だけに描く(アクティブレイヤーも可。描く前の状態で判定する。鏡写しにも効く)
    #[arg(long)]
    #[serde(default)]
    pub mask_layer: Option<String>,
    /// 深度(大きいほど手前)。一定値、または平面を決める3点 "x,y,深度 x,y,深度 x,y,深度"(画面座標)。深度付きレイヤーでは必須、ほかのレイヤーでは使えない
    #[arg(long, allow_hyphen_values = true)]
    #[serde(default)]
    pub depth: Option<DepthArg>,
    /// 左右対称に描く: 縦の軸で鏡写しを描き足す(値省略で中央、数値は軸のX座標で0.5刻み。例: 幅64の中央は31.5)
    #[arg(long, num_args = 0..=1, default_missing_value = "center", allow_negative_numbers = true)]
    #[serde(default)]
    pub mirror_x: Option<MirrorAxis>,
    /// 上下対称に描く: 横の軸で鏡写しを描き足す(値省略で中央、数値は軸のY座標で0.5刻み)
    #[arg(long, num_args = 0..=1, default_missing_value = "center", allow_negative_numbers = true)]
    #[serde(default)]
    pub mirror_y: Option<MirrorAxis>,
}

#[derive(Args, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DrawCurveArgs {
    /// 制御点 "x,y x,y x,y"(3点=2次ベジェ / 4点=3次ベジェ。始点と終点を通る)
    #[arg(long, allow_hyphen_values = true)]
    pub points: String,
    /// 色(#RRGGBB / #RRGGBBAA / パレット名 / transparent)
    #[arg(long)]
    pub color: String,
    /// 線の太さ(省略時は1)
    #[arg(long, default_value_t = 1)]
    #[serde(default = "one_u32")]
    pub width: u32,
    /// 始点の太さ(0〜256、小数可。省略時は width)。指定すると終点の太さまで経路に沿って直線的に変わる。dash とは併用できない
    #[arg(long)]
    #[serde(default)]
    pub width_start: Option<f64>,
    /// 終点の太さ(0〜256、小数可。省略時は width)。0 で先端が尖る
    #[arg(long)]
    #[serde(default)]
    pub width_end: Option<f64>,
    /// 始点の端の形(省略時は flat)。太さが一定の線にも使える。dash とは併用できない
    #[arg(long, value_enum)]
    #[serde(default)]
    pub cap_start: Option<CapArg>,
    /// 終点の端の形(省略時は flat)。太さが一定の線にも使える。dash とは併用できない
    #[arg(long, value_enum)]
    #[serde(default)]
    pub cap_end: Option<CapArg>,
    /// 破線パターン "on,off"(ピクセル単位。例: 2,1)
    #[arg(long)]
    #[serde(default)]
    pub dash: Option<String>,
    /// 置換ではなくalpha over合成で描画する
    #[arg(long)]
    #[serde(default)]
    pub blend: bool,
    /// このレイヤーの不透明な部分だけに描く(アクティブレイヤーも可。描く前の状態で判定する。鏡写しにも効く)
    #[arg(long)]
    #[serde(default)]
    pub mask_layer: Option<String>,
    /// 深度(大きいほど手前)。一定値、または平面を決める3点 "x,y,深度 x,y,深度 x,y,深度"(画面座標)。深度付きレイヤーでは必須、ほかのレイヤーでは使えない
    #[arg(long, allow_hyphen_values = true)]
    #[serde(default)]
    pub depth: Option<DepthArg>,
    /// 左右対称に描く: 縦の軸で鏡写しを描き足す(値省略で中央、数値は軸のX座標で0.5刻み。例: 幅64の中央は31.5)
    #[arg(long, num_args = 0..=1, default_missing_value = "center", allow_negative_numbers = true)]
    #[serde(default)]
    pub mirror_x: Option<MirrorAxis>,
    /// 上下対称に描く: 横の軸で鏡写しを描き足す(値省略で中央、数値は軸のY座標で0.5刻み)
    #[arg(long, num_args = 0..=1, default_missing_value = "center", allow_negative_numbers = true)]
    #[serde(default)]
    pub mirror_y: Option<MirrorAxis>,
}

#[derive(Args, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct OutlineArgs {
    /// 縁取りの色
    #[arg(long)]
    pub color: String,
    /// 対象レイヤー(省略時はアクティブレイヤー)
    #[arg(long)]
    #[serde(default)]
    pub layer: Option<String>,
    /// 斜め方向も縁取る(8近傍。省略時は上下左右の4近傍)
    #[arg(long)]
    #[serde(default)]
    pub corners: bool,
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
    /// 枠線の色(省略時はcolor)。fillと併用すると塗りと縁取りを1操作で描く
    #[arg(long)]
    #[serde(default)]
    pub stroke: Option<String>,
    /// 置換ではなくalpha over合成で描画する
    #[arg(long)]
    #[serde(default)]
    pub blend: bool,
    /// このレイヤーの不透明な部分だけに描く(アクティブレイヤーも可。描く前の状態で判定する。鏡写しにも効く)
    #[arg(long)]
    #[serde(default)]
    pub mask_layer: Option<String>,
    /// 深度(大きいほど手前)。一定値、または平面を決める3点 "x,y,深度 x,y,深度 x,y,深度"(画面座標)。深度付きレイヤーでは必須、ほかのレイヤーでは使えない
    #[arg(long, allow_hyphen_values = true)]
    #[serde(default)]
    pub depth: Option<DepthArg>,
    /// 左右対称に描く: 縦の軸で鏡写しを描き足す(値省略で中央、数値は軸のX座標で0.5刻み。例: 幅64の中央は31.5)
    #[arg(long, num_args = 0..=1, default_missing_value = "center", allow_negative_numbers = true)]
    #[serde(default)]
    pub mirror_x: Option<MirrorAxis>,
    /// 上下対称に描く: 横の軸で鏡写しを描き足す(値省略で中央、数値は軸のY座標で0.5刻み)
    #[arg(long, num_args = 0..=1, default_missing_value = "center", allow_negative_numbers = true)]
    #[serde(default)]
    pub mirror_y: Option<MirrorAxis>,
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
    /// 塗りの壁にするレイヤー(線画など。複数指定可)。色がある画素は半透明でも壁になる。非表示のレイヤーも使える
    #[arg(long = "boundary-layer")]
    #[serde(default)]
    pub boundary_layer: Vec<String>,
    /// 開始点の色とみなす色の距離(RGBA の差の二乗和の平方根、0〜510。省略時は0=完全一致)
    #[arg(long, default_value_t = 0.0)]
    #[serde(default)]
    pub tolerance: f64,
    /// 塗った領域を外側へ広げるピクセル数(0〜64)。boundary_layer 指定時は壁の下だけへ広げる
    #[arg(long, default_value_t = 0)]
    #[serde(default)]
    pub grow: u32,
    /// 塗る範囲を制限する(登録名 または x,y,width,height)
    #[arg(long)]
    #[serde(default)]
    pub region: Option<String>,
    /// このレイヤーの不透明な部分だけを塗る範囲にする(アクティブレイヤーも可)。開始点もその中に置く
    #[arg(long)]
    #[serde(default)]
    pub mask_layer: Option<String>,
    /// 深度(大きいほど手前)。一定値、または平面を決める3点 "x,y,深度 x,y,深度 x,y,深度"(画面座標)。深度付きレイヤーでは必須、ほかのレイヤーでは使えない
    #[arg(long, allow_hyphen_values = true)]
    #[serde(default)]
    pub depth: Option<DepthArg>,
    /// 左右対称に描く: 縦の軸で鏡写しを描き足す(値省略で中央、数値は軸のX座標で0.5刻み。例: 幅64の中央は31.5)
    #[arg(long, num_args = 0..=1, default_missing_value = "center", allow_negative_numbers = true)]
    #[serde(default)]
    pub mirror_x: Option<MirrorAxis>,
    /// 上下対称に描く: 横の軸で鏡写しを描き足す(値省略で中央、数値は軸のY座標で0.5刻み)
    #[arg(long, num_args = 0..=1, default_missing_value = "center", allow_negative_numbers = true)]
    #[serde(default)]
    pub mirror_y: Option<MirrorAxis>,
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

#[derive(Clone, Copy, Default, ValueEnum, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum FalloffArg {
    /// 中心付近と円の縁でなだらかに変わる
    #[default]
    Smooth,
    /// 中心からの距離に比例して減る(中心が尖った形に動く)
    Linear,
}

#[derive(Args, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RegionWarpArgs {
    /// 動かす円の中心X(小数可)。ここにある絵が dx / dy だけ動く
    #[arg(long, allow_negative_numbers = true)]
    pub x: f64,
    /// 動かす円の中心Y(小数可)
    #[arg(long, allow_negative_numbers = true)]
    pub y: f64,
    /// 影響する円の半径(小数可)。円の外は変わらない
    #[arg(long)]
    pub radius: f64,
    /// 右への移動量(小数可。負で左)。dy と合わせた距離は半径の半分まで
    #[arg(long, default_value_t = 0.0, allow_negative_numbers = true)]
    #[serde(default)]
    pub dx: f64,
    /// 下への移動量(小数可。負で上)
    #[arg(long, default_value_t = 0.0, allow_negative_numbers = true)]
    #[serde(default)]
    pub dy: f64,
    /// 円の縁へ向かって移動量が減る形
    #[arg(long, value_enum, default_value = "smooth")]
    #[serde(default)]
    pub falloff: FalloffArg,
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
    /// 指定した矩形内だけを分析する(名前付きregion または座標 x,y,width,height)
    #[arg(long)]
    #[serde(default)]
    pub region: Option<String>,
    /// 色分布の上位件数(省略時は16)
    #[arg(long, default_value_t = 16)]
    #[serde(default = "sixteen")]
    pub top_colors: usize,
    /// 合成から外すレイヤー(複数指定可。--layer とは併用不可)
    #[arg(long = "exclude-layer")]
    #[serde(default)]
    pub exclude_layer: Vec<String>,
    /// 背景色(色 / パレット名 / auto=四隅の色)。画像の外周に接するこの色の連結領域を透明扱いにする
    #[arg(long)]
    #[serde(default)]
    pub background: Option<String>,
    /// 絵の代わりに参照ガイド(guide set で設定)を、キャンバスに写した状態で分析する(レイヤー指定とは併用不可)
    #[arg(long)]
    #[serde(default)]
    pub guide: bool,
    /// 周波数帯域比 frequency_bands(低/中/高/超高域。細かさの指標)も計算する
    #[arg(long)]
    #[serde(default)]
    pub bands: bool,
    /// 線の質 lines(1px幅の線の余分な角 doubles と、段の長さの乱れ jaggies)も調べる
    #[arg(long)]
    #[serde(default)]
    pub lines: bool,
    /// 線の質を調べる色(色 / パレット名。省略時は全色)。指定すると lines も有効になる
    #[arg(long)]
    #[serde(default)]
    pub line_color: Option<String>,
    /// 応答に含めるフィールド(カンマ区切り。例: non_transparent_bbox,symmetry)。省略時は全部
    #[arg(long, value_delimiter = ',')]
    #[serde(default)]
    pub fields: Vec<String>,
}

#[derive(Args, Serialize, Deserialize, JsonSchema, Default)]
#[serde(deny_unknown_fields)]
pub struct InfoArgs {
    /// パレットの一覧を省く(件数は palette_size に残る)
    #[arg(long)]
    #[serde(default)]
    pub no_palette: bool,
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

#[derive(Args, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PaletteImportArgs {
    /// 取り込むパレットファイル(.gpl / .hex / .paint)
    #[arg(long)]
    pub from: String,
    /// 既存のパレットを捨てて置き換える(省略時は同名を更新し未登録を追加)
    #[arg(long)]
    #[serde(default)]
    pub replace: bool,
}

#[derive(Args, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PaletteExportArgs {
    /// 出力先(.gpl / .hex)
    #[arg(long)]
    pub output: String,
}

#[derive(Args, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct StampArgs {
    /// 貼り付け元の .paint(参照ではなくコピーとして貼る)
    #[arg(long)]
    pub from: String,
    /// 貼り付け元のレイヤー(省略時は可視レイヤーの合成結果。名指しなら非表示でも可)
    #[arg(long)]
    #[serde(default)]
    pub layer: Option<String>,
    /// 貼り付け元のフレーム番号(省略時はそのアクティブフレーム)
    #[arg(long)]
    #[serde(default)]
    pub frame: Option<usize>,
    /// 貼り付け先左上のX座標
    #[arg(long, allow_negative_numbers = true)]
    pub x: i64,
    /// 貼り付け先左上のY座標
    #[arg(long, allow_negative_numbers = true)]
    pub y: i64,
    /// 半透明ピクセルをalpha over合成する(省略時は不透明部を置換。完全透明は常に貼らない)
    #[arg(long)]
    #[serde(default)]
    pub blend: bool,
    /// 深度(大きいほど手前)。一定値、または平面を決める3点 "x,y,深度 x,y,深度 x,y,深度"(画面座標)。深度付きレイヤーでは必須、ほかのレイヤーでは使えない
    #[arg(long, allow_hyphen_values = true)]
    #[serde(default)]
    pub depth: Option<DepthArg>,
}

#[derive(Clone, Copy, Default, ValueEnum, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum ResampleArg {
    /// 覆う範囲の平均(細い線が消えにくい。中間色と半透明が生まれる)
    #[default]
    Average,
    /// 中心の最近傍(元の色だけを使う)
    Nearest,
}

#[derive(Args, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ImportPngArgs {
    /// 取り込むPNGファイル
    #[arg(long)]
    pub input: String,
    /// 作成するレイヤー名(既存名はエラー)
    #[arg(long)]
    pub layer: String,
    /// 配置先左上のX座標(省略時は0。fit では中央)
    #[arg(long, allow_negative_numbers = true)]
    #[serde(default)]
    pub x: Option<i64>,
    /// 配置先左上のY座標(省略時は0。fit では中央)
    #[arg(long, allow_negative_numbers = true)]
    #[serde(default)]
    pub y: Option<i64>,
    /// 元画像に対する倍率(小数可。省略時は等倍)
    #[arg(long)]
    #[serde(default)]
    pub scale: Option<f64>,
    /// キャンバスより大きい画像を、縦横比を保って収まるまで縮小する(小さい画像は等倍)。scale とは併用不可
    #[arg(long)]
    #[serde(default)]
    pub fit: bool,
    /// 縮小時の補間(拡大は常に nearest)
    #[arg(long, value_enum, default_value = "average")]
    #[serde(default)]
    pub resample: ResampleArg,
    /// 背景色(色 / パレット名 / auto=四隅の色)。外周に接するこの色の連結領域を透明にして取り込む
    #[arg(long)]
    #[serde(default)]
    pub background: Option<String>,
    /// 輪郭に囲まれた内側も含め、画像全体の背景色を透明にする(線画の下に色レイヤーを敷くとき)
    #[arg(long)]
    #[serde(default)]
    pub background_all: bool,
    /// 背景色とみなす色の距離(RGBA の差の二乗和の平方根、0〜510。省略時は0=完全一致)。線の縁のぼけた白を除く
    #[arg(long)]
    #[serde(default)]
    pub background_tolerance: Option<f64>,
    /// 取り込み時にパレット最近傍色へ減色する(palette locked では必須)
    #[arg(long)]
    #[serde(default)]
    pub quantize: bool,
}

#[derive(Clone, Copy, ValueEnum, Serialize, Deserialize, JsonSchema)]
pub enum FontArg {
    /// 5x7(1px 線の標準字形)
    #[value(name = "5x7")]
    #[serde(rename = "5x7")]
    F5x7,
    /// 3x5(極小。scale 2 で太字の代わりにもなる)
    #[value(name = "3x5")]
    #[serde(rename = "3x5")]
    F3x5,
}

fn font_default() -> FontArg {
    FontArg::F5x7
}

#[derive(Args, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DrawTextArgs {
    /// 左上X
    #[arg(long, allow_negative_numbers = true)]
    pub x: i64,
    /// 左上Y
    #[arg(long, allow_negative_numbers = true)]
    pub y: i64,
    /// 文字列(ASCII の数字・英字・記号。英小文字は大文字の字形。改行で次の行)
    #[arg(long)]
    pub text: String,
    /// 内蔵フォント
    #[arg(long, value_enum, default_value_t = FontArg::F5x7)]
    #[serde(default = "font_default")]
    pub font: FontArg,
    /// 整数倍率(省略時は1)
    #[arg(long, default_value_t = 1)]
    #[serde(default = "one_u32")]
    pub scale: u32,
    /// 文字間・行間の空き(倍率前のピクセル数。省略時は1)
    #[arg(long, default_value_t = 1)]
    #[serde(default = "one_u32")]
    pub spacing: u32,
    /// 色(#RRGGBB / #RRGGBBAA / パレット名 / transparent)
    #[arg(long)]
    pub color: String,
    /// 置換ではなくalpha over合成で描画する
    #[arg(long)]
    #[serde(default)]
    pub blend: bool,
    /// このレイヤーの不透明な部分だけに描く(アクティブレイヤーも可。描く前の状態で判定する。鏡写しにも効く)
    #[arg(long)]
    #[serde(default)]
    pub mask_layer: Option<String>,
    /// 深度(大きいほど手前)。一定値、または平面を決める3点 "x,y,深度 x,y,深度 x,y,深度"(画面座標)。深度付きレイヤーでは必須、ほかのレイヤーでは使えない
    #[arg(long, allow_hyphen_values = true)]
    #[serde(default)]
    pub depth: Option<DepthArg>,
    /// 左右対称に描く: 縦の軸で鏡写しを描き足す(値省略で中央、数値は軸のX座標で0.5刻み。例: 幅64の中央は31.5)
    #[arg(long, num_args = 0..=1, default_missing_value = "center", allow_negative_numbers = true)]
    #[serde(default)]
    pub mirror_x: Option<MirrorAxis>,
    /// 上下対称に描く: 横の軸で鏡写しを描き足す(値省略で中央、数値は軸のY座標で0.5刻み)
    #[arg(long, num_args = 0..=1, default_missing_value = "center", allow_negative_numbers = true)]
    #[serde(default)]
    pub mirror_y: Option<MirrorAxis>,
}

#[derive(Clone, Copy, ValueEnum, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum GradientAxisArg {
    /// 縦(上が from、下が to)
    V,
    /// 横(左が from、右が to)
    H,
}

fn axis_default() -> GradientAxisArg {
    GradientAxisArg::V
}

#[derive(Clone, Copy, ValueEnum, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum CapArg {
    /// 角(端点のピクセルまで)
    Flat,
    /// 端点を中心とする半円
    Round,
    /// 端点から太さの半分だけ外へ伸びる三角形
    Pointed,
}

#[derive(Clone, Copy, ValueEnum, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum DitherArg {
    /// RGBA を線形補間する(中間色を作るので palette locked では使えない)
    None,
    /// 4x4 Bayer ディザで from / to の2色だけを並べて濃度を表す
    Bayer4,
}

fn dither_default() -> DitherArg {
    DitherArg::None
}

#[derive(Args, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DrawGradientArgs {
    #[arg(long, allow_negative_numbers = true)]
    pub x: i64,
    #[arg(long, allow_negative_numbers = true)]
    pub y: i64,
    #[arg(long)]
    pub width: u32,
    #[arg(long)]
    pub height: u32,
    /// 始端の色(#RRGGBB / #RRGGBBAA / パレット名)
    #[arg(long)]
    pub from: String,
    /// 終端の色
    #[arg(long)]
    pub to: String,
    /// 変化の方向(省略時は v)
    #[arg(long, value_enum, default_value_t = GradientAxisArg::V)]
    #[serde(default = "axis_default")]
    pub axis: GradientAxisArg,
    /// ディザ(省略時は none)
    #[arg(long, value_enum, default_value_t = DitherArg::None)]
    #[serde(default = "dither_default")]
    pub dither: DitherArg,
    /// このレイヤーの不透明な部分だけに描く(アクティブレイヤーも可。描く前の状態で判定する。鏡写しにも効く)
    #[arg(long)]
    #[serde(default)]
    pub mask_layer: Option<String>,
    /// 深度(大きいほど手前)。一定値、または平面を決める3点 "x,y,深度 x,y,深度 x,y,深度"(画面座標)。深度付きレイヤーでは必須、ほかのレイヤーでは使えない
    #[arg(long, allow_hyphen_values = true)]
    #[serde(default)]
    pub depth: Option<DepthArg>,
    /// 左右対称に描く: 縦の軸で鏡写しを描き足す(値省略で中央、数値は軸のX座標で0.5刻み。例: 幅64の中央は31.5)
    #[arg(long, num_args = 0..=1, default_missing_value = "center", allow_negative_numbers = true)]
    #[serde(default)]
    pub mirror_x: Option<MirrorAxis>,
    /// 上下対称に描く: 横の軸で鏡写しを描き足す(値省略で中央、数値は軸のY座標で0.5刻み)
    #[arg(long, num_args = 0..=1, default_missing_value = "center", allow_negative_numbers = true)]
    #[serde(default)]
    pub mirror_y: Option<MirrorAxis>,
}

/// アニメーションの出力形式。
#[derive(Clone, Copy, PartialEq, Eq, ValueEnum, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum AnimateFormat {
    /// アニメーションPNG(フルカラー・半透明対応)
    Apng,
    /// アニメーションGIF(255色まで・透明は二値・表示時間は10ms単位)
    Gif,
}

/// 文字グリッドで一括描画する(1文字=1ピクセル)。
#[derive(Args, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DrawGridArgs {
    /// グリッド左上X
    #[arg(long, allow_negative_numbers = true)]
    pub x: i64,
    /// グリッド左上Y
    #[arg(long, allow_negative_numbers = true)]
    pub y: i64,
    /// 行を改行(または2文字の \n)で区切った文字グリッド。空白は凡例に無ければ描かない
    #[arg(long, allow_hyphen_values = true)]
    pub map: String,
    /// 文字→色の凡例(JSON。例: {".": "transparent", "#": "outline"})。値 null は描かない
    #[arg(long)]
    pub legend: Legend,
    /// 置換ではなくalpha over合成で描画する
    #[arg(long)]
    #[serde(default)]
    pub blend: bool,
    /// このレイヤーの不透明な部分だけに描く(アクティブレイヤーも可。描く前の状態で判定する。鏡写しにも効く)
    #[arg(long)]
    #[serde(default)]
    pub mask_layer: Option<String>,
    /// 深度(大きいほど手前)。一定値、または平面を決める3点 "x,y,深度 x,y,深度 x,y,深度"(画面座標)。深度付きレイヤーでは必須、ほかのレイヤーでは使えない
    #[arg(long, allow_hyphen_values = true)]
    #[serde(default)]
    pub depth: Option<DepthArg>,
    /// 左右対称に描く: 縦の軸で鏡写しを描き足す(値省略で中央、数値は軸のX座標で0.5刻み)
    #[arg(long, num_args = 0..=1, default_missing_value = "center", allow_negative_numbers = true)]
    #[serde(default)]
    pub mirror_x: Option<MirrorAxis>,
    /// 上下対称に描く: 横の軸で鏡写しを描き足す(値省略で中央、数値は軸のY座標で0.5刻み)
    #[arg(long, num_args = 0..=1, default_missing_value = "center", allow_negative_numbers = true)]
    #[serde(default)]
    pub mirror_y: Option<MirrorAxis>,
}

/// スタンプ(小さな文字グリッド)を領域内へ乱数で散らす。
#[derive(Args, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DrawScatterArgs {
    /// スタンプの文字グリッド(draw grid の map と同じ形式。最大64x64)。複数指定すると1つずつ乱数で選ぶ(同じものを重ねて渡すと出やすくなる)
    #[arg(long, required = true, allow_hyphen_values = true)]
    pub stamp: Vec<String>,
    /// 文字→色の凡例(JSON)。"leaf|leaf_dark" のように | で区切るとスタンプごとに1色を選ぶ(複数の文字で同じ順番の色が選ばれる)
    #[arg(long)]
    pub legend: Legend,
    /// 散らす数(count / density / grid のどれか1つ)
    #[arg(long)]
    #[serde(default)]
    pub count: Option<u32>,
    /// 散らす密度: スタンプの面積の合計 ÷ 対象の面積(重なりは考えない。例: 0.3)
    #[arg(long)]
    #[serde(default)]
    pub density: Option<f64>,
    /// 散らす範囲(名前付きregion または座標 x,y,width,height。省略時はキャンバス全体)
    #[arg(long)]
    #[serde(default)]
    pub region: Option<String>,
    /// このレイヤーの不透明な部分だけに描く(アクティブレイヤーも可。描く前の状態で判定する)
    #[arg(long)]
    #[serde(default)]
    pub mask_layer: Option<String>,
    /// スタンプの中心どうしの最小距離(ピクセル。省略時は0=制限なし)
    #[arg(long, default_value_t = 0)]
    #[serde(default)]
    pub spacing: u32,
    /// 乱数で散らさず、横,縦 の間隔(ピクセル。例: 16,8)で格子状に敷き詰める。count / density / spacing とは併用不可
    #[arg(long)]
    #[serde(default)]
    pub grid: Option<String>,
    /// 格子の基準点 x,y(キャンバス座標。ここに型の左上が来る。省略時は 0,0)
    #[arg(long, allow_hyphen_values = true)]
    #[serde(default)]
    pub origin: Option<String>,
    /// 格子の段ごとに右へずらす幅(ピクセル。レンガ・瓦は横の間隔の半分)
    #[arg(long, default_value_t = 0, allow_negative_numbers = true)]
    #[serde(default)]
    pub row_shift: i64,
    /// 左右反転をランダムに混ぜる
    #[arg(long)]
    #[serde(default)]
    pub flip_x: bool,
    /// 上下反転をランダムに混ぜる
    #[arg(long)]
    #[serde(default)]
    pub flip_y: bool,
    /// 90度単位の回転をランダムに混ぜる
    #[arg(long)]
    #[serde(default)]
    pub rotate: bool,
    /// 乱数シード(同じ指定なら同じ結果。変えると別の散らばり方になる)
    #[arg(long, default_value_t = 0)]
    #[serde(default)]
    pub seed: u64,
    /// 置換ではなくalpha over合成で描画する
    #[arg(long)]
    #[serde(default)]
    pub blend: bool,
    /// 深度(大きいほど手前)。一定値、または平面を決める3点 "x,y,深度 x,y,深度 x,y,深度"(画面座標)。深度付きレイヤーでは必須、ほかのレイヤーでは使えない
    #[arg(long, allow_hyphen_values = true)]
    #[serde(default)]
    pub depth: Option<DepthArg>,
}

/// 領域を文字グリッド+凡例で返す。
#[derive(Args, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct GetGridArgs {
    /// 領域の左上X(x / y / width / height は4つ全部指定か全部省略。省略時はキャンバス全体)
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
    /// 名前付きregionの矩形を対象にする(x / y / width / height とは併用不可)
    #[arg(long)]
    #[serde(default)]
    pub region: Option<String>,
    /// 対象レイヤー(省略時は合成結果)
    #[arg(long)]
    #[serde(default)]
    pub layer: Option<String>,
    /// 使いたい文字の凡例(draw grid と同じ形式)。含まれない色には自動で文字を割り当てる
    #[arg(long)]
    #[serde(default)]
    pub legend: Option<Legend>,
    /// 凡例の色をパレット名ではなく #RRGGBBAA で返す(パレットの無い別キャンバスへそのまま渡せる)
    #[arg(long)]
    #[serde(default)]
    pub hex: bool,
}

#[derive(Args, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct GuideSetArgs {
    /// 参照画像(PNG)。.paint に埋め込むので、以後元ファイルは不要
    #[arg(long)]
    pub input: String,
    /// 画像の左上を置くキャンバス座標(省略時は中央。キャンバス外も可)
    #[arg(long, allow_negative_numbers = true)]
    #[serde(default)]
    pub x: Option<i64>,
    #[arg(long, allow_negative_numbers = true)]
    #[serde(default)]
    pub y: Option<i64>,
    /// 元画像に対する倍率(小数可。省略時はキャンバスに収まる最大)
    #[arg(long)]
    #[serde(default)]
    pub scale: Option<f64>,
    /// 重ね合わせ表示の不透明度(0-255。省略時は128)
    #[arg(long)]
    #[serde(default)]
    pub opacity: Option<u8>,
    /// 参照画像の背景色(色 / パレット名 / auto=四隅の色)。外周に接するこの色の連結領域を透明にして取り込む
    #[arg(long)]
    #[serde(default)]
    pub background: Option<String>,
}

/// 指定した項目だけを変える。
#[derive(Args, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct GuideAdjustArgs {
    /// 画像の左上を置くキャンバス座標
    #[arg(long, allow_negative_numbers = true)]
    #[serde(default)]
    pub x: Option<i64>,
    #[arg(long, allow_negative_numbers = true)]
    #[serde(default)]
    pub y: Option<i64>,
    /// 元画像に対する倍率(左上の位置は動かない)
    #[arg(long)]
    #[serde(default)]
    pub scale: Option<f64>,
    /// 重ね合わせ表示の不透明度(0-255)
    #[arg(long)]
    #[serde(default)]
    pub opacity: Option<u8>,
}

#[derive(Args, Serialize, Deserialize, JsonSchema, Default)]
#[serde(deny_unknown_fields)]
pub struct FrameDiffArgs {
    /// 比べる範囲(名前付きregion または座標 x,y,width,height)
    #[arg(long)]
    #[serde(default)]
    pub region: Option<String>,
    /// 単一レイヤーだけを比べる(省略時は可視レイヤーの合成結果。無いフレームでは透明とみなす)
    #[arg(long)]
    #[serde(default)]
    pub layer: Option<String>,
    /// 合成から外すレイヤー(複数指定可。layer とは併用不可)
    #[arg(long = "exclude-layer")]
    #[serde(default)]
    pub exclude_layer: Vec<String>,
    /// 最終フレームから先頭へ戻る継ぎ目を測らない(繰り返さない動き用)
    #[arg(long)]
    #[serde(default)]
    pub no_loop: bool,
}

/// ランドマークを置く側。
#[derive(Clone, Copy, PartialEq, Eq, Default, ValueEnum, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum LandmarkSide {
    /// 描いている絵(全フレーム共通)
    #[default]
    Canvas,
    /// 参照ガイド(画像に結び付き、ガイドの位置・倍率に追随する)
    Guide,
}

#[derive(Args, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct LandmarkAddArgs {
    /// 点の名前(例: top, chin, eye)。同じ側の同名は上書き。空白と : / = , は使えない
    #[arg(long)]
    pub name: String,
    /// キャンバス座標(小数可。整数がピクセルの中心)
    #[arg(long, allow_negative_numbers = true)]
    pub x: f64,
    #[arg(long, allow_negative_numbers = true)]
    pub y: f64,
    /// 点を置く側(絵とガイドの両方に同じ名前で置くと比べられる)
    #[arg(long, value_enum, default_value_t = LandmarkSide::Canvas)]
    #[serde(default)]
    pub on: LandmarkSide,
    /// x / y を参照画像(元画像)の画素座標とみなす(ガイド側のみ)
    #[arg(long)]
    #[serde(default)]
    pub source_coords: bool,
}

#[derive(Args, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct LandmarkRemoveArgs {
    #[arg(long)]
    pub name: String,
    /// 消す側(省略時は両側)
    #[arg(long, value_enum)]
    #[serde(default)]
    pub on: Option<LandmarkSide>,
}

#[derive(Args, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct MeasureArgs {
    /// 測る2点(複数指定可)。"a:b" は直線距離、"x:a:b" / "y:a:b" は横 / 縦の符号付きの差(b - a)
    #[arg(long)]
    #[serde(default)]
    pub pair: Vec<String>,
    /// 比率(複数指定可)。"名前=組/組"(名前は省略可)。例: "eye=y:top:eye/y:top:chin"
    #[arg(long, allow_hyphen_values = true)]
    #[serde(default)]
    pub ratio: Vec<String>,
}

/// ガイドとの差分画像の種類。
#[derive(Clone, Copy, PartialEq, Eq, Default, ValueEnum, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum GuideDiffMode {
    /// 形の重なり(灰)/ 絵のはみ出し(赤)/ 描き足りない部分(青)
    #[default]
    Silhouette,
    /// 色の差(黒=同色 → 赤 → 黄 → 白=最大。片方だけが塗られた所はマゼンタ)
    Heatmap,
}

/// guide diff の比較条件(出力先以外。CLI / MCP 共通)。
#[derive(Args, Serialize, Deserialize, JsonSchema)]
pub struct GuideCompareArgs {
    /// 差分画像の種類
    #[arg(long, value_enum, default_value_t = GuideDiffMode::Silhouette)]
    #[serde(default)]
    pub mode: GuideDiffMode,
    /// 比較する範囲(名前付きregion または座標 x,y,width,height)
    #[arg(long)]
    #[serde(default)]
    pub region: Option<String>,
    /// 単一レイヤーをガイドと比べる(省略時は可視レイヤーの合成結果)
    #[arg(long)]
    #[serde(default)]
    pub layer: Option<String>,
    /// 合成から外すレイヤー(複数指定可。layer とは併用不可)
    #[arg(long = "exclude-layer")]
    #[serde(default)]
    pub exclude_layer: Vec<String>,
}

/// パースの登録(1つだけ持ち、再登録で置き換える)。
#[derive(Args, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PerspectiveSetArgs {
    /// 地平線(目の高さ)のY座標。消失点はこの線の上にある
    #[arg(long, allow_negative_numbers = true)]
    pub horizon: f64,
    /// 奥行き方向(z)の消失点のX座標。キャンバス外も可
    #[arg(long, allow_negative_numbers = true)]
    pub vp: f64,
    /// 横方向(x)の消失点のX座標。指定すると二点透視になる(キャンバス中央をはさんで vp の反対側)
    #[arg(long, allow_negative_numbers = true)]
    #[serde(default)]
    pub vp2: Option<f64>,
    /// 基準点の画面座標 "x,y"。地面の上の点で、空間の座標 0,0,0 になる。ここでの1画素が長さの単位
    #[arg(long, allow_hyphen_values = true)]
    pub origin: String,
    /// 一点透視で、基準点から奥へ進んで見かけの大きさが半分になる距離(省略時はキャンバスの幅。小さいほど遠近が強い)。二点透視では消失点から決まるので指定できない
    #[arg(long)]
    #[serde(default)]
    pub distance: Option<f64>,
}

#[derive(Args, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PerspectiveProjectArgs {
    /// 空間の点 "横,高さ,奥行き" を空白区切りで並べる(例: "0,0,0 0,40,0 0,40,30 0,0,30")
    #[arg(long, allow_hyphen_values = true)]
    pub points: String,
}

#[derive(Args, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PerspectiveLocateArgs {
    /// 画面の点 "x,y" を空白区切りで並べる
    #[arg(long, allow_hyphen_values = true)]
    pub points: String,
    /// 横の位置がこの値の面(奥へ伸びる壁)の上の点とみなす
    #[arg(long, allow_negative_numbers = true)]
    #[serde(default)]
    pub x: Option<f64>,
    /// 高さがこの値の水平面の上の点とみなす(x / y / z をどれも指定しなければ 0=地面)
    #[arg(long, allow_negative_numbers = true)]
    #[serde(default)]
    pub y: Option<f64>,
    /// 奥行きがこの値の面の上の点とみなす
    #[arg(long, allow_negative_numbers = true)]
    #[serde(default)]
    pub z: Option<f64>,
}

/// 定義に渡す値の組(JSON のオブジェクト。値は数値・文字列・真偽値)。
#[derive(Debug, Clone, Default, Serialize, Deserialize, JsonSchema)]
#[serde(transparent)]
pub struct Params(pub serde_json::Map<String, serde_json::Value>);

impl std::str::FromStr for Params {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        serde_json::from_str(s)
            .map_err(|e| format!("expected a JSON object like {{\"n\": 3}}: {e}"))
    }
}

/// 定義の中の操作1つ。
#[derive(Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DefinedOpSpec {
    /// この条件が成り立つときだけ実行する(例: "n > 0"。波括弧は付けない)
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub when: Option<String>,
    /// batch と同じコマンド名(draw.* / fill / outline / region.* / quantize / stamp / place)
    pub command: String,
    /// 引数。文字列の中の {式} は配置のときに計算される(例: "x": "{s/2}"、"points": "0,{s} {s/2},0 {s},{s}")
    #[serde(default)]
    pub args: serde_json::Map<String, serde_json::Value>,
}

/// 操作列の定義。同じ名前の定義は置き換える。
#[derive(Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DefineArgs {
    pub name: String,
    /// 描く範囲の幅。整数か "{式}"。座標はこの範囲の左上を 0,0 とし、はみ出した部分は描かれない
    pub width: serde_json::Value,
    /// 描く範囲の高さ。整数か "{式}"
    pub height: serde_json::Value,
    /// パラメータ名と既定値(数値・文字列・真偽値)
    #[serde(default)]
    pub params: Params,
    /// 操作列。自分自身を place すると再帰になる(when で止める)
    pub operations: Vec<DefinedOpSpec>,
}

#[derive(Args, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DefinitionsArgs {
    /// この定義の全内容を、define に渡せる形で返す(省略時は全定義の一覧)
    #[arg(long)]
    #[serde(default)]
    pub name: Option<String>,
}

#[derive(Args, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PlaceArgs {
    /// 配置する定義の名前
    #[arg(long)]
    pub name: String,
    /// 定義の左上を置くX座標(キャンバス外も可)
    #[arg(long, allow_negative_numbers = true)]
    pub x: i64,
    /// 定義の左上を置くY座標
    #[arg(long, allow_negative_numbers = true)]
    pub y: i64,
    /// 既定値から変えるパラメータ(JSON。例: {"n": 4, "color": "red"})
    #[arg(long, default_value = "{}")]
    #[serde(default)]
    pub params: Params,
    /// 左右を反転する(定義の範囲の中で)
    #[arg(long)]
    #[serde(default)]
    pub flip_x: bool,
    /// 上下を反転する(定義の範囲の中で)
    #[arg(long)]
    #[serde(default)]
    pub flip_y: bool,
    /// 半透明ピクセルをalpha over合成する(省略時は不透明部を置換。完全透明は常に貼らない)
    #[arg(long)]
    #[serde(default)]
    pub blend: bool,
    /// 深度(大きいほど手前)。一定値、または平面を決める3点 "x,y,深度 x,y,深度 x,y,深度"(画面座標)。定義の中で深度を使っているときは、定義全体をずらす一定値(省略時は0)
    #[arg(long, allow_hyphen_values = true)]
    #[serde(default)]
    pub depth: Option<DepthArg>,
}
