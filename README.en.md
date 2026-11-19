# CrewDesk

`crewdesk-cli` is a legacy compatibility alias for `crewdesk-hub`; use `crewdesk-hub` in new scripts.

The optional [Luna Decision layer](docs/team/automation/luna-decision.md) provides model/effort routing, skill selection, retrieval, memory advice and context compression. `crewdesk-hub decision` defaults to local rules and works without Node, Luna or an API key. The orchestrator can opt in through `router.luna`.

CrewDesk is a Windows-first native desktop workspace designed for coding agent teams. Derived from the [Crew](https://github.com/urtiger101-tw/Crew) project, it preserves the complete Git development history and the [MIT License](LICENSE). CrewDesk evolves as a completely new native client, engineered for high performance, low latency, strong process isolation, and multi-agent coordination.

[繁體中文說明文件](README.md)

Documentation index: [docs/README.md](docs/README.md)

Use `crewdesk-hub.exe` for scripts, agents and command-line access; `crewdesk.exe` opens the desktop. Keep `crewdesk.exe`, `crewdesk-hub.exe`, the `crewdesk-cli.exe` compatibility alias and the `crew.exe` refusal guard from the same build together. See [Hub CLI, TLS pairing and manual firewall setup](docs/crewdesk-hub.md).

---

> Product principles: Build tools for humans first, with AI agents as flexible collaborators. See [docs/principles.md](docs/principles.md).

## Current Status Note

Based on the 2026-11-03 W1 milestone verification record:
- **Safety Foundation & Core Tests**: The core security architecture (W1-A Safety Foundation), process tree lifecycle governance, private namespace isolation, and portable core passed 672 Windows native tests and 662 Linux/WSL integration tests. The code has been committed and pushed to the private CrewDesk repository at commit `0bad2ff`.
- **Pending Acceptance**: Full native GUI runtime acceptance, live Windows Bopomofo/IME candidate window placement verification, 4-pane idle CPU benchmark (< 2%), and local ZIP/Inno Setup packaging remain pending formal validation (NOT_RUN). This document accurately describes the implemented software architecture and operating specifications.

---

## Core Architecture

### 1. Windows-First Native GUI with Architectural Decoupling
The CrewDesk GUI is built with pure Rust (powered by [AcmeUI-Native](https://github.com/stevenke1981/AcmeUI-Native): wgpu rendering with a CPU software fallback, a dark glass-and-metal semantic theme, shell modules under `src/desktop_acme/`), rather than a Web, Electron, or Tauri wrapper:
- **Separation of Concerns**: The authoritative daemon owns ConPTY process management, VT100 terminal parsing, agent detection, pane layouts, and global state. The native GUI acts purely as a client presentation front-end, handling pixel projection, font shaping, local text selection, and session navigation. The GUI never parses a second PTY.
- **Nonblocking Communication**: The GUI communicates with the daemon via the strongly typed `crewdesk-grid` 1.0 length-prefixed JSON protocol (maximum frame size 1 MiB, atomic Begin/Chunk/End transaction lifecycle). Updates are delivered asynchronously; the GUI repaints on changed state or user input. Frame rate and idle CPU acceptance are measured separately.

### 2. Strict Private Namespace Hard Isolation
CrewDesk enforces strict isolation from legacy Crew instances to prevent collision during development and production testing:
- **Communication Endpoints**: Uses dedicated `crewdesk-*` named pipes on Windows or Unix Domain Sockets on Linux.
- **Storage Roots**: Configuration, state, and user preferences reside under the Windows roaming directory `APPDATA/crewdesk` (or `~/.config/crewdesk` on Linux; explicit `CREWDESK_HOME`, `CREWDESK_CONFIG` and `CREWDESK_STATE` overrides are supported).
- **Environment Variables**: Reads only `CREWDESK_*` prefixed variables. Inherited control variables are cleared for children; an intentional unserved `CREW_SOCKET=crewdesk-guard-<user>.sock` prevents legacy default discovery.
- **Refusal Guard (`crew.exe`)**: The packaged `crew.exe` binary is a refusal-only compatibility guard. Invocations of legacy `crew` commands are intercepted and refused with an actionable message directing users to `crewdesk-hub`.

### 3. Cross-Platform Portability
- **Windows**: Primary target, leveraging native ConPTY, DirectX 12 hardware acceleration, and Windows system fonts.
- **Linux / WSL**: Fully supports portable server core, CLI commands, and session indexing adapters.

---

## Sidebar Architecture

CrewDesk features a vertically split left sidebar that seamlessly integrates active terminal agents with persistent conversation history:

### 1. Dual-Section Layout
- **Upper Section: Active Agents**:
  - Dynamically lists terminal panes exposed by the current tab snapshot.
  - Displays agent status (Idle / Working / Blocked / Done), pane identifier (`#pane_id`), and agent glyphs.
  - Features an AutoFocus (AF) toggle button.
  - Clicking an agent focuses that pane and automatically dismisses modal overlays.
- **Lower Section: Recent Conversations**:
  - Aggregates historical sessions from supported local AI agent stores.
  - Includes a real-time search field to filter conversations by title, project path, or agent name.
  - Supports single-click resume into one new pane, or launching into a dedicated "New tab".

### 2. Expanded, Rail and Hidden
The sidebar has three modes, switched by hand and remembered in the preferences:
- **Expanded**: the full 280 DIP sidebar.
- **Rail (52 DIP)**: an icon strip. `»` at the top expands it; below it come the agents in the sidebar's order (agent letter in the agent colour plus a state dot; the focused pane is highlighted and hovering shows "agent name · state"). Click one to focus that pane. When they do not all fit a "+N" chip expands the sidebar. Settings sits at the bottom. Recent conversations and layout buttons are not shown in the rail.
- **Hidden**: fully hidden, so the terminal grid uses the whole width.
- Switching: the titlebar ◧ button or `Ctrl+Shift+B` (Expanded <-> Rail; Hidden returns to Expanded), the `«` at the top right of the sidebar (collapse to the rail), and "Hide sidebar" / "Show sidebar" in the `⋯` menu.

### 3. Vertical Section Divider
- A draggable splitter separates the Agents and Recent conversations sections.
- Supports smooth mouse dragging, as well as keyboard navigation (`ArrowUp` / `ArrowDown`, `Shift` for coarse adjustments, and `Home` / `End` to maximize either section).

---

## Session Indexing & Safe Resume

CrewDesk includes an asynchronous, pure read-only session indexer (`crates/crewdesk-sessions`) designed to parse local AI agent stores safely off the UI thread:

### 1. Supported Agent Formats
- **Claude Code**: Parses project JSONL stores (`~/.claude/projects/<sanitized-cwd>/<UUID>.jsonl`), prioritizing SDK-standard `summary` records and explicit `customTitle` definitions.
- **OpenAI Codex**: Parses rollout session streams (`$CODEX_HOME/sessions/.../rollout-*.jsonl`), extracting `session_meta` and user prompt titles while filtering tool calls.
- **OpenCode**: Reads SQLite database schemas (`session` in v1.19.3, `session_v2` in dev); legacy storage files are unsupported. Active WAL stores currently report unavailable rather than asserting an immutable live read.

### 2. Title Sanitization & Privacy Redaction
- **Length Bounds**: Titles are capped at 100 Unicode grapheme clusters on a single line; whitespace runs are normalized to single spaces.
- **Secret Redaction**: Proactively masks Bearer tokens, API keys, private key blocks, and authorization headers before truncation. Ambiguous or unstructured blobs fallback safely to `Conversation / 對話`.
- **Privacy Mode**: A dedicated "Privacy" checkbox in the toolbar immediately masks titles across the interface to generic labels, safeguarding sensitive prompts during screenshares.

### 3. Typed Safe Resume Specification
Resume execution follows a strict multi-layer security model:
1. **Pure Metadata Parsing**: All newly parsed session entries carry an initial resume status of `PendingValidation`. The parser cannot authorize process execution.
2. **Activation Verification**: Upon explicit user activation, the system re-validates preconditions: local target working directory exists, native executable is resolved, and installed binary matches the store profile.
3. **Inert Argument Vectors**: Arguments are passed as individual array elements (e.g. `["claude", "--resume", "<id>"]`), never composed into a shell string, eliminating shell injection vulnerabilities.
4. **Deleted CWD Guard (Review148 L2)**: If a recorded project directory has been deleted before activation, CrewDesk marks the session `Unavailable(MissingCwd)` and executes **zero process/pane launches**, refusing any fallback to application roots or user homes.

---

## Window Lifecycle: Detach vs. Quit All

CrewDesk enforces clear process separation between client windows and background daemons:

- **Window Close Button (`X`) = Detach**:
  Closing the desktop window sends a `Detach` message and disconnects the GUI client. The background daemon and all running agent panes continue executing uninterrupted. Re-launching `crewdesk` instantly reconnects to the active workspace.
- **Quit All (`QuitAll`)**:
  To cleanly shut down the entire workspace, navigate to "More → Quit all…". A confirmation dialog appears:
  > "Quit all? This closes the private CrewDesk daemon and its panes."
  
  Upon explicit confirmation, the client sends an authorized `QuitAll` action, gracefully terminating all child panes and shutting down the daemon process.

---

## Controls, Themes & Internationalization

### 1. Multi-Language Support
- The user interface natively supports Traditional Chinese (Taiwan, `zh-TW`) and English (`en`).
- Click the "**繁中**" / "**EN**" button in the toolbar to toggle languages instantly. Default language is detected from client locale.

### 2. Theme Appearance
- **Desktop Chrome**: One-click toggle between "Dark" and "Light" visual themes.
- **Terminal Palette**: Backend configurations support terminal presets including `studio`, `aurora`, `terminal`, `dark`, `light`, and `mono`.

### 3. Keyboard Navigation & Input Handling
- **Focus Toggle (`F6`)**: Moves focus from the terminal to sidebar navigation. Use Tab or click to return to the terminal.
- **Local Text Selection**: Holding `Shift` while dragging forces local terminal text selection, even when panes run full application mouse reporting protocols.
- **IME Composition Safety**: Local IME candidate placement aligns with the active cursor rectangle. If the focused pane changes or the cursor disappears, composition is safely cancelled to prevent orphaned input.

---

## Quick Command Reference

### 1. Launching Native Desktop GUI
```powershell
# Build and run the native Windows GUI desktop
cargo run --bin crewdesk
```

### 2. Launching Command Line Client (CLI)
```powershell
# Run the interactive CLI client or attach to the active daemon
cargo run --bin crewdesk-hub

# Or attach via installed binary
crewdesk-hub attach
```

### 3. Common Management Commands
```powershell
# List active windows and panes
crewdesk-hub list-windows

# Split the current pane horizontally
crewdesk-hub split-window -h

# Configure sidebar placement (supports left | right)
crewdesk-hub set sidebar-side left
```

### 4. Legacy Compatibility Interception
```powershell
# Invoking legacy command names will refuse and direct users:
crew
# Exits with code 2 and directs callers to crewdesk-hub.
```

---

## License & Attribution

CrewDesk is licensed under the [MIT License](LICENSE) and is currently developed in a private repository.

This project inherits its terminal multiplexing foundations and multi-agent workflow architecture from [Crew](https://github.com/urtiger101-tw/Crew). The original copyright and license are retained.
