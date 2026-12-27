//! paint-mcp の統合テスト。
//! サーバを子プロセスとして起動し、実際のMCPクライアントとしてツールを呼ぶ。

use base64::Engine as _;
use rmcp::model::{CallToolRequestParams, CallToolResult, ContentBlock};
use rmcp::service::RunningService;
use rmcp::transport::TokioChildProcess;
use rmcp::{RoleClient, ServiceExt};
use serde_json::{json, Value};
use tokio::process::Command;

type Client = RunningService<RoleClient, ()>;

async fn spawn_server(file: &std::path::Path) -> Client {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_dotwright-mcp"));
    cmd.arg("--file").arg(file);
    ().serve(TokioChildProcess::new(cmd).expect("spawn server"))
        .await
        .expect("initialize")
}

async fn call(client: &Client, name: &'static str, args: Value) -> CallToolResult {
    let params = CallToolRequestParams::new(name)
        .with_arguments(args.as_object().expect("args must be object").clone());
    client.call_tool(params).await.expect("call_tool transport")
}

/// 成功応答のstructured contentを返す。
async fn call_ok(client: &Client, name: &'static str, args: Value) -> Value {
    let result = call(client, name, args).await;
    assert_eq!(result.is_error, Some(false), "{name} failed: {result:?}");
    result.structured_content.expect("structured content")
}

/// 失敗応答のエラーコードを返す。
async fn call_err(client: &Client, name: &'static str, args: Value) -> String {
    let result = call(client, name, args).await;
    assert_eq!(
        result.is_error,
        Some(true),
        "{name} should fail: {result:?}"
    );
    let data = result.structured_content.expect("structured content");
    data["code"].as_str().expect("error code").to_string()
}

/// 応答中のimageコンテンツ(base64 PNG)をデコードして返す。
fn decode_png_content(result: &CallToolResult) -> Vec<u8> {
    let image = result
        .content
        .iter()
        .find_map(|block| match block {
            ContentBlock::Image(img) => Some(img),
            _ => None,
        })
        .expect("image content");
    let value = serde_json::to_value(image).unwrap();
    assert_eq!(value["mimeType"], "image/png");
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(value["data"].as_str().unwrap())
        .expect("valid base64");
    assert_eq!(&bytes[..8], b"\x89PNG\r\n\x1a\n", "PNG signature");
    bytes
}

#[tokio::test]
async fn full_workflow() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("canvas.paint");
    let client = spawn_server(&file).await;

    // ツール一覧にCLI相当のコマンド体系が揃っている
    let tools = client.list_all_tools().await.unwrap();
    let names: Vec<_> = tools.iter().map(|t| t.name.as_ref()).collect();
    for expected in [
        "new",
        "info",
        "layer_add",
        "draw_pixel",
        "draw_line",
        "draw_rect",
        "draw_ellipse",
        "draw_polygon",
        "draw_curve",
        "outline",
        "stamp",
        "import_png",
        "palette_import",
        "palette_export",
        "fill",
        "region_copy",
        "region_move",
        "region_mirror",
        "region_recolor",
        "region_rotate",
        "get_pixel",
        "analyze",
        "diff",
        "export",
        "preview",
        "palette_add",
        "palette_mode",
        "undo",
        "redo",
        "checkpoint_save",
        "checkpoint_restore",
        "checkpoint_list",
        "batch",
    ] {
        assert!(names.contains(&expected), "missing tool: {expected}");
    }

    // ファイルが無い状態の操作は FILE_NOT_FOUND
    assert_eq!(call_err(&client, "info", json!({})).await, "FILE_NOT_FOUND");

    // new → info
    let data = call_ok(&client, "new", json!({ "width": 8, "height": 8 })).await;
    assert_eq!(data["width"], 8);
    assert!(file.exists(), "new must save the file immediately");
    let info = call_ok(&client, "info", json!({})).await;
    assert_eq!(info["height"], 8);
    assert_eq!(info["active_layer"], "background");

    // 既存ファイルへの new は force が必要
    assert_eq!(
        call_err(&client, "new", json!({ "width": 4, "height": 4 })).await,
        "INVALID_ARGUMENT"
    );

    // 描画 → checkpoint → 描画 → diff(統計 + base64 PNG)
    let data = call_ok(
        &client,
        "draw_rect",
        json!({ "x": 0, "y": 0, "width": 8, "height": 8, "color": "#ff0000", "fill": true }),
    )
    .await;
    assert_eq!(data["changed_pixels"], 64);
    assert_eq!(data["undo_depth"], 1);

    call_ok(&client, "checkpoint_save", json!({ "name": "before" })).await;
    call_ok(
        &client,
        "draw_pixel",
        json!({ "x": 1, "y": 1, "color": "#00ff00" }),
    )
    .await;

    let result = call(&client, "diff", json!({ "from": "before" })).await;
    assert_eq!(result.is_error, Some(false));
    let stats = result.structured_content.clone().unwrap();
    assert_eq!(stats["changed_pixels"], 1);
    assert_eq!(stats["from"], "before");
    decode_png_content(&result);

    // image=false なら画像なし
    let result = call(&client, "diff", json!({ "from": "before", "image": false })).await;
    assert!(
        !result
            .content
            .iter()
            .any(|b| matches!(b, ContentBlock::Image(_))),
        "diff with image=false must not attach an image"
    );

    // preview は base64 PNG を返す(8px → 既定scale 32 → 256px)
    let result = call(&client, "preview", json!({})).await;
    assert_eq!(result.is_error, Some(false));
    let data = result.structured_content.clone().unwrap();
    assert_eq!(data["scale"], 32);
    assert_eq!(data["width"], 256);
    decode_png_content(&result);

    // undo で描画前へ
    let data = call_ok(&client, "undo", json!({})).await;
    assert_eq!(data["steps_applied"], 1);
    let data = call_ok(&client, "get_pixel", json!({ "x": 1, "y": 1 })).await;
    assert_eq!(data["color"], "#ff0000ff");

    // エラー時は状態が変わらない(範囲外描画)
    assert_eq!(
        call_err(
            &client,
            "draw_pixel",
            json!({ "x": 99, "y": 0, "color": "#000000" })
        )
        .await,
        "OUT_OF_BOUNDS"
    );
    let data = call_ok(&client, "get_pixel", json!({ "x": 1, "y": 1 })).await;
    assert_eq!(data["color"], "#ff0000ff");

    // batch: 全成功で単一undoエントリ、失敗時は全て巻き戻る
    let before_depth = call_ok(&client, "info", json!({})).await["history"]["undo_depth"]
        .as_u64()
        .unwrap();
    let data = call_ok(
        &client,
        "batch",
        json!({ "operations": [
            { "command": "draw.pixel", "args": { "x": 0, "y": 0, "color": "#0000ff" } },
            { "command": "draw.line", "args": { "x1": 0, "y1": 7, "x2": 7, "y2": 7, "color": "#0000ff" } },
        ] }),
    )
    .await;
    assert_eq!(data["operations_applied"], 2);
    assert_eq!(data["undo_depth"], before_depth + 1);

    assert_eq!(
        call_err(
            &client,
            "batch",
            json!({ "operations": [
                { "command": "draw.pixel", "args": { "x": 2, "y": 2, "color": "#ffffff" } },
                { "command": "draw.pixel", "args": { "x": 99, "y": 99, "color": "#ffffff" } },
            ] }),
        )
        .await,
        // batch失敗時のエラーコードは元エラーを引き継ぐ(error.rs BatchFailed)
        "OUT_OF_BOUNDS"
    );
    let data = call_ok(&client, "get_pixel", json!({ "x": 2, "y": 2 })).await;
    assert_ne!(data["color"], "#ffffffff", "failed batch must roll back");

    // 未知フィールドはエラー(CLIの未知フラグ相当)
    let result = call(
        &client,
        "draw_pixel",
        json!({ "x": 0, "y": 0, "color": "#fff", "typo": 1 }),
    )
    .await;
    assert_ne!(
        result.is_error,
        Some(false),
        "unknown field must be rejected"
    );

    client.cancel().await.unwrap();

    // プロセスをまたいで状態が残る(操作ごと保存 + 履歴永続化)
    let client = spawn_server(&file).await;
    let info = call_ok(&client, "info", json!({})).await;
    assert_eq!(info["width"], 8);
    assert!(info["history"]["undo_depth"].as_u64().unwrap() >= 1);
    let data = call_ok(&client, "get_pixel", json!({ "x": 0, "y": 0 })).await;
    assert_eq!(data["color"], "#0000ffff");
    // 再起動後もundoが機能する(履歴のファイル永続化)
    let data = call_ok(&client, "undo", json!({})).await;
    assert_eq!(data["steps_applied"], 1);
    client.cancel().await.unwrap();
}

