//! 配布用の .paint の書き出し compact(issue #32)の E2E。
//! 実装前に洗い出した失敗モード:
//! 書き出しで見えている絵・フレーム数・表示時間が変わる、不透明度が統合で二重に掛かる、
//! 履歴やガイドが残っていて小さくならない、元ファイルが書き換わる、元ファイル自身や別の作品を黙って上書きする、
//! 上書き先に古い操作ログが残ってリプレイと食い違う、指定していない編集情報まで落ちる、
//! パレットだけ消えて制限モードが残り何も描けなくなる、アクティブレイヤーが消えて開けないファイルになる、
//! 見えるレイヤーの無いフレームが壊れる、非表示の下描きが気づかれずに相手へ渡る。

mod common;

use common::*;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use tempfile::TempDir;

fn s(p: &Path) -> &str {
    p.to_str().unwrap()
}

fn read_json(p: &Path) -> Value {
    serde_json::from_slice(&std::fs::read(p).unwrap()).unwrap()
}

/// 全フレームの見えている絵と表示時間(APNG とスプライトシートのバイト列で比べる)。
fn rendered(file: &Path) -> (Vec<u8>, Vec<u8>) {
    let (anim, sheet) = (file.with_extension("a.png"), file.with_extension("s.png"));
    ok(file, &["animate", "export", "--output", s(&anim)]);
    ok(file, &["sheet", "export", "--output", s(&sheet)]);
    (std::fs::read(anim).unwrap(), std::fs::read(sheet).unwrap())
}

/// 編集情報をひととおり持つ2フレームの作品。2フレーム目は見えるレイヤーが無い。
fn artwork(dir: &TempDir) -> PathBuf {
    let f = dir.path().join("art.paint");
    let reference = dir.path().join("ref.png");
    let run = |args: &[&str]| ok(&f, args);
    run(&[
        "new",
        "--width",
        "16",
        "--height",
        "16",
        "--background",
        "#203040",
    ]);
    run(&["export", "--output", s(&reference)]);
    run(&["palette", "add", "--name", "skin", "--color", "#e0a080"]);
    run(&["palette", "mode", "--set", "locked"]);
    run(&[
        "region", "define", "--name", "head", "--x", "1", "--y", "1", "--width", "4", "--height",
        "4",
    ]);
    run(&["landmark", "add", "--name", "top", "--x", "3", "--y", "2"]);
    run(&[
        "perspective",
        "set",
        "--horizon",
        "4",
        "--vp",
        "8",
        "--origin",
        "8,15",
    ]);
    run(&["guide", "set", "--input", s(&reference)]);
    let def = dir.path().join("dot.json");
    let dot = json!({ "name": "dot", "width": 2, "height": 2, "operations": [
        { "command": "draw.pixel", "args": { "x": 0, "y": 0, "color": "skin" } } ] });
    std::fs::write(&def, dot.to_string()).unwrap();
    run(&["define", "--input", s(&def)]);

    run(&["layer", "add", "--name", "scene", "--depth-buffer"]);
    run(&[
        "draw", "rect", "--x", "2", "--y", "2", "--width", "9", "--height", "9", "--fill",
        "--color", "skin", "--depth", "3",
    ]);
    run(&["layer", "opacity", "--name", "scene", "--opacity", "140"]);
    run(&["layer", "describe", "--name", "scene", "--tag", "body"]);
    run(&["layer", "add", "--name", "sketch"]);
    run(&[
        "draw", "line", "--x1", "0", "--y1", "0", "--x2", "15", "--y2", "9", "--color", "skin",
    ]);
    run(&["layer", "hide", "--name", "sketch"]);
    run(&["checkpoint", "save", "--name", "cp"]);
    run(&["frame", "add"]);
    run(&["frame", "duration", "--ms", "250"]);
    for name in ["background", "scene"] {
        run(&["layer", "hide", "--name", name]);
    }
    run(&["frame", "select", "--index", "0"]);
    f
}

