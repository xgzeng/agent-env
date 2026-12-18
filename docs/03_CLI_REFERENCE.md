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
| `--force` | Approve project initialization and other guarded changes, such as replacing an edited managed skill or discarding edits to a managed MCP entry. Hard blockers still stop the command. |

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
re-keys `[presets.<name>]` in `presets.toml`. These edits leave project snapshots unchanged.

The empty `.agent-env.lock` coordinates writers. Local deployment records live
in `.agent-env.state.toml`. The managed ignore block covers these files,
`.agent-env.state.toml.tmp.*`, `.agents/skills/.agent-env-*` and native
`.agent-env-mcp-stage.*` files. Reserve these staging names for agent-env.

Before creating `.agent-env.toml`, the CLI shows its path and asks for
confirmation. This applies to `init` and any first edit that creates the file.
Enter `y` or `yes` to proceed. The default is no. Declining leaves the project
untouched and returns a nonzero exit status. Existing manifests skip this prompt.

Running `agent-env` without a subcommand checks for the manifest before
opening the TUI. If missing, enter `y` or `yes` and press Enter to initialize
and open the project. Any other answer returns to the shell without changes.
Read-only subcommands such as `status` and `list` never ask to initialize.

For CLI subcommands, the prompt requires both standard input and standard error to be terminals
and appears only when creation is the sole approval needed. Otherwise the CLI
reports the required approvals and exits unsuccessfully unless you pass
`--force`. For scripts, run `agent-env init --force` separately so later
edits still stop for review if they could discard local changes.

Every project edit reconciles skills and native MCP entries immediately.
The planner repairs safe drift throughout the project. For item and preset
commands it warns and skips unrelated item conflicts and changes needing
confirmation, even with `--force`. A Git ignore edit alone defers all such
items. Unsafe paths, malformed target files and missing required registry
data still block the operation. If the work changes during locked replay,
review the refreshed plan and retry.

MCP changes are applied to the latest native configuration read by the writer.
Unrelated settings are preserved. If a JSON key appears more than once in an
object, rewriting the file keeps only its last value. Avoid editing the same
file during deployment.
The project lock coordinates agent-env commands, and an external editor can
lose changes made during the write.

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
agent-env list [--enabled] [--drifted] [--preset <NAME>] [--tag <TAG>]
```

Plain `list` shows skills, unified presets, MCP servers, and MCP deployment
status.

Any skill filter narrows the output to skills. Multiple filters require every
condition to match.

| Skill filter | Matches |
| --- | --- |
| `--enabled` | Skills selected for the project, including those enabled through a preset. |
| `--drifted` | Skills with stale or outdated copies, local edits, unmanaged conflicts, missing library entries, or repairs pending. |
| `--preset <NAME>` | Saved skill members of an enabled preset, or current registry members for an unselected preset. |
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
the direct selection and records an exclusion if a saved preset covers the item. A blocker on a requested
item prevents saving the batch. Removing edited copies or overwriting edited
managed connections requires `--force`.

### preset

```text
agent-env preset list
agent-env preset enable <PRESET>...
agent-env preset disable <PRESET>...
```

`preset list` shows active counts, marks registry changes as `[New]` and
`[Removed]`, and lists saved members when a preset is missing.

`preset enable` saves the current skill and MCP member names under
`[presets.<name>]` in `.agent-env.toml`. The table itself enables the preset.
Run the command again to accept membership changes. The TUI offers `r` on
the preset and the desktop project offers **Update preset**.

`preset disable` removes the saved table, even for a missing preset. Direct
selections, exclusions and other presets remain intact. Both commands
reconcile the project immediately. A missing preset continues to supply
its saved members and allows unrelated cleanup.

### sync

```text
agent-env sync [--update] [--dry-run]
```

Reconciles both skills (copies, symlinks, and skill deployment records) and MCP
(agent-native MCP entries and ownership records). Both domains must pass
preflight before project changes begin. Projects with no saved preset MCP members or direct MCP
selections, no managed MCP entries, and no pending MCP recovery skip MCP
reconciliation cleanly.

Full sync reviews every item. Missing selected definitions retain existing
deployments on eligible targets with a warning. `--update` also refreshes
outdated or modified skill copies. Replacing local edits requires approval. Both sync modes use current MCP
definitions and keep the project’s saved preset membership.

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
```

`agents list` shows every supported agent, its project selection and its
target directory. You can enable or disable `codex`, `claude_code` and
`antigravity` even if they are absent from this machine. Unknown keys
block the entire command.

`agents enable` adds `<agent> = true` under `[agents]`. `agents disable`
removes the key. An existing manifest with no enabled entries targets no
agents. Installation determines only the initial defaults. Uninstalling
an agent leaves its project links and configuration in place.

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
  resolved project's `.agent-env.toml`. A missing manifest causes a nonzero exit
  and an error showing the expected path. Run `agent-env init` in that directory
  to initialize the project. An existing manifest with no enabled servers
  produces an informational message and exits successfully with a valid registry.
- With `--all`, checks every server defined in the per-user MCP registry.
- With `<ID>...`, checks the specified registry server IDs.

Both `--all` and explicit IDs work without a project manifest.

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
agent-env init [--force]
```

Create a minimal `.agent-env.toml` if the project does not already have
one. For a new project, agent-env detects supported agent executables on
the process and login-shell `PATH`. It enables those agents and managed
`.gitignore` updates, with no skills, presets or MCP servers selected.
The same agent defaults apply when the first selection creates the manifest.
Installing an agent later leaves the selection unchanged. Enable it explicitly
with `agent-env agents enable claude_code`. Repeating `init` preserves the saved list.

## Exit status

Successful commands return zero. Invalid arguments, failed preflight checks,
unapproved confirmation guards, and execution failures return nonzero.
`status` and `list` can report MCP blockers in their output. Use
`sync --dry-run` when the shell must detect whether sync can proceed.
