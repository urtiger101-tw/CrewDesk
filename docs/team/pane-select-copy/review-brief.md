# Independent review brief: pane select/copy, OSC 52, pane number badge

You are an independent reviewer. You did not write this change. Review it read-only: do not edit, stage, commit, stash, or switch branches. Another agent (Antigravity, pane p2) is editing other files in the same working tree; ignore its files.

## Change under review

The diff is in `docs/team/pane-select-copy/change.diff` (base: `main` at `286d4fc`). Files:
`src/copy.rs`, `src/clipboard.rs`, `src/server.rs`, `src/server/model.rs`, `src/server/tests.rs`,
`src/desktop_acme/app.rs`, `src/desktop_acme/host.rs`, `src/desktop_acme/terminal.rs`.

## Goal (owner request: behave like a native terminal such as Windows Terminal, or better)

1. **Drag in mouse-aware apps.** The GUI used to forward only press/release to apps that enabled mouse reporting. So in-app selection did not work, for example in Claude Code fullscreen. Now:
   - With mode 1002/1003, a drag reports one motion event per new cell.
   - A release on a cell that was not reported is preceded by a motion event to that cell.
   - Mode 1003 also gets hover motion, once per cell.
   - Shift+drag stays the local CrewDesk selection.
2. **OSC 52 from apps.** App clipboard writes (`ESC ] 52 ; c ; <base64> BEL`) used to be dropped. Now the daemon:
   - decodes them and writes the Windows clipboard on a short-lived thread;
   - also forwards them as OSC 52 to attached terminal clients when `osc52` is on.
   - Reads (`?`) are never answered. Payloads over 4 MiB encoded are dropped.
3. **Pane number badge.** Each pane header shows `p<N>`, the same id that `crewdesk-cli pane` uses.

## Check

- Correctness:
  - mouse protocol rules: X10, 1000, 1002, 1003, and SGR vs legacy encoding (see `desktop_protocol.rs` pointer encoding);
  - drag state when the release happens outside the pane, or when the app changes mode mid-drag;
  - base64 decoding edge cases;
  - OSC 52 split across reads.
- Safety:
  - Win32 clipboard `unsafe` block: ownership of the HGLOBAL, OpenClipboard/CloseClipboard pairing, EmptyClipboard semantics with a NULL owner;
  - threads spawned per OSC 52 write (can an app flood them?);
  - clipboard writes from untrusted pane output (what Windows Terminal allows, and any abuse risk);
  - holding the server lock.
- Regressions:
  - local selection, Ctrl+C copy, right-click paste, wheel;
  - the existing `set_clipboard` path.
- Tests: missing cases that matter.

Commands you may run (read-only):
- `git diff`
- `cargo +1.96.1 clippy --workspace --all-targets -- -D warnings`
- `cargo +1.96.1 test --lib desktop_acme`
- `cargo +1.96.1 test --lib osc52`
- `cargo +1.96.1 test --lib copy::`

A full `cargo test` needs an isolated environment, so do not run it.

## Report format

Print the report in your reply. List each finding as: severity (CRITICAL/HIGH/MEDIUM/LOW), `file:line`, the problem, a concrete failure scenario, and a suggested fix. Mark which findings you reproduced or verified, and which you inferred. End with a one-line verdict: APPROVE, APPROVE WITH FIXES, or BLOCK.
