//! 対称描画(--mirror-x / --mirror-y)と rect / polygon の --stroke の E2E(issue #4)。
//! 実装前に洗い出した失敗モード:
//! mirror: 値省略が次のオプションを食う/中央の軸がずれる(偶数幅は x.5)、0.5刻みでない軸や範囲外を受け付ける、
//!   描いた色が下地と同じピクセルだけ鏡側へ写らない、透明での消去が写らない、軸をまたぐ図形で鏡写しが本体を潰す、
//!   軸上のピクセルに blend が二重に掛かる、fill の鏡写しが塗り範囲を無視する、undo が2段になる、
//!   palette limited の警告が重複する、batch(JSON)で true / 数値 / "center" を受け付けない。
//! stroke: 枠線と内側の色が逆になる、内側が枠線を上書きする、幅2以下で内側を塗ろうとして失敗する。

mod common;

use std::path::{Path, PathBuf};

use common::*;
use tempfile::TempDir;

const RED: [u8; 4] = [255, 0, 0, 255];
const BLUE: [u8; 4] = [0, 0, 255, 255];
const T: [u8; 4] = [0, 0, 0, 0];

fn canvas(dir: &TempDir, w: u32, h: u32) -> PathBuf {
    let file = dir.path().join(format!("c{w}x{h}.paint"));
    ok(
        &file,
        &["new", "--width", &w.to_string(), "--height", &h.to_string()],
    );
    file
}

fn row(g: &Grid, y: u32) -> Vec<[u8; 4]> {
    (0..g.w).map(|x| g.at(x, y)).collect()
}

fn s(p: &Path) -> &str {
    p.to_str().unwrap()
}

#[test]
fn mirror_x_default_axis_and_explicit_axis() {
    let dir = TempDir::new().unwrap();
    let f = canvas(&dir, 8, 2);
    // 値省略(直後に別オプション)で中央 3.5 → x=1 の鏡像は x=6
    let d = ok(
        &f,
        &[
            "draw",
            "pixel",
            "--x",
            "1",
            "--y",
            "0",
            "--mirror-x",
            "--color",
            "#ff0000",
        ],
    );
    assert_eq!(d["changed_pixels"], 2);
    assert_eq!(d["mirror"]["x"], 3.5);
    assert!(d["mirror"]["y"].is_null());
    // 軸 2 → x=0 の鏡像は x=4。軸上の x=2 は自分自身
    ok(
        &f,
        &[
            "draw",
            "pixel",
            "--x",
            "0",
            "--y",
            "1",
            "--mirror-x",
            "2",
            "--color",
            "#0000ff",
        ],
    );
    ok(
        &f,
        &[
            "draw",
            "pixel",
            "--x",
            "2",
            "--y",
            "1",
            "--mirror-x",
            "2",
            "--color",
            "#0000ff",
        ],
    );
    let g = grid(&f);
    assert_eq!(row(&g, 0), [T, RED, T, T, T, T, RED, T]);
    assert_eq!(row(&g, 1), [BLUE, T, BLUE, T, BLUE, T, T, T]);
    // 1回の描画は undo 1段で両側とも戻る
    ok(&f, &["undo", "--steps", "2"]);
    assert_eq!(row(&grid(&f), 1), [T; 8]);
}

#[test]
fn mirror_axis_validation() {
    let dir = TempDir::new().unwrap();
    let f = canvas(&dir, 8, 4);
    for axis in ["3.25", "-1", "8"] {
        let (success, json) = paint(
            &f,
            &[
                "draw",
                "pixel",
                "--x",
                "0",
                "--y",
                "0",
                "--color",
                "#ff0000",
                "--mirror-x",
                axis,
            ],
        );
        assert!(!success, "{axis}");
        assert_eq!(json["error"]["code"], "INVALID_ARGUMENT", "{axis}");
    }
    assert_eq!(grid(&f).count_opaque(), 0);
}

#[test]
fn mirror_xy_draws_four_copies() {
    let dir = TempDir::new().unwrap();
    let f = canvas(&dir, 6, 4);
    let d = ok(
        &f,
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
            "1",
            "--color",
            "#ff0000",
            "--fill",
            "--mirror-x",
            "--mirror-y",
        ],
    );
    assert_eq!(d["changed_pixels"], 8);
    let g = grid(&f);
    assert_eq!(row(&g, 0), [RED, RED, T, T, RED, RED]);
    assert_eq!(row(&g, 1), [T; 6]);
    assert_eq!(row(&g, 3), [RED, RED, T, T, RED, RED]);
}

#[test]
fn mirror_copies_same_color_writes_and_erases() {
    let dir = TempDir::new().unwrap();
    let f = canvas(&dir, 4, 1);
    ok(
        &f,
        &[
            "draw", "pixel", "--x", "0", "--y", "0", "--color", "#ff0000",
        ],
    );
    ok(
        &f,
        &[
            "draw", "pixel", "--x", "3", "--y", "0", "--color", "#0000ff",
        ],
    );
    // 左は既に赤。描いた色が下地と同じでも鏡側(右)は赤になる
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
            "#ff0000",
            "--mirror-x",
        ],
    );
    assert_eq!(row(&grid(&f), 0), [RED, T, T, RED]);
    // 透明での消去も鏡写しされる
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
            "--mirror-x",
        ],
    );
    assert_eq!(row(&grid(&f), 0), [T; 4]);
}

