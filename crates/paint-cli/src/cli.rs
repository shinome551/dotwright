use std::path::PathBuf;

use clap::{Args, Parser, Subcommand, ValueEnum};

/// AIエージェント向けピクセルアート編集CLI。全コマンドがstdoutへJSONを1オブジェクト返す。
#[derive(Parser)]
#[command(name = "paint", version, disable_help_subcommand = true)]
pub struct Cli {
    /// プロジェクトファイルのパス
    #[arg(long, global = true, default_value = "./canvas.paint")]
    pub file: PathBuf,

    #[command(subcommand)]
    pub command: Command,
}

#[derive(Subcommand)]
pub enum Command {
    /// プロジェクトファイルを新規作成する
    New(NewArgs),
    /// プロジェクトの概要(サイズ・レイヤー・パレット・履歴)を表示する
    Info,
    /// レイヤー操作
    Layer {
        #[command(subcommand)]
        cmd: LayerCmd,
    },
    /// アクティブレイヤーへの描画
    Draw {
        #[command(subcommand)]
        cmd: DrawCmd,
    },
    /// flood fill(開始点と同色の4連結領域を置換)
    Fill(FillArgs),
    /// 矩形領域の操作(アクティブレイヤー対象)
    Region {
        #[command(subcommand)]
        cmd: RegionCmd,
    },
    /// ピクセル値の取得
    Get {
        #[command(subcommand)]
        cmd: GetCmd,
    },
    /// 構造化状態分析(bbox・透明率・色分布)
    Analyze(AnalyzeArgs),
    /// checkpointと現在の合成結果を比較する
    Diff(DiffArgs),
    /// 合成結果をPNG出力する
    Export(ExportArgs),
    /// 拡大PNGプレビューを出力する
    Preview(PreviewArgs),
    /// パレット操作
    Palette {
        #[command(subcommand)]
        cmd: PaletteCmd,
    },
    /// 直前の変更を取り消す
    Undo(StepsArgs),
    /// 取り消した変更をやり直す
    Redo(StepsArgs),
    /// 名前付きスナップショット操作
    Checkpoint {
        #[command(subcommand)]
        cmd: CheckpointCmd,
    },
    /// アニメーションフレーム操作
    Frame {
        #[command(subcommand)]
        cmd: FrameCmd,
    },
    /// スプライトシート出力
    Sheet {
        #[command(subcommand)]
        cmd: SheetCmd,
    },
    /// アニメーション(APNG)出力
    Animate {
        #[command(subcommand)]
        cmd: AnimateCmd,
    },
    /// JSONスクリプトの操作列を一括実行する(全成功時のみ保存、単一undoエントリ)
    Batch(BatchArgs),
    /// 不透明ピクセルをパレット最近傍色へ置換する減色(アクティブレイヤー対象)
    Quantize(QuantizeArgs),
    /// 操作ログ(JSONL)の分析
    Log {
        #[command(subcommand)]
        cmd: LogCmd,
    },
}

