//! P4・P5(draw text / montage / preview --background / batch の palette.mode と --create /
//! new 時のログ退避 / draw gradient)の E2E。
//! 実装前に洗い出した失敗モード:
//! text: フォント表に無い文字(日本語・制御文字)を黙って飛ばす、小文字が描けない、文字送り・行送りの誤り、
//!   --scale で字形が崩れる、キャンバス外へはみ出すと落ちる、空文字、locked パレット違反の見逃し、
//!   応答の外接サイズが実際の描画とずれる、表の一部の文字が空のまま。
//! montage: glob が一致しない/順序が不定、複数パターンの順序が崩れる、サイズ違いの素材で配置が崩れる、
//!   透明部に背景色が出ない、.png を受け付けない、壊れたファイルで落ちる、出力サイズの暴走、
//!   --file 側のログを作ってしまう(観察系なのに副作用)。
//! preview --background: 透明部が背景色にならない、半透明が合成されない、--grid と併用できない、不正な色。
//! batch: palette.mode が使えない、途中失敗で mode だけ残る、--create で既存ファイルを壊す、
//!   失敗時に新規ファイルが残る/既存ログが退避される、作成後のログがリプレイ起点を持たない、
//!   --create なしで --width を受け付けてしまう。
//! new: 既存ログを上書き/追記してしまう、作成失敗時にもログを退避してしまう。
//! gradient: 端の行が指定色にならない、補間の丸め、横方向、ディザで3色目が出る、ディザの濃度が単調でない、
//!   locked でディザなしを通してしまう/ディザ付きを拒否してしまう、サイズ0、はみ出しで落ちる、undo が複数段。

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

fn undo_depth(file: &Path) -> u64 {
    ok(file, &["info"])["history"]["undo_depth"]
        .as_u64()
        .unwrap()
}

fn log_lines(file: &Path) -> Vec<serde_json::Value> {
    let mut name = file.file_name().unwrap().to_os_string();
    name.push(".log.jsonl");
    let path = file.with_file_name(name);
    std::fs::read_to_string(path)
        .unwrap_or_default()
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect()
}

fn log_path(file: &Path, suffix: &str) -> PathBuf {
    let mut name = file.file_name().unwrap().to_os_string();
    name.push(suffix);
    file.with_file_name(name)
}

/// grid の矩形部分を `#`/`.` の行列にする。
fn block(g: &Grid, x: u32, y: u32, w: u32, h: u32) -> Vec<String> {
    (y..y + h)
        .map(|yy| {
            (x..x + w)
                .map(|xx| if g.opaque(xx, yy) { '#' } else { '.' })
                .collect()
        })
        .collect()
}

// ---------------------------------------------------------------- draw text

#[test]
fn text_5x7_glyph_shape_and_bbox() {
    let dir = TempDir::new().unwrap();
    let f = canvas(&dir, "t.paint", 8, 10);
    let d = ok(
        &f,
        &[
            "draw", "text", "--x", "1", "--y", "1", "--text", "L", "--font", "5x7", "--color",
            "#ffffff",
        ],
    );
    assert_eq!(d["width"], 5);
    assert_eq!(d["height"], 7);
    let g = grid(&f);
    assert_eq!(
        block(&g, 1, 1, 5, 7),
        ["#....", "#....", "#....", "#....", "#....", "#....", "#####"],
        "\n{}",
        g.dump()
    );
    // 外接矩形の外には描かない
    assert_eq!(g.count_opaque(), 11);
    assert_eq!(d["changed_pixels"], 11);
}

