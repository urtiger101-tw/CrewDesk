# W3 toolbar protocol contract (frozen, implemented source)

Lead freeze verified against `toolbar-freeze.md`, SHA-256
`786E4577B280AA4C8C266298541D763B1B8F74144F18E699C2C7265EA6BFF967`.

Scope: source-only changes in `desktop_protocol.rs`, `desktop_backend.rs`, and
`server/desktop.rs`; UI owner adds the GUI-facing fields/actions below. Existing
grid transactions, input receipts, legacy TUI connections, and daemon isolation
remain unchanged. No dependency additions or worker Cargo/runtime execution.

## Frozen interface

Negotiate one optional `controls` capability. Add a separate bounded
`GridServerMessage::Controls(GridControls)` message, sent before the first
snapshot and when the current configured controls change. This avoids adding
metadata to every grid cell transaction and preserves old full-only peers.

```rust
pub struct GridControls {
    pub revision: u64, // fingerprint of this exact published configuration/model
    pub toolbar_visible: bool,
    pub toolbar_fkeys: bool,
    pub prefix: String, // existing normalized commands::key_name form
    pub buttons: Vec<GridControl>, // existing toolbar_items order, at most 12
    pub bindings: Vec<GridBinding>, // current State.bindings, at most 256
}
pub struct GridControl {
    pub id: String, // opaque; toolbar:N or binding:normalized-key, no command text
    pub key: String, // existing F-key chip (toolbar) or normalized bound key
    pub label: String, // existing English toolbar_items label
    pub label_zh_tw: String, // existing zh-TW toolbar_items label
    pub action: GridControlAction,
    pub confirmation: bool,
}
pub struct GridBinding { pub key: String, pub control: GridControl }
pub enum GridControlAction {
    Core,
    ToggleToolbar,
    SetToolbar { visible: bool },
    Copy { page_up: bool },
    Choose { windows_only: bool },
    ToggleSidebar,
    Detach,
    Unavailable { reason: String },
}
```

All strings are sanitized bounded display metadata, each at most 256 bytes;
controls are at most 12 buttons and 256 bindings. Prefix and binding key strings
use existing `commands::key_name` conventions, avoiding a second normalization
scheme. A model that cannot satisfy these bounds rejects with `LimitExceeded`
instead of silently dropping configured bindings. `revision` uses a stable
fingerprint of the source configuration/commands plus rendered metadata, not
the terminal-output view revision. Raw configured command strings stay server
side. Paired English/zh-TW labels permit the existing live GUI language switch;
toolbar_items is reused for both locales through a lead-owned render export.
Custom configured labels are identical in both fields. ASCII/theme resolution
follows the configured theme.

Add `GridAction::InvokeControl { revision, id, pane_id, confirmed, input_seq }` under
`controls`. Server re-resolves the ID from current `State.bindings` or the
current toolbar command, verifies the model revision and active target pane,
and parses the server-owned command. Only `Core` controls invoke daemon work;
local actions are rejected on this mutation endpoint. Backend assigns the existing
monotonic input_seq; after validation and before mutation the server consumes it
using the same per-subscription InputSequence, including daemon paste-buffer.
No automatic generation,
macro replay, command-text transport, or synthetic TUI Client is introduced.
Destructive controls carry `confirmation=true` even if bare kill-pane was
configured; execution requires `confirmed=true` and the original target still
active. Window/session/server kills remain unavailable through this extension;
QuitAll keeps its existing separate explicit private-daemon confirmation.

Add `GridAction::SetCopyBuffer { text }`, capability `controls`, for an explicit
GUI copy only. Bound text by negotiated max_text_bytes; do not enter Pane.copy
or modify parser scrollback. `paste-buffer` reads daemon State.buffer, uses the
existing bounded input writer, sequence acceptance and delivery receipt path,
and never substitutes the OS clipboard.

UI owner adds `GuiState.controls: Option<Arc<GridControls>>` and
`GuiAction::InvokeControl { revision: u64, id: String, pane_id: u64,
confirmed: bool }`, `GuiAction::SetCopyBuffer { text: String }`.
Backend validates current capability/model, ID/confirmation and target before
queueing; local controls remain GUI-only. GUI handles all configured buttons,
including currently hidden ones in overflow, using the published semantic
action. Unavailable controls expose their bounded reason and never queue work.

