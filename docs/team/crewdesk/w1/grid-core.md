# W1/W2 portable grid core handoff

Author: `/root/cd_grid_core`, GPT-6.1 Sol xhigh. Author worktree: `D:/CrewDesk-w1-grid`; assigned base: `579f96d`. Sole product write: `src/desktop_protocol.rs`. This handoff is the only other authored file. Root owns module registration, existing wire tags, server/backend integration, Cargo, final validation, and acceptance. Other authors' files were not changed.

Status: source implementation and synthetic test source **DONE**. After root's explicit follow-up authorization, direct installed Rust 1.96.1 `rustfmt --edition 2024 src/desktop_protocol.rs` completed with exit 0 (**PASS** formatting operation; not a compiler/test check). Build, clippy, test execution, WSL, native GUI, live IPC, original Crew runtime interaction, service changes, and Git mutation **NOT_RUN**. Independent review **NOT_RUN** by this author; root must obtain nonauthor review. No actual session content was read or embedded.

## Integration contract

Export `desktop_protocol` from the library. Add distinct `Command::AttachGrid(GridHello)`, `ClientMsg::Grid(GridClientMessage)`, and `ServerMsg::Grid(GridServerMessage)` at the root-owned existing protocol boundary. Preserve every existing TUI tag/serialization path and its existing framing limit. There is no ANSI replay fallback.

`negotiate(&GridHello, daemon_epoch, client_id, supported_capabilities)` returns `GridWelcome`. Supply only capabilities actually wired by the server; the W1 spike can support `full` plus its implemented input/resize subset. Required unsupported capabilities reject; optional unsupported capabilities are omitted. The chosen version is `crewdesk-grid` 1.0. Welcome advertises actual vt100 0.16.2 attributes/modes, shared focus, and last explicit foreground resize. The GUI must receive Welcome before display transactions.

`read_frame` / `write_frame` implement bounded u32-LE JSON. Read validates the length before allocating or reading a body. Write serializes into a bounded writer before emitting any frame bytes. All GUI frames are at most 1 MiB; transaction generation reserves 64 bytes for the enclosing Grid wire tag. Root must use the bounded reader for GUI attach and subsequent GUI reads, including the initial hello boundary; routing through the old 64 MiB reader first does not establish this property.

`GridFrame` holds daemon epoch, view revision, viewport, bounded workspaces/tabs/pane metadata, shared active IDs/focus, canonical per-pane rectangles, and `PaneGrid` values. IDs are portable u64. `PaneGrid` contains pane/grid epoch/revision, rows/cols, cursor/modes/history, and exact ordered `GridRow`/`GridCell` values. Default/indexed/RGB colors and bold/dim/italic/underline/inverse are preserved. Geometry validation requires one rectangle per subscribed pane, matching pane dimensions, contained in the viewport, with no overlap within one tab.

`pane_from_screen(pane_id, grid_epoch, revision, history_epoch, &vt100::Screen)` clones the screen, returns to live view only on that clone, and copies retained text, width, attributes, row wraps, cursor and modes. It observes available history through another offset on the clone. The shared TUI/copy offset is untouched. `cursor.col == cols` is a real vt100 deferred-wrap state and is preserved; native caret painting must clamp locally and must not index a cell with that column. Cursor block shape and disabled blink are explicit client policy, not parsed DECSCUSR state.

`history_page_from_screen` clones a captured screen and exports a bounded atomic page. Root must validate the requested grid/history epoch against the same immutable capture, enforce one outstanding history request per pane, and route the resulting `HistoryPage` outside the display transaction assembler. Oversized atomic pages return `LimitExceeded`; request fewer rows rather than truncating. History-page integration and stable frozen selection across pages remain W2 integration work.

## Atomic transactions and bounds

`full_transaction(&GridFrame, stream_id, seq, &GridLimits)` produces a `DisplayTransaction`. A Full uses a new nonzero stream ID and seq 1. `patch_transaction(previous_acknowledged_frame, next_frame, stream_id, seq, base_seq, limits)` requires the same daemon lifetime, seq=base+1, and nondecreasing view/pane revisions. Resize or alternate-screen replacement requires a new grid epoch and complete pane replacement. Pane additions/removals are explicit in Begin. Row differences include both old and new wide pairs; row-wrap-only, cursor-only and other metadata-only changes are legal.