#[tokio::test]
async fn named_regions_over_mcp() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("canvas.paint");
    let client = spawn_server(&file).await;

    // 新ツールが公開されている
    let tools = client.list_all_tools().await.unwrap();
    let names: Vec<_> = tools.iter().map(|t| t.name.as_ref()).collect();
    for expected in ["region_define", "region_list", "region_undefine"] {
        assert!(names.contains(&expected), "missing tool: {expected}");
    }

    call_ok(&client, "new", json!({ "width": 8, "height": 8 })).await;

    // define は undo 履歴に乗らない
    let data = call_ok(
        &client,
        "region_define",
        json!({ "name": "head", "x": 2, "y": 1, "width": 4, "height": 3 }),
    )
    .await;
    assert_eq!(data["region"]["name"], "head");
    let info = call_ok(&client, "info", json!({})).await;
    assert_eq!(info["history"]["undo_depth"], 0);
    assert_eq!(info["regions"][0]["name"], "head");

    // 名前参照の描画系: region内を塗って recolor
    call_ok(
        &client,
        "draw_rect",
        json!({ "x": 2, "y": 1, "width": 4, "height": 3, "color": "#ff0000", "fill": true }),
    )
    .await;
    let data = call_ok(
        &client,
        "region_recolor",
        json!({ "region": "head", "from_color": "#ff0000", "to_color": "#00ff00" }),
    )
    .await;
    assert_eq!(data["changed_pixels"], 12);

    // analyze の region 絞り込み(bboxは絶対座標)
    let data = call_ok(&client, "analyze", json!({ "region": "head" })).await;
    assert_eq!(data["region"]["name"], "head");
    assert_eq!(data["non_transparent_bbox"]["x"], 2);
    assert_eq!(data["color_count"], 1);

    // preview の region 切り抜き
    let result = call(&client, "preview", json!({ "region": "head", "scale": 1 })).await;
    assert_eq!(result.is_error, Some(false));
    let data = result.structured_content.clone().unwrap();
    assert_eq!(data["width"], 4);
    assert_eq!(data["height"], 3);
    decode_png_content(&result);

    // diff の region 絞り込み(region外の変更は数えない)
    call_ok(&client, "checkpoint_save", json!({ "name": "cp" })).await;
    call_ok(
        &client,
        "draw_pixel",
        json!({ "x": 3, "y": 2, "color": "#0000ff" }),
    )
    .await;
    call_ok(
        &client,
        "draw_pixel",
        json!({ "x": 7, "y": 7, "color": "#0000ff" }),
    )
    .await;
    let data = call_ok(
        &client,
        "diff",
        json!({ "from": "cp", "region": "head", "image": false }),
    )
    .await;
    assert_eq!(data["changed_pixels"], 1);
    assert_eq!(data["bbox"]["x"], 3);

    // region と座標の併用・未知region参照はエラー
    assert_eq!(
        call_err(
            &client,
            "region_copy",
            json!({ "region": "head", "x": 0, "y": 0, "width": 2, "height": 2,
                    "to_x": 4, "to_y": 4 }),
        )
        .await,
        "INVALID_ARGUMENT"
    );
    assert_eq!(
        call_err(&client, "analyze", json!({ "region": "nope" })).await,
        "UNKNOWN_REGION"
    );

    // batch 内 define + 名前参照
    let data = call_ok(
        &client,
        "batch",
        json!({ "operations": [
            { "command": "region.define", "args": { "name": "body", "x": 0, "y": 4, "width": 4, "height": 4 } },
            { "command": "region.mirror", "args": { "axis": "h", "region": "body" } },
        ] }),
    )
    .await;
    assert_eq!(data["operations_applied"], 2);

    // undefine 後は参照エラー
    call_ok(&client, "region_undefine", json!({ "name": "head" })).await;
    let data = call_ok(&client, "region_list", json!({})).await;
    let regions = data["regions"].as_array().unwrap();
    assert_eq!(regions.len(), 1);
    assert_eq!(regions[0]["name"], "body");

    client.cancel().await.unwrap();
}

