//! P1 描画プリミティブ(ellipse / polygon / 太線 / curve / outline)の E2E。
//! 実装前に洗い出した失敗モードを1ケースずつ固定する:
//! 退化楕円・偶数幅の非対称・自己交差多角形の塗り規則・キャンバス外頂点のクリップ・
//! 太線の端点形状と斜めの隙間・曲線の途切れ・破線の周期・outline の端/冪等性・
//! パレット制約と batch / undo への配線漏れ。

mod common;

use common::*;
use serde_json::json;
use std::collections::HashSet;
use tempfile::TempDir;

const W: &str = "#ffffff";
const K: &str = "#000000";

fn canvas(dir: &TempDir, w: u32, h: u32) -> std::path::PathBuf {
    let file = dir.path().join("p.paint");
    ok(
        &file,
        &[
            "new",
            "--width",
            &w.to_string(),
            "--height",
            &h.to_string(),
            "--force",
        ],
    );
    file
}

fn is_mirror_symmetric(g: &Grid) -> bool {
    (0..g.h).all(|y| {
        (0..g.w).all(|x| g.opaque(x, y) == g.opaque(g.w - 1 - x, y))
            && (0..g.w).all(|x| g.opaque(x, y) == g.opaque(x, g.h - 1 - y))
    })
}

/// 不透明ピクセル全体が8連結の1成分か(曲線の途切れ検出)。
fn single_8_component(g: &Grid) -> bool {
    let pts: HashSet<(i64, i64)> = g
        .opaque_points()
        .into_iter()
        .map(|(x, y)| (x as i64, y as i64))
        .collect();
    let Some(&start) = pts.iter().next() else {
        return false;
    };
    let mut seen = HashSet::from([start]);
    let mut stack = vec![start];
    while let Some((x, y)) = stack.pop() {
        for dx in -1..=1 {
            for dy in -1..=1 {
                let n = (x + dx, y + dy);
                if pts.contains(&n) && seen.insert(n) {
                    stack.push(n);
                }
            }
        }
    }
    seen.len() == pts.len()
}

// ---------------------------------------------------------------- ellipse

#[test]
fn ellipse_degenerate_sizes() {
    let dir = TempDir::new().unwrap();
    let f = canvas(&dir, 8, 8);
    // 0 幅は引数エラー(矩形と同じ扱い)
    let ellipse0 = [
        "draw", "ellipse", "--x", "1", "--y", "1", "--width", "0", "--height", "3", "--color", W,
    ];
    assert_eq!(err_code(&f, &ellipse0), "INVALID_ARGUMENT");
    // 1x1 は 1px(消えない)
    let d = ok(
        &f,
        &[
            "draw", "ellipse", "--x", "2", "--y", "2", "--width", "1", "--height", "1", "--color",
            W,
        ],
    );
    assert_eq!(d["changed_pixels"], 1);
    assert!(grid(&f).opaque(2, 2));
    // 1x5 は縦線(輪郭のみでも全ピクセルが縁)
    let f = canvas(&dir, 8, 8);
    let d = ok(
        &f,
        &[
            "draw", "ellipse", "--x", "3", "--y", "0", "--width", "1", "--height", "5", "--color",
            W,
        ],
    );
    assert_eq!(d["changed_pixels"], 5);
    let g = grid(&f);
    assert!((0..5).all(|y| g.opaque(3, y)), "{}", g.dump());
}

#[test]
fn ellipse_even_and_odd_sizes_are_symmetric() {
    let dir = TempDir::new().unwrap();
    for (w, h) in [(4, 4), (6, 4), (5, 5), (7, 4), (8, 8)] {
        let f = canvas(&dir, w, h);
        let ws = w.to_string();
        let hs = h.to_string();
        ok(
            &f,
            &[
                "draw", "ellipse", "--x", "0", "--y", "0", "--width", &ws, "--height", &hs,
                "--color", W, "--fill",
            ],
        );
        let g = grid(&f);
        assert!(
            is_mirror_symmetric(&g),
            "{w}x{h} not symmetric:\n{}",
            g.dump()
        );
        // bbox を使い切る(上下左右の辺に接する)
        assert!(
            (0..w).any(|x| g.opaque(x, 0)) && (0..h).any(|y| g.opaque(0, y)),
            "{}",
            g.dump()
        );
    }
    // 5x5 の塗りは 3,5,5,5,3
    let f = canvas(&dir, 5, 5);
    let d = ok(
        &f,
        &[
            "draw", "ellipse", "--x", "0", "--y", "0", "--width", "5", "--height", "5", "--color",
            W, "--fill",
        ],
    );
    assert_eq!(d["changed_pixels"], 21);
    assert_eq!(grid(&f).dump(), ".###.\n#####\n#####\n#####\n.###.");
}

