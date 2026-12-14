//! 出力を減らすオプション(--summary / analyze --fields / info --no-palette)の E2E(issue #2)。
//! 実装前に洗い出した失敗モード:
//! --summary: 効かなかった操作(changed_pixels: 0)や警告が要約で消える、index がずれる、失敗が成功に見える、
//!   batch --create の作成情報が消える、要約がログ・保存内容まで変えてしまう、batch 以外の応答を壊す。
//! 既定の出力: オプション無しで形式が変わる(後方互換の破れ)。
//! analyze --fields: 未知の名前を黙って無視する、カンマ区切りを解釈しない。
//! info --no-palette: パレット件数まで失われる。

mod common;

use std::path::{Path, PathBuf};

use common::*;
use serde_json::{json, Value};
use tempfile::TempDir;

fn canvas(dir: &TempDir) -> PathBuf {
    let file = dir.path().join("c.paint");
    ok(&file, &["new", "--width", "16", "--height", "16"]);
    file
}

fn script(dir: &TempDir, ops: Value) -> PathBuf {
    let path = dir.path().join("ops.json");
    std::fs::write(&path, ops.to_string()).unwrap();
    path
}

fn s(p: &Path) -> &str {
    p.to_str().unwrap()
}

fn px(x: u32, color: &str) -> Value {
    json!({ "command": "draw.pixel", "args": { "x": x, "y": 0, "color": color } })
}

