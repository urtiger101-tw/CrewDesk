use super::*;

fn frame(rows: u16, cols: u16, bytes: &[u8]) -> GridFrame {
    let mut parser = vt100::Parser::new(rows, cols, 100);
    parser.process(bytes);
    GridFrame {
        daemon_epoch: "synthetic-daemon".into(),
        view_revision: 1,
        viewport: Viewport { rows, cols },
        workspaces: vec![WorkspaceMeta {
            workspace_id: 1,
            name: "合成工作區".into(),
        }],
        tabs: vec![TabMeta {
            state: None,
            tab_id: 2,
            workspace_id: 1,
            title: "synthetic tab".into(),
        }],
        pane_metadata: Vec::new(),
        active_workspace: Some(1),
        active_tab: Some(2),
        active_pane: Some(3),
        focus: FocusState::default(),
        layouts: vec![PaneRect {
            pane_id: 3,
            tab_id: 2,
            row: 0,
            col: 0,
            rows,
            cols,
        }],
        panes: vec![pane_from_screen(3, 1, 1, 1, parser.screen()).unwrap()],
    }
}

#[test]
fn status_metadata_is_additive_and_attention_control_must_exist() {
    let mut tab: TabMeta =
        serde_json::from_value(serde_json::json!({"tab_id":2,"workspace_id":1,"title":"old"}))
            .unwrap();
    assert_eq!(tab.state, None);
    tab.state = Some(PaneState::Blocked);
    assert_eq!(serde_json::to_value(tab).unwrap()["state"], "blocked");
    let mut model: GridControls = serde_json::from_value(serde_json::json!({
        "revision":1,"toolbar_visible":true,"toolbar_fkeys":false,"prefix":"C-b",
        "buttons":[],"bindings":[{"key":"a","control":{"id":"binding:0","key":"a","label":"a","label_zh_tw":"a","action":{"type":"core"},"confirmation":false}}]
    })).unwrap();
    assert_eq!(model.next_attention, None);
    model.next_attention = Some("missing".into());
    assert_eq!(model.validate(), Err(GridError::InvalidRequest));
    model.next_attention = Some("binding:0".into());
    assert_eq!(model.validate(), Ok(()));
    assert_eq!(
        serde_json::to_value(&model).unwrap()["bindings"][0]["control"]["action"]["type"],
        "core"
    );
}

#[test]
fn rename_and_list_keys_contract_wire_shape() {
    let rename = GridControlAction::Rename {
        target: RenameTarget::Session,
    };
    assert_eq!(
        serde_json::to_value(&rename).unwrap(),
        serde_json::json!({"type": "rename", "target": "session"})
    );
    assert_eq!(
        serde_json::to_value(GridControlAction::ListKeys).unwrap(),
        serde_json::json!({"type": "list_keys"})
    );
    let action = GridAction::RenameTab {
        tab_id: 7,
        name: "build".into(),
    };
    let value = serde_json::to_value(&action).unwrap();
    assert_eq!(
        value,
        serde_json::json!({"type": "rename_tab", "tab_id": 7, "name": "build"})
    );
    assert_eq!(serde_json::from_value::<GridAction>(value).unwrap(), action);
    assert_eq!(
        serde_json::to_value(GridAction::RenameWorkspace {
            workspace_id: 2,
            name: "主工作區".into()
        })
        .unwrap(),
        serde_json::json!({"type": "rename_workspace", "workspace_id": 2, "name": "主工作區"})
    );
}

#[test]
fn display_names_are_trimmed_bounded_and_free_of_controls() {
    assert_eq!(validate_display_name("build"), Ok(()));
    assert_eq!(validate_display_name("主工作區 2"), Ok(()));
    assert_eq!(
        validate_display_name(&"a".repeat(MAX_DISPLAY_NAME_BYTES)),
        Ok(())
    );
    assert_eq!(
        validate_display_name(&"a".repeat(MAX_DISPLAY_NAME_BYTES + 1)),
        Err(GridError::LimitExceeded)
    );
    for bad in [
        "",
        "   ",
        " lead",
        "trail ",
        "a\u{7}b",
        "a\nb",
        "a\u{202e}b",
        "a\u{2066}b",
    ] {
        assert_eq!(
            validate_display_name(bad),
            Err(GridError::InvalidRequest),
            "{bad:?}"
        );
    }
}

