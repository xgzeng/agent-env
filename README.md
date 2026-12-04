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

Run these commands from the directory you want Skills Companion to use as
the project root:

```sh
skc                      # Open the terminal UI
skc status               # Inspect the project's current configuration
skc list                 # Browse skills from your local library
skc preset list          # Find a preset to enable
skc preset enable Rust   # Example. Substitute a preset from your library.
```

In the TUI, use `/` to search, `Enter` to preview a skill, `Space` to stage a
toggle, and `s` to save. Press `?` for the full keybindings. To enable one skill
from the CLI, use `skc enable <skill>`. From a subdirectory, use
`skc --project <path>` to target the repository root.

## Preview and apply a sync

```sh
skc sync --dry-run           # Preview hydration, link repairs, and stale cleanup
skc sync                     # Apply those changes
skc sync --update --dry-run  # Include updates from the central library in the preview
```

The preview reports planned skill, symlink, and MCP actions, warnings, and blockers
without writing project files or taking the project lock. A hard blocker or a
destructive change that requires confirmation produces a nonzero exit status.
Adding `--force` to the preview lets you check whether the plan can proceed
with those destructive changes confirmed. The preview still makes no project
changes. Run `skc sync --update` to apply library updates after reviewing them.

## Select project MCP servers

Project MCP deployment supports Codex, Claude Code, and Antigravity CLI on
Linux. Antigravity IDE and native macOS MCP support are planned for later releases.
See the [compatibility matrix](docs/02_DESIGN.md#94-target-verification-and-open-design-work).

Create `~/.config/skills-companion/mcp.toml` once for your user account. If
`XDG_CONFIG_HOME` is an absolute path, use its `skills-companion/mcp.toml` instead.
Each table key is the stable server or preset ID written to the project manifest.
Use letters, digits, hyphens, or underscores in IDs.

```toml
version = 1

[servers.local-search]
name = "Local search"

[servers.local-search.connection]
transport = "stdio"
command = "/path/to/mcp-server"
args = ["--stdio"]
env = { SEARCH_TOKEN = "SEARCH_TOKEN" }

[servers.remote-search.connection]
transport = "http"
url = "https://mcp.example.com/mcp"
bearer_token_env_var = "REMOTE_SEARCH_TOKEN"

[presets.search]
members = ["local-search", "remote-search"]
```

Replace the executable and URL with your actual MCP servers. Put credential
values in the target agent's environment. The registry stores variable names.
For Codex, stdio forwarding uses the same variable name in the source and
child. Claude Code can also map a source variable to a different name in the
child. Both renderers support a bearer variable or `header_env`, which maps
HTTP header names to environment variable names. The agent handles server
startup, workspace trust, and project MCP approval.

Antigravity CLI supports plain stdio and Streamable HTTP without configured
credentials. Enable the `antigravity` agent in Skills Manager and ensure
`agy` is executable on your absolute `PATH`. If a selected server requires
an explicit environment or HTTP credential reference, use
`skc agents disable antigravity` in that project before syncing.

```sh
skc mcp list
skc mcp preset enable search
skc mcp sync --dry-run
skc mcp sync
```

Each repository can stage its own selections from the same registry. Plain
`skc sync` reconciles skills and MCP together. Use `skc sync --skills-only`
to reconcile skills when the registry is unavailable. The TUI reviews pending
MCP actions before saving, including changes driven by the registry.

After an interruption, run `skc mcp sync --dry-run` to review which writes
landed and which actions remain. Run `skc mcp sync` to record verified
ownership and continue. For a conflicted entry you want to manage yourself,
run `skc mcp relinquish AGENT ID` using the agent key and server ID in the
report. Review the reported entry, then repeat the command with `--force`
to confirm relinquishment. The native entry stays as it is. If its selection
is still enabled and its config differs from the registry, either disable
that selection or reconcile the native entry before syncing again.

## Share skills with your team

| Workflow | Commit | After cloning |
| --- | --- | --- |
| Manifest only (default) | `.skills-companion.toml` and the managed block in `.gitignore` | Install the matching skills and presets in Skills Manager, then run `skc sync` to deploy project copies and links. |
| Vendored copies | Run `skc gitignore --remove`, then commit the manifest, skill copies under `.agents/skills/`, relative agent symlinks, and any resulting `.gitignore` change. Keep the deployment ledger and lock file local. | The skill copies and links come with the checkout. Run `skc sync` with a matching Skills Manager library to adopt the copies into the local ledger. |

See the [product requirements](docs/01_PRD.md) and [technical design](docs/02_DESIGN.md)
for the full command reference, layout, and sync behavior.
