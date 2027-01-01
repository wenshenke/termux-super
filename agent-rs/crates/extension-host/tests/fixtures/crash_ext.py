#!/usr/bin/env python3
"""Fixture external extension for U19: answers `initialize`, then exits
non-zero immediately to simulate a crash."""
import json
import sys
import time


def send(obj):
    sys.stdout.write(json.dumps(obj) + "\n")
    sys.stdout.flush()


for line in sys.stdin:
    line = line.strip()
    if not line:
        continue
    msg = json.loads(line)
    if msg.get("method") == "initialize":
        send({
            "jsonrpc": "2.0",
            "id": msg["id"],
            "result": {"tools": [], "commands": [], "events": []},
        })
        break

time.sleep(0.2)
sys.exit(3)
