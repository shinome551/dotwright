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