Begin declares all bounded geometry and metadata without cell data. Chunks contain ordered, nonoverlapping contiguous spans and explicit wrap flags. A row may be split at valid old/new wide-pair boundaries when it exceeds a negotiated frame budget. End declares exact chunk, pane and transmitted-cell counts. Full pane replacements must cover every cell, including blanks and width-0 continuations, and every row wrap flag.

`TransactionAssembler::new(daemon_epoch, limits)` validates the connection limits. `push(GridServerMessage)` accepts display transaction messages and `ResyncRequired` only; Welcome/Reply/HistoryPage belong to the backend routing layer. It returns `Some(AppliedTransaction {stream_id,seq})` only after End validation and an atomic swap. `current()` returns the last acknowledged renderable `AppliedFrame`; `is_stale()` controls pane-directed input availability. Any wrong sequence/base/epoch/geometry, malformed wide pair, repeated/reordered/missing chunk, or incomplete transaction discards staging, preserves the previous frame, and marks it stale. `resync_request(request_id, reason)` builds the recovery request. Call `finish_eof()` on disconnect or an incomplete transaction deadline. Recovery is a Full on a new stream.

Default ceilings are 512 columns × 256 rows per pane, 16 subscribed panes, 256 bytes/cell, 256 KiB commit/paste, 256 rows/history request, 1 MiB/frame, 8 MiB pending display, and 32 MiB staging. Limits may be reduced at hello. Staging admission includes structural cell/coverage/metadata cost, copied baseline wire cost for patches, and received transaction bytes; it checks header-derived memory before allocating declared row grids. Large combinations within the independent geometry maxima can still exceed total byte ceilings and return `LimitExceeded`; no claim is made that all maxima fit together. These are transport/staging accounting ceilings, not a measured process-RSS bound.

`DisplayOutbox` admits one unacknowledged transaction. A second offer coalesces to a dirty mark and returns false; it does not queue another chain. ACK mismatch retains pending work. A valid `acknowledge(stream_id,seq)` returns whether a newer capture is required. Keep the acknowledged baseline outside this helper and advance it only on the valid ACK. `timed_out(now)` becomes true at 10 seconds; `discard_for_resync()` clears pending display and retains dirty state. Root owns actual nonblocking queue admission/socket writes, resync scheduling and per-client detach. Never write a slow GUI socket while holding shared daemon state.

## Input and local selection

`GridClientMessage` defines explicit TextCommit, Paste, Key, Pointer, Composition, focus/viewport/history commands, ACK/resync/detach and separately confirmed QuitAll. Pane-directed messages carry `GridTarget {daemon_epoch,pane_id,grid_epoch}`. Root validates target existence/epoch under its mutation lock and uses checked writes; this DTO module neither touches a PTY nor changes shared focus. Preedit has no wire-text message. Composition pins a target and is control state only.

