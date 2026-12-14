# Changelog

All notable changes to CanbanVoimaxHarness are documented in this file.

## [v0.1.0] - 2026-12-14

First tagged release of CanbanVoimaxHarness (CVH) — Desktop Multi-Agent Kanban IDE & Orchestrator built with Rust, Tauri v2, and React 19.

### Highlights
- **Kanban-as-Control-Plane**: Columns map directly to specialized agent personas (`.cvh/agents/<role>/`) with automatic stage routing (`APPROVED`, `APPROVED_WITH_CAVEATS`, `CHANGES_REQUESTED`) and human acceptance pauses.
- **Isolated Git Worktrees**: Each task executes in its own `git worktree` and feature branch with built-in diff viewer, image diffing, and automated merge/teardown.
- **SQLite WAL Persistence**: Local `.cvh/harness.db` via R2D2 connection pooling for ACID dialogue logs, context snapshots, todos, and telemetry.
- **Relay Handoff & Context Compaction**: Structured handoff summaries between pipeline stages plus multi-tier context compaction and output spill management.
- **Tool Policy Matrix & Ground-Truth Hooks**: Single-layer per-role tool permission enforcement and native stage transition sensors (`oxlint`, `vitest`, `tsc`, `cargo check`, `cargo clippy`, `cargo test`).
- **Multi-Provider LLM Streaming**: Non-blocking Tokio SSE client supporting OpenAI-compatible gateways, Anthropic, DeepSeek, and Ollama with subagent delegation and reasoning effort controls.
- **Cortex Explorer & Multi-Board Topologies**: Built-in visual editor for personas, JIT rules, pipeline configs, and multi-board workflows.
