//! 操作列の定義と配置(issue #20)の E2E。式の文法は paint-core の単体テストで確かめる。
//! 実装前に洗い出した失敗モード:
//! 再帰の結果が平らに並べた操作列と食い違う、止まらない再帰で落ちる・固まる、失敗した配置が途中まで描かれる、
//! 定義の書き間違いが配置するまで分からない、反転の軸がずれる、描く範囲の外や透明な部分が元の絵を壊す、
//! 配置の場所によってパースが変わる、定義だけが batch の失敗後に残る、元のファイルが変わるとリプレイできない。

mod common;

use std::path::Path;

use common::*;
use serde_json::{json, Value};
use tempfile::TempDir;

fn define(file: &Path, dir: &TempDir, def: &Value) -> Value {
    let input = dir.path().join("def.json");
    std::fs::write(&input, def.to_string()).unwrap();
    ok(file, &["define", "--input", input.to_str().unwrap()])
}

fn define_err(file: &Path, dir: &TempDir, def: &Value) -> String {
    let input = dir.path().join("def.json");
    std::fs::write(&input, def.to_string()).unwrap();
    err_code(file, &["define", "--input", input.to_str().unwrap()])
}

fn pixels(file: &Path, dir: &TempDir) -> impl PartialEq + std::fmt::Debug {
    let png = dir.path().join("out.png");
    ok(file, &["export", "--output", png.to_str().unwrap()]);
    read_png(&png)
}

fn triangle() -> Value {
    json!({
        "name": "tri", "width": "{s}", "height": "{s}", "params": { "s": 64, "n": 3 },
        "operations": [
            { "when": "n == 0", "command": "draw.polygon",
              "args": { "points": "0,{s-1} {s/2},0 {s-1},{s-1}", "color": "#ff0000", "fill": true } },
            { "when": "n > 0", "command": "place",
              "args": { "name": "tri", "x": "{s/4}", "y": 0, "params": { "s": "{s/2}", "n": "{n-1}" } } },
            { "when": "n > 0", "command": "place",
              "args": { "name": "tri", "x": 0, "y": "{s/2}", "params": { "s": "{s/2}", "n": "{n-1}" } } },
            { "when": "n > 0", "command": "place",
              "args": { "name": "tri", "x": "{s/2}", "y": "{s/2}", "params": { "s": "{s/2}", "n": "{n-1}" } } },
        ]
    })
}

/// 同じ図形を、外側のスクリプトのように平らな操作列で並べたもの。
fn flat(x: i64, y: i64, s: i64, n: u32, ops: &mut Vec<Value>) {
    if n == 0 {
        let (r, b, m) = (x + s - 1, y + s - 1, x + s / 2);
        ops.push(json!({ "command": "draw.polygon", "args": {
            "points": format!("{x},{b} {m},{y} {r},{b}"), "color": "#ff0000", "fill": true } }));
        return;
    }
    let h = s / 2;
    flat(x + h / 2, y, h, n - 1, ops);
    flat(x, y + h, h, n - 1, ops);
    flat(x + h, y + h, h, n - 1, ops);
}

#[test]
fn recursion_matches_flat_operations() {
    let dir = TempDir::new().unwrap();
    let file = dir.path().join("a.paint");
    let other = dir.path().join("b.paint");
    for f in [&file, &other] {
        ok(f, &["new", "--width", "128", "--height", "128"]);
    }
    let d = define(&file, &dir, &triangle());
    assert_eq!(d["replaced"], false);
    let place = ["place", "--name", "tri", "--x", "0", "--y", "0", "--params"];
    // 深さは1か所の値だけで変わる
    for (n, placements) in [(2, 13), (5, 364)] {
        let params = json!({ "s": 128, "n": n }).to_string();
        let d = ok(&file, &[&place[..], &[params.as_str()]].concat());
        assert_eq!(d["placements"], placements);
        assert!(d["changed_pixels"].as_u64().unwrap() > 1000);

        let mut ops = Vec::new();
        flat(0, 0, 128, n, &mut ops);
        let script = dir.path().join("flat.json");
        std::fs::write(&script, json!(ops).to_string()).unwrap();
        ok(&other, &["batch", script.to_str().unwrap()]);
        assert_eq!(pixels(&file, &dir), pixels(&other, &dir), "n={n}");
        // 配置は1回の undo で戻り、定義は残る
        for f in [&file, &other] {
            ok(f, &["undo"]);
        }
    }

    // 端数の大きさ・未知の名前・型違いは、何も描かずに失敗する
    let before = pixels(&file, &dir);
    for params in [
        r#"{"s": 100, "n": 4}"#,
        r#"{"size": 8}"#,
        r#"{"n": "3"}"#,
        r#"{"n": -1, "s": 0}"#,
    ] {
        let args = [&place[..], &[params]].concat();
        assert_eq!(err_code(&file, &args), "INVALID_ARGUMENT", "{params}");
    }
    assert_eq!(
        err_code(&file, &["place", "--name", "none", "--x", "0", "--y", "0"]),
        "INVALID_ARGUMENT"
    );
    assert_eq!(pixels(&file, &dir), before);
}

