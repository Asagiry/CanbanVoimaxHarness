use super::*;
use std::path::PathBuf;


    #[test]
    fn test_activity_item_serialization_camel_case() {
        let item = ActivityItem {
            id: "th-123".to_string(),
            item_type: "thought".to_string(),
            timestamp: "12:00:00".to_string(),
            content: Some("Thinking about the architecture...".to_string()),
            tool: None,
            duration_ms: Some(1500.0),
            images: None,
        };

        let json = serde_json::to_string(&item).expect("serialize");
        assert!(json.contains(r#""type":"thought""#));
        assert!(json.contains(r#""durationMs":1500"#));
        assert!(!json.contains("item_type"));
        assert!(!json.contains("duration_ms"));

        let deserialized: ActivityItem = serde_json::from_str(&json).expect("deserialize");
        assert_eq!(deserialized.id, "th-123");
        assert_eq!(deserialized.item_type, "thought");
        assert_eq!(deserialized.content.as_deref(), Some("Thinking about the architecture..."));
        assert_eq!(deserialized.duration_ms, Some(1500.0));
    }


    #[tokio::test]
    async fn test_append_llm_debug_log() {
        let base = PathBuf::from("target").join(format!("cvh_log_test_{}", uuid::Uuid::new_v4()));
        tokio::fs::create_dir_all(&base).await.expect("test dir");

        crate::agent::append_llm_debug_log(&base, "[TEST] Turn 1 Request
").await;
        crate::agent::append_llm_debug_log(&base, "[TEST] Turn 1 Response
").await;

        let log_file = base.join(".cvh").join("llm_debug.log");
        assert!(log_file.exists());
        let content = tokio::fs::read_to_string(log_file).await.expect("read log");
        assert!(content.contains("[TEST] Turn 1 Request"));
        assert!(content.contains("[TEST] Turn 1 Response"));

        let _ = tokio::fs::remove_dir_all(&base).await;
    }

    #[tokio::test]
    async fn test_task_activity_sqlite_roundtrip_and_clear() {
        let base = PathBuf::from("target").join(format!("cvh_act_test_{}", uuid::Uuid::new_v4()));
        tokio::fs::create_dir_all(&base).await.expect("test dir");

        let items = vec![
            ActivityItem {
                id: "act-1".to_string(),
                item_type: "thought".to_string(),
                timestamp: "10:00:00".to_string(),
                content: Some("Activity unified test".to_string()),
                tool: None,
                duration_ms: Some(100.0),
                images: None,
            },
        ];

        crate::db::append_activity_items(&base, "CVH-ACT", &items).expect("write activity");
        let loaded = crate::db::load_activity_items(&base, "CVH-ACT").expect("load activity");
        assert_eq!(loaded.len(), 1);
        assert_eq!(loaded[0].id, "act-1");

        // Test append_task_activity
        append_task_activity(&base, "CVH-ACT", "output", "Finished activity test", None).await.expect("append_task_activity");
        let loaded_after = crate::db::load_activity_items(&base, "CVH-ACT").expect("load after append");
        assert_eq!(loaded_after.len(), 2);

        // Test clear_activity_items
        crate::db::clear_activity_items(&base, "CVH-ACT").expect("clear activity");
        let empty = crate::db::load_activity_items(&base, "CVH-ACT").expect("load after clear");
        assert!(empty.is_empty());

        let _ = tokio::fs::remove_dir_all(&base).await;
    }


