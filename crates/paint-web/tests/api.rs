//! APIの統合テスト。CLIのmutate意味論を模したフィクスチャで .paint とログを作り、
//! ルーター経由でタイムライン・画像・差分・統計を検証する。

use std::path::{Path, PathBuf};

use axum::body::Body;
use axum::http::{Request, StatusCode};
use http_body_util::BodyExt;
use paint_core::oplog::{self, LogEntry};
use paint_core::Project;
use paint_web::replay::ReplayCache;
use paint_web::{api, state::AppState};
use serde_json::{json, Value};
use tower::ServiceExt;

/// CLIの `mutate` ラッパーと同じ手順(スナップショット→操作→履歴→保存→ログ追記)を再現する。
struct Sim {
    file: PathBuf,
    project: Project,
}

impl Sim {
    fn create(dir: &Path, width: u32, height: u32) -> Sim {
        let file = dir.join("canvas.paint");
        let mut entry = LogEntry::new("cli", "new", json!({"width": width, "height": height}));
        let (project, data) = paint_ops::project::create(
            &file,
            serde_json::from_value(json!({"width": width, "height": height})).unwrap(),
        )
        .unwrap();
        entry.note_success(&data);
        oplog::append_best_effort(&file, &entry);
        Sim { file, project }
    }

    fn mutate(&mut self, command: &str, args: Value) {
        let before = self.project.take_snapshot();
        let mut warnings = Vec::new();
        let map = args.as_object().cloned().unwrap_or_default();
        let mut entry = LogEntry::new("cli", command, args);
        let data =
            paint_ops::batch::exec_op(&mut self.project, command, map, &mut warnings).unwrap();
        self.project.record_history(before);
        self.project.save(&self.file).unwrap();
        entry.note_success(&data);
        oplog::append_best_effort(&self.file, &entry);
    }

    fn no_history(&mut self, command: &str, args: Value, f: impl FnOnce(&mut Project)) {
        let mut entry = LogEntry::new("cli", command, args);
        f(&mut self.project);
        self.project.save(&self.file).unwrap();
        entry.note_success(&Value::Null);
        oplog::append_best_effort(&self.file, &entry);
    }

    fn batch(&mut self, ops: Vec<(&str, Value)>) {
        let batch_id = oplog::new_batch_id();
        let before = self.project.take_snapshot();
        let specs = ops
            .into_iter()
            .map(|(c, a)| paint_ops::batch::BatchOpSpec {
                command: c.to_string(),
                args: a.as_object().cloned().unwrap_or_default(),
            })
            .collect();
        let data = paint_ops::batch::run(&mut self.project, &self.file, specs, &batch_id).unwrap();
        self.project.record_history(before);
        self.project.save(&self.file).unwrap();
        let mut entry = LogEntry::new("cli", "batch", json!({"script": "test.json"}));
        entry.note_success(&data);
        oplog::append_best_effort(&self.file, &entry);
    }
}

/// 代表的な操作列のフィクスチャ。最終stepのindexを返す。
fn build_fixture(dir: &Path) -> (Sim, usize) {
    let mut sim = Sim::create(dir, 8, 8);
    sim.mutate("palette.add", json!({"name": "red", "color": "#ff0000"}));
    sim.mutate(
        "draw.rect",
        json!({"x": 1, "y": 1, "width": 4, "height": 4, "color": "red", "fill": true}),
    );
    sim.no_history("checkpoint.save", json!({"name": "cp"}), |p| {
        p.checkpoint_save("cp").unwrap()
    });
    sim.mutate("fill", json!({"x": 7, "y": 7, "color": "#0000ff"}));
    sim.batch(vec![
        ("draw.pixel", json!({"x": 0, "y": 7, "color": "#00ff00"})),
        ("layer.add", json!({"name": "top"})),
        ("draw.pixel", json!({"x": 7, "y": 0, "color": "#00ff00"})),
    ]);
    sim.no_history("undo", json!({"steps": 1}), |p| {
        p.undo(1).unwrap();
    });
    sim.no_history("checkpoint.restore", json!({"name": "cp"}), |p| {
        p.checkpoint_restore("cp").unwrap()
    });
    sim.mutate("draw.pixel", json!({"x": 6, "y": 6, "color": "#123456"}));
    // new 1 + mutate 4 + no_history 3 + batch(3内部+親) = 12エントリ
    (sim, 11)
}

