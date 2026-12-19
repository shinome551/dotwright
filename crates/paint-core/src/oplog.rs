//! 操作ログ(JSONL)。全コマンド・全MCPツール呼び出しを `<project>.log.jsonl` へ
//! 追記し、高レベルAPI抽出(spec §12.2)の分析材料にする。
//!
//! * 1行 = 1操作(`LogEntry`)。観察系・失敗した操作も記録する。
//! * batch はスクリプト全体のエントリに加えて内部の各操作を `source: "batch"` +
//!   共通の `batch_id` で記録する。batch が途中失敗した場合、成功として記録済みの
//!   先行操作はロールバックされている(同じ batch_id の親エントリの ok で判別する)。
//! * ログ書き込みの失敗は操作自体を失敗させない(`append_best_effort`)。

use std::collections::HashMap;
use std::io::Write;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::error::{PaintError, Result};
use crate::project::{pixel_codec, Project};

/// シードエントリのコマンド名。リプレイの起点となる全状態スナップショットを持つ。
pub const SEED_COMMAND: &str = "log.seed";

/// `LogEntry::source` の値: 呼び出し経路。
pub const SOURCE_CLI: &str = "cli";
pub const SOURCE_MCP: &str = "mcp";
/// batch スクリプト内の個別操作。
pub const SOURCE_BATCH: &str = "batch";

/// 操作1件分のログエントリ。JSONLの1行に対応する。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LogEntry {
    /// RFC3339 UTC(ミリ秒精度)
    pub ts: String,
    /// 呼び出し経路(`SOURCE_CLI` / `SOURCE_MCP` / `SOURCE_BATCH`)
    pub source: String,
    /// CLI形式のコマンド名(例: draw.pixel)。MCPツール名もこの形式へ正規化する。
    pub command: String,
    #[serde(default, skip_serializing_if = "Value::is_null")]
    pub args: Value,
    pub ok: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error_code: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub changed_pixels: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub batch_id: Option<String>,
    /// プロセス単位のセッションID。リプレイ・可視化時のグルーピング用
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_id: Option<String>,
    /// `log.seed` のみ: deflate+base64 圧縮した Project 全体のJSON
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub state: Option<String>,
}

impl LogEntry {
    pub fn new(source: &str, command: impl Into<String>, args: Value) -> Self {
        LogEntry {
            ts: now_rfc3339(),
            source: source.into(),
            command: command.into(),
            args,
            ok: true,
            error_code: None,
            error: None,
            changed_pixels: None,
            batch_id: None,
            session_id: Some(session_id().to_string()),
            state: None,
        }
    }

    /// 成功応答の `data` から分析に使うフィールドを取り込む。
    pub fn note_success(&mut self, data: &Value) {
        self.ok = true;
        self.changed_pixels = data.get("changed_pixels").and_then(Value::as_u64);
        if let Some(id) = data.get("batch_id").and_then(Value::as_str) {
            self.batch_id = Some(id.to_string());
        }
    }

    pub fn note_failure(&mut self, code: impl Into<String>, message: impl Into<String>) {
        self.ok = false;
        self.error_code = Some(code.into());
        self.error = Some(message.into());
    }
}

fn now_rfc3339() -> String {
    chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true)
}

/// 操作ログを無効化する環境変数。空・`0`・`false` 以外の値で無効になる。
pub const NO_LOG_ENV: &str = "PAINT_NO_LOG";

static DISABLED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// このプロセスでの自動ログ記録を止める(CLI / MCP の `--no-log`)。
pub fn disable() {
    DISABLED.store(true, std::sync::atomic::Ordering::Relaxed);
}

/// 自動ログ記録(操作の追記・シード)が有効か。`--no-log` か `PAINT_NO_LOG` で無効。
/// 明示的な `log seed` と、旧ログの退避(作り直し時・無効中の変更系操作時)はこの設定に関係なく行う。
pub fn enabled() -> bool {
    if DISABLED.load(std::sync::atomic::Ordering::Relaxed) {
        return false;
    }
    !std::env::var(NO_LOG_ENV)
        .is_ok_and(|v| !matches!(v.trim().to_ascii_lowercase().as_str(), "" | "0" | "false"))
}