`committed_text_bytes` preserves exact UTF-8 and adds no Enter. `paste_bytes` retains existing Crew newline normalization and optional bracketed paste. `key_bytes` supplies portable named-key encoding using the retained CLI xterm policy. `InputSequence::accept` rejects duplicate/stale sequences; consume a sequence before its checked write after target validation, including uncertain delivery, and do not retry it automatically after reconnect. `pointer_bytes` handles supported tracking modes and default/UTF8/SGR encodings after root validates target and coordinates. `PointerButton::None` represents movement with no button for AnyMotion; irrelevant event kinds emit no bytes, and unrepresentable legacy coordinates reject rather than wrap. Encoding semantics were checked against the primary [xterm control-sequence specification](https://invisible-island.net/xterm/ctlseqs/ctlseqs.html#h3-Mouse-Tracking). Server command dispatch remains root-owned.

`selection_text` copies an inclusive local cell range from one validated acknowledged pane. It expands either wide half to the pair, emits leader text once, retains combining scalars and blank cells, and joins lines only when the VT row wrap flag says so. GUI selection ownership, clipboard write and cross-page epoch checks belong to the native client integration.

## Synthetic regression source

Eighteen `#[test]` cases are present, all **NOT_RUN** here:

- version/required capability/optional capability negotiation and disallowed legacy create;
- oversize length rejected before body read, short frame EOF, and no partial write on serialization overflow;
- CJK + combining exact text, widths, five attributes, all color kinds, terminal modes, wrap and deferred-wrap cursor;
- negotiated small-frame chunking, blanks/continuations, and atomic End-only display;
- maximum-width rows with worst-case escaped 256-byte cell text below the frame cap;
- wide overwrite patches plus metadata/cursor-only transactions;
- missing/reordered/repeated chunks, bad base, daemon/grid epoch mismatch, retain-frame and new-stream resync;
- partial EOF, half-wide patch and overlapping spans;
- resize/alternate-screen epoch requirements and full pane replacement;
- staging-cap rejection from Begin before grid allocation;
- one-unack transaction, dirty coalescing, invalid ACK retention and 10-second deadline;
- cloned history export preserving shared offset and explicit vt100 retained-cluster loss;
- wide/combining/wrapped/hard-line local selection;
- exact commit, normalized bracketed paste, named keys, byte limit and duplicate input sequence rejection.
- no-button AnyMotion, tracking-mode filtering, SGR release and default/UTF8 coordinate encoding boundaries.
- backward-compatible missing pane metadata, exact PaneState serialization and atomic metadata-only patches;
- pane metadata cardinality, unique/existing ID, byte/control-character validation and previous-frame retention on invalid Begin;
- typed Action/Resume framing roundtrips and fixed-safe resume/spawn error codes.

Root acceptance must run applicable isolated Windows fmt/clippy/tests and portable WSL core gates, followed by the required nonauthor review. Native Bopomofo, cursor candidate geometry, mixed TUI/GUI sizing, real slow-client socket behavior, CPU scheduling and actual clipboard remain **NOT_RUN** integration evidence; pure DTO tests do not prove them. Attribute-run compression is not implemented or advertised; W2 still owes its measured minor-version size/CPU evaluation. The known vt100 retained-cell limit remains visible: transport preserves what the engine retained and cannot restore dropped combining input.

## Authorized unreleased v1 metadata/action extension

The lead requested one bounded extension after copying the original frozen source. The exact additional API is:

```rust
pub enum PaneState { Idle, Working, Blocked, Done, Unknown }
pub struct PaneMeta {
    pub pane_id: u64,
    pub title: String,
    pub agent: Option<String>,
    pub state: PaneState,
    pub autofocus: bool,
}
// Both GridFrame and FrameHeader:
#[serde(default)]
pub pane_metadata: Vec<PaneMeta>

pub enum GridAction {
    NewPane { pane_id: u64 },
    NewTab { workspace_id: u64 },
    Layout { pane_id: u64, name: String },
    SetAutoFocus { pane_id: u64, enabled: bool },
}
// Additional GridClientMessage variants:
Action { request_id: u64, daemon_epoch: String, action: GridAction }
Resume {
    request_id: u64,
    daemon_epoch: String,
    session_key: String,
    activation_nonce: u64,
    new_tab: bool,
}
```

PaneState uses snake_case and defaults to Unknown. Pane metadata may be absent, empty, or a subset of subscribed panes; each supplied pane ID must exist and appear only once. Cardinality is at most the negotiated max_panes. Titles may be empty; title and optional agent each have a 256 UTF-8 byte ceiling and reject Unicode control characters. A present agent must be nonempty. Full and patch Begin carry this metadata, staging accounts for both metadata copies, and the assembler changes it only at successful End, including metadata-only transactions. An invalid declaration preserves the previous frame and marks it stale. No terminal output or transcript is part of PaneMeta.

GridAction uses internally tagged snake_case JSON (`{"type":"new_pane","pane_id":3}`, `new_tab`, `layout`, `set_auto_focus`). Outer client tags are `action` and `resume`; existing tags, including QuitAll, are unchanged. These variants contain no executable, argv, environment or command fields. The server owns daemon epoch and stable target checks, bounded known-layout-name validation, bounded opaque session-key lookup/revalidation, native resume resolution, nonce consumption/idempotency and checked delivery classification before mutation. DTO availability alone does not authorize or advertise those operations.

At the server author's request, GridError adds fixed-safe `ResumeUnavailable` and `SpawnFailed` variants, serialized as `resume_unavailable` and `spawn_failed`; do not replace these with raw process/path/session-content errors. `negotiate` remains caller-driven: server/backend agreed candidate capability names are `new_pane`, `new_tab`, `layout`, `autofocus`, `resume`, `quit_all`. Each is enabled only when requested and actually supported. This extension remains a source-only unreleased v1 candidate; runtime action/resume behavior and all eighteen test executions are **NOT_RUN** by this author.