#[test]
fn text_advance_spacing_and_newline() {
    let dir = TempDir::new().unwrap();
    let f = canvas(&dir, "t.paint", 20, 16);
    let d = ok(
        &f,
        &[
            "draw", "text", "--x", "0", "--y", "0", "--text", "AB\nC", "--font", "3x5", "--color",
            "#ffffff",
        ],
    );
    // 3+1+3 幅、5+1+5 高
    assert_eq!(d["width"], 7);
    assert_eq!(d["height"], 11);
    let g = grid(&f);
    for (x, y) in g.opaque_points() {
        assert!(
            x < 7 && y < 11,
            "pixel outside text bbox at ({x},{y})\n{}",
            g.dump()
        );
        assert!(
            x != 3 && y != 5,
            "spacing column/row must stay empty ({x},{y})\n{}",
            g.dump()
        );
    }
    // 各グリフが空でない
    for (x, y) in [(0, 0), (4, 0), (0, 6)] {
        assert!(
            !block(&g, x, y, 3, 5).concat().chars().all(|c| c == '.'),
            "empty glyph at ({x},{y})"
        );
    }
    let d = ok(
        &f,
        &[
            "draw",
            "text",
            "--x",
            "0",
            "--y",
            "12",
            "--text",
            "AB",
            "--font",
            "3x5",
            "--spacing",
            "2",
            "--color",
            "#ff0000",
        ],
    );
    assert_eq!(d["width"], 8);
}

#[test]
fn text_scale_and_lowercase() {
    let dir = TempDir::new().unwrap();
    let a = canvas(&dir, "a.paint", 12, 12);
    let b = canvas(&dir, "b.paint", 12, 12);
    let c = canvas(&dir, "c.paint", 12, 12);
    ok(
        &a,
        &[
            "draw", "text", "--x", "0", "--y", "0", "--text", "R", "--font", "3x5", "--color",
            "#ffffff",
        ],
    );
    let d = ok(
        &b,
        &[
            "draw", "text", "--x", "0", "--y", "0", "--text", "R", "--font", "3x5", "--scale", "2",
            "--color", "#ffffff",
        ],
    );
    assert_eq!(
        (d["width"].as_u64(), d["height"].as_u64()),
        (Some(6), Some(10))
    );
    ok(
        &c,
        &[
            "draw", "text", "--x", "0", "--y", "0", "--text", "r", "--font", "3x5", "--color",
            "#ffffff",
        ],
    );
    let (ga, gb, gc) = (grid(&a), grid(&b), grid(&c));
    for y in 0..10 {
        for x in 0..6 {
            assert_eq!(
                gb.opaque(x, y),
                ga.opaque(x / 2, y / 2),
                "scale mismatch at ({x},{y})\n{}",
                gb.dump()
            );
        }
    }
    assert_eq!(
        ga.dump(),
        gc.dump(),
        "lowercase must draw the uppercase glyph"
    );
}

#[test]
fn text_charset_complete() {
    let dir = TempDir::new().unwrap();
    for (font, gw, gh) in [("5x7", 5u32, 7u32), ("3x5", 3, 5)] {
        let text = "0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZ!?.,:;+-=/%()#*<>'\"_";
        let n = text.chars().count() as u32;
        let f = canvas(&dir, &format!("cs{font}.paint"), n * (gw + 1), gh);
        ok(
            &f,
            &[
                "draw", "text", "--x", "0", "--y", "0", "--text", text, "--font", font, "--color",
                "#ffffff",
            ],
        );
        let g = grid(&f);
        for (i, ch) in text.chars().enumerate() {
            let cells = block(&g, i as u32 * (gw + 1), 0, gw, gh).concat();
            assert!(cells.contains('#'), "{font}: glyph {ch:?} is empty");
        }
        // 空白は何も描かない
        let sp = canvas(&dir, "sp.paint", 8, 8);
        let d = ok(
            &sp,
            &[
                "draw", "text", "--x", "0", "--y", "0", "--text", " ", "--font", font, "--color",
                "#ffffff",
            ],
        );
        assert_eq!(d["changed_pixels"], 0);
    }
}

#[test]
fn text_rejects_bad_input_without_drawing() {
    let dir = TempDir::new().unwrap();
    let f = canvas(&dir, "t.paint", 16, 16);
    for text in ["あ", "A\tB", ""] {
        assert_eq!(
            err_code(
                &f,
                &["draw", "text", "--x", "0", "--y", "0", "--text", text, "--color", "#ffffff"]
            ),
            "INVALID_ARGUMENT",
            "text {text:?}"
        );
    }
    assert_eq!(
        err_code(
            &f,
            &[
                "draw", "text", "--x", "0", "--y", "0", "--text", "A", "--scale", "0", "--color",
                "#ffffff"
            ]
        ),
        "INVALID_ARGUMENT"
    );
    assert_eq!(undo_depth(&f), 0);
    assert_eq!(grid(&f).count_opaque(), 0);
}

