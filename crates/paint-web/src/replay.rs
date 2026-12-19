//! 操作ログのリプレイエンジン。
//!
//! `log.seed` または成功した `new` を起点に、変更系エントリを CLI/MCP の
//! mutate ラッパーと同じ意味論(履歴の積み方を含む)で再実行し、
//! 各ステップ直後のキャンバス状態を再構成する。
//!
//! ログは best-effort 書き込みのため欠落・破損があり得る。リプレイは診断用途であり、
//! 再実行に失敗したステップ以降は次のシードまで `desynced` として画像提供を止める
//! (ページ全体は失敗させない)。並行書き込み(CLI+MCP同時)の交錯は対象外。

use std::collections::HashMap;
use std::path::Path;

use paint_core::oplog::{self, LogEntry};
use paint_core::{PaintError, Project, Result, Snapshot};
use serde_json::{Map, Value};

/// キーフレーム間隔(適用ステップ数)。state_at はこの回数以内の前進リプレイで済む。
const KEYFRAME_INTERVAL: usize = 25;
/// PNGキャッシュの最大保持数(超過時は全クリアする粗い運用)。
const PNG_CACHE_CAP: usize = 200;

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
    "layer.select",
    "layer.show",
    "layer.hide",
    "layer.opacity",
    "layer.describe",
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

fn classify(entry: &LogEntry) -> StepKind {
    if entry.source == "batch" {
        return StepKind::BatchOp;
    }
    match entry.command.as_str() {
        oplog::SEED_COMMAND => StepKind::Seed,
        "new" => StepKind::New,
        "batch" => StepKind::BatchParent,
        "region.define" | "region.undefine" | "perspective.set" | "perspective.clear"
        | "define" | "undefine" | "palette.mode" | "layer.select" | "frame.select" => StepKind::Meta,
        "undo" | "redo" | "checkpoint.save" | "checkpoint.restore" => StepKind::HistoryOp,
        c if EXEC_OP_COMMANDS.contains(&c) => StepKind::Mutate,
        _ => StepKind::Observe,
    }
}

/// タイムライン上の1ステップ。entryに可視化用フラグを付けたもの。
pub struct Step {
    pub entry: LogEntry,
    pub kind: StepKind,
    /// このステップ直後の画像を再構成できるか
    pub replayable: bool,
    /// リプレイ失敗により実状態と食い違っている可能性があるか
    pub desynced: bool,
}

/// batchグループの進行状態(最初の適用時にスナップショットを取り、親エントリで履歴に積む)。
struct BatchGroup {
    batch_id: String,
    before: Snapshot,
    applied: bool,
}

/// リプレイの実行状態。タイムライン構築と state_at の前進リプレイで共用する。
struct Replayer<'a> {
    parent_ok: &'a HashMap<String, bool>,
    project: Option<Project>,
    desynced: bool,
    batch: Option<BatchGroup>,
}

impl<'a> Replayer<'a> {
    fn new(parent_ok: &'a HashMap<String, bool>) -> Self {
        Replayer {
            parent_ok,
            project: None,
            desynced: false,
            batch: None,
        }
    }

    fn from_state(parent_ok: &'a HashMap<String, bool>, project: Project) -> Self {
        Replayer {
            parent_ok,
            project: Some(project),
            desynced: false,
            batch: None,
        }
    }

    fn replayable(&self) -> bool {
        self.project.is_some() && !self.desynced
    }

    /// バッチグループ境界にいるか(キーフレームを切ってよいか)。
    fn at_group_boundary(&self) -> bool {
        self.batch.is_none()
    }

