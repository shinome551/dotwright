//! JSON API と PNG 配信のルート定義。
//! 全ハンドラはリクエスト毎にログの fingerprint を確認し、変更があれば再リプレイする。

use axum::extract::{Path as AxPath, Query, State};
use axum::http::{header, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::{Json, Router};
use paint_core::oplog::{self, AnalyzeOptions};
use paint_core::{diff, render, Color, PaintError, Project};
use serde::Deserialize;
use serde_json::{json, Value};

use crate::replay::{ReplayCache, Step};
use crate::state::SharedState;
use crate::{assets, projects};

pub fn router(state: SharedState) -> Router {
    Router::new()
        .route("/", get(assets::index))
        .route("/app.js", get(assets::app_js))
        .route("/style.css", get(assets::style_css))
        .route("/api/projects", get(list_projects))
        .route("/api/projects/{id}/log", get(project_log))
        .route("/api/projects/{id}/steps/{n}", get(step_detail))
        .route("/api/projects/{id}/steps/{n}/image.png", get(step_image))
        .route("/api/projects/{id}/diff", get(diff_stats_json))
        .route("/api/projects/{id}/diff/image.png", get(diff_image_png))
        .route("/api/projects/{id}/analysis", get(analysis))
        .with_state(state)
}

/// PaintError を JSON エラー応答へ変換するラッパー。
struct ApiError(PaintError);

impl From<PaintError> for ApiError {
    fn from(e: PaintError) -> Self {
        ApiError(e)
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        let status = match self.0.code() {
            "FILE_NOT_FOUND" => StatusCode::NOT_FOUND,
            "IO_ERROR" | "INVALID_FORMAT" => StatusCode::INTERNAL_SERVER_ERROR,
            _ => StatusCode::BAD_REQUEST,
        };
        let body = json!({ "error": { "code": self.0.code(), "message": self.0.to_string() } });
        (status, Json(body)).into_response()
    }
}

type ApiResult<T> = std::result::Result<T, ApiError>;

/// idを解決し、キャッシュをログの現状に同期してから f を実行する。
fn with_cache<T>(
    state: &SharedState,
    id: &str,
    f: impl FnOnce(&mut ReplayCache) -> paint_core::Result<T>,
) -> ApiResult<T> {
    let path = projects::resolve(&state.root, id)?;
    let cache_arc = state.cache_for(id);
    let mut cache = cache_arc.lock().expect("replay cache lock");
    cache.refresh(&projects::log_file(&path))?;
    Ok(f(&mut cache)?)
}

async fn list_projects(State(state): State<SharedState>) -> Json<Value> {
    let hits = projects::scan(&state.root);
    let list: Vec<Value> = hits
        .iter()
        .map(|hit| {
            let log_path = projects::log_file(&hit.path);
            let (entry_count, log_mtime) = match std::fs::metadata(&log_path) {
                Ok(meta) => {
                    let count = std::fs::read_to_string(&log_path)
                        .map(|t| t.lines().filter(|l| !l.trim().is_empty()).count())
                        .unwrap_or(0);
                    let mtime = meta
                        .modified()
                        .ok()
                        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                        .map(|d| d.as_secs());
                    (Some(count), mtime)
                }
                Err(_) => (None, None),
            };
            let (width, height) = match Project::load(&hit.path) {
                Ok(p) => (Some(p.width), Some(p.height)),
                Err(_) => (None, None),
            };
            json!({
                "id": hit.id,
                "path": hit.rel,
                "name": hit.path.file_name().map(|n| n.to_string_lossy().into_owned()),
                "width": width,
                "height": height,
                "has_log": entry_count.is_some(),
                "entry_count": entry_count,
                "log_mtime": log_mtime,
            })
        })
        .collect();
    Json(json!({ "projects": list }))
}

/// ステップのタイムライン表現(seedのstateブロブは除外して返す)。
fn step_json(index: usize, step: &Step) -> Value {
    let e = &step.entry;
    json!({
        "index": index,
        "ts": e.ts,
        "source": e.source,
        "session_id": e.session_id,
        "command": e.command,
        "args": if e.command == oplog::SEED_COMMAND { Value::Null } else { e.args.clone() },
        "ok": e.ok,
        "error_code": e.error_code,
        "error": e.error,
        "changed_pixels": e.changed_pixels,
        "batch_id": e.batch_id,
        "kind": step.kind.as_str(),
        "replayable": step.replayable,
        "desynced": step.desynced,
    })
}

async fn project_log(
    State(state): State<SharedState>,
    AxPath(id): AxPath<String>,
) -> ApiResult<Json<Value>> {
    with_cache(&state, &id, |cache| {
        let steps: Vec<Value> = cache
            .steps
            .iter()
            .enumerate()
            .map(|(i, s)| step_json(i, s))
            .collect();
        Ok(json!({
            "steps": steps,
            "skipped_lines": cache.skipped_lines,
        }))
    })
    .map(Json)
}

async fn step_detail(
    State(state): State<SharedState>,
    AxPath((id, n)): AxPath<(String, usize)>,
) -> ApiResult<Json<Value>> {
    with_cache(&state, &id, |cache| {
        let step = cache
            .steps
            .get(n)
            .ok_or_else(|| PaintError::invalid_argument(format!("step {n} out of range")))?;
        let mut data = step_json(n, step);
        if step.replayable {
            let after_p = cache.state_at(n)?;
            data["canvas"] = json!({ "width": after_p.width, "height": after_p.height });
            // 直前のリプレイ可能ステップとの差分(キャンバスサイズが一致する場合のみ)
            let prev = (0..n).rev().find(|&i| cache.steps[i].replayable);
            if let Some(prev) = prev {
                let before_p = cache.state_at(prev)?;
                if before_p.width == after_p.width && before_p.height == after_p.height {
                    let before = render::composite(&before_p);
                    let after = render::composite(&after_p);
                    let stats = diff::diff_stats(&before, &after, after_p.width);
                    data["diff_from_prev"] = json!({
                        "prev_index": prev,
                        "stats": serde_json::to_value(stats).expect("serializable"),
                    });
                }
            }
        }
        Ok(data)
    })
    .map(Json)
}

#[derive(Deserialize)]
struct ScaleQuery {
    scale: Option<u32>,
}

fn png_response(bytes: Vec<u8>) -> Response {
    (
        [
            (header::CONTENT_TYPE, "image/png"),
            (header::CACHE_CONTROL, "no-cache"),
        ],
        bytes,
    )
        .into_response()
}

async fn step_image(
    State(state): State<SharedState>,
    AxPath((id, n)): AxPath<(String, usize)>,
    Query(q): Query<ScaleQuery>,
) -> ApiResult<Response> {
    let (bytes, ..) = with_cache(&state, &id, |cache| cache.png_at(n, q.scale))?;
    Ok(png_response(bytes))
}

#[derive(Deserialize)]
struct DiffQuery {
    /// -1 で「全面透明キャンバス」(初期状態)との比較
    from: i64,
    to: usize,
    scale: Option<u32>,
}

/// from/to 両ステップの合成結果を得る。from=-1 は to と同寸の透明キャンバス。
fn diff_pixels(
    cache: &mut ReplayCache,
    q: &DiffQuery,
) -> paint_core::Result<(Vec<Color>, Vec<Color>, u32, u32)> {
    let after_p = cache.state_at(q.to)?;
    let (w, h) = (after_p.width, after_p.height);
    let after = render::composite(&after_p);
    let before = if q.from < 0 {
        vec![Color::TRANSPARENT; (w * h) as usize]
    } else {
        let before_p = cache.state_at(q.from as usize)?;
        if before_p.width != w || before_p.height != h {
            return Err(PaintError::invalid_argument(format!(
                "canvas size differs between steps {} ({}x{}) and {} ({w}x{h})",
                q.from, before_p.width, before_p.height, q.to
            )));
        }
        render::composite(&before_p)
    };
    Ok((before, after, w, h))
}

async fn diff_stats_json(
    State(state): State<SharedState>,
    AxPath(id): AxPath<String>,
    Query(q): Query<DiffQuery>,
) -> ApiResult<Json<Value>> {
    with_cache(&state, &id, |cache| {
        let (before, after, w, h) = diff_pixels(cache, &q)?;
        let stats = diff::diff_stats(&before, &after, w);
        Ok(json!({
            "from": q.from,
            "to": q.to,
            "width": w,
            "height": h,
            "stats": serde_json::to_value(stats).expect("serializable"),
        }))
    })
    .map(Json)
}

async fn diff_image_png(
    State(state): State<SharedState>,
    AxPath(id): AxPath<String>,
    Query(q): Query<DiffQuery>,
) -> ApiResult<Response> {
    let bytes = with_cache(&state, &id, |cache| {
        let (before, after, w, h) = diff_pixels(cache, &q)?;
        let image = diff::diff_image(&before, &after);
        let scale = match q.scale {
            Some(s) => render::validate_scale(w, h, s)?,
            None => render::default_preview_scale(w, h),
        };
        let scaled = render::scale_pixels(&image, w, h, scale);
        render::encode_png(&scaled, w * scale, h * scale)
    })?;
    Ok(png_response(bytes))
}

#[derive(Deserialize)]
struct AnalysisQuery {
    max_length: Option<usize>,
    top: Option<usize>,
    min_count: Option<u64>,
}

async fn analysis(
    State(state): State<SharedState>,
    AxPath(id): AxPath<String>,
    Query(q): Query<AnalysisQuery>,
) -> ApiResult<Json<Value>> {
    let defaults = AnalyzeOptions::default();
    let opts = AnalyzeOptions {
        max_length: q.max_length.unwrap_or(defaults.max_length),
        top: q.top.unwrap_or(defaults.top),
        min_count: q.min_count.unwrap_or(defaults.min_count),
    };
    with_cache(&state, &id, |cache| {
        let analysis = oplog::analyze_log(&cache.entries, &opts)?;
        let mut data = serde_json::to_value(analysis)
            .map_err(|e| PaintError::invalid_format(e.to_string()))?;
        data["skipped_lines"] = json!(cache.skipped_lines);
        Ok(data)
    })
    .map(Json)
}
