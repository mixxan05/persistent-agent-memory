# Persistent Agent Memory (PAM)

PAM ist ein lokales, agentenagnostisches Langzeitgedächtnis für KI-Coding-Agenten. Es speichert Wissen aus Cursor, Claude Code, Codex, Antigravity und anderen Werkzeugen in einer einzigen lokalen Datenbank und stellt es wieder als kompakten Kontext bereit.

## Kernprinzipien

- **Nichts wird gelöscht:** Erinnerungen werden archiviert statt entfernt; ein append-only Audit-Log protokolliert Erstellung, Duplikate, Import und Feedback.
- **Speicher sparend:** Inhalte werden LZ4-komprimiert in einer eingebetteten `redb`-Datenbank abgelegt.
- **Dedupliziert:** BLAKE3-Hashes erkennen exakt gleiche Erinnerungen auch über verschiedene Agenten hinweg.
- **Effizient abrufbar:** Ein invertierter Token-Index vermeidet Vollscan bei normalen Suchanfragen.
- **Selbstverstärkend:** Ranking nutzt Relevanz, Wichtigkeit, Aktualität, Konfidenz, Zugriffshäufigkeit und Feedback. Wiederholt negatives Feedback archiviert falsche Erinnerungen automatisch.
- **Lokal zuerst:** Kein Cloud-Zwang, keine zentrale externe API. Die HTTP-API läuft standardmäßig auf `127.0.0.1`.

## Komponenten

1. **Rust Library und CLI (`pam`)** für Speicherung, Suche, Kontext, Export und Import.
2. **HTTP-API und Web-UI** unter `http://127.0.0.1:4789` mit eigener Oberfläche und SVG-Icons.
3. **MCP-Stdio-Server (`pam mcp`)** für Agenten mit Model Context Protocol.
4. **Append-only Event-Log** für Nachvollziehbarkeit und spätere Wiederherstellung.

## Build und Start

Voraussetzung ist ein aktuelles Rust-Toolchain. Unter Windows funktioniert sowohl MSVC als auch GNU/MinGW; dieses Repo wurde mit `stable-x86_64-pc-windows-gnu` getestet.

```powershell
cargo test
cargo run -- serve --addr 127.0.0.1:4789
```

Die UI ist danach unter <http://127.0.0.1:4789> erreichbar. Cross-Origin-Zugriffe aus fremden Webseiten sind deaktiviert. Wenn der Server bewusst nicht nur auf Loopback laufen soll, ist `PAM_API_TOKEN` Pflicht; Clients senden ihn als `Authorization: Bearer <token>` oder `x-api-key`. Da PAM selbst nur HTTP spricht, sollte Netzwerkzugriff über einen TLS-Reverse-Proxy laufen. Direkter Klartext-Netzwerkbetrieb ist zusätzlich nur mit dem ausdrücklichen Opt-in `PAM_ALLOW_INSECURE_HTTP=1` möglich.

Die Datenbank liegt standardmäßig hier:

- Windows: `%APPDATA%\persistent-agent-memory\memory.redb`
- Unix-artig: `~/.local/share/persistent-agent-memory/memory.redb`

Ein alternativer Pfad:

```powershell
pam --db D:\memory\agent-memory.redb serve
```

Die Umgebungsvariable `PAM_DB` hat denselben Effekt.

## Portable Aktivierung ohne Zusatzsoftware

PAM besteht aus einem einzigen portablen Binary. UI, Schriftart, Icons, Datenbanktreiber und Logik sind eingebettet; es werden keine Cloud-Dienste, Docker-Container, Datenbankserver oder zusätzlichen Runtimes benötigt. Unter Windows hängt das Binary nur von System-DLLs ab.

Einmalig aktivieren:

```powershell
pam activate
# oder mit explizitem Datenbankpfad:
pam --db D:/memory/agent-memory.redb activate
```

Das Kommando kopiert das Binary in den Benutzer-Datenordner, registriert einen benutzerweiten Autostart, startet den lokalen Dienst sofort und hinterlegt MCP-Konfigurationen für unterstützte Agents. Unter Windows wird dafür `HKCU\Software\Microsoft\Windows\CurrentVersion\Run` verwendet; auf macOS ein LaunchAgent; auf Linux eine XDG-Autostart-Datei. Keine Administratorrechte sind nötig.

Zum Entfernen der Autostart- und Agenten-Registrierungen:

```powershell
pam deactivate
```

