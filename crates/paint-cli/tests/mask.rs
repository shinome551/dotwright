//! 描く範囲の制限(--mask-layer)と滑らかな閉曲線(polygon --smooth)の E2E。
//! 実装前に洗い出した失敗モード:
//! mask: 一部の描画コマンドだけ効かない、鏡写しがマスクの外へ出る、アクティブレイヤーをマスクにすると一時バッファで
//!   判定してしまう、下地と同色の画素を数え違える、blend が二重に掛かる、存在しないレイヤーで絵が壊れる、
//!   深度付きレイヤーで効かない、fill がマスクの外を回り込む・grow で外へ出る。
//! smooth: 頂点を通らない、輪郭に L 字の角が残る、内側の色が輪郭の外へ漏れる、キャンバスの端に偽の輪郭が出る、
//!   角の指定が効かない、閉じるために書いた末尾の点が角になる、点が足りないときに落ちる。

mod common;

use std::path::PathBuf;

use common::*;
use tempfile::TempDir;

const RED: &str = "#ff0000";
const BLUE: &str = "#0000ff";

/// 16x16。body レイヤーの (4,4)-(11,11) が赤い正方形で、その上の shade がアクティブ。
fn scene(dir: &TempDir) -> PathBuf {
    let f = dir.path().join("c.paint");
    ok(&f, &["new", "--width", "16", "--height", "16"]);
    ok(&f, &["layer", "add", "--name", "body"]);
    ok(
        &f,
        &split("draw rect --x 4 --y 4 --width 8 --height 8 --color #ff0000 --fill"),
    );
    ok(&f, &["layer", "add", "--name", "shade"]);
    f
}

fn split(s: &str) -> Vec<&str> {
    s.split(' ').collect()
}

fn blue_points(g: &Grid) -> Vec<(u32, u32)> {
    g.opaque_points()
        .into_iter()
        .filter(|&(x, y)| g.at(x, y) == rgba(BLUE))
        .collect()
}

fn in_body(&(x, y): &(u32, u32)) -> bool {
    (4..12).contains(&x) && (4..12).contains(&y)
}

#[test]
fn every_draw_command_stays_inside_the_mask() {
    let dir = TempDir::new().unwrap();
    let f = scene(&dir);
    let legend = r##"{"#": "#0000ff"}"##;
    let cases: Vec<Vec<&str>> = vec![
        split("draw line --x1 0 --y1 6 --x2 15 --y2 6 --color #0000ff"),
        split("draw line --x1 0 --y1 6 --x2 15 --y2 6 --width 3 --color #0000ff"),
        split("draw rect --x 0 --y 0 --width 8 --height 8 --color #0000ff --fill"),
        split("draw ellipse --x 0 --y 0 --width 10 --height 10 --color #0000ff --fill"),
        vec![
            "draw",
            "polygon",
            "--points",
            "0,0 15,0 0,15",
            "--color",
            BLUE,
            "--fill",
        ],
        vec![
            "draw",
            "polygon",
            "--smooth",
            "--points",
            "0,0 10,0 10,10 0,10",
            "--color",
            BLUE,
            "--fill",
        ],
        vec![
            "draw",
            "curve",
            "--points",
            "0,0 8,8 15,3",
            "--color",
            BLUE,
            "--width",
            "4",
        ],
        split("draw text --x 1 --y 5 --text ABC --color #0000ff"),
        split("draw gradient --x 0 --y 0 --width 16 --height 6 --from #0000ff --to #0000ff"),
        vec![
            "draw", "grid", "--x", "2", "--y", "5", "--map", "#####", "--legend", legend,
        ],
    ];
    for case in cases {
        let free = ok(&f, &case);
        let all = blue_points(&grid(&f));
        ok(&f, &["undo"]);
        let mut masked = case.clone();
        masked.extend(["--mask-layer", "body"]);
        let d = ok(&f, &masked);
        let got = blue_points(&grid(&f));
        ok(&f, &["undo"]);
        let want: Vec<_> = all.iter().copied().filter(in_body).collect();
        assert!(
            !want.is_empty() && want.len() < all.len(),
            "weak case {case:?}"
        );
        assert_eq!(got, want, "{case:?}");
        assert_eq!(d["changed_pixels"], want.len(), "{case:?}");
        assert_eq!(
            d["masked_pixels"].as_u64().unwrap() + want.len() as u64,
            free["changed_pixels"].as_u64().unwrap(),
            "{case:?}"
        );
    }
}

