//! P2 パレット共有・部品流用(palette import/export, new --palette, stamp, import png)の E2E。
//! 実装前に洗い出した失敗モード:
//! .gpl の書式揺れ(コメント・Name/Columns 行・空白入りの名前・名前なし)、値域外の RGB、
//! ファイル内の重複名、予約名 transparent、alpha を持つ色の .gpl 書き出し、未知の拡張子、
//! 取り込みが undo できない、マージ時の同名異色、
//! stamp: 透明ピクセルで貼り先を消してしまう・はみ出しで落ちる・参照になってしまう(元を変えると追従)・
//! 非表示レイヤーの扱い・フレーム範囲外・locked パレット違反の見逃し、
//! import png: RGB/インデックス/グレー/16bit の PNG が読めない・キャンバス超過で落ちる・
//! 既存レイヤー名の上書き・locked で減色なし取り込み・PNG でないファイル。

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

fn palette_of(file: &Path) -> Vec<(String, String)> {
    ok(file, &["palette", "list"])["palette"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| {
            // 不透明色は #rrggbb に揃えて比較する
            let c = e["color"].as_str().unwrap();
            let c = c.strip_suffix("ff").filter(|_| c.len() == 9).unwrap_or(c);
            (e["name"].as_str().unwrap().to_string(), c.to_string())
        })
        .collect()
}

fn s(p: &Path) -> &str {
    p.to_str().unwrap()
}

const GPL: &str = "GIMP Palette\r\nName: pawa\nColumns: 4\n# 共通パレット\n\n 26  26  46\toutline\n244 244 244 white\n216 154  88 wood light\n 10  20  30\n";

// ---------------------------------------------------------------- palette import / export

#[test]
fn palette_import_gpl_variants() {
    let dir = TempDir::new().unwrap();
    let f = canvas(&dir, "a.paint", 4, 4);
    let gpl = dir.path().join("p.gpl");
    std::fs::write(&gpl, GPL).unwrap();
    let d = ok(&f, &["palette", "import", "--from", s(&gpl)]);
    assert_eq!(d["added"], 4);
    assert_eq!(
        palette_of(&f),
        vec![
            ("outline".into(), "#1a1a2e".into()),
            ("white".into(), "#f4f4f4".into()),
            ("wood light".into(), "#d89a58".into()),
            ("c3".into(), "#0a141e".into()), // 名前なしは位置から命名
        ]
    );
    // パレット名で描ける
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
            "wood light",
        ],
    );
}

#[test]
fn palette_import_rejects_broken_files() {
    let dir = TempDir::new().unwrap();
    let f = canvas(&dir, "a.paint", 4, 4);
    let cases = [
        ("nohdr.gpl", "1 2 3 a\n"),                       // ヘッダなし
        ("range.gpl", "GIMP Palette\n256 0 0 red\n"),     // 値域外
        ("short.gpl", "GIMP Palette\n1 2 red\n"),         // 成分不足
        ("dup.gpl", "GIMP Palette\n1 2 3 a\n4 5 6 a\n"),  // ファイル内の重複名
        ("rsv.gpl", "GIMP Palette\n1 2 3 transparent\n"), // 予約名
        ("bad.hex", "ff00zz\n"),
        ("x.txt", "ff0000\n"), // 未知の拡張子
    ];
    for (name, body) in cases {
        let p = dir.path().join(name);
        std::fs::write(&p, body).unwrap();
        assert_eq!(
            err_code(&f, &["palette", "import", "--from", s(&p)]),
            "INVALID_ARGUMENT",
            "{name}"
        );
    }
    assert_eq!(
        palette_of(&f),
        vec![],
        "failed imports must not touch the palette"
    );
    let missing = dir.path().join("missing.gpl");
    assert_eq!(
        err_code(&f, &["palette", "import", "--from", s(&missing)]),
        "FILE_NOT_FOUND"
    );
}

