//! 深度付きレイヤー(issue #40)の E2E。
//! 実装前に洗い出した失敗モード:
//! 描く順番で遮蔽が変わる、壁と同じ深度の窓が欠ける、隠れた操作に気づけない、
//! undo で色と深度が食い違う、保存し直すと深度が消える、深度の無い操作が混ざって食い違う、
//! 半透明が後から描く奥の物を遮る、定義の中の深度が配置で失われる、既存ファイルの形式が変わる。
//!
//! 街の場面は、確認用に `target/tmp/depth_city.png`(絵)と `depth_city_depth.png`(深度)を残す。

mod common;

use common::*;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use tempfile::TempDir;

const RED: &str = "#ff0000";
const BLUE: &str = "#0000ff";
const GREEN: &str = "#00ff00";

/// 深度付きレイヤー `scene` を持つキャンバス。
fn canvas(dir: &TempDir, name: &str, width: &str, height: &str) -> PathBuf {
    let file = dir.path().join(name);
    ok(&file, &["new", "--width", width, "--height", height]);
    ok(
        &file,
        &["layer", "add", "--name", "scene", "--depth-buffer"],
    );
    file
}

fn rect(file: &Path, x: &str, color: &str, extra: &[&str]) -> Value {
    let mut args = vec![
        "draw", "rect", "--x", x, "--y", "0", "--width", "4", "--height", "4", "--color", color,
        "--fill",
    ];
    args.extend(extra);
    ok(file, &args)
}

fn batch(file: &Path, ops: &[Value]) -> Value {
    let script = file.with_extension("ops.json");
    std::fs::write(&script, json!(ops).to_string()).unwrap();
    ok(file, &["batch", script.to_str().unwrap()])
}

fn depth_at(file: &Path, x: &str, y: &str) -> Value {
    ok(
        file,
        &["get", "pixel", "--x", x, "--y", y, "--layer", "scene"],
    )["depth"]
        .clone()
}

// ---- クォータービューの街 ----

/// 地面の座標 (X, Y) と高さ Z を画面へ写す(2:1 の平行投影)。深度は X + Y。
fn screen(x: f64, y: f64, z: f64) -> (f64, f64) {
    (80.0 + (x - y) * 8.0, 20.0 + (x + y) * 4.0 - z * 8.0)
}

type Corner = (f64, f64, f64);

/// 面を塗る操作。深度は `plane` の3点(面と同じ平面の点)で決め、`nearer` だけ手前にする。
fn face(corners: [Corner; 4], plane: [Corner; 3], nearer: f64, color: &str) -> Value {
    let points: Vec<String> = corners
        .iter()
        .map(|&(x, y, z)| {
            let (sx, sy) = screen(x, y, z);
            format!("{sx},{sy}")
        })
        .collect();
    let depth: Vec<String> = plane
        .iter()
        .map(|&(x, y, z)| {
            let (sx, sy) = screen(x, y, z);
            format!("{sx},{sy},{}", x + y + nearer)
        })
        .collect();
    json!({ "command": "draw.polygon", "args": {
        "points": points.join(" "), "depth": depth.join(" "), "color": color, "fill": true } })
}

/// 見える3面(左の壁・右の壁・屋根)を持つ箱。稜線の画素は半画素ずれて壁と屋根の深度が前後するので、
/// 屋根を少しだけ手前にして、稜線を屋根の色に揃える。
fn block((x0, y0, x1, y1): (f64, f64, f64, f64), h: f64, colors: [&str; 3]) -> Vec<Value> {
    let left = [(x0, y1, 0.0), (x1, y1, 0.0), (x0, y1, h)];
    let right = [(x1, y0, 0.0), (x1, y1, 0.0), (x1, y0, h)];
    let roof = [(x0, y0, h), (x1, y0, h), (x0, y1, h)];
    vec![
        face(
            [left[0], left[1], (x1, y1, h), left[2]],
            left,
            0.0,
            colors[0],
        ),
        face(
            [right[0], right[1], (x1, y1, h), right[2]],
            right,
            0.0,
            colors[1],
        ),
        face(
            [roof[0], roof[1], (x1, y1, h), roof[2]],
            roof,
            0.2,
            colors[2],
        ),
    ]
}

