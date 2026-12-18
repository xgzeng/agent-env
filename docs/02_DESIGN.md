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

The desktop project page places Refresh in the project header and groups agent and Git settings above the Library. Each agent uses one icon-only checkbox. Enabled agents have a full-opacity icon without a border. Disabled agents have a dimmed grayscale icon. The icon updates immediately when the agent is toggled. Hover tooltips show the agent name, and accessibility exposes the name and checked state. Vendor icons are embedded in the desktop executable and matched by catalog key. Custom and unrecognized agents use an initial. The workspace uses a dark sidebar and a separate project Library surface in both appearances. Newly opened projects appear first, and selecting an existing project preserves the order. Unified presets (`project::ItemKind::Preset`) group their indented member skills and MCP servers under a single disclosure and switch, and the inspector shows both member lists and the single selection state. The mutation engine preflights skill and MCP members together and scopes deployment to them. A single collapsible Others group follows the presets and contains matching skills and MCP servers that belong to no preset. Item names use a hue for each type. Enabled names use bold text and a tinted background that updates immediately with the Enabled switch. The shared disclosure controls update their arrow and expanded state immediately to keep the list stable when filtering. The Library begins with search and filters. Rows show catalog or registry descriptions when provided, with the Enabled switch at the right. An inline warning icon appears for actionable deployment states and reveals the reason on hover. Item details use a unified card-based layout across all three project item types: skills (`skills::project_skill_page`), presets (`presets::project_preset_page`, with a `PROJECT` status card, clickable member `Skills` and `MCP Servers` cards with per-project override switches, a live project `Enabled` switch, and an `Edit preset` jump link to the global editor), and MCP servers (`inspector.rs`, with a `PROJECT` deployment-targets card, a `SERVER` connection summary card, `Inspect server`, `Edit server`, and a live project `Enabled` switch). The workspace accent marks the active project. Library selections and project settings apply immediately. Controls use the Native Shell focus and press states. Project switches, row expansion, and deployment warnings update in place.

The Projects sidebar reserves a trailing slot for the remove button. The trash icon appears on row hover, with its own hover and press feedback. Delete on a focused project row performs the same action. Removal persists the revised recent-project list and clears the workspace if the removed project was active. The reveal and removal are immediate, so the icon tracks hover and the list reflects the saved order without motion.

The desktop **Library** section provides a browse-only **Skills** view (`apps/desktop/src/skills/`) alongside the editable **MCP** registry view. `skills::Viewer` loads the central Skills Manager catalog via `registry::load_skills(None)` (performing pure read-only preflight checks so an uninitialized machine shows an actionable warning card with zero writes under `$HOME/.skills-manager/`). The Skill Library renders a searchable 2-column card grid with scope filter chips (`All`, `Global`, `In presets`, `Standalone`), a preset dropdown sourced from `agent-env`'s `presets.toml`, and clickable tag/preset pills. Clicking any skill—from Skill Library, a Preset's Skills card, or a Project Library row—opens the unified skill detail view (`apps/desktop/src/skills/detail.rs`) displaying central path, source, clickable `agent-env` preset badges, tags, global agent badges, frontmatter, and natively rendered `SKILL.md` Markdown via `nsh_base::text_view()`; when entered from a project, the view also shows a header status pill, a live `Enabled` switch (for editable skills), a `PROJECT` deployment card (status, selection source, local `.agents/skills/<name>` copy path, and link diagnostics), and the local project `SKILL.md` when deployed. The sidebar **Presets** section lists all `agent-env` presets from `presets.toml` sorted by name beneath a clickable `PRESETS` header (showing preset count) that opens the **Presets** overview page (`apps/desktop/src/presets/overview.rs`) with search, composition filter chips, a 2-column card grid previewing member skills, MCP servers, and missing references, `Import from Skills Manager…` (`apps/desktop/src/presets/import_dialog.rs`, running on-demand sequential `skills list` + `presets list` in the background and committing selected presets atomically via `Edit::ImportPresets` with `Skip` or `MergeSkills`), `Add preset`, and card action menus. Selecting a preset opens the unified editable **Preset** detail page (`apps/desktop/src/presets/detail.rs`) with a `< Presets` back breadcrumb, inline Name and Description fields, a `Delete` button, an editable **Skills** card (listing all Skills Manager skills plus any missing referenced skills, with clickable rows to inspect `SKILL.md` and immediate enable switches), and an editable **MCP Servers** card.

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
    Engine --> Ledger["State Ledger (.agent-env.lock)"]
    Engine --> FS["Safe FS & Symlink Executor + Advisory Lock"]
    Engine --> Git["Git Inspector & Fenced .gitignore Manager"]
