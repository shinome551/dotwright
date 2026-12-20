use std::path::Path;
use std::process::Command;

use assert_cmd::prelude::*;
use serde_json::Value;
use tempfile::TempDir;

fn paint(file: &Path, args: &[&str]) -> (bool, Value) {
    let output = Command::cargo_bin("dotwright")
        .unwrap()
        .arg("--file")
        .arg(file)
        .args(args)
        .output()
        .unwrap();
    let stdout = String::from_utf8(output.stdout).unwrap();
    let json: Value = serde_json::from_str(stdout.trim())
        .unwrap_or_else(|e| panic!("invalid JSON output: {e}\n{stdout}"));
    assert_eq!(
        json["ok"].as_bool().unwrap(),
        output.status.success(),
        "ok field must match exit code: {json}"
    );
    (output.status.success(), json)
}

fn ok(file: &Path, args: &[&str]) -> Value {
    let (success, json) = paint(file, args);
    assert!(success, "expected success, got: {json}");
    json["data"].clone()
}

fn err_code(file: &Path, args: &[&str]) -> String {
    let (success, json) = paint(file, args);
    assert!(!success, "expected failure, got: {json}");
    json["error"]["code"].as_str().unwrap().to_string()
}

fn read_png(path: &Path) -> (u32, u32, Vec<[u8; 4]>) {
    let decoder = png::Decoder::new(std::fs::File::open(path).unwrap());
    let mut reader = decoder.read_info().unwrap();
    let mut buf = vec![0; reader.output_buffer_size()];
    let info = reader.next_frame(&mut buf).unwrap();
    assert_eq!(info.color_type, png::ColorType::Rgba);
    let pixels = buf[..info.buffer_size()]
        .chunks_exact(4)
        .map(|c| [c[0], c[1], c[2], c[3]])
        .collect();
    (info.width, info.height, pixels)
}

/// 代表シナリオ: new → draw → checkpoint → draw → diff → undo → export
#[test]
fn full_agent_workflow() {
    let dir = TempDir::new().unwrap();
    let file = dir.path().join("canvas.paint");

    let data = ok(&file, &["new", "--width", "8", "--height", "8"]);
    assert_eq!(data["width"], 8);

    ok(
        &file,
        &["palette", "add", "--name", "red", "--color", "#ff0000"],
    );

    // パレット色名で描画できる
    let data = ok(
        &file,
        &[
            "draw", "rect", "--x", "1", "--y", "1", "--width", "4", "--height", "4", "--color",
            "red", "--fill",
        ],
    );
    assert_eq!(data["changed_pixels"], 16);
    assert_eq!(data["layer"], "background");
    assert!(data["undo_depth"].as_u64().unwrap() >= 1);

    ok(&file, &["checkpoint", "save", "--name", "cp"]);

    let data = ok(
        &file,
        &[
            "draw", "pixel", "--x", "6", "--y", "6", "--color", "#00ff00",
        ],
    );
    assert_eq!(data["changed_pixels"], 1);

    // diff: 追加1ピクセル、bboxはその位置
    let diff_png = dir.path().join("diff.png");
    let data = ok(
        &file,
        &[
            "diff",
            "--from",
            "cp",
            "--output",
            diff_png.to_str().unwrap(),
            "--scale",
            "1",
        ],
    );
    assert_eq!(data["changed_pixels"], 1);
    assert_eq!(data["added_pixels"], 1);
    assert_eq!(data["removed_pixels"], 0);
    assert_eq!(data["bbox"]["x"], 6);
    assert_eq!(data["bbox"]["width"], 1);
    let (_, _, dpx) = read_png(&diff_png);
    assert_eq!(dpx[6 * 8 + 6], [0, 255, 0, 255]); // added = 緑
                                                  // 不変の赤 → 減光グレー(輝度 255*0.299=76 の 40% = 30)
    assert_eq!(dpx[2 * 8 + 2], [30, 30, 30, 255]);

    // undo で直前の draw pixel を取り消し
    let data = ok(&file, &["undo"]);
    assert_eq!(data["steps_applied"], 1);
    let data = ok(&file, &["get", "pixel", "--x", "6", "--y", "6"]);
    assert_eq!(data["color"], "#00000000");

    // export した PNG のピクセル値を検証
    let out_png = dir.path().join("out.png");
    let data = ok(
        &file,
        &[
            "export",
            "--output",
            out_png.to_str().unwrap(),
            "--scale",
            "2",
        ],
    );
    assert_eq!(data["width"], 16);
    let (w, h, pixels) = read_png(&out_png);
    assert_eq!((w, h), (16, 16));
    assert_eq!(pixels[2 * 16 + 2], [255, 0, 0, 255]); // (1,1) の2倍
    assert_eq!(pixels[0], [0, 0, 0, 0]); // 余白は透明

    // redo も機能する
    let data = ok(&file, &["redo"]);
    assert_eq!(data["steps_applied"], 1);
    let data = ok(&file, &["get", "pixel", "--x", "6", "--y", "6"]);
    assert_eq!(data["color"], "#00ff00ff");
    assert_eq!(data["palette_name"], Value::Null);
}

