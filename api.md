# Rambo Local API

Rambo can run as a local daemon:

```bash
rambo serve --addr 127.0.0.1:7337
```

Base URL (default): `http://127.0.0.1:7337`

The API is local-first and currently has **no authentication**. Bind to localhost unless you put it behind a trusted proxy.

## Health

### `GET /health`

Response:

```json
{
  "ok": true,
  "name": "rambo"
}
```

## Sessions

### `GET /sessions?project=/path/to/project`

Lists JSONL sessions for a project.

Query params:
- `project` (optional): project path. Defaults to the configured/default project.

Response:

```json
{
  "project": "/path/to/project",
  "sessions": [
    {
      "path": "/home/user/.rambo/sessions/--path-to-project--/20261229-123456_abcd1234.jsonl",
      "title": "Fix the failing test"
    }
  ]
}
```

### `POST /sessions`

Creates a new session.

Request:

```json
{
  "project": "/path/to/project"
}
```

Response:

```json
{
  "project": "/path/to/project",
  "session": "/home/user/.rambo/sessions/--path-to-project--/20261229-123456_abcd1234.jsonl"
}
```

## Prompt (SSE)

### `POST /sessions/prompt`

Runs a prompt in a session and streams agent events as Server-Sent Events (`text/event-stream`).

Request:

```json
{
  "project": "/path/to/project",
  "session": "/home/user/.rambo/sessions/.../session.jsonl",
  "prompt": "Fix the failing test",
  "yes": true
}
```

Fields:
- `prompt` (required): user prompt.
- `project` (optional): project path; defaults to configured/default project.
- `session` (optional): existing session JSONL path. If omitted, Rambo uses the newest session for the project or creates one.
- `yes` (optional, default `false`): auto-approve permission prompts for this run. If `false`, permission behavior follows config; interactive terminal approval is not available over HTTP, so use `yes: true` for non-interactive clients.

Example:

```bash
curl -N http://127.0.0.1:7337/sessions/prompt \
  -H 'content-type: application/json' \
  -d '{
    "project": "/path/to/project",
    "prompt": "Summarize this repository",
    "yes": true
  }'
```

Each SSE `data:` line contains a JSON object.

## SSE Event Types

### `text_delta`

```json
{ "type": "text_delta", "text": "Hello" }
```

### `thinking_delta`

```json
{ "type": "thinking_delta", "text": "..." }
```

### `tool_start`

```json
{
  "type": "tool_start",
  "name": "bash",
  "args": { "command": "cargo test" }
}
```

### `tool_end`

```json
{
  "type": "tool_end",
  "name": "bash",
  "is_error": false,
  "content": "exit_code: 0\n..."
}
```

### `fallback`

Emitted when provider/model fallback occurs.

```json
{
  "type": "fallback",
  "from": "primary/model-a",
  "to": "backup/model-b",
  "error": "..."
}
```

### `verify_failed`

```json
{
  "type": "verify_failed",
  "message": "verification command failed..."
}
```

### `compacted`

```json
{
  "type": "compacted",
  "before": 48000,
  "after": 12000
}
```

### `done`

```json
{
  "type": "done",
  "final_text": "..."
}
```

### `error`

```json
{
  "type": "error",
  "error": "provider error..."
}
```

### `session_saved`

Sent after the run is persisted.

```json
{
  "type": "session_saved",
  "session": "/home/user/.rambo/sessions/.../session.jsonl"
}
```

## Notes / Current Limits

- No auth/token yet (local trusted use only).
- No permission-answer endpoint yet for interactive API clients; use `"yes": true` or configure permissions/auto-approve.
- No cancel/steer endpoint yet.
- Session listing is project-scoped; pass `project` explicitly for predictable results.
