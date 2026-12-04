use anyhow::Result;
use serde_json::{json, Value};
use std::io::{BufRead, Write};

use crate::store::MemoryStore;
use crate::types::{ContextRequest, FeedbackRequest, NewMemory, SearchRequest};

pub fn run_stdio(store: MemoryStore) -> Result<()> {
    let stdin = std::io::stdin();
    let mut stdout = std::io::stdout().lock();
    for line in stdin.lock().lines() {
        let line = line?;
        if line.trim().is_empty() {
            continue;
        }
        let message: Value = match serde_json::from_str(&line) {
            Ok(message) => message,
            Err(error) => {
                write_response(
                    &mut stdout,
                    json!({
                        "jsonrpc": "2.0",
                        "id": null,
                        "error": {"code": -32700, "message": error.to_string()}
                    }),
                )?;
                continue;
            }
        };
        if message.get("id").is_none() {
            continue;
        }
        let response = handle_message(&store, message);
        write_response(&mut stdout, response)?;
    }
    Ok(())
}

pub fn run_stdio_api(base_url: &str) -> Result<()> {
    let stdin = std::io::stdin();
    let mut stdout = std::io::stdout().lock();
    for line in stdin.lock().lines() {
        let line = line?;
        if line.trim().is_empty() {
            continue;
        }
        let message: Value = match serde_json::from_str(&line) {
            Ok(message) => message,
            Err(error) => {
                write_response(
                    &mut stdout,
                    json!({
                        "jsonrpc": "2.0",
                        "id": null,
                        "error": {"code": -32700, "message": error.to_string()}
                    }),
                )?;
                continue;
            }
        };
        if message.get("id").is_none() {
            continue;
        }
        let response = handle_api_message(base_url, message);
        write_response(&mut stdout, response)?;
    }
    Ok(())
}

fn handle_api_message(base_url: &str, message: Value) -> Value {
    let id = message.get("id").cloned().unwrap_or(Value::Null);
    let method = message
        .get("method")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let params = message.get("params").cloned().unwrap_or_else(|| json!({}));
    let result = match method {
        "initialize" => Ok(json!({
            "protocolVersion": params.get("protocolVersion").and_then(Value::as_str).unwrap_or("2024-11-05"),
            "capabilities": {"tools": {}},
            "serverInfo": {"name": "persistent-agent-memory", "version": env!("CARGO_PKG_VERSION")},
            "description": "Local persistent memory shared across coding agents",
            "instructions": "Use these memory tools automatically for every non-trivial task: call memory_context before planning or editing; call memory_store after finishing when durable decisions, user preferences, environment gotchas, fixes, project conventions, or risks were learned; never store secrets or ephemeral task status; use memory_feedback when memories prove useful or wrong."
        })),
        "ping" => Ok(json!({})),
        "tools/list" => Ok(json!({"tools": tool_descriptions()})),
        "tools/call" => call_tool_api(base_url, params).map_err(|error| error.to_string()),
        "resources/list" => Ok(json!({"resources": []})),
        "prompts/list" => Ok(json!({"prompts": []})),
        _ => Err(format!("method not found: {method}")),
    };
    match result {
        Ok(result) => json!({"jsonrpc": "2.0", "id": id, "result": result}),
        Err(error) => {
            json!({"jsonrpc": "2.0", "id": id, "error": {"code": -32603, "message": error}})
        }
    }
}

fn call_tool_api(base_url: &str, params: Value) -> Result<Value> {
    let name = params
        .get("name")
        .and_then(Value::as_str)
        .ok_or_else(|| anyhow::anyhow!("missing tool name"))?;
    let arguments = params
        .get("arguments")
        .cloned()
        .unwrap_or_else(|| json!({}));
    let base = base_url.trim_end_matches('/');
    let result = match name {
        "memory_store" => post_json(base, "/api/v1/memories", arguments)?,
        "memory_search" => post_json(base, "/api/v1/search", arguments)?,
        "memory_context" => post_json(base, "/api/v1/context", arguments)?,
        "memory_feedback" => {
            let id = arguments
                .get("id")
                .and_then(Value::as_str)
                .ok_or_else(|| anyhow::anyhow!("missing id"))?;
            post_json(base, &format!("/api/v1/memories/{id}/feedback"), arguments)?
        }
        "memory_stats" => get_json(base, "/api/v1/stats")?,
        _ => anyhow::bail!("unknown tool: {name}"),
    };
    Ok(json!({
        "content": [{
            "type": "text",
            "text": serde_json::to_string_pretty(&result).unwrap_or_else(|_| result.to_string())
        }],
        "structuredContent": result,
        "isError": false
    }))
}

