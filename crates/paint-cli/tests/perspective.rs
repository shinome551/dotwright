//! パース補助(issue #17)の E2E。座標の式そのものは paint-core の単体テストで、実際のカメラと比べる。
//! 実装前に洗い出した失敗モード:
//! 登録が保存されない・undo や checkpoint で消える・絵に影響する、等間隔の窓が画面でも等間隔になる、
//! 壁の辺が消失点に向かわない、project の出力が draw polygon に渡せない、視点の後ろの点が裏返って写る、
//! 地平線より上の点を地面の上とみなして無意味な値を返す。

mod common;

use common::*;
use serde_json::{json, Value};
use tempfile::TempDir;

fn xy(p: &Value) -> (f64, f64) {
    (p["x"].as_f64().unwrap(), p["y"].as_f64().unwrap())
}

#[test]
fn one_point_street_converges_and_draws() {
    let dir = TempDir::new().unwrap();
    let file = dir.path().join("c.paint");
    ok(&file, &["new", "--width", "128", "--height", "96"]);
    let project = ["perspective", "project", "--points"];
    assert_eq!(
        err_code(&file, &[&project[..], &["0,0,0"]].concat()),
        "INVALID_ARGUMENT",
        "未登録"
    );
    let before = ok(&file, &["analyze"]);
    ok(
        &file,
        &[
            "perspective",
            "set",
            "--horizon",
            "40",
            "--vp",
            "64",
            "--origin",
            "20,90",
            "--distance",
            "50",
        ],
    );
    assert_eq!(ok(&file, &["analyze"]), before, "絵には影響しない");

    // 等間隔の窓: 基準点は登録どおり、distance の奥で半分の大きさになり、間隔は奥ほど詰まる
    let d = ok(
        &file,
        &[&project[..], &["0,0,0 0,0,50 0,0,100 0,0,150 0,30,50"]].concat(),
    );
    let p = d["points"].as_array().unwrap();
    assert_eq!(xy(&p[0]), (20.0, 90.0));
    assert_eq!(xy(&p[1]), (42.0, 65.0));
    assert_eq!(p[1]["scale"], 0.5);
    assert_eq!(xy(&p[4]), (42.0, 50.0));
    assert_eq!(p[4]["pixel"], json!([42, 50]));
    let gaps: Vec<f64> = p[..4]
        .windows(2)
        .map(|w| xy(&w[1]).0 - xy(&w[0]).0)
        .collect();
    assert!(
        gaps[0] > gaps[1] && gaps[1] > gaps[2] && gaps[2] > 0.0,
        "{gaps:?}"
    );

    // 壁の上下の辺は消失点 (64, 40) を通る直線に乗り、出力はそのまま描ける
    let wall = ok(
        &file,
        &[&project[..], &["0,0,10 0,70,10 0,70,120 0,0,120"]].concat(),
    );
    let c: Vec<_> = wall["points"].as_array().unwrap().iter().map(xy).collect();
    for (a, b) in [(c[0], c[3]), (c[1], c[2])] {
        let cross = (b.0 - a.0) * (40.0 - a.1) - (b.1 - a.1) * (64.0 - a.0);
        assert!(cross.abs() < 0.1, "{a:?} {b:?}");
    }
    let polygon = wall["polygon"].as_str().unwrap();
    ok(
        &file,
        &[
            "draw", "polygon", "--points", polygon, "--color", "#ff0000", "--fill",
        ],
    );
    let b = ok(&file, &["analyze", "--fields", "non_transparent_bbox"]);
    let b = &b["non_transparent_bbox"];
    assert_eq!(b["x"], wall["points"][0]["pixel"][0]);
    assert_eq!(b["y"], wall["points"][1]["pixel"][1]);

    // undo でも登録は残り、画面の点から元の位置に戻せる
    ok(&file, &["undo"]);
    let d = ok(&file, &["perspective", "locate", "--points", "42,65 20,90"]);
    assert_eq!(d["points"][0]["at"], json!([0.0, 0.0, 50.0]));
    let d = ok(
        &file,
        &["perspective", "locate", "--points", "42,50", "--x", "0"],
    );
    assert_eq!(d["points"][0]["at"], json!([0.0, 30.0, 50.0]));

    for args in [
        &["perspective", "locate", "--points", "64,20"][..], // 地平線より上
        &[
            "perspective",
            "locate",
            "--points",
            "42,65",
            "--x",
            "0",
            "--z",
            "1",
        ],
        &["perspective", "project", "--points", "0,0,-50"], // 視点の真横
        &["perspective", "project", "--points", "0,0,-80"], // 視点の後ろ
        &["perspective", "project", "--points", "0,0"],
        &["perspective", "project", "--points", ""],
        &[
            "perspective",
            "set",
            "--horizon",
            "40",
            "--vp",
            "64",
            "--origin",
            "20,90",
            "--distance",
            "0",
        ],
        &[
            "perspective",
            "set",
            "--horizon",
            "40",
            "--vp",
            "64",
            "--origin",
            "20",
        ],
    ] {
        assert_eq!(err_code(&file, args), "INVALID_ARGUMENT", "{args:?}");
    }
    let info = ok(&file, &["info"]);
    assert_eq!(
        info["perspective"]["distance"], 50.0,
        "失敗しても登録は変わらない"
    );
    ok(&file, &["perspective", "clear"]);
    assert_eq!(
        ok(&file, &["perspective", "info"])["perspective"],
        Value::Null
    );
}

