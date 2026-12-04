use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct MemoryAssociation {
    pub agent: String,
    pub project: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct MemoryRecord {
    pub id: String,
    pub hash: String,
    pub agent: String,
    pub project: Option<String>,
    #[serde(default)]
    pub agents: Vec<String>,
    #[serde(default)]
    pub projects: Vec<String>,
    #[serde(default)]
    pub associations: Vec<MemoryAssociation>,
    pub session_id: Option<String>,
    pub kind: String,
    pub title: String,
    pub content: String,
    pub tags: Vec<String>,
    pub importance: f32,
    pub confidence: f32,
    pub access_count: u32,
    pub helpful_count: u32,
    pub unhelpful_count: u32,
    pub archived: bool,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    pub last_accessed_at: Option<DateTime<Utc>>,
    pub source: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct NewMemory {
    pub agent: String,
    pub project: Option<String>,
    pub session_id: Option<String>,
    pub kind: Option<String>,
    pub title: String,
    pub content: String,
    pub tags: Option<Vec<String>>,
    pub importance: Option<f32>,
    pub confidence: Option<f32>,
    pub source: Option<String>,
}

#[derive(Clone, Debug, Serialize)]
pub struct PutMemoryResult {
    pub memory: MemoryRecord,
    pub duplicate: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct MemoryEvent {
    pub event_id: String,
    pub memory_id: String,
    pub action: String,
    pub at: DateTime<Utc>,
    pub details: serde_json::Value,
}

#[derive(Clone, Debug, Deserialize)]
pub struct SearchRequest {
    pub query: Option<String>,
    pub agent: Option<String>,
    pub project: Option<String>,
    pub kind: Option<String>,
    pub tags: Option<Vec<String>>,
    pub limit: Option<usize>,
    pub include_archived: Option<bool>,
}

#[derive(Clone, Debug, Serialize)]
pub struct SearchResult {
    pub memory: MemoryRecord,
    pub score: f32,
    pub matched_terms: Vec<String>,
}

#[derive(Clone, Debug, Deserialize)]
pub struct ContextRequest {
    pub query: String,
    pub agent: Option<String>,
    pub project: Option<String>,
    pub max_items: Option<usize>,
    pub max_chars: Option<usize>,
}

#[derive(Clone, Debug, Serialize)]
pub struct ContextItem {
    pub id: String,
    pub title: String,
    pub kind: String,
    pub agent: String,
    pub project: Option<String>,
    pub score: f32,
    pub content: String,
}

#[derive(Clone, Debug, Serialize)]
pub struct ContextPack {
    pub query: String,
    pub generated_at: DateTime<Utc>,
    pub items: Vec<ContextItem>,
    pub total_chars: usize,
}

#[derive(Clone, Debug, Deserialize)]
pub struct FeedbackRequest {
    pub helpful: bool,
    pub note: Option<String>,
}

#[derive(Clone, Debug, Serialize)]
pub struct MemoryStats {
    pub memories: usize,
    pub archived: usize,
    pub events: usize,
    pub indexed_terms: usize,
    pub logical_bytes: usize,
    pub compressed_bytes: usize,
    pub compression_ratio: f32,
    pub agents: Vec<String>,
    pub projects: Vec<String>,
}

#[derive(Clone, Debug, Serialize)]
pub struct OptimizeReport {
    pub rebuilt_terms: usize,
    pub checked_memories: usize,
    pub compacted: bool,
    pub duration_ms: u128,
}