## Command compatibility and canonical behavior

The native Core resolver directly uses existing state operations for plain or
configured new-window/split-window (H/V, including server-owned configured
command), zoom/unzoom, next/last/directional pane, tab selection/next/previous,
layout/next-layout, autofocus, pane resize/swap, window reorder, paste-buffer,
and confirmed pane close. Local Copy, Choose, toolbar/sidebar and Detach use the
semantic variants. Other commands remain visible as Unavailable with a reason;
they must not be silently treated as terminal keys or automatically executed.
This maintains all bindings already supported by the native API and extends
the existing common default bindings without serializing Cmd or duplicating
each command as a public protocol variant. Lead may narrow the core allowlist
explicitly before freeze; input/config mutations and provider operations are
outside this toolbar extension.

GUI zoom is the canonical window.zoomed toggle, including unzoom when only the
daemon's zoomed pane is in the frame. No extra zoom state is required for the
toggle. F6 remains the configured next-pane default; chrome focus navigation
must use a different explicit GUI gesture.

Direct F1 without Ctrl/Alt always toggles GUI toolbar (Shift allowed, matching
plain_key). Direct F2..F12 require GUI toolbar shown and toolbar_fkeys, require
empty modifiers, and use the configured item index. Prefix key enters a GUI-local
pending prefix state; repeated prefix forwards the configured prefix bytes to
the active terminal. Escape cancels. The second key first checks current
explicit binding metadata, then (only when toolbar shown and modifiers empty) configured Fn item;
toolbar_fkeys does not gate this fallback. Unbound prefix sequences produce a
visible notice. Other terminal input retains the current key/text paths.

## Validation handoff

Candidate source tests: bounded/duplicate control rejection; no command text in
wire metadata; locale/config/F-key ordering; stale configuration and pane target;
local actions rejected server-side; confirmation denial; H/V and canonical zoom
semantics; prefix explicit-binding precedence and toolbar_fkeys separation;
explicit buffer copy preserving parser/copy state; paste receipt and size bound.
Lead owns actual synthetic Windows/WSL test execution and nonauthor review.

## Implemented source and compatibility inventory

The exact frozen DTOs and GUI actions above are implemented in the three owned
Rust files. The `controls` capability is optional. The connection publishes a
validated model before its first snapshot and after changes; existing full-only
peers receive no extra message. The configuration fingerprint includes raw
server-owned commands without exporting them and excludes terminal view changes.
Core invocation checks current configuration, active pane, acknowledged grid,
capability, explicit confirmation and input sequence. Daemon paste-buffer uses
the existing checked writer and delivery receipt path. Explicit SetCopyBuffer
only changes State.buffer; it leaves parser scrollback and Pane.copy untouched.

All twelve default toolbar actions have native semantics. These default prefix
bindings remain present as Unavailable descriptors under the initial frozen
allowlist:

| Keys | Existing command |
|---|---|
| Tab, BTab, a | next-attention / next-attention -p |
| (, ) | switch-client -p / switch-client -n |
| & | confirm-before kill-window |
| : | command-prompt |
| , | rename-window |
| $ | rename-session |
| r | source-file |
| R | resume-pane |
| ? | list-keys |

Aurora's effective table additionally maps `n` to next-attention and `b` to
toggle-workspace-tree; these also remain Unavailable. Its `N` (next-window) and
`B` (toggle-sidebar) are supported. Configured commands outside the allowlist
are visible with the same bounded reason. No recognized binding is converted
into child application input as a fallback.

Source regression candidates are included for protocol bounds/duplicate IDs,
roundtrip/no command field, exact supported/unsupported binding inventory,
custom labels and launch-text privacy, capability/configuration/pane/confirmation
rejection, canonical unzoom/zoom, independent local copy buffer, and bounded
daemon paste with sequence rejection and delivery receipt. Backend source tests
also cover pre-queue validation. Tests have not been executed by this author.

Status: source IMPLEMENTED; rustfmt PASS; Cargo/tests/runtime/IPC/real-account
NOT_RUN by this source-only author. Lead owns integration, gates and nonauthor
review. No Git mutations.