fn apply(cache: &mut TransactionAssembler, transaction: &DisplayTransaction) -> AppliedTransaction {
    let mut applied = None;
    for message in &transaction.messages {
        // Exercise real length-prefixed JSON, not only in-memory DTO cloning.
        let mut wire = Vec::new();
        write_frame(&mut wire, message, cache.limits.frame_bytes).unwrap();
        let decoded: GridServerMessage =
            read_frame(&mut &wire[..], cache.limits.frame_bytes).unwrap();
        let result = cache.push(decoded).unwrap();
        assert!(applied.is_none(), "a transaction may commit only once");
        if result.is_some() {
            applied = result;
        }
    }
    applied.unwrap()
}

fn cache_with(frame: &GridFrame, limits: &GridLimits) -> TransactionAssembler {
    let mut cache = TransactionAssembler::new(frame.daemon_epoch.clone(), limits.clone()).unwrap();
    apply(&mut cache, &full_transaction(frame, 10, 1, limits).unwrap());
    cache
}

#[test]
fn negotiate_rejects_versions_required_capabilities_and_legacy_create() {
    let mut hello = GridHello {
        optional_capabilities: vec!["future_optional".into(), "input".into()],
        ..Default::default()
    };
    let welcome = negotiate(&hello, "synthetic-daemon", 7, &["full", "input"]).unwrap();
    assert_eq!(welcome.enabled_capabilities, ["full", "input"]);
    assert_eq!(welcome.version, GRID_VERSION);
    hello.required_capabilities.push("future_required".into());
    assert_eq!(
        negotiate(&hello, "synthetic-daemon", 7, &["full"]),
        Err(GridError::UnsupportedCapability)
    );
    hello.versions = vec![GridVersion { major: 2, minor: 0 }];
    assert_eq!(
        negotiate(&hello, "synthetic-daemon", 7, &["full"]),
        Err(GridError::UnsupportedVersion)
    );
    hello.versions = vec![GRID_VERSION];
    hello.create = true;
    assert_eq!(
        negotiate(&hello, "synthetic-daemon", 7, &["full"]),
        Err(GridError::InvalidRequest)
    );
}

#[test]
fn header_cap_is_checked_before_body_read_and_writer_does_not_emit_partial_frames() {
    struct HeaderOnly {
        reads: usize,
    }
    impl Read for HeaderOnly {
        fn read(&mut self, bytes: &mut [u8]) -> io::Result<usize> {
            self.reads += 1;
            assert_eq!(self.reads, 1, "oversized header must not read its body");
            bytes.copy_from_slice(&(MAX_FRAME_BYTES + 1).to_le_bytes());
            Ok(4)
        }
    }
    let mut reader = HeaderOnly { reads: 0 };
    assert_eq!(
        read_frame::<GridHello>(&mut reader, MAX_FRAME_BYTES)
            .unwrap_err()
            .kind(),
        io::ErrorKind::InvalidData
    );
    assert_eq!(reader.reads, 1);
    let mut output = Vec::new();
    assert!(write_frame(&mut output, &"oversize", 2).is_err());
    assert!(output.is_empty());
    let mut short = 100u32.to_le_bytes().to_vec();
    short.extend_from_slice(b"{}");
    assert_eq!(
        read_frame::<GridHello>(&mut &short[..], MAX_FRAME_BYTES)
            .unwrap_err()
            .kind(),
        io::ErrorKind::UnexpectedEof
    );
}

#[test]
fn cjk_combining_all_retained_attributes_modes_wrap_and_cursor_roundtrip() {
    let bytes = "\x1b[1;3;4;7;38;5;196;48;2;1;2;3m中e\u{301}\x1b[2mD\x1b[0m\x1b[?1h\x1b=\x1b[?2004h\x1b[?1003h\x1b[?1006h\x1b[?25l";
    let original = frame(3, 8, bytes.as_bytes());
    let pane = &original.panes[0];
    assert_eq!(pane.row_data[0].cells[0].text, "中");
    assert_eq!(pane.row_data[0].cells[0].width, 2);
    assert_eq!(pane.row_data[0].cells[1].width, 0);
    assert_eq!(pane.row_data[0].cells[2].text, "e\u{301}");
    assert!(pane.row_data[0].cells[0].attrs.bold);
    assert!(pane.row_data[0].cells[0].attrs.italic);
    assert!(pane.row_data[0].cells[0].attrs.underline);
    assert!(pane.row_data[0].cells[0].attrs.inverse);
    assert!(pane.row_data[0].cells[3].attrs.dim);
    assert_eq!(pane.row_data[0].cells[0].fg, GridColor::Indexed(196));
    assert_eq!(pane.row_data[0].cells[0].bg, GridColor::Rgb(1, 2, 3));
    assert!(!pane.cursor.visible);
    assert!(
        pane.modes.application_cursor
            && pane.modes.application_keypad
            && pane.modes.bracketed_paste
    );
    assert_eq!(pane.modes.mouse_protocol, MouseProtocol::AnyMotion);
    assert_eq!(pane.modes.mouse_encoding, MouseEncoding::Sgr);
    let cache = cache_with(&original, &GridLimits::default());
    assert_eq!(&cache.current().unwrap().frame, &original);
    let wrap = frame(2, 4, b"ABCDE");
    assert!(wrap.panes[0].row_data[0].wrapped);
    assert_eq!(wrap.panes[0].cursor.row, 1);
    assert_eq!(frame(1, 4, b"ABCD").panes[0].cursor.col, 4);
}