#[test]
fn text_clips_and_respects_locked_palette() {
    let dir = TempDir::new().unwrap();
    let f = canvas(&dir, "t.paint", 6, 6);
    let d = ok(
        &f,
        &[
            "draw", "text", "--x", "-2", "--y", "3", "--text", "HI", "--color", "#ffffff",
        ],
    );
    assert!(d["changed_pixels"].as_u64().unwrap() > 0);
    ok(
        &f,
        &["palette", "add", "--name", "ink", "--color", "#102030"],
    );
    ok(&f, &["palette", "mode", "--set", "locked"]);
    assert_eq!(
        err_code(
            &f,
            &["draw", "text", "--x", "0", "--y", "0", "--text", "A", "--color", "#ffffff"]
        ),
        "PALETTE_VIOLATION"
    );
    ok(
        &f,
        &[
            "draw", "text", "--x", "0", "--y", "0", "--text", "A", "--font", "3x5", "--color",
            "ink",
        ],
    );
}

// ---------------------------------------------------------------- montage

fn icon(dir: &TempDir, name: &str, size: u32, color: &str) -> PathBuf {
    let f = canvas(dir, name, size, size);
    // 左上 1px を透明のまま残し、残りを塗る
    ok(
        &f,
        &[
            "draw",
            "rect",
            "--x",
            "0",
            "--y",
            "0",
            "--width",
            &size.to_string(),
            "--height",
            &size.to_string(),
            "--color",
            color,
            "--fill",
        ],
    );
    ok(
        &f,
        &[
            "draw",
            "pixel",
            "--x",
            "0",
            "--y",
            "0",
            "--color",
            "transparent",
        ],
    );
    f
}

#[test]
fn montage_layout_background_and_1x_row() {
    let dir = TempDir::new().unwrap();
    icon(&dir, "a.paint", 4, "#ff0000");
    icon(&dir, "b.paint", 2, "#00ff00");
    let out = dir.path().join("sheet.png");
    let pattern = dir.path().join("*.paint");
    let d = ok(
        &dir.path().join("none.paint"),
        &[
            "montage",
            "--files",
            s(&pattern),
            "--output",
            s(&out),
            "--scale",
            "2",
            "--with-1x",
            "--background",
            "#282c34",
            "--padding",
            "3",
        ],
    );
    // cell = 4*2 = 8, 列 2: 幅 3 + 2*(8+3) = 25、高さ 3 + 8 + 3 + 4 + 3 = 21
    assert_eq!(
        (d["width"].as_u64(), d["height"].as_u64()),
        (Some(25), Some(21))
    );
    assert_eq!(d["count"], 2);
    let files: Vec<&str> = d["files"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_str().unwrap())
        .collect();
    assert!(
        files[0].ends_with("a.paint") && files[1].ends_with("b.paint"),
        "{files:?}"
    );
    let (w, _, px) = read_png(&out);
    let at = |x: u32, y: u32| px[(y * w + x) as usize];
    let bg = rgba("#282c34");
    assert_eq!(at(0, 0), bg);
    // a: 2倍の左上 2x2 は透明 → 背景色、その右は赤
    assert_eq!(at(3, 3), bg);
    assert_eq!(at(4, 4), bg);
    assert_eq!(at(5, 3), rgba("#ff0000"));
    assert_eq!(at(3 + 7, 3 + 7), rgba("#ff0000"));
    // b(2px)はセル左上に詰めて置き、残りは背景
    assert_eq!(at(14 + 2, 3 + 2), rgba("#00ff00"));
    assert_eq!(at(14 + 4, 3 + 4), bg);
    // 等倍の行: y = 3 + 8 + 3 = 14
    assert_eq!(at(3, 14), bg);
    assert_eq!(at(4, 14), rgba("#ff0000"));
    assert_eq!(at(14 + 1, 14 + 1), rgba("#00ff00"));
    // --file 側にはログもファイルも作らない
    assert!(!dir.path().join("none.paint").exists());
    assert!(!dir.path().join("none.paint.log.jsonl").exists());
}

