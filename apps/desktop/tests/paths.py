"""Exercise path controls with disposable projects. Run python3 -B tests/paths.py."""
import json
import os
from pathlib import Path
import subprocess
import tempfile

from parity import DESKTOP, create_fixture


def run():
    with tempfile.TemporaryDirectory() as tmp:
        base = Path(tmp).resolve()
        env, repos, source, _ = create_fixture(base)
        projects = []
        for repo, parent in zip(repos, ("東京 A", "東京 B"), strict=True):
            target = base / ("long-component-" * 5) / parent / "demo"
            target.parent.mkdir(parents=True)
            projects.append(str(repo.rename(target)))
        configured = base / "configured"
        configured.mkdir()
        (configured / ".agent-env.toml").write_text(
            "version = 1\n[agents]\ncodex = true\n[mcps]\nloose-server = true\n"
        )
        with tempfile.NamedTemporaryFile(mode="w", dir=DESKTOP, suffix=".test.ts") as entry:
            args = json.dumps([*projects, str(source / "keep"), str(configured)])
            entry.write('import {test} from "nsh/test";\n'
                        'import {checkPaths} from "./tests/paths";\n'
                        f'test("project paths", () => checkPaths(...{args} as const));\n')
            entry.flush()
            subprocess.run([os.getenv("NSH_BIN", "nsh"), "test", Path(entry.name).name],
                           cwd=DESKTOP, env=env, check=True)
        assert not (Path(projects[0]) / ".agent-env.toml").exists()
        assert (Path(projects[1]) / ".agent-env.toml").is_file()
        assert not (configured / ".codex/config.toml").exists()


if __name__ == "__main__":
    run()
