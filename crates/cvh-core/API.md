# Core integration (Phase 0)

- `cvh_core::CvhService::new(root: PathBuf) -> CvhService`; use `CvhService::default()` for automatic project discovery. Hold the service in an `Arc` if shared.
- All 78 command names from the baseline IPC registry are direct `async` methods. They take the former business arguments in Rust signature order, without app/state injection. Await them on the application's Tokio runtime.
- Command data is exported under `cvh_core::data`. The typed payloads for `AppEvent` are in `cvh_core::events`.
- `service.events() -> &EventBus`; call `.subscribe()` for a Tokio broadcast receiver of `cvh_core::events::ProjectEvent`, pairing the origin project root with a typed `AppEvent`. Subscribe before issuing commands; broadcast is live, not a replay buffer. Recover lag by reloading relevant data via the service.
- `service.shutdown().await` cancels running sessions and checkpoints SQLite. The host should await it before dropping the runtime.
- `service.prepare_desktop_notifications()` sets up the Windows Start Menu shortcut used by native toasts. Call it on startup; it is a no-op on other platforms.
- `focus_main_window` belongs to the host; the core publishes `AppEvent::FocusMainWindow` for callers using that compatibility method.
- Window creation and single-instance activation are host responsibilities. The WebView data-folder setup is not part of the core.
- The drawer can load `load_task_dialog(task_id)` and `list_subagents(parent_task_id)` on demand. For live updates, use `AgentOutput`, `AgentThought`, `AgentToolCall`, `AgentToolResult`, `TaskDialog`, `AgentSessionStatus`, and `SubagentActivity`. No raw DB or agent-runtime access is needed.

## Verification

Run `cargo check -p cvh-core` and `cargo test -p cvh-core` on the Windows MSVC
toolchain. On a restricted development host, point `TEMP`, `TMP`, `LOCALAPPDATA`,
and `APPDATA` at writable directories under `target` before running the legacy
suite so it does not use a real project's persisted configuration. The
`service_api` integration tests use a project fixture under `cvh-core/target`.
