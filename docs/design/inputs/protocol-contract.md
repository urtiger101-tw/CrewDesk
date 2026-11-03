# CrewDesk grid transport proposal 1.0

**PROPOSED / unapproved**, CD-1-ARCH r1, author `/root/cd_arch`, base `a56b20d22ca88ed13ad1c8427b989092502dfa5a`. This is a NEW native GUI client contract. Existing TUI length-prefixed JSON and `crew-json-lines-v1` remain wire-compatible. There is no existing IPC v4 handshake (`src/proto.rs:1,54-86`; `src/bridge.rs:79-86`); CRL v4 is unrelated. No messages below have been implemented or tested.

## Transport, negotiation and bounds

Use the same **validated private CrewDesk endpoint**, default `crewdesk-<user>.sock`, and existing u32-LE byte-length JSON framing. Add distinct tags: `Command::AttachGrid(GridHello)` inside existing ClientMsg::Hello; subsequent `ClientMsg::Grid(GridClientMessage)` and `ServerMsg::Grid(GridServerMessage)`. A GUI stream never receives ANSI Output; old TUI streams never receive Grid tags. Old daemons reject/disconnect the unknown attach tag: GUI reports incompatibility and does not try legacy attach, ANSI replay, another socket or an original Crew daemon.

`GridHello` includes protocol `crewdesk-grid`, versions `[{major:1,minor:0}]`, requested optional capabilities, client viewport, optional workspace_id+expected_daemon_epoch, `create:false`, client locale/theme preference and receive limits. No arbitrary environment/file paths are accepted in hello. Server chooses a mutually supported major and highest compatible minor, then sends Welcome **before any snapshot**. Required capabilities absent = structured `unsupported_capability` then disconnect. Unknown optional fields may be ignored; unknown message types may not mutate state. Breaking interpretation changes require a new major; additive optional fields/features require minor+capability negotiation.

Welcome fields: selected protocol/version, daemon_epoch, connection-scoped client_id, enabled capabilities, limits, terminal engine/version, supported cell attributes/modes, `focus_model:"shared"`, `resize_policy:"last-explicit-foreground"`. Epoch is daemon-lifetime identity; stable workspace/tab/pane IDs are meaningful only with that epoch. Every request includes request_id; every reply echoes it. A reconnect gets a new client_id/subscription and full snapshot; pending input is not retried automatically.

Proposed v1 hard ceilings (lead may revise before freeze, not silently at runtime): 1 MiB framed JSON, 512 columns × 256 rows per pane, 16 subscribed panes, 256 UTF-8 bytes per cell string, 256 KiB committed text/paste per operation, 256 history rows/page, one outstanding history request/pane. Raw wire length is validated **before allocation** in the GUI path; old TUI reader keeps its existing 64 MiB policy. Client/server use the lower negotiated frame limit. Oversize/invalid input returns `limit_exceeded`/`invalid_request` before mutation; no silent text truncation. A single row exceeding the frame budget is sent as bounded contiguous cell spans.

Per GUI subscription: at most 8 MiB pending outbound bytes and 32 MiB full-transaction staging. Initial full transaction crossing staging cap returns `limit_exceeded` with supported-size guidance; it does not allocate indefinitely. Fulls and diffs are chunked, each <=frame ceiling. Queue admission never blocks the State lock. Metadata has bounded strings/collections and no transcript/tool-output payloads. No remote/WebSocket/server discovery is introduced.

## DTOs and cell invariants

```text
GridCell {
  text: string,                 // exact retained UTF-8; base + combining scalars
  width: 0 | 1 | 2,             // 0=continuation, never an independent glyph
  fg: Default | Indexed(u8) | Rgb(u8,u8,u8),
  bg: Default | Indexed(u8) | Rgb(u8,u8,u8),
  attrs: {bold,dim,italic,underline,inverse}: bool
}
GridRow { row:u16, wrapped:bool, cells:[GridCell; cols] }
Cursor { row:u16, col:u16, visible:bool, shape:"block", blink:bool }
Modes { alternate_screen,application_cursor,application_keypad,bracketed_paste,
        mouse_protocol:"none|press|press-release|button-motion|any-motion",
        mouse_encoding:"default|utf8|sgr" }
PaneGrid { pane_id, grid_epoch:u64, revision:u64, rows,cols,
           cursor,modes, history:{epoch:u64,available_rows:u32}, row_data }
```

