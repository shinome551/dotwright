//! ログのエントリを順に適用して状態を再構成する。

use std::collections::HashMap;

use paint_core::oplog::{self, LogEntry};
use paint_core::{PaintError, Project, Result, Snapshot};
use serde_json::{Map, Value};

use super::step::{classify, StepKind, BATCH_COMMAND};

/// batchグループの進行状態(最初の適用時にスナップショットを取り、親エントリで履歴に積む)。
struct BatchGroup {
    batch_id: String,
    before: Snapshot,
    applied: bool,
}

/// リプレイの実行状態。タイムライン構築と state_at の前進リプレイで共用する。
pub(super) struct Replayer<'a> {
    parent_ok: &'a HashMap<String, bool>,
    pub(super) project: Option<Project>,
    pub(super) desynced: bool,
    batch: Option<BatchGroup>,
}

impl<'a> Replayer<'a> {
    pub(super) fn new(parent_ok: &'a HashMap<String, bool>) -> Self {
        Replayer {
            parent_ok,
            project: None,
            desynced: false,
            batch: None,
        }
    }

    pub(super) fn from_state(parent_ok: &'a HashMap<String, bool>, project: Project) -> Self {
        Replayer {
            parent_ok,
            project: Some(project),
            desynced: false,
            batch: None,
        }
    }

    pub(super) fn replayable(&self) -> bool {
        self.project.is_some() && !self.desynced
    }

    /// バッチグループ境界にいるか(キーフレームを切ってよいか)。
    pub(super) fn at_group_boundary(&self) -> bool {
        self.batch.is_none()
    }

    /// 1エントリを適用する。状態が変わったら true。
    /// 適用エラーはdesyncedに畳み込み、以後次のシードまで状態を凍結する。
    pub(super) fn step(&mut self, entry: &LogEntry) -> bool {
        // ランドマークは絵に影響しない。ガイドはログに残らないので、ガイド側の登録は再実行できない
        if entry.command.starts_with("landmark.") {
            return false;
        }
        let kind = classify(entry);
        match kind {
            StepKind::Seed => return self.restart(oplog::decode_seed(entry)),
            StepKind::New if entry.ok => return self.restart(new_from_args(&entry.args)),
            _ => {}
        }
        if !entry.ok || self.project.is_none() || self.desynced {
            return false;
        }
        let result = self.apply_ok_entry(kind, entry);
        match result {
            Ok(changed) => changed,
            Err(_) => {
                self.desynced = true;
                false
            }
        }
    }

    /// リプレイ起点の状態から始め直す。起点を復元できなければ desynced にする。
    fn restart(&mut self, origin: Result<Project>) -> bool {
        match origin {
            Ok(p) => {
                self.project = Some(p);
                self.desynced = false;
                self.batch = None;
                true
            }
            Err(_) => {
                self.desynced = true;
                false
            }
        }
    }

    fn apply_ok_entry(&mut self, kind: StepKind, entry: &LogEntry) -> Result<bool> {
        let project = self.project.as_mut().expect("checked by caller");
        let args_map =
            || -> Map<String, Value> { entry.args.as_object().cloned().unwrap_or_default() };
        let mut warnings = Vec::new();
        match kind {
            StepKind::Mutate => {
                paint_ops::history::recorded(project, |p, warnings| {
                    paint_ops::batch::exec_op(p, &entry.command, args_map(), warnings)
                })?;
                Ok(true)
            }
            StepKind::Meta => {
                match entry.command.as_str() {
                    "palette.mode" => {
                        let args = serde_json::from_value(entry.args.clone()).map_err(|e| {
                            PaintError::invalid_argument(format!("invalid palette.mode args: {e}"))
                        })?;
                        paint_ops::palette::mode(project, args)?;
                    }
                    _ => {
                        paint_ops::batch::exec_op(
                            project,
                            &entry.command,
                            args_map(),
                            &mut warnings,
                        )?;
                    }
                }
                Ok(true)
            }
            StepKind::HistoryOp => {
                match entry.command.as_str() {
                    "undo" | "redo" => {
                        let steps =
                            entry.args.get("steps").and_then(Value::as_u64).unwrap_or(1) as usize;
                        paint_ops::history::undo_redo(project, steps, entry.command == "undo")?;
                    }
                    "checkpoint.save" | "checkpoint.restore" => {
                        let name =
                            entry
                                .args
                                .get("name")
                                .and_then(Value::as_str)
                                .ok_or_else(|| {
                                    PaintError::invalid_argument("checkpoint entry has no name")
                                })?;
                        if entry.command == "checkpoint.save" {
                            paint_ops::history::checkpoint_save(project, name)?;
                        } else {
                            paint_ops::history::checkpoint_restore(project, name)?;
                        }
                    }
                    _ => unreachable!("classified as HistoryOp"),
                }
                Ok(true)
            }
            StepKind::BatchOp => {
                let Some(id) = entry.batch_id.clone() else {
                    return Ok(false); // batch_id無しの内部エントリは適用不能
                };
                if !self.parent_ok.get(&id).copied().unwrap_or(false) {
                    return Ok(false); // 親が失敗 → ロールバック済み
                }
                // グループ最初の適用前にスナップショットを取り、親エントリで1件だけ履歴に積む
                if self.batch.as_ref().map(|g| &g.batch_id) != Some(&id) {
                    self.batch = Some(BatchGroup {
                        batch_id: id,
                        before: project.take_snapshot(),
                        applied: false,
                    });
                }
                paint_ops::batch::exec_op(project, &entry.command, args_map(), &mut warnings)?;
                self.batch.as_mut().expect("set above").applied = true;
                Ok(true)
            }
            StepKind::BatchParent => {
                let group = self
                    .batch
                    .take()
                    .filter(|g| Some(&g.batch_id) == entry.batch_id.as_ref());
                if let Some(group) = group {
                    if group.applied && entry.ok {
                        project.record_history(group.before);
                    }
                }
                Ok(false) // 状態自体は内部エントリで適用済み
            }
            StepKind::Observe | StepKind::Seed | StepKind::New => Ok(false),
        }
    }
}

/// 成功した `new` エントリの引数から Project を作る(--palette のファイルも読み直す)。
fn new_from_args(args: &Value) -> Result<Project> {
    let args: paint_ops::args::NewArgs = serde_json::from_value(args.clone())
        .map_err(|e| PaintError::invalid_argument(format!("invalid new args: {e}")))?;
    paint_ops::project::build(&args)
}

/// 親エントリの ok を batch_id ごとに引く表。親エントリが欠落したグループは
/// 内部エントリが全て ok の場合のみ適用する(コミット済みとみなす)。
pub(super) fn build_parent_ok(entries: &[LogEntry]) -> HashMap<String, bool> {
    let mut parent_ok: HashMap<String, bool> = HashMap::new();
    for e in entries {
        if e.source != oplog::SOURCE_BATCH && e.command == BATCH_COMMAND {
            if let Some(id) = &e.batch_id {
                parent_ok.insert(id.clone(), e.ok);
            }
        }
    }
    let mut fallback: HashMap<String, bool> = HashMap::new();
    for e in entries {
        if e.source == oplog::SOURCE_BATCH {
            if let Some(id) = &e.batch_id {
                if !parent_ok.contains_key(id) {
                    *fallback.entry(id.clone()).or_insert(true) &= e.ok;
                }
            }
        }
    }
    parent_ok.extend(fallback);
    parent_ok
}