#[test]
fn montage_pattern_order_columns_and_png_input() {
    let dir = TempDir::new().unwrap();
    std::fs::create_dir(dir.path().join("x")).unwrap();
    std::fs::create_dir(dir.path().join("y")).unwrap();
    let a = icon(&dir, "x/b.paint", 2, "#ff0000");
    icon(&dir, "x/a.paint", 2, "#00ff00");
    let c = icon(&dir, "y/c.paint", 2, "#0000ff");
    let png = dir.path().join("y/c.png");
    ok(&c, &["export", "--output", s(&png)]);
    let out = dir.path().join("sheet.png");
    let d = ok(
        &a,
        &[
            "montage",
            "--files",
            s(&dir.path().join("y/*.png")),
            s(&dir.path().join("x/*.paint")),
            "--output",
            s(&out),
            "--columns",
            "2",
            "--padding",
            "0",
        ],
    );
    let files: Vec<String> = d["files"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_str().unwrap().replace('\\', "/"))
        .collect();
    assert!(
        files[0].ends_with("y/c.png")
            && files[1].ends_with("x/a.paint")
            && files[2].ends_with("x/b.paint"),
        "{files:?}"
    );
    // 2列 x 2行、背景省略時は透明
    assert_eq!(
        (d["width"].as_u64(), d["height"].as_u64()),
        (Some(4), Some(4))
    );
    let (w, _, px) = read_png(&out);
    let at = |x: u32, y: u32| px[(y * w + x) as usize];
    assert_eq!(at(1, 1), rgba("#0000ff"));
    assert_eq!(at(3, 1), rgba("#00ff00"));
    assert_eq!(at(1, 3), rgba("#ff0000"));
    assert_eq!(at(3, 3)[3], 0);
}

#[test]
fn montage_errors() {
    let dir = TempDir::new().unwrap();
    let f = icon(&dir, "a.paint", 4, "#ff0000");
    let out = s(&dir.path().join("o.png")).to_string();
    let none = s(&dir.path().join("nomatch*.paint")).to_string();
    assert_eq!(
        err_code(&f, &["montage", "--files", &none, "--output", &out]),
        "INVALID_ARGUMENT"
    );
    let bad = dir.path().join("bad.paint");
    std::fs::write(&bad, "not json").unwrap();
    assert_ne!(
        err_code(&f, &["montage", "--files", s(&bad), "--output", &out]),
        ""
    );
    assert_eq!(
        err_code(
            &f,
            &[
                "montage",
                "--files",
                s(&f),
                "--output",
                &out,
                "--scale",
                "0"
            ]
        ),
        "INVALID_ARGUMENT"
    );
    assert_eq!(
        err_code(
            &f,
            &[
                "montage",
                "--files",
                s(&f),
                "--output",
                &out,
                "--scale",
                "100000"
            ]
        ),
        "INVALID_ARGUMENT"
    );
    assert_eq!(
        err_code(
            &f,
            &[
                "montage",
                "--files",
                s(&f),
                "--output",
                &out,
                "--columns",
                "0"
            ]
        ),
        "INVALID_ARGUMENT"
    );
    assert!(!dir.path().join("o.png").exists());
}

// ---------------------------------------------------------------- preview --background

#[test]
fn preview_background_fills_transparency() {
    let dir = TempDir::new().unwrap();
    let f = canvas(&dir, "p.paint", 2, 1);
    ok(
        &f,
        &[
            "draw",
            "pixel",
            "--x",
            "1",
            "--y",
            "0",
            "--color",
            "#ff000080",
        ],
    );
    let out = dir.path().join("p.png");
    ok(
        &f,
        &[
            "preview",
            "--output",
            s(&out),
            "--scale",
            "1",
            "--background",
            "#000000",
        ],
    );
    let (_, _, px) = read_png(&out);
    assert_eq!(px[0], [0, 0, 0, 255]);
    assert_eq!(px[1][3], 255);
    assert!(
        (px[1][0] as i32 - 128).abs() <= 1,
        "half red over black: {:?}",
        px[1]
    );
    // grid と併用しても透明部が残らない
    let g = dir.path().join("g.png");
    ok(
        &f,
        &[
            "preview",
            "--output",
            s(&g),
            "--grid",
            "--background",
            "#282c34",
        ],
    );
    let (_, _, px) = read_png(&g);
    assert!(
        px.iter().all(|p| p[3] == 255),
        "grid preview must be opaque with --background"
    );
    assert!(px.contains(&rgba("#282c34")));
    assert_eq!(
        err_code(
            &f,
            &["preview", "--output", s(&out), "--background", "nocolor"]
        ),
        "INVALID_ARGUMENT"
    );
}