fn post_json(base: &str, path: &str, payload: Value) -> Result<Value> {
    Ok(
        with_auth(ureq::post(&format!("{base}{path}")).set("content-type", "application/json"))
            .send_json(payload)?
            .into_json()?,
    )
}

fn get_json(base: &str, path: &str) -> Result<Value> {
    Ok(with_auth(ureq::get(&format!("{base}{path}")))
        .call()?
        .into_json()?)
}

fn with_auth(request: ureq::Request) -> ureq::Request {
    match std::env::var("PAM_API_TOKEN") {
        Ok(token) if !token.trim().is_empty() && token.is_ascii() => {
            request.set("Authorization", &format!("Bearer {}", token.trim()))
        }
        _ => request,
    }
}

fn write_response(stdout: &mut impl Write, response: Value) -> Result<()> {
    serde_json::to_writer(&mut *stdout, &response)?;
    stdout.write_all(b"\n")?;
    stdout.flush()?;
    Ok(())
}

fn handle_message(store: &MemoryStore, message: Value) -> Value {
    let id = message.get("id").cloned().unwrap_or(Value::Null);
    let method = message
        .get("method")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let params = message.get("params").cloned().unwrap_or_else(|| json!({}));
    let result = match method {
        "initialize" => Ok(json!({
            "protocolVersion": params.get("protocolVersion").and_then(Value::as_str).unwrap_or("2024-11-05"),
            "capabilities": {"tools": {}},
            "serverInfo": {"name": "persistent-agent-memory", "version": env!("CARGO_PKG_VERSION")},
            "description": "Local persistent memory shared across coding agents",
            "instructions": "Use these memory tools automatically for every non-trivial task: call memory_context before planning or editing; call memory_store after finishing when durable decisions, user preferences, environment gotchas, fixes, project conventions, or risks were learned; never store secrets or ephemeral task status; use memory_feedback when memories prove useful or wrong."
        })),
        "ping" => Ok(json!({})),
        "tools/list" => Ok(json!({"tools": tool_descriptions()})),
        "tools/call" => call_tool(store, params),
        "resources/list" => Ok(json!({"resources": []})),
        "prompts/list" => Ok(json!({"prompts": []})),
        _ => Err(format!("method not found: {method}")),
    };
    match result {
        Ok(result) => json!({"jsonrpc": "2.0", "id": id, "result": result}),
        Err(error) => {
            json!({"jsonrpc": "2.0", "id": id, "error": {"code": -32603, "message": error}})
        }
    }
}

