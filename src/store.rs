use anyhow::{anyhow, bail, Context, Result};
use chrono::{DateTime, Utc};
use lz4_flex::{compress_prepend_size, decompress_size_prepended};
use redb::{Database, ReadableTable, ReadableTableMetadata, TableDefinition};
use serde_json::json;
use std::collections::{BTreeSet, HashSet};
use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::time::Instant;
use uuid::Uuid;

use crate::types::*;

const MEMORIES: TableDefinition<&str, &[u8]> = TableDefinition::new("memories");
const HASHES: TableDefinition<&str, &[u8]> = TableDefinition::new("hashes");
const TOKENS: TableDefinition<&str, &[u8]> = TableDefinition::new("tokens");
const EVENTS: TableDefinition<&str, &[u8]> = TableDefinition::new("events");
const META: TableDefinition<&str, &[u8]> = TableDefinition::new("meta");

pub struct MemoryStore {
    db: Database,
    path: PathBuf,
}

impl MemoryStore {
    pub fn open(path: impl AsRef<Path>) -> Result<Self> {
        let path = path.as_ref().to_path_buf();
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).with_context(|| format!("creating {}", parent.display()))?;
        }
        let db = Database::create(&path).with_context(|| format!("opening {}", path.display()))?;
        let store = Self { db, path };
        store.migrate()?;
        Ok(store)
    }

    fn migrate(&self) -> Result<()> {
        let txn = self.db.begin_write()?;
        {
            let _ = txn.open_table(MEMORIES)?;
            let _ = txn.open_table(HASHES)?;
            let _ = txn.open_table(TOKENS)?;
            let _ = txn.open_table(EVENTS)?;
            let mut meta = txn.open_table(META)?;
            if meta.get("schema_version")?.is_none() {
                meta.insert("schema_version", b"1".as_slice())?;
            }
        }
        txn.commit()?;
        Ok(())
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn put(&self, input: NewMemory) -> Result<PutMemoryResult> {
        validate_new_memory(&input)?;
        let now = Utc::now();
        let title = input.title.trim().to_string();
        let content = input.content.trim().to_string();
        let hash = memory_hash(&title, &content);
        let txn = self.db.begin_write()?;

        let existing_id = {
            let hashes = txn.open_table(HASHES)?;
            let value = hashes.get(hash.as_str())?;
            value.map(|value| String::from_utf8_lossy(value.value()).to_string())
        };
        if let Some(existing_id) = existing_id {
            let mut memories = txn.open_table(MEMORIES)?;
            let mut existing = {
                let value = memories
                    .get(existing_id.as_str())?
                    .ok_or_else(|| anyhow!("hash points at missing memory {existing_id}"))?;
                decode_memory(value.value())?
            };
            let mut changed = false;
            if existing.agents.is_empty() {
                existing.agents.push(existing.agent.clone());
                changed = true;
            }
            if existing.projects.is_empty() {
                if let Some(project) = existing.project.clone() {
                    existing.projects.push(project);
                    changed = true;
                }
            }
            if existing.associations.is_empty() {
                let legacy_agents = existing.agents.clone();
                let legacy_projects: Vec<Option<String>> = if existing.projects.is_empty() {
                    vec![existing.project.clone()]
                } else {
                    existing.projects.iter().cloned().map(Some).collect()
                };
                for agent in legacy_agents {
                    for project in &legacy_projects {
                        let association = MemoryAssociation {
                            agent: agent.clone(),
                            project: project.clone(),
                        };
                        if !existing.associations.contains(&association) {
                            existing.associations.push(association);
                        }
                    }
                }
                changed = true;
            }
            let duplicate_agent = input.agent.trim();
            if !duplicate_agent.is_empty()
                && !existing.agents.iter().any(|agent| agent == duplicate_agent)
            {
                existing.agents.push(duplicate_agent.to_string());
                changed = true;
            }
            let duplicate_project = clean_optional(input.project.clone());
            if let Some(project) = duplicate_project.clone() {
                if !existing
                    .projects
                    .iter()
                    .any(|existing_project| existing_project == &project)
                {
                    existing.projects.push(project);
                    changed = true;
                }
            }
            let duplicate_association = MemoryAssociation {
                agent: duplicate_agent.to_string(),
                project: duplicate_project,
            };
            if !duplicate_agent.is_empty()
                && !existing
                    .associations
                    .iter()
                    .any(|association| association == &duplicate_association)
            {
                existing.associations.push(duplicate_association);
                changed = true;
            }
            if changed {
                existing.updated_at = Utc::now();
                let encoded = encode_memory(&existing)?;
                memories.insert(existing.id.as_str(), encoded.as_slice())?;
            }
            drop(memories);
            insert_event_in_txn(
                &txn,
                &existing_id,
                "duplicate_observed",
                json!({
                    "agent": input.agent,
                    "project": input.project,
                    "session_id": input.session_id,
                    "source": input.source,
                }),
            )?;
            txn.commit()?;
            return Ok(PutMemoryResult {
                memory: existing,
                duplicate: true,
            });
        }

        let mut record = MemoryRecord {
            id: Uuid::new_v4().to_string(),
            hash: hash.clone(),
            agent: clean_required(&input.agent, "agent")?,
            project: clean_optional(input.project.clone()),
            agents: vec![clean_required(&input.agent, "agent")?],
            projects: clean_optional(input.project.clone()).into_iter().collect(),
            associations: vec![MemoryAssociation {
                agent: clean_required(&input.agent, "agent")?,
                project: clean_optional(input.project.clone()),
            }],
            session_id: clean_optional(input.session_id),
            kind: input
                .kind
                .unwrap_or_else(|| "note".to_string())
                .trim()
                .to_lowercase(),
            title,
            content,
            tags: normalize_tags(input.tags.unwrap_or_default()),
            importance: input.importance.unwrap_or(0.5).clamp(0.0, 1.0),
            confidence: input.confidence.unwrap_or(0.7).clamp(0.0, 1.0),
            access_count: 0,
            helpful_count: 0,
            unhelpful_count: 0,
            archived: false,
            created_at: now,
            updated_at: now,
            last_accessed_at: None,
            source: clean_optional(input.source),
        };
        if record.kind.is_empty() {
            record.kind = "note".to_string();
        }

        let encoded = encode_memory(&record)?;
        {
            let mut memories = txn.open_table(MEMORIES)?;
            memories.insert(record.id.as_str(), encoded.as_slice())?;
        }
        {
            let mut hashes = txn.open_table(HASHES)?;
            hashes.insert(hash.as_str(), record.id.as_bytes())?;
        }
        {
            let mut tokens = txn.open_table(TOKENS)?;
            for token in memory_tokens(&record) {
                add_posting(&mut tokens, &token, &record.id)?;
            }
        }
        txn.commit()?;
        self.append_event(
            &record.id,
            "created",
            json!({"agent": record.agent, "kind": record.kind}),
        )?;
        Ok(PutMemoryResult {
            memory: record,
            duplicate: false,
        })
    }

    pub fn get(&self, id: &str) -> Result<Option<MemoryRecord>> {
        let txn = self.db.begin_read()?;
        let memories = txn.open_table(MEMORIES)?;
        match memories.get(id)? {
            Some(value) => Ok(Some(decode_memory(value.value())?)),
            None => Ok(None),
        }
    }

    pub fn list(&self, limit: usize, include_archived: bool) -> Result<Vec<MemoryRecord>> {
        let mut rows = self.scan(include_archived)?;
        rows.sort_by_key(|memory| memory.updated_at);
        rows.reverse();
        rows.truncate(limit);
        Ok(rows)
    }

    pub fn archive(&self, id: &str, archived: bool) -> Result<MemoryRecord> {
        let record = self.update_record(id, |record| {
            record.archived = archived;
        })?;
        self.append_event(
            id,
            if archived { "archived" } else { "unarchived" },
            json!({}),
        )?;
        Ok(record)
    }

    pub fn search(&self, request: SearchRequest) -> Result<Vec<SearchResult>> {
        let limit = request.limit.unwrap_or(20).clamp(1, 200);
        let include_archived = request.include_archived.unwrap_or(false);
        let query = request.query.clone().unwrap_or_default();
        let query_tokens = tokenize(&query);
        let mut candidates = self.candidates(&query_tokens, include_archived)?;
        if !query.is_empty() && candidates.is_empty() {
            candidates = self.scan(include_archived)?;
        }

        let now = Utc::now();
        let mut results = Vec::new();
        for memory in candidates {
            if !matches_filters(&memory, &request) {
                continue;
            }
            let (score, matched) = score_memory(&memory, &query_tokens, &query, now);
            if query_tokens.is_empty() || (!matched.is_empty() && score > 0.08) {
                results.push(SearchResult {
                    memory,
                    score,
                    matched_terms: matched,
                });
            }
        }
        results.sort_by(|a, b| {
            b.score
                .partial_cmp(&a.score)
                .unwrap_or(std::cmp::Ordering::Equal)
                .then_with(|| b.memory.updated_at.cmp(&a.memory.updated_at))
        });
        results.truncate(limit);
        let ids: Vec<String> = results.iter().map(|item| item.memory.id.clone()).collect();
        self.touch_many(&ids)?;
        Ok(results)
    }

    pub fn context(&self, request: ContextRequest) -> Result<ContextPack> {
        let max_items = request.max_items.unwrap_or(8).clamp(1, 50);
        let max_chars = request.max_chars.unwrap_or(8_000).clamp(256, 128_000);
        let results = self.search(SearchRequest {
            query: Some(request.query.clone()),
            agent: request.agent,
            project: request.project,
            kind: None,
            tags: None,
            limit: Some(max_items),
            include_archived: Some(false),
        })?;

        let mut total_chars = 0usize;
        let mut items = Vec::new();
        for result in results {
            let remaining = max_chars.saturating_sub(total_chars);
            if remaining < 64 {
                break;
            }
            let mut content = result.memory.content.clone();
            if content.chars().count() > remaining {
                content = content.chars().take(remaining.saturating_sub(1)).collect();
                content.push('…');
            }
            total_chars += content.chars().count();
            items.push(ContextItem {
                id: result.memory.id,
                title: result.memory.title,
                kind: result.memory.kind,
                agent: result.memory.agent,
                project: result.memory.project,
                score: result.score,
                content,
            });
        }
        Ok(ContextPack {
            query: request.query,
            generated_at: Utc::now(),
            items,
            total_chars,
        })
    }

    pub fn feedback(&self, id: &str, helpful: bool, note: Option<String>) -> Result<MemoryRecord> {
        let record = self.update_record(id, |record| {
            if helpful {
                record.helpful_count = record.helpful_count.saturating_add(1);
                record.confidence = (record.confidence + 0.03).clamp(0.0, 1.0);
            } else {
                record.unhelpful_count = record.unhelpful_count.saturating_add(1);
                record.confidence = (record.confidence - 0.08).clamp(0.0, 1.0);
                if record.unhelpful_count >= 3 && record.unhelpful_count > record.helpful_count * 2
                {
                    record.archived = true;
                }
            }
        })?;
        self.append_event(
            id,
            if helpful {
                "feedback_helpful"
            } else {
                "feedback_unhelpful"
            },
            json!({"note": note}),
        )?;
        Ok(record)
    }

    pub fn stats(&self) -> Result<MemoryStats> {
        let read = self.db.begin_read()?;
        let memories_table = read.open_table(MEMORIES)?;
        let mut memories = 0usize;
        let mut archived = 0usize;
        let mut logical_bytes = 0usize;
        let mut compressed_bytes = 0usize;
        let mut agents = BTreeSet::new();
        let mut projects = BTreeSet::new();
        for row in memories_table.iter()? {
            let (_, value) = row?;
            compressed_bytes += value.value().len();
            let memory = decode_memory(value.value())?;
            memories += 1;
            archived += usize::from(memory.archived);
            logical_bytes += serde_json::to_vec(&memory)?.len();
            agents.insert(memory.agent.clone());
            agents.extend(memory.agents.iter().cloned());
            if let Some(project) = memory.project.clone() {
                projects.insert(project);
            }
            projects.extend(memory.projects.iter().cloned());
        }
        let events = count_rows(&read, EVENTS)?;
        let indexed_terms = count_rows(&read, TOKENS)?;
        Ok(MemoryStats {
            memories,
            archived,
            events,
            indexed_terms,
            logical_bytes,
            compressed_bytes,
            compression_ratio: if logical_bytes == 0 {
                1.0
            } else {
                compressed_bytes as f32 / logical_bytes as f32
            },
            agents: agents.into_iter().collect(),
            projects: projects.into_iter().collect(),
        })
    }

    pub fn optimize(&self) -> Result<OptimizeReport> {
        let started = Instant::now();
        let txn = self.db.begin_write()?;
        let records = {
            let memories = txn.open_table(MEMORIES)?;
            let mut records = Vec::new();
            for row in memories.iter()? {
                let (id, value) = row?;
                let encoded = value.value().to_vec();
                let memory = decode_memory(&encoded)?;
                records.push((id.value().to_string(), encoded, memory));
            }
            records
        };
        let mut compacted = false;
        {
            let mut memories = txn.open_table(MEMORIES)?;
            for (id, current, memory) in &records {
                let optimized = encode_memory(memory)?;
                if &optimized != current {
                    memories.insert(id.as_str(), optimized.as_slice())?;
                    compacted = true;
                }
            }
        }
        {
            let mut tokens = txn.open_table(TOKENS)?;
            let mut keys = Vec::new();
            for row in tokens.iter()? {
                let (key, _) = row?;
                keys.push(key.value().to_string());
            }
            for key in keys {
                tokens.remove(key.as_str())?;
            }
            for (_, _, memory) in &records {
                for token in memory_tokens(memory) {
                    add_posting(&mut tokens, &token, &memory.id)?;
                }
            }
        }
        txn.commit()?;
        let rebuilt_terms = count_rows(&self.db.begin_read()?, TOKENS)?;
        Ok(OptimizeReport {
            rebuilt_terms,
            checked_memories: records.len(),
            compacted,
            duration_ms: started.elapsed().as_millis(),
        })
    }

    pub fn export_jsonl(&self, output: impl AsRef<Path>) -> Result<usize> {
        let mut file = fs::File::create(output.as_ref())?;
        let rows = self.scan(true)?;
        for memory in &rows {
            serde_json::to_writer(&mut file, memory)?;
            file.write_all(b"\n")?;
        }
        Ok(rows.len())
    }

    pub fn import_jsonl(&self, input: impl AsRef<Path>) -> Result<usize> {
        let file = fs::File::open(input.as_ref())?;
        self.import_jsonl_reader(BufReader::new(file))
    }

    pub fn import_jsonl_str(&self, input: &str) -> Result<usize> {
        self.import_jsonl_reader(BufReader::new(input.as_bytes()))
    }

    fn import_jsonl_reader(&self, reader: impl BufRead) -> Result<usize> {
        let mut imported = 0usize;
        for line in reader.lines() {
            let line = line?;
            if line.trim().is_empty() {
                continue;
            }
            let memory: MemoryRecord = serde_json::from_str(&line)?;
            if self.get(&memory.id)?.is_none() {
                self.insert_existing(memory)?;
                imported += 1;
            }
        }
        Ok(imported)
    }

    pub fn events(&self, memory_id: Option<&str>, limit: usize) -> Result<Vec<MemoryEvent>> {
        let read = self.db.begin_read()?;
        let table = read.open_table(EVENTS)?;
        let mut events = Vec::new();
        for row in table.iter()? {
            let (_, value) = row?;
            let event: MemoryEvent = serde_json::from_slice(value.value())?;
            if memory_id.is_none_or(|id| event.memory_id == id) {
                events.push(event);
            }
        }
        events.sort_by_key(|event| event.at);
        events.reverse();
        events.truncate(limit);
        Ok(events)
    }

    fn scan(&self, include_archived: bool) -> Result<Vec<MemoryRecord>> {
        let read = self.db.begin_read()?;
        let table = read.open_table(MEMORIES)?;
        let mut rows = Vec::new();
        for row in table.iter()? {
            let (_, value) = row?;
            let memory = decode_memory(value.value())?;
            if include_archived || !memory.archived {
                rows.push(memory);
            }
        }
        Ok(rows)
    }

    fn candidates(
        &self,
        query_tokens: &[String],
        include_archived: bool,
    ) -> Result<Vec<MemoryRecord>> {
        if query_tokens.is_empty() {
            return self.scan(include_archived);
        }
        let read = self.db.begin_read()?;
        let tokens = read.open_table(TOKENS)?;
        let memories = read.open_table(MEMORIES)?;
        let mut ids = HashSet::new();
        for token in query_tokens {
            if let Some(value) = tokens.get(token.as_str())? {
                let posting: Vec<String> = serde_json::from_slice(value.value())?;
                ids.extend(posting);
            }
        }
        let mut rows = Vec::new();
        for id in ids {
            if let Some(value) = memories.get(id.as_str())? {
                let memory = decode_memory(value.value())?;
                if include_archived || !memory.archived {
                    rows.push(memory);
                }
            }
        }
        Ok(rows)
    }

    fn touch_many(&self, ids: &[String]) -> Result<()> {
        if ids.is_empty() {
            return Ok(());
        }
        let txn = self.db.begin_write()?;
        {
            let mut table = txn.open_table(MEMORIES)?;
            let now = Utc::now();
            for id in ids {
                let existing = {
                    let value = table.get(id.as_str())?;
                    value
                        .map(|value| decode_memory(value.value()))
                        .transpose()?
                };
                if let Some(mut memory) = existing {
                    memory.access_count = memory.access_count.saturating_add(1);
                    memory.last_accessed_at = Some(now);
                    let encoded = encode_memory(&memory)?;
                    table.insert(id.as_str(), encoded.as_slice())?;
                }
            }
        }
        txn.commit()?;
        Ok(())
    }

    fn update_record(
        &self,
        id: &str,
        update: impl FnOnce(&mut MemoryRecord),
    ) -> Result<MemoryRecord> {
        let txn = self.db.begin_write()?;
        let record = {
            let mut table = txn.open_table(MEMORIES)?;
            let mut record = {
                let value = table
                    .get(id)?
                    .ok_or_else(|| anyhow!("memory not found: {id}"))?;
                decode_memory(value.value())?
            };
            update(&mut record);
            record.updated_at = Utc::now();
            let encoded = encode_memory(&record)?;
            table.insert(id, encoded.as_slice())?;
            record
        };
        txn.commit()?;
        Ok(record)
    }

    fn insert_existing(&self, record: MemoryRecord) -> Result<()> {
        let txn = self.db.begin_write()?;
        {
            let mut memories = txn.open_table(MEMORIES)?;
            memories.insert(record.id.as_str(), encode_memory(&record)?.as_slice())?;
        }
        {
            let mut hashes = txn.open_table(HASHES)?;
            hashes.insert(record.hash.as_str(), record.id.as_bytes())?;
        }
        {
            let mut tokens = txn.open_table(TOKENS)?;
            for token in memory_tokens(&record) {
                add_posting(&mut tokens, &token, &record.id)?;
            }
        }
        txn.commit()?;
        self.append_event(&record.id, "imported", json!({}))?;
        Ok(())
    }

    fn append_event(
        &self,
        memory_id: &str,
        action: &str,
        details: serde_json::Value,
    ) -> Result<()> {
        let txn = self.db.begin_write()?;
        insert_event_in_txn(&txn, memory_id, action, details)?;
        txn.commit()?;
        Ok(())
    }
}

