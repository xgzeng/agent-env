#!/usr/bin/env python3
"""Probe project MCP discovery and credential references with installed native clients."""

import argparse
import errno
import fcntl
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import json
import os
from pathlib import Path
import pty
from queue import Queue
import re
from select import select
import shutil
import signal
import struct
import subprocess
import sys
from tempfile import TemporaryDirectory
import termios
from threading import Thread
from time import monotonic


TOKEN = "local-compatibility-fixture"
TOOL = "fixture_tool"
IDS = ("fixture_stdio", "fixture_http_bearer", "fixture_http_header")


def response(request):
    match request["method"]:
        case "initialize":
            result = {
                "protocolVersion": request["params"]["protocolVersion"],
                "capabilities": {"tools": {}},
                "serverInfo": {"name": "local-fixture", "version": "1"},
            }
        case "tools/list":
            result = {"tools": [{"name": TOOL, "inputSchema": {"type": "object"}}]}
        case _:
            result = {}
    return {"jsonrpc": "2.0", "id": request["id"], "result": result}


def stdio_fixture(marker):
    marker = Path(marker)
    marker.with_suffix(".started").touch()
    for line in sys.stdin:
        request = json.loads(line)
        if "id" not in request:
            continue
        if request["method"] == "initialize" and os.environ.get("FIXTURE_CHILD_TOKEN") == TOKEN:
            marker.touch()
        print(json.dumps(response(request)), flush=True)


class HttpFixture(BaseHTTPRequestHandler):
    def log_message(self, *_):
        pass

    def do_GET(self):
        self.server.contact_count += 1
        self.send_error(405)

    def do_POST(self):
        self.server.contact_count += 1
        if self.headers.get("Authorization") != f"Bearer {TOKEN}":
            self.send_error(401)
            return
        request = json.loads(self.rfile.read(int(self.headers["Content-Length"])))
        if request["method"] == "initialize":
            self.server.initialized.add(self.path)
        if "id" not in request:
            self.send_response(202)
            self.end_headers()
            return
        body = json.dumps(response(request)).encode()
        self.send_response(200)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)


def check_config(project, target, env, url, marker, companion):
    argv = [str(Path(__file__).resolve()), "--fixture-child", str(marker)]
    if target == "codex":
        command = json.dumps(sys.executable)
        config = project / ".codex" / "config.toml"
        native = f"""
[mcp_servers.fixture_stdio]
command = {command}
args = {json.dumps(argv)}
env_vars = ["FIXTURE_CHILD_TOKEN"]
[mcp_servers.fixture_http_bearer]
url = "{url}/bearer"
bearer_token_env_var = "FIXTURE_HTTP_TOKEN"
[mcp_servers.fixture_http_header]
url = "{url}/header"
env_http_headers = {{ Authorization = "FIXTURE_HTTP_HEADER" }}
"""
    else:
        config = project / ".mcp.json"
        native = json.dumps({"mcpServers": {
            IDS[0]: {"command": sys.executable, "args": argv, "env": {"FIXTURE_CHILD_TOKEN": "${FIXTURE_SOURCE_TOKEN}"}},
            IDS[1]: {"type": "http", "url": f"{url}/bearer", "headers": {"Authorization": "Bearer ${FIXTURE_HTTP_TOKEN}"}},
            IDS[2]: {"type": "http", "url": f"{url}/header", "headers": {"Authorization": "${FIXTURE_HTTP_HEADER}"}},
        }})

    if companion is None:
        config.parent.mkdir(parents=True, exist_ok=True)
        config.write_text(native)
        return

    home = Path(env["HOME"])
    registry = Path(env["XDG_CONFIG_HOME"]) / "agent-companion" / "mcp.toml"
    registry.parent.mkdir(parents=True)
    source = "FIXTURE_CHILD_TOKEN" if target == "codex" else "FIXTURE_SOURCE_TOKEN"
    registry.write_text(f"""version = 1
[presets.fixture]
members = {json.dumps(IDS)}
[servers.fixture_stdio.connection]
transport = "stdio"
command = {json.dumps(sys.executable)}
args = {json.dumps(argv)}
env = {{ FIXTURE_CHILD_TOKEN = "{source}" }}
[servers.fixture_http_bearer.connection]
transport = "http"
url = "{url}/bearer"
bearer_token_env_var = "FIXTURE_HTTP_TOKEN"
[servers.fixture_http_header.connection]
transport = "http"
url = "{url}/header"
header_env = {{ Authorization = "FIXTURE_HTTP_HEADER" }}
""")
    manager = home / ".skills-manager"
    manager.mkdir()
    (manager / "skills-manager.db").write_text("fixture")
    cli = manager / "fixture-cli"
    catalog = json.dumps([{"key": target, "display_name": target, "installed": True, "enabled": True}])
    cli.write_text(f"#!/bin/sh\n[ \"$*\" = '--json agents list' ] || exit 1\ncat <<'CATALOG'\n{catalog}\nCATALOG\n")
    cli.chmod(0o700)
    base = [companion, "--project", str(project), "--skills-manager-cli", str(cli)]
    for args in (["preset", "enable", "--mcp", "fixture"], ["sync", "--mcp", "--dry-run"], ["sync", "--mcp"]):
        result = subprocess.run(base + args, env=env, text=True, capture_output=True, timeout=15)
        if TOKEN in result.stdout + result.stderr:
            raise RuntimeError("Agent Companion disclosed the fixture credential")
        if result.returncode != 0:
            raise RuntimeError(f"Agent Companion {' '.join(args)} failed: {result.stderr.strip()}")
    if not config.is_file() or TOKEN in config.read_text():
        raise RuntimeError("generated native configuration must contain references only")