#[test]
fn palette_import_merge_replace_and_undo() {
    let dir = TempDir::new().unwrap();
    let f = canvas(&dir, "a.paint", 4, 4);
    ok(
        &f,
        &["palette", "add", "--name", "white", "--color", "#ffffff"],
    );
    ok(
        &f,
        &["palette", "add", "--name", "keep", "--color", "#123456"],
    );
    let gpl = dir.path().join("p.gpl");
    std::fs::write(&gpl, GPL).unwrap();
    // マージ: 同名は色を更新、未登録は追加、それ以外は残す
    let d = ok(&f, &["palette", "import", "--from", s(&gpl)]);
    assert_eq!(d["added"], 3);
    assert_eq!(d["updated"], 1);
    let pal = palette_of(&f);
    assert!(pal.contains(&("white".into(), "#f4f4f4".into())));
    assert!(pal.contains(&("keep".into(), "#123456".into())));
    // undo で取り込み前へ戻る
    ok(&f, &["undo"]);
    assert_eq!(
        palette_of(&f),
        vec![
            ("white".into(), "#ffffff".into()),
            ("keep".into(), "#123456".into())
        ]
    );
    // --replace: 既存を捨てて置き換える
    ok(&f, &["palette", "import", "--from", s(&gpl), "--replace"]);
    assert_eq!(palette_of(&f).len(), 4);
    assert!(!palette_of(&f).iter().any(|(n, _)| n == "keep"));
}

#[test]
fn palette_hex_and_paint_sources_and_export_roundtrip() {
    let dir = TempDir::new().unwrap();
    let src = canvas(&dir, "src.paint", 4, 4);
    ok(
        &src,
        &["palette", "add", "--name", "ink", "--color", "#102030"],
    );
    ok(
        &src,
        &["palette", "add", "--name", "sky", "--color", "#88ccff"],
    );
    // 他の .paint から
    let f = canvas(&dir, "a.paint", 4, 4);
    ok(&f, &["palette", "import", "--from", s(&src)]);
    assert_eq!(palette_of(&f), palette_of(&src));
    // .gpl 書き出し → 新規へ取り込みで同一
    let out = dir.path().join("out/pal.gpl");
    let d = ok(&f, &["palette", "export", "--output", s(&out)]);
    assert_eq!(d["colors"], 2);
    let text = std::fs::read_to_string(&out).unwrap();
    assert!(text.starts_with("GIMP Palette"), "{text}");
    let g = canvas(&dir, "b.paint", 4, 4);
    ok(&g, &["palette", "import", "--from", s(&out)]);
    assert_eq!(palette_of(&g), palette_of(&src));
    // .hex(#あり/なし、8桁=alpha付き)
    let hex = dir.path().join("p.hex");
    std::fs::write(&hex, "#ff0000\n00ff0080\n\n").unwrap();
    let h = canvas(&dir, "c.paint", 4, 4);
    ok(&h, &["palette", "import", "--from", s(&hex)]);
    assert_eq!(
        palette_of(&h),
        vec![
            ("c0".into(), "#ff0000".into()),
            ("c1".into(), "#00ff0080".into())
        ]
    );
    // alpha 付きは .gpl に書けない(黙って捨てない)、.hex には書ける
    let gpl = dir.path().join("alpha.gpl");
    assert_eq!(
        err_code(&h, &["palette", "export", "--output", s(&gpl)]),
        "INVALID_ARGUMENT"
    );
    let hex2 = dir.path().join("alpha.hex");
    ok(&h, &["palette", "export", "--output", s(&hex2)]);
    assert_eq!(
        std::fs::read_to_string(&hex2).unwrap(),
        "ff0000\n00ff0080\n"
    );
}

#[test]
fn new_with_palette() {
    let dir = TempDir::new().unwrap();
    let gpl = dir.path().join("p.gpl");
    std::fs::write(&gpl, GPL).unwrap();
    let f = dir.path().join("n.paint");
    let d = ok(
        &f,
        &["new", "--width", "8", "--height", "8", "--palette", s(&gpl)],
    );
    assert_eq!(d["palette_size"], 4);
    assert_eq!(palette_of(&f).len(), 4);
    // 取り込みに失敗したら作らない
    let bad = dir.path().join("bad.gpl");
    std::fs::write(&bad, "nope").unwrap();
    let g = dir.path().join("m.paint");
    assert_eq!(
        err_code(
            &g,
            &["new", "--width", "8", "--height", "8", "--palette", s(&bad)]
        ),
        "INVALID_ARGUMENT"
    );
    assert!(!g.exists());
}

