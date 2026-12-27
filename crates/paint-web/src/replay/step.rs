//! ログの各エントリの分類。

use paint_core::oplog::{self, LogEntry};

/// ステップの分類。UI表示とリプレイ時の適用方法を決める。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StepKind {
    /// log.seed(リプレイ起点スナップショット)
    Seed,
    /// new(引数からの新規作成。これも起点になる)
    New,
    /// exec_op対象の変更系(undo履歴に乗る)
    Mutate,
    /// region.define / undefine / palette.mode / layer・frame select(履歴に乗らない変更)
    Meta,
    /// undo / redo / checkpoint.save / checkpoint.restore
    HistoryOp,
    /// batchの親エントリ(状態は内部エントリで適用済み)
    BatchParent,
    /// batch内部の個別操作(source: "batch")
    BatchOp,
    /// 観察系(状態を変えない)
    Observe,
}

impl StepKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            StepKind::Seed => "seed",
            StepKind::New => "new",
            StepKind::Mutate => "mutate",
            StepKind::Meta => "meta",
            StepKind::HistoryOp => "history",
            StepKind::BatchParent => "batch-parent",
            StepKind::BatchOp => "batch-op",
            StepKind::Observe => "observe",
        }
    }
}

/// batch の親エントリのコマンド名。
pub(super) const BATCH_COMMAND: &str = "batch";

/// exec_op でディスパッチできる変更系コマンド(batch.rs の対応表と一致させる)。
/// region.define / undefine は直接呼び出し時は履歴外のため Meta として扱う。
const EXEC_OP_COMMANDS: &[&str] = &[
    "draw.pixel",
    "draw.line",
    "draw.rect",
    "draw.ellipse",
    "draw.polygon",
    "draw.curve",
    "draw.text",
    "draw.gradient",
    "draw.grid",
    "draw.scatter",
    "outline",
    "fill",
    "region.copy",
    "region.move",
    "region.mirror",
    "region.recolor",
    "region.rotate",
    "region.scale",
    "region.warp",
    "quantize",
    "layer.add",
    "layer.share",
    "layer.unshare",
    "layer.select",
    "layer.show",
    "layer.hide",
    "layer.opacity",
    "layer.describe",
    "layer.depth_reset",
    "layer.depth_remove",
    "layer.remove",
    "layer.merge",
    "palette.add",
    "palette.remove",
    "palette.import",
    "stamp",
    "place",
    "import.png",
    "frame.add",
    "frame.select",
    "frame.remove",
    "frame.move",
    "frame.duration",
];

pub(super) fn classify(entry: &LogEntry) -> StepKind {
    if entry.source == oplog::SOURCE_BATCH {
        return StepKind::BatchOp;
    }
    match entry.command.as_str() {
        oplog::SEED_COMMAND => StepKind::Seed,
        "new" => StepKind::New,
        BATCH_COMMAND => StepKind::BatchParent,
        "region.define" | "region.undefine" | "perspective.set" | "perspective.clear"
        | "define" | "undefine" | "palette.mode" | "layer.select" | "frame.select" => {
            StepKind::Meta
        }
        "undo" | "redo" | "checkpoint.save" | "checkpoint.restore" => StepKind::HistoryOp,
        c if EXEC_OP_COMMANDS.contains(&c) => StepKind::Mutate,
        _ => StepKind::Observe,
    }
}