#[test]
fn bounded_chunks_include_every_blank_cell_and_commit_only_on_end() {
    let limits = GridLimits {
        frame_bytes: 2048,
        ..GridLimits::default()
    };
    let original = frame(4, 40, "中e\u{301}".as_bytes());
    let tx = full_transaction(&original, 1, 1, &limits).unwrap();
    assert!(tx.messages.len() > 4);
    assert!(tx.wire_bytes <= limits.pending_bytes as usize);
    let mut cache =
        TransactionAssembler::new(original.daemon_epoch.clone(), limits.clone()).unwrap();
    for message in &tx.messages[..tx.messages.len() - 1] {
        assert!(encoded_size(message, limits.frame_bytes as usize - ENVELOPE_RESERVE).is_ok());
        assert_eq!(cache.push(message.clone()).unwrap(), None);
        assert!(cache.current().is_none());
    }
    assert!(
        cache
            .push(tx.messages.last().unwrap().clone())
            .unwrap()
            .is_some()
    );
    assert_eq!(&cache.current().unwrap().frame, &original);
}

#[test]
fn maximum_width_row_and_escaped_text_are_chunked_below_one_mib() {
    let mut original = frame(2, 512, b"");
    for row in &mut original.panes[0].row_data {
        for cell in &mut row.cells {
            cell.text = "\u{0001}".repeat(256);
        }
    }
    let limits = GridLimits::default();
    let tx = full_transaction(&original, 1, 1, &limits).unwrap();
    assert!(tx.messages.len() >= 4);
    for message in &tx.messages {
        assert!(encoded_size(message, MAX_FRAME_BYTES as usize - ENVELOPE_RESERVE).is_ok());
    }
    let mut cache = TransactionAssembler::new(original.daemon_epoch.clone(), limits).unwrap();
    apply(&mut cache, &tx);
    assert_eq!(&cache.current().unwrap().frame, &original);
}

#[test]
fn patch_includes_old_and_new_wide_halves_and_cursor_only_changes() {
    let limits = GridLimits::default();
    let original = frame(2, 8, "中abc".as_bytes());
    let mut next = frame(2, 8, b"XYabc");
    next.view_revision = 2;
    next.panes[0].revision = 2;
    let mut cache = cache_with(&original, &limits);
    let tx = patch_transaction(&original, &next, 10, 2, 1, &limits).unwrap();
    apply(&mut cache, &tx);
    assert_eq!(&cache.current().unwrap().frame, &next);
    let mut cursor_only = next.clone();
    cursor_only.view_revision = 3;
    cursor_only.panes[0].revision = 3;
    cursor_only.panes[0].cursor.col = 0;
    let tx = patch_transaction(&next, &cursor_only, 10, 3, 2, &limits).unwrap();
    assert_eq!(tx.messages.len(), 2);
    apply(&mut cache, &tx);
    assert_eq!(&cache.current().unwrap().frame, &cursor_only);
}

