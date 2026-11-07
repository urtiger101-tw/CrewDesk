# P2 — deterministic wrapped-submit PTY test under CPU load

Base: `00139c3246240e103f6c5495556a65022e6bdbb3`, branch `fix/hosted-ci-linux-deps`, plus this working-tree change. Rust 1.96.1, local Windows x86_64, 24 logical CPUs. Implementation: P2; independent Sol diagnosis and Terra scoped source review.

## Classification: fixture/test scheduling, with an explicit product limitation

The positive test assumed that an asynchronous real PTY application would finish displaying a 280-character prompt within a fixed **250 ms**. That is not the API contract. The product waits for a raw write/flush receipt, sleeps for the configured settle interval, then checks the exact visible draft and cursor. A write receipt is not an application-render acknowledgement.

Under load the failure snapshot was actually incomplete: `› hando\n`, cursor `(0,7)`, versus the requested 280 characters. The result was `unconfirmed / pasted / composer_target_not_confirmed`; **no Enter was sent**. Other failures showed an empty composer during redraw. The State mutex makes each parser snapshot coherent, but application output may still be incomplete between read chunks.

**Can a real user see this under load? Yes.** An application that has not rendered the complete draft by its configured settle observation can produce the same conservative result. The real default is **2000 ms**, not this test's 250 ms. Neither help nor the operator contract guarantees eventual submission: `skills/crewdesk/SKILL.md` documents `pasted` as write-completed/no-Enter and requires inspection of `unconfirmed`, not automatic resend. This task preserves that contract. It does not establish real Codex/Claude/Sigma failure rates at the default interval, or remove that liveness limitation.

## Reproduction and root-cause evidence

Evidence root: `target/p2-submit-flake/`.

- **Controlled baseline:** 48 normal-priority, busy-loop Python worker processes on the same 24-CPU machine. All workers remained alive during every trial; owned handles were terminated/waited afterwards. Each trial discovers and executes exactly the named Rust unit test.
- **Before fix: 30/30 failed (100%)**, native test exit 101; see `before/results.json` and numbered logs. The outer measurement runner's completion status is not used as a test-pass result.
- The old Windows fixture read one byte, repainted its entire growing prefix, and flushed after **every byte**. Those growing-prefix redraws alone format roughly **41,860 UTF-8 bytes** for this 280-byte ASCII payload (a source-derived stdout volume, not a measured ConPTY wire-byte count). After soft wrapping, `CR` plus line-clear restarts on the current continuation row rather than the composer's original row.
- A separate, successful input trace captured **281 application-input bytes**: the exact 280-character prompt plus `CR`, **without bracketed-paste delimiters**. The parent still writes the expected bracketed paste and one Enter. Therefore the Windows fixture cannot use the Unix closing delimiter as its completion signal. See `input-trace-test.log`, `input-trace/*.bin`, and `trace/receipt.json`. Temporary trace instrumentation was removed.
- Batching and anchoring the fixture alone still failed **25/30 (83.33%)** under the identical CPU workload (`after/results.json`). This rules out treating output-volume reduction as a complete synchronization fix: the fixed wall-clock readiness assumption itself was invalid.

## Fix

Changed source: **`src/api/pane/submit.rs` only**.

1. The fixture consumes input in batches and anchors whole-composer redraws with clear/home. It retains the Unix delimiter-driven behavior and the existing raw-mode/UTF-8 setup.
2. The positive wrapped case now synchronizes on **complete exact fixture text and cursor**, using the existing 10-second fixture bound, before the core proceeds to its own exact-state check and one Enter. This is a readiness predicate, not a longer fixed sleep.
3. A private `submit_with_settle` boundary permits that test to control the settle operation. The production `submit_checked` entry still passes **`std::thread::sleep`** at the same point with the same validated duration. Its original function body is otherwise identical; the source-equivalence check is recorded in `summary.json`. Production settle/observation/write timeouts, result semantics, identity checks, mismatch refusal, and paste/Enter counts are unchanged.
4. The new deterministic partial-echo mock calls the **real production entry point** with `Some(0)`. It asserts `unconfirmed/pasted`, the exact bracketed-paste bytes, and **no CR**. A later injected complete display is recognizable and does not add input in that synchronous test. No deferred retry exists in the unchanged submission logic; the immediate assertion is not a general scheduling proof about hypothetical future tasks.
5. `FixtureGuard` now owns cleanup for every spawned submit fixture, including panic/startup failure. It removes the private pane through existing `State::kill_pane`, closing the child and PTY instead of relying on success-only `child.kill()` statements. The intentional pane-removal test retains its own removal action.

