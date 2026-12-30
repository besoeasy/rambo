# Rambo

**Linux AI agent for coding, system work, and terminal automation.**

Rambo is a terminal-first coding agent written in Rust. It combines an interactive TUI, a tool-calling agent loop, OpenAI-compatible providers with fallback chains, persistent sessions, file snapshots, quality hooks, and a local HTTP/SSE API.

## Install / update

```bash
curl -fsSL https://raw.githubusercontent.com/besoeasy/rambo/main/install.sh | sh
```

The installer downloads the latest static Linux release for `x86_64` or `aarch64`, verifies `SHA256SUMS`, and installs `rambo` to `~/.local/bin` (`/usr/local/bin` when run as root). Run the same command again to update. The release binaries are statically linked with musl, so they work across glibc and musl distributions, including older systems and Alpine.

Installer options:

| Option | Description |
| --- | --- |
| `--version X.YYMM.Z` | Install a specific release instead of latest |
| `--dir PATH` | Install to a custom directory |
| `--force` | Reinstall even when already up to date |
| `--no-modify-path` | Do not update shell config for `~/.local/bin` |
| `--help` | Show all options and environment variables |

Environment overrides: `RAMBO_VERSION`, `RAMBO_INSTALL_DIR`, `GITHUB_TOKEN` (optional GitHub API token), and `NO_COLOR=1`.

## Quick start

```bash
rambo
```

In the TUI:

1. Run `/connect` to configure an OpenAI-compatible provider (base URL, API key, priority).
2. Run `/model` to choose optional Smart, Balanced, and Small models.
3. Enter a prompt. Press **Shift+Tab** to switch between BUILD and PLAN modes.

Providers are configured in Rambo itself; provider API-key environment variables are not read.

## TUI

- Streaming assistant output, transcript scrolling, tool calls, and inline permission/question dialogs.
- BUILD and PLAN modes (`/build`, `/plan`, or **Shift+Tab**).
- Prompt composer with `/` slash-command autocomplete, `@file` attachments (`@path` or `@path#10-40`), `!` shell mode, native copy/paste, and bracketed paste.
- Steering with **Enter** while running, queued follow-ups with **Alt+Enter**, next-action panel with **Ctrl+N** or `/next`, and **Ctrl+X** to quit.
- Sessions: `/sessions` picker, `/resume [n|id|title]`, `/new`, and automatic resume of the newest session for the project.
- Snapshots: `/undo` restores files from before the previous turn; `/redo` reapplies them.
- Delegated `task` subagents show live mode/role, current tool activity, and completion summaries inline.
- Side questions with `/btw`, terminal jobs with `/jobs`, and version info with `/version`.
- Slash commands include `/connect`, `/model`, `/next`, `/btw`, `/side`, `/undo`, `/redo`, `/build`, `/plan`, `/new`, `/sessions`, `/resume`, `/jobs`, `/clear`, `/version`, `/help`, `/exit`, and prompt templates from `~/.rambo/prompts/*.md`.

## CLI

```bash
rambo                                               # open the TUI in the current directory
rambo run "fix the failing test"                    # one-shot run, prints the final answer
rambo chat --project /path/to/project               # open the TUI for a project
rambo sessions                                      # list sessions for the current directory
rambo config --model gpt-4.1-mini --base_url https://api.openai.com/v1 --api_key sk-...
rambo serve --addr 127.0.0.1:7337                   # local HTTP/SSE API
rambo --version
```

Use `--yes` on `run` or `chat` to auto-approve permission prompts.

## Tools and agent capabilities

- Files and search: `read`, `write`, `edit`, `patch`, `ls`, `glob`, `grep`.
- Shell and terminals: `bash` plus persistent PTY `terminal` sessions.
- Git: commit, branch, worktree, and PR tools.
- Code intelligence: LSP rename, code actions, definitions, references, hover, symbols, call hierarchy, and workspace diagnostics; repository map; formatter and verification hooks.
- Code Mode: `execute` JavaScript tool for composing multi-step tool workflows.
- Interaction: structured `question` dialogs, `todo_write`, web fetch/search, and system inspection tools.
- Delegation: `task` runs isolated child agents with fresh context:
  - `explore` and `plan` are read-only; `build` can edit when explicitly requested.
  - Optional `small`, `balanced`, or `smart` role routing.
  - Parallel sibling calls are supported; nested delegation is disabled.
  - Children honor host permissions and return a concise summary plus key file paths.
- Safety: permission rules classify tool actions, with `--yes` / `auto_approve` available for trusted runs.

## Sessions, snapshots, and storage

Rambo stores state under `~/.rambo/` (override with `RAMBO_HOME`):

- `settings.json` — providers, model roles, permissions, and defaults.
- `sessions/` — JSONL session trees per project.
- `snapshots/` — per-turn project snapshots used by `/undo` and `/redo`.
- `prompts/`, `skills/`, and `plugins/` — user prompt templates, skills, and plugins.
- `audit.jsonl` — audit log.

Sessions live under `~/.rambo/sessions/<project-key>/`. Each turn snapshots files before editing; `/undo` is repeatable and `/redo` reapplies undone changes. A new turn clears the redo stack.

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

## Local API (`rambo serve`)

```bash
RAMBO_API_TOKEN=change-me rambo serve --addr 127.0.0.1:7337
```

- `GET /health` returns `{ "ok": true, "name": "rambo", "version": "..." }`.
- `GET`/`POST /config` reads or updates provider and model settings.
- `GET`/`POST /sessions`, `GET /sessions/messages`, and `POST /sessions/fork` manage persisted sessions.
- `POST /sessions/prompt` streams SSE events for a run.
- `POST /runs/{id}/cancel`, `/steer`, and `/followup` control active runs.
- Permission and question prompts can be answered through `POST /runs/{run_id}/permissions/{perm_id}/answer` and `POST /runs/{run_id}/questions/{question_id}/answer`.

When `RAMBO_API_TOKEN` is set, send `Authorization: Bearer <token>` on every request. SSE event types include `text_delta`, `thinking_delta`, `tool_start`, `tool_end`, `permission_request`, `question_request`, `fallback`, `verify_failed`, `compacted`, `done`, `error`, `cancelled`, and `session_saved`.

See [`api.md`](api.md) for request bodies and examples.

## Build from source

```bash
./build.sh            # release -> target/release/rambo
./build.sh --debug    # debug   -> target/debug/rambo
./target/release/rambo --version
```

Requirements: Rust 1.85+ with Cargo.

Versions use the `X.YYMM.Z` format:

- `X` — manual major (`MAJOR`, currently `0`)
- `YYMM` — UTC year and month (for example, 2026-12 becomes `2612`)
- `Z` — UTC minutes since the start of the month

The Cargo package version is the placeholder `0.0.0-dev`; `./build.sh` and plain Cargo builds stamp the current `X.YYMM.Z` version, and the release workflow sets it explicitly. Set `RAMBO_VERSION` to override it or `MAJOR` to change the major. The manual **release** GitHub Action builds static `x86_64` and `aarch64` musl binaries, verifies them, creates `SHA256SUMS`, and publishes a GitHub Release tagged with the version.

## Development

```bash
cargo test --workspace --locked
```

## License

MIT
