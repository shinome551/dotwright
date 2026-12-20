//! 実使用フィードバック(issue #5)の E2E。
//! 実装前に洗い出した失敗モード:
//! broken pipe: 読み手が先に閉じると panic メッセージが stderr に出る/終了コードが異常になる。
//! --no-log: ログ本体・シード・batch --create のログのどれかが書かれてしまう、環境変数が効かない、
//!   PAINT_NO_LOG=0 でも止まってしまう。
//! layer opacity: 合成に反映されない、undo で戻らない、batch から使えない。
//! analyze --background / --exclude-layer: bbox が全面のまま、主題内側の同色まで消える、
//!   四隅が揃わないのに黙って推測する、--layer との併用や未知レイヤーを受け付ける。
//! animate export gif: 色・透明・表示時間・ループ回数がずれる、拡張子で形式が選ばれない、
//!   255色超で黙って減色する/壊れたファイルを残す、半透明や時間丸めを黙って変える。
//! (select が undo 履歴に乗らないことは cli.rs の frame_workflow_with_sheet_and_apng で検証)

mod common;

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use assert_cmd::prelude::*;
use common::*;
use serde_json::Value;
use tempfile::TempDir;

fn s(p: &Path) -> &str {
    p.to_str().unwrap()
}

fn canvas(dir: &TempDir, name: &str, w: u32, h: u32) -> PathBuf {
    let file = dir.path().join(name);
    ok(
        &file,
        &["new", "--width", &w.to_string(), "--height", &h.to_string()],
    );
    file
}

fn log_file(file: &Path) -> PathBuf {
    let mut name = file.file_name().unwrap().to_os_string();
    name.push(".log.jsonl");
    file.with_file_name(name)
}

/// 環境変数を指定して実行し、成功を確認して data を返す。
fn ok_env(file: &Path, args: &[&str], env: &[(&str, &str)]) -> Value {
    let output = Command::cargo_bin("dotwright")
        .unwrap()
        .env_remove("PAINT_NO_LOG")
        .envs(env.iter().copied())
        .arg("--file")
        .arg(file)
        .args(args)
        .output()
        .unwrap();
    let json: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert!(output.status.success(), "{args:?}: {json}");
    json["data"].clone()
}

#[test]
fn closed_stdout_does_not_panic() {
    let dir = TempDir::new().unwrap();
    // パイプのバッファ(数KB〜64KB)に収まらない大きさの応答にして、読み手を閉じるのが
    // 書き出しの後になっても書き込みが必ず閉じたパイプに当たるようにする
    let hex = dir.path().join("big.hex");
    let colors: Vec<String> = (0..20_000u32).map(|i| format!("{:06x}", i * 7)).collect();
    std::fs::write(&hex, colors.join("\n")).unwrap();
    let file = dir.path().join("c.paint");
    ok(
        &file,
        &["new", "--width", "4", "--height", "4", "--palette", s(&hex)],
    );
    for _ in 0..3 {
        let mut child = Command::cargo_bin("dotwright")
            .unwrap()
            .arg("--file")
            .arg(&file)
            .arg("info")
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        // 読み手を閉じる(`| head -c0` 相当)
        drop(child.stdout.take());
        let output = child.wait_with_output().unwrap();
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(!stderr.contains("panicked"), "stderr: {stderr}");
        assert!(
            output.status.success(),
            "status {:?}, stderr: {stderr}",
            output.status
        );
    }
}

