# Automatic agent-kind detection

`crewdesk-cli` is a legacy compatibility alias for `crewdesk-hub`; use `crewdesk-hub` in new scripts.

> CrewDesk fork: use `crewdesk-hub`, `CREWDESK_*` and private `crewdesk-*.sock` endpoints. Original Crew data is never discovered or migrated. See [CLI isolation](crewdesk-hub.md).

Crew can show an agent kind from a live pane process without requiring a hook.
This is a process-name hint, not verification of a vendor binary or knowledge of
the agent's task state. The daemon never launches an agent or a shell probe to
detect it. An installed executable or printed terminal text is insufficient.

Detection is enabled by default and can be disabled without restarting:

```toml
agent_detection = false
```

```sh
crewdesk-hub set agent-detection off
crewdesk-hub set agent-detection on
crewdesk-hub integration explain p1
```

Disabling removes detected hints on the next sample. Re-enabling observes the
current process afresh. Existing explicit reports and their waits are preserved.

## Evidence by platform

| Native platform | Evidence | Coverage and limits |
| --- | --- | --- |
| Linux | PTY foreground process-group leader, `/proc/PID/exe` and bounded `/proc/PID/cmdline` | Recognized native executable, or interpreter script position/package path. An unrelated background process is ignored. |
| macOS | PTY foreground process-group leader and native `proc_name` | Recognized native executable names. A CLI visible only as `node` or `python` needs an explicit report. |
| Windows | Native read-only Toolhelp snapshot and pane-child descendant relationships | Recognized `.exe` names in the pane tree. One unambiguous kind is required. Background children can qualify; this is descendant evidence, not a foreground claim. Node/Python arguments are not inspected. |
| Other platforms | `unsupported` | Explicit reports and existing PTY activity status remain available. |

The sampler runs roughly twice per second. It collects pane identities under the
state mutex, performs process I/O outside that mutex, and checks pane identity
again before applying a hint. Linux rechecks process start time and executable;
command-line input is capped at 16 KiB. Windows takes one process-only snapshot
per sample, caps it at 16,384 entries, and bounds parent walks to 64 steps with
cycle detection. Snapshot errors, unavailable foreground process IDs, inaccessible
process data, ambiguous kinds, or an exited process yield no hint. A successful
sample can restore a hint. No external `ps`, PowerShell or WMI process is launched
by the sampler.

Recognized executable names are `claude`, `codex`, `sigma`, `opencode`, `gemini`, `grok`,
`copilot`, `cursor-agent` (kind `cursor`), `pi`, `omp`, `mastracode`, `kiro-cli`
(kind `kiro`), `droid`, `hermes`, `kilo`, `kimi`, `amp`, `qwen`, `letta`, `maki`,
`muse`, and `aider`. Windows matching is case-insensitive and accepts `.exe`.
The generic name `agent` is deliberately ambiguous and is not matched. The
integration registry may list other hook/diagnostic commands; that list does not
promise every command has native process detection on every platform.

Linux also recognizes scripts in the immediate script argument of `node`,
`nodejs`, `bun`, `python`, or `python3` when their basename matches a known name.
Known `node_modules` package paths include `@anthropic-ai/claude-code`,
`@openai/codex`, `@google/gemini-cli`, `@github/copilot` and
`@mariozechner/pi-coding-agent`. Arbitrary arguments are never searched. Flags
before the script, version-suffixed interpreters, unusual wrappers, containers or
remote SSH commands can therefore need explicit reporting. Neither text banners
nor screen contents are used as agent evidence.

Executable names can be chosen by any local program. A harmless executable named
`codex` receives the same hint; Crew does not verify code signing, ownership or
provider authentication. Detected kind is not an authorization decision.

## Explicit lifecycle remains authoritative

An explicitly reported `AgentInfo` always takes priority over a detected kind.
The detector stores only `detected_agent`; it never changes the explicit agent's
source, kind, name, instance ID, sequence, resume command or semantic state.
Appearing, exiting, replacing, disabling or clearing a detected process cannot
finish or replace an explicit `agent wait`. Restored reports retain existing
restored-report semantics; a hint does not upgrade a restored state.

