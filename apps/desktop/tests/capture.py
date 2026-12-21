"""Capture the desktop reference scenarios in disposable workspaces."""
import argparse
from html import escape
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile

from parity import DESKTOP, ROOT, create_fixture, source_hashes


def capture(platform, width, scheme, native):
    output = ROOT / "tmp/screenshots-after" / f"{platform}-{width}-{scheme}"
    output.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory() as tmp:
        env, (repo, empty), source, registry = create_fixture(Path(tmp).resolve())
        manifest = repo / ".agent-env.toml"
        manifest.write_text("version = 1\n[agents]\ncodex = true\n")
        cli = ROOT / "target/debug/agent-env"
        subprocess.run([cli, "enable", "keep", "lookup"], env=env, cwd=repo, check=True)
        local = repo / ".agents/skills/keep/SKILL.md"
        local.write_text("# Edited locally\n")
        # Keep a selected definition absent, without staging any real configuration.
        manifest.write_text(manifest.read_text().replace("[mcps]", "[mcps]\nmissing = true"))
        (registry / "mcps/web.toml").write_text(
            'version = 1\ntransport = "http"\nurl = "http://127.0.0.1:1/mcp"\n'
        )
        (source / "presets.json").write_text('[]')
        before = source_hashes(repo, registry)
        args = [str(output) if native else '', platform, width, scheme, str(repo), str(empty)]
        with tempfile.NamedTemporaryFile(mode="w", dir=DESKTOP, suffix=".test.ts") as entry:
            entry.write('import {test} from "nsh/test";\n'
                        'import {capture} from "./tests/capture";\n'
                        f'test("reference workflow", () => capture(...{json.dumps(args)} as const), 120000);\n')
            entry.flush()
            flags = ["--target", platform] if native else []
            subprocess.run([os.getenv("NSH_BIN", "nsh"), "test", *flags, Path(entry.name).name],
                           cwd=DESKTOP, env=env, check=True)
        assert not (empty / ".agent-env.toml").exists()
        assert before == source_hashes(repo, registry)
        if not native:
            print(f"{output.name} · 20 scenarios passed headless")
            return
        for i in range(1, 21):
            assert (output / f"{i:02}.png").stat().st_size > 0
        print(f"{output.name} · all 20 captures verified, cancelled writes left fixture intact")


def comparison_index():
    """Make the original and captured screens easy to review side by side."""
    output = ROOT / "tmp/screenshots-after"
    folders = sorted(path for path in output.iterdir() if path.is_dir() and (path / "20.png").exists())
    if not folders:
        return
    pages = ['<!doctype html><meta charset="utf-8"><title>Desktop comparison</title>',
             '<style>body{font:15px system-ui;margin:2rem;background:#171717;color:#eee}'
             'section{display:grid;grid-template-columns:repeat(auto-fit,minmax(min(100%,480px),1fr));gap:1rem}'
             'figure{margin:0}img{width:100%}figcaption{padding:.6rem 0}</style>',
             '<h1>Desktop workflow</h1>']
    for i in range(1, 21):
        reference = next((ROOT / "tmp/screenshots").glob(f"{i:02}-*.png"), None)
        title = reference.stem.replace("-", " ") if reference else f"Screen {i:02}"
        pages.append(f"<h2>{escape(title)}</h2><section>")
        frames = [("Reference", reference)] if reference else []
        frames.extend((folder.name, folder / f"{i:02}.png") for folder in folders)
        for label, path in frames:
            url = escape(os.path.relpath(path, output))
            pages.append(f'<figure><figcaption>{escape(label)}</figcaption><a href="{url}">'
                         f'<img loading="lazy" alt="{escape(title)}" src="{url}"></a></figure>')
        pages.append("</section>")
    (output / "index.html").write_text("\n".join(pages))


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("--check", action="store_true", help="Check navigation without saving images")
    parser.add_argument("--quick", action="store_true")
    options = parser.parse_args()
    subprocess.run(["cargo", "build", "--locked", "-p", "agent-env-cli"], cwd=ROOT, check=True)
    host = "macos" if sys.platform == "darwin" else "linux"
    for target in ["macos", "linux"] if options.check and not options.quick else [host]:
        for size in [960] if options.quick else [960, 1440]:
            for appearance in ["light"] if options.quick else ["light", "dark"]:
                capture(target, size, appearance, not options.check)
    if not options.check:
        comparison_index()
