# agent-env

Manage project-level AI coding agent skills and MCP servers from the desktop
app, terminal UI, or CLI. Skills come from Skills Manager, and project
selections live in `.agent-env.toml`.

## Install

Use Linux or macOS with Git and Rust. Install and initialize Skills Manager
with `skills-manager-cli` 1.44.0 or newer. [Download Skills Manager](https://skillsmanager.dev/)

Run this command from the checkout.

```sh
cargo install --path . --locked
```

## Desktop (Linux and macOS)

Run `mise run app` from the checkout to build and launch the desktop app.
On Arch Linux, the desktop build needs `gtk4`, `clang`, and `pkgconf`.
On macOS, for a Finder-launchable bundle, run
`sh apps/desktop/package-macos.sh`, then open
`apps/desktop/.nsh/out/agent-env.app`. For development, use
`cargo run -p agent-env-desktop --locked`. [Desktop guide](apps/desktop/README.md)

## Quickstart

Run `agent-env` in your project directory to open the TUI. Press `?` for keybindings.
Use `-p <PATH>` or `--project <PATH>` to select a different directory.

```sh
agent-env list                 # Browse skills, presets, and MCP servers
agent-env enable idea-wizard   # Enable every matching skill or MCP entry
agent-env sync --dry-run       # Preview pending changes
agent-env sync                 # Reconcile skills and MCP
```

Use `--skill` or `--mcp` to limit a selection to one catalog. Skill selections
deploy immediately. MCP selections take effect on sync.

## Configure the per-user MCP registry (optional)

Create `~/.config/agent-env/mcp.toml`. If `XDG_CONFIG_HOME` is absolute,
use `$XDG_CONFIG_HOME/agent-env/mcp.toml` instead.

```toml
version = 1

[servers.local-search]
description = "Search local content"

[servers.local-search.connection]
transport = "stdio"
command = "/path/to/mcp-server"
```

Replace the command path with your MCP server executable, then select the
server by ID and sync.
The desktop Library shows optional descriptions on server and preset entries.

```sh
agent-env enable local-search
agent-env sync --mcp
```

MCP deployment supports Codex and Claude Code on Linux and macOS, and
Google Antigravity CLI on Linux. [Compatibility matrix](docs/02_DESIGN.md#94-target-verification-and-open-design-work)

## Documentation

- [CLI reference](docs/03_CLI_REFERENCE.md) for commands, sync options, and recovery.
- [Product requirements](docs/01_PRD.md) for supported workflows.
- [Technical design](docs/02_DESIGN.md) for configuration and deployment behavior.