#[test]
fn layer_workflow() {
    let dir = TempDir::new().unwrap();
    let file = dir.path().join("c.paint");
    ok(
        &file,
        &[
            "new",
            "--width",
            "4",
            "--height",
            "4",
            "--background",
            "#000000",
        ],
    );

    let data = ok(&file, &["layer", "add", "--name", "character"]);
    assert_eq!(data["index"], 1);
    assert_eq!(data["active"], true);

    ok(
        &file,
        &[
            "draw", "pixel", "--x", "0", "--y", "0", "--color", "#ff0000",
        ],
    );
    ok(
        &file,
        &["layer", "describe", "--name", "character", "--tag", "body"],
    );

    let data = ok(&file, &["layer", "list"]);
    let layers = data["layers"].as_array().unwrap();
    assert_eq!(layers.len(), 2);
    assert_eq!(layers[1]["semantic_tag"], "body");

    // 非表示レイヤーは合成に入らない
    ok(&file, &["layer", "hide", "--name", "character"]);
    let data = ok(&file, &["get", "pixel", "--x", "0", "--y", "0"]);
    assert_eq!(data["color"], "#000000ff");
    // レイヤー指定なら見える
    let data = ok(
        &file,
        &[
            "get",
            "pixel",
            "--x",
            "0",
            "--y",
            "0",
            "--layer",
            "character",
        ],
    );
    assert_eq!(data["color"], "#ff0000ff");

    ok(&file, &["layer", "show", "--name", "character"]);
    let data = ok(
        &file,
        &[
            "layer",
            "merge",
            "--name",
            "character",
            "--into",
            "background",
        ],
    );
    assert_eq!(data["active_layer"], "background");
    let data = ok(&file, &["get", "pixel", "--x", "0", "--y", "0"]);
    assert_eq!(data["color"], "#ff0000ff");

    let data = ok(&file, &["info"]);
    assert_eq!(data["layers"].as_array().unwrap().len(), 1);
}

#[test]
fn checkpoint_restore_is_undoable() {
    let dir = TempDir::new().unwrap();
    let file = dir.path().join("c.paint");
    ok(&file, &["new", "--width", "2", "--height", "2"]);
    ok(&file, &["checkpoint", "save", "--name", "empty"]);
    ok(
        &file,
        &[
            "draw", "pixel", "--x", "0", "--y", "0", "--color", "#ff0000",
        ],
    );
    ok(&file, &["checkpoint", "restore", "--name", "empty"]);
    let data = ok(&file, &["get", "pixel", "--x", "0", "--y", "0"]);
    assert_eq!(data["color"], "#00000000");
    ok(&file, &["undo"]);
    let data = ok(&file, &["get", "pixel", "--x", "0", "--y", "0"]);
    assert_eq!(data["color"], "#ff0000ff");
}

#[test]
fn new_refuses_overwrite_without_force() {
    let dir = TempDir::new().unwrap();
    let file = dir.path().join("c.paint");
    ok(&file, &["new", "--width", "2", "--height", "2"]);
    assert_eq!(
        err_code(&file, &["new", "--width", "2", "--height", "2"]),
        "INVALID_ARGUMENT"
    );
    ok(&file, &["new", "--width", "3", "--height", "3", "--force"]);
    let data = ok(&file, &["info"]);
    assert_eq!(data["width"], 3);
}

#[test]
fn error_cases() {
    let dir = TempDir::new().unwrap();
    let file = dir.path().join("c.paint");

    // ファイル未作成
    assert_eq!(err_code(&file, &["info"]), "FILE_NOT_FOUND");

    ok(&file, &["new", "--width", "4", "--height", "4"]);

    // 範囲外座標
    assert_eq!(
        err_code(
            &file,
            &["draw", "pixel", "--x", "4", "--y", "0", "--color", "#ff0000"]
        ),
        "OUT_OF_BOUNDS"
    );
    assert_eq!(
        err_code(&file, &["get", "pixel", "--x", "-1", "--y", "0"]),
        "OUT_OF_BOUNDS"
    );
    assert_eq!(
        err_code(
            &file,
            &[
                "region", "copy", "--x", "0", "--y", "0", "--width", "3", "--height", "3",
                "--to-x", "2", "--to-y", "2"
            ],
        ),
        "OUT_OF_BOUNDS"
    );

    // 未知レイヤー / 未知色名 / 未知checkpoint
    assert_eq!(
        err_code(&file, &["layer", "select", "--name", "nope"]),
        "UNKNOWN_LAYER"
    );
    assert_eq!(
        err_code(
            &file,
            &["draw", "pixel", "--x", "0", "--y", "0", "--color", "cyan"]
        ),
        "UNKNOWN_COLOR"
    );
    assert_eq!(
        err_code(&file, &["diff", "--from", "nope"]),
        "UNKNOWN_CHECKPOINT"
    );
    assert_eq!(
        err_code(&file, &["checkpoint", "restore", "--name", "nope"]),
        "UNKNOWN_CHECKPOINT"
    );

    // 履歴なし undo / redo
    assert_eq!(err_code(&file, &["undo"]), "NOTHING_TO_UNDO");
    assert_eq!(err_code(&file, &["redo"]), "NOTHING_TO_REDO");

    // 重複名
    ok(&file, &["layer", "add", "--name", "top"]);
    assert_eq!(
        err_code(&file, &["layer", "add", "--name", "top"]),
        "DUPLICATE_NAME"
    );
    ok(
        &file,
        &["palette", "add", "--name", "red", "--color", "#ff0000"],
    );
    assert_eq!(
        err_code(
            &file,
            &["palette", "add", "--name", "red", "--color", "#00ff00"]
        ),
        "DUPLICATE_NAME"
    );

    // mirror の領域引数が不完全
    assert_eq!(
        err_code(&file, &["region", "mirror", "--axis", "h", "--x", "0"]),
        "INVALID_ARGUMENT"
    );
}

