# CrewDesk native GUI candidate — W1 handoff

Scope: source-only candidate in `src/desktop_ui.rs`, against the W1 grid DTO. The owner/lead integrates the dependency, binary, backend, daemon, and native lifecycle. The candidate has not been compiled or run here. No fake terminal frames, actual agent sessions, services, IPC, system settings, Cargo operations, or Git mutations were used.

## Boundary and implementation

`DesktopBackend::poll` is nonblocking; `send` carries typed actions, and `set_repaint_callback` lets the backend wake egui after publishing new state. The backend owns connection state, protocol validation, stable target and epoch checks, ordering/deduplication, resume nonces, and safe error/display strings. It must invoke the callback for asynchronous updates. `GuiState` contains only the latest atomic grid frame and already-sanitized sidebar metadata; initially no frame is present. The native window title is constant `CrewDesk`.

The candidate draws daemon-provided cells at fixed geometry, retaining authoritative widths and explicit colors, inverse/dim/italic/underline/bold; backgrounds precede glyphs so continuation cells do not cover wide leaders. It offers local revision/history-bound drag/copy, keyboard and paste dispatch to a stable grid target, local IME preedit/commit with cursor rectangle, sidebar sections with independent scrollers and a keyboard-adjustable divider, agent/tab selection, layouts, local pane zoom, theme/language/privacy controls and explicit quit confirmation. At narrow widths it projects the sidebar as a rail or a modal overlay. Pointer events are typed actions; terminal mouse reporting includes AnyMotion and Shift reserves selection. F6 returns keyboard focus from the terminal to the sidebar control. The widget names and split slider metadata are provided to egui's accessibility interface, but no screen-reader result is claimed. It uses Windows system font files with a bounded read and does not copy fonts into the repository. No timer or output polling loop was added; caret blink is disabled.

Composition is pinned to its daemon/pane/grid epoch. A changed target, hidden/unavailable caret, detached window focus or a sidebar overlay cancels it visibly and suppresses late terminal IME events until the OS reports IME disabled. Explicit tab and agent switching is refused during composition. Egui-winit 0.33.3 uses `IMEOutput.rect` for the native candidate area, so both that rect and `cursor_rect` are set to the thin terminal caret. This is source-level policy, not evidence of Windows IME behavior. GUI actions now include the protocol's typed `Pointer` action, including `PointerButton::None` for AnyMotion with no button held; backend/server capability and routing remain integration work.

## Evidence and remaining work

| Check | Status | Detail |
| --- | --- | --- |
| Rust formatting | PASS | `rustfmt --edition 2024 src/desktop_ui.rs` completed successfully. |
| Pure policy fixtures | NOT_RUN | Four in-module tests cover sidebar breakpoints, splitter clamps, mouse selection override, and IME target identity/caret visibility. Execution belongs to the lead's guarded workflow. |
| Build / clippy / tests | NOT_RUN | Explicitly reserved to lead's guarded workflow; syntax formatting is not a build. |
| Backend / daemon / live IPC | NOT_RUN | The trait is a boundary only; action delivery, capabilities and connection wakeups require integration. |
| Real GUI / rendering / selection / font shaping | NOT_RUN | Verify CJK TTC fallback, combining marks, colors, wide selection, window geometry and actual canvas layouts. |
| IME | NOT_RUN | Verify real Windows Bopomofo composition, focus changes, commit deduplication and candidate placement. The per-frame duplicate suppression needs practical validation and must not drop separately typed text. |
| Idle CPU | NOT_RUN | Measure four private panes and verify backend wakeups; no estimate is a result. |
| Accessibility / DPI / high contrast | NOT_RUN | Includes Narrator, keyboard navigation, actual OS scale and forced colors. |

This is a candidate, not final spec acceptance. Status details and localization use local strings, and persistence, full accessibility support and OS high-contrast handling are not implemented here. History action support depends on backend capabilities; selection is restricted to the current acknowledged pane revision and history epoch and is cleared on scrolling or changed state. Across-history selection/fetch is not implemented and the history status states this boundary. Confirm sizing authority is only sent for a foreground real native-size change and no feedback resize occurs on daemon updates. Real shared-focus changes, hidden caret, IME cancellation/late commit, and the full mouse-mode matrix require runtime validation. Rendering currently draws each cell individually; measure performance and evaluate attribute runs before deciding an optimization. GUI close detachment and quit-all semantics must be enforced and checked by the backend.

The lead must obtain a non-author review, repair findings, perform the guarded checks and actual UI/IME/CPU acceptance before treating the work as complete. All runtime and integration claims above are deliberately **NOT_RUN**.

## Confirmed review fixes — source handoff

- W1B-2: focused input target is independent of cursor visibility; keys, committed ordinary text, paste and selection copy remain eligible when the cursor is hidden. Composition and its native candidate rectangle still require a visible caret; late IME events stay suppressed after cancellation without suppressing ordinary keyboard input. A headless synthetic egui regression covers key, text, paste, copy and a suppressed late IME commit; **NOT_RUN** in this assignment.
- W1B-3: the layout menu iterates `layout::Preset::ALL` and sends `Preset::name()` for the five supported names. Zoom remains separate.
- W1B-5: backend agent rows retain typed `PaneState`; the UI maps it to core `Status`, selects glyph/color through resolved `Theme::status`, and localizes using `Presentation::word`. `run` now takes the caller's validated `ThemeCfg` as its third argument. No new daemon metadata or raw title source was introduced. A pure fixture covers both languages and ASCII glyph configuration; **NOT_RUN**.
- `desktop_backend::cancel` has the requested `SAFETY:` rationale on its borrowed per-connection handle.

Formatting is the only check performed for these fixes. The lead owns the affected non-author recheck and guarded build/tests; native GUI and Bopomofo remain **NOT_RUN** until observed.
