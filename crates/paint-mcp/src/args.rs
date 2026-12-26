//! MCP固有のツールパラメータ定義。
//! 変更系・観察系の共通引数はpaint-ops(paint_ops::args)でCLIと共有しており、
//! ここに残るのは出力形態がCLIと異なる(base64画像返却・出力先省略可)ものだけ。

use paint_ops::args::{Axis, GuideDiffMode};
use paint_ops::batch::BatchOpSpec;
use schemars::JsonSchema;
use serde::Deserialize;

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DiffArgs {
    /// 比較元checkpoint名
    pub from: String,
    /// 比較先checkpoint名(省略時は現在の状態)
    #[serde(default)]
    pub to: Option<String>,
    /// 指定した矩形内だけを比較する(名前付きregion または座標 x,y,width,height)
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
    /// 指定した矩形に切り抜いて出力する(名前付きregion または座標 x,y,width,height。grid時のラベルは絶対座標)
    #[serde(default)]
    pub region: Option<String>,
    /// 拡大倍率(省略時は長辺256px以上になる最小整数倍率。grid時は最低8)
    #[serde(default)]
    pub scale: Option<u32>,
    /// ピクセル境界線と座標ラベルを焼き込む(省略時はfalse)
    #[serde(default)]
    pub grid: Option<bool>,
    /// 透明部を埋める背景色(UI の背景色上での見え方を確認する)
    #[serde(default)]
    pub background: Option<String>,
    /// 長辺をこのピクセル数以下に収める(大判は整数分の1へ平均縮小、小さければ整数倍拡大。scale / grid と併用不可)
    #[serde(default)]
    pub max_side: Option<u32>,
    /// 単一レイヤーだけを表示する(非表示でも可。省略時は可視レイヤーの合成結果)
    #[serde(default)]
    pub layer: Option<String>,
    /// 合成から外すレイヤー(layer とは併用不可)
    #[serde(default)]
    pub exclude_layer: Vec<String>,
    /// 参照ガイド(guide_set で設定)を半透明で重ねる(省略時はfalse)
    #[serde(default)]
    pub guide: Option<bool>,
    /// 表示を反転する(h=左右 / v=上下。grid の座標ラベルは元の座標のまま)
    #[serde(default)]
    pub flip: Option<Axis>,
    /// 明暗だけのグレースケールで表示する
    #[serde(default)]
    pub grayscale: Option<bool>,
    /// ガウスぼかしを掛ける(標準偏差。キャンバスのピクセル単位、小数可、最大32)
    #[serde(default)]
    pub blur: Option<f64>,
    /// 整数分の1へ平均縮小してから表示する(小さく見たときの読みやすさの確認。max_side / grid とは併用不可)
    #[serde(default)]
    pub downscale: Option<u32>,
    /// ランドマークの印と名前を重ねる(絵=赤の+、参照ガイド=青のx。省略時はfalse)
    #[serde(default)]
    pub landmarks: Option<bool>,
    /// ランドマークを結ぶ補助線 "a:b" の配列(絵=赤の実線、参照ガイド=青の破線。印も重ねる)
    #[serde(default)]
    pub landmark_line: Vec<String>,
    /// 前後それぞれ何枚のフレームを重ねるか(1-8)。今のフレームと違う画素だけを染める(前=赤 / 後=青 / 両方=紫)
    #[serde(default)]
    pub onion: Option<u32>,
    /// onion で重ねる濃さ(0-255。省略時は128。遠いフレームほど薄くなる)
    #[serde(default)]
    pub onion_opacity: Option<u8>,
    /// onion で先頭と末尾のフレームをつながない(省略時はfalse)
    #[serde(default)]
    pub no_loop: bool,
    /// 深度付きレイヤー(layer、省略時はアクティブ)の深度を明るさで表示する(手前ほど明るい)
    #[serde(default)]
    pub depth: bool,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct GuideDiffArgs {
    /// 差分画像の種類(省略時は silhouette)
    #[serde(default)]
    pub mode: GuideDiffMode,
    /// 比較する範囲(名前付きregion または座標 x,y,width,height)
    #[serde(default)]
    pub region: Option<String>,
    /// 単一レイヤーをガイドと比べる(省略時は可視レイヤーの合成結果)
    #[serde(default)]
    pub layer: Option<String>,
    /// 合成から外すレイヤー(layer とは併用不可)
    #[serde(default)]
    pub exclude_layer: Vec<String>,
    /// 差分画像PNG(base64)を応答に含める(省略時はtrue)
    #[serde(default)]
    pub image: Option<bool>,
    /// 差分画像の拡大倍率(省略時は長辺256px以上になる最小整数倍率)
    #[serde(default)]
    pub scale: Option<u32>,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SheetExportArgs {
    /// 出力先PNGパス(省略時はファイル出力せずbase64画像で返す)
    #[serde(default)]
    pub output: Option<String>,
    /// 1行あたりのフレーム数(省略時は横一列)
    #[serde(default)]
    pub columns: Option<u32>,
    /// 拡大倍率(省略時は1)
    #[serde(default)]
    pub scale: Option<u32>,
    /// 各フレームから切り抜く範囲(名前付きregion または座標 x,y,width,height。省略時は全画面)
    #[serde(default)]
    pub region: Option<String>,
    /// 並べるフレーム。書いた順に並ぶ(例: "0-11" / "0-47:4" で4枚おき / "46,47,0,1"。省略時は全フレーム)
    #[serde(default)]
    pub frames: Option<String>,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AnimateExportArgs {
    /// 出力先パス(.apng / .png / .gif)
    pub output: String,
    /// 拡大倍率(省略時は1)
    #[serde(default)]
    pub scale: Option<u32>,
    /// 再生回数(省略時は0=無限ループ)
    #[serde(default)]
    pub loops: Option<u32>,
    /// 出力形式 apng / gif(省略時は output の拡張子が .gif なら gif、それ以外は apng)
    #[serde(default)]
    pub format: Option<paint_ops::args::AnimateFormat>,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct BatchArgs {
    /// 操作列(形式: [{"command": "draw.pixel", "args": {"x": 1, "y": 2, "color": "#ff0000"}}, ...])
    pub operations: Vec<BatchOpSpec>,
    /// true で操作ごとの結果を省き、効かなかった操作(changed_pixels: 0)と警告だけを返す
    #[serde(default)]
    pub summary: bool,
}
