# Round 10 paste-profile research

Plan: inspect installed executables and their local source without operating the clipboard, a GUI, an interactive CLI or inference. Propose the smallest typed routing interface, then wait for the lead's live composer evidence before adding production profile entries. Implementation owns only `src/desktop_acme/paste.rs`, `src/desktop_acme/prefs.rs` and the two profile reports.

Task: `codex-round10`; actor: `paste_profiles10` (Rust implementer, inherited GPT-6.1 Sol xhigh). Base SHA supplied by the lead's `evidence/base-sha.txt`: `e89cdf46c4dc22b106a9e8a57044ea7a3b7efd84`; independent Git verification/head SHA: NOT_RUN because the task forbids invoking Git. Platform: Windows x86_64; package uses Rust 2024 and the task pins Cargo 1.96.1. No dependency, protocol, daemon wire or release changes are authorized. Budget: local installed-source investigation and scoped tests; no external inference or paid calls.

## Installed programs

Observed on 2026-11-09 by `Get-Command ...`, installed shim/package inspection and noninteractive `--version` commands:

- Claude Code `2.1.319`: `C:\Users\eda\.local\bin\claude.exe` (native executable; file version `2.1.319.0`).
- Codex `0.167.0`: `C:\Users\eda\AppData\Roaming\npm\codex.ps1` → `node_modules\@openai\codex\bin\codex.js` → `C:\Users\eda\AppData\Roaming\npm\node_modules\@openai\codex\node_modules\@openai\codex-win32-x64\vendor\x86_64-pc-windows-msvc\bin\codex.exe`.
- Antigravity `1.5.3`: PowerShell `agy` aliases `Invoke-Agy`; native executable `C:\Users\eda\AppData\Local\agy\bin\agy.exe`. The executable was inspected directly; no private wrapper/settings contents were copied.
- Gemini `0.67.0`: `C:\Users\eda\AppData\Roaming\npm\gemini.ps1` → `C:\Users\eda\AppData\Roaming\npm\node_modules\@google\gemini-cli\bundle\gemini.js`. Its version probe emitted a system-settings ACL/module warning, then printed the version. This is not proof of a working interactive session.
- OpenCode `1.19.5`: `C:\Users\eda\AppData\Roaming\npm\opencode.ps1` → `C:\Users\eda\AppData\Roaming\npm\node_modules\opencode-ai\bin\opencode.exe`.
- Sigma `0.26.1`: `C:\Users\eda\.local\bin\sigma.exe`; the program reports revision `1375e68090ae350c656143de82243dbca87d04ba`, `dirty: true`, release, `x86_64-pc-windows-msvc`. Current nearby source is `D:\sigma\sigma`; exact source/binary equivalence is NOT_RUN.
- Aider `0.86.2`: `C:\Users\eda\.local\bin\aider.exe`; installed Python source is `C:\Users\eda\AppData\Roaming\uv\tools\aider-chat\Lib\site-packages\aider`.
- Qwen Code `0.21.0`: `C:\Users\eda\AppData\Roaming\npm\qwen.ps1` → `C:\Users\eda\AppData\Roaming\npm\node_modules\@qwen-code\qwen-code\cli-entry.js`.
- Grok `1.0.77 (50ca579fa996) [stable]`: `C:\Users\eda\.grok\bin\grok.exe`.
- GitHub Copilot CLI `1.0.36`: `C:\Users\eda\AppData\Local\Microsoft\WinGet\Links\copilot.exe`.
- Kilo `7.3.41`: `C:\Users\eda\AppData\Roaming\npm\kilo.ps1`; installed native package `C:\Users\eda\AppData\Roaming\npm\node_modules\@kilocode\cli\node_modules\@kilocode\cli-windows-x64\bin\kilo.exe`.
- Cursor agent: installed shim `C:\Users\eda\AppData\Local\cursor-agent\cursor-agent.ps1`, but `--version` fails with "No version directories found". Runtime paste: NOT_RUN.
- Kimi: installed `C:\Users\eda\.local\bin\kimi.exe`, but `--version` fails because `C:\Python313\python.exe` is missing. Runtime paste: NOT_RUN.
- Other names recognized by `src/agent_detection.rs` (`pi`, `omp`, `mastracode`, `kiro-cli`, `droid`, `hermes`, `amp`, `letta`, `maki`, `muse`) were absent from `Get-Command` in this shell. No profile is inferred for them.

## Installed implementation evidence

These are source observations, not live attachment acceptance. Raw key bytes below describe the terminal encoding to test; the lead owns the actual PTY/UI/clipboard probes.