fn validate_new_memory(input: &NewMemory) -> Result<()> {
    if input.title.trim().is_empty() {
        bail!("title must not be empty");
    }
    if input.content.trim().is_empty() {
        bail!("content must not be empty");
    }
    if input.agent.trim().is_empty() {
        bail!("agent must not be empty");
    }
    if input.content.len() > 2_000_000 {
        bail!("content is too large for one memory item (max 2 MB)");
    }
    Ok(())
}

fn clean_required(value: &str, field: &str) -> Result<String> {
    let value = value.trim();
    if value.is_empty() {
        bail!("{field} must not be empty");
    }
    Ok(value.to_string())
}

fn clean_optional(value: Option<String>) -> Option<String> {
    value.and_then(|value| {
        let value = value.trim().to_string();
        (!value.is_empty()).then_some(value)
    })
}

fn normalize_tags(tags: Vec<String>) -> Vec<String> {
    tags.into_iter()
        .map(|tag| tag.trim().trim_start_matches('#').to_lowercase())
        .filter(|tag| !tag.is_empty())
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect()
}

fn memory_hash(title: &str, content: &str) -> String {
    let normalized = format!(
        "{}\n{}",
        title
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
            .to_lowercase(),
        content
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
            .to_lowercase()
    );
    blake3::hash(normalized.as_bytes()).to_hex().to_string()
}

