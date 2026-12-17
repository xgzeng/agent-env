#!/usr/bin/env python3
"""Probe project MCP discovery and credential references with installed native clients."""

import argparse
import errno
import fcntl
from hashlib import sha256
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
import tomllib
from threading import Thread
from time import monotonic


TOKEN = "local-compatibility-fixture"
TOOL = "fixture_tool"
MAPPINGS = ("stdio", "identity", "rename", "http", "bearer", "header", "combined")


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


def stdio_fixture(marker, mapping):
    marker = Path(marker)
    marker.with_suffix(".started").touch()
    for line in sys.stdin:
        request = json.loads(line)
        if "id" not in request:
            continue
        if request["method"] == "initialize" and (
            mapping == "stdio" or os.environ.get("FIXTURE_CHILD_TOKEN") == TOKEN
        ):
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
        if self.path in {"/bearer", "/header", "/combined"} and self.headers.get("Authorization") != f"Bearer {TOKEN}":
            self.send_error(401)
            return
        if self.path == "/combined" and self.headers.get("X-Fixture") != f"Bearer {TOKEN}":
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


def check_config(project, target, env, url, marker, agent_env, mappings, lifecycle):
    config = project / (".codex/config.toml" if target == "codex" else ".mcp.json")
    native_entries = {}
    server_files = {}
    for mapping in mappings:
        server_id = f"fixture_{mapping}"
        native = {}
        server_lines = ["version = 1"]
        if mapping in {"stdio", "identity", "rename"}:
            argv = [str(Path(__file__).resolve()), "--fixture-child", str(marker) + "_" + mapping,
                    "--child-mapping", mapping]
            native.update(command=sys.executable, args=argv)
            server_lines.extend(('transport = "stdio"', f"command = {json.dumps(sys.executable)}",
                                 f"args = {json.dumps(argv)}"))
            if mapping != "stdio":
                source = "FIXTURE_SOURCE_TOKEN" if mapping == "rename" else "FIXTURE_CHILD_TOKEN"
                if target == "codex":
                    if mapping == "rename":
                        raise RuntimeError("Codex stdio renderer has no environment rename mapping")
                    native["env_vars"] = [source]
                else:
                    native["env"] = {"FIXTURE_CHILD_TOKEN": "${" + source + "}"}
                server_lines.append(f'env = {{ FIXTURE_CHILD_TOKEN = "{source}" }}')
        else:
            endpoint = f"{url}/{mapping}"
            native["url"] = endpoint
            server_lines.extend(('transport = "http"', f"url = {json.dumps(endpoint)}"))
            if target != "codex":
                native["type"] = "http"
            if mapping in {"bearer", "combined"}:
                server_lines.append('bearer_token_env_var = "FIXTURE_HTTP_TOKEN"')
                if target == "codex":
                    native["bearer_token_env_var"] = "FIXTURE_HTTP_TOKEN"
                else:
                    native["headers"] = {"Authorization": "Bearer ${FIXTURE_HTTP_TOKEN}"}
            if mapping in {"header", "combined"}:
                header = "Authorization" if mapping == "header" else "X-Fixture"
                server_lines.append(f'header_env = {{ {header} = "FIXTURE_HTTP_HEADER" }}')
                if target == "codex":
                    native["env_http_headers"] = {header: "FIXTURE_HTTP_HEADER"}
                else:
                    native.setdefault("headers", {})[header] = "${FIXTURE_HTTP_HEADER}"
        native_entries[server_id] = native
        server_files[server_id] = "\n".join(server_lines) + "\n"

    if agent_env is None:
        config.parent.mkdir(parents=True, exist_ok=True)
        if target == "codex":
            lines = []
            for server_id, entry in native_entries.items():
                lines.append(f"[mcp_servers.{server_id}]")
                for key, value in entry.items():
                    encoded = json.dumps(value)
                    if isinstance(value, dict):
                        encoded = "{ " + ", ".join(f"{k} = {json.dumps(v)}" for k, v in value.items()) + " }"
                    lines.append(f"{key} = {encoded}")
            config.write_text("\n".join(lines))
        else:
            config.write_text(json.dumps({"mcpServers": native_entries}))
        return

    home = Path(env["HOME"])
    registry_dir = Path(env["XDG_CONFIG_HOME"]) / "agent-env"
    mcps_dir = registry_dir / "mcps"
    mcps_dir.mkdir(parents=True)
    (registry_dir / "presets.toml").write_text(
        "\n".join(["version = 1", "[presets.fixture]", f"mcps = {json.dumps(list(native_entries))}"]) + "\n"
    )
    for server_id, content in server_files.items():
        (mcps_dir / f"{server_id}.toml").write_text(content)
    manager = home / ".skills-manager"
    manager.mkdir()
    (manager / "skills-manager.db").write_text("fixture")
    cli = manager / "fixture-cli"
    catalog = json.dumps([{"key": target, "display_name": target, "installed": True, "enabled": True}])
    cli.write_text(f"#!/bin/sh\n[ \"$*\" = '--json agents list' ] || exit 1\ncat <<'CATALOG'\n{catalog}\nCATALOG\n")
    cli.chmod(0o700)
    base = [agent_env, "--project", str(project), "--skills-manager-cli", str(cli)]

    def run(*args):
        result = subprocess.run(base + list(args), env=env, text=True, capture_output=True, timeout=15)
        if TOKEN in result.stdout + result.stderr:
            raise RuntimeError("agent-env disclosed the fixture credential")
        if result.returncode != 0:
            raise RuntimeError(f"agent-env {' '.join(args)} failed: {result.stderr.strip()}")
        return result.stdout

    if lifecycle:
        sibling = {"command": sys.executable, "args": [
            str(Path(__file__).resolve()), "--fixture-child", str(marker) + "_sibling",
            "--child-mapping", "stdio",
        ]}
        config.parent.mkdir(parents=True, exist_ok=True)
        if target == "codex":
            config.write_text(
                'model = "fixture-model"\n[mcp_servers.fixture_sibling]\n'
                f'command = {json.dumps(sibling["command"])}\nargs = {json.dumps(sibling["args"])}\n'
            )
        else:
            config.write_text(json.dumps({
                "fixtureSetting": True, "mcpServers": {"fixture_sibling": sibling},
            }))
    for args in (("preset", "enable", "--mcp", "fixture"), ("sync", "--mcp", "--dry-run"), ("sync", "--mcp")):
        run(*args)
    if not config.is_file() or TOKEN in config.read_text():
        raise RuntimeError("generated native configuration must contain references only")
    return config, run


