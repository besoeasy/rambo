# Rambo

Linux AI agent (CLI + local API). Uses OpenAI-compatible providers, tool-calling, JSONL sessions, permissions, snapshots, and a built-in toolset.

## Install / update

```bash
curl -fsSL https://raw.githubusercontent.com/besoeasy/rambo/main/install.sh | sh
```

Installs the latest static Linux binary (`x86_64` or `aarch64`) to `~/.local/bin` (`/usr/local/bin` when run as root), verifies the release checksum, and supports repeat runs for updates. Use `--version X.YYMM.Z` to pin a release, `--dir PATH` to change the destination, `--force` to reinstall, or `--no-modify-path` to leave shell config untouched. Run `sh install.sh --help` for all options.

## Build

```bash
./build.sh            # release -> target/release/rambo
./build.sh --debug    # debug   -> target/debug/rambo
./target/release/rambo --version
```

Versions use the `X.YYMM.Z` format: `X` is the manual major (`MAJOR`, default `1`), `YYMM` is the UTC year/month, and `Z` is UTC minutes since the start of the month. `./build.sh` stamps each build with the current version; set `RAMBO_VERSION` to override it. `GET /health` also reports the same version.

## CLI

Run `rambo` in a project directory to open the interactive chat TUI for that directory by default. The TUI streams tool calls, supports transcript scrolling, inline permission prompts, `/` slash-command autocomplete (built-ins plus `~/.rambo/prompts/*.md`), `@file` attachment autocomplete (`@path` or `@path#10-40`), `!` shell mode, `/btw` side questions, `/sessions` picker and `/resume [n|id|title]` session resume, `/undo` and `/redo` file-turn snapshots, BUILD/PLAN modes (`/build`, `/plan`, or Shift+Tab), steering with Enter, queued follow-ups with Alt+Enter, live inline progress for delegated `task` subagents (mode/role, current tool activity, completion summary), native text selection/copy, bracketed paste, and Ctrl+X to quit.

```bash
./target/release/rambo                               # chat in current directory (use /connect, then /model)
./target/release/rambo run "fix the failing test"    # run in current directory
./target/release/rambo chat --project /path/to/project
./target/release/rambo sessions                      # sessions for current directory
./target/release/rambo config --model gpt-4.1-mini --base_url https://api.openai.com/v1 --api_key sk-...
```

## Local API (`rambo serve`)

```bash
./target/release/rambo serve --addr 127.0.0.1:7337
```

Endpoints:
- `GET /health`
- `GET /sessions?project=/path`
- `POST /sessions` `{ "project": "/path" }`
- `POST /sessions/prompt` `{ "project": "/path", "prompt": "...", "session": "...", "yes": false }` (SSE events)

SSE event types include `text_delta`, `thinking_delta`, `tool_start`, `tool_end`, `fallback`, `verify_failed`, `done`, `error`.

## Quality hooks (`.rambo/project.toml`)

`write` and `edit` auto-run a detected formatter, then report LSP diagnostics. Before the agent finishes a dirty turn it runs auto-detected checks (typecheck/lint/tests, package-manager aware).

```toml
[formatter]
enabled = true
# disable_auto = true
# [[formatter.commands]]
# extensions = [".foo"]
# command = ["myfmt", "$FILE"]

[verify]
# commands = ["cargo check -q", "cargo test -q"]  # override auto-detection
# disable_auto = false
run_tests = true
timeout_secs = 180
```

## Notes

- Config/state: `~/.rambo/` (or `RAMBO_HOME`). Providers are configured with `/connect` in the TUI (API URL, API key, priority 1-1000). `/model` selects optional Smart, Balanced, and Small models (catalogue or custom, with context size and features); the harness routes simple tasks to Small and complex tasks to Smart. Provider env vars are not read.
- Each agent turn snapshots the project under `~/.rambo/snapshots/<project-key>/` before editing. `/undo` restores the previous turn's files (repeatable) and `/redo` reapplies them; a new turn clears the redo stack. Sessions live under `~/.rambo/sessions/<project-key>/` and the TUI loads the newest one on startup unless you pick another with `/sessions` or `/resume`.
- Tools include read/write/edit/patch, persistent PTY `terminal` sessions, bash/grep/glob/ls, git commit/branch/worktree/PR, LSP rename/code-actions/call-hierarchy/workspace diagnostics, Code Mode `execute` JavaScript, structured `question` dialogs, system/web/todo, and `task` delegated subagents (`explore`/`plan` read-only, `build` edits; optional `small`/`balanced`/`smart` role; parallel calls supported, nested delegation disabled).
- Destructive commands may require permission; `--yes` auto-approves prompts.