const WINDOW: &str = "#ffe080";
const BACK_CAR: [&str; 3] = ["#a02020", "#801818", "#d03030"];
const FRONT_CAR: [&str; 3] = ["#2040a0", "#183080", "#3060d0"];

/// 場面の物。奥から手前の順に並べてあり、1つの物の中の操作は並び順に意味がある(壁の後に窓)。
fn city() -> Vec<Vec<Value>> {
    let ground = vec![json!({ "command": "draw.rect", "args": {
        "x": 0, "y": 0, "width": 160, "height": 120, "color": "#607060", "fill": true,
        "depth": "0,20,-0.5 100,20,-0.5 0,24,0.5" } })];
    let mut building = block((0.0, 2.0, 8.0, 4.0), 3.0, ["#b0a090", "#908070", "#d0c8c0"]);
    // 窓の4隅は画素に合わない位置に置く。深度は壁と同じ平面で指定する
    let wall = [(0.0, 4.0, 0.0), (8.0, 4.0, 0.0), (0.0, 4.0, 3.0)];
    for i in 0..5 {
        let x = 0.63 + i as f64 * 1.47;
        building.push(face(
            [
                (x, 4.0, 1.1),
                (x + 0.8, 4.0, 1.1),
                (x + 0.8, 4.0, 2.3),
                (x, 4.0, 2.3),
            ],
            wall,
            0.0,
            WINDOW,
        ));
    }
    let (tx, ty) = screen(3.0, 6.0, 0.0);
    let tree = vec![
        json!({ "command": "draw.rect", "args": {
            "x": tx - 1.0, "y": ty - 12.0, "width": 3, "height": 13, "color": "#604020",
            "fill": true, "depth": 9 } }),
        json!({ "command": "draw.ellipse", "args": {
            "x": tx - 8.0, "y": ty - 26.0, "width": 17, "height": 17, "color": "#208030",
            "fill": true, "depth": 9 } }),
    ]
    .into_iter()
    .map(|mut op| {
        // 座標の引数は整数
        for key in ["x", "y"] {
            op["args"][key] = json!(op["args"][key].as_f64().unwrap() as i64);
        }
        op
    })
    .collect();
    vec![
        ground,
        block((6.0, 0.0, 7.0, 1.0), 0.8, BACK_CAR),
        building,
        block((1.0, 5.0, 2.0, 6.0), 0.8, FRONT_CAR),
        tree,
    ]
}

/// `order` の順に街を描く。`depth` なら深度付きレイヤーに、そうでなければ深度を除いて通常のレイヤーに描く。
fn draw_city(dir: &TempDir, name: &str, order: &[usize], depth: bool) -> PathBuf {
    let file = dir.path().join(name);
    ok(&file, &["new", "--width", "160", "--height", "120"]);
    let objects = city();
    let mut ops = vec![json!({ "command": "layer.add",
        "args": { "name": "scene", "depth_buffer": depth } })];
    for &i in order {
        ops.extend(objects[i].iter().cloned());
    }
    if !depth {
        for op in &mut ops {
            op["args"].as_object_mut().unwrap().remove("depth");
        }
    }
    batch(&file, &ops);
    file
}