def verify_lifecycle(project, target, binary, env, url, marker, config, run):
    probe = probe_codex if target == "codex" else probe_claude
    sibling_marker = Path(f"{marker}_sibling")
    ledger = project / ".agent-env.lock"
    state = tomllib.loads(ledger.read_text())
    fingerprint = state["mcp"]["owned"][target]["fixture_stdio"]

    run("preset", "disable", "--mcp", "fixture")
    run("sync", "--mcp")
    native = config.read_bytes()
    parsed = tomllib.loads(native.decode()) if target == "codex" else json.loads(native)
    setting = ("model", "fixture-model") if target == "codex" else ("fixtureSetting", True)
    servers_key = "mcp_servers" if target == "codex" else "mcpServers"
    if parsed.get(setting[0]) != setting[1] or set(parsed[servers_key]) != {"fixture_sibling"}:
        raise RuntimeError("removal failed to preserve unrelated config")
    sibling_marker.unlink()
    probe(binary, project, env, url, ["fixture_sibling"])
    if not sibling_marker.exists():
        raise RuntimeError("client did not initialize the unmanaged sibling after removal")

    # Recreate the journal left if the recorded deletion landed before ownership finalized.
    checksum, payload = ledger.read_bytes().split(b"\n", 1)
    payload += f"""
[mcp.owned.{target}]
fixture_stdio = {fingerprint}

[mcp.pending.{target}.entries.fixture_stdio]
before = {{ present = {fingerprint} }}
after = "absent"
ownership = "removed"
approved = false
""".encode()
    prefix, _, _ = checksum.rpartition(b" ")
    ledger.write_bytes(prefix + b" " + sha256(payload).hexdigest().encode() + b"\n" + payload)
    preview = run("sync", "--mcp", "--dry-run")
    if "Recover ownership for MCP server 'fixture_stdio'" not in preview:
        raise RuntimeError("interrupted deletion was not classified as completed")
    run("sync", "--mcp")
    if config.read_bytes() != native:
        raise RuntimeError("ownership recovery changed the native config")
    if "already in sync" not in run("sync", "--mcp").lower():
        raise RuntimeError("second sync still has recovery work")
    sibling_marker.unlink()
    probe(binary, project, env, url, ["fixture_sibling"])
    if not sibling_marker.exists():
        raise RuntimeError("client did not initialize the unmanaged sibling after recovery")
    print(f"{target}: live removal and interrupted deletion recovery passed", flush=True)


def configure_codex(env, url, trusted_project=None):
    home = Path(env["HOME"]) / ".codex"
    home.mkdir(exist_ok=True)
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


def probe_codex(binary, project, env, url, ids):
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
        rpc("initialize", {"clientInfo": {"name": "agent-env-live-compat", "version": "1"}}, 1)
        rpc("initialized", {})
        thread = rpc("thread/start", {"cwd": str(project), "ephemeral": True}, 2)["thread"]["id"]
        for number, server in enumerate(ids, start=3):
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


def probe_claude(binary, project, env, url, ids):
    configure_claude(env, url)
    env["CLAUDE_CONFIG_DIR"] = str(Path(env["HOME"]) / ".claude")

    def status(*prefix):
        result = subprocess.run([binary, *prefix, "mcp", "list"], cwd=project, env=env, text=True,
                                capture_output=True, timeout=12, check=True)
        return result.stdout

    if status().count("Pending approval") != len(ids):
        raise RuntimeError("Claude Code did not detect every project server before approval")
    result = status("--settings", json.dumps({"enabledMcpjsonServers": ids}))
    for server in ids:
        if not any(line.startswith(f"{server}:") and "Connected" in line for line in result.splitlines()):
            raise RuntimeError(f"Claude Code did not connect to {server} after approval")