- **Claude:** the installed executable contains readable bundled JavaScript. Byte offset `291781709` sets `h=(windows || wsl) ? "alt+v" : "ctrl+v"`; offset `291783315` binds `[h]:"chat:imagePaste"` and additionally binds Ctrl+V only for WSL. Thus the native Windows default is Alt+V (`1b 76`, `ESC v`), while Ctrl+V (`16`) is not the native Windows default in this installed build. Offset `326225447` creates a pasted image record with type `image`, PNG media fallback and filename `Pasted image`. Custom key bindings were not inspected.
- **Codex:** the installed native executable contains the exact tip "Paste an image with `Ctrl+V` to attach it to your next message" at offset `295143277`, plus native clipboard implementation source paths (`tui\\src\\chatwidget\\clipboard.rs`, `tui\\src\\app\\clipboard.rs`). This supports testing raw byte `16`; it does not by itself establish whether native Windows key events and PTY bytes are equivalent. The lead supplied a live `C-v` result showing `[Image #1]`, with `shots/native-key-probe.png`; this evidence will be incorporated only with the lead's approved table values.
- **Antigravity:** the installed executable has Ctrl+V and Alt+V key strings. Its embedded release notes at offset `76608438` explicitly say Alt+V was added on Windows when Ctrl+V is intercepted by the terminal. Offset `76450699` describes dragging image files into the prompt as attachments and image-only clipboard paste. The executable contains Windows clipboard DIB errors and the message "No image or video found in the clipboard". Candidate raw inputs are `16` and `1b 76`; which one to select remains a live decision.
- **Gemini:** installed `bundle/chunk-XETHQLRU.js:33453` maps `input.paste` to Ctrl+V, Cmd+V and Alt+V. The Windows image-save branch near `:46015` invokes PowerShell `System.Windows.Forms.Clipboard.GetImage()` and saves a PNG. `bundle/interactiveCli-QJZZISQQ.js:21515` calls `clipboardHasImage()` / `saveClipboardImage()` and inserts a relative `@path`; `:22048` dispatches the key binding. Thus raw `16` or `1b 76` can request the agent's own clipboard handling; a quoted path alone is not the same reference format as its image handler. Live behavior remains NOT_RUN here.
- **OpenCode:** installed native binary offset `133295825` defines `input_paste` as `ctrl+v` with `preventDefault:false`, and offset `133305072` maps it to `prompt.paste`. Offset `135619276` advertises this command for clipboard images. This supports testing raw `16`, but no attachment marker, file-list behavior or configured shortcut is established by static strings.
- **Sigma:** `D:\sigma\sigma\crates\cli\src\terminal_input\keymap.rs:59` maps control-key edit actions and omits `v`; Alt edit actions are `b`, `f`, `d`. `crates\cli\src\clipboard.rs` reads images through platform helpers. The installed binary contains `/image paste` usage and pending-image messages. `crates\cli\src\input_images.rs:1` documents `@path`, `@"path with spaces"`, quoted drag/drop paths and bare absolute image paths; `:131` loads them as images. Current source therefore supports path fallback and a slash command, not an evidenced raw image key. Exact installed source equivalence and live attachment are NOT_RUN.
- **Qwen:** installed `chunks/chunk-SQCQ4KO2.js:7929` maps `pasteClipboardImage` on Windows to command+V or meta+V; non-Windows also maps Ctrl+V. Candidate Windows terminal input is Alt+V (`1b 76`). Native clipboard support exists in installed `chunk-J56UI34H.js`; live attachment and file-path behavior remain NOT_RUN.
- **Grok:** installed binary offset `148083890` documents "Paste image: Alt+V (Windows only — for screenshots / Copy Image)"; offset `148912117` describes clipboard image chips and recommends Ctrl+V, with Alt+V fallback when terminals drop image clipboards. Candidate Windows bytes are `1b 76` / `16`; live acceptance is NOT_RUN.
- **Aider:** installed `commands.py:1260` implements `/paste` with `PIL.ImageGrab.grabclipboard()`, saves a PNG/JPEG, adds the image to chat and prints "Added clipboard image to the chat". `commands.py:878` rejects image files for a model lacking vision support. No raw Ctrl+V image attachment binding was established. Path fallback is preserved pending live evidence.
- **Copilot / Kilo:** only executable/package identity and version were established. Native key and image/path attachment behavior are NOT_RUN; no profile entry is justified.

Detection note: `src/agent_detection.rs:126` recognizes the above canonical agent kinds but currently omits `agy`. Explicit `display.agent = "agy"` may still be available; automatic `agy.exe` detection must not be assumed. The profile code can accept `agy` and `gemini` as separate explicit keys if the lead verifies each.

## Live decisions supplied by the lead

The lead explicitly approved the following entries after native PTY compositor probes with a browser-generated PNG. No prompt was submitted:

- Claude Alt+V: `[Image #1]`; a subsequent Ctrl+V did not add another image. Evidence: `evidence/raw-probe-p1.txt`, `shots/claude-codex-native-attachments.png`.
- Codex Ctrl+V: `[Image #1]`. Evidence: `evidence/codex-raw-probe.txt`, `shots/native-key-probe.png`.
- Antigravity Ctrl+V: `1 media attached (clipboard, 2 KB, image/png)`. Evidence: `evidence/raw-probe-p3.txt`, `shots/agy-native-attachment.png`.
- OpenCode Ctrl+V: `[Image 1]`, reported by the lead; `evidence/raw-probe-p5.txt`.
- Qwen Alt+V: composer `附件：[clipboard-...png]`. Evidence: `evidence/others-ready-p8.txt`.
- Copilot Ctrl+V: composer `[📷 copilot-image-...png]`. Evidence: `evidence/others-ready-p9.txt`.
- Sigma Ctrl+V: no attachment; Alt+V inserted a literal `v`. A quoted PNG path was received literally, consistent with the separately inspected source's image-path parser. Evidence: `evidence/raw-probe-p6.txt`, `evidence/sigma-alt-probe.txt`, `evidence/sigma-path.txt`. Sigma is explicitly Path/Path with no native key. Sending the composer/model request to verify path resolution was outside this no-inference test.

The lead also tested a CF_HDROP-only clipboard containing one PNG: Codex, Antigravity and Copilot attached another image through their native key; Claude, OpenCode and Qwen did not. All tested composers accepted quoted path text. Each profile deliberately keeps the default Files route on Path to preserve generic multi-file clipboard lists, including files that are not images. This is a routing choice, not a claim that Codex/Antigravity/Copilot lack native file-image attachment. Gemini and Grok reached authentication choices; Kilo reached an updater prompt. No entries were inferred for these blocked sessions. Aider needed startup Git changes that were declined, so no entry was inferred. Broken Cursor/Kimi remain NOT_RUN. Unknown agents and plain shells use Path.

Canonical identity correction: neither private `PaneMeta.agent` nor API `display.agent` is a stable kind. Both can contain `presentation.display_agent` or the reported agent's human name. The existing atomic `FederationSnapshot` includes `epoch` and pane JSON under `agents`; use each pane's explicit `agent.agent`, otherwise `detected_agent.agent`, and reject a different daemon epoch. The approved implementation queries this once on a worker thread for each non-text paste. It does not infer kinds from title/label text, add wire fields, or continuously poll/cache identities.

## Approved interface and checks

Implemented `paste.rs`: shared `crate::clipboard::ClipboardKind::{Text, Image, Files}`, serde lowercase `PasteOverride::{Raw, Path}`, one compact `PasteProfile` data table, `NativePasteKey::{CtrlV, AltV}` and `PasteRoute::{Text, Path, Raw(NativePasteKey)}`. Six entries have a verified native key; Sigma has `native_key: None`. The lead maps the key enum onto existing terminal key actions, preserving the wire format. `route(kind, agent, overrides)` returns Text before inspecting overrides. Unknown/plain-shell default is Path. A raw override uses only a known profile's verified key; Sigma and unknown agents without that key stay Path.

`Prefs` adds an empty-default `BTreeMap<String, PasteOverride>` named `paste_overrides`. The lead preserves that loaded map in every later preference save; there are no GUI controls. Unit coverage: verified lookup, every clipboard kind per profile and unknown, override precedence, text unchanged, preference round trip and retention while saving unrelated preferences.

`cargo +1.96.1 fmt --all --check` and `rustfmt +1.96.1 --edition 2024 --check src/desktop_acme/paste.rs src/desktop_acme/prefs.rs` passed (exit 0). Clippy/unit/full-suite checks remain NOT_RUN until the lead's shared enum/module/app integration is ready. The installed-source probes completed; exploratory `rg` calls against assumed `src`/uv locations returned exit 1 or 2 for absent paths and were replaced with actual package/workspace inventory. No Git, clipboard, GUI, PTY, inference, package installation or service action was performed by this actor.

```text
Agent Role: Rust implementer / paste_profiles10
Instruction File: agents/implementer/AGENTS.md; package agents/roles/rust_engineer.agent.md
Assigned Task: Round 10 installed CLI paste research, then approved profile/prefs implementation
Files Modified: src/desktop_acme/paste.rs; src/desktop_acme/prefs.rs; src/desktop_backend.rs; profile-research.md; profile-implementation.md
Tests Executed: fmt PASS (exit 0); backend scoped rustfmt PASS after one formatting correction; integrated Cargo tests owned by lead
Verification Results: Six native image profiles and Sigma Path profile approved from lead live evidence; per-paste canonical lookup and four boundary regressions added
Unresolved Issues: Updated helper/app focused checks and independent review pending lead; unverified agents retain Path; broken Cursor/Kimi runtime NOT_RUN
Handoff Notes: Lead owns clipboard/UI/PTY, app/host integration and final validation; profile/prefs production remains frozen; no Git invoked
```