```

- **`agent` adapters (`src/agent/`)**: Built-in implementations of the unified `AgentAdapter` trait (`CodexAgent`, `ClaudeCodeAgent`, `AntigravityAgent`) owning agent identity, `SkillInstallDir` (`Canonical`, `SymlinkDir`, `None`), binary-only host install detection (merging current `PATH` with login-shell `PATH` via `$SHELL -lc 'printf "%s" "$PATH"'`), and encapsulated native MCP config inspection, preview, atomic staged writes, and crash-recovery staging cleanup (hiding native config file paths and formats behind the trait).
- **`skill::Skill`**, **`mcp::McpServer`** and **`preset::Preset`** are the shared definitions used by the registry, projects and clients. The `mcp` module also defines `Connection` and `McpTransportType` and validates server names and connections.
- **`registry`** loads and indexes skills, MCP servers and presets by name. Its private `skills_manager` module reads skills through the configured CLI and supports explicit preset imports. The TOML editor operates independently of skill loading. Registry load failures remain visible to project operations that need those definitions.
- **`project::Project`** owns a project root, a shared registry reference and a snapshot of local state. The CLI uses command planning for manifest-only selection changes. The TUI and desktop use interactive planning for immediate deployment. All three commit through the same lock and revalidation path. Explicit server checks and ownership relinquishment use only the inputs they need.
- **`project::mcp`** handles manifest selection changes, native deployment plans, writes, ownership journaling, recovery and relinquishment. It shares checked file access in `project::paths` with project locking and state storage.
- **`mcp`** provides connection probes, inspection and health monitoring independently of project state. Native configuration parsing and platform capability checks belong to `agent`.
- **`project::manifest` codec**: Parses, normalizes (lexicographically sorted key-value tables), and atomically writes `.agent-env.toml`.
- **Project state**: Stores skill and MCP deployment state on the same file that holds the project advisory lock. Each domain decodes its own section.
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
2. **Root-level state and lock file (`.agent-env.lock`)**:
   - Placing the file beside the project manifest keeps deployment metadata outside directories that agents scan for skills.
   - Without a deployment ledger, `sync` cannot distinguish a **stale previously deployed skill** (removed from `.agent-env.toml` or dropped from an upstream preset — should be cleaned up) from an **unmanaged user-authored local skill** in `.agents/skills/` (must never be touched). Recording `content_hash` and `links` per deployed skill solves stale vs. unmanaged ownership, 3-way drift classification (`In Sync` / `Outdated` / `Modified` / crash-reconciled `NeedRepair`), and cleanup of obsolete symlinks when an agent's target directory changes.

### 1.4 Why Manifest-First Commits & Persistent Lock File?

- **Manifest-first atomic commit**: If skill files and ledger entries were written *before* `.agent-env.toml` and the manifest write failed, a subsequent `agent-env sync` would read the old manifest, classify the newly deployed skills as `Stale`, and delete them — undoing the operation `sync` is supposed to recover. Writing `.agent-env.toml` atomically **first** (after all preflight checks pass under lock) establishes durable user intent so both retrying the command and running `agent-env sync` converge to the exact same state.
- **Keeping `.agent-env.lock` on disk**: Unlinking an advisory lock file on unlock introduces a classic Unix `flock` inode race (Process A unlinks while Process B locks the unlinked fd, allowing Process C to create and lock a new inode concurrently). Keeping the lock file on disk and including `/.agent-env.lock` in the managed `.gitignore` block (even after disabling the final skill) eliminates the race without polluting `git status`.

---

### 1.5 TUI Status, Agents Pane, and Item Actions

The TUI uses a single-view project layout without tabs. The main pane handles unified presets, skills, and MCP servers (and item previews via `Enter`), distinguishing member skills and MCP servers with `S` and `M` markers without exposing internal registry UIDs. `Space` applies the selected item toggle immediately. The renderer records row, agent chip, and `.gitignore` toggle positions from the current frame so mouse clicks use the visible layout and table scroll offset.

The `Status` pane sits below the main pane in both list and preview views, followed directly by a dedicated `Agents (Ctrl+)` pane above the two-row footer. Each eligible project agent renders on the left side of the `Agents (Ctrl+)` pane with its enabled/disabled indicator (`●`/`○`) and index (`1`–`9`) to toggle it immediately via `Ctrl+1`–`Ctrl+9`, while the clickable managed `.gitignore` toggle (`●`/`○` + `g`, toggled via `Ctrl+g`) displaying the live Git tracking status aligns to the right edge of the same pane; `TerminalGuard` enables Kitty/CSI-u keyboard disambiguation (`DISAMBIGUATE_ESCAPE_CODES`) when supported by the terminal and restores it on exit or panic. The renderer measures the wrapped `Status` paragraph and wrapped `Agents` rows at the width inside their borders, preserves the main pane's eight-row minimum where possible, and marks clipped content with an ellipsis in the bottom border.

The Repair shortcut (`r`) acts on the selected item. It repairs the links and updates the deployed copy of a selected skill, or reconciles the native configuration of a selected MCP server. For a unified preset it acts on its member skills and MCP servers. Drift labels and filters use observations captured on open, refresh, or after an action. The shared executor runs preflight, requests confirmation for destructive changes when needed, and rechecks the plan under the project lock.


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
| Central skill catalog & global deployments | `skills-manager-cli --json skills list` | `name`, `description`, `path`, `tags`, `source_type`, `source_ref`, `deployed_to` |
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
# Project-level presets, skill & MCP overrides, and agent exclusions for agent-env.
# Canonical copies (.agents/skills/) are always deployed for effectively enabled skills.
version = 1
# Automatically keep the managed .gitignore block synced on changes (default: true).
gitignore = true

[presets]
Rust = true
search = true

[skills]
idea-wizard = true
rust-review = false

[mcps]
local-search = true
remote-search = false

[agents]
codex = false
```

**Serialization & default invariants**:
- Missing file is valid and represents the empty default (`version = 1`, `gitignore = true`, all tables empty). Created lazily on first mutating command or `agent-env init`.
- Unsupported schema versions (`0` or `> 1`) and unknown top-level fields fail fast with a schema/parse error.
- Each section (`[presets]`, `[skills]`, `[mcps]`, `[agents]`) is a `ToggleMap` (`BTreeMap<String, ToggleEntry>`), so keys are automatically deduplicated and sorted lexicographically for deterministic Git diffs. Empty sections are omitted on write.
- On deserialization, each `ToggleEntry` accepts either boolean shorthand (`foo = true` / `foo = false`) or table form (`foo = { enabled = true }` / `[section.foo]\nenabled = true`). Serialization writes the canonical compact boolean form.
- Unknown/missing presets in `[presets]` and missing skills/servers in `[skills]` / `[mcps]` are **preserved verbatim** on read/write (never silently dropped). Unknown or globally-disabled agent keys in `[agents]` are ignored during symlink and MCP target calculation without erroring.

### 3.3 Private Deployment State (`.agent-env.lock`)

The file is a versioned TOML document with a SHA-256 checksum in its first comment.
An empty lock file has empty deployment state. The snapshot can contain a
`skills` section with deployed skills, their content hashes, timestamps, and
recorded symlinks. It also records `pending_cleanup` before staged swaps or
deletions. Each cleanup record specifies an operation (`tmp`, `old`, or `del`),
a skill name, and a 16-digit hexadecimal nonce. Recovery validates the record
and containment of the derived path under `.agents/skills/` before deleting it.

The `mcp` section contains ownership fingerprints and pending native file
replacements. A scoped mutation validates its own section and preserves the
other section.

### 3.4 Advisory Lock and Durable State Updates

The file is opened with a non-blocking exclusive OS advisory lock for mutation
and is kept on the same inode across writes. To persist either section, Agent
Companion syncs a temporary snapshot, publishes it as
`.agent-env.lock.recovery`, and syncs the directory. It then
rewrites and syncs the original locked file in place before removing the recovery
copy and syncing the directory again.

Read-only operations prefer a published recovery snapshot. If a read overlaps a
write and the primary checksum fails, it retries. Sync replays the recovery copy
under the lock before continuing.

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
- `resolved_presets` = presets in `manifest.presets.enabled` that exist in `agent-env`'s `presets.toml` (matched by exact trimmed `name`).
- `missing_presets` = presets in `manifest.presets.enabled` absent from `presets.toml` (`Missing Preset`).
- `any_missing_preset = !missing_presets.is_empty()`.
- `covered_by_enabled_preset(S)` = true iff `∃ P ∈ resolved_presets` such that `S ∈ P.skills`.
- **Effective enabled skill set**:
  ```
  effective_enabled = ( (⋃_{P ∈ resolved_presets} P.skills) ∪ manifest.skills.enabled ) \ manifest.skills.disabled
  ```

#### Exact Manifest & Disk Transition Rules (Idempotent)