def probe_interactive(target, binary, project, env, url, markers, server, ids, endpoints):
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
        approval = (
            (("Use this MCP server", *ids), b"\x1b[A\x1b[A\r")
            if len(ids) == 1
            else (("Enable selected", *ids), b"\x1b[B" * len(ids) + b"\r")
        )
        choices = [(("Yes, I trust this folder",), b"\x1b[B\r"), approval]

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
            if any(marker.with_suffix(".started").exists() for marker in markers) or server.contact_count:
                raise RuntimeError(f"MCP connected before interactive approval: {prompts[0]}")
            os.write(master, keys)

        deadline = monotonic() + 15
        while not all(marker.exists() for marker in markers) or server.initialized != endpoints:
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


def run_probe(target, binary, agent_env, interactive, mappings, lifecycle):
    with TemporaryDirectory(prefix=f"agent-env-{target}-") as directory:
        root = Path(directory).resolve()
        project, home = root / "project", root / "home"
        project.mkdir()
        home.mkdir(exist_ok=True)
        env = {"PATH": os.environ.get("PATH", os.defpath), "HOME": str(home),
               "XDG_CONFIG_HOME": str(home / ".config"), "FIXTURE_HTTP_TOKEN": TOKEN,
               "FIXTURE_HTTP_HEADER": f"Bearer {TOKEN}"}
        env["FIXTURE_SOURCE_TOKEN"] = TOKEN
        if "identity" in mappings:
            env["FIXTURE_CHILD_TOKEN"] = TOKEN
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
                ids = [f"fixture_{mapping}" for mapping in mappings]
                markers = [Path(f"{marker}_{mapping}") for mapping in mappings
                           if mapping in {"stdio", "identity", "rename"}]
                endpoints = {f"/{mapping}" for mapping in mappings
                             if mapping in {"http", "bearer", "header", "combined"}}
                config_run = check_config(project, target, env, url, marker, agent_env, mappings, lifecycle)
                if lifecycle:
                    ids.append("fixture_sibling")
                    markers.append(Path(f"{marker}_sibling"))
                if any(marker.with_suffix(".started").exists() for marker in markers) or server.contact_count:
                    raise RuntimeError("config generation launched a server or contacted the fixture endpoint")
                if interactive:
                    probe_interactive(target, binary, project, env, url, markers, server, ids, endpoints)
                else:
                    probe = probe_codex if target == "codex" else probe_claude
                    probe(binary, project, env, url, ids)
                if not all(marker.is_file() for marker in markers) or server.initialized != endpoints:
                    raise RuntimeError("fixture did not see all requested credential mappings")
                if lifecycle:
                    verify_lifecycle(project, target, binary, env, url, marker, *config_run)
            finally:
                server.shutdown()
        approval = " after interactive approval" if interactive else ""
        print(f"{target} ({version}): {', '.join(mappings)} passed{approval}", flush=True)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--codex", metavar="EXECUTABLE")
    parser.add_argument("--claude", metavar="EXECUTABLE")
    parser.add_argument("--agent-env", metavar="EXECUTABLE", help="exercise configuration generated by agent-env")
    parser.add_argument("--interactive", action="store_true", help="exercise native trust and MCP approval prompts")
    parser.add_argument("--lifecycle", action="store_true", help="verify generated stdio removal and recovery")
    parser.add_argument("--mapping", choices=MAPPINGS, action="append", help="probe a specific mapping")
    parser.add_argument("--child-mapping", default="identity", help=argparse.SUPPRESS)
    parser.add_argument("--fixture-child", metavar="MARKER", help=argparse.SUPPRESS)
    args = parser.parse_args()
    if args.fixture_child:
        stdio_fixture(args.fixture_child, args.child_mapping)
        return
    targets = [(name, binary) for name, binary in [("codex", args.codex), ("claude_code", args.claude)] if binary]
    if not targets:
        parser.error("choose --codex, --claude, or both")

    def executable(path):
        command = shutil.which(path)
        if command is None:
            parser.error(f"executable unavailable: {path}")
        return str(Path(command).absolute())

    agent_env = executable(args.agent_env) if args.agent_env else None
    for target, binary in targets:
        default = "identity" if target == "codex" else "rename"
        mappings = args.mapping or [default, "bearer", "header"]
        if "identity" in mappings and "rename" in mappings:
            parser.error("probe identity and rename in separate runs to verify independent environment handoff")
        if args.lifecycle and (not agent_env or mappings != ["stdio"] or args.interactive):
            parser.error("--lifecycle requires --agent-env and --mapping stdio in CLI mode")
        run_probe(target, executable(binary), agent_env, args.interactive, mappings, args.lifecycle)


if __name__ == "__main__":
    main()
