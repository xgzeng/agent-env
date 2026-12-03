# skills-companion

Manage AI coding agent skills per repository from your terminal. Skills Companion
reads your library and presets from [Skills Manager](https://skillsmanager.dev/),
records your selection in `.skills-companion.toml`, and deploys one copy of each
enabled skill under `.agents/skills/`. Eligible agents that use other project
directories get relative symlinks to those copies.

## Install

Use macOS or Linux with Git, Rust, and an initialized Skills Manager installation
with `skills-manager-cli` 1.44.0 or newer. Import the skills or presets you plan
to use in Skills Manager first.

From this checkout, install the CLI and optionally give it the shorter `skc`
name in your shell:

```sh
cargo install --path . --locked
alias skc=skills-companion
```

Make sure Cargo's binary directory is on your `PATH`. Skills Companion looks
for the bundled CLI at `~/.skills-manager/bin/skills-manager-cli`. Set
`SKILLS_MANAGER_CLI` or pass `--skills-manager-cli <path>` to use another location.

## Quickstart

In the repository where you want to use skills, run:

```sh
skc                      # Open the terminal UI
skc status               # Inspect the project's current configuration
skc list                 # Browse skills from your local library
skc preset list          # Find a preset to enable
skc preset enable Rust   # Example. Substitute a preset from your library.
```

In the TUI, use `/` to search, `Enter` to preview a skill, `Space` to stage a
toggle, and `s` to save. Press `?` for the full keybindings. To enable one skill
from the CLI, use `skc enable <skill>`. Use `--project <path>` to target another
repository.

## Preview and apply a sync

```sh
skc sync --dry-run           # Preview hydration, link repairs, and stale cleanup
skc sync                     # Apply those changes
skc sync --update --dry-run  # Include updates from the central library in the preview
```

The preview reports planned skill and symlink actions, warnings, and blockers
without writing project files or taking the project lock. A hard blocker or a
destructive change that requires confirmation produces a nonzero exit status.
Adding `--force` to the preview lets you check whether the plan can proceed
with those destructive changes confirmed. The preview still makes no project
changes. Run `skc sync --update` to apply library updates after reviewing them.

## Share skills with your team

| Workflow | Commit | After cloning |
| --- | --- | --- |
| Manifest only (default) | `.skills-companion.toml` and the managed block in `.gitignore` | Install the matching skills and presets in Skills Manager, then run `skc sync` to deploy project copies and links. |
| Vendored copies | Run `skc gitignore --remove`, then commit the manifest, skill copies under `.agents/skills/`, relative agent symlinks, and any resulting `.gitignore` change. Keep the deployment ledger and lock file local. | The skill copies and links come with the checkout. Run `skc sync` with a matching Skills Manager library to adopt the copies into the local ledger. |

See the [product requirements](docs/01_PRD.md) and [technical design](docs/02_DESIGN.md)
for the full command reference, layout, and sync behavior.