/// プロジェクトファイルに対応するログファイルのパス(`canvas.paint` → `canvas.paint.log.jsonl`)。
pub fn log_path(project_file: &Path) -> PathBuf {
    let mut name = project_file
        .file_name()
        .map_or_else(Default::default, |n| n.to_os_string());
    name.push(".log.jsonl");
    project_file.with_file_name(name)
}

/// プロジェクトを作り直す前に既存ログを `<log>.1` へ退避する(既存の `.1` は上書き)。
/// 新しいログが前のプロジェクトの操作列に追記されてリプレイが混線するのを防ぐ。失敗は警告のみ。
pub fn rotate_best_effort(project_file: &Path) {
    let path = log_path(project_file);
    if !path.exists() {
        return;
    }
    let mut backup = path.clone().into_os_string();
    backup.push(".1");
    if let Err(e) = std::fs::rename(&path, &backup) {
        eprintln!(
            "warning: cannot rotate operation log {}: {e}",
            path.display()
        );
    }
}

/// batch内の操作をまとめる識別子。時刻ナノ秒+プロセスIDで実用上一意。
pub fn new_batch_id() -> String {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    format!("{nanos:x}-{:x}", std::process::id())
}

/// プロセス単位のセッションID。CLIは1回の起動、MCPはサーバの生存期間が1セッション。
fn session_id() -> &'static str {
    static ID: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    ID.get_or_init(new_batch_id)
}

/// 現在のProject全体(履歴・checkpoint込み)を圧縮して `log.seed` エントリを作る。
/// リプレイはこのエントリを起点に後続の操作を再実行する。
pub fn seed_entry(source: &str, project: &Project) -> Result<LogEntry> {
    // ガイドは絵の状態に影響しない(リプレイでも使わない)ので、ログを太らせないよう外す
    let mut stripped = project.clone();
    stripped.guide = None;
    let json = serde_json::to_vec(&stripped)
        .map_err(|e| PaintError::invalid_format(format!("cannot serialize project: {e}")))?;
    let mut entry = LogEntry::new(source, SEED_COMMAND, Value::Null);
    entry.state = Some(pixel_codec::compress_b64(&json));
    Ok(entry)
}

/// `log.seed` エントリから Project を復元する。
pub fn decode_seed(entry: &LogEntry) -> Result<Project> {
    let state = entry
        .state
        .as_deref()
        .ok_or_else(|| PaintError::invalid_format("log.seed entry has no state field"))?;
    let raw = pixel_codec::decompress_b64(state)
        .map_err(|e| PaintError::invalid_format(format!("invalid seed state: {e}")))?;
    serde_json::from_slice(&raw)
        .map_err(|e| PaintError::invalid_format(format!("invalid seed project: {e}")))
}

/// ログファイルが未作成の場合のみシードを書き込む。既存 `.paint` への初回操作で
/// リプレイ起点を確保する(`new` から始まるログはシード不要)。失敗は警告のみ。
/// 変更系操作の前に呼ぶ。ログ無効時は既存ログを `.1` へ退避する: 記録されない変更の後で
/// 古いログが実状態の履歴として再生されるのを防ぎ、再開時は新しいシードから始める。
pub fn ensure_seed_best_effort(project_file: &Path, source: &str, project: &Project) {
    let path = log_path(project_file);
    if !enabled() {
        rotate_best_effort(project_file);
        return;
    }
    if path.exists() {
        return;
    }
    match seed_entry(source, project) {
        Ok(entry) => {
            if let Err(e) = append(&path, &entry) {
                eprintln!("warning: cannot write seed to {}: {e}", path.display());
            }
        }
        Err(e) => eprintln!("warning: cannot build log seed: {e}"),
    }
}

/// エントリを1行追記する。ファイルが無ければ作成する。
pub fn append(path: &Path, entry: &LogEntry) -> std::io::Result<()> {
    let mut line = serde_json::to_string(entry)?;
    line.push('\n');
    let mut file = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)?;
    file.write_all(line.as_bytes())
}

/// ログ書き込みは操作の成否に影響させない。失敗はstderrへの警告のみ。
pub fn append_best_effort(project_file: &Path, entry: &LogEntry) {
    if !enabled() {
        return;
    }
    let path = log_path(project_file);
    if let Err(e) = append(&path, entry) {
        eprintln!(
            "warning: cannot write operation log {}: {e}",
            path.display()
        );
    }
}