Wichtige Grenze: Nach der Aktivierung ist PAM immer aktiv und die Agents müssen nicht manuell an den Speicher erinnert werden, sofern sie MCP-Server-Anweisungen oder globale Regeln automatisch laden. Cursor und Claude Code lesen `~/.cursor/mcp.json` bzw. `~/.claude.json`; Codex liest `~/.codex/config.toml`. Zusätzlich werden unterstützte globale Regeln für Claude (`~/.claude/CLAUDE.md`) und Codex (`~/.codex/AGENTS.md`) mit einem markierten PAM-Block versehen. Cursor besitzt dagegen keine dokumentierte lokale Datei für globale User-Rules; dort stellt PAM die MCP-Werkzeuge, Beschreibungen und Server-Instructions bereit, kann aber nicht erzwingen, dass jede Cursor-Version sie automatisch verwendet. Agents ohne MCP- oder Hook-Unterstützung können nicht vollständig automatisch erfasst werden.

## CLI

```powershell
# Explizit speichern
pam add --agent claude-code --project mein-projekt --kind decision `
  --title "Datenbank bleibt lokal" `
  --content "Das Projekt nutzt redb statt eines externen Datenbankservers." `
  --tags rust,memory,architecture --importance 0.9

# Stdin automatisch als Erinnerung erfassen
type agent-output.log | pam capture --agent cursor --project mein-projekt --source transcript

# Suchen
pam search "welche datenbank" --project mein-projekt

# Kompaktes Kontextpaket für einen Prompt erzeugen
pam context "aktuelle architektur und wichtige entscheidungen" --max-items 8 --max-chars 8000

# Feedback verstärkt oder schwächt Erinnerungen
pam feedback <id> --helpful true
pam feedback <id> --helpful false --note "veraltet"

# Wartung und Sicherung
pam stats
pam optimize
pam export --output backup.jsonl
pam import backup.jsonl
```

## HTTP-API

Basis-URL: `http://127.0.0.1:4789/api/v1`

| Methode | Pfad | Zweck |
|---|---|---|
| `POST` | `/memories` | Erinnerung speichern |
| `GET` | `/memories` | Neueste Erinnerungen auflisten |
| `GET` | `/memories/{id}` | Einzelne Erinnerung lesen |
| `DELETE` | `/memories/{id}` | Archivieren, nicht löschen |
| `POST` | `/memories/{id}/feedback` | Verstärken oder schwächen |
| `POST` | `/search` | Suche mit Filtern |
| `POST` | `/context` | Kompaktes Kontextpaket erzeugen |
| `GET` | `/stats` | Speicher-, Index- und Kompressionsdaten |
| `POST` | `/optimize` | Index neu aufbauen |
| `GET` | `/events` | Append-only Audit-Log lesen |
| `GET` | `/export` | JSONL-Export |
| `POST` | `/import` | JSONL importieren |

Beispiel:

```powershell
curl.exe -X POST http://127.0.0.1:4789/api/v1/context `
  -H "content-type: application/json" `
  -d '{"query":"projekt setup rust linker","max_items":5,"max_chars":4000}'
```

## MCP-Integration für Agenten

`pam mcp` startet einen MCP-Server über stdio mit diesen Tools:

- `memory_store` — Erinnerung persistent speichern
- `memory_search` — Erinnerungen suchen
- `memory_context` — kompakten Kontext für die aktuelle Aufgabe erzeugen
- `memory_feedback` — Erinnerungen verstärken oder archivieren lassen
- `memory_stats` — Speicherzustand prüfen

Generische MCP-Konfiguration:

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

Je nach Agent heißt die Datei oder der Registrierungsbefehl anders. Beispiele:

- **Cursor:** MCP-Server in den MCP-Einstellungen oder der projekt-/benutzerweiten MCP-Konfiguration eintragen.
- **Claude Code:** MCP-Server mit dem jeweiligen `claude mcp`-Befehl oder der Konfiguration registrieren.
- **Codex und andere MCP-fähige Clients:** denselben stdio-Befehl `pam mcp` eintragen.

`pam activate` trägt diese MCP-Konfiguration automatisch mit dem absoluten Pfad des aktivierten Binaries ein und verweist MCP-Prozesse dabei auf die laufende HTTP-API, damit sie nicht ebenfalls exklusiv dieselbe Datenbankdatei öffnen. Ein manueller Offline-MCP ohne laufenden Dienst kann weiterhin nur `pam mcp` verwenden. Zusätzlich sendet der MCP-Server beim `initialize` eine `instructions`-Nachricht, die Agents auffordert, vor Aufgaben `memory_context` und nach abgeschlossener Arbeit `memory_store` zu verwenden.