#[test]
fn two_point_box_recedes_to_both_vanishing_points() {
    let dir = TempDir::new().unwrap();
    let file = dir.path().join("c.paint");
    ok(&file, &["new", "--width", "129", "--height", "96"]);
    let set = ["perspective", "set", "--horizon", "40", "--origin", "64,90"];
    let two = [&set[..], &["--vp", "-36", "--vp2", "164"]].concat();
    let d = ok(&file, &two);
    // 中央から両側へ100ずつなので、距離も100
    assert_eq!(d["perspective"]["distance"], 100.0);

    let d = ok(
        &file,
        &[
            "perspective",
            "project",
            "--points",
            "0,0,0 0,40,0 60,0,0 60,40,0 0,0,60 0,40,60",
        ],
    );
    let p: Vec<_> = d["points"].as_array().unwrap().iter().map(xy).collect();
    assert_eq!(p[1], (64.0, 50.0));
    assert_eq!(p[2].0, p[3].0, "縦の辺は垂直");
    assert!(p[2].0 > 64.0 && p[4].0 < 64.0);
    // 左右対称な置き方なので、横と奥行きは鏡写しになる
    assert!((p[2].0 - 64.0 - (64.0 - p[4].0)).abs() < 1e-6);
    for (a, b, vp) in [
        (p[0], p[2], 164.0),
        (p[1], p[3], 164.0),
        (p[0], p[4], -36.0),
        (p[1], p[5], -36.0),
    ] {
        let cross = (b.0 - a.0) * (40.0 - a.1) - (b.1 - a.1) * (vp - a.0);
        assert!(cross.abs() < 0.2, "{a:?} {b:?} {vp}");
    }

    let same_side = [&set[..], &["--vp", "-36", "--vp2", "10"]].concat();
    assert_eq!(err_code(&file, &same_side), "INVALID_ARGUMENT");
    let with_distance = [&two[..], &["--distance", "80"]].concat();
    assert_eq!(err_code(&file, &with_distance), "INVALID_ARGUMENT");
}