// ---------------------------------------------------------------- stamp

/// 4x4 の部品: 中央 2x2 が赤、それ以外は透明。上に非表示の緑レイヤー。
fn make_part(dir: &TempDir) -> PathBuf {
    let part = canvas(dir, "part.paint", 4, 4);
    ok(
        &part,
        &[
            "draw", "rect", "--x", "1", "--y", "1", "--width", "2", "--height", "2", "--color",
            "#ff0000", "--fill",
        ],
    );
    ok(&part, &["layer", "add", "--name", "hidden"]);
    ok(
        &part,
        &[
            "draw", "rect", "--x", "0", "--y", "0", "--width", "4", "--height", "4", "--color",
            "#00ff00", "--fill",
        ],
    );
    ok(&part, &["layer", "hide", "--name", "hidden"]);
    part
}

#[test]
fn stamp_composite_skips_transparent_and_clips() {
    let dir = TempDir::new().unwrap();
    let part = make_part(&dir);
    let f = canvas(&dir, "a.paint", 6, 6);
    ok(
        &f,
        &[
            "draw", "rect", "--x", "0", "--y", "0", "--width", "6", "--height", "6", "--color",
            "#0000ff", "--fill",
        ],
    );
    let d = ok(&f, &["stamp", "--from", s(&part), "--x", "2", "--y", "2"]);
    assert_eq!(d["changed_pixels"], 4);
    let g = grid(&f);
    assert_eq!(g.at(3, 3), rgba("#ff0000"));
    assert_eq!(
        g.at(2, 2),
        rgba("#0000ff"),
        "transparent part pixels must not erase"
    );
    // 非表示レイヤーは合成に入らない。はみ出しはクリップ
    let d = ok(&f, &["stamp", "--from", s(&part), "--x", "4", "--y", "-2"]);
    assert_eq!(d["changed_pixels"], 1); // 部品(5..6, -1..0) のうちキャンバス内は (5,0)
    assert_eq!(grid(&f).at(5, 0), rgba("#ff0000"));
    let d = ok(&f, &["stamp", "--from", s(&part), "--x", "40", "--y", "40"]);
    assert_eq!(d["changed_pixels"], 0);
}

#[test]
fn stamp_layer_frame_and_errors() {
    let dir = TempDir::new().unwrap();
    let part = make_part(&dir);
    let f = canvas(&dir, "a.paint", 6, 6);
    // --layer は非表示でも名指しで貼れる
    let d = ok(
        &f,
        &[
            "stamp",
            "--from",
            s(&part),
            "--layer",
            "hidden",
            "--x",
            "0",
            "--y",
            "0",
        ],
    );
    assert_eq!(d["changed_pixels"], 16);
    assert_eq!(
        err_code(
            &f,
            &[
                "stamp",
                "--from",
                s(&part),
                "--layer",
                "nope",
                "--x",
                "0",
                "--y",
                "0"
            ]
        ),
        "UNKNOWN_LAYER"
    );
    assert_eq!(
        err_code(
            &f,
            &[
                "stamp",
                "--from",
                s(&part),
                "--frame",
                "3",
                "--x",
                "0",
                "--y",
                "0"
            ]
        ),
        "INVALID_ARGUMENT"
    );
    let missing = dir.path().join("none.paint");
    assert_eq!(
        err_code(
            &f,
            &["stamp", "--from", s(&missing), "--x", "0", "--y", "0"]
        ),
        "FILE_NOT_FOUND"
    );
    // フレーム指定
    ok(&part, &["frame", "add"]);
    ok(&part, &["layer", "select", "--name", "background"]);
    ok(
        &part,
        &[
            "draw", "pixel", "--x", "0", "--y", "0", "--color", "#ffff00",
        ],
    );
    let g2 = canvas(&dir, "b.paint", 6, 6);
    let d = ok(
        &g2,
        &[
            "stamp",
            "--from",
            s(&part),
            "--frame",
            "1",
            "--x",
            "0",
            "--y",
            "0",
        ],
    );
    assert_eq!(d["changed_pixels"], 1);
    assert_eq!(grid(&g2).at(0, 0), rgba("#ffff00"));
}