impl Command {
    /// JSON応答の `command` フィールド名。
    pub fn name(&self) -> String {
        match self {
            Command::New(_) => "new".into(),
            Command::Info => "info".into(),
            Command::Layer { cmd } => format!(
                "layer.{}",
                match cmd {
                    LayerCmd::Add(_) => "add",
                    LayerCmd::Select(_) => "select",
                    LayerCmd::List => "list",
                    LayerCmd::Show(_) => "show",
                    LayerCmd::Hide(_) => "hide",
                    LayerCmd::Describe(_) => "describe",
                    LayerCmd::Remove(_) => "remove",
                    LayerCmd::Merge(_) => "merge",
                }
            ),
            Command::Draw { cmd } => format!(
                "draw.{}",
                match cmd {
                    DrawCmd::Pixel(_) => "pixel",
                    DrawCmd::Line(_) => "line",
                    DrawCmd::Rect(_) => "rect",
                }
            ),
            Command::Fill(_) => "fill".into(),
            Command::Region { cmd } => format!(
                "region.{}",
                match cmd {
                    RegionCmd::Copy(_) => "copy",
                    RegionCmd::Move(_) => "move",
                    RegionCmd::Mirror(_) => "mirror",
                    RegionCmd::Recolor(_) => "recolor",
                    RegionCmd::Rotate(_) => "rotate",
                    RegionCmd::Scale(_) => "scale",
                    RegionCmd::Define(_) => "define",
                    RegionCmd::List => "list",
                    RegionCmd::Undefine(_) => "undefine",
                }
            ),
            Command::Get { cmd } => match cmd {
                GetCmd::Pixel(_) => "get.pixel".into(),
            },
            Command::Analyze(_) => "analyze".into(),
            Command::Diff(_) => "diff".into(),
            Command::Export(_) => "export".into(),
            Command::Preview(_) => "preview".into(),
            Command::Palette { cmd } => format!(
                "palette.{}",
                match cmd {
                    PaletteCmd::Add(_) => "add",
                    PaletteCmd::Remove(_) => "remove",
                    PaletteCmd::List => "list",
                    PaletteCmd::Mode(_) => "mode",
                }
            ),
            Command::Undo(_) => "undo".into(),
            Command::Redo(_) => "redo".into(),
            Command::Checkpoint { cmd } => format!(
                "checkpoint.{}",
                match cmd {
                    CheckpointCmd::Save(_) => "save",
                    CheckpointCmd::Restore(_) => "restore",
                    CheckpointCmd::List => "list",
                }
            ),
            Command::Frame { cmd } => format!(
                "frame.{}",
                match cmd {
                    FrameCmd::Add(_) => "add",
                    FrameCmd::Select(_) => "select",
                    FrameCmd::List => "list",
                    FrameCmd::Remove(_) => "remove",
                    FrameCmd::Move(_) => "move",
                    FrameCmd::Duration(_) => "duration",
                }
            ),
            Command::Sheet { cmd } => match cmd {
                SheetCmd::Export(_) => "sheet.export".into(),
            },
            Command::Animate { cmd } => match cmd {
                AnimateCmd::Export(_) => "animate.export".into(),
            },
            Command::Batch(_) => "batch".into(),
            Command::Quantize(_) => "quantize".into(),
            Command::Log { cmd } => match cmd {
                LogCmd::Analyze(_) => "log.analyze".into(),
            },
        }
    }

    /// 操作ログに記録する引数のJSON表現。指定されなかったOption引数は落とす。
    pub fn log_args(&self) -> serde_json::Value {
        fn v<T: serde::Serialize>(args: &T) -> serde_json::Value {
            let mut value = serde_json::to_value(args).unwrap_or(serde_json::Value::Null);
            if let serde_json::Value::Object(map) = &mut value {
                map.retain(|_, val| !val.is_null());
            }
            value
        }
        let empty = || serde_json::Value::Object(serde_json::Map::new());
        match self {
            Command::New(a) => v(a),
            Command::Info => empty(),
            Command::Layer { cmd } => match cmd {
                LayerCmd::Add(a) => v(a),
                LayerCmd::Select(a)
                | LayerCmd::Show(a)
                | LayerCmd::Hide(a)
                | LayerCmd::Remove(a) => v(a),
                LayerCmd::Describe(a) => v(a),
                LayerCmd::Merge(a) => v(a),
                LayerCmd::List => empty(),
            },
            Command::Draw { cmd } => match cmd {
                DrawCmd::Pixel(a) => v(a),
                DrawCmd::Line(a) => v(a),
                DrawCmd::Rect(a) => v(a),
            },
            Command::Fill(a) => v(a),
            Command::Region { cmd } => match cmd {
                RegionCmd::Copy(a) | RegionCmd::Move(a) => v(a),
                RegionCmd::Mirror(a) => v(a),
                RegionCmd::Recolor(a) => v(a),
                RegionCmd::Rotate(a) => v(a),
                RegionCmd::Scale(a) => v(a),
                RegionCmd::Define(a) => v(a),
                RegionCmd::Undefine(a) => v(a),
                RegionCmd::List => empty(),
            },
            Command::Get { cmd: GetCmd::Pixel(a) } => v(a),
            Command::Analyze(a) => v(a),
            Command::Diff(a) => v(a),
            Command::Export(a) => v(a),
            Command::Preview(a) => v(a),
            Command::Palette { cmd } => match cmd {
                PaletteCmd::Add(a) => v(a),
                PaletteCmd::Remove(a) => v(a),
                PaletteCmd::Mode(a) => v(a),
                PaletteCmd::List => empty(),
            },
            Command::Undo(a) | Command::Redo(a) => v(a),
            Command::Checkpoint { cmd } => match cmd {
                CheckpointCmd::Save(a) | CheckpointCmd::Restore(a) => v(a),
                CheckpointCmd::List => empty(),
            },
            Command::Frame { cmd } => match cmd {
                FrameCmd::Add(a) => v(a),
                FrameCmd::Select(a) | FrameCmd::Remove(a) => v(a),
                FrameCmd::Move(a) => v(a),
                FrameCmd::Duration(a) => v(a),
                FrameCmd::List => empty(),
            },
            Command::Sheet { cmd: SheetCmd::Export(a) } => v(a),
            Command::Animate { cmd: AnimateCmd::Export(a) } => v(a),
            Command::Batch(a) => v(a),
            Command::Quantize(a) => v(a),
            Command::Log { cmd } => match cmd {
                LogCmd::Analyze(a) => v(a),
            },
        }
    }
}