#[test]
fn broken_file_is_invalid_format() {
    let dir = TempDir::new().unwrap();
    let file = dir.path().join("broken.paint");
    std::fs::write(&file, "{ this is not json").unwrap();
    assert_eq!(err_code(&file, &["info"]), "INVALID_FORMAT");

    let file2 = dir.path().join("v99.paint");
    std::fs::write(&file2, r#"{"format_version": 99, "width": 2, "height": 2}"#).unwrap();
    assert_eq!(err_code(&file2, &["info"]), "INVALID_FORMAT");
}

#[test]
fn failed_mutation_does_not_touch_history_or_pixels() {
    let dir = TempDir::new().unwrap();
    let file = dir.path().join("c.paint");
    ok(&file, &["new", "--width", "4", "--height", "4"]);
    ok(
        &file,
        &[
            "draw", "pixel", "--x", "0", "--y", "0", "--color", "#ff0000",
        ],
    );

    // 失敗した操作は undo 履歴に乗らず、ファイルも変わらない
    err_code(
        &file,
        &[
            "draw", "pixel", "--x", "9", "--y", "9", "--color", "#00ff00",
        ],
    );
    let data = ok(&file, &["info"]);
    assert_eq!(data["history"]["undo_depth"], 1);

    // undo すると最初の draw だけが取り消される
    ok(&file, &["undo"]);
    let data = ok(&file, &["get", "pixel", "--x", "0", "--y", "0"]);
    assert_eq!(data["color"], "#00000000");
    assert_eq!(err_code(&file, &["undo"]), "NOTHING_TO_UNDO");
}

#[test]
fn region_rotate() {
    let dir = TempDir::new().unwrap();
    let file = dir.path().join("c.paint");
    ok(&file, &["new", "--width", "4", "--height", "4"]);
    // (0,0)-(1,0) に横2ドット → 90度回転で縦2ドットに
    ok(
        &file,
        &[
            "draw", "pixel", "--x", "0", "--y", "0", "--color", "#ff0000",
        ],
    );
    ok(
        &file,
        &[
            "draw", "pixel", "--x", "1", "--y", "0", "--color", "#0000ff",
        ],
    );
    let data = ok(
        &file,
        &[
            "region",
            "rotate",
            "--degrees",
            "90",
            "--x",
            "0",
            "--y",
            "0",
            "--width",
            "2",
            "--height",
            "1",
        ],
    );
    assert_eq!(data["changed_pixels"], 2);
    let d = ok(&file, &["get", "pixel", "--x", "0", "--y", "0"]);
    assert_eq!(d["color"], "#ff0000ff");
    let d = ok(&file, &["get", "pixel", "--x", "0", "--y", "1"]);
    assert_eq!(d["color"], "#0000ffff");
    let d = ok(&file, &["get", "pixel", "--x", "1", "--y", "0"]);
    assert_eq!(d["color"], "#00000000");

    // 収まらない回転はエラー、不正角度は INVALID_ARGUMENT
    assert_eq!(
        err_code(
            &file,
            &[
                "region",
                "rotate",
                "--degrees",
                "90",
                "--x",
                "3",
                "--y",
                "0",
                "--width",
                "1",
                "--height",
                "4"
            ]
        ),
        "OUT_OF_BOUNDS"
    );
    assert_eq!(
        err_code(&file, &["region", "rotate", "--degrees", "45"]),
        "INVALID_ARGUMENT"
    );
}

#[test]
fn palette_mode_limited_and_locked() {
    let dir = TempDir::new().unwrap();
    let file = dir.path().join("c.paint");
    ok(&file, &["new", "--width", "4", "--height", "4"]);
    ok(
        &file,
        &["palette", "add", "--name", "red", "--color", "#ff0000"],
    );

    let data = ok(&file, &["palette", "mode"]);
    assert_eq!(data["palette_mode"], "free");

    // limited: パレット外の色は警告付きで成功
    ok(&file, &["palette", "mode", "--set", "limited"]);
    let data = ok(
        &file,
        &[
            "draw", "pixel", "--x", "0", "--y", "0", "--color", "#123456",
        ],
    );
    assert_eq!(data["changed_pixels"], 1);
    assert!(data["warnings"][0].as_str().unwrap().contains("#123456"));
    // パレット色は警告なし
    let data = ok(
        &file,
        &["draw", "pixel", "--x", "1", "--y", "0", "--color", "red"],
    );
    assert!(data.get("warnings").is_none());

    // locked: パレット外はエラー、透明(消去)は常に許可
    ok(&file, &["palette", "mode", "--set", "locked"]);
    assert_eq!(
        err_code(
            &file,
            &["draw", "pixel", "--x", "2", "--y", "0", "--color", "#654321"]
        ),
        "PALETTE_VIOLATION"
    );
    ok(
        &file,
        &[
            "draw",
            "pixel",
            "--x",
            "0",
            "--y",
            "0",
            "--color",
            "transparent",
        ],
    );
    ok(
        &file,
        &["draw", "pixel", "--x", "2", "--y", "0", "--color", "red"],
    );
}

#[test]
fn batch_applies_all_as_single_undo_entry() {
    let dir = TempDir::new().unwrap();
    let file = dir.path().join("c.paint");
    ok(&file, &["new", "--width", "8", "--height", "8"]);

    let script = dir.path().join("ops.json");
    std::fs::write(
        &script,
        serde_json::json!([
            { "command": "palette.add", "args": { "name": "red", "color": "#ff0000" } },
            { "command": "layer.add", "args": { "name": "body" } },
            { "command": "draw.rect",
              "args": { "x": 1, "y": 1, "width": 4, "height": 4, "color": "red", "fill": true } },
            { "command": "region.move",
              "args": { "x": 1, "y": 1, "width": 4, "height": 4, "to_x": 3, "to_y": 3 } }
        ])
        .to_string(),
    )
    .unwrap();

    let data = ok(&file, &["batch", script.to_str().unwrap()]);
    assert_eq!(data["operations_applied"], 4);
    assert_eq!(data["undo_depth"], 1); // バッチ全体で1エントリ
    let results = data["results"].as_array().unwrap();
    assert_eq!(results[2]["data"]["changed_pixels"], 16);

    let d = ok(&file, &["get", "pixel", "--x", "3", "--y", "3"]);
    assert_eq!(d["color"], "#ff0000ff");

    // undo 1回でバッチ全体(レイヤー・パレット含む)が巻き戻る
    ok(&file, &["undo"]);
    let data = ok(&file, &["info"]);
    assert_eq!(data["layers"].as_array().unwrap().len(), 1);
    assert_eq!(data["palette"].as_array().unwrap().len(), 0);
}

#[test]
fn batch_failure_rolls_back_everything() {
    let dir = TempDir::new().unwrap();
    let file = dir.path().join("c.paint");
    ok(&file, &["new", "--width", "4", "--height", "4"]);

    let script = dir.path().join("ops.json");
    std::fs::write(
        &script,
        serde_json::json!([
            { "command": "draw.pixel", "args": { "x": 0, "y": 0, "color": "#ff0000" } },
            { "command": "draw.pixel", "args": { "x": 9, "y": 9, "color": "#ff0000" } }
        ])
        .to_string(),
    )
    .unwrap();

    let (success, json) = paint(&file, &["batch", script.to_str().unwrap()]);
    assert!(!success);
    assert_eq!(json["error"]["code"], "OUT_OF_BOUNDS");
    let msg = json["error"]["message"].as_str().unwrap();
    assert!(
        msg.contains("operation 1"),
        "message should name the failed index: {msg}"
    );

    // 1つ目の操作も保存されていない
    let d = ok(&file, &["get", "pixel", "--x", "0", "--y", "0"]);
    assert_eq!(d["color"], "#00000000");
    let data = ok(&file, &["info"]);
    assert_eq!(data["history"]["undo_depth"], 0);

    // batch では read-only / 履歴系コマンドは使えない
    std::fs::write(
        &script,
        serde_json::json!([{ "command": "undo", "args": {} }]).to_string(),
    )
    .unwrap();
    assert_eq!(
        err_code(&file, &["batch", script.to_str().unwrap()]),
        "INVALID_ARGUMENT"
    );
}

/// named region: define → 参照(recolor / analyze / diff / preview)→ undefine
#[test]
fn named_region_workflow() {
    let dir = TempDir::new().unwrap();
    let file = dir.path().join("c.paint");
    ok(&file, &["new", "--width", "8", "--height", "8"]);

    // define は undo 履歴に乗らない
    let data = ok(
        &file,
        &[
            "region", "define", "--name", "head", "--x", "2", "--y", "1", "--width", "4",
            "--height", "3",
        ],
    );
    assert_eq!(data["region"]["name"], "head");
    assert_eq!(data["region"]["x"], 2);
    assert!(data.get("undo_depth").is_none());
    let data = ok(&file, &["info"]);
    assert_eq!(data["history"]["undo_depth"], 0);
    assert_eq!(data["regions"][0]["name"], "head");

    let data = ok(&file, &["region", "list"]);
    assert_eq!(data["regions"].as_array().unwrap().len(), 1);

    // region内を塗ってから名前参照で recolor
    ok(
        &file,
        &[
            "draw", "rect", "--x", "2", "--y", "1", "--width", "4", "--height", "3", "--color",
            "#ff0000", "--fill",
        ],
    );
    let data = ok(
        &file,
        &[
            "region",
            "recolor",
            "--region",
            "head",
            "--from-color",
            "#ff0000",
            "--to-color",
            "#00ff00",
        ],
    );
    assert_eq!(data["changed_pixels"], 12);

    // analyze --region: 統計はregion内のみ、bboxは絶対座標
    let data = ok(&file, &["analyze", "--region", "head"]);
    assert_eq!(data["region"]["name"], "head");
    assert_eq!(data["color_count"], 1);
    assert_eq!(data["non_transparent_bbox"]["x"], 2);
    assert_eq!(data["non_transparent_bbox"]["width"], 4);
    assert_eq!(data["regions"].as_array().unwrap().len(), 1);

    // diff --region: region外の変更は数えない
    ok(&file, &["checkpoint", "save", "--name", "cp"]);
    ok(
        &file,
        &[
            "draw", "pixel", "--x", "3", "--y", "2", "--color", "#0000ff",
        ],
    );
    ok(
        &file,
        &[
            "draw", "pixel", "--x", "7", "--y", "7", "--color", "#0000ff",
        ],
    );
    let data = ok(&file, &["diff", "--from", "cp", "--region", "head"]);
    assert_eq!(data["changed_pixels"], 1);
    assert_eq!(data["bbox"]["x"], 3);
    assert_eq!(data["bbox"]["y"], 2);

    // preview --region: region矩形サイズで切り抜き
    let out = dir.path().join("r.png");
    let data = ok(
        &file,
        &[
            "preview",
            "--output",
            out.to_str().unwrap(),
            "--region",
            "head",
            "--scale",
            "2",
        ],
    );
    assert_eq!(data["region"], "head");
    let (w, h, pixels) = read_png(&out);
    assert_eq!((w, h), (8, 6));
    assert_eq!(pixels[0], [0, 255, 0, 255]); // (2,1) の緑

    // 名前参照の move(regionのbboxは移動に追従しない=静的)
    let data = ok(
        &file,
        &[
            "region", "move", "--region", "head", "--to-x", "2", "--to-y", "5",
        ],
    );
    assert!(data["changed_pixels"].as_u64().unwrap() > 0);
    let data = ok(&file, &["region", "list"]);
    assert_eq!(data["regions"][0]["y"], 1);

    // undefine 後は参照エラー
    let data = ok(&file, &["region", "undefine", "--name", "head"]);
    assert_eq!(data["removed"], "head");
    assert_eq!(
        err_code(&file, &["analyze", "--region", "head"]),
        "UNKNOWN_REGION"
    );
}

#[test]
fn named_region_errors_and_batch() {
    let dir = TempDir::new().unwrap();
    let file = dir.path().join("c.paint");
    ok(&file, &["new", "--width", "8", "--height", "8"]);

    // キャンバス外の define
    assert_eq!(
        err_code(
            &file,
            &[
                "region", "define", "--name", "big", "--x", "5", "--y", "5", "--width", "8",
                "--height", "8"
            ]
        ),
        "OUT_OF_BOUNDS"
    );
    // 未知region参照
    assert_eq!(
        err_code(
            &file,
            &["region", "mirror", "--axis", "h", "--region", "nope"]
        ),
        "UNKNOWN_REGION"
    );
    // --region と座標の併用は不可
    ok(
        &file,
        &[
            "region", "define", "--name", "head", "--x", "0", "--y", "0", "--width", "2",
            "--height", "2",
        ],
    );
    assert_eq!(
        err_code(
            &file,
            &[
                "region", "copy", "--region", "head", "--x", "0", "--y", "0", "--width", "2",
                "--height", "2", "--to-x", "4", "--to-y", "4"
            ]
        ),
        "INVALID_ARGUMENT"
    );
    // copy はどちらかの指定が必須
    assert_eq!(
        err_code(&file, &["region", "copy", "--to-x", "4", "--to-y", "4"]),
        "INVALID_ARGUMENT"
    );

    // batch 内で define と名前参照が使える(region.list は不可)
    let script = dir.path().join("ops.json");
    std::fs::write(
        &script,
        serde_json::json!([
            { "command": "region.define",
              "args": { "name": "body", "x": 0, "y": 4, "width": 4, "height": 4 } },
            { "command": "draw.rect",
              "args": { "x": 0, "y": 4, "width": 4, "height": 4, "color": "#ff0000", "fill": true } },
            { "command": "region.mirror", "args": { "axis": "h", "region": "body" } }
        ])
        .to_string(),
    )
    .unwrap();
    let data = ok(&file, &["batch", script.to_str().unwrap()]);
    assert_eq!(data["operations_applied"], 3);
    let data = ok(&file, &["region", "list"]);
    assert_eq!(data["regions"].as_array().unwrap().len(), 2);

    std::fs::write(
        &script,
        serde_json::json!([{ "command": "region.list", "args": {} }]).to_string(),
    )
    .unwrap();
    assert_eq!(
        err_code(&file, &["batch", script.to_str().unwrap()]),
        "INVALID_ARGUMENT"
    );
}

#[test]
fn region_scale_and_quantize() {
    let dir = TempDir::new().unwrap();
    let file = dir.path().join("c.paint");
    ok(&file, &["new", "--width", "8", "--height", "8"]);

    // (0,0)-(1,0) の [赤 青] を (0,2) へ 4x2 に拡大(移動元は保持)
    ok(
        &file,
        &[
            "draw", "pixel", "--x", "0", "--y", "0", "--color", "#ff0000",
        ],
    );
    ok(
        &file,
        &[
            "draw", "pixel", "--x", "1", "--y", "0", "--color", "#0000ff",
        ],
    );
    let data = ok(
        &file,
        &[
            "region",
            "scale",
            "--x",
            "0",
            "--y",
            "0",
            "--width",
            "2",
            "--height",
            "1",
            "--to-x",
            "0",
            "--to-y",
            "2",
            "--to-width",
            "4",
            "--to-height",
            "2",
        ],
    );
    assert_eq!(data["changed_pixels"], 8);
    let d = ok(&file, &["get", "pixel", "--x", "0", "--y", "0"]);
    assert_eq!(d["color"], "#ff0000ff"); // 移動元は残る
    let d = ok(&file, &["get", "pixel", "--x", "1", "--y", "3"]);
    assert_eq!(d["color"], "#ff0000ff");
    let d = ok(&file, &["get", "pixel", "--x", "2", "--y", "3"]);
    assert_eq!(d["color"], "#0000ffff");

    // 名前付きregion参照 + 縮小(4x2 → 2x1)
    ok(
        &file,
        &[
            "region", "define", "--name", "src", "--x", "0", "--y", "2", "--width", "4",
            "--height", "2",
        ],
    );
    let data = ok(
        &file,
        &[
            "region",
            "scale",
            "--region",
            "src",
            "--to-x",
            "6",
            "--to-y",
            "7",
            "--to-width",
            "2",
            "--to-height",
            "1",
        ],
    );
    assert_eq!(data["changed_pixels"], 2);
    let d = ok(&file, &["get", "pixel", "--x", "6", "--y", "7"]);
    assert_eq!(d["color"], "#ff0000ff");
    let d = ok(&file, &["get", "pixel", "--x", "7", "--y", "7"]);
    assert_eq!(d["color"], "#0000ffff");

    // 宛先が収まらない場合はエラー
    assert_eq!(
        err_code(
            &file,
            &[
                "region",
                "scale",
                "--region",
                "src",
                "--to-x",
                "6",
                "--to-y",
                "6",
                "--to-width",
                "4",
                "--to-height",
                "4"
            ]
        ),
        "OUT_OF_BOUNDS"
    );

    // quantize: パレット未登録はエラー
    assert_eq!(err_code(&file, &["quantize"]), "INVALID_ARGUMENT");

    // パレット登録後、region限定で最近傍色へ置換
    ok(
        &file,
        &["palette", "add", "--name", "red", "--color", "#ff0000"],
    );
    ok(
        &file,
        &["palette", "add", "--name", "blue", "--color", "#0000ff"],
    );
    ok(
        &file,
        &[
            "draw", "pixel", "--x", "0", "--y", "5", "--color", "#dd2211",
        ],
    ); // 赤寄り
    let data = ok(
        &file,
        &[
            "quantize", "--x", "0", "--y", "5", "--width", "1", "--height", "1",
        ],
    );
    assert_eq!(data["changed_pixels"], 1);
    assert_eq!(data["palette_size"], 2);
    let d = ok(&file, &["get", "pixel", "--x", "0", "--y", "5"]);
    assert_eq!(d["color"], "#ff0000ff");
    assert_eq!(d["palette_name"], "red");
    assert_eq!(d["palette_index"], 0);

    // レイヤー全体のquantize: パレット一致色と透明は不変
    ok(
        &file,
        &[
            "draw", "pixel", "--x", "5", "--y", "5", "--color", "#2211dd",
        ],
    ); // 青寄り
    let data = ok(&file, &["quantize"]);
    assert_eq!(data["changed_pixels"], 1);
    let d = ok(&file, &["get", "pixel", "--x", "5", "--y", "5"]);
    assert_eq!(d["color"], "#0000ffff");
    assert_eq!(d["palette_index"], 1);
    let d = ok(&file, &["get", "pixel", "--x", "7", "--y", "0"]);
    assert_eq!(d["color"], "#00000000");
    assert_eq!(d["palette_index"], Value::Null);

    // analyze の色分布・主要領域に palette_index が載る
    let data = ok(&file, &["analyze"]);
    let dist = data["color_distribution"].as_array().unwrap();
    assert!(dist.iter().all(|c| !c["palette_index"].is_null()));
    let regions = data["dominant_regions"].as_array().unwrap();
    assert!(regions.iter().all(|r| !r["palette_index"].is_null()));

    // batch 内でも region.scale / quantize が使える
    let script = dir.path().join("ops.json");
    std::fs::write(
        &script,
        serde_json::json!([
            { "command": "draw.pixel", "args": { "x": 7, "y": 0, "color": "#ee1100" } },
            { "command": "quantize", "args": { "x": 7, "y": 0, "width": 1, "height": 1 } },
            { "command": "region.scale",
              "args": { "x": 7, "y": 0, "width": 1, "height": 1,
                        "to_x": 6, "to_y": 1, "to_width": 2, "to_height": 2 } }
        ])
        .to_string(),
    )
    .unwrap();
    let data = ok(&file, &["batch", script.to_str().unwrap()]);
    assert_eq!(data["operations_applied"], 3);
    let d = ok(&file, &["get", "pixel", "--x", "6", "--y", "2"]);
    assert_eq!(d["color"], "#ff0000ff");
}

#[test]
fn preview_default_scale() {
    let dir = TempDir::new().unwrap();
    let file = dir.path().join("c.paint");
    ok(&file, &["new", "--width", "32", "--height", "16"]);
    let out = dir.path().join("p.png");
    let data = ok(&file, &["preview", "--output", out.to_str().unwrap()]);
    assert_eq!(data["scale"], 8); // 長辺32 → 8倍で256
    let (w, h, _) = read_png(&out);
    assert_eq!((w, h), (256, 128));
}

#[test]
fn preview_grid() {
    let dir = TempDir::new().unwrap();
    let file = dir.path().join("c.paint");
    ok(&file, &["new", "--width", "4", "--height", "4"]);
    ok(
        &file,
        &[
            "draw", "pixel", "--x", "0", "--y", "0", "--color", "#ff0000",
        ],
    );
    let out = dir.path().join("g.png");
    let data = ok(
        &file,
        &[
            "preview",
            "--output",
            out.to_str().unwrap(),
            "--grid",
            "--scale",
            "8",
        ],
    );
    assert_eq!(data["grid"], true);
    assert_eq!(data["scale"], 8);
    // 余白(左7px, 上7px)+ セル4個 × pitch9 + 外周線1px = 44
    let (w, h, pixels) = read_png(&out);
    assert_eq!((w, h), (44, 44));
    assert_eq!(data["width"], 44);
    assert_eq!(data["height"], 44);
    // 左上のグリッド線交点は濃色、その内側はピクセル(0,0)の赤
    assert_eq!(pixels[(7 * 44 + 7) as usize], [96, 96, 96, 255]);
    assert_eq!(pixels[(8 * 44 + 8) as usize], [255, 0, 0, 255]);
}

/// 操作ログ: 全コマンド+エラーを記録し、batchは操作単位、log analyze で集計する
#[test]
fn operation_log_and_analyze() {
    let dir = TempDir::new().unwrap();
    let file = dir.path().join("canvas.paint");
    let log_path = dir.path().join("canvas.paint.log.jsonl");

    ok(&file, &["new", "--width", "8", "--height", "8"]);
    ok(
        &file,
        &[
            "draw", "pixel", "--x", "1", "--y", "1", "--color", "#ff0000",
        ],
    );
    err_code(
        &file,
        &[
            "draw", "pixel", "--x", "99", "--y", "0", "--color", "#ff0000",
        ],
    );
    ok(&file, &["analyze"]);

    let read_log = || -> Vec<Value> {
        std::fs::read_to_string(&log_path)
            .unwrap()
            .lines()
            .map(|l| serde_json::from_str(l).unwrap())
            .collect()
    };
    let lines = read_log();
    assert_eq!(lines.len(), 4);
    assert_eq!(lines[0]["command"], "new");
    assert_eq!(lines[0]["source"], "cli");
    assert_eq!(lines[0]["args"]["width"], 8);
    assert!(lines[0]["ts"].as_str().unwrap().ends_with('Z'));
    assert_eq!(lines[1]["changed_pixels"], 1);
    assert_eq!(lines[2]["ok"], false);
    assert_eq!(lines[2]["error_code"], "OUT_OF_BOUNDS");
    assert_eq!(lines[3]["command"], "analyze");

    // batch: 内部の各操作が batch_id 付きで個別記録され、外側のエントリと関連付く
    let script = dir.path().join("script.json");
    std::fs::write(
        &script,
        r##"[
            {"command":"draw.rect","args":{"x":0,"y":0,"width":4,"height":4,"color":"#00ff00","fill":true}},
            {"command":"fill","args":{"x":6,"y":6,"color":"#0000ff"}}
        ]"##,
    )
    .unwrap();
    let data = ok(&file, &["batch", script.to_str().unwrap()]);
    assert!(data["batch_id"].is_string());

    let lines = read_log();
    assert_eq!(lines.len(), 7);
    assert_eq!(lines[4]["source"], "batch");
    assert_eq!(lines[4]["command"], "draw.rect");
    assert_eq!(lines[4]["changed_pixels"], 16);
    assert_eq!(lines[5]["command"], "fill");
    assert_eq!(lines[6]["command"], "batch");
    assert_eq!(lines[6]["source"], "cli");
    assert!(lines[6]["batch_id"].is_string());
    assert_eq!(lines[4]["batch_id"], lines[6]["batch_id"]);
    assert_eq!(lines[5]["batch_id"], lines[6]["batch_id"]);

    // log analyze: 頻度集計。log系コマンド自身は記録されない
    let data = ok(&file, &["log", "analyze"]);
    assert_eq!(data["total_entries"], 7);
    assert_eq!(data["error_entries"], 1);
    let commands = data["commands"].as_array().unwrap();
    let draw = commands
        .iter()
        .find(|c| c["command"] == "draw.pixel")
        .unwrap();
    assert_eq!(draw["count"], 2);
    assert_eq!(draw["errors"], 1);
    assert_eq!(data["sources"]["cli"], 5);
    assert_eq!(data["sources"]["batch"], 2);

    let data = ok(&file, &["log", "analyze"]);
    assert_eq!(data["total_entries"], 7, "log analyze must not log itself");
}