#[tokio::test]
async fn region_scale_and_quantize_over_mcp() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("canvas.paint");
    let client = spawn_server(&file).await;

    let tools = client.list_all_tools().await.unwrap();
    let names: Vec<_> = tools.iter().map(|t| t.name.as_ref()).collect();
    for expected in ["region_scale", "region_warp", "quantize"] {
        assert!(names.contains(&expected), "missing tool: {expected}");
    }

    call_ok(&client, "new", json!({ "width": 8, "height": 8 })).await;

    // 2x1 の [赤 青] を (0,2) へ 4x2 に拡大(移動元は保持)
    call_ok(
        &client,
        "draw_pixel",
        json!({ "x": 0, "y": 0, "color": "#ff0000" }),
    )
    .await;
    call_ok(
        &client,
        "draw_pixel",
        json!({ "x": 1, "y": 0, "color": "#0000ff" }),
    )
    .await;
    let data = call_ok(
        &client,
        "region_scale",
        json!({ "x": 0, "y": 0, "width": 2, "height": 1,
                "to_x": 0, "to_y": 2, "to_width": 4, "to_height": 2 }),
    )
    .await;
    assert_eq!(data["changed_pixels"], 8);
    let d = call_ok(&client, "get_pixel", json!({ "x": 0, "y": 0 })).await;
    assert_eq!(d["color"], "#ff0000ff"); // 移動元は残る
    let d = call_ok(&client, "get_pixel", json!({ "x": 2, "y": 3 })).await;
    assert_eq!(d["color"], "#0000ffff");

    // 宛先が収まらない場合はエラー
    assert_eq!(
        call_err(
            &client,
            "region_scale",
            json!({ "x": 0, "y": 0, "width": 2, "height": 1,
                    "to_x": 6, "to_y": 6, "to_width": 4, "to_height": 4 }),
        )
        .await,
        "OUT_OF_BOUNDS"
    );

    // warp: 中心の絵(赤)がちょうど dx だけ動き、undo で戻る。半径の半分を超える移動はエラー
    call_ok(
        &client,
        "region_warp",
        json!({ "x": 0, "y": 0, "radius": 2, "dx": 1 }),
    )
    .await;
    let d = call_ok(&client, "get_pixel", json!({ "x": 1, "y": 0 })).await;
    assert_eq!(d["color"], "#ff0000ff");
    call_ok(&client, "undo", json!({})).await;
    let d = call_ok(&client, "get_pixel", json!({ "x": 1, "y": 0 })).await;
    assert_eq!(d["color"], "#0000ffff");
    assert_eq!(
        call_err(
            &client,
            "region_warp",
            json!({ "x": 0, "y": 0, "radius": 2, "dx": 2, "falloff": "linear" }),
        )
        .await,
        "INVALID_ARGUMENT"
    );

    // quantize: パレット未登録はエラー → 登録後は最近傍色へ
    assert_eq!(
        call_err(&client, "quantize", json!({})).await,
        "INVALID_ARGUMENT"
    );
    call_ok(
        &client,
        "palette_add",
        json!({ "name": "red", "color": "#ff0000" }),
    )
    .await;
    call_ok(
        &client,
        "palette_add",
        json!({ "name": "blue", "color": "#0000ff" }),
    )
    .await;
    call_ok(
        &client,
        "draw_pixel",
        json!({ "x": 7, "y": 7, "color": "#dd2211" }),
    )
    .await;
    let data = call_ok(&client, "quantize", json!({})).await;
    assert_eq!(data["changed_pixels"], 1);
    assert_eq!(data["palette_size"], 2);
    let d = call_ok(&client, "get_pixel", json!({ "x": 7, "y": 7 })).await;
    assert_eq!(d["color"], "#ff0000ff");
    assert_eq!(d["palette_name"], "red");
    assert_eq!(d["palette_index"], 0);

    // analyze の色分布に palette_index が載る
    let data = call_ok(&client, "analyze", json!({})).await;
    let dist = data["color_distribution"].as_array().unwrap();
    assert!(dist.iter().all(|c| !c["palette_index"].is_null()));

    // batch 内でも region.scale / quantize が使える
    let data = call_ok(
        &client,
        "batch",
        json!({ "operations": [
            { "command": "draw.pixel", "args": { "x": 6, "y": 0, "color": "#ee1100" } },
            { "command": "quantize", "args": { "x": 6, "y": 0, "width": 1, "height": 1 } },
            { "command": "region.scale",
              "args": { "x": 6, "y": 0, "width": 1, "height": 1,
                        "to_x": 6, "to_y": 5, "to_width": 2, "to_height": 2 } },
        ] }),
    )
    .await;
    assert_eq!(data["operations_applied"], 3);
    let d = call_ok(&client, "get_pixel", json!({ "x": 7, "y": 6 })).await;
    assert_eq!(d["color"], "#ff0000ff");

    client.cancel().await.unwrap();
}

#[tokio::test]
async fn palette_constraints_over_mcp() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("canvas.paint");
    let client = spawn_server(&file).await;

    call_ok(&client, "new", json!({ "width": 4, "height": 4 })).await;
    call_ok(
        &client,
        "palette_add",
        json!({ "name": "ink", "color": "#112233" }),
    )
    .await;

    // limited: パレット外は警告付きで成功
    call_ok(&client, "palette_mode", json!({ "set": "limited" })).await;
    let data = call_ok(
        &client,
        "draw_pixel",
        json!({ "x": 0, "y": 0, "color": "#ff0000" }),
    )
    .await;
    assert!(
        data["warnings"].is_array(),
        "limited mode must warn: {data}"
    );

    // locked: パレット外はエラー
    call_ok(&client, "palette_mode", json!({ "set": "locked" })).await;
    assert_eq!(
        call_err(
            &client,
            "draw_pixel",
            json!({ "x": 0, "y": 0, "color": "#ff0000" })
        )
        .await,
        "PALETTE_VIOLATION"
    );
    // パレット名指定は通る
    let data = call_ok(
        &client,
        "draw_pixel",
        json!({ "x": 0, "y": 0, "color": "ink" }),
    )
    .await;
    assert_eq!(data["changed_pixels"], 1);

    client.cancel().await.unwrap();
}