def configure_codex(env, url, trusted_project=None):
    home = Path(env["HOME"]) / ".codex"
    home.mkdir()
    env["CODEX_HOME"] = str(home)
    config = f"""model_provider = "fixture"
cli_auth_credentials_store = "file"
[model_providers.fixture]
name = "Fixture"
base_url = "{url}"
"""
    if trusted_project is not None:
        config += f"""[projects.{json.dumps(str(trusted_project))}]
trust_level = "trusted"
"""
    (home / "config.toml").write_text(config)


def probe_codex(binary, project, env, url):
    configure_codex(env, url, trusted_project=project)
    proc = subprocess.Popen([binary, "app-server", "--stdio"], cwd=project, env=env,
                            stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.DEVNULL, text=True)
    replies = Queue()

    def read_replies():
        for line in proc.stdout:
            try:
                replies.put(json.loads(line))
            except ValueError:
                pass
        replies.put(None)

    Thread(target=read_replies, daemon=True).start()

    def rpc(method, params, request_id=None):
        message = {"jsonrpc": "2.0", "method": method, "params": params}
        if request_id is not None:
            message["id"] = request_id
        proc.stdin.write(json.dumps(message) + "\n")
        proc.stdin.flush()
        if request_id is None:
            return None
        deadline = monotonic() + 12
        while (reply := replies.get(timeout=max(0, deadline - monotonic()))) is not None:
            if reply.get("id") == request_id:
                if "result" not in reply:
                    raise RuntimeError(f"Codex app-server rejected {method}")
                return reply["result"]
        raise RuntimeError(f"Codex app-server exited during {method}")

    try:
        rpc("initialize", {"clientInfo": {"name": "agent-companion-live-compat", "version": "1"}}, 1)
        rpc("initialized", {})
        thread = rpc("thread/start", {"cwd": str(project), "ephemeral": True}, 2)["thread"]["id"]
        for number, server in enumerate(IDS, start=3):
            status = rpc("mcpServerStatus/list", {"threadId": thread, "serverName": server}, number)
            if TOOL not in json.dumps(status):
                raise RuntimeError(f"Codex did not discover {server}")
    finally:
        if proc.poll() is None:
            proc.kill()
        proc.wait(timeout=5)


def configure_claude(env, url):
    env.update({"ANTHROPIC_BASE_URL": url,
                "DISABLE_TELEMETRY": "1", "CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC": "1", "MCP_TIMEOUT": "5000"})


def probe_claude(binary, project, env, url):
    configure_claude(env, url)
    env["CLAUDE_CONFIG_DIR"] = str(Path(env["HOME"]) / ".claude")

    def status(*prefix):
        result = subprocess.run([binary, *prefix, "mcp", "list"], cwd=project, env=env, text=True,
                                capture_output=True, timeout=12, check=True)
        return result.stdout

    if status().count("Pending approval") != len(IDS):
        raise RuntimeError("Claude Code did not detect every project server before approval")
    result = status("--settings", json.dumps({"enabledMcpjsonServers": IDS}))
    for server in IDS:
        if not any(line.startswith(f"{server}:") and "Connected" in line for line in result.splitlines()):
            raise RuntimeError(f"Claude Code did not connect to {server} after approval")


