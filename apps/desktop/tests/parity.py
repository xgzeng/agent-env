"""Run the disposable GUI/TUI item reconciliation walkthrough (Python 3.11+, macOS)."""
import argparse
import fcntl
import hashlib
import json
import os
from pathlib import Path
import pty
import select
import shutil
import struct
import subprocess
import sys
import tempfile
import termios
import time
import tomllib

DESKTOP = Path(__file__).resolve().parents[1]
ROOT = DESKTOP.parents[1]


def create_fixture(base):
    home = base / "home"
    database = home / ".skills-manager"
    database.mkdir(parents=True)
    (database / "skills-manager.db").write_bytes(b"fixture catalog")
    source = base / "library"
    source.mkdir()
    skills = []
    for name in ["lookup", "keep", "shared", "loose-skill"]:
        path = source / name
        path.mkdir()
        (path / "SKILL.md").write_text(f"# {name}\n")
        skills.append(dict(name=name, description=f"Skill description for {name}",
                           path=str(path)))
    catalog = {
        "agents": [dict(key=key, display_name=key.capitalize(), installed=True, enabled=True,
                        project_relative_skills_dir=".codex/skills") for key in ["cursor", "peer"]],
        "skills": skills,
    }
    for name, entries in catalog.items():
        (source / (name + ".json")).write_text(json.dumps(entries))
    cli = base / "skills-manager-cli"
    cli.write_text('#!/bin/sh\nexec /bin/cat "$LIBRARY_FIXTURE/$2.json"\n')
    cli.chmod(0o755)
    config = base / "config"
    registry = config / "agent-env"
    mcps = registry / "mcps"
    mcps.mkdir(parents=True)
    (registry / "presets.toml").write_text(
        'version = 1\n'
        '[presets.kit]\ndescription = "Preset description for kit"\n'
        'skills = ["lookup","keep","shared"]\n'
        '[presets.other]\ndescription = "Preset description for other"\n'
        'skills = ["shared"]\n'
        '[presets.servers]\ndescription = "Use both MCP servers"\n'
        'mcps = ["lookup","extra"]\n'
    )
    command = json.dumps(sys.executable)
    fixture = json.dumps(str(DESKTOP / "tests/fixture_mcp.py"))
    for id in ["lookup", "extra", "loose-server"]:
        (mcps / f"{id}.toml").write_text(
            f'version = 1\ndescription = "MCP description for {id}"\n'
            f'transport = "stdio"\ncommand = {command}\nargs = [{fixture}]\n'
        )
    env = os.environ.copy()
    for name, default in [("CARGO_HOME",".cargo"), ("RUSTUP_HOME",".rustup")]:
        env.setdefault(name,str(Path.home() / default))
    env.update(HOME=str(home), XDG_CONFIG_HOME=str(config), SKILLS_MANAGER_CLI=str(cli),
               LIBRARY_FIXTURE=str(source), TERM="xterm-256color")
    repos = [base / "repo-gui", base / "repo-tui"]
    for repo in repos:
        subprocess.run(["git","init","-q", repo], env=env, check=True)
    return env, repos, source, registry


def source_hashes(source, registry):
    return {p: hashlib.sha256(p.read_bytes()).digest()
            for p in [*registry.rglob("*"), *source.rglob("*")] if p.is_file()}


def terminal(repo, env, binary, keys):
    master, slave = pty.openpty()
    fcntl.ioctl(slave, termios.TIOCSWINSZ,struct.pack("HHHH",50,140,0,0))
    proc = subprocess.Popen([binary], cwd=repo, env=env, stdin=slave, stdout=slave, stderr=slave)
    os.close(slave)
    output = bytearray()
    try:
        deadline = time.monotonic() + 20
        while b"Agents" not in output:
            if time.monotonic() > deadline or proc.poll() is not None:
                raise RuntimeError(output.decode(errors="replace")[-2000:])
            if select.select([master],[],[],0.2)[0]:
                output.extend(os.read(master,65536))
        os.write(master, keys.encode() + b"q")
        while proc.poll() is None:
            if time.monotonic() > deadline:
                raise RuntimeError(output.decode(errors="replace")[-2000:])
            if select.select([master],[],[],0.1)[0]:
                output.extend(os.read(master,65536))
        assert proc.returncode == 0
    finally:
        if proc.poll() is None:
            proc.kill()
        proc.wait()
        os.close(master)


