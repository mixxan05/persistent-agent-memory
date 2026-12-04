use anyhow::{Context, Result};
use serde_json::{json, Value};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

const RULE_BEGIN: &str = "<!-- PERSISTENT-AGENT-MEMORY:BEGIN -->";
const RULE_END: &str = "<!-- PERSISTENT-AGENT-MEMORY:END -->";

enum RunningDatabase {
    Id(String),
    LegacyPath(String),
}

#[derive(serde::Serialize)]
pub struct ActivationReport {
    pub binary: PathBuf,
    pub db: PathBuf,
    pub addr: String,
    pub autostart: Option<String>,
    pub started: bool,
    pub already_running: bool,
    pub agent_configs: Vec<PathBuf>,
    pub agent_rules: Vec<PathBuf>,
    pub notes: Vec<String>,
}

pub fn activate(
    addr: &str,
    db: &Path,
    autostart: bool,
    agents: bool,
    start: bool,
) -> Result<ActivationReport> {
    let exe = std::env::current_exe().context("locating current pam executable")?;
    let target = installed_binary_path()?;
    if let Some(parent) = target.parent() {
        fs::create_dir_all(parent)?;
    }
    let binary = if same_path(&exe, &target) {
        exe
    } else if target.exists() && files_equal(&exe, &target) {
        target
    } else {
        fs::copy(&exe, &target).with_context(|| {
            format!(
                "copying portable binary from {} to {}; if the running service is using an older copy, stop it and run activation again",
                exe.display(),
                target.display()
            )
        })?;
        target
    };

    validate_running_database(addr, db)?;

    let mut notes = Vec::new();
    let autostart_entry = if autostart {
        match enable_autostart(&binary, db, addr) {
            Ok(entry) => Some(entry),
            Err(error) => {
                notes.push(format!("autostart was not configured: {error:#}"));
                None
            }
        }
    } else {
        None
    };

    let mut agent_configs = Vec::new();
    let mut agent_rules = Vec::new();
    if agents {
        match register_agents(&binary, db, addr) {
            Ok((configs, rules, registration_notes)) => {
                if let Err(error) = record_managed_configs(&configs) {
                    notes.push(format!("failed to record managed agent configs: {error:#}"));
                }
                agent_configs = configs;
                agent_rules = rules;
                notes.extend(registration_notes);
            }
            Err(error) => notes.push(format!("agent registration incomplete: {error:#}")),
        }
    }

    let mut started = false;
    let mut already_running = false;
    if start {
        if validate_running_database(addr, db)? {
            already_running = true;
        } else {
            spawn_server(&binary, db, addr).context("starting pam server")?;
            for _ in 0..20 {
                std::thread::sleep(std::time::Duration::from_millis(100));
                if server_running_database(addr).is_some() {
                    break;
                }
            }
            if server_running_database(addr).is_none() {
                anyhow::bail!("pam server was spawned but did not become healthy on {addr}");
            }
            started = true;
        }
    }

    Ok(ActivationReport {
        binary,
        db: db.to_path_buf(),
        addr: addr.to_string(),
        autostart: autostart_entry,
        started,
        already_running,
        agent_configs,
        agent_rules,
        notes,
    })
}

pub fn deactivate() -> Result<Vec<String>> {
    let mut changed = Vec::new();
    match disable_autostart() {
        Ok(()) => changed.push("autostart removed".to_string()),
        Err(error) => changed.push(format!("failed to remove autostart: {error:#}")),
    }
    let managed_configs = load_managed_configs().unwrap_or_default();
    let is_managed = |path: &Path| {
        managed_configs
            .iter()
            .any(|managed| same_memory_path(managed, path))
    };
    for path in agent_json_paths()? {
        if !is_managed(&path) {
            continue;
        }
        match remove_json_server(&path) {
            Ok(true) => changed.push(format!("removed MCP registration from {}", path.display())),
            Ok(false) => {}
            Err(error) => changed.push(format!(
                "failed to remove MCP registration from {}: {error:#}",
                path.display()
            )),
        }
    }
    if let Some(path) = codex_config_path()? {
        if is_managed(&path) {
            match remove_toml_server(&path) {
                Ok(true) => {
                    changed.push(format!("removed MCP registration from {}", path.display()))
                }
                Ok(false) => {}
                Err(error) => changed.push(format!(
                    "failed to remove MCP registration from {}: {error:#}",
                    path.display()
                )),
            }
        }
    }
    if let Ok(marker) = managed_configs_path() {
        let _ = fs::remove_file(marker);
    }
    for path in agent_rule_paths()? {
        match remove_rule(&path) {
            Ok(true) => changed.push(format!("removed agent rule from {}", path.display())),
            Ok(false) => {}
            Err(error) => changed.push(format!(
                "failed to remove agent rule from {}: {error:#}",
                path.display()
            )),
        }
    }
    Ok(changed)
}