Coordinates are zero-based pane content cells, rows before columns where named, not native-window pixels. Blank cell has `text:""`, width1; the renderer paints its background and advances one cell. A width2 leader is followed in the same row by width0 with empty text; standalone width0 or right-edge width2 is invalid. The daemon's width is authoritative: client may not recompute width from font/Unicode versions. Preserve empty cells, fg/bg defaults and each retained combining scalar exactly; do not normalize Unicode, join rows or discard continuation cells. Selection expands to whole wide pairs and copies leader text once. `wrapped` is the VT row flag, not the heuristic in the CLI plain-text reader (`src/api/pane/read.rs:105-111`); expose any optional ConPTY hard-wrap heuristic separately, never overwrite the flag.

Version 1 describes the **supported vt100 attribute set**, not all xterm SGR. Unsupported strike/blink/invisible/underline variants/hyperlinks are not fabricated. Cursor shape is client block policy because current vt100 export gives only position/visibility; blink is client preference, not a claimed parsed DECSCUSR value. Welcome advertises these limits. Retained vt100 cell payload is capped internally at 22 bytes (`vt100-0.16.2/src/cell.rs:4,55-58`); the transport's larger cap does not restore characters the engine already dropped. Full arbitrary grapheme retention is a separate engine gate/ADR, not a transport promise.

Adapter copies live cells from a cloned vt100 Screen with scrollback=0; clone/set_scrollback APIs exist (`vt100-0.16.2/src/screen.rs:54-55,105-114,489-584`). Never export `render::Cell` as the public DTO: it is resolved/color-composited TUI chrome state (`src/render/mod.rs:42-50`). GUI resolves Default against the semantic terminal theme and applies inverse consistently; theme changes do not alter VT contents or width.

## Atomic snapshots, diffs and resynchronization

One ordered display stream per subscription. Each transaction has `{stream_id, seq:u64, base_seq:Option<u64>, daemon_epoch, view_revision}`. Seq increases monotonically; initial full has base_seq=null. Metadata and geometry changes are committed with associated pane changes under the same view revision. SnapshotBegin/Chunk/End form one transaction; do not display or ACK a partial transaction. SnapshotEnd gives expected pane/cell counts. Stage a complete validated result, then swap it into the render cache atomically.

`Full` transaction: workspace/tab metadata, active shared pane, canonical content rectangles, each subscribed PaneGrid (including blank and continuation cells), effective viewport, focus/autofocus state. Optional pane string fields are bounded title/agent/status metadata only. `Patch` transaction names base_seq equal to the last **applied** transaction, and carries pane revisions plus changed contiguous spans `{row,col,cells}`, changed row-wrap flags, cursor/modes/history metadata, and explicit pane-added/removed/layout updates. Spans are disjoint and in bounds. Applying old/new spans must include **both halves** of every changed wide pair; cursor-only or metadata-only transactions are legal.

Daemon may coalesce multiple unseen VT changes into one patch against the last applied baseline; intermediate display frames are expendable, input is not. Client ACKs applied_seq. Allow one unacknowledged transaction; while it is in flight retain dirty markers, not a growing chain of diffs. Next patch is generated against the acknowledged baseline. No diff is sent against an unacknowledged cell state.

On seq/base mismatch, malformed wide pair, unknown grid_epoch, unexpected size or partial stream EOF: discard staged data, retain previous frame marked stale, disable pane-directed input until target identity/state is refreshed, request `Resync {last_applied_seq,reason}`. Server sends a new stream_id Full. VT reset/resize/alternate-screen replacement increments grid_epoch and requires a full pane replacement; it never applies old-size spans. Snapshot timeout/disconnect cannot apply half a frame.

Concrete slow-client case: a GUI freezes while a pane emits output. Its bounded queue must not stall the TUI/other clients or grow without limit. On exceeding queue/ACK deadline, drop that GUI's pending display work, send ResyncRequired when writable, and require Full; if no ACK within 10 s, detach the stream. Close only that client, keep daemon/panes. Output DTO creation/diff computation and socket write occur outside the State lock after a bounded immutable capture. The timeout/limits are proposed policy values requiring integration review.

Every command result includes its observed `view_revision` and stable pane/workspace IDs. Input targeting checks epoch+pane existence under the mutation lock; it does not rely on a stale GUI list index. Server errors include code/request_id and a bounded human message; never terminal contents, complete argv/environment or transcript text.

## Scrollback and selection