def snapshot(repo, phase, source):
    manifest = tomllib.loads((repo/".agent-env.toml").read_text())
    names = {1: {"keep","shared"}, 2: {"keep","lookup","shared"}, 3: set(), 4: {"keep"}}[phase]
    copies = repo / ".agents/skills"
    links = repo / ".codex/skills"
    assert {p.name for p in copies.glob("*")} == names
    assert {p.name for p in links.glob("*")} == names
    for name in names:
        assert os.readlink(links/name) == f"../../.agents/skills/{name}"
        assert (links/name/"SKILL.md").read_bytes() == (source/name/"SKILL.md").read_bytes()
    mcps = manifest.get("mcps", {})
    deployed = {name for preset in manifest.get("presets", {}).values() for name in preset.get("mcps", [])}
    for name, enabled in mcps.items():
        (deployed.add if enabled else deployed.discard)(name)
    expected = {1: {"extra"}, 2: {"extra", "lookup"}, 3: set(), 4: {"lookup","extra"}}[phase]
    assert deployed == expected, (phase, manifest)
    config = repo / ".codex/config.toml"
    native = tomllib.loads(config.read_text()) if config.exists() else {}
    assert set(native.get("mcp_servers", {})) == expected
    print(f"Phase {phase} {repo.name} · verified {len(names)} skill copies and {len(expected)} MCP entries", flush=True)
    if phase == 4:
        assert manifest["agents"] == {"codex": True} and not manifest["gitignore"]
    ignore = repo / ".gitignore"
    return manifest, ignore.read_bytes() if ignore.exists() else None


def registry_phase(entry, nsh, profile_flags, binary):
    with tempfile.TemporaryDirectory() as tmp:
        env, (gui, _), source, registry = create_fixture(Path(tmp).resolve())
        (registry / "presets.toml").unlink()
        for definition in (registry / "mcps").glob("*.toml"):
            definition.unlink()
        (gui / ".agent-env.toml").write_text("version = 1\n")
        def project_files():
            return {p.relative_to(gui): p.read_bytes() for p in gui.rglob("*") if p.is_file()}
        before = project_files()
        source_before = source_hashes(source, registry)
        entry.seek(0)
        entry.truncate()
        entry.write('import {test} from "nsh/test";\n'
                    'import {checkRegistry} from "./tests/registry";\n'
                    f'test("Registry authoring", async () => checkRegistry({json.dumps(str(gui))}));')
        entry.flush()
        subprocess.run([nsh, "test", *profile_flags, Path(entry.name).name], cwd=DESKTOP, env=env, check=True)
        assert project_files() == before, project_files().keys() ^ before.keys()
        assert {p: digest for p,digest in source_hashes(source, registry).items()
                if p.is_relative_to(source)} == source_before
        document = tomllib.loads((registry / "presets.toml").read_text())
        assert document["version"] == 1
        servers = {p.stem: tomllib.loads(p.read_text()) for p in (registry / "mcps").glob("*.toml")}
        assert set(servers) == {"local-search", "documentation-api"}, servers.keys()
        assert servers["local-search"]["args"] == ["two words"]
        assert servers["local-search"]["env"] == {"TARGET_TOKEN": "SOURCE_TOKEN"}
        assert servers["documentation-api"]["transport"] == "http"
        assert servers["documentation-api"]["header_env"] == {"X-Client": "CLIENT_TOKEN"}
        [preset] = document["presets"].values()
        assert preset["description"] == "Fixture preset"
        assert set(preset["skills"]) == {"keep"}
        assert set(preset["mcps"]) == set(servers)
        listing = subprocess.check_output([binary, "list"], cwd=gui, env=env, text=True)
        assert all(name in listing for name in servers)
        presets_listing = subprocess.check_output([binary, "preset", "list"], cwd=gui, env=env, text=True)
        assert next(iter(document["presets"])) in presets_listing


