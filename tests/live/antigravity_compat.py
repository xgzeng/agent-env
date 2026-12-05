#!/usr/bin/env python3
"""Check Antigravity CLI config discovery with a disposable signed-out profile."""

import argparse
import json
import os
from pathlib import Path
import shutil
import subprocess
from tempfile import TemporaryDirectory


GUI_PATH = "/usr/bin:/bin:/usr/sbin:/sbin"


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--agy", default="agy")
    args = parser.parse_args()
    binary = shutil.which(args.agy)
    if binary is None:
        parser.error("Antigravity CLI executable unavailable")
    binary = str(Path(binary).absolute())

    print("GUI launch PATH discovers agy:", bool(shutil.which("agy", path=GUI_PATH)))
    with TemporaryDirectory(prefix="agent-env-agy-") as directory:
        root = Path(directory).resolve()
        project = root / "project"
        home = root / "home"
        home.mkdir()
        project.mkdir()
        project_config = project / ".agents/mcp_config.json"
        project_config.parent.mkdir()
        project_config.write_text(json.dumps({
            "mcpServers": {"fixture_workspace": {"command": "/usr/bin/true"}},
        }))
        env = {"HOME": str(home), "PATH": os.environ.get("PATH", GUI_PATH),
               "XDG_CONFIG_HOME": str(home / ".config"), "BROWSER": "false"}
        subprocess.run(["git", "init", "-q"], cwd=project, env=env, check=True)
        version = subprocess.check_output([binary, "--version"], env=env, text=True, timeout=10)
        subprocess.run([binary, "mcp", "add", "fixture_global", "/usr/bin/true"],
                       cwd=root, env=env, capture_output=True, check=True, timeout=15)
        result = subprocess.run([binary, "mcp", "list"], cwd=project, env=env,
                                capture_output=True, text=True, timeout=15)
        print(f"Antigravity CLI {version.strip()}. MCP list exit code {result.returncode}.")
        for name in ("fixture_global", "fixture_workspace"):
            print(f"{name} discovered:", name in result.stdout)
        if result.returncode:
            raise SystemExit(result.returncode)


if __name__ == "__main__":
    main()