GUI scrollback is per-client view state, independent of `Pane.copy` and vt100's current TUI offset. `SetScroll {pane_id,offset_from_live_rows}` requests a bounded history view; server captures a **clone** and adjusts only the clone. Zero means follow live; positive values show earlier output, cursor hidden. App output does not snap the view back; explicit committed input returns that client's view to live after target validation. Alternate-screen scrolling routes to app mouse/key behavior or returns no history; it never invents a scrollback buffer.

`HistoryPage {pane_id,history_epoch,offset_from_live_rows,count<=256}` returns rows with the same cells/width/attrs/wrap schema plus `actual_offset`, available_rows and a pane revision. Each page is atomic at its observed revision. A history page is not silently merged into a newer selection. New output/eviction/resize/reset invalidates history_epoch conservatively; stale page/selection gets `history_changed`, UI refreshes with no mixed-row copy. vt100 lacks stable line IDs; v1 does not fabricate persistent IDs. Frozen history can temporarily lag live output while selection is active; indicate pending output and refresh when selection ends.

Selection is local and copies only cells present in one acknowledged view/page revision. For selection spanning unloaded history, fetch bounded pages from the same history_epoch; change invalidates the operation with an explicit retry notice. No request loads all 10,000 default history rows automatically (`src/config.rs:103`). Clipboard write is a native explicit user action; selection/copy does not emit OSC52 to other clients or modify the daemon's shared copy state.

## Input, focus, resize and desktop semantics

| Message | Required semantics |
|---|---|
| TextCommit {pane_id,text,input_seq} | Ordered exact UTF-8 committed text once via checked PTY write; no per-character synthetic key conversion; no Enter unless the committed text actually contains it. IME preedit is local only. |
| Key {pane_id,key,modifiers,repeat,input_seq} | Named key enum and explicit modifiers, not crossterm serialization as a public GUI contract. Daemon uses existing keys encoder and application-cursor mode. Key/text dedup belongs at toolkit boundary. |
| Paste {pane_id,text,input_seq} | Reuse checked paste/bracketed-paste and existing newline normalization (`src/server.rs:1156-1194`). It is distinct from IME commit. |
| Pointer {pane_id,row,col,button,kind,modifiers} | Pane-local cell coordinates; app modes encoded by daemon. Native selection consumes drag unless explicit app-mouse mode; Shift selection override documented by UX. UI chrome clicks are not terminal mouse bytes. |
| Composition {active,pane_id} | Prevent this client's autofocus change while composition is active; retain local preedit across output/redraw/resize. If shared focus changes elsewhere, keep original composition target pinned and require valid epoch/pane before commit; do not redirect it to another agent. Pane deletion cancels composition visibly. |
| SelectPane / SelectTab / SelectWorkspace | Stable IDs and epoch, validate target and use existing daemon shared focus/attention machinery. No local-only focus claim while keys go to another pane. |
| ResizeViewport {cols,rows,foreground,request_id} | Native body-cell budget excludes GUI sidebar/tab/toolbar pixels; server applies existing layout tree with native content insets. Zero/minimized sizes do not resize PTY. Return effective rectangles/sizes + new view_revision then full affected grids. |
| Detach | Close GUI subscription only. Closing native window invokes Detach; never KillServer. |
| QuitAll {expected_epoch,explicit_confirmation} | Separately explicit user action mapped to private CrewDesk daemon shutdown only. Never invoked as reconnect/close/error recovery. |

`input_seq` is monotonically increasing per connection; duplicate/stale IDs are rejected, not replayed. Input replies distinguish delivered, rejected and delivery_uncertain (partial/write failure). Do not claim remote app execution/consumption from successful pipe write. Reconnect never retries an uncertain commit/paste/resume automatically.

Multi-client policy deliberately preserves current shared focus/resize authority. Explicit GUI selection changes shared active pane/tab; TUI updates through its existing output. A TUI Event::Resize remains accepted with its current semantics; most recent explicit foreground resize (TUI event or GUI request) determines canonical PTY cells. Background/minimized GUI never sends resize. Followers fit/clip/pad the canonical grid locally and show effective dimensions; receiving different geometry must not trigger a reciprocal resize request. A subsequent real window-size gesture can take size authority. A new GUI does not silently resize an attached workspace before its initial view is known. No exclusive controller lease is added.

