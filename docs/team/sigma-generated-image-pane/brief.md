# Brief: Sigma generated-image preview float (Round 1)

- Date: 2026-11-11 · Supervisor: Claude Code · Implementer: agy · Reviewer: arranged by owner
- Report: `docs/team/sigma-generated-image-pane/report-implementer.md`

## 1. Goal

When Sigma (an agent running inside CrewDesk pane `pN`) generates a PNG, it runs

```text
crewdesk-cli integration image-preview --pane pN --file <absolute path>.png
```

and CrewDesk shows that image's real pixels in a **floating card painted over pane pN** in the
native desktop window. Sigma's side is owned by another agent; this brief covers CrewDesk only.

Done means (three-check acceptance, `docs/principles.md`):

- **Human**: the owner sees the image over the right terminal, aspect ratio kept, can page
  between several previews and close the card with one click; typing keeps going to the
  terminal the whole time.
- **Agent**: the CLI exits 0 with a JSON result when accepted, non-zero with a clear message
  when refused (bad path, not PNG, too big, wrong pane, no daemon).
- **Control**: no component reads a path supplied by someone else; previews never reach a
  remote/LAN desktop; all buffers are bounded; the PNG on disk is never modified or deleted.

## 2. Read first

1. `AGENTS.md`, `agents/implementer/AGENTS.md`, `docs/principles.md`.
2. The subagent float pipeline, which this feature mirrors end to end:
   - CLI: `src/integrations.rs` (HELP, `parse`, `Action`), `src/integrations/subagent.rs`
     (`pane()` uses `CREWDESK_PANE_ID`, never guesses).
   - API: `src/api/mod.rs` (`Request::Subagent`, dispatch at `handle`).
   - Daemon store: `src/subagent.rs` (`Store`, `revision()`, `snapshot()`, pane-close cleanup),
     field in `src/server.rs`.
   - Wire: `crates/crewdesk-proto/src/desktop_protocol.rs` (`GridServerMessage::Subagents`,
     `MAX_FRAME_BYTES` = 1 MiB, `fits_frame`), capability list in `src/server/desktop.rs`,
     publish loop + `withhold_unfit_subagents` in `src/server/desktop/attach.rs`.
   - Desktop: `src/desktop_backend.rs` (requests `"subagents"`), `src/desktop_backend/reader.rs`
     (stores snapshot in `GuiState`), `src/desktop_model.rs`, `src/desktop_acme/subagent_float.rs`
     (paint-only card, no focus change), `canvas.rs` `UiAction`, `host.rs` / `host/actions.rs` /
     `host/layout.rs` / `host/pointer.rs`, test `host/tests/keys_rename.rs`
     (`a_subagent_card_keeps_focus_and_pointer_input_away_from_the_terminal`).
   - Painting: `src/desktop_acme/paint.rs` (`Painter`, glyph atlas, `AtlasUpload`,
     `GlyphFormat::Rgba8`).

## 3. Selected design (fixed by the supervisor; do not redesign)

```text
Sigma in pane pN
  └─ crewdesk-cli integration image-preview --pane pN --file C:\abs\img.png
       CLI (runs inside pN, same machine as the file):
         1. --pane must equal $CREWDESK_PANE_ID, else refuse ("run from the source pane").
         2. path must be absolute, a regular file, extension .png, size ≤ 32 MiB; open read-only.
         3. decode with `png` (signature + IHDR check; max 8192×8192, reject larger);
            convert to RGBA8; box-downscale so the long edge ≤ 1024;
            re-encode as PNG; if > 600 KiB, retry at long edge 768, then 512; else refuse.
         4. send API Request::ImagePreview { pane, key: sha256(canonical path), png, w, h,
            sha256(png) } over the existing local daemon connection. The path itself is NOT sent.
  └─ daemon (src/image_preview.rs Store):
         verify pane exists; validate size/dims/hash again (never trust the CLI);
         upsert by (pane, key): same file again → same id, revision+1 (update);
         ≤ 4 previews per pane (evict oldest), ≤ 16 MiB total; drop on pane close;
         bump store revision.
  └─ publish: new grid capability "image_previews", one GridServerMessage::ImagePreviews
         per change (list of {pane, id, revision, w, h, sha256, png bytes}) with the same
         fit-or-drop rule as subagents; capability ONLY for local-pipe desktop clients
         (withheld for LAN/remote/federation and for frame_bytes too small).
  └─ desktop reader thread: verify sha256, decode PNG to RGBA8 off the UI thread, store
         Arc<decoded> in GuiState keyed by (hub/epoch, pane, id, revision).
  └─ desktop_acme/image_float.rs: paint-only card over pane pN, image fitted inside the card
         with aspect ratio kept (letterboxed, never stretched, never upscaled past 2×),
         header "image k/n  ‹ ›  ×".
```

