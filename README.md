<div align="center">

# Rambo

**Your Linux AI agent. Bring your own provider.**

Built from scratch in Rust · Linux first · Open source & free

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

Static Linux builds for `x86_64` and `aarch64`, checksum verified. Re-run to update. `sh install.sh --help` for options.

## Quick start

```bash
rambo
```

Run `/connect` to add a provider, `/model` to choose models, then describe your task.

## More

- Local API: [`api.md`](api.md)
- Build from source: `./build.sh`
- Tests: `cargo test --workspace --locked`

---

<div align="center">
<sub>Apache-2.0 · <a href="https://github.com/besoeasy/rambo">GitHub</a> · <a href="https://besoeasy.com">Aman Singh</a></sub>
</div>