#[test]
fn ellipse_fill_with_stroke_in_one_op() {
    let dir = TempDir::new().unwrap();
    let f = canvas(&dir, 7, 7);
    let d = ok(
        &f,
        &[
            "draw", "ellipse", "--x", "1", "--y", "1", "--width", "5", "--height", "5", "--color",
            W, "--fill", "--stroke", K,
        ],
    );
    assert_eq!(d["changed_pixels"], 21);
    let g = grid(&f);
    assert_eq!(g.at(3, 3), rgba(W)); // 内部
    assert_eq!(g.at(1, 3), rgba(K)); // 左端の縁
    assert_eq!(g.at(3, 1), rgba(K)); // 上端の縁
    assert_eq!(g.at(2, 2), rgba(W)); // 斜め内側は塗り色
    assert_eq!(g.at(0, 0)[3], 0); // bbox 外は不変
    assert_eq!(g.at(1, 1)[3], 0); // bbox 角は楕円外
}

#[test]
fn ellipse_outline_is_closed() {
    let dir = TempDir::new().unwrap();
    let f = canvas(&dir, 7, 7);
    let d = ok(
        &f,
        &[
            "draw", "ellipse", "--x", "1", "--y", "1", "--width", "5", "--height", "5", "--color",
            K,
        ],
    );
    assert_eq!(d["changed_pixels"], 12);
    assert_eq!(grid(&f).at(3, 3)[3], 0);
    // 輪郭が4連結で閉じていれば、内部の fill は外へ漏れない
    let d = ok(&f, &["fill", "--x", "3", "--y", "3", "--color", W]);
    assert_eq!(d["changed_pixels"], 9);
    assert_eq!(grid(&f).at(0, 0)[3], 0);
}

#[test]
fn ellipse_clips_outside_canvas() {
    let dir = TempDir::new().unwrap();
    let f = canvas(&dir, 4, 4);
    let d = ok(
        &f,
        &[
            "draw", "ellipse", "--x", "-2", "--y", "-2", "--width", "5", "--height", "5",
            "--color", W, "--fill",
        ],
    );
    assert_eq!(d["changed_pixels"], 8);
    let d = ok(
        &f,
        &[
            "draw", "ellipse", "--x", "50", "--y", "50", "--width", "5", "--height", "5",
            "--color", W, "--fill",
        ],
    );
    assert_eq!(d["changed_pixels"], 0);
    // 巨大 bbox でもキャンバス外は走査しない(時間内に終わる)
    let d = ok(
        &f,
        &[
            "draw", "ellipse", "--x", "-100000", "--y", "-100000", "--width", "200004", "--height",
            "200004", "--color", W,
        ],
    );
    assert_eq!(d["changed_pixels"], 0); // キャンバスは楕円の内部に完全に含まれ、縁に掛からない
}

// ---------------------------------------------------------------- polygon

#[test]
fn polygon_fill_includes_edges_like_rect() {
    let dir = TempDir::new().unwrap();
    let f = canvas(&dir, 8, 8);
    let d = ok(
        &f,
        &[
            "draw",
            "polygon",
            "--points",
            "0,0 4,0 4,4 0,4",
            "--color",
            W,
            "--fill",
        ],
    );
    assert_eq!(d["changed_pixels"], 25);
    let f = canvas(&dir, 8, 8);
    let d = ok(
        &f,
        &[
            "draw",
            "polygon",
            "--points",
            "0,0 4,0 4,4 0,4",
            "--color",
            W,
        ],
    );
    assert_eq!(d["changed_pixels"], 16);
    assert_eq!(grid(&f).at(2, 2)[3], 0);
}

