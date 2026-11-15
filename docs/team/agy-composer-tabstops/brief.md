# Preserve the AGY input row during terminal repaint

## Goal

CrewDesk must keep the full input visible when OpenConsole repositions the cursor during an AGY status repaint. On Windows, a temporary Hub with its own socket reproduced the screenshot symptom with unsent synthetic input. The recorded corrupt trace in target/agy-composer-20261114/run-1794643742999862900/hub.log contains CSI 2 Z immediately before successive characters are drawn in the wrong columns. The same expected text renders intact after a full repaint.

## Scope

Read the root instructions, agents/implementer/AGENTS.md and docs/principles.md. Implementer owns vendor/vt100/src/grid.rs, vendor/vt100/src/screen.rs and vendor/vt100/src/perform.rs. The supervisor owns the public-parser regression in src/desktop_reflow_tests.rs. Do not touch the existing Claude fix, user sessions, settings, live processes, or Git publishing.

Implement CSI Ps Z (CBT) against the same default eight-column stops as the existing HT. Default and zero mean one stop, the first column clamps, a current tab stop is skipped, and the physical last column is the origin of this cursor motion when a deferred wrap is pending. Keep scope to this command. Reuse the vendored dispatch and cursor logic.

## Acceptance and evidence

Red/green synthetic terminal replay for the observed cursor shift and tab edge cases, including VT boundaries fragmented by pipe reads. Run Rust 1.96.1 format, focused tests, and workspace Clippy in the existing isolated check runner. Compare a private rebuilt Hub and real unsent AGY composer against baseline. Publish no screenshots or trace contents with session metadata. Return the role report in the agent reply, with detailed logs under target/agy-composer-20261114.
