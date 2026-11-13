# Pane right-click copy

Base bbc9f49 on the CrewDesk main branch. The owner requested branch consolidation and cleanup, the right-click fix, a PR merge into main, a Windows release build and local binary replacement.

## Reproduction and acceptance

Codex highlights a transcript selection inside a mouse-aware pane. Its selection belongs to the application. CrewDesk intercepts the right button before the pane can see it, opens a context menu and cannot enable Copy for the app-owned selection.

- In a mouse-reporting terminal body, an unmodified right click reaches that pane as the ordinary application mouse press and release when CrewDesk holds no selection for that pane. Verify the current Host path and preserve the input target.
- CrewDesk-owned selection still copies through the right-click menu, including after a Shift-drag in a mouse-reporting application. Shift+right-click opens CrewDesk's pane menu. Plain terminal panes keep their existing menu behavior.
- Pane chrome, tab menus, local paste and copy shortcuts retain their current routing. Keep the daemon protocol and clipboard authorization unchanged.

## Ownership and checks

- Supervisor owns this brief, branch cleanup, final validation, commit, PR, merge, release build and local binary replacement.
- Implementer owns the scoped Host pointer routing and its existing focused tests under src/desktop_acme/host. If another file is needed, coordinate first. Read agents/implementer/AGENTS.md and the relevant Host and App methods before editing. Establish a failing regression, apply the smallest fix, and record exact commands and results in implementation.md here.
- Reviewer owns review.md here. Read agents/reviewer/AGENTS.md, review the candidate independently and return actionable findings with concrete evidence. Review no unrelated working files.
- Supervisor verifies formatting, locked workspace Clippy with warnings denied, and workspace tests in a private CrewDesk environment. Exercise the native clipboard with an isolated app/PTY fixture when permitted. Verify the merged release and all installed executable hashes. Keep the active hub and panes available during the disk replacement.

The checkout contains an unrelated untracked cleanup script. R15 in its own worktree is unfinished. The archive preserves prior refactor worktrees whose changes already match integrated commits.
