# Rambo — Plan

> **Rambo — a professional AI agent, made for power users. Carries the latest
> tools and pathways.**
>
> One GUI agent for your code and your Linux machine. Everything bundled,
> works offline, undo for everything.

Status: decisions finalized, pre-implementation. This document is the single
source of truth for what Rambo is, what it borrows from its references, and
the order to build it.

---

## 1. References

Rambo is a clean-room Rust reimplementation of ideas proven by three projects.
We adopt their architectures and lessons, not their code (all MIT, but Rambo
is an independent codebase in Rust).

### 1.1 Pi — `earendil-works/pi` (github.com/earendil-works/pi)

A minimal, extensible agent harness ("make your own agent"). Key architecture:

| Package | Role |
|---|---|
| `pi-ai` | Unified multi-provider LLM API. A `Models` collection of providers, each owning its model catalog, auth (env vars, stored credentials, OAuth), and wire API (`openai-completions`, `openai-responses`, `anthropic-messages`, …). Streaming events: text/thinking deltas, streamed tool-call arguments, usage/cost. |
| `pi-agent-core` | The agent loop: prompt → turn → stream → tool calls (parallel by default; sequential if any tool demands it) → tool results → next turn. `beforeToolCall`/`afterToolCall` hooks, steering messages (inject after current turn) vs follow-up messages (after the run), abort, context transforms. |
| `pi-coding-agent` | The CLI app: only 8 built-in tools (`read`, `bash`, `edit`, `write` by default; `grep`, `find`, `ls`, `powershell` opt-in), JSONL **tree sessions**, `AGENTS.md` context files, skills, prompt templates, themes, project trust, and four frontends (TUI / print / JSON events / RPC) over one core. |
| `pi-tui` | Custom differential-rendering terminal UI. |
| Extensions | In-process TypeScript modules: register tools/commands/providers/shortcuts, ~40 lifecycle events, custom TUI. Distributed as npm/git "Pi packages". Powerful, zero isolation. |

- **Sessions** are append-only JSONL trees (`id`/`parentId`, leaf = active
  branch) with compaction, branch-summary, label, model-change, custom, and
  custom-message entries. Fork/clone/tree navigation fall out of the format.
- **Skills** follow the Agent Skills spec (`SKILL.md`): name+description in the
  system prompt, full instructions loaded on demand.
- **Latest built-ins:** `codemode` (model writes sandboxed JS that calls tools;
  only script output enters context), `tool_search` (BM25 search over deferred
  tools, declared mid-conversation), built-in MCP client with tool-exposure
  modes, virtual/router models, decision (classifier) and image models,
  nested tool calls, compaction with system-prompt checkpoints.
- **Explicit non-features:** no built-in permission system (sandboxing is
  external: Docker/micro-VM), no sub-agents or plan mode (left to extensions),
  no LSP, no snapshots.

**Rambo takes:** provider-trait + streaming-event design, agent loop semantics
(steering/follow-up, parallel tools with sequential override, hooks), JSONL
tree sessions with compaction, skills/context-file discovery, project trust,
codemode + tool_search concepts, virtual models (later).
**Rambo changes:** Rust instead of TypeScript; GUI instead of TUI; plugins are
out-of-process instead of in-process; permissions/snapshots/LSP/subagents are
built in, not extensions.

### 1.2 OpenCode — `opencode.ai` (SST/anomalyco)

Open-source (MIT) multi-provider coding agent: terminal TUI + desktop app,
200+ providers via models.dev, BYOK or subscription sign-in.

- **Agents:** built-in `build` (primary), `plan` (primary, read-only-ish),
  `explore` + `general` (subagents). Custom agents in config/markdown with
  their own model, system prompt, tools, and permissions. Subagents run in
  the **background by default** (v2.3+): the call returns a session id
  immediately and the parent is notified when the child goes idle. Nesting
  depth default 2.
- **Permissions (v2):** one ordered array of
  `{action, resource, effect}` rules (`allow|ask|deny`), last match wins,
  per-agent rules appended to the base policy. Actions include `shell`,
  `edit`, `read`, `grep`, `glob`, `subagent`, `external_directory`, `execute`.
- **Snapshots:** filesystem snapshots backing undo/redo of turns.
- **LSP:** v1 integrates 30+ language servers (rust-analyzer, gopls,
  tsserver, pyright, clangd, …); diagnostics fed back after edits. (v2
  currently accepts the config but runs no servers — a known gap Rambo must
  not repeat.)
- **Tools:** `read/write/edit/patch/bash/grep/glob/ls`, `todowrite` (opt-in),
  `webfetch/websearch`, experimental `lsp` tool, `codemode` (execute action).
- **Plugins/skills/MCP:** JS/TS plugins (v2 `Plugin.define`), Agent Skills,
  MCP servers (stdio + HTTP), custom commands, themes, keybinds.