#[test]
fn missing_reordered_repeated_bad_base_and_wrong_epoch_retain_frame_then_resync() {
    let limits = GridLimits {
        frame_bytes: 2048,
        ..GridLimits::default()
    };
    let original = frame(4, 32, b"original");
    let mut next = original.clone();
    next.view_revision = 2;
    next.panes[0].revision = 2;
    for row in &mut next.panes[0].row_data {
        for cell in &mut row.cells {
            cell.text = "changed".into();
        }
    }
    let tx = patch_transaction(&original, &next, 10, 2, 1, &limits).unwrap();
    let chunk_indices: Vec<_> = tx
        .messages
        .iter()
        .enumerate()
        .filter_map(|(i, m)| matches!(m, GridServerMessage::SnapshotChunk(_)).then_some(i))
        .collect();
    assert!(chunk_indices.len() > 1);
    for case in 0..6 {
        let mut messages = tx.messages.clone();
        match case {
            0 => {
                messages.remove(chunk_indices[0]);
            }
            1 => messages.swap(chunk_indices[0], chunk_indices[1]),
            2 => messages.insert(chunk_indices[0] + 1, messages[chunk_indices[0]].clone()),
            3 => {
                if let GridServerMessage::SnapshotBegin(begin) = &mut messages[0] {
                    begin.base_seq = Some(99);
                }
            }
            4 => {
                if let GridServerMessage::SnapshotBegin(begin) = &mut messages[0] {
                    begin.daemon_epoch = "other-daemon".into();
                }
            }
            _ => {
                if let GridServerMessage::SnapshotBegin(begin) = &mut messages[0] {
                    begin.frame.panes[0].grid_epoch += 1;
                }
            }
        }
        let mut cache = cache_with(&original, &limits);
        let failure = messages
            .into_iter()
            .find_map(|message| cache.push(message).err());
        assert!(failure.is_some(), "case {case}");
        assert!(cache.is_stale());
        assert_eq!(&cache.current().unwrap().frame, &original);
        apply(
            &mut cache,
            &full_transaction(&next, 11, 1, &limits).unwrap(),
        );
        assert!(!cache.is_stale());
        assert_eq!(&cache.current().unwrap().frame, &next);
    }
}

#[test]
fn eof_partial_wide_pair_and_overlap_never_apply() {
    let limits = GridLimits::default();
    let original = frame(2, 8, "中abc".as_bytes());
    let mut next = frame(2, 8, b"XYabc");
    next.view_revision = 2;
    next.panes[0].revision = 2;
    let tx = patch_transaction(&original, &next, 10, 2, 1, &limits).unwrap();
    for case in 0..3 {
        let mut cache = cache_with(&original, &limits);
        cache.push(tx.messages[0].clone()).unwrap();
        if case == 0 {
            assert_eq!(cache.finish_eof(), Err(GridError::IncompleteTransaction));
        } else {
            let GridServerMessage::SnapshotChunk(mut chunk) = tx.messages[1].clone() else {
                panic!("expected chunk");
            };
            if case == 1 {
                chunk.spans[0].col = 1;
                chunk.spans[0].cells = vec![GridCell {
                    text: "X".into(),
                    ..GridCell::default()
                }];
                assert_eq!(
                    cache.push(GridServerMessage::SnapshotChunk(chunk)),
                    Err(GridError::InvalidWidePair)
                );
            } else {
                chunk.spans.push(chunk.spans[0].clone());
                assert_eq!(
                    cache.push(GridServerMessage::SnapshotChunk(chunk)),
                    Err(GridError::OverlappingSpan)
                );
            }
        }
        assert!(cache.is_stale());
        assert_eq!(&cache.current().unwrap().frame, &original);
    }
}

#[test]
fn geometry_and_alternate_screen_require_new_grid_epoch_and_full_pane() {
    let limits = GridLimits::default();
    let original = frame(2, 8, b"old");
    let mut resized = frame(2, 6, b"new");
    resized.view_revision = 2;
    resized.panes[0].revision = 2;
    assert!(matches!(
        patch_transaction(&original, &resized, 10, 2, 1, &limits),
        Err(GridError::WrongEpoch)
    ));
    resized.panes[0].grid_epoch = 2;
    let tx = patch_transaction(&original, &resized, 10, 2, 1, &limits).unwrap();
    let mut cache = cache_with(&original, &limits);
    apply(&mut cache, &tx);
    assert_eq!(&cache.current().unwrap().frame, &resized);
    let mut alternate = resized.clone();
    alternate.panes[0].modes.alternate_screen = true;
    assert!(matches!(
        patch_transaction(&resized, &alternate, 10, 3, 2, &limits),
        Err(GridError::WrongEpoch)
    ));
}

#[test]
fn staging_cap_is_checked_from_header_before_geometry_allocation() {
    let limits = GridLimits {
        frame_bytes: 2048,
        pending_bytes: 8192,
        staging_bytes: 4096,
        ..GridLimits::default()
    };
    let original = frame(1, 1, b"x");
    let mut cache = cache_with(&original, &limits);
    let large = frame(16, 32, b"synthetic");
    let tx = full_transaction(&large, 11, 1, &GridLimits::default()).unwrap();
    assert_eq!(
        cache.push(tx.messages[0].clone()),
        Err(GridError::LimitExceeded)
    );
    assert_eq!(&cache.current().unwrap().frame, &original);
}