// ---------------------------------------------------------------- batch: palette.mode / --create

fn write_ops(dir: &TempDir, name: &str, json: &str) -> PathBuf {
    let p = dir.path().join(name);
    std::fs::write(&p, json).unwrap();
    p
}

#[test]
fn batch_palette_mode_and_rollback() {
    let dir = TempDir::new().unwrap();
    let f = canvas(&dir, "b.paint", 4, 4);
    let good = write_ops(
        &dir,
        "good.json",
        r##"[{"command":"palette.add","args":{"name":"ink","color":"#102030"}},
            {"command":"palette.mode","args":{"set":"locked"}},
            {"command":"draw.pixel","args":{"x":0,"y":0,"color":"ink"}}]"##,
    );
    ok(&f, &["batch", s(&good)]);
    assert_eq!(ok(&f, &["info"])["palette_mode"], "locked");
    let g = canvas(&dir, "c.paint", 4, 4);
    let bad = write_ops(
        &dir,
        "bad.json",
        r##"[{"command":"palette.mode","args":{"set":"locked"}},
            {"command":"draw.pixel","args":{"x":0,"y":0,"color":"#ffffff"}}]"##,
    );
    assert_eq!(err_code(&g, &["batch", s(&bad)]), "PALETTE_VIOLATION");
    assert_eq!(
        ok(&g, &["info"])["palette_mode"],
        "free",
        "failed batch must not leave the mode changed"
    );
}

const GPL: &str = "GIMP Palette\nName: t\n 16  32  48\tink\n255 255 255\twhite\n";

#[test]
fn batch_create_builds_file_from_scratch() {
    let dir = TempDir::new().unwrap();
    let gpl = write_ops(&dir, "p.gpl", GPL);
    let ops = write_ops(
        &dir,
        "ops.json",
        r##"[{"command":"palette.mode","args":{"set":"locked"}},
            {"command":"draw.rect","args":{"x":0,"y":0,"width":2,"height":2,"color":"ink","fill":true}}]"##,
    );
    let f = dir.path().join("n.paint");
    let d = ok(
        &f,
        &[
            "batch",
            "--create",
            "--width",
            "6",
            "--height",
            "5",
            "--palette",
            s(&gpl),
            s(&ops),
        ],
    );
    assert_eq!(d["operations_applied"], 2);
    let info = ok(&f, &["info"]);
    assert_eq!(
        (info["width"].as_u64(), info["height"].as_u64()),
        (Some(6), Some(5))
    );
    assert_eq!(info["palette_mode"], "locked");
    assert_eq!(info["palette"].as_array().unwrap().len(), 2);
    assert_eq!(grid(&f).count_opaque(), 4);
    // 作成後の batch は 1 段で戻せ、戻すと空のキャンバス
    assert_eq!(undo_depth(&f), 1);
    ok(&f, &["undo"]);
    assert_eq!(grid(&f).count_opaque(), 0);
    // ログはリプレイ起点(seed)から始まる
    let log = log_lines(&f);
    assert_eq!(log[0]["command"], "log.seed", "{log:?}");
    assert!(log
        .iter()
        .any(|e| e["command"] == "draw.rect" && e["source"] == "batch"));
}

