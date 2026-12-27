//! CLIのコマンド体系定義。個々の引数構造体はpaint-opsでMCPと共有し、
//! ここではサブコマンド構造とCLI固有(ファイル出力系・log)の引数だけを定義する。

use std::path::PathBuf;

use clap::{Args, Parser, Subcommand};
pub use paint_ops::args::*;

/// AIエージェント向けピクセルアート編集CLI。全コマンドがstdoutへJSONを1オブジェクト返す。
#[derive(Parser)]
#[command(name = "dotwright", version, disable_help_subcommand = true)]
pub struct Cli {
    /// プロジェクトファイルのパス
    #[arg(long, global = true, default_value = "./canvas.paint")]
    pub file: PathBuf,

    /// 操作ログ(<file>.log.jsonl)へ記録しない。環境変数 PAINT_NO_LOG=1 でも同じ
    #[arg(long, global = true)]
    pub no_log: bool,

    /// 応答を要約する(batch は操作ごとの結果を省き、効かなかった操作と警告だけを返す。info はパレット一覧を省く)
    #[arg(long, global = true)]
    pub summary: bool,

    #[command(subcommand)]
    pub command: Command,
}

#[derive(Subcommand)]
pub enum Command {
    /// プロジェクトファイルを新規作成する
    New(NewArgs),
    /// プロジェクトの概要(サイズ・レイヤー・パレット・履歴)を表示する
    Info(InfoArgs),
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
    /// 不透明部の外周を1px縁取る(外側へ広げる。繰り返すと太り続ける)
    Outline(OutlineArgs),
    /// 他の .paint の合成結果(または指定レイヤー)をアクティブレイヤーへコピーして貼る
    Stamp(StampArgs),
    /// 操作列に名前とパラメータを付けて登録する(同名は置き換え。undo対象外)
    Define(DefineFileArgs),
    /// 定義を外す(配置済みの絵は変わらない)
    Undefine(NameArgs),
    /// 登録済みの定義の一覧、または1つの全内容を表示する
    Definitions(DefinitionsArgs),
    /// 定義に値を渡し、アクティブレイヤーに描く(描いたあとは通常のピクセル)
    Place(PlaceArgs),
    /// 外部画像の取り込み
    Import {
        #[command(subcommand)]
        cmd: ImportCmd,
    },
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
    /// checkpointと現在(または --to の別checkpoint)を比較する
    Diff(DiffArgs),
    /// 合成結果をPNG出力する
    Export(ExportArgs),
    /// 履歴・checkpoint・ガイドを落とした配布用の .paint を書き出す(元のファイルは変えない)
    Compact(CompactArgs),
    /// 拡大PNGプレビューを出力する
    Preview(PreviewArgs),
    /// 複数の .paint / .png を並べた一覧画像を出力する(観察系。--file は読まずログも残さない)
    Montage(MontageArgs),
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
    /// 参照ガイド画像(下絵)の設定と、絵との差分測定
    Guide {
        #[command(subcommand)]
        cmd: GuideCmd,
    },
    /// ランドマーク(絵と参照ガイドの上の名前付きの点)の登録
    Landmark {
        #[command(subcommand)]
        cmd: LandmarkCmd,
    },
    /// ランドマーク間の距離と比率を測り、参照ガイドとのずれを返す
    Measure(MeasureArgs),
    /// パース(消失点と地平線)の登録と、空間の座標⇔画面の座標の変換
    Perspective {
        #[command(subcommand)]
        cmd: PerspectiveCmd,
    },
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
            Command::Info(_) => "info".into(),
            Command::Layer { cmd } => format!(
                "layer.{}",
                match cmd {
                    LayerCmd::Add(_) => "add",
                    LayerCmd::Share(_) => "share",
                    LayerCmd::Unshare(_) => "unshare",
                    LayerCmd::Select(_) => "select",
                    LayerCmd::List => "list",
                    LayerCmd::Show(_) => "show",
                    LayerCmd::Hide(_) => "hide",
                    LayerCmd::Opacity(_) => "opacity",
                    LayerCmd::Describe(_) => "describe",
                    LayerCmd::DepthReset(_) => "depth_reset",
                    LayerCmd::DepthRemove(_) => "depth_remove",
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
                    DrawCmd::Ellipse(_) => "ellipse",
                    DrawCmd::Polygon(_) => "polygon",
                    DrawCmd::Curve(_) => "curve",
                    DrawCmd::Text(_) => "text",
                    DrawCmd::Gradient(_) => "gradient",
                    DrawCmd::Grid(_) => "grid",
                    DrawCmd::Scatter(_) => "scatter",
                }
            ),
            Command::Fill(_) => "fill".into(),
            Command::Outline(_) => "outline".into(),
            Command::Stamp(_) => "stamp".into(),
            Command::Define(_) => "define".into(),
            Command::Undefine(_) => "undefine".into(),
            Command::Definitions(_) => "definitions".into(),
            Command::Place(_) => "place".into(),
            Command::Import { cmd } => match cmd {
                ImportCmd::Png(_) => "import.png".into(),
            },
            Command::Region { cmd } => format!(
                "region.{}",
                match cmd {
                    RegionCmd::Copy(_) => "copy",
                    RegionCmd::Move(_) => "move",
                    RegionCmd::Mirror(_) => "mirror",
                    RegionCmd::Recolor(_) => "recolor",
                    RegionCmd::Rotate(_) => "rotate",
                    RegionCmd::Scale(_) => "scale",
                    RegionCmd::Warp(_) => "warp",
                    RegionCmd::Define(_) => "define",
                    RegionCmd::List => "list",
                    RegionCmd::Undefine(_) => "undefine",
                }
            ),
            Command::Get { cmd } => match cmd {
                GetCmd::Pixel(_) => "get.pixel".into(),
                GetCmd::Grid(_) => "get.grid".into(),
            },
            Command::Analyze(_) => "analyze".into(),
            Command::Diff(_) => "diff".into(),
            Command::Export(_) => "export".into(),
            Command::Compact(_) => "compact".into(),
            Command::Preview(_) => "preview".into(),
            Command::Montage(_) => "montage".into(),
            Command::Palette { cmd } => format!(
                "palette.{}",
                match cmd {
                    PaletteCmd::Add(_) => "add",
                    PaletteCmd::Remove(_) => "remove",
                    PaletteCmd::List => "list",
                    PaletteCmd::Mode(_) => "mode",
                    PaletteCmd::Import(_) => "import",
                    PaletteCmd::Export(_) => "export",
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
                    FrameCmd::Diff(_) => "diff",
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
            Command::Perspective { cmd } => format!(
                "perspective.{}",
                match cmd {
                    PerspectiveCmd::Set(_) => "set",
                    PerspectiveCmd::Info => "info",
                    PerspectiveCmd::Clear => "clear",
                    PerspectiveCmd::Project(_) => "project",
                    PerspectiveCmd::Locate(_) => "locate",
                }
            ),
            Command::Landmark { cmd } => format!(
                "landmark.{}",
                match cmd {
                    LandmarkCmd::Add(_) => "add",
                    LandmarkCmd::List => "list",
                    LandmarkCmd::Remove(_) => "remove",
                }
            ),
            Command::Measure(_) => "measure".into(),
            Command::Guide { cmd } => format!(
                "guide.{}",
                match cmd {
                    GuideCmd::Set(_) => "set",
                    GuideCmd::Adjust(_) => "adjust",
                    GuideCmd::Info => "info",
                    GuideCmd::Clear => "clear",
                    GuideCmd::Diff(_) => "diff",
                }
            ),
            Command::Log { cmd } => match cmd {
                LogCmd::Analyze(_) => "log.analyze".into(),
                LogCmd::Seed => "log.seed".into(),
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
            Command::Info(a) => v(a),
            Command::Layer { cmd } => match cmd {
                LayerCmd::Add(a) => v(a),
                LayerCmd::Select(a)
                | LayerCmd::Share(a)
                | LayerCmd::Unshare(a)
                | LayerCmd::Show(a)
                | LayerCmd::Hide(a)
                | LayerCmd::DepthRemove(a)
                | LayerCmd::Remove(a) => v(a),
                LayerCmd::DepthReset(a) => v(a),
                LayerCmd::Opacity(a) => v(a),
                LayerCmd::Describe(a) => v(a),
                LayerCmd::Merge(a) => v(a),
                LayerCmd::List => empty(),
            },
            Command::Draw { cmd } => match cmd {
                DrawCmd::Pixel(a) => v(a),
                DrawCmd::Line(a) => v(a),
                DrawCmd::Rect(a) => v(a),
                DrawCmd::Ellipse(a) => v(a),
                DrawCmd::Polygon(a) => v(a),
                DrawCmd::Curve(a) => v(a),
                DrawCmd::Text(a) => v(a),
                DrawCmd::Gradient(a) => v(a),
                DrawCmd::Grid(a) => v(a),
                DrawCmd::Scatter(a) => v(a),
            },
            Command::Fill(a) => v(a),
            Command::Outline(a) => v(a),
            Command::Stamp(a) => v(a),
            // 後からファイルが変わってもリプレイできるよう、読んだ内容を記録する
            Command::Define(a) => {
                paint_ops::definition::read(&a.input).map_or_else(|_| v(a), |def| v(&def))
            }
            Command::Undefine(a) => v(a),
            Command::Definitions(a) => v(a),
            Command::Place(a) => v(a),
            Command::Import {
                cmd: ImportCmd::Png(a),
            } => v(a),
            Command::Region { cmd } => match cmd {
                RegionCmd::Copy(a) | RegionCmd::Move(a) => v(a),
                RegionCmd::Mirror(a) => v(a),
                RegionCmd::Recolor(a) => v(a),
                RegionCmd::Rotate(a) => v(a),
                RegionCmd::Scale(a) => v(a),
                RegionCmd::Warp(a) => v(a),
                RegionCmd::Define(a) => v(a),
                RegionCmd::Undefine(a) => v(a),
                RegionCmd::List => empty(),
            },
            Command::Get { cmd } => match cmd {
                GetCmd::Pixel(a) => v(a),
                GetCmd::Grid(a) => v(a),
            },
            Command::Analyze(a) => v(a),
            Command::Diff(a) => v(a),
            Command::Export(a) => v(a),
            Command::Compact(a) => v(a),
            Command::Preview(a) => v(a),
            Command::Montage(a) => v(a),
            Command::Palette { cmd } => match cmd {
                PaletteCmd::Add(a) => v(a),
                PaletteCmd::Remove(a) => v(a),
                PaletteCmd::Mode(a) => v(a),
                PaletteCmd::Import(a) => v(a),
                PaletteCmd::Export(a) => v(a),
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
                FrameCmd::Diff(a) => v(a),
            },
            Command::Sheet {
                cmd: SheetCmd::Export(a),
            } => v(a),
            Command::Animate {
                cmd: AnimateCmd::Export(a),
            } => v(a),
            Command::Batch(a) => v(a),
            Command::Quantize(a) => v(a),
            Command::Perspective { cmd } => match cmd {
                PerspectiveCmd::Set(a) => v(a),
                PerspectiveCmd::Project(a) => v(a),
                PerspectiveCmd::Locate(a) => v(a),
                PerspectiveCmd::Info | PerspectiveCmd::Clear => empty(),
            },
            Command::Landmark { cmd } => match cmd {
                LandmarkCmd::Add(a) => v(a),
                LandmarkCmd::Remove(a) => v(a),
                LandmarkCmd::List => empty(),
            },
            Command::Measure(a) => v(a),
            Command::Guide { cmd } => match cmd {
                GuideCmd::Set(a) => v(a),
                GuideCmd::Adjust(a) => v(a),
                GuideCmd::Diff(a) => v(a),
                GuideCmd::Info | GuideCmd::Clear => empty(),
            },
            Command::Log { cmd } => match cmd {
                LogCmd::Analyze(a) => v(a),
                LogCmd::Seed => empty(),
            },
        }
    }
}

#[derive(Subcommand)]
pub enum LayerCmd {
    /// 透明レイヤーを追加してアクティブにする(既定は最上層)
    Add(LayerAddArgs),
    /// アクティブフレームのレイヤーを、今の絵のまま全フレームの共有にする
    Share(NameArgs),
    /// 共有をやめ、今の絵を持つ通常のレイヤーを各フレームに残す
    Unshare(NameArgs),
    /// アクティブレイヤーを切り替える
    Select(NameArgs),
    /// レイヤー一覧を表示する
    List,
    /// レイヤーを表示状態にする
    Show(NameArgs),
    /// レイヤーを非表示にする
    Hide(NameArgs),
    /// レイヤー不透明度(0-255)を設定する
    Opacity(LayerOpacityArgs),
    /// 意味タグ・説明を登録/更新する(空文字でクリア)
    Describe(LayerDescribeArgs),
    /// 深度付きレイヤーの深度を「何も描かれていない」状態に戻す(色は残る)
    DepthReset(LayerDepthResetArgs),
    /// 深度を捨てて通常のレイヤーにする(色は残る)
    DepthRemove(NameArgs),
    /// レイヤーを削除する(最後の1枚は削除不可)
    Remove(NameArgs),
    /// レイヤーを下のレイヤーへ合成して削除する
    Merge(LayerMergeArgs),
}

#[derive(Subcommand)]
pub enum DrawCmd {
    /// 1ピクセル描画
    Pixel(DrawPixelArgs),
    /// 線分描画(既定はBresenham 1px。--width で太線、--dash で破線)
    Line(DrawLineArgs),
    /// 矩形描画(既定は1px枠線)
    Rect(DrawRectArgs),
    /// 外接矩形指定の楕円(既定は1px輪郭。--fill / --stroke で塗りと縁取りを1操作で)
    Ellipse(DrawEllipseArgs),
    /// 多角形(既定は閉じた輪郭。--fill で辺を含めて塗る)
    Polygon(DrawPolygonArgs),
    /// 2次/3次ベジェ曲線(--width で太さ、--dash で破線)
    Curve(DrawCurveArgs),
    /// 内蔵ビットマップフォント(5x7 / 3x5、ASCII)で文字列を描く
    Text(DrawTextArgs),
    /// 矩形グラデーション(--dither bayer4 で両端の2色だけを使う)
    Gradient(DrawGradientArgs),
    /// 文字グリッド(1文字=1ピクセル)と凡例で一括描画する
    Grid(DrawGridArgs),
    /// スタンプ(小さな文字グリッド)を領域内へ乱数で散らす(葉・草・花・星など。シード固定で再現可能)。--grid で格子状に敷き詰める(タイル・レンガ・瓦など)
    Scatter(DrawScatterArgs),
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
    /// 円の中の絵をつまんで動かす(輪郭の一部を押す・引く。円の外は不変)
    Warp(RegionWarpArgs),
    /// 名前付きregionを登録する(同名は上書き。undo対象外)
    Define(RegionDefineArgs),
    /// 登録済みの名前付きregion一覧を表示する
    List,
    /// 名前付きregionを削除する(undo対象外)
    Undefine(NameArgs),
}

#[derive(Subcommand)]
pub enum GetCmd {
    /// 指定位置の色を返す(--layer省略時は合成結果)
    Pixel(GetPixelArgs),
    /// 領域を文字グリッド+凡例で返す(draw grid の入力形式と同じ)
    Grid(GetGridArgs),
}

#[derive(Subcommand)]
pub enum PaletteCmd {
    /// 色を登録する
    Add(PaletteAddArgs),
    /// 色を削除する
    Remove(NameArgs),
    /// 登録色の一覧を表示する
    List,
    /// パレット制約モードの表示/変更
    Mode(PaletteModeArgs),
    /// パレットファイル(.gpl / .hex / .paint)を取り込む(同名は更新、--replace で置換)
    Import(PaletteImportArgs),
    /// パレットをファイル(.gpl / .hex)へ書き出す
    Export(PaletteExportArgs),
}

#[derive(Subcommand)]
pub enum ImportCmd {
    /// PNGを新規レイヤーとして取り込む(--quantize でパレットへ減色)
    Png(ImportPngArgs),
}

#[derive(Subcommand)]
pub enum CheckpointCmd {
    /// 現在状態を名前付きで保存する(同名は上書き)
    Save(NameArgs),
    /// checkpointの状態に復元する(restore自体もundo可能)
    Restore(NameArgs),
    /// checkpoint一覧を表示する
    List,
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
    /// 隣り合うフレーム(とループの継ぎ目)の差を測り、最大の箇所を返す
    Diff(FrameDiffArgs),
}

#[derive(Subcommand)]
pub enum SheetCmd {
    /// 全フレームを1枚のスプライトシートPNGへ出力する
    Export(SheetExportArgs),
}

#[derive(Subcommand)]
pub enum AnimateCmd {
    /// 全フレームをAPNG(アニメーションPNG)へ出力する
    Export(AnimateExportArgs),
}

#[derive(Args, serde::Serialize)]
pub struct DefineFileArgs {
    /// 定義を書いたJSONファイル(形式: {"name", "width", "height", "params", "operations"})
    #[arg(long)]
    pub input: PathBuf,
}

#[derive(Subcommand)]
pub enum PerspectiveCmd {
    /// 地平線・消失点・基準点を登録する(置き換え。undo対象外、exportには出ない)
    Set(PerspectiveSetArgs),
    /// 現在の登録内容を表示する
    Info,
    /// 登録を外す
    Clear,
    /// 空間の点(横,高さ,奥行き)を画面の座標に変換する
    Project(PerspectiveProjectArgs),
    /// 画面の点を、地面や壁の上の空間の座標に戻す
    Locate(PerspectiveLocateArgs),
}

#[derive(Subcommand)]
pub enum LandmarkCmd {
    /// 点を登録する(同名は上書き。undo対象外、exportには出ない)
    Add(LandmarkAddArgs),
    /// 絵とガイドの点を名前で組にした一覧とずれを表示する
    List,
    /// 点を削除する
    Remove(LandmarkRemoveArgs),
}

#[derive(Subcommand)]
pub enum GuideCmd {
    /// PNGを参照ガイドとして埋め込む(既存のガイドは置き換え。undo対象外、exportには出ない)
    Set(GuideSetArgs),
    /// 位置・倍率・不透明度を変える(指定した項目だけ)
    Adjust(GuideAdjustArgs),
    /// 現在の設定を表示する
    Info,
    /// ガイドを外す
    Clear,
    /// ガイドと絵の形・色の差を測り、差分画像を出力する
    Diff(GuideDiffArgs),
}

#[derive(Args, serde::Serialize)]
pub struct GuideDiffArgs {
    #[command(flatten)]
    #[serde(flatten)]
    pub compare: GuideCompareArgs,
    /// 差分画像PNGの出力先(省略時は統計のみ)
    #[arg(long)]
    pub output: Option<PathBuf>,
    /// 拡大倍率(省略時は長辺256px以上になる最小整数倍率)
    #[arg(long)]
    pub scale: Option<u32>,
}

#[derive(Subcommand)]
pub enum LogCmd {
    /// 操作ログからコマンド頻度と頻出操作シーケンス(高レベルAPI候補)を集計する
    Analyze(LogAnalyzeArgs),
    /// 現在のプロジェクト状態をリプレイ起点(log.seed)としてログへ追記する
    Seed,
}

#[derive(Args, serde::Serialize)]
pub struct DiffArgs {
    /// 比較元checkpoint名
    #[arg(long)]
    pub from: String,
    /// 比較先checkpoint名(省略時は現在の状態)
    #[arg(long)]
    pub to: Option<String>,
    /// 指定した矩形内だけを比較する(名前付きregion または座標 x,y,width,height)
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
    /// 指定した矩形に切り抜いて出力する(名前付きregion または座標 x,y,width,height。--grid時のラベルは絶対座標)
    #[arg(long)]
    pub region: Option<String>,
    /// 拡大倍率(省略時は長辺256px以上になる最小整数倍率。--grid時は最低8)
    #[arg(long)]
    pub scale: Option<u32>,
    /// ピクセル境界線と座標ラベルを焼き込む
    #[arg(long)]
    pub grid: bool,
    /// 透明部を埋める背景色(UI の背景色上での見え方を確認する)
    #[arg(long)]
    pub background: Option<String>,
    /// 長辺をこのピクセル数以下に収める(大判は整数分の1へ平均縮小、小さければ整数倍拡大。--scale / --grid と併用不可)
    #[arg(long)]
    pub max_side: Option<u32>,
    /// 単一レイヤーだけを表示する(非表示でも可。省略時は可視レイヤーの合成結果)
    #[arg(long)]
    pub layer: Option<String>,
    /// 合成から外すレイヤー(複数指定可。--layer とは併用不可)
    #[arg(long = "exclude-layer")]
    pub exclude_layer: Vec<String>,
    /// 参照ガイド(guide set で設定)を半透明で重ねる
    #[arg(long)]
    pub guide: bool,
    /// 表示を反転する(h=左右 / v=上下。値の省略時は h。--grid の座標ラベルは元の座標のまま)
    #[arg(long, value_enum, num_args = 0..=1, default_missing_value = "h")]
    pub flip: Option<Axis>,
    /// 明暗だけのグレースケールで表示する
    #[arg(long)]
    pub grayscale: bool,
    /// ガウスぼかしを掛ける(標準偏差。キャンバスのピクセル単位、小数可、最大32)
    #[arg(long)]
    pub blur: Option<f64>,
    /// 整数分の1へ平均縮小してから表示する(小さく見たときの読みやすさの確認。--max-side / --grid とは併用不可)
    #[arg(long)]
    pub downscale: Option<u32>,
    /// ランドマークの印と名前を重ねる(絵=赤の+、参照ガイド=青のx)
    #[arg(long)]
    pub landmarks: bool,
    /// ランドマークを結ぶ補助線 "a:b"(複数指定可。絵=赤の実線、参照ガイド=青の破線。印も重ねる)
    #[arg(long = "landmark-line")]
    pub landmark_line: Vec<String>,
    /// 前後 N 枚のフレームのうち、今と違う画素を染めて重ねる(前=赤 / 後=青 / 両方=紫。N の省略時は1、最大8)
    #[arg(long, num_args = 0..=1, default_missing_value = "1")]
    pub onion: Option<u32>,
    /// --onion で重ねる濃さ(0-255。省略時は128。遠いフレームほど薄くなる)
    #[arg(long)]
    pub onion_opacity: Option<u8>,
    /// --onion で先頭と末尾のフレームをつながない(繰り返さない動き用)
    #[arg(long)]
    pub no_loop: bool,
    /// 深度付きレイヤー(--layer、省略時はアクティブ)の深度を明るさで表示する(手前ほど明るい)
    #[arg(long)]
    pub depth: bool,
}

#[derive(Args, serde::Serialize)]
pub struct MontageArgs {
    /// 並べるファイル(.paint / .png)。* と ? のワイルドカード可。パターンごとに名前順で、パターンの順に並べる
    #[arg(long, num_args = 1.., required = true)]
    pub files: Vec<String>,
    #[arg(long)]
    pub output: PathBuf,
    /// 拡大倍率(省略時は1)
    #[arg(long, default_value_t = 1)]
    pub scale: u32,
    /// 拡大した行の下に等倍の行を添える
    #[arg(long = "with-1x")]
    pub with_1x: bool,
    /// 1行あたりの枚数(省略時は全部を横一列)
    #[arg(long)]
    pub columns: Option<u32>,
    /// セル間と外周の余白(出力ピクセル)
    #[arg(long, default_value_t = 8)]
    pub padding: u32,
    /// 背景色(省略時は透明)
    #[arg(long)]
    pub background: Option<String>,
}

#[derive(Args, serde::Serialize)]
pub struct SheetExportArgs {
    #[arg(long)]
    pub output: PathBuf,
    /// 1行あたりのフレーム数(省略時は横一列)
    #[arg(long)]
    pub columns: Option<u32>,
    /// 拡大倍率(省略時は1)
    #[arg(long)]
    pub scale: Option<u32>,
    /// 各フレームから切り抜く範囲(名前付きregion または座標 x,y,width,height。省略時は全画面)
    #[arg(long)]
    pub region: Option<String>,
    /// 並べるフレーム。書いた順に並ぶ(例: 0-11 / 0-47:4 で4枚おき / 46,47,0,1。省略時は全フレーム)
    #[arg(long)]
    pub frames: Option<String>,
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
    /// 出力形式(省略時は --output の拡張子が .gif なら gif、それ以外は apng)
    #[arg(long, value_enum)]
    pub format: Option<AnimateFormat>,
}

#[derive(Args, serde::Serialize)]
pub struct BatchArgs {
    /// 操作列を記述したJSONファイル
    /// (形式: [{"command": "draw.pixel", "args": {"x": 1, "y": 2, "color": "#ff0000"}}, ...])
    pub script: PathBuf,
    /// 新規作成してから実行する(全成功時のみファイルを作る。--width / --height 必須)
    #[arg(long)]
    pub create: bool,
    /// --create 時のキャンバス幅
    #[arg(long)]
    pub width: Option<u32>,
    /// --create 時のキャンバス高さ
    #[arg(long)]
    pub height: Option<u32>,
    /// --create 時の背景レイヤー初期色
    #[arg(long)]
    pub background: Option<String>,
    /// --create 時に取り込むパレットファイル(.gpl / .hex / .paint)
    #[arg(long)]
    pub palette: Option<String>,
    /// --create 時に既存ファイルを上書きする
    #[arg(long)]
    pub force: bool,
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