#[test]
fn city_is_the_same_in_any_order() {
    let dir = TempDir::new().unwrap();
    let objects = city();
    let owner = |px: [u8; 4]| {
        objects.iter().position(|ops| {
            ops.iter()
                .any(|op| rgba(op["args"]["color"].as_str().unwrap()) == px)
        })
    };
    // 正解: 奥から手前へ正しい順番で重ね描きした絵
    let painter = grid(&draw_city(&dir, "painter.paint", &[0, 1, 2, 3, 4], false));
    let windows = painter.px.iter().filter(|p| **p == rgba(WINDOW)).count();
    assert!(windows > 200, "{windows}");

    for (i, order) in [
        [0, 1, 2, 3, 4],
        [4, 3, 2, 1, 0],
        [2, 4, 0, 3, 1],
        [3, 1, 4, 2, 0],
        [1, 0, 3, 4, 2],
    ]
    .iter()
    .enumerate()
    {
        let file = draw_city(&dir, &format!("city{i}.paint"), order, true);
        let got = grid(&file);
        let wrong = (0..got.px.len())
            .filter(|&i| got.px[i] != painter.px[i])
            .count();
        assert_eq!(wrong, 0, "order {order:?}");
    }

    // 場面が検証になっていること: 奥の車は一部だけ隠れ、手前の車は木にだけ隠れ、深度なしの逆順では壊れる
    let alone = |i: usize, name: &str| grid(&draw_city(&dir, name, &[i], false));
    let visible = |car: &Grid| {
        (0..car.px.len())
            .filter(|&i| car.px[i][3] > 0 && painter.px[i] == car.px[i])
            .count()
    };
    let (back, front) = (alone(1, "back.paint"), alone(3, "front.paint"));
    let shown = visible(&back);
    assert!(shown > 0 && shown < back.count_opaque(), "{shown}");
    for (x, y) in front.opaque_points() {
        let o = owner(painter.at(x, y));
        assert!(matches!(o, Some(3 | 4)), "({x}, {y}): {o:?}");
    }
    let reversed = grid(&draw_city(&dir, "reversed.paint", &[0, 4, 3, 2, 1], false));
    assert_ne!(reversed.px, painter.px);

    let artifacts = Path::new(env!("CARGO_TARGET_TMPDIR"));
    let file = dir.path().join("city1.paint");
    for (name, extra) in [
        ("depth_city.png", None),
        ("depth_city_depth.png", Some("--depth")),
    ] {
        let out = artifacts.join(name);
        let mut args = vec!["preview", "--output", out.to_str().unwrap(), "--scale", "4"];
        args.extend(extra);
        ok(&file, &args);
    }
}

// ---- 比較の規則 ----

#[test]
fn nearer_pixels_win_and_later_wins_ties() {
    let dir = TempDir::new().unwrap();
    let file = canvas(&dir, "p.paint", "12", "4");
    rect(&file, "2", RED, &["--depth", "5"]);

    // 奥: 重なった 2x4 は隠れ、はみ出した分だけ描かれる
    let d = rect(&file, "0", BLUE, &["--depth", "-3"]);
    assert_eq!(
        (&d["changed_pixels"], &d["hidden_pixels"]),
        (&json!(8), &json!(8))
    );
    // 同じ深度: 後から描いた方が勝つ
    let d = rect(&file, "4", GREEN, &["--depth", "5"]);
    assert_eq!(
        (&d["changed_pixels"], &d["hidden_pixels"]),
        (&json!(16), &json!(0))
    );
    let g = grid(&file);
    for (x, color) in [
        (0, BLUE),
        (1, BLUE),
        (2, RED),
        (3, RED),
        (4, GREEN),
        (7, GREEN),
    ] {
        assert_eq!(g.at(x, 1), rgba(color), "x={x}");
    }
    assert_eq!(depth_at(&file, "0", "0"), -3.0);
    assert_eq!(depth_at(&file, "11", "0"), Value::Null);

    // 同じ色でも深度が変われば、batch の要約で「効かなかった操作」に数えない
    let op = |depth: i32| {
        json!({ "command": "draw.rect", "args": { "x": 4, "y": 0, "width": 4, "height": 4,
            "color": GREEN, "fill": true, "depth": depth } })
    };
    let script = dir.path().join("s.json");
    std::fs::write(&script, json!([op(6), op(1)]).to_string()).unwrap();
    let s = ok(&file, &["--summary", "batch", script.to_str().unwrap()]);
    assert_eq!(
        s["no_effect"],
        json!([{ "index": 1, "command": "draw.rect" }])
    );

    let a = ok(&file, &["analyze", "--layer", "scene"]);
    assert_eq!(a["depth"], json!({ "min": -3.0, "max": 6.0, "pixels": 32 }));
    let a = ok(
        &file,
        &[
            "analyze", "--layer", "scene", "--region", "0,0,2,4", "--fields", "depth",
        ],
    );
    assert_eq!(
        a,
        json!({ "depth": { "min": -3.0, "max": -3.0, "pixels": 8 } })
    );

    // 深度の表示: 手前ほど明るく、描かれていない画素は透明
    let out = dir.path().join("d.png");
    ok(
        &file,
        &[
            "preview",
            "--depth",
            "--scale",
            "1",
            "--output",
            out.to_str().unwrap(),
        ],
    );
    let (_, _, px) = read_png(&out);
    assert!(px[0][0] < px[2][0] && px[2][0] < px[4][0], "{px:?}");
    assert_eq!((px[4], px[11][3]), ([255; 4], 0));
}

