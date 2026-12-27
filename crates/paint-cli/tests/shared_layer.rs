//! 全フレームで共有するレイヤー(layer add --shared / share / unshare)の E2E。
//! 実装前に洗い出した失敗モード: ほかのフレームに古い絵が残る、batch の途中でフレームを替えると変更が消える、
//!   undo が1フレームしか戻らない、フレーム数だけファイルが膨らむ、共有した絵が黙って消える、壊れたファイルを読む。

mod common;

use std::path::{Path, PathBuf};

use common::*;
use serde_json::{json, Value};
use tempfile::TempDir;

const RED: [u8; 4] = [255, 0, 0, 255];
const BLUE: [u8; 4] = [0, 0, 255, 255];

fn new(dir: &TempDir) -> PathBuf {
    let f = dir.path().join("a.paint");
    ok(&f, &["new", "--width", "4", "--height", "4"]);
    f
}

fn pixel(f: &Path, x: &str, color: &str) {
    ok(
        f,
        &["draw", "pixel", "--x", x, "--y", "0", "--color", color],
    );
}

/// 各フレームの (x, 0) の色。
fn row(f: &Path, x: u32) -> Vec<[u8; 4]> {
    let out = f.with_extension("sheet.png");
    ok(f, &["sheet", "export", "--output", out.to_str().unwrap()]);
    let (w, _, px) = read_png(&out);
    (0..w / 4).map(|i| px[(i * 4 + x) as usize]).collect()
}

fn batch(f: &Path, ops: Value) -> Value {
    let script = f.with_extension("json");
    std::fs::write(&script, ops.to_string()).unwrap();
    ok(f, &["batch", script.to_str().unwrap()])
}

#[test]
fn drawing_on_any_frame_changes_all_frames() {
    let dir = tempfile::tempdir().unwrap();
    let f = new(&dir);
    let d = ok(
        &f,
        &["layer", "add", "--name", "bg", "--index", "0", "--shared"],
    );
    assert_eq!((&d["shared"], &d["index"]), (&json!(true), &json!(0)));
    pixel(&f, "0", "#ff0000");
    // 後から足した空のフレームにも現れ、通常のレイヤーはフレームごとのまま
    ok(&f, &["frame", "add"]);
    ok(&f, &["layer", "select", "--name", "background"]);
    pixel(&f, "1", "#0000ff");
    assert_eq!(row(&f, 0), [RED, RED]);
    assert_eq!(row(&f, 1), [[0; 4], BLUE]);
    // 後のフレームからの修正も、1回の undo も全フレームに効く
    ok(&f, &["layer", "select", "--name", "bg"]);
    pixel(&f, "0", "#0000ff");
    assert_eq!(row(&f, 0), [BLUE, BLUE]);
    ok(&f, &["undo"]);
    assert_eq!(row(&f, 0), [RED, RED]);
    ok(&f, &["layer", "hide", "--name", "bg"]);
    assert_eq!(row(&f, 0), [[0; 4]; 2]);
    let layers = ok(&f, &["layer", "list"])["layers"].clone();
    assert_eq!(layers[0]["shared"], true);
    assert_eq!(layers[1].get("shared"), None);
}

#[test]
fn batch_draws_background_and_mask_once() {
    let dir = tempfile::tempdir().unwrap();
    let f = new(&dir);
    batch(
        &f,
        json!([
            { "command": "layer.add", "args": { "name": "mask", "shared": true } },
            { "command": "draw.rect", "args": { "x": 1, "y": 0, "width": 2, "height": 1, "color": "#ffffff", "fill": true } },
            { "command": "layer.hide", "args": { "name": "mask" } },
            { "command": "frame.add", "args": {} },
            { "command": "layer.select", "args": { "name": "background" } },
            { "command": "draw.rect", "args": { "x": 0, "y": 0, "width": 4, "height": 1, "color": "#ff0000", "fill": true, "mask_layer": "mask" } },
            { "command": "layer.add", "args": { "name": "sky", "shared": true, "index": 0 } },
            { "command": "draw.pixel", "args": { "x": 3, "y": 0, "color": "#0000ff" } },
            // 保存前のフレーム切替でも、描いた内容を持ち越す
            { "command": "frame.select", "args": { "index": 0 } },
            { "command": "layer.select", "args": { "name": "sky" } },
            { "command": "draw.pixel", "args": { "x": 0, "y": 0, "color": "#0000ff" } }
        ]),
    );
    assert_eq!(row(&f, 0), [BLUE, BLUE]);
    assert_eq!(row(&f, 1), [[0; 4], RED]);
    assert_eq!(row(&f, 3), [BLUE, BLUE]);
    ok(&f, &["undo"]);
    assert_eq!(row(&f, 0), [[0; 4]]);
    ok(&f, &["redo"]);
    assert_eq!(row(&f, 3), [BLUE, BLUE]);
}

