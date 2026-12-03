use axum::{
    extract::{Path, Query, State},
    http::StatusCode,
    response::{Html, IntoResponse, Response},
    routing::{get, post},
    Json, Router,
};
use serde::Deserialize;
use std::sync::Arc;
use tower_http::{cors::CorsLayer, trace::TraceLayer};
use uuid::Uuid;

use crate::store::MemoryStore;
use crate::types::*;

pub type SharedStore = Arc<MemoryStore>;

pub fn router(store: SharedStore) -> Router {
    Router::new()
        .route("/", get(index))
        .route("/styles.css", get(styles))
        .route("/app.js", get(app_js))
        .route("/api/v1/health", get(health))
        .route("/api/v1/memories", post(create_memory).get(list_memories))
        .route(
            "/api/v1/memories/:id",
            get(get_memory).delete(archive_memory),
        )
        .route("/api/v1/memories/:id/feedback", post(feedback))
        .route("/api/v1/search", post(search))
        .route("/api/v1/context", post(context))
        .route("/api/v1/stats", get(stats))
        .route("/api/v1/optimize", post(optimize))
        .route("/api/v1/events", get(events))
        .route("/api/v1/export", get(export))
        .route("/api/v1/import", post(import))
        .with_state(store)
        .layer(CorsLayer::permissive())
        .layer(TraceLayer::new_for_http())
}

async fn index() -> Html<&'static str> {
    Html(include_str!("../static/index.html"))
}

async fn styles() -> Response {
    (
        [(axum::http::header::CONTENT_TYPE, "text/css; charset=utf-8")],
        include_str!("../static/styles.css"),
    )
        .into_response()
}

async fn app_js() -> Response {
    (
        [(
            axum::http::header::CONTENT_TYPE,
            "application/javascript; charset=utf-8",
        )],
        include_str!("../static/app.js"),
    )
        .into_response()
}

async fn health(State(store): State<SharedStore>) -> Result<Json<serde_json::Value>, ApiError> {
    Ok(Json(serde_json::json!({
        "status": "ok",
        "database": store.path(),
        "version": env!("CARGO_PKG_VERSION"),
    })))
}

async fn create_memory(
    State(store): State<SharedStore>,
    Json(input): Json<NewMemory>,
) -> Result<(StatusCode, Json<PutMemoryResult>), ApiError> {
    let result = store.put(input)?;
    let status = if result.duplicate {
        StatusCode::OK
    } else {
        StatusCode::CREATED
    };
    Ok((status, Json(result)))
}

#[derive(Debug, Deserialize)]
struct ListParams {
    limit: Option<usize>,
    include_archived: Option<bool>,
}

async fn list_memories(
    State(store): State<SharedStore>,
    Query(params): Query<ListParams>,
) -> Result<Json<Vec<MemoryRecord>>, ApiError> {
    Ok(Json(store.list(
        params.limit.unwrap_or(50).clamp(1, 500),
        params.include_archived.unwrap_or(false),
    )?))
}

async fn get_memory(
    State(store): State<SharedStore>,
    Path(id): Path<String>,
) -> Result<Json<MemoryRecord>, ApiError> {
    let memory = store
        .get(&id)?
        .ok_or_else(|| anyhow::anyhow!("memory not found: {id}"))?;
    Ok(Json(memory))
}

async fn archive_memory(
    State(store): State<SharedStore>,
    Path(id): Path<String>,
) -> Result<Json<MemoryRecord>, ApiError> {
    Ok(Json(store.archive(&id, true)?))
}

async fn feedback(
    State(store): State<SharedStore>,
    Path(id): Path<String>,
    Json(request): Json<FeedbackRequest>,
) -> Result<Json<MemoryRecord>, ApiError> {
    Ok(Json(store.feedback(&id, request.helpful, request.note)?))
}

async fn search(
    State(store): State<SharedStore>,
    Json(request): Json<SearchRequest>,
) -> Result<Json<Vec<SearchResult>>, ApiError> {
    Ok(Json(store.search(request)?))
}

async fn context(
    State(store): State<SharedStore>,
    Json(request): Json<ContextRequest>,
) -> Result<Json<ContextPack>, ApiError> {
    Ok(Json(store.context(request)?))
}

async fn stats(State(store): State<SharedStore>) -> Result<Json<MemoryStats>, ApiError> {
    Ok(Json(store.stats()?))
}

async fn optimize(State(store): State<SharedStore>) -> Result<Json<OptimizeReport>, ApiError> {
    Ok(Json(store.optimize()?))
}

#[derive(Debug, Deserialize)]
struct EventParams {
    memory_id: Option<String>,
    limit: Option<usize>,
}

async fn events(
    State(store): State<SharedStore>,
    Query(params): Query<EventParams>,
) -> Result<Json<Vec<MemoryEvent>>, ApiError> {
    Ok(Json(store.events(
        params.memory_id.as_deref(),
        params.limit.unwrap_or(100).clamp(1, 1000),
    )?))
}

async fn export(State(store): State<SharedStore>) -> Result<Response, ApiError> {
    let mut body = String::new();
    for memory in store.list(usize::MAX, true)? {
        body.push_str(&serde_json::to_string(&memory)?);
        body.push('\n');
    }
    Ok((
        [(
            axum::http::header::CONTENT_TYPE,
            "application/x-ndjson; charset=utf-8",
        )],
        body,
    )
        .into_response())
}

async fn import(
    State(store): State<SharedStore>,
    body: String,
) -> Result<Json<serde_json::Value>, ApiError> {
    let path = std::env::temp_dir().join(format!("pam-import-{}.jsonl", Uuid::new_v4()));
    std::fs::write(&path, body)?;
    let imported = store.import_jsonl(&path);
    let _ = std::fs::remove_file(&path);
    Ok(Json(serde_json::json!({ "imported": imported? })))
}

pub struct ApiError(anyhow::Error);

impl<E> From<E> for ApiError
where
    E: Into<anyhow::Error>,
{
    fn from(error: E) -> Self {
        Self(error.into())
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        let message = self.0.to_string();
        let status = if message.contains("not found") {
            StatusCode::NOT_FOUND
        } else if message.contains("must not be empty") || message.contains("too large") {
            StatusCode::BAD_REQUEST
        } else {
            StatusCode::INTERNAL_SERVER_ERROR
        };
        (
            status,
            Json(serde_json::json!({
                "error": message,
            })),
        )
            .into_response()
    }
}