/// 操作ログ: MCPツール呼び出しが source: "mcp" + CLI形式のコマンド名で記録される
#[tokio::test]
async fn operation_log_records_tool_calls() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("canvas.paint");
    let client = spawn_server(&file).await;

    call_ok(&client, "new", json!({ "width": 4, "height": 4 })).await;
    call_ok(
        &client,
        "draw_pixel",
        json!({ "x": 1, "y": 1, "color": "#ff0000" }),
    )
    .await;
    call_err(
        &client,
        "draw_pixel",
        json!({ "x": 9, "y": 0, "color": "#ff0000" }),
    )
    .await;
    call_ok(
        &client,
        "batch",
        json!({ "operations": [
            { "command": "fill", "args": { "x": 0, "y": 0, "color": "#00ff00" } }
        ]}),
    )
    .await;
    client.cancel().await.unwrap();

    let log = std::fs::read_to_string(dir.path().join("canvas.paint.log.jsonl")).unwrap();
    let lines: Vec<Value> = log
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    assert_eq!(lines.len(), 5, "log lines: {log}");
    assert_eq!(lines[0]["source"], "mcp");
    assert_eq!(lines[0]["command"], "new");
    assert_eq!(lines[0]["args"]["width"], 4);
    assert_eq!(lines[1]["command"], "draw.pixel");
    assert_eq!(lines[1]["changed_pixels"], 1);
    assert_eq!(lines[2]["ok"], false);
    assert_eq!(lines[2]["error_code"], "OUT_OF_BOUNDS");
    // batch内の操作 → 外側のbatchエントリの順で記録され、同じbatch_idを持つ
    assert_eq!(lines[3]["source"], "batch");
    assert_eq!(lines[3]["command"], "fill");
    assert_eq!(lines[4]["source"], "mcp");
    assert_eq!(lines[4]["command"], "batch");
    assert!(lines[4]["batch_id"].is_string());
    assert_eq!(lines[3]["batch_id"], lines[4]["batch_id"]);
}

#[tokio::test]
async fn frame_tools_and_sheet_over_mcp() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("canvas.paint");
    let client = spawn_server(&file).await;

    call_ok(&client, "new", json!({ "width": 2, "height": 1 })).await;
    call_ok(
        &client,
        "draw_pixel",
        json!({ "x": 0, "y": 0, "color": "#ff0000" }),
    )
    .await;

    // フレーム追加 → 2枚目に描画 → 一覧確認
    let data = call_ok(&client, "frame_add", json!({ "duration_ms": 200 })).await;
    assert_eq!(data["frame"], 1);
    assert_eq!(data["frame_count"], 2);
    call_ok(
        &client,
        "draw_pixel",
        json!({ "x": 0, "y": 0, "color": "#0000ff" }),
    )
    .await;
    let data = call_ok(&client, "frame_list", json!({})).await;
    assert_eq!(data["active_frame"], 1);
    assert_eq!(data["frames"].as_array().unwrap().len(), 2);

    // sheet_export は output 省略時に base64 PNG を返す
    let result = call(&client, "sheet_export", json!({})).await;
    assert_eq!(result.is_error, Some(false), "{result:?}");
    let data = result.structured_content.clone().expect("structured");
    assert_eq!(data["columns"], 2);
    decode_png_content(&result);

    // region と frames で一部の範囲・フレームだけを並べる
    let result = call(
        &client,
        "sheet_export",
        json!({ "region": "0,0,1,1", "frames": "1", "scale": 4 }),
    )
    .await;
    assert_eq!(result.is_error, Some(false), "{result:?}");
    let data = result.structured_content.clone().expect("structured");
    assert_eq!(data["frames"], json!([1]));
    assert_eq!(data["width"], 4);
    decode_png_content(&result);

    // animate_export はAPNGファイルを出力する
    let apng = dir.path().join("anim.png");
    let data = call_ok(
        &client,
        "animate_export",
        json!({ "output": apng.to_str().unwrap() }),
    )
    .await;
    assert_eq!(data["frame_count"], 2);
    assert!(apng.exists());

    // batch 内の frame.* も使える
    let data = call_ok(
        &client,
        "batch",
        json!({ "operations": [
            { "command": "frame.select", "args": { "index": 0 } },
            { "command": "frame.duration", "args": { "ms": 50 } }
        ]}),
    )
    .await;
    assert_eq!(data["operations_applied"], 2);

    // 単発の frame_select は undo 履歴に乗らない
    let depth = call_ok(&client, "info", json!({})).await["history"]["undo_depth"].clone();
    let data = call_ok(&client, "frame_select", json!({ "index": 1 })).await;
    assert!(data.get("undo_depth").is_none(), "{data}");
    assert_eq!(
        call_ok(&client, "info", json!({})).await["history"]["undo_depth"],
        depth
    );

    // layer_opacity と GIF 出力
    let data = call_ok(
        &client,
        "layer_opacity",
        json!({ "name": "background", "opacity": 128 }),
    )
    .await;
    assert_eq!(data["opacity"], 128);
    let gif = dir.path().join("anim.gif");
    let data = call_ok(
        &client,
        "animate_export",
        json!({ "output": gif.to_str().unwrap() }),
    )
    .await;
    assert_eq!(data["format"], "gif");
    assert!(std::fs::read(&gif).unwrap().starts_with(b"GIF89a"));

    // エラー系: 範囲外 index
    assert_eq!(
        call_err(&client, "frame_select", json!({ "index": 9 })).await,
        "INVALID_ARGUMENT"
    );
    client.cancel().await.unwrap();
}

