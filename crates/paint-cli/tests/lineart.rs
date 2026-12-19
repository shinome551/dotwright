//! 線画の取り込み(import png の倍率・背景透明化)と、線画を境界にした塗り(fill)の E2E。
//! 実装前に洗い出した失敗モード:
//! import: 輪郭の内側の白が残って下の色が隠れる、白が縮小で線に混ざる、縮小で細い線が途切れる、
//!   nearest なのに新しい色が出る、--fit が小さい画像を拡大する、配置サイズの応答がずれる、
//!   指定の矛盾(fit と scale、background なしの tolerance)を黙って無視する。
//! fill: 別レイヤーの線を無視して全面に広がる、grow が線を越えて隣へはみ出す、縁に白が残る、
//!   隙間からの漏れに気付けない、ふつうの背景塗りにまで警告が出る、壁の上から塗り始めてしまう、
//!   対称描画で2回目の範囲が1回目の塗りに影響される。

mod common;

use common::*;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use tempfile::TempDir;

const RED: &str = "#c03030";

fn canvas(dir: &TempDir, w: u32, h: u32) -> PathBuf {
    let file = dir.path().join("p.paint");
    let (w, h) = (w.to_string(), h.to_string());
    ok(&file, &["new", "--width", &w, "--height", &h, "--force"]);
    file
}

fn write_rgba(path: &Path, w: u32, h: u32, color: impl Fn(u32, u32) -> [u8; 4]) {
    let data: Vec<u8> = (0..h)
        .flat_map(|y| (0..w).map(move |x| (x, y)))
        .flat_map(|(x, y)| color(x, y))
        .collect();
    let mut enc = png::Encoder::new(std::fs::File::create(path).unwrap(), w, h);
    enc.set_color(png::ColorType::Rgba);
    enc.set_depth(png::BitDepth::Eight);
    enc.write_header().unwrap().write_image_data(&data).unwrap();
}

/// 白地に、縁がぼけた黒い円(中心 200,150・半径 100・太さ 8)。`gap` なら右側を切る。
fn circle_art(dir: &TempDir, gap: bool) -> PathBuf {
    let path = dir.path().join("art.png");
    write_rgba(&path, 400, 300, |x, y| {
        let (dx, dy) = (x as f64 - 200.0, y as f64 - 150.0);
        let ink = if gap && dx > 0.0 && dy.abs() < 12.0 {
            0.0
        } else {
            (5.0 - (dx.hypot(dy) - 100.0).abs()).clamp(0.0, 2.0) / 2.0
        };
        let v = (255.0 * (1.0 - ink)).round() as u8;
        [v, v, v, 255]
    });
    path
}

fn import(f: &Path, png: &Path, extra: &[&str]) -> Value {
    let mut args = vec!["import", "png", "--input", png.to_str().unwrap()];
    args.extend(["--layer", "line"]);
    args.extend(extra);
    ok(f, &args)
}

const LINE_ART: [&str; 6] = [
    "--fit",
    "--background",
    "auto",
    "--background-all",
    "--background-tolerance",
    "250",
];

fn fill(f: &Path, extra: &[&str]) -> Value {
    let mut args = vec!["fill", "--color", RED];
    args.extend(extra);
    let (success, json) = paint(f, &args);
    assert!(success, "{json}");
    json
}

/// 線画を取り込み、その下に空の色レイヤーを敷いた状態にする。
fn art_with_color_layer(dir: &TempDir, gap: bool) -> PathBuf {
    let f = canvas(dir, 100, 75);
    let d = import(&f, &circle_art(dir, gap), &LINE_ART);
    assert_eq!(
        d["placed"],
        json!({"x": 0, "y": 0, "width": 100, "height": 75})
    );
    assert_eq!(d["scale"], 0.25);
    assert_eq!(d["clipped"], false);
    assert!(d["background"]["excluded_pixels"].as_u64().unwrap() > 100_000);
    ok(&f, &["layer", "add", "--name", "color", "--index", "0"]);
    f
}