fn register_agents(
    binary: &Path,
    db: &Path,
    addr: &str,
) -> Result<(Vec<PathBuf>, Vec<PathBuf>, Vec<String>)> {
    let mut configs = Vec::new();
    let mut rules = Vec::new();
    let mut notes = Vec::new();
    for path in agent_json_paths()? {
        match upsert_json_server(&path, binary, db, addr) {
            Ok(()) => configs.push(path),
            Err(error) => notes.push(format!(
                "failed to register MCP in {}: {error:#}",
                path.display()
            )),
        }
    }
    if let Some(path) = codex_config_path()? {
        match upsert_toml_server(&path, binary, db, addr) {
            Ok(()) => configs.push(path),
            Err(error) => notes.push(format!(
                "failed to register MCP in {}: {error:#}",
                path.display()
            )),
        }
    }
    for path in agent_rule_paths()? {
        match upsert_rule(&path) {
            Ok(()) => rules.push(path),
            Err(error) => notes.push(format!(
                "failed to write agent rule {}: {error:#}",
                path.display()
            )),
        }
    }
    Ok((configs, rules, notes))
}

fn installed_binary_path() -> Result<PathBuf> {
    let base = if let Ok(appdata) = std::env::var("APPDATA") {
        PathBuf::from(appdata)
    } else if let Ok(home) = std::env::var("HOME") {
        PathBuf::from(home).join(".local/share")
    } else {
        std::env::current_dir()?
    };
    #[cfg(windows)]
    return Ok(base.join("persistent-agent-memory/bin/pam.exe"));
    #[cfg(not(windows))]
    return Ok(base.join("persistent-agent-memory/bin/pam"));
}

fn managed_configs_path() -> Result<PathBuf> {
    let binary = installed_binary_path()?;
    let install_dir = binary
        .parent()
        .and_then(Path::parent)
        .ok_or_else(|| anyhow::anyhow!("invalid installed binary path"))?;
    Ok(install_dir.join("managed-agent-configs.json"))
}

fn load_managed_configs() -> Result<Vec<PathBuf>> {
    let path = managed_configs_path()?;
    if !path.exists() {
        return Ok(Vec::new());
    }
    let values: Vec<String> = serde_json::from_str(&fs::read_to_string(&path)?)?;
    Ok(values.into_iter().map(PathBuf::from).collect())
}

fn record_managed_configs(paths: &[PathBuf]) -> Result<()> {
    let mut all = load_managed_configs().unwrap_or_default();
    for path in paths {
        if !all.iter().any(|known| same_memory_path(known, path)) {
            all.push(path.clone());
        }
    }
    let values: Vec<String> = all
        .iter()
        .map(|path| path.to_string_lossy().to_string())
        .collect();
    write_parented(
        &managed_configs_path()?,
        serde_json::to_string_pretty(&values)?
            + "
",
    )
}

fn home_dir() -> Result<PathBuf> {
    if let Ok(home) = std::env::var("USERPROFILE") {
        return Ok(PathBuf::from(home));
    }
    if let Ok(home) = std::env::var("HOME") {
        return Ok(PathBuf::from(home));
    }
    anyhow::bail!("neither USERPROFILE nor HOME is set")
}