#[test]
fn no_log_flag_and_env_suppress_operation_log() {
    let dir = TempDir::new().unwrap();

    // --no-log: new → 描画 → batch のどれもログを作らない
    let f = dir.path().join("flag.paint");
    ok_env(
        &f,
        &["--no-log", "new", "--width", "4", "--height", "4"],
        &[],
    );
    ok_env(
        &f,
        &[
            "--no-log", "draw", "pixel", "--x", "0", "--y", "0", "--color", "#ff0000",
        ],
        &[],
    );
    assert!(!log_file(&f).exists());

    // 既存 .paint への初回操作でもシードを書かない(環境変数)
    ok_env(
        &f,
        &[
            "draw", "pixel", "--x", "1", "--y", "0", "--color", "#ff0000",
        ],
        &[("PAINT_NO_LOG", "1")],
    );
    assert!(!log_file(&f).exists());

    // batch --create もログを書かない
    let ops = dir.path().join("ops.json");
    std::fs::write(
        &ops,
        r##"[{"command": "draw.pixel", "args": {"x": 0, "y": 0, "color": "#00ff00"}}]"##,
    )
    .unwrap();
    let g = dir.path().join("created.paint");
    let data = ok_env(
        &g,
        &[
            "batch",
            "--create",
            "--width",
            "2",
            "--height",
            "2",
            s(&ops),
        ],
        &[("PAINT_NO_LOG", "true")],
    );
    assert_eq!(data["created"], true);
    assert!(!log_file(&g).exists());

    // PAINT_NO_LOG=0 は有効扱いにしない(ログは記録される)
    ok_env(
        &f,
        &[
            "draw", "pixel", "--x", "2", "--y", "0", "--color", "#ff0000",
        ],
        &[("PAINT_NO_LOG", "0")],
    );
    assert_eq!(log_commands(&f), ["log.seed", "draw.pixel"]);

    // ログがある状態で無効中に変更すると、古いログは `.1` へ退避される
    // (記録されない変更の後で古いログがリプレイされ、実状態とずれるのを防ぐ)
    ok_env(
        &f,
        &[
            "--no-log", "fill", "--x", "3", "--y", "3", "--color", "#00ff00",
        ],
        &[],
    );
    assert!(!log_file(&f).exists());
    let mut backup = log_file(&f).into_os_string();
    backup.push(".1");
    assert!(PathBuf::from(backup).exists());
    // 観察系は退避しない。再開後は新しいシードから始まる
    ok_env(
        &f,
        &[
            "draw", "pixel", "--x", "3", "--y", "0", "--color", "#ff0000",
        ],
        &[],
    );
    assert_eq!(log_commands(&f), ["log.seed", "draw.pixel"]);
    ok_env(&f, &["--no-log", "analyze"], &[]);
    assert!(log_file(&f).exists());
}

fn log_commands(file: &Path) -> Vec<String> {
    std::fs::read_to_string(log_file(file))
        .unwrap()
        .lines()
        .map(|l| {
            serde_json::from_str::<Value>(l).unwrap()["command"]
                .as_str()
                .unwrap()
                .to_string()
        })
        .collect()
}

#[test]
fn layer_opacity_is_composited_undoable_and_batchable() {
    let dir = TempDir::new().unwrap();
    let f = canvas(&dir, "c.paint", 2, 1);
    ok(&f, &["layer", "add", "--name", "top"]);
    ok(
        &f,
        &[
            "draw", "pixel", "--x", "0", "--y", "0", "--color", "#ff0000",
        ],
    );

    let data = ok(
        &f,
        &["layer", "opacity", "--name", "top", "--opacity", "128"],
    );
    assert_eq!(data["opacity"], 128);
    assert_eq!(data["undo_depth"], 3);
    assert_eq!(grid(&f).at(0, 0), [255, 0, 0, 128]);
    let layers = ok(&f, &["layer", "list"])["layers"].clone();
    assert_eq!(layers[1]["opacity"], 128);

    ok(&f, &["undo"]);
    assert_eq!(grid(&f).at(0, 0), [255, 0, 0, 255]);

    let ops = dir.path().join("ops.json");
    std::fs::write(
        &ops,
        r#"[{"command": "layer.opacity", "args": {"name": "top", "opacity": 0}}]"#,
    )
    .unwrap();
    ok(&f, &["batch", s(&ops)]);
    assert_eq!(grid(&f).at(0, 0)[3], 0);
}

/// 白背景(background レイヤー)の上に、fg レイヤーの赤い 3x3 の輪(中心は背景の白が見える)。
fn ring_on_white(dir: &TempDir) -> PathBuf {
    let f = canvas(dir, "ring.paint", 8, 8);
    ok(&f, &["fill", "--x", "0", "--y", "0", "--color", "#ffffff"]);
    ok(&f, &["layer", "add", "--name", "fg"]);
    ok(
        &f,
        &[
            "draw", "rect", "--x", "1", "--y", "2", "--width", "3", "--height", "3", "--color",
            "#ff0000",
        ],
    );
    f
}

fn bbox(data: &Value) -> [u64; 4] {
    let b = &data["non_transparent_bbox"];
    ["x", "y", "width", "height"].map(|k| b[k].as_u64().unwrap())
}

