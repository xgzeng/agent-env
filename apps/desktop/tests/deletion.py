"""Run with python3 -B tests/deletion.py from apps/desktop using NSH 0.9."""
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import tomllib

from parity import DESKTOP, create_fixture


def run():
    with tempfile.TemporaryDirectory() as tmp:
        env, (repo, _), _, registry = create_fixture(Path(tmp).resolve())
        (repo / ".agent-env.toml").write_text("version = 1\n")
        (repo / "local.txt").write_text("unsaved user work\n")

        def project_files():
            return {p.relative_to(repo): p.read_bytes() for p in repo.rglob("*") if p.is_file()}

        before = project_files()
        with tempfile.NamedTemporaryFile(mode="w", dir=DESKTOP, suffix=".test.tsx") as entry:
            entry.write('import {test} from "nsh/test";\n'
                        'import {checkDeletion} from "./tests/deletion";\n'
                        f'test("safe deletion", () => checkDeletion({json.dumps(str(repo))}));\n')
            entry.flush()
            flags = ["--target", "macos"] if "--native" in sys.argv else []
            subprocess.run([os.getenv("NSH_BIN", "nsh"), "test", *flags, Path(entry.name).name],
                           cwd=DESKTOP, env=env, check=True)
        assert project_files() == before
        presets = tomllib.loads((registry / "presets.toml").read_text())["presets"]
        assert set(presets) == {"servers"}
        assert "lookup" not in presets["servers"]["mcps"]
        assert not (registry / "mcps/lookup.toml").exists()
        assert (registry / "mcps/extra.toml").exists()


if __name__ == "__main__":
    run()