pub fn tokenize(text: &str) -> Vec<String> {
    let mut tokens = HashSet::new();
    let mut current = String::new();
    for character in text.chars().flat_map(char::to_lowercase) {
        if character.is_alphanumeric() || character == '_' {
            current.push(character);
        } else {
            if current.len() >= 2 {
                tokens.insert(current.clone());
            }
            current.clear();
        }
    }
    if current.len() >= 2 {
        tokens.insert(current);
    }
    tokens.into_iter().collect()
}

fn memory_tokens(memory: &MemoryRecord) -> Vec<String> {
    let mut tokens = tokenize(&format!(
        "{} {} {} {}",
        memory.title,
        memory.content,
        memory.kind,
        memory.tags.join(" ")
    ));
    tokens.sort();
    tokens.truncate(512);
    tokens
}

fn add_posting(table: &mut redb::Table<'_, &str, &[u8]>, token: &str, id: &str) -> Result<()> {
    let mut posting: Vec<String> = match table.get(token)? {
        Some(value) => serde_json::from_slice(value.value())?,
        None => Vec::new(),
    };
    if !posting.iter().any(|existing| existing == id) {
        posting.push(id.to_string());
        table.insert(token, serde_json::to_vec(&posting)?.as_slice())?;
    }
    Ok(())
}