#[test]
fn polygon_self_intersection_fill_rule() {
    let dir = TempDir::new().unwrap();
    let star = "10,0 16,18 0,7 20,7 4,18";
    // 偶奇(既定): 星の中心の五角形は穴
    let f = canvas(&dir, 21, 21);
    ok(
        &f,
        &["draw", "polygon", "--points", star, "--color", W, "--fill"],
    );
    let g = grid(&f);
    assert!(!g.opaque(10, 10), "{}", g.dump());
    assert!(g.opaque(10, 3), "{}", g.dump());
    // 非ゼロ: 中心も塗られる
    let f = canvas(&dir, 21, 21);
    ok(
        &f,
        &[
            "draw", "polygon", "--points", star, "--color", W, "--fill", "--rule", "nonzero",
        ],
    );
    let g = grid(&f);
    assert!(g.opaque(10, 10) && g.opaque(10, 3), "{}", g.dump());
}

#[test]
fn polygon_vertices_outside_canvas_are_clipped() {
    let dir = TempDir::new().unwrap();
    let f = canvas(&dir, 8, 8);
    let d = ok(
        &f,
        &[
            "draw",
            "polygon",
            "--points",
            "-5,-5 10,-5 -5,10",
            "--color",
            W,
            "--fill",
        ],
    );
    assert_eq!(d["changed_pixels"], 21); // x+y<=5 の三角形
    let g = grid(&f);
    assert!(g.opaque(0, 5) && g.opaque(5, 0) && !g.opaque(3, 3));
}

#[test]
fn polygon_rejects_bad_points() {
    let dir = TempDir::new().unwrap();
    let f = canvas(&dir, 8, 8);
    for pts in [
        "1,2 3,4",
        "a,b 1,1 2,2",
        "1,2,3 4,5 6,7",
        "",
        "1,1 2,2 3,99999999",
    ] {
        assert_eq!(
            err_code(&f, &["draw", "polygon", "--points", pts, "--color", W]),
            "INVALID_ARGUMENT",
            "points {pts:?}"
        );
    }
}

// ---------------------------------------------------------------- 太線

#[test]
fn thick_line_width_and_square_caps() {
    let dir = TempDir::new().unwrap();
    let f = canvas(&dir, 8, 8);
    let d = ok(
        &f,
        &[
            "draw", "line", "--x1", "1", "--y1", "4", "--x2", "6", "--y2", "4", "--color", W,
            "--width", "3",
        ],
    );
    assert_eq!(d["changed_pixels"], 18);
    let g = grid(&f);
    for y in 3..=5 {
        assert_eq!(g.row(y), ".######.", "row {y}\n{}", g.dump());
    }
    // 偶数幅は中心線の上側へ寄せる(行数は幅と一致)
    let f = canvas(&dir, 8, 8);
    let d = ok(
        &f,
        &[
            "draw", "line", "--x1", "1", "--y1", "4", "--x2", "6", "--y2", "4", "--color", W,
            "--width", "2",
        ],
    );
    assert_eq!(d["changed_pixels"], 12);
    let g = grid(&f);
    assert_eq!(g.row(3), ".######.");
    assert_eq!(g.row(4), ".######.");
    // 0 幅は引数エラー
    let line0 = [
        "draw", "line", "--x1", "0", "--y1", "0", "--x2", "3", "--y2", "3", "--color", W,
        "--width", "0",
    ];
    assert_eq!(err_code(&f, &line0), "INVALID_ARGUMENT");
}

#[test]
fn thick_diagonal_line_has_no_gaps() {
    let dir = TempDir::new().unwrap();
    for (x2, y2) in [(12, 12), (13, 5), (4, 14)] {
        let f = canvas(&dir, 16, 16);
        ok(
            &f,
            &[
                "draw",
                "line",
                "--x1",
                "1",
                "--y1",
                "1",
                "--x2",
                &x2.to_string(),
                "--y2",
                &y2.to_string(),
                "--color",
                W,
                "--width",
                "2",
            ],
        );
        let g = grid(&f);
        // 主軸方向の各断面が連続し、2px 以上ある(縞が入らない)
        let horizontal_major = x2 >= y2;
        let (lo, hi) = if horizontal_major {
            (2, x2 - 1)
        } else {
            (2, y2 - 1)
        };
        for i in lo..hi {
            let run: Vec<u32> = (0..16)
                .filter(|&j| {
                    if horizontal_major {
                        g.opaque(i, j)
                    } else {
                        g.opaque(j, i)
                    }
                })
                .collect();
            assert!(run.len() >= 2, "section {i} too thin\n{}", g.dump());
            assert_eq!(
                run.last().unwrap() - run[0] + 1,
                run.len() as u32,
                "section {i} has a hole\n{}",
                g.dump()
            );
        }
    }
}