#[test]
fn line_art_is_colored_without_external_tools() {
    let dir = TempDir::new().unwrap();
    let f = art_with_color_layer(&dir, false);
    let line = grid(&f);
    // 円の内側も外側も透明で、線は囲みとして途切れていない
    assert!(
        !line.opaque(50, 37) && !line.opaque(2, 2),
        "{}",
        line.dump()
    );

    let start = ["--x", "50", "--y", "37", "--boundary-layer", "line"];
    let mut args = start.to_vec();
    args.extend(["--grow", "1"]);
    let r = fill(&f, &args);
    assert_eq!(r["data"]["filled"]["touches_edge"], json!([]));
    assert!(r["data"].get("warnings").is_none(), "{r}");

    let g = grid(&f);
    assert_eq!(g.at(50, 37), rgba(RED));
    for y in 0..75 {
        for x in 0..100 {
            let d = (x as f64 - 49.6).hypot(y as f64 - 37.1);
            let c = g.at(x, y);
            if d < 25.0 {
                // 線の内側までは透けも白い縁もない
                assert_eq!(c[3], 255, "({x},{y}) is see-through");
                assert!(c[1] <= 0x40, "({x},{y}) is a light fringe: {c:?}");
            } else if d > 27.0 {
                assert_eq!(c[3], 0, "({x},{y}) leaked\n{}", g.dump());
            }
        }
    }
    // 線画レイヤーは変わらない
    ok(&f, &["layer", "hide", "--name", "color"]);
    assert_eq!(grid(&f).px, line.px);
}

#[test]
fn a_gap_in_the_outline_is_reported() {
    let dir = TempDir::new().unwrap();
    let f = art_with_color_layer(&dir, true);
    let start = ["--x", "50", "--y", "37", "--boundary-layer", "line"];
    let r = fill(&f, &start);
    let all = json!(["left", "top", "right", "bottom"]);
    assert_eq!(r["data"]["filled"]["touches_edge"], all);
    assert!(
        r["data"]["warnings"].to_string().contains("has a gap"),
        "{r}"
    );
    ok(&f, &["undo"]);
    // region で範囲を絞ると、その端に触れたことで分かり、外へは塗らない
    let mut args = start.to_vec();
    args.extend(["--region", "20,5,65,65"]);
    let r = fill(&f, &args);
    assert_eq!(r["data"]["filled"]["touches_edge"], all);
    assert!(r["data"]["warnings"].to_string().contains("region"), "{r}");
    let g = grid(&f);
    assert!(!g.opaque(5, 5) && !g.opaque(90, 37), "{}", g.dump());
    // 背景を塗る普通の fill は、端に触れても警告しない
    let plain = canvas(&dir, 8, 8);
    let r = fill(&plain, &["--x", "0", "--y", "0"]);
    assert_eq!(r["data"]["filled"]["touches_edge"], all);
    assert!(!r.to_string().contains("has a gap"), "{r}");
}

#[test]
fn background_keeps_enclosed_areas_unless_told() {
    let dir = TempDir::new().unwrap();
    let art = circle_art(&dir, false);
    let f = canvas(&dir, 400, 300);
    let outer = import(&f, &art, &["--background", "#ffffff"]);
    let g = grid(&f);
    assert!(!g.opaque(0, 0));
    assert_eq!(g.at(200, 150), [255; 4]);
    ok(&f, &["undo"]);
    let all = import(&f, &art, &["--background", "auto", "--background-all"]);
    let g = grid(&f);
    assert!(!g.opaque(0, 0) && !g.opaque(200, 150));
    let count = |d: &Value| d["background"]["excluded_pixels"].as_u64().unwrap();
    assert!(count(&all) > count(&outer));
}

