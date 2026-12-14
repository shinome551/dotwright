//! 文字グリッドの入出力(draw grid / get grid)の E2E(issue #3)。
//! 実装前に洗い出した失敗モード:
//! draw grid: 行・列がずれる、空白や null を描いてしまう、凡例に無い文字を黙って飛ばす/途中まで描いてから失敗する、
//!   キャンバス外で落ちる、2文字の \n や末尾改行で空行が増える、undo が複数段になる、batch の JSON 凡例を受け付けない。
//! get grid: 透明と色の文字が衝突する、同じ色に別の文字が付く/割り当てが実行ごとに変わる、範囲外や巨大な領域を黙って返す、
//!   region と矩形の併用を受け付ける、凡例で指定した文字が使われない、出力を draw grid に渡しても同じ絵にならない。

mod common;

use std::path::{Path, PathBuf};

use common::*;
use serde_json::{json, Value};
use tempfile::TempDir;

fn canvas(dir: &TempDir, name: &str, w: u32, h: u32) -> PathBuf {
    let file = dir.path().join(name);
    ok(
        &file,
        &["new", "--width", &w.to_string(), "--height", &h.to_string()],
    );
    file
}

fn s(p: &Path) -> &str {
    p.to_str().unwrap()
}

const HEART: &str = "\
.##.##.
#######
#######
.#####.
..###..
...#...";

#[test]
fn draw_grid_draws_motif_in_one_operation() {
    let dir = TempDir::new().unwrap();
    let f = canvas(&dir, "c.paint", 10, 8);
    let d = ok(
        &f,
        &[
            "draw",
            "grid",
            "--x",
            "1",
            "--y",
            "1",
            "--map",
            HEART,
            "--legend",
            r##"{".": "transparent", "#": "#ff0000"}"##,
        ],
    );
    assert_eq!(d["width"], 7);
    assert_eq!(d["height"], 6);
    assert_eq!(d["changed_pixels"], 27);
    let g = grid(&f);
    assert_eq!(g.row(1), "..##.##...");
    assert_eq!(g.row(6), "....#.....");
    assert_eq!(g.at(4, 6), rgba("#ff0000"));
    // undo 1回で全部戻る
    ok(&f, &["undo"]);
    assert_eq!(grid(&f).count_opaque(), 0);
}

#[test]
fn draw_grid_skip_rules_clipping_and_row_separators() {
    let dir = TempDir::new().unwrap();
    let f = canvas(&dir, "c.paint", 4, 3);
    ok(&f, &["fill", "--x", "0", "--y", "0", "--color", "#0000ff"]);
    ok(
        &f,
        &["palette", "add", "--name", "ink", "--color", "#000000"],
    );
    // 空白(凡例に無い)と null の文字は描かない、"." は透明で消す。2文字の \n も行区切り。
    // 右端・下端からはみ出す分はクリップ
    let d = ok(
        &f,
        &[
            "draw",
            "grid",
            "--x",
            "1",
            "--y",
            "1",
            "--map",
            "a b.a\\nab",
            "--legend",
            r#"{"a": "ink", "b": null, ".": "transparent"}"#,
        ],
    );
    assert_eq!(d["height"], 2);
    let g = grid(&f);
    let blue = rgba("#0000ff");
    let ink = rgba("#000000");
    assert_eq!(g.at(1, 1), ink);
    assert_eq!(g.at(2, 1), blue); // 空白
    assert_eq!(g.at(3, 1), blue); // null
    assert_eq!(g.at(1, 2), ink);
    assert_eq!(g.at(2, 2), blue); // null
                                  // 末尾改行は空行にならない
    let d = ok(
        &f,
        &[
            "draw",
            "grid",
            "--x",
            "0",
            "--y",
            "0",
            "--map",
            "a\n",
            "--legend",
            r#"{"a": "ink"}"#,
        ],
    );
    assert_eq!(d["height"], 1);
}

