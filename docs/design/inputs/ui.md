# CrewDesk native desktop UI input — CD-1-UI revision 1

Status: **PROPOSED / not approved**. This is an authored design input for the lead's frozen specification and Claude review. It is not a rendered application or an implementation acceptance result.

## Task acceptance and boundary

| Field | Value |
| --- | --- |
| task_id / revision | CD-1-UI / 1 |
| actor_instance / role | cd_ui / ui_designer |
| base_sha / source head_sha | `a56b20d22ca88ed13ad1c8427b989092502dfa5a` |
| worktree | `D:/CrewDesk-design-ui` |
| write_scopes | `docs/design/inputs/ui.md`, `docs/design/inputs/tokens.json`, `docs/design/inputs/crewdesk-wireframe.svg` |
| intended outcome | Implementable visual contract for the Windows native client, preserving Crew's semantic theme and language system |
| acceptance IDs | UI-A1 source reuse; UI-A2 layout/DPI; UI-A3 components/states; UI-A4 privacy/localization; UI-A5 inspectable documents and evidence |
| dependencies | Architect selects toolkit/grid contract; UX owns flows, input routing, session-index/resume/privacy contract; lead reconciles and freezes; Claude reviews before source/dependencies |
| budget | One local design pass plus targeted corrections. No dependency installation, paid usage, source changes, runtime commands, real sessions, prompts, or external writes |
| recipients | Lead integration, then desktop/frontend engineer and accessibility specialist |

The skill's generic starter palette is intentionally replaced with actual Crew tokens, as the owner's explicit reuse requirement takes precedence. Its component/state and contrast methods are retained. Toolkit-specific APIs, fonts bundled with an SDK, accessibility APIs and renderer choices remain architecture decisions.

## Design decision

Windows-first, restrained native workbench: OS-managed caption/frame; an opaque LEFT sidebar; separate main tab strip and toolbar; a spacious terminal canvas; thin rules; one accent for selection and keyboard focus. This adapts the density/geometry of the skill's industrial workbench to Crew Studio colors. No borrowed orange palette, blur, shadow dependency, glow, moving spinner, or custom caption buttons. The native frame owns corner radii, system menu, dragging, Snap and caption controls. Product content uses 4 DIP control corners and square tiled panes. All dimensions below are project proposals in device-independent pixels (DIPs), not framework or Microsoft mandates.

Primary operations remain focus an agent, read/type in a pane, change terminal tab, split/zoom a pane, and resume a recent conversation. Agents always occupy the upper sidebar section; Recent conversations the lower section. Each has its own scroll position. The main terminal retains the most space. A selected agent/pane and keyboard focus are distinct states.

## Source inventory and invariants

Inspected in this worktree at the base above:

| Source | Reused contract |
| --- | --- |
| `src/theme.rs` (`ThemeCfg`, `Theme::resolve`, `PRESETS`, glyph tables) | Existing named semantic colors, per-token overrides, ASCII/mono behavior, explicit VT colors and theme-dependent glyphs |
| `src/semantic.rs` (`Presentation`, state descriptors, `DONE_VISUAL_WINDOW`) | Canonical lifecycle remains separate from display metadata; newer Aurora glyphs and localized state keys; recent done visual window is 5 s, not a GUI completion detector |
| `src/render/sidebar.rs` | Agents grouping/identity, stable pane target, attention shape+word, safe display-width cuts |
| `src/render/status.rs` | Window/tab rollup precedence: blocked, done, working, unknown, idle; idle rollup omitted; unread and zoom flags |
| `src/render/panes.rs` | Pane identity/title, explicit output colors, copy mode, host-loss and restored states |
| `src/render/toolbar.rs` | F1–F12 action order and configured action labels/commands; overflow uses the same action model |
| `src/config.rs`, `src/i18n/mod.rs`, `src/i18n/catalog/render.rs` | Default Studio; `lang=auto/en/zh-TW`; per-client resolution; paired catalog entries and existing key meanings |
| `src/server/autofocus.rs` | off/blocked/on; window/session/all scope; indicator and scheduling policy remain core-owned |
| `docs/team/ui-ux/studio-theme.md`, `docs/team/ui-ux/ui-spec.md` | Existing restrained Studio direction, shapes + words, no animation, preserve explicit child VT colors. Historical checks in these files are not CrewDesk evidence |
| `docs/team/crewdesk/brief.md` in lead tree; Crew log146 | Current owner boundaries, left split sidebar, native client, screenshots/DPI/IME/CPU requirements |

