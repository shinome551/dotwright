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
    /// JSONスクリプトの操作列を一括実行する(全成功時のみ保存、単一undoエントリ)
    Batch(BatchArgs),
    /// 不透明ピクセルをパレット最近傍色へ置換する減色(アクティブレイヤー対象)
    Quantize(QuantizeArgs),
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
            Command::Batch(_) => "batch".into(),
            Command::Quantize(_) => "quantize".into(),
        }
    }
}

#[derive(Args)]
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

#[derive(Args)]
pub struct LayerAddArgs {
    #[arg(long)]
    pub name: String,
    /// 挿入位置(0=最下層。省略時は最上層)
    #[arg(long)]
    pub index: Option<usize>,
}

#[derive(Args)]
pub struct LayerNameArgs {
    #[arg(long)]
    pub name: String,
}

#[derive(Args)]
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

#[derive(Args)]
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

#[derive(Args)]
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

#[derive(Args)]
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

#[derive(Args)]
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

#[derive(Args)]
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

#[derive(Args)]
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

#[derive(Args)]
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

#[derive(Args)]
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

#[derive(Args)]
pub struct RegionScaleArgs {
    /// 拡縮元の矩形指定(--region か --x/--y/--width/--height)と配置先座標
    #[command(flatten)]
    pub target: RegionCopyArgs,
    /// 拡縮後の幅
    #[arg(long)]
    pub to_width: u32,
    /// 拡縮後の高さ
    #[arg(long)]
    pub to_height: u32,
}

#[derive(Args)]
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

#[derive(Clone, Copy, ValueEnum)]
pub enum Axis {
    /// 左右反転
    H,
    /// 上下反転
    V,
}

#[derive(Args)]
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

#[derive(Args)]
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

#[derive(Args)]
pub struct GetPixelArgs {
    #[arg(long, allow_negative_numbers = true)]
    pub x: i64,
    #[arg(long, allow_negative_numbers = true)]
    pub y: i64,
    #[arg(long)]
    pub layer: Option<String>,
}

#[derive(Args)]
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

#[derive(Args)]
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

#[derive(Args)]
pub struct ExportArgs {
    #[arg(long)]
    pub output: PathBuf,
    /// 拡大倍率(省略時は1)
    #[arg(long)]
    pub scale: Option<u32>,
}

#[derive(Args)]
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

#[derive(Clone, Copy, ValueEnum)]
pub enum PaletteModeArg {
    /// チェックなし(既定)
    Free,
    /// パレット外の色使用時に警告を付す
    Limited,
    /// パレット外の色指定をエラーにする
    Locked,
}

#[derive(Args)]
pub struct PaletteModeArgs {
    /// 設定するモード(省略時は現在のモードを表示)
    #[arg(long, value_enum)]
    pub set: Option<PaletteModeArg>,
}

#[derive(Args)]
pub struct PaletteAddArgs {
    #[arg(long)]
    pub name: String,
    #[arg(long)]
    pub color: String,
}

#[derive(Args)]
pub struct StepsArgs {
    #[arg(long, default_value_t = 1)]
    pub steps: usize,
}

#[derive(Args)]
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
pub enum CheckpointCmd {
    /// 現在状態を名前付きで保存する(同名は上書き)
    Save(LayerNameArgs),
    /// checkpointの状態に復元する(restore自体もundo可能)
    Restore(LayerNameArgs),
    /// checkpoint一覧を表示する
    List,
}
