//! CLI E2E テストの共通ヘルパー(バイナリを実プロセスとして起動する)。
#![allow(dead_code)]

use std::path::Path;
use std::process::Command;

use assert_cmd::prelude::*;
use serde_json::Value;

pub fn paint(file: &Path, args: &[&str]) -> (bool, Value) {
    let output = Command::cargo_bin("dotwright")
        .unwrap()
        // 開発者の環境でログを止めていてもログ記録のテストが成り立つようにする
        .env_remove("PAINT_NO_LOG")
        .arg("--file")
        .arg(file)
        .args(args)
        .output()
        .unwrap();
    let stdout = String::from_utf8(output.stdout).unwrap();
    let json: Value = serde_json::from_str(stdout.trim())
        .unwrap_or_else(|e| panic!("invalid JSON output: {e}\n{stdout}"));
    assert_eq!(
        json["ok"].as_bool().unwrap(),
        output.status.success(),
        "ok field must match exit code: {json}"
    );
    (output.status.success(), json)
}

pub fn ok(file: &Path, args: &[&str]) -> Value {
    let (success, json) = paint(file, args);
    assert!(success, "expected success for {args:?}, got: {json}");
    json["data"].clone()
}

pub fn err_code(file: &Path, args: &[&str]) -> String {
    let (success, json) = paint(file, args);
    assert!(!success, "expected failure for {args:?}, got: {json}");
    json["error"]["code"].as_str().unwrap().to_string()
}

pub fn read_png(path: &Path) -> (u32, u32, Vec<[u8; 4]>) {
    let decoder = png::Decoder::new(std::fs::File::open(path).unwrap());
    let mut reader = decoder.read_info().unwrap();
    let mut buf = vec![0; reader.output_buffer_size()];
    let info = reader.next_frame(&mut buf).unwrap();
    assert_eq!(info.color_type, png::ColorType::Rgba);
    let pixels = buf[..info.buffer_size()]
        .chunks_exact(4)
        .map(|c| [c[0], c[1], c[2], c[3]])
        .collect();
    (info.width, info.height, pixels)
}

/// 合成結果を等倍exportして読み戻したピクセル格子。
pub struct Grid {
    pub w: u32,
    pub h: u32,
    pub px: Vec<[u8; 4]>,
}

impl Grid {
    pub fn at(&self, x: u32, y: u32) -> [u8; 4] {
        self.px[(y * self.w + x) as usize]
    }
    pub fn opaque(&self, x: u32, y: u32) -> bool {
        self.at(x, y)[3] > 0
    }
    pub fn count_opaque(&self) -> usize {
        self.px.iter().filter(|p| p[3] > 0).count()
    }
    /// 不透明ピクセルの座標一覧(行優先)。
    pub fn opaque_points(&self) -> Vec<(u32, u32)> {
        (0..self.h)
            .flat_map(|y| (0..self.w).map(move |x| (x, y)))
            .filter(|&(x, y)| self.opaque(x, y))
            .collect()
    }
    /// 1行を `#`(不透明)/ `.`(透明)の文字列にする(失敗時の可読性用)。
    pub fn row(&self, y: u32) -> String {
        (0..self.w)
            .map(|x| if self.opaque(x, y) { '#' } else { '.' })
            .collect()
    }
    pub fn dump(&self) -> String {
        (0..self.h)
            .map(|y| self.row(y))
            .collect::<Vec<_>>()
            .join("\n")
    }
}

pub fn grid(file: &Path) -> Grid {
    let out = file.with_extension("grid.png");
    ok(file, &["export", "--output", out.to_str().unwrap()]);
    let (w, h, px) = read_png(&out);
    Grid { w, h, px }
}

pub fn rgba(hex: &str) -> [u8; 4] {
    let h = hex.trim_start_matches('#');
    let b = |i: usize| u8::from_str_radix(&h[i..i + 2], 16).unwrap();
    [b(0), b(2), b(4), if h.len() == 8 { b(6) } else { 255 }]
}
