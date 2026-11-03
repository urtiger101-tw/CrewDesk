# CrewDesk dispatch plan and acceptance map

Owner146 and review148. Lead Codex integrates, fixes and validates. H1/M1 spec delta is recorded in149, then W1 may start without another full review under148. Maximum concurrent actors5 including lead, within owner maximum6. Each author has a separate worktree; a scope is cooperative, not an OS sandbox. Workers do not mutate Git/Cargo manifests/lockfiles. Source base a56b20d22ca88ed13ad1c8427b989092502dfa5a. Existing Crew permits only explicit CRL notifications and read-only guardian probes, never test control/input.

## Current task board

| Task | Owner / worktree | Exclusive writes | Depends on | Exit evidence |
|---|---|---|---|---|
| CD-0 bootstrap | lead / D:/CrewDesk | repo setup, docs/team/crewdesk, copied nonproduct relay deletion |146|private repo verified; full history/LICENSE retained; dropped115 inventory; baseline receipts|
| CD-1 architecture | cd_arch / D:/CrewDesk-design-architecture (Sol xhigh) |docs/design/inputs/architecture.md,protocol-contract.md|brief|official sources/licenses, actual wire/VT boundaries and feasible toolkit recommendation|
| CD-1 UX | cd_ux / D:/CrewDesk-design-ux (Terra xhigh)|docs/design/inputs/ux.md,session-index-contract.md|brief|all3 source-backed session adapters, safe argv/resume, keyboard/IME/error/privacy acceptance|
| CD-1 UI | cd_ui / D:/CrewDesk-design-ui (Sol xhigh)|docs/design/inputs/ui.md,tokens.json,crewdesk-wireframe.svg|brief, actual theme|mapped native semantic tokens/states, resolutions/DPI and documentary wireframe|
| CD-SPEC freeze | lead / D:/CrewDesk |docs/design/crewdesk-spec.md, frozen contracts copied serially|three designs|artifact hashes, contradictions resolved, SPEC-READY log147|
| CD-SPEC review |Claude (nonauthor)|external CRL review only|frozen spec|explicit spec review received before W1; findings returned to lead|

## Implementation waves after spec review

W1 first establishes H1/M1 safety and reusable contracts. Lead owns distinct crewdesk-cli.exe, sibling launch, package-PATH/refusal-only crew.exe guard, inherited CREW_SOCKET guard after child env clearing, all CrewDesk skill/docs command names, brand/ipc/persist/root manifests/public exports and typed native spawn. Before runtime tests, establish the before/after protected-daemon guardian, profile-free private fixtures, explicit plugin/catalog/inbox paths and handle/birth-identity-safe process cleanup; no raw unvalidated taskkill /T. Then freeze/cut product author worktrees. TUI owner receives assigned config/sidebar/layout files only after namespace edits; GUI owner new desktop module only. Session implementation owner excludes OpenCode's fixtures directory. Three bounded engineering workers at most; compilation does not pass real private grid/IME acceptance.

Owner-authorized extra OpenCode worker (existing DeepSeek V4.1 Flash max, no model changes) has one independent worktree and exclusive crates/crewdesk-sessions/tests/fixtures/** ownership for synthetic fixture data/expected metadata only. No source/manifests/Git/runtime/real transcript writes or reads. Brief via dedicated CRL; lead wakes the identified OpenCode pane, reviews and integrates the files. This data-only task may proceed from the original base because no product interface/source files overlap.

W2 completes negotiated grid snapshot/diffs/resize/focus/input and native renderer/selection/clipboard. Protocol serializer/server integration and GUI rendering are separately owned behind frozen transport structs; shared structs/main exports are lead-owned and changed serially. Preserve existing TUI wire tags and behavior. New GUI is not an ANSI-to-TUI renderer fork or a second PTY process owner. Safe direct process argv is integrated before any recent-session resume.

W3 integrates sidebar Agents(top)/Recent(bottom), splitter, stable focus/search/debounce/unsupported-store feedback, single+bulk resume confirmation, attention indicator and both themes/languages. Session index reads user stores only at user-requested GUI runtime; test data are synthetic and no real transcript/credential enters repository or logs.

W4 integrates single instance/DPI/window placement/icon/Start menu, optional autostart off, close=detach and explicit confirmed quit-all of private CrewDesk only. New installer identifiers and runtime namespace precede lifecycle tests. Build local installer/zip/SHA256 with bundled ConPTY/OpenConsole; no release publication. Produce zh-TW/en README, CHANGELOG and actual screenshots. Two required final independent rounds: code/integration first, security/privacy+session index second. Findings return directly to lead/author, no reviewer chains or repeating unchanged review.

## Acceptance IDs

|ID|Acceptance|Required proof|
|---|---|---|
|A0|full-history private fork, retained license, exact dropped inventory|Git base/remote/private visibility/licensehash/counts|
|A1|crewdesk-cli.exe distinct; private crewdesk-* socket/data; package PATH; CREW_SOCKET inert guard; no original fallback|private fake original-named crew.exe records zero crew-* connect/listen; package refusal stub and nested env_clear/plugin cases; forbidden original path/socket sentinels unchanged. Protection is crew-eda.sock + APPDATA/crew + LOCALAPPDATA/crew + original exe tree. Every Windows test has read-only doctor before/after pid+started_at+exe, fails on change/absence and stops later tests; never target the live endpoint with test operations|
|A2|GUI new native Rust client; existing TUI works|native artifact, actual private daemon grid/input, backward-compatible TUI integration|
|A3|Agents top/Recent bottom left sidebar, resizable/collapsible|actual screenshots/click/keyboard/empty/error/stale states and splitter/focus tests|
|A4|3 bounded read-only adapters and typed safe resume|synthetic modern/legacy/malformed/huge/timeout SQLite+JSONL fixtures; no tool/secret leak, exact argv/cwd fake-spawn tests|
|A5|Chinese input, font fallback and terminal semantics|real GUI Bopomofo composition/commit/candidate-position acceptance and CJK/combining fixture; screenshots, no real agent prompts|
|A6|themes/languages/DPI/windows/panes/layout|actual1920x1080+1280x720 light/dark zh-TW/en screenshots,200%DPI/narrow behavior and persistent reopen|
|A7|CPU idle<2% with4private panes; reactive repaint only|no continuous redraw; changed grid/input/IME/timer only; cursor blink off or<=2Hz and suspended unfocused/minimized; unchanged index poll has zero repaint; measured process/system CPU, no estimated PASS|
|A8|detach vs confirmed quit-all, single instance, packaging isolated|private process lifecycle+installer/shortcut tests, runtime DLL loaded path and hashes|
|A9|eachwave local gates/nonauthor, two final rounds|pinned1.96.1 fmt/clippy-Dwarnings/testlocked Windows, WSLbuild/tests portablecore, explicit NOT_RUN outside scope|
|A10|identity+push/report authorization|urtiger101-tw author, adjacent final Codex+Claude trailers, git parsing/GitHub authors, normal CrewDesk-only push, perwave147+peerwake|

No public repository/release, no paid service, no upstreamCrew push/restart/pane operations. GUI dependencies follow official source/license decision and Claude spec review; no blanket new-dependency prohibition beyond those owner gates. Packaging is a local artifact; hosted CI and official live agent/provider use stay NOT_RUN unless later separately authorized.
