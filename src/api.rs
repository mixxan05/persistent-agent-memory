use axum::{
    extract::{Path, Query, Request, State},
    http::StatusCode,
    middleware::{self, Next},
    response::{Html, IntoResponse, Response},
    routing::{get, post},
    Json, Router,
};
use serde::Deserialize;
use std::sync::Arc;
use tower_http::trace::TraceLayer;

use crate::store::MemoryStore;
use crate::types::*;

pub struct ApiState {
    store: MemoryStore,
    auth_token: Option<String>,
}

impl ApiState {
    pub fn new(store: MemoryStore, auth_token: Option<String>) -> Self {
        Self { store, auth_token }
    }

    pub fn store(&self) -> &MemoryStore {
        &self.store
    }
}

pub type SharedState = Arc<ApiState>;

pub fn router(state: SharedState) -> Router {
    Router::new()
        .route("/", get(index))
        .route("/styles.css", get(styles))
        .route("/app.js", get(app_js))
        .route("/favicon.svg", get(favicon))
        .route("/favicon.ico", get(favicon))
        .route("/fonts/fraunces.woff2", get(font_fraunces))
        .route("/fonts/ibm-plex-sans.woff2", get(font_ibm_plex_sans))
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
        .layer(middleware::from_fn_with_state(
            state.clone(),
            authorize_request,
        ))
        .with_state(state)
        .layer(TraceLayer::new_for_http())
}

async fn authorize_request(
    State(state): State<SharedState>,
    request: Request,
    next: Next,
) -> Response {
    if is_public_path(request.uri().path()) || state.auth_token.is_none() {
        return next.run(request).await;
    }
    let expected = state.auth_token.as_deref().unwrap_or_default();
    let bearer = request
        .headers()
        .get(axum::http::header::AUTHORIZATION)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.strip_prefix("Bearer "));
    let api_key = request
        .headers()
        .get("x-api-key")
        .and_then(|value| value.to_str().ok());
    if bearer.is_some_and(|token| constant_time_eq(token, expected))
        || api_key.is_some_and(|token| constant_time_eq(token, expected))
    {
        next.run(request).await
    } else {
        (
            StatusCode::UNAUTHORIZED,
            Json(serde_json::json!({"error": "missing or invalid API token"})),
        )
            .into_response()
    }
}

fn is_public_path(path: &str) -> bool {
    matches!(
        path,
        "/" | "/styles.css"
            | "/app.js"
            | "/favicon.svg"
            | "/favicon.ico"
            | "/fonts/fraunces.woff2"
            | "/fonts/ibm-plex-sans.woff2"
            | "/api/v1/health"
    )
}

fn constant_time_eq(left: &str, right: &str) -> bool {
    let left = left.as_bytes();
    let right = right.as_bytes();
    if left.len() != right.len() {
        return false;
    }
    left.iter()
        .zip(right.iter())
        .fold(0u8, |difference, (left, right)| difference | (left ^ right))
        == 0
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

async fn favicon() -> Response {
    (
        [(axum::http::header::CONTENT_TYPE, "image/svg+xml")],
        include_str!("../static/favicon.svg"),
    )
        .into_response()
}

fn font_response(bytes: &'static [u8]) -> Response {
    (
        [
            (axum::http::header::CONTENT_TYPE, "font/woff2"),
            (
                axum::http::header::CACHE_CONTROL,
                "public, max-age=31536000, immutable",
            ),
        ],
        bytes,
    )
        .into_response()
}

async fn font_fraunces() -> Response {
    font_response(include_bytes!("../static/fonts/fraunces.woff2"))
}

async fn font_ibm_plex_sans() -> Response {
    font_response(include_bytes!("../static/fonts/ibm-plex-sans.woff2"))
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

async fn health(State(state): State<SharedState>) -> Result<Json<serde_json::Value>, ApiError> {
    Ok(Json(serde_json::json!({
        "status": "ok",
        "database": state.store().path(),
        "version": env!("CARGO_PKG_VERSION"),
    })))
}

async fn create_memory(
    State(state): State<SharedState>,
    Json(input): Json<NewMemory>,
) -> Result<(StatusCode, Json<PutMemoryResult>), ApiError> {
    let result = state.store().put(input)?;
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
    State(state): State<SharedState>,
    Query(params): Query<ListParams>,
) -> Result<Json<Vec<MemoryRecord>>, ApiError> {
    Ok(Json(state.store().list(
        params.limit.unwrap_or(50).clamp(1, 500),
        params.include_archived.unwrap_or(false),
    )?))
}

async fn get_memory(
    State(state): State<SharedState>,
    Path(id): Path<String>,
) -> Result<Json<MemoryRecord>, ApiError> {
    let memory = state
        .store()
        .get(&id)?
        .ok_or_else(|| anyhow::anyhow!("memory not found: {id}"))?;
    Ok(Json(memory))
}

async fn archive_memory(
    State(state): State<SharedState>,
    Path(id): Path<String>,
) -> Result<Json<MemoryRecord>, ApiError> {
    Ok(Json(state.store().archive(&id, true)?))
}

async fn feedback(
    State(state): State<SharedState>,
    Path(id): Path<String>,
    Json(request): Json<FeedbackRequest>,
) -> Result<Json<MemoryRecord>, ApiError> {
    Ok(Json(state.store().feedback(
        &id,
        request.helpful,
        request.note,
    )?))
}

async fn search(
    State(state): State<SharedState>,
    Json(request): Json<SearchRequest>,
) -> Result<Json<Vec<SearchResult>>, ApiError> {
    Ok(Json(state.store().search(request)?))
}

async fn context(
    State(state): State<SharedState>,
    Json(request): Json<ContextRequest>,
) -> Result<Json<ContextPack>, ApiError> {
    Ok(Json(state.store().context(request)?))
}

async fn stats(State(state): State<SharedState>) -> Result<Json<MemoryStats>, ApiError> {
    Ok(Json(state.store().stats()?))
}

async fn optimize(State(state): State<SharedState>) -> Result<Json<OptimizeReport>, ApiError> {
    Ok(Json(state.store().optimize()?))
}

#[derive(Debug, Deserialize)]
struct EventParams {
    memory_id: Option<String>,
    limit: Option<usize>,
}

async fn events(
    State(state): State<SharedState>,
    Query(params): Query<EventParams>,
) -> Result<Json<Vec<MemoryEvent>>, ApiError> {
    Ok(Json(state.store().events(
        params.memory_id.as_deref(),
        params.limit.unwrap_or(100).clamp(1, 1000),
    )?))
}

async fn export(State(state): State<SharedState>) -> Result<Response, ApiError> {
    let mut body = String::new();
    for memory in state.store().list(usize::MAX, true)? {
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
    State(state): State<SharedState>,
    body: String,
) -> Result<Json<serde_json::Value>, ApiError> {
    let imported = state.store().import_jsonl_str(&body)?;
    Ok(Json(serde_json::json!({ "imported": imported })))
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
