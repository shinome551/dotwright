//! 散布 `draw scatter`(issue #19)の E2E。
//! 実装前に洗い出した失敗モード:
//! 同じシードで結果が変わる、シードを変えても変わらない、範囲やマスクの外へはみ出す、
//! 自分自身をマスクにすると描きながら範囲が広がる、色の組が文字ごとにばらばらに選ばれる、
//! 回転・反転で型が崩れる、エラー時に途中まで描かれる、置けない数を頼まれて終わらない。

mod common;

use std::path::{Path, PathBuf};

use common::*;
use serde_json::{json, Value};
use tempfile::TempDir;

const CLEAR: [u8; 4] = [0, 0, 0, 0];
const RED: [u8; 4] = [255, 0, 0, 255];
const DARK_RED: [u8; 4] = [128, 0, 0, 255];
const BLUE: [u8; 4] = [0, 0, 255, 255];
const DARK_BLUE: [u8; 4] = [0, 0, 128, 255];

fn canvas(dir: &TempDir, name: &str) -> PathBuf {
    let file = dir.path().join(name);
    ok(&file, &["new", "--width", "48", "--height", "48"]);
    file
}

fn scatter(file: &Path, args: &[&str]) -> Value {
    let mut all = vec!["draw", "scatter"];
    all.extend_from_slice(args);
    ok(file, &all)
}

fn pixels(file: &Path) -> Vec<[u8; 4]> {
    let out = file.with_extension("png");
    ok(file, &["export", "--output", out.to_str().unwrap()]);
    read_png(&out).2
}

#[test]
fn same_seed_reproduces_and_another_seed_differs() {
    let dir = TempDir::new().unwrap();
    let args = |seed: &'static str| {
        [
            "--stamp",
            "##\\n.#",
            "--stamp",
            "#",
            "--legend",
            r##"{"#": "#ff0000|#0000ff", ".": null}"##,
            "--count",
            "40",
            "--rotate",
            "--flip-x",
            "--seed",
            seed,
        ]
    };
    let (a, b, c) = (
        canvas(&dir, "a.paint"),
        canvas(&dir, "b.paint"),
        canvas(&dir, "c.paint"),
    );
    let data = scatter(&a, &args("7"));
    assert_eq!((&data["placed"], &data["seed"]), (&json!(40), &json!(7)));
    let drawn = pixels(&a).iter().filter(|p| **p != CLEAR).count();
    assert_eq!(data["changed_pixels"], drawn);
    scatter(&b, &args("7"));
    scatter(&c, &args("8"));
    assert_eq!(pixels(&a), pixels(&b));
    assert_ne!(pixels(&a), pixels(&c));
    // 1操作として戻る
    ok(&a, &["undo"]);
    assert!(pixels(&a).iter().all(|p| *p == CLEAR));
}

#[test]
fn never_paints_outside_region_and_mask() {
    let dir = TempDir::new().unwrap();
    let file = canvas(&dir, "c.paint");
    let ellipse = [
        "draw", "ellipse", "--x", "8", "--y", "8", "--width", "30", "--height", "30", "--color",
        "#00ff00", "--fill",
    ];
    ok(&file, &ellipse);
    let base = pixels(&file);
    let stamp = [
        "--stamp",
        "#####\\n#####\\n#####",
        "--legend",
        r##"{"#": "#ff0000"}"##,
    ];
    let check = |file: &Path, allowed: &dyn Fn(usize) -> bool| {
        let px = pixels(file);
        let red: Vec<usize> = (0..px.len()).filter(|&i| px[i] == RED).collect();
        assert!(red.len() > 100, "{}", red.len());
        assert!(red.iter().all(|&i| allowed(i)));
    };
    let half = |i: usize| i % 48 < 20;

    // 別レイヤーに描き、楕円の左側だけに収める
    ok(&file, &["checkpoint", "save", "--name", "base"]);
    ok(&file, &["layer", "add", "--name", "leaves"]);
    let mut args = stamp.to_vec();
    args.extend([
        "--density",
        "2",
        "--mask-layer",
        "background",
        "--region",
        "0,0,20,48",
    ]);
    let data = scatter(&file, &args);
    let area = (0..base.len())
        .filter(|&i| half(i) && base[i] != CLEAR)
        .count();
    assert_eq!(data["area_pixels"], area);
    assert_eq!(data["requested"], (2.0 * area as f64 / 15.0).round() as u64);
    check(&file, &|i| half(i) && base[i] != CLEAR);

    // アクティブレイヤー自身をマスクにしても、描く前の形から広がらない
    ok(&file, &["checkpoint", "restore", "--name", "base"]);
    let mut args = stamp.to_vec();
    args.extend(["--count", "200", "--mask-layer", "background"]);
    scatter(&file, &args);
    check(&file, &|i| base[i] != CLEAR);
}

