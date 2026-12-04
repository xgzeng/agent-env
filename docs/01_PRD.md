# `skills-companion` — Product Requirements Document (PRD)

> **Status:** Active Product Specification (Integrated Skills & Project MCP Management)\
> **Companion Documents:** [02_DESIGN.md](02_DESIGN.md) (Technical Design & Specification) · [v0.1_implementation_plan.md](plans/archive/v0.1_implementation_plan.md) (Archived Skills Plan) · [mcp_implementation_plan.md](plans/archive/mcp_implementation_plan.md) (Archived MCP Plan)\
> **Project:** `skills-companion` (recommended symlink alias: `skc`)  
> **Stack:** Rust + `ratatui`  
> **Platforms:** Linux & macOS (Unix symlinks on Linux & macOS; project MCP rendering verified on Linux, with macOS MCP verification & Windows deferred)

---

## 1. Overview & Motivation

`skills-companion` is a fast, keyboard-driven Terminal UI (TUI) and CLI for managing **project-level AI coding agent skills and MCP (Model Context Protocol) servers** inside a repository. It acts as a terminal-native project companion to [Skills Manager](https://skillsmanager.dev/) (`xingkongliang/skills-manager`) while maintaining a lightweight per-user MCP registry for reusable server and preset definitions.

### Why It Exists

AI coding agents rely on both **skills** (curated instructions and reference workflows) and **MCP servers** (local stdio tools and remote HTTP endpoints). Enabling every skill and MCP server globally bloats agent context windows, slows down startup, exposes irrelevant tools in unrelated repositories, and makes a repository's required capabilities implicit.

While Skills Manager provides a rich desktop app and central library (`~/.skills-manager/`) for installing, organizing, tagging, presetting, and globally deploying skills across 50+ AI coding agents, day-to-day repository work needs a fast, unified terminal workflow to curate **both skills and MCP servers per project**:

1. Inspect central skills, skill presets, global skill deployments (from Skills Manager) alongside reusable MCP servers and MCP presets (from `~/.config/skills-companion/mcp.toml`) and see what is active in the current repository.
2. Enable or disable presets and individual skills or MCP servers for the current project across eligible coding agents from a single TUI or concise CLI — without duplicating skill trees or hand-editing every agent's native config file.
3. Maintain clean, non-destructive project files:
   - **Skills**: one canonical copy per enabled skill in `.agents/skills/<skill>` plus portable **relative symlinks** in active non-canonical agent directories (e.g., `.codex/skills/`, `.claude/skills/`).
   - **MCP servers**: targeted, surgical updates to project-native agent config files (`.codex/config.toml`, `.mcp.json`, `.agents/mcp_config.json`) using credential **environment variable references** (never writing resolved secrets) while preserving unrelated settings and unmanaged entries.
4. Detect drift, local edits, missing definitions, and conflicts across both skills and MCP entries; inspect Git tracking status; and maintain a marker-fenced `.gitignore` block for local copies and private state.
5. Run quick one-shot CLI commands (`status`, `list`, `enable`, `disable`, `sync`, `preset`, `mcp`, `agents`, `gitignore`, `init`) or stage multi-item changes in the interactive TUI with full preflight review.

---

## 2. Scope & Non-Goals

### In Scope
- **Unified declarative project manifest (`.skills-companion.toml`)**: stores skill preset selections (`[presets] enabled`), per-skill overrides (`[skills] enabled` / `disabled`), MCP preset selections (`[mcp.presets] enabled`), per-server MCP selections/overrides (`[mcp.servers] enabled` / `disabled`), shared project-level agent exclusions (`[agents] disabled`), and `.gitignore` auto-sync (`gitignore = true` by default).
- **Dual read-only catalog sources**:
  - Live read-only visibility into Skills Manager's central skill library, agent registry, skill presets, tags, and global deployments.
  - Read-only consumption of the user's local MCP registry (`$XDG_CONFIG_HOME/skills-companion/mcp.toml` or `~/.config/skills-companion/mcp.toml`) defining stdio and Streamable HTTP servers and MCP presets under stable IDs.
- **Single-copy skill deployment**: copies enabled skills from Skills Manager into `.agents/skills/<skill>` and creates relative symlinks in active non-canonical agent directories.
- **Project-native MCP deployment**: renders enabled MCP servers into supported project config files (Codex `.codex/config.toml`, Claude Code `.mcp.json`, Google Antigravity CLI `.agents/mcp_config.json` on Linux), tracking verified ownership in `.agents/.skills-companion-mcp-state.json` and preserving unrelated native config, comments, approval flags, and unmanaged entries.
- **Shared project-level agent targeting (`[agents] disabled`)**: controls both non-canonical skill symlinking and MCP target eligibility per repository for agents enabled in Skills Manager.
- **Unified interactive TUI (`ratatui`)**: inline Agents strip, single searchable & filterable table combining skill presets, skills, MCP presets, and MCP servers, contextual preview pane, explicit MCP & destructive-action review before saving, drift badges, and Git-awareness indicators.
- **Managed `.gitignore` support**: maintains a marker-fenced `.gitignore` block covering managed skill copies, managed symlinks, and private `.agents/.skills-companion-*` state/lock/staging files while leaving `.skills-companion.toml`, unmanaged local skills, and shared native MCP config files outside the ignore block.
- **Scoped & combined CLI workflows**: supports combined reconciliation (`skc sync`), skills-only reconciliation (`skc sync --skills-only`), and MCP-only reconciliation (`skc mcp sync`), each with `--dry-run` preview and crash-safe recovery.

### Explicit Non-Goals (Current Baseline)
- **Never mutating external global state**: `skills-companion` never writes to `~/.skills-manager/`, `~/.config/skills-companion/mcp.toml` (populated manually in this iteration), or global agent config/skill directories (`~/.codex/`, `~/.claude/`, `~/.gemini/`, etc.).
- **Never storing or resolving secret values**: `skills-companion` never reads secret values from the environment into generated files, logs, previews, or state journals, nor does it launch MCP servers, perform OAuth flows, or bypass client workspace trust/approval prompts.
- **No skill marketplace or MCP registry editor UI yet**: installing skills from Git/`skills.sh`/`.zip` remains Skills Manager's responsibility; interactive TUI/CLI editing of `mcp.toml` definitions is deferred to a later iteration.
- **No scripting/CI JSON contract**: human-readable CLI output only (no `--json` output contract).
- **No per-item × per-agent matrix**: enabled project skills and enabled MCP servers apply uniformly across all eligible active project agents (`[agents] disabled` operates at the agent level).
- **Platform boundaries**: Windows support is deferred; Antigravity IDE workspace MCP support and native macOS MCP target verification are planned for follow-up releases.

---

## 3. Catalog Sources & Companion Architecture

### 3.1 Skills Manager Companion Contract (Skills & Global Agent Enablement)
- **Prerequisite**: Requires an initialized local Skills Manager installation (`skills-manager-cli >= 1.44.0` under `~/.skills-manager/`, overridable via `--skills-manager-cli` or `SKILLS_MANAGER_CLI`).
- **Fail-fast when uninitialized**: If Skills Manager is missing or uninitialized, `skills-companion` exits immediately without creating any files or directories under `~/.skills-manager/`, printing an actionable message referencing `skillsmanager.dev`.
- **Source of truth for skills & agents**: Central skill paths (including custom `repo set-path` locations), agent directory mappings, global skill deployments, global agent enablement, and skill presets are read live from Skills Manager. MCP-only CLI commands (`skc mcp ...`) load only Skills Manager's agent catalog.

### 3.2 Per-User MCP Registry (`mcp.toml`)
- **Location**: `$XDG_CONFIG_HOME/skills-companion/mcp.toml` (when `XDG_CONFIG_HOME` is an absolute path) or `~/.config/skills-companion/mcp.toml`.
- **Role**: Stores reusable MCP server definitions (`stdio` command/args/env mappings and Streamable `http` endpoint/bearer/header env mappings) and MCP presets (`members = [...]`) under portable, stable IDs (`[A-Za-z0-9_-]+`).
- **Optional until needed**: Projects that do not use MCP work without creating `mcp.toml`. The registry is only required when enabling MCP selections or reconciling a project with active MCP selections, managed MCP entries, or pending MCP recovery.

*(See [02_DESIGN.md §2 & §9](02_DESIGN.md) for the Skills Manager subprocess contract and MCP registry/adapter specifications.)*

---

## 4. User Mental Model & Team Workflows

### 4.1 Project File Layout
Within `<project-root>`:
1. **Declarative project manifest (`.skills-companion.toml`)**:
   - Single human-editable manifest recording enabled skill presets, skill overrides, MCP presets, MCP server overrides, and project-disabled agents.
2. **Canonical skill copies & relative symlinks**:
   - **`.agents/skills/<skill-name>/`**: always populated for every effectively enabled project skill. Agents scanning `.agents/skills/` natively discover skills here with zero symlinks.
   - **`<agent-skills-dir>/<skill-name>`**: relative symlinks (e.g., `.claude/skills/<name>` → `../../.agents/skills/<name>`, `.codex/skills/<name>` → `../../.agents/skills/<name>`) for active non-canonical agents, keeping repositories portable across machines, worktrees, and containers.
3. **Project-native MCP configuration files**:
   - **`.codex/config.toml`** (`[mcp_servers.<id>]`) for Codex.
   - **`.mcp.json`** (`mcpServers.<id>`) for Claude Code.
   - **`.agents/mcp_config.json`** (`mcpServers.<id>`) for Google Antigravity CLI (`agy`).
   - Unrelated settings, comments (in TOML), tool/approval keys, and unmanaged servers in these shared files are preserved intact.
4. **Private local state & lock files (under `.agents/`, gitignored)**:
   - `.agents/.skills-companion-state.json` (deployed skill hashes, created symlinks, and skill cleanup staging).
   - `.agents/.skills-companion-mcp-state.json` (verified MCP entry ownership fingerprints and crash-recovery journal).
   - `.agents/.skills-companion.lock` (advisory project lock serializing all skill and MCP mutations).
5. **Unified project-level agent toggles**:
   - Project agent exclusions (`[agents] disabled`) control **both** non-canonical skill symlinks and MCP target deployment.
   - Canonical `.agents/skills/` copies remain available whenever skills are enabled; for MCP targets that use `.agents/skills` (such as Antigravity CLI), disabling the agent removes its managed MCP entries from `.agents/mcp_config.json` while keeping canonical skills in `.agents/skills/`. Shared skill directories (e.g., `trae` and `trae_cn` sharing `.trae/skills`) stay linked while at least one peer agent remains active.

### 4.2 Supported Team Git Workflows
- **Manifest + Shared Native MCP Configs (Default)**: With `gitignore = true` by default, `skills-companion` automatically maintains the managed `.gitignore` block for deployed skill copies, symlinks, and private `.agents/.skills-companion-*` files, while leaving `.skills-companion.toml` and native MCP config files (`.mcp.json`, `.codex/config.toml`, `.agents/mcp_config.json`) trackable. Teammates pull, ensure matching Skills Manager skills and `mcp.toml` definitions exist locally, and run `skc sync` to hydrate skills and adopt matching native MCP entries without rewriting clean files.
- **Vendored Skill Copies Workflow**: Opt out of managed ignoring via `skc gitignore --remove` (stripping the managed block and setting `gitignore = false`), then commit `.skills-companion.toml`, `.agents/skills/`, relative agent symlinks, and any desired native MCP config files (keeping `.agents/.skills-companion-*` local). On a fresh clone, `skc sync` adopts matching vendored skill copies and matching native MCP entries cleanly without conflict prompts.

---

## 5. Project Configuration (`.skills-companion.toml`)

### 5.1 Project Root Resolution
The current working directory is the project root by default. Use `--project <PATH>` to target another existing directory (relative paths are resolved from the current working directory).

### 5.2 Manifest Format & Schema Versioning
`.skills-companion.toml` is created lazily on the first mutating command (or `skc init`). When absent, zero project skills, MCP servers, or presets are enabled and all eligible agents are active.

- Skill-only manifests default to `version = 1` and omit `[mcp]` tables so existing skill-only workflows stay minimal.
- Persisting the first MCP preset, server selection, or server override automatically writes `version = 2` (and retains `version = 2` even if MCP selections are later cleared). Non-empty `[mcp]` sections in a `version = 1` manifest are rejected with a clear schema error.

```toml
# Project-level presets, skill overrides & agent exclusions for skills-companion.
# Canonical copies (.agents/skills/) are always deployed for effectively enabled skills.
version = 2
# Automatically keep the managed .gitignore block synced on changes (default: true).
gitignore = true

[presets]
enabled = ["Rust"]

[skills]
# Explicitly enabled skills (in addition to enabled skill presets)
enabled = ["idea-wizard"]
# Explicitly disabled skills (overrides any enabled skill preset containing them)
disabled = ["rust-review"]

[agents]
# Eligible agents excluded from skill symlinking and MCP deployment in this project.
disabled = ["codex"]

[mcp.presets]
enabled = ["search"]

[mcp.servers]
enabled = ["local-search"]
disabled = ["remote-search"]
```

### 5.3 User-Facing Selection & Override Rules
- **Presets + per-item overrides (Skills & MCP)**:
  - Enabling a skill preset enables all of its member skills except those in `[skills] disabled`. Enabling an MCP preset enables all of its member servers except those in `[mcp.servers] disabled`.
  - Explicit per-item `disabled` overrides always win over direct or preset enablement.
  - For skills, enabling a skill already active via an enabled preset does **not** redundantly pin it in `[skills] enabled` (so disabling the preset later still removes it); enabling an inactive skill clears any `[skills] disabled` entry and adds it to `[skills] enabled` if not covered by an enabled preset.
  - For MCP, `skc mcp enable <id>` clears `<id>` from `[mcp.servers] disabled` and records `<id>` in `[mcp.servers] enabled` (staged in the manifest until reconciled by `sync` or TUI save); `skc mcp disable <id>` removes `<id>` from `[mcp.servers] enabled` and records `<id>` in `[mcp.servers] disabled`.
- **Disable-only agent subset**: `[agents] disabled` applies to eligible agents enabled in Skills Manager (non-canonical skill symlink agents as well as supported MCP target agents). Enabling brand-new agents happens in Skills Manager first; `skc agents reset` (or `R` in TUI) clears `[agents] disabled`.
- **Graceful handling of missing catalog/registry items**: Missing skill presets, skills, MCP presets, or MCP servers referenced in `.skills-companion.toml` are surfaced clearly in TUI/CLI status and warnings without crashing or silently erasing them from `.skills-companion.toml`.

---

## 6. States, Safety Guarantees & Git Integration

### 6.1 User-Visible Item Statuses

#### Skill Statuses
| Status | User-Facing Meaning |
|---|---|
| `Enabled (In Sync)` | Enabled in this project; `.agents/skills/<name>` matches the central library and all active agent symlinks are healthy. |
| `Enabled (Outdated)` | Clean locally, but Skills Manager's central library has a newer version (update on demand via `skc sync --update` or `u` in TUI). |
| `Enabled (Modified)` | Locally edited inside `.agents/skills/<name>` since deployment; protected against accidental overwrite or deletion. |
| `Enabled (NeedRepair)` | Enabled in `.skills-companion.toml`, but files, ledger metadata, or symlinks need hydration/repair (`skc sync` or `S` fixes cleanly). |
| `Conflict (Unmanaged)` | Enabled in `.skills-companion.toml`, but a differing pre-existing `.agents/skills/<name>` folder exists locally; requires confirmation before overwriting. |
| `Stale` | Previously deployed by `skills-companion` and no longer enabled; cleaned up on `skc sync` (subject to safety guards). |
| `Disabled (Override)` | Member of an enabled skill preset, explicitly turned off for this project via `[skills] disabled`. |
| `Missing from Library` | Listed in `[skills] enabled`, but not installed in local Skills Manager yet. |
| `Library Only` | Available in Skills Manager's central library; neither enabled in this project nor deployed globally. |
| `Global Only` | Deployed globally in Skills Manager (shown read-only with global agent badges so users can avoid redundant copies unless wanted). |
| `Enabled + Global` | Enabled in this project and also deployed globally (badged to note project/global coexistence). |
| `Unmanaged` | Project-local skill in `.agents/skills/<name>/` not managed by `skills-companion` — shown read-only and never linked, modified, or deleted. |

#### MCP Selection & Target Deployment Statuses
| Status / Action | User-Facing Meaning |
|---|---|
| `In sync` | Native entry in the target config matches the rendered registry definition and has verified `skills-companion` ownership. |
| `Create` / `Adopt` / `Update` / `Remove` | Pending native config or ownership action to apply on `skc sync`, `skc mcp sync`, or TUI save (`Adopt` records ownership of an exact-match existing entry without rewriting the file). |
| `Recover` / `Clear missing ownership` | Pending convergent cleanup from an interrupted prior write or an already-removed entry. |
| `Disabled override` | Excluded via `[mcp.servers] disabled` (overrides any enabled MCP preset). |
| `Retained (missing definition)` / `Retained (unresolved preset)` | Verified deployment preserved on eligible agents because its server definition or an enabled MCP preset is missing from `mcp.toml`. |
| `Unmanaged conflict` | An unmanaged same-name entry already exists in the native config with different contents (hard blocker). |
| `Recovery conflict` | An interrupted write's target entry now matches neither the recorded before nor after state (hard blocker until resolved or relinquished via `skc mcp relinquish`). |
| `Unsupported mapping` | Selected server uses a transport or credential reference that the target agent cannot represent on this platform (hard blocker). |

### 6.2 Core User Safety Guarantees
1. **Serialized locking & all-or-nothing preflight**: Every mutating CLI and TUI operation validates path containment, catalog/registry inputs, and target files up front before writing, then re-verifies snapshots under `.agents/.skills-companion.lock`. Hitting a blocker or cancelling a prompt makes zero changes to `.skills-companion.toml` or project files.
2. **Unconditional hard blockers (never bypassed by `--force`)**:
   - Requesting to enable a skill, skill preset, MCP server, or MCP preset that is absent from its local catalog/registry, or using an invalid ID.
   - Missing, unreadable, or malformed `mcp.toml` when the operation includes MCP and the project has active MCP selections, managed MCP entries, or pending MCP recovery.
   - Unsupported target transport/credential mappings, malformed native MCP config files, differing same-name unmanaged native MCP entries, or unresolved MCP recovery conflicts.
   - Any symlinked parent, symlinked native config destination, or path that resolves outside `<project-root>` or into `~/.skills-manager` / global agent directories.
   - Concurrent lock contention or file/snapshot modification during planning/apply.
3. **Confirmable destructive-action guards (require TUI confirmation or CLI `--force`)**:
   - **Skill edit-loss guard**: Deleting or overwriting a deployed skill with local edits (`Enabled (Modified)`).
   - **Skill unmanaged conflict guard**: Replacing a pre-existing unmanaged skill directory or foreign entry at `<agent-skills-dir>/<skill>`.
   - **Embedded Git guard**: Deleting or overwriting `.agents/skills/<name>` when an embedded `.git` directory or worktree gitfile exists inside it.
   - **MCP manual-edit & extra-field guard**: Updating or removing a managed native MCP entry whose connection fields were manually edited, or removing a managed entry that also carries unrelated agent-specific keys (listing the extra field names that would be discarded).
   - If disk state or native MCP plans change while a TUI review/confirmation dialog is open, `skills-companion` aborts before writing and re-prompts with the updated review list.
4. **Missing-definition & missing-preset safeguards**: If an enabled skill preset or MCP preset/server definition is temporarily missing locally, passive sync preserves existing verified deployments and explicit disable overrides rather than mistaking them for stale removals — while explicit user disables and agent exclusions still take effect.
5. **Strict secret hygiene**: Registry definitions and rendered native configs store only environment variable names. Error messages, previews, confirmation prompts, and recovery journals store cryptographic fingerprints rather than raw config values or parser excerpts.

*(See [02_DESIGN.md §4–§5 & §9](02_DESIGN.md) for the transaction, locking, native adapter, and crash-recovery specifications.)*

### 6.3 Git-Awareness Badge & Managed `.gitignore`
- **Git-awareness indicator**: In Git repositories, the TUI header and `skc status` report whether managed skill paths are **`Ignored`**, **`Tracked`**, or **`Untracked / Mixed ⚠`**.
- **Managed fenced `.gitignore` block**:
  - Enabled by default (`gitignore = true`) and kept synced automatically across skill, MCP, preset, and agent mutations (or whenever a managed block already exists in `.gitignore`).
  - Refreshable via `skc gitignore` (`i` in TUI) and removable via `skc gitignore --remove` (which strips the fenced block and sets `gitignore = false`).
  - Updates only lines inside `# >>> skills-companion managed (do not edit) >>>` ... `# <<< skills-companion managed <<<`, covering per-skill managed copies, managed symlinks, preserved deployments, `.agents/.skills-companion-state.json`, `.agents/.skills-companion-mcp-state.json`, `.agents/.skills-companion.lock`, and temporary MCP staging files.
  - Scoped mutations preserve the other domain's ignore entries. Never uses a blanket `.agents/skills/` ignore, never ignores `.skills-companion.toml` or shared native MCP config files (`.mcp.json`, `.codex/config.toml`, `.agents/mcp_config.json`), and never runs `git rm --cached` automatically.

---

## 7. Functional Requirements — TUI (`ratatui`)

Running `skills-companion` (or `skc`) with no subcommand opens the unified interactive TUI.

### 7.1 Layout & Unified Workflow
1. **Top Header & Inline Agents Bar**:
   - Project name & path, Git-awareness badge (`git: ignored`, `git: tracked`, `git: untracked ⚠`), and skill summary counters (`X enabled · Y drifted · Z global`).
   - **Interactive Inline Agents Strip** directly in the main view:
     - Displays the `.agents/skills canonical` indicator plus interactive toggles for each eligible agent enabled in Skills Manager — covering both non-canonical skill symlink agents and canonical-dir MCP targets such as Antigravity CLI.
     - Notes shared-directory linkage and clarifies when toggling a canonical-dir agent affects MCP targeting only while canonical skills remain in `.agents/skills/`.
2. **Main Single-Pane View** (List by default; full-pane Preview on `Enter`, `Esc` to return):
   - **List View (Default) — Unified Presets, Skills & MCP Table + Filters**:
     - Fuzzy search bar (`/`) matching skill/preset/MCP `name`, ID, `description`, `tags`, and preset membership.
     - Displays **Skill Presets** with nested member skills (`  |- <skill>`), a virtual non-selectable **`Other`** group for uncovered skills, **MCP Presets** (`[MCP preset] <label>`) with nested member servers (`  |- [MCP server] <label>`), and standalone **MCP Servers** (`[MCP server] <label>`) in one navigable table (`Name`, `On`, `Status`, `Global`, `Description`).
     - Filter controls:
       - Status filter (`Tab`): `All` | `Project Enabled` | `Drifted / NeedRepair` | `Global` | `Available` (applying to both skills and MCP items; `Global` shows global skills).
       - Preset / Tag filter (`f`): filter by skill preset or tag.
     - **`On` column**: enabled indicator (`●` enabled, `◐` partially enabled skill preset, `○` disabled). MCP presets show preset selection in `On` and active member counts (`X/Y members`) in `Description`.
   - **Preview View (`Enter` to open, `Esc` to return to List)**:
     - **Skill selected**: parsed `SKILL.md` frontmatter & body, provenance, source, central & project paths, per-agent symlink state, global deployments, and tags/presets.
     - **Skill preset selected**: description, project enabled state, and member skills with effective or pending status.
     - **MCP preset selected**: preset ID and member server IDs with effective enabled/disabled state.
     - **MCP server selected**: server ID and per-target deployment status or planned action (`Create`, `Adopt`, `Update`, `Remove`, `In sync`, conflicts, etc.) with native config paths.
     - **Agent focused**: agent display name & key, target directory or MCP-only targeting note, project state, and shared-directory peers.
3. **Overlays, Status Panel & Footer**:
   - **Review / Confirmation Dialog**: shown before saving whenever confirmable destructive blockers exist **or** whenever saving would modify MCP native files or MCP ownership (listing every proposed MCP action and any confirmable skill/MCP warnings).
   - **Hard Blocker & Interrupted Apply Modals**: clear, non-bypassable error reporting for Class A blockers, and partial-completion summaries (showing manifest status, completed actions, and pending actions) if an I/O failure interrupts apply.
   - **Unsaved-Changes Quit Dialog**: offers **Save & quit** and **Discard & quit** (`←`/`→`, `Enter`, `S`/`D`, `Esc`).
   - **Help Overlay (`?`)**, dynamic **Status Panel** above the footer explaining the selected skill, preset, MCP item, or focused agent, and **Bottom Status Bar** with key hints and toast messages.

The TUI stages skill, MCP, agent, sync, and `.gitignore` actions in memory as a draft. Saving (`s` / `Ctrl+S`) plans skills and MCP together in one transaction against live catalog, registry, and filesystem snapshots; cancelling review or hitting a blocker preserves the draft.

### 7.2 Keybindings
- **Navigation**: `j`/`k` or `↑`/`↓` (move in list / scroll in preview or modal), `h`/`l` or `←`/`→` (Agents strip when focused), `g`/`G` (top/bottom), `J`/`K` or `PgUp`/`PgDn` (page scroll in preview)
- **View & Focus**: `Enter` (open Preview), `Esc` (return to List, clear search, or unfocus Agents strip), `a` (toggle focus between main list and Agents strip)
- **Search & Filter**: `/` (fuzzy search), `Tab` (cycle status filter), `f` (skill preset/tag filter)
- **Staged actions**:
  - `Space`: toggle selected agent (in Agents strip), skill preset, skill, MCP preset, or MCP server
  - `R`: reset all project-disabled agents (`[agents] disabled = []`) when Agents strip is focused
  - `u`: queue library content update for selected drifted skill
  - `S`: queue project sync / repair
  - `i`: queue managed `.gitignore` refresh
- **Draft & Session controls**:
  - `s` / `Ctrl+S`: review (when needed) and save draft
  - `d`: discard unsaved draft
  - `r`: refresh catalog, registry, and filesystem view while keeping draft
  - `?`: toggle help · `q` / `Ctrl+C`: quit

---

## 8. Functional Requirements — CLI Subcommands

### 8.1 Binary, Output & Global Options
- **Binary**: Single Rust binary `skills-companion` (recommended shell alias or package symlink: `skc`).
- **Output**: Clean, human-readable text output, never echoing secret values.
- **Global flags**:
  - `--project <PATH>` — target project directory (defaults to current working directory)
  - `--skills-manager-cli <PATH>` (or `SKILLS_MANAGER_CLI`) — override `skills-manager-cli` binary path
  - `--force` — confirm Class B destructive/overwriting guards (skill edit-loss, unmanaged skill/link conflict, embedded `.git`, manual edits or discarded extra fields on managed MCP entries, or MCP relinquishment); never bypasses Class A hard blockers

### 8.2 Subcommand Reference

| Command | Purpose |
|---|---|
| `skc` (no args) | Launch unified interactive TUI for skills, presets, agents, and MCP |
| `skc status` | Show project root, Git awareness, enabled skill presets & skills, active/disabled agents, eligible MCP targets, MCP deployment status, and pending MCP actions/blockers |
| `skc list [--enabled \| --global \| --drifted \| --preset <NAME> \| --tag <TAG>]` | Unfiltered `skc list` shows skills, skill presets, MCP registry servers/presets, and MCP target statuses together; filter flags narrow to matching skills |
| `skc enable <SKILL>...` | Enable skill(s) in `.skills-companion.toml` per effective-set rules, copy to `.agents/skills/`, and symlink to active non-canonical agents |
| `skc disable <SKILL>...` | Disable skill(s) in `.skills-companion.toml`, unlink managed symlinks, and delete `.agents/skills/<skill>` (guarded unless `--force`) |
| `skc preset list \| enable <PRESET>... \| disable <PRESET>...` | List, enable, or disable Skills Manager skill presets for the project and reconcile affected skills |
| `skc mcp list` | List MCP registry servers & presets with project selection status, per-target deployment status, planned actions/blockers, and target verification status |
| `skc mcp enable <ID>` / `skc mcp disable <ID>` | Stage a direct MCP server selection or disable override in `.skills-companion.toml` (reconciled on next `skc sync` or `skc mcp sync`) |
| `skc mcp preset enable <ID>` / `skc mcp preset disable <ID>` | Stage or remove an MCP preset selection in `.skills-companion.toml` (reconciled on next `skc sync` or `skc mcp sync`) |
| `skc mcp sync [--dry-run]` | Reconcile MCP native config files and ownership only (skipping skill ledger/tree reads); `--dry-run` previews target files, actions, and blockers with zero writes |
| `skc mcp relinquish <AGENT> <ID>` | Review (and with `--force`, clear) a conflicted MCP recovery/ownership record while leaving the live native config entry untouched |
| `skc sync [--update] [--skills-only] [--dry-run]` | Reconcile both skills and MCP together (or skills alone with `--skills-only`). `--update` refreshes outdated skill copies from Skills Manager (MCP definitions always track `mcp.toml` on sync). `--dry-run` previews planned actions, warnings, and blockers without writing or locking. |
| `skc agents list \| enable <AGENT>... \| disable <AGENT>... \| reset` | Inspect or update `[agents] disabled` for project skill symlinking and MCP targeting (reconciling skill symlinks immediately and noting that MCP targeting reconciles on the next MCP-inclusive sync) |
| `skc gitignore [--remove]` | Populate/update (or `--remove`) the marker-fenced managed block in `.gitignore` |
| `skc init` | Create a minimal `.skills-companion.toml` |

Dry-run previews (`skc sync --dry-run`, `skc sync --skills-only --dry-run`, `skc mcp sync --dry-run`) perform zero project writes, acquire no locks, launch no subprocess servers, and make no network requests. Hard blockers always exit nonzero; confirmable blockers exit nonzero unless `--force` is passed.

---

## 9. Product Non-Functional Requirements

- **Performance**: TUI cold start to first rendered frame < 150 ms on local SSDs; responsive navigation with 50+ agents, 100+ library skills, and MCP registry entries.
- **Terminal Hygiene**: Always restore raw mode and alternate screen on normal exit, errors, and panics.
- **Idempotency & Crash-Safe Convergence**: Repeating `enable`, `disable`, `sync`, or `mcp sync` on a converged project is a clean no-op. Interrupted multi-file skill swaps or native MCP config replacements recover deterministically on retry via `.agents/.skills-companion-state.json` and `.agents/.skills-companion-mcp-state.json`.
- **Security & Secret Redaction**: Never follow symlinks below `<project-root>` when reading or replacing native MCP files; create staging files with owner-only permissions; keep resolved credentials and raw native config values out of all generated files, diagnostics, and journals.
- **Verification**: Validated by the 12 skill integration & fault-injection scenarios in [02_DESIGN.md §7](02_DESIGN.md#7-verification--acceptance-test-specification), the MCP acceptance scenarios in [mcp-support.md](proposals/archive/mcp-support.md#acceptance-scenarios), and live client verification probes (`tests/live/mcp_compat.py`).

---

## 10. Project MCP support

Detailed requirements for project-level MCP selection, native rendering, ownership tracking, and recovery are specified below (`MCP-1` through `MCP-14`). In the current release, project MCP rendering is verified on Linux for Codex, Claude Code, and Google Antigravity CLI (`agy`); Antigravity IDE support and native macOS MCP verification are planned for follow-up releases. Skills Manager remains the source of skill availability and global agent enablement, while `skills-companion` owns the per-user MCP registry (`mcp.toml`).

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

### Verification, Ownership & Recovery Rules

- **Live authentication verification**: Verify each supported credential mapping through a successful authenticated connection using a test credential. Agent discovery alone verifies only that the config loads. Credentials stay out of generated files and diagnostics.
- **Exact-match adoption**: An exact match compares the complete parsed server entry with the configuration `skills-companion` would write for that agent (ignoring formatting and key order). A dry run reports the match without recording ownership; apply rechecks the entry under lock before recording management.
- **Canonical connection drift vs. preserved extra fields**: For both created and adopted entries, compare canonical adapter-owned connection keys (transport, process, environment, endpoint, header, and authentication keys, including absent optional keys) against the last deployed fingerprint. Manually added optional connection keys count as edits. Updates replace owned connection keys while preserving unrelated fields (such as agent approval or tool settings); removals that would discard unrelated fields list those field names and require confirmation.
- **Edit-loss review & hard blockers**: Manual edits to managed connection fields report the server ID, agent, config path, and proposed replacement or removal, requiring CLI `--force` or TUI confirmation (rechecked under lock). Differing unmanaged entries, malformed input, unavailable required registry data, unsafe paths, and unresolved recovery or concurrency conflicts are hard blockers.
- **Atomic file snapshots**: Under `.agents/.skills-companion.lock`, each native file is planned and rechecked against a full-file byte snapshot immediately before atomic sibling replacement. Any concurrent change anywhere in the file invalidates the plan before replacement.
- **Redacted recovery journal**: Before writing a native file, `.agents/.skills-companion-mcp-state.json` persists the agent, server ID, intended ownership transition, and whole-entry SHA-256 fingerprints or absence markers (never raw entry contents or literal credentials). If a late failure interrupts apply, CLI and TUI report whether the manifest was saved and which actions completed or remain pending.
- **Release acceptance**: Covered by the numbered scenarios and release checks in [mcp-support.md](proposals/archive/mcp-support.md#acceptance-scenarios), including cross-version data preservation, degraded TUI operation, credential redaction, and convergence after interrupted multi-file writes.
