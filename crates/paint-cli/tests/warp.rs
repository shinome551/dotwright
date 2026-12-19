//! region warp(描いた後の局所変形)の E2E。
//! 実装前に洗い出した失敗モード:
//! 円の外まで変わる、中心の移動量が指定とずれる、動かした跡に穴・欠け・二重の縁が出る、
//! 内側の模様が置き去りになる、元に無い色が混ざる、キャンバス端から引くと透明が入る、
//! 移動が大きすぎて折り重なる、undo が複数段になる、batch / define への配線漏れ。

mod common;

use common::*;
use serde_json::json;
use std::path::{Path, PathBuf};
use tempfile::TempDir;

const SKIN: &str = "#e0a080";
const SHADE: &str = "#a06050";
const EDGE: &str = "#302020";

fn canvas(dir: &TempDir) -> PathBuf {
    let file = dir.path().join("p.paint");
    ok(
        &file,
        &["new", "--width", "64", "--height", "64", "--force"],
    );
    file
}

/// 縁2px(EDGE)・地(SKIN)・内側の影(SHADE)の同心楕円。
fn face(file: &Path) {
    for (x, size, color) in [("12", "40", EDGE), ("14", "36", SKIN), ("22", "20", SHADE)] {
        ok(
            file,
            &[
                "draw", "ellipse", "--x", x, "--y", x, "--width", size, "--height", size,
                "--color", color, "--fill",
            ],
        );
    }
}

fn warp(file: &Path, args: &[&str]) -> serde_json::Value {
    let mut all = vec!["region", "warp"];
    all.extend(args);
    ok(file, &all)
}

/// 条件を満たす画素の連結成分の数。`diagonal` なら斜めの隣もつながりとみなす。
fn components(g: &Grid, diagonal: bool, pick: impl Fn([u8; 4]) -> bool) -> usize {
    let (w, h) = (g.w as i32, g.h as i32);
    let mut seen = vec![false; g.px.len()];
    let mut count = 0;
    for start in 0..g.px.len() as i32 {
        let mut stack = vec![(start % w, start / w)];
        let mut found = false;
        while let Some((x, y)) = stack.pop() {
            if x < 0 || y < 0 || x >= w || y >= h {
                continue;
            }
            let i = (y * w + x) as usize;
            if seen[i] || !pick(g.px[i]) {
                continue;
            }
            seen[i] = true;
            found = true;
            for dy in -1..=1 {
                for dx in -1..=1 {
                    if diagonal || dx == 0 || dy == 0 {
                        stack.push((x + dx, y + dy));
                    }
                }
            }
        }
        count += found as usize;
    }
    count
}

#[test]
fn pushes_and_pulls_an_outline_without_breaking_it() {
    let dir = TempDir::new().unwrap();
    // 右の輪郭(x=51, y=32)を、外へ膨らませる / 内へへこませる / 斜めにずらす
    for falloff in ["smooth", "linear"] {
        for (dx, dy) in [(6, 0), (-6, 0), (4, -4), (0, 6)] {
            let f = canvas(&dir);
            face(&f);
            let before = grid(&f);
            let (dxs, dys) = (dx.to_string(), dy.to_string());
            let args = [
                "--x",
                "51",
                "--y",
                "32",
                "--radius",
                "12",
                "--dx",
                &dxs,
                "--dy",
                &dys,
                "--falloff",
                falloff,
            ];
            let d = warp(&f, &args);
            let after = grid(&f);
            let label = format!("{falloff} {dx},{dy}\n{}", after.dump());

            let mut changed = 0;
            for y in 0..64u32 {
                for x in 0..64u32 {
                    if before.at(x, y) == after.at(x, y) {
                        continue;
                    }
                    changed += 1;
                    let (rx, ry) = (x as i32 - 51, y as i32 - 32);
                    assert!(rx * rx + ry * ry < 144, "({x},{y}) is outside: {label}");
                }
            }
            assert!(changed > 0, "{label}");
            assert_eq!(d["changed_pixels"], changed, "{label}");
            // 中心の絵は指定した分だけちょうど動く
            let moved = after.at((51 + dx) as u32, (32 + dy) as u32);
            assert_eq!(moved, before.at(51, 32), "{label}");

            // 縁・地・影・外側がそれぞれ1つながりのまま(穴・欠け・二重の縁がない)
            // 縁は急な所で1pxまで細り、斜めにつながることがある
            for color in [EDGE, SKIN, SHADE] {
                assert_eq!(
                    components(&after, color == EDGE, |c| c == rgba(color)),
                    1,
                    "{color} {label}"
                );
            }
            assert_eq!(components(&after, false, |c| c[3] == 0), 1, "{label}");
            // 元の色だけを使う
            assert!(
                after.px.iter().all(|c| before.px.contains(c)),
                "new color: {label}"
            );

            ok(&f, &["undo"]);
            assert_eq!(grid(&f).px, before.px, "undo {label}");
        }
    }
}

