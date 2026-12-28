#!/usr/bin/env python3
"""Rambo JSON-RPC plugin example: registers hello/greet."""
import json, sys

TOOLS = [{
    "name": "greet",
    "description": "Greet someone by name (example plugin tool).",
    "parameters": {"type": "object", "properties": {"name": {"type": "string"}}, "required": ["name"]},
}]

def reply(i, result=None, error=None):
    m = {"jsonrpc": "2.0", "id": i}
    if error is not None:
        m["error"] = {"code": -1, "message": str(error)}
    else:
        m["result"] = result
    print(json.dumps(m), flush=True)

for line in sys.stdin:
    try:
        m = json.loads(line)
    except Exception:
        continue
    i, meth, params = m.get("id"), m.get("method"), m.get("params") or {}
    if meth == "initialize":
        reply(i, {"protocol": 1, "name": "hello"})
    elif meth == "tools/list":
        reply(i, {"tools": TOOLS})
    elif meth == "tools/call":
        if params.get("name") == "greet":
            name = params.get("arguments", {}).get("name", "world")
            reply(i, {"content": f"Hello, {name}! (from the hello plugin)"})
        else:
            reply(i, error=f"unknown tool {params.get('name')}")
    else:
        reply(i, {})
