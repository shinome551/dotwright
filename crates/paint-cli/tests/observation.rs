//! 視覚評価のための観測機能(issue #12 の 1〜3)の E2E。
//! 実装前に洗い出した失敗モード:
//! 座標 region: 登録名より座標解釈が勝つ、キャンバス外を黙って切り詰める、bbox が切り抜き相対になる。
//! レイヤー指定 preview: 非表示レイヤーが空で出る、除外が効かない、--layer との併用を受け付ける。
//! checkpoint 比較: --to が無視されて現在と比べる、隠れたレイヤーの変更・追加・削除が内訳に出ない。
//! ガイド: export / analyze / checkpoint restore / undo に影響する、元画像を消すと使えない、
//!   位置・倍率がずれる、大きい画像でファイルが肥大する、不透明な背景で形の比較が黙って無意味になる。

mod common;

use std::path::{Path, PathBuf};

use common::*;
use serde_json::{json, Value};
use tempfile::TempDir;

const RED: [u8; 4] = [255, 0, 0, 255];
const BLUE: [u8; 4] = [0, 0, 255, 255];
const CLEAR: [u8; 4] = [0, 0, 0, 0];

fn s(p: &Path) -> &str {
    p.to_str().unwrap()
}

fn canvas(dir: &TempDir, name: &str, size: u32) -> PathBuf {
    let file = dir.path().join(name);
    let size = size.to_string();
    ok(&file, &["new", "--width", &size, "--height", &size]);
    file
}

fn fill_rect(file: &Path, [x, y, w, h]: [u32; 4], color: &str) {
    let [x, y, w, h] = [x, y, w, h].map(|v| v.to_string());
    ok(
        file,
        &[
            "draw", "rect", "--x", &x, "--y", &y, "--width", &w, "--height", &h, "--color", color,
            "--fill",
        ],
    );
}

/// 等倍の preview を読み戻す。
fn preview(file: &Path, args: &[&str]) -> (Value, Grid) {
    let out = file.with_extension("preview.png");
    let mut all = vec!["preview", "--output", s(&out), "--scale", "1"];
    all.extend_from_slice(args);
    let data = ok(file, &all);
    let (w, h, px) = read_png(&out);
    (data, Grid { w, h, px })
}

fn write_png(path: &Path, w: u32, h: u32, at: impl Fn(u32, u32) -> [u8; 4]) {
    let mut enc = png::Encoder::new(std::fs::File::create(path).unwrap(), w, h);
    enc.set_color(png::ColorType::Rgba);
    enc.set_depth(png::BitDepth::Eight);
    let data: Vec<u8> = (0..h)
        .flat_map(|y| (0..w).map(move |x| (x, y)))
        .flat_map(|(x, y)| at(x, y))
        .collect();
    enc.write_header().unwrap().write_image_data(&data).unwrap();
}

#[test]
fn preview_accepts_coordinates_and_layer_selection() {
    let dir = TempDir::new().unwrap();
    let file = canvas(&dir, "c.paint", 8);
    fill_rect(&file, [0, 0, 8, 8], "#0000ff");
    ok(&file, &["layer", "add", "--name", "body"]);
    fill_rect(&file, [2, 3, 2, 2], "#ff0000");

    // 座標で切り抜く(登録不要)
    let (data, g) = preview(&file, &["--region", "2,3,3,2"]);
    assert_eq!(data["region"], "2,3,3,2");
    assert_eq!((g.w, g.h), (3, 2));
    assert_eq!(g.px, [RED, RED, BLUE, RED, RED, BLUE]);
    // analyze でも同じ指定が使え、bbox は絶対座標
    let a = ok(
        &file,
        &["analyze", "--layer", "body", "--region", "1,1,4,4"],
    );
    assert_eq!(
        a["non_transparent_bbox"],
        json!({"x": 2, "y": 3, "width": 2, "height": 2})
    );
    // 同じ綴りの登録名があればそちらが優先
    ok(
        &file,
        &[
            "region", "define", "--name", "2,3,3,2", "--x", "0", "--y", "0", "--width", "1",
            "--height", "1",
        ],
    );
    assert_eq!(preview(&file, &["--region", "2,3,3,2"]).1.px, [BLUE]);

    // レイヤー単体は非表示でも見える。除外は合成から外れる
    ok(&file, &["layer", "hide", "--name", "body"]);
    let (data, g) = preview(&file, &["--layer", "body"]);
    assert_eq!(data["layer"], "body");
    assert_eq!(g.count_opaque(), 4);
    ok(&file, &["layer", "show", "--name", "body"]);
    let (_, g) = preview(&file, &["--exclude-layer", "background"]);
    assert_eq!((g.at(2, 3), g.at(0, 0)), (RED, CLEAR));

    let bad = |args: &[&str]| {
        let mut all = vec!["preview", "--output", "unused.png"];
        all.extend_from_slice(args);
        err_code(&file, &all)
    };
    assert_eq!(bad(&["--region", "6,6,4,4"]), "OUT_OF_BOUNDS");
    assert_eq!(bad(&["--region", "1,2,3"]), "UNKNOWN_REGION");
    assert_eq!(bad(&["--exclude-layer", "nope"]), "UNKNOWN_LAYER");
    assert_eq!(
        bad(&["--layer", "body", "--exclude-layer", "background"]),
        "INVALID_ARGUMENT"
    );
}

