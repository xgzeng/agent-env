"""Run python3 -B tests/members.py from apps/desktop."""
import json
import os
from pathlib import Path
import subprocess
import tempfile
import tomllib

from parity import DESKTOP, create_fixture


def run():
    with tempfile.TemporaryDirectory() as tmp:
        env, _, source, registry = create_fixture(Path(tmp).resolve())
        catalog = source / "skills.json"
        skills = json.loads(catalog.read_text())
        for i in range(200):
            skills.append(dict(name=f"entry-{i}", path=str(source / f"entry-{i}")))
        catalog.write_text(json.dumps(skills))
        presets = registry / "presets.toml"
        with presets.open("a") as file:
            file.write('[presets.large]\nskills=["gone","lookup"]\nmcps=["gone","lookup"]\n')
        with tempfile.NamedTemporaryFile(mode="w", dir=DESKTOP, suffix=".test.ts") as entry:
            entry.write('import {test} from "nsh/test";\n'
                        'import {members} from "./tests/members";\n'
                        'test("large preset", members);\n')
            entry.flush()
            subprocess.run([os.environ.get("NSH_BIN", "nsh"), "test", Path(entry.name).name],
                           cwd=DESKTOP, env=env, check=True)
        # The catalog can disappear while the preset still references a skill.
        catalog.rename(source / "offline.json")
        with tempfile.NamedTemporaryFile(mode="w", dir=DESKTOP, suffix=".test.ts") as entry:
            entry.write('import {test} from "nsh/test";\n'
                        'import {offline} from "./tests/members";\n'
                        'test("offline preset", offline);\n')
            entry.flush()
            subprocess.run([os.environ.get("NSH_BIN", "nsh"), "test", Path(entry.name).name],
                           cwd=DESKTOP, env=env, check=True)
        result = tomllib.loads(presets.read_text())["presets"]["large"]
        assert result["skills"] == ["lookup"]
        assert result["mcps"] == ["lookup"]


if __name__ == "__main__":
    run()
