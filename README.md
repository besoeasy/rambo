<div align="center">

<img src="assets/hero.png" alt="Rambo — A native AI coding agent for Linux" width="100%">

<p>
  <b>A native AI coding agent for Linux.</b><br>
  Built in Rust. Runs in your terminal. Works with the models you already have.
</p>

<p>
  <a href="https://github.com/besoeasy/rambo/releases">Releases</a> · <a href="api.md">Local API</a> · <a href="https://github.com/besoeasy/rambo/blob/main/LICENSE">License</a>
</p>

</div>

---

Rambo is a fast, local-first AI coding agent for Linux. It lives in your terminal, with real tool use, explicit permissions, and a workflow built for getting work done on your own machine.

Built for authorized local work: when a request is ambiguous, Rambo asks for scope and takes safe, inspectable steps (read-only, dry-run, sandboxed) instead of blanket refusals. It doesn’t bypass model/provider safety policies — it makes intent, permissions, and execution transparent.

<p align="center">
  <img src="assets/demo.gif" alt="Rambo demo showing a prompt, tool use, and a verified fix" width="100%">
</p>

## Built for serious work

- **Low-friction, in control.** Permissioned tool use, visible actions, snapshots/undo, and sandboxed execution keep legitimate work moving without guesswork.
- **Native, not noisy.** A Rust core with a purpose-built terminal interface — fast startup, low overhead, and a workflow that stays out of your way.
- **Your models, your rules.** Connect any OpenAI-compatible provider (`/connect`), pick smart/balanced/small models (`/model`). No Rambo plan, no markup, no account.
- **Capable by design.** Read/edit/patch code, run commands, use git/LSP/web tools, work across sessions, and delegate to subagents when the task calls for it.
- **Clean by default.** When a task needs isolation, Rambo runs it in disposable Podman environments so experiments don’t clutter your host.
- **Configurable search.** `/setting` configures web search: `auto` parallel free-first search (DuckDuckGo, plus SearxNG/Brave/Serper when configured) or set SearxNG as default.
- **Yours to extend.** Skills, prompts, plugins, MCP, and a local SSE API make Rambo fit your stack.

## Install

```bash
curl -fsSL https://raw.githubusercontent.com/besoeasy/rambo/main/install.sh | sh
```

Static Linux builds for `x86_64` and `aarch64`, with checksum verification. Re-run the same command to update.

Rambo also checks GitHub Releases on startup and applies a verified update on the next run. Set `RAMBO_NO_UPDATE_CHECK=1` to disable.

## Quick start

```bash
rambo
```

Run `/connect` to add a provider, `/model` to choose a model, then describe what you want to build, fix, or understand. Use `/feedback` to open a prefilled GitHub issue.

For one-shot and automation workflows:

```bash
rambo run "Summarize this repo" --yes
rambo serve --addr 127.0.0.1:7337
```

## In your terminal

<img src="assets/tui.png" alt="Rambo TUI showing tool calls, a markdown answer, and the interactive composer" width="100%">

## Plugins

Rambo loads out-of-process plugins from `~/.rambo/plugins/` (or `$RAMBO_HOME/plugins/`) and `<project>/.rambo/plugins/`. Each plugin lives in its own directory with a `rambo.toml` manifest:

```toml
name = "hello"
version = "0.1.0"
protocol = 1
entry = "plugin.py"
interpreter = "python3" # optional; omit to run `entry` directly
```

**Protocol** (newline-delimited JSON-RPC 2.0 over stdio, one request per line):

| Method | Params | Result |
|---|---|---|
| `initialize` | `{"protocol": 1, "name": "rambo"}` | `{"protocol": 1, "name": "<plugin>", "version": "..."}` |
| `tools/list` | `{}` | `{"tools": [{"name","description","parameters"}, ...]}` |
| `tools/call` | `{"name": "<tool>", "arguments": {...}}` | `{"content": "text", "isError": false}` |

- **Namespacing:** the plugin declares short tool names (e.g. `add`); Rambo exposes them as `<plugin>/<tool>` (e.g. `math/add`) to avoid collisions. `tools/call` sends the short name back to the plugin.
- **Results/errors:** `content` may be a string or an array of `{"text": ...}` items. Use `isError: true` for tool-level failures; JSON-RPC `error` is treated as a tool failure.
- **Examples:** [`examples/plugins/hello`](examples/plugins/hello) (single tool) and [`examples/plugins/math`](examples/plugins/math) (multi-tool, namespacing).

## More

- [Local API reference](api.md)
- Build from source: `./build.sh`
- Run tests: `cargo test --workspace --locked`

---

<div align="center">
<sub>Apache-2.0 · Built by <a href="https://besoeasy.com">Aman Singh</a> · <a href="https://github.com/besoeasy/rambo">github.com/besoeasy/rambo</a></sub>
</div>
