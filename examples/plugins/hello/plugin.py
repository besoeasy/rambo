#!/usr/bin/env python3
"""Rambo "hello" plugin example (JSON-RPC 2.0 over stdio, one request per line)."""

from __future__ import annotations

import json
import sys
from typing import Any

PROTOCOL = 1
NAME = "hello"
VERSION = "0.1.0"

TOOLS = [
    {
        "name": "greet",
        "description": "Greet someone by name.",
        "parameters": {
            "type": "object",
            "properties": {
                "name": {"type": "string", "description": "Name to greet."}
            },
            "required": ["name"],
            "additionalProperties": False,
        },
    }
]


def _send(msg: dict[str, Any]) -> None:
    sys.stdout.write(json.dumps(msg, ensure_ascii=False) + "\n")
    sys.stdout.flush()


def _result(req_id: Any, result: Any) -> None:
    _send({"jsonrpc": "2.0", "id": req_id, "result": result})


def _error(req_id: Any, code: int, message: str) -> None:
    _send({"jsonrpc": "2.0", "id": req_id, "error": {"code": code, "message": message}})


def _tool_ok(text: str) -> dict[str, Any]:
    return {"content": text, "isError": False}


def _tool_err(text: str) -> dict[str, Any]:
    return {"content": text, "isError": True}


def handle(method: str, params: dict[str, Any]) -> Any:
    if method == "initialize":
        return {"protocol": PROTOCOL, "name": NAME, "version": VERSION}

    if method == "tools/list":
        return {"tools": TOOLS}

    if method == "tools/call":
        name = params.get("name")
        args = params.get("arguments") or {}
        if not isinstance(args, dict):
            return _tool_err("arguments must be an object")
        if name == "greet":
            who = args.get("name")
            if not isinstance(who, str) or not who.strip():
                return _tool_err("`name` must be a non-empty string")
            return _tool_ok(f"Hello, {who.strip()}! (from the hello plugin)")
        return _tool_err(f"unknown tool: {name!r}")

    raise KeyError(method)


def main() -> None:
    for line in sys.stdin:
        line = line.strip()
        if not line:
            continue
        try:
            msg = json.loads(line)
        except Exception:
            # No reliable id to reply to; ignore malformed input.
            continue
        if not isinstance(msg, dict):
            continue

        req_id = msg.get("id")
        method = msg.get("method")
        params = msg.get("params") or {}

        # Notification: no id means no response.
        if req_id is None:
            continue
        if not isinstance(method, str):
            _error(req_id, -32600, "invalid request: method must be a string")
            continue
        if not isinstance(params, dict):
            _error(req_id, -32602, "invalid params: params must be an object")
            continue

        try:
            _result(req_id, handle(method, params))
        except KeyError:
            _error(req_id, -32601, f"method not found: {method}")
        except Exception as exc:
            _error(req_id, -32000, f"internal error: {exc}")


if __name__ == "__main__":
    main()