1. **Enable single skill `S`**:
   - If `S` is missing from the local Skills Manager library: **Class A hard blocker** (abort before any write).
   - If `S ∈ effective_enabled`:
     - **Manifest**: No-op (MUST NOT add `S` to `skills.enabled` if already active via a preset, ensuring a future `preset disable` still removes `S`).
     - **Disk**: Reconcile if `S` is `Enabled (NeedRepair)` (copy/adopt/repair links & ledger).
   - If `S ∉ effective_enabled`:
     - Remove `S` from `skills.disabled` (if present).
     - If `covered_by_enabled_preset(S)` is true: `S` enters `effective_enabled` via preset inheritance (do not add to `skills.enabled`).
     - If `covered_by_enabled_preset(S)` is false (including when `S` had a stale `skills.disabled` override after upstream removed `S` from its preset): add `S` to `skills.enabled`.
     - Materialize `.agents/skills/<S>`, active non-canonical symlinks, and ledger entry.

2. **Disable single skill `S`**:
   - **Branch A — `S ∈ effective_enabled` OR (`S ∈ ledger.deployed` AND `any_missing_preset`)**:
     - Remove `S` from `skills.enabled` (if present).
     - If `covered_by_enabled_preset(S)` OR `any_missing_preset`: add `S` to `skills.disabled` (explicit user disable overrides the passive missing-preset safeguard and guarantees `S` stays disabled when the missing preset returns).
     - Remove managed symlinks, delete `.agents/skills/<S>` if present (subject to edit-loss & embedded-`.git` Class B guards), and remove `S` from `ledger.deployed`.
   - **Branch B — `S ∉ effective_enabled` and NOT (`S ∈ ledger.deployed` AND `any_missing_preset`)**:
     - If `S ∈ ledger.deployed` (e.g., an interrupted prior `disable` after manifest write, whether `.agents/skills/<S>` still exists on disk or was already deleted): run the **exact same guarded removal path** as `sync` / Step 3c — unlink managed symlinks first, delete `.agents/skills/<S>` if present (subject to edit-loss & embedded-`.git` Class B guards, keeping `S` in `ledger.deployed` until `.agents/skills/<S>` is gone), and only then remove `S` from `ledger.deployed`.
     - Else if dangling managed symlinks exist for `S`: unlink those residual managed symlinks.
     - Prune `S` from `skills.disabled` **only if** `!any_missing_preset && !covered_by_enabled_preset(S)`; otherwise leave `manifest` untouched.

3. **Enable preset `P`**:
   - If `P` is missing from `presets.toml`: **Class A hard blocker**.
   - If `P ∈ manifest.presets.enabled`: no-op on manifest; reconcile any `NeedRepair` member skills on disk (and stage/reconcile MCP members).
   - Else: add `P`'s `name` to `manifest.presets.enabled` and materialize all `S ∈ P.skills \ manifest.skills.disabled` (all-or-nothing preflight across all member skills and MCP servers).

4. **Disable preset `P`**:
   - Remove `P` from `manifest.presets.enabled`.
   - **Override pruning safeguard**: Recompute `any_missing_preset` over remaining `manifest.presets.enabled`.
     - If `!any_missing_preset`: prune any `X ∈ manifest.skills.disabled` no longer covered by any remaining enabled preset.
     - If `any_missing_preset`: preserve **all** `manifest.skills.disabled` entries intact (preventing a temporarily missing preset from erasing explicit user exclusions).
   - Remove skills that dropped out of `effective_enabled` **only if** `!any_missing_preset` (if `any_missing_preset`, passive stale cleanup is deferred per Section 4.3).

5. **Agent symlink toggles (`agents disable`, `agents enable`, `agents reset`)**:
   - Installed, globally enabled agents with a non-canonical project skills directory can be toggled for symlinking. Installed, globally enabled MCP targets can also be toggled, including targets that use the canonical skill directory. This applies to Antigravity CLI when `agy` is detected. Canonical skill copies stay available, and MCP targeting takes effect on the next MCP-inclusive sync.
   - **Shared-directory link rule**: Multiple non-canonical agents may share the same `project_relative_skills_dir` (e.g., `trae` and `trae_cn` share `.trae/skills`; `amp` and `replit` share `.config/agents/skills`). A target directory `D` is **actively linked** iff **at least one** installed & globally-enabled agent with `project_relative_skills_dir == D` is **not** in `manifest.agents.disabled`:
     ```
     active_target_dirs = { a.project_relative_skills_dir
                            | a ∈ sm_agents, a.installed, a.enabled,
                              a.project_relative_skills_dir != ".agents/skills",
                              a.key ∉ manifest.agents.disabled }
     ```
   - When an agent is added to `manifest.agents.disabled` while another active agent still uses the same `D`, symlinks in `D` are preserved and UI/CLI output explicitly notes `disabled (shared dir <D> still linked via <other_agent>)`.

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
| `Stale` | `!in_eff && in_ledger` (**whether `on_disk` is true OR false**) | - If `any_missing_preset`: passive `sync` **blocks stale cleanup**, warns `Missing Preset`, and preserves copy/links/ledger.<br>- If `!any_missing_preset` (or explicit `disable S`): removes managed symlinks (`recorded_links` + active dirs), deletes `.agents/skills/<S>` if `on_disk` (guarded by Class B edit-loss if `live_hash != deployed_hash && (!in_lib || live_hash != central_hash)` and Class B embedded-`.git` if `has_git`), and deletes `S` from `ledger.deployed`. If `!on_disk`, cleans up dangling symlinks and orphaned ledger entry immediately with no guard needed. |
| `Disabled (Override)` | `!in_eff && S ∈ manifest.skills.disabled && (covered_by_enabled_preset(S) || any_missing_preset)` (once not `Stale`) | Displayed with `override off` badge. |
| `Unmanaged` | `!in_eff && !in_ledger && on_disk` (with `SKILL.md`) | Strictly read-only visibility — never symlinked, modified, gitignored, or deleted. |
| `Enabled + Global` | Any `Enabled (*)` state above where `deployed_to` in Skills Manager is non-empty | Secondary badge indicating global deployment coexists/is shadowed by project copy. |
| `Global Only` | `!in_eff && !in_ledger && !on_disk && !deployed_to.is_empty()` | Read-only visibility showing global agent badges. |
| `Library Only` | `!in_eff && !in_ledger && !on_disk && deployed_to.is_empty()` | Available in central library to enable. |

The shared project model (`src/project/items.rs`) indexes `ProjectItem` values by `ItemKind::{Preset, Skill, McpServer}` and stable name/ID, storing combined preset membership (`PresetData { registry_id, skills, mcps }`) on `ItemKind::Preset` items. Both interactive views show the current selection, including direct pins and exclusions, and derive repair status from the observed deployment. For each selected MCP server the model accounts for all eligible clients, including uninspectable targets, and retains outstanding ownership work for other targets. Recovery takes precedence over an in-sync entry on the same target. The desktop item details show Mixed when target outcomes differ and No eligible target for an enabled server with no deployment destination or outstanding work.