#[test]
fn stamps_keep_shape_and_color_pairs() {
    let dir = TempDir::new().unwrap();
    let file = canvas(&dir, "c.paint");
    // 間隔を空けて重ならないようにし、1つずつ取り出して型と比べる
    scatter(
        &file,
        &[
            "--stamp",
            "##.\\n..o",
            "--legend",
            r##"{"#": "#ff0000|#0000ff", "o": "#800000|#000080", ".": null}"##,
            "--count",
            "30",
            "--spacing",
            "8",
            "--region",
            "4,4,40,40",
            "--rotate",
        ],
    );
    let px = pixels(&file);
    let at = |x: i64, y: i64| {
        if (0..48).contains(&x) && (0..48).contains(&y) {
            px[(y * 48 + x) as usize]
        } else {
            CLEAR
        }
    };
    let mut seen = std::collections::BTreeSet::new();
    for y in 0..48 {
        for x in 0..48 {
            let (main, pair) = match at(x, y) {
                DARK_RED => (RED, "red"),
                DARK_BLUE => (BLUE, "blue"),
                _ => continue,
            };
            // o から見た2つの # の位置。4方向の回転のどれか1つに一致する(鏡像は混ざらない)
            let turns: [[(i64, i64); 2]; 4] = [
                [(-1, -1), (-2, -1)],
                [(1, -1), (1, -2)],
                [(1, 1), (2, 1)],
                [(-1, 1), (-1, 2)],
            ];
            let hits: Vec<usize> = (0..4)
                .filter(|&t| turns[t].iter().all(|(dx, dy)| at(x + dx, y + dy) == main))
                .collect();
            let cut = x < 6 || y < 6 || x > 41 || y > 41;
            assert!(hits.len() == 1 || cut, "({x},{y}) {hits:?}");
            seen.extend(hits.iter().map(|t| format!("turn {t}")));
            seen.insert(pair.into());
        }
    }
    assert_eq!(seen.len(), 6, "全方向・両方の色の組が出る: {seen:?}");
}

#[test]
fn impossible_and_invalid_requests() {
    let dir = TempDir::new().unwrap();
    let file = canvas(&dir, "c.paint");
    let legend = r##"{"#": "#ff0000"}"##;
    // 置ききれない数は、置けた分で止めて知らせる
    let (_, json) = paint(
        &file,
        &[
            "draw",
            "scatter",
            "--stamp",
            "#",
            "--legend",
            legend,
            "--count",
            "100000",
            "--spacing",
            "10",
        ],
    );
    let placed = json["data"]["placed"].as_u64().unwrap();
    assert!((10..60).contains(&placed), "{json}");
    assert!(json.to_string().contains("no room left"), "{json}");
    ok(&file, &["undo"]);

    let cases: [&[&str]; 8] = [
        &["--stamp", "#", "--legend", legend],
        &[
            "--stamp",
            "#",
            "--legend",
            legend,
            "--count",
            "1",
            "--density",
            "1",
        ],
        &["--stamp", "#", "--legend", legend, "--density", "0"],
        &["--stamp", "#", "--legend", legend, "--count", "100001"],
        &[
            "--stamp", "#", "--stamp", "#x", "--legend", legend, "--count", "5",
        ],
        &["--stamp", " ", "--legend", legend, "--count", "5"],
        &[
            "--stamp",
            "#",
            "--legend",
            legend,
            "--count",
            "5",
            "--region",
            "40,40,20,20",
        ],
        &[
            "--stamp",
            "#o",
            "--legend",
            r##"{"#": "#ff0000|#00ff00", "o": "#000001|#000002|#000003"}"##,
            "--count",
            "5",
        ],
    ];
    for args in cases {
        let mut all = vec!["draw", "scatter"];
        all.extend_from_slice(args);
        let code = err_code(&file, &all);
        assert!(!code.is_empty(), "{args:?}");
    }
    assert!(pixels(&file).iter().all(|p| *p == CLEAR));
}

