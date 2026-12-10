use super::GridAction;

#[test]
fn profile_none_preserves_legacy_new_pane_and_tab_bytes() {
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
                profile: None,
                account: None,
            },
            r#"{"type":"new_tab","workspace_id":1}"#,
        ),
    ] {
        assert_eq!(serde_json::to_string(&action).unwrap(), legacy);
        assert_eq!(serde_json::from_str::<GridAction>(legacy).unwrap(), action);
    }
    let action = GridAction::NewPane {
        pane_id: 3,
        profile: Some("work".into()),
        account: None,
    };
    let json = serde_json::to_string(&action).unwrap();
    assert!(json.contains("\"profile\":\"work\""));
    assert_eq!(serde_json::from_str::<GridAction>(&json).unwrap(), action);
}
