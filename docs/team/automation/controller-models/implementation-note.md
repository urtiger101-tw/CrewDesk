# P1 implementation steering

The baseline is sufficiently known (819 tests pass, unrelated pane-submit baseline failure). Stop broad baseline/CI harness work and implement the requested controller selection now. Do not integrate scripts/p1-verify.sh; it is only temporary preparation. Lead will own consolidated final validation after integration.

Keep the implementation compact: owning Config has controller_model / controller_effort defaults; validate the three requested model IDs with low/medium/high/xhigh/max and preserve Luna/high. Send configured selection in every adapter request including orchestrator propose; JavaScript uses it for actual Responses model/reasoning and host provenance. Rust compares provenance to the selected configuration. Preserve worker effort separately. A nondefault selection must not be silently ignored by a legacy adapter that omits controller identity. Generic default adapters remain compatible.

Use focused existing automation/decision and planner unit tests, and node --test scripts/luna-responses-adapter.test.mjs. Add offline cases for all fifteen new combinations, invalid selection, mismatch and CLI status. No real controller API calls. If packaged fixtures are needed, use CREWDESK_TEST_PACKAGE_BIN pointing to the private target/debug folder containing crewdesk-cli.exe and crew.exe. Do not loop on unrelated native-pane tests.

Lead owns GUI/CLI dispatch/doctor and Sigma process detection in D:/CrewDesk-binary-link; do not edit those files. The live Sigma task probe has already passed. Continue from the present source context and write the actual code before further broad exploration.