/// 格子配置(模様塗り)。失敗モード: 位相が範囲の左上に引きずられて模様がつながらない、
/// 範囲の端で型が欠ける・抜ける、負の原点やずらしで列が1つ足りない、回転した型が端で抜ける、
/// 升目の選択が塗る範囲で変わる、細かすぎる格子で終わらない。
#[test]
fn grid_tiles_are_aligned_and_seamless() {
    let dir = TempDir::new().unwrap();
    let brick = [
        "--stamp",
        "####.\\n####.\\n.....",
        "--legend",
        r##"{"#": "#ff0000", ".": "#0000ff"}"##,
        "--grid",
        "5,3",
    ];
    for (n, (origin, shift)) in [
        ((0, 0), 0),
        ((2, 1), 0),
        ((0, 0), 2),
        ((-7, -4), -3),
        ((90, 70), 7),
    ]
    .into_iter()
    .enumerate()
    {
        let file = canvas(&dir, &format!("g{n}.paint"));
        let (o, s) = (format!("{},{}", origin.0, origin.1), shift.to_string());
        let mut args = brick.to_vec();
        args.extend(["--origin", &o, "--row-shift", &s]);
        let data = scatter(&file, &args);
        assert_eq!(data["changed_pixels"], 48 * 48);
        assert!(data.get("requested").is_none());
        for (i, px) in pixels(&file).iter().enumerate() {
            let (x, y) = (i as i64 % 48 - origin.0, i as i64 / 48 - origin.1);
            let col = (x - y.div_euclid(3) * shift).rem_euclid(5);
            let want = if col < 4 && y.rem_euclid(3) < 2 {
                RED
            } else {
                BLUE
            };
            assert_eq!(*px, want, "origin {origin:?} shift {shift} pixel {i}");
        }
    }

    // 型・色・向きを混ぜても、一度に塗った結果と範囲を分けて塗った結果が一致する
    let mixed = [
        "--stamp",
        "##o\\n#..",
        "--stamp",
        "ooo",
        "--legend",
        r##"{"#": "#ff0000|#0000ff", "o": "#800000|#000080", ".": null}"##,
        "--grid",
        "4,4",
        "--row-shift",
        "1",
        "--rotate",
        "--flip-x",
        "--seed",
        "9",
    ];
    let (whole, parts) = (canvas(&dir, "whole.paint"), canvas(&dir, "parts.paint"));
    scatter(&whole, &mixed);
    for region in ["0,0,17,48", "17,0,31,21", "17,21,31,27"] {
        let mut args = mixed.to_vec();
        args.extend(["--region", region]);
        scatter(&parts, &args);
    }
    let px = pixels(&whole);
    assert_eq!(px, pixels(&parts));
    for c in [CLEAR, RED, BLUE, DARK_RED, DARK_BLUE] {
        assert!(px.contains(&c), "{c:?}");
    }

    // 空の型を混ぜると、その升目は下地のまま空く
    let gaps = canvas(&dir, "gaps.paint");
    let legend = r##"{"#": "#ff0000", ".": null}"##;
    let data = scatter(
        &gaps,
        &[
            "--stamp", "#", "--stamp", ".", "--legend", legend, "--grid", "2,2",
        ],
    );
    let placed = data["placed"].as_u64().unwrap();
    assert_eq!(data["changed_pixels"], placed);
    assert!((200..376).contains(&placed), "576升の約半分: {placed}");

    // マスクの外には描かず、併用できない指定と細かすぎる格子は断る
    let file = canvas(&dir, "m.paint");
    ok(
        &file,
        &[
            "draw", "ellipse", "--x", "5", "--y", "5", "--width", "20", "--height", "20",
            "--color", "#00ff00", "--fill",
        ],
    );
    let base = pixels(&file);
    let mut args = brick.to_vec();
    args.extend(["--mask-layer", "background"]);
    scatter(&file, &args);
    for (a, b) in base.iter().zip(pixels(&file)) {
        assert_eq!(*a == CLEAR, b == CLEAR);
        assert_ne!(b, [0, 255, 0, 255]);
    }
    let base = [
        "draw",
        "scatter",
        "--stamp",
        "#",
        "--legend",
        r##"{"#": "#ff0000"}"##,
    ];
    let cases: [&[&str]; 8] = [
        &["--grid", "4,4", "--count", "3"],
        &["--grid", "4,4", "--density", "1"],
        &["--grid", "4,4", "--spacing", "2"],
        &["--count", "3", "--origin", "1,1"],
        &["--count", "3", "--row-shift", "2"],
        &["--grid", "0,4"],
        &["--grid", "4"],
        &["--grid", "4,4", "--origin", "a,b"],
    ];
    for extra in cases {
        let mut args = base.to_vec();
        args.extend_from_slice(extra);
        assert_eq!(err_code(&file, &args), "INVALID_ARGUMENT", "{extra:?}");
    }
    let big = dir.path().join("big.paint");
    ok(&big, &["new", "--width", "1024", "--height", "1024"]);
    let full = vec!["#".repeat(64); 64].join("\\n");
    let mut args = base.to_vec();
    args[3] = &full;
    args.extend(["--grid", "1,1"]);
    assert_eq!(err_code(&big, &args), "INVALID_ARGUMENT");
}
