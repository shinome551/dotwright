//! アニメーションの観測(issue #31)の E2E。
//! 実装前に洗い出した失敗モード:
//! 計測: ループの継ぎ目が抜ける・向きが逆、平均が変化画素だけの値と混ざる、region の bbox が相対座標になる、
//!   同じ絵のコマで 0 除算、1フレームでエラーになる、名前を間違えたレイヤーが黙って空として比べられる。
//! 重ね表示: 不透明な背景で画面全体が染まる、前後の色が逆、同じコマが前後の両方に出る、
//!   レイヤーの除外が前後のコマに効かない、export やファイルに残る。

mod common;

use std::path::{Path, PathBuf};

use common::*;
use serde_json::{json, Value};
use tempfile::TempDir;

const SKY: [u8; 4] = [64, 64, 64, 255];

fn s(p: &Path) -> &str {
    p.to_str().unwrap()
}

/// 幅 16×高さ 4。コマごとに x を変えた 2x2 の白い四角(`sky` なら不透明な背景の上、なければ透明)。
fn animation(dir: &TempDir, xs: &[u32], sky: bool) -> PathBuf {
    let file = dir.path().join("a.paint");
    let mut new = vec!["new", "--width", "16", "--height", "4"];
    if sky {
        new.extend(["--background", "#404040"]);
    }
    ok(&file, &new);
    ok(&file, &["layer", "add", "--name", "box"]);
    for (i, x) in xs.iter().enumerate() {
        if i > 0 {
            ok(&file, &["frame", "add", "--copy-from", "0"]);
            let all = ["--x", "0", "--y", "0", "--width", "16", "--height", "4"];
            let clear = ["draw", "rect", "--color", "transparent", "--fill"];
            ok(&file, &[&clear[..], &all[..]].concat());
        }
        let x = x.to_string();
        ok(
            &file,
            &[
                "draw", "rect", "--x", &x, "--y", "1", "--width", "2", "--height", "2", "--color",
                "#ffffff", "--fill",
            ],
        );
    }
    file
}

fn select(file: &Path, index: &str) {
    ok(file, &["frame", "select", "--index", index]);
}

fn onion(file: &Path, args: &[&str]) -> (Value, Grid) {
    let out = file.with_extension("preview.png");
    let mut all = vec!["preview", "--output", s(&out), "--scale", "1", "--onion"];
    all.extend_from_slice(args);
    let data = ok(file, &all);
    let (w, h, px) = read_png(&out);
    (data, Grid { w, h, px })
}

#[test]
fn frame_diff_finds_the_jump_at_the_loop_seam() {
    let dir = TempDir::new().unwrap();
    // 1画素ずつ動き、最後から先頭へは 4画素跳ぶ
    let file = animation(&dir, &[2, 3, 4, 5, 6], true);
    let data = ok(&file, &["frame", "diff"]);
    let pairs = data["pairs"].as_array().unwrap();
    let steps: Vec<_> = pairs
        .iter()
        .map(|p| {
            (
                p["from"].as_u64().unwrap(),
                p["to"].as_u64().unwrap(),
                p["loop"].as_bool().unwrap(),
                p["changed_pixels"].as_u64().unwrap(),
            )
        })
        .collect();
    assert_eq!(
        steps,
        [
            (0, 1, false, 4),
            (1, 2, false, 4),
            (2, 3, false, 4),
            (3, 4, false, 4),
            (4, 0, true, 8),
        ]
    );
    // #404040 と白の差は 191*√3 = 330.8217。全体の平均は 64 画素で割る
    assert_eq!(
        pairs[0],
        json!({
            "from": 0, "to": 1, "loop": false, "changed_pixels": 4, "changed_ratio": 0.0625,
            "mean_difference": 20.6764, "mean_changed_difference": 330.8217,
            "bbox": { "x": 2, "y": 1, "width": 3, "height": 2 },
        })
    );
    assert_eq!(data["median_difference"], 20.6764);
    assert_eq!(
        data["largest"],
        json!({ "from": 4, "to": 0, "loop": true, "mean_difference": 41.3527, "times_median": 2.0 })
    );

    // 継ぎ目を除く / 範囲を絞る(bbox は絶対座標、割合は範囲に対して)
    let data = ok(&file, &["frame", "diff", "--no-loop"]);
    assert_eq!(data["pairs"].as_array().unwrap().len(), 4);
    assert_eq!(data["largest"]["from"], 0, "同じ大きさなら先の組");
    let data = ok(&file, &["frame", "diff", "--region", "6,0,4,4"]);
    let pair = &data["pairs"][3];
    assert_eq!(
        (
            &pair["changed_pixels"],
            &pair["changed_ratio"],
            &pair["bbox"]
        ),
        (
            &json!(2),
            &json!(0.125),
            &json!({ "x": 7, "y": 1, "width": 1, "height": 2 })
        )
    );

    // 動かないレイヤーは差が 0 で、最大の箇所も無い
    let data = ok(&file, &["frame", "diff", "--layer", "background"]);
    assert_eq!(data["median_difference"], 0.0);
    assert_eq!(data["largest"], Value::Null);
    assert_eq!(data["pairs"][0]["mean_changed_difference"], Value::Null);
    let data = ok(&file, &["frame", "diff", "--exclude-layer", "box"]);
    assert_eq!(data["largest"], Value::Null);

    // 1コマだけに足したレイヤーは、無いコマでは透明として比べる
    ok(&file, &["layer", "add", "--name", "extra"]);
    let pixel = ["--x", "0", "--y", "0", "--color", "#ff0000"];
    ok(&file, &[&["draw", "pixel"], &pixel[..]].concat());
    let data = ok(&file, &["frame", "diff", "--layer", "extra"]);
    let changed: Vec<_> = (0..5)
        .map(|i| data["pairs"][i]["changed_pixels"].clone())
        .collect();
    assert_eq!(json!(changed), json!([0, 0, 0, 1, 1]));

    assert_eq!(
        err_code(&file, &["frame", "diff", "--layer", "nope"]),
        "UNKNOWN_LAYER"
    );
    assert_eq!(
        err_code(&file, &["frame", "diff", "--exclude-layer", "nope"]),
        "UNKNOWN_LAYER"
    );
    let both = [
        "frame",
        "diff",
        "--layer",
        "box",
        "--exclude-layer",
        "extra",
    ];
    assert_eq!(err_code(&file, &both), "INVALID_ARGUMENT");
}

