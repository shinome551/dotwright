//! `sheet export` の範囲指定(--region)とコマ指定(--frames)の E2E。
//! 実装前に洗い出した失敗モード: 切り抜き位置がずれる、書いた順に並ばない、端数セルに前のコマが残る、
//!   範囲の終わりや間隔が1つずれる、存在しないコマで落ちる、省略時の出力が変わる、失敗しても画像を書く。

mod common;

use std::path::{Path, PathBuf};

use common::*;
use serde_json::{json, Value};
use tempfile::TempDir;

/// 8x4 で6コマ。コマ i は (i,1) の1画素だけが赤く、ほかは透明。
fn animation(dir: &TempDir) -> PathBuf {
    let f = dir.path().join("a.paint");
    ok(&f, &["new", "--width", "8", "--height", "4"]);
    for i in 0..6 {
        if i > 0 {
            ok(&f, &["frame", "add"]);
        }
        let x = i.to_string();
        ok(
            &f,
            &["draw", "pixel", "--x", &x, "--y", "1", "--color", "#ff0000"],
        );
    }
    f
}

fn sheet(file: &Path, args: &[&str]) -> (Value, Grid) {
    let out = file.with_extension("sheet.png");
    let mut all = vec!["sheet", "export", "--output", out.to_str().unwrap()];
    all.extend_from_slice(args);
    let data = ok(file, &all);
    let (w, h, px) = read_png(&out);
    (data, Grid { w, h, px })
}

#[test]
fn default_output_is_unchanged() {
    let dir = TempDir::new().unwrap();
    let (data, g) = sheet(&animation(&dir), &[]);
    assert_eq!((g.w, g.h), (48, 4));
    assert_eq!(
        g.opaque_points(),
        (0..6).map(|i| (i * 8 + i, 1)).collect::<Vec<_>>()
    );
    assert_eq!(data["frame_count"], 6);
    assert!(data.get("frames").is_none() && data.get("region").is_none());
}

#[test]
fn frames_are_laid_out_in_the_written_order() {
    let dir = TempDir::new().unwrap();
    let f = animation(&dir);
    // 継ぎ目をまたぐ並び。5枚を2列にすると、最後の1セルは空く
    let (data, g) = sheet(&f, &["--frames", "4-5, 0-2", "--columns", "2"]);
    assert_eq!(data["frames"], json!([4, 5, 0, 1, 2]));
    assert_eq!(
        (&data["frame_count"], &data["rows"]),
        (&json!(5), &json!(3))
    );
    assert_eq!(g.opaque_points(), [(4, 1), (13, 1), (0, 5), (9, 5), (2, 9)]);
    // 間隔つき。終わりの番号は、間隔が合えば含む
    let frames = |spec: &str| sheet(&f, &["--frames", spec]).0["frames"].clone();
    assert_eq!(frames("0-4:2"), json!([0, 2, 4]));
    assert_eq!(frames("0-5:2"), json!([0, 2, 4]));
    assert_eq!(frames("3"), json!([3]));
}

#[test]
fn region_crops_every_frame() {
    let dir = TempDir::new().unwrap();
    let f = animation(&dir);
    let args = ["--frames", "1-4", "--scale", "2", "--region"];
    let (data, g) = sheet(&f, &[&args[..], &["2,1,2,3"]].concat());
    assert_eq!(
        data["region"],
        json!({ "x": 2, "y": 1, "width": 2, "height": 3 })
    );
    assert_eq!((g.w, g.h), (16, 6));
    // 範囲内に赤があるのはコマ2(左の列)とコマ3(右の列)だけ
    let expected: Vec<_> = [0, 1]
        .iter()
        .flat_map(|&y| [4, 5, 10, 11].map(|x| (x, y)))
        .collect();
    assert_eq!(g.opaque_points(), expected);
    // 登録名でも同じ画像になる
    let rect = ["--x", "2", "--y", "1", "--width", "2", "--height", "3"];
    ok(
        &f,
        &[&["region", "define", "--name", "tail"][..], &rect].concat(),
    );
    let (_, named) = sheet(&f, &[&args[..], &["tail"]].concat());
    assert_eq!(named.px, g.px);
}

#[test]
fn invalid_arguments_write_nothing() {
    let dir = TempDir::new().unwrap();
    let f = animation(&dir);
    let out = dir.path().join("none.png");
    let code = |args: &[&str]| {
        let base = ["sheet", "export", "--output", out.to_str().unwrap()];
        err_code(&f, &[&base[..], args].concat())
    };
    for spec in [
        "", "6", "0-6", "3-1", "0-4:0", "1,1", "0-3,2", "a", "1-", "0,,1", "0:2",
    ] {
        assert_eq!(code(&["--frames", spec]), "INVALID_ARGUMENT", "{spec:?}");
    }
    assert_eq!(code(&["--region", "nope"]), "UNKNOWN_REGION");
    assert_eq!(code(&["--region", "6,0,4,4"]), "OUT_OF_BOUNDS");
    assert!(!out.exists());
}