#[test]
fn scaling_placement_and_interpolation() {
    let dir = TempDir::new().unwrap();
    let f = canvas(&dir, 20, 20);
    let art = dir.path().join("grid.png");
    // 透明地に、縦1px の黒線が5px おき
    write_rgba(&art, 60, 30, |x, _| {
        if x % 5 == 2 {
            [0, 0, 0, 255]
        } else {
            [0; 4]
        }
    });
    // fit: 縦横比を保って縮小し、中央に置く
    let d = import(&f, &art, &["--fit"]);
    let placed = json!({"x": 0, "y": 5, "width": 20, "height": 10});
    assert_eq!(d["placed"], placed);
    let g = grid(&f);
    // 平均: 3分の1の太さの線が、黒のまま薄くなって1本も消えない
    let inked = (0..20).filter(|&x| g.opaque(x, 10)).count();
    assert!(inked >= 12, "{}", g.dump());
    assert!(g.px.iter().all(|c| c[..3] == [0, 0, 0]));
    assert!(!g.opaque(0, 4) && !g.opaque(0, 15));
    ok(&f, &["undo"]);
    // nearest: 元の色だけを使う
    import(&f, &art, &["--fit", "--resample", "nearest"]);
    let g = grid(&f);
    assert!(g.px.iter().all(|c| c[3] == 0 || c[3] == 255));
    ok(&f, &["undo"]);
    // 拡大と、はみ出しの切り取り
    let dot = dir.path().join("dot.png");
    write_rgba(&dot, 2, 1, |x, _| [x as u8 * 255, 0, 0, 255]);
    let d = import(&f, &dot, &["--scale", "4", "--x", "15", "--y", "-1"]);
    assert_eq!(d["clipped"], true);
    let g = grid(&f);
    assert_eq!(g.count_opaque(), 5 * 3, "{}", g.dump());
    assert_eq!(g.at(18, 0), [0, 0, 0, 255]);
    assert_eq!(g.at(19, 2), [255, 0, 0, 255]);
    ok(&f, &["undo"]);
    // 小さい画像は fit でも等倍のまま
    let d = import(&f, &dot, &["--fit"]);
    let placed = json!({"x": 9, "y": 9, "width": 2, "height": 1});
    assert_eq!(d["placed"], placed);
    ok(&f, &["undo"]);

    for extra in [
        vec!["--fit", "--scale", "2"],
        vec!["--scale", "0"],
        vec!["--background-all"],
        vec!["--background-tolerance", "10"],
        vec!["--background", "auto", "--background-tolerance", "511"],
    ] {
        let mut args = vec!["import", "png", "--input", dot.to_str().unwrap()];
        args.extend(["--layer", "x"]);
        args.extend(&extra);
        assert_eq!(err_code(&f, &args), "INVALID_ARGUMENT", "{extra:?}");
    }
}

#[test]
fn tolerance_and_grow_remove_the_fringe_on_one_layer() {
    let dir = TempDir::new().unwrap();
    let f = canvas(&dir, 12, 3);
    // 白地・薄い灰・濃い灰・黒い線(x=8,9)・右の白地
    let columns = [
        ("0", "6", "#ffffff"),
        ("6", "1", "#e0e0e0"),
        ("7", "1", "#808080"),
        ("8", "2", "#000000"),
        ("10", "2", "#ffffff"),
    ];
    for (x, width, color) in columns {
        ok(
            &f,
            &[
                "draw", "rect", "--x", x, "--y", "0", "--width", width, "--height", "3", "--color",
                color, "--fill",
            ],
        );
    }
    let red_columns = |extra: &[&str]| {
        let mut args = vec!["--x", "0", "--y", "0"];
        args.extend(extra);
        fill(&f, &args);
        let g = grid(&f);
        ok(&f, &["undo"]);
        (0..12).filter(|&x| g.at(x, 1) == rgba(RED)).count()
    };
    assert_eq!(red_columns(&[]), 6);
    assert_eq!(red_columns(&["--tolerance", "60"]), 7);
    assert_eq!(red_columns(&["--grow", "2"]), 8);
    assert_eq!(red_columns(&["--tolerance", "60", "--grow", "1"]), 8);
    let mut args = vec!["fill", "--x", "0", "--y", "0", "--color", RED];
    args.extend(["--grow", "65"]);
    assert_eq!(err_code(&f, &args), "INVALID_ARGUMENT");
}

