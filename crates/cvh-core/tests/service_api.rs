use cvh_core::{AppEvent, CvhService, EventBus};
use tokio::sync::broadcast::error::TryRecvError;

#[tokio::test]
async fn direct_service_commands_and_window_event() {
    let project = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("target")
        .join(format!("cvh-core-api-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(project.join(".cvh")).unwrap();
    let service = CvhService::new(project.clone());

    let mut events = service.events().subscribe();
    let mut second = service.events().subscribe();
    assert!(service.list_tasks().await.unwrap().is_empty());
    service.focus_main_window().await.unwrap();
    assert!(matches!(
        events.try_recv().unwrap().event,
        AppEvent::FocusMainWindow
    ));
    assert!(matches!(
        second.try_recv().unwrap().event,
        AppEvent::FocusMainWindow
    ));
    assert!(matches!(events.try_recv(), Err(TryRecvError::Empty)));

    let board = service
        .create_board("Native API Test".to_owned(), None)
        .await
        .unwrap();
    let envelope = events.try_recv().unwrap();
    assert_eq!(envelope.root.as_path(), project.as_path());
    let AppEvent::BoardsUpdated(update) = envelope.event else {
        panic!("expected a typed board update");
    };
    assert_eq!(update.active_board_id, board.id);
    assert!(update.boards.iter().any(|item| item.id == board.id));

    drop(events);
    drop(second);
    service.focus_main_window().await.unwrap();
    service.shutdown().await;
    drop(service);
    // Windows may still hold SQLite files open in the process-wide pool cache.
    let _ = std::fs::remove_dir_all(project);
}

#[test]
fn subscribing_to_an_empty_bus_does_not_replay_any_event() {
    let bus = EventBus::new(16);
    let mut events = bus.subscribe();
    assert!(matches!(events.try_recv(), Err(TryRecvError::Empty)));
}
