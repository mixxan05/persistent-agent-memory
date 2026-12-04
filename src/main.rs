use anyhow::{Context, Result};
use clap::{Parser, Subcommand};
use persistent_agent_memory::api;
use persistent_agent_memory::bootstrap;
use persistent_agent_memory::types::{ContextRequest, NewMemory, SearchRequest};
use persistent_agent_memory::MemoryStore;
use std::io::Read;
use std::path::PathBuf;
use std::sync::Arc;
use tracing_subscriber::EnvFilter;

#[derive(Parser)]
#[command(name = "pam")]
#[command(about = "Persistent, efficient, agent-agnostic memory for AI coding agents")]
#[command(version)]
struct Cli {
    /// Database file. Defaults to PAM_DB or the per-user data directory.
    #[arg(long, global = true)]
    db: Option<PathBuf>,

    #[command(subcommand)]
    command: Commands,
}

#[derive(Subcommand)]
enum Commands {
    /// Run the local API server and web UI.
    Serve {
        #[arg(long, default_value = "127.0.0.1:4789")]
        addr: String,
    },
    /// Add one memory explicitly.
    Add {
        #[arg(long)]
        title: String,
        #[arg(long)]
        content: Option<String>,
        #[arg(long)]
        content_file: Option<PathBuf>,
        #[arg(long, default_value = "manual")]
        agent: String,
        #[arg(long)]
        project: Option<String>,
        #[arg(long)]
        session_id: Option<String>,
        #[arg(long, default_value = "note")]
        kind: String,
        #[arg(long, value_delimiter = ',')]
        tags: Vec<String>,
        #[arg(long)]
        importance: Option<f32>,
        #[arg(long)]
        confidence: Option<f32>,
    },
    /// Run a Model Context Protocol server on stdio for agent-native integration.
    Mcp {
        /// Proxy through a running PAM HTTP service instead of opening the database directly.
        #[arg(long)]
        api_url: Option<String>,
    },
    /// Activate the portable always-on local memory service and register supported agents.
    #[command(alias = "install")]
    Activate {
        #[arg(long, default_value = "127.0.0.1:4789")]
        addr: String,
        #[arg(long)]
        no_autostart: bool,
        #[arg(long)]
        no_agents: bool,
        #[arg(long)]
        no_start: bool,
    },
    /// Remove PAM autostart and managed agent registrations.
    #[command(alias = "uninstall")]
    Deactivate,
    /// Capture stdin as a memory; designed for agent hooks and wrappers.
    Capture {
        #[arg(long)]
        agent: String,
        #[arg(long)]
        title: Option<String>,
        #[arg(long)]
        project: Option<String>,
        #[arg(long)]
        session_id: Option<String>,
        #[arg(long, default_value = "transcript")]
        kind: String,
        #[arg(long, value_delimiter = ',')]
        tags: Vec<String>,
        #[arg(long)]
        source: Option<String>,
    },
    /// Search memories.
    Search {
        query: String,
        #[arg(long)]
        agent: Option<String>,
        #[arg(long)]
        project: Option<String>,
        #[arg(long, default_value_t = 10)]
        limit: usize,
        #[arg(long)]
        json: bool,
    },
    /// Build a compact context pack for an agent prompt.
    Context {
        query: String,
        #[arg(long)]
        agent: Option<String>,
        #[arg(long)]
        project: Option<String>,
        #[arg(long, default_value_t = 8)]
        max_items: usize,
        #[arg(long, default_value_t = 8000)]
        max_chars: usize,
    },
    /// Show one memory by id.
    Get { id: String },
    /// Reinforce or weaken one memory; repeated negative feedback archives it.
    Feedback {
        id: String,
        #[arg(long)]
        helpful: bool,
        #[arg(long)]
        note: Option<String>,
    },
    /// Archive a memory without deleting its history.
    Archive { id: String },
    /// Export all memories as JSON Lines.
    Export {
        #[arg(long, default_value = "memory-export.jsonl")]
        output: PathBuf,
    },
    /// Import memories exported as JSON Lines.
    Import { input: PathBuf },
    /// Show storage, compression, and usage statistics.
    Stats,
    /// Rebuild the search index and validate stored memories.
    Optimize,
    /// Show the append-only audit log.
    Events {
        #[arg(long)]
        memory_id: Option<String>,
        #[arg(long, default_value_t = 50)]
        limit: usize,
    },
}

