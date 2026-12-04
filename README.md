# Persistent Agent Memory (PAM)

PAM is a local, agent-agnostic long-term memory for AI coding agents. It stores knowledge from Cursor, Claude Code, Codex, Antigravity, and other tools in one local database and makes it available again as compact context.

## Core principles

- **Nothing is deleted:** Memories are archived instead of removed; an append-only audit log records creation, duplicates, imports, feedback, and archival.
- **Storage efficient:** Records use adaptive LZ4 compression only when it actually saves bytes and are stored in an embedded `redb` database.
- **Deduplicated:** BLAKE3 hashes detect identical memories across different agents.
- **Efficient retrieval:** An inverted token index avoids full scans for normal search requests.
- **Self-improving:** Ranking uses lexical relevance, importance, recency, confidence, access frequency, and feedback. Repeated negative feedback automatically archives unreliable memories.
- **Local first:** No required cloud service or external API. The HTTP API binds to `127.0.0.1` by default.

## Components

1. **Rust library and CLI (`pam`)** for storage, search, context generation, export, and import.
2. **HTTP API and responsive liquid-glass web UI** at `http://127.0.0.1:4789` with embedded assets, SVG icons, light/dark modes, and copyable agent context packs.
3. **MCP stdio server (`pam mcp`)** for agents that support the Model Context Protocol.
4. **Append-only event log** for auditability and later recovery.

## Build and run

A current Rust toolchain is required. On Windows both MSVC and GNU/MinGW can work; this repository was tested with `stable-x86_64-pc-windows-gnu`.

```powershell
cargo test
cargo run -- serve --addr 127.0.0.1:4789
```

The UI is then available at <http://127.0.0.1:4789>. Cross-origin access from unrelated websites is disabled. If the server is intentionally bound beyond loopback, `PAM_API_TOKEN` is required; clients send it as `Authorization: Bearer <token>` or `x-api-key`. PAM itself speaks plain HTTP, so network access should be terminated by a TLS reverse proxy. Direct plaintext network operation additionally requires the explicit opt-in `PAM_ALLOW_INSECURE_HTTP=1`.

Default database locations:

- Windows: `%APPDATA%\persistent-agent-memory\memory.redb`
- Unix-like systems: `~/.local/share/persistent-agent-memory/memory.redb`

Use a custom path:

```powershell
pam --db D:/memory/agent-memory.redb serve
```

The `PAM_DB` environment variable has the same effect.

## Portable activation without additional software

PAM is a single portable binary. The UI, font, icons, database driver, and application logic are embedded; no cloud services, Docker containers, database servers, or additional runtimes are required. On Windows the binary only depends on system DLLs.

Activate once:

```powershell
pam activate
# or with an explicit database path:
pam --db D:/memory/agent-memory.redb activate
```

Activation copies the binary into the user data directory, registers per-user autostart, starts the local service immediately, and writes MCP configuration for supported agents. Windows uses `HKCU\Software\Microsoft\Windows\CurrentVersion\Run`; macOS uses a LaunchAgent; Linux uses an XDG autostart file. Administrator rights are not required.

Remove autostart and managed agent registrations:

```powershell
pam deactivate
```

Important boundary: after activation PAM is always active and agents do not need to be reminded manually, provided they automatically load MCP server instructions or global rules. Cursor and Claude Code read `~/.cursor/mcp.json` and `~/.claude.json`; Codex reads `~/.codex/config.toml`. Activation also installs managed global rules for Claude (`~/.claude/CLAUDE.md`) and Codex (`~/.codex/AGENTS.md`). Cursor has no documented local file for global user rules; PAM provides MCP tools, descriptions, and server instructions there, but cannot force every Cursor version to use them automatically. Agents without MCP or hook support cannot be captured completely automatically.

## CLI

```powershell
# Store explicitly
pam add --agent claude-code --project my-project --kind decision `
  --title "Database remains local" `
  --content "The project uses redb instead of an external database server." `
  --tags rust,memory,architecture --importance 0.9

# Capture stdin automatically as a memory
type agent-output.log | pam capture --agent cursor --project my-project --source transcript

# Search
pam search "which database" --project my-project

# Build a compact context package for a prompt
pam context "current architecture and important decisions" --max-items 8 --max-chars 8000

# Strengthen or weaken memories
pam feedback <id> --helpful true
pam feedback <id> --helpful false --note "outdated"

# Maintenance and backup
pam stats
pam optimize
pam export --output backup.jsonl
pam import backup.jsonl
```

## HTTP API

Base URL: `http://127.0.0.1:4789/api/v1`