**Rambo takes:** agent presets (build/plan/explore/general/reviewer), ordered
permission rules, background subagents, snapshots/undo, LSP diagnostics,
todo tool, GUI/desktop surface expectations.
**Rambo changes:** permission defaults stricter (destructive ⇒ ask, see §8);
plugins are language-agnostic external processes; LSP is a shipped core
feature with bundled rust-analyzer/gopls/tsserver.

### 1.3 OpenChamber — `openchamber/openchamber` (github.com/openchamber/openchamber)

Open-source MIT **GUI workspace** built on top of OpenCode (desktop + web/PWA
+ VS Code + mobile). It does not run agents itself; it makes agent work
visible, comparable, and resumable across devices.

- **Multi-run / Fusion:** same task to up to 5 models, each in its own
  session/worktree; compare results, or fuse the best parts into a new session.
- **Leads & Session Goals:** a lead agent directs others; a goal keeps a
  session working turn after turn until done/blocked/limit — even after the
  app closes.
- **Changes Walkthrough:** large diffs turned into a guided, grouped tour of
  the change.
- **Preview:** app/browser preview beside chat; point at an element and send
  its screenshot/styles/errors to the agent. Built-in browser in desktop.
- **GitHub flow:** start from issue/PR, send failed checks/review comments
  back, update/merge PR from the GUI.
- **Continuity:** same projects/sessions on desktop, web, phone; private
  encrypted relay (QR pairing, no open ports), LAN/SSH/tunnels; scheduled
  tasks; provider limits/costs dashboard; terminal built on libghostty-vt.
- **Linux distribution:** `.deb`, `.rpm`, and **AppImage** (x86_64 + ARM64);
  the AppImage self-integrates into the app menu on first run.

**Rambo takes:** GUI workspace patterns (multi-run comparison, changes
walkthrough, preview/attach-context, goals as a later phase, cross-project
activity/cost view), AppImage as a first-class Linux artifact.
**Rambo changes:** Rambo *is* the agent (not a shell over another agent);
Linux-only; desktop integration is left to AppImageLauncher/Gear Lever
(decided), but `rambo.desktop`+icon still ship inside the AppDir.

### 1.4 Reference comparison

| | Pi | OpenCode | OpenChamber | **Rambo** |
|---|---|---|---|---|
| Language | TypeScript | TypeScript/Go | TypeScript web | **Rust** |
| Surface | TUI + print/JSON/RPC | TUI + desktop | GUI over OpenCode | **GUI only (GPUI)** |
| OS | cross-platform | cross-platform | cross-platform | **Linux only** |
| Distribution | npm, curl installer, Nix | npm, desktop installers | deb/rpm/AppImage | **AppImage only** |
| Built-in tools | 8 | ~12 + LSP(exp.) | (via OpenCode) | **25+ bundled + host** |
| Permissions | none (trust only) | ordered rules | (via OpenCode) | **ordered rules, ask-destructive** |
| Plugins | in-process TS | in-process JS | — | **external processes, JSON-RPC** |
| Sessions | JSONL tree | SQLite-ish store | multi-session GUI | **JSONL tree + visual graph** |
| Snapshots/undo | extension example | built-in | walkthrough/review | **built-in, timeline UI** |
| Subagents | extension example | background, built-in | leads/multi-run | **background, built-in** |

---

## 2. Finalized decisions (decision log)

