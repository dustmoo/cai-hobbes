# CLAUDE.md

This file provides guidance to Claude Code (claude.ai/code) when working with code in this repository.

## Commands

```bash
# Development (hot-reload UI)
dx serve --platform desktop
npm run build:css   # after adding Tailwind classes
npm run sync:mermaid   # manual refresh of assets/mermaid.min.js; build.rs does this automatically on every build, so you only need this by hand (e.g. to inspect the pinned copy without building)

# Run all tests
cargo test --release

# Run a single test by name
cargo test --release <test_name>

# Lint
cargo clippy --release

# Hand Dustin a testable build (the Pro build: signed + notarized, no keychain prompts)
cargo test --release && cargo clippy --release && ./scripts/build_pro.sh && ./scripts/notarize.sh
# App output: target/dx/Hobbes/release/macos/pro/Hobbes.app  (open -n it)

# Unsigned production build — rarely needed now that the Pro build writes logs (see Logs below)
dx build --release
# App output: target/dx/Hobbes/release/macos/Hobbes.app

# Full macOS release (build + sign + notarize)
./scripts/build_release.sh

# Full Windows release
./scripts/build_windows.ps1 -Release
```

**Handing over a build.** Do not `cargo build`/`dx build` as the verification step. Run tests and clippy, then `./scripts/build_pro.sh && ./scripts/notarize.sh` and open the Pro app. The unsigned `dx build` app prompts for keychain credentials on every launch; the Pro build doesn't. The Pro build writes the same log file as debug builds (see Logs below), so debug with it too.

Tailwind classes are compiled by `npm run build:css` (input `tailwind.css` → `assets/tailwind.css`, which `main.rs` inlines). The Tailwind step in `build.rs` writes an unused `assets/output.css`, so a plain `cargo build` does NOT pick up new utility classes — run `npm run build:css` after adding classes to any `rsx!`. `npm ci` must be run once so `node_modules/` exists.

### CI Workflows

- **CI** (`.github/workflows/ci.yml`) — triggers on push to `main` and `feat/**`: cargo check (Linux), full build + tests (macOS), unsigned Windows binary. Azure signing is gated to `main` only.
- **Clippy** (`.github/workflows/clippy.yml`) — runs on push to `main`.
- **Weekly Security Audit** (`.github/workflows/audit.yml`) — `cargo audit`, Mondays and on demand; deliberately not a per-PR check. Ignores live in `.cargo/audit.toml`.
- **Release** (`.github/workflows/release.yml`) — triggers on `v*` tags; builds signed macOS DMG and signed Windows installer.

To release: merge to `main`, push a `vX.Y.Z` tag.

## Working Style

**Right-size the model to the task.** When orchestrating sub-agents, use the smallest model that can do the job well and work as a team: Opus only for work that spans several interacting components or needs subtle correctness reasoning (reactivity rules, concurrency, cross-provider behaviour); Sonnet for contained refactors, layout changes, and features with a clear spec; Haiku for mechanical nits, comment and doc updates, test scaffolding from an explicit spec, and verification passes. Partition files between concurrent agents so no two edit the same file, and run the full `cargo test --release` + `cargo clippy --release` once on the combined tree rather than per agent.

---

## Architecture

Hobbes is a **local-first, multi-tab AI assistant** built with Rust + Dioxus 0.6 (desktop). All chat history and settings are stored locally; LLM providers are called directly with user-supplied API keys.

### Core Loop

```
User input → ChatInput (chat_input.rs)
           → ChatCommand Signal → main.rs command handler
           → StreamManager (stream_manager.rs) sends prompt
           → LlmConnector trait (llm/) streams response
           → McpManager (mcp/manager.rs) executes tool calls
           → StreamManager writes results back to SessionState
           → Dioxus Signals re-render ChatWindow / MessageList
```

The `StreamManager` is the central orchestrator. It owns the full turn lifecycle: buffering the LLM stream, executing tool calls via `McpManager`, managing the continuation loop, triggering `ToolCallSummarizer` at turn end, and firing proactive summarization.

### State Model

