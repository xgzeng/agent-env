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
`$HOME/.skills-manager` (`check` and `relinquish` are exceptions and do not
invoke Skills Manager; `check` reads only the per-user registry and, when
checking project selections, `.agent-env.toml`). Skills come from Skills
Manager (`skills-manager-cli --json skills list` only; Skills Manager presets
are ignored). Unified presets (each containing `skills` and/or `mcps`) and MCP
servers come from the per-user registry.

The per-user registry directory is
`$XDG_CONFIG_HOME/agent-env/` when `XDG_CONFIG_HOME` is absolute,
or `$HOME/.config/agent-env/` otherwise (with sibling advisory lockfile
`registry.lock`). Inside it:

- `mcps/<name>.toml` stores one flat versioned TOML file per MCP server, where
  the filename stem `<name>` (`[A-Za-z0-9_-]+`, unique case-insensitively) IS
  the server name and native MCP entry key. Top-level fields define the default
  MCP configuration (`version = 1`, optional `description`, `transport`, and
  stdio/HTTP fields).
- `presets.toml` stores unified presets keyed directly by unique trimmed name
  (`[presets.<name>]`) with optional `description`, `skills`, and `mcps`.

Renaming a server in the desktop app renames `mcps/<old>.toml` to
`mcps/<new>.toml` and updates referencing presets atomically; renaming a preset
re-keys `[presets.<name>]` in `presets.toml`.

The empty `.agent-env.lock` coordinates writers. Local deployment records live
in `.agent-env.state.toml`. The managed ignore block covers these files,
`.agent-env.state.toml.tmp.*`, `.agents/skills/.agent-env-*` and native
`.agent-env-mcp-stage.*` files. Reserve these staging names for agent-env.

Every project edit reconciles skills and native MCP entries immediately.
The planner repairs safe drift throughout the project. For item and preset
commands it warns and skips unrelated item conflicts and changes needing
confirmation, even with `--force`. A Git ignore edit alone defers all such
items. Unsafe paths, malformed target files and missing required registry
data still block the operation. If the work changes during locked replay,
review the refreshed plan and retry.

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
agent-env list [--enabled] [--global] [--drifted] [--preset <NAME>] [--tag <TAG>]
```

Plain `list` shows skills, unified presets, MCP servers, and MCP deployment
status.

Any skill filter narrows the output to skills. Multiple filters require every
condition to match.

| Skill filter | Matches |
| --- | --- |
| `--enabled` | Skills selected for the project, including those enabled through a preset. |
| `--global` | Skills with a global deployment in Skills Manager. |
| `--drifted` | Skills with stale or outdated copies, local edits, unmanaged conflicts, missing library entries, or repairs pending. |
| `--preset <NAME>` | Skills in the named `agent-env` preset from `presets.toml`. |
| `--tag <TAG>` | Skills with the specified Skills Manager tag. |

### enable and disable

```text
agent-env enable <NAME_OR_ID>...
agent-env disable <NAME_OR_ID>...
```

Each argument matches across both skills and MCP servers. A name that matches a
skill and an MCP server selects both, and a single invocation can mix skill
names and server names/IDs. An unknown name in an enable request blocks the
batch. `disable` can also match a project selection whose definition has been
removed.

For either kind of item, enabling clears an exclusion and adds a direct
selection only when no enabled preset supplies the item. Disabling removes
the direct selection and records an exclusion if a preset covers the item
or an unresolved preset could retain its deployment. A blocker on a requested
item prevents saving the batch. Removing edited copies or overwriting edited
managed connections requires `--force`.

### preset

```text
agent-env preset list
agent-env preset enable <PRESET>...
agent-env preset disable <PRESET>...
```

`preset list` shows all unified presets from `presets.toml` and their project
skill and MCP member counts. `preset enable` and `preset disable` match presets
in `presets.toml` by exact name.

Both commands reconcile skills and MCP servers immediately. Disabling a
preset preserves direct selections and explicit overrides. A missing enabled
preset pauses passive removals. Disabling the last missing preset allows
cleanup of orphaned deployments, subject to the usual review.

### sync

```text
agent-env sync [--update] [--dry-run]
```

Reconciles both skills (copies, symlinks, and skill deployment records) and MCP
(agent-native MCP entries and ownership records). Both domains must pass
preflight before project changes begin. Projects with no active presets/MCP
selections, no managed MCP entries, and no pending MCP recovery skip MCP
reconciliation cleanly.

Full sync reviews every item. Missing selected definitions retain existing
deployments on eligible targets with a warning. `--update` also refreshes
outdated or modified skill copies. Replacing local edits requires approval. Every
`sync` uses the current `mcps/<name>.toml` and `presets.toml` definitions for
MCP servers and preset membership.

`--dry-run` reports planned actions, warnings, and blockers. It performs zero
project writes and takes no project lock. A hard blocker makes the preview
and apply exit unsuccessfully. A confirmation guard also makes either form
exit unsuccessfully unless `--force` is supplied. After an interrupted apply,
run `agent-env sync` again to continue recovery. Approvals expire on interruption.
Review any remaining destructive changes before supplying `--force` again.

### agents

```text
agent-env agents list
agent-env agents enable <AGENT>...
agent-env agents disable <AGENT>...
agent-env agents reset
```

`agents list` shows project targeting, directory mappings, and shared-directory
notes. Use the listed keys with `agents enable` to add `<agent> = true` under
`[agents]` or `agents disable` to remove the key. An existing manifest with
no enabled agent entries targets no agents. `agents reset` replaces the list
with all currently installed agents, including newly installed ones.
Eligible agents are installed locally and have a non-canonical skills directory or a
known MCP target. For Antigravity CLI, an executable `agy` in an absolute
directory listed in `PATH` also counts as an installation.

Agent changes immediately reconcile managed skill symlinks and native MCP
entries across the project. A shared skills directory keeps its links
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

In the interactive TUI (`agent-env`), enabled MCP servers are also checked
automatically in the background when opening or updating a project; press `c`
to recheck the selected MCP server (or all enabled MCP servers) on demand.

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
one. The initial manifest enables all currently installed agents and managed
`.gitignore` updates, with no skills, presets or MCP servers selected.
The same agent defaults apply when the first selection creates the manifest.
Agents installed later stay disabled until explicitly enabled, for example
with `agent-env agents enable claude_code`. Repeating `init` preserves the saved list.

## Exit status

Successful commands return zero. Invalid arguments, failed preflight checks,
unapproved confirmation guards, and execution failures return nonzero.
`status` and `list` can report MCP blockers in their output. Use
`sync --dry-run` when the shell must detect whether sync can proceed.