#[test]
fn every_drawing_operation_takes_depth() {
    let dir = TempDir::new().unwrap();
    let file = canvas(&dir, "p.paint", "16", "16");
    let other = dir.path().join("other.paint");
    ok(
        &other,
        &["new", "--width", "4", "--height", "4", "--background", RED],
    );
    let other = other.to_str().unwrap();
    // 左半分を手前の壁でふさぐ。どの操作も左は隠れ、右だけに描かれる
    let wall = [
        "draw", "rect", "--x", "0", "--y", "0", "--width", "8", "--height", "16", "--color", BLUE,
        "--fill", "--depth", "10",
    ];
    let ops: [&[&str]; 11] = [
        &[
            "draw",
            "pixel",
            "--x",
            "8",
            "--y",
            "4",
            "--mirror-x",
            "--color",
            RED,
        ],
        &[
            "draw", "line", "--x1", "0", "--y1", "4", "--x2", "15", "--y2", "4", "--color", RED,
        ],
        &[
            "draw", "rect", "--x", "2", "--y", "2", "--width", "12", "--height", "4", "--color",
            RED,
        ],
        &[
            "draw", "ellipse", "--x", "2", "--y", "2", "--width", "12", "--height", "8", "--color",
            RED, "--fill", "--stroke", GREEN,
        ],
        &[
            "draw",
            "polygon",
            "--points",
            "1,1 14,1 8,12",
            "--color",
            RED,
            "--fill",
        ],
        &["draw", "curve", "--points", "0,0 8,15 15,0", "--color", RED],
        &[
            "draw", "text", "--x", "2", "--y", "2", "--text", "HH", "--color", RED,
        ],
        &[
            "draw", "gradient", "--x", "0", "--y", "0", "--width", "16", "--height", "4", "--from",
            RED, "--to", GREEN,
        ],
        &[
            "draw",
            "grid",
            "--x",
            "6",
            "--y",
            "0",
            "--map",
            "####",
            "--legend",
            r##"{"#":"#ff0000"}"##,
        ],
        &[
            "draw",
            "scatter",
            "--stamp",
            "#",
            "--legend",
            r##"{"#":"#ff0000"}"##,
            "--grid",
            "2,2",
        ],
        &["stamp", "--from", other, "--x", "6", "--y", "0"],
    ];
    for op in ops {
        ok(&file, &wall);
        let mut args = op.to_vec();
        args.extend(["--depth", "3"]);
        let d = ok(&file, &args);
        assert!(
            d["hidden_pixels"].as_u64() > Some(0) && d["changed_pixels"].as_u64() > Some(0),
            "{op:?}: {d}"
        );
        let g = grid(&file);
        for (x, y) in g.opaque_points() {
            assert_eq!(g.at(x, y) == rgba(BLUE), x < 8, "{op:?} ({x}, {y})");
        }
        ok(&file, &["undo", "--steps", "2"]);
        assert_eq!(grid(&file).count_opaque(), 0, "{op:?}");
        assert_eq!(depth_at(&file, "8", "4"), Value::Null, "{op:?}");

        // 深度を付け忘れたらエラー
        assert_eq!(err_code(&file, op), "INVALID_ARGUMENT", "{op:?}");
    }

    // fill は塗る範囲を色で決め、その中で手前の画素だけを残す
    ok(&file, &wall);
    let d = ok(
        &file,
        &[
            "fill", "--x", "9", "--y", "9", "--color", RED, "--depth", "3",
        ],
    );
    assert_eq!(d["changed_pixels"], 128);
    let d = ok(
        &file,
        &[
            "fill", "--x", "1", "--y", "1", "--color", RED, "--depth", "3",
        ],
    );
    assert_eq!(
        (&d["changed_pixels"], &d["hidden_pixels"]),
        (&json!(0), &json!(128))
    );
}

