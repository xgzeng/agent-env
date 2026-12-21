# `agent-env` — Technical Design & Specification

> **Status:** Finalized v0.1 baseline with an initial MCP milestone design in §9\
> **Companion Documents:** [01_PRD.md](01_PRD.md) (Product Requirements & UX) · [v0.1_implementation_plan.md](plans/archive/v0.1_implementation_plan.md) (Archived Implementation Plan)\
> **Project:** `agent-env`\
> **Stack:** Rust + `ratatui`  
> **Platforms:** macOS & Linux (Unix symlinks in v0.1; Windows deferred)

---

## 1. Architectural Overview & Key Trade-Offs

### 1.1 Component Architecture

The root Cargo package contains the `agent-env` shared Rust library (`src/`), while `apps/cli` builds the `agent-env` CLI/TUI binary and `apps/desktop` builds the Native Shell desktop application (GTK 4 on Linux, AppKit on macOS). The local macOS app bundle wraps the locked release binary for launch through Launch Services. The Native Shell UI calls the same mutation planner and transaction executor as the terminal frontend. Skills come from Skills Manager (`skills-manager-cli --json skills list` only; Skills Manager presets are ignored), while MCP servers and unified presets live in the per-user registry directory (`~/.config/agent-env/`, storing `mcps/<name>.toml` per server and `presets.toml` for unified presets).

The desktop project page places Refresh in the project header and groups agent and Git settings above the Resources list. Each agent uses one icon-only checkbox. Enabled agents have a full-opacity icon without a border. Disabled agents have a dimmed grayscale icon. The icon updates immediately when the agent is toggled. Hover tooltips show the agent name, and accessibility exposes the name and checked state. Vendor icons are embedded in the desktop executable and matched by catalog key. Custom and unrecognized agents use an initial. The workspace styles its sidebar and project Resources list through Native Shell's native `cssVars` theme system, using `nsh-base`'s built-in default theme (`nsh_base::DEFAULT_THEME`) out of the box with reactive `nsh_base::theme()` accessors in `apps/desktop/src/ui/tokens.rs` mapping standard shadcn tokens and app-specific semantic roles with standard-theme fallbacks. Runtime theme and appearance switching (`apps/desktop/src/ui/themes.rs`, exposed via the sidebar footer `theme_switcher` menu) switches between `Default` (`nsh_base::Theme::default()`), bundled `cssVars` presets (`Graphite`, `Nord`), user-loaded `theme.json` files, and `System`/`Light`/`Dark` color schemes live via `nsh_core::element::set_tokens` and `set_color_scheme`, persisting selections in `nsh_core::storage::Storage`. Newly opened projects appear first, and selecting an existing project preserves the order. Unified presets (`ResourceKind::Preset`) group their indented member skills and MCP servers under a single disclosure and switch, and the inspector shows both member lists and the single selection state. The mutation engine preflights skill and MCP members together and focuses approval on those members. A single collapsible Others group follows the presets and contains matching skills and MCP servers that belong to no preset. Item names use a hue for each type. Enabled names use bold text and a tinted background that updates immediately with the Enabled switch. The shared disclosure controls update their arrow and expanded state immediately to keep the list stable when filtering. The Resources list begins with search and filters. Rows show catalog or registry descriptions when provided (staying neutral for missing definitions), with the Enabled switch at the right. A single derived status chip (`presentation::issue_chip`) appears for actionable deployment states and reveals full reasons on hover. Item details use a unified card-based layout across all three project item types: skills (`skills::project_skill_page`), presets (`presets::project_preset_page`, with a `PROJECT` status card, clickable member `Skills` and `MCP Servers` cards with per-project override switches, a live project `Enabled` switch, and an `Edit preset` jump link to the global editor), and MCP servers (`inspector.rs`, with a `PROJECT` deployment-targets card, a `SERVER` connection summary card, `Inspect server`, `Edit server`, and a live project `Enabled` switch). The workspace accent marks the active project. Resource selections and project settings apply immediately. Controls use the Native Shell focus and press states. Project switches, row expansion, and deployment warnings update in place.

The Projects sidebar reserves a trailing slot for the remove button. The trash icon appears on row hover, with its own hover and press feedback. Delete on a focused project row performs the same action. Removal persists only the revised recent-project list. The current project stays open. The reveal and removal are immediate, so the icon tracks hover and the list reflects the saved order without motion.

The desktop **Library** section provides a browse-only **Skills** view (`apps/desktop/src/skills/`) alongside the editable **MCP Servers** registry view. `skills::Viewer` loads the central Skills Manager catalog via `registry::load_skills(None)` (performing pure read-only preflight checks so an uninitialized machine shows an actionable warning card with zero writes under `$HOME/.skills-manager/`). The Skill Library renders a searchable 2-column card grid with scope filter chips (`All`, `In presets`, `Standalone`), a preset dropdown sourced from `agent-env`'s `presets.toml`, and clickable tag/preset pills. Clicking any skill—from Skill Library, a Preset's Skills card, or a project resource row—opens the unified skill detail view (`apps/desktop/src/skills/detail.rs`) displaying central path, source, clickable `agent-env` preset badges, tags, frontmatter, and natively rendered `SKILL.md` Markdown via `nsh_base::text_view()`; when entered from a project, the view also shows a header status pill, a live `Enabled` switch (for editable skills), a `PROJECT` deployment card (status, selection source, local `.agents/skills/<name>` copy path, and link diagnostics), and the local project `SKILL.md` when deployed. The sidebar **Presets** section lists all `agent-env` presets from `presets.toml` sorted by name beneath a clickable `PRESETS` header (showing preset count) that opens the **Presets** overview page (`apps/desktop/src/presets/overview.rs`) with search, composition filter chips, a 2-column card grid previewing member skills, MCP servers, and missing references, `Import from Skills Manager…` (`apps/desktop/src/presets/import_dialog.rs`, running on-demand sequential `skills list` + `presets list` in the background and committing selected presets atomically via `Edit::ImportPresets` with `Skip` or `MergeSkills`), `Add preset`, and card action menus. Selecting a preset opens the unified editable **Preset** detail page (`apps/desktop/src/presets/detail.rs`) with a `< Presets` back breadcrumb, inline Name and Description fields, a `Delete` button, an editable **Skills** card (listing all Skills Manager skills plus any missing referenced skills, with clickable rows to inspect `SKILL.md` and membership switches), and an editable **MCP Servers** card. Both cards label membership **Included** and show the number included out of the total. The MCP Inspector’s **Resources** tab lists protocol resources exposed by the server.

Desktop `paths.rs` uses `Path::strip_prefix` to prefer project-relative deployment paths, then abbreviates the home directory as `~`. Long labels omit intermediate components and keep the basename before the native widget applies middle ellipsis. Tooltips, accessible descriptions, clipboard writes and Native Shell `reveal_path` use the original location. The inspector joins the project root with each adapter’s optional `mcp_config_path()` from its deployment specification. Initialization summaries show the folder and its parent when available. Details exposes the full destination from `Manifest::path_in` before approval.

The desktop theme tests check relative luminance for warning labels, destructive buttons and primary actions (4.5∶1), plus switch tracks and focus rings (3∶1) in both appearances. Default uses its primary color for focus rings. Native Shell resolves the active appearance while a dialog remains open.

Preset detail filters are scoped to the preset and applied after membership totals are computed. Removing a missing MCP reference edits only the preset. Adding one still requires a registered definition. The editor draws membership from its saved snapshot so a failed write retains the previous switch state and preserves any metadata draft.

The editor validates the draft before starting one MCP inspection. Each run has an ID. Edits, navigation and retries invalidate older results. Only a draft identical to the saved server can update the shared health cache. Failure messages omit process output and endpoint details. The full inspector leaves its capability tabs inactive on failure.

In `ui/primitives.rs`, `two_col_grid` gives both slots identical flex sizing. Card padding and borders sit inside each slot, and an empty slot has no focus target. `enable_switch` keeps a fixed hit area with a keyboard-only outline and applies hover feedback through opacity.