fn agent_json_paths() -> Result<Vec<PathBuf>> {
    let home = home_dir()?;
    Ok(vec![
        home.join(".cursor/mcp.json"),
        home.join(".claude.json"),
    ])
}

fn codex_config_path() -> Result<Option<PathBuf>> {
    Ok(Some(home_dir()?.join(".codex/config.toml")))
}

fn agent_rule_paths() -> Result<Vec<PathBuf>> {
    let home = home_dir()?;
    Ok(vec![
        home.join(".claude/CLAUDE.md"),
        home.join(".codex/AGENTS.md"),
    ])
}

fn upsert_json_server(path: &Path, binary: &Path, db: &Path, addr: &str) -> Result<()> {
    let mut root = if path.exists() {
        serde_json::from_str(&fs::read_to_string(path)?)
            .with_context(|| format!("parsing existing JSON MCP config {}", path.display()))?
    } else {
        json!({})
    };
    let root_obj = root
        .as_object_mut()
        .ok_or_else(|| anyhow::anyhow!("{} must contain a JSON object", path.display()))?;
    let servers = root_obj
        .entry("mcpServers".to_string())
        .or_insert_with(|| json!({}));
    let servers_obj = servers
        .as_object_mut()
        .ok_or_else(|| anyhow::anyhow!("mcpServers in {} must be an object", path.display()))?;
    if let Some(existing) = servers_obj.get("persistent-agent-memory") {
        if existing
            .as_object()
            .is_some_and(|entry| entry.keys().any(|key| key != "command" && key != "args"))
        {
            anyhow::bail!(
                "existing persistent-agent-memory registration contains custom settings; leaving it unchanged"
            );
        }
    }
    servers_obj.insert(
        "persistent-agent-memory".to_string(),
        json!({"command": binary.to_string_lossy(), "args": ["--db", db.to_string_lossy(), "mcp", "--api-url", format!("http://{addr}")]}),
    );
    write_parented(path, serde_json::to_string_pretty(&root)? + "\n")
}

fn remove_json_server(path: &Path) -> Result<bool> {
    if !path.exists() {
        return Ok(false);
    }
    let mut root: Value = serde_json::from_str(&fs::read_to_string(path)?)?;
    let Some(servers) = root.get_mut("mcpServers").and_then(Value::as_object_mut) else {
        return Ok(false);
    };
    if servers.remove("persistent-agent-memory").is_none() {
        return Ok(false);
    }
    write_parented(path, serde_json::to_string_pretty(&root)? + "\n")?;
    Ok(true)
}

fn upsert_toml_server(path: &Path, binary: &Path, db: &Path, addr: &str) -> Result<()> {
    let existing = if path.exists() {
        fs::read_to_string(path)?
    } else {
        String::new()
    };
    if codex_pam_has_custom_settings(&existing)? {
        anyhow::bail!(
            "existing persistent-agent-memory registration contains custom settings; leaving it unchanged"
        );
    }
    if let Some(updated) = update_toml_server_in_place(&existing, binary, db, addr)? {
        return write_parented(path, updated);
    }
    let without = remove_toml_table(&existing)?;
    let block = format!(
        r#"[mcp_servers.persistent-agent-memory]
command = "{}"
args = ["--db", "{}", "mcp", "--api-url", "{}"]
"#,
        toml_escape(&binary.to_string_lossy()),
        toml_escape(&db.to_string_lossy()),
        toml_escape(&format!("http://{addr}"))
    );
    let mut text = without.trim_end().to_string();
    if !text.is_empty() {
        text.push_str("\n\n");
    }
    text.push_str(&block);
    write_parented(path, text)
}

fn update_toml_server_in_place(
    input: &str,
    binary: &Path,
    db: &Path,
    addr: &str,
) -> Result<Option<String>> {
    let mut document = input
        .parse::<toml_edit::DocumentMut>()
        .context("parsing existing Codex TOML config for updating")?;
    let Some(server) = document
        .get_mut("mcp_servers")
        .and_then(toml_edit::Item::as_table_mut)
        .and_then(|servers| servers.get_mut("persistent-agent-memory"))
        .and_then(toml_edit::Item::as_table_mut)
    else {
        return Ok(None);
    };
    server["command"] = toml_edit::value(binary.to_string_lossy().to_string());
    let mut args = toml_edit::Array::new();
    args.push("--db");
    args.push(db.to_string_lossy().to_string());
    args.push("mcp");
    args.push("--api-url");
    args.push(format!("http://{addr}"));
    server["args"] = toml_edit::value(args);
    Ok(Some(document.to_string()))
}

