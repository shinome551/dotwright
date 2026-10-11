//! P3 大判キャンバス(上限 4096、preview --max-side)の E2E。
//! 実装前に洗い出した失敗モード:
//! 上限の境界(4096 は可・4097 は不可)、上限を超えるファイルの読み込みを通してしまう、
//! 大判で preview の既定倍率が等倍のままで全体を確認できない、--max-side の縮小で色が崩れる/透明が黒くなる、
//! 縮小後のサイズが max-side を超える、小さい素材で --max-side が拡大として効かない、
//! --scale / --grid との併用や 0 を受け付けてしまう、--max-side が export に影響する、
//! 履歴 50 段を超えて積んだときにファイルが全面コピー相当で膨らむ、上限超過分の undo が残る。

mod common;

use common::*;
use std::path::{Path, PathBuf};
use tempfile::TempDir;

fn canvas(dir: &TempDir, name: &str, w: u32, h: u32) -> PathBuf {
    let file = dir.path().join(name);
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

fn s(p: &Path) -> &str {
    p.to_str().unwrap()
}

#[test]
fn canvas_limit_is_4096() {
    let dir = TempDir::new().unwrap();
    let f = canvas(&dir, "big.paint", 4096, 16);
    ok(
        &f,
        &[
            "draw", "pixel", "--x", "4095", "--y", "15", "--color", "#ff0000",
        ],
    );
    let g = dir.path().join("x.paint");
    assert_eq!(
        err_code(&g, &["new", "--width", "4097", "--height", "16"]),
        "INVALID_ARGUMENT"
    );
    assert!(!g.exists());
    // 上限を超えるサイズを書き込んだファイルは読み込み時に拒否する
    let text = std::fs::read_to_string(&f).unwrap();
    let mut json: serde_json::Value = serde_json::from_str(&text).unwrap();
    json["width"] = serde_json::json!(4097);
    std::fs::write(&g, serde_json::to_string(&json).unwrap()).unwrap();
    assert_eq!(err_code(&g, &["info"]), "INVALID_FORMAT");
}

#[test]
fn preview_max_side_downscales_large_canvas() {
    let dir = TempDir::new().unwrap();
    let f = canvas(&dir, "bg.paint", 1280, 720);
    // 左半分を赤、右上 2x2 ブロックを 白/黒 の市松にする
    ok(
        &f,
        &[
            "draw", "rect", "--x", "0", "--y", "0", "--width", "640", "--height", "720", "--color",
            "#ff0000", "--fill",
        ],
    );
    ok(
        &f,
        &[
            "draw", "pixel", "--x", "1278", "--y", "0", "--color", "#ffffff",
        ],
    );
    ok(
        &f,
        &[
            "draw", "pixel", "--x", "1279", "--y", "1", "--color", "#ffffff",
        ],
    );
    ok(
        &f,
        &[
            "draw", "pixel", "--x", "1279", "--y", "0", "--color", "#000000",
        ],
    );
    ok(
        &f,
        &[
            "draw", "pixel", "--x", "1278", "--y", "1", "--color", "#000000",
        ],
    );
    let out = dir.path().join("p.png");
    let d = ok(&f, &["preview", "--output", s(&out), "--max-side", "640"]);
    assert_eq!(
        (d["width"].as_u64(), d["height"].as_u64()),
        (Some(640), Some(360))
    );
    assert_eq!(d["downscale"], 2);
    let (w, h, px) = read_png(&out);
    assert_eq!((w, h), (640, 360));
    let at = |x: u32, y: u32| px[(y * w + x) as usize];
    assert_eq!(at(0, 0), [255, 0, 0, 255]);
    assert_eq!(at(319, 359), [255, 0, 0, 255]);
    // 透明部は透明のまま(黒にならない)
    assert_eq!(at(320, 100)[3], 0);
    // 2x2 の白黒は平均の灰色になる
    let c = at(639, 0);
    assert!(c[3] == 255 && (c[0] as i32 - 128).abs() <= 1, "{c:?}");
    // 割り切れないサイズでも max-side を超えない
    let d = ok(&f, &["preview", "--output", s(&out), "--max-side", "500"]);
    assert!(d["width"].as_u64().unwrap() <= 500, "{d}");
    // export は等倍のまま
    let e = dir.path().join("e.png");
    let d = ok(&f, &["export", "--output", s(&e)]);
    assert_eq!(
        (d["width"].as_u64(), d["height"].as_u64()),
        (Some(1280), Some(720))
    );
}

#[test]
fn preview_max_side_upscales_small_and_rejects_conflicts() {
    let dir = TempDir::new().unwrap();
    let f = canvas(&dir, "s.paint", 32, 16);
    let out = dir.path().join("p.png");
    let d = ok(&f, &["preview", "--output", s(&out), "--max-side", "300"]);
    // 32 * 9 = 288 <= 300
    assert_eq!(
        (d["width"].as_u64(), d["scale"].as_u64()),
        (Some(288), Some(9))
    );
    for extra in [&["--scale", "2"][..], &["--grid"][..]] {
        let mut args = vec!["preview", "--output", s(&out), "--max-side", "300"];
        args.extend_from_slice(extra);
        assert_eq!(err_code(&f, &args), "INVALID_ARGUMENT", "{extra:?}");
    }
    assert_eq!(
        err_code(&f, &["preview", "--output", s(&out), "--max-side", "0"]),
        "INVALID_ARGUMENT"
    );
}

#[test]
fn history_stays_small_on_large_canvas() {
    let dir = TempDir::new().unwrap();
    let f = canvas(&dir, "h.paint", 1280, 720);
    ok(
        &f,
        &[
            "draw", "gradient", "--x", "0", "--y", "0", "--width", "1280", "--height", "720",
            "--from", "#204080", "--to", "#a0e0ff",
        ],
    );
    let base = std::fs::metadata(&f).unwrap().len();
    let ops: Vec<String> = (0..55)
        .map(|i| format!(r##"{{"command":"draw.rect","args":{{"x":{},"y":10,"width":8,"height":8,"color":"#00ff00","fill":true}}}}"##, i * 10))
        .collect();
    for (i, op) in ops.iter().enumerate() {
        let p = dir.path().join(format!("op{i}.json"));
        std::fs::write(&p, format!("[{op}]")).unwrap();
        ok(&f, &["batch", s(&p)]);
    }
    let info = ok(&f, &["info"]);
    assert_eq!(info["history"]["undo_depth"], 50);
    let size = std::fs::metadata(&f).unwrap().len();
    // 小さな編集 55 回で全面コピー相当(1 段 = 数百 KB)には膨らまない
    assert!(size < base + 200_000, "file grew from {base} to {size}");
    ok(&f, &["undo", "--steps", "50"]);
    assert_eq!(err_code(&f, &["undo"]), "NOTHING_TO_UNDO");
    // 最古の 5 回分は履歴から落ちているので、その緑は残る
    let g = grid(&f);
    assert_eq!(g.at(0, 10), [0, 255, 0, 255]);
    assert_ne!(g.at(60, 10), [0, 255, 0, 255]);
}
