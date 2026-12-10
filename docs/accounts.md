# Accounts: separate sign-ins per pane

An **account** lets two people, or one person with two subscriptions, sign in to the same agent
CLIs side by side in one CrewDesk, without either login replacing the other.

- A **profile** says *what* a pane launches (`codex`, `claude --model ...`).
- An **account** says *whose sign-in* the pane uses.

The two combine freely: `--account work --profile reviewer` runs the reviewer profile with the
`work` sign-ins. A pane without an account behaves exactly as before and uses your normal
(default) login.

## How it works

`crewdesk-hub account add work` registers the name in `CREWDESK_HOME/accounts.toml` and creates
a private data directory, `CREWDESK_HOME/accounts/work/`, with one folder per tool:

```text
accounts/work/
  claude/   Claude Code config and sign-in      (CLAUDE_CONFIG_DIR)
  codex/    Codex config and sign-in            (CODEX_HOME)
  gh/       GitHub CLI config                   (GH_CONFIG_DIR)
  gemini/   Gemini CLI home                     (GEMINI_CLI_HOME)
```

When a pane starts under `work`, the hub sets those variables to the folders above, plus
`GCM_NAMESPACE=crewdesk-work` and the marker `CREWDESK_ACCOUNT=work`. Every tool you run in that
pane, and every program it starts, reads and writes its sign-in there.

- Only the account **name** is sent to the hub and saved in the session state. The paths are
  derived by the hub when the pane starts; they never cross the wire and are never written to
  the state file.
- The account wins over everything else for these variables: the hub's own environment, a
  profile's `--env`, the workspace environment and an explicit `--env CODEX_HOME=...`. So the
  account a pane shows is always the account in effect. `CREWDESK_ACCOUNT` cannot be set with
  `--env`.
- A hub that was itself started from inside an account pane (its own environment has
  `CREWDESK_ACCOUNT`) does not pass that account's five variables on to panes without an
  account; their `--env`, profile and workspace values still apply. A hub started without the
  marker passes values you set globally, such as your own `CLAUDE_CONFIG_DIR`, to panes without
  an account exactly as before.
- Account names follow the profile rule, `[a-z0-9][a-z0-9_-]{0,31}`. The Windows device names
  `con`, `prn`, `aux`, `nul`, `com1` to `com9` and `lpt1` to `lpt9` are refused on every system,
  because the name becomes a folder name and the registry and state files can move between
  machines.
- The pane title ends with ` · @work`, and `pane get` / `pane list` report `"account": "work"`.
  Display templates can use `$account`.
- `account add` writes `codex/config.toml` with `cli_auth_credentials_store = "file"` when that
  file does not exist yet, so Codex keeps this account's sign-in in `codex/auth.json` instead of
  the shared Windows Credential Manager. An existing file is never changed.

## Quick start

```sh
crewdesk-hub account add work --description "Work subscription"
crewdesk-hub tab create work --account work
```

Or open the desktop new-tab menu (`▾`) and pick **Default shell · @work**.

In that pane, sign in once per tool:

```powershell
claude            # then type /login
codex login
gh auth login --insecure-storage
gemini            # sign in when it asks
```

Every later pane opened with `--account work` (or a split of such a pane) is already signed in.
Panes without an account keep your normal sign-ins.

Other ways to use an account:

```sh
crewdesk-hub workspace create client --account work
crewdesk-hub pane split p3 --direction right                    # keeps p3's account
crewdesk-hub pane split p3 --direction right --account personal
crewdesk-hub pane split p3 --direction right --no-account       # default login
crewdesk-hub tab create --account work --profile reviewer
crewdesk-hub tab create --account work --command "codex"
```

A split inherits the source pane's account unless `--account NAME` or `--no-account` is given.
A new tab or workspace uses an account only when you name one. An unknown name is refused with
the `account add` command to run.

## What is and is not isolated on Windows