#[test]
fn diff_compares_two_checkpoints_with_layer_breakdown() {
    let dir = TempDir::new().unwrap();
    let file = canvas(&dir, "c.paint", 8);
    ok(&file, &["layer", "add", "--name", "old"]);
    fill_rect(&file, [0, 0, 2, 1], "#ff0000");
    ok(&file, &["checkpoint", "save", "--name", "a"]);

    ok(&file, &["layer", "remove", "--name", "old"]);
    fill_rect(&file, [4, 4, 3, 2], "#0000ff");
    ok(
        &file,
        &[
            "layer",
            "opacity",
            "--name",
            "background",
            "--opacity",
            "200",
        ],
    );
    // 見えない変更: 非表示レイヤーへの描き込み
    ok(&file, &["layer", "add", "--name", "sketch"]);
    fill_rect(&file, [1, 1, 1, 1], "#ff0000");
    ok(&file, &["layer", "hide", "--name", "sketch"]);
    ok(&file, &["checkpoint", "save", "--name", "b"]);

    // 別案へ分岐: a に戻って描き直しても、b との比較は現在の状態に影響されない
    ok(&file, &["checkpoint", "restore", "--name", "a"]);
    fill_rect(&file, [0, 7, 8, 1], "#00ff00");

    let png = dir.path().join("diff.png");
    let d = ok(
        &file,
        &[
            "diff",
            "--from",
            "a",
            "--to",
            "b",
            "--output",
            s(&png),
            "--scale",
            "1",
        ],
    );
    assert_eq!(d["to"], "b");
    assert_eq!(
        (
            &d["changed_pixels"],
            &d["added_pixels"],
            &d["removed_pixels"]
        ),
        (&json!(8), &json!(6), &json!(2))
    );
    assert_eq!(d["bbox"], json!({"x": 0, "y": 0, "width": 7, "height": 6}));
    let layers = d["layers"].as_array().unwrap();
    let names: Vec<_> = layers
        .iter()
        .map(|l| (l["name"].as_str().unwrap(), l["status"].as_str().unwrap()))
        .collect();
    assert_eq!(
        names,
        [
            ("background", "modified"),
            ("sketch", "added"),
            ("old", "removed")
        ]
    );
    assert_eq!(layers[0]["opacity"], json!([255, 200]));
    assert_eq!(
        layers[0]["bbox"],
        json!({"x": 4, "y": 4, "width": 3, "height": 2})
    );
    assert_eq!(layers[1]["added_pixels"], 1);
    assert_eq!(layers[2]["removed_pixels"], 2);
    let (w, _, px) = read_png(&png);
    assert_eq!(px[0], RED);
    assert_eq!(px[(4 * w + 4) as usize], [0, 255, 0, 255]);
    assert_eq!(px[(7 * w) as usize], CLEAR, "現在の状態は含まない");

    // region で絞ると内訳も絞られる。--to 省略は現在との比較
    let d = ok(
        &file,
        &["diff", "--from", "a", "--to", "b", "--region", "4,4,1,1"],
    );
    assert_eq!(d["layers"][0]["changed_pixels"], 1);
    let d = ok(&file, &["diff", "--from", "b"]);
    assert!(d.get("to").is_none());
    assert_eq!(d["added_pixels"], 10);
    // b の案へ戻れる
    ok(&file, &["checkpoint", "restore", "--name", "b"]);
    assert_eq!(ok(&file, &["diff", "--from", "b"])["layers"], json!([]));
    assert_eq!(
        err_code(&file, &["diff", "--from", "a", "--to", "nope"]),
        "UNKNOWN_CHECKPOINT"
    );
}