#[test]
fn one_unacknowledged_transaction_coalesces_dirty_and_has_deadline() {
    let limits = GridLimits::default();
    let original = frame(2, 8, b"synthetic");
    let tx = full_transaction(&original, 1, 1, &limits).unwrap();
    let now = Instant::now();
    let mut outbox = DisplayOutbox::new(limits).unwrap();
    assert!(outbox.offer(tx.clone(), now).unwrap());
    assert!(!outbox.offer(tx, now).unwrap());
    assert_eq!(outbox.acknowledge(2, 1), Err(GridError::WrongSequence));
    assert!(outbox.pending().is_some());
    assert!(!outbox.timed_out(now + Duration::from_secs(9)));
    assert!(outbox.timed_out(now + ACK_TIMEOUT));
    assert!(outbox.acknowledge(1, 1).unwrap());
    assert!(outbox.pending().is_none());
}

#[test]
fn history_export_does_not_change_shared_offset_and_discloses_retention_limit() {
    let mut parser = vt100::Parser::new(2, 8, 20);
    parser.process(b"one\r\ntwo\r\nthree\r\nfour");
    parser.screen_mut().set_scrollback(1);
    let pane = pane_from_screen(3, 1, 4, 5, parser.screen()).unwrap();
    assert_eq!(parser.screen().scrollback(), 1);
    assert!(pane.history.available_rows > 0);
    let page =
        history_page_from_screen(1, &pane, parser.screen(), 2, 3, &GridLimits::default()).unwrap();
    assert_eq!(parser.screen().scrollback(), 1);
    assert_eq!(page.rows[0].cells[0].text, "o");
    assert_eq!(page.history_epoch, 5);
    let cluster = format!("e{}", "\u{301}".repeat(30));
    let mut long = vt100::Parser::new(1, 8, 0);
    long.process(cluster.as_bytes());
    let exported = pane_from_screen(3, 1, 1, 1, long.screen()).unwrap();
    assert_eq!(
        exported.row_data[0].cells[0].text,
        long.screen().cell(0, 0).unwrap().contents()
    );
    assert!(exported.row_data[0].cells[0].text.len() < cluster.len());
    assert!(exported.row_data[0].cells[0].text.len() <= 22);
}

#[test]
fn selection_expands_wide_pairs_preserves_combining_and_uses_vt_wrap() {
    let original = frame(2, 4, "中e\u{301}AB".as_bytes());
    let pane = &original.panes[0];
    assert_eq!(selection_text(pane, (0, 1), (0, 1)).unwrap(), "中");
    assert_eq!(
        selection_text(pane, (0, 0), (1, 0)).unwrap(),
        "中e\u{301}AB"
    );
    let hard = frame(2, 4, b"a\r\nb");
    assert_eq!(
        selection_text(&hard.panes[0], (0, 0), (1, 0)).unwrap(),
        "a   \nb"
    );
}

#[test]
fn paste_bytes_strips_embedded_end_marker() {
    let limits = GridLimits::default();
    let plain = paste_bytes("a\x1b[201~; rm -rf x", true, &limits).unwrap();
    assert_eq!(plain, b"\x1b[200~a; rm -rf x\x1b[201~");
    // removing one marker splices another out of the surrounding bytes
    let spliced = paste_bytes("a\x1b[20\x1b[201~1~b", true, &limits).unwrap();
    assert_eq!(spliced, b"\x1b[200~ab\x1b[201~");
    for out in [plain, spliced] {
        let s = String::from_utf8(out).unwrap();
        assert_eq!(s.matches("\x1b[201~").count(), 1);
        assert!(s.ends_with("\x1b[201~"));
    }
}

#[test]
fn unbracketed_paste_is_not_rewritten() {
    let limits = GridLimits::default();
    assert_eq!(
        paste_bytes("a\x1b[201~b\n", false, &limits).unwrap(),
        b"a\x1b[201~b\r"
    );
}

#[test]
fn exact_commit_paste_key_and_input_sequence_semantics() {
    let limits = GridLimits::default();
    let committed = "注音中e\u{301}\n";
    assert_eq!(
        committed_text_bytes(committed, &limits).unwrap(),
        committed.as_bytes()
    );
    assert_eq!(
        paste_bytes("a\r\nb\nc", true, &limits).unwrap(),
        b"\x1b[200~a\rb\rc\x1b[201~"
    );
    assert_eq!(
        key_bytes(TerminalKey::Up, KeyModifiers::default(), true).unwrap(),
        b"\x1bOA"
    );
    assert_eq!(
        key_bytes(
            TerminalKey::Left,
            KeyModifiers {
                control: true,
                ..KeyModifiers::default()
            },
            false
        )
        .unwrap(),
        b"\x1b[1;5D"
    );
    assert_eq!(
        key_bytes(TerminalKey::Character('中'), KeyModifiers::default(), false).unwrap(),
        "中".as_bytes()
    );
    assert_eq!(
        key_bytes(TerminalKey::Function(13), KeyModifiers::default(), false),
        Err(GridError::InvalidRequest)
    );
    let mut sequence = InputSequence::default();
    sequence.accept(1).unwrap();
    assert_eq!(sequence.accept(1), Err(GridError::WrongSequence));
    sequence.accept(3).unwrap();
    assert_eq!(sequence.accept(2), Err(GridError::WrongSequence));
    assert_eq!(
        committed_text_bytes(&"x".repeat(limits.max_text_bytes as usize + 1), &limits),
        Err(GridError::LimitExceeded)
    );
}

