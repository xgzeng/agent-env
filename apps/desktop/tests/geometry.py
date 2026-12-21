"""Run with python3 -B tests/geometry.py from apps/desktop using NSH 0.9."""
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile

from parity import DESKTOP, create_fixture


def run():
    with tempfile.TemporaryDirectory() as tmp:
        env, (repo, _), source, registry = create_fixture(Path(tmp).resolve())
        catalog = source / "skills.json"
        skills = json.loads(catalog.read_text())
        names = ["gridabcd", "gridabce", "gridabf", "gridg", "gridh"]
        for name in names:
            description = "Long wrapping description " * 12
            folder = source / name
            folder.mkdir()
            (folder / "SKILL.md").write_text(f"# {name}\n")
            skills.append(dict(name=name, description=description, path=str(folder)))
            (registry / "mcps" / f"{name}.toml").write_text(
                f'version = 1\ndescription = "{description}"\n'
                'transport = "stdio"\ncommand = "noop"\n'
            )
            with (registry / "presets.toml").open("a") as presets:
                presets.write(f'[presets.{name}]\ndescription = "{description}"\nskills = ["keep"]\n')
        catalog.write_text(json.dumps(skills))
        with tempfile.NamedTemporaryFile(mode="w", dir=DESKTOP, suffix=".test.tsx") as entry:
            entry.write('import {test} from "nsh/test";\n'
                        'import {checkGeometry} from "./tests/geometry";\n')
            for width, scheme in [(900, "light"), (1440, "dark")]:
                args = json.dumps([str(repo), names, width, scheme])
                entry.write(f'test("geometry {width}", () => checkGeometry(...{args} as const));\n')
            entry.flush()
            flags = ["--target", "macos"] if "--native" in sys.argv else []
            subprocess.run([os.getenv("NSH_BIN", "nsh"), "test", *flags, "--jobs", "1", Path(entry.name).name],
                           cwd=DESKTOP, env=env, check=True)


if __name__ == "__main__":
    run()