The shared `Project` keeps a Rust `ProjectSnapshot` for the open project. It holds the manifest and ledger fingerprints, evaluated skills, registry read outcome, and native file observations for eligible or previously managed targets. Each interactive project action plans and applies one intent immediately. A confirmation prompt holds the proposed plan until approval or cancellation. Cancelling drops the plan and leaves the displayed selection intact. An MCP or preset item plan limits native edits and ownership changes to the selected server or preset's `mcps` (skipping the MCP phase entirely when a preset has zero MCP servers and no orphaned MCP cleanup). If an unrelated server has unresolved recovery in a shared native file, run `agent-env sync` to recover that file before retrying the item action. `PlannedMutation` carries the resolved `registry_path` so locked revalidation (`revalidate_under_lock`) reloads the same registry and compares both planned `target_manifest`/`skill_ops` and planned MCP file operations against the locked preflight. Refresh builds a replacement snapshot. A manifest or ledger read failure leaves the previous view available, and a failed reload after an action restricts writes until a successful reload. A malformed registry blocks operations that require it. After partial completion the frontends report completed and outstanding operations and reload committed state. Recovery data persists on disk for retries. Closing the desktop window quits the app.

---

## 5. Safety Invariants, Concurrency & Crash-Recovery Protocol

### 5.1 Resolved-Path Containment Invariant (Class A — Unconditional)

Before writing, creating, unlinking, or deleting **any** path `P` (`.agent-env.toml`, `.agent-env.lock`, its temporary recovery files, `.gitignore`, `.agents/skills/<name>`, temporary staging dirs, `<agent_skills_dir>/<name>`, or obsolete `links` read from `.agent-env.lock`):