The positive test now establishes **one-Enter delivery when its fixture is ready**, not that every real application will render within 250 ms. Existing exact-write, `ENTERS=1`, `ENTERS!=2`, and `submitted/enter_attempted` assertions remain intact. No safety guard was relaxed to make the test pass.

## Same-load validation

| Stage | Extra CPU load | Failures / trials |
| --- | --- | --- |
| Original fixture + fixed-time positive test | 48 normal-priority workers | **30/30** |
| Batching/anchoring only | Identical worker program/count/priority | **25/30** |
| Predicate-synchronized positive fixture + owned cleanup | Identical worker program/count/priority | **0/30** |

Initial final-behavior run: `after-final/results.json`, **30/30 pass**. After the mechanical Clippy `while let` correction, the exact final source also passed **30/30** (`after-final-lint/results.json`). Worker source hash, count, priority, lifetime, and per-trial liveness match the baseline; all workers were stopped afterwards. Final source hashes, native failure counts/causes, and workload equality are recorded in `summary.json`. This is a controlled synthetic workload comparison; the rest of the desktop and OS scheduling were not controlled.

## Guardian and process control

Every test and measurement ran through **`scripts/crewdesk_guarded_checks.ps1`**, including compilation via `cargo test --no-run`, focused tests, CPU-load trials, and full-suite validation. The CPU workers are owned subprocess handles with a 300-second self-expiry, and are explicitly terminated/waited in `finally`.

The unsuccessful intermediate load run caused the guardian to retain a block after detecting one short-lived fixture descendant. The protected daemon identity was stable. That fixture exited naturally; all owned load workers stopped, a read-only process inventory found no remaining worktree processes, and all eight original process identities matched. The main execution lead archived the block and recorded these recovery conditions before removing **only that owned block**. See `recovery.json` and `after-load-v2/guardian-block.retained.json`. The guardian implementation/policy was not changed or bypassed, and no process was killed during recovery. The cleanup guard addresses the failure-path ownership defect.

No hosted CI, git add/commit/stash/checkout/push, installed binary update, original daemon restart, or user-process termination was performed.

## Final verification

- Focused submit tests: **18 passed, 3 subprocess fixtures ignored** in the main harness; the required fixtures are invoked explicitly by the PTY tests.
- Final-source 30-run same-load repetition: **30/30 PASS**, zero failed trials.
- `cargo +1.96.1 fmt --all --check`: **PASS**, exit 0.
- `cargo +1.96.1 clippy --locked --workspace --all-targets -- -D warnings`: **PASS**, exit 0.
- `cargo +1.96.1 build --locked --bins`: **PASS**, exit 0.
- `cargo +1.96.1 test --locked --workspace --all-targets --no-fail-fast`: **PASS**, exit 0; **914 passed, 0 failed, 5 ignored**. The wrapped-submit case passes in the full parallel run too.

Final receipt: `target/p2-submit-flake/final-complete/receipt.json`. Independent Terra review: **APPROVE** for the wait boundary and private cleanup scope; reviewer ran no tests. Execution evidence belongs to the implementer.

Final read-only inventory: all **8** original crew/CrewDesk process identities unchanged, **no worktree process survivors**, and **no guardian block remaining** (`summary.json`). No source changes occurred after the final 30-run workload measurement.

**NOT_RUN:** hosted Windows/Linux CI, live real-agent submissions under load/default 2000 ms, native GUI acceptance, and release packaging. No real-agent acknowledgement or execution guarantee is implied by the display heuristic.