Why this route: the file is read only by the process that the source pane itself launched
(same machine, same user); the daemon and desktop only ever see bytes, never a path, so no
"read arbitrary path" capability is created anywhere. Re-encoding to ≤ 600 KiB keeps each
preview inside one existing ≤ 1 MiB grid frame, so no chunking protocol is needed.

### Rules the design must keep

- **Focus**: the card never takes keyboard focus, never sends input to any pane, and its
  clicks/wheel never reach the terminal (same contract as subagent cards).
- **Close**: `×` is a desktop-local dismiss of (pane, id, revision). A later revision of the
  same file shows again. Nothing on disk is touched; the daemon copy stays until evicted or the
  pane closes. No "delete file" action exists.
- **Multiple / updated**: newest preview on top; `‹ ›` pages within the pane's previews;
  an update replaces the bytes in place and resets that card's dismiss.
- **Identity / wrong machine**: previews are keyed by pane id inside one daemon epoch; on
  epoch/hub change the desktop clears them. A desktop attached over LAN never gets the
  capability, and the desktop also ignores `ImagePreviews` unless its backend connection is
  local. If you cannot find a reliable local-vs-remote flag on the server side, thread an
  explicit `local: bool` from the local pipe accept path (`src/server/conn.rs`) into `attach`,
  defaulting to `false` everywhere else.
- **Bounds**: every limit above is a named constant in `src/image_preview.rs` (or the proto
  module) and has a test.

## 4. Phase 0 spike (do first, stop on failure)

Confirm at the pinned AcmeUI rev (`58874a3`) how to draw an RGBA bitmap:

- (a) a native image/texture `DrawCommand` → use it; or
- (b) an `AtlasUpload` with `GlyphFormat::Rgba8` + a `GlyphDraw`/`TextPrimitive` covering the
  image, on atlas space that cannot collide with the glyph atlas (e.g. a `GlyphAtlas` insert
  API, or a dedicated page the renderer accepts) → use it, as a helper in `paint.rs`.
  Images larger than one atlas page (2048) are already prevented by the 1024 cap; draw the
  decoded image scaled by the quad, not by re-uploading per frame (upload once per revision;
  re-upload after `reset_atlas`).
- (c) neither works without changing AcmeUI → **stop**, write the finding in the report, and
  do not implement the rest. Do not edit AcmeUI and do not draw per-pixel quads.

Record which path you used, with file/line evidence from the AcmeUI source.

## 5. Owned files

New (yours):

- `src/image_preview.rs`, `src/image_preview_tests.rs` (store, validation, API handler, CLI
  decode/re-encode helpers)
- `crates/crewdesk-proto/src/image_preview.rs` (wire types)
- `src/desktop_acme/image_float.rs`, `src/desktop_acme/image_float_tests.rs`

Edits (yours, only the lines this feature needs):

- `src/integrations.rs` (HELP line, `image-preview` parse/action), `src/api/mod.rs`
  (variant + dispatch), `src/server.rs` (store field, both constructors), the place where
  `subagents` is cleaned on pane close (mirror it for previews)