def probe_interactive(target, binary, project, env, url, marker, server):
    env.update({"TERM": "xterm-256color", "BROWSER": "false"})
    if target == "codex":
        configure_codex(env, url)
        choices = [(("Folder access", "1. Trust and continue"), b"\r")]
    else:
        configure_claude(env, url)
        # Skip account onboarding while retaining the real project trust and MCP prompts.
        token = "fixture-local-only"
        env["ANTHROPIC_API_KEY"] = token
        (Path(env["HOME"]) / ".claude.json").write_text(json.dumps({
            "hasCompletedOnboarding": True,
            "theme": "dark",
            "customApiKeyResponses": {"approved": [token], "rejected": []},
        }))
        choices = [
            (("Yes, I trust this folder",), b"\x1b[B\r"),
            (("Enable selected", *IDS), b"\x1b[B" * len(IDS) + b"\r"),
        ]

    master, slave = pty.openpty()
    proc = None
    try:
        fcntl.ioctl(slave, termios.TIOCSWINSZ, struct.pack("HHHH", 42, 150, 0, 0))
        proc = subprocess.Popen([binary], cwd=project, env=env, stdin=slave, stdout=slave,
                                stderr=slave, start_new_session=True)
        os.close(slave)
        slave = None

        def read_terminal():
            if not select([master], [], [], 0.1)[0]:
                return b""
            try:
                output = os.read(master, 65536)
            except OSError as error:
                if error.errno == errno.EIO:
                    raise RuntimeError("client closed its interactive terminal") from error
                raise
            if not output:
                raise RuntimeError("client exited before finishing the interactive probe")
            if b"\x1b[6n" in output:
                os.write(master, b"\x1b[1;1R")
            return output

        for prompts, keys in choices:
            deadline = monotonic() + 15
            transcript = b""
            while True:
                if monotonic() >= deadline:
                    raise RuntimeError(f"interactive prompt missing: {prompts[0]}")
                transcript = (transcript + read_terminal())[-65536:]
                plain = re.sub(rb"\x1b\[[0-?]*[ -/]*[@-~]", b" ", transcript)
                plain = b" ".join(plain.split())
                if all(prompt.encode() in plain for prompt in prompts):
                    break
            # Let the client finish drawing the prompt and start reading input.
            ready = monotonic() + 0.5
            while monotonic() < ready:
                read_terminal()
            if marker.with_suffix(".started").exists() or server.contact_count:
                raise RuntimeError(f"MCP connected before interactive approval: {prompts[0]}")
            os.write(master, keys)

        deadline = monotonic() + 15
        while not marker.exists() or server.initialized != {"/bearer", "/header"}:
            if monotonic() >= deadline:
                raise RuntimeError("MCP fixtures did not connect after interactive approval")
            read_terminal()
    finally:
        if proc is not None and proc.poll() is None:
            try:
                os.killpg(proc.pid, signal.SIGKILL)
            except ProcessLookupError:
                pass
            proc.wait(timeout=5)
        if slave is not None:
            os.close(slave)
        os.close(master)


def run_probe(target, binary, companion, interactive):
    with TemporaryDirectory(prefix=f"agent-companion-{target}-") as directory:
        root = Path(directory).resolve()
        project, home = root / "project", root / "home"
        project.mkdir()
        home.mkdir()
        env = {"PATH": os.environ.get("PATH", os.defpath), "HOME": str(home),
               "XDG_CONFIG_HOME": str(home / ".config"), "FIXTURE_HTTP_TOKEN": TOKEN,
               "FIXTURE_HTTP_HEADER": f"Bearer {TOKEN}"}
        env["FIXTURE_CHILD_TOKEN" if target == "codex" else "FIXTURE_SOURCE_TOKEN"] = TOKEN
        subprocess.run(["git", "init", "-q", str(project)], env=env, check=True)
        version = subprocess.run([binary, "--version"], env=env, capture_output=True, text=True,
                                 timeout=10, check=True).stdout.strip()
        with ThreadingHTTPServer(("127.0.0.1", 0), HttpFixture) as server:
            server.initialized = set()
            server.contact_count = 0
            Thread(target=server.serve_forever, daemon=True).start()
            try:
                url = f"http://127.0.0.1:{server.server_port}"
                marker = root / "stdio-passed"
                check_config(project, target, env, url, marker, companion)
                if marker.with_suffix(".started").exists() or server.contact_count:
                    raise RuntimeError("config generation launched a server or contacted the fixture endpoint")
                if interactive:
                    probe_interactive(target, binary, project, env, url, marker, server)
                else:
                    probe = probe_codex if target == "codex" else probe_claude
                    probe(binary, project, env, url)
                if not marker.is_file() or server.initialized != {"/bearer", "/header"}:
                    raise RuntimeError("fixture did not see all requested credential mappings")
            finally:
                server.shutdown()
        approval = " after interactive approval" if interactive else ""
        print(f"{target} ({version}): stdio, authenticated bearer and authenticated headers passed{approval}", flush=True)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--codex", metavar="EXECUTABLE")
    parser.add_argument("--claude", metavar="EXECUTABLE")
    parser.add_argument("--companion", metavar="EXECUTABLE", help="exercise configuration generated by Agent Companion")
    parser.add_argument("--interactive", action="store_true", help="exercise native trust and MCP approval prompts")
    parser.add_argument("--fixture-child", metavar="MARKER", help=argparse.SUPPRESS)
    args = parser.parse_args()
    if args.fixture_child:
        stdio_fixture(args.fixture_child)
        return
    targets = [(name, binary) for name, binary in [("codex", args.codex), ("claude_code", args.claude)] if binary]
    if not targets:
        parser.error("choose --codex, --claude, or both")

    def executable(path):
        command = shutil.which(path)
        if command is None:
            parser.error(f"executable unavailable: {path}")
        return str(Path(command).absolute())

    companion = executable(args.companion) if args.companion else None
    for target, binary in targets:
        run_probe(target, executable(binary), companion, args.interactive)


if __name__ == "__main__":
    main()