#[test]
fn mask_can_be_the_active_layer_and_applies_to_mirror_images() {
    let dir = TempDir::new().unwrap();
    let f = scene(&dir);
    ok(&f, &["layer", "select", "--name", "body"]);
    ok(
        &f,
        &split("draw rect --x 0 --y 5 --width 6 --height 1 --color #0000ff --fill --mirror-x --mask-layer body"),
    );
    assert_eq!(blue_points(&grid(&f)), [(4, 5), (5, 5), (10, 5), (11, 5)]);
    ok(&f, &["undo"]);
    // 透明で消すときも、マスクは消す前の状態で決まる
    let d = ok(
        &f,
        &split("draw rect --x 0 --y 0 --width 5 --height 16 --color transparent --fill --mask-layer body"),
    );
    assert_eq!(d["changed_pixels"], 8);
    assert_eq!(grid(&f).count_opaque(), 56);
}

#[test]
fn masked_blend_is_applied_once() {
    let dir = TempDir::new().unwrap();
    let f = scene(&dir);
    ok(&f, &["layer", "select", "--name", "body"]);
    ok(
        &f,
        &split("draw rect --x 0 --y 4 --width 16 --height 1 --color #0000ff80 --fill --blend --mirror-x --mask-layer body"),
    );
    let g = grid(&f);
    assert_eq!(g.at(5, 4), [127, 0, 128, 255]);
    assert_eq!(g.at(5, 5), rgba(RED));
    assert_eq!(g.count_opaque(), 64);
}

#[test]
fn mask_reports_misses_and_unknown_layers() {
    let dir = TempDir::new().unwrap();
    let f = scene(&dir);
    let base = "draw rect --x 0 --y 0 --width 3 --height 3 --color #0000ff --fill --mask-layer";
    let (success, json) = paint(&f, &split(&format!("{base} body")));
    assert!(success);
    assert_eq!(json["data"]["changed_pixels"], 0);
    assert!(
        json.to_string().contains("outside the mask layer"),
        "{json}"
    );
    assert_eq!(
        err_code(&f, &split(&format!("{base} nope"))),
        "UNKNOWN_LAYER"
    );
    assert_eq!(grid(&f).count_opaque(), 64);
}

#[test]
fn mask_works_with_depth() {
    let dir = TempDir::new().unwrap();
    let f = scene(&dir);
    ok(&f, &["layer", "add", "--name", "solid", "--depth-buffer"]);
    ok(
        &f,
        &split("draw rect --x 0 --y 0 --width 6 --height 16 --color #0000ff --fill --depth 1 --mask-layer body"),
    );
    let blue = blue_points(&grid(&f));
    assert_eq!(blue.len(), 16);
    assert!(blue.iter().all(in_body));
}

#[test]
fn fill_is_limited_to_the_mask() {
    let dir = TempDir::new().unwrap();
    let f = scene(&dir);
    // 空のレイヤーでも、マスクの形だけが塗られる。grow でも外へ出ない
    let d = ok(
        &f,
        &split("fill --x 5 --y 5 --color #0000ff --grow 3 --mask-layer body"),
    );
    assert_eq!(d["changed_pixels"], 64);
    assert!(blue_points(&grid(&f)).iter().all(in_body));
    ok(&f, &["undo"]);
    assert_eq!(
        err_code(
            &f,
            &split("fill --x 0 --y 0 --color #0000ff --mask-layer body")
        ),
        "INVALID_ARGUMENT"
    );
    // マスクが2つに分かれていれば、開始点のある側だけを塗る
    ok(&f, &["layer", "select", "--name", "body"]);
    ok(
        &f,
        &split("draw line --x1 7 --y1 4 --x2 7 --y2 11 --color transparent"),
    );
    ok(&f, &["layer", "select", "--name", "shade"]);
    let d = ok(
        &f,
        &split("fill --x 5 --y 5 --color #0000ff --mask-layer body"),
    );
    assert_eq!(d["changed_pixels"], 24);
}

fn blank(dir: &TempDir, size: &str) -> PathBuf {
    let f = dir.path().join("s.paint");
    ok(&f, &["new", "--width", size, "--height", size, "--force"]);
    f
}

fn smooth(f: &std::path::Path, points: &str, extra: &[&str]) -> Grid {
    let mut args = vec![
        "draw", "polygon", "--smooth", "--points", points, "--color", RED,
    ];
    args.extend(extra);
    ok(f, &args);
    grid(f)
}

