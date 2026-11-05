# CrewDesk Principles

These principles guide scoping, entry-point choice (GUI/CLI/agent), and the definition of done for humans and agents working on this repo.

Mission: Build tools for humans first. Make AI agents flexible collaborators, not the reason humans must change their habits.

1. Understand the real user, the task, and a successful outcome before choosing technologies.
2. Design the simplest natural human workflow. A GUI is not mandatory; use GUI, CLI, voice, or other interaction styles according to real users.
3. Offer structured agent automation (API, CLI, MCP, Skills) where needed. Reuse domain rules, validations, and permissions across human and agent entry points. Avoid unnecessary architecture for small prototypes.
4. Make the status and outcome of important actions understandable. Permit intervention and correction where appropriate.
5. Automate low-risk operations smoothly. Require appropriate human authorization for high-impact or irreversible actions. Never silently bypass permissions.
6. Build one working end-to-end workflow, check it in practice, and improve based on evidence. Do not represent unimplemented or untested capabilities as complete.

## Lightweight acceptance (only three checks)

- Human: Can the intended person complete the main task and understand the result?
- Agent: If agent operation is in scope, can it perform the required workflow? Otherwise, is future integration reasonably possible?
- Control: Are high-risk and irreversible actions appropriately authorized?

Pass a usable version with minor nonblocking imperfections. More extensive testing is proportionate to the product's risk, impact, and explicit requirements.

## Optional mathematical decision aid

Compare measurable alternatives using V = wH * H + wA * A, where wH > wA, wH + wA = 1, and H, A are normalized human-task and agent-capability metrics. For example wH=0.65, wA=0.35. These weights are illustrative heuristics, not scientific constants or mandatory release thresholds. Required authorization and safety cannot be traded away for a higher score.