#[test]
fn line_dash_pattern() {
    let dir = TempDir::new().unwrap();
    let f = canvas(&dir, 12, 4);
    let d = ok(
        &f,
        &[
            "draw", "line", "--x1", "0", "--y1", "0", "--x2", "9", "--y2", "0", "--color", W,
            "--dash", "2,1",
        ],
    );
    assert_eq!(d["changed_pixels"], 7);
    assert_eq!(grid(&f).row(0), "##.##.##.#..");
}

// ---------------------------------------------------------------- curve

#[test]
fn curve_quadratic_and_cubic() {
    let dir = TempDir::new().unwrap();
    // 制御点が直線上なら直線と一致
    let f = canvas(&dir, 12, 4);
    let d = ok(
        &f,
        &["draw", "curve", "--points", "0,0 5,0 10,0", "--color", W],
    );
    assert_eq!(d["changed_pixels"], 11);
    // 曲がる2次曲線: 端点を含み、8連結で途切れない
    let f = canvas(&dir, 12, 12);
    ok(
        &f,
        &["draw", "curve", "--points", "0,0 10,0 10,10", "--color", W],
    );
    let g = grid(&f);
    assert!(g.opaque(0, 0) && g.opaque(10, 10), "{}", g.dump());
    assert!(single_8_component(&g), "{}", g.dump());
    assert!(
        !g.opaque(10, 0),
        "control point is not on the curve\n{}",
        g.dump()
    );
    // 3次曲線
    let f = canvas(&dir, 12, 12);
    ok(
        &f,
        &[
            "draw",
            "curve",
            "--points",
            "0,0 0,10 10,10 10,0",
            "--color",
            W,
        ],
    );
    let g = grid(&f);
    assert!(
        g.opaque(0, 0) && g.opaque(10, 0) && single_8_component(&g),
        "{}",
        g.dump()
    );
    // 点数の誤り
    for pts in ["0,0 1,1", "0,0 1,1 2,2 3,3 4,4"] {
        assert_eq!(
            err_code(&f, &["draw", "curve", "--points", pts, "--color", W]),
            "INVALID_ARGUMENT"
        );
    }
}

#[test]
fn curve_dash_and_width() {
    let dir = TempDir::new().unwrap();
    let f = canvas(&dir, 12, 4);
    let d = ok(
        &f,
        &[
            "draw",
            "curve",
            "--points",
            "0,0 5,0 10,0",
            "--color",
            W,
            "--dash",
            "2,1",
        ],
    );
    assert_eq!(d["changed_pixels"], 8);
    assert_eq!(grid(&f).row(0), "##.##.##.##.");
    // 太い曲線: 端点は角(始点・終点ピクセルまで)
    let f = canvas(&dir, 12, 8);
    let d = ok(
        &f,
        &[
            "draw",
            "curve",
            "--points",
            "0,4 5,4 10,4",
            "--color",
            W,
            "--width",
            "2",
        ],
    );
    assert_eq!(d["changed_pixels"], 22);
    // 太い破線: 周期はピクセル単位で細線と同じ
    let f = canvas(&dir, 12, 8);
    ok(
        &f,
        &[
            "draw",
            "curve",
            "--points",
            "0,4 5,4 10,4",
            "--color",
            W,
            "--width",
            "2",
            "--dash",
            "3,2",
        ],
    );
    let g = grid(&f);
    assert_eq!(g.row(3), "###..###..#.", "{}", g.dump());
    assert_eq!(g.row(4), "###..###..#.", "{}", g.dump());
    for dash in ["0,1", "2", "a,b", "2,1,3"] {
        assert_eq!(
            err_code(
                &f,
                &[
                    "draw",
                    "curve",
                    "--points",
                    "0,0 5,0 10,0",
                    "--color",
                    W,
                    "--dash",
                    dash
                ]
            ),
            "INVALID_ARGUMENT",
            "dash {dash:?}"
        );
    }
}

