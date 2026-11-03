# W4 Documentation Handoff (CD-W4-DOCS)

## 1. Overview & Ownership

- **Author Worktree**: `D:/CrewDesk-w4-docs`
- **Branch**: `work/w4-docs` (base: `0bad2ff`)
- **Exclusive Write Scope**:
  - `README.md` (Traditional Chinese / 繁體中文)
  - `README.en.md` (English)
  - `docs/team/crewdesk/w1/docs-handoff.md`
- **Task ID**: `CD-W4-DOCS`
- **Task Specification**: `D:/CrewDesk/docs/team/crewdesk/workers/05-codex-agy-docs.crl`

---

## 2. Pinned Source References

All product documentation was authored directly against the actual frozen specification, architecture records, and integrated source code:

1. **Specification & Brief**:
   - `D:/CrewDesk/docs/design/crewdesk-spec.md` (Frozen native specification)
   - `D:/CrewDesk/docs/team/crewdesk/brief.md` (Product brief & Review148 amendments)
2. **W1 Architectural Deliverables & Records**:
   - `D:/CrewDesk/docs/team/crewdesk/w1/validation.md` (W1-A safety foundation 672 Windows / 662 Linux test record)
   - `D:/CrewDesk/docs/team/crewdesk/w1/gui-spike.md` (Native GUI candidate architecture & breakpoints)
   - `D:/CrewDesk/docs/team/crewdesk/w1/grid-core.md` (Portable `crewdesk-grid` 1.0 transaction protocol)
   - `D:/CrewDesk/docs/team/crewdesk/w1/sessions.md` (Read-only session indexing & title redaction)
   - `D:/CrewDesk/docs/team/crewdesk/w1/desktop-backend.md` (Daemon connection, detach & cancellation model)
3. **Source Code & Manifests**:
   - `D:/CrewDesk/Cargo.toml` (Binaries `crewdesk`, `crewdesk-cli`, `crew`, workspace member `crewdesk-sessions`)
   - `D:/CrewDesk/src/desktop_ui.rs` (GUI implementation: split sidebar, themes, i18n, controls, close/quit lifecycle)

---

## 3. Compliance & Constraint Checklist

| Constraint | Compliance Details |
|---|---|
| **Historical Attribution** | Explicitly attributes the project origin to [Crew](https://github.com/urtiger101-tw/Crew) and links directly to [LICENSE](LICENSE) (MIT License). |
| **Accurate Native Commands** | Native GUI documented as `cargo run --bin crewdesk`. CLI documented as `crewdesk-cli` / `cargo run --bin crewdesk-cli`. |
| **Refusal Guard Explained** | Packaged `crew.exe` compatibility guard explained: refuses legacy commands with actionable direction to `crewdesk-cli`. |
| **Cross-Platform Scope** | Windows-first native GUI (`eframe`/`egui`/`wgpu`), portable core/CLI on Linux and WSL. |
| **Sidebar Architecture** | Left resizable sidebar split vertically: Agents on top (with AutoFocus), Recent conversations on bottom (with search and single-click resume). Breakpoints documented (Expanded >=1100px, Rail 800-1100px, Overlay <1100px, Hidden <800px). |
| **Safe Resume & Privacy** | Documented pure metadata parse (`PendingValidation`), verified cwd existence, typed argv arrays, zero launch on missing cwd (Review148 L2), and toolbar Privacy mode masking. |
| **Window Lifecycle** | Window close (`X`) = Detach (daemon & panes continue in background); explicit Quit-All requires confirmation dialog before sending `QuitAll` action. |
| **Implemented Controls Only** | Covers only code-implemented controls: `zh-TW` and `en` language switch, Dark/Light theme toggle, `F6` focus switch, `Shift` selection, and IME composition safety. |
| **Honest Status Note** | Notes that W1-A safety foundation passed 672 Windows / 662 Linux tests (at `0bad2ff`), while full GUI runtime, Windows IME candidate placement, idle CPU (<2%), and installer packaging remain pending formal acceptance. |
| **Zero Fabricated Screenshots** | **Zero** fabricated screenshots or placeholder image links included in either README. |

---

## 4. File Manifest & SHA-256 Hashes

| Path | SHA-256 | Description |
|---|---|---|
| `README.md` | `B302380210622FF590701AB5E6D4AC13CE38E17273EF9170A88999C314C9D76D` | Traditional Chinese (繁體中文) native product documentation |
| `README.en.md` | `3DC572698A69326A1FA2DE92139FAD494B742451B5F396A9A64C69C72E916B8A` | English native product documentation |
| `docs/team/crewdesk/w1/docs-handoff.md` | *(Self-referential deliverable; SHA256 reported in turn handoff)* | Handoff specification, source references, and NOT_RUN declaration |

---

## 5. NOT_RUN Status Declaration

In strict compliance with `RULE id=SOURCE-ONLY`:
- **Cargo commands (`cargo check`, `cargo test`, `cargo build`)**: **NOT_RUN**
- **GUI runtime execution / display testing**: **NOT_RUN**
- **Daemon / IPC / service connections**: **NOT_RUN**
- **Git mutations (`commit`, `push`, `branch`, `reset`)**: **NOT_RUN**
- **Real session reads / credential inspection**: **NOT_RUN**
- **Author Self-Approval**: **FORBIDDEN**; this handoff is submitted to Lead for independent verification and link validation.
