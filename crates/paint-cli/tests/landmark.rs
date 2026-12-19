//! ランドマークと比率の計測(issue #28)の E2E。
//! 実装前に洗い出した失敗モード:
//! 座標: ガイドの配置を変えると点が絵柄からずれる、画素の中心と端の取り違えで倍率に応じてずれる。
//! 計測: 向きの指定が効かない、ガイドの大きさが違うだけで比率がずれて見える、片側だけの点で黙って空になる。
//! 表示: 印が反転・切り抜き・縮小・グリッドで別の画素を指す、絵や export に残る。
//! 保存: 画像の入れ替えで別の絵に古い点が残る、undo で消える、batch の失敗で一部だけ残る。

mod common;

use std::path::{Path, PathBuf};

use common::*;
use serde_json::{json, Value};
use tempfile::TempDir;

const RED: [u8; 4] = [255, 0, 0, 255];
const BLUE: [u8; 4] = [0, 96, 255, 255];
const WHITE: [u8; 4] = [255, 255, 255, 255];

fn s(p: &Path) -> &str {
    p.to_str().unwrap()
}

fn canvas(dir: &TempDir, size: u32) -> PathBuf {
    let file = dir.path().join("c.paint");
    let size = size.to_string();
    ok(&file, &["new", "--width", &size, "--height", &size]);
    file
}

/// 1画素だけ黒い w×h の PNG。
fn dot_png(path: &Path, w: u32, h: u32, dot: (u32, u32)) {
    let mut enc = png::Encoder::new(std::fs::File::create(path).unwrap(), w, h);
    enc.set_color(png::ColorType::Rgba);
    enc.set_depth(png::BitDepth::Eight);
    let data: Vec<u8> = (0..h)
        .flat_map(|y| (0..w).map(move |x| (x, y)))
        .flat_map(|at| if at == dot { [0, 0, 0, 255] } else { [0; 4] })
        .collect();
    enc.write_header().unwrap().write_image_data(&data).unwrap();
}

fn add(file: &Path, name: &str, x: &str, y: &str, extra: &[&str]) -> Value {
    let mut args = vec!["landmark", "add", "--name", name, "--x", x, "--y", y];
    args.extend_from_slice(extra);
    ok(file, &args)["landmark"].clone()
}

fn preview(file: &Path, args: &[&str]) -> (Value, Grid) {
    let out = file.with_extension("preview.png");
    let mut all = vec!["preview", "--output", s(&out)];
    all.extend_from_slice(args);
    let data = ok(file, &all);
    let (w, h, px) = read_png(&out);
    (data, Grid { w, h, px })
}

