use super::super::lifecycle::{normalize_hook_type, record_task_hook_result};
use super::task_with_wt;

#[test]
fn test_normalize_hook_type_always_on_enter() {
    assert_eq!(normalize_hook_type("on_enter"), "on_enter");
    assert_eq!(normalize_hook_type("on_leave"), "on_enter");
    assert_eq!(normalize_hook_type("on_exit"), "on_enter");
}

#[test]
fn test_record_hook_result_records_on_enter_key() {
    let mut task = task_with_wt("CVH-HOOK-1", None);
    record_task_hook_result(
        &mut task,
        "dev",
        "on_enter",
        "setup.ps1",
        1000,
        50,
        true,
        Some(0),
        "ok",
        "",
        None,
    );

    let states = task.hook_states.expect("hook_states recorded");
    let obj = states.as_object().expect("hook_states object");
    assert!(obj.contains_key("on_enter"), "on_enter must be recorded: {obj:?}");
    assert_eq!(obj["on_enter"]["hookName"], "setup.ps1");
    assert_eq!(obj["on_enter"]["hookType"], "on_enter");
    assert_eq!(obj["on_enter"]["status"], "success");
}