| Method | Path | Purpose |
|---|---|---|
| `POST` | `/memories` | Store a memory |
| `GET` | `/memories` | List recent memories |
| `GET` | `/memories/{id}` | Read one memory |
| `DELETE` | `/memories/{id}` | Archive without deleting |
| `POST` | `/memories/{id}/feedback` | Strengthen or weaken |
| `POST` | `/search` | Search with filters |
| `POST` | `/context` | Build a compact context package |
| `GET` | `/stats` | Storage, index, and compression statistics |
| `POST` | `/optimize` | Rebuild the index |
| `GET` | `/events` | Read the append-only audit log |
| `GET` | `/export` | Export JSONL |
| `POST` | `/import` | Import JSONL |

Example:

```powershell
curl.exe -X POST http://127.0.0.1:4789/api/v1/context `
  -H "content-type: application/json" `
  -d '{"query":"project setup rust linker","max_items":5,"max_chars":4000}'
```

The public health endpoint reports service status, version, and a random local database identity. It does not expose the database path.

## MCP integration for agents

`pam mcp` starts an MCP server over stdio with these tools:

- `memory_store` — persist a memory
- `memory_search` — search memories
- `memory_context` — build compact context for the current task
- `memory_feedback` — strengthen memories or let them be archived
- `memory_stats` — inspect storage state

Generic MCP configuration:

```json
{
  "mcpServers": {
    "persistent-agent-memory": {
      "command": "pam",
      "args": ["mcp", "--api-url", "http://127.0.0.1:4789"]
    }
  }
}
```

The exact file or registration command depends on the agent. Examples:

- **Cursor:** Add the MCP server in the MCP settings or project/user MCP configuration.
- **Claude Code:** Register the MCP server with the relevant `claude mcp` command or configuration.
- **Codex and other MCP-capable clients:** Configure the same `pam mcp` stdio command.

`pam activate` writes this MCP configuration automatically with the absolute path of the activated binary. MCP processes are pointed at the running HTTP API so they do not also open the same database file exclusively. A manual offline MCP process can still use plain `pam mcp` when no service is running. During `initialize`, the MCP server also sends instructions asking agents to call `memory_context` before tasks and `memory_store` after completed work.

For Claude and Codex, activation additionally installs a managed global rule block. It is marked with `PERSISTENT-AGENT-MEMORY:BEGIN/END` and is removed by `pam deactivate` without overwriting surrounding content.

Important: MCP makes the tools available; whether a particular agent actually calls them for every task depends on that agent's rules, hooks, and client behavior. For clients without reliable automatic MCP use, `pam capture` can be integrated into wrapper scripts or agent hooks. Completely invisible capture of every possible agent application is technically impossible without client-side integration points.

## Data model

Each memory contains:

- Identity and BLAKE3 dedupe hash
- Agent, project, session, kind, title, content, and tags
- Importance and confidence
- Access count plus positive and negative feedback counters
- Creation, update, and last-access timestamps
- An archive flag instead of physical deletion

PAM also stores every event in an append-only table. This makes it possible to trace when a memory was created, imported, detected as a duplicate, rated, or archived.

## Efficiency model

- **Adaptive LZ4:** fast compression with low CPU overhead, skipped automatically when compression would expand small records
- **redb:** embedded transactional key-value database without a separate server
- **Inverted index:** token-to-memory-ID mapping; search loads only candidates
- **Truncate-512:** at most 512 unique index terms per memory prevent index explosion for very long transcripts
- **Context budget:** `memory_context` and `pam context` strictly limit items and characters
- **Automatic optimization:** the server rebuilds the index hourly in the background; `POST /optimize` or `pam optimize` can also run manually

## Security and limitations

- The database is not currently encrypted. Do not store passwords, tokens, or private keys. A later version should add secret detection and optionally encrypted fields.
- The default loopback binding treats local processes as the trust boundary because they could read the local database directly. For any non-loopback address, PAM refuses to start without `PAM_API_TOKEN`.
- Search is lexical/statistical, not vector or embedding search. This keeps it local, fast, and small, but semantic synonyms are weaker.
- "Automatic for every agent" is only as complete as the integration of each agent. PAM provides MCP, HTTP, and stdin capture; client-side hooks or rules must call these interfaces.
- Multiple processes should not open the same `redb` file directly at the same time. For parallel agents, the preferred model is one running `pam serve` process while hooks and MCP processes use the HTTP API.

## Development

```powershell
cargo fmt --check
cargo test
cargo clippy -- -D warnings
```

On this Windows environment, GNU/MinGW was tested with:

```powershell
rustup toolchain install stable-x86_64-pc-windows-gnu --profile minimal
cargo +stable-x86_64-pc-windows-gnu test --target x86_64-pc-windows-gnu
```

## Roadmap

- Secret redaction before storage
- Optional AES-GCM encryption at rest
- Embedding/hybrid search without a cloud requirement
- Signed exports and incremental backups
- File watchers for agent-specific transcript directories
- Native hook installers for Cursor, Claude Code, and Codex
- Multi-machine synchronization with conflict resolution
