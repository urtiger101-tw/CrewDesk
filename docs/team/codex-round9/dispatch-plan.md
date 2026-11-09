# Plan and acceptance
1. T1: reproduce round-7 seven-pane counterexample and bounded no-overlap checks; repair only if failing; fmt/clippy/focused tests; independent review.
2. T2: add CF_HDROP quoted paths, DIBV5 detection/read and visible failure status; focused tests and isolated GUI paste evidence; independent review.
3. T3: serialize phases 1–4 from ui-refresh/plan.md, independent review before each next phase; actual before/after isolated GUI screenshots at both requested dimensions; preserve pN/snap/selection/IME.
4. Run full CI-equivalent script at final candidate, report exit codes and NOT_RUN honestly. No git mutations or shared daemon changes.

Human: actual isolated GUI interactions and screenshots; owner visual approval remains pending.
Agent: nonempty focused tests, fmt, clippy, full isolated suite, independent reproduction/review with Odin.
Control: existing dirty changes preserved, no production release target, no protocol/dependency changes, no raw Ctrl+V policy choice.

Use existing tests and supported native automation only. Windows GUI inspection applies agent-desktop and agent-desktop-windows; build/test and GUI verification follow atw-verify-build-test and atw-verify-gui. No remote CI/publication authorization.