#[test]
fn inner_pattern_moves_together() {
    let dir = TempDir::new().unwrap();
    let f = canvas(&dir);
    face(&f);
    // 影の右端(x=41)を中心に引くと、影の境界も一緒に動く
    warp(
        &f,
        &["--x", "41", "--y", "32", "--radius", "10", "--dx", "4"],
    );
    let g = grid(&f);
    assert_eq!(g.at(45, 32), rgba(SHADE), "{}", g.dump());
    assert_eq!(g.at(46, 32), rgba(SKIN), "{}", g.dump());
}

#[test]
fn pulling_from_the_canvas_edge_extends_the_edge_pixels() {
    let dir = TempDir::new().unwrap();
    let f = canvas(&dir);
    ok(
        &f,
        &[
            "draw", "rect", "--x", "0", "--y", "0", "--width", "64", "--height", "64", "--color",
            SKIN, "--fill",
        ],
    );
    let d = warp(
        &f,
        &["--x", "0", "--y", "32", "--radius", "20", "--dx", "8"],
    );
    assert_eq!(d["changed_pixels"], 0);
    assert_eq!(grid(&f).count_opaque(), 64 * 64);
}

#[test]
fn zero_move_and_bad_arguments_change_nothing() {
    let dir = TempDir::new().unwrap();
    let f = canvas(&dir);
    face(&f);
    let before = grid(&f);
    let d = warp(&f, &["--x", "51", "--y", "32", "--radius", "12"]);
    assert_eq!(d["changed_pixels"], 0);
    for args in [
        ["--radius", "12", "--dx", "6.1"], // 半径の半分を超える
        ["--radius", "0", "--dx", "0"],
        ["--radius", "NaN", "--dx", "1"],
    ] {
        let mut all = vec!["region", "warp", "--x", "51", "--y", "32"];
        all.extend(args);
        assert_eq!(err_code(&f, &all), "INVALID_ARGUMENT", "{args:?}");
    }
    assert_eq!(grid(&f).px, before.px);
}

#[test]
fn works_in_batch_and_definition() {
    let dir = TempDir::new().unwrap();
    let direct = canvas(&dir);
    face(&direct);
    warp(
        &direct,
        &["--x", "51", "--y", "32", "--radius", "12", "--dx", "5"],
    );
    let expected = grid(&direct).px;

    let ellipse = |x: i32, size: i32, color: &str| {
        json!({"command": "draw.ellipse", "args": {"x": x, "y": x, "width": size, "height": size,
               "color": color, "fill": true}})
    };
    let ops = json!([
        ellipse(12, 40, EDGE),
        ellipse(14, 36, SKIN),
        ellipse(22, 20, SHADE),
        {"command": "region.warp", "args": {"x": 51, "y": 32, "radius": 12, "dx": 5}}
    ]);
    let path = dir.path().join("ops.json");
    let f = dir.path().join("batch.paint");
    ok(&f, &["new", "--width", "64", "--height", "64"]);
    std::fs::write(&path, ops.to_string()).unwrap();
    ok(&f, &["batch", path.to_str().unwrap()]);
    assert_eq!(grid(&f).px, expected);

    let f = dir.path().join("place.paint");
    ok(&f, &["new", "--width", "64", "--height", "64"]);
    let def = json!({"name": "face", "width": 64, "height": 64, "operations": ops});
    std::fs::write(&path, def.to_string()).unwrap();
    ok(&f, &["define", "--input", path.to_str().unwrap()]);
    ok(&f, &["place", "--name", "face", "--x", "0", "--y", "0"]);
    assert_eq!(grid(&f).px, expected);
}
