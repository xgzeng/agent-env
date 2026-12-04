# Skills Companion CLI Reference

`skills-companion` manages a project's skills, MCP servers, presets, and agent
targets. The examples use `skc` as a shell alias or symlink for
`skills-companion`. Run it without a subcommand to open the interactive TUI.

## Usage

```text
skc [GLOBAL OPTIONS] [COMMAND] [COMMAND OPTIONS] [ARGUMENTS]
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

Use `skc --help` for the command list, `skc help <command>` or
`skc <command> --help` for command options, and `skc -V` or `skc --version` for
the binary version. `-h` is shorthand for `--help`.

Project commands require an initialized Skills Manager installation under
`$HOME/.skills-manager`. Skills and skill presets use exact catalog names. MCP
servers and presets use registry IDs. Shared commands accept `--skill` or
`--mcp` to select one catalog. Use at most one scope flag per command.

The registry path is
`$XDG_CONFIG_HOME/skills-companion/mcp.toml` when `XDG_CONFIG_HOME` is absolute,
or `$HOME/.config/skills-companion/mcp.toml` otherwise. See the registry format
and example in the [README](../README.md#configure-the-per-user-mcp-registry-optional).

## Commands

### status

```text
skc status
```

Show the resolved project root, Git status summary, managed ignore setting,
project skill and preset status, agent targets, and pending MCP actions or
blockers. Use `sync --dry-run` to preview the full reconciliation plan.

### list

```text
skc list --mcp
skc list [--skill] [--enabled] [--global] [--drifted] [--preset <NAME>] [--tag <TAG>]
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
skc enable [--skill | --mcp] <NAME_OR_ID>...
skc disable [--skill | --mcp] <NAME_OR_ID>...
```

Each argument matches across both catalogs by default. A name that matches a
skill and an MCP server selects both, and a single invocation can mix skill
names and server IDs. An unknown name in an enable request blocks the batch.
`disable` can also match a project selection whose definition has been removed.

Skills deploy immediately. Enabling clears a skill's disable override and adds
a direct selection when an active preset does not already include it.
Disabling records an override when needed to keep a preset member disabled.
Removing edited managed copies requires `--force`.

MCP changes are staged in `.skills-companion.toml`. Enabling adds a direct
selection and clears its disable override. Disabling removes the direct
selection and records an exclusion that also applies to preset members. Run
`sync` or `sync --mcp` to apply the staged selections to native files. A
preflight blocker prevents both kinds of selection from being saved.

Use `--skill` to work independently of the MCP registry or `--mcp` to work
independently of the skill catalog and deployment state.

### preset

```text
skc preset list [--skill | --mcp]
skc preset enable [--skill | --mcp] <PRESET>...
skc preset disable [--skill | --mcp] <PRESET>...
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
skc sync [--update] [--dry-run]
skc sync --skill [--update] [--dry-run]
skc sync --mcp [--dry-run]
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
skc agents list
skc agents enable <AGENT>...
skc agents disable <AGENT>...
skc agents reset
```

`agents list` shows project targeting, directory mappings, and shared-directory
notes. Use the listed agent keys with `enable` and `disable`. The commands
remove or add those keys in `[agents].disabled` for this project. `reset` clears
all project exclusions. Eligible agents are installed locally, enabled
globally in Skills Manager, and have a non-canonical skills directory or a
known MCP target. For Antigravity CLI, an executable `agy` in an absolute
directory listed in `PATH` also counts as an installation.

Agent changes reconcile managed skill symlinks immediately and take effect for
MCP on the next MCP-inclusive sync. A shared skills directory keeps its links
while another active agent uses it. Canonical copies in `.agents/skills/` stay
available when a supported MCP agent using that directory is excluded.

### relinquish

```text
skc relinquish <AGENT> <ID> [--force]
```

Use this command for a specific MCP recovery conflict. Supply the target
agent key (`codex`, `claude_code`, or `antigravity`) and the server ID.
First run the command to review the conflict. Repeat with `--force` to clear
the ownership and recovery records for that pair while preserving the native
entry. The command verifies that the record and entry are still current before
committing the change.

### gitignore

```text
skc gitignore [--remove]
```

Refresh the managed `.gitignore` block for managed skills, symlinks, and private
deployment files. `--remove` strips the block. When the project has a manifest,
`gitignore` sets `gitignore = true` and `gitignore --remove` sets it to `false`.
Entries outside the managed block and Git's tracked files are preserved.

### init

```text
skc init
```

Create a minimal `.skills-companion.toml` if the project does not already have
one. The initial manifest has no selections or agent exclusions and enables
managed `.gitignore` updates.

## Exit status

Successful commands return zero. Invalid arguments, failed preflight checks,
unapproved confirmation guards, and execution failures return nonzero.
`status` and `list` can report MCP blockers in their output. Use
`sync --dry-run` when the shell must detect whether sync can proceed.