#[test]
fn smooth_passes_through_points_and_bulges_between_them() {
    let dir = TempDir::new().unwrap();
    let f = blank(&dir, "32");
    let g = smooth(&f, "16,4 28,16 16,28 4,16", &[]);
    for (x, y) in [(16, 4), (28, 16), (16, 28), (4, 16)] {
        assert!(g.opaque(x, y), "({x},{y})\n{}", g.dump());
    }
    // 直線で結ぶと (22,10) を通る。曲線はその外側
    assert!(!g.opaque(22, 10), "{}", g.dump());
    // 1px 幅: 2x2 の塊(L 字の角)が無い
    for y in 0..31 {
        for x in 0..31 {
            let n = [(0, 0), (1, 0), (0, 1), (1, 1)]
                .iter()
                .filter(|d| g.opaque(x + d.0, y + d.1))
                .count();
            assert!(n < 3, "corner at ({x},{y})\n{}", g.dump());
        }
    }
}

#[test]
fn smooth_fill_never_leaks_outside_the_stroke() {
    let dir = TempDir::new().unwrap();
    for points in [
        "16,4 28,16 16,28 4,16",
        "16,8 25,9 28,17 22,27 16,26 10,27 4,17 7,9",
        "3.5,9.2 14,2.7 29.1,11 20,28.4 9,22",
        "2,8 2,8 10,3 18,8 18,8 10,13",
    ] {
        let f = blank(&dir, "32");
        let g = smooth(&f, points, &["--fill", "--stroke", BLUE]);
        let mut inside = 0;
        for (x, y) in g.opaque_points() {
            if g.at(x, y) == rgba(RED) {
                inside += 1;
                for (nx, ny) in [(x - 1, y), (x + 1, y), (x, y - 1), (x, y + 1)] {
                    assert!(g.opaque(nx, ny), "leak at ({x},{y}) {points}\n{}", g.dump());
                }
            }
        }
        assert!(inside > 20, "{points}");
    }
}

#[test]
fn smooth_corners_and_closing_point() {
    let dir = TempDir::new().unwrap();
    let square = "4,4 20,4 20,20 4,20";
    let round = smooth(&blank(&dir, "32"), square, &["--fill"]);
    // 閉じるために末尾へ書いた先頭の点は、形を変えない
    let closed = smooth(&blank(&dir, "32"), &format!("{square} 4,4"), &["--fill"]);
    assert!(round.px == closed.px, "{}", closed.dump());
    assert!(round.opaque(12, 3), "{}", round.dump());
    // すべて角なら、ただの多角形
    let doubled = "4,4 4,4 20,4 20,4 20,20 20,20 4,20 4,20";
    let corners = smooth(&blank(&dir, "32"), doubled, &["--fill"]);
    let f = blank(&dir, "32");
    ok(
        &f,
        &[
            "draw", "polygon", "--points", square, "--color", RED, "--fill",
        ],
    );
    assert!(corners.px == grid(&f).px, "{}", corners.dump());
}

#[test]
fn smooth_clips_without_a_false_edge_and_rejects_too_few_points() {
    let dir = TempDir::new().unwrap();
    let f = blank(&dir, "16");
    let g = smooth(&f, "8,-20 40,8 8,40 -20,8", &["--fill", "--stroke", BLUE]);
    assert!(g.px.iter().all(|&c| c == rgba(RED)), "{}", g.dump());
    for points in ["1,1 5,5", "1,1 1,1 5,5 5,5", "1,1 5,5 1,1"] {
        assert_eq!(
            err_code(
                &f,
                &["draw", "polygon", "--smooth", "--points", points, "--color", RED]
            ),
            "INVALID_ARGUMENT",
            "{points}"
        );
    }
}

#[test]
fn mask_and_smooth_work_in_batch() {
    let dir = TempDir::new().unwrap();
    let f = scene(&dir);
    let ops = dir.path().join("ops.json");
    std::fs::write(
        &ops,
        r##"[{"command": "draw.polygon", "args": {"points": "0,0 10,0 10,10 0,10", "smooth": true, "fill": true, "color": "#0000ff", "mask_layer": "body"}}]"##,
    )
    .unwrap();
    ok(&f, &["batch", ops.to_str().unwrap()]);
    let blue = blue_points(&grid(&f));
    assert!(blue.len() > 40 && blue.iter().all(in_body));
}