Für Claude und Codex hinterlegt die Aktivierung zusätzlich einen verwalteten globalen Regelblock. Er ist mit `PERSISTENT-AGENT-MEMORY:BEGIN/END` markiert und wird durch `pam deactivate` wieder entfernt, ohne umgebende Inhalte zu überschreiben.

Wichtig: MCP stellt die Werkzeuge bereit; ob ein bestimmter Agent sie wirklich bei jeder Aufgabe aufruft, hängt von dessen Regeln, Hooks und Client-Verhalten ab. Für Clients ohne zuverlässige automatische MCP-Nutzung kann `pam capture` in Wrapper-Skripten oder Agenten-Hooks verwendet werden. Eine Garantie für vollständig unsichtbare Erfassung jeder beliebigen Agenten-Anwendung ist ohne clientseitige Integrationspunkte technisch nicht möglich.

## Datenmodell

Jede Erinnerung enthält:

- Identität und BLAKE3-Dedupe-Hash
- Agent, Projekt, Session, Art, Titel, Inhalt und Tags
- Wichtigkeit und Konfidenz
- Zugriffszähler sowie positive/negative Feedbackzähler
- Erstellungs-, Änderungs- und letztes Zugriffsdatum
- Archivierungsflag statt physischer Löschung

Zusätzlich speichert PAM jedes Ereignis in einer append-only Tabelle. Dadurch bleibt nachvollziehbar, wann eine Erinnerung erstellt, importiert, als Duplikat erkannt, bewertet oder archiviert wurde.

## Effizienzmodell

- **LZ4:** schnelle Kompression mit niedriger CPU-Last
- **redb:** eingebettete, transaktionale Key-Value-Datenbank ohne separaten Server
- **Invertierter Index:** Token zu Memory-IDs; Suche lädt nur Kandidaten
- **Truncate-512:** maximal 512 eindeutige Indexterme pro Erinnerung verhindern Indexexplosion bei sehr langen Transkripten
- **Kontextbudget:** `memory_context` und `pam context` begrenzen Items und Zeichen strikt
- **Automatische Optimierung:** Der Server baut den Index stündlich im Hintergrund neu auf; zusätzlich kann `POST /optimize` oder `pam optimize` manuell laufen

## Sicherheit und Grenzen

- Die Datenbank ist aktuell nicht verschlüsselt. Speichere keine Passwörter, Tokens oder privaten Schlüssel. Eine spätere Version sollte Secret-Erkennung und optional verschlüsselte Felder erhalten.
- Der Standardbind auf `127.0.0.1` behandelt lokale Prozesse als Vertrauensgrenze; sie könnten die lokale Datenbank ohnehin direkt lesen. Für jede nicht-loopback Adresse verweigert PAM den Start ohne `PAM_API_TOKEN`.
- Die Suche ist lexical/statistisch, noch keine Vektor- oder Embedding-Suche. Dadurch bleibt sie lokal, schnell und klein, erkennt aber semantische Synonyme schwächer.
- „Automatisch für jeden Agenten“ ist nur so vollständig wie die Integration des jeweiligen Agenten. PAM bietet MCP, HTTP und Stdin-Capture; clientseitige Hooks oder Regeln müssen diese Schnittstellen aufrufen.
- Mehrere Prozesse sollten nicht gleichzeitig dieselbe `redb`-Datei öffnen. Für parallele Agenten ist der bevorzugte Weg ein laufender `pam serve`-Prozess, während Hooks die HTTP-API nutzen.

## Entwicklung

```powershell
cargo fmt --check
cargo test
cargo clippy -- -D warnings
```

Auf dieser Windows-Umgebung wurde mit GNU/MinGW getestet:

```powershell
rustup toolchain install stable-x86_64-pc-windows-gnu --profile minimal
cargo +stable-x86_64-pc-windows-gnu test --target x86_64-pc-windows-gnu
```

## Roadmap

- Secret-Redaction vor dem Speichern
- optionale AES-GCM-Verschlüsselung at rest
- Embedding-/Hybrid-Suche ohne Cloud-Zwang
- signierte Exporte und inkrementelle Backups
- Datei-Watcher für agentenspezifische Transkriptverzeichnisse
- native Hook-Installer für Cursor, Claude Code und Codex
- Multi-Machine-Synchronisation mit Konfliktauflösung