fn count_of(data: &Value, hex: &str) -> u64 {
    data["color_distribution"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["color"] == hex)
        .map_or(0, |c| c["count"].as_u64().unwrap())
}

#[test]
fn analyze_background_excludes_border_connected_color() {
    let dir = TempDir::new().unwrap();
    let f = ring_on_white(&dir);

    // 背景を塗っただけで bbox が全面になる(これが元の問題)
    let plain = ok(&f, &["analyze"]);
    assert_eq!(bbox(&plain), [0, 0, 8, 8]);
    assert!(plain.get("background").is_none());

    // auto: 四隅の白を外周から除外。輪の内側の白は主題として残る
    let auto = ok(&f, &["analyze", "--background", "auto"]);
    assert_eq!(bbox(&auto), [1, 2, 3, 3]);
    assert_eq!(auto["background"]["color"], "#ffffffff");
    assert_eq!(auto["background"]["source"], "auto");
    assert_eq!(auto["background"]["excluded_pixels"], 64 - 9);
    assert_eq!(count_of(&auto, "#ff0000ff"), 8);
    assert_eq!(count_of(&auto, "#ffffffff"), 1);
    assert_eq!(auto["transparent_ratio"], 55.0 / 64.0);

    // 色の直接指定も同じ結果
    let explicit = ok(&f, &["analyze", "--background", "#ffffff"]);
    assert_eq!(explicit["background"]["source"], "explicit");
    assert_eq!(bbox(&explicit), [1, 2, 3, 3]);

    // 四隅が揃わない場合は推測せずエラー
    ok(
        &f,
        &[
            "draw", "pixel", "--x", "0", "--y", "0", "--color", "#ff0000",
        ],
    );
    ok(
        &f,
        &[
            "draw", "pixel", "--x", "7", "--y", "0", "--color", "#ff0000",
        ],
    );
    assert_eq!(
        err_code(&f, &["analyze", "--background", "auto"]),
        "INVALID_ARGUMENT"
    );
}

#[test]
fn analyze_exclude_layer() {
    let dir = TempDir::new().unwrap();
    let f = ring_on_white(&dir);

    let data = ok(&f, &["analyze", "--exclude-layer", "background"]);
    assert_eq!(bbox(&data), [1, 2, 3, 3]);
    assert_eq!(data["excluded_layers"], serde_json::json!(["background"]));
    assert_eq!(data["color_count"], 1); // 輪の内側は透明になる
    assert_eq!(data["target"], "composite");

    assert_eq!(
        err_code(
            &f,
            &["analyze", "--layer", "fg", "--exclude-layer", "background"]
        ),
        "INVALID_ARGUMENT"
    );
    assert_eq!(
        err_code(&f, &["analyze", "--exclude-layer", "nope"]),
        "UNKNOWN_LAYER"
    );
}

struct GifFrame {
    delay: u16,
    /// 透明は None、それ以外はパレットの RGB
    pixels: Vec<Option<[u8; 3]>>,
}

fn read_gif(path: &Path) -> (gif::Repeat, Vec<GifFrame>) {
    let mut opts = gif::DecodeOptions::new();
    opts.set_color_output(gif::ColorOutput::Indexed);
    let mut dec = opts.read_info(std::fs::File::open(path).unwrap()).unwrap();
    let palette = dec.global_palette().unwrap().to_vec();
    let mut frames = Vec::new();
    while let Some(frame) = dec.read_next_frame().unwrap() {
        let pixels = frame
            .buffer
            .iter()
            .map(|&i| {
                (Some(i) != frame.transparent).then(|| {
                    let k = i as usize * 3;
                    [palette[k], palette[k + 1], palette[k + 2]]
                })
            })
            .collect();
        frames.push(GifFrame {
            delay: frame.delay,
            pixels,
        });
    }
    (dec.repeat(), frames)
}

fn two_frame_anim(dir: &TempDir) -> PathBuf {
    let f = canvas(dir, "anim.paint", 2, 1);
    ok(
        &f,
        &[
            "draw", "pixel", "--x", "0", "--y", "0", "--color", "#ff0000",
        ],
    );
    ok(&f, &["frame", "add", "--duration-ms", "250"]);
    ok(
        &f,
        &[
            "draw", "pixel", "--x", "1", "--y", "0", "--color", "#0000ff",
        ],
    );
    f
}