#[test]
fn batch_summary_reports_no_effect_and_warnings_by_index() {
    let dir = TempDir::new().unwrap();
    let f = canvas(&dir);
    ok(
        &f,
        &["palette", "add", "--name", "red", "--color", "#ff0000"],
    );
    ok(&f, &["palette", "mode", "--set", "limited"]);
    let ops = script(
        &dir,
        json!([
            px(0, "red"),
            px(0, "red"),       // 1: 同じ色の上書き → 効かない
            px(1, "#123456"),   // 2: パレット外 → 警告
            px(1, "#123456"),   // 3: 効かない + 警告
            { "command": "layer.add", "args": { "name": "top" } }, // changed_pixels を持たない操作は対象外
        ]),
    );
    let (success, out) = paint(&f, &["--summary", "batch", s(&ops)]);
    assert!(success, "{out}");
    let d = &out["data"];
    assert_eq!(d["operations_applied"], 5);
    assert!(d["batch_id"].is_string());
    assert!(d.get("results").is_none());
    assert_eq!(
        d["no_effect"],
        json!([{ "index": 1, "command": "draw.pixel" }, { "index": 3, "command": "draw.pixel" }])
    );
    let warned: Vec<u64> = d["warnings"]
        .as_array()
        .unwrap()
        .iter()
        .map(|w| w["index"].as_u64().unwrap())
        .collect();
    assert_eq!(warned, [2, 3]);
    assert!(d["warnings"][0]["warnings"][0]
        .as_str()
        .unwrap()
        .contains("#123456"));
    // 要約しても操作は適用・保存され、undo は1回で全部戻る
    assert_eq!(grid(&f).at(1, 0), rgba("#123456"));
    ok(&f, &["undo"]);
    assert_eq!(grid(&f).count_opaque(), 0);

    // 操作ログは要約前の結果で記録される(batch 外側のエントリも残る)
    let log = std::fs::read_to_string(dir.path().join("c.paint.log.jsonl")).unwrap();
    let batch_entries = log
        .lines()
        .filter(|l| l.contains(r#""command":"draw.pixel""#))
        .count();
    assert_eq!(batch_entries, 4);

    // 既定の出力は従来どおり results を全件返す
    let d = ok(&f, &["batch", s(&ops)]);
    assert_eq!(d["results"].as_array().unwrap().len(), 5);
    assert!(d.get("no_effect").is_none());
}

#[test]
fn batch_summary_keeps_failures_and_create_info() {
    let dir = TempDir::new().unwrap();
    let f = canvas(&dir);
    let bad = script(&dir, json!([px(0, "#ff0000"), px(99, "#ff0000")]));
    let (success, out) = paint(&f, &["--summary", "batch", s(&bad)]);
    assert!(!success);
    assert_eq!(out["error"]["code"], "OUT_OF_BOUNDS");
    assert!(
        out["error"]["message"]
            .as_str()
            .unwrap()
            .contains("operation 1"),
        "{out}"
    );
    assert_eq!(grid(&f).count_opaque(), 0);

    let created = dir.path().join("new.paint");
    let good = script(&dir, json!([px(0, "#ff0000")]));
    let (success, out) = paint(
        &created,
        &[
            "batch",
            s(&good),
            "--create",
            "--width",
            "8",
            "--height",
            "8",
            "--summary",
        ],
    );
    assert!(success, "{out}");
    assert_eq!(out["data"]["created"], true);
    assert_eq!(out["data"]["width"], 8);
    assert_eq!(out["data"]["no_effect"], json!([]));
}

#[test]
fn large_batch_summary_is_small() {
    let dir = TempDir::new().unwrap();
    let f = canvas(&dir);
    // 実使用(146 操作の自画像)と同じく、ほとんどの操作が効く batch
    let ops: Vec<Value> = (0..150)
        .map(|i| json!({ "command": "draw.pixel", "args": { "x": i % 16, "y": i / 16, "color": "#ff0000" } }))
        .collect();
    let ops = script(&dir, json!(ops));
    let (_, full) = paint(&f, &["batch", s(&ops)]);
    ok(&f, &["undo"]);
    let (_, summary) = paint(&f, &["--summary", "batch", s(&ops)]);
    let (full, summary) = (full.to_string().len(), summary.to_string().len());
    assert!(
        summary < 300,
        "summary {summary} bytes vs full {full} bytes"
    );
    assert!(full > 10_000, "full {full} bytes");
}

#[test]
fn info_can_omit_palette() {
    let dir = TempDir::new().unwrap();
    let f = canvas(&dir);
    ok(
        &f,
        &["palette", "add", "--name", "red", "--color", "#ff0000"],
    );
    let full = ok(&f, &["info"]);
    assert_eq!(full["palette"].as_array().unwrap().len(), 1);
    assert_eq!(full["palette_size"], 1);
    for args in [&["info", "--no-palette"][..], &["--summary", "info"][..]] {
        let d = ok(&f, args);
        assert!(d.get("palette").is_none(), "{args:?}");
        assert_eq!(d["palette_size"], 1);
        assert_eq!(d["layers"], full["layers"]);
    }
}

#[test]
fn analyze_fields_selects_keys() {
    let dir = TempDir::new().unwrap();
    let f = canvas(&dir);
    ok(
        &f,
        &[
            "draw", "rect", "--x", "2", "--y", "3", "--width", "4", "--height", "5", "--color",
            "#ff0000", "--fill",
        ],
    );
    let full = ok(&f, &["analyze"]);
    let d = ok(
        &f,
        &["analyze", "--fields", "non_transparent_bbox,symmetry"],
    );
    let keys: Vec<&String> = d.as_object().unwrap().keys().collect();
    assert_eq!(keys.len(), 2, "{d}");
    assert_eq!(d["non_transparent_bbox"], full["non_transparent_bbox"]);
    assert_eq!(d["symmetry"], full["symmetry"]);
    // --fields は繰り返しても指定できる
    let d = ok(
        &f,
        &[
            "analyze",
            "--fields",
            "symmetry",
            "--fields",
            "non_transparent_bbox",
        ],
    );
    assert_eq!(d.as_object().unwrap().len(), 2);

    let (success, out) = paint(&f, &["analyze", "--fields", "bbox,symmetry"]);
    assert!(!success);
    assert_eq!(out["error"]["code"], "INVALID_ARGUMENT");
    let message = out["error"]["message"].as_str().unwrap();
    assert!(
        message.contains("bbox") && message.contains("non_transparent_bbox"),
        "{message}"
    );
}