#[test]
fn guide_overlay_is_embedded_and_never_leaks_into_the_artwork() {
    let dir = TempDir::new().unwrap();
    let file = canvas(&dir, "c.paint", 8);
    fill_rect(&file, [0, 0, 1, 1], "#0000ff");
    let before = grid(&file).px;

    // 16x8 の赤い画像 → 既定は収まる倍率(0.5)で中央(8x4 を y=2 に)
    let png = dir.path().join("ref.png");
    write_png(&png, 16, 8, |_, _| RED);
    assert_eq!(
        err_code(&file, &["preview", "--output", "unused.png", "--guide"]),
        "INVALID_ARGUMENT"
    );
    let g = &ok(&file, &["guide", "set", "--input", s(&png)])["guide"];
    assert_eq!(
        (&g["x"], &g["y"], &g["scale"], &g["opacity"]),
        (&json!(0), &json!(2), &json!(0.5), &json!(128))
    );
    // 埋め込みなので元画像は要らない
    std::fs::remove_file(&png).unwrap();
    let (_, g) = preview(&file, &["--guide"]);
    assert_eq!((g.at(0, 0), g.at(0, 1)), (BLUE, CLEAR));
    assert_eq!(
        (g.at(0, 2), g.at(7, 5)),
        ([255, 0, 0, 128], [255, 0, 0, 128])
    );
    assert_eq!(g.at(0, 6), CLEAR);

    // 指定した項目だけ変わり、キャンバス外へもはみ出せる
    ok(&file, &["guide", "adjust", "--x", "-6", "--opacity", "255"]);
    let (_, g) = preview(&file, &["--guide", "--region", "0,2,4,1"]);
    assert_eq!(g.px, [RED, RED, CLEAR, CLEAR]);
    assert_eq!(ok(&file, &["guide", "info"])["guide"]["y"], 2);

    // 絵・統計・履歴には影響しない
    assert_eq!(grid(&file).px, before);
    assert_eq!(preview(&file, &[]).1.px, before);
    assert_eq!(ok(&file, &["analyze"])["color_count"], 1);
    assert_eq!(ok(&file, &["info"])["history"]["undo_depth"], 1);
    ok(&file, &["undo"]);
    assert_eq!(ok(&file, &["info"])["guide"]["x"], -6, "undo では外れない");

    for bad in [
        vec!["guide", "adjust"],
        vec!["guide", "adjust", "--scale", "0"],
        vec!["guide", "adjust", "--scale", "NaN"],
    ] {
        assert_eq!(err_code(&file, &bad), "INVALID_ARGUMENT", "{bad:?}");
    }
    assert_eq!(
        err_code(&file, &["guide", "set", "--input", s(&png)]),
        "FILE_NOT_FOUND"
    );
    ok(&file, &["guide", "clear"]);
    assert_eq!(ok(&file, &["info"])["guide"], Value::Null);
    assert_eq!(err_code(&file, &["guide", "clear"]), "INVALID_ARGUMENT");
}

#[test]
fn large_guide_is_reduced_but_keeps_its_placement() {
    let dir = TempDir::new().unwrap();
    let file = canvas(&dir, "c.paint", 16);
    // 2500x1250(1024 の倍数にならない)。左半分が赤・右半分が青
    let png = dir.path().join("big.png");
    write_png(&png, 2500, 1250, |x, _| if x < 1250 { RED } else { BLUE });
    let g = &ok(
        &file,
        &["guide", "set", "--input", s(&png), "--opacity", "255"],
    )["guide"];
    assert_eq!(
        (&g["reduction"], &g["source_width"]),
        (&json!(3), &json!(2500))
    );
    let (_, g) = preview(&file, &["--guide"]);
    // 16x8 を y=4 に配置。境目も端もずれない
    assert_eq!(g.row(3), ".".repeat(16));
    assert_eq!(g.row(4), "#".repeat(16));
    assert_eq!(g.row(11), "#".repeat(16));
    assert_eq!(g.row(12), ".".repeat(16));
    assert_eq!((g.at(0, 4), g.at(6, 8)), (RED, RED));
    assert_eq!((g.at(9, 8), g.at(15, 11)), (BLUE, BLUE));
}

