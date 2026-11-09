# Real hub/profile menu and host badges

Plan: use the released host/menu/model locations to project real GuiState hubs/profiles into the existing new-tab drawing, dispatch the chosen hub/profile, and project a remote HostBadge. Preserve caption drawing, pointer routing, CloseTab, IME and Enter-cancels behavior. Use existing host tests and final default-feature checks.

Implemented: NewTabMenu::from_hubs emits each hub's default shell and actual profiles, preserves local:default when there is no local hub, and disables unavailable/disconnected rows. Runtime no longer uses placeholder agents; placeholder remains cfg(test) for existing menu fixtures. Host validates the selected row is currently enabled, switches hub when needed, then sends NewTabWith for profile/remote entries; local:default keeps legacy NewTab. Remote active tabs project HostBadge{name,hue=chrome::host_hue(name)}; the no-longer-needed host_hue dead-code allow is removed. Menu drawing/hit registration is unchanged; two size constants became sibling-visible for precise host hover assertions.

Independent review found the missing discovery entry point: opening the menu now emits RefreshHubs; closing does not. This lets an already-open GUI discover CLI-added machines and profiles. A regression tests open/close/reopen dispatch. Existing default-row assertions explicitly account for this refresh and still reject disabled/unknown rows.

Added host tests: real rows/fallback; selected hub/profile and disabled/unknown routing; remote-only badges; every enabled row has SelectMenuItem(i); opening-only refresh. Updated two hover fixtures to use actual row counts and a real offline hub, preserving their pointer-selection assertions. Caption/CloseTab/IME tests remain unchanged.

Final actual-root evidence: host34/34 PASS (0.75s), backend12/12 PASS and HubSet1/1 PASS. `cargo +1.96.1 fmt --all --check` exit0; `cargo +1.96.1 clippy --locked --workspace --all-targets -- -D warnings` exit0 (10.31s); `cargo +1.96.1 build --locked --bins` exit0 (14.53s). Logs: target/r11-codex/root-lib-desktop_acme__host__tests-final.log, root-fmt-final.log, root-clippy-final.log and root-build-desktop-final.log. Independent review-codex-D.md APPROVE includes the menu/badge wiring and opening-only refresh fix.

Native Windows observation used an exact copied final GUI binary with a unique executable name, private CREWDESK_HOME/socket, private Codex/Claude index directories and no account/inference commands. Desktop lifecycle source confirms the explicit socket separates the window mutex from the owner's existing instance. agent-desktop strict-headless launch/snapshot/screenshot captured the real connected window at 1600x960 (scale1.25), target/r11-codex/gui-observation.png. This is actual rendering, not a reconstructed scene.

The custom canvas exposed no actionable accessibility refs. A targeted headless Ctrl+Shift+Space attempt returned delivered_unverified/retry unsafe; fresh screenshot did not establish an open menu. It was not repeated and no headed/physical fallback was used. Native menu/profile interaction remains NOT_RUN; its source routing, painted hit regions and caption/IME/CloseTab guards are covered by the host tests, and the profile operation itself by actual CLI/PTY/loopback acceptance.

Cleanup: graceful semantic close confirmed GUI process35180 exited; private hub35584 server stop exited0; no owned process or descendant remained. Only pre-existing hub PIDs3336/33712 remained unchanged. Own agent-desktop session run-1794206107403-31952-0 was ended; the owner's draft/windows/daemon and global control sessions were preserved.

Layout Clippy remediation: E owner replaced the eight-argument split helper with private SplitRequest and unchanged destructured behavior, with no allow attribute. See report-codex-E.md.

```text
Agent Role: Implementer (Codex), released desktop integration
Instruction File: agents/implementer/AGENTS.md; lead-codex.md titlebar release
Assigned Task: real new-tab hubs/profiles and host badge wiring only
Files Modified: src/desktop_acme/host.rs; model.rs; menu.rs constants visibility; chrome.rs host_hue allow only; this report
Tests Executed: final host34; backend12; HubSet1; full fmt/Clippy; four-bin build; actual isolated native rendering and cleanup
Verification Results: PASS code/build/tests and independent D APPROVE; native window rendering observed
Unresolved Issues: native menu interaction NOT_RUN (headless delivery unverified); other platforms not tested
Handoff Notes: no pointer/drawing/caption/CloseTab/IME/Enter logic changes; all git mutations and live daemon actions remain prohibited
```
