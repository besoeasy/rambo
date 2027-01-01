#!/usr/bin/env python3
"""Rambo "math" plugin example: multiple tools under one plugin namespace.

When loaded by Rambo, tools are namespaced as `<plugin>/<tool>`:
  - math/add
  - math/multiply
"""

from __future__ import annotations

import json
import sys
from typing import Any

PROTOCOL = 1
NAME = "math"
VERSION = "0.1.0"

TOOLS = [
    {
        "name": "add",
        "description": "Add two numbers (a + b).",
        "parameters": {
            "type": "object",
            "properties": {
                "a": {"type": "number", "description": "First number."},
                "b": {"type": "number", "description": "Second number."},
            },
            "required": ["a", "b"],
            "additionalProperties": False,
        },
    },
    {
        "name": "multiply",
        "description": "Multiply two numbers (a * b).",
        "parameters": {
            "type": "object",
            "properties": {
                "a": {"type": "number", "description": "First number."},
                "b": {"type": "number", "description": "Second number."},
            },
            "required": ["a", "b"],
            "additionalProperties": False,
        },
    },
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


def _number(args: dict[str, Any], key: str) -> float:
    value = args.get(key)
    if isinstance(value, bool) or not isinstance(value, (int, float)):
        raise ValueError(f"`{key}` must be a number")
    return float(value)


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

        try:
            if name == "add":
                a, b = _number(args, "a"), _number(args, "b")
                return _tool_ok(str(a + b))
            if name == "multiply":
                a, b = _number(args, "a"), _number(args, "b")
                return _tool_ok(str(a * b))
        except ValueError as exc:
            return _tool_err(str(exc))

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
            continue
        if not isinstance(msg, dict):
            continue

        req_id = msg.get("id")
        method = msg.get("method")
        params = msg.get("params") or {}

        if req_id is None:
            continue  # notification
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