#[test]
fn stamp_is_a_copy_and_blend_and_palette() {
    let dir = TempDir::new().unwrap();
    let part = canvas(&dir, "p.paint", 2, 2);
    ok(
        &part,
        &[
            "draw",
            "rect",
            "--x",
            "0",
            "--y",
            "0",
            "--width",
            "2",
            "--height",
            "2",
            "--color",
            "#ffffff80",
            "--fill",
        ],
    );
    let f = canvas(&dir, "a.paint", 2, 2);
    ok(
        &f,
        &[
            "draw", "rect", "--x", "0", "--y", "0", "--width", "2", "--height", "2", "--color",
            "#000000", "--fill",
        ],
    );
    ok(
        &f,
        &[
            "stamp",
            "--from",
            s(&part),
            "--x",
            "0",
            "--y",
            "0",
            "--blend",
        ],
    );
    let c = grid(&f).at(0, 0);
    assert!(c[0] > 100 && c[0] < 160 && c[3] == 255, "blended {c:?}");
    // 元を変えても貼り先は変わらない(コピー)
    ok(
        &part,
        &[
            "draw", "pixel", "--x", "0", "--y", "0", "--color", "#ff0000",
        ],
    );
    assert_eq!(grid(&f).at(0, 0), c);
    // locked パレット外の色を含む部品は拒否
    ok(&f, &["palette", "add", "--name", "k", "--color", "#000000"]);
    ok(&f, &["palette", "mode", "--set", "locked"]);
    assert_eq!(
        err_code(&f, &["stamp", "--from", s(&part), "--x", "0", "--y", "0"]),
        "PALETTE_VIOLATION"
    );
    // batch でも使え、undo 1回で戻る
    ok(&f, &["palette", "mode", "--set", "free"]);
    let script = dir.path().join("ops.json");
    std::fs::write(
        &script,
        serde_json::json!([
            {"command": "layer.add", "args": {"name": "s"}},
            {"command": "stamp", "args": {"from": s(&part), "x": 0, "y": 0}}
        ])
        .to_string(),
    )
    .unwrap();
    let d = ok(&f, &["batch", s(&script)]);
    assert_eq!(d["operations_applied"], 2);
    ok(&f, &["undo"]);
    assert_eq!(grid(&f).at(0, 0), c);
}

// ---------------------------------------------------------------- import png

fn write_png(
    path: &Path,
    w: u32,
    h: u32,
    color: png::ColorType,
    depth: png::BitDepth,
    data: &[u8],
    plte: Option<&[u8]>,
) {
    let file = std::fs::File::create(path).unwrap();
    let mut enc = png::Encoder::new(file, w, h);
    enc.set_color(color);
    enc.set_depth(depth);
    if let Some(p) = plte {
        enc.set_palette(p.to_vec());
    }
    enc.write_header().unwrap().write_image_data(data).unwrap();
}

#[test]
fn import_png_color_types() {
    let dir = TempDir::new().unwrap();
    let rgb = dir.path().join("rgb.png");
    write_png(
        &rgb,
        2,
        1,
        png::ColorType::Rgb,
        png::BitDepth::Eight,
        &[255, 0, 0, 0, 0, 255],
        None,
    );
    let idx = dir.path().join("idx.png");
    write_png(
        &idx,
        2,
        1,
        png::ColorType::Indexed,
        png::BitDepth::Eight,
        &[1, 0],
        Some(&[0, 255, 0, 10, 20, 30]),
    );
    let gray = dir.path().join("gray.png");
    write_png(
        &gray,
        2,
        1,
        png::ColorType::GrayscaleAlpha,
        png::BitDepth::Eight,
        &[128, 255, 0, 0],
        None,
    );
    let deep = dir.path().join("deep.png");
    write_png(
        &deep,
        1,
        1,
        png::ColorType::Rgba,
        png::BitDepth::Sixteen,
        &[255, 255, 0, 0, 128, 0, 255, 255],
        None,
    );
    let f = canvas(&dir, "a.paint", 4, 4);
    let cases: [(&Path, &str, [u8; 4]); 4] = [
        (&rgb, "rgb", rgba("#ff0000")),
        (&idx, "idx", rgba("#0a141e")),
        (&gray, "gray", rgba("#808080")),
        (&deep, "deep", rgba("#ff0080ff")),
    ];
    for (path, layer, expect) in cases {
        let d = ok(&f, &["import", "png", "--input", s(path), "--layer", layer]);
        assert_eq!(d["layer"], layer);
        ok(&f, &["layer", "hide", "--name", layer]);
        let c = ok(
            &f,
            &["get", "pixel", "--x", "0", "--y", "0", "--layer", layer],
        )["color"]
            .clone();
        let hex = format!(
            "#{:02x}{:02x}{:02x}{:02x}",
            expect[0], expect[1], expect[2], expect[3]
        );
        assert_eq!(c, hex.as_str(), "{layer}");
    }
    // グレー+alpha の2px目は完全透明
    assert_eq!(
        ok(
            &f,
            &["get", "pixel", "--x", "1", "--y", "0", "--layer", "gray"]
        )["color"],
        "#00000000"
    );
}

