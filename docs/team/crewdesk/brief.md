# CrewDesk shared brief — CD-0 / CD-1

Owner request: Crew log146, 2026-11-03. Lead Codex. Scope XL; spec before implementation. Base Crew main a56b20d22ca88ed13ad1c8427b989092502dfa5a. D:/CrewDesk is a full-history --no-hardlinks clone; origin is only https://github.com/urtiger101-tw/CrewDesk.git. New GitHub repo was explicitly authorized, created PRIVATE, and verified. No initial push yet.

## Definition of done

Build a Windows-first NATIVE Rust GUI crewdesk.exe, no Node/WebView/Tauri. Retain crew CLI/daemon and core ConPTY/VT/detection/layout/attention behavior. GUI is a NEW CLIENT, not a TUI renderer fork. LEFT resizable/collapsible sidebar split vertically: Agents top, Recent conversations bottom. Main tabs/windows/panes with presets, toolbar, themes and zh-TW/en. Read-only bounded per-agent session index; safe resume into new pane/tab. Single instance, DPI/window persistence, icon, clipboard/selection, IME cursor candidate positioning/Bopomofo retention, close=detach; explicit quit-all. TUI gains sidebar-side left|right (Crew compatibility right, CrewDesk left). Private runtime/package/installer, bundled ConPTY/OpenConsole, zip+SHA256, docs/screenshots. No public release.

## Review148 amendments (authoritative over original intake wording)

CLI/daemon is crewdesk-cli.exe, GUI crewdesk.exe. Children prepend verified package bin and retain a reserved CREW_SOCKET=crewdesk-guard-<user>.sock after clearing inherited original control values. Package crew.exe is a refusal-only compatibility guard, not a daemon/CLI. All CrewDesk skills/docs use crewdesk-cli. A private fake original-named executable proves zero crew-* connections; no live endpoint is a test target.

Protected identity is crew-eda.sock plus roaming/local crew data roots and original release exe tree, never a fixed PID. Before/after every Windows test, the original CLI performs read-only non-autostart doctor probes; changed/absent pid+start+exe fails the run and blocks further runtime tests. First fix profile-bearing fixtures, explicit plugin/catalog/inbox isolation and unsafe PID/PPID tree cleanup. The earlier baseline has passing test results but did not prove protected-daemon survival. Reboot/restart replaces PIDs and requires a new observation. No CrewDesk daemon tests run against live crew-eda.sock.

Review148 permits W1 once the H1/M1 delta and new hashes are reported in149; no second full spec review is required. M2 reactive repaint and L1 attribute-run evaluation/L2 deleted-cwd fixture are W1/W2 acceptance. Owner's later order makes OpenCode an extra bounded synthetic-fixtures worker in its own worktree; Claude is pinged only for blockers or H1 delta.

## Hard boundaries

- Do not modify D:/Crew source, protected crew-eda.sock, roaming/local crew data roots, original release exe tree, or original panes. No CrewDesk command may connect to the original namespace or inherit CREW_* as configuration. No real agent prompts, paid service, global auth/config changes, or push to Crew. Only explicit existing CRL peer notification may use the original relay; no runtime-control commands on it.
- CrewDesk defaults MUST be crewdesk-* sockets, APPDATA/crewdesk config+state, CREWDESK_* env. No implicit legacy migration into/from Crew. Tests use unique private endpoints, HOME/state/config and synthetic fixture content. Namespace split has executable tests, including inherited CREW_* and forbidden original socket/paths.
- Retain full Git history and LICENSE/NOTICE. Remove only copied Crew-specific nonproduct collab logs, with a dropped-files inventory; preserve product docs. Do not copy untracked D:/Crew data, runtime, caches, credentials, or user session content.
- No new dependency installation/source change before stack decision+license evidence and Claude spec review. Research only from primary/official sources. Dependencies are authorized after those gates.
- One owner per file; one author worktree. Workers no git add/commit/checkout/reset/stash/push or Cargo/dependency mutations. Lead owns integration and git. No reviewer chains. Host max5 slots including lead; design3+lead fits owner max6.

## Contracts to freeze before W1

Lead integrates docs/design/crewdesk-spec.md, versioned grid/diff protocol, session index API/sidebar model, architecture ADR/license notes, acceptance and wave task table. Three separate design instances: solution architect, UX designer, UI designer. GPT-6.1 Sol xhigh and GPT-6.1 Terra xhigh as project requires; report unavailability, no substitutions. Claude reviews SPEC-READY in log147 before implementation waves.

## Work plan / owners

CD-0 lead: bootstrap/repo/baseline/freeze contracts. Baseline unchanged clone required Rust fmt, clippy -D warnings, cargo test --locked running with private HOME/socket/state/config; CI/release/installer extras tracked separately, do not pretend required Rust gates are full hosted CI.
CD-1 architect: existing IPC/VT/grid suitability, official toolkit/license comparison (custom winit+wgpu, egui/eframe, Slint, simpler alternatives), recommended stack and protocol contract, no product writes.
CD-1 UX: primary flows/state/resume/privacy/keyboard/desktop interactions and session index API contract; synthetic data only.
CD-1 UI: adapt existing Crew semantic theme/i18n tokens to native desktop sidebar/tab/pane layout; dimensions, component states, visual acceptance and wireframes, no product writes.
W1 after spec review: namespace lead + bounded session-index library + TUI-left + private-daemon GUI spike (input/IME/CPU evidence).
W2: GUI protocol/grid/input/IME/selection/clipboard/tab/pane/layout integration.
W3: Agents/Recent panels/splitter, safe resume, attention indicator, themes/i18n.
W4: desktop integration/installer/bundle/local artifacts/docs/screenshots; two final rounds code and security/privacy, fix affected behavior.

## Acceptance evidence

Each wave Windows fmt/clippy -D warnings/cargo test --locked + nonauthor0CRITICAL/HIGH; WSL Ubuntu-24.04 build/tests for portable core. Screenshots1920x1080 and1280x720, both light/dark and zh-TW/en; real GUI Bopomofo test; CPU idle<2% with4private panes. Metrics must be measured, not estimates. Synthetic session fixtures cover malformed/huge/old formats; no real transcript in repo/log. Report PASS/FAIL/BLOCKED/NOT_RUN precisely. Original failures preserved.

Lead owns local commits (urtiger101-tw <urtiger101@gmail.com>), checked adjacent Codex(GPT-6.1) + ClaudeOpus5.5 trailers. Normal CrewDesk pushes only after gates + nonauthor0CRIT/HIGH. No force, release publication, public visibility, or production runtime changes. Per-wave append Crew log147 and wake Claude through the explicitly requested CRL relay; spec review must arrive before W1. All task state/artifacts stay in CrewDesk/worktrees (not global workflow package).
