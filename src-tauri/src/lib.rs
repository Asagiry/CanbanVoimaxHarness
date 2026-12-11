pub mod agent;
pub mod commands;
pub mod db;
pub mod domain;
pub mod config;
pub mod error;
pub mod git;
pub mod hooks;
pub mod llm;
pub mod logger;
pub mod udf;

pub use error::AppError;

use commands::*;
use tauri::Manager;

fn cancel_all_agents_on_exit(app_handle: &tauri::AppHandle) {
    let state = app_handle.state::<AppState>();
    let handles: Vec<ActiveAgentHandle> = {
        let mut map = state.active_agents.lock().unwrap_or_else(|p| p.into_inner());
        map.drain().map(|(_, h)| h).collect()
    };
    for h in &handles {
        h.abort_flag.store(true, std::sync::atomic::Ordering::SeqCst);
    }
    tauri::async_runtime::block_on(async {
        for h in handles {
            let maybe = {
                let mut guard = h.join_handle.lock().await;
                guard.take()
            };
            if let Some(jh) = maybe {
                jh.abort();
                let _ = tokio::time::timeout(std::time::Duration::from_millis(300), jh).await;
            }
        }
        let sessions = crate::agent::SUBAGENT_SESSIONS.lock().await;
        for session in sessions.values() {
            session.abort_handle.store(true, std::sync::atomic::Ordering::SeqCst);
        }
    });
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let project_root = config::discover_project_root();
    let state = AppState::new(project_root);

    let app = match tauri::Builder::default()
        // Single-instance MUST stay the first registered plugin: a second launch
        // forwards its args to the running instance and exits before WebView2
        // grabs the shared user-data folder (fixes 0x800700AA ERROR_BUSY).
        .plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| {
            if let Some(window) = app.get_webview_window("main") {
                let _ = window.unminimize();
                let _ = window.set_focus();
            }
        }))
        // Prepare WebView2 UDF AFTER single-instance so secondary launches never probe/create fallback dirs.
        .plugin(
            tauri::plugin::Builder::<tauri::Wry, ()>::new("cvh-udf-init")
                .setup(|_app, _api| {
                    #[cfg(target_os = "windows")]
                    if std::env::var("WEBVIEW2_USER_DATA_FOLDER").is_err() {
                        let udf = udf::resolve_and_prepare_webview2_udf();
                        std::env::set_var("WEBVIEW2_USER_DATA_FOLDER", udf.to_string_lossy().as_ref());
                    }
                    Ok(())
                })
                .build(),
        )
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_notification::init())
        .manage(state)
        .setup(|_app| {
            #[cfg(target_os = "windows")]
            commands::notifications::ensure_windows_start_menu_shortcut();
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            get_pipeline,
            save_pipeline,
            list_boards,
            create_board,
            save_board,
            delete_board,
            set_active_board,
            get_active_board_id,
            list_agent_personas,
            create_agent_persona,
            delete_agent_persona,
            rename_agent_persona,
            set_agent_persona_color,
            set_agent_persona_icon,
            get_project_config_cmd,
            get_active_project,
            read_cortex_file,
            save_cortex_file,
            list_global_rules,
            delete_cortex_file,
            cvh_git_status,
            cvh_git_save,
            list_tasks,
            save_tasks,
            save_task_activity,
            save_task_dialog,
            load_task_activity,
            load_task_dialog,
            load_subagent_dialog,
            list_subagents,
            list_subagent_dialog_keys,
            retry_subagent,
            clear_task_activity,
            clear_task_dialog,
            delete_dialog_item,
            log_ui_error,
            log_event,
            create_task,
            create_subtask,
            update_task,
            delete_task,
            move_task_stage,
            reorder_task,
            advance_task,
            show_system_notification,
            focus_main_window,
            open_external_url,
            run_agent,
            abort_agent,
            get_active_sessions,
            get_task_git_diff,
            get_task_image_diff,
            list_git_branches,
            get_tool_policies,
            save_tool_policies,
            list_custom_tools,
            save_custom_tool,
            delete_custom_tool,
            compact_context,
            get_task_context_window,
            get_task_telemetry_summary,
            steer_agent,
            answer_agent_question,
            get_llm_settings,
            save_llm_settings,
            list_providers,
            upsert_provider_command,
            delete_provider,
            fetch_available_models,
            select_project_folder,
            choose_project_folder,
            set_active_project,
            switch_project,
            set_project_root,
            list_projects,
            remove_project,
            open_project,
            init_project_harness,
        ])
        .build(tauri::generate_context!()) {
        Ok(app) => app,
        Err(e) => {
            eprintln!("CVH [FATAL]: error while building CanbanVoimaxHarness desktop application: {e}");
            return;
        }
    };

    app.run(|app_handle, event| {
        if let tauri::RunEvent::Exit = event {
            cancel_all_agents_on_exit(app_handle);
            crate::db::checkpoint_all_dbs(true);
            let state = app_handle.state::<AppState>();
            let root = state.get_root();
            if !root.as_os_str().is_empty() {
                if let Err(e) = crate::db::checkpoint_db(&root, true) {
                    eprintln!("CVH [exit]: WAL checkpoint failed for {:?}: {}", root, e);
                }
            }
        }
    });
}