#[test]
fn onion_tints_only_what_moved() {
    let dir = TempDir::new().unwrap();
    let file = animation(&dir, &[2, 6, 10], false);
    select(&file, "1");
    // 透明な背景: 前=赤、後=青が、指定した濃さの半透明で出る。今の絵はそのまま
    let (data, g) = onion(&file, &[]);
    assert_eq!(
        data["onion"],
        json!({ "before": [0], "after": [2], "opacity": 128 })
    );
    assert_eq!(g.at(2, 1), [255, 127, 127, 128]);
    assert_eq!(g.at(6, 1), [255; 4]);
    assert_eq!(g.at(10, 1), [127, 127, 255, 128]);
    assert_eq!(g.count_opaque(), 12);

    // 先頭のコマの「前」は末尾。つながなければ出ない
    select(&file, "0");
    let (data, _) = onion(&file, &[]);
    assert_eq!(
        (&data["onion"]["before"], &data["onion"]["after"]),
        (&json!([2]), &json!([1]))
    );
    let (data, g) = onion(&file, &["--no-loop"]);
    assert_eq!(data["onion"]["before"], json!([]));
    assert_eq!(g.at(10, 1), [0; 4]);

    // 枚数を増やしても同じコマは1回だけで、遠いコマほど薄い
    let (data, g) = onion(&file, &["2", "--no-loop", "--onion-opacity", "200"]);
    assert_eq!(data["onion"]["after"], json!([1, 2]));
    assert_eq!((g.at(6, 1)[3], g.at(10, 1)[3]), (200, 100));
    let (data, _) = onion(&file, &["8"]);
    assert_eq!(
        data["onion"],
        json!({ "before": [2], "after": [1], "opacity": 128 })
    );

    // 絵にも export にも残らない
    assert_eq!(grid(&file).count_opaque(), 4);
    assert_eq!(ok(&file, &["info"])["active_frame"], 0);

    for bad in [
        vec!["--onion", "0"],
        vec!["--onion", "9"],
        vec!["--no-loop"],
        vec!["--onion-opacity", "10"],
    ] {
        let args = [vec!["preview", "--output", "unused.png"], bad].concat();
        assert_eq!(err_code(&file, &args), "INVALID_ARGUMENT", "{args:?}");
    }
}

#[test]
fn onion_works_on_an_opaque_background() {
    let dir = TempDir::new().unwrap();
    let file = animation(&dir, &[2, 6, 10], true);
    select(&file, "1");
    let (_, g) = onion(&file, &["--onion-opacity", "255"]);
    // 染まるのは、前のコマの四角(赤)・後のコマの四角(青)・今だけにある四角(両方と違うので紫)だけ
    for y in 0..4 {
        for x in 0..16 {
            let expected = match (x, (1..3).contains(&y)) {
                (2 | 3, true) => [255, 127, 127, 255],
                (6 | 7, true) => [96, 32, 96, 255],
                (10 | 11, true) => [127, 127, 255, 255],
                _ => SKY,
            };
            assert_eq!(g.at(x, y), expected, "({x}, {y})");
        }
    }
    // 背景を外すと、前後のコマからも外れて今の四角は染まらない
    let (_, g) = onion(&file, &["--exclude-layer", "background"]);
    assert_eq!((g.at(6, 1), g.at(0, 0)), ([255; 4], [0; 4]));
    assert_eq!(g.at(2, 1), [255, 127, 127, 128]);
}

#[test]
fn a_single_frame_has_nothing_to_compare() {
    let dir = TempDir::new().unwrap();
    let file = animation(&dir, &[2], false);
    let data = ok(&file, &["frame", "diff"]);
    assert_eq!(
        (&data["pairs"], &data["largest"], &data["median_difference"]),
        (&json!([]), &Value::Null, &Value::Null)
    );
    assert!(data["warnings"][0]
        .as_str()
        .unwrap()
        .contains("only one frame"));
    let (data, g) = onion(&file, &[]);
    assert_eq!(data["onion"]["before"], json!([]));
    assert!(data["warnings"][0]
        .as_str()
        .unwrap()
        .contains("only one frame"));
    assert_eq!(g.count_opaque(), 4);

    // 2コマなら、もう1枚は片側にだけ出る
    ok(&file, &["frame", "add"]);
    let (data, _) = onion(&file, &["3"]);
    assert_eq!(
        (&data["onion"]["before"], &data["onion"]["after"]),
        (&json!([0]), &json!([]))
    );
    assert!(data.get("warnings").is_none());
}