#[derive(Args, serde::Serialize)]
pub struct NewArgs {
    #[arg(long)]
    pub width: u32,
    #[arg(long)]
    pub height: u32,
    /// 背景レイヤーの初期色(省略時は透明)
    #[arg(long)]
    pub background: Option<String>,
    /// 既存ファイルがあっても上書きする
    #[arg(long)]
    pub force: bool,
}

#[derive(Subcommand)]
pub enum LayerCmd {
    /// 透明レイヤーを追加してアクティブにする(既定は最上層)
    Add(LayerAddArgs),
    /// アクティブレイヤーを切り替える
    Select(LayerNameArgs),
    /// レイヤー一覧を表示する
    List,
    /// レイヤーを表示状態にする
    Show(LayerNameArgs),
    /// レイヤーを非表示にする
    Hide(LayerNameArgs),
    /// 意味タグ・説明を登録/更新する(空文字でクリア)
    Describe(LayerDescribeArgs),
    /// レイヤーを削除する(最後の1枚は削除不可)
    Remove(LayerNameArgs),
    /// レイヤーを下のレイヤーへ合成して削除する
    Merge(LayerMergeArgs),
}

#[derive(Args, serde::Serialize)]
pub struct LayerAddArgs {
    #[arg(long)]
    pub name: String,
    /// 挿入位置(0=最下層。省略時は最上層)
    #[arg(long)]
    pub index: Option<usize>,
}

#[derive(Args, serde::Serialize)]
pub struct LayerNameArgs {
    #[arg(long)]
    pub name: String,
}

#[derive(Args, serde::Serialize)]
pub struct LayerDescribeArgs {
    #[arg(long)]
    pub name: String,
    /// VLM向け意味タグ(例: character_head)
    #[arg(long)]
    pub tag: Option<String>,
    /// VLM向け自由記述
    #[arg(long)]
    pub description: Option<String>,
}

#[derive(Args, serde::Serialize)]
pub struct LayerMergeArgs {
    /// 合成元(上のレイヤー)
    #[arg(long)]
    pub name: String,
    /// 合成先(下のレイヤー)
    #[arg(long)]
    pub into: String,
}

#[derive(Subcommand)]
pub enum DrawCmd {
    /// 1ピクセル描画
    Pixel(DrawPixelArgs),
    /// Bresenham線分描画
    Line(DrawLineArgs),
    /// 矩形描画(既定は1px枠線)
    Rect(DrawRectArgs),
}

#[derive(Args, serde::Serialize)]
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
    pub blend: bool,
}

#[derive(Args, serde::Serialize)]
pub struct DrawLineArgs {
    #[arg(long, allow_negative_numbers = true)]
    pub x1: i64,
    #[arg(long, allow_negative_numbers = true)]
    pub y1: i64,
    #[arg(long, allow_negative_numbers = true)]
    pub x2: i64,
    #[arg(long, allow_negative_numbers = true)]
    pub y2: i64,
    #[arg(long)]
    pub color: String,
    #[arg(long)]
    pub blend: bool,
}

#[derive(Args, serde::Serialize)]
pub struct DrawRectArgs {
    #[arg(long, allow_negative_numbers = true)]
    pub x: i64,
    #[arg(long, allow_negative_numbers = true)]
    pub y: i64,
    #[arg(long)]
    pub width: u32,
    #[arg(long)]
    pub height: u32,
    #[arg(long)]
    pub color: String,
    /// 内部も塗りつぶす(省略時は枠線のみ)
    #[arg(long)]
    pub fill: bool,
    #[arg(long)]
    pub blend: bool,
}

