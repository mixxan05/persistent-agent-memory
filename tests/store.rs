use persistent_agent_memory::types::{ContextRequest, NewMemory, SearchRequest};

use persistent_agent_memory::MemoryStore;

fn input(agent: &str, title: &str, content: &str) -> NewMemory {
    NewMemory {
        agent: agent.to_string(),

        project: Some("demo".to_string()),

        session_id: Some("session".to_string()),

        kind: Some("fact".to_string()),

        title: title.to_string(),

        content: content.to_string(),

        tags: Some(vec!["rust".to_string(), "memory".to_string()]),

        importance: Some(0.8),

        confidence: Some(0.9),

        source: Some("test".to_string()),
    }
}

#[test]

fn stores_deduplicates_searches_and_builds_context() {
    let dir = tempfile::tempdir().unwrap();

    let store = MemoryStore::open(dir.path().join("memory.redb")).unwrap();

    let first = store
        .put(input(
            "claude",
            "Rust linker",
            "Use the GNU linker on this Windows machine.",
        ))
        .unwrap();

    assert!(!first.duplicate);

    let duplicate = store
        .put(input(
            "cursor",
            "Rust linker",
            "Use the GNU linker on this Windows machine.",
        ))
        .unwrap();

    assert!(duplicate.duplicate);

    assert_eq!(first.memory.id, duplicate.memory.id);

    let results = store
        .search(SearchRequest {
            query: Some("windows linker".to_string()),

            agent: None,

            project: Some("demo".to_string()),

            kind: None,

            tags: None,

            limit: Some(5),

            include_archived: Some(false),
        })
        .unwrap();

    assert_eq!(results.len(), 1);

    assert!(results[0].score > 0.3);

    let pack = store
        .context(ContextRequest {
            query: "windows linker".to_string(),

            agent: None,

            project: Some("demo".to_string()),

            max_items: Some(3),

            max_chars: Some(500),
        })
        .unwrap();

    assert_eq!(pack.items.len(), 1);

    assert!(pack.items[0].content.contains("GNU linker"));
}

#[test]

fn feedback_export_import_and_optimize_preserve_memories() {
    let dir = tempfile::tempdir().unwrap();

    let db = dir.path().join("memory.redb");

    let export = dir.path().join("export.jsonl");

    let store = MemoryStore::open(&db).unwrap();

    let created = store
        .put(input(
            "codex",
            "Prefer German",
            "Michael wants answers in German.",
        ))
        .unwrap();

    let reinforced = store.feedback(&created.memory.id, true, None).unwrap();

    assert_eq!(reinforced.helpful_count, 1);

    assert!(reinforced.confidence > created.memory.confidence);

    assert_eq!(store.export_jsonl(&export).unwrap(), 1);

    let imported_db = dir.path().join("imported.redb");

    let imported_store = MemoryStore::open(&imported_db).unwrap();

    assert_eq!(imported_store.import_jsonl(&export).unwrap(), 1);

    let imported = imported_store.get(&created.memory.id).unwrap().unwrap();

    assert_eq!(imported.title, "Prefer German");

    let report = imported_store.optimize().unwrap();

    assert_eq!(report.checked_memories, 1);

    assert!(report.rebuilt_terms > 0);

    let events = imported_store.events(Some(&created.memory.id), 10).unwrap();

    assert!(events.iter().any(|event| event.action == "imported"));
}

#[test]

fn negative_feedback_can_archive_without_deleting() {
    let dir = tempfile::tempdir().unwrap();

    let store = MemoryStore::open(dir.path().join("memory.redb")).unwrap();

    let created = store
        .put(input("agent", "Bad memory", "Outdated fact."))
        .unwrap();

    for _ in 0..3 {
        store.feedback(&created.memory.id, false, None).unwrap();
    }

    let archived = store.get(&created.memory.id).unwrap().unwrap();

    assert!(archived.archived);

    assert!(store
        .search(SearchRequest {
            query: Some("outdated".to_string()),

            agent: None,

            project: None,

            kind: None,

            tags: None,

            limit: Some(5),

            include_archived: Some(false),
        })
        .unwrap()
        .is_empty());
}

#[test]

fn context_truncates_multibyte_text_without_panicking() {
    let dir = tempfile::tempdir().unwrap();

    let store = MemoryStore::open(dir.path().join("memory.redb")).unwrap();

    store
        .put(input("agent", "Unicode", &"\u{e4}".repeat(500)))
        .unwrap();

    let pack = store
        .context(ContextRequest {
            query: "\u{e4}".to_string(),

            agent: None,

            project: Some("demo".to_string()),

            max_items: Some(1),

            max_chars: Some(256),
        })
        .unwrap();

    assert_eq!(pack.items.len(), 1);

    assert!(pack.items[0].content.chars().count() <= 256);

    assert!(pack.items[0].content.ends_with('\u{2026}'));
}

