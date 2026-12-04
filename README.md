# skills-companion

Manage project-level AI coding agent skills and MCP servers from a terminal UI
or CLI. Skills come from Skills Manager, and project selections live in
`.skills-companion.toml`.

## Install

Use Linux or macOS with Git and Rust. Install and initialize Skills Manager
with `skills-manager-cli` 1.44.0 or newer. [Download Skills Manager](https://skillsmanager.dev/)

Run these commands from the checkout.

```sh
cargo install --path . --locked
alias skc=skills-companion
```

## Quickstart

Run `skc` in your project directory to open the TUI. Press `?` for keybindings.
Use `-p <PATH>` or `--project <PATH>` to select a different directory.

```sh
skc list                 # Browse skills, presets, and MCP servers
skc enable idea-wizard   # Enable every matching skill or MCP entry
skc sync --dry-run       # Preview pending changes
skc sync                 # Reconcile skills and MCP
```

Use `--skill` or `--mcp` to limit a selection to one catalog. Skill selections
deploy immediately. MCP selections take effect on sync.

## Configure the per-user MCP registry (optional)

Create `~/.config/skills-companion/mcp.toml`. If `XDG_CONFIG_HOME` is absolute,
use `$XDG_CONFIG_HOME/skills-companion/mcp.toml` instead.

```toml
version = 1

[servers.local-search.connection]
transport = "stdio"
command = "/path/to/mcp-server"
```

Replace the command path with your MCP server executable, then select the
server by ID and sync.

```sh
skc enable local-search
skc sync --mcp
```

MCP deployment is verified on Linux for Codex, Claude Code, and Google
Antigravity CLI. [Compatibility matrix](docs/02_DESIGN.md#94-target-verification-and-open-design-work)

## Documentation

- [CLI reference](docs/03_CLI_REFERENCE.md) for commands, sync options, and recovery.
- [Product requirements](docs/01_PRD.md) for supported workflows.
- [Technical design](docs/02_DESIGN.md) for configuration and deployment behavior.