    /// 1エントリを適用する。状態が変わったら true。
    /// 適用エラーはdesyncedに畳み込み、以後次のシードまで状態を凍結する。
    fn step(&mut self, entry: &LogEntry) -> bool {
        // ランドマークは絵に影響しない。ガイドはログに残らないので、ガイド側の登録は再実行できない
        if entry.command.starts_with("landmark.") {
            return false;
        }
        let kind = classify(entry);
        match kind {
            StepKind::Seed => match oplog::decode_seed(entry) {
                Ok(p) => {
                    self.project = Some(p);
                    self.desynced = false;
                    self.batch = None;
                    return true;
                }
                Err(_) => {
                    self.desynced = true;
                    return false;
                }
            },
            StepKind::New if entry.ok => match new_from_args(&entry.args) {
                Ok(p) => {
                    self.project = Some(p);
                    self.desynced = false;
                    self.batch = None;
                    return true;
                }
                Err(_) => {
                    self.desynced = true;
                    return false;
                }
            },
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

    fn apply_ok_entry(&mut self, kind: StepKind, entry: &LogEntry) -> Result<bool> {
        let project = self.project.as_mut().expect("checked by caller");
        let args_map = || -> Map<String, Value> {
            entry.args.as_object().cloned().unwrap_or_default()
        };
        let mut warnings = Vec::new();
        match kind {
            StepKind::Mutate => {
                let before = project.take_snapshot();
                paint_ops::batch::exec_op(project, &entry.command, args_map(), &mut warnings)?;
                project.record_history(before);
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
                        let steps = entry
                            .args
                            .get("steps")
                            .and_then(Value::as_u64)
                            .unwrap_or(1) as usize;
                        paint_ops::history::undo_redo(project, steps, entry.command == "undo")?;
                    }
                    "checkpoint.save" | "checkpoint.restore" => {
                        let name = entry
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
fn build_parent_ok(entries: &[LogEntry]) -> HashMap<String, bool> {
    let mut parent_ok: HashMap<String, bool> = HashMap::new();
    for e in entries {
        if e.source != "batch" && e.command == "batch" {
            if let Some(id) = &e.batch_id {
                parent_ok.insert(id.clone(), e.ok);
            }
        }
    }
    let mut fallback: HashMap<String, bool> = HashMap::new();
    for e in entries {
        if e.source == "batch" {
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

/// ログのリプレイ結果キャッシュ。ログファイルの (サイズ, 更新時刻) で無効化する。
pub struct ReplayCache {
    fingerprint: Option<(u64, std::time::SystemTime)>,
    pub steps: Vec<Step>,
    pub skipped_lines: u64,
    parent_ok: HashMap<String, bool>,
    pub(crate) entries: Vec<LogEntry>,
    /// (index, entries[0..=index] 適用後の状態)。バッチグループ境界のみ
    keyframes: Vec<(usize, Project)>,
    png: HashMap<(usize, u32), Vec<u8>>,
}

impl ReplayCache {
    pub fn empty() -> Self {
        ReplayCache {
            fingerprint: None,
            steps: Vec::new(),
            skipped_lines: 0,
            parent_ok: HashMap::new(),
            entries: Vec::new(),
            keyframes: Vec::new(),
            png: HashMap::new(),
        }
    }

    /// ログファイルが変わっていれば読み直してリプレイし直す。
    pub fn refresh(&mut self, log_path: &Path) -> Result<()> {
        let fingerprint = match std::fs::metadata(log_path) {
            Ok(meta) => {
                let mtime = meta.modified().unwrap_or(std::time::UNIX_EPOCH);
                Some((meta.len(), mtime))
            }
            Err(_) => None, // ログ無し = 空タイムライン
        };
        if fingerprint == self.fingerprint && self.fingerprint.is_some() {
            return Ok(());
        }
        *self = ReplayCache::empty();
        self.fingerprint = fingerprint;
        if fingerprint.is_none() {
            return Ok(());
        }
        let log = oplog::read_entries(log_path)?;
        self.skipped_lines = log.skipped_lines;
        self.entries = log.entries;
        self.parent_ok = build_parent_ok(&self.entries);
        self.rebuild();
        Ok(())
    }

    fn rebuild(&mut self) {
        let mut replayer = Replayer::new(&self.parent_ok);
        let mut applied_since_keyframe = 0usize;
        for (i, entry) in self.entries.iter().enumerate() {
            let kind = classify(entry);
            let changed = replayer.step(entry);
            if changed {
                applied_since_keyframe += 1;
            }
            let replayable = replayer.replayable();
            self.steps.push(Step {
                entry: entry.clone(),
                kind,
                replayable,
                desynced: replayer.desynced,
            });
            let force_keyframe = matches!(kind, StepKind::Seed | StepKind::New) && changed;
            if replayable
                && replayer.at_group_boundary()
                && (force_keyframe || applied_since_keyframe >= KEYFRAME_INTERVAL)
            {
                let state = replayer.project.clone().expect("replayable implies state");
                self.keyframes.push((i, state));
                applied_since_keyframe = 0;
            }
        }
    }

    /// entries[0..=n] 適用後の状態。直近のキーフレームから前進リプレイする。
    pub fn state_at(&self, n: usize) -> Result<Project> {
        let step = self.steps.get(n).ok_or_else(|| {
            PaintError::invalid_argument(format!("step {n} out of range"))
        })?;
        if !step.replayable {
            return Err(PaintError::invalid_argument(format!(
                "step {n} is not replayable (before seed or desynced)"
            )));
        }
        let (start, state) = self
            .keyframes
            .iter()
            .rev()
            .find(|(i, _)| *i <= n)
            .ok_or_else(|| {
                PaintError::invalid_argument(format!("no keyframe before step {n}"))
            })?;
        let start = *start;
        let mut replayer = Replayer::from_state(&self.parent_ok, state.clone());
        for entry in &self.entries[start + 1..=n] {
            replayer.step(entry);
        }
        replayer
            .project
            .ok_or_else(|| PaintError::invalid_argument("replay lost state"))
    }

    /// ステップn適用後の合成PNG(拡大付き)。キャッシュする。
    pub fn png_at(&mut self, n: usize, scale: Option<u32>) -> Result<(Vec<u8>, u32, u32, u32)> {
        let project = self.state_at(n)?;
        let (w, h) = (project.width, project.height);
        let scale = match scale {
            Some(s) => paint_core::render::validate_scale(w, h, s)?,
            None => paint_core::render::default_preview_scale(w, h),
        };
        if let Some(bytes) = self.png.get(&(n, scale)) {
            return Ok((bytes.clone(), w, h, scale));
        }
        let pixels = paint_core::render::composite(&project);
        let scaled = paint_core::render::scale_pixels(&pixels, w, h, scale);
        let bytes = paint_core::render::encode_png(&scaled, w * scale, h * scale)?;
        if self.png.len() >= PNG_CACHE_CAP {
            self.png.clear();
        }
        self.png.insert((n, scale), bytes.clone());
        Ok((bytes, w, h, scale))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use paint_core::Color;

    fn entry(source: &str, command: &str, args: Value) -> LogEntry {
        LogEntry::new(source, command, args)
    }

    fn draw_pixel(x: u32, y: u32, color: &str) -> LogEntry {
        let mut e = entry(
            "cli",
            "draw.pixel",
            serde_json::json!({"x": x, "y": y, "color": color}),
        );
        e.changed_pixels = Some(1);
        e
    }

    fn cache_from(entries: Vec<LogEntry>) -> ReplayCache {
        let mut cache = ReplayCache::empty();
        cache.entries = entries;
        cache.parent_ok = build_parent_ok(&cache.entries);
        cache.rebuild();
        cache
    }

    #[test]
    fn replays_new_and_draw() {
        let cache = cache_from(vec![
            entry("cli", "new", serde_json::json!({"width": 4, "height": 4})),
            draw_pixel(1, 1, "#ff0000"),
        ]);
        assert!(cache.steps.iter().all(|s| s.replayable));
        let p = cache.state_at(1).unwrap();
        let pixels = paint_core::render::composite(&p);
        assert_eq!(pixels[5], Color::rgba(255, 0, 0, 255));
        // step0(new直後)は透明
        let p0 = cache.state_at(0).unwrap();
        assert!(paint_core::render::composite(&p0)[5].is_transparent());
    }

    #[test]
    fn prefix_before_seed_is_not_replayable() {
        let cache = cache_from(vec![
            draw_pixel(0, 0, "#ff0000"), // 起点なし
            entry("cli", "new", serde_json::json!({"width": 2, "height": 2})),
            draw_pixel(0, 0, "#00ff00"),
        ]);
        assert!(!cache.steps[0].replayable);
        assert!(cache.steps[1].replayable);
        assert!(cache.steps[2].replayable);
        assert!(cache.state_at(0).is_err());
    }

    #[test]
    fn seed_entry_starts_replay() {
        let mut p = Project::new(3, 3, None).unwrap();
        p.checkpoint_save("cp").unwrap();
        let seed = oplog::seed_entry("cli", &p).unwrap();
        let mut restore = entry("cli", "checkpoint.restore", serde_json::json!({"name": "cp"}));
        restore.ok = true;
        let cache = cache_from(vec![seed, draw_pixel(0, 0, "#0000ff"), restore]);
        assert!(cache.steps.iter().all(|s| s.replayable));
        // checkpoint復元で描画前に戻る
        let p2 = cache.state_at(2).unwrap();
        assert!(paint_core::render::composite(&p2)[0].is_transparent());
    }

    #[test]
    fn failed_and_observe_entries_keep_state() {
        let mut failed = draw_pixel(99, 99, "#ff0000");
        failed.ok = false;
        failed.error_code = Some("OUT_OF_BOUNDS".into());
        let cache = cache_from(vec![
            entry("cli", "new", serde_json::json!({"width": 2, "height": 2})),
            draw_pixel(0, 0, "#ff0000"),
            failed,
            entry("cli", "analyze", Value::Null),
        ]);
        assert!(cache.steps.iter().all(|s| s.replayable));
        let p = cache.state_at(3).unwrap();
        assert_eq!(
            paint_core::render::composite(&p)[0],
            Color::rgba(255, 0, 0, 255)
        );
    }

    #[test]
    fn undo_redo_replays_history() {
        let cache = cache_from(vec![
            entry("cli", "new", serde_json::json!({"width": 2, "height": 2})),
            draw_pixel(0, 0, "#ff0000"),
            // 選択は履歴外なので、直後の undo は描画を取り消す
            entry("cli", "layer.select", serde_json::json!({"name": "background"})),
            entry("cli", "undo", serde_json::json!({"steps": 1})),
            entry("cli", "redo", serde_json::json!({"steps": 1})),
        ]);
        assert!(cache.steps.iter().all(|s| s.replayable));
        assert_eq!(cache.steps[2].kind, StepKind::Meta);
        assert!(paint_core::render::composite(&cache.state_at(3).unwrap())[0].is_transparent());
        assert_eq!(
            paint_core::render::composite(&cache.state_at(4).unwrap())[0],
            Color::rgba(255, 0, 0, 255)
        );
    }

    #[test]
    fn batch_group_applies_as_single_history_entry() {
        let batch_id = "b1".to_string();
        let mut op1 = entry(
            "batch",
            "draw.rect",
            serde_json::json!({"x": 0, "y": 0, "width": 2, "height": 2, "color": "#00ff00", "fill": true}),
        );
        op1.batch_id = Some(batch_id.clone());
        let mut op2 = entry("batch", "fill", serde_json::json!({"x": 3, "y": 3, "color": "#0000ff"}));
        op2.batch_id = Some(batch_id.clone());
        let mut parent = entry("cli", "batch", serde_json::json!({"script": "s.json"}));
        parent.batch_id = Some(batch_id);
        let cache = cache_from(vec![
            entry("cli", "new", serde_json::json!({"width": 4, "height": 4})),
            op1,
            op2,
            parent,
            entry("cli", "undo", serde_json::json!({"steps": 1})),
        ]);
        assert!(cache.steps.iter().all(|s| s.replayable), "all replayable");
        // undo 1回でバッチ全体(2操作)が巻き戻る
        let p = cache.state_at(4).unwrap();
        let pixels = paint_core::render::composite(&p);
        assert!(pixels.iter().all(|c| c.is_transparent()));
    }

    #[test]
    fn failed_batch_is_skipped_entirely() {
        let batch_id = "b2".to_string();
        let mut op1 = draw_pixel(0, 0, "#00ff00");
        op1.source = "batch".into();
        op1.batch_id = Some(batch_id.clone());
        let mut op2 = entry("batch", "draw.pixel", serde_json::json!({"x": 9, "y": 9, "color": "#00ff00"}));
        op2.ok = false;
        op2.batch_id = Some(batch_id.clone());
        let mut parent = entry("cli", "batch", serde_json::json!({"script": "s.json"}));
        parent.ok = false;
        parent.batch_id = Some(batch_id);
        let cache = cache_from(vec![
            entry("cli", "new", serde_json::json!({"width": 2, "height": 2})),
            op1,
            op2,
            parent,
        ]);
        // ロールバック済みバッチの操作は適用されない
        let p = cache.state_at(3).unwrap();
        assert!(paint_core::render::composite(&p)[0].is_transparent());
    }

    #[test]
    fn desync_marks_following_steps_until_next_seed() {
        let cache = cache_from(vec![
            entry("cli", "new", serde_json::json!({"width": 2, "height": 2})),
            // 存在しないcheckpointの復元 → リプレイ失敗 → desync
            entry("cli", "checkpoint.restore", serde_json::json!({"name": "missing"})),
            draw_pixel(0, 0, "#ff0000"),
            entry("cli", "new", serde_json::json!({"width": 2, "height": 2, "force": true})),
            draw_pixel(1, 1, "#00ff00"),
        ]);
        assert!(cache.steps[0].replayable);
        assert!(!cache.steps[1].replayable);
        assert!(!cache.steps[2].replayable);
        assert!(cache.steps[3].replayable, "new resets desync");
        assert!(cache.steps[4].replayable);
    }

    #[test]
    fn keyframes_shorten_forward_replay() {
        let mut entries = vec![entry("cli", "new", serde_json::json!({"width": 8, "height": 8}))];
        for i in 0..60u32 {
            entries.push(draw_pixel(i % 8, (i / 8) % 8, "#ff0000"));
        }
        let cache = cache_from(entries);
        assert!(cache.keyframes.len() >= 3, "keyframes: {}", cache.keyframes.len());
        let p = cache.state_at(60).unwrap();
        assert_eq!(
            paint_core::render::composite(&p)[0],
            Color::rgba(255, 0, 0, 255)
        );
    }
}