fn remove_toml_server(path: &Path) -> Result<bool> {
    if !path.exists() {
        return Ok(false);
    }
    let existing = fs::read_to_string(path)?;
    let updated = remove_toml_table(&existing)?;
    if updated == existing {
        return Ok(false);
    }
    write_parented(path, updated)?;
    Ok(true)
}

fn codex_pam_has_custom_settings(input: &str) -> Result<bool> {
    if input.trim().is_empty() {
        return Ok(false);
    }
    let parsed: toml::Value =
        toml::from_str(input).context("parsing existing Codex TOML config")?;
    let Some(server) = parsed
        .get("mcp_servers")
        .and_then(toml::Value::as_table)
        .and_then(|servers| servers.get("persistent-agent-memory"))
    else {
        return Ok(false);
    };
    Ok(server
        .as_table()
        .map(|entry| entry.keys().any(|key| key != "command" && key != "args"))
        .unwrap_or(true))
}

fn remove_toml_table(input: &str) -> Result<String> {
    let mut document = input
        .parse::<toml_edit::DocumentMut>()
        .context("parsing existing Codex TOML config for editing")?;
    let parent_index = document.iter().position(|(key, _)| key == "mcp_servers");
    let mut orphaned_prefix = None;
    {
        let Some(servers) = document
            .get_mut("mcp_servers")
            .and_then(toml_edit::Item::as_table_mut)
        else {
            return Ok(input.to_string());
        };
        let Some(index) = servers
            .iter()
            .position(|(key, _)| key == "persistent-agent-memory")
        else {
            return Ok(input.to_string());
        };
        let removed = servers.remove_entry("persistent-agent-memory");
        if let Some((key, item)) = removed {
            if let Some(prefix) =
                entry_prefix(&key, &item, input).filter(|prefix| prefix.contains('#'))
            {
                if let Some((key, next)) = servers.iter_mut().nth(index) {
                    prepend_entry_prefix(key, next, &prefix, input);
                } else {
                    orphaned_prefix = Some(prefix);
                }
            }
        }
    }
    if orphaned_prefix.is_some() {
        let current_parent_index = document
            .iter()
            .position(|(key, _)| key == "mcp_servers")
            .or(parent_index);
        if let Some(parent_index) = current_parent_index {
            if let Some((key, next)) = document.as_table_mut().iter_mut().nth(parent_index + 1) {
                prepend_entry_prefix(
                    key,
                    next,
                    orphaned_prefix.as_deref().unwrap_or_default(),
                    input,
                );
                orphaned_prefix = None;
            }
        }
    }
    let mut output = document.to_string();
    if let Some(prefix) = orphaned_prefix {
        if !output.ends_with('\n') && !output.is_empty() {
            output.push('\n');
        }
        output.push_str(prefix.trim_start_matches('\n'));
    }
    Ok(output)
}

fn entry_prefix(key: &toml_edit::Key, item: &toml_edit::Item, input: &str) -> Option<String> {
    match item {
        toml_edit::Item::Table(table) => {
            decor_prefix(table.decor(), input).or_else(|| decor_prefix(key.leaf_decor(), input))
        }
        toml_edit::Item::Value(value) => {
            decor_prefix(key.leaf_decor(), input).or_else(|| decor_prefix(value.decor(), input))
        }
        toml_edit::Item::ArrayOfTables(array) => array
            .iter()
            .next()
            .and_then(|table| decor_prefix(table.decor(), input))
            .or_else(|| decor_prefix(key.leaf_decor(), input)),
        toml_edit::Item::None => None,
    }
}

