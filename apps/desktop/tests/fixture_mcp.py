"""Deterministic, network-free MCP server for the desktop walkthrough."""
import json
import sys

for line in sys.stdin:
    request = json.loads(line)
    if "id" not in request:
        continue
    method = request["method"]
    if method == "initialize":
        result = {
            "protocolVersion": request["params"]["protocolVersion"],
            "serverInfo": {"name": "fixture", "version": "1"},
            "capabilities": {"tools": {}, "resources": {}, "prompts": {}},
        }
    else:
        result = {"tools/list": {"tools": []}, "resources/list": {"resources": []},
                  "resources/templates/list": {"resourceTemplates": []},
                  "prompts/list": {"prompts": []}}.get(method, {})
    print(json.dumps({"jsonrpc": "2.0", "id": request["id"], "result": result}), flush=True)