#[test]
fn share_and_unshare_existing_layer() {
    let dir = tempfile::tempdir().unwrap();
    let f = new(&dir);
    pixel(&f, "0", "#ff0000");
    ok(&f, &["frame", "add"]);
    ok(&f, &["frame", "add"]);
    pixel(&f, "0", "#0000ff");
    ok(&f, &["frame", "select", "--index", "0"]);
    // 空のフレーム1は黙って埋め、違う絵があったフレーム2だけを知らせる
    let d = ok(&f, &["layer", "share", "--name", "background"]);
    let warning = d["warnings"][0].as_str().unwrap();
    assert!(warning.contains("frames 2;"), "{warning}");
    assert_eq!(row(&f, 0), [RED; 3]);
    ok(&f, &["layer", "unshare", "--name", "background"]);
    pixel(&f, "0", "#0000ff");
    assert_eq!(row(&f, 0), [BLUE, RED, RED]);
    ok(&f, &["undo", "--steps", "3"]);
    assert_eq!(row(&f, 0), [RED, [0; 4], BLUE]);
    assert_eq!(
        err_code(&f, &["layer", "unshare", "--name", "background"]),
        "INVALID_ARGUMENT"
    );
}

#[test]
fn shared_pixels_are_stored_once() {
    let size = |shared: bool| {
        let dir = tempfile::tempdir().unwrap();
        let f = dir.path().join("a.paint");
        ok(&f, &["new", "--width", "64", "--height", "64"]);
        ok(&f, &["frame", "add"]);
        let mut noise = 1u32;
        let map: Vec<String> = (0..64)
            .map(|_| {
                (0..64)
                    .map(|_| {
                        noise = noise.wrapping_mul(1664525).wrapping_add(1013904223);
                        ["a", "b", "c", "d"][(noise >> 24) as usize % 4]
                    })
                    .collect()
            })
            .collect();
        let grid = json!({ "command": "draw.grid", "args": { "x": 0, "y": 0, "map": map.join("\n"),
            "legend": { "a": "#112233", "b": "#445566", "c": "#778899", "d": "#aabbcc" } } });
        let mut ops = vec![grid];
        if shared {
            ops.push(json!({ "command": "layer.share", "args": { "name": "background" } }));
        }
        for _ in 0..8 {
            ops.push(json!({ "command": "frame.add", "args": { "copy_from": 1 } }));
        }
        batch(&f, json!(ops));
        std::fs::metadata(&f).unwrap().len()
    };
    let (shared, copied) = (size(true), size(false));
    assert!(shared * 4 < copied, "shared {shared}, copied {copied}");
}

#[test]
fn inconsistent_file_is_rejected() {
    let dir = tempfile::tempdir().unwrap();
    let f = new(&dir);
    ok(&f, &["layer", "add", "--name", "bg", "--shared"]);
    ok(&f, &["frame", "add"]);
    let mut p: Value = serde_json::from_slice(&std::fs::read(&f).unwrap()).unwrap();
    p["frames"][1]["layers"].as_array_mut().unwrap().remove(1);
    std::fs::write(&f, p.to_string()).unwrap();
    assert_eq!(err_code(&f, &["info"]), "INVALID_FORMAT");
}
