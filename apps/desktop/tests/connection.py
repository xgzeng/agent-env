"""Check draft inspections against an isolated stdio fixture."""
import json
import os
from pathlib import Path
import shlex
import subprocess
import sys
import tempfile

from parity import DESKTOP, create_fixture, source_hashes


def run():
    with tempfile.TemporaryDirectory() as tmp:
        base = Path(tmp).resolve()
        env, _, source, registry = create_fixture(base)
        env.pop("UNSET_TEST_MCP_VARIABLE", None)
        marker = base / "calls"
        script = base / "counted.py"
        script.write_text(
            "import runpy, sys, time\n"
            f"with open({str(marker)!r}, 'a') as out: print(sys.argv[1], file=out)\n"
            "if sys.argv[1] == 'slow': time.sleep(1)\n"
            f"runpy.run_path({str(DESKTOP / 'tests/fixture_mcp.py')!r})\n"
        )
        (registry / "mcps/broken.toml").write_text(
            'version = 1\ntransport = "stdio"\ncommand = "false"\n'
            '[env]\nEXAMPLE = "UNSET_TEST_MCP_VARIABLE"\n'
        )
        before = source_hashes(source, registry)
        command = shlex.join([sys.executable, str(script)])
        with tempfile.NamedTemporaryFile(mode="w", dir=DESKTOP, suffix=".test.ts") as entry:
            entry.write('import {test} from "nsh/test";\n'
                        'import {connection} from "./tests/connection";\n'
                        f'test("draft inspection", () => connection({json.dumps(command)}));\n')
            entry.flush()
            subprocess.run([os.environ.get("NSH_BIN", "nsh"), "test", Path(entry.name).name],
                           cwd=DESKTOP, env=env, check=True)
        assert source_hashes(source, registry) == before
        assert marker.read_text().splitlines() == ["slow", "retry"]


if __name__ == "__main__":
    run()