#[test]
fn proportions_are_compared_between_the_artwork_and_the_guide() {
    let dir = TempDir::new().unwrap();
    let file = canvas(&dir, 100);
    let png = dir.path().join("ref.png");
    dot_png(&png, 200, 400, (0, 0));
    ok(
        &file,
        &[
            "guide",
            "set",
            "--input",
            s(&png),
            "--x",
            "0",
            "--y",
            "0",
            "--scale",
            "0.25",
        ],
    );
    // 見本(元画像の画素): 頭の高さ 100、目は上から 60、肩幅 150。目は頭頂より 20 右にずれている
    for (name, x, y) in [
        ("top", "90", "20"),
        ("eye", "110", "80"),
        ("chin", "95", "120"),
        ("sh_l", "20", "180"),
        ("sh_r", "170", "180"),
    ] {
        add(&file, name, x, y, &["--on", "guide", "--source-coords"]);
    }
    // 絵: 頭の高さ 40、目は上から 20(見本の比率なら 24)、肩幅 50(見本の比率なら 60)
    for (name, x, y) in [
        ("top", "50", "10"),
        ("eye", "58", "30"),
        ("chin", "52", "50"),
        ("sh_l", "25", "70"),
        ("sh_r", "75", "70"),
    ] {
        add(&file, name, x, y, &[]);
    }

    let args = [
        "measure",
        "--pair",
        "y:top:chin",
        "--pair",
        "y:chin:top",
        "--pair",
        "sh_l:sh_r",
        "--ratio",
        "eye=y:top:eye/y:top:chin",
        "--ratio",
        "x:sh_l:sh_r/y:top:chin",
    ];
    let data = ok(&file, &args);
    assert_eq!(
        data["distances"],
        json!([
            { "pair": "y:top:chin", "canvas": 40.0, "guide": 25.0, "delta": 15.0, "delta_percent": 60.0 },
            { "pair": "y:chin:top", "canvas": -40.0, "guide": -25.0, "delta": -15.0, "delta_percent": -60.0 },
            { "pair": "sh_l:sh_r", "canvas": 50.0, "guide": 37.5, "delta": 12.5, "delta_percent": 33.33 },
        ])
    );
    let ratios = json!([
        { "name": "eye", "ratio": "eye=y:top:eye/y:top:chin", "canvas": 0.5, "guide": 0.6,
          "delta": -0.1, "delta_percent": -16.67,
          "numerator": { "canvas": 20.0, "expected": 24.0, "delta": -4.0 } },
        { "ratio": "x:sh_l:sh_r/y:top:chin", "canvas": 1.25, "guide": 1.5,
          "delta": -0.25, "delta_percent": -16.67,
          "numerator": { "canvas": 50.0, "expected": 60.0, "delta": -10.0 } },
    ]);
    assert_eq!(data["ratios"], ratios);
    assert!(data.get("warnings").is_none());

    // ガイドの置き方を変えても比率は変わらない
    ok(
        &file,
        &[
            "guide", "adjust", "--x", "-7", "--y", "13", "--scale", "0.4",
        ],
    );
    let moved = ok(&file, &args);
    assert_eq!(moved["ratios"], ratios);
    assert_eq!(moved["distances"][0]["guide"], 40.0);

    // 片側にしか無い点は測れる側だけを返して知らせ、どちらにも無い点はエラー
    ok(
        &file,
        &["landmark", "remove", "--name", "chin", "--on", "guide"],
    );
    let data = ok(
        &file,
        &[
            "measure",
            "--pair",
            "y:top:chin",
            "--ratio",
            "y:top:eye/y:top:chin",
        ],
    );
    assert_eq!(
        data["distances"][0],
        json!({ "pair": "y:top:chin", "canvas": 40.0, "guide": null })
    );
    assert_eq!(data["ratios"][0]["guide"], Value::Null);
    assert_eq!(
        data["warnings"],
        json!(["landmark 'chin' is not registered on the guide"])
    );
    // 分母が 0 の比率は値を作らずに知らせる
    let data = ok(&file, &["measure", "--ratio", "y:top:eye/y:sh_l:sh_r"]);
    assert_eq!(data["ratios"][0]["canvas"], Value::Null);
    assert_eq!(data["warnings"].as_array().unwrap().len(), 2);

    for bad in [
        vec!["measure"],
        vec!["measure", "--pair", "top:nose"],
        vec!["measure", "--pair", "top"],
        vec!["measure", "--pair", "z:top:eye"],
        vec!["measure", "--ratio", "y:top:eye"],
        vec!["landmark", "remove", "--name", "nose"],
        vec!["landmark", "add", "--name", "a:b", "--x", "1", "--y", "1"],
        vec!["landmark", "add", "--name", "a", "--x", "100", "--y", "1"],
        vec!["landmark", "add", "--name", "a", "--x", "NaN", "--y", "1"],
        vec![
            "landmark",
            "add",
            "--name",
            "a",
            "--x",
            "1",
            "--y",
            "1",
            "--source-coords",
        ],
        vec![
            "landmark", "add", "--name", "a", "--x", "99", "--y", "0", "--on", "guide",
        ],
    ] {
        assert_eq!(err_code(&file, &bad), "INVALID_ARGUMENT", "{bad:?}");
    }
}