| Tool | Isolated by the account? | Notes |
|---|---|---|
| Claude Code | Yes, for a claude.ai (Pro/Max/Team) sign-in | `CLAUDE_CONFIG_DIR` moves everything under `~/.claude`, `.claude.json` and `.credentials.json`. **Not separated:** a Console (API billing) sign-in made without an API key is kept in `%APPDATA%\Anthropic`, shared by all accounts; and an `ANTHROPIC_API_KEY` in the environment applies to every pane. |
| Codex | Yes, with the seeded `config.toml` | `CODEX_HOME` holds `auth.json` only when `cli_auth_credentials_store = "file"`. If you change it to `auto` or `keyring`, the sign-in may go to the shared Windows Credential Manager. |
| GitHub CLI (`gh`) | Only with `--insecure-storage` or `GH_TOKEN` | `GH_CONFIG_DIR` moves the config, but `gh auth login` stores the token in the shared Windows Credential Manager by default. Use `gh auth login --insecure-storage` to keep it in `gh/hosts.yml`. |
| Git Credential Manager | Namespaced, not separated | `GCM_NAMESPACE=crewdesk-NAME` gives each account its own entries, but they live in the same Windows Credential Manager as everything else. |
| Gemini CLI | Yes | `GEMINI_CLI_HOME` is the folder in which it creates `.gemini`. |
| Antigravity (`agy`) | **No** | It has no documented setting that moves its configuration, and its sign-in is in the Windows Credential Manager. Every pane shares one `agy` login, with or without an account. |

Anything a tool keeps somewhere else (environment variables you set yourself, other credential
stores, browser sessions) is not separated by an account.

## Listing and removing

```sh
crewdesk-hub account list            # name, description, folder, which sign-ins exist
crewdesk-hub account list --json
crewdesk-hub account remove work     # unregister; the folder and its sign-ins are kept
crewdesk-hub account remove work --purge   # also delete the folder
```

`account list` reports only **whether** `claude/.credentials.json`, `codex/auth.json` and
`gh/hosts.yml` exist, never their contents.

- `remove` without `--purge` only unregisters the name and prints the folder it kept. Adding the
  same name again reuses that folder and its sign-ins.
- `remove --purge` also deletes `accounts/NAME/`. It unregisters the name first, so no new pane
  can start under it, and then checks the running hub. If a live pane uses the account (close
  those panes first), or the hub cannot be reached to check, the name is registered again and
  nothing is deleted. If the deletion fails part-way, the error says that the account is already
  unregistered and names the folder, which may be partly deleted. A linked `accounts` folder or
  account folder is never deleted through.
- Panes that are still open keep working after `remove`, but a split of such a pane is refused
  until the account is added again or `--no-account` is used.
- After a hub restart, a pane saved with an account that is no longer registered, or whose
  account cannot be checked because `accounts.toml` is unreadable or invalid, comes back as a
  plain shell **without** any account, labelled `[account unavailable]`. It never falls back to
  the default login under the old title, and its saved agent is not offered for resume. The
  rest of the layout restores normally.

## Keep the folder private

The files in `accounts/NAME/` are as sensitive as the originals in your user profile: anyone who
can read `claude/.credentials.json`, `codex/auth.json` or `gh/hosts.yml` can use those sign-ins.
`account add` restricts the account folder to your Windows user, also when it reuses a folder
that already exists (kept by `remove`, or left by an earlier failed attempt). Do not copy, sync
or share `CREWDESK_HOME/accounts`, and use `remove --purge` (or sign out in each tool) when you no longer
need an account.

## Limits in this version

- The desktop new-tab menu offers one **Default shell · @NAME** row per account. Combine an
  account with a profile from the CLI (`--account NAME --profile P`).
- The conversation history list in the desktop app indexes the default Claude Code and Codex
  folders only, not the account folders.
- `account add` and `account remove` run locally; a LAN machine supports `account list` only.
- The desktop app's new-pane action (split) always inherits the source pane's account and cannot
  drop it. To open a pane without the account next to an account pane, use
  `crewdesk-hub pane split PANE --direction right --no-account` from the CLI.
- A hub older than this version does not know accounts and would open the default login. The
  desktop app does not offer accounts for such a hub. The CLI (`--account` on `workspace create`,
  `tab create` and `pane split`, local or `--machine`) checks the reply and fails with
  `account_unsupported`; the pane has then already been created on that hub with the default
  login, and the error names it so you can close it.