#[test]
fn mirrored_drawing_mirrors_the_depth() {
    let dir = TempDir::new().unwrap();
    let file = canvas(&dir, "p.paint", "16", "4");
    // 右へ行くほど手前になる面を、左右対称に描く
    let d = rect(
        &file,
        "2",
        RED,
        &["--depth", "0,0,0 10,0,10 0,10,0", "--mirror-x"],
    );
    assert_eq!(d["changed_pixels"], 32);
    for (x, mx) in [("2", "13"), ("5", "10")] {
        assert_eq!(depth_at(&file, x, "1"), x.parse::<f64>().unwrap());
        assert_eq!(depth_at(&file, mx, "1"), x.parse::<f64>().unwrap());
    }
}

#[test]
fn translucent_colors_are_tested_but_do_not_occlude() {
    let dir = TempDir::new().unwrap();
    let file = canvas(&dir, "p.paint", "12", "4");
    rect(&file, "0", RED, &["--depth", "5"]);
    // 手前の物には隠れる
    let d = rect(&file, "0", "#ffffff80", &["--depth", "1", "--blend"]);
    assert_eq!(d["hidden_pixels"], 16);
    // 手前に重ねても深度は変わらず、後から描く不透明な物を遮らない
    let d = rect(&file, "0", "#ffffff80", &["--depth", "9", "--blend"]);
    assert_eq!(
        (&d["changed_pixels"], &d["depth_changed_pixels"]),
        (&json!(16), &json!(0))
    );
    assert_eq!(depth_at(&file, "0", "0"), 5.0);
    let tinted = grid(&file).at(0, 0);
    assert!(
        tinted[0] == 255 && (100..160).contains(&tinted[1]),
        "{tinted:?}"
    );
    rect(&file, "0", BLUE, &["--depth", "6"]);
    assert_eq!(grid(&file).at(0, 0), rgba(BLUE));
}

// ---- 深度付きレイヤーの管理 ----

#[test]
fn operations_that_would_desync_depth_are_rejected() {
    let dir = TempDir::new().unwrap();
    let file = canvas(&dir, "p.paint", "12", "4");
    rect(&file, "0", RED, &["--depth", "5"]);
    let before = std::fs::read(&file).unwrap();
    let area = ["--x", "0", "--y", "0", "--width", "4", "--height", "4"];
    let with = |head: &[&'static str], tail: &[&'static str]| [head, &area, tail].concat();
    let rejected: Vec<Vec<&str>> = vec![
        with(&["region", "move"], &["--to-x", "4", "--to-y", "0"]),
        with(&["region", "copy"], &["--to-x", "4", "--to-y", "0"]),
        with(&["region", "mirror", "--axis", "h"], &[]),
        with(&["region", "rotate", "--degrees", "90"], &[]),
        with(
            &["region", "scale"],
            &[
                "--to-x",
                "4",
                "--to-y",
                "0",
                "--to-width",
                "2",
                "--to-height",
                "2",
            ],
        ),
        vec![
            "region", "warp", "--x", "2", "--y", "2", "--radius", "2", "--dx", "1",
        ],
        vec![
            "region",
            "recolor",
            "--from-color",
            RED,
            "--to-color",
            "transparent",
        ],
        vec!["outline", "--color", BLUE],
        vec![
            "draw",
            "pixel",
            "--x",
            "0",
            "--y",
            "0",
            "--color",
            "transparent",
            "--depth",
            "9",
        ],
        vec![
            "fill",
            "--x",
            "0",
            "--y",
            "0",
            "--color",
            "transparent",
            "--depth",
            "9",
        ],
        // 書式の誤りと、平面が決まらない3点
        vec![
            "draw", "pixel", "--x", "0", "--y", "0", "--color", RED, "--depth", "near",
        ],
        vec![
            "draw",
            "pixel",
            "--x",
            "0",
            "--y",
            "0",
            "--color",
            RED,
            "--depth",
            "0,0,1 1,1,2 2,2,3",
        ],
    ];
    for args in &rejected {
        assert_eq!(err_code(&file, args), "INVALID_ARGUMENT", "{args:?}");
    }
    assert_eq!(std::fs::read(&file).unwrap(), before);

    // 上のレイヤーを合成すると色だけが変わるので、合成先にはできない。合成元にはできる
    ok(&file, &["layer", "add", "--name", "top"]);
    let merge = |from, into| ["layer", "merge", "--name", from, "--into", into];
    assert_eq!(err_code(&file, &merge("top", "scene")), "INVALID_ARGUMENT");
    // 通常のレイヤーには深度を指定できない
    let pixel = [
        "draw", "pixel", "--x", "9", "--y", "0", "--color", RED, "--depth", "1",
    ];
    assert_eq!(err_code(&file, &pixel), "INVALID_ARGUMENT");

    // 色だけの変更はできる
    ok(&file, &["layer", "select", "--name", "scene"]);
    ok(
        &file,
        &[
            "region",
            "recolor",
            "--from-color",
            RED,
            "--to-color",
            GREEN,
        ],
    );
    assert_eq!(depth_at(&file, "0", "0"), 5.0);

    // 深度を外すと通常の編集ができ、undo で深度ごと戻る
    ok(&file, &["layer", "depth-remove", "--name", "scene"]);
    ok(&file, &rejected[0]);
    ok(&file, &["undo", "--steps", "2"]);
    assert_eq!(depth_at(&file, "0", "0"), 5.0);
    ok(&file, &merge("scene", "background"));
}