#[test]
fn pointer_any_motion_without_button_and_encoding_boundaries() {
    let mut modes = GridModes {
        mouse_protocol: MouseProtocol::AnyMotion,
        mouse_encoding: MouseEncoding::Sgr,
        ..GridModes::default()
    };
    assert_eq!(
        pointer_bytes(
            2,
            4,
            PointerButton::None,
            PointerKind::Move,
            KeyModifiers::default(),
            &modes
        )
        .unwrap(),
        b"\x1b[<35;5;3M"
    );
    assert_eq!(
        pointer_bytes(
            2,
            4,
            PointerButton::Left,
            PointerKind::Release,
            KeyModifiers::default(),
            &modes
        )
        .unwrap(),
        b"\x1b[<0;5;3m"
    );
    assert_eq!(
        pointer_bytes(
            2,
            4,
            PointerButton::None,
            PointerKind::Press,
            KeyModifiers::default(),
            &modes
        ),
        Err(GridError::InvalidRequest)
    );
    modes.mouse_protocol = MouseProtocol::ButtonMotion;
    assert!(
        pointer_bytes(
            2,
            4,
            PointerButton::None,
            PointerKind::Move,
            KeyModifiers::default(),
            &modes
        )
        .unwrap()
        .is_empty()
    );
    modes.mouse_encoding = MouseEncoding::Default;
    assert_eq!(
        pointer_bytes(
            2,
            222,
            PointerButton::Left,
            PointerKind::Press,
            KeyModifiers::default(),
            &modes
        )
        .unwrap(),
        vec![27, b'[', b'M', 32, 255, 35]
    );
    assert_eq!(
        pointer_bytes(
            2,
            223,
            PointerButton::Left,
            PointerKind::Press,
            KeyModifiers::default(),
            &modes
        ),
        Err(GridError::InvalidGeometry)
    );
    modes.mouse_encoding = MouseEncoding::Utf8;
    let utf8 = pointer_bytes(
        2,
        223,
        PointerButton::Left,
        PointerKind::Press,
        KeyModifiers::default(),
        &modes,
    )
    .unwrap();
    assert_eq!(&utf8[..4], b"\x1b[M ");
    assert_eq!(std::str::from_utf8(&utf8[4..]).unwrap(), "\u{100}#");
}

#[test]
fn pane_metadata_defaults_and_full_patch_commit_atomically() {
    let limits = GridLimits::default();
    let mut original = frame(2, 8, b"synthetic");
    let mut old_frame_json = serde_json::to_value(&original).unwrap();
    old_frame_json
        .as_object_mut()
        .unwrap()
        .remove("pane_metadata");
    let decoded: GridFrame = serde_json::from_value(old_frame_json).unwrap();
    assert!(decoded.pane_metadata.is_empty());
    let mut old_header_json = serde_json::to_value(original.header()).unwrap();
    old_header_json
        .as_object_mut()
        .unwrap()
        .remove("pane_metadata");
    let decoded: FrameHeader = serde_json::from_value(old_header_json).unwrap();
    assert!(decoded.pane_metadata.is_empty());

    original.pane_metadata = vec![PaneMeta {
        pane_id: 3,
        title: "合成代理".into(),
        agent: Some("codex".into()),
        state: PaneState::Working,
        autofocus: true,
    }];
    let mut cache = cache_with(&original, &limits);
    assert_eq!(&cache.current().unwrap().frame, &original);
    let mut next = original.clone();
    next.view_revision += 1;
    next.pane_metadata[0].state = PaneState::Done;
    next.pane_metadata[0].autofocus = false;
    let tx = patch_transaction(&original, &next, 10, 2, 1, &limits).unwrap();
    assert_eq!(
        tx.messages.len(),
        2,
        "metadata-only patch needs no cell chunk"
    );
    assert_eq!(cache.push(tx.messages[0].clone()).unwrap(), None);
    assert_eq!(&cache.current().unwrap().frame, &original);
    assert!(cache.push(tx.messages[1].clone()).unwrap().is_some());
    assert_eq!(&cache.current().unwrap().frame, &next);

    for (state, expected) in [
        (PaneState::Idle, "idle"),
        (PaneState::Working, "working"),
        (PaneState::Blocked, "blocked"),
        (PaneState::Done, "done"),
        (PaneState::Unknown, "unknown"),
    ] {
        assert_eq!(
            serde_json::to_value(state).unwrap(),
            serde_json::Value::String(expected.into())
        );
    }
}