In `apps/desktop/src/presentation.rs`, `ProjectPresentation` derives one `RowIssueSummary` per `(ResourceKind, String)` from typed project facts (`Project::items()`, `ProjectStatus`, `mcp_plan()`, `repair_detail`, and `HealthMonitor`) without parsing display strings, consumed by `library.rs` and `inspector.rs`. Findings are ordered by `FindingKind` precedence (`MissingDefinition` > `LocalModification` > `ForeignConflict` > `UnsupportedTarget` > `UnknownState` > `ProbeUnavailable` > `SafeDrift`) while preserving secondary reasons and all target entries on multi-target rows. A failed `RegistryLoad` emits a single `Reload` project alert and suppresses missing-definition cleanup; intentional overrides (`DisabledOverride`) and unmanaged files (`Unmanaged`) are tracked via `NonDriftState` rather than drift; distinct affected rows are counted once; and non-row blockers (`HardBlocker` and `Plan::blockers`) stay separate from row counts. `presentation::issue_chip` renders the shared warning/danger chip (with distinct icon/dot shape and semantic tokens from `ui/tokens.rs` and `themes/*.json` separate from Graphite's orange primary accent) across `library.rs`, `inspector.rs`, and `skills/detail.rs`. `library.rs` renders a single `project_issues_banner` above the resource list with `Show only issues` (`Browse::issues_only`) and separate missing-server/missing-preset cleanup controls while `lib.rs` filters out header warnings already represented via `ProjectPresentation::represents_header_warning`. `inspector.rs` and `skills/detail.rs` present `Review…` with an inline `Overwrite local edits` / `Keep local edits` review bar, move `Inspect server` and `Edit server` into a compact `More` menu in the MCP detail header, and display `Set`/`Unset` badges with an unset-variable fix hint without ever revealing secret values. `ProjectPresentation::repair_all_request` batches only `can_repair` items via `Request::batch` (`project-repair-all` in `library.rs`), and `TargetSummary::diagnosis_and_plan` renders per-agent diagnosis and planned-change sentences in `inspector.rs`. `apps/desktop/src/review_diff.rs` powers the `Review…` inline comparison (`compare_skill_dirs` with 64 KiB/80-line bounds, symlink skipping, binary/large summaries, and secret redaction; `mcp_change_field_summary` showing field names only). In `ui/primitives.rs` and `ui/icons.rs`, breadcrumbs use sentence-case root-first trails with a separate `Back` control (`breadcrumb-back`), project rows use `resource_type_icon` (`Layers`/`Book`/`SquareTerminal`/`Globe`), and `library.rs` renders counted filter chips computed across the other filter groups with zero-count options disabled unless active. `Workspace::refresh_active_project` (`project-refresh` in `lib.rs`) refreshes the active project from disk without applying repairs, prunes obsolete health entries, and routes disappeared manifests through `ProjectPrompt::Initialize`; `lib.rs` labels `Agents` and `Git` groups separately; and `presentation::describe_selection_source` explains direct, overlapping deployed preset, pending catalog preset, and explicit override selection sources in `library.rs` and `inspector.rs`. `apps/desktop/src/usage.rs` scans known recent project manifests read-only off the render thread via `UsageCache` (deduplicating roots, resolving direct + saved preset selections and exclusions without creating manifests, rejecting stale generations, and distinguishing unknown from zero), surfacing advisory usage in `skills/library.rs`, `registry/library_view.rs`, `registry/server_form.rs`, and `dialogs.rs`.

In `apps/desktop/src/dialogs.rs`, `modal_shell` provides the shared full-window modal container (mounted on `root` in `lib.rs` so the backdrop dims the sidebar too) reused by `presets/import_dialog.rs`, `ProjectPrompt`, and `RegistryPrompt`, paired with `destructive_button` and `destructive_secondary_button` in `ui/primitives.rs`. `describe_confirmation` / `describe_blockers` maps every `ConfirmableBlocker` variant exhaustively while keeping the original `Confirmation` intact, moves paths and fingerprints into a collapsible `Details` disclosure with allowlisted clipboard copy via `set_clipboard_text`, sanitizes unknown failures via `safe_unknown_failure`, and formats missing-selection counts with `ui::plural`.

```mermaid
flowchart TD
    CLI["CLI (clap)"] --> Engine["project::Project"]
    TUI["TUI (ratatui + crossterm)"] --> Engine
    Desktop["Desktop (Native Shell)"] --> Engine
    Desktop --> Reg["registry::Registry"]
    Engine --> Reg
    Reg --> SM["Private Skills Manager loader"]
    Reg --> Files["mcps/*.toml and presets.toml"]
    Engine --> Agents["Agent Adapters (src/agent/: Codex, Claude Code, Antigravity)"]
    Engine --> Config["Manifest Codec (.agent-env.toml)"]
    Engine --> Ledger["Deployment state (.agent-env.state.toml)"]
    Engine --> Lock["Advisory lock (.agent-env.lock)"]
    Engine --> FS["Safe FS and symlink executor"]
    Engine --> Git["Git Inspector & Fenced .gitignore Manager"]
```

- **`agent` adapters (`src/agent/`)**: Built-in implementations of the unified `AgentAdapter` trait (`CodexAgent`, `ClaudeCodeAgent`, `AntigravityAgent`) owning agent identity, `SkillInstallDir` (`Canonical`, `SymlinkDir`, `None`), binary-only host install detection (merging current `PATH` with login-shell `PATH` via `$SHELL -lc 'printf "%s" "$PATH"'`), and encapsulated native MCP config inspection, preview, atomic staged writes, and crash-recovery staging cleanup (hiding native config file paths and formats behind the trait).
- **`skill::Skill`**, **`mcp::McpServer`** and **`preset::Preset`** are the shared definitions used by the registry, projects and clients. The `mcp` module also defines `Connection` and `McpTransportType` and validates server names and connections.
- `skill::hash` handles skill directory hashing and embedded Git detection. `skill` exposes `SkillDoc` and the shared `SKILL.md` parsers used by the TUI and desktop app.
- **`registry`** loads and indexes skills, MCP servers and presets by name. It stores no host installation state. Its private `skills_manager` module reads skills through the configured CLI and supports explicit preset imports. The TOML editor operates independently of skill loading. Registry load failures remain visible to project operations that need those definitions.
- `project::Project` captures project observations. CLI, TUI and desktop use `Project::plan` and the same locked executor for immediate deployment. Health checks and relinquishment use dedicated inputs.
- `project::edit` resolves CLI names and applies declarative edits. `project::mcp` plans and writes native entries, records ownership and handles recovery and relinquishment.
- **`mcp`** provides connection probes, inspection and health monitoring independently of project state. Native configuration parsing and platform capability checks belong to `agent`.
- **`project::manifest` codec**: Parses, normalizes (lexicographically sorted key-value tables), and atomically writes `.agent-env.toml`.
- `project::ledger` stores the versioned skill and MCP sections together in an atomically replaced state file.
- **`project` / `sync` engine**: Evaluates effective skill membership, computes deterministic directory hashes, classifies skill/preset/agent states, constructs an all-or-nothing mutation plan, enforces path containment and Class A/B preflight gates, acquires `.agent-env.lock`, re-verifies preflight under lock, and executes manifest-first incremental mutations.
- **`project::git` inspector & `.gitignore` manager**: Inspects tracking/ignore state for managed paths and maintains the marker-fenced `.gitignore` block.
- **`cli` & `tui` frontends**: Thin presentation layers over the shared engine.

### 1.2 Why Direct `skills-manager-cli --json` Subprocess Calls?

We evaluated four integration strategies against upstream `xingkongliang/skills-manager` (`v1.44.0`–`v1.45.0`):

| Option | Approach | Verdict & Rationale |
|---|---|---|
| **A. Direct Cargo Git dependency** | Depend on `xingkongliang/skills-manager` (`src-tauri`) | **Rejected.** Upstream `src-tauri/Cargo.toml` packages everything in a single Tauri 2 crate (`app_lib`), pulling in `tauri`, 8 desktop plugins, WebKitGTK/macOS system frameworks, `git2`, `keyring`, and `reqwest` (~16 MB binary and heavy native build requirements for a terminal tool). |
| **B. Vendor `src-tauri/src/core/`** | Copy ~2–3k LOC of upstream Rust (`tool_adapters.rs`, `skill_store.rs`, etc.) | **Rejected.** Couples `agent-env` to `rusqlite` C builds, internal SQLite migrations, and upstream's frequent agent-registry commits (`tool_adapters.rs` changes almost weekly as new coding agents launch). |
| **C. Direct read-only SQLite queries** | Open `~/.skills-manager/skills-manager.db` directly via `rusqlite` | **Rejected.** Agent directory mappings (`project_relative_skills_dir` across 50+ built-in agents) live in compiled Rust tables inside `skills-manager`, not solely in SQLite tables, and internal DB schemas have no stability contract across upgrades. |
| **D. `skills-manager-cli --json` subprocess** | Invoke bundled `~/.skills-manager/bin/skills-manager-cli --json skills list` | **Selected.** Concrete loader returning a plain `Registry` struct, zero SQLite/C/Tauri dependencies, automatically honors `repo set-path` overrides whenever the user updates Skills Manager, and provides a stable JSON surface for central skills while `agent-env` owns coding-agent adaptation via built-in `AgentAdapter` implementations and unified presets in `presets.toml`. |

### 1.3 Why Canonical Copies + Relative Symlinks + Sibling State Ledger?

1. **Single canonical copy (`.agents/skills/<name>/`) + relative symlinks (`../../.agents/skills/<name>`)**:
   - Avoids N× file duplication and divergent local edits across `.codex/skills/`, `.claude/skills/`, `.cursor/skills/`, etc.
   - Agents scanning `.agents/skills/` natively read the canonical directory directly; non-canonical agents traverse portable relative symlinks that remain valid across machines, Git worktrees, and container mounts.
2. **Root-level deployment state (`.agent-env.state.toml`)**
   - Placing the file beside the project manifest keeps deployment metadata outside directories that agents scan for skills.
   - Without a deployment ledger, `sync` cannot distinguish a **stale previously deployed skill** (removed from `.agent-env.toml` or dropped during a preset membership update — should be cleaned up) from an **unmanaged user-authored local skill** in `.agents/skills/` (must never be touched). Recording `content_hash` and `links` per deployed skill solves stale vs. unmanaged ownership, 3-way drift classification (`In Sync` / `Outdated` / `Modified` / crash-reconciled `NeedRepair`), and cleanup of obsolete symlinks when an agent's target directory changes.

### 1.4 Why Manifest-First Commits & Persistent Lock File?

- **Manifest-first atomic commit**: If skill files and ledger entries were written *before* `.agent-env.toml` and the manifest write failed, a subsequent `agent-env sync` would read the old manifest, classify the newly deployed skills as `Stale`, and delete them — undoing the operation `sync` is supposed to recover. Writing `.agent-env.toml` atomically **first** (after all preflight checks pass under lock) establishes durable user intent so both retrying the command and running `agent-env sync` converge to the exact same state.
- The empty advisory lock file stays on disk after unlock. This keeps all writers on the same inode while `.agent-env.state.toml` is replaced by rename. Managed ignore rules cover both files even after the last removal.

---

### 1.5 TUI Status, Agents Pane, and Item Actions

The TUI uses a single-view project layout without tabs. The main pane handles unified presets, skills, and MCP servers (and item previews via `Enter`), distinguishing member skills and MCP servers with `S` and `M` markers without exposing internal registry UIDs. `Space` applies the selected item toggle immediately. The renderer records row, agent chip, and `.gitignore` toggle positions from the current frame so mouse clicks use the visible layout and table scroll offset.

The `Status` pane sits below the main pane in both list and preview views, followed directly by a dedicated `Agents (Ctrl+)` pane above the two-row footer. Each eligible project agent renders on the left side of the `Agents (Ctrl+)` pane with its enabled/disabled indicator (`●`/`○`) and index (`1`–`9`) to toggle it immediately via `Ctrl+1`–`Ctrl+9`, while the clickable managed `.gitignore` toggle (`●`/`○` + `g`, toggled via `Ctrl+g`) displaying the live Git tracking status aligns to the right edge of the same pane; `TerminalGuard` enables Kitty/CSI-u keyboard disambiguation (`DISAMBIGUATE_ESCAPE_CODES`) when supported by the terminal and restores it on exit or panic. The renderer measures the wrapped `Status` paragraph and wrapped `Agents` rows at the width inside their borders, preserves the main pane's eight-row minimum where possible, and marks clipped content with an ellipsis in the bottom border.

Repair (`r`) refreshes the selected skill or the skills in the selected preset. The planner also reconciles links and native MCP configurations across the project. The selected items determine which conflicts and destructive changes require review (§4.1).


## 2. Skills Manager Integration Specification

### 2.1 Discovery, CLI Path Resolution & Mandatory Pre-Flight Check

- **Default Skills Manager home**: `$HOME/.skills-manager`
- **Bundled CLI path resolution order**:
  1. Explicit `--skills-manager-cli <PATH>` CLI flag
  2. `SKILLS_MANAGER_CLI` environment variable
  3. Default `$HOME/.skills-manager/bin/skills-manager-cli`
- **Critical `--skills-root` rule (verified in upstream `skills-manager-cli.rs`)**:
  `skills-manager-cli`'s own `--skills-root` flag targets an **external skills checkout** and creates a separate hashed namespace/DB via `central_repo::external_base_dir(skills_root)` — it is **NOT** an override of `$HOME/.skills-manager`. Therefore `agent-env` MUST invoke `skills-manager-cli` **without** `--skills-root` so it reads the user's actual Skills Manager database and configured `repo set-path` library. In integration tests, isolate via `HOME=<temp-home>`.
- **Supported CLI baseline**: `skills-manager-cli >= 1.44.0`
- **Mandatory pure read-only pre-flight check (BEFORE spawning `skills-manager-cli`)**:
  Because `skills-manager-cli` executes `central_repo::ensure_central_repo(false)` during startup and will create directories/SQLite files if pointed at an uninitialized directory (even on `list` subcommands), `agent-env` MUST validate via pure read-only filesystem metadata checks and **refuse to spawn `skills-manager-cli`** unless **ALL** of the following hold:
  1. `$HOME/.skills-manager` exists and is a directory.
  2. The resolved `skills-manager-cli` binary exists and has executable permissions.
  3. `$HOME/.skills-manager/skills-manager.db` exists and is a non-empty regular file (`len > 0`).
- **Failure behavior**: Abort immediately with **zero** files or directories created under `$HOME/.skills-manager`, printing the exact missing path and referencing `https://skillsmanager.dev`.

### 2.2 Read-Only Data Sources & Consumed Fields

| Data | Source | Fields Consumed |
|---|---|---|
| Built-in coding agents & host install state | Built-in `agent::BUILTIN` adapters + merged process & login-shell `PATH` executable check (`codex`, `claude`, `agy`) | `key`, `display_name`, `skill_install_dir`, `binary_names`, MCP capabilities & operations |
| Central skill catalog | `skills-manager-cli --json skills list` | `name`, `description`, `path`, `tags`, `source_type`, `source_ref` |
| Unified presets & MCP servers | Per-user `~/.config/agent-env/mcps/<name>.toml` & `~/.config/agent-env/presets.toml` | Per-server flat TOML (`version`, `description`, `transport`, stdio/HTTP fields keyed by filename stem); presets (`version`, `[presets.<name>]` with `description`, `skills`, `mcps`) |
| Skill documentation & content hash | Direct filesystem read of `<skill.path>/SKILL.md` and skill directory tree | YAML frontmatter, markdown body, deterministic SHA-256 directory hash |

The private Skills Manager adapter decodes only the fields used by `Skill`. Skills are keyed by name. Project enablement comes from the project manifest, independently of Skills Manager’s `enabled` flag.

Each central skill's source directory is read from its `path` field returned by `skills list` (automatically honoring Skills Manager's `repo set-path` custom library path). Normal catalog loading (`registry::load_skills`) intentionally does not query Skills Manager presets; explicit on-demand import (`registry::importable_presets`, triggered from the desktop Presets overview page) runs `skills-manager-cli --json skills list` and `skills-manager-cli --json presets list` sequentially under the same pre-flight checks.