#[derive(Args, serde::Serialize)]
pub struct FillArgs {
    #[arg(long, allow_negative_numbers = true)]
    pub x: i64,
    #[arg(long, allow_negative_numbers = true)]
    pub y: i64,
    #[arg(long)]
    pub color: String,
}

#[derive(Subcommand)]
pub enum RegionCmd {
    /// 矩形を複製する(重なり安全)
    Copy(RegionCopyArgs),
    /// 矩形を移動する(移動元は透明化)
    Move(RegionCopyArgs),
    /// 反転する(領域省略時はレイヤー全体)
    Mirror(RegionMirrorArgs),
    /// 完全一致色を置換する(領域省略時はレイヤー全体)
    Recolor(RegionRecolorArgs),
    /// 時計回りに回転する(領域省略時はレイヤー全体。左上起点配置)
    Rotate(RegionRotateArgs),
    /// 矩形をnearest neighborで任意サイズに拡縮して配置する(移動元は保持)
    Scale(RegionScaleArgs),
    /// 名前付きregionを登録する(同名は上書き。undo対象外)
    Define(RegionDefineArgs),
    /// 登録済みの名前付きregion一覧を表示する
    List,
    /// 名前付きregionを削除する(undo対象外)
    Undefine(LayerNameArgs),
}

#[derive(Args, serde::Serialize)]
pub struct RegionDefineArgs {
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

#[derive(Args, serde::Serialize)]
pub struct RegionRotateArgs {
    /// 回転角度(90 / 180 / 270)
    #[arg(long)]
    pub degrees: u32,
    /// 対象矩形を名前付きregionで指定する(--x等の座標指定と排他)
    #[arg(long)]
    pub region: Option<String>,
    #[arg(long, allow_negative_numbers = true)]
    pub x: Option<i64>,
    #[arg(long, allow_negative_numbers = true)]
    pub y: Option<i64>,
    #[arg(long)]
    pub width: Option<u32>,
    #[arg(long)]
    pub height: Option<u32>,
}

#[derive(Args, serde::Serialize)]
pub struct RegionCopyArgs {
    /// 対象矩形を名前付きregionで指定する(--x等の座標指定と排他)
    #[arg(long)]
    pub region: Option<String>,
    #[arg(long, allow_negative_numbers = true)]
    pub x: Option<i64>,
    #[arg(long, allow_negative_numbers = true)]
    pub y: Option<i64>,
    #[arg(long)]
    pub width: Option<u32>,
    #[arg(long)]
    pub height: Option<u32>,
    #[arg(long, allow_negative_numbers = true)]
    pub to_x: i64,
    #[arg(long, allow_negative_numbers = true)]
    pub to_y: i64,
}

#[derive(Args, serde::Serialize)]
pub struct RegionScaleArgs {
    /// 拡縮元の矩形指定(--region か --x/--y/--width/--height)と配置先座標
    #[command(flatten)]
    #[serde(flatten)]
    pub target: RegionCopyArgs,
    /// 拡縮後の幅
    #[arg(long)]
    pub to_width: u32,
    /// 拡縮後の高さ
    #[arg(long)]
    pub to_height: u32,
}

#[derive(Args, serde::Serialize)]
pub struct QuantizeArgs {
    /// 対象矩形を名前付きregionで指定する(--x等の座標指定と排他。省略時はレイヤー全体)
    #[arg(long)]
    pub region: Option<String>,
    #[arg(long, allow_negative_numbers = true)]
    pub x: Option<i64>,
    #[arg(long, allow_negative_numbers = true)]
    pub y: Option<i64>,
    #[arg(long)]
    pub width: Option<u32>,
    #[arg(long)]
    pub height: Option<u32>,
}

#[derive(Clone, Copy, ValueEnum, serde::Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Axis {
    /// 左右反転
    H,
    /// 上下反転
    V,
}

#[derive(Args, serde::Serialize)]
pub struct RegionMirrorArgs {
    #[arg(long, value_enum)]
    pub axis: Axis,
    /// 対象矩形を名前付きregionで指定する(--x等の座標指定と排他)
    #[arg(long)]
    pub region: Option<String>,
    #[arg(long, allow_negative_numbers = true)]
    pub x: Option<i64>,
    #[arg(long, allow_negative_numbers = true)]
    pub y: Option<i64>,
    #[arg(long)]
    pub width: Option<u32>,
    #[arg(long)]
    pub height: Option<u32>,
}