#[test]
fn guide_diff_measures_shape_and_color() {
    let dir = TempDir::new().unwrap();
    let file = canvas(&dir, "c.paint", 8);
    // 白背景に 4x4 の赤い四角 (2,2)。絵は 1px 右にずれた四角で、下半分の色が違う
    let png = dir.path().join("ref.png");
    write_png(&png, 8, 8, |x, y| {
        if (2..6).contains(&x) && (2..6).contains(&y) {
            RED
        } else {
            [255, 255, 255, 255]
        }
    });
    fill_rect(&file, [3, 2, 4, 2], "#ff0000");
    fill_rect(&file, [3, 4, 4, 2], "#000000");

    // 背景が不透明なままだと形の比較にならないことを知らせる
    ok(&file, &["guide", "set", "--input", s(&png)]);
    let d = ok(&file, &["guide", "diff"]);
    assert!(d["warnings"][0].as_str().unwrap().contains("guide"), "{d}");

    let d = ok(
        &file,
        &["guide", "set", "--input", s(&png), "--background", "auto"],
    );
    assert_eq!(d["background"]["excluded_pixels"], 48);
    let out = dir.path().join("shape.png");
    let d = ok(
        &file,
        &["guide", "diff", "--output", s(&out), "--scale", "1"],
    );
    assert!(d.get("warnings").is_none(), "{d}");
    let sil = &d["silhouette"];
    assert_eq!(
        (
            &sil["overlap_pixels"],
            &sil["canvas_only_pixels"],
            &sil["guide_only_pixels"]
        ),
        (&json!(12), &json!(4), &json!(4))
    );
    assert_eq!(sil["iou"], 0.6);
    assert_eq!(
        sil["guide_bbox"],
        json!({"x": 2, "y": 2, "width": 4, "height": 4})
    );
    // 赤 vs 黒 の距離は 1/√3。重なりの半分がそれ
    let err = 1.0 / 3f64.sqrt();
    assert!((d["color"]["max_error"].as_f64().unwrap() - err).abs() < 1e-9);
    assert!((d["color"]["mean_error"].as_f64().unwrap() - err / 2.0).abs() < 1e-9);
    let (_, _, px) = read_png(&out);
    let at = |x: usize, y: usize| px[y * 8 + x];
    assert_eq!(at(2, 2), [0, 96, 255, 255], "描き足りない");
    assert_eq!(at(3, 2), [112, 112, 112, 255], "重なり");
    assert_eq!(at(6, 2), RED, "はみ出し");
    assert_eq!(at(0, 0), CLEAR);

    // ヒートマップ: 同色は黒、色違いは赤系、片方だけはマゼンタ。region の bbox は絶対座標
    let d = ok(
        &file,
        &[
            "guide",
            "diff",
            "--mode",
            "heatmap",
            "--region",
            "2,3,5,2",
            "--output",
            s(&out),
            "--scale",
            "1",
        ],
    );
    assert_eq!(
        d["silhouette"]["canvas_bbox"],
        json!({"x": 3, "y": 3, "width": 4, "height": 2})
    );
    let (w, h, px) = read_png(&out);
    assert_eq!((w, h), (5, 2));
    assert_eq!(px[0], [255, 0, 255, 255]);
    assert_eq!(px[1], [0, 0, 0, 255]);
    assert_eq!((px[6][0], px[6][2]), (255, 0));

    // 不透明な背景レイヤーのある絵は除外して比べられる
    ok(&file, &["layer", "add", "--name", "bg", "--index", "0"]);
    fill_rect(&file, [0, 0, 8, 8], "#00ff00");
    let d = ok(&file, &["guide", "diff"]);
    assert!(d["warnings"][0].as_str().unwrap().contains("canvas"), "{d}");
    let d = ok(&file, &["guide", "diff", "--exclude-layer", "bg"]);
    assert_eq!(d["silhouette"]["iou"], 0.6);
}

