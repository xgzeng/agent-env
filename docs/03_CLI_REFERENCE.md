# agent-env CLI Reference

`agent-env` manages a project's skills, MCP servers, presets, and agent
targets. Run it without a subcommand to open the interactive TUI.

## Usage

```text
agent-env [GLOBAL OPTIONS] [COMMAND] [COMMAND OPTIONS] [ARGUMENTS]
```

Commands use the current working directory as the project root. Pass
`-p <PATH>` or `--project <PATH>` to select another directory, including from a
repository subdirectory. Relative paths are resolved from the working directory.

### Global options

| Option | Effect |
| --- | --- |
| `-p <PATH>`, `--project <PATH>` | Select an existing project directory. |
| `--skills-manager-cli <PATH>` | Override the Skills Manager executable. The lookup order is this option, `SKILLS_MANAGER_CLI`, then `$HOME/.skills-manager/bin/skills-manager-cli`. |
| `--force` | Approve changes that require confirmation, such as replacing an edited managed skill or discarding edits to a managed MCP entry. Hard blockers still stop the command. |

Use `agent-env --help` for the command list, `agent-env help <command>` or
`agent-env <command> --help` for command options, and `agent-env -V` or `agent-env --version` for
the binary version. `-h` is shorthand for `--help`.

Project commands require an initialized Skills Manager installation under
`$HOME/.skills-manager` (`check` is an exception and reads only the MCP
registry and, when checking project selections, `.agent-env.toml`). Skills and
skill presets use exact catalog names. MCP servers and presets use registry IDs.
Shared commands accept `--skill` or `--mcp` to select one catalog. Use at most
one scope flag per command.

