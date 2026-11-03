# vt100 logical-line reflow handoff

Owner: bounded reflow worker, D:/CrewDesk-w4-reflow. Lead owns integration, module export, Cargo, guarded test execution and live Windows acceptance. Worker changed only vendor/vt100/src/{grid,row,screen}.rs, the new src/desktop_reflow_tests.rs and this handoff. Existing clone-budget accessors are preserved.

## Concrete defect

The preserved failure is D:/CrewDesk/target/crewdesk-evidence/w1-guardian/runs/reorder-preserved-trace-34/command-1.stderr.log. Pane 3 starts at 36 columns and 13 rows. Its Windows banner, CJK copyright and command each soft-wrap. OpenConsole reflows those lines when the pane widens, moving the last prompt from row 10 to row 7. The previous vt100 resize retained physical rows and cleared soft-wrap metadata, so the host's recorded CUP 7;38 H followed by CRLF and KEPT_p3 overwrote READY_p3 incompletely, leaving KEPT_p33. The unchanged integration assertion ^KEPT_p3\\s*$ correctly failed.

## Implementation

- Main-grid width changes join only soft-wrapped rows across retained history and the screen, then pack cloned cells into the new width. Hard line breaks, combining payloads, cell attributes and wide/continuation pairs retain their engine representation.
- Active and saved cursor positions map through logical offsets. The live viewport always includes the mapped active cursor; excess lower rows are cropped, and the final retained row's wrap is cleared when that crop cuts a logical line. A cursor after the final column retains delayed-wrap semantics. A scrolled viewport maps to its retained logical anchor and clamps when bounded history has discarded that anchor.
- Unused default rows below both cursor positions are screen padding. They do not manufacture history during narrowing. Older excess history is discarded only after reflow, to the configured row capacity.
- Identical-width resize preserves wrap metadata. Height-only changes keep existing height-clipping behavior. The alternate buffer retains physical resize/cropping and zero history; inactive main-buffer content still reflows.
- Automatic CJK wrapping with one unused column now retains its soft-wrap relationship. Reflow omits that empty padding column when the next row begins with a wide glyph. Typed spaces and retained styled cells are copied. Physical cropping clears a wide leader cut from its continuation.

## Focused evidence

Worker rustfmt: PASS. Worker Cargo/build/tests/runtime/IPC/Git mutations: NOT_RUN, explicitly lead-owned. Source inspection and raw-record comparison are not a live ConPTY or GUI acceptance result.

The new public-Parser test module contains thirteen cases: recorded pane-3 byte chunks at 36x13 to 120x29, identical/height-only resize, hard-line and delayed-wrap round trip, odd-width CJK with combining and attributes, original wide-character padding, history-boundary/saved-cursor mapping, bounded retained history, alternate-buffer physical resize, safe physical clipping of an existing CJK grid at one column, active-cursor anchoring with lower-row cropping, saved-cursor restoration inside that retained viewport, and saved-position clipping above and below it. The recorded replay asserts the complete resulting contents, exact cursor coordinates and an exact KEPT_p3 line; no existing pane_reorder fixture/assertion was changed.

The nonauthor review supplied a separate concrete cursor regression: Parser::new(3,4,8), output abcd CRLF EFGH CRLF ijkl CUP1;1, resize to 3x2, then write X. The former bottom-based viewport moved ab into history and redirected X onto GH. The corrected boundary caps the viewport start at the mapped active cursor, retains ab/cd/EF, crops GH/ij/kl, and writes X onto the original a cell. The new exact regression asserts Xbcd newline EF and zero manufactured history. A second case saves the original b coordinate, then restores and writes Y after resize, producing XYcd newline EF. Those findings return to the same nonauthor reviewer for affected recheck.

Integration: copy the three vendor source files and src/desktop_reflow_tests.rs from this worktree. Add #[cfg(test)] mod desktop_reflow_tests; to the lead-owned library module list. Keep the existing vt100 path patch and vendor provenance/clone-budget changes. Run the module first, then the original pane_reorder test through the guardian. Return concrete compiler/test failures directly to this worker. Do not infer hosted CI, real agents, GUI input/IME or production-daemon acceptance from the offline replay.

## Limits to keep explicit

This patch retains vt100's 22-byte cell payload and existing attribute/mode support. It does not claim arbitrary modern terminal/emoji behavior. A two-cell CJK glyph cannot fit a one-column grid in the current representation; the engine already assumes at least two columns when drawing new such glyphs. Per lead direction, resizing to one column uses physical clipping and cursor clamping, clears a cropped wide leader, and leaves a usable parser. It does not claim support for drawing new CJK glyphs at one column. Later reflow reads each retained row's actual width, including history retained before that physical resize.

Width reflow normally retains the final new-height rows as the live screen and earlier rows as bounded history. If that would move the active cursor into history, the viewport starts at the mapped active cursor instead. Rows below this viewport are explicitly cropped, following the existing physical height-resize policy; they are not retained in hidden forward storage or misrepresented as preceding history. The active cursor always refers to its mapped logical cell. A saved cursor maps exactly when its target remains live; a saved target outside the retained viewport clamps to the nearest vertical boundary, as in the existing physical resize behavior. A scrolled viewport anchor likewise clamps if capacity evicts its row. Height-only resize keeps pre-existing clipping semantics, including the existing possibility of clipping bottom rows.

Saved cursor state is a viewport position, not a durable pointer to historical text. The two explicit boundary regressions document the resulting write: a saved row above the selected viewport restores to (0,0), where X changes GH to XH; a saved row below the cropped viewport restores to (2,0), where X changes EF to XF. Both assert cursor row/column before and after writing and the exact affected cells. They do not promise recovery of cropped text.

Primary-source comparison read 2026-11-03: [xterm.js InputHandler.ts](https://raw.githubusercontent.com/xtermjs/xterm.js/master/src/common/InputHandler.ts), restoreCursor lines 2878-2889, converts saved Y relative to the current buffer base, clamps its lower bound, then restricts the cursor. [Microsoft Terminal adaptDispatch.cpp](https://raw.githubusercontent.com/microsoft/terminal/main/src/terminal/adapter/adaptDispatch.cpp), CursorSaveState/CursorRestoreState lines 424-464, saves page-relative coordinates and restores them through CUP. The inference is limited to position restoration and clipping being established terminal behavior; this patch does not claim identical resize/reflow semantics to either engine. The original nonauthor reviewer withdrew the unsupported durable-historical-anchor requirement and requested only these affected boundary tests; no additional production reflow change was made.

## Frozen source hashes

| File | SHA256 |
| --- | --- |
| vendor/vt100/src/grid.rs | DBEC39D6103872EA2D265DF0E7D8AF11EB3F2845249C6AD2C7BFA44F2E9F95AD |
| vendor/vt100/src/row.rs | BA92DF2364EBC1A7D613DFAEC245135E04F6719FFA18647DB00CD5BFBF49B0EB |
| vendor/vt100/src/screen.rs | 59277EEA5BB6ED9BF7648FF7461F9DC80DD8D296FB1AB7194EC52C78DED6AA7D |
| src/desktop_reflow_tests.rs | B9DF144BA48D0E13B77DDC63BD0D605C9A274540FCD786C5155A759B99C8B3D0 |