**`SessionState`** (`src/session.rs`) is the single source of truth for all *hydrated* chat state. It is held in a Dioxus `Signal<SessionState>` and persisted to a SQLite store (`src/session_store.rs`, `sessions.db`) on every write. Sessions are **lazily hydrated**: only open tabs, the active session, and sessions with pending timers are loaded into memory at startup; everything else stays on disk and hydrates when opened from History (`ChatCommand::SwitchToSession` in `main.rs`). Nothing ever expires — there is no session GC.

Key types within a session:
- `Session` — one per tab; contains `messages: Vec<Message>`, `active_context: ActiveContext`, `conversation_summary`, `scratchpad`, and per-session provider/model overrides (`llm_provider`, `chat_model`).
- `ActiveContext` — live in-memory context injected into every prompt: MCP tools, snapshots, skills, scratchpad.
- `ConversationSummary` — background-generated rolling summary used to seed new prompts after history scrolling.

Persistence uses a **serialize-then-move** pattern (P-009): never clone `SessionState` for async saves — serialize each hydrated session on the calling thread, move only the prepared row buffers to the background write task. Use `SessionState::save_async(&state, ...)` or `SessionState::save_signal(&session_state, ...)`. Saves are incremental: each session row carries a content fingerprint, so only sessions whose bytes changed get upserted, and a monotonic `seq` column prevents out-of-order async writes from clobbering newer rows. Code that must touch non-hydrated sessions (history listing/search, renames from History, deletes, cost sums, import/export) goes through `session_store` queries — never hydrate all sessions to iterate them.

### LLM Layer (`src/llm/`)

`LlmConnector` is the trait all providers implement. Three connectors exist:
- `GeminiConnector` — primary provider; supports extended thinking, context caching (`gemini_cache.rs`), and the Baton Pattern for thought signatures.
- `ClaudeConnector` — Anthropic Messages API; supports extended thinking and transient-failure retry.
- `OpenAiCompatConnector` — generic OpenAI-compatible endpoint.

**Multi-connector model**: `Settings.llm_connectors: Vec<ProviderInstance>` holds named connector instances (`{id: uuid, name, config: ProviderInstanceConfig}`) — multiple instances per provider kind, capped at `MAX_LLM_CONNECTORS` (10). `Settings.active_connector_id` is the global default; CRUD via `add_connector` / `remove_connector` (refuses the last) / `rename_connector` / `connector_by_id` / `active_connector`. The legacy singleton fields (`active_llm`, `gemini_config`, `openai_compat_config`, `claude_config`) are deprecated mirrors kept for migration (`migrate_legacy_llm_config` in `SettingsManager::load`) and as the settings-panel editing buffer. Per-instance API keys live in the keychain as `llm_api_key_<id>` (`secret_types::llm_key_name`), discovered at startup via the `llm_connector_keys_index` CSV key plus explicit `load_llm_key` calls; legacy static keys are claimed/copied on first hydration (`hydrate_connector_keys` in `main.rs`).

**Per-session overrides**: `Session.llm_connector_id` pins a session to a connector instance (`Session.llm_provider`/`chat_model` are kept as legacy fallback/mirror). Resolution chain in `settings.connector_for_session(session)`: pinned id → first connector of the legacy pinned kind → global active connector. Use `chat_model_for_session(session)` for the effective model. `build_connector_for_instance(instance, model_override)` in `llm/mod.rs` constructs a connector for a non-global instance. Gemini connectors use a process-wide `OnceLock` cache store via `GeminiConnector::new_shared()` (tests use `new()` for isolation); cache entries are fingerprinted by API key so two Gemini instances with different keys never cross-reuse server-side `cachedContents`.

**Settings API**: connector-aware methods take an explicit `&ProviderInstance` — `resolve_context_window_for_connector(instance, model)`, `effective_context_tuning_for_connector(instance)`, `is_connector_configured(instance)`. Per-instance feature flags (watch words, thinking, tool use) are read from the resolved instance's config, not global settings.

### Prompt Construction (`src/context/prompt_builder/`)

`PromptBuilder` assembles the full prompt from session state in four phases:
1. `build_system_context()` — persona, MCP tools, skills, scratchpad, conversation summary.
2. `linearise_messages()` — Pass 1: walk message history applying token budget, tool result compression, and context window limits.
3. `apply_pass2_budget()` — Pass 2: paginate oversized tool results into `HOBBES_PAGE_RESULT` continuations.
4. `strip_historical_thinking()` — remove thinking blocks from all but the most recent assistant message.