fn prepend_entry_prefix(
    mut key: toml_edit::KeyMut<'_>,
    item: &mut toml_edit::Item,
    prefix: &str,
    input: &str,
) {
    match item {
        toml_edit::Item::Table(table) if !table.is_dotted() => {
            prepend_decor_prefix(table.decor_mut(), prefix, input)
        }
        toml_edit::Item::Table(_) | toml_edit::Item::Value(_) => {
            prepend_decor_prefix(key.leaf_decor_mut(), prefix, input)
        }
        toml_edit::Item::ArrayOfTables(array) => {
            if let Some(table) = array.iter_mut().next() {
                prepend_decor_prefix(table.decor_mut(), prefix, input);
            }
        }
        toml_edit::Item::None => {}
    }
}

fn prepend_decor_prefix(decor: &mut toml_edit::Decor, prefix: &str, input: &str) {
    let existing = decor_prefix(decor, input).unwrap_or_default();
    decor.set_prefix(format!("{prefix}{existing}"));
}

fn decor_prefix(decor: &toml_edit::Decor, input: &str) -> Option<String> {
    let raw = decor.prefix()?;
    raw.as_str().map(str::to_string).or_else(|| {
        raw.span()
            .and_then(|span| input.get(span))
            .map(str::to_string)
    })
}
fn memory_protocol() -> String {
    format!(
        "{RULE_BEGIN}\n# Persistent Agent Memory\n\nUse the `persistent-agent-memory` MCP tools automatically for every non-trivial task:\n\n1. Before planning or editing, call `memory_context` with a short description of the task and use relevant memories.\n2. When work finishes, call `memory_store` for durable decisions, user preferences, environment gotchas, reproducible fixes, unresolved risks, and project conventions.\n3. Do not store secrets, credentials, tokens, or ephemeral task status.\n4. Use `memory_feedback` when a memory proves useful or wrong.\n\nThis memory is local-only, compressed, deduplicated, and shared across coding agents.\n{RULE_END}"
    )
}

fn cursor_rule() -> String {
    format!(
        "---\ndescription: Persistent agent memory protocol\nalwaysApply: true\n---\n\n{}\n",
        memory_protocol()
    )
}

fn upsert_rule(path: &Path) -> Result<()> {
    let dedicated = path.extension().and_then(|ext| ext.to_str()) == Some("mdc");
    let block = if dedicated {
        cursor_rule()
    } else {
        memory_protocol() + "\n"
    };
    if dedicated {
        return write_parented(path, block);
    }
    let existing = if path.exists() {
        fs::read_to_string(path)?
    } else {
        String::new()
    };
    let stripped = remove_marked_block(&existing);
    let mut updated = stripped.trim_end().to_string();
    if !updated.is_empty() {
        updated.push_str("\n\n");
    }
    updated.push_str(&block);
    write_parented(path, updated)
}

fn remove_rule(path: &Path) -> Result<bool> {
    if !path.exists() {
        return Ok(false);
    }
    if path.extension().and_then(|ext| ext.to_str()) == Some("mdc") {
        fs::remove_file(path)?;
        return Ok(true);
    }
    let existing = fs::read_to_string(path)?;
    let updated = remove_marked_block(&existing);
    if updated == existing {
        return Ok(false);
    }
    write_parented(path, updated)?;
    Ok(true)
}

fn remove_marked_block(input: &str) -> String {
    let Some(begin) = input.find(RULE_BEGIN) else {
        return input.to_string();
    };
    let Some(end_start) = input[begin..].find(RULE_END).map(|idx| begin + idx) else {
        return input.to_string();
    };
    let end = end_start + RULE_END.len();
    format!("{}{}", &input[..begin], &input[end..])
}

fn validate_running_database(addr: &str, db: &Path) -> Result<bool> {
    let Some(running) = server_running_database(addr) else {
        return Ok(false);
    };
    let matches = match &running {
        RunningDatabase::Id(id) => {
            crate::read_database_id(db).is_some_and(|local_id| &local_id == id)
        }
        RunningDatabase::LegacyPath(path) => same_memory_path(Path::new(path), db),
    };
    if !matches {
        let description = match &running {
            RunningDatabase::Id(_) => "a different database".to_string(),
            RunningDatabase::LegacyPath(path) => format!("database {path}"),
        };
        anyhow::bail!(
            "PAM is already healthy on {addr} but uses {}, not {}",
            description,
            db.display()
        );
    }
    Ok(true)
}