#[test]
fn keeps_the_picture_and_drops_only_editing_state() {
    let dir = TempDir::new().unwrap();
    let f = artwork(&dir);
    let before = std::fs::read(&f).unwrap();
    let picture = rendered(&f);

    let out = dir.path().join("out.paint");
    let d = ok(&f, &["compact", "--output", s(&out)]);
    assert_eq!(
        std::fs::read(&f).unwrap(),
        before,
        "元のファイルは変わらない"
    );
    assert_eq!(d["input_bytes"], before.len());
    assert_eq!(d["output_bytes"], std::fs::metadata(&out).unwrap().len());
    assert_eq!(d["dropped"]["checkpoints"], 1);
    assert_eq!(d["dropped"]["guide"], 1);
    assert!(d["dropped"]["undo"].as_u64().unwrap() > 5, "{d}");
    // 下描きが相手に渡ることを、レイヤー名を挙げて知らせる
    let warning = d["warnings"][0].as_str().unwrap();
    assert!(warning.contains("background, scene, sketch"), "{warning}");
    assert_eq!(rendered(&out), picture);

    // 履歴・チェックポイント・ガイド以外は、レイヤー構成や深度も含めてそのまま残る
    let (mut a, mut b) = (read_json(&f), read_json(&out));
    assert_eq!(
        b["history"],
        json!({ "limit": 50, "undo": [], "redo": [], "checkpoints": {} })
    );
    assert!(b.get("guide").is_none());
    for v in [&mut a, &mut b] {
        for key in ["history", "guide", "metadata"] {
            v.as_object_mut().unwrap().remove(key);
        }
    }
    assert_eq!(a, b);
}

#[test]
fn drop_and_flatten_remove_what_was_asked() {
    let dir = TempDir::new().unwrap();
    let f = artwork(&dir);
    let picture = rendered(&f);
    let out = dir.path().join("out.paint");

    let d = ok(
        &f,
        &[
            "compact",
            "--output",
            s(&out),
            "--drop",
            "palette,regions,definitions,landmarks,perspective,hidden-layers,depth",
        ],
    );
    let mut dropped = d["dropped"].clone();
    for key in ["undo", "redo", "checkpoints", "guide"] {
        dropped.as_object_mut().unwrap().remove(key);
    }
    assert_eq!(
        dropped,
        json!({ "palette": 1, "regions": 1, "definitions": 1, "landmarks": 1, "perspective": 1,
                "hidden_layers": 4, "depth": 1 })
    );
    assert!(d.get("warnings").is_none(), "{d}");
    assert_eq!(rendered(&out), picture);
    let info = ok(&out, &["info"]);
    // アクティブだった sketch が消えたので、残った一番上のレイヤーへ移る
    assert_eq!(info["active_layer"], "scene");
    assert_eq!(info["palette_mode"], "free");
    assert_eq!(info["frames"][1]["duration_ms"], 250);
    // 受け取った側で、深度なしの描画も、見えるレイヤーが無かったフレームへの描画もできる
    let dot = [
        "draw", "pixel", "--x", "0", "--y", "0", "--color", "#ffffff",
    ];
    ok(&out, &dot);
    ok(&out, &["frame", "select", "--index", "1"]);
    ok(&out, &dot);
    assert_eq!(grid(&out).count_opaque(), 1);

    let flat = dir.path().join("flat.paint");
    let d = ok(&f, &["compact", "--output", s(&flat), "--flatten"]);
    assert_eq!(
        (&d["flattened"], &d["dropped"]["merged_layers"]),
        (&json!(true), &json!(1))
    );
    assert_eq!(rendered(&flat), picture);
    for frame in read_json(&flat)["frames"].as_array().unwrap() {
        let layers = frame["layers"].as_array().unwrap();
        assert_eq!(layers.len(), 1);
        assert!(layers[0].get("depth").is_none());
    }

    // 定義だけ残すと色名を引けなくなるので知らせる
    let d = ok(
        &f,
        &[
            "compact",
            "--output",
            s(&flat),
            "--flatten",
            "--drop",
            "palette",
            "--force",
        ],
    );
    assert!(
        d["warnings"][0].as_str().unwrap().contains("definitions"),
        "{d}"
    );
}