fn tool_descriptions() -> Value {
    json!([
        {
            "name": "memory_store",
            "description": "Persist a durable memory for any AI agent. Use for decisions, facts, user preferences, procedures, warnings, and debugging outcomes.",
            "inputSchema": {
                "type": "object",
                "required": ["agent", "title", "content"],
                "properties": {
                    "agent": {"type": "string"},
                    "project": {"type": "string"},
                    "session_id": {"type": "string"},
                    "kind": {"type": "string", "enum": ["note", "fact", "decision", "procedure", "transcript", "warning"]},
                    "title": {"type": "string"},
                    "content": {"type": "string"},
                    "tags": {"type": "array", "items": {"type": "string"}},
                    "importance": {"type": "number", "minimum": 0, "maximum": 1},
                    "confidence": {"type": "number", "minimum": 0, "maximum": 1}
                }
            }
        },
        {
            "name": "memory_search",
            "description": "Search persistent memories with adaptive ranking based on relevance, importance, recency, use count, confidence, and feedback.",
            "inputSchema": {
                "type": "object",
                "required": ["query"],
                "properties": {
                    "query": {"type": "string"},
                    "agent": {"type": "string"},
                    "project": {"type": "string"},
                    "kind": {"type": "string"},
                    "limit": {"type": "integer", "minimum": 1, "maximum": 50}
                }
            }
        },
        {
            "name": "memory_context",
            "description": "Build a compact context pack for the current task. Call this before planning or editing when prior project knowledge may exist.",
            "inputSchema": {
                "type": "object",
                "required": ["query"],
                "properties": {
                    "query": {"type": "string"},
                    "agent": {"type": "string"},
                    "project": {"type": "string"},
                    "max_items": {"type": "integer", "minimum": 1, "maximum": 50},
                    "max_chars": {"type": "integer", "minimum": 256, "maximum": 128000}
                }
            }
        },
        {
            "name": "memory_feedback",
            "description": "Reinforce useful memories or weaken wrong memories. Repeated negative feedback archives a memory without deleting audit history.",
            "inputSchema": {
                "type": "object",
                "required": ["id", "helpful"],
                "properties": {
                    "id": {"type": "string"},
                    "helpful": {"type": "boolean"},
                    "note": {"type": "string"}
                }
            }
        },
        {
            "name": "memory_stats",
            "description": "Inspect storage count, compression ratio, indexed terms, agents, projects, and append-only audit events.",
            "inputSchema": {"type": "object", "properties": {}}
        }
    ])
}

fn call_tool(store: &MemoryStore, params: Value) -> std::result::Result<Value, String> {
    let name = params
        .get("name")
        .and_then(Value::as_str)
        .ok_or("missing tool name")?;
    let arguments = params
        .get("arguments")
        .cloned()
        .unwrap_or_else(|| json!({}));
    let result = match name {
        "memory_store" => {
            let input: NewMemory =
                serde_json::from_value(arguments).map_err(|error| error.to_string())?;
            json!(store.put(input).map_err(|error| error.to_string())?)
        }
        "memory_search" => {
            let input: SearchRequest =
                serde_json::from_value(arguments).map_err(|error| error.to_string())?;
            json!(store.search(input).map_err(|error| error.to_string())?)
        }
        "memory_context" => {
            let input: ContextRequest =
                serde_json::from_value(arguments).map_err(|error| error.to_string())?;
            json!(store.context(input).map_err(|error| error.to_string())?)
        }
        "memory_feedback" => {
            let input: FeedbackRequest =
                serde_json::from_value(arguments.clone()).map_err(|error| error.to_string())?;
            let id = arguments
                .get("id")
                .and_then(Value::as_str)
                .ok_or("missing id")?;
            json!(store
                .feedback(id, input.helpful, input.note)
                .map_err(|error| error.to_string())?)
        }
        "memory_stats" => json!(store.stats().map_err(|error| error.to_string())?),
        _ => return Err(format!("unknown tool: {name}")),
    };
    Ok(json!({
        "content": [{
            "type": "text",
            "text": serde_json::to_string_pretty(&result).unwrap_or_else(|_| result.to_string())
        }],
        "structuredContent": result,
        "isError": false
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lists_memory_tools() {
        let dir = tempfile::tempdir().unwrap();
        let store = MemoryStore::open(dir.path().join("memory.redb")).unwrap();
        let response = handle_message(
            &store,
            json!({"jsonrpc":"2.0","id":1,"method":"tools/list"}),
        );
        let tools = response["result"]["tools"].as_array().unwrap();
        assert!(tools.iter().any(|tool| tool["name"] == "memory_store"));
        assert!(tools.iter().any(|tool| tool["name"] == "memory_context"));

        let init = handle_message(
            &store,
            json!({"jsonrpc":"2.0","id":2,"method":"initialize","params":{}}),
        );
        assert!(init["result"]["instructions"]
            .as_str()
            .unwrap()
            .contains("memory_context"));
    }

    #[test]
    fn api_requests_use_ascii_bearer_token_when_configured() {
        std::env::set_var("PAM_API_TOKEN", "test-token");
        let request = with_auth(ureq::get("http://localhost/"));
        assert_eq!(request.header("Authorization"), Some("Bearer test-token"));
        std::env::remove_var("PAM_API_TOKEN");
    }
}