/// 評価用の変換(項目5)。失敗モード: 反転で座標ラベルが表示位置のままになり修正箇所を読み違える、
/// ぼかしに透明画素の黒が混ざる・切り抜き端で周囲が無視される、ファイルが書き換わる。
#[test]
fn evaluation_transforms_change_only_the_view() {
    let dir = TempDir::new().unwrap();
    let file = canvas(&dir, "c.paint", 8);
    fill_rect(&file, [0, 0, 4, 8], "#ff0000");
    fill_rect(&file, [0, 0, 1, 1], "#0000ff");
    let saved = std::fs::read(&file).unwrap();

    // 反転(値の省略は左右)。region は元の座標で切ってから反転する
    let (data, g) = preview(&file, &["--region", "0,0,5,2", "--flip"]);
    assert_eq!(data["flip"], "h");
    assert_eq!(g.px[..5], [CLEAR, RED, RED, RED, BLUE], "左右が逆になる");
    let (_, g) = preview(&file, &["--flip", "v"]);
    assert_eq!((g.at(0, 7), g.at(0, 0)), (BLUE, RED));

    // グレースケール: BT.601。背景色にも効き、alpha は保つ
    let (_, g) = preview(&file, &["--grayscale"]);
    assert_eq!(
        (g.at(1, 1), g.at(0, 0)),
        ([76, 76, 76, 255], [29, 29, 29, 255])
    );
    assert_eq!(g.at(7, 7), CLEAR);
    let (_, g) = preview(&file, &["--grayscale", "--background", "#00ff00"]);
    assert_eq!(g.at(7, 7), [149, 149, 149, 255]);

    // ぼかし: 色は赤のまま alpha だけが境目で広がる。切り抜いても全体表示と同じ値
    let (_, full) = preview(&file, &["--layer", "background", "--blur", "1"]);
    let edge = full.at(4, 6);
    assert_eq!(edge[..3], [255, 0, 0], "透明画素の色が混ざらない");
    assert!((60..110).contains(&edge[3]), "{edge:?}");
    let (_, part) = preview(&file, &["--blur", "1", "--region", "4,6,1,1"]);
    assert_eq!(part.px, [edge]);

    // 縮小: 4x4 の平均を表示する
    let (data, g) = preview(&file, &["--downscale", "4", "--region", "2,4,4,4"]);
    assert_eq!((&data["downscale"], g.w), (&json!(4), 1));
    assert_eq!(g.px, [[255, 0, 0, 128]]);

    assert_eq!(std::fs::read(&file).unwrap(), saved, "ファイルは変わらない");
    for bad in [
        ["--blur", "0"],
        ["--blur", "NaN"],
        ["--blur", "33"],
        ["--downscale", "0"],
    ] {
        let args = [&["preview", "--output", "unused.png"], &bad[..]].concat();
        assert_eq!(err_code(&file, &args), "INVALID_ARGUMENT", "{bad:?}");
    }
    let args = [
        "preview",
        "--output",
        "unused.png",
        "--grid",
        "--downscale",
        "2",
    ];
    assert_eq!(err_code(&file, &args), "INVALID_ARGUMENT");
}

/// 反転 + グリッド: 同じ座標のラベルとセルが、反転しない表示と同じ組で並ぶ。
#[test]
fn flipped_grid_labels_show_original_coordinates() {
    let dir = TempDir::new().unwrap();
    let file = canvas(&dir, "c.paint", 120);
    fill_rect(&file, [101, 103, 1, 1], "#ff0000");
    let out = dir.path().join("g.png");
    let render = |extra: &[&str]| {
        let mut args = vec![
            "preview",
            "--grid",
            "--scale",
            "15",
            "--region",
            "100,100,4,4",
            "--output",
            s(&out),
        ];
        args.extend_from_slice(extra);
        ok(&file, &args);
        let (w, h, px) = read_png(&out);
        Grid { w, h, px }
    };
    // scale 15 ではどの座標にもラベルが付く。余白: 左 = 3桁(11px)+4、上 = 7
    let (left, top, pitch) = (15, 7, 16);
    let label_x = |g: &Grid, i: u32| -> Vec<[u8; 4]> {
        (0..top)
            .flat_map(|y| (0..pitch).map(move |x| (left + 1 + i * pitch + x, y)))
            .map(|(x, y)| if x < g.w { g.at(x, y) } else { [255; 4] })
            .collect()
    };
    let label_y = |g: &Grid, j: u32| -> Vec<[u8; 4]> {
        (0..pitch - 1)
            .flat_map(|y| (0..left).map(move |x| (x, top + 1 + j * pitch + y)))
            .map(|(x, y)| g.at(x, y))
            .collect()
    };
    let cell = |g: &Grid, i: u32, j: u32| g.at(left + 5 + i * pitch, top + 5 + j * pitch);
    let (normal, h, v) = (
        render(&[]),
        render(&["--flip", "h"]),
        render(&["--flip", "v"]),
    );
    assert_eq!(cell(&normal, 1, 3), RED);
    assert_eq!(cell(&h, 2, 3), RED);
    assert_eq!(cell(&v, 1, 0), RED);
    assert_ne!(label_x(&normal, 0), label_x(&normal, 3));
    for i in 0..4 {
        assert_eq!(label_x(&h, i), label_x(&normal, 3 - i), "列 {i}");
        assert_eq!(label_y(&h, i), label_y(&normal, i));
        assert_eq!(label_y(&v, i), label_y(&normal, 3 - i), "行 {i}");
    }
}