/// 読み込んだログ。壊れた行は捨てて件数だけ報告する。
#[derive(Debug)]
pub struct LogFile {
    pub entries: Vec<LogEntry>,
    pub skipped_lines: u64,
}

pub fn read_entries(path: &Path) -> Result<LogFile> {
    if !path.exists() {
        return Err(PaintError::FileNotFound {
            path: path.display().to_string(),
        });
    }
    let text = std::fs::read_to_string(path)?;
    let mut entries = Vec::new();
    let mut skipped_lines = 0;
    for line in text.lines() {
        if line.trim().is_empty() {
            continue;
        }
        match serde_json::from_str::<LogEntry>(line) {
            Ok(entry) => entries.push(entry),
            Err(_) => skipped_lines += 1,
        }
    }
    Ok(LogFile {
        entries,
        skipped_lines,
    })
}

/// `log analyze` のオプション。
pub struct AnalyzeOptions {
    /// 集計するシーケンス(連続コマンド列)の最大長。2以上。
    pub max_length: usize,
    /// 報告するシーケンスの上位件数。
    pub top: usize,
    /// 報告するシーケンスの最小出現回数。
    pub min_count: u64,
}

impl Default for AnalyzeOptions {
    fn default() -> Self {
        AnalyzeOptions {
            max_length: 4,
            top: 10,
            min_count: 2,
        }
    }
}

#[derive(Debug, Serialize)]
pub struct CommandStat {
    pub command: String,
    pub count: u64,
    pub errors: u64,
    /// 変更系コマンドの合計変更ピクセル数(観察系は null)
    #[serde(skip_serializing_if = "Option::is_none")]
    pub changed_pixels: Option<u64>,
}

#[derive(Debug, Serialize)]
pub struct SequenceStat {
    pub commands: Vec<String>,
    pub count: u64,
}

#[derive(Debug, Serialize)]
pub struct LogAnalysis {
    pub total_entries: u64,
    pub error_entries: u64,
    /// source(cli / mcp / batch)ごとの件数
    pub sources: std::collections::BTreeMap<String, u64>,
    /// コマンド別の頻度(出現数降順)
    pub commands: Vec<CommandStat>,
    /// 頻出する連続コマンド列(高レベルAPI候補)。出現数降順・同数なら長い順
    pub sequences: Vec<SequenceStat>,
}

