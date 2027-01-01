#!/usr/bin/env python3
"""Fixture external extension for U19: registers `echo`, streams two
`tool_update` notifications, then returns the final result.

Protocol: JSON-RPC 2.0 over stdio line delimited.
"""
import json
import sys


def send(obj):
    sys.stdout.write(json.dumps(obj) + "\n")
    sys.stdout.flush()


TOOLS = [
    {
        "name": "echo",
        "label": "Echo",
        "description": "Echo back the input text.",
        "promptSnippet": "echo: echoes the provided text.",
        "promptGuidelines": ["echo: use echo to repeat text back."],
        "parameters": {
            "type": "object",
            "properties": {"text": {"type": "string"}},
        },
        "exposure": "deferred",
        "defaultActive": False,
        "executionMode": "parallel",
    }
]


def main():
    for line in sys.stdin:
        line = line.strip()
        if not line:
            continue
        msg = json.loads(line)
        method = msg.get("method")
        if method == "initialize":
            send({
                "jsonrpc": "2.0",
                "id": msg["id"],
                "result": {
                    "tools": TOOLS,
                    "commands": [],
                    "events": ["before_tool_call"],
                },
            })
        elif method == "tool_call":
            params = msg["params"]
            call_id = msg["id"]
            for i in (1, 2):
                send({
                    "jsonrpc": "2.0",
                    "method": "tool_update",
                    "params": {
                        "callId": call_id,
                        "toolName": params["toolName"],
                        "partial": {"output": "update %d" % i},
                    },
                })
            text = params.get("arguments", {}).get("text", "")
            send({
                "jsonrpc": "2.0",
                "id": call_id,
                "result": {
                    "content": [{"type": "text", "text": "echo: %s" % text}],
                    "details": None,
                    "isError": False,
                    "terminate": False,
                },
            })


if __name__ == "__main__":
    main()