#[test]
fn guide_landmarks_stay_on_the_picture() {
    let dir = TempDir::new().unwrap();
    let file = canvas(&dir, 64);
    let png = dir.path().join("ref.png");
    dot_png(&png, 8, 8, (2, 5));
    let set = ["guide", "set", "--input", s(&png)];
    // ガイドが無ければガイド側には置けない
    let on_guide = [
        "landmark", "add", "--name", "a", "--x", "1", "--y", "1", "--on", "guide",
    ];
    assert_eq!(err_code(&file, &on_guide), "INVALID_ARGUMENT");

    ok(&file, &set);
    let source = ["--on", "guide", "--source-coords"];
    add(&file, "dot", "2", "5", &source);
    // どの倍率・位置でも、印は見本の黒い画素が写った範囲の中心に来る
    for (x, y, scale) in [("0", "0", "8"), ("-3", "11", "3"), ("20", "7", "5")] {
        ok(
            &file,
            &[
                "guide",
                "adjust",
                "--x",
                x,
                "--y",
                y,
                "--scale",
                scale,
                "--opacity",
                "255",
            ],
        );
        let (_, view) = preview(&file, &["--guide", "--scale", "1"]);
        let points = view.opaque_points();
        let n = points.len() as f64;
        let center = |f: fn(&(u32, u32)) -> u32| points.iter().map(f).sum::<u32>() as f64 / n;
        let guide = &ok(&file, &["landmark", "list"])["landmarks"][0]["guide"];
        assert_eq!(
            (&guide["x"], &guide["y"]),
            (&json!(center(|p| p.0)), &json!(center(|p| p.1))),
            "x={x} y={y} scale={scale}"
        );
        // キャンバス座標で置き直しても、同じ元画像の点になる
        let (gx, gy) = (guide["x"].to_string(), guide["y"].to_string());
        let again = add(&file, "dot", &gx, &gy, &["--on", "guide"]);
        assert_eq!(
            (&again["guide"]["source_x"], &again["guide"]["source_y"]),
            (&json!(2.0), &json!(5.0))
        );
    }

    // 同じ大きさの画像への入れ替えでは残り、違う大きさなら消える。どちらも応答で分かる
    let data = ok(&file, &set);
    assert_eq!(data["kept_landmarks"], json!(["dot"]));
    assert!(data["warnings"][0].as_str().unwrap().contains("kept"));
    add(&file, "dot", "1", "1", &[]);
    let other = dir.path().join("other.png");
    dot_png(&other, 9, 8, (0, 0));
    let data = ok(&file, &["guide", "set", "--input", s(&other)]);
    assert_eq!(data["removed_landmarks"], json!(["dot"]));
    let list = ok(&file, &["landmark", "list"]);
    assert_eq!(list["landmarks"][0]["guide"], Value::Null);
    assert_eq!(
        list["landmarks"][0]["canvas"],
        json!({ "x": 1.0, "y": 1.0 }),
        "絵の側の点はガイドの入れ替えに影響されない"
    );
}