#[tokio::test]
async fn shape_primitives_over_mcp() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("canvas.paint");
    let client = spawn_server(&file).await;
    call_ok(&client, "new", json!({ "width": 16, "height": 16 })).await;

    let data = call_ok(
        &client,
        "draw_ellipse",
        json!({ "x": 0, "y": 0, "width": 5, "height": 5, "color": "#ffffff", "fill": true, "stroke": "#000000" }),
    )
    .await;
    assert_eq!(data["changed_pixels"], 21);
    let data = call_ok(
        &client,
        "draw_polygon",
        json!({ "points": "8,0 12,0 12,4 8,4", "color": "#ff0000", "fill": true }),
    )
    .await;
    assert_eq!(data["changed_pixels"], 25);
    let data = call_ok(
        &client,
        "draw_curve",
        json!({ "points": "0,10 5,10 10,10", "color": "#00ff00", "dash": "2,1" }),
    )
    .await;
    assert_eq!(data["changed_pixels"], 8);
    let data = call_ok(
        &client,
        "draw_line",
        json!({ "x1": 0, "y1": 14, "x2": 9, "y2": 14, "color": "#0000ff", "width": 2 }),
    )
    .await;
    assert_eq!(data["changed_pixels"], 20);
    let data = call_ok(
        &client,
        "draw_line",
        json!({ "x1": 12, "y1": 10, "x2": 12, "y2": 12, "color": "#0000ff",
                "width_start": 3.5, "width_end": 1, "cap_end": "pointed" }),
    )
    .await;
    assert_eq!(data["changed_pixels"], 7);
    let data = call_ok(&client, "outline", json!({ "color": "#202020" })).await;
    assert!(data["changed_pixels"].as_u64().unwrap() > 0);
    assert_eq!(data["undo_depth"], 6);
    assert_eq!(
        call_err(
            &client,
            "draw_curve",
            json!({ "points": "0,0 1,1", "color": "#ffffff" })
        )
        .await,
        "INVALID_ARGUMENT"
    );
    client.cancel().await.unwrap();
}

#[tokio::test]
async fn palette_and_stamp_over_mcp() {
    let dir = tempfile::tempdir().unwrap();
    let gpl = dir.path().join("p.gpl");
    std::fs::write(&gpl, "GIMP Palette\n255 0 0 red\n").unwrap();
    let part = dir.path().join("part.paint");
    let client = spawn_server(&part).await;
    let data = call_ok(
        &client,
        "new",
        json!({ "width": 2, "height": 2, "palette": gpl.to_str().unwrap() }),
    )
    .await;
    assert_eq!(data["palette_size"], 1);
    call_ok(
        &client,
        "draw_pixel",
        json!({ "x": 0, "y": 0, "color": "red" }),
    )
    .await;
    let out = dir.path().join("out.hex");
    let data = call_ok(
        &client,
        "palette_export",
        json!({ "output": out.to_str().unwrap() }),
    )
    .await;
    assert_eq!(data["colors"], 1);
    client.cancel().await.unwrap();

    let file = dir.path().join("canvas.paint");
    let client = spawn_server(&file).await;
    call_ok(&client, "new", json!({ "width": 4, "height": 4 })).await;
    let data = call_ok(
        &client,
        "palette_import",
        json!({ "from": out.to_str().unwrap() }),
    )
    .await;
    assert_eq!(data["added"], 1);
    let data = call_ok(
        &client,
        "stamp",
        json!({ "from": part.to_str().unwrap(), "x": 2, "y": 2 }),
    )
    .await;
    assert_eq!(data["changed_pixels"], 1);
    let png_path = dir.path().join("i.png");
    let data = call_ok(
        &client,
        "export",
        json!({ "output": png_path.to_str().unwrap() }),
    )
    .await;
    assert_eq!(data["width"], 4);
    let data = call_ok(
        &client,
        "import_png",
        json!({ "input": png_path.to_str().unwrap(), "layer": "ref", "x": -2, "y": -2 }),
    )
    .await;
    assert_eq!(data["changed_pixels"], 1);
    // 線画(1px の絵)を背景を抜いて取り込み、別レイヤーから壁として使う
    let data = call_ok(
        &client,
        "import_png",
        json!({ "input": png_path.to_str().unwrap(), "layer": "line", "scale": 0.5,
                "resample": "nearest", "background": "#000000", "background_all": true,
                "background_tolerance": 10 }),
    )
    .await;
    assert_eq!(data["placed"]["width"], 2);
    call_ok(&client, "layer_add", json!({ "name": "color" })).await;
    let data = call_ok(
        &client,
        "fill",
        json!({ "x": 3, "y": 3, "color": "#00ff00", "boundary_layer": ["line"],
                "tolerance": 5, "grow": 1, "region": "2,2,2,2" }),
    )
    .await;
    assert_eq!(data["filled"]["pixels"], 4);
    assert_eq!(
        call_err(
            &client,
            "stamp",
            json!({ "from": "nope.paint", "x": 0, "y": 0 })
        )
        .await,
        "FILE_NOT_FOUND"
    );
    client.cancel().await.unwrap();
}

#[tokio::test]
async fn text_gradient_scatter_and_preview_background_over_mcp() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("canvas.paint");
    let client = spawn_server(&file).await;
    call_ok(&client, "new", json!({ "width": 12, "height": 8 })).await;
    let data = call_ok(
        &client,
        "draw_gradient",
        json!({ "x": 0, "y": 0, "width": 12, "height": 8, "from": "#000000", "to": "#ffffff", "dither": "bayer4" }),
    )
    .await;
    assert_eq!(data["changed_pixels"], 96);
    let data = call_ok(
        &client,
        "draw_text",
        json!({ "x": 1, "y": 1, "text": "ok", "font": "3x5", "color": "#ff0000" }),
    )
    .await;
    assert_eq!(data["width"], 7);
    assert_eq!(data["height"], 5);
    let data = call_ok(
        &client,
        "batch",
        json!({ "operations": [{ "command": "palette.mode", "args": { "set": "limited" } }] }),
    )
    .await;
    assert_eq!(data["operations_applied"], 1);
    // 同じ引数なら batch 経由でも同じ場所に描く(2回目は何も変わらない)
    let args =
        json!({ "stamp": ["#"], "legend": { "#": "#00ff00" }, "count": 5, "region": "0,6,12,2" });
    let data = call_ok(&client, "draw_scatter", args.clone()).await;
    assert_eq!(data["placed"], 5);
    assert!(data["changed_pixels"].as_u64().unwrap() > 0);
    let data = call_ok(
        &client,
        "batch",
        json!({ "operations": [{ "command": "draw.scatter", "args": args }] }),
    )
    .await;
    assert_eq!(data["results"][0]["data"]["changed_pixels"], 0, "{data}");
    let data = call_ok(
        &client,
        "draw_scatter",
        json!({ "stamp": ["#"], "legend": { "#": "#0000ff" }, "grid": "4,2", "row_shift": 2 }),
    )
    .await;
    assert_eq!(data["placed"], 12);
    let data = call_ok(
        &client,
        "preview",
        json!({ "scale": 1, "background": "#282c34" }),
    )
    .await;
    assert_eq!(data["background"], "#282c34ff");
    client.cancel().await.unwrap();
}