1. Compute `canonical_project_root = fs::canonicalize(project_root)`.
2. Validate every skill name is a single safe path segment: non-empty, not `.` or `..`, and contains no `/`, `\`, or NUL bytes.
3. Validate every relative agent directory (`project_relative_skills_dir`) and ledger `link` is a relative path with zero `..` (`ParentDir`), root, or prefix components.
4. Walk upward from `P.parent()` to find the deepest existing directory ancestor `A` on disk, compute `resolved_parent = fs::canonicalize(A)`, and verify:
   - `resolved_parent` starts with `canonical_project_root` (rejects symlinked parent directories such as `<project>/.codex/skills -> ~/.codex/skills` that escape the repository).
   - `resolved_parent` does **NOT** overlap `$HOME/.skills-manager`, any central skill's canonicalized `path`, or any agent's canonicalized global `skills_dir`.
5. When creating intermediate parent directories (e.g., `.codex/skills`), verify each existing segment via `symlink_metadata` is a real directory (not a symlink escaping the project) or re-verify `fs::canonicalize` of the created parent before writing the final entry.

Any violation is a **Class A unconditional hard blocker** — never bypassed by `--force` or TUI confirmation.

### 5.2 Blocker Taxonomy

| Class | Bypassable? | Conditions |
|---|---|---|
| **Class A — Unconditional Hard Blockers** | **NEVER** (not even with `--force`; CLI must never suggest `--force`; TUI shows error notice with no confirm button) | 1. **Missing source skill, preset, or MCP server**: Requested skill (`enable A B` where `B` is missing) is absent from Skills Manager, or requested preset/server is absent from `presets.toml` / `mcps/<name>.toml`.<br>2. **Path containment / malformed path violation**: Section 5.1 check fails.<br>3. **Concurrent mutation / lock contention**: `.agent-env.lock` is held by another process, OR the manifest, relevant state section, or registry files changed between planning and commit. |
| **Class B — Confirmable Blockers** | **Yes** — via TUI Confirmation Dialog or CLI `--force`, **only when zero Class A blockers exist** | 1. **Unmanaged conflict**: Foreign file/dir/symlink at `<agent_skills_dir>/<name>`, or `Conflict (Unmanaged)` at `.agents/skills/<name>/` (`!in_ledger && live_hash != central_hash`).<br>2. **Edit-loss guard**: Deleting or overwriting a ledger-tracked `.agents/skills/<name>/` where `live_hash != deployed_hash && live_hash != central_hash`.<br>3. **Embedded Git repository**: Deleting or overwriting `.agents/skills/<name>/` when an embedded `.git` directory or worktree gitfile exists inside it (even if `live_hash == deployed_hash`). |

### 5.3 Three-Phase Transactional Execution Order

Every mutating operation (`enable`, `disable`, `preset enable`, `preset disable`, `sync [--update]`, `agents enable/disable/reset`, `gitignore`, `init`) executes in three strict phases:

#### Phase 1 — Snapshot, Plan & Preflight (Zero Writes)
1. Record a concurrency snapshot `(toml_bytes_hash_or_absent, skill_section_hash_or_absent)` of `.agent-env.toml` and the skill section of `.agent-env.lock`. Both CLI and TUI run Phases 1–2 lock-free so aborted/cancelled operations perform zero disk writes (never creating `.agents/` or `.agent-env.lock`), acquiring the project lock only at Step 3a.
2. Compute the complete target `.agent-env.toml`, per-skill copy/adopt/update/delete operations, symlink create/unlink operations (including `recorded_links \ desired_links`), target ledger updates, and managed `.gitignore` update.
3. Evaluate Section 5.1 containment and scan **all** affected paths up front, collecting every Class A and Class B blocker across the entire batch (e.g., if the 2nd skill in a preset has a blocker, find it before touching the 1st skill).

`sync --dry-run` uses this same planner with the requested `--update` setting
and stops before the commit path. It reports planned skill and symlink work,
manifest changes, pending cleanup, managed `.gitignore` reconciliation, warnings,
and preflight blockers. It makes zero project writes and never acquires the
project lock. The preview uses the usual Skills Manager catalog reads described
in Section 2.3. Hard blockers cause a nonzero exit. Confirmable blockers also
cause a nonzero exit unless `--force` is present, and are shown in either case.
An applying sync performs its own preflight and lock-time checks.

#### Phase 2 — Gate on Blockers (Zero Writes on Abort/Cancel)
- If **any Class A blocker** exists: abort immediately with **zero writes** (even with `--force`).
- Else if **any Class B blocker** exists:
  - **CLI without `--force`**: abort with **zero writes**, list all Class B blockers, and mention `--force`.
  - **CLI with `--force`**: proceed to Phase 3.
  - **TUI**: display Confirmation Dialog listing the exact set of Class B blockers (`confirmed_blockers`, keyed by `(path, blocker_kind, live_hash_or_meta)`). If cancelled, return with **zero writes**.

#### Phase 3 — Lock, Full Re-Preflight Under Lock, Manifest-First Write & Incremental Materialization
- **Step 3a (Acquire lock & full re-preflight under lock)**:
  1. Check the lock path and acquire an exclusive non-blocking `flock` on `.agent-env.lock` in the project root. Keep the file on disk after unlocking. If another process holds the lock, abort with a Class A error.
  2. Re-read `.agent-env.toml` and the skill section of `.agent-env.lock` and compare against the Phase 1 concurrency snapshot. If either changed, release lock and abort with Class A stale-snapshot error (**zero writes**; TUI auto-refreshes view).
  3. **Re-run full preflight across every affected disk path under lock** (re-checking containment, live directory hashes, embedded `.git` markers, and foreign symlink/file conflicts):
     - If any Class A blocker appeared: release lock and abort (**zero writes**).
     - If any Class B blocker appeared or changed such that `current_blockers ⊈ confirmed_blockers` (for example, an external editor saved an edit to skill `B` while the user was confirming deletion of skill `A` in the TUI): release lock with **zero writes**; in TUI, update the plan and open a **revised Confirmation Dialog** showing the full updated blocker list.
- **Step 3b (Write `.agent-env.toml` atomically FIRST)**:
  - If the manifest content changed (or `agent-env init`), write to `.agent-env.toml.tmp.<pid>` in `<project-root>`, `sync_data`, and `fs::rename` over `.agent-env.toml` **before** modifying any skill directory, symlink, or ledger entry.
  - *Invariant*: If writing `.agent-env.toml` fails, **zero** skill copies, symlinks, ledger records, or `.gitignore` lines have been touched.
- **Step 3c (Materialize disk state & persist ledger incrementally)**:
  - **Removals (`disable` / `Stale`)**:
    1. Unlink all managed symlinks for `<S>` (`recorded_links` ∪ active target dirs) **first** (so agents never observe a symlink pointing at a half-deleted directory).
    2. Delete `.agents/skills/<S>/` (if present; move to `.agents/skills/.del-<S>-<nonce>` then `remove_dir_all` so directory disappearance is atomic).
    3. Remove `<S>` from the skill section of `.agent-env.lock`.
  - **Deployments / Updates / Adoptions**:
    1. If copying/updating files: copy from `<central_path>` into `.agents/skills/.tmp-<S>-<nonce>`; if replacing an existing `.agents/skills/<S>`, swap via temporary backup `.agents/skills/.old-<S>-<nonce>`, `rename` `.tmp` → `<S>`, and `remove_dir_all(.old)`.
    2. Reconcile symlinks: unlink obsolete managed links in `recorded_links \ desired_links`, and create/replace symlinks in `desired_links`.
    3. Update `ledger.deployed[S]` via atomic write + `rename` immediately after each skill completes:
       - If files were copied/updated from the central library, adopted on fresh clone (`live_hash == central_hash`), or hash-repaired after an interrupted copy swap (`live_hash == central_hash && deployed_hash != central_hash`): set `content_hash = central_hash`, `deployed_at = now`, and `links = desired_links`.
       - If performing a **link-only reconciliation** without copying/verifying matching central content (e.g., plain `agent-env sync` or agent toggle on an `Enabled (Outdated)` or `Enabled (Modified)` skill): update **only `links = desired_links`** and **preserve the existing `content_hash` and `deployed_at`** unchanged (so an untouched `Outdated` copy stays `Outdated` rather than appearing `Modified`).
  - **Managed `.gitignore`**: If `manifest.gitignore == true` or `.gitignore` already contains a managed block (whenever managed state or changes exist), or when running `agent-env gitignore`, update `.gitignore` atomically (Section 6.2). On `agent-env gitignore --remove`, strip the managed block and set `gitignore = false`.
  - Release the advisory lock and leave the state file on disk.

### 5.4 Crash-Recovery & Convergence Matrix

| Interruption Window | On-Disk State After Crash | Recovery on Retry of Original Command | Recovery on `agent-env sync` |
|---|---|---|---|
| Crash **before or during Step 3b** (manifest `rename` fails) | Old manifest, untouched skills/links/ledger | Re-plans from clean initial state | No-op (clean initial state) |
| Crash **after Step 3b** during multi-skill `enable` / `preset enable` (1st skill done, 2nd not copied) | New manifest has both; 1st skill `In Sync`; 2nd skill `Enabled (NeedRepair)` (`!on_disk`) | `enable`/`preset enable` sees manifest already updated, deploys 2nd `NeedRepair` skill | `sync` deploys 2nd `NeedRepair` skill (exact same converged state!) |
| Crash **between atomic copy swap and ledger write** during `sync --update` | `.agents/skills/<S>` has `live_hash == central_hash`, ledger still has old `deployed_hash` | Classified as `Enabled (NeedRepair)` (`live == central != deployed`), **not** `Modified`; repairs ledger hash without `--force` | Repairs ledger hash and symlinks without `--force` |
| Crash **during `disable S` after Step 3b manifest write** (either before OR after deleting `.agents/skills/<S>`) | Manifest excludes `S`; `ledger.deployed[S]` still exists (with `.agents/skills/<S>` still on disk or already deleted) and managed symlinks may remain | `disable S` Branch B runs the same guarded removal path: unlinks managed symlinks, deletes `.agents/skills/<S>` if present (keeping ledger entry until gone), then removes `ledger.deployed[S]` | `Stale` (`!in_eff && in_ledger`) runs the exact same guarded removal path and converges to the same clean state |
| Crash **mid-batch during `sync --update`** (skill 1 updated, skill 2 still `Outdated`) | Skill 1 `In Sync` (or `NeedRepair` if before ledger write); Skill 2 `Enabled (Outdated)` | Retrying `agent-env sync --update` updates Skill 2 | Plain `agent-env sync` repairs any interrupted ledger/links on Skill 1 while intentionally leaving untouched `Outdated` Skill 2 alone |

---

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
/.agent-env.lock.recovery
/.agent-env.lock.tmp.*
/.agents/.agent-env-mcp-stage.*
/.agents/skills/rust-best-practices/
/.agents/skills/rust-review/
/.codex/.agent-env-mcp-stage.*
/.codex/skills/rust-best-practices
/.codex/skills/rust-review
# <<< agent-env managed <<<
```

**Exact entry-generation rules**:
1. Compute `managed_ignore_entries` as the sorted, deduplicated union of:
   - `/.agent-env.lock`, its recovery copy, and the reserved temporary state and MCP staging paths whenever the lock exists. Disabling the last skill retains these rules.
   - For every skill `S ∈ effective_enabled`: `/.agents/skills/<S>/` and `/<D>/<S>` for each `D ∈ active_target_dirs`.
   - For every **deferred/preserved deployment** `S ∈ ledger.deployed` still remaining after the transaction (e.g., preserved due to `any_missing_preset` or unconfirmed edit-loss): `/.agents/skills/<S>/` (if present) and `/<link>` for each `link ∈ ledger.deployed[S].links`.