/// 細かさの指標(項目4)。失敗モード: 1px の斜め線をゴミと数える、region / layer の絞り込みが効かない、
/// ノイズを足しても超高域が増えない、見本と絵で同じ内容なのに値が食い違う、既定の応答が重くなる。
#[test]
fn analyze_reports_clusters_and_frequency_bands() {
    let dir = TempDir::new().unwrap();
    let file = canvas(&dir, "c.paint", 32);
    // 左が暗く右が明るい大きな塊(周囲は透明)
    fill_rect(&file, [4, 4, 12, 24], "#404040");
    fill_rect(&file, [16, 4, 12, 24], "#c0c0c0");
    ok(&file, &["checkpoint", "save", "--name", "clean"]);
    let bands = |args: &[&str]| {
        let mut all = vec!["analyze", "--bands"];
        all.extend_from_slice(args);
        ok(&file, &all)["frequency_bands"].clone()
    };
    let ratio = |b: &Value, name: &str| b[name]["ratio"].as_f64().unwrap();
    let clean = bands(&[]);
    assert!(ratio(&clean, "low") > 0.6, "{clean}");

    // 斜め線はつながった線、離れた点だけが孤立
    for i in 0..4 {
        fill_rect(&file, [6 + i, 6 + i, 1, 1], "#ff0000");
    }
    fill_rect(&file, [20, 20, 1, 1], "#ff0000");
    let a = ok(&file, &["analyze"]);
    assert!(
        a.get("frequency_bands").is_none(),
        "指定しなければ計算しない"
    );
    let c = &a["clusters"];
    assert_eq!(c["isolated_pixels"], 1);
    assert_eq!(c["median_size"], 1);
    let dist: Vec<_> = c["size_distribution"]
        .as_array()
        .unwrap()
        .iter()
        .map(|b| {
            (
                b["clusters"].as_u64().unwrap(),
                b["pixels"].as_u64().unwrap(),
            )
        })
        .collect();
    assert_eq!(dist, [(5, 5), (0, 0), (0, 0), (0, 0), (0, 0), (2, 571)]);
    let a = ok(&file, &["analyze", "--region", "18,18,5,5"]);
    assert_eq!(a["clusters"]["size_distribution"][3]["pixels"], 24);

    // 市松模様のノイズを足すと超高域が増え、低域の割合が下がる
    ok(&file, &["checkpoint", "restore", "--name", "clean"]);
    for y in 10..22 {
        for x in (8 + y % 2..24).step_by(4) {
            fill_rect(&file, [x, y, 1, 1], "#ffffff");
        }
    }
    let noisy = bands(&[]);
    assert!(
        ratio(&noisy, "ultra_high") > 3.0 * ratio(&clean, "ultra_high"),
        "{noisy}"
    );
    assert!(ratio(&noisy, "low") < ratio(&clean, "low"));

    // 同じ絵を見本にすれば同じ値になる。--fields で名指ししても計算される
    let png = dir.path().join("ref.png");
    ok(&file, &["export", "--output", s(&png)]);
    assert_eq!(err_code(&file, &["analyze", "--guide"]), "INVALID_ARGUMENT");
    ok(&file, &["guide", "set", "--input", s(&png)]);
    ok(&file, &["checkpoint", "restore", "--name", "clean"]);
    let g = ok(
        &file,
        &["analyze", "--guide", "--fields", "target,frequency_bands"],
    );
    assert_eq!(g, json!({"target": "guide", "frequency_bands": noisy}));
    assert_eq!(bands(&[]), clean, "ガイドを置いても絵の値は変わらない");
    assert_eq!(
        err_code(&file, &["analyze", "--guide", "--layer", "background"]),
        "INVALID_ARGUMENT"
    );

    // 単色・全透明
    assert_eq!(
        bands(&["--region", "5,5,8,8"])["ultra_high"]["ratio"],
        Value::Null
    );
    let empty = ok(&file, &["analyze", "--bands", "--region", "0,0,3,3"]);
    assert_eq!(empty["frequency_bands"], Value::Null);
    assert_eq!(empty["clusters"]["median_size"], Value::Null);
}