| # | Decision | Choice |
|---|---|---|
| 1 | Positioning | Professional AI agent for **power users**; latest tools and pathways |
| 2 | Primary wedge | Code + system in one GUI; zero-setup bundled toolbox is the moat under it |
| 3 | Audience | Power users (devs, sysadmins, homelab, technical creators) — *not* general consumers |
| 4 | Form factor | **GUI only**, no chat CLI product (internal print/JSON/RPC retained for subagents/tests) |
| 5 | GUI stack | **GPUI** (gpui.rs, Zed's Rust GPU UI framework) — pure Rust, no webview |
| 6 | OS | **Linux only, Wayland only** (amended 2026-12-28: X11 backend dropped — no `-lxkbcommon-x11`/libxcb link deps, smaller binary/AppImage, one session test matrix; X11-only sessions unsupported. Smoke test uses headless cage/wlroots, which provides `wl_seat`) |
| 7 | Distribution | **AppImage only**, static/native Rust binary (GPUI), AppDir built with appimagetool (see §12) |
| 8 | Architectures | **x86_64 + aarch64, both in v1** |
| 9 | Desktop integration | Left to AppImageLauncher/Gear Lever; `.desktop`+icon ship in AppDir |
| 10 | Providers v1 | **OpenAI-compatible wire API only** (OpenAI, Ollama, llama.cpp, vLLM, LM Studio, OpenRouter, Groq, …); Anthropic/Gemini/OAuth later behind the same trait |
| 11 | Config/state | `~/.rambo/` (`settings.json`, `auth.json` 0600, `trust.json`, sessions, plugins, skills, prompts, themes); project `.rambo/` trust-gated |
| 12 | Permissions | Ordered allow/ask/deny rules; read-only auto-allow, destructive ⇒ ask; deny-by-default without UI |
| 13 | Plugins | **External processes over JSON-RPC** (any language); no in-process plugin code |
| 14 | Bundled tools | Pack **12 most-needed tools** + Python in the AppImage (§6.2); keep the AppImage lean |
| 15 | Python | **Bundle embeddable/relocatable Python** (python-build-standalone) for plugins/scripts |
| 16 | Default project | Opens `/tmp/rambo` (created if missing) when no project is chosen; Open Project in Settings, drag-drop later, recents later. Supersedes the earlier `/tmp/besoeasy-rambo` default (migrated in `Settings::load`) |
| 17 | GUI panels | Terminal, file showcase, file edit are Phase-1 workspace panels (GPUI components) |
| 18 | Core instructions | Prefer tools + install missing; >500 lines ⇒ module/component; experiments in `/tmp`; after every edit, suggest next steps (§7) |
| 19 | UI redesign (Codex-like, Variant C "Review Split") | **Pages, not one everything-at-once screen.** Slim icon rail switches whole pages (Chat, Files, Terminal, Changes, System, Tools, Settings). Chat page is split: centred transcript/composer left, permanent-but-collapsible Review pane right (Review diff with per-file Accept/Revert + snapshots, Terminal tab). Chosen 2026-12-28 from rendered mockups over Calm/Workbench/Palette-first and Codex Sidebar/Topbar alternatives |
| 20 | Sessions under a project | **No session dangles alone.** Every session is created under exactly one canonical project directory (`~/.rambo/sessions/--<cwd>--/`, header `cwd` = project); failures fall back to the default project, never an unpersisted in-memory session. Picker groups sessions under their project (`list_projects`); opening a foreign-project session switches project context first |
| 21 | Single agent only | **No subagents or agent presets** (removed 2026-12-28): one agent works sequentially, which stays conflict-free by construction. Supersedes the subagent/preset items in §1.2 "Rambo takes", §6.1 and Phase 2. File edits are additionally guarded by per-file marks (`rambo-tools::filelock`): marked before writing, held ≥5 s, cross-process via `<rambo_home>/locks/` + in-process registry, so two Rambo instances never edit the same file at once |

---

## 3. Product definition

- **Who:** power users who live in terminals and editors but want one visual
  command center: code, terminal, files, and the Linux system itself.
- **Job:** "fix the bug, rebuild, restart the service, read the journal, and
  roll back if it fails" — in one session, with every step visible, reversible,
  and auditable.
- **Professional pathways (GUI presets over one core):**
  - *Build* — coding agent (all coding + git + LSP tools).
  - *System Ops* — systemd/journal/processes/packages/containers/network,
    dry-run-first mutations.
  - *Automation* — scripts and media/data pipelines (bundled ffmpeg, pandoc,
    ImageMagick, duckdb, Python).
  Each preset = tool set + system-prompt pathway + permission defaults.
- **Non-goals:** no Windows/macOS, no distro packages (deb/rpm/AUR/Nix),
  no interactive CLI/TUI, no hosted/cloud agent, no consumer hand-holding.

---

## 4. Architecture

```
rambo-ai       provider trait, streaming events, OpenAI-compat impl,
               model discovery (/models), auth resolution, usage/cost
rambo-agent    agent loop: turns, tool execution (parallel/sequential),
               steering + follow-up queues, abort, hooks, compaction trigger
rambo-session  append-only JSONL tree store, context building, compaction
               and branch-summary generation, labels, fork/clone
rambo-tools    built-in tools (§6), truncation, file-mutation queue
rambo-host     config/settings, trust, permissions (§8), skills, prompt
               templates, resource discovery, plugin host (§9), MCP client,
               LSP manager, snapshots, git, system tools
rambo-app      GPUI desktop app: windows, panels, transcript/composer,
               PTY-backed terminal tabs, project/session management (§5)
```

Data flow: GUI command → `rambo-host` session → `rambo-agent` loop →
`rambo-ai` provider stream → tool calls dispatched to `rambo-tools` /
plugins / MCP (through the permission classifier) → events streamed back to
the GUI (batched token deltas, tool cards, diffs, permission dialogs).

Key semantics inherited from Pi:

- One turn = one model request + its tool executions. Steering enters after
  the current turn; follow-ups after the run; `Esc`/abort stops and returns
  queued input to the composer.
- Tool batches run parallel unless any tool in the batch is sequential.
- Session tree entries: `session` header, `message`, `model_change`,
  `thinking_level_change`, `compaction`, `branch_summary`, `context_edit`,
  `usage`, `custom`, `custom_message`, `label`, `session_info`. System
  prompt/tool changes are persisted as system messages so replay reconstructs
  exact context (cache-friendly mid-conversation tool changes).
- Compaction: threshold auto-compact + manual; summary entry replaces older
  entries in model context, originals stay in the tree. Branch switching
  optionally summarizes the abandoned path.

---

## 5. GUI specification

Layout — **Variant C "Codex Review Split"** (decision #19): a slim icon
rail switches whole pages; the Chat page alone is split with the Review
pane. Everything else is a full page, not a squeezed column.

```
┌──┬───────────────────────────────┬──────────────────┐
│RM│ Chat page                     │ Review │ Terminal│
│ch│  centred transcript (≤780px)  │  per-file        │
│fi│  collapsed tool rows ▸        │  Accept/Revert   │
│>_│  ───────────────────────────  │  snapshots/undo  │
│df│  composer + model/token pills │                  │
│sy│                               │                  │
│tl│ Files=tree+editor · Terminal · Changes ·         │
│gr│ System · Tools · Settings = full pages           │
└──┴───────────────────────────────┴──────────────────┘
```

- **Sessions picker:** the project chip in the chat header opens sessions
  grouped under their owning project (`list_projects`), current project
  highlighted, "+ New session" always under the current project (#20).
  Session tree-graph navigation (Pi's `/tree` made graphical) remains a
  later nicety; rename/fork/archive/search later; live status and
  cost/token totals live in the composer pill row.
- **Transcript:** virtualized streaming markdown, collapsible tool-call cards
  with raw output, inline diffs with per-hunk accept/reject, inline
  permission dialogs, "attach to chat" actions on terminal/file/selection.
- **Composer:** multiline editor, `@file` fuzzy attach, image paste/drop,
  `/` slash commands (incl. plugin/MCP/skill commands), model + thinking
  picker, preset (pathway) picker, steering (Enter) vs follow-up (Alt+Enter).
- **Changes panel:** snapshot diff vs HEAD (OpenCode-style snapshots),
  per-turn undo/redo, per-file restore; guided walkthrough grouping later
  (OpenChamber pattern).
- **Files panel (showcase + edit):** project tree with git decorations,
  fuzzy jump (`Ctrl+P`), syntax-highlighted preview for code/images/PDF/media,
  **editable code editor** tabs (dirty markers, format-on-save, >500-line
  warning, agent-file lock/warn, snapshot-backed saves, diagnostics refresh),
  open-in-external-editor via `xdg-open`.
- **Terminal panel:** PTY tabs (login bash/zsh/fish via `portable-pty`,
  split panes, search, OSC-133 markers, clickable links); agent bash sessions
  appear as badged live tabs; output attachable to chat. Frontend: xterm.js
  v1 (libghostty-vt, per OpenChamber, is the evaluated alternative).
- **System panel:** services/journal/processes/disk/network/containers at
  pro level; click any item to attach it as chat context; mutations are
  dry-run-first (§8, §11).
- **Settings pages:** Model/accounts, Tools (bundled vs host-detected +
  versions + licenses), Plugins, MCP servers, Agents/pathways, Permissions
  rules editor, Skills, Keybindings, Themes, About/Licenses.
- **Projects:** Open Project (Settings page input; native portal picker and
  drag-drop still later). Default when none chosen: **`/tmp/rambo`**
  (created if missing — every session belongs to it, #16/#20), since `/tmp`
  may be tmpfs/ephemeral.
- **Shortcuts:** `Ctrl+\`` terminal, `Ctrl+P` files, `Ctrl+E` workspace
  panel, `Ctrl+Shift+D` changes, `Esc` abort, `Ctrl+O` open project.
  (Planned page jumps `Ctrl+1…7` not yet wired — rail clicks today.)

### 5.1 UI redesign status (2026-12-28, Variant C)

Shipped:

- Page routing + icon rail (`Page` enum, `render_rail`); Chat split with
  Review pane (`Review | Terminal` tabs, per-file Accept = checkpoint
  snapshot / Revert = `SnapshotStore::restore_file`), collapsible.
- Files page = tree + editor split (no more tab jump on file open);
  Settings page absorbs the old sidebar form (project/model/base URL/API
  key, statistics); sidebar and permanent right column deleted.
- Sessions-under-project invariant + grouped picker; default project
  `/tmp/rambo` (single source `rambo_host::default_project`, settings
  migration from `/tmp/besoeasy-rambo`).
- Codex dressing (first pass): ghost buttons (accent = primary only),
  centred ≤780px transcript, left-accent user messages, collapsed
  click-to-expand tool rows, composer pills (model → Settings, tokens,
  status). App split into `theme.rs` / `workspace.rs` / `panes.rs` /
  `project.rs` (all <500 lines).
- File marks (`rambo-tools::filelock`, decision #21): write/edit tools,
  GUI editor save, and snapshot restore mark the target file before
  writing (in-process registry + `<rambo_home>/locks/` lock files,
  token-verified release, dead-pid/120 s stale stealing) and release
  only after a 5-second minimum hold.
- Layered prompt assembly (P0/P1): stable builtin core with explicit
  precedence (harness safety > current request > project >
  defaults) → project `AGENTS.md` chain (first-name-wins per dir,
  nearest last, **no global layer by design**) → skills → volatile
  `<env>` block (date/project/git/podman) last for prefix-cache
  stability. Nested subdir `AGENTS.md` files are injected into tool
  results once per dir per run. Base prompt cached per session keyed
  by an instruction-file fingerprint (path+mtime+len, so edits are
  picked up next run; repo map stays fresh), viewable in Settings'
  prompt inspector with token estimate. Remaining: `instructions`
  globs in settings, point-of-use tool-result hints, model
  capability profiles.
- Chat Markdown via `gpui-component` 1.1.0 `TextView` (spike-verified:
  same standalone GPUI 0.3.0, Wayland-only linkage intact, 38 MB
  stripped spike binary). Completed assistant messages render GFM
  (headings/lists/tasks/tables/blockquotes/code blocks); streaming
  stays plain until complete. Code fences are uncoloured in v1 (the
  compat `TextView` exposes no highlighter hook; follow-up via
  `gpui-base` TextView + our syntect closure). App wrapped in
  `gpui_component::Root` with `gpui_component::init`.

Remaining (next steps):

- Evaluate remaining gpui-component pieces (dialogs, scrollbars for
  other inputs); composer Textarea and Markdown already adopted.
- Reasoning/approval composer pills (approval maps to permission rules;
  reasoning needs a settings field), per-hunk accept/reject in Review.
- Sprint 2 keyboard layer DONE 2026-12-28: Ctrl+1…7 page jumps, Ctrl+K
  command palette (pages/files/sessions/actions), Ctrl+P file palette,
  Esc overlay close/abort; terminal click-focus, scrollback (display
  offset), mouse drag selection + Ctrl+Shift+C copy.

---

## 6. Tool catalog

### 6.1 Agent tools (model-facing)

| Tier | Tools |
|---|---|
| Core coding | `read` (text+image), `write`, `edit`, `patch` (unified diff), `bash` + persistent shell sessions, `grep`, `glob`, `ls`/file-tree |
| Code intelligence | LSP: `diagnostics` (auto after edit), `definition`, `references`, `hover`, `symbols`, `call_hierarchy`, `rename`, `code_actions`. Tree-sitter: `outline`, AST pattern search/rewrite, ranked **repo map** injected as context |
| Verify loop | Project commands (`build/test/lint` from `.rambo/project.toml`), format-on-edit (bundled ruff/biome/shfmt + host formatters), structured results panel |
| Safety | Per-turn snapshots: undo/redo turn, restore file (§8) |
| Git/GitHub | `git_status/diff/log/blame/branch`, worktrees, commit/PR via `gh` (gated) |
| Orchestration | `todo_write/read`, `question` (GUI dialog) — **single agent only; no subagents/presets (#21)** |
| Scale | `codemode` (sandboxed JS via rquickjs; only script output enters context), `tool_search` (BM25 over deferred tools) |
| Knowledge/media | `web_search`, `web_fetch`, PDF extraction, screenshot (grim/scrot), clipboard (wl-copy/xclip) |
| Linux system | `system_info`, processes, journal/systemd, packages (apt/dnf/pacman/apk/zypper), network (`ss`/DNS), docker/podman (§11) |
| GUI-driving | `open_file`, `show_diff`, `notify` (D-Bus), focus/fork session |

### 6.2 Bundled toolbox (inside the AppImage, per arch)

The 12 bundled tools, pinned in `packaging/tools.lock` (name, version, per-arch
URL, sha256, license). Static release binaries preferred; source builds in
the 22.04 container otherwise.

| # | Tool | Why |
|---|---|---|
| 1 | `rg` | fastest code search for the agent |
| 2 | `fd` | fast file discovery |
| 3 | `jq` | JSON processing in scripts/pipelines |
| 4 | `yq` | YAML config edits (compose, k8s, systemd) |
| 5 | `curl` | HTTP/API/downloads on bare systems |
| 6 | `aria2c` | parallel downloads |
| 7 | `ffmpeg` (+`ffprobe`) | media inspect/convert (LGPL static) |
| 8 | `sqlite3` | local DB inspection |
| 9 | `zstd` | fast compression/archives |
| 10 | `bat` | readable file previews |
| 11 | `pandoc` | document conversion |
| 12 | `python3` | bundled python-build-standalone for plugins/scripts |

Estimated total AppImage: **~140–180 MB per arch** (GPUI binary ~60, tools ~70, Python ~35). Everything else (`yt-dlp`, `git`, `gh`, LSP servers,
`docker`, `make`, `7z`, …) is host-detected and shown on the GUI Tools page.

- **PATH design:** two dirs — `bin/` *prepended* for agent commands
  (rg, fd, jq, yq, curl, aria2c, ffmpeg, sqlite3, zstd, bat, pandoc), `bin/`
  *appended* as fallback (`python3`) so project venvs/toolchains win. GUI
  terminals always get the untouched host `PATH` + login shell. Python plugins
  use the bundled interpreter explicitly.
### 6.3 Host tool inventory + install handoff

- On project open and before each agent run (cheap `which`/version scan),
  Rambo builds a registry of available tools on the user's computer:
  language toolchains (rustc, cargo, node, npm, bun, python3, go, java, gcc,
  clang), VCS (git, gh, git-lfs), build/make, containers (docker, podman,
  kubectl), media (ffmpeg), search (rg, fd, ast-grep), package managers, and
  LSP servers (rust-analyzer, gopls, clangd, pyright, tsserver), with paths
  and versions. Shown on the GUI Tools page (bundled / host / missing).
- **Install handoff tool** `install_tool(name)` + UI dialog: identifies the
  missing tool, emits a single copyable install command for the detected
  distro (e.g. `sudo dnf install -y ripgrep` or `curl … | sh`), pauses the
  turn in "waiting for user" state; the user can copy/run it, then clicks
  **Done, rescan** (or Cancel). Rambo rescans, registers the tool, and
  continues. The agent can also ask for the command via `tools.require()`
  before running a pipeline.
- **Host-detected, not bundled:** git, docker/podman daemons, clangd, pyright,
  most formatters/LSPs, browsers. GUI Tools page shows bundled vs host +
  versions + missing-tool install hints per distro.
- **Cannot be crammed functionally:** container daemon stacks
  (conmon/crun/kernel), Chromium/Playwright (sandbox-in-AppImage + size).
  Host-detected or deferred (§14).
- **Release gate:** bare-container test — extract AppImage on a minimal
  image with no dev tools, run every bundled tool. Licensing notices for all
  bundled tools ship in `usr/share/rambo/licenses/` + GUI About page
  (ffmpeg uses the LGPL build deliberately; pandoc/GPL, Ghostscript/AGPL
  notices included).

---

## 7. Core instructions (embedded, editable in GUI settings)

Shipped in the default system prompt and mirrored from project `AGENTS.md`:

1. **Prefer using tools — installed first, containers before host installs (§7.5).**
   Order: bundled tools → host tools (scan §6.3) → if missing, call
   `install_tool`: Rambo shows the user a **one-liner install command**
   (detected package manager: apt/dnf/pacman/zypper/apk) in the GUI, **pauses
   the agent**, and waits for the user to run it; on resume Rambo rescans the
   host tool inventory and continues (or reports still-missing). Act and
   verify with tools instead of narrating.
2. **Anything over 500 lines becomes a module or component.** Write/edit
   tools warn at 500+ lines; split proactively by responsibility.
3. **Use `/tmp/` for any code and experiments; keep the project directory
   clean.** Scratch work in `/tmp/rambo/<session>/`; large artifacts fall
   back to `~/.rambo/cache/` (tmpfs is RAM-sized).
4. **After every edit, suggest what to do next** — concrete follow-ups
   (run tests, split file, commit), rendered in the GUI as clickable chips.
5. **Keep the host clean; containers over installs.** Prefer installed
   (bundled/host) tools and `/tmp/rambo/<session>/` scratch space. A
   missing runtime/tool runs in Podman instead of a host install:
   `podman run --rm --network host --name rambo-<project>-<random-id>
   -v "$PWD:/work" -w /work docker.io/library/node:lts …` (always `--rm`,
   always that name pattern, host networking so ports/localhost behave
   natively, mount only the project). Host installs are the exception:
   if the project is large or Podman is unreasonably slow, tell the user
   what to install (or use the `install_tool` handoff) instead.

---

## 8. Permissions, trust, and safety

- **Ordered rules** (OpenCode v2 style), last match wins, per-preset and
  per-agent overrides:
  ```json
  { "permissions": [
    { "action": "shell", "resource": "*", "effect": "ask" },
    { "action": "shell", "resource": "git status *", "effect": "allow" },
    { "action": "shell", "resource": "git push *", "effect": "ask" },
    { "action": "edit", "resource": "/etc/**", "effect": "deny" }
  ]}
  ```
- **Defaults:** read-only tools auto-allow; destructive patterns
  (`rm -rf`, `sudo`, `kill`, `systemctl stop/restart`, `dd/mkfs`,
  `git reset --hard/clean`, package install/remove, writes outside the
  workspace or to sensitive paths like `.env`, `~/.ssh`, `/etc`) ⇒ ask.
  No UI available ⇒ deny (unless policy/`--yes` equivalent allows).
- **Dialog** offers allow-once / allow-pattern-always / deny; every decision
  appended to `~/.rambo/audit.jsonl`.
- **Snapshots:** shadow-git snapshots per turn power undo/redo and the
  Changes panel (user editor saves are snapshotted too).
- **System mutations:** dry-run diff + validate + backup before apply,
  rollback on failure (config adapters for systemd units, nginx, ssh, cron…).
- **Project trust** (Pi model): `.rambo/` resources load only after trust;
  global/CLI plugins may decide via the `project_trust` hook; decisions in
  `~/.rambo/trust.json`. Trust gates resource loading only — it is **not** a
  sandbox. Permission rules are a heuristic gate, not a security boundary;
  `bwrap` sandbox mode is a later phase (§14).
- **Env scrubbing:** agent-spawned host commands get AppImage env pollution
  (`LD_LIBRARY_PATH`, AppImage runtime vars) stripped.

---

## 9. Plugins, MCP, skills, codemode

- **Plugin = external process**, any language (Rust/Python/shell/…). Ships
  `rambo.toml` manifest (`name, version, protocol=1, entry, interpreter`).
  Transport: newline-delimited JSON-RPC 2.0 over stdio; stderr → rambo log.
  Host spawns → `initialize` handshake (protocol version, capabilities) →
  plugin registers tools/commands via notifications. Tools namespaced
  `<plugin>/<tool>`; conflicts warn, first wins.
- **Host → plugin:** `tool/execute`; hooks (v1 subset): `session_start`,
  `session_shutdown`, `tool_call` (block/mutate), `tool_result` (mutate),
  `context` (mutate messages), `before_agent_start` (inject prompt
  sections), `input` (transform/handle), `project_trust`.
- **Plugin → host (reverse RPC):** `ui.confirm/select/input/notify`,
  `session.append_entry`, `tools.execute` (through the permission gate).
- **Isolation:** crash/timeout ⇒ error result to the model, plugin disabled
  for the session, host unaffected. Discovery: `~/.rambo/plugins/*/`,
  trusted `.rambo/plugins/*/`, GUI plugin paths; GUI reload button restarts
  plugins. Python plugins run on the bundled interpreter when declared.
- **MCP client:** stdio + streamable HTTP servers, OAuth, tool exposure
  modes (direct/codemode/deferred), resources/prompts; managed from GUI
  (add/remove/login/test). Deferred MCP tools surface via `tool_search`.
- **Codemode:** model-written JS in a QuickJS (rquickjs) sandbox; no FS/net;
  reaches the world only via `tools.*`; parallel calls + output filtering
  (Pi's design). With 25+ built-ins + plugins + MCP, this and `tool_search`
  are core, not optional.
- **Skills:** Agent Skills spec (`SKILL.md`), `~/.rambo/skills`,
  `~/.agents/skills`, project `.agents/skills` (trust-gated), on-demand
  loading, `/skill:name` forcing. Prompt templates (`.md` with `{{vars}}`)
  likewise.

---

## 10. Providers and models

- **v1: OpenAI-compatible wire API only** — Chat Completions streaming (SSE),
  tool calls, usage. Works with OpenAI, Ollama, llama.cpp server, vLLM,
  LM Studio, OpenRouter, Groq, Cerebras, Together, Fireworks, DeepSeek, …
  Model list via provider `/models` discovery + `~/.rambo/models.json`
  overrides (GUI-editable). Thinking levels map to provider options where
  supported; `reasoning_content` pass-through where present.
- **Auth resolution:** explicit setting → `~/.rambo/auth.json` (0600) →
  env vars (`OPENAI_API_KEY`, `OPENROUTER_API_KEY`, `OLLAMA_HOST`, …) →
  Secret Service (libsecret, later). Stored credential owns its provider;
  failures never silently fall back.
- **Later (same trait):** Anthropic Messages, Gemini, OpenAI Responses,
  Bedrock/Vertex, subscription OAuth (Anthropic/OpenAI/Copilot — each needs
  its own app registration), virtual/router models with fallback chains,
  image-generation and classifier models. GUI local-model panel
  (llama.cpp/Ollama detection + launch, Pi `llama` extension pattern).

---

## 11. Linux system integration

- **System panel + tools:** host/kernel/distro (`/etc/os-release`), CPU/mem/
  disk, processes (`/proc`), systemd units + journal, packages across
  apt/dnf/pacman/zypper/apk (detect + read-only first), network
  (interfaces/`ss`/DNS), docker/podman (host CLI), git worktrees.
- **Investigation pathway:** answer/act with evidence — collect state,
  propose change as dry-run diff, validate, apply, verify, rollback on
  failure; every step in the transcript + audit log.
- **Desktop-native:** Wayland clipboard (`wl-copy`; `xclip` only via XWayland), screenshots
  (grim/scrot/portal), D-Bus notifications, `$EDITOR`/`xdg-open` hand-offs,
  single-instance lock (`~/.rambo/rambo.lock` flock).

---

## 12. Packaging and distribution (AppImage only)

- **Tool:** plain AppDir + `appimagetool` (GPUI has no WebKit/webview to
  bundle — the binary links host graphics stack: Vulkan/Wayland).
  Static/dynamic deps resolved with linuxdeploy or a curated exclude list
  (no display-stack over-bundling); smoke test on Arch/Fedora/Ubuntu.
- **Build env:** Ubuntu 22.04 containers (glibc 2.35 baseline) per arch;
  native x86_64 + aarch64 hosts (releases built locally — no GitHub Actions). `packaging/build-appimage.sh` is
  reproducible: cargo release → stage AppDir (binary + tools + python + desktop/icon/licenses) → appimagetool.
- **AppDir:** `usr/bin/rambo`, `usr/lib/rambo/{bin,python}`,
  `usr/share/applications/rambo.desktop`, hicolor icon (SVG + 256px PNG),
  `usr/share/rambo/licenses/`.
- **Updates:** embedded zsync update info
  (`gh-releases-zsync|…|latest|Rambo-*-x86_64.AppImage.zsync`); AppImageUpdate
  /Gear Lever delta updates. In-app "check for updates" spawns
  `appimage-update` if present, else opens the release page. No framework updater. Release assets: `Rambo-<version>-<arch>.AppImage` + `.zsync` +
  `SHA256SUMS`. GPG signing later.
- **Fallbacks:** no-FUSE ⇒ `--appimage-extract-and-run` (documented).
  Smoke test each build by extracting and launching under headless cage (wlroots, `WLR_BACKENDS=headless`).

---

## 13. Repository conventions

- Modules/components stay **under 500 lines**; split by responsibility.
- Experiments and scratch code live in `/tmp/`; project tree stays clean.
- Dependencies pinned (crates versions + `packaging/tools.lock` sha256s);
  no floating "latest" downloads at runtime except explicit tool installs.
- **After each edit:** verify (`cargo test`/build, smoke run), **git commit**,
  then suggest what to do next.

---

## 14. Phases

| Phase | Deliverable | Acceptance |
|---|---|---|
| **0 — Core skeleton** | Workspace (`rambo-ai/agent/session/tools/host`), OpenAI-compat streaming provider, agent loop with steering/abort, JSONL tree sessions, fake-provider tests | `cargo test` green offline; streams text + tool calls from a local mock server |
| **1 — GUI MVP + packaging** | GPUI app: transcript/composer, sessions sidebar (tree graph), permission dialogs, Changes/snapshots, **Files panel (showcase + edit)**, **Terminal panel (PTY tabs)**, project open + default `/tmp/rambo`, core instructions (§7), Tier-1 coding tools, **AppImage pipeline (dual-arch) from day one** | Fix a bug end-to-end in the GUI against Ollama/OpenAI; AppImage launches on a bare container; bundled-tools check green |
| **2 — Code intelligence + system wedge** | LSP manager + diagnostics-after-edit, tree-sitter outline/repo-map, verify loop (build/test/lint/format), git tools, todos, `question`, System panel + investigation tools + config dry-run/rollback | Agent self-corrects type errors without being told; "service down → diagnosis → fix → rollback path" completable in GUI |
| **3 — Extensibility** | Plugin host (§9) + example plugins (Rust, Python-on-bundled) + GUI plugin management, MCP client (stdio/HTTP/OAuth), `codemode`, `tool_search`, skills + prompt templates full pass | Third-party Python plugin adds a tool + a `tool_call` hook with zero rambo changes; 100+ tool catalog stays usable via deferred loading |
| **4 — Scale & polish** | Anthropic/Gemini providers + OAuth, virtual/router models, multi-run compare + Fusion, session goals, changes walkthrough, preview/attach-context, web/server mode (same frontend over axum+WS), `bwrap` sandbox mode, local-model panel, browser tool (host Chromium), themes/i18n | Long-running multi-agent tasks visible and steerable; optional encrypted remote access |

---

## 15. Risks and mitigations

| Risk | Mitigation |
|---|---|
| Scope (GUI + core + 30 tools + plugins) | Phased plan; Phase 1 ships a usable agent; toolbox grows via `tools.lock` |
| GPUI binary links host graphics stack (Wayland/Vulkan) | exclude display-stack libs from AppDir; test matrix Arch/Fedora/Ubuntu × Wayland (smoke: headless cage, `WLR_BACKENDS=headless`) |
| AppImage size | 12 curated tools (~150 MB); zsync deltas |
| aarch64 tool availability (aria2/curl…) | Source builds in arm64 containers; per-tool sha256 gate in `tools.lock` |
| GPL/AGPL bundled tools (pandoc, Ghostscript) | License notices in AppDir + GUI; ffmpeg LGPL build chosen |
| Python/ImageMagick relocation inside AppImage | Relocatable python-build-standalone layout; `MAGICK_CONFIGURE_PATH` in AppRun; bare-container tests |
| Bundled python/node shadowing project toolchains | Two-bin-dir PATH (§6.2) |
| Editor vs agent concurrent edits | File-mutation queue + lock/warn + snapshot undo |
| Permission classifier is heuristic, not a sandbox | Documented honestly; snapshots/undo; `bwrap` mode Phase 4 |

---

## 16. References

- Pi — https://github.com/earendil-works/pi · https://pi.dev
- OpenCode — https://opencode.ai · https://github.com/anomalyco/opencode
- OpenChamber — https://github.com/openchamber/openchamber · https://openchamber.dev
- Agent Skills spec — https://agentskills.io/specification
- GPUI — https://gpui.rs · https://github.com/zed-industries/gpui
- AppImage best practices — https://docs.appimage.org/reference/best-practices.html

## 17. Open questions (decide at Phase-1 start)

1. GPUI terminal widget: build on `alacritty_terminal` or a gpui terminal crate.
2. aarch64 builds: native arm64 host vs container/QEMU for source-built tools (releases built locally by hand).
3. AppImage signing (GPG) timeline; model catalog defaults in GUI picker.
