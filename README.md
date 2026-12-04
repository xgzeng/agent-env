# skills-companion

Manage project-level AI coding agent **skills** and **MCP servers** from your
terminal. Skills Companion pairs a keyboard-driven terminal UI (`ratatui`) with
concise CLI commands (`skc`) so each repository can declare its own active toolset
without bloating global agent configurations.

For each project, Skills Companion:

- Reads your central skill library, skill presets, and global agent settings from
  [Skills Manager](https://skillsmanager.dev/), and reads your reusable server
  definitions and MCP presets from a local per-user MCP registry
  (`~/.config/skills-companion/mcp.toml`).
- Records both skill and MCP selections in a single declarative manifest
  (`.skills-companion.toml`).
- Deploys one canonical copy of each enabled skill under `.agents/skills/` with
  portable relative symlinks in active non-canonical agent directories, and
  renders enabled MCP servers into project-native agent configuration files
  (preserving unrelated settings, unmanaged entries, and secret values).

## Install

Use Linux or macOS with Git, Rust, and an initialized Skills Manager installation
with `skills-manager-cli` 1.44.0 or newer. Import the skills or skill presets you
plan to use in Skills Manager first.

> **Platform support:** Skill management supports Linux and macOS. Project MCP
> deployment currently supports Codex, Claude Code, and Google Antigravity CLI
> (`agy`) on Linux; Antigravity IDE and native macOS MCP verification are planned
> for later releases. See the
> [compatibility matrix](docs/02_DESIGN.md#94-target-verification-and-open-design-work).

From this checkout, install the CLI and optionally give it the shorter `skc`
name in your shell:

```sh
cargo install --path . --locked
alias skc=skills-companion
```

Make sure Cargo's binary directory is on your `PATH`. Skills Companion looks
for the bundled CLI at `~/.skills-manager/bin/skills-manager-cli`. Set
`SKILLS_MANAGER_CLI` or pass `--skills-manager-cli <path>` to use another location.

## Configure the per-user MCP registry (optional)

If you plan to manage project MCP servers, create
`~/.config/skills-companion/mcp.toml` once for your user account (or
`$XDG_CONFIG_HOME/skills-companion/mcp.toml` when `XDG_CONFIG_HOME` is an
absolute path). Each table key is the stable server or preset ID written to
`.skills-companion.toml` and used verbatim as the native entry key. Use ASCII
letters, digits, hyphens, or underscores in IDs.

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
values in the target agent's environment — the registry and generated project
files store only environment variable names, never resolved secrets:

- **Codex (`.codex/config.toml`)**: forwards stdio environment variables when the
  source and child variable names match (`env_vars`), and supports HTTP
  `bearer_token_env_var` and `header_env` (`env_http_headers`).
- **Claude Code (`.mcp.json`)**: supports stdio `env` (including renaming a
  source variable for the child process) and HTTP `bearer_token_env_var` or
  `header_env` via `${VAR}` header expansion.
- **Antigravity CLI (`.agents/mcp_config.json`)**: supports plain stdio and
  unauthenticated Streamable HTTP. Enable `antigravity` in Skills Manager and
  ensure `agy` is executable on an absolute `PATH` directory. If a selected
  server requires explicit environment or HTTP credential references, exclude
  Antigravity in that project (`skc agents disable antigravity`) before syncing.

Target agents handle workspace trust, project MCP approval prompts, OAuth login,
and server startup.

## Quickstart

Run these commands from the directory you want Skills Companion to use as the
project root (or pass `--project <path>` from a subdirectory):

```sh
skc                            # Open the unified skills + MCP terminal UI
skc status                     # Inspect active agents, skills, MCP targets, and Git state
skc list                       # Browse skills, skill presets, MCP servers, and MCP presets

# Select skills or skill presets (applied immediately on CLI)
skc preset list
skc preset enable Rust         # Substitute a preset or skill from your library
skc enable idea-wizard

# Stage MCP servers or MCP presets, then sync
skc mcp list
skc mcp preset enable search   # Stages selection in .skills-companion.toml
skc sync                       # Reconciles both skills and MCP native configs
```

In the TUI, skills, skill presets, MCP servers, and MCP presets appear in one
searchable list:

- Press `/` to fuzzy-search, `Tab` or `f` to filter, and `Enter` to preview
  `SKILL.md` docs or per-target MCP actions.
- Press `a` to focus the inline Agents strip and toggle project-level agent
  targeting (`Space` to toggle, `R` to reset).
- Press `Space` on any preset, skill, or MCP row to stage changes in memory,
  then press `s` to review pending MCP actions or destructive guards and save
  everything in one transaction. Press `?` for all keybindings.

## Preview, sync, and conflict recovery

```sh
skc sync --dry-run             # Preview combined skill, symlink, and MCP actions
skc sync                       # Reconcile skills and MCP together
skc sync --update --dry-run    # Include skill content updates from Skills Manager
skc sync --update              # Apply skill library updates and reconcile MCP
skc sync --skills-only         # Reconcile skills only (skips MCP registry and state)
skc mcp sync --dry-run         # Preview MCP native file actions only
skc mcp sync                   # Reconcile MCP native configs only
```

Dry-run previews report planned skill, symlink, and native MCP actions, warnings,
and blockers without writing project files, taking the project lock, launching
MCP servers, or connecting to remote endpoints. Hard blockers always exit
nonzero; confirmable destructive guards (local skill edits, unmanaged conflicts,
embedded `.git`, or manual edits to managed MCP entries) exit nonzero unless
`--force` is supplied.

If an interrupted write leaves a recovery record, run `skc mcp sync --dry-run`
to inspect which writes landed and which remain, then run `skc mcp sync` to
finish recording verified ownership and converge. If a native MCP entry was
edited into a conflicting state that you want to manage manually instead, run
`skc mcp relinquish <agent> <id>` to review it and repeat with `--force` to
clear ownership while leaving the native file untouched.

## Share configuration with your team

| Workflow | Commit | After cloning |
| --- | --- | --- |
| **Manifest + native MCP configs** (default) | `.skills-companion.toml`, the managed block in `.gitignore` (which ignores managed skill copies, symlinks, and private `.agents/.skills-companion-*` state/staging files), and any shared native MCP files you choose to version (`.mcp.json`, `.codex/config.toml`, `.agents/mcp_config.json`). | Install matching skills/presets in Skills Manager and configure `~/.config/skills-companion/mcp.toml`, then run `skc sync` to hydrate skills and adopt matching native MCP entries cleanly. |
| **Vendored skill copies** | Run `skc gitignore --remove`, then commit `.skills-companion.toml`, `.agents/skills/`, relative agent symlinks, any shared native MCP files, and `.gitignore` while keeping `.agents/.skills-companion-*` state and lock files local. | Skill copies and links come with the checkout. Run `skc sync` with matching catalog/registry definitions to adopt vendored skills and matching MCP entries into local ownership state. |

See the [product requirements](docs/01_PRD.md) and [technical design](docs/02_DESIGN.md)
for the complete command reference, manifest schema, safety invariants, and
recovery model.