fn server_running_database(addr: &str) -> Option<RunningDatabase> {
    use std::io::{Read, Write};
    use std::net::ToSocketAddrs;

    let addrs = addr.to_socket_addrs().ok()?;
    for address in addrs {
        let Ok(mut stream) =
            std::net::TcpStream::connect_timeout(&address, std::time::Duration::from_millis(200))
        else {
            continue;
        };
        let _ = stream.set_read_timeout(Some(std::time::Duration::from_millis(500)));
        let _ = stream.set_write_timeout(Some(std::time::Duration::from_millis(200)));
        let request = "GET /api/v1/health HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n"
            .to_string();
        if stream.write_all(request.as_bytes()).is_err() {
            continue;
        }
        let mut response = Vec::new();
        let mut chunk = [0_u8; 1024];
        while response.len() < 8192 {
            match stream.read(&mut chunk) {
                Ok(0) => break,
                Ok(count) => response.extend_from_slice(&chunk[..count]),
                Err(_) => break,
            }
        }
        let text = String::from_utf8_lossy(&response);
        if !(text.starts_with("HTTP/1.1 200") || text.starts_with("HTTP/1.0 200")) {
            continue;
        }
        let separator = "\r\n\r\n";
        if let Some((_, body)) = text.split_once(separator) {
            if let Ok(json) = serde_json::from_str::<Value>(body) {
                if let Some(database_id) = json.get("database_id").and_then(Value::as_str) {
                    return Some(RunningDatabase::Id(database_id.to_string()));
                }
                if let Some(database) = json.get("database").and_then(Value::as_str) {
                    return Some(RunningDatabase::LegacyPath(database.to_string()));
                }
            }
        }
    }
    None
}

fn same_memory_path(left: &Path, right: &Path) -> bool {
    if same_path(left, right) {
        return true;
    }
    let normalize = |path: &Path| {
        let value = path.to_string_lossy().replace("/", "\\");
        #[cfg(windows)]
        return value.to_lowercase();
        #[cfg(not(windows))]
        return value;
    };
    normalize(left) == normalize(right)
}

fn spawn_server(binary: &Path, db: &Path, addr: &str) -> Result<()> {
    let mut command = Command::new(binary);
    command.arg("--db").arg(db);
    command.args(["serve", "--addr", addr]);
    command.stdin(std::process::Stdio::null());
    command.stdout(std::process::Stdio::null());
    command.stderr(std::process::Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x08000000;
        const DETACHED_PROCESS: u32 = 0x00000008;
        command.creation_flags(CREATE_NO_WINDOW | DETACHED_PROCESS);
    }
    command.spawn().context("spawning detached pam server")?;
    Ok(())
}

#[cfg(windows)]
fn enable_autostart(binary: &Path, db: &Path, addr: &str) -> Result<String> {
    let value = format!(
        "\"{}\" --db \"{}\" serve --addr {}",
        binary.display(),
        db.display(),
        addr
    );
    let output = Command::new("reg")
        .args([
            "add",
            r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run",
            "/v",
            "PersistentAgentMemory",
            "/t",
            "REG_SZ",
            "/d",
            &value,
            "/f",
        ])
        .output()
        .context("running reg add for user autostart")?;
    if !output.status.success() {
        anyhow::bail!(
            "reg add failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );
    }
    Ok("HKCU Run/PersistentAgentMemory".to_string())
}

#[cfg(windows)]
fn disable_autostart() -> Result<()> {
    let output = Command::new("reg")
        .args([
            "delete",
            r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run",
            "/v",
            "PersistentAgentMemory",
            "/f",
        ])
        .output()
        .context("running reg delete for user autostart")?;
    if !output.status.success() {
        let text = format!(
            "{}{}",
            String::from_utf8_lossy(&output.stderr),
            String::from_utf8_lossy(&output.stdout)
        );
        if !text.contains("unable to find") && !text.contains("not find") {
            anyhow::bail!("reg delete failed: {text}");
        }
    }
    Ok(())
}

#[cfg(target_os = "macos")]
fn enable_autostart(binary: &Path, db: &Path, addr: &str) -> Result<String> {
    let path = home_dir()?.join("Library/LaunchAgents/ai.pam.memory.plist");
    let plist = format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<plist version="1.0"><dict><key>Label</key><string>ai.pam.memory</string><key>ProgramArguments</key><array><string>{}</string><string>--db</string><string>{}</string><string>serve</string><string>--addr</string><string>{}</string></array><key>RunAtLoad</key><true/><key>KeepAlive</key><true/></dict></plist>
"#,
        xml_escape(&binary.to_string_lossy()),
        xml_escape(&db.to_string_lossy()),
        xml_escape(addr)
    );
    write_parented(&path, plist)?;
    Ok(path.display().to_string())
}