/// 線の質(issue #18)。失敗モード: 塗りの縁や角を線の欠陥と数える、意図した角と太った斜め線を区別できない、
/// 色・レイヤー・region の絞り込みが効かない、bbox が切り抜き相対になる、既定の応答が重くなる。
#[test]
fn analyze_reports_line_quality() {
    let dir = TempDir::new().unwrap();
    let file = canvas(&dir, "c.paint", 32);
    // 塗った矩形(調べない)と、角が4つある枠線
    fill_rect(&file, [1, 1, 6, 6], "#00ff00");
    ok(&file, &["layer", "add", "--name", "ink"]);
    ok(
        &file,
        &[
            "draw", "rect", "--x", "10", "--y", "1", "--width", "8", "--height", "6", "--color",
            "#000000",
        ],
    );
    let lines = |args: &[&str]| {
        let mut all = vec!["analyze", "--fields", "lines"];
        all.extend_from_slice(args);
        ok(&file, &all)["lines"].clone()
    };
    let a = lines(&[]);
    assert_eq!(a["color"], Value::Null);
    assert_eq!(a["doubles"]["candidates"], 4);
    assert_eq!(a["doubles"]["longest_chain"], 1);
    assert!(ok(&file, &["analyze"]).get("lines").is_none());

    // 太った45度線は1本の長い連なり。段 2,3,2,3,2 の線は乱れとして出る
    for i in 0..6 {
        fill_rect(&file, [2 + i, 12 + i, 2, 1], "#ff0000");
    }
    let mut x = 10;
    for (row, n) in [2, 2, 3, 2, 3, 2].into_iter().enumerate() {
        fill_rect(&file, [x, 20 + row as u32, n, 1], "#0000ff");
        x += n;
    }
    let a = lines(&[]);
    assert_eq!(a["doubles"]["candidates"], 14);
    assert_eq!(a["doubles"]["length_distribution"][3]["chains"], 1);
    assert_eq!(
        a["doubles"]["top_chains"][0],
        json!({"color": "#ff0000ff", "length": 10,
               "bbox": {"x": 3, "y": 12, "width": 5, "height": 6}})
    );
    assert_eq!(a["jaggies"]["staircases"], 2);
    assert_eq!(
        a["jaggies"]["top_staircases"],
        json!([{"color": "#0000ffff", "axis": "horizontal", "uneven_steps": 2, "step_count": 4,
                "steps": [2, 3, 2, 3], "bbox": {"x": 10, "y": 20, "width": 14, "height": 6}}])
    );

    // 長い線では、乱れの手前から32段だけを載せる
    let long = canvas(&dir, "long.paint", 128);
    for i in 0..60 {
        let x = 2 * i + (i >= 40) as u32;
        fill_rect(&long, [x, i, 2 + (i == 39) as u32, 1], "#000000");
    }
    let s = ok(&long, &["analyze", "--lines"])["lines"]["jaggies"]["top_staircases"][0].clone();
    assert_eq!(
        (&s["step_count"], &s["uneven_steps"]),
        (&json!(58), &json!(1))
    );
    let steps = s["steps"].as_array().unwrap();
    assert_eq!(steps.len(), 21);
    assert_eq!(steps[..3], [json!(2), json!(3), json!(2)]);

    // 色・レイヤー・region で絞る。位置はキャンバス座標のまま
    let a = lines(&["--line-color", "#ff0000"]);
    assert_eq!(a["doubles"]["candidates"], 10);
    assert_eq!(a["jaggies"]["uneven_steps"], 0);
    assert_eq!(
        lines(&["--layer", "background"])["doubles"]["candidates"],
        0
    );
    let a = lines(&["--region", "8,18,20,10"]);
    assert_eq!(a["doubles"]["candidates"], 0);
    assert_eq!(a["jaggies"]["top_staircases"][0]["bbox"]["y"], 20);
    assert_eq!(
        err_code(&file, &["analyze", "--line-color", "nope"]),
        "UNKNOWN_COLOR"
    );
}
