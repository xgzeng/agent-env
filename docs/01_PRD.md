# `agent-env` — Product Requirements Document (PRD)

> **Status:** Active Product Specification (Integrated Skills & Project MCP Management)\
> **Companion Documents:** [02_DESIGN.md](02_DESIGN.md) (Technical Design & Specification) · [v0.1_implementation_plan.md](plans/archive/v0.1_implementation_plan.md) (Archived Skills Plan) · [mcp_implementation_plan.md](plans/archive/mcp_implementation_plan.md) (Archived MCP Plan)\
> **Project:** `agent-env`\
> **Stack:** Rust, Native Shell (Linux and macOS desktop), and `ratatui` (terminal)\
> **Platforms:** Linux & macOS (Unix symlinks on Linux & macOS; project MCP deployment for Codex, Claude Code, and Antigravity CLI)

---

## 1. Overview & Motivation

`agent-env` is a fast, keyboard-driven Terminal UI (TUI) and CLI for managing **project-level AI coding agent skills and MCP (Model Context Protocol) servers** inside a repository. It uses [Skills Manager](https://skillsmanager.dev/) (`xingkongliang/skills-manager`) strictly as a read-only central skill library while maintaining a per-user registry directory (`~/.config/agent-env/`, with `mcps/<name>.toml` per MCP server and `presets.toml` for unified presets).

The desktop app runs on Linux with GTK 4 and on macOS with a local Finder-launchable bundle. Its project page shows a searchable **Resources** list with item descriptions, type and status filters, and expandable unified presets. Each preset group expands to show its member skills and MCP servers, and its switch toggles the preset as a single selection. Skills and MCP servers outside any preset appear under Others. Item names use color to indicate type and are highlighted when enabled. The Enabled switch at the right of each editable resource row applies the selection immediately through the shared Rust engine. A warning icon flags items that need attention. Open an item for its selection source, deployment details, and skill documentation or MCP transport. Each agent icon is a toggle that applies project-level agent exclusions immediately. Git tracking shows how Git treats managed paths. Refresh reloads the project and its resources. The [archived v0.2 implementation plan](plans/archive/v0.2_implementation_plan.md) records local macOS acceptance.

Hover over a desktop project row to show **Remove from recents**, or focus the row and press Delete. Removing a recent entry leaves the open project and its files intact. The sidebar footer provides a runtime theme and appearance switcher supporting `nsh-base`'s built-in `Default` theme, bundled `cssVars` presets (`Graphite`, `Nord`), custom shadcn/NSH `theme.json` files, and `System` / `Light` / `Dark` appearance modes persisted across launches.

Skills, MCP, and Presets use two equal columns. A lone card in the last row keeps the width of the cards above it. Keyboard focus outlines project and preset switches without moving the row or shading the surrounding hit area.

The desktop app shortens project, skill and MCP configuration paths. Hover over a path or use its accessible description to read the full location. Copy puts the full path on the clipboard. Reveal opens Finder or the Linux file manager. If Reveal fails, check that the item exists or copy its path. Before initializing a project, review the selected folder and expand Details to see the full manifest destination.

Off switches use a neutral track. Thumb position distinguishes the two states even without color. The project banner counts affected resources, and each warning chip sits beside a neutral description. Use the preset menu to delete a preset. Escape cancels the confirmation and restores focus to the menu trigger.

In a preset, search both skills and MCP servers by name. Included only hides excluded items until cleared. The totals always cover the full catalog and any missing members. A missing skill or server can still be removed. Membership changes save immediately, while name and description changes save on Enter or blur.

In the server editor, Test connection runs the current command or contacts the endpoint once. It leaves the draft open and does not save it. Save becomes available for unsaved changes. Enter only variable names for secret mappings and omit the displayed dollar sign. A failed inspection offers a suggested fix, Edit server and Re-inspect.

### Why It Exists

AI coding agents rely on both **skills** (curated instructions and reference workflows) and **MCP servers** (local stdio tools and remote HTTP endpoints). Enabling every skill and MCP server globally bloats agent context windows, slows down startup, exposes irrelevant tools in unrelated repositories, and makes a repository's required capabilities implicit.

While Skills Manager provides a rich desktop app and central library (`~/.skills-manager/`) for installing, organizing, tagging, and globally deploying skills across AI coding agents, day-to-day repository work needs a fast, unified workflow to curate **both skills and MCP servers per project**:

1. Inspect central skills from Skills Manager alongside reusable MCP servers (`~/.config/agent-env/mcps/<name>.toml`) and unified presets (`~/.config/agent-env/presets.toml`) and see what is active in the current repository.
2. Enable or disable presets and individual skills or MCP servers for the current project across eligible coding agents from a single TUI or concise CLI — without duplicating skill trees or hand-editing every agent's native config file.
3. Maintain clean, non-destructive project files:
   - **Skills**: one canonical copy per enabled skill in `.agents/skills/<skill>` plus portable **relative symlinks** in active non-canonical agent directories (e.g., `.codex/skills/`, `.claude/skills/`).
   - **MCP servers**: targeted, surgical updates to project-native agent config files (`.codex/config.toml`, `.mcp.json`, `.agents/mcp_config.json`) using credential **environment variable references** (never writing resolved secrets) while preserving unrelated settings and unmanaged entries.
4. Detect drift, local edits, missing definitions, and conflicts across both skills and MCP entries; inspect Git tracking status; and maintain a marker-fenced `.gitignore` block for local copies and private state.
5. Inspect and apply individual or batched project changes through the CLI, TUI, or desktop app with shared preflight checks.

---

## 2. Scope & Non-Goals

### In Scope
- **Unified declarative project manifest (`.agent-env.toml`)**: stores unified preset selections (`[presets]`), per-skill selections/overrides (`[skills]`), per-MCP-server selections/overrides (`[mcps]`), enabled project agents (`[agents]`), and `.gitignore` auto-sync (`gitignore = true` by default). Each section is a TOML key-value table keyed by item name or ID, accepting both boolean shorthand (`item = true/false`) and table form (`item = { enabled = true/false }` / `[section.item]`).
- **Catalog sources**:
  - Live read-only visibility into Skills Manager's central skill library and tags (Skills Manager presets are ignored).
  - A per-user registry directory (`~/.config/agent-env/`) owned by `agent-env` storing one TOML file per MCP server (`mcps/<name>.toml`, stdio and Streamable HTTP) and unified presets (`presets.toml`, each combining `skills` and `mcps`). The desktop app edits the registry; project views, CLI, and TUI consume saved definitions.
- **Single-copy skill deployment**: copies enabled skills from Skills Manager into `.agents/skills/<skill>` and creates relative symlinks in active non-canonical agent directories.
- **Project-native MCP deployment**: renders enabled MCP servers into supported project config files (Codex `.codex/config.toml`, Claude Code `.mcp.json`, Google Antigravity CLI `.agents/mcp_config.json`), tracking verified ownership in `.agent-env.state.toml` and preserving unrelated native config, comments, approval flags, and unmanaged entries.
- **Shared project-level agent targeting (`[agents]`)**: controls both non-canonical skill symlinking and MCP target eligibility per repository for all supported built-in agents.
- **Unified interactive TUI (`ratatui`)**: a single-view project interface with a searchable and filterable table combining unified presets, skills, and MCP servers, contextual preview view, automatic view-triggered background availability checks for enabled MCP servers (plus `c` for manual rechecks), dynamic `Status` pane, a dedicated `Agents (Ctrl+)` pane below `Status` with numbered agent toggles (`Ctrl+1`–`Ctrl+9`) and right-aligned `.gitignore` toggle (`Ctrl+g`) + Git-awareness indicator, explicit MCP & destructive-action review before saving, and drift badges.
- **Managed `.gitignore` support**: maintains a marker-fenced `.gitignore` block covering managed skill copies, managed symlinks, the project lock, and temporary state and MCP staging files while leaving `.agent-env.toml`, unmanaged local skills, and shared native MCP config files outside the ignore block.
- **Unified CLI workflows**: supports combined reconciliation (`agent-env sync`), dry-run previews (`agent-env sync --dry-run`), and crash-safe recovery without separate `--skill` or `--mcp` scope flags.

### Explicit Non-Goals (Current Baseline)
- **External global state**: Skills Manager owns the central skill library and global skill deployments. `agent-env` writes its own per-user registry (`~/.config/agent-env/mcps/<name>.toml` and `presets.toml`) for MCP servers and unified presets, and manages configuration scoped to individual projects.
- **Never persisting or logging secret values**: `agent-env` never writes secret values into generated files, logs, previews, or state journals, nor does it perform OAuth flows or bypass client workspace trust/approval prompts. Live connection checks (`agent-env check`, view-triggered background MCP availability checks in the desktop app and TUI, and manual `Check` / `Check all` / `Inspect` actions) resolve mapped environment variables strictly in memory for the `rmcp` client handshake and never persist or print their values.
- **No scripting/CI JSON contract**: human-readable CLI output only (no `--json` output contract).
- **No per-item × per-agent matrix**: enabled project skills and enabled MCP servers apply uniformly across all eligible active project agents.
- **Platform boundaries**: Windows support and Antigravity IDE workspace MCP support are deferred to follow-up releases.

---

## 3. Catalog Sources & Companion Architecture

### 3.1 Skills Manager Companion Contract (Central Skill Library)
- **Prerequisite**: Requires an initialized local Skills Manager installation (`skills-manager-cli >= 1.44.0` under `~/.skills-manager/`, overridable via `--skills-manager-cli` or `SKILLS_MANAGER_CLI`).
- **Fail-fast when uninitialized**: If Skills Manager is missing or uninitialized, `agent-env` exits immediately without creating any files or directories under `~/.skills-manager/`, printing an actionable message referencing `skillsmanager.dev`.
- **Source of truth for skills**: Central skill paths (including custom `repo set-path` locations) and tags are read live via `skills-manager-cli --json skills list`. Normal catalog loading ignores Skills Manager presets (`agent-env` owns unified presets in `presets.toml`), though the desktop **Presets** page provides an explicit on-demand **Import from Skills Manager…** action to copy presets into `presets.toml`. When no project manifest exists, the initial selection includes built-in agents detected on the process or login-shell `PATH`. `agent-env check` and `agent-env relinquish` do not require Skills Manager.

### 3.2 Per-User Registry (`~/.config/agent-env/`)
- **Location**: `$XDG_CONFIG_HOME/agent-env/` (when `XDG_CONFIG_HOME` is an absolute path) or `~/.config/agent-env/`, containing:
  - `mcps/<name>.toml` — one flat, versioned TOML file per MCP server where the file stem `<name>` (`[A-Za-z0-9_-]+`, unique case-insensitively across `mcps/`) IS the server's identifier and native MCP entry key. Top-level fields define the default MCP server configuration (`version = 1`, optional `description`, `transport`, and stdio or Streamable HTTP fields) so future per-agent configuration tables (`[agents.<agent>]`) can override defaults per agent.
  - `presets.toml` — versioned TOML storing unified presets (`[presets.<name>]`) keyed directly by unique trimmed preset name, with optional `description`, `skills = [...]`, and `mcps = [...]` (referencing server names).
  - `registry.lock` — sibling advisory lockfile coordinating concurrent editor writes.
- **Optional until needed**: Projects that do not use presets or MCP work without creating the registry directory. The registry is required when enabling presets or MCP selections, or when reconciling a project with active presets, MCP selections, managed MCP entries, or pending MCP recovery.
- **Desktop authoring & browsing**: The sidebar groups **Library** (`Skills` and `MCP Servers`, with skill and server counts), **Presets**, and **Projects** in that order. **Skill Library** is browse-only and reads the local Skills Manager catalog without modifying `~/.skills-manager/`: users can search skills, filter by `agent-env` preset membership or tag, and open a read-only detail view with metadata, clickable preset badges, and rendered `SKILL.md` Markdown. **Presets** lists all `agent-env` presets from `presets.toml` sorted by name under a clickable `PRESETS` sidebar header (with preset count) that opens a dedicated **Presets** overview page featuring search, composition filter chips (`All`, `Skills + MCP`, `Skills only`, `MCP only`, `Empty`), a 2-column card grid previewing each preset's member skills, MCP servers, and missing-item warnings, an `Import from Skills Manager…` picker dialog (which copies selected Skills Manager presets into `presets.toml` in one guarded write, skipping matching names by default or optionally merging skills while preserving existing MCP servers), an `Add preset` action, and per-card edit/delete menus. Selecting a preset from the sidebar or overview grid opens the unified editable **Preset** detail page (with a clickable `< Presets` back breadcrumb, inline Name and Description fields, a `Delete` action, an editable **Skills** card listing all Skills Manager skills plus any missing skills still referenced by the preset, and an editable **MCP Servers** card). **MCP Library** and **Presets** continue to work without an open project (with the Skills card gracefully indicating when Skills Manager is unavailable). Opening any Library or Preset view clears the project view state. Adding a server or preset creates it directly under a unique default name (`mcps/new-server.toml` or `[presets."New preset"]`) with no UUIDs. Renaming a server renames `mcps/<old>.toml` to `mcps/<new>.toml` and updates referencing presets atomically; renaming a preset re-keys `[presets.<name>]` in `presets.toml`. The preset editor labels membership switches **Included** and shows counts such as **2 of 5 included**. Changes save immediately. Project deployment switches remain **Enabled**. Preset fields save when the user leaves the field or presses Enter. Server edits apply when the user chooses Save. A single `Add server` split menu creates stdio or Streamable HTTP servers, and each server keeps its chosen transport. A terminal or globe icon identifies the transport in lists. Skill Library cards place source badges in the card footer alongside usage metadata, and when no project is open the empty workspace offers `Open project…`, recent project shortcuts, and clickable catalog summary counts for Skills, MCP Servers, and Presets. The stdio editor accepts a command with quoted arguments and shows environment mappings in a table. The sidebar ellipsis and secondary click open the clicked preset’s Edit and Delete menu. A deletion prompt names the saved definition, warns about unsaved edits to that definition, and preserves unrelated drafts. Server deletion starts from the item's menu in MCP Library. While any preset includes that server, the prompt disables deletion and links to each referencing preset. Deleting a definition leaves project files intact. Open affected projects and disable missing selections to clean up deployments. **MCP Library** displays cached availability badges and supports on-demand checks via a `Check all` button and per-card `Check` menu item (it does not probe servers automatically on entry), while **Project** views automatically check only the project's enabled MCP servers (displaying separate availability badges on enabled MCP rows and an `Availability` row with `Check`/`Recheck` on the project MCP server detail page). A dedicated read-only **MCP Inspector** page is reachable from each MCP Library server card's menu (`Inspect`) and a project's MCP server detail page (`Inspect server`); it connects live via `rmcp` to display server metadata, negotiated protocol version, advertised capabilities, server instructions, tools (with searchable parameter summaries and expandable JSON input/output schemas), resources and resource templates, and prompts with their arguments, with a `Re-inspect` action to refresh on demand and sync its result back into the shared availability cache. Reopening a project loads the latest saved registry.
- **Desktop project resource issue summaries**: Each project resource row (keyed by `(ResourceKind, name)` so identical names across skills, MCP servers, and presets never collide) derives one primary issue chip, ordered reasons, per-target deployment status, proposed action, and allowed controls from typed project state and live health probes. Precedence when multiple findings apply: failed registry load (one project alert with `Reload`, suppressing missing-definition cleanup) > confirmed missing definition (red `Missing` with `Disable` where eligible) > local edits (amber `Modified` with guarded `Review`) > foreign conflicts, unsupported targets, and unknown state (explicit explanations and guarded actions) > failed live probe on an enabled server (red `Unavailable` with `Recheck`/`Edit`) > safe drift (amber `Needs repair` with `Repair` or `Update preset`). Healthy rows, intentional disabled overrides, unmanaged files, and pending/unchecked probes show no failure chip, while secondary reasons remain preserved. Semantic warning and danger tokens stay distinct from the Graphite accent and pair every chip with a shape/icon plus label so meaning survives grayscale. A single actionable project banner above the resource list summarizes total affected resources across the whole project (even while search filters the list), provides a `Show only issues` filter, groups missing servers and presets separately with pluralized `Disable` actions, and deduplicates header warnings already represented in the banner. Row descriptions stay neutral (`Not found in MCP Library` for missing servers), and `Review…` replaces `Repair(Modified)` with explicit `Overwrite local edits` (reusing confirmation) and `Keep local edits` (cancelling without writes) actions. Detail headers keep the enable switch and primary action visible while moving `Inspect server` and `Edit server` into a secondary `More` menu, and MCP server cards show environment variable names with `Set`/`Unset` status only plus a top-aligned fix hint when any variable is unset. The project banner also offers `Repair all (N)` batching only eligible safe-drift items via `Request::batch` (excluding missing, review-only, and probe-only resources), while MCP detail rows explain per-agent diagnosis and planned changes in plain language. Inside `Review…`, skill edits show a bounded inline text diff (summarizing binary or large files, skipping symlinks, and omitting sensitive files or secret-looking lines) and MCP edits show field names only. Breadcrumbs use sentence-case root-first trails with a separate `Back` button on the left; project rows use Lucide type icons (`Layers`, `Book`, `SquareTerminal`, `Globe`) instead of letter badges; and finite project filters use counted chips (`All`, `Presets`, `Skills`, `MCP Servers`, `Enabled`, `Available`, `Needs attention`) with disabled zero-count options. Project headers include an explicit `Refresh` action (refreshing disk state and pruning obsolete health without applying repairs, routing a disappeared manifest through the initialization guard) and separate labeled `Agents` and `Git` settings groups, while selection explanations distinguish direct selections, named deployed presets, pending catalog presets, and explicit exclusions. Skill Library cards, MCP Library cards, server editor views, and delete confirmation dialogs show read-only advisory usage (`Enabled in N recent projects` or `Usage unknown` when any recent project lacks a manifest or is unreadable) scanned off the render thread from known recent manifests without initializing folders or opening project sessions, with guarded project links and separate registry preset references.
- **Desktop modal dialogs & confirmation copy**: All desktop modals (preset import, project confirmations, and registry/unsaved-changes prompts) share a single full-window dialog shell that dims the sidebar as well, contains focus, scrolls long content independently, dismisses on Escape without writes, and places equal-height right-aligned `Cancel`, optional secondary, and primary buttons in the footer (`Save` stays primary beside destructive `Discard`). Every `ConfirmableBlocker` variant maps to a clear consequence and specific verb (`Initialize and open`, `Overwrite local edits`, `Replace unmanaged copy`, `Replace foreign target`, `Remove embedded Git`, `Remove MCP entry`, `Overwrite MCP entry`), combining all consequences in one dialog when multiple blockers apply. Raw paths and fingerprints stay inside collapsible, copyable `Details` using strictly allowlisted fields (never exposing MCP writes, secret values, or raw engine errors), and missing-selection prompts use singular/plural counts (`Disable 1 server` vs `Disable 2 servers`).

*(See [02_DESIGN.md §2 & §9](02_DESIGN.md) for the Skills Manager subprocess contract and MCP registry/adapter specifications.)*

---

## 4. User Mental Model & Team Workflows

### 4.1 Project File Layout
Within `<project-root>`:
1. **Declarative project manifest (`.agent-env.toml`)**:
   - Single human-editable manifest recording enabled unified presets, skill overrides, MCP server overrides, and enabled agents.
2. **Canonical skill copies & relative symlinks**:
   - **`.agents/skills/<skill-name>/`**: always populated for every effectively enabled project skill. Agents scanning `.agents/skills/` natively discover skills here with zero symlinks.
   - **`<agent-skills-dir>/<skill-name>`**: relative symlinks (e.g., `.claude/skills/<name>` → `../../.agents/skills/<name>`, `.codex/skills/<name>` → `../../.agents/skills/<name>`) for active non-canonical agents, keeping repositories portable across machines, worktrees, and containers.
3. **Project-native MCP configuration files**:
   - **`.codex/config.toml`** (`[mcp_servers.<id>]`) for Codex.
   - **`.mcp.json`** (`mcpServers.<id>`) for Claude Code.
   - **`.agents/mcp_config.json`** (`mcpServers.<id>`) for Google Antigravity CLI (`agy`).
   - Unrelated settings, comments (in TOML), tool/approval keys, and unmanaged servers in these shared files are preserved intact. For repeated JSON keys, only the last value is preserved.
4. **Private project state and advisory lock**:
   - The empty `.agent-env.lock` file coordinates project writers through a persistent advisory lock.
   - `.agent-env.state.toml` stores skill hashes, recorded links and per-agent MCP ownership. Atomic replacement keeps partial state documents out of use. Both files and reserved temporary paths stay local.
5. **Unified project-level agent toggles**:
   - Project agent selections (`[agents]`) control **both** non-canonical skill symlinks and MCP target deployment.
   - Canonical `.agents/skills/` copies remain available whenever skills are enabled; for MCP targets that use `.agents/skills` (such as Antigravity CLI), disabling the agent removes its managed MCP entries from `.agents/mcp_config.json` while keeping canonical skills in `.agents/skills/`. Shared skill directories (e.g., `trae` and `trae_cn` sharing `.trae/skills`) stay linked while at least one peer agent remains active.

### 4.2 Supported Team Git Workflows
- **Manifest + Shared Native MCP Configs (Default)**: With `gitignore = true` by default, `agent-env` automatically maintains the managed `.gitignore` block for deployed skill copies, symlinks, and private lock and deployment state files, while leaving `.agent-env.toml` and native MCP config files (`.mcp.json`, `.codex/config.toml`, `.agents/mcp_config.json`) trackable. Teammates pull, ensure matching Skills Manager skills and local registry definitions (`mcps/<name>.toml`, `presets.toml`) exist, and run `agent-env sync` to hydrate skills and adopt matching native MCP entries without rewriting clean files.
- **Vendored Skill Copies Workflow**: Opt out of managed ignoring via `agent-env gitignore --remove` (stripping the managed block and setting `gitignore = false`), then commit `.agent-env.toml`, `.agents/skills/`, relative agent symlinks, and any desired native MCP config files (keeping the lock and deployment state files local). On a fresh clone, `agent-env sync` adopts matching vendored skill copies and matching native MCP entries cleanly without conflict prompts.

---

## 5. Project Configuration (`.agent-env.toml`)

### 5.1 Project Root Resolution
The current working directory is the project root by default. Use `--project <PATH>` to target another existing directory (relative paths are resolved from the current working directory).

### 5.2 Manifest Format & Schema Versioning
The desktop app and TUI check for `.agent-env.toml` before opening a project. If it is missing, the user must approve initialization at the displayed path before the project opens. Cancelling leaves the folder untouched and keeps the desktop view and recent projects unchanged or returns the terminal user to the shell. CLI subcommands require approval for `init` or any edit that creates the file. Read-only commands never initialize a project. Project-scoped `agent-env check` requires a manifest and reports its missing path with a nonzero exit code. Checking explicit server IDs or using `--all` requires only the registry. When absent, zero project skills, MCP servers, or presets are enabled and all detected agents are active.

- The unified manifest schema uses `version = 1` and omits empty tables when writing.
- Every selection section (`[presets]`, `[skills]`, `[mcps]`, `[agents]`) is a key-value table keyed by human-readable item name (matching `[presets.<name>]` in `presets.toml` and `mcps/<name>.toml` file stems).
- Each `[presets.<name>]` table enables the preset and stores its accepted skill and MCP names. Omitted lists default to empty. Boolean preset entries and an `enabled` field are invalid.
- Skill, MCP and agent entries accept boolean shorthand or table form (e.g. `item = { enabled = true }`). Writes use sorted keys and boolean values.

```toml
# Project-level presets, skill & MCP overrides, and enabled agents for agent-env.
# Canonical copies (.agents/skills/) are always deployed for effectively enabled skills.
version = 1
# Automatically keep the managed .gitignore block synced on changes (default: true).
gitignore = true

[presets.Rust]
skills = ["rust-best-practices", "rust-review"]
mcps = []

[presets.search]
skills = []
mcps = ["remote-search"]

[skills]
# Explicitly enabled skills (`true`) and explicit overrides (`false`)
idea-wizard = true
rust-review = false

[mcps]
# Explicitly enabled MCP servers (`true`) and explicit overrides (`false`)
local-search = true
remote-search = false

[agents]
# Enable Codex for project skill links and MCP deployment.
codex = true
```

### 5.3 User-Facing Selection & Override Rules
- **Unified presets + per-item overrides (Skills & MCP)**:
  - Enabling a preset copies both member lists from `presets.toml` into the project. Saved membership drives deployment. The project views show new and removed members relative to that snapshot. A new member can still be selected directly or by another preset.
  - Running `preset enable` again, pressing `r` on an enabled preset in the TUI or choosing **Update preset** in the desktop project accepts current membership. Sync, including `sync --update`, keeps the saved lists.
  - Explicit per-item `false` overrides always win over direct or preset enablement.
  - Skills and MCP servers share one rule. Enabling clears an exclusion and writes `true` only if no enabled preset supplies the item. Disabling removes a direct selection and records `false` when needed to exclude a saved preset member.
  - Disabling a preset removes its table and preserves direct selections and overrides. A missing preset retains its saved children and does not prevent unrelated cleanup.
- **Enabled agents**. The first manifest records all installed agents by default. Only enabled keys are saved as `<agent> = true`. In an existing manifest, an omitted or empty `[agents]` table enables no agents. Users can enable or disable any supported agent, even before installation. Installing or uninstalling an agent leaves the saved selection and deployment targets unchanged.
- **Graceful handling of missing catalog/registry items**: Missing presets, skills, or MCP servers referenced in `.agent-env.toml` are surfaced clearly in TUI/CLI status and warnings without crashing or silently erasing them from `.agent-env.toml`.

---

## 6. States, Safety Guarantees & Git Integration

### 6.1 User-Visible Item Statuses

#### Skill Statuses
| Status | User-Facing Meaning |
|---|---|
| `Enabled (In Sync)` | Enabled in this project; `.agents/skills/<name>` matches the central library and all active agent symlinks are healthy. |
| `Enabled (Outdated)` | Clean locally, but Skills Manager's central library has a newer version (update on demand via `agent-env sync --update` or `u` in TUI). |
| `Enabled (Modified)` | Locally edited inside `.agents/skills/<name>` since deployment; protected against accidental overwrite or deletion. |
| `Enabled (NeedRepair)` | Enabled in `.agent-env.toml`, but files, ledger metadata, or symlinks need hydration/repair (`agent-env sync` or `S` fixes cleanly). |
| `Conflict (Unmanaged)` | Enabled in `.agent-env.toml`, but a differing pre-existing `.agents/skills/<name>` folder exists locally; requires confirmation before overwriting. |
| `Stale` | Previously deployed by `agent-env` and no longer enabled; cleaned up on `agent-env sync` (subject to safety guards). |
| `Disabled (Override)` | Member of an enabled preset, explicitly turned off for this project via `[skills]` (`<name> = false`). |
| `Missing from Library` | Listed in `[skills] enabled`, but not installed in local Skills Manager yet. |
| `Library Only` | Available in Skills Manager's central library and disabled in this project. |
| `Unmanaged` | Project-local skill in `.agents/skills/<name>/` not managed by `agent-env` — shown read-only and never linked, modified, or deleted. |

#### MCP Selection & Target Deployment Statuses
| Status / Action | User-Facing Meaning |
|---|---|
| `In sync` | Native entry in the target config matches the rendered registry definition and has verified `agent-env` ownership. |
| `Create` / `Adopt` / `Update` / `Remove` | Pending native config or ownership action to apply on `agent-env sync` or an interactive item action (`Adopt` records ownership of an exact-match existing entry without rewriting the file). |
| `Recover` / `Clear missing ownership` | Pending convergent cleanup from an interrupted prior write or an already-removed entry. |
| `Disabled override` | Excluded via `[mcps]` (`<id> = false`, overriding any enabled preset). |
| `Retained (missing definition)` | Verified deployment preserved on eligible agents because the selected server file (`mcps/<name>.toml`) is missing. |
| `Unmanaged conflict` | An unmanaged same-name entry already exists in the native config with different contents (blocks when in focus). |
| `Recovery conflict` | An interrupted write's target entry now matches neither the recorded before nor after state (blocks in-focus changes until resolved or relinquished via `agent-env relinquish`). |
| `Unsupported mapping` | Selected server uses a transport or credential reference that the target agent cannot represent on this platform (blocks when in focus). |

### 6.2 Core User Safety Guarantees
1. **Locked replay.** The CLI, TUI and desktop app preflight the whole project, then replay the request under the advisory lock. Independent edits survive. Changed operations require review or a retry before the manifest or deployments change.
2. **Unconditional hard blockers (never bypassed by `--force`)**:
   - Requesting to enable a skill, preset, or MCP server that is absent from its local catalog/registry, or using an invalid ID.
   - Missing, unreadable, or malformed registry files (`presets.toml` or any `mcps/<name>.toml`) when the operation requires presets or MCP (e.g., enabling a preset/server or reconciling a project with active presets, MCP selections, managed MCP entries, or pending MCP recovery).
   - Malformed native files always block reconciliation. Unsupported mappings, differing unmanaged entries and interrupted-write conflicts block when the item is in focus. Other item conflicts produce warnings and leave the entry untouched.
   - Any symlinked parent, symlinked native config destination, or path that resolves outside `<project-root>` or into `~/.skills-manager` / global agent directories.
   - Concurrent lock contention or an unsafe staging path.
3. **Confirmation guards (require interactive confirmation or CLI `--force`)**:
   - **Project initialization**. Confirm creation of a missing manifest before writing project files or acquiring the project lock. Existing manifests need no initialization approval.
   - **Skill edit-loss guard**: Deleting or overwriting a deployed skill with local edits (`Enabled (Modified)`).
   - **Skill unmanaged conflict guard**: Replacing a pre-existing unmanaged skill directory or foreign entry at `<agent-skills-dir>/<skill>`.
   - **Embedded Git guard**: Deleting or overwriting `.agents/skills/<name>` when an embedded `.git` directory or worktree gitfile exists inside it.
   - **MCP manual-edit & extra-field guard**: Updating or removing a managed native MCP entry whose connection fields were manually edited, or removing a managed entry that also carries unrelated agent-specific keys (listing the extra field names that would be discarded).
   - If disk state or native MCP plans change while a confirmation dialog is open, the locked recheck verifies the fingerprints shown. Changed edit-loss risks require renewed confirmation. A revised plan with no edit-loss blockers returns to the refreshed project so the user can retry the action.
4. **Missing definitions and presets**. Preserve verified deployments for selected resources with missing definitions on eligible agents. Use saved membership if a registry preset disappears. Explicit exclusions and agent changes still take effect.
5. **Strict secret hygiene**: Registry definitions and rendered native configs store only environment variable names. Error messages, previews, confirmation prompts, and recovery journals store cryptographic fingerprints rather than raw config values or parser excerpts.

*(See [02_DESIGN.md §4–§5 & §9](02_DESIGN.md) for the transaction, locking, native adapter, and crash-recovery specifications.)*

### 6.3 Git-Awareness Badge & Managed `.gitignore`
- **Git-awareness indicator**: In Git repositories, the TUI `Agents (Ctrl+)` pane and `agent-env status` report whether managed skill paths are **`Ignored`**, **`Tracked`**, or **`Untracked / Mixed ⚠`**.
- **Managed fenced `.gitignore` block**:
  - Enabled by default (`gitignore = true`) and kept synced automatically across skill, MCP, preset, and agent mutations (or whenever a managed block already exists in `.gitignore`).
  - In the TUI, `Ctrl+g` or clicking the right-aligned Git status toggle (`g`) in the `Agents (Ctrl+)` pane applies the change to the managed block immediately. The CLI provides `agent-env gitignore` and `agent-env gitignore --remove`.
  - The fenced block covers managed and preserved deployments, links, `.agent-env.lock`, `.agent-env.state.toml`, its temporary siblings, and reserved skill and MCP staging paths.
  - User skills, `.agent-env.toml` and shared native MCP files stay outside these rules. The tool never untracks files.

---

## 7. Functional Requirements — TUI (`ratatui`)

Running `agent-env` (or `agent-env`) with no subcommand opens the unified interactive TUI.

### 7.1 Layout & Unified Workflow
1. **Main Single-Pane View**:
   - **List View (default)**:
     - Filter text box supporting fuzzy search by skill and preset name, description, tags, and membership, or by MCP name, ID, description, and preset membership.
     - Displays **Presets** (defined in `presets.toml`), nested member skills (`  |- S <skill>`) and MCP servers (`  |- M <name>`), and a virtual non-selectable **`Other`** group for uncovered skills (`  |- S <skill>`) and standalone MCP servers (`  |- M <name>`) in one navigable table (`Name`, `On`, `Status`, `Description`). Single-character `S` and `M` markers distinguish skills from MCP servers.
     - Status dropdown: `All` | `Project Enabled` | `Drifted / NeedRepair` | `Available`. Project Enabled follows the current project selection. Drifted / NeedRepair follows the saved deployment and includes unresolved references. Available shows defined, unselected entries without a disable override. A preset can appear as context for a matching child.
     - **`On` column**: enabled indicator (`●` selected, `○` unselected, `—` unmanaged local skill). Presets show their own selection and report active member counts separately.
     - **`Status` column**: In-sync skills and MCP servers have a blank cell; actionable states (`NeedRepair`, `Conflict`, `Unsupported`, `Missing`, `Registry unavailable`, `Override`, `No target`) are color-coded consistently across skills and MCP servers. Presets show enabled members over total members (`X/Y`). Unavailable preset definitions show `Missing` in red.
     - **`Description` column**: Shows the catalog or registry description, falling back to a concise transport summary (`stdio: <command>` or `http: <url>`) for MCP servers without a description.
     - Preset groups start expanded. Folding a preset hides its member rows and keeps the preset and its member counts visible.
   - **Preview View (`Enter` to open, `Esc` to return to the list)**:
     - **Skill selected (`S <name>`)**: parsed `SKILL.md` frontmatter & body, provenance, source, central & project paths, per-agent symlink state, and tags/presets.
     - **Preset selected**: description, project enabled state, and member skills (`S`) and/or member servers (`M`) with effective status.
     - **MCP server selected (`M <name>`)**: server name (without internal UID), status, description, transport details (command/endpoint and credential env variable mappings), containing presets, and per-target deployment status or planned action (`Create`, `Adopt`, `Update`, `Remove`, `In sync`, conflicts, etc.) with native config paths.
2. **Status Pane, Dedicated Agents Pane, Overlays & Footer**:
   - **Status Pane**: Dynamic bordered panel below the main view explaining the selected skill, preset, or MCP item.
   - **Agents Pane**: Dedicated bordered panel titled `Agents (Ctrl+)` directly below `Status`, listing all supported project agents on the left with their enabled/disabled indicator (`●`/`○`) and index (`1`, `2`, …), and the clickable managed `.gitignore` toggle (`●`/`○` + `g`, toggled via `Ctrl+g`) showing the live Git tracking status (`Git: Ignored`, `Git: Tracked`, `Git: Untracked/Mixed ⚠`, `Git: no managed skills`, or `No Git repo`) aligned to the right edge. When no eligible agents are installed, the left side displays `Canonical only (.agents/skills/)`. Pressing `Ctrl+1`–`Ctrl+9` or clicking an agent toggles it immediately.
   - **Confirmation Dialog**: shows the new manifest path when initializing a project and explains any local changes that would be lost. At startup the terminal accepts `y` or `yes` followed by Enter. During a session, if the manifest disappears, the creation dialog accepts `y` or `Y`. Cancel the dialog with `n` or Esc.
   - **Hard Blocker & Interrupted Apply Modals**: clear, non-bypassable error reporting for Class A blockers, and partial-completion summaries (showing manifest status, completed actions, and pending actions) if an I/O failure interrupts apply.
   - **Help Overlay (`?`)** and **Bottom Footer** with key hints and toast messages.

The TUI applies each toggle immediately. Repair refreshes the selected skill or preset members and reconciles safe drift throughout the project. Unrelated conflicts and approval requests are deferred with warnings. Cancelling a confirmation leaves the action unapplied.

### 7.2 Keybindings
- **Mouse**: Click a row to select it, a preset arrow to fold or unfold it, or an agent or the Git status toggle in the **Agents** pane to toggle it. Scroll the wheel to move through the list or scroll previews and review dialogs.
- **Navigation**: `j`/`k` or `↑`/`↓` move the selection or scroll in previews and modals. `g`/`G` jump to the first or last row. `J`/`K` or `PgUp`/`PgDn` scroll previews by page.
- **Preset groups**: `←` folds the selected preset and `→` unfolds it.
- **Previews**: `Enter` opens a preview, and `Esc` returns from a preview or clears a search filter.
- **Search & Filter**: Press `/` or click **Filter** to type. Results update as you type, `Enter` keeps the query, and `Esc` clears it. Press `t` or click **Status** to open the dropdown. Select with `↑`/`↓` and `Enter` or click an option. Press `Esc` to cancel.
- **Item & Project actions**:
  - `Space` applies the toggle for the selected skill, MCP server, or preset immediately.
  - `r` repairs the selected item.
  - `Ctrl+1`–`Ctrl+9` toggles the corresponding agent in the **Agents** pane immediately (enables Kitty/CSI-u keyboard disambiguation when supported by the terminal).
  - `Ctrl+g` toggles **Managed `.gitignore`** immediately.
- **Session controls**:
  - `R` refreshes the catalog, registry, and filesystem view.
  - `?`: toggle help · `q` / `Ctrl+C`: quit

---

## 8. Functional Requirements — CLI Subcommands

### 8.1 Binary, Output & Global Options

Run `agent-env` without a subcommand to open the TUI.
CLI output is human-readable and excludes resolved secret
values. Global options select a project directory, override the Skills Manager
executable, or confirm actions subject to Class B guards.

### 8.2 Subcommand Reference

The [CLI reference](03_CLI_REFERENCE.md) defines command syntax, options, and
exit behavior. `enable` and `disable` match each argument against both skills
and MCP servers and act on both matches when a skill name and MCP server name/ID
coincide. Preset commands match unified presets in `presets.toml`. Selection
and agent changes reconcile skills and native MCP configurations immediately.
A blocking preflight error prevents the entire selection batch from being saved.

Dry-run previews (`agent-env sync --dry-run`) perform zero project writes, acquire no locks, launch no subprocess servers, and make no network requests. Hard blockers always exit nonzero; confirmable blockers exit nonzero unless `--force` is passed.

---

## 9. Product Non-Functional Requirements

- **Performance**: TUI cold start to first rendered frame < 150 ms on local SSDs; responsive navigation with 50+ agents, 100+ library skills, and MCP registry entries.
- **Terminal Hygiene**: Always restore raw mode and alternate screen on normal exit, errors, and panics.
- **Idempotency & Crash-Safe Convergence**: Repeating `enable`, `disable`, or `sync` on a converged project is a clean no-op. Interrupted multi-file skill swaps or native MCP config replacements recover deterministically on retry using `.agent-env.state.toml`.
- **Security & Secret Redaction**: Never follow symlinks below `<project-root>` when reading or replacing native MCP files; create staging files with owner-only permissions; keep resolved credentials and raw native config values out of all generated files, diagnostics, and journals.
- **Verification**: Validated by the 12 skill integration & fault-injection scenarios in [02_DESIGN.md §7](02_DESIGN.md#7-verification--acceptance-test-specification), the MCP acceptance scenarios in [mcp-support.md](proposals/archive/mcp-support.md#acceptance-scenarios), and live client verification probes (`tests/live/mcp_compat.py`).

---

## 10. Project MCP support

Detailed requirements for project-level MCP selection, native rendering, ownership tracking, and recovery are specified below (`MCP-1` through `MCP-14`). Project MCP rendering, removal, and recovery are supported and live-verified for Codex, Claude Code, and Google Antigravity CLI (`agy`) on Linux and macOS. Antigravity IDE support is deferred. Skills Manager remains the source of central skill availability, while `agent-env` owns the per-user registry directory (`~/.config/agent-env/`, storing `mcps/<name>.toml` and `presets.toml`).

| ID | Requirement |
| --- | --- |
| MCP-1 | `agent-env` maintains a local, per-user registry directory (`~/.config/agent-env/`) outside individual projects. Store each MCP server in its own flat versioned TOML file (`mcps/<name>.toml`), where the filename stem `<name>` matches `[A-Za-z0-9_-]+`, is unique case-insensitively across `mcps/`, and is used verbatim as the native MCP entry key on every target (no UUIDs). Store unified presets in `presets.toml` keyed directly by unique trimmed preset name (`[presets.<name>]`, with optional `description`, `skills`, `mcps`). Renaming a server in the editor moves `mcps/<old>.toml` to `mcps/<new>.toml` and updates referencing presets atomically. After the project accepts the new membership and drops the old selection, tracking ownership in `.agent-env.state.toml` by native entry key removes the old entry (with normal edit-loss confirmation guards) and creates the new entry atomically during reconciliation. Strictly fail registry load on invalid filenames, case-insensitive duplicate server names, malformed TOML, or IDs a target cannot represent. Evaluate existing entries under the same key using MCP-5. The project manifest records unified preset selections (`[presets]`) and per-server enable or disable selections (`[mcps]`). Existing skill workflows continue to work with the same manifest. |
| MCP-2 | Support Codex, Claude Code, and Google Antigravity CLI (`agy`) on Linux and macOS. Resolve enabled server IDs from the registry and write project-scoped entries to the files listed below. List the supported targets and explain why a requested definition cannot be represented by a target. |
| MCP-3 | Registry definitions support local stdio servers defined by an executable and argument list, and remote Streamable HTTP servers defined by an endpoint. Document the supported credential reference and authentication combinations by target and transport. Leave credential resolution, OAuth login, server startup, and client trust or approval to the target agent. A requested credential mapping the target cannot use blocks apply and identifies the server, agent, and unsupported mapping without printing any credential value. |
| MCP-4 | List project status, preview sync without writes or server launches, and apply skill, server, preset and agent edits immediately through the same planner in the CLI, TUI and desktop app. Show missing definitions, drift and conflicts. |
| MCP-5 | Preserve unrelated native configuration and unmanaged server entries. Treat a same-name entry that exactly matches the rendered target configuration as already applied. On apply, record it as managed for that server ID and agent without rewriting the native config. A differing same-name unmanaged entry blocks apply and reports the server ID and agent. A manual edit to a known managed entry requires confirmation before replacing or removing it. Disabling a server removes only entries with verified ownership. |
| MCP-6 | Serialize writes under `.agent-env.lock`. Replay edits on fresh project inputs and persist pending entry fingerprints before each native write. Finalize completed writes on retry. Preserve divergent entries for review. |
| MCP-7 | Write credential references to target files. Keep resolved secret values out of generated project data, previews, logs, and deployment metadata, including recovery records and confirmation output. Preserve agent-managed approval settings, global config files, and the Git index. Create or update native MCP entries on explicit apply. |
| MCP-8 | If an ID or preset is absent from a valid registry, report it and preserve project selections and overrides. Retain verified deployments on eligible agents for selected servers whose definitions are missing. Resolve missing presets from their saved lists. Explicit disables and agent ineligibility still allow guarded removal. If the registry file itself is absent, unreadable, or malformed, report the path and block apply when the project has a saved preset with MCP members, enabled MCP selection, managed MCP entry, or pending MCP recovery. Preserve the existing deployments. |
| MCP-9 | Deploy an enabled server to supported built-in agents selected in `[agents]`, regardless of local installation. Determine initial defaults by checking each agent's CLI binary (`codex`, `claude`, `agy`) on the merged process and login-shell `PATH` (executable regular file in an absolute directory; never executing the binary). Reuse `agent-env agents list/enable/disable` for project-level targeting. CLI agent changes immediately reconcile MCP entries and managed skill links. Apply removes verified managed entries from agents that become ineligible and restores eligible entries when agents are re-enabled. The project's server selection stays in effect throughout. |
| MCP-10 | Show unified presets, skills, and MCP servers together in the main TUI list and the CLI project listing. Identify each row by type so matching names are unambiguous. In the TUI, show preset member skills and MCP servers within their preset groups and use the unified search, preview, toggle, and repair workflow for all item types. |
| MCP-11 | An enabled preset enables its member skills and MCP servers. Project-level per-skill and per-server overrides take precedence. A skill or server stays enabled if explicitly selected or covered by another enabled preset, unless explicitly disabled. Show preset selection separately from whether all or only some of its members are enabled. |
| MCP-12 | Manage the shared registry (`mcps/<name>.toml` and `presets.toml`) in the desktop MCP Library and unified Preset page. Registry saves update only the affected per-user file(s) atomically under `registry.lock`. Project enable, disable, and apply operations consume the saved registry, and missing-selection cleanup reconciles the project. |
| MCP-13 | Every mutation reconciles the whole project. Item and preset requests defer unrelated confirmations and item conflicts with warnings, even with `--force`. Agent changes, initialization and full sync review all items. A Git ignore change alone defers all item conflicts and approvals. |
| MCP-14 | On each reconciliation, apply current resource definitions and saved preset membership to the project. Normal sync applies eligible changes to verified managed MCP entries without a separate update flag. Existing ownership checks, missing-definition handling, project overrides, and agent eligibility still apply. |

| Target | Project configuration |
| --- | --- |
| Codex | `.codex/config.toml` in trusted workspaces. [Codex MCP configuration](https://developers.openai.com/codex/mcp) |
| Claude Code | Root `.mcp.json`, subject to Claude Code's approval rules. [Claude Code MCP configuration](https://code.claude.com/docs/en/mcp#project-scope) |
| Google Antigravity CLI | `.agents/mcp_config.json` in the CLI workspace. [Antigravity MCP configuration](https://antigravity.google/docs/mcp#global-and-workspace-server-configs) |

### Verification, Ownership & Recovery Rules

- **Live authentication verification**: Verify each supported credential mapping through a successful authenticated connection using a test credential. Agent discovery alone verifies only that the config loads. Credentials stay out of generated files and diagnostics.
- **Exact-match adoption**: An exact match compares the complete parsed server entry with the configuration `agent-env` would write for that agent (ignoring formatting and key order). A dry run reports the match without recording ownership; apply rechecks the entry under lock before recording management.
- **Canonical connection drift vs. preserved extra fields**: For both created and adopted entries, compare canonical adapter-owned connection keys (transport, process, environment, endpoint, header, and authentication keys, including absent optional keys) against the last deployed fingerprint. Manually added optional connection keys count as edits. Updates replace owned connection keys while preserving unrelated fields (such as agent approval or tool settings); removals that would discard unrelated fields list those field names and require confirmation.
- **Edit-loss review & hard blockers**: Manual edits to managed connection fields report the server ID, agent, and proposed replacement or removal, requiring CLI `--force` or interactive confirmation (rechecked under lock). Differing unmanaged entries, malformed input, unavailable required registry data, unsafe paths, and unresolved recovery or concurrency conflicts block in-focus work.
- **Atomic native writes.** Under `.agent-env.lock`, the writer reads each affected native configuration once, applies the planned changes in memory and atomically replaces the file. Unrelated settings present at that read are preserved. An external writer that ignores the lock can lose concurrent changes.
- **Recovery without stored approvals.** Before each native replacement, `.agent-env.state.toml` records the observed entry and intended connection as fingerprints or absence markers. A retry finalizes a matching result or replans a matching prior state. Remaining destructive edits need fresh confirmation. Partial results list completed and pending work.
- **Release acceptance**: Covered by the numbered scenarios and release checks in [mcp-support.md](proposals/archive/mcp-support.md#acceptance-scenarios), including cross-version data preservation, degraded TUI operation, credential redaction, and convergence after interrupted multi-file writes.
