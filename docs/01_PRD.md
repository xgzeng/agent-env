# `skills-companion` — Product Requirements Document (PRD)

> **Status:** Finalized v0.1 baseline with accepted project MCP requirements in §10\
> **Companion Documents:** [02_DESIGN.md](02_DESIGN.md) (Technical Design & Specification) · [v0.1_implementation_plan.md](plans/archive/v0.1_implementation_plan.md) (Archived Implementation Plan)\
> **Project:** `skills-companion` (recommended symlink alias: `skc`)  
> **Stack:** Rust + `ratatui`  
> **Platforms:** macOS & Linux (Unix symlinks in v0.1; Windows deferred)

---

## 1. Overview & Motivation

`skills-companion` is a fast, keyboard-driven Terminal UI (TUI) and companion CLI for managing **project-level AI coding agent skills** inside a repository. It is a **strict companion** to [Skills Manager](https://skillsmanager.dev/) (`xingkongliang/skills-manager`).

### Why It Exists

Skills Manager provides an excellent desktop app and central library (`~/.skills-manager/`) for installing, organizing, tagging, presetting, and globally deploying skills across 50+ AI coding agents. However, many developers prefer **not** to enable skills globally — keeping global agent directories lean avoids context bloat, prevents unrelated skills from triggering in the wrong codebase, and keeps each repository's active skill set explicit and isolated.

For developers who treat Skills Manager as their central library and curate skills per repository, day-to-day terminal work needs a lightweight, terminal-native workflow to:

1. See which skills and presets exist in the central library, which are deployed globally, and which are active in the current project.
2. Enable or disable presets and individual skills for the current project across enabled coding agents — without leaving the terminal or duplicating skill files across every agent folder.
3. Maintain a clean, single-copy project layout: **canonical copies in `.agents/skills/`** and **relative symlinks** in each non-canonical agent directory (e.g., `.codex/skills/`, `.claude/skills/`).
4. Detect drift between project copies and the central library, inspect Git tracking status, and optionally maintain a managed `.gitignore` block.
5. Run quick one-shot manual CLI commands (`status`, `list`, `enable`, `disable`, `sync`, `preset`, `agents`, `gitignore`) without launching the full TUI.

---

## 2. Scope & Non-Goals

### In Scope (v0.1)
- **Declarative project manifest (`.skills-companion.toml`)**: stores enabled presets (`[presets] enabled`), per-skill overrides (`[skills] enabled` / `[skills] disabled`), project-level agent symlink exclusions (`[agents] disabled`), and `.gitignore` auto-sync (`gitignore = true` by default).
- **Read-only visibility** into Skills Manager's central skill library, agent registry, presets, tags, and global deployments.
- **Single-copy project deployment**: copies enabled skills from the central library into `.agents/skills/<skill>` and creates relative symlinks in active non-canonical agent directories.
- **Project-level agent configuration (disable-only subset)**: canonical `.agents/skills/` copies are always deployed for enabled skills; users can disable symlinking per project for any subset of non-canonical agents that are already installed and enabled in Skills Manager.
- **Interactive TUI (`ratatui`)**: inline agent toggles in the main view, unified presets & skills list with fuzzy search and filters, `SKILL.md` preview pane, drift badges, and Git-awareness indicators.
- **Managed `.gitignore` support**: populates and maintains a marker-fenced `.gitignore` block for managed files while preserving user-authored rules, unmanaged local skills, and `.skills-companion.toml`.
- **Manual CLI subcommands**: concise human-readable commands for everyday terminal usage, including a sync preview.

### Explicit Non-Goals (v0.1)
- **Never mutating Skills Manager's central state**: `skills-companion` never writes to `~/.skills-manager/` skill files or settings, nor to any global agent directory (`~/.codex/skills`, `~/.claude/skills`, etc.).
- **No scripting or automation interface**: machine-readable output (`--json`), CI automation contracts, and custom exit-code tables are out of scope for v0.1.
- **No skill installation or marketplace browsing**: installing skills from Git, `skills.sh`, or `.zip` remains Skills Manager's responsibility.
- **No per-skill × per-agent matrix**: enabled project skills apply uniformly across all active project agents.
- **No `skills-disabled` staging directory**: disabling a skill removes its managed symlinks and deletes `.agents/skills/<skill>` (guarded against data loss).
- **No Windows support in v0.1**: Unix symlinks on macOS and Linux only.

---

## 3. Companion Relationship with Skills Manager

- **Prerequisite**: Requires an initialized local Skills Manager installation (`skills-manager-cli >= 1.44.0` under `~/.skills-manager/`, overridable via `--skills-manager-cli` or `SKILLS_MANAGER_CLI`).
- **Fail-fast when uninitialized**: If Skills Manager is missing or has not been initialized yet, `skills-companion` exits immediately without creating any files or directories under `~/.skills-manager/`, displaying an actionable message referencing `skillsmanager.dev`.
- **Single source of catalog truth**: Central library paths (including custom `repo set-path` locations), agent directory mappings, global deployments, and preset definitions are read live from Skills Manager rather than duplicated.

*(See [02_DESIGN.md §2](file:///Users/zengxg/projects/skills-companion/docs/02_DESIGN.md) for the subprocess integration contract and pre-flight specification.)*

---

## 4. User Mental Model & Team Workflows

### 4.1 Project Directory Layout
Within `<project-root>`:
1. **Canonical skill copy (`.agents/skills/<skill-name>/`)**:
   - Always populated for every effectively enabled project skill.
   - Agents that read `.agents/skills/` directly (e.g., Antigravity, Cline, Warp, GitLab Duo, as well as tools like Codex that scan `.agents/skills/` natively) discover skills here with zero symlinks.
2. **Relative agent symlinks (`<agent-skills-dir>/<skill-name>`)**:
   - Created for active Skills Manager agents whose project directory differs from `.agents/skills` (e.g., `.claude/skills/<name>` → `../../.agents/skills/<name>`, `.codex/skills/<name>` → `../../.agents/skills/<name>`).
   - Relative targets keep repositories portable across machines, worktrees, and containers.
3. **Symlink-scoped agent toggles & shared directories**:
   - Project agent toggles control **only** whether `skills-companion` creates symlinks in that agent's directory. The UI and CLI transparently note when an agent can still see skills via canonical `.agents/skills/` or via a directory shared with another active agent (e.g., `TRAE IDE` and `TRAE CN` sharing `.trae/skills`, which stays linked while either agent remains active).

### 4.2 Supported Team Git Workflows
- **Manifest-Only Workflow (Default)**: With `gitignore = true` by default, `skills-companion` automatically creates and keeps the managed `.gitignore` block synced when skill, preset, and agent changes are applied. Commit both `.skills-companion.toml` and `.gitignore`; teammates pull and run `skc sync` (or queue sync with `S` and save with `s` in the TUI) to hydrate skills from their local Skills Manager library.
- **Vendored Workflow**: Opt out of managed ignoring via `skc gitignore --remove` (which strips the managed block and sets `gitignore = false`), then commit `.skills-companion.toml` together with `.agents/skills/` and relative symlinks. On a fresh clone, `skc sync` recognizes matching vendored copies and adopts them cleanly without conflict prompts.

---

## 5. Project Configuration (`.skills-companion.toml`)

### 5.1 Project Root Resolution

The current working directory is the project root by default. Use
`--project <PATH>` to select another existing directory. Relative paths are
resolved from the current working directory.

### 5.2 Manifest Format & Override Precedence
`.skills-companion.toml` is created lazily on the first change (or `skc init`). When absent, zero project skills/presets are enabled and all Skills Manager-enabled non-canonical agents are active.

```toml
# Project-level presets, skill overrides & agent exclusions for skills-companion.
# Canonical copies (.agents/skills/) are always deployed for effectively enabled skills.
version = 1
# Automatically keep the managed .gitignore block synced on changes (default: true).
gitignore = true

[presets]
enabled = ["Rust"]

[skills]
# Explicitly enabled skills (in addition to enabled presets)
enabled = ["idea-wizard"]
# Explicitly disabled skills (overrides any enabled preset containing them)
disabled = ["rust-review"]

[agents]
# Non-canonical agents enabled in Skills Manager to exclude from symlinking here.
disabled = ["codex"]
```

### 5.3 User-Facing Toggle Rules
- **Presets + single-skill overrides**: Enabling a preset enables all of its member skills except those listed in `[skills] disabled`. Single-skill enable/disable always overrides preset membership:
  - Enabling a skill already active through an enabled preset does **not** redundantly pin it in `[skills] enabled` (so disabling the preset later still removes the skill).
  - Enabling a skill that is currently inactive guarantees it becomes enabled (clearing any stale `[skills] disabled` override and adding it to `[skills] enabled` if no enabled preset covers it).
  - Disabling a member of an enabled preset records an override in `[skills] disabled`.
- **Disable-only agent subset**: `[agents] disabled` applies only to non-canonical agents already installed and enabled in Skills Manager. Enabling brand-new agents happens in Skills Manager first; `skc agents reset` (or `R` in TUI) restores all Skills Manager-enabled agents for the project.
- **Graceful handling of missing catalog items**: Presets or skills listed in `.skills-companion.toml` that are not installed locally are surfaced as **`Missing Preset`** or **`Missing from Library`** without crashing or erasing them from `.skills-companion.toml`. Unknown or globally-disabled entries in `[agents] disabled` are ignored gracefully.

---

## 6. Skill States, Safety Guarantees & Git Integration

### 6.1 User-Visible Skill Statuses

| Status | User-Facing Meaning |
|---|---|
| `Enabled (In Sync)` | Enabled in this project; `.agents/skills/<name>` matches the central library and all active agent symlinks are healthy. |
| `Enabled (Outdated)` | Clean locally, but the central library has a newer version (update on demand via `skc sync --update` or `u` in TUI). |
| `Enabled (Modified)` | Locally edited inside `.agents/skills/<name>` since deployment; protected against accidental overwrite or deletion. |
| `Enabled (NeedRepair)` | Enabled in `.skills-companion.toml`, but files, ledger metadata, or symlinks need hydration/repair (`skc sync` or `S` fixes cleanly). |
| `Conflict (Unmanaged)` | Enabled in `.skills-companion.toml`, but a differing pre-existing `.agents/skills/<name>` folder already exists locally; requires confirmation before overwriting. |
| `Stale` | Previously deployed by `skills-companion` and no longer enabled; cleaned up on `skc sync` (subject to safety guards). |
| `Disabled (Override)` | Member of an enabled preset, but explicitly turned off for this project via `[skills] disabled`. |
| `Missing from Library` | Listed in `[skills] enabled`, but not installed in local Skills Manager yet. |
| `Library Only` | Available in Skills Manager's central library; neither enabled in this project nor deployed globally. |
| `Global Only` | Deployed globally in Skills Manager (shown read-only with global agent badges so users can avoid redundant copies unless wanted). |
| `Enabled + Global` | Enabled in this project and also deployed globally (badged to note project/global coexistence). |
| `Unmanaged` | Project-local skill in `.agents/skills/<name>/` not managed by `skills-companion` — shown read-only and never linked, modified, or deleted. |

### 6.2 Core User Safety Guarantees
1. **All-or-nothing preflight**: Multi-skill and preset commands validate every affected skill and path up front. Cancelling a prompt or hitting a blocker makes zero changes to `.skills-companion.toml` or disk.
2. **Unconditional hard refusals (never bypassed by `--force`)**:
   - Requesting to enable a skill or preset that does not exist in local Skills Manager.
   - Any symlinked parent or path that resolves outside `<project-root>` or into `~/.skills-manager` / global agent directories.
   - Concurrent changes by another `skills-companion` process.
3. **Confirmable destructive-action guards (require TUI confirmation or CLI `--force`)**:
   - **Edit-loss guard**: Deleting or overwriting a deployed skill with unsaved local edits (`Enabled (Modified)`).
   - **Unmanaged conflict guard**: Replacing a pre-existing unmanaged file, directory, or foreign symlink.
   - **Embedded Git guard**: Deleting or overwriting `.agents/skills/<name>` if someone initialized a `.git` repository/worktree inside it (even if skill files themselves are unchanged).
   - If a file changes on disk while a TUI confirmation dialog is open, `skills-companion` catches the new edit before committing and re-prompts with the updated warning list.
4. **Missing-preset safeguard**: If an enabled preset is missing locally (`Missing Preset`), passive `skc sync` preserves previously deployed skills and `[skills] disabled` overrides rather than mistaking them for stale removals — while an explicit `skc disable <skill>` still records the exclusion and removes that skill.

*(See [02_DESIGN.md §4–§5](file:///Users/zengxg/projects/skills-companion/docs/02_DESIGN.md) for the exact transaction, locking, and crash-recovery specifications.)*

### 6.3 Git-Awareness Badge & Managed `.gitignore`
- **Git-awareness indicator**: In Git repositories, the TUI header and `skc status` report whether managed skills are **`Ignored`**, **`Tracked`**, or **`Untracked / Mixed ⚠`** (helping prevent accidental commits).
- **Managed fenced `.gitignore` block**:
  - Enabled by default (`gitignore = true` in `.skills-companion.toml`) and kept synced automatically on every skill, preset, or agent mutation (as well as whenever a managed block is already present in `.gitignore`).
  - Refreshable on demand via `skc gitignore` / `i` in TUI (which also sets `gitignore = true` if `.skills-companion.toml` exists), and removable via `skc gitignore --remove` (which strips the block and sets `gitignore = false`).
  - Maintains only lines inside `# >>> skills-companion managed (do not edit) >>>` ... `# <<< skills-companion managed <<<`, listing per-skill managed copies, managed symlinks, preserved deployments, and `.agents/.skills-companion-*` local metadata files.
  - Never uses a blanket `.agents/skills/` ignore (keeping `Unmanaged` local skills trackable), never ignores `.skills-companion.toml`, never leaves lock/state metadata untracked after disabling the last skill, and never runs `git rm --cached` automatically (emitting a notice if paths are already tracked).

---

## 7. Functional Requirements — TUI (`ratatui`)

Running `skills-companion` (or `skc`) with no subcommand opens the interactive TUI.

### 7.1 Layout
1. **Top Header & Inline Agents Bar**:
   - Project name & shortened path, Git-awareness badge (`git: ignored`, `git: tracked`, `git: untracked ⚠`), and summary counters (`X enabled · Y drifted · Z global`).
   - **Interactive Inline Agents Strip** directly in the main view (no separate modal/drawer):
     - Displays a read-only `.agents/skills (canonical)` badge plus interactive symlink toggles for each installed & enabled **non-canonical agent** in Skills Manager (e.g., `[x] Codex (.codex/skills)  [ ] Claude Code (.claude/skills)`).
     - Transparently notes symlink-only semantics when an agent also reads `.agents/skills/` natively or shares a target directory with another active agent.
2. **Main Single-Pane View** (List by default; full-pane Preview on `Enter`, `Esc` to return):
   - **List View (Default) — Unified Presets & Skills Table + Filters**:
     - Fuzzy search bar (`/`) matching preset/skill `name`, `description`, `tags`, and preset membership.
     - Displays **Presets** with their member skills nested beneath them (`  |- <skill>`), followed by a virtual **`Other`** group containing any matching **Skills** not covered by a preset (also nested as `  |- <skill>`), in a single navigable table (`Name`, `On`, `Status`, `Global`, `Description`).
     - Filter controls:
       - Status filter (`Tab`): `All` | `Project Enabled` | `Drifted / NeedRepair` | `Global` | `Available`
       - Preset / Tag filter (`f`): filter by specific preset or tag.
     - **`On` column**: single-character enabled indicator (`●` enabled, `◐` partially enabled preset, `○` disabled).
     - **Preset rows**: preset name (magenta, or red when `Missing`), enabled indicator (`●` / `◐` / `○`), blank `Status` (or `Missing` if unresolved), and description.
     - **Virtual `Other` group row**: shown only when at least one matching skill is not covered by any preset; styled in a distinct color from presets (cyan), has no toggle indicator, and is **not selectable** (automatically skipped by list cursor navigation).
     - **Skill rows**: skill name (prefixed with `  |- ` under its preset or the virtual `Other` group), enabled indicator (`●` / `○`), status/drift info (`In Sync`, `Outdated`, `Modified`, `NeedRepair`, `Conflict`, `Override`, etc.), global indicator, and description.
   - **Preview View (`Enter` to open, `Esc` to return to List) — Contextual Preview & Metadata**:
     - **Skill selected**: parsed `SKILL.md` frontmatter, provenance, source (`local` / `skillssh` / `git`), central & project paths, per-agent symlink health, global deployments, tags/presets, and scrollable `SKILL.md` body.
     - **Preset selected**: preset description, enabled state, and member list with each skill's effective status.
     - **Agent focused**: agent display name, target directory, shared-directory status, symlink count/health, and symlink-control note.
3. **Overlays & Footer**:
   - **Confirmation Dialog**: lists all confirmable warnings (local edits, unmanaged conflicts, embedded `.git`) before destructive/overwriting actions.
   - **Help Overlay (`?`)**: full keybinding reference.
   - The **Selected Item Status Line** appears in a bordered panel above the footer. It explains the status of the selected skill (including repair reasons, provenance, embedded `.git`, and global coexistence), preset (enabled/partial/override/drift counts or missing state), or focused agent (active/disabled and shared-directory linkage). Long messages wrap and the panel grows with the available terminal height.
   - **Bottom Status Bar**: context-sensitive key hints and action feedback messages.

The TUI stages project changes in memory and previews the requested settings. Unsaved skill enables, disables, and symlink changes show as pending, while drift counts and filters reflect the saved project. Saving applies the draft together, with confirmation required for destructive or overwriting changes. Cancelling confirmation keeps the draft for editing. When quitting with unsaved changes, the dialog shows **Save & quit** and **Discard & quit** side by side, with the first letters underlined as shortcuts. The arrow keys move the highlight, `Enter` activates the highlighted action, and `Esc` closes the dialog.

### 7.2 Keybindings
- **Navigation**: `j`/`k` or `↑`/`↓` (move in list / scroll in preview), `h`/`l` or `←`/`→` (Agents strip when focused), `g`/`G` (top/bottom), `J`/`K` or `PgUp`/`PgDn` (page scroll in preview)
- **View switching**: `Enter` (switch to Preview of selected item), `Esc` (exit Preview back to List, clear search, or unfocus Agents strip)
- **Focus**: `a` (toggle focus between main list and inline Agents strip)
- **Search & Filter**: `/` (fuzzy search), `Esc` (clear/unfocus), `Tab` (cycle status filter), `f` (preset/tag filter)
- **Staged actions**
  - `Space`: toggle selected agent (in Agents strip), preset, or skill
  - `R`: reset all project-disabled agents (`[agents] disabled = []`) when Agents strip is focused
  - `u`: update / re-sync selected drifted skill from central library
  - `S`: sync / materialize all effectively enabled skills and reconcile symlinks
  - `i`: populate / update managed `.gitignore` block
- **Draft controls**
  - Press `s` or `Ctrl+S` to save.
  - Press `d` to discard the draft.
  - Press `r` to refresh the catalog and filesystem view while keeping the draft.
  - `?`: toggle help · `q` / `Ctrl+C`: quit

---

## 8. Functional Requirements — Manual CLI Subcommands

### 8.1 Binary, Output & Global Options
- **Binary**: Single Rust binary `skills-companion` (`skc` symlink created by users or package managers like Homebrew).
- **Output**: Clean, human-readable text output only for v0.1.
- **Global flags**:
  - `--project <PATH>` — target project directory
  - `--skills-manager-cli <PATH>` — override `skills-manager-cli` binary path
  - `--force` — confirm destructive/overwriting guards (edit-loss, unmanaged conflict, embedded `.git`); never bypasses hard blockers (missing source, path containment, concurrent edits)

### 8.2 Subcommand Reference

| Command | Purpose |
|---|---|
| `skc` (no args) | Launch interactive TUI |
| `skc status` | Show project root, active/disabled non-canonical agents, enabled presets/skills, drift/repair summary, and Git-awareness state |
| `skc list [--enabled \| --global \| --drifted \| --preset <NAME> \| --tag <TAG>]` | List library skills with project & global status |
| `skc enable <SKILL>...` | Enable skill(s) in `.skills-companion.toml` per effective-set rules, copy to `.agents/skills/`, and symlink to active non-canonical agents |
| `skc disable <SKILL>...` | Disable skill(s) in `.skills-companion.toml`, unlink managed symlinks, and delete `.agents/skills/<skill>` (guarded unless `--force`) |
| `skc sync [--update] [--dry-run]` | Materialize missing enabled skills, repair deployments and symlinks, and clean up stale deployments when all enabled presets resolve. `--update` includes library content updates. `--dry-run` previews the plan without writing project files or taking the project lock. |
| `skc preset list` | List Skills Manager presets, project enabled state, and active/overridden member counts |
| `skc preset enable <PRESET>...` | Enable preset(s) in `.skills-companion.toml` and deploy non-overridden member skills |
| `skc preset disable <PRESET>...` | Disable preset(s) in `.skills-companion.toml`, prune obsolete overrides when safe, and remove skills no longer enabled |
| `skc agents list` | List Skills Manager-enabled non-canonical agents, target directory, shared-directory status, and project symlink state (`active` / `disabled`) |
| `skc agents disable <AGENT>...` | Exclude non-canonical agent(s) in `[agents] disabled` and remove managed symlinks if no other active agent shares that directory |
| `skc agents enable <AGENT>...` | Re-enable symlinking for previously excluded agent(s) (errors if agent is not enabled in Skills Manager or uses `.agents/skills`) |
| `skc agents reset` | Clear `[agents] disabled` and restore symlinks for all Skills Manager-enabled non-canonical agents |
| `skc gitignore [--remove]` | Populate/update (or `--remove`) the marker-fenced managed block in `.gitignore` |
| `skc init` | Create a minimal `.skills-companion.toml` |

Sync previews show planned changes, warnings, and preflight blockers. A hard
blocker always produces a nonzero exit status. A confirmable blocker produces a
nonzero exit status unless `--force` is present, and stays visible either way.
An actual sync checks again under the project lock before writing.

---

## 9. Product Non-Functional Requirements

- **Performance**: TUI cold start to first rendered frame < 150 ms on local SSDs; responsive navigation with 50+ agents and 100+ library skills.
- **Terminal Hygiene**: Always restore raw mode and alternate screen on normal exit, errors, and panics.
- **Idempotency & Convergent Recovery**: Repeating `enable`, `disable`, or `sync` on an already-converged project is a clean no-op; if an unexpected I/O failure interrupts file operations after `.skills-companion.toml` updates, both retrying the command and running `skc sync` converge to the same target state.
- **Verification**: Validated by the 12 end-to-end integration and fault-injection acceptance tests specified in [02_DESIGN.md §7](file:///Users/zengxg/projects/skills-companion/docs/02_DESIGN.md).


## 10. Project MCP support

This milestone adds repository-level MCP selection and deployment on Linux.
Antigravity IDE support and native macOS MCP verification are planned for later
releases. Sections 1–9 describe the v0.1 skill workflow on macOS and Linux.
For the MCP milestone,
the combined sync, agent eligibility, and TUI save rules below extend that
workflow. Skills Manager remains the source of skill availability and
global agent enablement. Skills Companion owns the per-user MCP registry.

| ID | Requirement |
| --- | --- |
| MCP-1 | Skills Companion maintains a local, per-user MCP registry outside individual projects. Store server definitions and MCP preset membership under stable IDs. Use each server ID verbatim as the native MCP entry key on every target. A display name can change independently of its ID. Reject duplicate registry IDs and IDs a target cannot represent. Evaluate existing entries under the same key using MCP-5. The project manifest records only MCP preset selections and per-server enable or disable selections by ID. Existing skill workflows continue to work with the same manifest. |
| MCP-2 | Support Codex, Claude Code, and Google Antigravity CLI (`agy`) in the first MCP release on Linux. Resolve enabled server IDs from the registry and write project-scoped entries to the files listed below. List the supported targets and explain why a requested definition cannot be represented by a target. |
| MCP-3 | Registry definitions support local stdio servers defined by an executable and argument list, and remote Streamable HTTP servers defined by an endpoint. Document the supported credential reference and authentication combinations by target and transport. Leave credential resolution, OAuth login, server startup, and client trust or approval to the target agent. A requested credential mapping the target cannot use blocks apply and identifies the server, agent, and unsupported mapping without printing any credential value. |
| MCP-4 | Provide CLI commands to list registry items and their project status, enable or disable servers and presets, and preview and apply changes. CLI enable and disable update project selections in the manifest. Native MCP entries reconcile on the next explicit sync that includes MCP or on TUI save. Show missing registry definitions, deployment drift, and same-name conflicts. A preview shows target files, server actions, and blockers with zero project writes, server launches, or network connections to configured endpoints. |
| MCP-5 | Preserve unrelated native configuration and unmanaged server entries. Treat a same-name entry that exactly matches the rendered target configuration as already applied. On apply, record it as managed for that server ID and agent without rewriting the native config. A differing same-name unmanaged entry blocks apply and reports the server ID, agent, and file path. A manual edit to a known managed entry requires confirmation before replacing or removing it. Disabling a server removes only entries with verified ownership. |
| MCP-6 | Serialize all project writes through the existing project lock, including combined sync, MCP-only sync, TUI save, and CLI selection or agent changes. Revalidate the relevant manifest, ownership and recovery records, registry inputs, and target files under the lock before applying the plan. Check path containment and replace each native config atomically using the file-level concurrency checks below. Persist recovery information before each planned MCP write. After interruption, verify completed writes against the expected result, finish recording ownership, and continue reconciliation. If the live entry differs from both the recorded before and after states, report a conflict and preserve it. Repeating a successful sync is a no-op. |
| MCP-7 | Write credential references to target files. Keep resolved secret values out of generated project data, previews, logs, and deployment metadata, including recovery records and confirmation output. Preserve agent-managed approval settings, global config files, and the Git index. Create or update native MCP entries on explicit apply. |
| MCP-8 | If an ID is absent from a valid registry, report it and preserve project selections and overrides. Retain verified deployments on eligible agents when a missing server or unknown membership of an enabled preset makes selection uncertain. Explicit server disables and agent ineligibility still allow guarded removal. If the registry file itself is absent, unreadable, or malformed, report the path and block apply in a scope that includes MCP when the project has an enabled MCP selection, managed MCP entries, or pending MCP recovery. Preserve the existing deployments. |
| MCP-9 | Deploy an enabled server only to supported agents enabled in Skills Manager, installed locally, and active under the existing `[agents].disabled` setting. Use Skills Manager installation detection for Codex and Claude Code. For Antigravity CLI, require executable `agy` on an absolute `PATH` directory so CLI-only installs qualify and IDE-only installs are excluded. Reuse `skc agents list/enable/disable/reset` for project-level MCP targeting. CLI agent changes take effect for MCP on the next explicit sync that includes MCP. Apply removes verified managed entries from agents that become ineligible and restores eligible entries when agents are re-enabled. The project's server selection stays in effect throughout. |
| MCP-10 | Show skills, MCP servers, skill presets, and MCP presets together in the main TUI list and the CLI project listing. Identify each row by type so matching names are unambiguous. In the TUI, show preset members within their groups and use the existing search, preview, toggle, and save workflow for both item types. |
| MCP-11 | An enabled MCP preset enables its member servers. Project-level per-server overrides take precedence. A server stays enabled if explicitly selected or covered by another enabled preset, unless explicitly disabled. Show preset selection separately from whether all or only some of its members are enabled. |
| MCP-12 | Document how to populate the local registry for this iteration. Build the registry management UI for editing server definitions, presets, and preset membership in a later iteration. Project enable, disable, and apply operations use the registry as a read-only source. |
| MCP-13 | Support combined sync through `skc sync`, skills-only sync through `skc sync --skills-only`, and a dedicated MCP-only sync. All three sync scopes support dry runs. Skills-only sync preserves MCP selections, native entries, ownership and pending recovery, and skips MCP inputs. MCP-only sync skips skill deployment state and reconciliation. Combined sync and TUI save preflight skills and MCP together. Before any TUI save that would change MCP files or ownership, show the pending MCP actions for explicit review, including changes driven by the registry. A changed plan requires renewed review. A preflight blocker in either requested scope stops project changes, including TUI manifest writes, until resolved or confirmed where applicable. A blocked or cancelled save keeps the draft. |
| MCP-14 | On the next sync that includes MCP, apply current registry definitions and resolved preset membership to the project. The normal sync applies eligible changes to verified managed entries without a separate update flag. Existing ownership checks, missing-definition handling, project overrides, and agent eligibility still apply. |

| Target | Project configuration |
| --- | --- |
| Codex | `.codex/config.toml` in trusted workspaces. [Codex MCP configuration](https://developers.openai.com/codex/mcp) |
| Claude Code | Root `.mcp.json`, subject to Claude Code's approval rules. [Claude Code MCP configuration](https://code.claude.com/docs/en/mcp#project-scope) |
| Google Antigravity CLI | `.agents/mcp_config.json` in the CLI workspace. [Antigravity MCP configuration](https://antigravity.google/docs/mcp#global-and-workspace-server-configs) |

Verify each supported credential mapping through a successful authenticated
connection using a test credential. Agent discovery alone verifies that the
config loads. Credentials stay out of generated files and diagnostics.

An exact match compares the complete parsed server entry with the configuration
Skills Companion would write for that agent. Formatting and key order do not
affect the comparison. A dry run reports the match without recording ownership.
Apply rechecks the entry before recording management. Later syncs can update
the entry or remove it when disabled, subject to the usual ownership guards.

For both created and adopted entries, compare the canonical connection fields
against their last deployed state. Each adapter defines the full set of
transport, process, environment, endpoint, header, and authentication keys,
including their absence. A manually added optional connection key counts as
an edit. On update, clear owned keys omitted from the new definition. Preserve other fields, including agent approval and tool settings, on update. If removal would discard such fields, list their names and require confirmation for that removal. Whole-entry equality remains the adoption rule.

For a manual edit to the managed connection fields of a verified entry, report the server ID, agent,
config path, and proposed replacement or removal. The user can resolve the
entry in the native config, or approve the specific change with CLI
`--force` on apply or through the TUI confirmation. Apply rechecks the
reviewed entry to catch edits made after preflight. Differing unmanaged
entries, malformed input, unavailable required registry data, unsafe paths,
and unresolved recovery or concurrency conflicts are hard blockers.

The project lock serializes cooperating writers. For each native file, plan
against a snapshot of the complete file, including whether it exists. Under
the lock, recheck that snapshot before applying the plan and again immediately
before replacing the file. A detected change anywhere in the file invalidates
the plan. Stop before replacing that file and require a fresh plan based on the
current contents. Atomic replacement prevents partial files. External writers
that ignore the lock can still race the final check and replacement.

For each affected server entry, persist the agent, server ID, intended ownership
transition, and before and after fingerprints. Compute recovery-journal fingerprints from the
complete canonical parsed entry and use a distinct marker for an absent entry.
Persist only fingerprints or absence markers for entry contents. This rule
also covers manually edited entries that contain literal credentials. Show
the operation, server ID, agent, and path in confirmations and diagnostics.
If a late failure interrupts apply, report whether the manifest was saved and
which actions completed or remain pending. The TUI reloads saved state and
retains outstanding intent for review.

Agent controls must cover MCP targets that use the canonical skill directory.
For example, disabling the Antigravity target for the project removes its managed MCP
entries from `.agents/mcp_config.json` on apply. Canonical skill copies remain
available under `.agents/skills/`. The CLI should explain the effect on both
MCP configuration and skill discovery.

### Release acceptance

The milestone includes the numbered scenarios and additional release checks in
the [reviewed proposal](proposals/archive/mcp-support.md#acceptance-scenarios).
These cover cross-version data preservation, degraded TUI operation, safe
credential handling, and convergence after interrupted multi-file writes.
Target and credential support claims require recorded live verification.