#[test]
fn invalid_pane_metadata_rejects_at_header_and_retains_previous_frame() {
    let limits = GridLimits::default();
    let original = frame(2, 8, b"synthetic");
    let metadata = PaneMeta {
        pane_id: 3,
        title: "合成代理".into(),
        agent: Some("claude".into()),
        state: PaneState::Unknown,
        autofocus: false,
    };
    for (case, expected) in [
        (0, GridError::LimitExceeded),
        (1, GridError::InvalidRequest),
        (2, GridError::InvalidRequest),
        (3, GridError::InvalidRequest),
        (4, GridError::StaleTarget),
        (5, GridError::InvalidRequest),
        (6, GridError::LimitExceeded),
        (7, GridError::LimitExceeded),
    ] {
        let mut invalid = original.clone();
        invalid.pane_metadata = vec![metadata.clone()];
        match case {
            0 => invalid.pane_metadata[0].title = "x".repeat(MAX_METADATA_BYTES + 1),
            1 => invalid.pane_metadata[0].title = "escape\x1btitle".into(),
            2 => invalid.pane_metadata[0].agent = Some("claude\n".into()),
            3 => invalid.pane_metadata[0].agent = Some(String::new()),
            4 => invalid.pane_metadata[0].pane_id = 999,
            5 => invalid.pane_metadata.push(metadata.clone()),
            6 => invalid.pane_metadata = vec![metadata.clone(); usize::from(limits.max_panes) + 1],
            _ => invalid.pane_metadata[0].agent = Some("x".repeat(MAX_METADATA_BYTES + 1)),
        }
        assert_eq!(invalid.validate(&limits), Err(expected), "case {case}");
        let tx = full_transaction(&original, 11, 1, &limits).unwrap();
        let GridServerMessage::SnapshotBegin(mut begin) = tx.messages[0].clone() else {
            panic!("expected begin");
        };
        begin.frame.pane_metadata = invalid.pane_metadata;
        let mut cache = cache_with(&original, &limits);
        assert_eq!(
            cache.push(GridServerMessage::SnapshotBegin(begin)),
            Err(expected),
            "case {case}"
        );
        assert!(cache.is_stale());
        assert_eq!(&cache.current().unwrap().frame, &original);
    }
    let mut untitled = original;
    untitled.pane_metadata = vec![PaneMeta {
        title: String::new(),
        agent: None,
        ..metadata
    }];
    assert_eq!(untitled.validate(&limits), Ok(()));
}