Do not copy the old TUI's right sidebar, cell dimensions, obsolete default ANSI assertion, or historical implementation proposals into the GUI. The current source is authoritative. Do not use the TUI renderer as the GUI renderer. Do not infer completion from output activity or implement a second GUI auto-focus scheduler. Titles and state are projections of typed core/index data, not parsed terminal screenshots.

## Dimensions and responsive behavior

`W,H` mean the **actual native client rectangle**, excluding caption/frame/taskbar. The OS owns the caption; 32 DIP is a schematic reservation in the SVG/table only. At runtime always measure the actual client rectangle and monitor work area. Preferred initial client size: 1280×768, clamped to the current work area. Minimum requested client: 560×300; if the OS work area is smaller, fit the work area and use compact overflow, rather than placing controls outside it. Persist sizes in DIPs and restore onto a visible monitor.

| Region/component | Normal specification | Compact specification |
| --- | --- | --- |
| Sidebar | 320 default at W≥1440; 280 default at 1100≤W<1440; user resize 280–480, with ≥640 main width | W=800–1099 starts at 48 rail; W<800 starts hidden. A stored expansion may remain only when main width≥640 |
| Sidebar divider | 6 wide drag target, 1 visible rule; keyboard-resizable; double-click restores default width | Rail has same 6 allocation but no drag affordance; hidden sidebar allocates 0 |
| Sidebar overlay | Used when opening full sidebar would leave main width<640; width `min(360,W−32)`; left anchored, owns pointer/keyboard until dismissed | Terminal view is covered temporarily, never resized by the overlay. Esc closes; focus returns to trigger |
| Sidebar split | 8 high target, 1 visible rule; default Agents 55% / Recent 45% of available sidebar height after subtracting splitter; clamp Agents≥160, Recent≥176 | When height cannot satisfy both, each section has header 44 + at least one 56 row; AF moves to toolbar overflow and Recent search becomes a header action. If even both 100 minima cannot fit, a single vertical navigation scroller retains Agents above Recent; splitter disabled with explanation |
| Main tab strip | 40 high; tab 144–240 wide; active tab min112; 36 new-tab and overflow targets | 36 high; active tab min96; keep active, new-tab and all-tabs chooser visible; other tabs scroll/overflow |
| Toolbar | 44 high, 36 controls; 8 padding at ends, 4 between controls, 12 between groups | 36 high; sidebar toggle + New + More always visible. Other actions move to overflow without losing shortcuts |
| Global status | 28 high, 12 text; left connection + view context; right blocked/working/done counts and explicit AF mode | 24 high; connection/AF glyph+short label remain; expanded details in keyboard-accessible status popover |
| Pane header | 32 high; glyph20 + name + localized state + stable pane ID; 36 header action hit region may extend into header padding | 28 high. State and pane ID survive; truncate name, then put extra actions in menu |
| Pane content | 8 padding on each edge; 15 mono type / 22 baseline line height; OS text fallback for CJK | Same font metrics unless user changes terminal font; never shrink text to fit more panes |
| Pane gap/minimum | 6 gutter; preferred each pane≥320×220 including header | Existing layout too small: temporary focused-pane view plus visible “1 of N · compact view” control; keep original preset to restore. Creation of a new split that cannot meet minima is unavailable with a reason |
| Agent/Recent row | 56 min high; 12 horizontal inset; first line identity/title, second line state/project/time; glyph20; fixed pane-ID slot40 | Use vertical scrolling, never smaller text; Recent can become one title line plus agent/time metadata |
| Dialog | Preferred width480, max640; inset24; actions36 high; content scrolls | Width `min(480,W−32)`; max height H−32; 16 inset; action row remains visible and can stack |