#[test]
fn animate_export_gif_keeps_colors_transparency_and_timing() {
    let dir = TempDir::new().unwrap();
    let f = two_frame_anim(&dir);

    // 拡張子 .gif で GIF が選ばれる
    let out = dir.path().join("anim.gif");
    let data = ok(&f, &["animate", "export", "--output", s(&out)]);
    assert_eq!(data["format"], "gif");
    assert_eq!(data["color_count"], 2);
    assert_eq!(data["frame_count"], 2);
    assert!(data.get("warnings").is_none(), "{data}");
    let (repeat, frames) = read_gif(&out);
    assert_eq!(repeat, gif::Repeat::Infinite);
    assert_eq!(frames.len(), 2);
    assert_eq!(frames[0].delay, 10);
    assert_eq!(frames[1].delay, 25);
    assert_eq!(frames[0].pixels, [Some([255, 0, 0]), None]);
    assert_eq!(frames[1].pixels, [None, Some([0, 0, 255])]);

    // scale と再生回数(loops=3 → 追加の繰り返し2回、loops=1 → ループ拡張なし)
    let out3 = dir.path().join("x3.gif");
    let data = ok(
        &f,
        &[
            "animate",
            "export",
            "--output",
            s(&out3),
            "--scale",
            "2",
            "--loops",
            "3",
        ],
    );
    assert_eq!(
        (data["width"].as_u64(), data["height"].as_u64()),
        (Some(4), Some(2))
    );
    let (repeat, frames) = read_gif(&out3);
    assert_eq!(repeat, gif::Repeat::Finite(2));
    assert_eq!(
        frames[0].pixels[..4],
        [Some([255, 0, 0]), Some([255, 0, 0]), None, None]
    );
    let once = dir.path().join("once.gif");
    ok(
        &f,
        &["animate", "export", "--output", s(&once), "--loops", "1"],
    );
    assert_eq!(read_gif(&once).0, gif::Repeat::Finite(0));

    // --format は拡張子より優先、既定は APNG
    let forced = dir.path().join("forced.gif");
    let data = ok(
        &f,
        &[
            "animate",
            "export",
            "--output",
            s(&forced),
            "--format",
            "apng",
        ],
    );
    assert_eq!(data["format"], "apng");
    assert_eq!(&std::fs::read(&forced).unwrap()[1..4], b"PNG");
    let png = dir.path().join("anim.png");
    assert_eq!(
        ok(&f, &["animate", "export", "--output", s(&png)])["format"],
        "apng"
    );
}

#[test]
fn animate_export_gif_reports_lossy_conversions() {
    let dir = TempDir::new().unwrap();
    let f = two_frame_anim(&dir);
    ok(&f, &["frame", "duration", "--index", "0", "--ms", "15"]);
    ok(
        &f,
        &[
            "layer",
            "opacity",
            "--name",
            "background",
            "--opacity",
            "200",
        ],
    );

    let out = dir.path().join("lossy.gif");
    let data = ok(&f, &["animate", "export", "--output", s(&out)]);
    let warnings = data["warnings"].to_string();
    assert!(warnings.contains("thresholded"), "{warnings}");
    assert!(
        warnings.contains("frame 0 duration 15ms was rounded to 20ms"),
        "{warnings}"
    );
    let (_, frames) = read_gif(&out);
    assert_eq!(frames[0].delay, 2);
    assert_eq!(frames[0].pixels[0], Some([255, 0, 0])); // alpha 200 → 不透明
}

#[test]
fn animate_export_gif_rejects_more_than_255_colors() {
    let dir = TempDir::new().unwrap();
    let f = canvas(&dir, "grad.paint", 300, 1);
    ok(
        &f,
        &[
            "draw", "gradient", "--x", "0", "--y", "0", "--width", "300", "--height", "1",
            "--from", "#000000", "--to", "#ff0000", "--axis", "h",
        ],
    );
    let out = dir.path().join("grad.gif");
    let (success, json) = paint(&f, &["animate", "export", "--output", s(&out)]);
    assert!(!success);
    assert_eq!(json["error"]["code"], "INVALID_ARGUMENT");
    let message = json["error"]["message"].as_str().unwrap();
    assert!(message.contains("256"), "{message}");
    assert!(!out.exists(), "no partial file on failure");
}