#[test]
fn typed_action_resume_and_fixed_failure_codes_roundtrip_without_launch_fields() {
    for action in [
        GridAction::NewPane {
            pane_id: 3,
            profile: None,
            account: None,
        },
        GridAction::NewTab {
            workspace_id: 1,
            profile: None,
            account: None,
        },
        GridAction::Layout {
            pane_id: 3,
            name: "main-vertical".into(),
        },
        GridAction::SetAutoFocus {
            pane_id: 3,
            enabled: true,
        },
        GridAction::InvokeControl {
            revision: 1,
            id: "toolbar:4".into(),
            pane_id: 3,
            confirmed: false,
            input_seq: 2,
        },
        GridAction::SetCopyBuffer {
            text: "explicit selection".into(),
        },
        GridAction::ClosePane {
            pane_id: 3,
            confirmed: true,
        },
        GridAction::CloseTab {
            tab_id: 2,
            confirmed: true,
        },
        GridAction::ResizePane {
            tab_id: 2,
            pane_id: 3,
            other_pane_id: 4,
            dir: crate::layout::Dir::H,
            position: Some(37.5),
        },
        GridAction::ResizePane {
            tab_id: 2,
            pane_id: 3,
            other_pane_id: 4,
            dir: crate::layout::Dir::V,
            position: None,
        },
        GridAction::SwapPanes {
            pane_id: 3,
            other_pane_id: 4,
        },
    ] {
        let message = GridClientMessage::Action {
            request_id: 12,
            daemon_epoch: "synthetic-daemon".into(),
            action,
        };
        let mut wire = Vec::new();
        write_frame(&mut wire, &message, MAX_FRAME_BYTES).unwrap();
        let decoded: GridClientMessage = read_frame(&mut &wire[..], MAX_FRAME_BYTES).unwrap();
        assert_eq!(decoded, message);
        let json = serde_json::to_value(&message).unwrap();
        assert_eq!(json["type"], "action");
        assert!(json["action"].get("type").is_some());
        for field in ["command", "env", "executable", "argv"] {
            assert!(json.get(field).is_none());
            assert!(json["action"].get(field).is_none());
        }
    }
    let resume = GridClientMessage::Resume {
        request_id: 13,
        daemon_epoch: "synthetic-daemon".into(),
        session_key: "opaque-synthetic-key".into(),
        activation_nonce: 42,
        new_tab: true,
    };
    let mut wire = Vec::new();
    write_frame(&mut wire, &resume, MAX_FRAME_BYTES).unwrap();
    let decoded: GridClientMessage = read_frame(&mut &wire[..], MAX_FRAME_BYTES).unwrap();
    assert_eq!(decoded, resume);
    let json = serde_json::to_value(&resume).unwrap();
    assert_eq!(json["type"], "resume");
    assert_eq!(json.as_object().unwrap().len(), 6);
    assert_eq!(
        serde_json::to_value(GridError::ResumeUnavailable).unwrap(),
        "resume_unavailable"
    );
    assert_eq!(
        serde_json::to_value(GridError::SpawnFailed).unwrap(),
        "spawn_failed"
    );
}

#[test]
fn configured_controls_are_bounded_unique_and_roundtrip_without_commands() {
    let mut model = GridControls {
        next_attention: None,
        revision: 1,
        toolbar_visible: true,
        toolbar_fkeys: false,
        prefix: "C-b".into(),
        buttons: vec![GridControl {
            id: "toolbar:0".into(),
            key: "F1".into(),
            label: "hide".into(),
            label_zh_tw: "隱藏".into(),
            action: GridControlAction::SetToolbar { visible: false },
            confirmation: false,
        }],
        bindings: Vec::new(),
    };
    assert_eq!(model.validate(), Ok(()));
    let message = GridServerMessage::Controls(model.clone());
    let mut wire = Vec::new();
    write_frame(&mut wire, &message, MAX_FRAME_BYTES).unwrap();
    assert_eq!(
        read_frame::<GridServerMessage>(&mut &wire[..], MAX_FRAME_BYTES).unwrap(),
        message
    );
    let json = serde_json::to_string(&message).unwrap();
    assert!(!json.contains("command"));
    model.bindings.push(GridBinding {
        key: "x".into(),
        control: GridControl {
            id: "toolbar:0".into(),
            key: "x".into(),
            ..model.buttons[0].clone()
        },
    });
    assert_eq!(model.validate(), Err(GridError::InvalidRequest));
    model.bindings[0].control.id = "binding:0".into();
    assert_eq!(model.validate(), Ok(()));
    model.buttons[0].label = "x".repeat(257);
    assert_eq!(model.validate(), Err(GridError::LimitExceeded));
    model.buttons[0].label = "spoof\u{202e}".into();
    assert_eq!(model.validate(), Err(GridError::InvalidRequest));
    model.buttons.clear();
    model.bindings = vec![model.bindings[0].clone(); 257];
    assert_eq!(model.validate(), Err(GridError::LimitExceeded));
}

#[test]
fn fits_frame_measures_json_escaping_exactly() {
    let small = GridServerMessage::Clipboard(GridClipboard {
        pane_id: 1,
        text: "copied".into(),
    });
    assert!(fits_frame(&small, 1 << 20));
    // 200 000 U+0001 are 200 000 bytes of text but 1 200 000 bytes as JSON.
    let escaped = GridServerMessage::Clipboard(GridClipboard {
        pane_id: 1,
        text: "\u{1}".repeat(200_000),
    });
    assert!(!fits_frame(&escaped, 1 << 20));
    let mut out = Vec::new();
    assert!(write_frame(&mut out, &escaped, 1 << 20).is_err());
}

#[test]
fn strip_paste_end_is_linear_on_nested_markers() {
    let input = "\x1b[20".repeat(200_000) + &"1~".repeat(200_000);
    let start = std::time::Instant::now();
    let out = strip_paste_end(&input);
    assert!(out.is_empty());
    assert!(
        start.elapsed() < std::time::Duration::from_secs(2),
        "strip_paste_end took {:?}",
        start.elapsed()
    );
}
