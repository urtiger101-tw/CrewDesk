# Round 10 profile/prefs implementation

Plan: keep clipboard detection in the shared clipboard boundary, add one pure routing table after live key verification, then persist config-only per-agent overrides. Keep text paste and unverified-agent fallback behavior intact. The lead owns app/key routing, all clipboard/UI/PTY activity and final isolated validation. Independent Terra review remains required.

Task `codex-round10`, actor `paste_profiles10`, Windows x86_64, Cargo 1.96.1. Base SHA supplied in `evidence/base-sha.txt`: `e89cdf46c4dc22b106a9e8a57044ea7a3b7efd84`. Head SHA verification NOT_RUN: no Git commands are authorized. Shared-tree changes are disjoint by `ownership.md`.

## Files and functions

- `src/desktop_acme/paste.rs`: `profile()` looks up seven live-approved canonical agent keys; `route()` chooses Text, Path or a typed native key. Claude and Qwen use Alt+V; Codex, Antigravity, OpenCode and Copilot use Ctrl+V. Sigma explicitly uses Path/Path with no native key. All default file routes remain Path. Gemini, unknown agents and shells preserve Path fallback. `NativePasteKey::shortcut()` supplies the display text without defining protocol bytes.
- `src/desktop_acme/prefs.rs`: `Prefs::paste_overrides` is an empty-default `BTreeMap<String, PasteOverride>`; serde stores `raw` / `path`. Existing load/save behavior persists the map. The lead must keep it when rebuilding Prefs from GUI state.
- `profile-research.md`: installed versions/paths, source offsets/lines, live evidence provided by the lead and explicit unverified cases.

Override order is text first, known profile next, explicit per-agent raw/path override next, then the clipboard-kind default. Sigma and unknown raw overrides stay Path because they lack a verified native key. Overrides never change text routing.

## Regression checks

- `profile_lookup_contains_only_live_verified_agent_keys`: seven canonical lookups, optional native keys and key labels; no accidental Gemini alias.
- `every_clipboard_kind_uses_each_profile_or_the_path_fallback`: Text/Image/Files × every profile, Gemini/Sigma, unknown and shell.
- `overrides_take_precedence_for_non_text_data_only`: Raw/Path overrides for every profile, images/files and invariant text routing.
- `raw_override_without_a_verified_key_keeps_path_fallback`: Sigma/unknown override fallback and unrelated-profile isolation.
- `round_trip_keeps_every_field_and_creates_parent_dir`: now includes both override values.
- `config_paste_overrides_survive_unrelated_preference_saves`: config parse plus subsequent unrelated settings save retains overrides.

Commands executed from `D:\CrewDesk`:

```text
Get-ChildItem Env: | Where-Object Name -like 'CREW*' | ForEach-Object { Remove-Item -LiteralPath ('Env:' + $_.Name) }
cargo +1.96.1 fmt --all --check
exit_code=0; stdout empty

rustfmt +1.96.1 --edition 2024 --check src/desktop_acme/paste.rs src/desktop_acme/prefs.rs
exit_code=0; stdout empty
```

Focused Cargo tests, Clippy and the full isolated wrapper are NOT_RUN by this actor, pending shared clipboard enum/mod/app wiring. The lead was asked to run the two module test filters using the warm isolated target to avoid a duplicate cold compile. This report will be updated with actual observed results.

Current production file hashes (including the lead-approved Qwen, Copilot and Sigma profiles):

```text
src/desktop_acme/paste.rs 93590B113DD44EDF0E431DE8A459E0FDBDE0814A3FD2FB0D3E912B54E02FF9F1
src/desktop_acme/prefs.rs 864A7D838789D9C7BD7F44541EE4ADC10B2166A9A42BDD1C87B022B8567B01A8
```

Human: live attachment markers and screenshots were supplied by the lead; final Ctrl+V GUI routing acceptance pending. Agent: pure routing and persistence tests are authored; execution pending. Control: no inference, service restart, Git, release, dependency, protocol or daemon wire action by this actor. Other agents' files were preserved.

```text
Agent Role: Rust implementer / paste_profiles10
Instruction File: agents/implementer/AGENTS.md; package agents/roles/rust_engineer.agent.md
Assigned Task: Round 10 installed CLI paste research and approved profile/prefs implementation
Files Modified: src/desktop_acme/paste.rs; src/desktop_acme/prefs.rs; profile-research.md; profile-implementation.md
Tests Executed: cargo fmt PASS (exit 0); scoped rustfmt PASS (exit 0); Cargo tests/clippy NOT_RUN pending integration
Verification Results: Six native image profiles plus Sigma Path profile implemented from lead live evidence; all file defaults preserve Path
Unresolved Issues: Integrated tests, GUI Ctrl+V acceptance and independent Terra review pending
Handoff Notes: Lead owns integration/final checks; profiles use typed existing keys; no Git invoked
```