2. **Never** emit a blanket `/.agents/skills/` ignore rule (which would hide `Unmanaged` project-local skills), and **never** emit `/.agent-env.toml`.
3. **Block update / removal rules**:
   - On `agent-env gitignore --remove`: strip the fenced block (and any single trailing blank line introduced with it) from `.gitignore`, preserving all user lines outside the markers verbatim, and set `gitignore = false` if `.agent-env.toml` exists.
   - On `agent-env gitignore`: set `gitignore = true` if `.agent-env.toml` exists, and update `.gitignore` as below.
   - On any other mutation (`init`, `enable`, `disable`, `preset`, `agents`, `sync`, `update`): automatically update `.gitignore` whenever (`manifest.gitignore == true` or `.gitignore` already contains a managed block) and managed state or changes exist (leaving untouched empty workspaces as pure no-ops on `sync`).
   - Otherwise, when updating `.gitignore`:
     - If `managed_ignore_entries` is non-empty: replace the existing fenced block in-place (or append after a newline if absent; create `.gitignore` if missing) via atomic temp-file write + `rename`.
     - Remove the fenced block automatically **only when `managed_ignore_entries` is completely empty** (i.e., `effective_enabled` is empty, `ledger.deployed` is empty, AND `.agent-env.lock` is absent).
4. **Git index safety**: Never execute `git rm --cached`. If any path in `managed_ignore_entries` is currently tracked in the Git index (`git ls-files`), emit an informational warning explaining that already-committed files remain tracked by Git until manually untracked.

---

## 7. Verification & Acceptance Test Specification

All 12 integration & acceptance scenarios below MUST be implemented as automated tests (passing plain `Registry` structs to engine tests, and using `--skills-manager-cli` fixture scripts or isolated `HOME=<temp>` directories for end-to-end CLI tests):

