# Profile isolation experiment (spec 4.5)

Executed the installed agy binary directly, with child-only `ANTIGRAVITY_APP_DATA_DIR` pointing to a unique temporary directory. The shell's agy name resolves to Invoke-Agy; the experiment deliberately used the installed executable to test the named variable's behavior without wrapper changes. USERPROFILE and HOME were preserved. No login or inference command ran.

```text
agy --version: exit 0; stdout version 1.5.3; stderr 0 lines; temporary files 0.
agy models: exit 0; model listing detected; stdout 6 lines; stderr 1 line; temporary files 0.
Python experiment driver: exit 0; temporary directory cleaned.
```

Neither command created a file in the overridden directory. This does not establish that the variable is ignored, nor prove that authentication/session storage is isolated: these read-only commands may not need to create state. **agy multi-account isolation remains UNVERIFIED**. Real second-account login and inference are NOT_RUN; no multi-account support claim is made. Codex account-isolation acceptance still uses simulated echo programs until the owner performs real account checks.

Machine-readable evidence: target/r11-codex/agy-profile-research.json. Model-list content was not printed or persisted in the report.

```text
Agent Role: Implementer (Codex), bounded profile research
Instruction File: agents/implementer/AGENTS.md
Assigned Task: spec 4.5 temporary agy data-directory experiment, no inference
Files Modified: this report; ignored target/r11-codex/agy-profile-research.json
Tests Executed: installed agy --version and agy models with child-only temporary override
Verification Results: PASS command execution; account isolation UNVERIFIED
Unresolved Issues: no temporary state produced; second-account authentication and inference NOT_RUN
Handoff Notes: E may cite this report; no global settings, login, USERPROFILE/HOME changes or secrets persisted
```