The prompt builder is **session-aware**: it resolves the connector/context window from the session's pinned connector (`connector_for_session`), not the global settings.

**Critical (P-001)**: Never call `get_mcp_context().await` inside the prompt build or send-message cycle. MCP context is reactively synced into `session.active_context` via `use_effect` in `ChatWindow` — trust that sync.

### MCP Layer (`src/mcp/`)

`McpManager` manages all tool servers as an `Arc<McpManager>`. Lock ordering is **mandatory** (P-010): always acquire `servers` before `dynamic_local_tools` before `dynamic_composio_tools`. Violations cause ABBA deadlocks.

Three virtual built-in servers are registered for AI introspection:
- `hobbes-core` (via `CoreClient`) — `HOBBES_UPDATE_SCRATCHPAD`, `HOBBES_PAGE_RESULT`, `HOBBES_INVOKE_SKILL`, `HOBBES_SET_TIMER`, `HOBBES_LIST_TIMERS`, `HOBBES_CANCEL_TIMER`, plus the dispatch relay's `HOBBES_MESSAGE_PARENT` / `HOBBES_MESSAGE_WORKER` (`CoreClient::relay_tools`, offered only to a session on a parent ↔ worker link; see `src/todo/relay.rs` and ARCHITECTURE.md "Dispatch relay"), and `HOBBES_TAB_LIST` / `HOBBES_TAB_READ` (`CoreClient::tab_tools`, offered only to the live Hobbes session, gated by `hobbes_read_tabs`; see `src/hobbes_tabs.rs`). All dispatch through `components::builtin_tools::dispatch_builtin_tool` before MCP dispatch (they need `SessionState` and the skill/permission registries). Both the streaming path and the approval-resume path call it — add new built-ins there, never at a call site (P-015).
- `hobbes-meta` — `MCP_LOAD_SERVER_TOOLS`, `MCP_UNLOAD_SERVER_TOOLS`.
- `hobbes-planner` (via `PlannerClient`) — `HOBBES_TODO_CREATE`, `HOBBES_TODO_UPDATE`, `HOBBES_TODO_LIST`, `HOBBES_PLAN_DAY`, `HOBBES_TIME_BLOCK`, `HOBBES_PROJECT_LIST`, `HOBBES_PROJECT_UPSERT`, `HOBBES_CALENDAR_LIST`. Dispatches through the same `dispatch_builtin_tool` (P-015); handlers live in `src/todo/handlers.rs` over the global `Signal<PlannerState>`. Gated by `settings.planner_enabled` (tools withheld from the prompt and refused at dispatch when off); today's plan is injected into system context as `planner_today` when `planner_inject_today_context` is on.

Composio integration uses explicit per-user OAuth (P-002 through P-007) — see `SYSTEM_PATTERNS.md` for the full 6-point reconnect lifecycle.

### Heartbeat (`src/heartbeat/`)

The Heartbeat watches planner, Fleet and CI state every 30 s (no LLM in perception), routes events through `RulesSalience` to ignore / note / queue / wake-now, and wakes the permanent **Hobbes** session through the background chat queue, within an hourly and daily budget. Hobbes is the one system tab (`src/hobbes_session.rs`): typed messages, voice turns and Heartbeat wakes share its timeline, and Heartbeat and voice are capabilities of it (their own settings). It is off by default (`heartbeat_enabled`); `HEARTBEAT_PRO_ONLY` in `heartbeat/mod.rs` is the single Pro-gating switch. Invariants: the runtime tick is synchronous, so no Signal guard may cross an `.await`; briefing content lives only in the persisted boundary tail (`briefing.rs`, `ledger.rs`), never the stable system prefix; trust follows the turn, not the session: each turn's harness-set `Session::turn_origin` is stamped on every tool call it mints (`ToolCall::origin`), and `builtin_tools::scope_gates` applies the Heartbeat's strict rules to unattended (wake) calls at both the stream_manager dispatch path and the chat.rs resume path — never derive strictness from "is this the Hobbes session"; and the trust rules live in `heartbeat/trust.rs`, built on agent-time scope. See `ARCHITECTURE.md` (Heartbeat) for layers, rules and read-back.