1. **CLI pre-flight & refresh safety**:
   - Pointing `$HOME` at an uninitialized temp dir fails pre-flight with zero files or directories created.
   - Refreshing (`skills list`) against an initialized `skills-manager-cli >= 1.44.0` fixture creates zero new files, leaves central skill files byte-identical, and leaves all logical catalog/setting values unchanged (accounting for `skills-manager-cli`'s own `updated_at`/`added_at` reindex timestamps in `scenarios*`).
2. **Missing preset safeguards (stale cleanup, override pruning, explicit disable & `.gitignore`)**:
   - Deploy preset `Rust` (`rust-best-practices`, `rust-review`) with `gitignore = true`, alongside an `Unmanaged` `.agents/skills/my-local-skill/SKILL.md`. Also enable preset `Jeffrey` and disable `rust-review` (`[skills] rust-review = false`).
   - Remove `Rust` from the local catalog and run `sync` + `agent-env preset disable Jeffrey`: verify (a) `Missing Preset` is reported and deployed `Rust` skills are preserved, (b) `rust-review = false` remains preserved in `[skills]`, and (c) the `.gitignore` block retains entries for the preserved copies, symlinks, and the shared state file (`git status` reports zero newly untracked managed files).
   - While `Rust` is still missing, run explicit `agent-env disable rust-best-practices`: verify `rust-best-practices = false` is recorded in `[skills]` and its guarded copy/symlinks/ledger entry are removed (while any other preserved member stays intact).
   - Restore `Rust` and run `sync` → verify both `rust-review` and `rust-best-practices` remain `Disabled (Override)` and `my-local-skill` survives; also verify a resolved preset dropping a member cleans up that clean member on `sync`.
3. **Embedded `.git` protection**:
   - Deploy a clean skill `S`, run `git init` and commit its existing files inside `.agents/skills/S/` (so `live_hash == deployed_hash == central_hash`).
   - Verify: (a) `agent-env disable S` refuses with a Class B `Embedded Git Repository` blocker (preserving `.git`) unless confirmed / `--force`; (b) `agent-env sync --update` is a clean no-op while `S` is already in sync; (c) after changing a file in the central library copy (making `S` `Outdated`), `agent-env sync --update` refuses with `Embedded Git Repository` unless confirmed / `--force`.
4. **Concurrent mutation serialization & commit-time re-preflight**:
   - (a) Run concurrent `enable A` and `enable B` (parallel CLI runs and stale-snapshot TUI commit after CLI enables `A`): verify either both `A` and `B` survive, OR one caller cleanly receives a lock/stale-snapshot Class A error with zero lost updates.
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
    - (b) When `S` has a stale `[skills]` `false` override after upstream removes `S` from `P`, running `enable S` replaces the stale override with `S = true` in `[skills]` and deploys `S`.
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
| Deployment ledger | Local `.agent-env.lock` records deployed skill names, deployed SHA-256 hashes, and project-relative `links` |
| Transaction, concurrency, blocker classes & containment | Persistent advisory lock (`.agent-env.lock`) + manifest/ledger snapshot check + full preflight re-check under lock (re-prompts TUI if a new edit/conflict appears while a dialog is open); Class A hard blockers vs. Class B confirmable blockers (including embedded `.git`); **manifest-first** atomic write and crash-reconciled recovery |
| Missing preset safety | Any unresolved preset in `[presets]` (`Missing Preset`) blocks passive `sync` stale cleanup, preserves `[skills]` `false` overrides during preset disables, and retains managed `.gitignore` entries for deferred deployments; explicit `disable <skill>` records `<skill> = false` in `[skills]` and removes the guarded deployment |
| Agent toggle semantics | Controls `agent-env`-managed symlinks for non-canonical directories (`project_relative_skills_dir != ".agents/skills"`), respecting shared target directories and transparently noting canonical/shared visibility |
| Empty `<agent>/skills/` directories | Leave intact when empty (do not prune) |
| Packaging | Single `agent-env` binary |

## 9. Project MCP milestone — initial design

The [MCP requirements](01_PRD.md#10-project-mcp-support) extend the v0.1
planner and executor. The [archived implementation plan](plans/archive/mcp_implementation_plan.md) records the implementation sequence and acceptance results.

### 9.1 Commands and project data

The [CLI reference](03_CLI_REFERENCE.md) defines unified selection and sync commands (without `--skill` or `--mcp` scope flags).
`enable` and `disable` match Skills Manager skill names and `mcps/<name>.toml` MCP server names in the same plan; `preset` commands match unified presets in `presets.toml`. The locked recheck resolves the matches again before saving one manifest for the batch. Skill deployments are applied during the selection command. MCP deployments and ownership changes are applied at `agent-env sync`.

Relinquishment (`agent-env relinquish`) clears a conflicted record under lock and binds confirmation to the observed entry or its absence. `agent-env check` reads only the per-user registry directory (and `.agent-env.toml` when checking project selections) without invoking Skills Manager.

Store MCP server selections and overrides in the `[mcps]` key-value table (`true` = enabled, `false` = disabled override) and unified preset selections in `[presets]`, keyed directly by human-readable server and preset names (`mcps/<name>.toml` file stems and `[presets.<name>]` table keys — no UUIDs). Each preset in `presets.toml` holds both `skills = [...]` and `mcps = [...]`. Resolve the union of direct and preset selections, then subtract explicit `false` overrides. Store MCP ownership and pending writes in the `mcp` section of `.agent-env.lock`.
The managed ignore block covers private state and staging files across all mutations. Shared native config paths stay outside that block.

### 9.2 Planning and rendering

`project::plan::PlannedMutation` plans skills and MCP together in a unified transaction (recording `registry_path` so locked revalidation reads the same registry). Projects with no active presets/MCP selections, no managed MCP entries, and no pending MCP recovery skip MCP native file planning cleanly. Interactive item actions scope reconciliation to the selected skill, MCP server, or preset's members (skipping MCP planning when a preset has zero MCP servers and no orphaned MCP cleanup). When updating the managed `.gitignore` block, preserve the other domain's coverage. The rules for shared state and staging files come from their fixed paths.

Resolve eligible agents from the catalog and manifest, including agents with
canonical skill directories. Report unresolved enabled presets separately
from missing server definitions. If a still-selected server definition is
missing, retain its verified deployment on eligible agents.
When any enabled preset is unresolved, retain a verified deployment on an
eligible agent if its server is otherwise unselected and the missing membership
could still cover it. Without membership history, treat every otherwise
unselected server as potentially covered. Reevaluate removals when the preset
returns or is deselected. Explicit server disables and agent ineligibility take
precedence, subject to the usual ownership checks.

Check containment before reading or replacing MCP native config and private
state. Reject symlinked components below the resolved project root, including
dangling final symlinks. Accept an absent file or a regular file at the
destination. Recheck path type and containment under the lock and again before
replacement. For each target file, take one snapshot and combine all its
server actions into one replacement. Each adapter owns its path, parser,
connection key set, capability checks, and renderer.
Patch the Codex TOML document in place in memory to preserve unrelated
comments and formatting. Keep credential references opaque.

Use three comparisons for different decisions. Compare complete parsed
entries for adoption and interrupted-write recovery. Compare canonical
connection fields, including absent optional keys, for ordinary drift.
Compare the complete file bytes and existence for write concurrency.
Report actions and field names in the review model. Keep native values and
parser excerpts out of diagnostics. Interactive actions bind confirmation to the proposed MCP actions when
a destructive change requires approval.

### 9.3 Commit and recovery

Extend `project::exec::commit_mutation` to re-read scoped inputs under the
existing project lock and replan before the manifest-first commit. Compare the
full reviewed MCP action set with the locked replan, including ownership-only
adoption. Bind approval to the operation, agent, server ID, path, and before
and after fingerprints or absence markers. Review also covers any named fields
the action would discard. Return a revised plan for fresh review when a
reviewed action changes or the set gains or loses an action. CLI `--force`
approves confirmable actions in that invocation's plan.

Use the following persistence order on the supported local filesystems.

1. Commit any changed manifest and sync its contents and parent directory
   before recording deployment work. Sync newly created parent directory
   entries before relying on files within them.
2. For each native file, durably record its entry transitions and reserved
   sibling staging filename before creating the staging file. Record the agent,
   server ID, ownership action, whole-entry fingerprints or absence markers,
   and approval for the exact transition. Persist state updates with atomic
   replacement and sync the state file and its parent directory.
3. Create the staging file exclusively with owner-only access. Record its
   filesystem identity in the journal before writing contents. Preserve native
   access restrictions, sync the completed staging file, and recheck path
   safety and the full native snapshot just before atomically replacing the
   destination. Sync the native parent directory before finalizing ownership.
4. Commit that file's ownership transitions and clear its journal together in
   one durable state update. For ownership-only adoption, recheck the complete
   entry under lock and persist ownership directly.

For retry cleanup, accept only the recorded sibling filename and a regular
file whose filesystem identity matches the journal. Sync the parent directory
after cleanup before dropping the verified staging record. A crash before
identity was recorded can leave an unverified empty staging file. Leave it in
place, report its path, and allocate a fresh staging path when retrying.
Apply the same path validation used for native files.

| Observed entry on retry | Action |
| --- | --- |
| Matches journal after state | Use the recorded ownership transition when planning against today's inputs. |
| Matches before state | Replan. Reuse approval only for the identical transition. |
| Matches neither | Preserve the file and report the conflict. Explicit relinquishment accepts the reviewed fingerprint or absence marker. |

Classify each affected entry against the same live file snapshot. If one entry
matches the after state and another matches neither state, preview the first
as recovered and flag the second as a hard blocker. Keep the native file and
journal intact on that blocked retry. Relinquishment clears only the reviewed
conflicting entry's ownership and transition record. Retain any verified
staging record through cleanup. A later unblocked apply syncs the native
parent directory before persisting recovered transitions and uses current
inputs for remaining before-state entries. Status and dry run perform this
classification in memory. Skills-only sync bypasses MCP recovery.

When a conflict or I/O failure occurs after a commit begins, stop remaining
writes and return a partial outcome with the manifest save status, completed
actions, and pending actions. Keep unresolved records for retry. Completed
files retain their finalized ownership. The TUI reloads durable state and
retains outstanding intent for fresh review. Extend executor fault hooks to
cover staging creation, native replacement, and ownership finalization.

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
text edits on blur or Enter (updating `ActiveRoute::Preset` when renamed), and commits server drafts through Save (pruning stale health entries after save). **Add stdio server** and **Add HTTP server**
assign an available default name (`new-server`, `new-server-2`, …), write `mcps/<name>.toml`, and open the editor. Stdio starts
with the placeholder command `false`. HTTP starts with the loopback port-zero
endpoint `http://127.0.0.1:0/mcp`. Registry edits preserve the server's transport. The stdio command field parses shell-style quoting
into an executable and argument array. Deployment still hands the executable
and arguments directly to the client. The Environment table edits child and
source variable names. The last row in the Environment and Headers tables has a plus button
that becomes available when both cells are filled. Pressing it adds the
mapping to the draft and appends a blank row. An empty draft row is omitted
when saving. The server row's menu opens the existing delete
confirmation. Preset membership updates advance the
metadata form to the committed registry revision and preserve its draft fields.

The project Library exposes missing-selection cleanup for a valid registry.
The shared engine revalidates the set under the project lock, then reconciles
the affected MCP deployments using existing ownership and approval checks.
Skill deployments and pending skill cleanup stay outside the transaction.
The [v0.3 implementation plan](plans/v0.3_implementation_plan.md#storage-and-project-integration)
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
Manager database had Codex enabled and Claude Code disabled. Deployment
requires the agent to be both installed and enabled.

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
override. For MCP, agent-env uses executable `agy` on an absolute
`PATH` directory as the Antigravity CLI installation check and uses Skills
Manager for the `antigravity` enablement setting. Skill symlink eligibility
continues to use the Skills Manager catalog. See the
[Skills Manager 1.44.0 adapter](https://github.com/xingkongliang/skills-manager/blob/v1.44.0/src-tauri/src/core/tool_adapters.rs).

agent-env generated plain stdio and unauthenticated `serverUrl` entries
using a real Skills Manager catalog from a disposable CLI-only profile with
`installed = false` and `enabled = true`. The signed-in Antigravity CLI
loaded both entries after workspace trust and initialized both fixtures.
The automated CLI fixture excludes IDE-only installs and checks that
unsupported environment and HTTP references block apply.

Native macOS verification ran on macOS 27.2.1 (26B131), arm64.

| Client | Local version | Eligibility from Skills Manager 1.44.0 | Live result and enabled mappings |
| --- | --- | --- | --- |
| Codex CLI | 0.173.0 | Installed and enabled | Generated `.codex/config.toml` loaded after folder trust. Plain stdio, same-name environment forwarding, plain Streamable HTTP, bearer references, header references, and bearer with a custom header each initialized. Renamed environment references remain unsupported by the renderer. |
| Claude Code | 2.1.332 | Installed and disabled in the local catalog | Generated `.mcp.json` loaded after folder trust and separate server approval in the disposable profile. Plain stdio, same-name and renamed environment references, plain Streamable HTTP, bearer references, header references, and bearer with a custom header each initialized. Deployment also requires global enablement in Skills Manager. |
| Antigravity CLI | 1.5.24 | Installed and enabled | The login shell resolved `agy`. The GUI launch PATH `/usr/bin:/bin:/usr/sbin:/sbin` did not. Signed-out `agy mcp list` discovered the CLI-created global fixture and did not list the workspace fixture. Signed-in trust, stdio handoff and HTTP initialization remain unverified on macOS. |
| Antigravity IDE | — | — | Workspace deployment remains deferred. |

Codex and Claude Code initialized the unmanaged sibling after a managed
stdio server was removed and after a seeded interrupted removal was
recovered. The unrelated setting survived, recovery preserved native bytes,
and a second Sync had no recovery work. The macOS capability table enables
rendering, removal and recovery for these two clients. Antigravity CLI
deployment on macOS stays gated, including removal, staging cleanup and
relinquishment. Linux retains its existing client mappings.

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
cargo build --locked
python3 tests/live/mcp_compat.py --interactive --agent-env target/debug/agent-env \
  --codex /path/to/codex --claude /path/to/claude
```

### 9.5 Live MCP Server Connection Probes, Background Health Monitor & Inspection (`src/mcp/probe.rs`, `src/mcp/health.rs`)

The CLI (`agent-env check`), the interactive TUI (automatic background checks for enabled MCP servers plus `c` manual recheck), and the desktop app (automatic view-triggered background checks, `Check all`, `Check`, and `Inspect`) share `agent_env::mcp::probe` and `agent_env::mcp::health`, built on the official Rust MCP SDK (`rmcp`):

- **Stdio (`Connection::Stdio`)**: Resolves configured `env` mappings from the host environment in memory, spawns the server via `rmcp::transport::TokioChildProcess` with `kill_on_drop(true)` and captured `stderr`, performs the MCP `initialize` / `notifications/initialized` handshake, queries advertised capabilities, and gracefully shuts down the child.
- **Streamable HTTP (`Connection::Http`)**: Resolves `bearer_token_env_var` and `header_env` in memory (marking custom header values sensitive), connects via `rmcp::transport::StreamableHttpClientTransport` (`reqwest` with `rustls`), completes the MCP handshake and capability queries, and cancels the session cleanly.
- **Batch checks**: `check_servers` probes multiple servers concurrently under a per-server timeout (default `10s`) and returns results in deterministic input order. Missing environment variables fail fast before launching processes or opening network connections, and secret values are never persisted or printed.
- **Background availability monitor (`src/mcp/health.rs`)**: `HealthMonitor` executes view-triggered probes on a single lazily spawned Tokio worker thread bounded to `DEFAULT_CONCURRENCY = 4` concurrent probes via a `tokio::sync::Semaphore`, streaming each server's `ProbeOutcome` back incrementally as it finishes without blocking the UI thread. Cached entries are fingerprinted by `Connection` with a `DEFAULT_TTL = 60s` freshness window on view re-entry and a monotonic generation counter so stale completions from superseded edits are discarded. Dropping the monitor closes the worker channel, aborts in-flight tasks (reaping stdio children via `kill_on_drop`), and shuts down cleanly.
  - **Desktop**: Automatically checks only enabled MCP servers when viewing a **Project** (no automatic probing when entering **MCP Library**, and no idle polling timer; the 100ms drain timer runs only while probes are in flight). Results appear as separate `Available` / `Unavailable` / `Checking…` badges on MCP Library cards (populated on demand via `Check all` / per-card `Check` or from cached Project/Inspect results), enabled Project Library rows, and the Project MCP Server detail `Server` card (alongside `Recheck`), and completed manual `Check` / `Inspect` runs update the shared cache via `record_outcome`.
  - **TUI**: Automatically checks enabled MCP servers when launched and whenever selections reload or change; pressing `c` force-checks the selected MCP server (including disabled servers), a selected preset's MCP members, or all enabled MCP servers, while `R` refreshes and rechecks enabled servers. Live availability appears in the `Status` column (when no higher-priority config/sync warning is active), the bottom `Status` pane, and the `Preview` view's `Availability:` line.
- **Full capability inspection**: `inspect_server` / `inspect_server_async` (default timeout `15s`) reuses the same transport setup to return an `InspectionReport` (convertible to a `ProbeOutcome` via `to_probe_outcome`) containing negotiated protocol version, `InspectedServerInfo`, server instructions, `InspectedCapabilities`, and concurrently fetched `tools/list`, `resources/list`, `resources/templates/list` (treating `-32601` Method Not Found as empty), and `prompts/list` results. The desktop app renders this in a dedicated read-only inspector page (`apps/desktop/src/mcp_inspector/`) with `Overview`, `Tools`, `Resources`, and `Prompts` tabs, live search filtering, and collapsible JSON schemas.