### 2.3 Verified Upstream CLI Behavior
Empirically verified against `skills-manager-cli 1.44.0`:
1. `agent-env` performs **zero direct writes** to `$HOME/.skills-manager` or global agent directories, enforces the Section 2.1 pre-flight check, and invokes only `skills-manager-cli --json skills list` during normal catalog loads (plus sequential `--json presets list` only during explicit on-demand preset import).
2. On an initialized home, `skills-manager-cli` `list` commands run Skills Manager's internal `reindex_from_metadata`, which acquires `$HOME/.skills-manager/.skills-manager.lock` (so a `chmod 0555` read-only `$HOME/.skills-manager` is rejected by `skills-manager-cli` itself) and refreshes `updated_at`/`added_at` timestamps in `scenarios`, `scenario_skills`, and `scenario_skill_tools`, while creating zero new files, modifying zero central library skill files, and leaving all logical catalog/setting values unchanged.

---

## 3. On-Disk Schemas & Deterministic Hashing

### 3.1 Project Root Resolution

`project_root` defaults to the current working directory. An explicit
`--project <PATH>` overrides it. Resolve relative paths from the current
working directory and reject missing paths and paths that are not directories.

### 3.2 Project Manifest (`.agent-env.toml`)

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
idea-wizard = true
rust-review = false

[mcps]
local-search = true
remote-search = false