#[test]
fn grow_stays_under_the_wall_and_mirror_fills_both_sides() {
    let dir = TempDir::new().unwrap();
    let f = canvas(&dir, 21, 9);
    // 幅1の縦線(x=10)で左右に分け、右端に別の壁(x=18)
    ok(&f, &["layer", "add", "--name", "line"]);
    ok(&f, &["layer", "add", "--name", "wall2"]);
    for (layer, x) in [("line", "10"), ("wall2", "18")] {
        ok(&f, &["layer", "select", "--name", layer]);
        let args = ["draw", "line", "--x1", x, "--y1", "0", "--x2", x, "--y2"];
        let mut args = args.to_vec();
        args.extend(["8", "--color", "#00000001"]); // ほぼ透明でも壁
        ok(&f, &args);
    }
    ok(&f, &["layer", "hide", "--name", "line"]); // 非表示でも壁
    ok(&f, &["layer", "add", "--name", "color", "--index", "0"]);
    let both = ["--boundary-layer", "line", "--boundary-layer", "wall2"];
    // レイヤーの表示切り替えも履歴に積まれるので、写しの上で壁を隠して読む
    let columns = || {
        let copy = dir.path().join("copy.paint");
        std::fs::copy(&f, &copy).unwrap();
        ok(&copy, &["layer", "hide", "--name", "wall2"]);
        grid(&copy).row(4)
    };

    let mut args = vec!["--x", "12", "--y", "4", "--grow", "5"];
    args.extend(both);
    let r = fill(&f, &args);
    // 広げても壁(x=10, 18)の下までで、その先へは出ない。bbox は広げる前の範囲
    assert_eq!(columns(), "..........#########..");
    assert_eq!(
        r["data"]["filled"]["bbox"],
        json!({"x": 11, "y": 0, "width": 7, "height": 9})
    );
    assert_eq!(r["data"]["changed_pixels"], 9 * 9);
    // 塗り直しても変わらない。対称描画は両側を1回の undo で
    assert_eq!(fill(&f, &args)["data"]["changed_pixels"], 0);
    ok(&f, &["undo", "--steps", "2"]);
    let mut args = vec!["--x", "12", "--y", "4", "--mirror-x"];
    args.extend(both);
    fill(&f, &args);
    assert_eq!(columns(), "##########.#######...");
    ok(&f, &["undo"]);
    assert_eq!(columns(), ".....................");

    // 壁の上や region の外から塗り始めるのは誤り
    for extra in [
        vec!["--x", "10", "--boundary-layer", "line"],
        vec!["--x", "12", "--region", "0,0,5,5"],
    ] {
        let mut args = vec!["fill", "--y", "4", "--color", RED];
        args.extend(&extra);
        assert_eq!(err_code(&f, &args), "INVALID_ARGUMENT", "{extra:?}");
    }
    let mut args = vec!["fill", "--x", "0", "--y", "0", "--color", RED];
    args.extend(["--boundary-layer", "nope"]);
    assert_eq!(err_code(&f, &args), "UNKNOWN_LAYER");
    // 鏡像の開始点が壁の上なら、その分だけ飛ばして知らせる
    let mut args = vec!["--x", "2", "--y", "4", "--mirror-x"];
    args.extend(both);
    let r = fill(&f, &args);
    assert!(r["data"]["warnings"].to_string().contains("[18,4]"), "{r}");
    assert_eq!(columns(), "##########...........");
}