/// 4連結で外へ出られない透明領域のピクセル数。
fn enclosed_pixels(g: &Grid) -> usize {
    let (w, h) = (g.w as i32, g.h as i32);
    let mut outside = HashSet::new();
    let mut stack: Vec<(i32, i32)> = (0..w)
        .flat_map(|x| [(x, 0), (x, h - 1)])
        .chain((0..h).flat_map(|y| [(0, y), (w - 1, y)]))
        .collect();
    while let Some((x, y)) = stack.pop() {
        if x < 0 || y < 0 || x >= w || y >= h || g.opaque(x as u32, y as u32) {
            continue;
        }
        if outside.insert((x, y)) {
            stack.extend([(x - 1, y), (x + 1, y), (x, y - 1), (x, y + 1)]);
        }
    }
    (w * h) as usize - g.count_opaque() - outside.len()
}

/// 描いてから格子を読む。`args` は "curve" / "line" より後ろの引数。
fn stroke_grid(dir: &TempDir, size: u32, shape: &str, args: &[&str]) -> Grid {
    let f = canvas(dir, size, size);
    let mut all = vec!["draw", shape, "--color", W];
    all.extend(args);
    ok(&f, &all);
    grid(&f)
}

#[test]
fn thick_curve_has_no_holes_but_keeps_loops_open() {
    let dir = TempDir::new().unwrap();
    // スパンの縦横が切り替わる所に穴が空いていた曲線(#29)
    for pts in ["20,100 60,10 110,100", "70,20 20,60 120,80 70,130"] {
        for width in ["13", "14"] {
            let g = stroke_grid(&dir, 160, "curve", &["--points", pts, "--width", width]);
            assert_eq!(enclosed_pixels(&g), 0, "{pts} width {width}\n{}", g.dump());
        }
    }
    // 穴の途中でキャンバスが切れても残らない(穴は x=38, y=71〜73。左へ38ずらすと左端に来る)
    let pts = ["--points", "-18,100 22,10 72,100", "--width", "14"];
    let g = stroke_grid(&dir, 160, "curve", &pts);
    for y in 71..=73 {
        assert!(g.opaque(0, y), "row {y}: {}", g.row(y));
    }
    // 線が輪を描いて囲んだ領域は塗らない
    let pts = ["--points", "20,140 190,-20 -30,-20 140,140", "--width", "6"];
    let g = stroke_grid(&dir, 160, "curve", &pts);
    assert!(enclosed_pixels(&g) > 100, "{}", g.dump());
}

// ---------------------------------------------------------------- 先細り

#[test]
fn taper_narrows_to_a_connected_point() {
    let dir = TempDir::new().unwrap();
    // 直線: 列ごとの太さが単調に減り、先端は1pxで終点まで届く
    let line = ["--x1", "2", "--y1", "20", "--x2", "37", "--y2", "20"];
    let mut args = line.to_vec();
    args.extend(["--width-start", "12", "--width-end", "0"]);
    let g = stroke_grid(&dir, 40, "line", &args);
    let column = |g: &Grid, x: u32| (0..g.h).filter(|&y| g.opaque(x, y)).count();
    let widths: Vec<usize> = (0..40).map(|x| column(&g, x)).collect();
    assert_eq!(widths[..3], [0, 0, 12], "{}", g.dump());
    assert_eq!(widths[37..], [1, 0, 0], "{}", g.dump());
    assert!(widths[2..].windows(2).all(|w| w[0] >= w[1]), "{widths:?}");
    // 毛束のように曲がっていても、穴も途切れもない(向きを逆にしても同じ)
    for (start, end) in [("14", "0"), ("0", "14"), ("3", "30")] {
        for pts in ["20,100 60,10 110,100", "70,20 20,60 120,80 70,130"] {
            let g = stroke_grid(
                &dir,
                160,
                "curve",
                &["--points", pts, "--width-start", start, "--width-end", end],
            );
            assert_eq!(enclosed_pixels(&g), 0, "{pts} {start}->{end}\n{}", g.dump());
            assert!(single_8_component(&g), "{pts} {start}->{end}\n{}", g.dump());
        }
    }
    // 片方だけ指定すると、もう片方は --width
    let mut args = line.to_vec();
    args.extend(["--width", "8", "--width-end", "2"]);
    let g = stroke_grid(&dir, 40, "line", &args);
    assert_eq!((column(&g, 2), column(&g, 37)), (8, 2), "{}", g.dump());
}