fn insert_event_in_txn(
    txn: &redb::WriteTransaction,
    memory_id: &str,
    action: &str,
    details: serde_json::Value,
) -> Result<()> {
    let now = Utc::now();
    let event = MemoryEvent {
        event_id: Uuid::new_v4().to_string(),
        memory_id: memory_id.to_string(),
        action: action.to_string(),
        at: now,
        details,
    };
    let key = event_key(now, &event.event_id);
    let mut table = txn.open_table(EVENTS)?;
    table.insert(key.as_str(), serde_json::to_vec(&event)?.as_slice())?;
    Ok(())
}

fn event_key(at: DateTime<Utc>, id: &str) -> String {
    format!("{:020}:{}", at.timestamp_millis(), id)
}

fn count_rows(db: &redb::ReadTransaction, table: TableDefinition<&str, &[u8]>) -> Result<usize> {
    Ok(db.open_table(table)?.len()? as usize)
}

const MEMORY_ENCODING_MAGIC: &[u8; 4] = b"PAM1";
const MEMORY_ENCODING_LZ4: u8 = 1;

fn encode_memory(memory: &MemoryRecord) -> Result<Vec<u8>> {
    let serialized = serde_json::to_vec(memory)?;
    let compressed = compress_prepend_size(&serialized);
    if compressed.len() < serialized.len() {
        Ok(compressed)
    } else {
        Ok(serialized)
    }
}