#[test]
fn batch_create_guards_existing_file_and_failures() {
    let dir = TempDir::new().unwrap();
    let ops = write_ops(
        &dir,
        "ops.json",
        r##"[{"command":"draw.pixel","args":{"x":0,"y":0,"color":"#ffffff"}}]"##,
    );
    let bad = write_ops(
        &dir,
        "bad.json",
        r##"[{"command":"draw.pixel","args":{"x":0,"y":0,"color":"#ffffff"}},
            {"command":"draw.pixel","args":{"x":99,"y":0,"color":"#ffffff"}}]"##,
    );
    // 失敗したら新規ファイルを作らない
    let n = dir.path().join("n.paint");
    assert_eq!(
        err_code(
            &n,
            &[
                "batch",
                "--create",
                "--width",
                "4",
                "--height",
                "4",
                s(&bad)
            ]
        ),
        "OUT_OF_BOUNDS"
    );
    assert!(!n.exists());
    // 既存ファイルは --force なしでは拒否、--force でも失敗時は元の内容とログを保つ
    let f = canvas(&dir, "e.paint", 3, 3);
    ok(
        &f,
        &[
            "draw", "pixel", "--x", "1", "--y", "1", "--color", "#ff0000",
        ],
    );
    let before = std::fs::read(&f).unwrap();
    assert_eq!(
        err_code(
            &f,
            &[
                "batch",
                "--create",
                "--width",
                "4",
                "--height",
                "4",
                s(&ops)
            ]
        ),
        "INVALID_ARGUMENT"
    );
    assert_eq!(
        err_code(
            &f,
            &[
                "batch",
                "--create",
                "--width",
                "4",
                "--height",
                "4",
                "--force",
                s(&bad)
            ]
        ),
        "OUT_OF_BOUNDS"
    );
    assert_eq!(std::fs::read(&f).unwrap(), before);
    assert!(!log_path(&f, ".log.jsonl.1").exists());
    // サイズ指定の過不足
    assert_eq!(
        err_code(&n, &["batch", "--create", "--width", "4", s(&ops)]),
        "INVALID_ARGUMENT"
    );
    assert_eq!(
        err_code(&f, &["batch", "--width", "4", "--height", "4", s(&ops)]),
        "INVALID_ARGUMENT"
    );
    // --force での成功は既存ログを退避する
    ok(
        &f,
        &[
            "batch",
            "--create",
            "--width",
            "4",
            "--height",
            "4",
            "--force",
            s(&ops),
        ],
    );
    assert!(log_path(&f, ".log.jsonl.1").exists());
    assert_eq!(ok(&f, &["info"])["width"], 4);
}

// ---------------------------------------------------------------- new: ログ退避

#[test]
fn new_rotates_existing_log() {
    let dir = TempDir::new().unwrap();
    let f = canvas(&dir, "r.paint", 4, 4);
    ok(
        &f,
        &[
            "draw", "pixel", "--x", "0", "--y", "0", "--color", "#ff0000",
        ],
    );
    // 作成失敗(パレットファイルが無い)ではログを動かさない
    assert_ne!(
        err_code(
            &f,
            &[
                "new",
                "--width",
                "4",
                "--height",
                "4",
                "--force",
                "--palette",
                s(&dir.path().join("none.gpl"))
            ]
        ),
        ""
    );
    assert!(!log_path(&f, ".log.jsonl.1").exists());
    ok(&f, &["new", "--width", "4", "--height", "4", "--force"]);
    let old = std::fs::read_to_string(log_path(&f, ".log.jsonl.1")).unwrap();
    assert!(old.contains("draw.pixel"), "{old}");
    let log = log_lines(&f);
    assert_eq!(log.len(), 1, "{log:?}");
    assert_eq!(log[0]["command"], "new");
    // 2回目の退避は .1 を上書きする
    ok(
        &f,
        &[
            "draw", "pixel", "--x", "1", "--y", "1", "--color", "#00ff00",
        ],
    );
    ok(&f, &["new", "--width", "4", "--height", "4", "--force"]);
    let old = std::fs::read_to_string(log_path(&f, ".log.jsonl.1")).unwrap();
    assert!(old.contains("#00ff00") && !old.contains("#ff0000"), "{old}");
}

// ---------------------------------------------------------------- draw gradient

fn column(g: &Grid, x: u32) -> Vec<[u8; 4]> {
    (0..g.h).map(|y| g.at(x, y)).collect()
}

