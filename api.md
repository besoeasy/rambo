# Rambo Local API

Start local daemon:

```bash
rambo serve --addr 127.0.0.1:7337
```

Optional auth (recommended if not localhost-only):

```bash
export RAMBO_API_TOKEN=secret
rambo serve --addr 127.0.0.1:7337
```

When set, send `Authorization: Bearer <token>` on every request.

Security notes:
- Non-loopback bind is refused unless `--allow-remote` is set **and** `RAMBO_API_TOKEN` is configured.
- `POST /config` requires `RAMBO_API_TOKEN`.
- Request `yes:true` auto-approval is ignored unless `RAMBO_API_ALLOW_YES=1` is set on the server.
- Without a token, mutating browser requests from non-loopback Origins are blocked.

Base URL (default): `http://127.0.0.1:7337`

## Endpoints

### Health
- `GET /health` → `{ "ok": true, "name": "rambo", "version": "0.YYMM.Z" }`

### Config
- `GET /config` → current config (model/base_url/has_api_key/auto_approve/providers)
- `POST /config` body:
```json
{ "model":"gpt-4.1-mini", "base_url":"https://api.openai.com/v1", "api_key":"sk-...", "auto_approve":false }
```

### Sessions
- `GET /sessions?project=/path` → list sessions for project
- `POST /sessions` body `{ "project": "/path" }` → create session
- `GET /sessions/messages?session=/.../session.jsonl` → session title + context messages
- `POST /sessions/fork` body `{ "session": "/.../session.jsonl", "project": "/path" }` → fork session

### Prompt (SSE)
- `POST /sessions/prompt` body:
```json
{
  "project": "/path/to/project",
  "session": "/.../session.jsonl",
  "prompt": "Fix the failing test",
  "yes": false,
  "mode": "build"
}
```
`mode`: `build` | `review` | `debug` (default `build`).
Returns `text/event-stream`.

`prompt` supports `@path` attachments relative to the project; text files are
inlined and images (`.png`, `.jpg`, `.gif`, `.webp`, `.bmp`) are sent to the
model as image inputs.

### Run control
- `POST /runs/{run_id}/cancel`
- `POST /runs/{run_id}/steer` body `{ "text": "..." }`
- `POST /runs/{run_id}/followup` body `{ "text": "..." }`
- `POST /runs/{run_id}/permissions/{perm_id}/answer` body `{ "decision": "allow" }` (`allow|always|yes|deny`)
- `POST /runs/{run_id}/questions/{question_id}/answer` body:
```json
{ "selected": ["Blue"] }
```
  or custom `{ "custom": "Other answer" }`, or cancel `{ "cancelled": true }`. `selected` may be multiple labels; `answer` is accepted as an alias for `custom`.

## SSE events (`data:` JSON)

- `run_started` `{type, run_id, project}`
- `text_delta` `{type, text}`
- `thinking_delta` `{type, text}`
- `tool_start` `{type, name, args}`
- `tool_end` `{type, name, is_error, content}`
- `permission_request` `{type, run_id, id, tool, args}` (answer via permission endpoint)
- `question_request` `{type, run_id, id, header, question, options, multiple, allow_custom}` (answer via question endpoint)
- `fallback` `{type, from, to, error}`
- `verify_failed` `{type, message}`
- `compacted` `{type, before, after}`
- `done` `{type, final_text}`
- `error` `{type, error}`
- `cancelled` `{type, run_id}`
- `session_saved` `{type, session}`

## Example

```bash
curl -N http://127.0.0.1:7337/sessions/prompt \
  -H "Authorization: Bearer $RAMBO_API_TOKEN" \
  -H 'content-type: application/json' \
  -d '{"project":"/path/to/project","prompt":"Summarize this repo","yes":true,"mode":"review"}'
```

## Notes

- No full OpenAPI schema yet.
- Permission requests block until answered (or timeout) unless `yes:true` / auto-approve applies.
- API is local daemon oriented; for remote use put behind TLS + auth proxy.