- `crates/crewdesk-proto/src/desktop_protocol.rs` (message variant), proto `lib.rs` (`mod`)
- `src/server/desktop.rs` (capability), `src/server/desktop/attach.rs` (publish + withhold),
  `src/server/conn.rs` only if the `local` flag is needed
- `src/desktop_backend.rs`, `src/desktop_backend/reader.rs`, `src/desktop_model.rs`
- `src/desktop_acme/mod.rs`, `canvas.rs` (new `UiAction`s), `paint.rs` (image helper),
  `host.rs`, `host/actions.rs`, `host/layout.rs`, `host/pointer.rs`, `host/tests/keys_rename.rs`
  (one new focus test)
- `src/lib.rs` (module registration only)
- `Cargo.toml` + `Cargo.lock`: add `png` (latest 0.17.x/0.18.x, default features) as a normal
  dependency (the CLI needs it in non-desktop builds). This is the only new crate allowed;
  supervisor approves it here.

Not yours (do not touch): `docs/team/r14-usability-subagents/lead-status.md`,
`docs/team/r15-power-research/`, `scripts/cleanup-d-drive-20261108.ps1`, any Sigma file,
`AGENTS.md` files, CHANGELOG, CI workflows, AcmeUI.

## 6. Required tests

Unit (in the new `_tests.rs` files unless noted):

1. CLI parse: requires `--file`; refuses relative path, non-`.png`, missing file, `--pane`
   ≠ `CREWDESK_PANE_ID`, missing env (pass `current` like `subagent::parse`, no real env).
2. Decode/re-encode: a generated 2000×500 PNG comes out ≤ 1024 long edge, aspect within 1 px,
   ≤ 600 KiB; an over-cap image is refused; non-PNG bytes renamed `.png` are refused.
3. Store: upsert same key → same id, revision+1; 5th preview evicts oldest; total-bytes cap;
   pane close drops; unknown pane refused; bad sha256 refused.
4. Wire: an `ImagePreviews` message with a max-size preview `fits_frame` at `MAX_FRAME_BYTES`;
   capability withheld for small `frame_bytes` and for non-local clients.
5. Float: card rect lies inside pane pN's rect; image rect keeps aspect ratio (wide and tall
   cases) and lies inside the card; paging and dismiss; dismissed card reappears on new
   revision; epoch change clears.
6. Focus (`host/tests/keys_rename.rs`): with a preview showing, clicking the card body and `×`
   leaves focused pane and keyboard target unchanged and sends no input to the terminal.

## 7. Hard rules

- Do not run git add/commit/stash/checkout/switch/reset/restore/clean; do not push.
- Do not restart the daemon, touch live panes/sessions, or run the CLI against the live hub.
- No path string crosses the API or the grid; no new file reads in daemon or desktop.
- No `unwrap()`/`expect()` in non-test code; no `unsafe`; files < 800 lines, functions < 50.
- Do not change existing behaviour of subagent floats or other capabilities.
- If something in §3 cannot be done as written, stop and report instead of redesigning.

## 8. Checks to run

```text
cargo +1.96.1 fmt --all --check
cargo +1.96.1 clippy --locked --workspace --all-targets -- -D warnings
cargo +1.96.1 test --locked image_preview
cargo +1.96.1 test --locked image_float
cargo +1.96.1 test --locked subagent
cargo +1.96.1 test --locked keys_rename
```

Do not run the full `cargo test` (fails ~35 tests on missing environment); the supervisor runs
it isolated. Paste exact command lines and pass/fail counts in the report.

## 9. Report

Write `docs/team/sigma-generated-image-pane/report-implementer.md` ending with the standard
block (Agent Role / Instruction File / Assigned Task / Files Modified / Tests Executed /
Verification Results / Unresolved Issues / Handoff Notes). Include: Phase 0 result with
evidence, final constants, the exact CLI JSON output on success, and anything unverified
(e.g. no live visual check was run).

## 10. Follow-up 1 (2026-11-11): bounded complete transport