def run(release):
    profile_flags = ["--release"] if release else []
    subprocess.run(["cargo", "build", "--locked", "-p", "agent-env-cli", *profile_flags], cwd=ROOT, check=True)
    binary = ROOT / "target" / ("release" if release else "debug") / "agent-env"
    nsh = os.environ.get("NSH_BIN") or shutil.which("nsh")
    if not nsh:
        raise SystemExit("Set NSH_BIN to the installed Native Shell 0.9.0 binary.")
    with tempfile.TemporaryDirectory() as tmp:
        env, (gui, tui), source, registry = create_fixture(Path(tmp).resolve())
        for repo in (gui, tui):
            (repo / ".agent-env.toml").write_text("version = 1\n[agents]\ncodex = true\n")
        before = source_hashes(source,registry)
        # Selectable TUI rows: kit, keep, lookup, shared, other, shared, servers, extra, lookup,
        # loose-skill, loose-server.
        def toggle(index):
            return "g" + "j" * index + " "
        operations = [[0,6,2,8], [2,8], [0,6], [6,7,7,1]]
        with tempfile.NamedTemporaryFile(mode="w+",dir=DESKTOP,suffix=".test.tsx") as entry:
            def gui_phase(repo, phase, other=None):
                entry.seek(0)
                entry.truncate()
                entry.write('import {test} from "nsh/test";\n'
                            'import {checkProject} from "./tests/library";\n')
                repo_arg = json.dumps(str(repo))
                other_arg = json.dumps(str(other)) if other else "undefined"
                entry.write(f'test("Resources phase {phase}", async () => checkProject({repo_arg}, {phase}, {other_arg}));')
                entry.flush()
                subprocess.run([nsh, "test", *profile_flags, Path(entry.name).name], cwd=DESKTOP, env=env, check=True)
            for phase, indexes in enumerate(operations, 1):
                gui_phase(gui,phase)
                keys = "".join(toggle(i) for i in indexes)
                if phase == 4:
                    keys += "\x07"  # Ctrl+G toggles Git ignore
                terminal(tui,env,binary,keys)
                assert snapshot(gui,phase,source) == snapshot(tui,phase,source)
            gui_phase(tui,5)
            terminal(gui,env,binary,"")
            assert source_hashes(source,registry) == before
            (source / "keep/SKILL.md").write_text("# Updated keep\n")
            before = source_hashes(source, registry)
            gui_phase(gui, 6)
            for name in ("keep", "lookup"):
                assert (gui / ".codex/skills" / name / "SKILL.md").read_bytes() == (source / name / "SKILL.md").read_bytes()
            assert source_hashes(source,registry) == before
            definitions = registry / "presets.toml"
            valid_registry = definitions.read_bytes()
            saved_manifest = (gui / ".agent-env.toml").read_bytes()
            definitions.write_text("invalid = [")
            before_blocked = source_hashes(gui, registry)
            gui_phase(gui, 7, tui)
            assert source_hashes(gui, registry) == before_blocked
            assert (gui / ".agent-env.toml").read_bytes() == saved_manifest
            definitions.write_bytes(valid_registry)
            deployed = gui / ".agents/skills/keep/SKILL.md"
            deployed.write_text("local edit")
            gui_phase(gui, 8, tui)
            assert deployed.read_bytes() == (source / "keep/SKILL.md").read_bytes()
            assert source_hashes(source,registry) == before
            link = gui / ".codex/skills/keep"
            other_link = gui / ".codex/skills/lookup"
            link.unlink()
            other_link.unlink()
            manifests = {repo: (repo / ".agent-env.toml").read_bytes() for repo in (gui, tui)}
            gui_phase(gui, 11, tui)
            assert not link.exists()
            assert not other_link.exists()
            tui_link = tui / ".codex/skills/keep"
            tui_link.unlink()
            terminal(tui, env, binary, "gjr")
            assert (tui_link / "SKILL.md").read_bytes() == (source / "keep/SKILL.md").read_bytes()
            assert all((repo / ".agent-env.toml").read_bytes() == saved for repo, saved in manifests.items())
            assert source_hashes(source, registry) == before
            gui_phase(gui, 13)
            for name in ("keep", "lookup"):
                assert (gui / ".codex/skills" / name / "SKILL.md").read_bytes() == (source / name / "SKILL.md").read_bytes()
            assert (gui / ".agent-env.toml").read_bytes() == manifests[gui]
            print("Repair all · restored both links with unchanged manifest", flush=True)
            cleanup = gui.parent / "cleanup"
            cleanup.mkdir()
            manifest = cleanup / ".agent-env.toml"
            manifest.write_text("version = 1\n[mcps]\nmissing = true\n")
            gui_phase(cleanup, 12)
            assert not tomllib.loads(manifest.read_text()).get("mcps", {}).get("missing")
            assert not (cleanup / ".codex/config.toml").exists()
            assert source_hashes(source, registry) == before
            print("Missing server · removed selection and preserved registry", flush=True)
            registry_phase(entry, nsh, profile_flags, binary)
    print("Registry authoring, immediate GUI/TUI edits, relaunch, targeted Sync, and overwrite confirmation passed.")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--release", action="store_true", help="verify optimized CLI and desktop builds")
    run(parser.parse_args().release)