/// log analyze: 頻出シーケンス抽出とエラーケース
#[test]
fn log_analyze_sequences_and_errors() {
    let dir = TempDir::new().unwrap();
    let file = dir.path().join("canvas.paint");

    // ログファイルが無ければ FILE_NOT_FOUND
    assert_eq!(err_code(&file, &["log", "analyze"]), "FILE_NOT_FOUND");

    ok(&file, &["new", "--width", "4", "--height", "4"]);
    for i in 0..3 {
        let x = i.to_string();
        ok(
            &file,
            &["draw", "pixel", "--x", &x, "--y", "0", "--color", "#ff0000"],
        );
        ok(&file, &["analyze"]);
    }

    let data = ok(&file, &["log", "analyze", "--min-count", "3"]);
    let sequences = data["sequences"].as_array().unwrap();
    let top = sequences
        .iter()
        .find(|s| s["commands"] == serde_json::json!(["draw.pixel", "analyze"]))
        .expect("frequent sequence draw.pixel -> analyze");
    assert_eq!(top["count"], 3);

    assert_eq!(
        err_code(&file, &["log", "analyze", "--max-length", "1"]),
        "INVALID_ARGUMENT"
    );
}

/// log.seed: ログの無い既存 .paint への変更操作でリプレイ起点シードが先頭に入る
#[test]
fn log_seed_written_for_existing_project_without_log() {
    let dir = TempDir::new().unwrap();
    let file = dir.path().join("canvas.paint");
    let log_path = dir.path().join("canvas.paint.log.jsonl");

    ok(&file, &["new", "--width", "4", "--height", "4"]);
    // ログを消して「ログ導入以前から存在する .paint」を再現する
    std::fs::remove_file(&log_path).unwrap();
    ok(
        &file,
        &[
            "draw", "pixel", "--x", "0", "--y", "0", "--color", "#ff0000",
        ],
    );

    let lines: Vec<Value> = std::fs::read_to_string(&log_path)
        .unwrap()
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    assert_eq!(lines.len(), 2);
    assert_eq!(lines[0]["command"], "log.seed");
    assert!(lines[0]["state"].is_string());
    assert_eq!(lines[1]["command"], "draw.pixel");
    assert!(lines[1]["session_id"].is_string());

    // log seed は既存ログにも現在状態を強制追記する
    let data = ok(&file, &["log", "seed"]);
    assert_eq!(data["seeded"], true);
    assert_eq!(
        std::fs::read_to_string(&log_path).unwrap().lines().count(),
        3
    );

    // 統計に log.seed は現れない
    let data = ok(&file, &["log", "analyze"]);
    assert_eq!(data["total_entries"], 1);
}