#[tokio::test]
async fn pixel_grid_round_trip_over_mcp() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("canvas.paint");
    let client = spawn_server(&file).await;
    call_ok(&client, "new", json!({ "width": 4, "height": 2 })).await;
    let data = call_ok(
        &client,
        "draw_grid",
        json!({ "x": 0, "y": 0, "map": "#..#\n.##.", "legend": { "#": "#ff0000", ".": null } }),
    )
    .await;
    assert_eq!(data["changed_pixels"], 4);
    let data = call_ok(&client, "get_grid", json!({ "legend": { "R": "#ff0000" } })).await;
    assert_eq!(data["rows"], json!(["R..R", ".RR."]));
    assert_eq!(
        data["legend"],
        json!({ "R": "#ff0000ff", ".": "transparent" })
    );
    assert_eq!(
        call_err(
            &client,
            "draw_grid",
            json!({ "x": 0, "y": 0, "map": "?", "legend": {} })
        )
        .await,
        "INVALID_ARGUMENT"
    );
    client.cancel().await.unwrap();
}

#[tokio::test]
async fn compact_outputs_over_mcp() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("canvas.paint");
    let client = spawn_server(&file).await;
    call_ok(&client, "new", json!({ "width": 4, "height": 4 })).await;
    call_ok(
        &client,
        "palette_add",
        json!({ "name": "red", "color": "#ff0000" }),
    )
    .await;
    let px = json!({ "command": "draw.pixel", "args": { "x": 0, "y": 0, "color": "red" } });
    let data = call_ok(
        &client,
        "batch",
        json!({ "operations": [px, px], "summary": true }),
    )
    .await;
    assert_eq!(data["operations_applied"], 2);
    assert!(data.get("results").is_none());
    assert_eq!(
        data["no_effect"],
        json!([{ "index": 1, "command": "draw.pixel" }])
    );
    // 既定は従来どおり
    let data = call_ok(&client, "batch", json!({ "operations": [px] })).await;
    assert_eq!(data["results"].as_array().unwrap().len(), 1);

    let info = call_ok(&client, "info", json!({ "no_palette": true })).await;
    assert!(info.get("palette").is_none());
    assert_eq!(info["palette_size"], 1);
    assert!(call_ok(&client, "info", json!({})).await["palette"].is_array());

    let data = call_ok(
        &client,
        "analyze",
        json!({ "fields": ["non_transparent_bbox"] }),
    )
    .await;
    assert_eq!(data.as_object().unwrap().len(), 1);
    assert_eq!(
        call_err(&client, "analyze", json!({ "fields": ["nope"] })).await,
        "INVALID_ARGUMENT"
    );
    client.cancel().await.unwrap();
}

/// 参照ガイド・座標 region・checkpoint 同士の diff(issue #12)が MCP からも使え、画像が返る。
#[tokio::test]
async fn visual_observation_over_mcp() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("canvas.paint");
    let reference = dir.path().join("ref.png");
    let client = spawn_server(&file).await;
    call_ok(&client, "new", json!({ "width": 8, "height": 8 })).await;
    call_ok(&client, "checkpoint_save", json!({ "name": "a" })).await;
    let rect = json!({ "x": 2, "y": 2, "width": 4, "height": 4, "color": "#ff0000", "fill": true });
    call_ok(&client, "draw_rect", rect).await;
    call_ok(&client, "checkpoint_save", json!({ "name": "b" })).await;
    call_ok(&client, "export", json!({ "output": reference })).await;
    call_ok(&client, "undo", json!({})).await;

    let d = call_ok(&client, "diff", json!({ "from": "a", "to": "b" })).await;
    assert_eq!(d["layers"][0]["added_pixels"], 16);

    call_ok(&client, "guide_set", json!({ "input": reference })).await;
    call_ok(&client, "guide_adjust", json!({ "x": 1 })).await;
    let result = call(
        &client,
        "preview",
        json!({ "guide": true, "region": "3,2,4,4", "scale": 1 }),
    )
    .await;
    decode_png_content(&result);
    let data = result.structured_content.unwrap();
    assert_eq!(
        (&data["width"], &data["guide"]["x"]),
        (&json!(4), &json!(1))
    );

    let result = call(
        &client,
        "preview",
        json!({ "flip": "h", "grayscale": true, "blur": 1.5, "downscale": 2 }),
    )
    .await;
    decode_png_content(&result);
    let data = result.structured_content.unwrap();
    assert_eq!(
        (
            &data["flip"],
            &data["grayscale"],
            &data["blur"],
            &data["downscale"]
        ),
        (&json!("h"), &json!(true), &json!(1.5), &json!(2))
    );

    let data = call_ok(&client, "analyze", json!({ "guide": true, "bands": true })).await;
    assert_eq!(data["target"], "guide");
    assert_eq!(data["clusters"]["size_distribution"][2]["clusters"], 1);
    assert!(data["frequency_bands"]["low"]["rms"].is_number());

    let data = call_ok(&client, "analyze", json!({ "line_color": "#ff0000" })).await;
    assert_eq!(data["lines"]["color"], "#ff0000ff");
    assert!(data["lines"]["doubles"]["candidates"].is_number());

    let result = call(&client, "guide_diff", json!({ "mode": "heatmap" })).await;
    decode_png_content(&result);
    let data = result.structured_content.unwrap();
    assert_eq!(data["silhouette"]["guide_only_pixels"], 16);
    assert_eq!(
        data["silhouette"]["guide_bbox"],
        json!({ "x": 3, "y": 2, "width": 4, "height": 4 })
    );
    client.cancel().await.unwrap();

    // ガイドは保存され、再起動後も残る
    let client = spawn_server(&file).await;
    let info = call_ok(&client, "guide_info", json!({})).await;
    assert_eq!(info["guide"]["source"], "ref.png");
    call_ok(&client, "guide_clear", json!({})).await;
    assert_eq!(
        call_err(&client, "guide_diff", json!({})).await,
        "INVALID_ARGUMENT"
    );
    client.cancel().await.unwrap();
}

