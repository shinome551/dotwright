use std::io::Write;

use paint_core::PaintError;
use serde_json::{json, Value};

/// 成功・失敗ともに stdout へ JSON を1オブジェクト出力する
/// (エージェントのパース経路を一本化するため)。
pub fn print_ok(command: &str, data: Value) {
    emit(&json!({ "ok": true, "command": command, "data": data }));
}

pub fn print_error(err: &PaintError) {
    emit(&json!({
        "ok": false,
        "error": { "code": err.code(), "message": err.to_string() }
    }));
}

/// 1行書き出す。読み手が先に閉じた(`| head` など)場合の BrokenPipe は黙って捨てる:
/// `println!` だと panic してstderrを汚すため。操作自体は書き出し前に完了・保存済み。
fn emit(value: &Value) {
    let mut out = std::io::stdout().lock();
    let result = writeln!(out, "{value}").and_then(|()| out.flush());
    if let Err(e) = result {
        if e.kind() != std::io::ErrorKind::BrokenPipe {
            eprintln!("warning: cannot write output: {e}");
        }
    }
}