/// フレームワークフロー: frame add → 描画 → sheet/animate export → undo
#[test]
fn frame_workflow_with_sheet_and_apng() {
    let dir = TempDir::new().unwrap();
    let file = dir.path().join("canvas.paint");

    ok(&file, &["new", "--width", "2", "--height", "1"]);
    ok(
        &file,
        &[
            "draw", "pixel", "--x", "0", "--y", "0", "--color", "#ff0000",
        ],
    );

    // フレーム追加(構造引き継ぎ・透明)→ 2枚目に別色を描く
    let data = ok(&file, &["frame", "add", "--duration-ms", "200"]);
    assert_eq!(data["frame"], 1);
    assert_eq!(data["frame_count"], 2);
    assert_eq!(data["duration_ms"], 200);
    ok(
        &file,
        &[
            "draw", "pixel", "--x", "0", "--y", "0", "--color", "#0000ff",
        ],
    );

    // frame list と info にフレーム情報が載る
    let data = ok(&file, &["frame", "list"]);
    assert_eq!(data["active_frame"], 1);
    let frames = data["frames"].as_array().unwrap();
    assert_eq!(frames.len(), 2);
    assert_eq!(frames[0]["duration_ms"], 100);
    assert_eq!(frames[1]["duration_ms"], 200);
    let info = ok(&file, &["info"]);
    assert_eq!(info["frame_count"], 2);

    // analyze はアクティブフレームを対象にする
    let data = ok(&file, &["analyze"]);
    assert_eq!(data["active_frame"], 1);
    assert_eq!(data["frame_count"], 2);
    assert_eq!(data["color_distribution"][0]["color"], "#0000ffff");

    // sheet export: 2フレーム横一列
    let sheet = dir.path().join("sheet.png");
    let data = ok(
        &file,
        &["sheet", "export", "--output", sheet.to_str().unwrap()],
    );
    assert_eq!(data["columns"], 2);
    assert_eq!(data["rows"], 1);
    let (w, h, pixels) = read_png(&sheet);
    assert_eq!((w, h), (4, 1));
    assert_eq!(pixels[0], [255, 0, 0, 255]); // frame 0
    assert_eq!(pixels[2], [0, 0, 255, 255]); // frame 1

    // animate export: APNG(先頭フレームのIDATのみデコード確認)
    let apng = dir.path().join("anim.png");
    let data = ok(
        &file,
        &["animate", "export", "--output", apng.to_str().unwrap()],
    );
    assert_eq!(data["frame_count"], 2);
    let (w, h, pixels) = read_png(&apng);
    assert_eq!((w, h), (2, 1));
    assert_eq!(pixels[0], [255, 0, 0, 255]);

    // frame select して get pixel がフレームを追従する。選択の切替は undo 履歴に乗らない
    let depth = ok(&file, &["info"])["history"]["undo_depth"].clone();
    assert_eq!(depth, 3);
    let data = ok(&file, &["frame", "select", "--index", "0"]);
    assert!(data.get("undo_depth").is_none(), "{data}");
    ok(&file, &["layer", "select", "--name", "background"]);
    assert_eq!(ok(&file, &["info"])["history"]["undo_depth"], depth);
    let data = ok(&file, &["get", "pixel", "--x", "0", "--y", "0"]);
    assert_eq!(data["color"], "#ff0000ff");

    // undo 2回で 2枚目への描画 → frame add が巻き戻り、最初の描画は残る
    let data = ok(&file, &["undo", "--steps", "2"]);
    assert_eq!(data["steps_applied"], 2);
    let data = ok(&file, &["frame", "list"]);
    assert_eq!(data["frames"].as_array().unwrap().len(), 1);
    let data = ok(&file, &["get", "pixel", "--x", "0", "--y", "0"]);
    assert_eq!(data["color"], "#ff0000ff");
    // undo 後の select は redo 履歴を消さない
    ok(&file, &["layer", "select", "--name", "background"]);
    let data = ok(&file, &["redo", "--steps", "2"]);
    assert_eq!(data["steps_applied"], 2);
    assert_eq!(
        ok(&file, &["frame", "list"])["frames"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
    ok(&file, &["undo", "--steps", "2"]);

    // エラー系: 最後の1枚は削除不可、範囲外 index
    assert_eq!(
        err_code(&file, &["frame", "remove", "--index", "0"]),
        "INVALID_ARGUMENT"
    );
    assert_eq!(
        err_code(&file, &["frame", "select", "--index", "5"]),
        "INVALID_ARGUMENT"
    );
}

/// batch 内での frame 操作
#[test]
fn batch_supports_frame_commands() {
    let dir = TempDir::new().unwrap();
    let file = dir.path().join("canvas.paint");
    ok(&file, &["new", "--width", "2", "--height", "1"]);

    let script = dir.path().join("script.json");
    std::fs::write(
        &script,
        serde_json::json!([
            { "command": "draw.pixel", "args": { "x": 0, "y": 0, "color": "#ff0000" } },
            { "command": "frame.add", "args": { "duration_ms": 150 } },
            { "command": "draw.pixel", "args": { "x": 1, "y": 0, "color": "#00ff00" } }
        ])
        .to_string(),
    )
    .unwrap();
    let data = ok(&file, &["batch", script.to_str().unwrap()]);
    assert_eq!(data["operations_applied"], 3);

    let data = ok(&file, &["frame", "list"]);
    assert_eq!(data["frames"].as_array().unwrap().len(), 2);
    assert_eq!(data["active_frame"], 1);
    // batch 全体が1エントリなので undo 1回で全部戻る
    ok(&file, &["undo"]);
    let data = ok(&file, &["frame", "list"]);
    assert_eq!(data["frames"].as_array().unwrap().len(), 1);
}