/// 登録がサーバ越しに保存され、計算した頂点をそのまま描画に渡せる。
#[tokio::test]
async fn perspective_over_mcp() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("canvas.paint");
    let client = spawn_server(&file).await;
    call_ok(&client, "new", json!({ "width": 128, "height": 96 })).await;
    let args = json!({ "horizon": 40, "vp": 64, "origin": "20,90", "distance": 50 });
    call_ok(&client, "perspective_set", args).await;
    assert_eq!(
        paint_core::Project::load(&file)
            .unwrap()
            .perspective
            .unwrap()
            .distance,
        50.0
    );
    let points = json!({ "points": "0,0,0 0,60,0 0,60,50 0,0,50" });
    let data = call_ok(&client, "perspective_project", points).await;
    assert_eq!(data["points"][3]["pixel"], json!([42, 65]));
    let args = json!({ "space": "0,0,0 0,60,0 0,60,50 0,0,50", "color": "#ff0000", "fill": true });
    let drawn = call_ok(&client, "draw_polygon", args).await;
    assert!(drawn["changed_pixels"].as_u64().unwrap() > 500);
    let data = call_ok(&client, "perspective_locate", json!({ "points": "42,65" })).await;
    assert_eq!(data["points"][0]["at"], json!([0.0, 0.0, 50.0]));
    call_ok(&client, "perspective_clear", json!({})).await;
    let data = call_ok(&client, "perspective_info", json!({})).await;
    assert!(data["perspective"].is_null());
}

/// ランドマークが保存され、比率のずれと印付きの preview がサーバ越しに得られる。
#[tokio::test]
async fn landmarks_over_mcp() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("canvas.paint");
    let reference = dir.path().join("ref.png");
    let client = spawn_server(&file).await;
    call_ok(&client, "new", json!({ "width": 32, "height": 32 })).await;
    call_ok(&client, "export", json!({ "output": reference })).await;
    call_ok(&client, "guide_set", json!({ "input": reference })).await;
    for (name, canvas_y, guide_y) in [("top", 2, 4), ("eye", 12, 16), ("chin", 22, 24)] {
        let args = json!({ "name": name, "x": 16, "y": canvas_y });
        call_ok(&client, "landmark_add", args).await;
        let args =
            json!({ "name": name, "x": 16, "y": guide_y, "on": "guide", "source_coords": true });
        call_ok(&client, "landmark_add", args).await;
    }
    client.cancel().await.unwrap();

    let client = spawn_server(&file).await;
    let args = json!({ "pair": ["y:top:chin"], "ratio": ["eye=y:top:eye/y:top:chin"] });
    let data = call_ok(&client, "measure", args).await;
    assert_eq!(data["distances"][0]["delta"], 0.0);
    assert_eq!(data["ratios"][0]["canvas"], 0.5);
    assert_eq!(data["ratios"][0]["guide"], 0.6);
    assert_eq!(data["ratios"][0]["numerator"]["delta"], -2.0);

    let result = call(&client, "preview", json!({ "landmark_line": ["top:chin"] })).await;
    decode_png_content(&result);
    let data = result.structured_content.unwrap();
    assert_eq!(data["landmarks"][2]["label"], "chin");

    call_ok(&client, "landmark_remove", json!({ "name": "eye" })).await;
    let data = call_ok(&client, "landmark_list", json!({})).await;
    assert_eq!(data["landmarks"].as_array().unwrap().len(), 2);
    client.cancel().await.unwrap();
}

/// フレーム間の差と前後フレームの重ね表示がサーバ越しに得られる。
#[tokio::test]
async fn motion_over_mcp() {
    let dir = tempfile::tempdir().unwrap();
    let client = spawn_server(&dir.path().join("canvas.paint")).await;
    call_ok(&client, "new", json!({ "width": 16, "height": 4 })).await;
    let data = call_ok(&client, "frame_diff", json!({})).await;
    assert_eq!(data["pairs"], json!([]));
    for (i, x) in [0, 1, 2, 9].into_iter().enumerate() {
        if i > 0 {
            call_ok(&client, "frame_add", json!({})).await;
        }
        let rect =
            json!({ "x": x, "y": 0, "width": 3, "height": 3, "color": "#ff0000", "fill": true });
        call_ok(&client, "draw_rect", rect).await;
    }
    let data = call_ok(&client, "frame_diff", json!({ "no_loop": true })).await;
    assert_eq!(data["pairs"].as_array().unwrap().len(), 3);
    assert_eq!(
        (&data["largest"]["from"], &data["largest"]["times_median"]),
        (&json!(2), &json!(3.0))
    );
    let args = json!({ "onion": 1, "onion_opacity": 200 });
    let result = call(&client, "preview", args).await;
    decode_png_content(&result);
    let data = result.structured_content.unwrap();
    assert_eq!(
        data["onion"],
        json!({ "before": [2], "after": [0], "opacity": 200 })
    );
    client.cancel().await.unwrap();
}

/// 定義と配置がサーバ越しに使え、深さの上限まで再帰してもサーバが落ちない。
#[tokio::test]
async fn definitions_over_mcp() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("canvas.paint");
    let client = spawn_server(&file).await;
    call_ok(&client, "new", json!({ "width": 64, "height": 8 })).await;
    let def = json!({
        "name": "row", "width": 64, "height": 1, "params": { "n": 64, "color": "#ff0000" },
        "operations": [
            { "command": "draw.pixel", "args": { "x": 0, "y": 0, "color": "{color}" } },
            { "when": "n > 1", "command": "place",
              "args": { "name": "row", "x": 1, "y": 0, "params": { "n": "{n-1}", "color": "{color}" } } },
        ]
    });
    call_ok(&client, "define", def.clone()).await;
    let data = call_ok(&client, "definitions", json!({ "name": "row" })).await;
    assert_eq!(data["definition"], def);
    let data = call_ok(&client, "place", json!({ "name": "row", "x": 0, "y": 2 })).await;
    assert_eq!(data["changed_pixels"], 64);
    let place = json!({ "name": "row", "x": 0, "y": 4, "params": { "n": 5, "color": "#00ff00" } });
    let ops = json!({ "operations": [{ "command": "place", "args": place }], "summary": true });
    let data = call_ok(&client, "batch", ops).await;
    assert_eq!(data["no_effect"], json!([]));
    call_ok(&client, "undefine", json!({ "name": "row" })).await;
    let data = call_ok(&client, "definitions", json!({})).await;
    assert_eq!(data["definitions"], json!([]));
}