/// 頻度と頻出n-gramを集計する。シーケンスはログの記録順を1本の列として数える。
pub fn analyze_log(entries: &[LogEntry], opts: &AnalyzeOptions) -> Result<LogAnalysis> {
    if opts.max_length < 2 {
        return Err(PaintError::invalid_argument("max_length must be >= 2"));
    }

    // log.seed はリプレイ用のメタエントリであり操作ではないため統計から除外する
    let entries: Vec<&LogEntry> = entries
        .iter()
        .filter(|e| e.command != SEED_COMMAND)
        .collect();

    let mut sources = std::collections::BTreeMap::new();
    let mut per_command: HashMap<&str, CommandStat> = HashMap::new();
    for entry in &entries {
        *sources.entry(entry.source.clone()).or_insert(0) += 1;
        let stat = per_command
            .entry(entry.command.as_str())
            .or_insert_with(|| CommandStat {
                command: entry.command.clone(),
                count: 0,
                errors: 0,
                changed_pixels: None,
            });
        stat.count += 1;
        if !entry.ok {
            stat.errors += 1;
        }
        if let Some(px) = entry.changed_pixels {
            *stat.changed_pixels.get_or_insert(0) += px;
        }
    }
    let mut commands: Vec<CommandStat> = per_command.into_values().collect();
    commands.sort_by(|a, b| b.count.cmp(&a.count).then(a.command.cmp(&b.command)));

    let names: Vec<&str> = entries.iter().map(|e| e.command.as_str()).collect();
    let mut counts: HashMap<Vec<&str>, u64> = HashMap::new();
    for n in 2..=opts.max_length {
        for window in names.windows(n) {
            *counts.entry(window.to_vec()).or_insert(0) += 1;
        }
    }
    let mut frequent: Vec<(Vec<&str>, u64)> = counts
        .into_iter()
        .filter(|(_, count)| *count >= opts.min_count)
        .collect();
    // closed pattern のみ残す: 同じ出現回数でより長い列に含まれる部分列は冗長なので落とす
    frequent.sort_by(|a, b| {
        b.1.cmp(&a.1)
            .then(b.0.len().cmp(&a.0.len()))
            .then(a.0.cmp(&b.0))
    });
    let mut sequences: Vec<SequenceStat> = Vec::new();
    for (commands, count) in &frequent {
        let subsumed = frequent.iter().any(|(longer, c)| {
            c == count
                && longer.len() > commands.len()
                && longer
                    .windows(commands.len())
                    .any(|w| w == commands.as_slice())
        });
        if !subsumed {
            sequences.push(SequenceStat {
                commands: commands.iter().map(|s| s.to_string()).collect(),
                count: *count,
            });
        }
        if sequences.len() >= opts.top {
            break;
        }
    }

    Ok(LogAnalysis {
        total_entries: entries.len() as u64,
        error_entries: entries.iter().filter(|e| !e.ok).count() as u64,
        sources,
        commands,
        sequences,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn entry(command: &str) -> LogEntry {
        LogEntry::new("cli", command, json!({}))
    }

    #[test]
    fn log_path_appends_suffix() {
        let path = log_path(Path::new("./work/canvas.paint"));
        assert_eq!(path, Path::new("./work/canvas.paint.log.jsonl"));
    }

    #[test]
    fn entry_roundtrip_and_optional_fields_omitted() {
        let mut e = entry("draw.rect");
        e.note_success(&json!({ "changed_pixels": 12, "layer": "background" }));
        let line = serde_json::to_string(&e).unwrap();
        assert!(!line.contains("error_code"));
        assert!(!line.contains("batch_id"));
        let back: LogEntry = serde_json::from_str(&line).unwrap();
        assert_eq!(back.command, "draw.rect");
        assert_eq!(back.changed_pixels, Some(12));
        assert!(back.ok);
    }

    #[test]
    fn note_failure_records_code_and_message() {
        let mut e = entry("fill");
        e.note_failure("OUT_OF_BOUNDS", "point (99, 99) is outside");
        assert!(!e.ok);
        let line = serde_json::to_string(&e).unwrap();
        let back: LogEntry = serde_json::from_str(&line).unwrap();
        assert_eq!(back.error_code.as_deref(), Some("OUT_OF_BOUNDS"));
    }

    #[test]
    fn append_and_read_skips_broken_lines() {
        let dir = tempfile::tempdir().unwrap();
        let project = dir.path().join("canvas.paint");
        let path = log_path(&project);
        append(&path, &entry("new")).unwrap();
        append(&path, &entry("draw.pixel")).unwrap();
        std::fs::OpenOptions::new()
            .append(true)
            .open(&path)
            .unwrap()
            .write_all(b"{broken json\n")
            .unwrap();
        append(&path, &entry("preview")).unwrap();

        let log = read_entries(&path).unwrap();
        assert_eq!(log.entries.len(), 3);
        assert_eq!(log.skipped_lines, 1);
        assert_eq!(log.entries[2].command, "preview");
    }

    #[test]
    fn read_missing_file_is_file_not_found() {
        let e = read_entries(Path::new("./no-such.log.jsonl")).unwrap_err();
        assert_eq!(e.code(), "FILE_NOT_FOUND");
    }

    #[test]
    fn analyze_counts_commands_and_errors() {
        let mut entries: Vec<LogEntry> = ["draw.pixel", "draw.pixel", "preview"]
            .iter()
            .map(|c| entry(c))
            .collect();
        entries[1].note_failure("OUT_OF_BOUNDS", "x");
        let result = analyze_log(&entries, &AnalyzeOptions::default()).unwrap();
        assert_eq!(result.total_entries, 3);
        assert_eq!(result.error_entries, 1);
        assert_eq!(result.commands[0].command, "draw.pixel");
        assert_eq!(result.commands[0].count, 2);
        assert_eq!(result.commands[0].errors, 1);
        assert_eq!(result.sources.get("cli"), Some(&3));
    }

    #[test]
    fn analyze_finds_frequent_sequences_and_drops_subsumed() {
        // (draw.rect → fill → preview) を3回繰り返す
        let mut entries = Vec::new();
        for _ in 0..3 {
            entries.push(entry("draw.rect"));
            entries.push(entry("fill"));
            entries.push(entry("preview"));
        }
        let result = analyze_log(&entries, &AnalyzeOptions::default()).unwrap();
        let top = &result.sequences[0];
        assert_eq!(top.commands, vec!["draw.rect", "fill", "preview"]);
        assert_eq!(top.count, 3);
        // 同回数(3回)の部分列 (draw.rect → fill) は closed でないため出ない
        assert!(!result
            .sequences
            .iter()
            .any(|s| s.commands == vec!["draw.rect", "fill"]));
    }

    #[test]
    fn analyze_rejects_short_max_length() {
        let e = analyze_log(
            &[],
            &AnalyzeOptions {
                max_length: 1,
                ..Default::default()
            },
        );
        assert_eq!(e.unwrap_err().code(), "INVALID_ARGUMENT");
    }

    #[test]
    fn old_format_line_without_session_id_parses() {
        // v1形式(session_id / state なし)の行が読めること
        let line = r#"{"ts":"2026-01-01T00:00:00.000Z","source":"cli","command":"draw.pixel","args":{"x":1},"ok":true}"#;
        let back: LogEntry = serde_json::from_str(line).unwrap();
        assert_eq!(back.command, "draw.pixel");
        assert!(back.session_id.is_none());
        assert!(back.state.is_none());
    }

    #[test]
    fn entries_share_process_session_id() {
        let a = entry("draw.pixel");
        let b = entry("fill");
        assert!(a.session_id.is_some());
        assert_eq!(a.session_id, b.session_id);
    }

    #[test]
    fn seed_roundtrip_restores_project() {
        let mut p = Project::new(4, 3, None).unwrap();
        p.checkpoint_save("cp").unwrap();
        let seed = seed_entry("cli", &p).unwrap();
        assert_eq!(seed.command, SEED_COMMAND);
        // JSONL 1行として往復できること
        let line = serde_json::to_string(&seed).unwrap();
        let back: LogEntry = serde_json::from_str(&line).unwrap();
        let restored = decode_seed(&back).unwrap();
        assert_eq!(restored.width, 4);
        assert_eq!(restored.height, 3);
        assert!(restored.history.checkpoints.contains_key("cp"));
    }

    #[test]
    fn ensure_seed_writes_only_when_log_missing() {
        let dir = tempfile::tempdir().unwrap();
        let project_file = dir.path().join("canvas.paint");
        let p = Project::new(2, 2, None).unwrap();
        ensure_seed_best_effort(&project_file, "cli", &p);
        ensure_seed_best_effort(&project_file, "cli", &p);
        let log = read_entries(&log_path(&project_file)).unwrap();
        assert_eq!(log.entries.len(), 1);
        assert_eq!(log.entries[0].command, SEED_COMMAND);
    }

    #[test]
    fn analyze_excludes_seed_entries() {
        let p = Project::new(2, 2, None).unwrap();
        let entries = vec![seed_entry("cli", &p).unwrap(), entry("draw.pixel")];
        let result = analyze_log(&entries, &AnalyzeOptions::default()).unwrap();
        assert_eq!(result.total_entries, 1);
        assert!(!result.commands.iter().any(|c| c.command == SEED_COMMAND));
    }

    #[test]
    fn changed_pixels_totals_only_for_mutating_commands() {
        let mut a = entry("draw.rect");
        a.note_success(&json!({ "changed_pixels": 10 }));
        let mut b = entry("draw.rect");
        b.note_success(&json!({ "changed_pixels": 5 }));
        let c = entry("analyze");
        let result = analyze_log(&[a, b, c], &AnalyzeOptions::default()).unwrap();
        let draw = result
            .commands
            .iter()
            .find(|s| s.command == "draw.rect")
            .unwrap();
        assert_eq!(draw.changed_pixels, Some(15));
        let analyze = result
            .commands
            .iter()
            .find(|s| s.command == "analyze")
            .unwrap();
        assert_eq!(analyze.changed_pixels, None);
    }
}