/// 空間の座標での描画(提案2)。失敗モード: project で求めた座標で描いた場合と画素がずれる、
/// 登録がないまま描ける、両方の座標系を渡して片方が黙って無視される、batch で登録と描画をまとめられない、
/// batch が失敗したのに登録だけ残る。
#[test]
fn draw_in_space_matches_projected_points() {
    let dir = TempDir::new().unwrap();
    let file = dir.path().join("c.paint");
    ok(&file, &["new", "--width", "128", "--height", "96"]);
    let wall = "0,0,10 0,70,10 0,70,120 0,0,120";
    let frame = "0,20,15 0,35,15 0,35,25";
    let polygon = ["draw", "polygon", "--color", "#ff0000", "--fill"];
    let line = ["draw", "line", "--color", "#00ff00"];
    let with = |base: &[&'static str], rest: &[&str]| -> Vec<String> {
        base.iter().chain(rest).map(|s| s.to_string()).collect()
    };
    let run = |args: Vec<String>| ok(&file, &args.iter().map(String::as_str).collect::<Vec<_>>());
    let fails = |args: Vec<String>| {
        let args: Vec<_> = args.iter().map(String::as_str).collect();
        assert_eq!(err_code(&file, &args), "INVALID_ARGUMENT", "{args:?}");
    };
    let png = dir.path().join("c.png");
    let pixels = || {
        ok(&file, &["export", "--output", png.to_str().unwrap()]);
        read_png(&png)
    };
    let blank = pixels();
    fails(with(&polygon, &["--space", wall])); // 未登録
    ok(
        &file,
        &[
            "perspective",
            "set",
            "--horizon",
            "40",
            "--vp",
            "64",
            "--origin",
            "20,90",
            "--distance",
            "50",
        ],
    );

    run(with(&polygon, &["--space", wall]));
    let in_space = pixels();
    ok(&file, &["undo"]);
    assert_eq!(pixels(), blank);
    let d = ok(&file, &["perspective", "project", "--points", wall]);
    run(with(
        &polygon,
        &["--points", d["polygon"].as_str().unwrap()],
    ));
    assert_eq!(pixels(), in_space);

    // 折れ線は、区間ごとに引いたものと同じ範囲を通る
    run(with(&line, &["--space", frame]));
    let polyline = pixels();
    ok(&file, &["undo"]);
    assert_ne!(polyline, in_space);
    let d = ok(&file, &["perspective", "project", "--points", frame]);
    let px: Vec<_> = (0..3).map(|i| d["points"][i]["pixel"].clone()).collect();
    for s in px.windows(2) {
        let c: Vec<String> = [&s[0][0], &s[0][1], &s[1][0], &s[1][1]]
            .map(|v| v.to_string())
            .into();
        run(with(
            &line,
            &["--x1", &c[0], "--y1", &c[1], "--x2", &c[2], "--y2", &c[3]],
        ));
    }
    assert_eq!(pixels(), polyline);

    fails(with(&polygon, &[]));
    fails(with(
        &polygon,
        &["--space", wall, "--points", "1,1 5,5 9,1"],
    ));
    fails(with(&polygon, &["--space", "0,0,0 0,9,0 0,9,-60"])); // 視点の後ろ
    fails(with(&line, &["--space", "0,0,0"]));
    fails(with(&line, &["--space", frame, "--x1", "1"]));
    fails(with(&line, &["--x1", "1", "--y1", "1", "--x2", "1"]));
    assert_eq!(pixels(), polyline, "失敗した操作は何も描かない");
}

#[test]
fn batch_registers_and_draws_in_one_undo_step() {
    let dir = TempDir::new().unwrap();
    let file = dir.path().join("c.paint");
    let script = dir.path().join("ops.json");
    ok(&file, &["new", "--width", "128", "--height", "96"]);
    let window = |z: i32| {
        let (a, b) = (z + 2, z + 8);
        json!({ "command": "draw.polygon", "args": {
            "space": format!("0,20,{a} 0,40,{a} 0,40,{b} 0,20,{b}"), "color": "#ff0000", "fill": true } })
    };
    let set = json!({ "command": "perspective.set",
        "args": { "horizon": 40, "vp": 64, "origin": "20,90", "distance": 50 } });
    let batch = ["batch", script.to_str().unwrap()];

    let bad = json!({ "command": "draw.polygon", "args": { "space": "0,0", "color": "#ff0000" } });
    std::fs::write(&script, json!([set, window(0), bad]).to_string()).unwrap();
    err_code(&file, &batch);
    assert_eq!(
        ok(&file, &["perspective", "info"])["perspective"],
        Value::Null,
        "登録も戻る"
    );

    std::fs::write(
        &script,
        json!([set, window(0), window(20), window(40)]).to_string(),
    )
    .unwrap();
    let d = ok(&file, &batch);
    let changed: Vec<_> = (1..4)
        .map(|i| d["results"][i]["data"]["changed_pixels"].as_u64().unwrap())
        .collect();
    assert!(
        changed[0] > changed[1] && changed[1] > changed[2] && changed[2] > 0,
        "{changed:?}"
    );
    ok(&file, &["undo"]);
    let b = ok(&file, &["analyze", "--fields", "non_transparent_bbox"]);
    assert_eq!(b["non_transparent_bbox"], Value::Null);
}