#[test]
fn history_restores_color_and_depth_together() {
    let dir = TempDir::new().unwrap();
    let file = canvas(&dir, "p.paint", "12", "4");
    rect(&file, "0", RED, &["--depth", "1"]);
    ok(&file, &["checkpoint", "save", "--name", "near1"]);
    rect(&file, "0", BLUE, &["--depth", "9"]);

    ok(&file, &["undo"]);
    assert_eq!(depth_at(&file, "0", "0"), 1.0);
    // 深度が戻っていなければ、深度5の描画は隠れてしまう
    let d = rect(&file, "0", GREEN, &["--depth", "5"]);
    assert_eq!(d["changed_pixels"], 16);
    ok(&file, &["undo"]);
    rect(&file, "0", BLUE, &["--depth", "9"]);
    ok(&file, &["undo"]);
    ok(&file, &["redo"]);
    assert_eq!(depth_at(&file, "0", "0"), 9.0);
    assert_eq!(grid(&file).at(0, 0), rgba(BLUE));
    ok(&file, &["checkpoint", "restore", "--name", "near1"]);
    assert_eq!(depth_at(&file, "0", "0"), 1.0);

    // リセットは範囲の深度だけを戻し、色は残る。その後は奥の深度でも描ける
    let reset = [
        "layer",
        "depth-reset",
        "--name",
        "scene",
        "--region",
        "0,0,2,4",
    ];
    assert_eq!(ok(&file, &reset)["depth_changed_pixels"], 8);
    assert_eq!(grid(&file).at(0, 0), rgba(RED));
    let d = rect(&file, "0", GREEN, &["--depth", "-100"]);
    assert_eq!(
        (&d["changed_pixels"], &d["hidden_pixels"]),
        (&json!(8), &json!(8))
    );

    // 複製したフレームにも深度が付く
    ok(&file, &["frame", "add", "--copy-from", "0"]);
    assert_eq!(depth_at(&file, "0", "0"), -100.0);
}

#[test]
fn files_without_depth_keep_their_format() {
    let dir = TempDir::new().unwrap();
    let file = dir.path().join("plain.paint");
    ok(&file, &["new", "--width", "8", "--height", "4"]);
    let d = rect(&file, "0", RED, &[]);
    assert_eq!(d["changed_pixels"], 16);
    assert_eq!(d.get("hidden_pixels"), None);
    let text = std::fs::read_to_string(&file).unwrap();
    assert!(!text.contains("depth"), "{text}");

    // 長さの合わない深度は読み込み時に分かる
    let file = canvas(&dir, "broken.paint", "8", "4");
    let mut v: Value = serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
    let small = canvas(&dir, "small.paint", "4", "4");
    let s: Value = serde_json::from_slice(&std::fs::read(&small).unwrap()).unwrap();
    v["frames"][0]["layers"][1]["depth"] = s["frames"][0]["layers"][1]["depth"].clone();
    std::fs::write(&file, v.to_string()).unwrap();
    assert_eq!(err_code(&file, &["info"]), "INVALID_FORMAT");
}

// ---- 定義と配置 ----

