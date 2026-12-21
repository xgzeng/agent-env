# agent-env

Manage project-level AI coding agent skills and MCP servers from the desktop
app, terminal UI, or CLI. Skills come from Skills Manager, and project
selections live in `.agent-env.toml`.

## Install

Use Linux or macOS with Git and Rust. Install and initialize Skills Manager
with `skills-manager-cli` 1.44.0 or newer. [Download Skills Manager](https://skillsmanager.dev/)

Run this command from the checkout.

```sh
cargo install --path apps/cli --locked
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

Skill, MCP, preset and agent changes take effect immediately in the CLI, TUI
and desktop app. Each change also repairs safe drift across the project.
Unrelated conflicts and changes needing approval are deferred with a warning.
Use `agent-env sync --dry-run` to review all outstanding work.

When you open a folder without `.agent-env.toml`, the TUI and desktop app
ask to initialize it first. Check the path, then enter `y` in the terminal
or choose **Initialize and open** on desktop. Cancelling leaves the folder
untouched. CLI commands also ask before creating the manifest.
For scripts, run `agent-env init --force` before making selections.

The initial `[agents]` table records installed agents. Use `agent-env agents list`
to see all supported keys. You can enable an agent before installing it with
`agent-env agents enable <AGENT>` or the UI. Project links and MCP configuration
follow the saved selection even when the agent is absent.

Keep `.agent-env.lock` (the advisory lock) and `.agent-env.state.toml`
(deployment records) local. After an interruption, run `agent-env sync`
and review any remaining requests for confirmation.

## Configure the per-user registry (optional)

Open **MCP Servers** in the desktop sidebar and choose **Add stdio server**
or **Add HTTP server**. The app creates a named entry and opens its editor.
Replace the placeholder command or endpoint. The plus button beside **Presets** creates an empty unified preset. Open it and use
the **Enabled** switches to add skills and MCP servers. The editor stores these definitions
under `$XDG_CONFIG_HOME/agent-env/` when `XDG_CONFIG_HOME` is absolute,
or `~/.config/agent-env/` otherwise:

- One flat version 1 TOML file per MCP server at `mcps/<name>.toml` (where the filename stem `<name>` is the server's unique identifier and native MCP entry key):

```toml
# ~/.config/agent-env/mcps/local-search.toml
version = 1
description = "Search local content"
transport = "stdio"
command = "/path/to/mcp-server"
```

- Unified presets keyed by name in `presets.toml`, combining `skills` and `mcps`:

```toml
# ~/.config/agent-env/presets.toml
version = 1

[presets.Research]
description = "Skills and MCP tools for research"
skills = ["idea-wizard"]
mcps = ["local-search"]
```

Use `agent-env list` (or `agent-env preset list`) to inspect saved servers and
presets, then enable them from a project.

```sh
agent-env enable local-search
agent-env preset enable Research
```

Enabling a preset saves its skill and MCP names in `.agent-env.toml`. The
project keeps those members even if the registry preset changes or disappears.
Review additions and removals with `agent-env preset list`, then run
`agent-env preset enable Research` again to accept the changes.

MCP deployment supports Codex, Claude Code, and Antigravity CLI (`agy`) on
Linux and macOS. Antigravity CLI supports plain stdio and unauthenticated
Streamable HTTP definitions (verified on both Linux and macOS); credential
references remain unsupported for `agy`. Antigravity IDE support is deferred.
[Compatibility matrix](docs/02_DESIGN.md#94-target-verification-and-open-design-work)

## Documentation

- [CLI reference](docs/03_CLI_REFERENCE.md) for commands, sync options, and recovery.
- [Product requirements](docs/01_PRD.md) for supported workflows.
- [Technical design](docs/02_DESIGN.md) for configuration and deployment behavior.
