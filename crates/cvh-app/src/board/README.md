# Native board integration

1. The board uses the app's `gpui-component` input widgets. Initialize
   the component library when bootstrapping GPUI.
2. On project open, create `cx.new(|cx| BoardView::new(window, cx))`. Mount the
   entity in a flex container with a bounded height. Load the shell's
   `backend::board_snapshot(&service)` on the shared Tokio runtime; on the GPUI
   thread call `view.replace_snapshot(snapshot.boards, &snapshot.active_board_id,
   snapshot.tasks, cx)`. Recreate the view when switching projects so search,
   drag, and UI state do not cross project boundaries.
3. Subscribe to `BoardIntent` on the entity and retain the subscription.
   `OpenTask(id)` can be handled directly by the shell/drawer; for other
   intents call `set_command_status(true, None, cx)`, run
   `backend::apply_board_intent(&service, intent)` on Tokio to run the command
   and load the latest snapshot. Show command and refresh errors via
   `set_command_status(false, error, cx)`. Reload after a failed transition
   too: stage movement can succeed before the backend's position write fails.
   Serialize writes and project switches, and discard stale load results.
4. Subscribe to core events before loading. Coalesce board/pipeline/task
   updates into snapshot refreshes, filtering foreign project events and
   reloading on receiver lag. Preserve the legacy `AgentAutorun` routing:
   it is a request for the host to start the corresponding agent for the
   event's project, not a visual status update. Don't independently start
   another agent in the reorder handler.

`ReorderTask` uses a project-wide **canonical stage position**; do not
substitute the visible card index or call `move_task_stage` before it.
The reorder command runs cross-stage transition hooks before writing order.
`MoveTask` is for the card action panel, including the explicit skip-hooks
variant. Neither command sets `board_id` from the selected tab.

Still missing from full legacy parity: attachment/priority UI and native branch
picker for task creation, column deletion/migration, script configuration
editor, provider/persona model catalogs, live hook logs, scroll/drag keyboard
accessibility, and shell theme/localization integration. These are not enabled
as nonfunctional controls.