#[test]
fn mirror_overlap_keeps_own_pixels_and_blends_once() {
    let dir = TempDir::new().unwrap();
    let f = canvas(&dir, 8, 2);
    // 軸(3.5)をまたぐ横グラデーション x=0..4: 本体の x=3,4 は鏡写しで潰れない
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
            "#000000",
            "--to",
            "#ff0000",
            "--axis",
            "h",
            "--mirror-x",
        ],
    );
    let reds: Vec<u8> = row(&grid(&f), 0).iter().map(|p| p[0]).collect();
    assert_eq!(reds, [0, 64, 128, 191, 255, 128, 64, 0]);

    // 奇数幅の中央列は自分自身の鏡像。blend は1回だけ掛かる
    let f = canvas(&dir, 7, 1);
    ok(
        &f,
        &[
            "draw",
            "pixel",
            "--x",
            "3",
            "--y",
            "0",
            "--color",
            "#ff000080",
            "--blend",
            "--mirror-x",
        ],
    );
    assert_eq!(grid(&f).at(3, 0), [255, 0, 0, 128]);
}

#[test]
fn mirror_fill_uses_mirrored_start_point() {
    let dir = TempDir::new().unwrap();
    let f = canvas(&dir, 7, 3);
    // 中央の縦線で左右の領域を分ける
    ok(
        &f,
        &[
            "draw", "line", "--x1", "3", "--y1", "0", "--x2", "3", "--y2", "2", "--color",
            "#000000",
        ],
    );
    let d = ok(
        &f,
        &[
            "fill",
            "--x",
            "0",
            "--y",
            "0",
            "--color",
            "#ff0000",
            "--mirror-x",
        ],
    );
    assert_eq!(d["changed_pixels"], 18);
    let g = grid(&f);
    assert_eq!(g.at(0, 0), RED);
    assert_eq!(g.at(6, 2), RED);
    assert_eq!(g.at(3, 1), [0, 0, 0, 255]);
    assert_eq!(undo_steps(&f), 1);
}

fn undo_steps(f: &Path) -> u64 {
    ok(f, &["undo", "--steps", "50"])["steps_applied"]
        .as_u64()
        .unwrap()
        - 1 // line の分
}

#[test]
fn mirror_warning_is_not_duplicated_and_batch_accepts_json_forms() {
    let dir = TempDir::new().unwrap();
    let f = canvas(&dir, 8, 3);
    ok(
        &f,
        &["palette", "add", "--name", "ink", "--color", "#000000"],
    );
    ok(&f, &["palette", "mode", "--set", "limited"]);
    let d = ok(
        &f,
        &[
            "draw",
            "pixel",
            "--x",
            "0",
            "--y",
            "0",
            "--color",
            "#ff0000",
            "--mirror-x",
        ],
    );
    assert_eq!(d["warnings"].as_array().unwrap().len(), 1, "{d}");

    let ops = dir.path().join("ops.json");
    std::fs::write(
        &ops,
        r##"[
          {"command": "draw.pixel", "args": {"x": 0, "y": 1, "color": "ink", "mirror_x": true}},
          {"command": "draw.pixel", "args": {"x": 0, "y": 2, "color": "ink", "mirror_x": 1.5}},
          {"command": "draw.pixel", "args": {"x": 1, "y": 2, "color": "ink", "mirror_x": "center"}}
        ]"##,
    )
    .unwrap();
    ok(&f, &["batch", s(&ops)]);
    let g = grid(&f);
    assert!(g.opaque(7, 1));
    assert!(g.opaque(3, 2));
    assert!(g.opaque(6, 2));

    std::fs::write(
        &ops,
        r#"[{"command": "draw.pixel", "args": {"x": 0, "y": 0, "color": "ink", "mirror_x": false}}]"#,
    )
    .unwrap();
    assert_eq!(err_code(&f, &["batch", s(&ops)]), "INVALID_ARGUMENT");
}

#[test]
fn rect_and_polygon_stroke() {
    let dir = TempDir::new().unwrap();
    let f = canvas(&dir, 5, 8);
    ok(
        &f,
        &[
            "draw", "rect", "--x", "0", "--y", "0", "--width", "4", "--height", "3", "--color",
            "#0000ff", "--fill", "--stroke", "#ff0000",
        ],
    );
    let g = grid(&f);
    assert_eq!(row(&g, 0)[..4], [RED; 4]);
    assert_eq!(row(&g, 1)[..4], [RED, BLUE, BLUE, RED]);
    assert_eq!(row(&g, 2)[..4], [RED; 4]);
    // 幅2以下は内側が無い(枠線だけ)。fill なしの stroke は枠線をその色で描く
    ok(
        &f,
        &[
            "draw", "rect", "--x", "4", "--y", "0", "--width", "1", "--height", "3", "--color",
            "#0000ff", "--fill", "--stroke", "#ff0000",
        ],
    );
    assert_eq!(grid(&f).at(4, 1), RED);

    // 三角形: 輪郭は stroke、内側は color
    ok(
        &f,
        &[
            "draw",
            "polygon",
            "--points",
            "0,4 4,4 0,7",
            "--color",
            "#0000ff",
            "--fill",
            "--stroke",
            "#ff0000",
        ],
    );
    let g = grid(&f);
    assert_eq!(g.at(0, 4), RED);
    assert_eq!(g.at(4, 4), RED);
    assert_eq!(g.at(0, 7), RED);
    assert_eq!(g.at(1, 5), BLUE);
    // fill なし + stroke は輪郭だけ
    let f2 = dir.path().join("p.paint");
    ok(&f2, &["new", "--width", "5", "--height", "5"]);
    ok(
        &f2,
        &[
            "draw",
            "polygon",
            "--points",
            "0,0 4,0 0,4",
            "--color",
            "#0000ff",
            "--stroke",
            "#ff0000",
        ],
    );
    let g = grid(&f2);
    assert_eq!(g.at(0, 0), RED);
    assert_eq!(g.at(1, 1), T);
}