#[test]
fn placed_definitions_keep_their_inner_depth() {
    let dir = TempDir::new().unwrap();
    let file = canvas(&dir, "p.paint", "40", "8");
    let define = |def: Value| {
        let path = dir.path().join("def.json");
        std::fs::write(&path, def.to_string()).unwrap();
        ok(&file, &["define", "--input", path.to_str().unwrap()]);
    };
    // 右へ行くほど手前の壁と、同じ平面の窓、壁から離れて浮くガラス。わざと窓以外を逆順に描く
    define(
        json!({ "name": "house", "width": 10, "height": 4, "params": { "slope": 8 }, "operations": [
        { "command": "draw.rect", "args": { "x": 0, "y": 0, "width": 8, "height": 4, "fill": true,
            "color": RED, "depth": "0,0,0 8,0,{slope} 0,8,0" } },
        { "command": "draw.rect", "args": { "x": 2, "y": 1, "width": 2, "height": 2, "fill": true,
            "color": BLUE, "depth": "0,0,0 8,0,{slope} 0,8,0" } },
        { "command": "draw.rect", "args": { "x": 0, "y": 0, "width": 8, "height": 4, "fill": true,
            "color": "#123456", "depth": -1 } },
        { "command": "draw.rect", "args": { "x": 8, "y": 0, "width": 2, "height": 4, "fill": true,
            "color": "#ffffff80", "depth": 4 } } ] }),
    );
    define(
        json!({ "name": "row", "width": 20, "height": 4, "operations": [
        { "command": "place", "args": { "name": "house", "x": 0, "y": 0 } },
        { "command": "place", "args": { "name": "house", "x": 10, "y": 0, "depth": 100 } } ] }),
    );
    define(
        json!({ "name": "tree", "width": 2, "height": 8, "operations": [
        { "command": "draw.rect", "args": { "x": 0, "y": 0, "width": 2, "height": 8, "fill": true,
            "color": GREEN } } ] }),
    );
    let place = |name: &str, x: &str, extra: &[&str]| {
        let mut args = vec!["place", "--name", name, "--x", x, "--y", "0"];
        args.extend(extra);
        args.into_iter().map(String::from).collect::<Vec<_>>()
    };
    let run = |args: Vec<String>| ok(&file, &args.iter().map(String::as_str).collect::<Vec<_>>());

    run(place("house", "0", &["--depth", "20"]));
    run(place("house", "10", &["--flip-x"]));
    run(place("row", "20", &["--depth", "1"]));
    let d = |x: u32| depth_at(&file, &x.to_string(), "1");
    let g = grid(&file);
    // ずらした分が足され、反転すると深度も反転する。入れ子の分も足される
    assert_eq!((d(0), d(7)), (json!(20.0), json!(27.0)));
    assert_eq!((d(19), d(12)), (json!(0.0), json!(7.0)));
    assert_eq!((d(27), d(37)), (json!(8.0), json!(108.0)));
    for x in [2, 3, 16, 17, 22, 32] {
        assert_eq!(g.at(x, 1), rgba(BLUE), "window at {x}");
    }
    // 浮いたガラスは深度を残さないが、配置のときは手前の物と比べられる
    assert_eq!((d(8), g.at(8, 1)), (Value::Null, rgba("#ffffff80")));
    run(place("tree", "8", &["--depth", "50"]));
    let data = run(place("house", "0", &["--depth", "20"]));
    assert_eq!(data["hidden_pixels"], 8, "the glass is behind the tree");
    assert_eq!(grid(&file).at(8, 1), rgba(GREEN));

    // 深度を使わない定義は、1枚の絵として一定値か平面で置く。省略と、深度を使う定義への平面はエラー
    run(place("tree", "4", &["--depth", "23,0,23 33,0,33 23,9,23"]));
    assert_eq!(d(4), 24.0, "hidden behind the wall");
    let fails =
        |args: Vec<String>| err_code(&file, &args.iter().map(String::as_str).collect::<Vec<_>>());
    assert_eq!(fails(place("tree", "0", &[])), "INVALID_ARGUMENT");
    let plane = ["--depth", "0,0,0 1,0,1 0,1,0"];
    assert_eq!(fails(place("house", "0", &plane)), "INVALID_ARGUMENT");

    // 通常のレイヤーへ置くと、定義の中の遮蔽だけが効く
    ok(&file, &["layer", "select", "--name", "background"]);
    let data = run(place("house", "0", &[]));
    assert_eq!(
        (&data["changed_pixels"], data.get("hidden_pixels")),
        (&json!(40), None)
    );
}