A rail contains only named Agents/Recent openers, not unlabeled per-agent state dots. Their tooltips and accessible names include counts. Opened lists always expose glyph + localized state label. “Hide sidebar” frees all width; the toolbar's sidebar opener remains reachable. Resizing/collapse remembers user preference separately from a temporary responsive presentation. It must not close panes or acknowledge attention.

For tiled panes: 2×2 needs main width≥646 and terminal workspace height≥446 (two 320×220 pane boxes plus 6 gutter). Side-by-side needs width≥646 and height≥220. Failure to fit creates an explicitly indicated temporary focused view, not invisible terminal text behind clipped panes. The exact GUI viewport/daemon-size behavior must be reconciled with the architect before implementation; a shared core layout must not be changed silently merely because one GUI shrinks.

The following **arithmetic examples** assume a schematic native caption of 32 DIP and no extra frame/taskbar subtraction. They describe a maximized physical envelope, not measured Windows client sizes. Main workspace height excludes tab strip, toolbar and status. The runtime may be smaller and must use the same formulas.

| Physical envelope / OS scale | Logical envelope | Assumed client W×H | Default sidebar allocation | Main terminal workspace W×H | Layout implication |
| --- | --- | --- | --- | --- | --- |
| 1920×1080 / 100% | 1920×1080 | 1920×1048 | 320+6 | 1594×936 | 2×2 fits; default opening remains one spacious pane |
| 1280×720 / 100% | 1280×720 | 1280×688 | 280+6 | 994×576 | 2×2 fits: each 494×285 |
| 1920×1080 / 200% | 960×540 | 960×508 | 48+6 rail | 906×396 | 2×2 does not fit height; focused view is explicit; side-by-side fits |
| 1280×720 / 200% | 640×360 | 640×328 | 0 hidden | 640×232 | One pane; sidebar opens as 360-wide overlay; all commands available in More |

At W<800 use compact row heights; at W≥800 use normal row heights. OS **text scale** is separate from DPI. At 200% text scale grow body line height20→40 and controls to at least line-height+16; tab strip≥56, toolbar≥64 and status≥48; rows≥96; dialog text wraps. Terminal font also follows the chosen text-scale policy and its grid metrics are recomputed. At 640×328 client this leaves only 160 high for workspace, so use one pane and vertically scroll dialogs/navigation. No promise of four visible readable panes at that size. Every essential action has an overflow/menu path. Never impose the 560×300 minimum as 1120×600 **logical** pixels at 200% DPI.

## Theme and component tokens

`tokens.json` is a documentary semantic source, not a new Crew config format. Components use semantic aliases, never raw palette colors. Dark mode uses current **Studio** values; Light uses current **light** values. Expose existing preset names in settings when implementation supports them; an explicit `dark` preset still resolves its own colors, rather than being renamed Studio. Do not change Crew's default in this design task.

Crew `light` and `dark` do not define `pane_bg`, `pane_fg` or sidebar colors, so TUI `Reset` depends on a host terminal. A native client has no such host. This proposal resolves default GUI Light surfaces to `light.bar_bg=#e5e7eb` and default foreground to `light.bar_fg=#1f2937`; Studio uses its explicit pane/sidebar pairs. Explicit child ANSI/RGB cell colors remain unchanged. Per-token overrides apply once at the theme boundary; `reset`/ANSI resolution and high-contrast handling require a documented renderer palette from the architect, not arbitrary per-widget guesses. No reading/importing the live original Crew configuration is authorized.

| UI semantic role | Studio source/value | Light source/value |
| --- | --- | --- |
| terminal canvas/default foreground | pane_bg `#14161b` / pane_fg `#d0d2d7` | bar_bg `#e5e7eb` / bar_fg `#1f2937` GUI fallback |
| sidebar, toolbar, tabs, dialog | sidebar_bg/bar_bg `#1b1d22` | bar_bg `#e5e7eb` |
| text primary / secondary | sidebar_fg `#d0d2d7` / muted `#a4a8b1` | bar_fg `#1f2937` / **same bar_fg** |
| accent / keyboard focus | accent/border_active `#a7bdcc` | accent/border_active `#0e7490` |
| strong interactive boundary | muted `#a4a8b1` | border `#6b7280` |
| decorative separator only | border `#60646e` | border `#6b7280` |
| primary button fill / label | accent `#a7bdcc` / bar_bg `#1b1d22` | **bar_fg `#1f2937` / bar_bg `#e5e7eb`** |
| status working / blocked / done / idle | `#e5c07b` / `#e89aa1` / `#a9c997` / `#a4a8b1` | `#a16207` / `#b91c1c` / `#15803d` / `#6b7280` |
| error glyph / message | blocked / text primary | blocked / text primary |