#[test]
fn stroke_caps() {
    let dir = TempDir::new().unwrap();
    let draw = |extra: &[&str]| {
        let mut args = vec!["--x1", "8", "--y1", "10", "--x2", "14", "--y2", "10"];
        args.extend(["--width", "5"]);
        args.extend(extra);
        stroke_grid(&dir, 24, "line", &args)
    };
    let rows = |g: &Grid| (8..=12).map(|y| g.row(y)).collect::<Vec<_>>();
    // flat は従来の太線と同じ
    let plain = draw(&[]);
    assert_eq!(draw(&["--cap-start", "flat"]).px, plain.px);
    // 始点は角のまま、終点だけ半円 / 三角形になる
    assert_eq!(
        rows(&draw(&["--cap-end", "round"])),
        [
            "........########........",
            "........#########.......",
            "........#########.......",
            "........#########.......",
            "........########........",
        ]
    );
    assert_eq!(
        rows(&draw(&["--cap-end", "pointed"])),
        [
            "........#######.........",
            "........########........",
            "........#########.......",
            "........########........",
            "........#######.........",
        ]
    );
}

#[test]
fn taper_works_with_mirror_blend_and_batch() {
    let dir = TempDir::new().unwrap();
    let args = json!({
        "points": "10,4 4,14 8,26", "color": "#ff000080", "width_start": 7, "width_end": 0,
        "cap_start": "round", "blend": true, "mirror_x": true
    });
    let f = canvas(&dir, 32, 32);
    let ops = json!([{"command": "draw.curve", "args": args}]).to_string();
    let path = dir.path().join("ops.json");
    std::fs::write(&path, ops).unwrap();
    ok(&f, &["batch", path.to_str().unwrap()]);
    let g = grid(&f);
    assert!(g.count_opaque() > 60, "{}", g.dump());
    for (x, y) in g.opaque_points() {
        // 帯の部品どうしが重なっても半透明は1回だけ掛かる
        assert_eq!(g.at(x, y), rgba("#ff000080"), "({x},{y})");
        assert!(
            g.opaque(31 - x, y),
            "({x},{y}) is not mirrored\n{}",
            g.dump()
        );
    }
}

#[test]
fn taper_accepts_fractional_widths() {
    let dir = TempDir::new().unwrap();
    // 斜めの線では、整数の間の太さが両隣の間の画素数になる
    let draw = |w: &str| {
        let mut args = vec!["--x1", "8", "--y1", "8", "--x2", "30", "--y2", "15"];
        args.extend(["--width-start", w, "--width-end", w]);
        stroke_grid(&dir, 40, "line", &args)
    };
    let counts: Vec<usize> = ["4", "4.5", "5"]
        .iter()
        .map(|w| draw(w).count_opaque())
        .collect();
    assert!(counts.windows(2).all(|c| c[0] < c[1]), "{counts:?}");
    assert_eq!(draw("4").px, draw("4.0").px);

    // batch でも小数を渡せ、CLI と同じ絵になる
    let f = canvas(&dir, 40, 40);
    let ops = json!([{"command": "draw.line", "args": {
        "x1": 8, "y1": 8, "x2": 30, "y2": 15, "color": W, "width_start": 4.5, "width_end": 4.5
    }}]);
    let path = dir.path().join("ops.json");
    std::fs::write(&path, ops.to_string()).unwrap();
    ok(&f, &["batch", path.to_str().unwrap()]);
    assert_eq!(grid(&f).px, draw("4.5").px);
}

#[test]
fn taper_rejects_bad_arguments() {
    let dir = TempDir::new().unwrap();
    let f = canvas(&dir, 16, 16);
    for extra in [
        vec!["--width-start", "0", "--width-end", "0"],
        vec!["--width-end", "257"],
        vec!["--width-end", "256.5"],
        vec!["--width-start=-0.5"],
        vec!["--width-start", "nan"],
        vec!["--width-end", "inf"],
        vec!["--width-end", "0", "--dash", "2,1"],
        vec!["--cap-end", "round", "--dash", "2,1"],
    ] {
        let mut args = vec!["draw", "curve", "--points", "1,1 8,1 8,8", "--color", W];
        args.extend(&extra);
        assert_eq!(err_code(&f, &args), "INVALID_ARGUMENT", "{extra:?}");
    }
    assert_eq!(grid(&f).count_opaque(), 0);
}

// ---------------------------------------------------------------- outline