#[test]
fn search_without_lexical_match_returns_no_irrelevant_memories() {
    let dir = tempfile::tempdir().unwrap();
    let store = MemoryStore::open(dir.path().join("memory.redb")).unwrap();
    store
        .put(input("agent", "Rust linker", "Use the GNU linker."))
        .unwrap();
    let results = store
        .search(SearchRequest {
            query: Some("completely unrelated quantum topic".to_string()),
            agent: None,
            project: None,
            kind: None,
            tags: None,
            limit: Some(5),
            include_archived: Some(false),
        })
        .unwrap();
    assert!(results.is_empty());
}

#[test]
fn duplicate_memory_learns_additional_project_and_agent_associations() {
    let dir = tempfile::tempdir().unwrap();
    let store = MemoryStore::open(dir.path().join("memory.redb")).unwrap();
    store
        .put(input(
            "claude",
            "Shared fact",
            "Use the local memory server.",
        ))
        .unwrap();
    let mut second = input("cursor", "Shared fact", "Use the local memory server.");
    second.project = Some("other-project".to_string());
    let duplicate = store.put(second).unwrap();
    assert!(duplicate.duplicate);
    assert!(duplicate
        .memory
        .agents
        .iter()
        .any(|agent| agent == "cursor"));
    assert!(duplicate
        .memory
        .projects
        .iter()
        .any(|project| project == "other-project"));

    let results = store
        .search(SearchRequest {
            query: Some("memory server".to_string()),
            agent: Some("cursor".to_string()),
            project: Some("other-project".to_string()),
            kind: None,
            tags: None,
            limit: Some(5),
            include_archived: Some(false),
        })
        .unwrap();
    assert_eq!(results.len(), 1);
}

#[test]
fn search_matches_memory_kind() {
    let dir = tempfile::tempdir().unwrap();
    let store = MemoryStore::open(dir.path().join("memory.redb")).unwrap();
    store
        .put(NewMemory {
            agent: "tester".into(),
            project: None,
            session_id: None,
            kind: Some("decision".into()),
            title: "Speicherformat".into(),
            content: "Redb bleibt eingebettet.".into(),
            tags: None,
            importance: None,
            confidence: None,
            source: None,
        })
        .unwrap();
    let results = store
        .search(SearchRequest {
            query: Some("decision".into()),
            agent: None,
            project: None,
            kind: None,
            tags: None,
            limit: Some(10),
            include_archived: Some(false),
        })
        .unwrap();
    assert_eq!(results.len(), 1);
}

#[test]
fn paired_agent_project_filters_do_not_cross_associations() {
    let dir = tempfile::tempdir().unwrap();
    let store = MemoryStore::open(dir.path().join("memory.redb")).unwrap();
    let mut first = input("agent-one", "Shared", "shared exact memory");
    first.project = Some("project-alpha".into());
    store.put(first).unwrap();
    let mut duplicate = input("agent-two", "Shared", "shared exact memory");
    duplicate.project = Some("project-beta".into());
    assert!(store.put(duplicate).unwrap().duplicate);

    let search = |agent: &str, project: &str| {
        store
            .search(SearchRequest {
                query: Some("shared".into()),
                agent: Some(agent.into()),
                project: Some(project.into()),
                kind: None,
                tags: None,
                limit: Some(10),
                include_archived: Some(false),
            })
            .unwrap()
            .len()
    };
    assert_eq!(search("agent-one", "project-alpha"), 1);
    assert_eq!(search("agent-two", "project-beta"), 1);
    assert_eq!(search("agent-one", "project-beta"), 0);
    assert_eq!(search("agent-two", "project-alpha"), 0);
}

#[test]
fn legacy_records_keep_duplicate_agent_project_recall() {
    let dir = tempfile::tempdir().unwrap();
    let store = MemoryStore::open(dir.path().join("memory.redb")).unwrap();
    let mut first = input("agent-one", "Legacy", "legacy shared memory");
    first.project = Some("project-alpha".into());
    store.put(first).unwrap();
    let mut duplicate = input("agent-two", "Legacy", "legacy shared memory");
    duplicate.project = Some("project-beta".into());
    store.put(duplicate).unwrap();

    let export_path = dir.path().join("export.jsonl");
    store.export_jsonl(&export_path).unwrap();
    let exported = std::fs::read_to_string(export_path).unwrap();
    let mut legacy: serde_json::Value =
        serde_json::from_str(exported.lines().next().unwrap()).unwrap();
    legacy.as_object_mut().unwrap().remove("associations");

    let legacy_store = MemoryStore::open(dir.path().join("legacy.redb")).unwrap();
    legacy_store
        .import_jsonl_str(&serde_json::to_string(&legacy).unwrap())
        .unwrap();
    let mut third = input("agent-three", "Legacy", "legacy shared memory");
    third.project = Some("project-gamma".into());
    assert!(legacy_store.put(third).unwrap().duplicate);

    let count = |agent: &str, project: &str| {
        legacy_store
            .search(SearchRequest {
                query: Some("legacy".into()),
                agent: Some(agent.into()),
                project: Some(project.into()),
                kind: None,
                tags: None,
                limit: Some(10),
                include_archived: Some(false),
            })
            .unwrap()
            .len()
    };
    assert_eq!(count("agent-one", "project-alpha"), 1);
    assert_eq!(count("agent-two", "project-beta"), 1);
    assert_eq!(count("agent-three", "project-gamma"), 1);
}