#[test]
fn draw_grid_rejects_unknown_characters_without_drawing() {
    let dir = TempDir::new().unwrap();
    let f = canvas(&dir, "c.paint", 4, 4);
    let (success, json) = paint(
        &f,
        &[
            "draw",
            "grid",
            "--x",
            "0",
            "--y",
            "0",
            "--map",
            "##\n#?",
            "--legend",
            r##"{"#": "#ff0000"}"##,
        ],
    );
    assert!(!success);
    assert_eq!(json["error"]["code"], "INVALID_ARGUMENT");
    let message = json["error"]["message"].as_str().unwrap();
    assert!(message.contains("'?' at row 1, column 1"), "{message}");
    assert_eq!(grid(&f).count_opaque(), 0);
    // 凡例のキーは1文字。不正な JSON も JSON のエラー応答で返る
    assert_eq!(
        err_code(&f, &["get", "grid", "--legend", r##"{"ab": "#ff0000"}"##]),
        "INVALID_ARGUMENT"
    );
    assert_eq!(
        err_code(
            &f,
            &["draw", "grid", "--x", "0", "--y", "0", "--map", "#", "--legend", "{oops"]
        ),
        "INVALID_ARGUMENT"
    );
}

#[test]
fn draw_grid_in_batch_accepts_json_legend() {
    let dir = TempDir::new().unwrap();
    let f = canvas(&dir, "c.paint", 4, 2);
    let ops = dir.path().join("ops.json");
    std::fs::write(
        &ops,
        json!([{ "command": "draw.grid", "args": {
            "x": 0, "y": 0, "map": "#.\n.#", "legend": { "#": "#00ff00", ".": "transparent" }
        }}])
        .to_string(),
    )
    .unwrap();
    ok(&f, &["batch", s(&ops)]);
    let g = grid(&f);
    assert_eq!(g.row(0), "#...");
    assert_eq!(g.row(1), ".#..");
}

fn get(f: &Path, extra: &[&str]) -> Value {
    let mut args = vec!["get", "grid"];
    args.extend_from_slice(extra);
    ok(f, &args)
}

#[test]
fn get_grid_dumps_rows_and_legend() {
    let dir = TempDir::new().unwrap();
    let f = canvas(&dir, "c.paint", 4, 3);
    ok(
        &f,
        &["palette", "add", "--name", "skin", "--color", "#ffcc99"],
    );
    ok(
        &f,
        &[
            "draw", "rect", "--x", "0", "--y", "0", "--width", "3", "--height", "2", "--color",
            "skin", "--fill",
        ],
    );
    ok(
        &f,
        &[
            "draw", "pixel", "--x", "1", "--y", "1", "--color", "#112233",
        ],
    );
    let d = get(&f, &[]);
    assert_eq!(d["target"], "composite");
    assert_eq!(
        (d["width"].as_u64(), d["height"].as_u64()),
        (Some(4), Some(3))
    );
    // パレット名の頭文字 s、透明は "."、名前の無い色は自動割り当て(最初の候補 #)
    assert_eq!(d["rows"], json!(["sss.", "s#s.", "...."]));
    assert_eq!(
        d["legend"],
        json!({ "s": "skin", ".": "transparent", "#": "#112233ff" })
    );
    let skin = d["colors"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["char"] == "s")
        .unwrap()
        .clone();
    assert_eq!(skin["count"], 5);
    assert_eq!(skin["palette_name"], "skin");

    // region / 矩形での切り出し、レイヤー指定
    ok(
        &f,
        &[
            "region", "define", "--name", "face", "--x", "1", "--y", "0", "--width", "2",
            "--height", "2",
        ],
    );
    assert_eq!(get(&f, &["--region", "face"])["rows"], json!(["ss", "#s"]));
    assert_eq!(
        get(
            &f,
            &["--x", "2", "--y", "1", "--width", "2", "--height", "1"]
        )["rows"],
        json!(["s."])
    );
    ok(&f, &["layer", "add", "--name", "empty"]);
    assert_eq!(get(&f, &["--layer", "empty"])["rows"][0], "....");

    // 凡例で文字を指定すると、その文字が使われる
    let d = get(&f, &["--legend", r#"{"O": "skin", "_": "transparent"}"#]);
    assert_eq!(d["rows"][0], "OOO_");
}

#[test]
fn get_grid_errors() {
    let dir = TempDir::new().unwrap();
    let f = canvas(&dir, "c.paint", 200, 100);
    assert_eq!(err_code(&f, &["get", "grid"]), "INVALID_ARGUMENT"); // 20000 セル > 上限
    assert_eq!(
        err_code(
            &f,
            &["get", "grid", "--x", "190", "--y", "0", "--width", "20", "--height", "2"]
        ),
        "OUT_OF_BOUNDS"
    );
    assert_eq!(
        err_code(&f, &["get", "grid", "--x", "0", "--y", "0", "--width", "2"]),
        "INVALID_ARGUMENT"
    );
    ok(
        &f,
        &[
            "region", "define", "--name", "r", "--x", "0", "--y", "0", "--width", "2", "--height",
            "2",
        ],
    );
    assert_eq!(
        err_code(
            &f,
            &[
                "get", "grid", "--region", "r", "--x", "0", "--y", "0", "--width", "2", "--height",
                "2"
            ]
        ),
        "INVALID_ARGUMENT"
    );
    assert_eq!(
        err_code(&f, &["get", "grid", "--region", "nope"]),
        "UNKNOWN_REGION"
    );
}

#[test]
fn get_grid_output_round_trips_through_draw_grid() {
    let dir = TempDir::new().unwrap();
    let src = canvas(&dir, "src.paint", 12, 10);
    ok(
        &src,
        &[
            "draw", "ellipse", "--x", "1", "--y", "1", "--width", "9", "--height", "7", "--color",
            "#ffcc99", "--fill", "--stroke", "#202020",
        ],
    );
    ok(
        &src,
        &[
            "draw", "gradient", "--x", "0", "--y", "8", "--width", "12", "--height", "2", "--from",
            "#000000", "--to", "#00ff00", "--axis", "h",
        ],
    );
    ok(
        &src,
        &[
            "draw",
            "pixel",
            "--x",
            "4",
            "--y",
            "3",
            "--color",
            "#ffffff80",
        ],
    );
    let d = get(&src, &[]);
    let map = d["rows"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| r.as_str().unwrap())
        .collect::<Vec<_>>()
        .join("\n");
    let legend = d["legend"].to_string();

    let dst = canvas(&dir, "dst.paint", 12, 10);
    ok(
        &dst,
        &[
            "draw", "grid", "--x", "0", "--y", "0", "--map", &map, "--legend", &legend,
        ],
    );
    assert_eq!(grid(&dst).px, grid(&src).px);
}

/// 対称描画(--mirror-x / --mirror-y)。失敗モード: 鏡像側で空白・null の下地まで消す、
/// transparent の消去が鏡像側に効かない、軸をまたぐ行で鏡像が本体を上書きする、undo が2段になる、batch で受け付けない。
#[test]
fn draw_grid_mirror_draws_symmetric_motif() {
    let dir = TempDir::new().unwrap();
    let f = canvas(&dir, "c.paint", 8, 4);
    ok(&f, &["fill", "--x", "0", "--y", "0", "--color", "#0000ff"]);
    // 左半分だけ描く。行0: 赤・空白(下地)・null(下地)・透明(消す)。行1は軸をまたぐ6文字で、右側は本体が優先される
    let d = ok(
        &f,
        &[
            "draw",
            "grid",
            "--x",
            "0",
            "--y",
            "0",
            "--map",
            "r n.\nrrrrgg",
            "--legend",
            r##"{"r": "#ff0000", "g": "#00ff00", "n": null, ".": "transparent"}"##,
            "--mirror-x",
        ],
    );
    assert_eq!(d["mirror"]["x"], 3.5);
    let r = rgba("#ff0000");
    let g = rgba("#00ff00");
    let b = rgba("#0000ff");
    let t = [0, 0, 0, 0];
    let px = grid(&f);
    let row = |y: u32| (0..8).map(|x| px.at(x, y)).collect::<Vec<_>>();
    assert_eq!(row(0), vec![r, b, b, t, t, b, b, r]);
    // 本体: x0-3 赤, x4-5 緑。鏡像は x7-4 へ赤、x3-2 へ緑だが、本体が描いた x2-5 は本体の色のまま。
    // 鏡像だけが届く x6, x7 は赤
    assert_eq!(row(1), vec![r, r, r, r, g, g, r, r]);
    assert_eq!(row(2), vec![b; 8]);
    // 応答の changed_pixels は両側の合計: 行0 で赤2 + 透明2、行1 で 8
    assert_eq!(d["changed_pixels"], 12);

    // get grid で書き出すと行0は左右対称の文字列になる
    let rows = ok(
        &f,
        &[
            "get", "grid", "--x", "0", "--y", "0", "--width", "8", "--height", "1",
        ],
    )["rows"]
        .clone();
    let s0 = rows[0].as_str().unwrap();
    assert_eq!(s0, s0.chars().rev().collect::<String>());

    ok(&f, &["undo"]);
    assert_eq!(grid(&f).at(7, 0), b);
    assert_eq!(grid(&f).at(0, 0), b);

    // 上下対称の併用と batch の JSON 形式
    let ops = dir.path().join("ops.json");
    std::fs::write(
        &ops,
        json!([{ "command": "draw.grid", "args": {
            "x": 0, "y": 0, "map": "r", "legend": { "r": "#ff0000" }, "mirror_x": true, "mirror_y": 1.5
        }}])
        .to_string(),
    )
    .unwrap();
    ok(&f, &["batch", s(&ops)]);
    let px = grid(&f);
    for (x, y) in [(0, 0), (7, 0), (0, 3), (7, 3)] {
        assert_eq!(px.at(x, y), r, "({x}, {y})");
    }
}

/// --hex: パレット名を使った凡例は、パレットの無い別キャンバスでは解決できない(UNKNOWN_COLOR)。
/// --hex で書き出した凡例なら、そのまま別キャンバスへ移して同じ絵になる。
#[test]
fn get_grid_hex_legend_transfers_to_canvas_without_palette() {
    let dir = TempDir::new().unwrap();
    let src = canvas(&dir, "src.paint", 4, 2);
    ok(
        &src,
        &["palette", "add", "--name", "skin", "--color", "#ffcc99"],
    );
    ok(
        &src,
        &[
            "draw", "rect", "--x", "0", "--y", "0", "--width", "3", "--height", "2", "--color",
            "skin", "--fill",
        ],
    );
    ok(
        &src,
        &[
            "draw",
            "pixel",
            "--x",
            "1",
            "--y",
            "1",
            "--color",
            "#11223380",
        ],
    );

    let named = get(&src, &[]);
    assert_eq!(named["legend"]["s"], "skin");
    let d = get(&src, &["--hex"]);
    // 文字の割り当てと rows は --hex の有無で変わらない。色の表記だけが変わる
    assert_eq!(d["rows"], named["rows"]);
    assert_eq!(d["legend"]["s"], "#ffcc99ff");
    assert_eq!(d["legend"]["."], "transparent");
    let skin = d["colors"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["char"] == "s")
        .unwrap()
        .clone();
    assert_eq!(skin["palette_name"], "skin");

    let join = |v: &Value| {
        v["rows"]
            .as_array()
            .unwrap()
            .iter()
            .map(|r| r.as_str().unwrap())
            .collect::<Vec<_>>()
            .join("\n")
    };
    let dst = canvas(&dir, "dst.paint", 4, 2);
    assert_eq!(
        err_code(
            &dst,
            &[
                "draw",
                "grid",
                "--x",
                "0",
                "--y",
                "0",
                "--map",
                &join(&named),
                "--legend",
                &named["legend"].to_string()
            ]
        ),
        "UNKNOWN_COLOR"
    );
    ok(
        &dst,
        &[
            "draw",
            "grid",
            "--x",
            "0",
            "--y",
            "0",
            "--map",
            &join(&d),
            "--legend",
            &d["legend"].to_string(),
        ],
    );
    assert_eq!(grid(&dst).px, grid(&src).px);
}