#[cfg(target_os = "macos")]
fn disable_autostart() -> Result<()> {
    let path = home_dir()?.join("Library/LaunchAgents/ai.pam.memory.plist");
    if path.exists() {
        fs::remove_file(path)?;
    }
    Ok(())
}

#[cfg(all(unix, not(target_os = "macos")))]
fn xdg_autostart_path() -> Result<PathBuf> {
    let base = std::env::var("XDG_CONFIG_HOME")
        .ok()
        .filter(|value| !value.trim().is_empty())
        .map(PathBuf::from)
        .unwrap_or(home_dir()?.join(".config"));
    Ok(base.join("autostart/persistent-agent-memory.desktop"))
}

#[cfg(all(unix, not(target_os = "macos")))]
fn enable_autostart(binary: &Path, db: &Path, addr: &str) -> Result<String> {
    let path = xdg_autostart_path()?;
    let desktop = format!(
        "[Desktop Entry]\nType=Application\nName=Persistent Agent Memory\nExec=\"{}\" --db \"{}\" serve --addr {}\nX-GNOME-Autostart-enabled=true\n",
        binary.display(),
        db.display(),
        addr
    );
    write_parented(&path, desktop)?;
    Ok(path.display().to_string())
}

#[cfg(all(unix, not(target_os = "macos")))]
fn disable_autostart() -> Result<()> {
    let path = xdg_autostart_path()?;
    if path.exists() {
        fs::remove_file(path)?;
    }
    Ok(())
}

fn files_equal(left: &Path, right: &Path) -> bool {
    match (fs::read(left), fs::read(right)) {
        (Ok(left), Ok(right)) => left == right,
        _ => false,
    }
}

fn write_parented(path: &Path, content: String) -> Result<()> {
    let resolved = if fs::symlink_metadata(path)
        .map(|metadata| metadata.file_type().is_symlink())
        .unwrap_or(false)
    {
        fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
    } else {
        path.to_path_buf()
    };
    let path = resolved.as_path();
    if path.is_dir() {
        anyhow::bail!(
            "refusing to replace directory {} with a file",
            path.display()
        );
    }
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let temp = sibling_path(path, "tmp");
    let backup = sibling_path(path, "backup");
    fs::write(&temp, content).with_context(|| format!("writing temporary {}", temp.display()))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&temp, fs::Permissions::from_mode(0o600))
            .with_context(|| format!("securing temporary {}", temp.display()))?;
    }
    let had_existing = path.exists();
    if had_existing {
        fs::rename(path, &backup)
            .with_context(|| format!("backing up {} before replacement", path.display()))?;
    }
    if let Err(error) = fs::rename(&temp, path) {
        if had_existing {
            let _ = fs::rename(&backup, path);
        }
        let _ = fs::remove_file(&temp);
        return Err(error).with_context(|| format!("replacing {}", path.display()));
    }
    if had_existing {
        let _ = fs::remove_file(&backup);
    }
    Ok(())
}

fn sibling_path(path: &Path, label: &str) -> PathBuf {
    let mut name = path
        .file_name()
        .unwrap_or_else(|| std::ffi::OsStr::new("pam-config"))
        .to_os_string();
    name.push(format!(".{label}.{}", uuid::Uuid::new_v4()));
    path.with_file_name(name)
}

