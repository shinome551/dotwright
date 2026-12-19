//! ピクセルバッファの deflate + base64 コーデック。

use std::io::{Read, Write};

use base64::engine::general_purpose::STANDARD as BASE64;
use base64::Engine as _;
use serde::de::Error as _;
use serde::{Deserialize, Deserializer, Serializer};

use crate::color::{rgba_bytes, Color};

/// 任意バイト列の deflate+base64 圧縮(履歴の edit_codec・oplog のシードとも共用)。
pub fn compress_b64(raw: &[u8]) -> String {
    let mut encoder =
        flate2::write::DeflateEncoder::new(Vec::new(), flate2::Compression::default());
    encoder.write_all(raw).expect("in-memory deflate");
    BASE64.encode(encoder.finish().expect("in-memory deflate"))
}

pub fn decompress_b64(text: &str) -> Result<Vec<u8>, String> {
    let compressed = BASE64
        .decode(text)
        .map_err(|e| format!("invalid base64 data: {e}"))?;
    let mut raw = Vec::new();
    flate2::read::DeflateDecoder::new(compressed.as_slice())
        .read_to_end(&mut raw)
        .map_err(|e| format!("invalid deflate data: {e}"))?;
    Ok(raw)
}

pub fn encode(pixels: &[Color]) -> String {
    compress_b64(&rgba_bytes(pixels))
}

pub fn decode(text: &str) -> Result<Vec<Color>, String> {
    let raw = decompress_b64(text)?;
    if raw.len() % 4 != 0 {
        return Err(format!(
            "pixel byte length {} is not RGBA-aligned",
            raw.len()
        ));
    }
    Ok(raw
        .chunks_exact(4)
        .map(|c| Color::rgba(c[0], c[1], c[2], c[3]))
        .collect())
}

pub fn serialize<S: Serializer>(pixels: &[Color], serializer: S) -> Result<S::Ok, S::Error> {
    serializer.serialize_str(&encode(pixels))
}

pub fn deserialize<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Vec<Color>, D::Error> {
    let text = String::deserialize(deserializer)?;
    decode(&text).map_err(D::Error::custom)
}
