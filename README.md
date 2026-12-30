<div align="center">

<img src="assets/hero.png" alt="Rambo — Your Linux AI agent. Built from scratch in Rust, Linux first, Podman clean, bring your own provider." width="100%">

</div>

## Why Rambo

- **Built from scratch in Rust** — fast, lean, specialized core.
- **Linux first** — made for your terminal and desktop workflow.
- **Keeps your host clean** — uses Podman templates to do the work.
- **Fast & specialized** — focused core, no runtime bloat.
- **Expandable with everything** — tools, prompts, skills, plugins, local API.
- **Open source & free** — Apache-2.0.
- **No AI agent plan** — bring your own provider and models.

## Install / update

```bash
curl -fsSL https://raw.githubusercontent.com/besoeasy/rambo/main/install.sh | sh
```

Static Linux builds for `x86_64` and `aarch64`, checksum verified. Re-run to update. `sh install.sh --help` for options. Rambo also checks GitHub Releases on startup, downloads a newer verified build, and applies it on the next run (`RAMBO_NO_UPDATE_CHECK=1` disables checks).

## Quick start

```bash
rambo
```

Run `/connect` to add a provider, `/model` to choose models, then describe your task.

<img src="assets/tui.png" alt="Rambo TUI showing read, edit, and bash tool calls, a markdown answer with code block, next actions panel, and composer" width="100%">

## More

- Local API: [`api.md`](api.md)
- Build from source: `./build.sh`
- Tests: `cargo test --workspace --locked`

---

<div align="center">
<sub>Apache-2.0 · <a href="https://github.com/besoeasy/rambo">GitHub</a> · <a href="https://besoeasy.com">Aman Singh</a></sub>
</div>
