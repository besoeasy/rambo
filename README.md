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

Rambo is a fast, local-first coding agent designed for Linux workflows. It lives where you work — in the terminal — with a focused TUI, real tool use, and a local API for automation. No subscription, no hosted lock-in: bring your own OpenAI-compatible provider and stay in control.

<p align="center">
  <img src="assets/demo.gif" alt="Rambo demo showing a prompt, tool use, and a verified fix" width="100%">
</p>

## Built for serious work

- **Native, not noisy.** A Rust core with a purpose-built terminal interface — fast startup, low overhead, and a workflow that stays out of your way.
- **Your models, your rules.** Connect any OpenAI-compatible provider. Pick the models you trust. No Rambo plan, no markup, no account.
- **Capable by design.** Read and edit code, run commands, work across sessions, switch between build/review/debug modes, and delegate to subagents when the task calls for it.
- **Clean by default.** When a task needs isolation, Rambo can run it inside disposable Podman environments so experiments don't clutter your host.
- **Sees what you see.** Paste screenshots with Ctrl+V or attach images with `@path`, alongside text files and line ranges.
- **Yours to extend.** Skills, prompts, plugins, MCP, and a local SSE API make Rambo fit your stack instead of boxing you into one.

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

Run `/connect` to add a provider, `/model` to choose a model, then describe what you want to build, fix, or understand.

For one-shot and automation workflows:

```bash
rambo run "Summarize this repo" --yes
rambo serve --addr 127.0.0.1:7337
```

## In your terminal

<img src="assets/tui.png" alt="Rambo TUI showing tool calls, a markdown answer, and the interactive composer" width="100%">

## More

- [Local API reference](api.md)
- Build from source: `./build.sh`
- Run tests: `cargo test --workspace --locked`

---

<div align="center">
<sub>Apache-2.0 · Built by <a href="https://besoeasy.com">Aman Singh</a> · <a href="https://github.com/besoeasy/rambo">github.com/besoeasy/rambo</a></sub>
</div>