### Multi-Tab Streaming State

Streaming and summarization state is **per-session**, not global:
- `StreamManagerContext.streaming_sessions: Signal<HashSet<String>>` — keyed by session ID.
- `StreamManagerContext.summarizing_sessions: Signal<HashSet<String>>` — guards against overlapping summarization tasks per tab.
- `Session.current_ai_turn_count` and `watch_word_recovery_count` — per-session turn tracking.

### Command Dispatch

`ChatCommand` (defined in `src/components/chat_input.rs`) is the single UI→logic bus. Commands are set on a `Signal<Option<ChatCommand>>` in `ChatInput` and handled in `main.rs`'s command handler. Key commands: `SwitchModel(usize)`, `SwitchProvider(usize)`, `ToggleSettings`, `ToggleProviderSelector`, `TriggerAiAnalysis`.

`SwitchModel` and `SwitchProvider` pin the **current session** (`session.llm_provider` + `session.chat_model`) rather than changing global settings. The global setting is also updated as the new default for future sessions.

### Memory & Persistence Patterns

- **Sessions**: SQLite at `~/.config/com.hobbes.app/sessions.db` (macOS: `~/Library/Application Support/...`), one row per session + a `meta` key/value table (lifetime counters, active session, window size, tool-call history). On first launch, `session_store::init()` runs a one-time import of the legacy `sessions.json` and `sessions-archive.jsonl` (guarded by the `migrated_from_json` meta key); the JSON files are left in place but no longer read or written — don't run pre-SQLite builds afterwards, their writes won't be seen.
- **Store backup**: once per app version, before any migration, `session_store::init()` snapshots the database as `sessions.db.pre-<version>.bak` next to it (WAL checkpointed first; an APFS clone on macOS, a full copy on Windows; only the newest kept; a failure logs a WARN, never blocks startup, and retries next launch). To restore: quit Hobbes, replace `sessions.db` with the `.bak`, and delete `sessions.db-wal` and `sessions.db-shm`.
- **Settings**: same config dir, `settings.json`
- **Credentials**: macOS Keychain via `SecretManager` (biometric-protected). Windows via `keyring` crate. Never call keychain APIs directly from components — use `secret_manager::save_secret_to_keychain()` (P-011).
- **Logs**: daily files `logs/hobbes.YYYY-MM-DD.log` in the config dir (macOS `~/Library/Application Support/com.hobbes.app/logs/`, Windows `%LOCALAPPDATA%\com.hobbes.app\logs\`), 7 kept, written by debug and release builds alike. Release filter: `warn,Hobbes=info,rmcp=warn,h2=error,hyper=error,hyper_util=error,rustls=error`; debug: `info,Hobbes=debug`. The target is `Hobbes` (capital H; `windows_app` on Windows) — filters are case-sensitive. Overrides: `HOBBES_LOG` (filter; `RUST_LOG` is ignored), `HOBBES_LOG_STDERR=1` (release stderr; on by default only on a TTY), `HOBBES_DEBUG_DUMPS=1` (full request/response JSON dumps to `$TMPDIR/hobbes_debug_logs/` — private content, opt-in only). Never log secrets or user content at INFO+: use `log_utils::{net_err, redact_url, truncate_for_log}`; one INFO line per turn ("Turn complete").

### Clippy Configuration

Three `allow` lints are set globally in `main.rs`:
- `await_holding_invalid_type` — Dioxus `Signal` types held across `.await`
- `collapsible_if` / `collapsible_else_if` / `collapsible_match` — readability preference

### Cross-Platform Notes

`secret_manager.rs` (macOS Keychain + Touch ID) and `secret_manager_generic.rs` (keyring) expose the identical public API and are swapped at compile time via `#[cfg(target_os = "macos")]`. Biometric methods are no-ops on non-macOS. Never import `keychain_ffi` directly from components.

---

## Key Reference Documents

- `ARCHITECTURE.md` — full component-level documentation and sequence diagrams
- `SYSTEM_PATTERNS.md` — **critical mandates** (P-001 through P-011) and anti-pattern registry; read before touching MCP, credentials, or state persistence
- `COMPOSIO_ENDPOINTS.md` — Composio API surface
- `GUIDE_TO_APPLE_SIGNING.md` — macOS signing and notarization workflow