#[test]
fn never_overwrites_silently() {
    let dir = TempDir::new().unwrap();
    let f = artwork(&dir);
    let before = std::fs::read(&f).unwrap();
    // 表記を変えた元ファイル自身は、force を付けても拒否する
    let alias = dir.path().join(".").join("art.paint");
    for path in [&f, &alias] {
        let (success, e) = paint(&f, &["compact", "--output", s(path), "--force"]);
        assert!(!success);
        assert_eq!(e["error"]["code"], "INVALID_ARGUMENT");
    }
    assert_eq!(std::fs::read(&f).unwrap(), before);

    let other = dir.path().join("other.paint");
    ok(&other, &["new", "--width", "4", "--height", "4"]);
    let kept = std::fs::read(&other).unwrap();
    let (success, e) = paint(&f, &["compact", "--output", s(&other)]);
    assert!(!success);
    assert!(
        e["error"]["message"].as_str().unwrap().contains("force"),
        "{e}"
    );
    assert_eq!(std::fs::read(&other).unwrap(), kept);

    let log = |suffix: &str| dir.path().join(format!("other.paint.log.jsonl{suffix}"));
    assert!(log("").exists());
    ok(&f, &["compact", "--output", s(&other), "--force"]);
    assert!(
        !log("").exists() && log(".1").exists(),
        "古い操作ログは退避する"
    );
    assert_eq!(ok(&other, &["info"])["width"], 16);
}

/// 履歴を膨らませた 800×600 の絵が、履歴の分だけちょうど小さくなる。
/// 数値は target/tmp/compact_sizes.json に残す。
#[test]
fn large_artwork_shrinks_by_its_history() {
    let dir = TempDir::new().unwrap();
    let f = dir.path().join("tree.paint");
    ok(
        &f,
        &[
            "new",
            "--width",
            "800",
            "--height",
            "600",
            "--background",
            "#88aacc",
        ],
    );
    for i in 0..8 {
        if i % 4 == 0 {
            ok(&f, &["layer", "add", "--name", &format!("leaves{i}")]);
        }
        let seed = i.to_string();
        ok(
            &f,
            &[
                "draw",
                "scatter",
                "--stamp",
                "##\\n.#",
                "--legend",
                r##"{"#": "#2a6a30|#4a9a40|#80b050", ".": null}"##,
                "--density",
                "0.05",
                "--seed",
                &seed,
            ],
        );
    }
    ok(&f, &["checkpoint", "save", "--name", "done"]);
    let out = dir.path().join("out.paint");
    let flat = dir.path().join("flat.paint");
    let d = ok(&f, &["compact", "--output", s(&out)]);
    let n = ok(&f, &["compact", "--output", s(&flat), "--flatten"]);
    let pixels = grid(&f).px;
    assert!(pixels == grid(&out).px && pixels == grid(&flat).px);

    let size = |v: &Value| v.as_u64().unwrap();
    let history = |p: &Path| read_json(p)["history"].to_string().len() as u64;
    assert_eq!(
        size(&d["input_bytes"]) - size(&d["output_bytes"]),
        history(&f) - history(&out)
    );
    assert!(
        size(&d["output_bytes"]) * 2 < size(&d["input_bytes"]),
        "{d}"
    );
    assert!(size(&n["output_bytes"]) < size(&d["output_bytes"]), "{n}");
    let report = json!({ "original": d["input_bytes"], "compact": d["output_bytes"], "flatten": n["output_bytes"] });
    let path = Path::new(env!("CARGO_TARGET_TMPDIR")).join("compact_sizes.json");
    std::fs::write(path, report.to_string()).unwrap();
}
