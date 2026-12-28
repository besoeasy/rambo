# Rambo

> **A professional AI agent, made for power users. Carries the latest tools and pathways.**
> One GUI agent for your code and your Linux machine. Everything bundled, works offline, undo for everything.

Rambo is a Linux-only, GPU-accelerated desktop agent written in Rust with
[GPUI](https://gpui.rs). It combines a coding agent (Pi/OpenCode-inspired loop,
JSONL tree sessions, tools, snapshots, permissions) with a Linux system
workbench, in one dense keyboard-first GUI.

See [`plan.md`](plan.md) for the full design, references (Pi, OpenCode,
OpenChamber), and decision log.

## Features

- **One agent for code + machine** — read/write/edit/bash/grep/glob/ls, git,
  system info, processes, journal, systemd services, network, tool inventory,
  install handoff.
- **GPUI desktop GUI (Codex-style)** — icon-rail pages instead of one
  cramped screen: Chat (centred transcript, collapsible tool cards, composer
  pills, split Review pane with per-file Accept/Revert + snapshot undo),
  Files (tree + editable editor), Terminal, Changes, System, Tools, and
  Settings pages. Sessions are grouped under their project in the header
  picker; default project `/tmp/rambo` (created on launch).
- **Permissions** — ordered `{action, resource, effect}` rules (last match
  wins); read-only auto-allowed, destructive shell asks via dialog; decisions
  appended to `~/.rambo/audit.jsonl`.
- **Tool install handoff** — if a tool is missing, Rambo shows a one-liner for
  your distro, **pauses**, waits for you to run it, then rescans and continues.
- **12 bundled tools + Python in the AppImage** — `rg`, `fd`, `jq`, `yq`,
  `curl`, `aria2c`, `ffmpeg`/`ffprobe`, `sqlite3`, `zstd`, `bat`, `pandoc`,
  `python3` (python-build-standalone). Everything else is host-detected and
  listed with paths/versions on the Tools page.
- **Core instructions** — prefer installed tools; scratch work in `/tmp`;
  missing runtimes run in Podman (`--rm --network host`, containers named
  `rambo-<project>-<random-id>`) instead of polluting the host, with host
  installs only via the user-approved handoff when containers are too
  slow; files over 500 lines become modules; after every edit suggest
  next steps.
- **Plugins** — out-of-process JSON-RPC over stdio (any language). See
  [`examples/plugins/hello`](examples/plugins/hello).
- **MCP client** — stdio servers from `~/.rambo/mcp.json` (`mcpServers` map).
- **Sessions** — append-only JSONL trees with branching, compaction,
  labels, custom entries; resume in GUI.
- **Skills** — Agent Skills `SKILL.md` discovery (`~/.rambo/skills`,
  `~/.agents/skills`, trusted project `.agents/skills`).
- **OpenAI-compatible providers only in v1** — OpenAI, Ollama, llama.cpp,
  vLLM, LM Studio, OpenRouter, Groq, … (Anthropic/Gemini later).

## Build

Requirements: Linux with a **Wayland** session (X11-only sessions are not
supported), Rust 1.85+ (edition 2024), `libxkbcommon` runtime. Build:

```bash
cargo test                      # offline unit tests (mock provider)
cargo build -p rambo-app        # debug GUI binary: target/debug/rambo
```

Run the GUI:

```bash
./target/debug/rambo /path/to/project    # or no arg -> /tmp/rambo (created if missing)
```

Configure on the GUI Settings page (gear in the rail: Model, Base URL, API key + **Save settings**) or
edit `~/.rambo/settings.json`:

```json
{
  "model": "gpt-4o-mini",
  "base_url": "https://api.openai.com/v1",
  "api_key": "sk-...",
  "default_project": "/tmp/rambo"
}
```

For local Ollama: base URL `http://127.0.0.1:11434/v1`, any API key, model e.g.
`qwen2.5-coder`. Env overrides: `RAMBO_BASE_URL`/`OPENAI_BASE_URL`,
`RAMBO_API_KEY`/`OPENAI_API_KEY`, `RAMBO_HOME` (default `~/.rambo`).

### Shortcuts

- `Ctrl+K` — command palette (pages, sessions, files, actions)
- `Ctrl+P` — file search palette
- `Ctrl+1…7` — Chat, Files, Terminal, Changes, System, Tools, Settings
- `Esc` — close palette / session picker; stop the running agent
- Terminal: click grid to focus, scroll wheel for scrollback, drag to
  select, `Ctrl+Shift+C` copies the selection

### Permissions (`~/.rambo/settings.json`)

```json
{ "permissions": [
  { "action": "shell", "resource": "*", "effect": "ask" },
  { "action": "shell", "resource": "git status *", "effect": "allow" },
  { "action": "shell", "resource": "git push *", "effect": "deny" }
]}
```

Empty `permissions` uses defaults: read/edit allowed; destructive shell
(`rm -rf`, `sudo`, `kill`, `systemctl stop/restart`, package installs, …)
asks; unknown executes ask. Last matching rule wins.

## AppImage

```bash
packaging/build-appimage.sh                  # x86_64 -> dist/Rambo-<ver>-x86_64.AppImage
packaging/build-appimage.sh --arch aarch64   # on an arm64 host
```

The script builds release, stages the AppDir (binary, bundled 12 tools +
Python from `packaging/tools.lock.json`, desktop/icon/AppRun, licenses),
downloads `appimagetool`, embeds zsync update information, and writes
`SHA256SUMS`. Distribution is **AppImage only** (x86_64 + aarch64); desktop
integration is left to AppImageLauncher/Gear Lever. Without FUSE run with
`APPIMAGE_EXTRACT_AND_RUN=1`.

`packaging/.cache/` holds downloaded tool archives (not committed).

## Plugins

Place a directory under `~/.rambo/plugins/` (or trusted project
`.rambo/plugins/`) with `rambo.toml`:

```toml
name = "hello"
version = "0.1.0"
protocol = 1
entry = "plugin.py"
interpreter = "python3"   # or "python" to use Rambo's bundled Python
```

The plugin is a JSON-RPC 2.0 line-delimited stdio process:
`initialize` → `tools/list` (`{tools:[{name,description,parameters}]}`) and
`tools/call` (`{name,arguments}` → `{content,isError?}`). Tools are exposed
to the agent as `<plugin>/<tool>`. Python plugins can declare
`interpreter = "python"` to use the bundled interpreter. Copy
`examples/plugins/hello` into `~/.rambo/plugins/` and restart to try it.

## MCP

`~/.rambo/mcp.json`:

```json
{ "mcpServers": { "demo": { "command": "npx", "args": ["-y", "some-mcp-server"] } } }
```

Tools load as `mcp__<server>__<tool>`.

## Layout

```
crates/rambo-ai       types + OpenAI-compatible streaming provider
crates/rambo-session  JSONL tree sessions, context building, compaction
crates/rambo-agent    agent loop, tools, parallel exec, steering, events
crates/rambo-tools    file/bash/grep/glob/ls/git/system/inventory/install tools
crates/rambo-host     config, permissions, trust, skills, prompt, plugins, MCP, snapshots
crates/rambo-app      GPUI desktop app
packaging/            AppImage build, tools.lock.json, desktop, icon, AppRun
examples/plugins/     hello JSON-RPC plugin
```

## Tests

```bash
cargo test
```

Covers OpenAI-compat SSE streaming (mock server), session tree/compaction,
agent tool loop, file/bash/git/system tools, permission rules, prompt core
instructions, plugin discovery + live JSON-RPC call, snapshots/undo, skills.