[agents]
codex = true
```

**Serialization & default invariants**:
- Desktop checks the selected folder on each open, including recent projects. A missing manifest triggers **Initialize and open** before navigation. The TUI prompts before entering the alternate screen. Cancellation leaves the directory untouched. The desktop only updates its active project and recent paths after success.
- Approval covers only creation at the displayed path. Both frontends use the shared `init` request and locked replay. If a manifest appears before loading, open it without reinitializing. If it disappears, fail the open until the user can approve creation. An invalid manifest produces an error.
- `Manifest::new()` and `Manifest::default()` create an empty manifest with `version = 1`, `gitignore = true` and no selected resources or agents. Neither inspects the host.
- `Manifest::load` returns `Result<Option<Manifest>>`. Absence yields `None` without detecting agents or writing files. Only when the manifest is missing does the project snapshot builder call `agent::detect_installed()` to populate the initial agent selection. After approval, the first manifest write (including `agent-env init`) saves this selection with any requested edits. Read-only views leave the file absent.
- In an existing manifest, `[agents]` is the complete enabled set (`BTreeSet<String>`). Missing or empty means none. Only true entries are retained and written, sorted by key. Installing an agent, refreshing, syncing or repeating `init` never adds a key. Enabling inserts a supported key and disabling removes it. All supported keys are selectable regardless of host installation.
- Unsupported schema versions (`0` or `> 1`) and unknown top-level fields fail fast with a schema/parse error.
- `Manifest.presets` is a `BTreeMap<String, PresetMembership>`. Each present table enables one preset. Its `skills` and `mcps` are sorted sets of names, defaulting to empty. Reject boolean entries and unknown fields including `enabled`. Validate preset and member names using the registry rules. Write both arrays even for an empty preset.
- The `[skills]` and `[mcps]` sections use `ToggleMap` (`BTreeMap<String, ToggleEntry>`). Empty sections are omitted.
- On deserialization, each `ToggleEntry` accepts either boolean shorthand (`foo = true` / `foo = false`) or table form (`foo = { enabled = true }` / `[section.foo]\nenabled = true`). Serialization writes the canonical compact boolean form.
- Unknown/missing presets in `[presets]` and missing skills/servers in `[skills]` / `[mcps]` are **preserved verbatim** on read/write (never silently dropped). Skill links and MCP deployment use enabled agents with the relevant capability, even when the executable is missing. The planner captures native inputs for every MCP adapter so an agent can be enabled in the same edit. Unknown enabled keys are preserved but ignored for deployment.

### 3.3 Private deployment state (`.agent-env.state.toml`)

The version 1 TOML document contains `skills.deployed` and `mcp.owned` maps.
Skill entries store `content_hash`, `deployed_at` and sorted, deduplicated
project-relative `links`. Each MCP entry is keyed by agent and native server
name and contains the fingerprints described in §9.3. The document contains
no raw server settings, credentials, approvals or staging filenames.

An absent state file means empty ownership. `paths::read_project_file` checks
the path and reads a regular file without following symlinks. Invalid state
or an unsupported version stops the operation. No migration from earlier
private formats is provided.

### 3.4 Advisory lock and durable state updates

Acquire an exclusive nonblocking lock on `.agent-env.lock`, a regular file
with one link. Its contents have no role in planning or recovery. Under the
lock each state update preserves the other section, writes an exclusively
created `.agent-env.state.toml.tmp.<nonce>` sibling with owner-only access,
syncs it, renames it over the state file and syncs the project directory.
Readers see a complete document across a process interruption.

### 3.5 Deterministic Content Hashing & Embedded `.git` Detection

To detect drift accurately without coupling to Skills Manager's internal database hash format, both `<central_skill_path>` and `<project-root>/.agents/skills/<name>` are hashed on disk with the exact same deterministic SHA-256 algorithm:

1. Walk the skill directory recursively without following symlinks (`lstat`).
2. **Excluded entries**: Skip `.DS_Store` anywhere in the tree, and skip any directory or file named `.git` (so central library Git metadata is neither copied nor hashed).
3. Collect all remaining entries as relative `/`‑separated UTF-8 paths sorted in strict byte-lexicographic order:
   - Regular files: feed record tag `"F\0"`, relative path + `"\0"`, executable flag (`"1"` if `mode & 0o111 != 0` else `"0"`) + `"\0"`, 8-byte big-endian file length, and raw file bytes.
   - Internal relative symlinks (if present inside a skill package): feed record tag `"L\0"`, relative path + `"\0"`, and raw symlink target bytes.
   - Empty subdirectories (if relevant): feed record tag `"D\0"` and relative path + `"\0"`.
4. Output `"sha256:<hex>"`.

**Copy rules**:
- Copying `<central_skill_path>` into `.agents/skills/<name>/` excludes `.DS_Store` and `.git`, preserves relative directory structure and executable permission bits (`0o755` vs `0o644` on regular files), and stages into a temporary sibling directory `.agents/skills/.tmp-<name>-<nonce>` before swapping into `.agents/skills/<name>`.

**Independent embedded `.git` check**:
- Because hashing excludes `.git`, a user running `git init` and committing existing files inside `.agents/skills/<name>/` leaves `live_hash == deployed_hash`.
- Therefore, independently of content hashing, `agent-env` MUST scan `.agents/skills/<name>/` via `lstat` for any `.git` entry (directory or worktree gitfile at `.agents/skills/<name>/.git` or nested subdirectory) before deleting or overwriting `.agents/skills/<name>/`. If present, raise a **Class B `Embedded Git Repository` blocker**.

---

## 4. State Classification, Ownership & Set-Algebra Rules

### 4.1 Effective Skill Set, Preset Resolution & Toggle Transitions

Let:
- `resolved_presets` = presets in `manifest.presets` that exist in `agent-env`'s `presets.toml` (matched by exact trimmed `name`).
- `missing_presets` = presets in `manifest.presets` absent from `presets.toml` (`Missing Preset`).
- Both sets contribute their saved members even if registry definitions change or disappear.
- `covered_by_enabled_preset(S)` = true iff `∃ P ∈ manifest.presets` such that `S ∈ P.skills`.
- **Effective enabled skill set**:
  ```
  effective_enabled = ( (⋃_{P ∈ manifest.presets} P.skills) ∪ manifest.skills.enabled ) \ manifest.skills.disabled
  ```

#### Request and reconciliation rules

1. Resolve CLI arguments across both catalogs before planning. A shared name
   produces both edits. A `Request` contains ordered `Edit` values (`Set`,
   `Agent`, `Gitignore`, `Init`) and `Refresh::None`, `Items`
   or `All`. Sync has no edits. Refresh controls replacement of outdated and
   locally modified skill copies.
2. Apply edits in memory. For both `[skills]` and `[mcps]`, `set_override`
   removes a key when the desired value matches inherited membership and
   stores the desired boolean otherwise. Enabling or explicitly repairing an
   enabled preset copies its current registry members into the manifest.
   Disabling it removes the table. Full refresh keeps membership unchanged.
   Preset edits never prune overrides. Direct enable requires a definition.
3. Diff the complete desired project against observed deployments. Missing
   selected definitions retain their deployments with warnings. Missing
   presets retain their saved membership and allow unrelated cleanup. Explicit exclusions and MCP
   target ineligibility still allow guarded removal. Explicit skill disable
   also cleans dangling managed links when no ledger entry exists.
4. Sync, full refresh, initialization and agent edits review every item.
   Otherwise focus includes requested items and both the previous and
   proposed members of targeted presets, including native server keys.
   Git ignore edits alone focus no
   items. Safe work proceeds throughout the project. For unrelated items,
   omit guarded skill operations, confirmable MCP actions and item-level
   conflicts, retain status and warn. This also applies with `--force`.
5. Agent edits reconcile native MCP entries and skill links immediately.
   Enabled agents with noncanonical skill directories contribute
   to the set of link destinations. A shared directory keeps its links
   until the last active user leaves. Canonical skill copies remain available.

### 4.2 Managed Symlink Ownership & Obsolete Link Reconciliation

- **Relative symlink construction**: For target directory `D` (e.g., `.codex/skills` or `.config/opencode/skills`) and skill `<name>`, compute the relative path from `<project-root>/<D>` to `<project-root>/.agents/skills/<name>` (e.g., `../../.agents/skills/<name>` or `../../../.agents/skills/<name>`).
- **Managed symlink predicate**: Path `L = <project-root>/<D>/<name>` is a **managed symlink** iff `fs::symlink_metadata(L)` reports `FileType::is_symlink()` AND resolving `fs::read_link(L)` relative to `<project-root>/<D>` lexical-normalizes to `<project-root>/.agents/skills/<name>` (works identically whether `.agents/skills/<name>` currently exists or `L` is dangling).
- **Foreign entry conflict**: If `L` exists (`symlink_metadata(L).is_ok()`) and is **not** a managed symlink (i.e., regular file, real directory, or symlink pointing elsewhere), it is a **Class B `Unmanaged Conflict` blocker** when `D ∈ active_target_dirs`, and is **never deleted** during unlinking/cleanup unless explicitly confirmed in a replacement operation.
- **Obsolete link reconciliation**: For any enabled skill `S`, let `desired_links(S) = { "<D>/<S>" | D ∈ active_target_dirs }` and `recorded_links(S) = ledger.deployed[S].links`. During `sync` or agent/skill mutations, every path `old_link ∈ recorded_links(S) \ desired_links(S)` is checked for **resolved-path containment** (Section 5.1) and **managed symlink ownership**; if it is a managed symlink, it is unlinked (leaving any foreign replacement file/directory and any empty `<agent>/skills/` parent directory untouched).

### 4.3 Canonical Copy Ownership & Exhaustive Skill Status Truth Table

Let:
- `in_eff` = `S ∈ effective_enabled`
- `in_lib` = `S` exists in Skills Manager central catalog (`central_hash` known)
- `in_ledger` = `S ∈ ledger.deployed` (`deployed_hash = ledger.deployed[S].content_hash`)
- `on_disk` = `<project-root>/.agents/skills/<S>` exists on disk (`live_hash` computed per Section 3.5; `has_git` = embedded `.git` detected)
- `links_ok` = all `desired_links(S)` exist as valid managed symlinks AND `recorded_links(S) == desired_links(S)`

| Status | Condition (Mutually Exclusive Primary Partition) | Behavior on `sync` / `sync --update` |
|---|---|---|
| `Missing from Library` | `in_eff && !in_lib` | Preserved in manifest (and on disk if previously deployed); reported clearly. If explicitly requested via `enable`, Class A blocker. |
| `Enabled (In Sync)` | `in_eff && in_lib && in_ledger && on_disk && live_hash == central_hash && deployed_hash == central_hash && links_ok` | Clean no-op on both `sync` and `sync --update` (even if `has_git` is true, since no overwrite occurs; `disable` still raises Class B `Embedded Git Repository` if `has_git`). |
| `Enabled (NeedRepair)` | `in_eff && in_lib` AND one of:<br>1. `!on_disk` (not yet copied)<br>2. `!in_ledger && on_disk && live_hash == central_hash` (**fresh-clone adoption**)<br>3. `in_ledger && on_disk && live_hash == central_hash && deployed_hash != central_hash` (**crash-reconciled ledger repair**)<br>4. `in_ledger && on_disk && live_hash == central_hash && deployed_hash == central_hash && !links_ok` (missing/broken/obsolete symlinks) | Repaired automatically by plain `agent-env sync` (copies missing dir, writes/repairs `ledger.deployed[S]`, reconciles symlinks) **without `--force`**. |
| `Conflict (Unmanaged)` | `in_eff && in_lib && !in_ledger && on_disk && live_hash != central_hash` | **Never** linked or silently claimed. Raises Class B `Unmanaged Conflict` blocker; requires TUI confirmation or `--force` to overwrite from library and record in ledger. |
| `Enabled (Outdated)` | `in_eff && in_lib && in_ledger && on_disk && live_hash != central_hash && live_hash == deployed_hash` | Plain `agent-env sync` reconciles symlinks if `!links_ok` and **leaves skill files untouched**. `agent-env sync --update` (or TUI item Repair) updates cleanly from library without edit-loss prompt (unless `has_git`, which raises Class B `Embedded Git Repository`). |
| `Enabled (Modified)` | `in_eff && in_lib && in_ledger && on_disk && live_hash != central_hash && live_hash != deployed_hash` | Plain `agent-env sync` reconciles symlinks if `!links_ok` and **preserves local edits**. `agent-env sync --update`, TUI item Repair, or `disable` raises Class B `Edit-Loss` blocker (plus `Embedded Git Repository` if `has_git`). |
| `Stale` | `!in_eff && in_ledger` (**whether `on_disk` is true OR false**) | Removes managed symlinks (`recorded_links` + active dirs), deletes `.agents/skills/<S>` if `on_disk` (guarded by Class B edit-loss if `live_hash != deployed_hash && (!in_lib || live_hash != central_hash)` and Class B embedded-`.git` if `has_git`), and deletes `S` from `ledger.deployed`. If `!on_disk`, cleans up dangling symlinks and orphaned ledger entry immediately with no guard needed. |
| `Disabled (Override)` | `!in_eff && S ∈ manifest.skills.disabled && covered_by_enabled_preset(S)` (once not `Stale`) | Displayed with `override off` badge. |
| `Unmanaged` | `!in_eff && !in_ledger && on_disk` (with `SKILL.md`) | Strictly read-only visibility — never symlinked, modified, gitignored, or deleted. |
| `Library Only` | `!in_eff && !in_ledger && !on_disk` | Available in central library to enable. |

The shared project model (`src/project/items.rs`) indexes `ProjectItem` values by `ResourceKind::{Preset, Skill, McpServer}` and stable name/ID, storing the union of saved and current members with per-preset additions and removals (`PresetData`) on `ResourceKind::Preset` items. Both interactive views show the current selection, including direct pins and exclusions, and derive repair status from the observed deployment. For each selected MCP server the model accounts for all eligible clients, including uninspectable targets, and retains outstanding ownership work for other targets. Recovery takes precedence over an in-sync entry on the same target. The desktop item details show Mixed when target outcomes differ and No eligible target for an enabled server with no deployment destination or outstanding work.

The shared `ProjectSnapshot` captures the manifest, deployment state,
evaluated skills, registry read result and native observations. Interactive
actions plan against this view. Confirmation holds a reviewed plan until
approval or cancellation. Refresh replaces the view. After partial completion
the frontends report outstanding work and reload. If that reload fails, writes
remain disabled until a successful reload.

---

## 5. Safety Invariants, Concurrency & Crash-Recovery Protocol

### 5.1 Resolved-Path Containment Invariant (Class A — Unconditional)

Before writing, creating, unlinking, or deleting **any** path `P` (`.agent-env.toml`, `.agent-env.lock`, `.agent-env.state.toml` and its temporary siblings, `.gitignore`, `.agents/skills/<name>`, temporary staging dirs, `<agent_skills_dir>/<name>`, or obsolete `links` read from `.agent-env.state.toml`):

1. Compute `canonical_project_root = fs::canonicalize(project_root)`.
2. Validate every skill name is a single safe path segment: non-empty, not `.` or `..`, and contains no `/`, `\`, or NUL bytes.
3. Validate every relative agent directory (`project_relative_skills_dir`) and ledger `link` is a relative path with zero `..` (`ParentDir`), root, or prefix components.
4. Walk upward from `P.parent()` to find the deepest existing directory ancestor `A` on disk, compute `resolved_parent = fs::canonicalize(A)`, and verify:
   - `resolved_parent` starts with `canonical_project_root` (rejects symlinked parent directories such as `<project>/.codex/skills -> ~/.codex/skills` that escape the repository).
   - `resolved_parent` does **NOT** overlap `$HOME/.skills-manager`, any central skill's canonicalized `path`, or any agent's canonicalized global `skills_dir`.
5. When creating intermediate parent directories (e.g., `.codex/skills`), verify each existing segment via `symlink_metadata` is a real directory (not a symlink escaping the project) or re-verify `fs::canonicalize` of the created parent before writing the final entry.

Any violation is a **Class A unconditional hard blocker** — never bypassed by `--force` or TUI confirmation.

### 5.2 Blocker taxonomy

- **Class A** blocks apply even with `--force`. Examples include unsafe paths,
  lock contention, missing requested definitions, invalid required registry
  data and malformed native files. In-focus unsupported mappings, differing
  unmanaged MCP entries and recovery conflicts also block apply.
- **Class B** requires interactive approval or CLI `--force`. When a request
  would write a missing manifest, the planner adds a `CreateManifest` guard
  with its canonical project path. This guard applies regardless of focus and
  is checked again during locked replay. It covers explicit initialization
  and first edits from every interface. Other guards cover
  unmanaged skill collisions, foreign links, loss of local edits, embedded
  Git repositories and removal of extra native fields. Review binds the
  item and operation to the observed fingerprints. See §4.1 for deferral.

### 5.3 Planning, locked replay and execution

1. Evaluate a request without writes. Dry runs stop here. Reject hard
   blockers and obtain required approvals before acquiring the lock.
2. Under `ProjectLock`, reload the manifest, state and registry definitions,
   observe the filesystem again and replay the original request. A clean
   no-op in a workspace without lock or state may return after a second
   read-only plan, avoiding creation of the lock.
3. Return fresh hard blockers immediately. Compare skill operations, MCP
   file plans (including entry fingerprints), manifest write intent
   and changed keys, and the Git ignore operation. Independent manifest
   changes and ledger timestamps alone do not invalidate the plan. If work
   changes, return the revised plan. New unapproved guards require renewed
   confirmation. A revision without guards requires a retry.
4. Sweep reserved skill directories under the lock. Atomically write a
   changed manifest before deployments. Apply skill operations, recording
   each completed deployment, then process MCP files (§9.3). Update the
   managed Git ignore block once using the resulting skill ledger. An I/O
   failure can leave completed work in place. Report progress for retry.

### 5.4 Skill staging and recovery

The reserved prefix `.agents/skills/.agent-env-*` is excluded from discovery
and unavailable as a skill name. Stage copies in `.agent-env-tmp-<skill>-<nonce>`,
move existing copies to `.agent-env-old-<skill>-<nonce>` before replacement,
and move deleted directories to `.agent-env-del-<skill>-<nonce>`. Roll back
a failed second rename where possible. A locked sweep removes only reserved
directories after containment and type checks. It skips symlinks and leaves
user directories such as `.old-review-notes` untouched.

After interruption, a missing selected copy is rebuilt. A copy matching the
library with outdated metadata needs ledger repair. A stale ledger entry
allows guarded cleanup even if the directory is already gone. Plain sync
repairs links without refreshing outdated content. Retry `sync --update`
for remaining content refreshes.

## 6. Git Inspection & Managed `.gitignore` Specification

### 6.1 Git-Awareness State Calculation

When `<project-root>` is inside a Git worktree:
1. Query Git index & ignore status (`git ls-files` and `git check-ignore --stdin` relative to repo root, without modifying the repository or index) across all managed paths (`.agents/skills/<S>` and managed symlinks for `S ∈ effective_enabled ∪ ledger.deployed`).
2. Classify project git state:
   - **`No Managed Skills`**: `effective_enabled` and `ledger.deployed` are both empty.
   - **`Ignored`**: Every existing managed skill path is ignored by Git and none are tracked in the index.
   - **`Tracked`**: Every existing managed skill path is tracked in the Git index.
   - **`Untracked / Mixed`**: At least one managed skill path is untracked & unignored (or a mix of tracked and ignored/untracked paths exists) — shown in the TUI `Agents (Ctrl+)` pane and `agent-env status`.

### 6.2 Marker-Fenced `.gitignore` Specification

Markers in `<project-root>/.gitignore`:
```gitignore
# >>> agent-env managed (do not edit) >>>
/.agent-env-mcp-stage.*
/.agent-env.lock
/.agent-env.state.toml
/.agent-env.state.toml.tmp.*
/.agents/.agent-env-mcp-stage.*
/.agents/skills/.agent-env-*
/.agents/skills/rust-best-practices/
/.agents/skills/rust-review/
/.codex/.agent-env-mcp-stage.*
/.codex/skills/rust-best-practices
/.codex/skills/rust-review
# <<< agent-env managed <<<
```

**Exact entry-generation rules**:
1. Compute `managed_ignore_entries` as the sorted, deduplicated union of:
   - Include the advisory lock, state file, state temporary siblings, reserved skill staging and MCP staging patterns shown above whenever either private file exists. Disabling the final skill retains these rules.
   - For every skill `S ∈ effective_enabled`: `/.agents/skills/<S>/` and `/<D>/<S>` for each `D ∈ active_target_dirs`.
   - For every **deferred/preserved deployment** `S ∈ ledger.deployed` still remaining after the transaction (e.g., preserved due to a missing definition or unconfirmed edit-loss): `/.agents/skills/<S>/` (if present) and `/<link>` for each `link ∈ ledger.deployed[S].links`.
2. **Never** emit a blanket `/.agents/skills/` ignore rule (which would hide `Unmanaged` project-local skills), and **never** emit `/.agent-env.toml`.
3. **Block update / removal rules**:
   - On `agent-env gitignore --remove`: strip the fenced block (and any single trailing blank line introduced with it) from `.gitignore`, preserving all user lines outside the markers verbatim, and set `gitignore = false` if `.agent-env.toml` exists.
   - On `agent-env gitignore`: set `gitignore = true` if `.agent-env.toml` exists, and update `.gitignore` as below.
   - On any other mutation (`init`, `enable`, `disable`, `preset`, `agents`, `sync`, `update`): automatically update `.gitignore` whenever (`manifest.gitignore == true` or `.gitignore` already contains a managed block) and managed state or changes exist (leaving untouched empty workspaces as pure no-ops on `sync`).
   - Otherwise, when updating `.gitignore`:
     - If `managed_ignore_entries` is non-empty: replace the existing fenced block in-place (or append after a newline if absent; create `.gitignore` if missing) via atomic temp-file write + `rename`.
     - Remove the fenced block automatically **only when `managed_ignore_entries` is completely empty** (i.e., `effective_enabled` is empty, `ledger.deployed` is empty, and both private files are absent).
4. **Git index safety**: Never execute `git rm --cached`. If any path in `managed_ignore_entries` is currently tracked in the Git index (`git ls-files`), emit an informational warning explaining that already-committed files remain tracked by Git until manually untracked.

---

## 7. Verification & Acceptance Test Specification

All 12 integration & acceptance scenarios below MUST be implemented as automated tests (passing plain `Registry` structs to engine tests, and using `--skills-manager-cli` fixture scripts or isolated `HOME=<temp>` directories for end-to-end CLI tests):

1. **CLI pre-flight & refresh safety**:
   - Pointing `$HOME` at an uninitialized temp dir fails pre-flight with zero files or directories created.
   - Refreshing (`skills list`) against an initialized `skills-manager-cli >= 1.44.0` fixture creates zero new files, leaves central skill files byte-identical, and leaves all logical catalog/setting values unchanged (accounting for `skills-manager-cli`'s own `updated_at`/`added_at` reindex timestamps in `scenarios*`).
2. **Missing preset safeguards (stale cleanup, override retention, explicit disable & `.gitignore`)**:
   - Deploy preset `Rust` (`rust-best-practices`, `rust-review`) with `gitignore = true`, alongside an `Unmanaged` `.agents/skills/my-local-skill/SKILL.md`. Also enable preset `Jeffrey` and disable `rust-review` (`[skills] rust-review = false`).
   - Remove `Rust` from the local catalog and run `sync` + `agent-env preset disable Jeffrey`: verify (a) `Missing Preset` is reported and deployed `Rust` skills are preserved while Jeffrey-only skills are removed, (b) `rust-review = false` remains preserved in `[skills]`, and (c) the `.gitignore` block retains entries for the preserved copies, symlinks, and the shared state file (`git status` reports zero newly untracked managed files).
   - While `Rust` is still missing, run explicit `agent-env disable rust-best-practices`: verify `rust-best-practices = false` is recorded in `[skills]` and its guarded copy/symlinks/ledger entry are removed (while any other preserved member stays intact).
   - Restore `Rust` and run `sync`. Check that exclusions and unmanaged skills survive. Show additions and removals until `preset enable Rust` accepts them.
3. **Embedded `.git` protection**:
   - Deploy a clean skill `S`, run `git init` and commit its existing files inside `.agents/skills/S/` (so `live_hash == deployed_hash == central_hash`).
   - Verify: (a) `agent-env disable S` refuses with a Class B `Embedded Git Repository` blocker (preserving `.git`) unless confirmed / `--force`; (b) `agent-env sync --update` is a clean no-op while `S` is already in sync; (c) after changing a file in the central library copy (making `S` `Outdated`), `agent-env sync --update` refuses with `Embedded Git Repository` unless confirmed / `--force`.
4. **Concurrent mutation serialization & commit-time re-preflight**:
   - (a) Concurrent independent enables preserve both selections when both commits acquire the lock. A contending caller may receive a lock error. Replaying a previously reviewed independent edit must preserve the first selection.
   - (b) Start a TUI preset disable for `{A, B}` where `A` is modified and `B` is clean (confirmation dialog warns only about `A`), then modify `B` on disk before confirming: verify commit-time re-preflight under the lock aborts with zero writes and presents a revised confirmation listing `{A, B}`.
5. **Crash recovery (copy-swap, interrupted disable & `sync --update` retry)**:
   - (a) Simulate a crash after `sync --update` swaps `.agents/skills/S/` to `central_hash` but before writing the ledger (`live_hash == central_hash != deployed_hash`): verify `S` is classified as `Enabled (NeedRepair)` (not `Modified`), and `agent-env sync` repairs `deployed[S].content_hash` without `--force`.
   - (b) Simulate crashes during `disable S` after `.agent-env.toml` is written — both **before** deleting `.agents/skills/<S>` and **immediately after** deleting `.agents/skills/<S>` while its ledger entry and a dangling managed symlink remain: verify both `agent-env sync` and retrying `agent-env disable S` finish removing symlinks, `.agents/skills/<S>` (if present, respecting edit-loss/embedded-`.git` guards), and the ledger entry (leaving zero stranded `Unmanaged` copies).
   - (c) Interrupt `sync --update` after updating 1 of 2 `Outdated` skills (and also delete a symlink on the untouched `Outdated` skill): verify plain `agent-env sync` repairs the missing symlink while preserving the untouched skill's original `deployed_hash` and `Enabled (Outdated)` status (never misclassifying it as `Modified`), and retrying `agent-env sync --update` updates it cleanly without `--force`.
6. **Manifest-first execution & convergent recovery**:
   - (a) Injecting a manifest write failure during `preset enable` leaves zero skill copies, symlinks, or ledger entries on disk.
   - (b) Injecting an I/O failure *after* manifest write and the 1st skill's deployment leaves both `agent-env sync` and retrying `preset enable` converging to the exact same state (completing the 2nd skill without undoing the 1st).
7. **Unmanaged collision vs. fresh-clone adoption**:
   - (a) When `.agents/skills/review/` has no ledger entry and differs from the central library while `review` is added to the manifest, `sync` refuses to link or overwrite it (`Conflict (Unmanaged)`) until confirmed / `--force`.
   - (b) When `.agents/skills/review/` has no ledger entry and is byte-identical (`live_hash == central_hash`, simulating a fresh clone of vendored copies), `sync` adopts it cleanly into the ledger and creates symlinks.
8. **Resolved-path containment (even with `--force`)**:
   - Symlink `<project-root>/.codex/skills` to an external directory outside `<project-root>` (simulating `~/.codex/skills`). Verify both `agent-env enable foo` and `agent-env enable foo --force` fail unconditionally in preflight with zero writes outside `<project-root>` and zero manifest changes.
9. **Unconditional missing-source blocker**:
   - Run `agent-env enable A B`, `agent-env enable A B --force`, and TUI confirmation when `A` exists and `B` is missing from the library → verify all fail unconditionally leaving `A`, `.agent-env.toml`, ledger, and disk untouched.
10. **Effective-set `enable` idempotency & stale-override recovery**:
    - (a) Running `enable S` when `S` is already active via preset `P` leaves `.agent-env.toml` unchanged so disabling `P` later removes `S`.
    - (b) When `S` has a stale `[skills]` `false` override after the project accepts removal of `S` from `P`, running `enable S` replaces the stale override with `S = true` in `[skills]` and deploys `S`.
11. **All-or-nothing preflight on Class B conflicts & TUI cancel**:
    - When a 2-skill preset hits an unmanaged conflict on the 2nd skill (or the user cancels the TUI confirmation dialog), zero changes are written to `.agent-env.toml`, ledger, `.gitignore`, or disk; after resolving or passing `--force`, retrying converges cleanly.
12. **Obsolete symlink cleanup, shared-directory toggles & final-skill `.gitignore` cleanliness**:
    - (a) Deploy `S` when custom agent `foo` uses `.foo-old/skills`, change `foo`'s `project_relative_skills_dir` to `.foo-new/skills`, and run `sync` → verify `.foo-new/skills/S` is created, `.foo-old/skills/S` (recorded in ledger `links` and verified as a managed symlink) is removed, and a non-managed directory in `.foo-old/skills` is preserved untouched.
    - (b) Disabling one of two enabled agents sharing `.trae/skills` preserves the symlink and reports it as still linked, while disabling both removes managed symlinks and leaves unmanaged local files and empty directories intact.
    - (c) Enable a single skill with `gitignore = true` and then disable that final skill → verify `git status --porcelain` does not report `.agent-env.lock` as untracked.

---

## 8. Decision Summary

| Topic | Decision |
|---|---|
| Skills Manager integration | Read-only `skills-manager-cli >= 1.44.0 --json skills list` subprocess call (invoked without `--skills-root`, gated by pure read-only pre-flight checks on `$HOME/.skills-manager/skills-manager.db` + binary); Skills Manager presets are ignored |
| Per-user registry | `$XDG_CONFIG_HOME/agent-env/` (or `~/.config/agent-env/`, lockfile `registry.lock`) with one flat TOML file per MCP server (`mcps/<name>.toml`) and unified presets in `presets.toml` (`[presets.<name>]`, `skills`, `mcps`) |
| Deployment ledger | `.agent-env.state.toml` contains skill hashes and links plus MCP ownership and pending fingerprints. |
| Concurrency | Replay requests under `.agent-env.lock`, review changed work, and write the manifest before deployments. |
| Missing preset safety | Keep saved membership, show missing presets and their children, and clean up unrelated stale deployments. |
| Agent toggle semantics | Controls `agent-env`-managed symlinks for non-canonical directories (`project_relative_skills_dir != ".agents/skills"`), respecting shared target directories and transparently noting canonical/shared visibility |
| Empty `<agent>/skills/` directories | Leave intact when empty (do not prune) |
| Packaging | Single `agent-env` binary |

## 9. Project MCP deployment

The [MCP requirements](01_PRD.md#10-project-mcp-support) extend the v0.1
planner and executor. The [archived implementation plan](plans/archive/mcp_implementation_plan.md) records the implementation sequence and acceptance results.

### 9.1 Commands and project data

The [CLI reference](03_CLI_REFERENCE.md) defines unified selection and sync commands (without `--skill` or `--mcp` scope flags).
The CLI resolves matching skill and MCP names into edits before planning. Preset, agent and direct selection changes reconcile both domains immediately. Sync runs the same reconciliation without selection edits.

Relinquishment (`agent-env relinquish`) clears a conflicted record under lock and binds confirmation to the observed entry or its absence. `agent-env check` without explicit targets loads the project manifest before the registry and fails if the manifest is missing. Explicit server IDs and `--all` bypass manifest loading. Neither mode invokes Skills Manager.

Store MCP server selections and overrides in the `[mcps]` key-value table (`true` = enabled, `false` = disabled override) and unified preset selections in `[presets]`, keyed directly by human-readable server and preset names (`mcps/<name>.toml` file stems and `[presets.<name>]` table keys — no UUIDs). Both skills and MCP servers share the same unified `Edit` / `Request` manifest algebra (`project::edit`): enabling clears any `false` override and writes `true` only when no active preset already covers the item; disabling writes `false` when covered by a saved preset, and removes the key otherwise. Each preset in `presets.toml` holds both `skills = [...]` and `mcps = [...]`. Resolve the union of direct and preset selections, then subtract explicit `false` overrides. Store MCP ownership and pending writes in the `mcp` section of `.agent-env.state.toml`.
The managed ignore block covers private state and staging files across all mutations. Shared native config paths stay outside that block.

### 9.2 Planning and rendering

`PlannedMutation` carries the registry path for locked replay. Saved presets with MCP members, selected servers and ownership records require a readable registry. A project with none of these can proceed without a registry. All requests use the full diff and review rules in §4.1.

Resolve eligible agents from built-in adapter capabilities and the manifest, including agents with
canonical skill directories. Report unresolved enabled presets separately
from missing server definitions. If a still-selected server definition is
missing, retain its verified deployment on eligible agents.
Missing presets contribute their saved MCP names. Removing or refreshing a
preset releases only servers without another selection. Explicit disables and
agent ineligibility take precedence, subject to the usual ownership checks.

Check containment before reading or replacing MCP native config and private
state. Reject symlinked components below the resolved project root, including
dangling final symlinks. Accept an absent file or a regular file at the
destination. Recheck path type and containment under the lock and again before
replacement. For each target file, combine all its server actions into
one replacement. Each adapter owns its path, parser,
connection key set, and renderer. Preview and apply use the same renderer to
check platform support and translate the transport and credential references.
Removal and recovery have separate capability flags. Live compatibility
results are recorded in §9.4.
Patch the Codex TOML document in place in memory to preserve unrelated
comments and formatting. Keep credential references opaque.

Compare complete parsed entries for adoption and for recognizing a previously
observed edit. Compare canonical connection fields, including absent optional
keys, for ordinary drift. An unrelated native setting or formatting change
alone does not invalidate a plan or require renewed approval.
Report actions and field names in the review model. Keep native values and
parser excerpts out of diagnostics. Interactive actions bind confirmation to the proposed MCP actions when
a destructive change requires approval.

### 9.3 Commit and recovery

Before writing an agent's native file, record each pending change in
`mcp.owned[agent][server]`. An `OwnedEntry` has an optional `deployed`
connection fingerprint (absent for a new creation) and an optional
`pending` write. Its `before` field captures
the observed whole entry and `after` captures the intended connection. Each
uses a SHA-256 fingerprint or an explicit absence marker. A pending removal
has `after = "absent"`. Ownership-only adoption needs no native rewrite.

Native JSON files are parsed into `serde_json::Value`. When an object contains
a repeated key, only its last value survives parsing and serialization.

After locked replay, the writer reads the current native file once and
applies the batch in memory. Create a private sibling named
`.agent-env-mcp-stage.<nonce>`, preserve native access restrictions, write
and sync it. Verify the staging file identity, destination path safety and
parent directory identity, atomically replace the file and sync the directory.
There is no whole-file hash or final content reread. External writes to a
targeted entry after locked replay or to any part of the file after the
writer's read can be overwritten.

In one state update, record the deployed fingerprints, remove ownership
for deleted entries and clear completed pending writes. No inode or
approval is persisted.

| Live observation on retry | Result |
| --- | --- |
| Connection matches the pending target, including absence | Finalize ownership and evaluate current desired state. Recovery alone leaves native bytes intact. |
| Connection matches the previous deployment or the full entry matches the observed input | Replan against current definitions. Any remaining guard requires fresh confirmation. |
| Neither matches | Preserve the entry and report a recovery conflict. A focused action on another server may defer it. |

Status and preview classify entries without writes. Under the project lock,
sweep regular `.agent-env-mcp-stage.*` siblings only for adapters with verified
recovery support. Skip symlinks and leave gated targets untouched. Interrupted
files recover independently. `agent-env relinquish <agent> <id> --force`
rechecks the reviewed ownership and live entry and drops only the conflicting
record. It preserves the native file and project selection.

### 9.4 Target verification and open design work

| Candidate target | Project file | Evidence required before enabling a mapping |
| --- | --- | --- |
| Codex | `.codex/config.toml` | Discovery in a trusted workspace and an authenticated connection for each claimed mapping. |
| Claude Code | `.mcp.json` | Project discovery through client approval and authenticated connection for each claimed mapping. |
| Antigravity CLI (`agy`) | `.agents/mcp_config.json` | Verify workspace discovery, HTTP keys, credential references, and eligibility on a CLI-only install. An IDE-only installation does not qualify for the CLI target. |

Antigravity IDE support is deferred to `skills-companion-t1-cargo-scaffold-antigravity-ide-mcp-8tb`.
Its earlier results are retained below for that follow-up.

Record OS, client version, transport, credential mapping, eligibility, and
observed result for each tested combination. The per-user registry lives in
`$XDG_CONFIG_HOME/agent-env/` (when `XDG_CONFIG_HOME` is absolute) or
`~/.config/agent-env/` (with advisory lockfile `registry.lock`):
- **MCP servers (`mcps/<name>.toml`)**: one flat versioned TOML file per server (`version = 1`, optional `description`, `transport = "stdio" | "http"`, and transport fields directly at top level with no nested `[connection]` table, so future `[agents.<agent>]` tables can cleanly override default properties per agent). The filename stem `<name>` (`[A-Za-z0-9_-]+`, unique case-insensitively across `mcps/`) is the single source of truth for the server name and native MCP entry key. Non-`.toml` and hidden entries (such as `.DS_Store`) are ignored; malformed or non-regular `.toml` files fail the registry load strictly (`RegistryLoad::Failed`).
- **Unified presets (`presets.toml`)**: versioned TOML (`version = 1`) with `[presets.<name>]` tables keyed directly by unique trimmed preset name (no UUIDs), containing optional `description`, `skills = [...]`, and `mcps = [...]`.
Connections distinguish stdio from Streamable HTTP and store credential
references by environment variable name. The [README](../README.md#configure-the-per-user-registry-optional)
shows the registry format and manual bootstrap. Enable additional mappings
only after live verification. Validate the milestone against the
[release scenarios](proposals/archive/mcp-support.md#acceptance-scenarios).

The desktop MCP Library and unified Preset page use typed edits in `registry::editor` (including `Edit::PresetMember` with `PresetMember::Skill` and `PresetMember::Mcp`). A
registry-local lock (`registry.lock`) serializes writers across `presets.toml` and `mcps/`. The writer snapshots the directory tree (`root_dir`, `presets.toml`, `mcps/`, and every `mcps/*.toml` file's bytes, `(dev, ino)`, and mode), rejects symlinked files inside the registry directory (`OFlags::NOFOLLOW`), validates candidate files with the shared registry parsers (rejecting empty/invalid/duplicate preset names, invalid or case-colliding server names, and invalid skill names), and writes only the affected file(s) via synchronized private (`0600`) sibling temporary files before atomically installing them (`linkat` for first creation, `renameat` for updates). Renaming a server performs a crash-safe sequence (create `mcps/<new>.toml` or case-rename on APFS, atomically update `presets.toml` if any preset referenced the old name, then unlink `mcps/<old>.toml`). The desktop commits valid preset
text edits on blur or Enter (updating `ActiveRoute::Preset` when renamed), and commits server drafts through Save (pruning stale health entries after save). The MCP Library **Add server** split menu offers **Add stdio server** and **Add HTTP server**, which assign an available default name (`new-server`, `new-server-2`, …), write `mcps/<name>.toml`, and open the editor. When no project is open, the desktop empty workspace shows `Open project…`, recent project shortcuts, and catalog summary counts (`Unavailable` when a catalog failed to load). Skill Library cards keep source badges in the footer. Stdio starts
with the placeholder command `false`. HTTP starts with the loopback port-zero
endpoint `http://127.0.0.1:0/mcp`. Registry edits preserve the server's transport. The stdio command field parses shell-style quoting
into an executable and argument array. Deployment still hands the executable
and arguments directly to the client. The Environment table edits child and
source variable names. The last row in the Environment and Headers tables has a plus button
that becomes available when both cells are filled. Pressing it adds the
mapping to the draft and appends a blank row. An empty draft row is omitted
when saving. The sidebar and overview share `preset_actions`. Secondary click and the sidebar menu button target the row’s registry key independently of the active editor. The delete prompt captures the saved name, affected draft status, and referencing preset keys. A referenced server cannot be deleted. Each preset link opens its editor through the normal unsaved-changes check. Confirmation rechecks the preview before the registry writer validates the disk snapshot and membership under lock. Only deleting the active definition clears its draft. Project manifests and deployments remain unchanged. Preset membership updates advance the
metadata form to the committed registry revision and preserve its draft fields.

The project Resources list exposes missing-selection cleanup for a valid registry through `Edit::Set { enabled: false }` requests.
The shared engine revalidates under the project lock and reconciles the project using existing ownership and approval checks.
The [v0.3 implementation plan](plans/archive/v0.3_implementation_plan.md#storage-and-project-integration)
records the workflow and acceptance criteria.

Observations from Linux x86-64 during the 2026-12-03 compatibility run:

| Surface | Local version | Observation |
| --- | --- | --- |
| Codex CLI | 0.173.0 | The installed Linux CLI showed its folder trust prompt in an isolated home. Before trust, the workspace stdio process had not started and the local HTTP fixture had received no requests. After choosing **Trust and continue**, Codex saved the trust decision, the agent-env-generated stdio entry forwarded its environment variable through `env_vars`, and both `bearer_token_env_var` and `env_http_headers` authenticated against a loopback fixture. The separate app-server probe also discovered the fixture tools. |
| Antigravity CLI | 1.5.22 | The signed-in Linux CLI loaded `.agents/mcp_config.json` after its normal folder trust prompt. Before approval, the workspace file remained unopened and the fixtures received no requests. After approval, plain stdio and Streamable HTTP initialized. Both `serverUrl` and `url` worked with no credential and with a literal test header. The two tested environment-reference forms were passed unchanged in HTTP headers and failed to deliver the expected value to stdio children. The earlier isolated, signed-out runs opened only the global config. See [Google's workspace configuration documentation](https://antigravity.google/docs/mcp#global-and-workspace-server-configs). |
| Antigravity IDE (deferred) | Package 2.37.0-1 | The isolated headless IDE opened the global config, started its fixture, and stayed running through the probe. A Linux file-open watch recorded no open of the workspace config. Workspace discovery in a signed-in IDE and its normal trust flow remain unverified. See [Google's IDE MCP documentation](https://antigravity.google/docs/mcp?tab=ide). |
| Claude Code | 2.1.335 | The isolated Linux package install showed both its workspace trust prompt and a separate approval dialog naming the three agent-env-generated `.mcp.json` entries. The fixtures stayed idle through both prompts. After choosing **Enable selected**, the stdio child received the renamed environment variable and both HTTP entries authenticated through header expansion. A separate CLI probe also verified discovery with approval pending and successful connection after per-invocation approval. See [Claude Code's MCP documentation](https://code.claude.com/docs/en/mcp#project-scope). |

Skills Manager CLI 1.44.0 detected both interactive test profiles as
installed. It reported `codex` with project skills in `.codex/skills` and
`claude_code` with project skills in `.claude/skills`. The copied Skills
Manager database had Codex enabled and Claude Code disabled. These host settings do not restrict project deployment.

Global controls for both Antigravity clients authenticated to a loopback
fixture with a literal test header using either `serverUrl` or `url`.
Both clients sent the candidate HTTP references `${VAR}` and `${env:VAR}`
as literal strings. In stdio tests, a literal value in `env` reached the child
and neither reference form yielded the environment value. These observations
apply to the tested global config and versions. The signed-in CLI reproduced
the same results in workspace config. agent-env requires credential
references for configured authentication. The literal-header controls verify
the transport without establishing a supported credential reference.

With `agy` on the isolated `PATH`
and the CLI profile directory at `~/.gemini/antigravity-cli`, it reported
Antigravity as enabled with project skills in `.agents/skills`, but returned
`installed = false`. Adding `~/.gemini/antigravity` as a detection control
changed the result to `installed = true`. The tagged Skills Manager adapter
checks that app directory unless there is a user-configured skills path
override. For new manifests, agent-env checks for executable `agy` in an absolute
`PATH` directory to determine the Antigravity default. The project's
`[agents]` selection controls subsequent deployment. See the
[Skills Manager 1.44.0 adapter](https://github.com/xingkongliang/skills-manager/blob/v1.44.0/src-tauri/src/core/tool_adapters.rs).

agent-env generated plain stdio and unauthenticated `serverUrl` entries
using a real Skills Manager catalog from a disposable CLI-only profile with
`installed = false` and `enabled = true`. The signed-in Antigravity CLI
loaded both entries after workspace trust and initialized both fixtures.
The automated CLI fixture checks that
unsupported environment and HTTP references block apply.

Native macOS verification ran on macOS 27.2.1 (26B131), arm64.
A follow-up on 2026-12-21 used the release CLI, disposable projects and
loopback HTTP. Codex CLI 0.179.0 initialized all six supported mappings
(plain stdio, same-name environment, plain HTTP, bearer, header and combined).
The signed-out Antigravity CLI 1.6.1 probe again listed the global control
and omitted the workspace entry; with the signed-in macOS `agy` 1.6.1 profile
in a disposable project, `agent-env`-generated `.agents/mcp_config.json`
remained idle before the folder trust prompt, and after accepting trust and
opening `/mcp`, both plain stdio and unauthenticated `serverUrl` Streamable
HTTP initialized and advertised `fixture_tool`. Candidate `${VAR}` and
`${env:VAR}` references in HTTP `headers` and stdio `env` were still passed
literally by `agy` 1.6.1, matching Linux `1.5.22`, so credential references
remain unsupported for Antigravity CLI. With the signed-in macOS
Antigravity IDE 2.41.3 opening a disposable project containing
`agent-env`-generated `.agents/mcp_config.json`, both fixtures stayed idle
before opening/trusting the workspace, and both plain stdio and
unauthenticated `serverUrl` Streamable HTTP initialized cleanly after opening
the workspace in the IDE. Linux IDE verification and IDE credential-reference
checks remain tracked in `8tb`.
The earlier trust and lifecycle results follow.

| Client | Local version | Eligibility from Skills Manager 1.44.0 | Live result and enabled mappings |
| --- | --- | --- | --- |
| Codex CLI | 0.173.0 / 0.179.0 | Installed and enabled | Generated `.codex/config.toml` loaded after folder trust. Plain stdio, same-name environment forwarding, plain Streamable HTTP, bearer references, header references, and bearer with a custom header each initialized. Renamed environment references remain unsupported by the renderer. |
| Claude Code | 2.1.332 | Installed and disabled in the local catalog | Generated `.mcp.json` loaded after folder trust and separate server approval in the disposable profile. Plain stdio, same-name and renamed environment references, plain Streamable HTTP, bearer references, header references, and bearer with a custom header each initialized. |
| Antigravity CLI | 1.5.24 / 1.6.1 | Installed and enabled | The login shell resolved `agy`. The GUI launch PATH `/usr/bin:/bin:/usr/sbin:/sbin` did not. Signed-out `agy mcp list` discovered the CLI-created global fixture only. With the signed-in `agy` 1.6.1 profile in a disposable project, generated `.agents/mcp_config.json` stayed idle before folder trust, and plain stdio and unauthenticated `serverUrl` Streamable HTTP initialized after trust in `/mcp`. `${VAR}` and `${env:VAR}` stayed literal, so credential references remain unsupported. |
| Antigravity IDE | 2.41.3 | Installed and enabled | Signed-in macOS IDE kept fixtures idle before opening/trusting the workspace, then discovered and initialized both plain stdio and unauthenticated `serverUrl` Streamable HTTP from `agent-env`-generated `.agents/mcp_config.json`. Linux IDE verification and credential-reference checks remain deferred in `8tb`. |

Codex and Claude Code initialized the unmanaged sibling after a managed
stdio server was removed and after a seeded interrupted removal was
recovered. The unrelated setting survived, recovery preserved native bytes,
and a second Sync had no recovery work. On macOS, agent-env supports and has
live-verified rendering, discovery, and initialization for Codex, Claude Code,
and Antigravity CLI (plain stdio and unauthenticated Streamable HTTP).

Use the [live compatibility probe](../tests/live/mcp_compat.py) with Python 3.11
or later. It uses disposable projects and homes and a local HTTP fixture. Omit
`--agent-env` to test candidate native mappings on a new platform before enabling the
renderer. Use `--agent-env` to check the actual renderers and confirm both clients
connect using generated project configuration. The generated-config probe
passed for both verified Linux clients. Add `--interactive` to exercise the
native trust prompts in a disposable terminal. The interactive probe checks
that the stdio child and HTTP endpoint remain idle through workspace trust
and, in Claude Code, through the separate MCP approval dialog. The
interactive probe passed on Linux with generated and candidate native
configs. Pass `--mapping` to test a single transport or credential mapping.
Use `--agent-env target/debug/agent-env --mapping stdio --lifecycle` to
verify removal and recovery. The separate [Antigravity CLI probe](../tests/live/antigravity_compat.py)
checks signed-out discovery and the default GUI launch PATH.

```sh
cargo build --locked -p agent-env-cli
python3 tests/live/mcp_compat.py --interactive --agent-env target/debug/agent-env \
  --codex /path/to/codex --claude /path/to/claude
```

### 9.5 Live MCP Server Connection Probes, Background Health Monitor & Inspection (`src/mcp/probe.rs`, `src/mcp/health.rs`)

The CLI (`agent-env check`), the interactive TUI (automatic background checks for enabled MCP servers plus `c` manual recheck), and the desktop app (automatic view-triggered background checks, `Check all`, `Check`, `Test connection` and `Inspect`) share `agent_env::mcp::probe` and `agent_env::mcp::health`, built on the official Rust MCP SDK (`rmcp`):

- **Stdio (`Connection::Stdio`)**: Resolves configured `env` mappings from the host environment in memory, spawns the server via `rmcp::transport::TokioChildProcess` with `kill_on_drop(true)` and captured `stderr`, performs the MCP `initialize` / `notifications/initialized` handshake, queries advertised capabilities, and gracefully shuts down the child.
- **Streamable HTTP (`Connection::Http`)**: Resolves `bearer_token_env_var` and `header_env` in memory (marking custom header values sensitive), connects via `rmcp::transport::StreamableHttpClientTransport` (`reqwest` with `rustls`), completes the MCP handshake and capability queries, and cancels the session cleanly.
- **Batch checks**: `check_servers` probes multiple servers concurrently under a per-server timeout (default `10s`) and returns results in deterministic input order. Missing environment variables fail fast before launching processes or opening network connections, and secret values are never persisted or printed.
- **Background availability monitor (`src/mcp/health.rs`)**: `HealthMonitor` executes view-triggered probes on a single lazily spawned Tokio worker thread bounded to `DEFAULT_CONCURRENCY = 4` concurrent probes via a `tokio::sync::Semaphore`, streaming each server's `ProbeOutcome` back incrementally as it finishes without blocking the UI thread. Cached entries are fingerprinted by `Connection` with a `DEFAULT_TTL = 60s` freshness window on view re-entry and a monotonic generation counter so stale completions from superseded edits are discarded. Dropping the monitor closes the worker channel, aborts in-flight tasks (reaping stdio children via `kill_on_drop`), and shuts down cleanly.
  - **Desktop**: Automatically checks only enabled MCP servers when viewing a **Project** (no automatic probing when entering **MCP Library**, and no idle polling timer; the 100ms drain timer runs only while probes are in flight). Results appear as separate `Available` / `Unavailable` / `Checking…` badges on MCP Library cards (populated on demand via `Check all` / per-card `Check` or from cached Project/Inspect results), enabled Project Library rows, and the Project MCP Server detail `Server` card (alongside `Recheck`), and completed manual `Check` / `Inspect` runs update the shared cache via `record_outcome`.
  - **TUI**: Automatically checks enabled MCP servers when launched and whenever selections reload or change; pressing `c` force-checks the selected MCP server (including disabled servers), a selected preset's MCP members, or all enabled MCP servers, while `R` refreshes and rechecks enabled servers. Live availability appears in the `Status` column (when no higher-priority config/sync warning is active), the bottom `Status` pane, and the `Preview` view's `Availability:` line.
- **Full capability inspection**: `inspect_server` / `inspect_server_async` (default timeout `15s`) reuses the same transport setup to return an `InspectionReport` (convertible to a `ProbeOutcome` via `to_probe_outcome`) containing negotiated protocol version, `InspectedServerInfo`, server instructions, `InspectedCapabilities`, and concurrently fetched `tools/list`, `resources/list`, `resources/templates/list` (treating `-32601` Method Not Found as empty), and `prompts/list` results. The desktop app renders this in a dedicated read-only inspector page (`apps/desktop/src/mcp_inspector/`) with `Overview`, `Tools`, `Resources`, and `Prompts` tabs, live search filtering, and collapsible JSON schemas.