#[derive(Args, serde::Serialize)]
pub struct RegionRecolorArgs {
    #[arg(long)]
    pub from_color: String,
    #[arg(long)]
    pub to_color: String,
    /// 対象矩形を名前付きregionで指定する(--x等の座標指定と排他)
    #[arg(long)]
    pub region: Option<String>,
    #[arg(long, allow_negative_numbers = true)]
    pub x: Option<i64>,
    #[arg(long, allow_negative_numbers = true)]
    pub y: Option<i64>,
    #[arg(long)]
    pub width: Option<u32>,
    #[arg(long)]
    pub height: Option<u32>,
}

#[derive(Subcommand)]
pub enum GetCmd {
    /// 指定位置の色を返す(--layer省略時は合成結果)
    Pixel(GetPixelArgs),
}

#[derive(Args, serde::Serialize)]
pub struct GetPixelArgs {
    #[arg(long, allow_negative_numbers = true)]
    pub x: i64,
    #[arg(long, allow_negative_numbers = true)]
    pub y: i64,
    #[arg(long)]
    pub layer: Option<String>,
}

#[derive(Args, serde::Serialize)]
pub struct AnalyzeArgs {
    /// 分析対象レイヤー(省略時は可視レイヤーの合成結果)
    #[arg(long)]
    pub layer: Option<String>,
    /// 名前付きregionの矩形内だけを分析する
    #[arg(long)]
    pub region: Option<String>,
    /// 色分布の上位件数
    #[arg(long, default_value_t = 16)]
    pub top_colors: usize,
}

#[derive(Args, serde::Serialize)]
pub struct DiffArgs {
    /// 比較元checkpoint名
    #[arg(long)]
    pub from: String,
    /// 名前付きregionの矩形内だけを比較する
    #[arg(long)]
    pub region: Option<String>,
    /// 差分可視化PNGの出力先
    #[arg(long)]
    pub output: Option<PathBuf>,
    /// 拡大倍率(省略時は長辺256px以上になる最小整数倍率)
    #[arg(long)]
    pub scale: Option<u32>,
}

#[derive(Args, serde::Serialize)]
pub struct ExportArgs {
    #[arg(long)]
    pub output: PathBuf,
    /// 拡大倍率(省略時は1)
    #[arg(long)]
    pub scale: Option<u32>,
}

#[derive(Args, serde::Serialize)]
pub struct PreviewArgs {
    #[arg(long)]
    pub output: PathBuf,
    /// 名前付きregionの矩形に切り抜いて出力する(--grid時のラベルは絶対座標)
    #[arg(long)]
    pub region: Option<String>,
    /// 拡大倍率(省略時は長辺256px以上になる最小整数倍率。--grid時は最低8)
    #[arg(long)]
    pub scale: Option<u32>,
    /// ピクセル境界線と座標ラベルを焼き込む
    #[arg(long)]
    pub grid: bool,
}

#[derive(Subcommand)]
pub enum PaletteCmd {
    /// 色を登録する
    Add(PaletteAddArgs),
    /// 色を削除する
    Remove(LayerNameArgs),
    /// 登録色の一覧を表示する
    List,
    /// パレット制約モードの表示/変更
    Mode(PaletteModeArgs),
}

#[derive(Clone, Copy, ValueEnum, serde::Serialize)]
#[serde(rename_all = "lowercase")]
pub enum PaletteModeArg {
    /// チェックなし(既定)
    Free,
    /// パレット外の色使用時に警告を付す
    Limited,
    /// パレット外の色指定をエラーにする
    Locked,
}

#[derive(Args, serde::Serialize)]
pub struct PaletteModeArgs {
    /// 設定するモード(省略時は現在のモードを表示)
    #[arg(long, value_enum)]
    pub set: Option<PaletteModeArg>,
}

#[derive(Args, serde::Serialize)]
pub struct PaletteAddArgs {
    #[arg(long)]
    pub name: String,
    #[arg(long)]
    pub color: String,
}

#[derive(Args, serde::Serialize)]
pub struct StepsArgs {
    #[arg(long, default_value_t = 1)]
    pub steps: usize,
}

#[derive(Args, serde::Serialize)]
pub struct BatchArgs {
    /// 操作列を記述したJSONファイル
    /// (形式: [{"command": "draw.pixel", "args": {"x": 1, "y": 2, "color": "#ff0000"}}, ...])
    pub script: PathBuf,
}

