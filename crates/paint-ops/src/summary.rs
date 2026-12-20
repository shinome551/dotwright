//! 要約出力(グローバル `--summary` / MCP の `summary` 引数。issue #2)。
//!
//! 既定の応答はそのままで、要約モードのときだけ大きな配列を畳む。
//! 実行・保存・操作ログは要約前の結果で行うので、ログの内容は変わらない。

use serde_json::{json, Value};

/// コマンドの応答を要約する。要約の対象でないコマンドはそのまま返す。
/// * `batch`: 操作ごとの `results` を省き、効かなかった操作(`changed_pixels: 0`)と
///   警告の出た操作だけを index 付きで返す。失敗は batch 全体のエラーとして別に返る。
/// * `info`: パレットの一覧を省く(`palette_size` は残る)。
pub fn summarize(command: &str, data: Value) -> Value {
    match command {
        "batch" => summarize_batch(data),
        "info" => {
            let mut data = data;
            if let Value::Object(map) = &mut data {
                map.remove("palette");
            }
            data
        }
        _ => data,
    }
}

fn summarize_batch(data: Value) -> Value {
    let Value::Object(mut map) = data else {
        return data;
    };
    let results = match map.remove("results") {
        Some(Value::Array(results)) => results,
        _ => Vec::new(),
    };
    let mut no_effect = Vec::new();
    let mut warned = Vec::new();
    for (index, r) in results.iter().enumerate() {
        let command = &r["command"];
        let d = &r["data"];
        let count = |key: &str| d.get(key).and_then(Value::as_u64);
        // 色が同じでも深度が変わっていれば効いている
        if count("changed_pixels") == Some(0) && count("depth_changed_pixels").unwrap_or(0) == 0 {
            no_effect.push(json!({ "index": index, "command": command }));
        }
        if let Some(w) = d.get("warnings") {
            warned.push(json!({ "index": index, "command": command, "warnings": w }));
        }
    }
    map.insert("no_effect".into(), json!(no_effect));
    map.insert("warnings".into(), json!(warned));
    Value::Object(map)
}