fn decode_memory(bytes: &[u8]) -> Result<MemoryRecord> {
    if bytes.starts_with(MEMORY_ENCODING_MAGIC) {
        let encoding = bytes
            .get(MEMORY_ENCODING_MAGIC.len())
            .copied()
            .context("missing memory encoding byte")?;
        anyhow::ensure!(
            encoding == MEMORY_ENCODING_LZ4,
            "unsupported memory encoding {encoding}"
        );
        let decompressed = decompress_size_prepended(&bytes[MEMORY_ENCODING_MAGIC.len() + 1..])
            .context("decompressing memory")?;
        return Ok(serde_json::from_slice(&decompressed)?);
    }
    if bytes.first() == Some(&b'{') {
        if let Ok(memory) = serde_json::from_slice(bytes) {
            return Ok(memory);
        }
    }
    let decompressed = decompress_size_prepended(bytes).context("decompressing memory")?;
    Ok(serde_json::from_slice(&decompressed)?)
}

fn matches_filters(memory: &MemoryRecord, request: &SearchRequest) -> bool {
    if let (Some(agent), Some(project)) = (request.agent.as_deref(), request.project.as_deref()) {
        return association_matches(memory, agent, project)
            && matches_remaining_filters(memory, request);
    }
    if request.agent.as_deref().is_some_and(|agent| {
        memory.agent != agent && !memory.agents.iter().any(|known_agent| known_agent == agent)
    }) {
        return false;
    }
    if request.project.as_deref().is_some_and(|project| {
        memory.project.as_deref() != Some(project)
            && !memory
                .projects
                .iter()
                .any(|known_project| known_project == project)
    }) {
        return false;
    }
    matches_remaining_filters(memory, request)
}