Light accent and some state colors are suitable for nontext cues against the selected Light surface, but not small text. Thus all Light state words, links, action text and secondary metadata use text primary; links additionally underline. The label hierarchy uses position/weight/size rather than low contrast. Filled buttons retain identical fill on hover/press; hover adds strong outline and press adds inner outline. Disabled uses outlined geometry and a visible reason; no opacity that makes essential text unreadable.

Measured opaque sRGB ratios using `(Lmax+.05)/(Lmin+.05)` and standard sRGB linearization (calculated locally, not screenshot measured):

| Pair | Studio | Light | Design disposition |
| --- | ---: | ---: | --- |
| Primary text / chrome surface | 11.14610 | 11.85625 | ≥4.5 |
| Original muted / chrome | 7.07732 | 3.90479 | Light muted restricted to icons, labels use primary |
| Accent / chrome | 8.66682 | 4.32743 | ≥3 focus cue; Light accent not small text |
| Original border / chrome | 2.84668 | 3.90479 | Studio border decorative only; use muted for necessary outlines |
| Working glyph / chrome | 9.76153 | 3.97641 | ≥3; state word separately uses primary |
| Blocked glyph / chrome | 7.68242 | 5.22582 | ≥3 |
| Done glyph / chrome | 9.22443 | 4.05107 | ≥3; state word separately uses primary |
| Primary button label / fill | 8.66682 | 11.85625 | ≥4.5 |

Studio focus against terminal canvas is 9.30254. All ordinary labels also retain ≥4.5 on the canvas. Do not put colored state glyphs on a filled selected-row background: list selection keeps the normal surface, adds a 3 DIP leading accent bar, `›`, and emphasized name. Keyboard focus is a separate 2 DIP outline with a 2 DIP gap on the unfilled surface; it must not be obscured by the selected cue. Pane focus uses its outline + emphasized header + “current” label, not color alone. Windows high-contrast mode should resolve to system foreground/background/highlight colors; actual mapping and Narrator remain NOT_RUN.

## State vocabulary and component behavior

Consume the core's `Presentation` state, `word_key`, glyph and color role. Preserve the distinction between canonical `status` and display `state`. The current legacy glyph table and newer semantic glyph table differ: **do not combine the meaning of one with the shape of the other.** For Studio/Light compatibility use the selected preset's legacy glyph set unless the lead freezes a coherent migration to `Presentation.glyph`; render catalog words in either case. ASCII is the same selected set's fallback. The documentary SVG explicitly shows the Studio legacy set.

| State | Legacy Unicode / ASCII | Existing semantic Unicode | Label en / zh-TW (catalog) | Meaning |
| --- | --- | --- | --- | --- |
| idle | ○ / - | ○ | idle / 閒置 | Core says idle, not evidence of successful completion |
| working | ● / @ | ◐ | working / 執行中 | Core working status, no spinning animation |
| blocked | ▲ / ! | ● | needs input / 待回應 | Emphasized; attention uses shape+word |
| done | ◆ / + | ✓ | done / 已完成 | Core display timing/acknowledgement, no new GUI timer |
| unknown | ? / ? | ? | unknown / 未知 | Do not present as idle |
| host lost | ! / ! | ! | host lost / 終端主機已離線 | Separate error banner; terminal image marked stale |
| restored / resume requested | ○ / - | ○ | existing `render.restore.*` labels | Never “working” until confirmed by core |

