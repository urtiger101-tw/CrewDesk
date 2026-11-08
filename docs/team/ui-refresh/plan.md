# CrewDesk desktop UI refresh: plan (implementation is next round)

The owner asked to restyle CrewDesk after a reference screenshot, `C:\Users\eda\Downloads\pixelstudio_20261109_023632.png`. The screenshot shows a third-party terminal/agent workspace.

We take only layout and interaction patterns from it. We do not copy its name, logo, icons, or exact visuals: CrewDesk keeps its own brand and palette tokens.

Next round, Antigravity (agy) implements, Claude supervises, and Codex reviews with Odin.

## What the reference does that CrewDesk does not

| Area | Reference pattern | CrewDesk today | Change |
|---|---|---|---|
| Overall | One deep neutral surface; low-contrast 1 px borders; accent only for focus and state | Glass panels with visible borders around every region | Darker base, quieter borders, fewer boxes. Accent is kept for focus and state only. |
| Sidebar, top | "Spaces": a flat project list with a small icon and an unread/attention badge | A workspace ▸ tab ▸ pane tree | Workspaces become a flat list (icon, name, attention badge). The tree moves under the selected workspace, collapsed by default. |
| Sidebar, agents | Agents grouped **Done / Working / Idle**, each row showing agent glyph, project, task snippet, elapsed time, and state glyph (spinner/dot) | Recent sessions grouped by project | Add an "Agents" section grouped by state from `AgentRow`/pane state, with elapsed time. Recent sessions move to a collapsible section below. |
| Sidebar, bottom | Settings and "Add machine" pinned at the bottom | Layout buttons in the middle | Layout buttons, including snap ◫, move into a compact row. Settings and machines are pinned at the bottom (entry points only this round). |
| Title bar | Compact tab chips with an agent glyph and a spinner; text+icon ghost tool buttons on the right | Brand pill, tab pill, metal buttons | Tab chips show the agent glyph and state; tool buttons become ghost text+icon; the brand stays small at the left. |
| Pane header | Agent + path (`~/…/repo`), spinner at the right, minimal chrome | `p1` badge, title, state chip, × | Keep the `p<N>` badge (the owner asked for it). Add the cwd path, abbreviated with `~`. The state chip becomes a small glyph with a tooltip-like label on hover. |
| Prompt focus | The active input region is outlined in accent | Focus ring around the whole pane | Keep the pane ring, but thinner and lower-alpha. |
| Status bar | Machine, branch, agent count, command-palette hint, per-agent state dots | Connection chip, autofocus, agent count, shortcut hints | Add the branch of the active pane's cwd, if cheap, and per-agent state dots. Keep the shortcut hints. |
| Right panel | A GitHub PR/issue panel | none | **Out of scope**: noted as a later feature, not part of this refresh. |

## Phases (each phase is one agy task, reviewed before the next)

1. **Tokens and surfaces.**
   - `theme.rs`/`palette.rs`: a deeper base, quieter borders, and a reduced radius scale.
   - `canvas.rs` button kinds: add a ghost text+icon button.
   - Screenshots before and after. Light and dark both still pass contrast: text on surface at least 4.5:1.
2. **Sidebar restructure.**
   - `sidebar.rs`, `model.rs`, `host.rs` (`chrome_model`): flat workspace list; Agents grouped by state with elapsed time; collapsible Recent; a compact layout row; Settings and Add machine pinned at the bottom.
   - Data comes only from the existing `GuiState` (no protocol change).
3. **Title bar and pane header.**
   - `chrome.rs`, `terminal.rs`: tab chips with agent glyph and state; ghost tool buttons; cwd path in the pane header (from pane metadata, if present); a quieter state indicator.
4. **Status bar.**
   - `chrome.rs`: agent state dots; branch, if it can be read without blocking the UI thread; otherwise leave it out.

## Constraints

- No protocol or daemon change in this refresh.
- `p<N>` badges, snap mode, selection/copy, and IME behaviour must keep working.
- Each phase keeps the existing chrome tests green and adds hit-test/layout tests for new controls.
- Glyphs must exist in the bundled or system symbol fonts on Windows 10. Verify by screenshot: no tofu.

## Acceptance (three-check, docs/principles.md)

- Human: before/after screenshots at 1280×800 and 1920×1080, reviewed by the owner.
- Agent: fmt, clippy `-D warnings`, the isolated CI-equivalent full test suite, and a Codex review with Odin.
- Control: no new dependencies, no protocol change, and no change to file ownership outside the brief.

---

# Bug to fix next round: image paste does not work (owner report, 2026-11-09)

The owner reports: "圖片我貼不上來" (cannot paste an image). This is not reproduced yet. The current behaviour:
- Ctrl+V with an image on the clipboard saves a PNG off the UI thread.
- It then pastes `"<path>" ` as a bracketed paste (`App::request_paste` → `PasteRequest::Image` → `image_saved`).

Hypotheses to check, in this order:
1. **The target app expects its own image-paste key.** Claude Code on Windows reads the clipboard image itself on **Alt+V**. CrewDesk forwards Alt+V as `ESC v`, which should work. But on Ctrl+V the app never receives a key, only a pasted path. Check whether the app accepts a quoted path, and which key the owner used.
2. **`image_available` misses the format.** Screenshot tools and browsers may put only `CF_DIBV5`, or a file list (`CF_HDROP`), on the clipboard. `CF_BITMAP` synthesis may not cover every case, and a copied *file* is `CF_HDROP` with no bitmap at all.
3. **The PowerShell fallback fails silently**, or is too slow (STA and `System.Windows.Forms` startup). Check the status-bar notice and `crewdesk.log`.
4. **The paste lands while a mouse-aware app owns the gesture**, or while the pane is not focused.

Repro plan:
- Test three sources: an image copied from a browser, a Snipping Tool capture, and a file copied in Explorer.
- Paste each into plain PowerShell, Claude Code, Codex, and agy panes.
- Record what reaches the PTY, using `crewdesk-cli pane read` and the log.

Fix scope:
- Support `CF_HDROP`: paste the copied file paths.
- Support `CF_DIBV5`.
- Surface a notice when no image could be read.
- If Ctrl+V should reach the app, forward the raw Ctrl+V (`0x16`) when the clipboard holds an image and the focused app is a known agent CLI. This needs an owner decision on the policy.