async fn get(app: &axum::Router, uri: &str) -> (StatusCode, Vec<u8>) {
    let response = app
        .clone()
        .oneshot(Request::builder().uri(uri).body(Body::empty()).unwrap())
        .await
        .unwrap();
    let status = response.status();
    let body = response.into_body().collect().await.unwrap().to_bytes();
    (status, body.to_vec())
}

async fn get_json(app: &axum::Router, uri: &str) -> Value {
    let (status, body) = get(app, uri).await;
    assert_eq!(
        status,
        StatusCode::OK,
        "GET {uri}: {}",
        String::from_utf8_lossy(&body)
    );
    serde_json::from_slice(&body).unwrap()
}

fn decode_png(bytes: &[u8]) -> (u32, u32) {
    let decoder = png::Decoder::new(std::io::Cursor::new(bytes));
    let mut reader = decoder.read_info().unwrap();
    let mut buf = vec![0; reader.output_buffer_size()];
    let info = reader.next_frame(&mut buf).unwrap();
    (info.width, info.height)
}

#[tokio::test]
async fn api_end_to_end() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let (_sim, last) = build_fixture(&root);
    let app = api::router(AppState::shared(root));

    // フロントページ
    let (status, body) = get(&app, "/").await;
    assert_eq!(status, StatusCode::OK);
    assert!(String::from_utf8_lossy(&body).contains("dotwright-web"));

    // プロジェクト一覧
    let data = get_json(&app, "/api/projects").await;
    let projects = data["projects"].as_array().unwrap();
    assert_eq!(projects.len(), 1);
    let p = &projects[0];
    assert_eq!(p["name"], "canvas.paint");
    assert_eq!(p["width"], 8);
    assert_eq!(p["has_log"], true);
    let id = p["id"].as_str().unwrap().to_string();

    // タイムライン
    let data = get_json(&app, &format!("/api/projects/{id}/log")).await;
    let steps = data["steps"].as_array().unwrap();
    assert_eq!(steps.len(), 12);
    assert!(steps.iter().all(|s| s["replayable"] == true), "{steps:?}");
    assert_eq!(steps[0]["kind"], "new");
    assert_eq!(steps[5]["kind"], "batch-op");
    assert_eq!(steps[8]["kind"], "batch-parent");

    // ステップ画像(等倍)
    let (status, body) = get(
        &app,
        &format!("/api/projects/{id}/steps/{last}/image.png?scale=1"),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(decode_png(&body), (8, 8));

    // ステップ詳細(直前との差分付き)
    let data = get_json(&app, &format!("/api/projects/{id}/steps/{last}")).await;
    assert_eq!(data["canvas"]["width"], 8);
    assert_eq!(data["diff_from_prev"]["stats"]["changed_pixels"], 1);

    // 任意2ステップ間の差分: checkpoint保存(step3)→restore(step10)は同状態
    let data = get_json(&app, &format!("/api/projects/{id}/diff?from=3&to=10")).await;
    assert_eq!(data["stats"]["changed_pixels"], 0);
    // 初期状態(-1)との比較では変更がある
    let data = get_json(&app, &format!("/api/projects/{id}/diff?from=-1&to={last}")).await;
    assert!(data["stats"]["changed_pixels"].as_u64().unwrap() > 0);

    // 差分画像
    let (status, body) = get(
        &app,
        &format!("/api/projects/{id}/diff/image.png?from=0&to={last}&scale=2"),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(decode_png(&body), (16, 16));

    // 統計
    let data = get_json(&app, &format!("/api/projects/{id}/analysis")).await;
    assert_eq!(data["total_entries"], 12);
    assert!(data["commands"].as_array().unwrap().len() > 3);

    // 範囲外・不正id
    let (status, _) = get(&app, &format!("/api/projects/{id}/steps/999/image.png")).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    let (status, _) = get(&app, "/api/projects/bm90LWZvdW5k/log").await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

/// リプレイの忠実性: ログから再構成した最終状態が保存済み .paint と一致する。
#[test]
fn replay_matches_saved_project() {
    let dir = tempfile::tempdir().unwrap();
    let (mut sim, last) = build_fixture(dir.path());
    // 空間の座標での描画は、その時点で登録されていたパースで再現する
    let wall = json!({"space": "0,0,0 0,6,0 0,6,8 0,0,8", "color": "#654321", "fill": true});
    for vp in [6, 2] {
        let set = json!({"horizon": 2, "vp": vp, "origin": "1,7"});
        let args = serde_json::from_value(set.clone()).unwrap();
        sim.no_history("perspective.set", set, |p| {
            paint_ops::perspective::set(p, args).unwrap();
        });
        sim.mutate("draw.polygon", wall.clone());
    }
    // 配置は、その時点で登録されていた定義で再現する
    for color in ["#abcdef", "#fedcba"] {
        let def = json!({"name": "dot", "width": 2, "height": 2, "params": {"c": "#000000"},
            "operations": [{"command": "draw.pixel", "args": {"x": 1, "y": 0, "color": "{c}"}},
                           {"command": "draw.pixel", "args": {"x": 0, "y": 0, "color": color}}]});
        let args = serde_json::from_value(def.clone()).unwrap();
        sim.no_history("define", def, |p| {
            paint_ops::definition::define(p, args).unwrap();
        });
        sim.mutate(
            "place",
            json!({"name": "dot", "x": 6, "y": 0, "params": {"c": "#111111"}}),
        );
    }
    // 深度付きレイヤーは、隠れた描画・リセット・深度の取り外しまで再現する
    let dot = |depth: i32, color: &str| json!({"x": 2, "y": 2, "color": color, "depth": depth});
    sim.mutate("layer.add", json!({"name": "scene", "depth_buffer": true}));
    sim.mutate("draw.pixel", dot(5, "#112233"));
    sim.mutate("draw.pixel", dot(1, "#ffffff"));
    sim.mutate("layer.depth_reset", json!({"name": "scene"}));
    sim.mutate("draw.pixel", dot(1, "#445566"));
    sim.mutate("layer.depth_remove", json!({"name": "scene"}));
    // 共有レイヤーは、フレームをまたぐ変更・共有の解除・undo まで再現する
    sim.mutate("layer.add", json!({"name": "sky", "shared": true}));
    sim.mutate("frame.add", json!({}));
    sim.mutate("draw.pixel", json!({"x": 1, "y": 2, "color": "#13579b"}));
    sim.mutate("layer.unshare", json!({"name": "sky"}));
    sim.mutate("layer.share", json!({"name": "sky"}));
    // ガイドはログに残らないが、ガイド側のランドマークを含む batch も再生を止めない
    let reference = dir.path().join("ref.png");
    paint_core::render::export_png(&sim.project, &reference, None).unwrap();
    let args = serde_json::from_value(json!({"input": reference})).unwrap();
    paint_ops::guide::set(&mut sim.project, args).unwrap();
    sim.batch(vec![
        (
            "landmark.add",
            json!({"name": "top", "x": 1, "y": 1, "on": "guide"}),
        ),
        ("draw.pixel", json!({"x": 3, "y": 3, "color": "#778899"})),
    ]);
    let last = last + 22;
    let mut cache = ReplayCache::empty();
    cache.refresh(&oplog::log_path(&sim.file)).unwrap();
    let replayed = cache.state_at(last).unwrap();
    let saved = Project::load(&sim.file).unwrap();
    assert_eq!(replayed.frames, saved.frames);
    assert_eq!(replayed.palette, saved.palette);
    assert_eq!(replayed.active_frame, saved.active_frame);
    // 履歴スタックの深さも一致する(undoのリプレイ忠実性)
    assert_eq!(replayed.history.undo.len(), saved.history.undo.len());
    assert_eq!(replayed.history.redo.len(), saved.history.redo.len());
}

/// シードの無い旧形式ログ: 全ステップがリプレイ不能でも一覧・統計は返る。
#[tokio::test]
async fn legacy_log_without_seed_degrades_gracefully() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let file = root.join("old.paint");
    let mut p = Project::new(4, 4, None).unwrap();
    p.save(&file).unwrap();
    // 起点(new/seed)を含まないログ
    let log_path = oplog::log_path(&file);
    for i in 0..3 {
        let e = LogEntry::new(
            "cli",
            "draw.pixel",
            json!({"x": i, "y": 0, "color": "#ff0000"}),
        );
        oplog::append(&log_path, &e).unwrap();
    }
    let app = api::router(AppState::shared(root));
    let data = get_json(&app, "/api/projects").await;
    let id = data["projects"][0]["id"].as_str().unwrap().to_string();

    let data = get_json(&app, &format!("/api/projects/{id}/log")).await;
    let steps = data["steps"].as_array().unwrap();
    assert_eq!(steps.len(), 3);
    assert!(steps.iter().all(|s| s["replayable"] == false));

    let (status, _) = get(&app, &format!("/api/projects/{id}/steps/0/image.png")).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);

    let data = get_json(&app, &format!("/api/projects/{id}/analysis")).await;
    assert_eq!(data["total_entries"], 3);
}