| Component | Structure and states | Keyboard and feedback |
| --- | --- | --- |
| Native caption | Product icon + `CrewDesk`; optional user-chosen workspace alias. Actual native minimize/maximize/close | OS shortcuts/Snap/system menu; close detaches. Menu's distinct “Quit all…” is destructive and opens consequence/count confirmation |
| Agent list | Header, explicit AF row, grouped rows. Rest=normal; hover=strong outline; pressed=inner outline; selected=leading bar+pointer+bold; focus=separate outline; disconnected rows remain visible/stale | Up/Down/Home/End move within list, Enter focuses stable pane target; no target changes merely due to hover. Error “Could not focus pane” + reason + retry; removed pane shows unavailable |
| Recent list | Header + search, title+agent+project alias+localized time, independent scroller. Loading uses “Reading local conversations…” without invented progress; refresh retains old rows marked stale | Enter/click opens via UX resume contract into a new pane/tab. Row pending prevents duplicate activation; failure retains row and offers retry/details. No automatic batch launch; multiple opens require confirmation |
| Tab strip | Each tab represents a Crew window, not a new conversation identity. Active underline + emphasized label + current marker. Attention glyph+label/count, unread and zoom flags. Inactive tabs never lose their state to truncation | Tab enters selected tab; arrows move tab focus; Enter activates. Ctrl+Tab/Ctrl+Shift+Tab reserved as desktop tab navigation, subject to UX input-routing freeze; close action explicit menu/button, never triggered by selection |
| Toolbar | Same existing action order/config as Crew; labels reuse `render.toolbar.*`; F-key chips retain mapping. Layout presets grouped under Layout menu with descriptive pane diagrams | Overflow contains every hidden action and shortcut. F1 hide toolbar retains a View/menu path to restore. Disabled splits/copy/paste give reasons. Pressed is not success |
| AF indicator | Always an explicit mode incl. Off (existing core indicator is empty for off). Uses label+mode, no green ambiguous dot. on/blocked reuse `render.auto_focus.*`; new off label proposed | Open popover with Off / Needs input / Needs input and done, scope, and current pause reason. UI reflects core mode and guards. Pending IME/selection/dialog guard is UX/core-owned; no visual focus jump while a modal owns focus |
| Terminal pane | Header + grid + scrollbar/copy indicator; stable ID visible; stale host banner above image; IME composition belongs to terminal input path | Focus visibly returns to terminal after explicit action; mouse selection and copy state visible. Candidate rect tracks actual caret; no overlay can cover it. Keys pass through according to UX contract; ordinary terminal Tab is not stolen by chrome |
| Search/input | Visible “Search recent conversations” label (not placeholder only), clear control, strong outline; focus independent of selection | Esc clears only when contract says so, otherwise closes overlay; validation errors inline. Sensitive strings must not enter logs or tooltips |
| Buttons/menus | Rest/hover/pressed/focused/disabled/loading/error/success as above; 36 min targets, body14; full accessible name for icons | Enter/Space activate buttons. Menus use arrows/Enter/Esc; focus returns to opener. Loading text names the operation; disabled cannot execute |
| Splitters | Grip appears on hover/focus; 6/8 target with 1 visible line, resize cursor; minimums never crossed | Focusable through chrome navigation; Left/Right for width, Up/Down for height, 8 DIP step, Shift=32; Home restores default. Escape cancels current drag |
| Dialogs | Named title, wrapped consequence, inline error, cancel/primary footer. Destructive Quit all uses exact action label and pane count; avoid raw session titles in confirmation | Initial focus on safe/cancel action for destructive dialogs; Esc cancels; focus contained; after close return to initiating control/pane. Failure stays open with reason; success only on acknowledgement |
| Status/banner | Persistent disconnect/host-loss inline message; short success notice never replaces pane/tabs. Copy/paste mode labeled; connection retry visible | Announce meaningful state changes through native accessibility once implemented, not each terminal frame. Dismissible info has a key path; persistent failures remain until resolved/dismissed explicitly |

The native application needs an explicit chrome navigation command (proposed F6 / Shift+F6) between Agents, Recent, tab strip, toolbar and terminal; dialog focus is temporary. This shortcut and Ctrl+Tab behavior are **proposals to UX**, not a replacement of Crew prefix/terminal key handling. Inside terminal focus, unreserved keys including Tab reach the terminal. A shortcut help dialog lists GUI and forwarded terminal keys. Name/Role/State/Value exposure is an implementation requirement, not an accessibility pass claim.

## Empty, error and privacy presentation