#[test]
fn runaway_recursion_is_stopped() {
    let dir = TempDir::new().unwrap();
    let file = dir.path().join("c.paint");
    ok(&file, &["new", "--width", "64", "--height", "8"]);
    // 自分の右隣へ n 個並べる。深さの上限 64 までは描ける
    let row = |when: &str, copies: usize| {
        let next = json!({ "when": when, "command": "place",
            "args": { "name": "row", "x": 1, "y": 0, "params": { "n": "{n-1}" } } });
        let mut ops = vec![
            json!({ "command": "draw.pixel", "args": { "x": 0, "y": 0, "color": "#0000ff" } }),
        ];
        ops.extend(vec![next; copies]);
        json!({ "name": "row", "width": 64, "height": 1, "params": { "n": 64 }, "operations": ops })
    };
    let place = ["place", "--name", "row", "--x", "0", "--y", "3"];
    define(&file, &dir, &row("n > 1", 1));
    assert_eq!(ok(&file, &place)["changed_pixels"], 64);
    ok(&file, &["undo"]);
    let blank = pixels(&file, &dir);

    for def in [row("n > 0", 1), row("true_ == true_", 1), row("n > 40", 3)] {
        let mut def = def;
        def["params"]["true_"] = json!(true);
        define(&file, &dir, &def);
        assert_eq!(err_code(&file, &place), "INVALID_ARGUMENT");
        assert_eq!(pixels(&file, &dir), blank);
    }
}

#[test]
fn placement_flips_clips_and_keeps_what_is_behind() {
    let dir = TempDir::new().unwrap();
    let file = dir.path().join("c.paint");
    ok(
        &file,
        &[
            "new",
            "--width",
            "16",
            "--height",
            "8",
            "--background",
            "#ffffff",
        ],
    );
    ok(
        &file,
        &["palette", "add", "--name", "blue", "--color", "#0000ff"],
    );
    let mut eye = json!({
        "name": "eye", "width": 4, "height": 3, "params": { "iris": "blue" },
        "operations": [
            { "command": "draw.grid", "args": { "x": 0, "y": 0, "map": "#...\n##..\n....", "legend": { "#": "{iris}", ".": null } } },
            { "command": "draw.pixel", "args": { "x": 1, "y": 0, "color": "#000000" } },
            // 範囲の外へはみ出した分は描かれない
            { "command": "draw.line", "args": { "x1": 0, "y1": 2, "x2": 9, "y2": 2, "color": "#00ff00" } },
        ]
    });
    define(&file, &dir, &eye);
    let color = |x: i64, y: i64| {
        let (x, y) = (x.to_string(), y.to_string());
        ok(&file, &["get", "pixel", "--x", &x, "--y", &y])["color"].clone()
    };
    let (blue, black, white, green, red) = (
        "#0000ffff",
        "#000000ff",
        "#ffffffff",
        "#00ff00ff",
        "#ff0000ff",
    );
    ok(&file, &["place", "--name", "eye", "--x", "2", "--y", "1"]);
    ok(
        &file,
        &[
            "place",
            "--name",
            "eye",
            "--x",
            "8",
            "--y",
            "1",
            "--flip-x",
            "--params",
            r##"{"iris": "#ff0000"}"##,
        ],
    );
    for (x, y, want) in [
        (2, 1, blue),
        (3, 1, black),
        (3, 2, blue),
        (4, 1, white),
        (5, 3, green),
        (6, 3, white),
        (11, 1, red),
        (10, 1, black),
        (10, 2, red),
        (9, 1, white),
        (8, 3, green),
        (7, 3, white),
    ] {
        assert_eq!(color(x, y), want, "{x},{y}");
    }
    ok(
        &file,
        &[
            "place", "--name", "eye", "--x", "-1", "--y", "5", "--flip-y",
        ],
    );
    assert_eq!(color(0, 7), black);
    assert_eq!(color(2, 5), green);

    // 定義を直しても配置済みの絵は変わらず、配置し直すと反映される
    eye["operations"][1]["args"]["color"] = json!("#ff0000");
    assert_eq!(define(&file, &dir, &eye)["replaced"], true);
    assert_eq!(color(3, 1), black);
    ok(&file, &["place", "--name", "eye", "--x", "2", "--y", "1"]);
    assert_eq!(color(3, 1), red);

    // パレットの制約は定義の中の色にも効く
    ok(&file, &["palette", "mode", "--set", "locked"]);
    assert_eq!(
        err_code(&file, &["place", "--name", "eye", "--x", "2", "--y", "1"]),
        "PALETTE_VIOLATION"
    );
}

