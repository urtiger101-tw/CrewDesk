# CrewDesk documentation index

Start here. Every document is placed in one of three tiers so you can tell a current contract from history. Code and tests win over any document; the wire truth is the [`crates/crewdesk-proto`](../crates/crewdesk-proto) crate.

Agents: read tier 1 only, and prefer [crewdesk-cli.md](crewdesk-cli.md) plus [skills/crewdesk/SKILL.md](../skills/crewdesk/SKILL.md).

## 1. Authoritative (current contract)

| Document | What it covers |
|---|---|
| [crewdesk-cli.md](crewdesk-cli.md) | Full CLI reference: binaries, command map, output contract, exit codes, error codes |
| [crewdesk-hub.md](crewdesk-hub.md) | Hub CLI/daemon, isolation (`CREWDESK_*`, private sockets) |
| [principles.md](principles.md) | Product principles: human first, agent friendly |
| [accounts.md](accounts.md) | Accounts: separate tool sign-ins per pane, and what Windows can and cannot isolate |
| [agent-injection.md](agent-injection.md) | Per-session hooks, MCP server and skill for Claude Code, Codex, agy |
| [agent-detection.md](agent-detection.md) | Process-based agent kind hints |
| [automation.md](automation.md) | Workspace/Git isolation, orchestrator, workflow, decision commands |
| [inbox.md](inbox.md) | Durable peer messages |
| [plugins.md](plugins.md) | Plugin marketplace and explicit actions (its smoke/installer examples are historical) |
| [metadata.md](metadata.md), [metadata-display.md](metadata-display.md) | Display metadata, tokens, templates |
| [ssh-federation.md](ssh-federation.md) | SSH machines and federation (validation examples are historical) |
| [workspace-move.md](workspace-move.md) | Workspace ordering and live tab transfer |
| [codex-subagents.md](codex-subagents.md) | Codex subagent floats |
| [herdr-parity.md](herdr-parity.md) | Feature comparison with Herdr, pinned to a 2026-10 upstream commit; a snapshot, not a live spec |
| [../skills/crewdesk/SKILL.md](../skills/crewdesk/SKILL.md) | The agent-facing pane orchestration skill (embedded into the binary) |
| [../crates/crewdesk-proto](../crates/crewdesk-proto) | Wire formats shared by hub and desktop |

## 2. Design reference (read against the code)

| Document | Status |
|---|---|
| [design/crewdesk-spec.md](design/crewdesk-spec.md) | CD-SPEC-2; partly superseded by shipped behavior. Useful for intent and boundaries |
| [design/hub-state-actor.md](design/hub-state-actor.md) | Analysis; concluded the actor migration is not justified yet |
| [design/crew-car.md](design/crew-car.md), [design/crew-car/](design/crew-car) | Collaborative agent runtime; P0 schemas frozen, P1-P2 implemented in `src/collab/`, P3-P5 deferred. Partly superseded by the code |

## 3. Historical, not a contract

| Path | Notes |
|---|---|
| [windows-install.md](windows-install.md), [local-validation.md](local-validation.md) | Original Crew procedures; not CrewDesk installers or validation recipes |
| [design/inputs/](design/inputs), [design/concepts/](design/concepts), [design/slint-shell.md](design/slint-shell.md) | Early design inputs and the superseded Slint shell |
| [plans/](plans) | Dated implementation plans |
| [releases/](releases) | Release notes of past versions (see also CHANGELOG.md) |
| [collab/](collab) | Past cross-agent collaboration records |
| [team/](team) | Team reports and task logs. Exceptions that are live: [team/automation/](team/automation) and [team/roadmap/](team/roadmap) |

## Build and gates

| Step | Command |
|---|---|
| Toolchain | `cargo +1.96.1-x86_64-pc-windows-msvc ...` (the GNU host fails `build.rs`) |
| Format | `cargo fmt --all --check` |
| Lint | `cargo clippy --locked --workspace --all-targets -- -D warnings` |
| Build | `cargo build --locked --bins` (build before integration tests) |
| Test | `cargo test --locked --workspace` |

Tests must run with a private `CREWDESK_HOME`, socket and config, never against a live hub. See the "Private CrewDesk test environment" step in [.github/workflows/pr-gate.yml](../.github/workflows/pr-gate.yml) for the exact isolation variables.
