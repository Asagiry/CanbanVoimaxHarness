# Contributing to CanbanVoimaxHarness

Thank you for your interest in contributing to **CanbanVoimaxHarness (CVH)**.

## Prerequisites

- **Node.js** 20+ and **pnpm** 10+
- **Rust** stable toolchain (`cargo`, `clippy`, `rustfmt`)
- **Tauri v2** OS prerequisites (WebView2 on Windows, WebKitGTK 4.1 on Linux)

## Local Setup

```bash
git clone https://github.com/Asagiry/CanbanVoimaxHarness.git
cd CanbanVoimaxHarness
pnpm install
```

Run the desktop app in development mode:

```bash
pnpm tauri dev
```

Or run the frontend sandbox only:

```bash
pnpm run dev
```

## Verification Before Opening a PR

All pull requests targeting `main` are verified by CI (`.github/workflows/ci.yml`). Run the same checks locally before submitting:

```bash
# Frontend
pnpm lint                        # oxlint --deny-warnings
pnpm test                        # vitest run
pnpm run build                   # tsc && vite build

# Rust backend
cargo check --manifest-path src-tauri/Cargo.toml
cargo clippy --manifest-path src-tauri/Cargo.toml -- -D warnings
cargo test --manifest-path src-tauri/Cargo.toml
```

## Code Organization

- `src/` — React 19 + TypeScript + Zustand frontend
- `src-tauri/src/` — Rust 2021 + Tauri v2 + Tokio + SQLite (WAL) backend
- `docs/` — Architecture manuals (`GUIDE.md`, `agents.md`, `board.md`, `hooks.md`, `tools.md`)
- `IDEAS.md` — Planned features and roadmap items

## Pull Request Guidelines

- Keep PRs focused on a single feature, bug fix, or refactor.
- Include unit tests for new backend logic (`cargo test`) or frontend stores/hooks (`pnpm test`).
- Avoid introducing unnecessary dependencies when the standard library or existing crates/packages suffice.
- Reference any related issue in the PR description.

## Reporting Bugs & Requesting Features

Open an issue on [GitHub Issues](https://github.com/Asagiry/CanbanVoimaxHarness/issues) with:
- OS and version
- Reproduction steps
- Relevant logs or error messages