#[test]
fn markers_point_at_the_landmark_in_every_view() {
    let dir = TempDir::new().unwrap();
    let file = canvas(&dir, 40);
    let png = dir.path().join("ref.png");
    dot_png(&png, 40, 40, (39, 39));
    ok(&file, &["guide", "set", "--input", s(&png)]);
    add(&file, "a", "10", "6", &[]);
    add(&file, "b", "30", "6", &[]);
    add(&file, "a", "10", "30", &["--on", "guide"]);
    add(&file, "b", "30", "30", &["--on", "guide"]);

    // (表示の指定, a の絵の側の印の中心, ガイドの側の印の中心)
    for (view, canvas_at, guide_at) in [
        (vec!["--scale", "8"], (84, 52), (84, 244)),
        (vec!["--scale", "8", "--flip", "h"], (236, 52), (236, 244)),
        (vec!["--scale", "8", "--flip", "v"], (84, 268), (84, 76)),
        (
            vec!["--scale", "8", "--region", "4,2,36,38"],
            (52, 36),
            (52, 228),
        ),
        (
            vec!["--scale", "16", "--downscale", "4"],
            (42, 26),
            (42, 122),
        ),
        (
            vec!["--max-side", "320", "--grayscale"],
            (84, 52),
            (84, 244),
        ),
        // 余白(左 11・上 7)と、セルごとのグリッド線1本
        (vec!["--scale", "8", "--grid"], (106, 66), (106, 282)),
    ] {
        let (data, g) = preview(&file, &[view.clone(), vec!["--landmarks"]].concat());
        assert_eq!(data["landmarks"][0]["label"], "a");
        assert_eq!(data["landmarks"][0]["canvas"]["visible"], true);
        let ((cx, cy), (gx, gy)) = (canvas_at, guide_at);
        // 絵の側は +、ガイドの側は x。腕の先まであり、その外は縁取りの白
        for d in [0, 4] {
            assert_eq!(g.at(cx + d, cy), RED, "{view:?}");
            assert_eq!(g.at(cx, cy - d), RED, "{view:?}");
            assert_eq!(g.at(gx - d, gy - d), BLUE, "{view:?}");
            assert_eq!(g.at(gx - d, gy + d), BLUE, "{view:?}");
        }
        assert_eq!(
            (g.at(cx - 5, cy), g.at(gx, gy - 2)),
            (WHITE, WHITE),
            "{view:?}"
        );
    }

    // 補助線は同じ側の2点を結ぶ。絵は実線、ガイドは破線
    let (_, g) = preview(&file, &["--scale", "8", "--landmark-line", "a:b"]);
    let on_line = |y: u32, c: [u8; 4]| (140..220).filter(|x| g.at(*x, y) == c).count();
    assert_eq!(on_line(52, RED), 80);
    assert_eq!(on_line(244, BLUE), 40);

    // 切り抜きの外の点は描かず、見えていないことを返す
    let (data, g) = preview(
        &file,
        &["--scale", "8", "--landmarks", "--region", "0,0,20,20"],
    );
    assert_eq!(data["landmarks"][0]["guide"]["visible"], false);
    assert_eq!(data["landmarks"][1]["canvas"]["visible"], false);
    assert!(!g.px.contains(&BLUE));

    // 内蔵フォントに無い名前は番号で示す
    add(&file, "顎", "20", "20", &[]);
    let (data, _) = preview(&file, &["--landmarks"]);
    assert_eq!(data["landmarks"][2]["label"], "#3");

    // 片側ずつにしか無い組や未登録の点は結べない
    add(&file, "c", "5", "5", &["--on", "guide"]);
    for line in ["顎:c", "a:zzz", "a", "y:a:b"] {
        let args = ["preview", "--output", "unused.png", "--landmark-line", line];
        assert_eq!(err_code(&file, &args), "INVALID_ARGUMENT", "{line}");
    }
}

#[test]
fn landmarks_never_touch_the_artwork_or_history() {
    let dir = TempDir::new().unwrap();
    let file = canvas(&dir, 16);
    ok(
        &file,
        &["fill", "--x", "0", "--y", "0", "--color", "#336699"],
    );
    let before = grid(&file).px;
    add(&file, "a", "3", "4", &[]);
    add(&file, "b", "9", "4.5", &[]);

    assert_eq!(grid(&file).px, before);
    assert_eq!(preview(&file, &["--scale", "1"]).1.px, before);
    ok(&file, &["undo"]);
    assert_eq!(grid(&file).count_opaque(), 0, "undo は直前の描画を戻す");
    let info = ok(&file, &["info"]);
    assert_eq!(
        info["landmarks"][1]["canvas"],
        json!({ "x": 9.0, "y": 4.5 })
    );

    // 別のフレームでも同じ点を使う
    ok(&file, &["frame", "add"]);
    let data = ok(&file, &["measure", "--pair", "x:a:b"]);
    assert_eq!(data["distances"][0]["canvas"], 6.0);
    assert!(
        data.get("warnings").is_none(),
        "ガイドを使わないなら知らせは要らない"
    );

    // batch でまとめて登録でき、途中で失敗したら何も残らない
    let script = dir.path().join("batch.json");
    let write = |ops: Value| std::fs::write(&script, ops.to_string()).unwrap();
    let op = |name: &str, x: f64| json!({ "command": "landmark.add", "args": { "name": name, "x": x, "y": 1 } });
    write(json!([op("a", 5.0), op("c", 99.0)]));
    assert_eq!(err_code(&file, &["batch", s(&script)]), "INVALID_ARGUMENT");
    let a = |file: &Path| ok(file, &["landmark", "list"])["landmarks"][0]["canvas"]["x"].clone();
    assert_eq!(a(&file), 3.0);
    write(json!([op("a", 5.0), op("c", 7.0)]));
    ok(&file, &["batch", s(&script)]);
    assert_eq!(a(&file), 5.0);
}