#[tokio::main]
async fn main() -> Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(EnvFilter::try_from_default_env().unwrap_or_else(|_| "info".into()))
        .init();
    let cli = Cli::parse();
    if let Commands::Mcp { api_url } = &cli.command {
        let api_url = api_url
            .clone()
            .or_else(|| std::env::var("PAM_API_URL").ok())
            .filter(|url| !url.trim().is_empty());
        if let Some(api_url) = api_url {
            return persistent_agent_memory::mcp::run_stdio_api(&api_url);
        }
    }
    let db_path = absolutize(cli.db.clone().unwrap_or_else(default_db_path))?;
    if matches!(
        &cli.command,
        Commands::Activate { .. } | Commands::Deactivate
    ) {
        match cli.command {
            Commands::Activate {
                addr,
                no_autostart,
                no_agents,
                no_start,
            } => print_json(&bootstrap::activate(
                &addr,
                &db_path,
                !no_autostart,
                !no_agents,
                !no_start,
            )?)?,
            Commands::Deactivate => print_json(&bootstrap::deactivate()?)?,
            _ => unreachable!(),
        }
        return Ok(());
    }
    let store = MemoryStore::open(&db_path)?;

    match cli.command {
        Commands::Serve { addr } => {
            let auth_token = std::env::var("PAM_API_TOKEN")
                .ok()
                .map(|token| token.trim().to_string())
                .filter(|token| !token.is_empty());
            if !is_loopback_addr(&addr) {
                if auth_token.is_none() {
                    anyhow::bail!(
                        "refusing to expose PAM beyond loopback without PAM_API_TOKEN; set a token or bind to 127.0.0.1"
                    );
                }
                let insecure_http_allowed = std::env::var("PAM_ALLOW_INSECURE_HTTP")
                    .ok()
                    .is_some_and(|value| matches!(value.as_str(), "1" | "true" | "yes"));
                if !insecure_http_allowed {
                    anyhow::bail!(
                        "refusing plain-HTTP network exposure; put PAM behind a TLS reverse proxy or explicitly set PAM_ALLOW_INSECURE_HTTP=1"
                    );
                }
                tracing::warn!(
                    "plain-HTTP network exposure explicitly enabled; prefer a TLS reverse proxy"
                );
            }
            if let Some(token) = auth_token.as_deref() {
                validate_auth_token(token)?;
            }
            let database_id = persistent_agent_memory::ensure_database_id(&db_path)?;
            let shared = Arc::new(api::ApiState::new(store, auth_token, database_id));
            let optimizer = Arc::clone(&shared);
            tokio::spawn(async move {
                loop {
                    tokio::time::sleep(std::time::Duration::from_secs(3600)).await;
                    if let Err(error) = optimizer.store().optimize() {
                        tracing::warn!(%error, "automatic memory optimization failed");
                    }
                }
            });
            let listener = tokio::net::TcpListener::bind(&addr).await?;
            tracing::info!(%addr, db = %db_path.display(), "persistent agent memory listening");
            println!("PAM UI: http://{addr}");
            axum::serve(listener, api::router(shared)).await?;
        }
        Commands::Add {
            title,
            content,
            content_file,
            agent,
            project,
            session_id,
            kind,
            tags,
            importance,
            confidence,
        } => {
            let content = match (content, content_file) {
                (Some(content), None) => content,
                (None, Some(path)) => std::fs::read_to_string(&path)
                    .with_context(|| format!("reading {}", path.display()))?,
                (None, None) => read_stdin()?,
                (Some(_), Some(_)) => {
                    anyhow::bail!("use either --content or --content-file, not both")
                }
            };
            let result = store.put(NewMemory {
                agent,
                project,
                session_id,
                kind: Some(kind),
                title,
                content,
                tags: Some(tags),
                importance,
                confidence,
                source: Some("cli".to_string()),
            })?;
            print_json(&result)?;
        }
        Commands::Mcp { .. } => {
            persistent_agent_memory::mcp::run_stdio(store)?;
        }
        Commands::Capture {
            agent,
            title,
            project,
            session_id,
            kind,
            tags,
            source,
        } => {
            let content = read_stdin()?;
            let first_line = content.lines().next().unwrap_or("captured memory").trim();
            let generated_title = if first_line.is_empty() {
                "captured memory".to_string()
            } else {
                first_line.chars().take(90).collect()
            };
            let result = store.put(NewMemory {
                agent,
                project,
                session_id,
                kind: Some(kind),
                title: title.unwrap_or(generated_title),
                content,
                tags: Some(tags),
                importance: Some(0.45),
                confidence: Some(0.65),
                source,
            })?;
            print_json(&result)?;
        }
        Commands::Search {
            query,
            agent,
            project,
            limit,
            json,
        } => {
            let results = store.search(SearchRequest {
                query: Some(query.clone()),
                agent,
                project,
                kind: None,
                tags: None,
                limit: Some(limit),
                include_archived: Some(false),
            })?;
            if json {
                print_json(&results)?;
            } else {
                for result in results {
                    println!(
                        "{:.2}  {}  {} [{}]\n    {}",
                        result.score,
                        result.memory.id,
                        result.memory.title,
                        result.memory.kind,
                        result.memory.content.lines().next().unwrap_or_default()
                    );
                }
            }
        }
        Commands::Context {
            query,
            agent,
            project,
            max_items,
            max_chars,
        } => {
            let pack = store.context(ContextRequest {
                query,
                agent,
                project,
                max_items: Some(max_items),
                max_chars: Some(max_chars),
            })?;
            print_json(&pack)?;
        }
        Commands::Get { id } => {
            let memory = store
                .get(&id)?
                .ok_or_else(|| anyhow::anyhow!("memory not found: {id}"))?;
            print_json(&memory)?;
        }
        Commands::Feedback { id, helpful, note } => {
            print_json(&store.feedback(&id, helpful, note)?)?;
        }
        Commands::Archive { id } => {
            print_json(&store.archive(&id, true)?)?;
        }
        Commands::Export { output } => {
            let count = store.export_jsonl(&output)?;
            println!("exported {count} memories to {}", output.display());
        }
        Commands::Import { input } => {
            let count = store.import_jsonl(&input)?;
            println!("imported {count} memories from {}", input.display());
        }
        Commands::Stats => print_json(&store.stats()?)?,
        Commands::Optimize => print_json(&store.optimize()?)?,
        Commands::Events { memory_id, limit } => {
            print_json(&store.events(memory_id.as_deref(), limit)?)?
        }
        Commands::Activate { .. } | Commands::Deactivate => unreachable!(),
    }
    Ok(())
}