/// 深度付きレイヤー: 数値と3点の文字列の両方で深度を渡せ、batch とツール名・ログ名が揃っている。
#[tokio::test]
async fn depth_buffer_layer() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("canvas.paint");
    let client = spawn_server(&file).await;
    call_ok(&client, "new", json!({ "width": 8, "height": 8 })).await;
    call_ok(
        &client,
        "layer_add",
        json!({ "name": "scene", "depth_buffer": true }),
    )
    .await;
    let rect = |color: &str, depth: Value| json!({ "x": 0, "y": 0, "width": 8, "height": 8, "color": color, "fill": true, "depth": depth });
    call_ok(&client, "draw_rect", rect("#ff0000", json!(3.5))).await;
    // x=4 から右だけが 3.5 より手前になる面
    let plane = json!("0,0,0 8,0,8 0,8,0");
    let d = call_ok(&client, "draw_rect", rect("#0000ff", plane)).await;
    assert_eq!(
        (&d["changed_pixels"], &d["hidden_pixels"]),
        (&json!(32), &json!(32))
    );
    let at = json!({ "x": 6, "y": 0, "layer": "scene" });
    assert_eq!(
        call_ok(&client, "get_pixel", at.clone()).await["depth"],
        6.0
    );
    assert_eq!(
        call_err(
            &client,
            "draw_rect",
            json!({ "x": 0, "y": 0, "width": 1, "height": 1, "color": "#ffffff" })
        )
        .await,
        "INVALID_ARGUMENT"
    );

    let result = call(&client, "preview", json!({ "depth": true, "scale": 1 })).await;
    decode_png_content(&result);
    let data = result.structured_content.unwrap();
    assert_eq!(
        data["depth"],
        json!({ "layer": "scene", "min": 3.5, "max": 7.0, "pixels": 64 })
    );

    let d = call_ok(
        &client,
        "layer_depth_reset",
        json!({ "name": "scene", "region": "0,0,8,2" }),
    )
    .await;
    assert_eq!(d["depth_changed_pixels"], 16);
    call_ok(
        &client,
        "batch",
        json!({ "operations": [
            { "command": "draw.pixel", "args": { "x": 6, "y": 0, "color": "#00ff00", "depth": -1 } },
            { "command": "layer.depth_remove", "args": { "name": "scene" } } ] }),
    )
    .await;
    let d = call_ok(&client, "get_pixel", at).await;
    assert_eq!((&d["color"], d.get("depth")), (&json!("#00ff00ff"), None));
    call_ok(&client, "undo", json!({})).await;
    call_ok(&client, "layer_depth_remove", json!({ "name": "scene" })).await;
    client.cancel().await.unwrap();

    let log = std::fs::read_to_string(dir.path().join("canvas.paint.log.jsonl")).unwrap();
    for command in ["layer.depth_reset", "layer.depth_remove"] {
        assert!(log.contains(&format!("\"{command}\"")), "{command}");
    }
}

/// 共有レイヤー: どのフレームで描いても全フレームに現れ、共有をやめると各フレームに残る。
#[tokio::test]
async fn shared_layer_appears_in_all_frames() {
    let dir = tempfile::tempdir().unwrap();
    let client = spawn_server(&dir.path().join("canvas.paint")).await;
    call_ok(&client, "new", json!({ "width": 4, "height": 4 })).await;
    call_ok(&client, "frame_add", json!({})).await;
    let d = call_ok(
        &client,
        "layer_add",
        json!({ "name": "bg", "shared": true }),
    )
    .await;
    assert_eq!(d["shared"], true);
    let red = json!({ "x": 1, "y": 1, "color": "#ff0000" });
    call_ok(&client, "draw_pixel", red).await;
    call_ok(&client, "frame_select", json!({ "index": 0 })).await;
    let at = json!({ "x": 1, "y": 1 });
    let d = call_ok(&client, "get_pixel", at.clone()).await;
    assert_eq!(d["color"], "#ff0000ff");
    call_ok(&client, "layer_unshare", json!({ "name": "bg" })).await;
    call_ok(&client, "layer_remove", json!({ "name": "bg" })).await;
    call_ok(&client, "frame_select", json!({ "index": 1 })).await;
    let d = call_ok(&client, "get_pixel", at).await;
    assert_eq!(d["color"], "#ff0000ff");
    call_ok(&client, "layer_share", json!({ "name": "bg" })).await;
    assert_eq!(
        call_err(&client, "layer_share", json!({ "name": "bg" })).await,
        "INVALID_ARGUMENT"
    );
    client.cancel().await.unwrap();
}

/// 配布用の書き出し: 元のファイルとメモリ上の履歴を保ったまま、統合した .paint を作る。
#[tokio::test]
async fn compact_writes_a_separate_file() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("canvas.paint");
    let out = dir.path().join("out.paint");
    let client = spawn_server(&file).await;
    call_ok(&client, "new", json!({ "width": 4, "height": 4 })).await;
    call_ok(&client, "layer_add", json!({ "name": "top" })).await;
    call_ok(
        &client,
        "draw_pixel",
        json!({ "x": 1, "y": 1, "color": "#ff000080" }),
    )
    .await;
    let args = json!({ "output": out, "drop": ["palette", "hidden-layers"], "flatten": true });
    let d = call_ok(&client, "compact", args.clone()).await;
    assert_eq!(d["dropped"], json!({ "undo": 2, "merged_layers": 1 }));
    assert_eq!(call_err(&client, "compact", args).await, "INVALID_ARGUMENT");
    call_ok(&client, "undo", json!({})).await;
    client.cancel().await.unwrap();

    let client = spawn_server(&out).await;
    let at = json!({ "x": 1, "y": 1 });
    assert_eq!(
        call_ok(&client, "get_pixel", at).await["color"],
        "#ff000080"
    );
    assert_eq!(
        call_ok(&client, "info", json!({})).await["history"]["undo_depth"],
        0
    );
    client.cancel().await.unwrap();
}