/// batch スクリプト内の1操作をclapで再解析するためのラッパー。
#[derive(Parser)]
#[command(name = "batch-op", no_binary_name = true, disable_help_flag = true)]
pub struct BatchOp {
    #[command(subcommand)]
    pub command: Command,
}

#[derive(Subcommand)]
pub enum FrameCmd {
    /// フレームを追加してアクティブにする(既定は末尾。レイヤー構造を引き継ぎ全面透明)
    Add(FrameAddArgs),
    /// アクティブフレームを切り替える
    Select(FrameIndexArgs),
    /// フレーム一覧(index・duration・レイヤー数)を表示する
    List,
    /// フレームを削除する(最後の1枚は削除不可)
    Remove(FrameIndexArgs),
    /// フレームを並べ替える
    Move(FrameMoveArgs),
    /// 表示時間(ミリ秒)を変更する
    Duration(FrameDurationArgs),
}

#[derive(Args, serde::Serialize)]
pub struct FrameAddArgs {
    /// 挿入位置(0起点。省略時は末尾)
    #[arg(long)]
    pub index: Option<usize>,
    /// 指定フレームの完全な複製(ピクセル込み)を作る
    #[arg(long)]
    pub copy_from: Option<usize>,
    /// 表示時間ミリ秒(省略時は複製元/アクティブフレームの値を引き継ぐ)
    #[arg(long)]
    pub duration_ms: Option<u32>,
}

#[derive(Args, serde::Serialize)]
pub struct FrameIndexArgs {
    /// フレーム番号(0起点)
    #[arg(long)]
    pub index: usize,
}

#[derive(Args, serde::Serialize)]
pub struct FrameMoveArgs {
    /// 移動するフレーム番号(0起点)
    #[arg(long)]
    pub index: usize,
    /// 移動先の番号
    #[arg(long)]
    pub to: usize,
}

#[derive(Args, serde::Serialize)]
pub struct FrameDurationArgs {
    /// 表示時間(ミリ秒、1〜65535)
    #[arg(long)]
    pub ms: u32,
    /// 対象フレーム番号(省略時はアクティブフレーム)
    #[arg(long)]
    pub index: Option<usize>,
}

#[derive(Subcommand)]
pub enum SheetCmd {
    /// 全フレームを1枚のスプライトシートPNGへ出力する
    Export(SheetExportArgs),
}

#[derive(Args, serde::Serialize)]
pub struct SheetExportArgs {
    #[arg(long)]
    pub output: PathBuf,
    /// 1行あたりのフレーム数(省略時は全フレーム横一列)
    #[arg(long)]
    pub columns: Option<u32>,
    /// 拡大倍率(省略時は1)
    #[arg(long)]
    pub scale: Option<u32>,
}

#[derive(Subcommand)]
pub enum AnimateCmd {
    /// 全フレームをAPNG(アニメーションPNG)へ出力する
    Export(AnimateExportArgs),
}

#[derive(Args, serde::Serialize)]
pub struct AnimateExportArgs {
    #[arg(long)]
    pub output: PathBuf,
    /// 拡大倍率(省略時は1)
    #[arg(long)]
    pub scale: Option<u32>,
    /// 再生回数(省略時は0=無限ループ)
    #[arg(long, default_value_t = 0)]
    pub loops: u32,
}

#[derive(Subcommand)]
pub enum LogCmd {
    /// 操作ログからコマンド頻度と頻出操作シーケンス(高レベルAPI候補)を集計する
    Analyze(LogAnalyzeArgs),
}

#[derive(Args, serde::Serialize)]
pub struct LogAnalyzeArgs {
    /// 集計するシーケンス(連続コマンド列)の最大長(2以上)
    #[arg(long, default_value_t = 4)]
    pub max_length: usize,
    /// 報告するシーケンスの上位件数
    #[arg(long, default_value_t = 10)]
    pub top: usize,
    /// 報告するシーケンスの最小出現回数
    #[arg(long, default_value_t = 2)]
    pub min_count: u64,
}

#[derive(Subcommand)]
pub enum CheckpointCmd {
    /// 現在状態を名前付きで保存する(同名は上書き)
    Save(LayerNameArgs),
    /// checkpointの状態に復元する(restore自体もundo可能)
    Restore(LayerNameArgs),
    /// checkpoint一覧を表示する
    List,
}