The registry path is
`$XDG_CONFIG_HOME/agent-env/mcp.toml` when `XDG_CONFIG_HOME` is absolute,
or `$HOME/.config/agent-env/mcp.toml` otherwise. See the registry format
and example in the [README](../README.md#configure-the-per-user-mcp-registry-optional).
The desktop MCP Library creates server and preset UUIDs at creation. Use
`list --mcp` to find the IDs associated with their names for CLI selection.
Renaming an entry in the desktop app preserves its ID.

The project stores local deployment records and recovery metadata as TOML in
`.agent-env.lock` at the project root. The same file holds the advisory
lock for mutations. Managed Git ignore rules cover this file and its temporary
recovery files.

## Commands

### status

```text
agent-env status
```

Show the resolved project root, Git status summary, managed ignore setting,
project skill and preset status, agent targets, and pending MCP actions or
blockers. Use `sync --dry-run` to preview the full reconciliation plan.

### list

```text
agent-env list --mcp
agent-env list [--skill] [--enabled] [--global] [--drifted] [--preset <NAME>] [--tag <TAG>]
```

Plain `list` shows skills, skill presets, MCP servers, MCP presets, and MCP
deployment status. `--skill` shows skills and skill presets. `--mcp` shows MCP
entries, pending actions and blockers, and
verification status for each known target.

Any skill filter narrows the output to skills. Multiple filters require every
condition to match. `--mcp` is incompatible with the skill filters.

| Skill filter | Matches |
| --- | --- |
| `--enabled` | Skills selected for the project, including those enabled through a preset. |
| `--global` | Skills with a global deployment in Skills Manager. |
| `--drifted` | Skills with stale or outdated copies, local edits, unmanaged conflicts, missing library entries, or repairs pending. |
| `--preset <NAME>` | Skills in the named Skills Manager preset. |
| `--tag <TAG>` | Skills with the specified Skills Manager tag. |

### enable and disable

```text
agent-env enable [--skill | --mcp] <NAME_OR_ID>...
agent-env disable [--skill | --mcp] <NAME_OR_ID>...
```

Each argument matches across both catalogs by default. A name that matches a
skill and an MCP server selects both, and a single invocation can mix skill
names and server IDs. An unknown name in an enable request blocks the batch.
`disable` can also match a project selection whose definition has been removed.

Skills deploy immediately. Enabling clears a skill's disable override and adds
a direct selection when an active preset does not already include it.
Disabling records an override when needed to keep a preset member disabled.
Removing edited managed copies requires `--force`.

MCP changes are staged in `.agent-env.toml`. Enabling adds a direct
selection and clears its disable override. Disabling removes the direct
selection and records an exclusion that also applies to preset members. Run
`sync` or `sync --mcp` to apply the staged selections to native files. A
preflight blocker prevents both kinds of selection from being saved.
The interactive TUI and desktop app apply selections immediately. The TUI
also offers Repair for individual items with `r`.

Use `--skill` to work independently of the MCP registry or `--mcp` to work
independently of the skill catalog and deployment state.

### preset

```text
agent-env preset list [--skill | --mcp]
agent-env preset enable [--skill | --mcp] <PRESET>...
agent-env preset disable [--skill | --mcp] <PRESET>...
```

`preset list` shows both kinds of presets and their project member counts.
`preset enable` and `preset disable` act on every exact match for each skill
preset name or MCP preset ID. Use a scope flag to select one kind of preset.

Skill presets reconcile affected skills immediately. Per-skill disable overrides
take precedence over preset membership. MCP preset selections are staged for
the next sync that includes MCP. Disabling an MCP preset preserves direct
server selections and per-server overrides.

### sync

```text
agent-env sync [--update] [--dry-run]
agent-env sync --skill [--update] [--dry-run]
agent-env sync --mcp [--dry-run]
```

| Scope | Reconciles |
| --- | --- |
| Default | Skills and MCP. Both scopes must pass preflight before project changes begin. |
| `--skill` | Skill copies, symlinks, and skill deployment records. Skips the MCP registry and deployment state. |
| `--mcp` | Agent-native MCP entries and ownership records. Skips skill deployment state. |

`--update` refreshes eligible outdated skill copies from Skills Manager. Every
sync that includes MCP uses the current registry definitions. `--mcp` conflicts
with `--skill` and `--update`.

`--dry-run` reports planned actions, warnings, and blockers. It performs zero
project writes and takes no project lock. A hard blocker makes the preview
and apply exit unsuccessfully. A confirmation guard also makes either form
exit unsuccessfully unless `--force` is supplied. After an interrupted apply,
run sync again with the affected scope to continue recovery.

### agents

```text
agent-env agents list
agent-env agents enable <AGENT>...
agent-env agents disable <AGENT>...
agent-env agents reset
```

`agents list` shows project targeting, directory mappings, and shared-directory
notes. Use the listed agent keys with `enable` and `disable`. The commands
remove or add those keys in `[agents]` (`<agent> = false`) for this project. `reset` clears
all project exclusions. Eligible agents are installed locally, enabled
globally in Skills Manager, and have a non-canonical skills directory or a
known MCP target. For Antigravity CLI, an executable `agy` in an absolute
directory listed in `PATH` also counts as an installation.

Agent changes reconcile managed skill symlinks immediately and take effect for
MCP on the next MCP-inclusive sync. A shared skills directory keeps its links
while another active agent uses it. Canonical copies in `.agents/skills/` stay
available when a supported MCP agent using that directory is excluded.

On macOS, native MCP deployment, removal, and recovery are enabled for Codex
and Claude Code. Linux also supports Antigravity CLI. Unsupported mappings
block Sync before it writes the manifest, ownership ledger, or native config.
[Client compatibility](02_DESIGN.md#94-target-verification-and-open-design-work)

### check

```text
agent-env check [--timeout <SECONDS>]
agent-env check --all [--timeout <SECONDS>]
agent-env check <ID>... [--timeout <SECONDS>]
```

Run a live MCP client handshake (`initialize` and `tools/list` when advertised)
against configured MCP servers using the official `rmcp` client SDK:

- With no arguments, checks every MCP server effectively enabled in the
  resolved project's `.agent-env.toml`.
- With `--all`, checks every server defined in the per-user MCP registry.
- With `<ID>...`, checks the specified registry server IDs.

`--timeout <SECONDS>` sets the per-server timeout (default `10`). Multiple
servers are probed concurrently and reported in order with server info, tool
count, and latency. Mapped environment variables are resolved in memory for the
handshake and never printed or written to disk. Exits nonzero if any checked
server fails or is missing from the registry.

### relinquish

```text
agent-env relinquish <AGENT> <ID> [--force]
```

Use this command for a specific MCP recovery conflict. Supply the target
agent key (`codex`, `claude_code`, or `antigravity`) and the server ID.
First run the command to review the conflict. Repeat with `--force` to clear
the ownership and recovery records for that pair while preserving the native
entry. The command verifies that the record and entry are still current before
committing the change.

### gitignore

```text
agent-env gitignore [--remove]
```

Refresh the managed `.gitignore` block for managed skills, symlinks, and private
deployment files. `--remove` strips the block. When the project has a manifest,
`gitignore` sets `gitignore = true` and `gitignore --remove` sets it to `false`.
Entries outside the managed block and Git's tracked files are preserved.

### init

```text
agent-env init
```

Create a minimal `.agent-env.toml` if the project does not already have
one. The initial manifest has no selections or agent exclusions and enables
managed `.gitignore` updates.

## Exit status

Successful commands return zero. Invalid arguments, failed preflight checks,
unapproved confirmation guards, and execution failures return nonzero.
`status` and `list` can report MCP blockers in their output. Use
`sync --dry-run` when the shell must detect whether sync can proceed.