#[test]
fn outline_four_and_eight_connected() {
    let dir = TempDir::new().unwrap();
    let f = canvas(&dir, 5, 5);
    ok(&f, &["draw", "pixel", "--x", "2", "--y", "2", "--color", W]);
    let d = ok(&f, &["outline", "--color", K]);
    assert_eq!(d["changed_pixels"], 4);
    let g = grid(&f);
    assert_eq!(g.at(2, 1), rgba(K));
    assert_eq!(g.at(1, 1)[3], 0);
    assert_eq!(g.at(2, 2), rgba(W)); // 元の不透明部は不変

    let f = canvas(&dir, 5, 5);
    ok(&f, &["draw", "pixel", "--x", "2", "--y", "2", "--color", W]);
    let d = ok(&f, &["outline", "--color", K, "--corners"]);
    assert_eq!(d["changed_pixels"], 8);
}

#[test]
fn outline_at_canvas_edge_and_not_idempotent() {
    let dir = TempDir::new().unwrap();
    let f = canvas(&dir, 3, 3);
    ok(&f, &["draw", "pixel", "--x", "0", "--y", "0", "--color", W]);
    let d = ok(&f, &["outline", "--color", K]);
    assert_eq!(d["changed_pixels"], 2);
    // 仕様: 同じレイヤーへ繰り返すと外側へ太り続ける
    let d = ok(&f, &["outline", "--color", K]);
    assert_eq!(d["changed_pixels"], 3);
}

/// 重ねがけの警告(issue #18)。失敗モード: 初回や別の色の縁取りで警告が出る、
/// 縁取り後に一部を描き直すと気づけない、他レイヤーの縁で判定する、batch の要約で消える。
#[test]
fn outline_warns_when_repeated_with_same_color() {
    let dir = TempDir::new().unwrap();
    let f = canvas(&dir, 16, 16);
    ok(&f, &["layer", "add", "--name", "glyph"]);
    let rect = |size: &str, color: &str| {
        let args = [
            "draw", "rect", "--x", "5", "--y", "5", "--width", size, "--height", size, "--color",
            color, "--fill",
        ];
        ok(&f, &args);
    };
    let warnings = |args: &[&str]| {
        let d = ok(&f, args);
        assert!(d["changed_pixels"].as_u64().unwrap() > 0, "警告しても描く");
        d["warnings"].as_array().map_or(0, Vec::len)
    };
    rect("5", W);
    assert_eq!(warnings(&["outline", "--color", K]), 0);
    // 縁取り後に角を塗り直していても気づく
    rect("2", W);
    ok(&f, &["draw", "pixel", "--x", "4", "--y", "5", "--color", W]);
    assert_eq!(warnings(&["outline", "--color", K]), 1);
    ok(&f, &["undo"]);
    // 別の色で外側に縁を足すのは意図した使い方
    assert_eq!(warnings(&["outline", "--color", W]), 0);
    ok(&f, &["undo"]);

    // 対象レイヤーの縁だけを見る
    ok(&f, &["layer", "add", "--name", "top"]);
    ok(&f, &["draw", "pixel", "--x", "1", "--y", "1", "--color", W]);
    assert_eq!(warnings(&["outline", "--color", K]), 0);

    let script = dir.path().join("ops.json");
    let op = json!({"command": "outline", "args": {"color": K, "layer": "glyph"}});
    std::fs::write(&script, json!([op]).to_string()).unwrap();
    let d = ok(&f, &["--summary", "batch", script.to_str().unwrap()]);
    assert!(d["warnings"].to_string().contains("thicker"), "{d}");
}

#[test]
fn outline_targets_named_layer_only() {
    let dir = TempDir::new().unwrap();
    let f = canvas(&dir, 5, 5);
    ok(&f, &["layer", "add", "--name", "glyph"]);
    ok(&f, &["draw", "pixel", "--x", "2", "--y", "2", "--color", W]);
    ok(&f, &["layer", "add", "--name", "top"]);
    ok(&f, &["draw", "pixel", "--x", "0", "--y", "0", "--color", W]);
    // アクティブは top。glyph だけを縁取る(top の不透明部は見ない)
    let d = ok(&f, &["outline", "--color", K, "--layer", "glyph"]);
    assert_eq!(d["changed_pixels"], 4);
    assert_eq!(d["layer"], "glyph");
    assert_eq!(
        ok(
            &f,
            &["get", "pixel", "--x", "1", "--y", "0", "--layer", "top"]
        )["color"],
        "#00000000"
    );
    assert_eq!(
        err_code(&f, &["outline", "--color", K, "--layer", "nope"]),
        "UNKNOWN_LAYER"
    );
}