fn association_matches(memory: &MemoryRecord, agent: &str, project: &str) -> bool {
    if memory.associations.is_empty() {
        // Legacy rows only stored independent agent/project facets, so preserve their prior recall semantics.
        let agent_known = memory.agent == agent || memory.agents.iter().any(|known| known == agent);
        let project_known = memory.project.as_deref() == Some(project)
            || memory.projects.iter().any(|known| known == project);
        return agent_known && project_known;
    }
    memory.associations.iter().any(|association| {
        association.agent == agent && association.project.as_deref() == Some(project)
    })
}

fn matches_remaining_filters(memory: &MemoryRecord, request: &SearchRequest) -> bool {
    if request
        .kind
        .as_deref()
        .is_some_and(|kind| memory.kind != kind)
    {
        return false;
    }
    if let Some(tags) = &request.tags {
        if !tags
            .iter()
            .all(|tag| memory.tags.iter().any(|memory_tag| memory_tag == tag))
        {
            return false;
        }
    }
    true
}

fn score_memory(
    memory: &MemoryRecord,
    query_tokens: &[String],
    query: &str,
    now: DateTime<Utc>,
) -> (f32, Vec<String>) {
    let haystack = format!(
        "{} {} {} {}",
        memory.kind,
        memory.title,
        memory.content,
        memory.tags.join(" ")
    )
    .to_lowercase();
    let matched: Vec<String> = query_tokens
        .iter()
        .filter(|token| haystack.contains(token.as_str()))
        .cloned()
        .collect();
    let lexical = if query_tokens.is_empty() {
        0.5
    } else {
        let coverage = matched.len() as f32 / query_tokens.len() as f32;
        let phrase_bonus =
            if !query.trim().is_empty() && haystack.contains(&query.trim().to_lowercase()) {
                0.25
            } else {
                0.0
            };
        (coverage + phrase_bonus).min(1.0)
    };
    let age_days = (now - memory.created_at).num_days().max(0) as f32;
    let recency = (-age_days / 45.0).exp();
    let frequency = (1.0 + memory.access_count as f32).ln() / (1.0 + 50.0_f32).ln();
    let feedback = (memory.helpful_count as f32 + 1.0)
        / (memory.helpful_count + memory.unhelpful_count + 2) as f32;
    let title_bonus = if query_tokens
        .iter()
        .any(|token| memory.title.to_lowercase().contains(token))
    {
        0.08
    } else {
        0.0
    };
    let score = (0.44 * lexical
        + 0.18 * memory.importance
        + 0.14 * recency
        + 0.10 * memory.confidence
        + 0.08 * frequency
        + 0.06 * feedback
        + title_bonus)
        .clamp(0.0, 1.0);
    (score, matched)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tokenizer_normalizes_and_deduplicates() {
        let tokens = tokenize("Rust rust, persistent-memory! Agent_1");
        assert!(tokens.contains(&"rust".to_string()));
        assert!(tokens.contains(&"persistent".to_string()));
        assert!(tokens.contains(&"agent_1".to_string()));
    }

    #[test]
    fn exact_content_hash_ignores_case_and_whitespace() {
        assert_eq!(
            memory_hash("A  test", "Hello   world"),
            memory_hash("a test", "hello world")
        );
    }

    fn test_record(content: &str) -> MemoryRecord {
        let now = Utc::now();
        MemoryRecord {
            id: "memory-id".to_string(),
            hash: "hash".to_string(),
            agent: "agent".to_string(),
            project: Some("project".to_string()),
            agents: vec!["agent".to_string()],
            projects: vec!["project".to_string()],
            associations: Vec::new(),
            session_id: None,
            kind: "note".to_string(),
            title: "title".to_string(),
            content: content.to_string(),
            tags: Vec::new(),
            importance: 0.5,
            confidence: 0.8,
            access_count: 0,
            helpful_count: 0,
            unhelpful_count: 0,
            archived: false,
            created_at: now,
            updated_at: now,
            last_accessed_at: None,
            source: Some("test".to_string()),
        }
    }

    #[test]
    fn adaptive_memory_encoding_never_expands_small_records() {
        let memory = test_record("tiny");
        let serialized = serde_json::to_vec(&memory).unwrap();
        let encoded = encode_memory(&memory).unwrap();
        assert!(encoded.len() <= serialized.len());
        let decoded = decode_memory(&encoded).unwrap();
        assert_eq!(decoded.id, memory.id);
        assert_eq!(decoded.content, memory.content);
    }

    #[test]
    fn adaptive_memory_encoding_compresses_repetitive_content() {
        let memory = test_record(&"persistent agent memory repetition ".repeat(160));
        let serialized = serde_json::to_vec(&memory).unwrap();
        let encoded = encode_memory(&memory).unwrap();
        assert!(!encoded.starts_with(MEMORY_ENCODING_MAGIC));
        assert!(encoded.len() < serialized.len() / 2);
        assert_eq!(decode_memory(&encoded).unwrap().content, memory.content);
    }

    #[test]
    fn memory_decoder_accepts_legacy_lz4_rows() {
        let memory = test_record("legacy compressed row");
        let legacy = compress_prepend_size(&serde_json::to_vec(&memory).unwrap());
        let decoded = decode_memory(&legacy).unwrap();
        assert_eq!(decoded.id, memory.id);
        assert_eq!(decoded.content, memory.content);

        let mut wrapped = MEMORY_ENCODING_MAGIC.to_vec();
        wrapped.push(MEMORY_ENCODING_LZ4);
        wrapped.extend_from_slice(&legacy);
        assert_eq!(decode_memory(&wrapped).unwrap().content, memory.content);
    }

    #[test]
    fn optimize_keeps_already_efficient_legacy_compression() {
        let dir = tempfile::tempdir().unwrap();
        let store = MemoryStore::open(dir.path().join("memory.redb")).unwrap();
        let memory = test_record(&"repeated legacy compression content ".repeat(120));
        store.insert_existing(memory.clone()).unwrap();
        let legacy = compress_prepend_size(&serde_json::to_vec(&memory).unwrap());
        {
            let txn = store.db.begin_write().unwrap();
            {
                let mut memories = txn.open_table(MEMORIES).unwrap();
                memories
                    .insert(memory.id.as_str(), legacy.as_slice())
                    .unwrap();
            }
            txn.commit().unwrap();
        }

        let report = store.optimize().unwrap();
        assert!(!report.compacted);
        let read = store.db.begin_read().unwrap();
        let table = read.open_table(MEMORIES).unwrap();
        let stored = table
            .get(memory.id.as_str())
            .unwrap()
            .unwrap()
            .value()
            .to_vec();
        assert_eq!(stored, legacy);
    }

    #[test]
    fn optimize_rewrites_legacy_rows_adaptively_only_once() {
        let dir = tempfile::tempdir().unwrap();
        let store = MemoryStore::open(dir.path().join("memory.redb")).unwrap();
        let mut random = 0x9e3779b9u32;
        let noise: String = (0..65536)
            .map(|_| {
                random ^= random << 13;
                random ^= random >> 17;
                random ^= random << 5;
                (b'a' + (random % 26) as u8) as char
            })
            .collect();
        let memory = test_record(&noise);
        store.insert_existing(memory.clone()).unwrap();
        let serialized = serde_json::to_vec(&memory).unwrap();
        assert_eq!(encode_memory(&memory).unwrap(), serialized);
        let legacy = compress_prepend_size(&serialized);
        {
            let txn = store.db.begin_write().unwrap();
            {
                let mut memories = txn.open_table(MEMORIES).unwrap();
                memories
                    .insert(memory.id.as_str(), legacy.as_slice())
                    .unwrap();
            }
            txn.commit().unwrap();
        }

        let report = store.optimize().unwrap();
        assert!(report.compacted);
        let read = store.db.begin_read().unwrap();
        let table = read.open_table(MEMORIES).unwrap();
        let optimized = table
            .get(memory.id.as_str())
            .unwrap()
            .unwrap()
            .value()
            .to_vec();
        assert_ne!(optimized, legacy);
        assert!(optimized.len() <= serialized.len());
        assert_eq!(decode_memory(&optimized).unwrap().content, memory.content);
        drop(table);
        drop(read);

        let second = store.optimize().unwrap();
        assert!(!second.compacted);
    }
}