| Condition | Visible content / next action |
| --- | --- |
| No active agents | “No active agents” / “尚無執行中的代理”; secondary “Open a terminal tab to begin” / “開啟終端分頁以開始”; New tab action. Do not copy the CLI-only report-agent help line as the GUI empty state |
| No recent sessions found | “No recent conversations” / “沒有最近的對話”; explain supported local sources and Refresh; no transcript placeholder |
| Search no matches | “No matching conversations” / “沒有符合的對話”; Clear search action |
| Index loading/partial parse failure | Keep results stable; text “Reading local conversations…” / “正在讀取本機對話…”; bounded summary “Some conversations could not be read” / “部分對話無法讀取”; safe diagnostics, no file contents/tool output |
| Resume failed/missing executable/cwd unavailable | Row-level reason and Retry/Choose target as UX allows; do not replace existing pane or claim resumed before daemon/agent acknowledgement |
| Disconnected client | Banner “Disconnected — terminal view is not updating” / “連線已中斷，終端畫面暫停更新”; Retry; input visibly unavailable until attached |
| Restored terminal | Existing `render.restore.not_running` and `render.restore.requested`; explicit resume action; never show stale buffer as live output |

OS caption, taskbar previews' metadata, notifications, errors and diagnostic logs must not contain prompt-derived titles, full paths, transcript snippets, tool outputs or credentials. Caption defaults to `CrewDesk`, with an explicitly chosen alias permitted. Recent rows consume only the index's sanitized single-line title and project alias. Ellipsis is grapheme-safe; no control/bidi override execution. A tooltip must not reveal the untruncated original or hidden path. A keyboard-accessible details view can expose the same **sanitized** full title, never raw source text. Redaction and caps are UX/index boundary responsibilities; the GUI must not promise that arbitrary first-prompt text is secret-free. A missing/withheld title is `Untitled conversation` / `未命名對話`, not an error. Privacy-mode and screenshot policy, if added by UX, must apply to visible rows as well as accessibility names. Fixtures in the SVG are synthetic.

## Localization and typography

Reuse `Lang::resolve`, `tr/trf` and paired English/zh-TW catalogs. Do not add a parallel GUI translation framework. JSON status/API keys stay English as now. UI copy in this input is proposed paired catalog content, not new source. Existing labels used verbatim: `render.sidebar.title`, `render.state.*`, `render.status.current/zoomed/unread`, `render.toolbar.*`, `render.auto_focus.*`, `render.restore.*`. Existing toolbar “new / 新視窗” refers to a Crew window, represented as a GUI tab; supporting tooltips can explain that distinction without changing core command meaning.

Proposed additional keys under `gui.*`: `recent.title` Recent conversations / 最近的對話; `recent.search` Search recent conversations / 搜尋最近的對話; `recent.untitled` Untitled conversation / 未命名對話; `sidebar.show/hide`; `autofocus.off` AF:off / 自焦：關閉; `view.compact` Compact view / 精簡檢視; `close.detach` Detach window / 離開視窗; `quit_all` Quit all… / 結束全部…; and paired empty/error/loading/dialog copy in the previous sections. UX/lead approves final wording and adds both catalogs together. Text must remain text, not baked into artwork.

Use installed Windows UI text: Segoe UI Variable if available, else Segoe UI, with Microsoft JhengHei UI/OS fallback for Traditional Chinese. Body14/line20, metadata12/line18, panel heading14 semibold/line20, dialog title20/line28. Terminal default: installed Cascadia Mono if present, else Consolas, with CJK fallback from the OS; no bundled font required. Cell widths and baseline come from the renderer's actual font metrics, never from the SVG. Test combined CJK, combining marks and emoji without assuming one glyph=one cell. Full name/details remain reachable when text is ellipsized. Keep terminal and UI font choices distinct but each consistent.

## Asset inventory

