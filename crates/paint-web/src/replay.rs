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
use paint_core::{render, PaintError, Project, Result};

mod replayer;
mod step;

use replayer::{build_parent_ok, Replayer};
use step::classify;
pub use step::StepKind;

/// キーフレーム間隔(適用ステップ数)。state_at はこの回数以内の前進リプレイで済む。
const KEYFRAME_INTERVAL: usize = 25;
/// PNGキャッシュの最大保持数(超過時は全クリアする粗い運用)。
const PNG_CACHE_CAP: usize = 200;

/// タイムライン上の1ステップ。entryに可視化用フラグを付けたもの。
pub struct Step {
    pub entry: LogEntry,
    pub kind: StepKind,
    /// このステップ直後の画像を再構成できるか
    pub replayable: bool,
    /// リプレイ失敗により実状態と食い違っている可能性があるか
    pub desynced: bool,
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
        let step = self
            .steps
            .get(n)
            .ok_or_else(|| PaintError::invalid_argument(format!("step {n} out of range")))?;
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
            .ok_or_else(|| PaintError::invalid_argument(format!("no keyframe before step {n}")))?;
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
    pub fn png_at(&mut self, n: usize, scale: Option<u32>) -> Result<Vec<u8>> {
        let project = self.state_at(n)?;
        let (w, h) = (project.width, project.height);
        let scale = render::resolve_preview_scale(w, h, scale)?;
        if let Some(bytes) = self.png.get(&(n, scale)) {
            return Ok(bytes.clone());
        }
        let scaled = render::scale_pixels(&render::composite(&project), w, h, scale);
        let bytes = render::encode_png(&scaled, w * scale, h * scale)?;
        if self.png.len() >= PNG_CACHE_CAP {
            self.png.clear();
        }
        self.png.insert((n, scale), bytes.clone());
        Ok(bytes)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use paint_core::Color;
    use serde_json::Value;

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
        let mut restore = entry(
            "cli",
            "checkpoint.restore",
            serde_json::json!({"name": "cp"}),
        );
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
            entry(
                "cli",
                "layer.select",
                serde_json::json!({"name": "background"}),
            ),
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
        let mut op2 = entry(
            "batch",
            "fill",
            serde_json::json!({"x": 3, "y": 3, "color": "#0000ff"}),
        );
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
        let mut op2 = entry(
            "batch",
            "draw.pixel",
            serde_json::json!({"x": 9, "y": 9, "color": "#00ff00"}),
        );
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
            entry(
                "cli",
                "checkpoint.restore",
                serde_json::json!({"name": "missing"}),
            ),
            draw_pixel(0, 0, "#ff0000"),
            entry(
                "cli",
                "new",
                serde_json::json!({"width": 2, "height": 2, "force": true}),
            ),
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
        let mut entries = vec![entry(
            "cli",
            "new",
            serde_json::json!({"width": 8, "height": 8}),
        )];
        for i in 0..60u32 {
            entries.push(draw_pixel(i % 8, (i / 8) % 8, "#ff0000"));
        }
        let cache = cache_from(entries);
        assert!(
            cache.keyframes.len() >= 3,
            "keyframes: {}",
            cache.keyframes.len()
        );
        let p = cache.state_at(60).unwrap();
        assert_eq!(
            paint_core::render::composite(&p)[0],
            Color::rgba(255, 0, 0, 255)
        );
    }
}