#[test]
fn gradient_interpolates_vertically_and_horizontally() {
    let dir = TempDir::new().unwrap();
    let f = canvas(&dir, "g.paint", 5, 5);
    ok(
        &f,
        &[
            "draw", "gradient", "--x", "0", "--y", "0", "--width", "5", "--height", "5", "--from",
            "#000000", "--to", "#ff0000",
        ],
    );
    let g = grid(&f);
    let reds: Vec<u8> = column(&g, 2).iter().map(|p| p[0]).collect();
    assert_eq!(reds, [0, 64, 128, 191, 255]);
    assert!(
        (0..5).all(|x| g.at(x, 1) == g.at(0, 1)),
        "rows must be uniform"
    );
    ok(
        &f,
        &[
            "draw",
            "gradient",
            "--x",
            "0",
            "--y",
            "0",
            "--width",
            "5",
            "--height",
            "1",
            "--from",
            "#00000000",
            "--to",
            "#0000ff",
            "--axis",
            "h",
        ],
    );
    let g = grid(&f);
    assert_eq!(g.at(0, 0), [0, 0, 0, 0]);
    assert_eq!(g.at(4, 0), [0, 0, 255, 255]);
    assert_eq!(g.at(2, 0), [0, 0, 128, 128]);
    assert_eq!(undo_depth(&f), 2);
}

#[test]
fn gradient_bayer_dither_uses_only_endpoint_colors() {
    let dir = TempDir::new().unwrap();
    let f = canvas(&dir, "d.paint", 8, 17);
    ok(
        &f,
        &["palette", "add", "--name", "sky", "--color", "#204080"],
    );
    ok(
        &f,
        &["palette", "add", "--name", "sea", "--color", "#a0e0ff"],
    );
    ok(&f, &["palette", "mode", "--set", "locked"]);
    // locked でディザなしは中間色を作るので拒否
    assert_eq!(
        err_code(
            &f,
            &[
                "draw", "gradient", "--x", "0", "--y", "0", "--width", "8", "--height", "17",
                "--from", "sky", "--to", "sea"
            ]
        ),
        "PALETTE_VIOLATION"
    );
    ok(
        &f,
        &[
            "draw", "gradient", "--x", "0", "--y", "0", "--width", "8", "--height", "17", "--from",
            "sky", "--to", "sea", "--dither", "bayer4",
        ],
    );
    let g = grid(&f);
    let (sky, sea) = (rgba("#204080"), rgba("#a0e0ff"));
    for y in 0..17 {
        let row: Vec<_> = (0..8).map(|x| g.at(x, y)).collect();
        assert!(
            row.iter().all(|p| *p == sky || *p == sea),
            "row {y} has a third color: {row:?}"
        );
        let n = row.iter().filter(|p| **p == sea).count();
        if y == 0 {
            assert_eq!(n, 0);
        }
        if y == 16 {
            assert_eq!(n, 8);
        }
    }
    // 4x4 ブロックごとの濃度は単調増加
    let blocks: Vec<usize> = (0..4)
        .map(|b| {
            (b * 4..b * 4 + 4)
                .flat_map(|y| (0..4).map(move |x| (x, y)))
                .filter(|&(x, y)| g.at(x, y) == sea)
                .count()
        })
        .collect();
    assert!(
        blocks.windows(2).all(|w| w[0] <= w[1]) && blocks[0] < blocks[3],
        "{blocks:?}"
    );
}

#[test]
fn gradient_rejects_empty_and_clips() {
    let dir = TempDir::new().unwrap();
    let f = canvas(&dir, "e.paint", 4, 4);
    assert_eq!(
        err_code(
            &f,
            &[
                "draw", "gradient", "--x", "0", "--y", "0", "--width", "0", "--height", "4",
                "--from", "#000000", "--to", "#ffffff"
            ]
        ),
        "INVALID_ARGUMENT"
    );
    // limited では中間色を警告に載せる
    ok(&f, &["palette", "add", "--name", "a", "--color", "#000000"]);
    ok(&f, &["palette", "mode", "--set", "limited"]);
    let d = ok(
        &f,
        &[
            "draw", "gradient", "--x", "-2", "--y", "-2", "--width", "8", "--height", "8",
            "--from", "#000000", "--to", "#ffffff",
        ],
    );
    assert_eq!(d["changed_pixels"], 16);
    assert!(
        d["warnings"].as_array().is_some_and(|w| !w.is_empty()),
        "{d}"
    );
}
