---
name: crew
description: Compatibility pointer for the CrewDesk fork. Use the crewdesk skill and crewdesk-hub commands when CREWDESK_PANE_ID is set.
---

# CrewDesk command redirect

`crewdesk-cli` is a legacy compatibility alias for `crewdesk-hub`; use `crewdesk-hub` in new scripts.

Use [the CrewDesk pane skill](../crewdesk/SKILL.md) and `crewdesk-hub` for this fork. The packaged `crew` executable only prints a refusal and the new CLI name. It cannot attach, start or control a daemon.

Only use `--current` inside a pane with `CREWDESK_PANE_ID`. CrewDesk endpoints are `crewdesk-*.sock`; never pass an original Crew/tmuxlike endpoint or data root. Existing original Crew sessions remain outside this skill's scope.