// ---------------------------------------------------------------- 横断

#[test]
fn new_primitives_respect_locked_palette() {
    let dir = TempDir::new().unwrap();
    let f = canvas(&dir, 8, 8);
    ok(&f, &["palette", "add", "--name", "ink", "--color", W]);
    ok(
        &f,
        &["draw", "pixel", "--x", "3", "--y", "3", "--color", "ink"],
    );
    ok(&f, &["palette", "mode", "--set", "locked"]);
    let bad = "#123456";
    let cases: Vec<Vec<&str>> = vec![
        vec![
            "draw", "ellipse", "--x", "0", "--y", "0", "--width", "3", "--height", "3", "--color",
            bad,
        ],
        vec![
            "draw", "ellipse", "--x", "0", "--y", "0", "--width", "3", "--height", "3", "--color",
            "ink", "--fill", "--stroke", bad,
        ],
        vec!["draw", "polygon", "--points", "0,0 3,0 0,3", "--color", bad],
        vec!["draw", "curve", "--points", "0,0 3,0 3,3", "--color", bad],
        vec![
            "draw", "line", "--x1", "0", "--y1", "0", "--x2", "3", "--y2", "3", "--color", bad,
            "--width", "2",
        ],
        vec!["outline", "--color", bad],
    ];
    for c in &cases {
        assert_eq!(err_code(&f, c), "PALETTE_VIOLATION", "{c:?}");
    }
    // パレット名なら通る
    ok(
        &f,
        &[
            "draw", "ellipse", "--x", "0", "--y", "0", "--width", "3", "--height", "3", "--color",
            "ink",
        ],
    );
}

#[test]
fn new_primitives_blend_and_undo() {
    let dir = TempDir::new().unwrap();
    let f = canvas(&dir, 6, 6);
    ok(
        &f,
        &[
            "draw", "rect", "--x", "0", "--y", "0", "--width", "6", "--height", "6", "--color", K,
            "--fill",
        ],
    );
    ok(
        &f,
        &[
            "draw",
            "ellipse",
            "--x",
            "0",
            "--y",
            "0",
            "--width",
            "6",
            "--height",
            "6",
            "--color",
            "#ffffff80",
            "--fill",
            "--blend",
        ],
    );
    let c = grid(&f).at(3, 3);
    assert!(
        c[0] > 100 && c[0] < 160 && c[3] == 255,
        "blended, got {c:?}"
    );
    ok(&f, &["undo"]);
    assert_eq!(grid(&f).at(3, 3), rgba(K));
}

#[test]
fn new_primitives_in_batch() {
    let dir = TempDir::new().unwrap();
    let f = canvas(&dir, 16, 16);
    let script = dir.path().join("ops.json");
    std::fs::write(
        &script,
        serde_json::json!([
            {"command": "layer.add", "args": {"name": "shape"}},
            {"command": "draw.ellipse", "args": {"x": 1, "y": 1, "width": 7, "height": 7, "color": "#ffffff", "fill": true, "stroke": "#000000"}},
            {"command": "draw.polygon", "args": {"points": "9,1 14,1 14,6", "color": "#ff0000", "fill": true, "rule": "nonzero"}},
            {"command": "draw.curve", "args": {"points": "1,14 7,9 14,14", "color": "#00ff00", "width": 2, "dash": "2,1"}},
            {"command": "draw.line", "args": {"x1": 9, "y1": 8, "x2": 14, "y2": 8, "color": "#0000ff", "width": 2}},
            {"command": "outline", "args": {"color": "#202020", "layer": "shape"}}
        ])
        .to_string(),
    )
    .unwrap();
    let d = ok(&f, &["batch", script.to_str().unwrap()]);
    assert_eq!(d["operations_applied"], 6);
    assert_eq!(d["undo_depth"], 1);
    let g = grid(&f);
    assert_eq!(g.at(4, 4), rgba("#ffffff"));
    assert_eq!(g.at(4, 0), rgba("#202020")); // 楕円上端の外側に縁取り
    ok(&f, &["undo"]);
    assert_eq!(grid(&f).count_opaque(), 0);
}