fn same_path(left: &Path, right: &Path) -> bool {
    left.canonicalize().ok() == right.canonicalize().ok()
}

fn toml_escape(value: &str) -> String {
    value.replace('\\', "\\\\").replace('"', "\\\"")
}

#[cfg(target_os = "macos")]
fn xml_escape(value: &str) -> String {
    value
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

#[cfg(test)]
mod tests {
    use super::{
        remove_marked_block, remove_toml_table, update_toml_server_in_place, RULE_BEGIN, RULE_END,
    };

    #[test]
    fn toml_table_removal_preserves_other_tables() {
        let input = "model = \"x\"\n\n[mcp_servers.persistent-agent-memory]\ncommand = \"pam\"\n\n[mcp_servers.other]\ncommand = \"other\"\n";
        let out = remove_toml_table(input).unwrap();
        assert!(!out.contains("persistent-agent-memory"));
        assert!(out.contains("[mcp_servers.other]"));
        assert!(out.contains("model = \"x\""));
    }

    #[test]
    fn toml_table_removal_keeps_commented_following_table() {
        let input = "[mcp_servers.persistent-agent-memory]
command = \"pam\"
# owner comment
[mcp_servers.other] # inline comment
command = \"other\"
";
        let out = remove_toml_table(input).unwrap();
        assert!(out.contains("# owner comment"));
        assert!(out.contains("[mcp_servers.other] # inline comment"));
        assert!(out.contains("command = \"other\""));
    }

    #[test]
    fn toml_table_removal_ignores_table_headers_inside_strings() {
        let input = r#"instructions = """
example:
[mcp_servers.persistent-agent-memory]
command = "documentation only"
"""
model = "x"
"#;
        let out = remove_toml_table(input).unwrap();
        assert!(out.contains("documentation only"));
        assert!(out.contains("\"\"\""));
        assert!(out.contains("model = \"x\""));
    }

    #[test]
    fn toml_table_removal_preserves_comments_before_the_entry() {
        let input = r#"model = "x"

# user note
# owner setting
[mcp_servers.persistent-agent-memory]
command = "pam"

[mcp_servers.other]
command = "other"
"#;
        let out = remove_toml_table(input).unwrap();
        assert!(out.contains("# user note"));
        assert!(out.contains("# owner setting"));
        assert!(out.contains("[mcp_servers.other]"));
    }

    #[test]
    fn toml_update_keeps_existing_entry_and_comments_in_place() {
        let input = r#"# user note
[mcp_servers.persistent-agent-memory]
command = "old"
args = ["mcp"]

[mcp_servers.other]
command = "other"
"#;
        let out = update_toml_server_in_place(
            input,
            std::path::Path::new("pam"),
            std::path::Path::new("memory.redb"),
            "127.0.0.1:4789",
        )
        .unwrap()
        .unwrap();
        let note = out.find("# user note").unwrap();
        let pam = out.find("[mcp_servers.persistent-agent-memory]").unwrap();
        let other = out.find("[mcp_servers.other]").unwrap();
        assert!(note < pam && pam < other);
        assert!(out.contains("--api-url"));
    }

    #[test]
    fn toml_table_removal_preserves_comments_before_inline_entries() {
        let input = r#"model = "x"

# user note
[mcp_servers.persistent-agent-memory]
command = "pam"

[mcp_servers]
other = { command = "other" }
"#;
        let out = remove_toml_table(input).unwrap();
        assert!(out.contains("# user note"));
        assert!(out.contains(r#"other = { command = "other" }"#));
        toml::from_str::<toml::Value>(&out).unwrap();
    }

    #[test]
    fn marked_rule_removal_preserves_surrounding_text() {
        let input = format!("before\n\n{RULE_BEGIN}\nmanaged\n{RULE_END}\n\nafter\n");
        let out = remove_marked_block(&input);
        assert!(out.contains("before"));
        assert!(out.contains("after"));
        assert!(!out.contains("managed"));
    }
}
