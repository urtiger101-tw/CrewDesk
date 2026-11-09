# Requested shared-file integration release

C is complete: net35/integration12 PASS and independent C APPROVE. The owner and lead released all three integration locations; the exact approved patches are now applied in the working tree. The owner's unsent p1 draft was preserved. Subsequent checks run this actual integrated working-tree candidate; earlier ignored-copy checks are separate evidence.

Applied D integration in src/lib.rs:

```diff
 #[cfg(feature = "desktop")]
 mod desktop_backend;
+#[cfg(feature = "desktop")]
+mod desktop_hubs;
@@
     backend.set_session_refresh_callback(index.refresh_callback());
+    let backend = desktop_hubs::HubSet::with_local(backend);
```

Required E integration in src/server.rs: initialize Pane.profile; carry Launch.profile and runtime-only Launch.profile_env through new_workspace/new_tab; add SplitOptions.profile/profile_env; resolve inherited profile env on ordinary splits while preserving ordinary shell startup. Keep Session.env and profile Pane.env as explicit overrides, so profile defaults/secret env values are never serialized by existing persistence. Runtime merge order: profile defaults, workspace explicit env, pane explicit env. Exact patch will be produced from the E author's finalized types.

Concrete server patch is prepared at `target/r11-codex/server-profile-integration.patch`; the rustfmt-parsed proposed full copy is `target/r11-codex/server-profile-integration.rs`. Production server.rs was not changed. It uses E's actual landed Launch/Pane fields and eight exact replacement locations. It will be rechecked against current source before application.

The concrete D patch is `target/r11-codex/lib-hubs-integration.patch` (proposed copy `lib-hubs-integration.rs`): it preserves existing Backend/IndexWorker setup and wraps the backend immediately afterward.

Required E contract in src/persist/snapshot.rs: LeafSnap.profile optional with serde default/skip-None; constructors and validation round-trip profile names. This file is outside the brief's literal persist/mod.rs ownership and awaits release.

Concrete schema patch: `target/r11-codex/snapshot-profile-integration.patch` and rustfmt-parsed proposed copy `snapshot-profile-integration.rs`. Existing snapshots omit the optional field and remain readable. Decode checks the saved name's schema without looking up a live profile. Main has supplied `profile: None` only in mechanical test/caller constructors (worktree.rs, server/arrangements/tests.rs, persist/tests.rs).

Applied 2 lib hunks, 8 server hunks and 3 snapshot hunks after rereading current source and the appended lead reply. Profile split merges are case-aware on Windows, and inherited missing profiles retain shell fallback while explicit unknown requests fail. Request::PaneSplit/profile API contract and B2 fields are E-owned. No desktop_acme edits, CloseTab changes, final Cargo patch-block edits or git mutations were performed by this integration.

```text
Agent Role: Implementer (Codex)
Instruction File: agents/implementer/AGENTS.md
Assigned Task: prepare concrete shared integration handoff for D/E
Files Modified: src/lib.rs; src/server.rs; src/persist/snapshot.rs; narrow caller/test constructors; this report
Tests Executed: prepared-source rustfmt parsing; initial ignored candidate core check PASS; actual-root checks running separately
Verification Results: PASS approved patch application; D/E runtime and independent review pending
Unresolved Issues: D/E runtime checks; lead-owned host.rs dropdown wiring; full platform/GUI checks
Handoff Notes: all requested integration locations released and applied; actual-root validation supersedes ignored-copy evidence
```