#[test]
fn space_is_kept_wherever_it_is_placed() {
    let dir = TempDir::new().unwrap();
    let file = dir.path().join("c.paint");
    ok(&file, &["new", "--width", "96", "--height", "64"]);
    ok(
        &file,
        &[
            "perspective",
            "set",
            "--horizon",
            "20",
            "--vp",
            "60",
            "--origin",
            "10,60",
        ],
    );
    define(
        &file,
        &dir,
        &json!({
            "name": "window", "width": 96, "height": 64, "params": { "z": 0 },
            "operations": [{ "command": "draw.polygon", "args": { "color": "#ffff00", "fill": true,
                "space": "0,10,{z} 0,30,{z} 0,30,{z+10} 0,10,{z+10}" } }]
        }),
    );
    let params = ["--params", r#"{"z": 20}"#];
    let space = "0,10,20 0,30,20 0,30,30 0,10,30";
    ok(
        &file,
        &[
            "draw", "polygon", "--space", space, "--color", "#ffff00", "--fill",
        ],
    );
    let want = pixels(&file, &dir);
    for (x, y) in [("0", "0"), ("7", "-5")] {
        ok(&file, &["undo"]);
        ok(
            &file,
            &[
                &["place", "--name", "window", "--x", x, "--y", y][..],
                &params,
            ]
            .concat(),
        );
        assert_eq!(pixels(&file, &dir), want, "{x},{y}");
    }
    let flipped = [
        "place", "--name", "window", "--x", "0", "--y", "0", "--flip-x",
    ];
    assert_eq!(err_code(&file, &flipped), "INVALID_ARGUMENT");
}

#[test]
fn definitions_are_checked_listed_and_logged() {
    let dir = TempDir::new().unwrap();
    let file = dir.path().join("c.paint");
    ok(&file, &["new", "--width", "64", "--height", "64"]);
    let op = |command: &str, args: Value| json!([{ "command": command, "args": args }]);
    let with = |key: &str, value: Value| {
        let mut def = triangle();
        def[key] = value;
        def
    };
    // 書き間違いは登録の時点で分かる
    for def in [
        with("operations", json!([])),
        with("operations", op("layer.add", json!({ "name": "x" }))),
        with(
            "operations",
            op("draw.pixel", json!({ "x": "{t}", "y": 0, "color": "red" })),
        ),
        with(
            "operations",
            op("draw.pixel", json!({ "x": "{s", "y": 0, "color": "red" })),
        ),
        with(
            "operations",
            json!([{ "when": "n", "command": "fill", "args": {} }]),
        ),
        with("params", json!({ "s": 64, "n": null })),
        with("params", json!({ "s": 64, "n": 1, "a b": 1 })),
        with("width", json!(0)),
        with("name", json!("")),
    ] {
        assert_eq!(define_err(&file, &dir, &def), "INVALID_ARGUMENT", "{def}");
    }
    assert_eq!(ok(&file, &["definitions"])["definitions"], json!([]));

    // 1つの定義は、そのまま define に渡せる形で返る
    define(&file, &dir, &triangle());
    let d = ok(&file, &["definitions", "--name", "tri"]);
    assert_eq!(d["definition"], triangle());
    assert_eq!(define(&file, &dir, &d["definition"])["replaced"], true);
    assert_eq!(
        ok(&file, &["info"])["definitions"][0]["params"],
        json!({ "s": 64, "n": 3 })
    );

    // ログには、ファイルの場所ではなく内容が残る
    let log = std::fs::read_to_string(dir.path().join("c.paint.log.jsonl")).unwrap();
    let last = log
        .lines()
        .rfind(|l| l.contains(r#""command":"define""#))
        .unwrap();
    let entry: Value = serde_json::from_str(last).unwrap();
    assert_eq!(entry["args"]["operations"], triangle()["operations"]);

    // batch が失敗すると、その中の定義も戻る
    let mut other = triangle();
    other["name"] = json!("other");
    let script = dir.path().join("ops.json");
    let place = json!({ "command": "place", "args": { "name": "other", "x": 0, "y": 0 } });
    let define_op = json!({ "command": "define", "args": other });
    let write = |ops: Value| std::fs::write(&script, ops.to_string()).unwrap();
    let batch = ["batch", script.to_str().unwrap()];
    write(json!([define_op, place, { "command": "undefine", "args": { "name": "none" } }]));
    assert_eq!(err_code(&file, &batch), "INVALID_ARGUMENT");
    assert_eq!(
        ok(&file, &["definitions"])["definitions"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    write(json!([define_op, place]));
    assert_eq!(ok(&file, &batch)["results"][1]["data"]["placements"], 40);
    ok(&file, &["undefine", "--name", "other"]);
    assert_eq!(
        err_code(&file, &["undefine", "--name", "other"]),
        "INVALID_ARGUMENT"
    );
}