#[test]
fn import_png_offset_clip_and_errors() {
    let dir = TempDir::new().unwrap();
    let big = dir.path().join("big.png");
    write_png(
        &big,
        6,
        6,
        png::ColorType::Rgba,
        png::BitDepth::Eight,
        &[255u8; 6 * 6 * 4],
        None,
    );
    let f = canvas(&dir, "a.paint", 4, 4);
    let d = ok(
        &f,
        &[
            "import",
            "png",
            "--input",
            s(&big),
            "--layer",
            "ref",
            "--x",
            "1",
            "--y",
            "-1",
        ],
    );
    assert_eq!(d["width"], 6);
    assert_eq!(d["changed_pixels"], 12); // x 1..3, y 0..3
    assert_eq!(d["clipped"], true);
    assert_eq!(
        ok(&f, &["get", "pixel", "--x", "0", "--y", "0"])["color"],
        "#00000000"
    );
    // 同名レイヤーは上書きしない
    assert_eq!(
        err_code(&f, &["import", "png", "--input", s(&big), "--layer", "ref"]),
        "DUPLICATE_NAME"
    );
    let notpng = dir.path().join("x.png");
    std::fs::write(&notpng, "hello").unwrap();
    assert_eq!(
        err_code(
            &f,
            &["import", "png", "--input", s(&notpng), "--layer", "z"]
        ),
        "INVALID_ARGUMENT"
    );
    let missing = dir.path().join("none.png");
    assert_eq!(
        err_code(
            &f,
            &["import", "png", "--input", s(&missing), "--layer", "z"]
        ),
        "FILE_NOT_FOUND"
    );
    // 失敗した取り込みはレイヤーを残さない
    assert_eq!(
        ok(&f, &["layer", "list"])["layers"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
}

#[test]
fn import_png_quantize_and_locked() {
    let dir = TempDir::new().unwrap();
    let img = dir.path().join("i.png");
    write_png(
        &img,
        2,
        1,
        png::ColorType::Rgba,
        png::BitDepth::Eight,
        &[250, 10, 10, 255, 0, 0, 0, 0],
        None,
    );
    let f = canvas(&dir, "a.paint", 4, 4);
    // パレット空での quantize は引数エラー
    assert_eq!(
        err_code(
            &f,
            &[
                "import",
                "png",
                "--input",
                s(&img),
                "--layer",
                "q",
                "--quantize"
            ]
        ),
        "INVALID_ARGUMENT"
    );
    ok(
        &f,
        &["palette", "add", "--name", "red", "--color", "#ff0000"],
    );
    ok(
        &f,
        &["palette", "add", "--name", "black", "--color", "#000000"],
    );
    ok(&f, &["palette", "mode", "--set", "locked"]);
    // locked では減色なしの取り込みを拒否
    assert_eq!(
        err_code(&f, &["import", "png", "--input", s(&img), "--layer", "q"]),
        "PALETTE_VIOLATION"
    );
    ok(
        &f,
        &[
            "import",
            "png",
            "--input",
            s(&img),
            "--layer",
            "q",
            "--quantize",
        ],
    );
    assert_eq!(
        ok(&f, &["get", "pixel", "--x", "0", "--y", "0"])["color"],
        "#ff0000ff"
    );
    assert_eq!(
        ok(&f, &["get", "pixel", "--x", "1", "--y", "0"])["color"],
        "#00000000"
    );
}
