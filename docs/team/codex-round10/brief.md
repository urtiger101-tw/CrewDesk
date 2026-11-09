# Round 10 brief: forward a raw image paste to each agent CLI in the form it needs

The owner decided this on 2026-11-09, in answer to the OWNER DECISION in `docs/team/codex-round9/t2-report.md`. When the clipboard holds an image or files and the focused pane runs a known agent CLI, CrewDesk forwards the paste to the agent in its native form. CrewDesk translates the paste into the input each agent expects.

The same rules as round 9 apply: `docs/team/codex-round9/brief.md`. In short:
- Use the Agent Team Workflow. Each file has one owner.
- A `team_independent_reviewer` reviews every change and reproduces what it claims.
- Report tersely. No git writes.
- No new dependencies. No protocol or daemon wire changes.
- Never build into `target\release`. Never stop the running CrewDesk.
- Run the full suite only through `docs/team/codex-round9/ci_env_test.ps1`.

**Note: Claude commits the round-9 work at the same time this round starts.** The tree you start from is round 9 as committed on branch `feat/round9-ui-paste`. Do not touch git.

## What to build

1. **An agent paste-profile table.** Make it one small, data-driven table, keyed by the detected agent: the same `detected_agent` / `display.agent` that `pane list` reports (claude, codex, agy/gemini, opencode, sigma, and others). Each entry says how that agent wants an image paste delivered. Verify each agent's real behaviour on this machine before you write its entry; do not guess.
   - Claude Code on Windows: check whether it reads the clipboard image on **Alt+V** (`ESC v`), on Ctrl+V (`0x16`), or both. Use the installed version.
   - Codex CLI: its tip says "Paste an image with Ctrl+V to attach". Verify whether it needs the raw `0x16` or a key event.
   - agy (Antigravity) and the others that are installed: test each one. If an agent cannot read the clipboard image itself, its profile is to keep the current behaviour: save a PNG and paste the quoted path.
   - Unknown agents and plain shells keep the current behaviour (save PNG / paste paths).
2. **Routing.** On Ctrl+V with image or file data on the clipboard, look up the focused pane's agent profile. Then send either the profile's raw key sequence or the current path paste.
   - Text-only clipboard paste is unchanged: bracketed paste as today.
   - For file lists (`CF_HDROP`), choose per agent: if the agent attaches images from paths, the paths may be better than a raw key. Decide this per agent from the tests and record why.
3. **Visibility.** Show a short status-bar notice that says which way the paste went, for example "image → Claude (Alt+V)".
4. **Override.** Add a setting in `prefs`, read-only from config. It is a per-agent override (`raw` / `path`) and defaults to the table. Keep it minimal.

## Acceptance

- Unit tests:
  - the profile lookup;
  - the routing decision for each clipboard kind × agent kind;
  - the override precedence;
  - that text paste is unchanged.
- Live test in an isolated test GUI:
  - Paste a browser image into a Claude Code pane and into a Codex pane (and agy, if it is installed). Show that the agent actually attached the image. Use its own UI marker, such as `[Image #1]`, read with `crewdesk-cli pane read`, plus a screenshot.
  - Paste the same image into a PowerShell pane. It must still paste the path.
- Gates: fmt, clippy `-D warnings`, the focused tests, and the full isolated suite.
- Reports: `docs/team/codex-round10/report.md`, the reviews in `docs/team/codex-round10/review-*.md`, and the AGENTS.md report block at the end. In the pane, print only that block.
