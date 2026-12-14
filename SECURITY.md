# Security Policy

## Scope

CanbanVoimaxHarness is a local desktop application that orchestrates AI coding agents with access to:
- Local filesystem operations (`src-tauri/src/agent/tools/file_ops`)
- Shell command execution (`src-tauri/src/agent/tools/command`)
- Git worktree operations (`src-tauri/src/git/`)
- Stage transition hooks (`.cvh/hooks/`)
- LLM API keys and provider configurations (`src-tauri/src/config/providers.rs`)

Tool execution is governed by the Tool Policy Matrix (`src-tauri/src/config/tool_policy.rs`) and isolated per-task git worktrees.

## Supported Versions

| Version | Supported |
| ------- | --------- |
| `0.1.x` / `main` | Yes |

## Reporting a Vulnerability

**Please do not report security vulnerabilities through public GitHub issues.**

Instead, report them privately via:
1. **GitHub Security Advisories** (preferred): [Report a vulnerability](https://github.com/Asagiry/CanbanVoimaxHarness/security/advisories/new)
2. **Email**: `voimaxis@mail.ru` with `[SECURITY] CanbanVoimaxHarness` in the subject line.

Please include:
- A clear description of the vulnerability and its impact
- Steps to reproduce or a minimal proof of concept
- Affected files, commands, or Tauri IPC handlers (if known)

## Response Timeline

- **Acknowledgment**: within 72 hours
- **Triage & fix plan**: within 7 days for confirmed issues
- **Disclosure**: coordinated after a fix is released