fn validate_auth_token(token: &str) -> Result<()> {
    if !token.is_ascii() {
        anyhow::bail!("PAM_API_TOKEN must contain only ASCII characters because HTTP bearer headers cannot reliably carry Unicode");
    }
    Ok(())
}

fn is_loopback_addr(addr: &str) -> bool {
    use std::net::ToSocketAddrs;

    let Ok(addresses) = addr.to_socket_addrs() else {
        return false;
    };
    let mut resolved_any = false;
    for address in addresses {
        resolved_any = true;
        if !address.ip().is_loopback() {
            return false;
        }
    }
    resolved_any
}

fn absolutize(path: PathBuf) -> Result<PathBuf> {
    if path.is_absolute() {
        Ok(path)
    } else {
        Ok(std::env::current_dir()?.join(path))
    }
}

fn read_stdin() -> Result<String> {
    let mut input = String::new();
    std::io::stdin().read_to_string(&mut input)?;
    Ok(input)
}

fn print_json<T: serde::Serialize>(value: &T) -> Result<()> {
    println!("{}", serde_json::to_string_pretty(value)?);
    Ok(())
}

fn default_db_path() -> PathBuf {
    if let Ok(path) = std::env::var("PAM_DB") {
        return PathBuf::from(path);
    }
    if let Ok(appdata) = std::env::var("APPDATA") {
        return PathBuf::from(appdata)
            .join("persistent-agent-memory")
            .join("memory.redb");
    }
    if let Ok(home) = std::env::var("HOME") {
        return PathBuf::from(home).join(".local/share/persistent-agent-memory/memory.redb");
    }
    PathBuf::from("memory.redb")
}

#[cfg(test)]
mod tests {
    use super::{is_loopback_addr, validate_auth_token};

    #[test]
    fn loopback_detection_uses_resolved_addresses() {
        assert!(is_loopback_addr("127.0.0.1:4789"));
        assert!(is_loopback_addr("[::1]:4789"));
        assert!(!is_loopback_addr("0.0.0.0:4789"));
        assert!(!is_loopback_addr("127.0.0.1"));
    }

    #[test]
    fn rejects_unicode_api_tokens() {
        assert!(validate_auth_token("ascii-token").is_ok());
        let token = format!("b{}ro-token", char::from_u32(0xfc).unwrap());
        assert!(validate_auth_token(&token).is_err());
    }
}