The one exception is the record of CrewDesk's injected Claude hooks (source
`crewdesk-claude-hooks`, see [agent injection](agent-injection.md#claudes-own-status)).
Claude cannot send `SessionEnd` when it is killed, so once a sample has seen the `claude`
process in the pane and two later samples have not, the daemon releases that record, as
`pane release-agent` would. A failed process snapshot does not count. Records from every
other source are never touched, and with `agent_detection = false` nothing is released.

Without an explicit report, detection supplies a name in the sidebar/title and includes the
pane in `agent list`. Without a program status, Crew uses PTY activity plus an optional
tier-3 prompt heuristic (`attention-heuristic = on|off`, default `on`, quiet window
`attention-quiet-ms = 3000`, clamped to at least `busy-secs`). When a pane has no
explicit report, has a `detected_agent`, and has been quiet for at least the quiet
window, the sampler inspects the last 6 non-empty visible rows case-insensitively
for confirmation prompts (`yes-no`, `allow`, `press-enter`, `numbered-yes`). A match
sets `attention_hint` (`{"source": "prompt-heuristic", "rule"}`), promotes effective
status to `blocked`, and emits edge-triggered `pane.attention {pane, rule, active}`
events. Any new pane output immediately invalidates the hint; when the same prompt is
matched again on newer output, the sampler emits `active: false` for the old match before
`active: true` for the new one, and repeated samples of unchanged output emit nothing.
Turning `attention-heuristic` off clears all hints, and an explicit report always outranks
the heuristic. Because the heuristic only applies to detected-agent panes, plain
shell output never creates a `blocked` state or an automatic focus target.
A quiet process without a matching prompt is still not evidence that a task
completed. Commands that need an
agent instance, including `agent wait` and `agent prompt`, still require an
explicit report. Use `pane` commands for an inferred-only terminal and generic
integration hooks for reliable lifecycle reporting.

## Program status (OSC 7501)

A pane program can report its state through a PTY that forwards OSC sequences.
For example, a POSIX shell can send `printf '\033]7501;state=blocked:app=codex\007'`.
`pane get` and `pane list` then include `"program_status":{"state":"blocked","agent":"codex"}`.
The label is optional. An explicit `pane report-agent` takes priority. Otherwise,
the program state takes priority over PTY activity and prompt hints. Changes to
the effective status from a program report emit `agent.status` with source `osc7501`.

Use `working`, `blocked`, or `idle`. Both `done` and `error` map to `idle`.
`state=clear` removes the report. A nonempty `id` identifies a child report,
which CrewDesk ignores. Program status ends with the root process. A new pane
or a restarted server starts without it. Agent waits and prompts require an
explicit agent instance.

To query support, send `ESC ] 7501 ; ?` followed by BEL or ST (`ESC \`).
The reply uses the same terminator and carries
`7501;?:states=idle,working,done,blocked,error:kinds=permission,question,auth`.

## Tier-2 OSC 133 shell marks (advisory)

`PaneCallbacks` also parses OSC `133;A|B|C` and `133;D[;code]` marks into pane
JSON (`"shell": {"phase": "prompt"|"input"|"running"|"finished", "exit_code": i32|null}`
or `null`) and emits `pane.command_finished {pane, exit_code}` on `133;D`.
Malformed or non-integer exit codes are ignored. This is parser-level support
only and not an end-to-end guarantee: on Windows ConPTY may swallow OSC 133
sequences, and shells require their own shell-integration hooks to emit them.

## Inspect the result

Pane API snapshots expose these separate fields:

```json
{
  "agent": null,
  "detected_agent": {
    "agent": "codex",
    "process_id": 1234,
    "executable": "codex",
    "evidence": "linux-foreground-process"
  },
  "process_detection": {
    "enabled": true,
    "backend": "linux-foreground-process",
    "kind_only": true
  }
}
```

Only the basename is exposed, not process arguments, environment variables or
full paths. In pane JSON, `display.kind_source` is `explicit-report`, `program-status`,
`process-detection`, or `none`. With an explicit report, `detected_agent` can still show secondary process
evidence while `display` uses explicit identity. `agent.detected` events carry a
changed hint or `null` when it disappears. They do not emit `agent.status` or
`agent.released` lifecycle transitions.

`integration list` reports the compiled backend and its kind-only scope; daemon
configuration may disable it. `integration explain` separates explicit reports,
live process evidence and activity heuristics. `integration doctor` still checks
executable files on PATH only, does not start them, and does not claim they are
running or that hooks were installed.

## Local verification

> CrewDesk: the upstream smoke/installer validation commands below are historical and **NOT_RUN for this fork**. Do not execute or merely retarget them: their old binary/environment assumptions require migration. Use the reviewed [Windows guardian](team/crewdesk/w1/guardian.md) and private CrewDesk test roots; namespace/cleanup prerequisites and a built CLI+refusal guard are required. Full local packaging/installer validation is tracked for W4.

> CrewDesk：以下舊版 smoke／installer 指令屬歷史參考，不能直接執行或僅替換 binary；請先使用 guardian 與獨立測試根目錄。


```sh
cargo test --locked --offline --lib
python scripts/agent_detection_smoke.py /path/to/native/crew
```

The smoke copies system `sleep` on Linux/macOS or `cmd.exe` running built-in
`pause` on Windows. It exercises actual pane process evidence, exit/replacement,
printed-name false positives, explicit priority, enable/disable and wait isolation
without paid agents. Unix also checks an argv-name spoof; Linux checks an
unrelated background fixture.

Linux native behavior was exercised during implementation. The Windows selector's
descendant/ambiguity/cycle rules have host-independent unit tests; these are not
native Toolhelp execution. Windows and macOS runtime verification require those
operating systems and must be reported separately. This feature supplies
process-based kind hints, not Herdr's full screen-rule or plugin-manifest state
detection engine.
