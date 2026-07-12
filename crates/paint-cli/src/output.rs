use paint_core::PaintError;
use serde_json::{json, Value};

/// 成功・失敗ともに stdout へ JSON を1オブジェクト出力する
/// (エージェントのパース経路を一本化するため)。
pub fn print_ok(command: &str, data: Value) {
    println!(
        "{}",
        json!({ "ok": true, "command": command, "data": data })
    );
}

pub fn print_error(err: &PaintError) {
    println!(
        "{}",
        json!({
            "ok": false,
            "error": { "code": err.code(), "message": err.to_string() }
        })
    );
}