The reviewer reproduced it: two valid PNGs of 525 KiB or more (for example 512×256 random RGBA)
cannot both fit in one 1 MiB JSON/base64 grid frame. `image_previews_update` then drops whole
older images from the snapshot, and the client has no way to fetch them.

1. **Transport.** Send each image as its own frame. Split a snapshot revision into one
   `GridServerMessage` per image, each tagged `{revision, index, count}`. Every single frame
   must still pass `fits_frame` at `MAX_FRAME_BYTES`. You may use a better proportional scheme
   instead, but only if you include evidence that it carries two high-entropy images.
2. **Client accumulation.** Keep incoming frames in a pending buffer for one revision only. Cap
   the buffer (at most `count` images and the store's total-bytes cap). Throw the buffer away
   when a newer revision starts or a frame arrives that does not fit. When the revision is
   complete, replace the displayed set in one atomic swap. Never show a partial set.
3. **Compatibility.** Old clients and the local gating must behave as before. A client that
   does not know the new frames must ignore them safely. No new required dependency.
4. **Painting.** Draw with the pinned `acme-core::scene`
   `DrawCommand::Image(ImagePrimitive::contain(...))`. Do not write a custom blit.
5. **Ownership.** Another agy owns `src/server/spawn.rs`. Do not touch it. Every other rule in
   §5 and §7 still applies.
6. **Regression test (required).** Push two ≥525 KiB random-RGBA 512×256 PNGs through the
   server, then the wire, then the client. Assert that each frame fits and that **both** images
   can be retrieved after the swap with matching decoded dimensions and bytes. Assert that both
   end up in the float's draw list as `DrawCommand::Image`. Also cover: an incomplete revision
   is never shown, a newer revision drops the stale pending buffer, and the old snapshot path
   is unchanged.
7. Put the result in a new **Follow-up 1** section of the report, with the exact test commands
   and their pass/fail counts.

## 11. Follow-up 2 (2026-11-11): review fixes (same author, same assignment)

The independent reviewer confirmed these four issues. Fix them inside the files you already own
(§5, §10.5 still apply).

1. **Wake idle clients.** Right after a successful store upsert, call `desktop.invalidate()`.
   Without it, an idle grid attach can wait up to 1 h before it publishes the new preview.
2. **Bound the global store and the key.** Cap the store's total item count at the protocol's
   `MAX_PREVIEWS`. Before storing, require `key` to be canonical: exactly 64 lowercase hex chars.
   Refuse anything else. Add regression tests for both: an over-count insert, plus an uppercase,
   short, long, or non-hex key.
3. **Texture identity.** In Acme, key the image texture by the content hash (`sha256`), not only
   by the per-epoch id/revision. A restarted daemon reuses ids and revisions, so the current key
   can show stale pixels. Add a test: same id/revision with a different hash gives a new texture.
4. **Test hygiene.** Tests must use a complete, valid PNG buffer, not a truncated one. Derive
   `Debug` for `PreparedPreview` so test assertions can print it.

**Not in scope:** the LAN/remote origin gating fix goes to a separate assignment,
`docs/team/sigma-generated-image-pane/transport-origin.md`. Do not touch it here.

Report: add a **Follow-up 2** section to the report, with the exact test commands (§8) and
their pass/fail counts.

## 12. Final acceptance note (2026-11-11, operator-visible)

**New image auto-selects in its own pane only.** Say the owner is on page 2 of pane pN's
previews and Sigma generates a **new** image in pN (a new key, not an update of an existing
one). The float for pN must then auto-select the new image. Earlier images stay in the set and
can still be reached with `‹ ›`. No other pane's selected page changes. A same-key update does
not count as new; §3 "Multiple / updated" still applies to it.

Required: one focused paging regression test in `image_float_tests.rs`. With pane pN on page 2
and pane pM on some page, deliver a revision that adds a new image to pN. Assert that pN now
selects the new image, that both earlier pN images are still reachable by paging, and that pM's
selection is unchanged. The primary author owns the floats files. If the author has already
finished before reading this, the supervisor will send one final follow-up instead.