Implementation boundary: keep original TUI chrome/inset calculation for a TUI-sizing event; new native content sizing uses extracted shared Node layout, without drawing TUI chrome. Each client keeps its own viewport/projection. On mixed-client geometry, TUI compositor clips/pads actual canonical pane grids to its own terminal dimensions; it must not access cells outside the authoritative pane size or change PTY size while merely rendering. The original single-TUI dimensions, keys and output tags remain regression fixtures. This is an explicit small layout/projection extension, not an assertion that the current code already has per-client sizes (`src/input/mod.rs:48-56`; `src/server.rs:263-343,945-975,2002-2008`).

## Resume request boundary

Use the UX session-index adapter's validated opaque record/source fingerprint plus activation_nonce, destination new pane/new tab and observed daemon epoch. No shell text, arbitrary executable, title or tool-output content in the request. Revalidate bounded source identity/cwd/ID at activation; source may have changed since indexing. The daemon adapter constructs a Native launch plan using a trusted installed native executable and typed argv; same nonce+epoch returns the original result, never a second pane. A lost result is `delivery_uncertain`; UI refreshes panes/nonce outcome, not blind launch retry.

Claude plan: binary claude, `--resume ID`; Codex: binary codex, `resume ID -C CWD`; OpenCode: binary opencode, `--session ID`; all use verified OS cwd. Only a verified native `.exe` target is initially supported on Windows. Standard npm `.cmd`/`.ps1` entry points trigger bounded **active package-native resolution** using allowlisted package identities, installed-version/platform metadata and fixed native executable locations (Codex `@openai/codex-win32-x64/vendor/.../bin/codex.exe`; OpenCode `opencode-windows-x64/bin/opencode.exe` or active package bin/opencode.exe). No wrapper is executed; no recursive backup/staging search or session-supplied program is accepted. Unknown layouts without a verified direct target return resume_unavailable, with no cmd/PowerShell quoting fallback. Detailed path containment, version checks, direct-spawn interface and synthetic resolver/injection/argv tests are in architecture.md; source fields and session ID grammar belong to the UX contract.

## Required executable fixtures and status

1. Legacy TUI byte-framing/serde/API and JSON bridge fixtures still pass; GUI attach to unsupported daemon fails without fallback. Version mismatch/capability negotiation/oversize header reject before allocation.
2. Snapshot/chunk/patch roundtrip preserves every cell/color/attribute/combining scalar/width/wrap/mode/cursor. Include dim, blanks, indexed/default/RGB, CJK, combining accents, narrow/wide overwrites at both halves and right-edge resize; long clusters disclose the engine cap.
3. Reordered, missing, repeated, wrong-base, wrong-epoch and EOF chunks never partially apply; one resync recovers. Simulated slow GUI does not block another client and stays within queue/staging ceilings.
4. Two clients: GUI scroll/copy does not change TUI offset; shared focus/attention remains consistent; composition does not cross pane target; last explicit resize wins without feedback; TUI-only layout unchanged; detach keeps private children alive.
5. Commit/paste/key fixtures record exact bytes, no duplicate IME text, bracketed mode and repeat modifiers; deleted/stale pane rejects input; uncertain input is never resent on reconnect.
6. Namespace fake-I/O fixtures assert zero original connect/probe/read/write/stop calls for inherited CREW_* or forbidden CREWDESK overrides; original-path sentinel hashes unchanged. All tests use unique private APPDATA/socket/config/state and synthetic data.
7. Resume argv-echo fixtures verify exact arguments/cwd and one activation, with malicious IDs/cwds, quotes/trailing slash/CJK, wrapper-only discovery, stale source and unavailable native executable. No actual agent launch is needed.

Current status: source basis **PASS** (read-only inspection); every proposed protocol/input/namespace/resume fixture **NOT_RUN**; native IME/performance **NOT_RUN**; approval and independent review **NOT_RUN**. Next owner: lead for reconciliation/freeze, then protocol/desktop implementers after Claude review. No engineering test result is inferred from this document.

## Review148 amendment — lead CD-SPEC-2

New product CLI/daemon is crewdesk-cli.exe; GUI only launches that verified sibling. Child PATH starts at package bin. After clearing inherited original control values, reinstall CREW_SOCKET=crewdesk-guard-<user>.sock (never a CrewDesk server endpoint). A package refusal-only crew.exe guard blocks accidental bare legacy calls; all CrewDesk skills/docs use crewdesk-cli. Never strip the guard in nested plugin/build/env_clear boundaries. Test fake original-named executables privately, asserting zero crew-* connections/listens. Source facts about old Crew naming above remain historical. The authoritative spec defines guardian probes and endpoint/data/exe protection across restarts; fixed PIDs are not identity. All executable safety acceptance is still NOT_RUN.
