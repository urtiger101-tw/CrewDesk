use super::GridAction;

#[test]
fn account_none_preserves_legacy_new_pane_and_tab_bytes() {
    for (action, legacy) in [
        (
            GridAction::NewPane {
                pane_id: 3,
                profile: None,
                account: None,
            },
            r#"{"type":"new_pane","pane_id":3}"#,
        ),
        (
            GridAction::NewTab {
                workspace_id: 1,
                profile: Some("work".into()),
                account: None,
            },
            r#"{"type":"new_tab","workspace_id":1,"profile":"work"}"#,
        ),
    ] {
        assert_eq!(serde_json::to_string(&action).unwrap(), legacy);
        assert_eq!(serde_json::from_str::<GridAction>(legacy).unwrap(), action);
    }
}

#[test]
fn account_round_trips_by_name_only() {
    for action in [
        GridAction::NewPane {
            pane_id: 3,
            profile: None,
            account: Some("work".into()),
        },
        GridAction::NewTab {
            workspace_id: 1,
            profile: Some("codex".into()),
            account: Some("personal".into()),
        },
    ] {
        let json = serde_json::to_string(&action).unwrap();
        assert!(json.contains("\"account\":"));
        assert!(!json.contains("CODEX_HOME") && !json.contains("CLAUDE_CONFIG_DIR"));
        assert_eq!(serde_json::from_str::<GridAction>(&json).unwrap(), action);
    }
    assert_eq!(
        serde_json::to_string(&GridAction::NewTab {
            workspace_id: 1,
            profile: None,
            account: Some("work".into()),
        })
        .unwrap(),
        r#"{"type":"new_tab","workspace_id":1,"account":"work"}"#
    );
}