| Asset | Source/license/use |
| --- | --- |
| Semantic colors, existing glyphs and catalog text | Crew source in this repository; repository MIT `LICENSE`; preserve license/history |
| `tokens.json` | Original documentary adaptation in this task; no third-party theme copied |
| `crewdesk-wireframe.svg` | Original vector documentary diagram with synthetic labels; no embedded images, scripts, fonts or external assets; repository license |
| UI/terminal fonts | Installed OS fonts only; referenced by name, not redistributed; actual availability/license of any future bundling must be checked separately |
| Product app icon | NOT_RUN / next owner: lead + packaging/design. This task does not claim a final icon or reuse third-party agent trademarks |
| Native caption icons | OS-managed controls, not drawn/bundled by this task |

Primary guidance checked 2026-11-03: [Microsoft title bar design](https://learn.microsoft.com/en-us/windows/apps/design/basics/titlebar-design) for native caption behavior; [Microsoft responsive sizes](https://learn.microsoft.com/en-us/windows/apps/design/layout/screen-sizes-and-breakpoints-for-responsive-design) for available-window/effective-pixel reasoning; [W3C text contrast](https://www.w3.org/WAI/WCAG22/Understanding/contrast-minimum.html) and [nontext contrast](https://www.w3.org/WAI/WCAG22/Understanding/non-text-contrast.html) for the 4.5/3 quality baselines. This native product is not claimed legally WCAG-conformant; static ratios do not prove assistive-technology support. Specific dimensions/breakpoints above are CrewDesk proposals, not copied platform requirements.

## Acceptance and evidence handoff

| ID | Check/status for this design input | Implementation acceptance / next owner |
| --- | --- | --- |
| UI-A1 | PASS: source inspection and explicit exact-color mapping; source paths above | Lead freezes glyph strategy and Reset/ANSI fallback; engineer consumes semantic aliases without changing explicit child colors |
| UI-A2 | PASS: DIP formulas and four envelope examples documented; **actual sizing NOT_RUN** | Real native windows at 1920×1080 and 1280×720, 100/200% DPI and separate 200% text scale; record actual client dimensions, both locales/themes; verify divider bounds, rail/overlay/overflow and focused compact view |
| UI-A3 | PASS: dimensions, component/state/keyboard intentions documented; **interactions NOT_RUN** | Keyboard-only focus/resume/new tab/close-detach/quit-all; selected and focused distinction; all states including failure and stale data |
| UI-A4 | PASS: catalog keys, proposed paired copy and title privacy boundary recorded; **privacy/IME runtime NOT_RUN** | Synthetic secret-like titles, long CJK/emoji paths, missing agent/cwd, malformed/partial index; inspect captions/tooltips/logs/accessibility names. Real Bopomofo IME candidate position and character retention with terminal focus |
| UI-A5 | PASS: JSON/XML structural checks and opaque contrast calculations (recorded in final handoff) | Independent Claude spec review and lead freeze remain NOT_RUN; SVG is a diagram, never screenshot evidence |
| Runtime gates | NOT_RUN: no GUI binary or native product changed; no Cargo/build/daemon/test execution in this scope | Engineer runs wave gates and real renderer/input checks after approval |
| Accessibility | NOT_RUN: Narrator/UI Automation, forced colors, focus/text sizing in real GUI | Accessibility specialist verifies Name/Role/State/Value, keyboard escape paths and high contrast; record toolkit limitations |
| CPU / rendering | NOT_RUN: four private panes idle<2%, FPS/latency, renderer colors/selection/caret | Spike/graphics engineer measures approved private daemon setup; a design or SVG does not satisfy this gate |
| Git/CI/PR/release | N/A: document input only; no source/dependency/commit/push authority in this task | Lead owns integration and subsequent engineering gates |

Command evidence (Windows PowerShell, cwd `D:/CrewDesk-design-ui`): local Python 3 `python -B -X utf8 -` contrast calculation exited 0; exact ratios above. Structural validation and hashes are supplied with the handoff. The validator checks authored document data only and does not execute product tests. No original Crew runtime/state/config or real sessions were accessed.

Handoff disposition: **PROPOSED**; task document checks can PASS independently of design approval. Remaining decisions: toolkit/native accessibility capability, viewport resize semantics, selected glyph strategy, index redaction/title contract, final shortcut routing and product icon. Next owner: lead to reconcile architect/UX inputs, freeze `crewdesk-spec.md`, obtain Claude spec review, then assign implementation. No external side effects were authorized or performed by this UI instance.
