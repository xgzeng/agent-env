# `skills-companion` — Technical Design & Specification

> **Status:** Finalized v0.1  
> **Companion Documents:** [01_PRD.md](file:///Users/zengxg/projects/skills-companion/docs/01_PRD.md) (Product Requirements & UX) · [v0.1_implementation_plan.md](file:///Users/zengxg/projects/skills-companion/docs/plans/v0.1_implementation_plan.md) (Implementation Plan)  
> **Project:** `skills-companion` (recommended symlink alias: `skc`)  
> **Stack:** Rust + `ratatui`  
> **Platforms:** macOS & Linux (Unix symlinks in v0.1; Windows deferred)

---

## 1. Architectural Overview & Key Trade-Offs

### 1.1 Component Architecture

`skills-companion` is structured as a single Rust binary (`skills-companion`) with direct data-oriented modules and **no multi-source abstraction traits** (Skills Manager is the sole catalog source):

```mermaid
flowchart TD
    CLI["CLI Frontend (clap)"] --> SM["skills_manager::load_catalog (skills-manager-cli --json)"]
    TUI["TUI Frontend (ratatui + crossterm)"] --> SM
    CLI --> Engine["Project & Sync Engine (operates on plain Catalog data)"]
    TUI --> Engine
    SM -- "Catalog { agents, skills, presets }" --> Engine
    Engine --> Config["Manifest Codec (.skills-companion.toml)"]
    Engine --> Ledger["State Ledger (.agents/.skills-companion-state.json)"]
    Engine --> FS["Safe FS & Symlink Executor + Advisory Lock"]
    Engine --> Git["Git Inspector & Fenced .gitignore Manager"]
```

- **`skills_manager` loader**: Concrete ~120 LOC module (`load_catalog`) that runs pre-flight checks, invokes `skills-manager-cli --json` sequentially, and deserializes plain `Catalog` structs (`agents`, `skills`, `presets`). Because the engine consumes `&Catalog` as plain data rather than calling through a trait, unit tests construct `Catalog` values directly and end-to-end CLI tests pass `--skills-manager-cli <fixture-script>` or `HOME=<temp-home>` with zero trait/mock boilerplate.
- **`config` codec**: Parses, normalizes (alphabetically sorted arrays), and atomically writes `.skills-companion.toml`.
- **`ledger` codec**: Reads and atomically writes `.agents/.skills-companion-state.json`.
- **`project` / `sync` engine**: Evaluates effective skill membership, computes deterministic directory hashes, classifies skill/preset/agent states, constructs an all-or-nothing mutation plan, enforces path containment and Class A/B preflight gates, acquires `.agents/.skills-companion.lock`, re-verifies preflight under lock, and executes manifest-first incremental mutations.
- **`git` inspector & `.gitignore` manager**: Inspects tracking/ignore state for managed paths and maintains the marker-fenced `.gitignore` block.
- **`cli` & `tui` frontends**: Thin presentation layers over the shared engine.

### 1.2 Why Direct `skills-manager-cli --json` Subprocess Calls?

We evaluated four integration strategies against upstream `xingkongliang/skills-manager` (`v1.44.0`–`v1.45.0`):

| Option | Approach | Verdict & Rationale |
|---|---|---|
| **A. Direct Cargo Git dependency** | Depend on `xingkongliang/skills-manager` (`src-tauri`) | **Rejected.** Upstream `src-tauri/Cargo.toml` packages everything in a single Tauri 2 crate (`app_lib`), pulling in `tauri`, 8 desktop plugins, WebKitGTK/macOS system frameworks, `git2`, `keyring`, and `reqwest` (~16 MB binary and heavy native build requirements for a terminal tool). |
| **B. Vendor `src-tauri/src/core/`** | Copy ~2–3k LOC of upstream Rust (`tool_adapters.rs`, `skill_store.rs`, etc.) | **Rejected.** Couples `skills-companion` to `rusqlite` C builds, internal SQLite migrations, and upstream's frequent agent-registry commits (`tool_adapters.rs` changes almost weekly as new coding agents launch). |
| **C. Direct read-only SQLite queries** | Open `~/.skills-manager/skills-manager.db` directly via `rusqlite` | **Rejected.** Agent directory mappings (`project_relative_skills_dir` across 50+ built-in agents) live in compiled Rust tables inside `skills-manager`, not solely in SQLite tables, and internal DB schemas have no stability contract across upgrades. |
| **D. `skills-manager-cli --json` subprocess** | Invoke bundled `~/.skills-manager/bin/skills-manager-cli` sequentially | **Selected.** ~120 LOC concrete loader returning a plain `Catalog` struct, zero SQLite/C/Tauri dependencies, automatically inherits newly added upstream agents and `repo set-path` overrides whenever the user updates Skills Manager, and provides a stable JSON surface. |

### 1.3 Why Canonical Copies + Relative Symlinks + Sibling State Ledger?

1. **Single canonical copy (`.agents/skills/<name>/`) + relative symlinks (`../../.agents/skills/<name>`)**:
   - Avoids N× file duplication and divergent local edits across `.codex/skills/`, `.claude/skills/`, `.cursor/skills/`, etc.
   - Agents scanning `.agents/skills/` natively read the canonical directory directly; non-canonical agents traverse portable relative symlinks that remain valid across machines, Git worktrees, and container mounts.
2. **Sibling state ledger (`.agents/.skills-companion-state.json`)**:
   - Placing the ledger at `.agents/.skills-companion-state.json` (sibling to `.agents/skills/`, never inside `.agents/skills/`) ensures agents scanning `.agents/skills/*` never mistake metadata for a skill.
   - Without a deployment ledger, `sync` cannot distinguish a **stale previously deployed skill** (removed from `.skills-companion.toml` or dropped from an upstream preset — should be cleaned up) from an **unmanaged user-authored local skill** in `.agents/skills/` (must never be touched). Recording `content_hash` and `links` per deployed skill solves stale vs. unmanaged ownership, 3-way drift classification (`In Sync` / `Outdated` / `Modified` / crash-reconciled `NeedRepair`), and cleanup of obsolete symlinks when an agent's target directory changes.

### 1.4 Why Manifest-First Commits & Persistent Lock File?

- **Manifest-first atomic commit**: If skill files and ledger entries were written *before* `.skills-companion.toml` and the manifest write failed, a subsequent `skc sync` would read the old manifest, classify the newly deployed skills as `Stale`, and delete them — undoing the operation `sync` is supposed to recover. Writing `.skills-companion.toml` atomically **first** (after all preflight checks pass under lock) establishes durable user intent so both retrying the command and running `skc sync` converge to the exact same state.
- **Keeping `.agents/.skills-companion.lock` on disk**: Unlinking an advisory lock file on unlock introduces a classic Unix `flock` inode race (Process A unlinks while Process B locks the unlinked fd, allowing Process C to create and lock a new inode concurrently). Keeping the empty lock file on disk and including `/.agents/.skills-companion.lock` in the managed `.gitignore` block (even after disabling the final skill) eliminates the race without polluting `git status`.

---

### 1.5 TUI Status and Save Workflow

The `Status` panel sits between the main pane and the two-row footer in both list and preview views. The renderer measures the styled paragraph at the width inside the border and allocates rows for the wrapped text. When space is limited, it preserves the main pane's eight-row minimum where possible and marks clipped status text with an ellipsis in the bottom border.

The TUI keeps an ordered draft of requested settings and maintenance actions in memory. It compares the draft's effective skill set and desired symlinks with those of the saved manifest to label pending changes in the list, preview, and status panel. Drift counts and the drift filter use the saved manifest evaluated against the current filesystem. Save replays the actions against the current on-disk manifest, then plans reconciliation for the final state. One transaction runs the normal preflight, blocker confirmation, and lock-time recheck for the complete draft. The existing CLI commands still execute their single intent directly.

The unsaved-changes quit dialog is centered and sized to its wrapped prompt and a single row of two actions. The dialog adds padding when space allows. Narrow terminals use shorter button labels. In a short viewport, the renderer uses the border rows for text when needed. The arrow keys cycle through the actions, starting with **Save & quit** highlighted, and `Enter` activates the highlight. `D` discards the draft and quits, and `Esc` closes the dialog. **Save & quit** uses the same save transaction and carries the quit request through any confirmation or re-confirmation. The TUI exits only after the transaction succeeds. Cancelling confirmation or encountering an error keeps the session and draft open.

## 2. Skills Manager Integration Specification

### 2.1 Discovery, CLI Path Resolution & Mandatory Pre-Flight Check

- **Default Skills Manager home**: `$HOME/.skills-manager`
- **Bundled CLI path resolution order**:
  1. Explicit `--skills-manager-cli <PATH>` CLI flag
  2. `SKILLS_MANAGER_CLI` environment variable
  3. Default `$HOME/.skills-manager/bin/skills-manager-cli`
- **Critical `--skills-root` rule (verified in upstream `skills-manager-cli.rs`)**:
  `skills-manager-cli`'s own `--skills-root` flag targets an **external skills checkout** and creates a separate hashed namespace/DB via `central_repo::external_base_dir(skills_root)` — it is **NOT** an override of `$HOME/.skills-manager`. Therefore `skills-companion` MUST invoke `skills-manager-cli` **without** `--skills-root` so it reads the user's actual Skills Manager database and configured `repo set-path` library. In integration tests, isolate via `HOME=<temp-home>`.
- **Supported CLI baseline**: `skills-manager-cli >= 1.44.0`
- **Mandatory pure read-only pre-flight check (BEFORE spawning `skills-manager-cli`)**:
  Because `skills-manager-cli` executes `central_repo::ensure_central_repo(false)` during startup and will create directories/SQLite files if pointed at an uninitialized directory (even on `list` subcommands), `skills-companion` MUST validate via pure read-only filesystem metadata checks and **refuse to spawn `skills-manager-cli`** unless **ALL** of the following hold:
  1. `$HOME/.skills-manager` exists and is a directory.
  2. The resolved `skills-manager-cli` binary exists and has executable permissions.
  3. `$HOME/.skills-manager/skills-manager.db` exists and is a non-empty regular file (`len > 0`).
- **Failure behavior**: Abort immediately with **zero** files or directories created under `$HOME/.skills-manager`, printing the exact missing path and referencing `https://skillsmanager.dev`.

### 2.2 Read-Only Data Sources & Consumed Fields

| Data | Command | JSON Fields Consumed |
|---|---|---|
| Agent registry & global enabled state | `skills-manager-cli --json agents list` | `key`, `display_name`, `installed`, `enabled`, `skills_dir`, `project_relative_skills_dir`, `is_custom`, `category` |
| Central skill catalog, preset membership & global deployments | `skills-manager-cli --json skills list` | `id`, `name`, `description`, `path`, `enabled`, `tags`, `source_type`, `source_ref`, `preset_ids`, `presets`, `deployed_to` |
| Presets (including empty presets) | `skills-manager-cli --json presets list` | `id`, `name`, `description`, `icon`, `sort_order`, `skill_count`, `active` (joined with `skills list` `presets`/`preset_ids` for membership) |
| Skill documentation & content hash | Direct filesystem read of `<skill.path>/SKILL.md` and skill directory tree | YAML frontmatter, markdown body, deterministic SHA-256 directory hash |

Each central skill's source directory is read from its `path` field returned by `skills list` (automatically honoring Skills Manager's `repo set-path` custom library path).

### 2.3 Verified Upstream CLI Behavior & Sequential Execution Rule

Empirically verified against `skills-manager-cli 1.44.0`:
1. `skills-companion` performs **zero direct writes** to `$HOME/.skills-manager` or global agent directories (`skills_dir`), enforces the Section 2.1 pre-flight check, and invokes only `agents list`, `skills list`, and `presets list`.
2. On an initialized home, `skills-manager-cli` `list` commands run Skills Manager's internal `reindex_from_metadata`, which acquires `$HOME/.skills-manager/.skills-manager.lock` (so a `chmod 0555` read-only `$HOME/.skills-manager` is rejected by `skills-manager-cli` itself) and refreshes `updated_at`/`added_at` timestamps in `scenarios`, `scenario_skills`, and `scenario_skill_tools`, while creating zero new files, modifying zero central library skill files, and leaving all logical catalog/preset/agent/setting values unchanged.
3. **Sequential invocation requirement**: Because `skills-manager-cli` acquires `.skills-manager.lock` on every invocation, `skills-companion` MUST invoke `agents list`, `skills list`, and `presets list` **sequentially** (never in parallel) to prevent lock contention.

---

## 3. On-Disk Schemas & Deterministic Hashing

### 3.1 Project Root Resolution

`project_root` is resolved in strict priority order:
1. Explicit `--project <PATH>` CLI flag (error if path does not exist or is not a directory).
2. Nearest ancestor directory (walking upward from `cwd`, inclusive) containing `.skills-companion.toml`.
3. Nearest Git repository root (walking upward from `cwd` for a `.git` directory or worktree gitfile, or `git rev-parse --show-toplevel`).
4. Current working directory (`cwd`).

### 3.2 Project Manifest (`.skills-companion.toml`)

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

**Serialization & default invariants**:
- Missing file is valid and represents the empty default (`version = 1`, `gitignore = true`, all arrays `[]`). Created lazily on first mutating command or `skc init`.
- Unsupported `version` (> 1) fails fast with a clear upgrade error rather than misparsing.
- All string arrays (`presets.enabled`, `skills.enabled`, `skills.disabled`, `agents.disabled`) are deduplicated and sorted lexicographically before writing for deterministic Git diffs.
- Unknown/missing presets in `presets.enabled` and missing skills in `skills.enabled` are **preserved verbatim** on read/write (never silently dropped). Unknown or globally-disabled agent keys in `agents.disabled` are ignored during symlink calculation without erroring.

### 3.3 Local Deployment State Ledger (`.agents/.skills-companion-state.json`)

Path: `<project-root>/.agents/.skills-companion-state.json`

```json
{
  "version": 1,
  "deployed": {
    "rust-best-practices": {
      "content_hash": "sha256:4f8a...",
      "deployed_at": "2026-12-02T01:00:00Z",
      "links": [
        ".codex/skills/rust-best-practices"
      ]
    }
  },
  "pending_cleanup": []
}
```

- `deployed`: BTreeMap keyed by skill name (sorted lexicographically in JSON output).
- `content_hash`: `"sha256:<64-lower-hex>"` produced by Section 3.5 at copy/adoption time.
- `deployed_at`: RFC 3339 UTC timestamp.
- `links`: Sorted list of project-relative POSIX paths (e.g., `".codex/skills/rust-best-practices"`) of symlinks created by `skills-companion` for this skill. Recording `links` ensures obsolete symlinks can be located and removed if an agent is disabled or a custom/updated agent changes its `project_relative_skills_dir`.
- `pending_cleanup` (defaults to `[]` when omitted): List of structured records `{ "op": "tmp" | "old" | "del", "skill": "<name>", "nonce": "<16-lower-hex>" }` persisted before an in-flight staged swap or delete. Recovery derives each target strictly as a direct child `<project-root>/.agents/skills/.{op}-{skill}-{nonce}` (validating `op`, single-segment `skill`, 16-char lowercase hex `nonce`, and containment under `.agents/skills/`). Any malformed record raises a **Class A hard blocker** and aborts recovery before any deletion, ensuring neither unrelated project directories (e.g., `docs/`) nor user-authored `.agents/skills/.old-review-notes/` can ever be deleted.
- Written atomically via temp file in `<project-root>/.agents/` + `rename`.

### 3.4 Advisory Project Lock (`.agents/.skills-companion.lock`)

- Path: `<project-root>/.agents/.skills-companion.lock`
- Mechanism: Exclusive non-blocking OS advisory lock (`flock(LOCK_EX | LOCK_NB)` / Rust `File::try_lock()`).
- Lifecycle: Validated for path containment before opening; **never unlinked on unlock** (kept as a 0-byte file on disk to prevent Unix `flock` unlink/inode races).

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
- Therefore, independently of content hashing, `skills-companion` MUST scan `.agents/skills/<name>/` via `lstat` for any `.git` entry (directory or worktree gitfile at `.agents/skills/<name>/.git` or nested subdirectory) before deleting or overwriting `.agents/skills/<name>/`. If present, raise a **Class B `Embedded Git Repository` blocker**.

---

## 4. State Classification, Ownership & Set-Algebra Rules

### 4.1 Effective Skill Set, Preset Resolution & Toggle Transitions

Let:
- `resolved_presets` = presets in `manifest.presets.enabled` that exist in the local Skills Manager catalog.
- `missing_presets` = presets in `manifest.presets.enabled` absent from the local Skills Manager catalog (`Missing Preset`).
- `any_missing_preset = !missing_presets.is_empty()`.
- `covered_by_enabled_preset(S)` = true iff `∃ P ∈ resolved_presets` such that `S ∈ skills(P)`.
- **Effective enabled skill set**:
  ```
  effective_enabled = ( (⋃_{P ∈ resolved_presets} skills(P)) ∪ manifest.skills.enabled ) \ manifest.skills.disabled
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
   - If `P` is missing from local Skills Manager catalog: **Class A hard blocker**.
   - If `P ∈ manifest.presets.enabled`: no-op on manifest; reconcile any `NeedRepair` members on disk.
   - Else: add `P` to `manifest.presets.enabled` and materialize all `S ∈ skills(P) \ manifest.skills.disabled` (all-or-nothing preflight across all members).

4. **Disable preset `P`**:
   - Remove `P` from `manifest.presets.enabled`.
   - **Override pruning safeguard**: Recompute `any_missing_preset` over remaining `manifest.presets.enabled`.
     - If `!any_missing_preset`: prune any `X ∈ manifest.skills.disabled` no longer covered by any remaining enabled preset.
     - If `any_missing_preset`: preserve **all** `manifest.skills.disabled` entries intact (preventing a temporarily missing preset from erasing explicit user exclusions).
   - Remove skills that dropped out of `effective_enabled` **only if** `!any_missing_preset` (if `any_missing_preset`, passive stale cleanup is deferred per Section 4.3).

5. **Agent symlink toggles (`agents disable`, `agents enable`, `agents reset`)**:
   - Scope: Only Skills Manager agents with `installed == true`, `enabled == true`, and `project_relative_skills_dir != ".agents/skills"`. Attempting `agents enable` on an uninstalled/globally-disabled agent or a canonical `.agents/skills` agent returns an actionable user error.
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
| `Enabled (NeedRepair)` | `in_eff && in_lib` AND one of:<br>1. `!on_disk` (not yet copied)<br>2. `!in_ledger && on_disk && live_hash == central_hash` (**fresh-clone adoption**)<br>3. `in_ledger && on_disk && live_hash == central_hash && deployed_hash != central_hash` (**crash-reconciled ledger repair**)<br>4. `in_ledger && on_disk && live_hash == central_hash && deployed_hash == central_hash && !links_ok` (missing/broken/obsolete symlinks) | Repaired automatically by plain `skc sync` (copies missing dir, writes/repairs `ledger.deployed[S]`, reconciles symlinks) **without `--force`**. |
| `Conflict (Unmanaged)` | `in_eff && in_lib && !in_ledger && on_disk && live_hash != central_hash` | **Never** linked or silently claimed. Raises Class B `Unmanaged Conflict` blocker; requires TUI confirmation or `--force` to overwrite from library and record in ledger. |
| `Enabled (Outdated)` | `in_eff && in_lib && in_ledger && on_disk && live_hash != central_hash && live_hash == deployed_hash` | Plain `skc sync` reconciles symlinks if `!links_ok` and **leaves skill files untouched**. `skc sync --update` (or TUI `u` followed by Save) updates cleanly from library without edit-loss prompt (unless `has_git`, which raises Class B `Embedded Git Repository`). |
| `Enabled (Modified)` | `in_eff && in_lib && in_ledger && on_disk && live_hash != central_hash && live_hash != deployed_hash` | Plain `skc sync` reconciles symlinks if `!links_ok` and **preserves local edits**. `skc sync --update`, `u`, or `disable` raises Class B `Edit-Loss` blocker (plus `Embedded Git Repository` if `has_git`). |
| `Stale` | `!in_eff && in_ledger` (**whether `on_disk` is true OR false**) | - If `any_missing_preset`: passive `sync` **blocks stale cleanup**, warns `Missing Preset`, and preserves copy/links/ledger.<br>- If `!any_missing_preset` (or explicit `disable S`): removes managed symlinks (`recorded_links` + active dirs), deletes `.agents/skills/<S>` if `on_disk` (guarded by Class B edit-loss if `live_hash != deployed_hash && (!in_lib || live_hash != central_hash)` and Class B embedded-`.git` if `has_git`), and deletes `S` from `ledger.deployed`. If `!on_disk`, cleans up dangling symlinks and orphaned ledger entry immediately with no guard needed. |
| `Disabled (Override)` | `!in_eff && S ∈ manifest.skills.disabled && (covered_by_enabled_preset(S) || any_missing_preset)` (once not `Stale`) | Displayed with `override off` badge. |
| `Unmanaged` | `!in_eff && !in_ledger && on_disk` (with `SKILL.md`) | Strictly read-only visibility — never symlinked, modified, gitignored, or deleted. |
| `Enabled + Global` | Any `Enabled (*)` state above where `deployed_to` in Skills Manager is non-empty | Secondary badge indicating global deployment coexists/is shadowed by project copy. |
| `Global Only` | `!in_eff && !in_ledger && !on_disk && !deployed_to.is_empty()` | Read-only visibility showing global agent badges. |
| `Library Only` | `!in_eff && !in_ledger && !on_disk && deployed_to.is_empty()` | Available in central library to enable. |

---

## 5. Safety Invariants, Concurrency & Crash-Recovery Protocol

### 5.1 Resolved-Path Containment Invariant (Class A — Unconditional)

Before writing, creating, unlinking, or deleting **any** path `P` (`.skills-companion.toml`, `.agents/.skills-companion-state.json`, `.agents/.skills-companion.lock`, `.gitignore`, `.agents/skills/<name>`, temporary staging dirs, `<agent_skills_dir>/<name>`, or obsolete `links` read from `.agents/.skills-companion-state.json`):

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
| **Class A — Unconditional Hard Blockers** | **NEVER** (not even with `--force`; CLI must never suggest `--force`; TUI shows error notice with no confirm button) | 1. **Missing source skill or preset**: Requested skill (`enable A B` where `B` is missing) or preset (`preset enable Missing`) is absent from local Skills Manager.<br>2. **Path containment / malformed path violation**: Section 5.1 check fails.<br>3. **Concurrent mutation / lock contention**: `.agents/.skills-companion.lock` is held by another process, OR `.skills-companion.toml` / `.agents/.skills-companion-state.json` changed on disk between planning and commit. |
| **Class B — Confirmable Blockers** | **Yes** — via TUI Confirmation Dialog or CLI `--force`, **only when zero Class A blockers exist** | 1. **Unmanaged conflict**: Foreign file/dir/symlink at `<agent_skills_dir>/<name>`, or `Conflict (Unmanaged)` at `.agents/skills/<name>/` (`!in_ledger && live_hash != central_hash`).<br>2. **Edit-loss guard**: Deleting or overwriting a ledger-tracked `.agents/skills/<name>/` where `live_hash != deployed_hash && live_hash != central_hash`.<br>3. **Embedded Git repository**: Deleting or overwriting `.agents/skills/<name>/` when an embedded `.git` directory or worktree gitfile exists inside it (even if `live_hash == deployed_hash`). |

### 5.3 Three-Phase Transactional Execution Order

Every mutating operation (`enable`, `disable`, `preset enable`, `preset disable`, `sync [--update]`, `agents enable/disable/reset`, `gitignore`, `init`) executes in three strict phases:

#### Phase 1 — Snapshot, Plan & Preflight (Zero Writes)
1. Record a concurrency snapshot `(toml_bytes_hash_or_absent, ledger_bytes_hash_or_absent)` of `.skills-companion.toml` and `.agents/.skills-companion-state.json`. Both CLI and TUI run Phases 1–2 lock-free so aborted/cancelled operations perform zero disk writes (never creating `.agents/` or `.agents/.skills-companion.lock`), acquiring the project lock only at Step 3a.
2. Compute the complete target `.skills-companion.toml`, per-skill copy/adopt/update/delete operations, symlink create/unlink operations (including `recorded_links \ desired_links`), target ledger updates, and managed `.gitignore` update.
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
  1. Ensure `.agents/` exists (containment-checked) and acquire exclusive non-blocking `flock` on `.agents/.skills-companion.lock` (keep lock file on disk after unlocking). If lock acquisition fails (`WouldBlock`), abort with Class A concurrent-process error (**zero writes**).
  2. Re-read `.skills-companion.toml` and `.agents/.skills-companion-state.json` and compare against the Phase 1 concurrency snapshot. If either changed, release lock and abort with Class A stale-snapshot error (**zero writes**; TUI auto-refreshes view).
  3. **Re-run full preflight across every affected disk path under lock** (re-checking containment, live directory hashes, embedded `.git` markers, and foreign symlink/file conflicts):
     - If any Class A blocker appeared: release lock and abort (**zero writes**).
     - If any Class B blocker appeared or changed such that `current_blockers ⊈ confirmed_blockers` (for example, an external editor saved an edit to skill `B` while the user was confirming deletion of skill `A` in the TUI): release lock with **zero writes**; in TUI, update the plan and open a **revised Confirmation Dialog** showing the full updated blocker list.
- **Step 3b (Write `.skills-companion.toml` atomically FIRST)**:
  - If the manifest content changed (or `skc init`), write to `.skills-companion.toml.tmp.<pid>` in `<project-root>`, `sync_data`, and `fs::rename` over `.skills-companion.toml` **before** modifying any skill directory, symlink, or ledger entry.
  - *Invariant*: If writing `.skills-companion.toml` fails, **zero** skill copies, symlinks, ledger records, or `.gitignore` lines have been touched.
- **Step 3c (Materialize disk state & persist ledger incrementally)**:
  - **Removals (`disable` / `Stale`)**:
    1. Unlink all managed symlinks for `<S>` (`recorded_links` ∪ active target dirs) **first** (so agents never observe a symlink pointing at a half-deleted directory).
    2. Delete `.agents/skills/<S>/` (if present; move to `.agents/skills/.del-<S>-<nonce>` then `remove_dir_all` so directory disappearance is atomic).
    3. Remove `<S>` from `.agents/.skills-companion-state.json` via atomic write + `rename`.
  - **Deployments / Updates / Adoptions**:
    1. If copying/updating files: copy from `<central_path>` into `.agents/skills/.tmp-<S>-<nonce>`; if replacing an existing `.agents/skills/<S>`, swap via temporary backup `.agents/skills/.old-<S>-<nonce>`, `rename` `.tmp` → `<S>`, and `remove_dir_all(.old)`.
    2. Reconcile symlinks: unlink obsolete managed links in `recorded_links \ desired_links`, and create/replace symlinks in `desired_links`.
    3. Update `ledger.deployed[S]` via atomic write + `rename` immediately after each skill completes:
       - If files were copied/updated from the central library, adopted on fresh clone (`live_hash == central_hash`), or hash-repaired after an interrupted copy swap (`live_hash == central_hash && deployed_hash != central_hash`): set `content_hash = central_hash`, `deployed_at = now`, and `links = desired_links`.
       - If performing a **link-only reconciliation** without copying/verifying matching central content (e.g., plain `skc sync` or agent toggle on an `Enabled (Outdated)` or `Enabled (Modified)` skill): update **only `links = desired_links`** and **preserve the existing `content_hash` and `deployed_at`** unchanged (so an untouched `Outdated` copy stays `Outdated` rather than appearing `Modified`).
  - **Managed `.gitignore`**: If `manifest.gitignore == true` or `.gitignore` already contains a managed block (whenever managed state or changes exist), or when running `skc gitignore`, update `.gitignore` atomically (Section 6.2). On `skc gitignore --remove`, strip the managed block and set `gitignore = false`.
  - Release `.agents/.skills-companion.lock` (leaving the 0-byte lock file on disk).

### 5.4 Crash-Recovery & Convergence Matrix

| Interruption Window | On-Disk State After Crash | Recovery on Retry of Original Command | Recovery on `skc sync` |
|---|---|---|---|
| Crash **before or during Step 3b** (manifest `rename` fails) | Old manifest, untouched skills/links/ledger | Re-plans from clean initial state | No-op (clean initial state) |
| Crash **after Step 3b** during multi-skill `enable` / `preset enable` (1st skill done, 2nd not copied) | New manifest has both; 1st skill `In Sync`; 2nd skill `Enabled (NeedRepair)` (`!on_disk`) | `enable`/`preset enable` sees manifest already updated, deploys 2nd `NeedRepair` skill | `sync` deploys 2nd `NeedRepair` skill (exact same converged state!) |
| Crash **between atomic copy swap and ledger write** during `sync --update` | `.agents/skills/<S>` has `live_hash == central_hash`, ledger still has old `deployed_hash` | Classified as `Enabled (NeedRepair)` (`live == central != deployed`), **not** `Modified`; repairs ledger hash without `--force` | Repairs ledger hash and symlinks without `--force` |
| Crash **during `disable S` after Step 3b manifest write** (either before OR after deleting `.agents/skills/<S>`) | Manifest excludes `S`; `ledger.deployed[S]` still exists (with `.agents/skills/<S>` still on disk or already deleted) and managed symlinks may remain | `disable S` Branch B runs the same guarded removal path: unlinks managed symlinks, deletes `.agents/skills/<S>` if present (keeping ledger entry until gone), then removes `ledger.deployed[S]` | `Stale` (`!in_eff && in_ledger`) runs the exact same guarded removal path and converges to the same clean state |
| Crash **mid-batch during `sync --update`** (skill 1 updated, skill 2 still `Outdated`) | Skill 1 `In Sync` (or `NeedRepair` if before ledger write); Skill 2 `Enabled (Outdated)` | Retrying `skc sync --update` updates Skill 2 | Plain `skc sync` repairs any interrupted ledger/links on Skill 1 while intentionally leaving untouched `Outdated` Skill 2 alone |

---

## 6. Git Inspection & Managed `.gitignore` Specification

### 6.1 Git-Awareness State Calculation

When `<project-root>` is inside a Git worktree:
1. Query Git index & ignore status (`git ls-files` and `git check-ignore --stdin` relative to repo root, without modifying the repository or index) across all managed paths (`.agents/skills/<S>` and managed symlinks for `S ∈ effective_enabled ∪ ledger.deployed`).
2. Classify project git state:
   - **`No Managed Skills`**: `effective_enabled` and `ledger.deployed` are both empty.
   - **`Ignored`**: Every existing managed skill path is ignored by Git and none are tracked in the index.
   - **`Tracked`**: Every existing managed skill path is tracked in the Git index.
   - **`Untracked / Mixed`**: At least one managed skill path is untracked & unignored (or a mix of tracked and ignored/untracked paths exists) — surfaced with a `⚠` badge in TUI header and `skc status`.

### 6.2 Marker-Fenced `.gitignore` Specification

Markers in `<project-root>/.gitignore`:
```gitignore
# >>> skills-companion managed (do not edit) >>>
/.agents/.skills-companion-state.json
/.agents/.skills-companion.lock
/.agents/skills/rust-best-practices/
/.agents/skills/rust-review/
/.codex/skills/rust-best-practices
/.codex/skills/rust-review
# <<< skills-companion managed <<<
```

**Exact entry-generation rules**:
1. Compute `managed_ignore_entries` as the sorted, deduplicated union of:
   - `/.agents/.skills-companion-state.json` **iff** `<project-root>/.agents/.skills-companion-state.json` exists on disk (or is being written in this transaction).
   - `/.agents/.skills-companion.lock` **iff** `<project-root>/.agents/.skills-companion.lock` exists on disk (note: because Step 3a creates and retains `.agents/.skills-companion.lock` on disk, disabling the final skill MUST keep `/.agents/.skills-companion.lock` — and `/.agents/.skills-companion-state.json` if still present — inside the managed `.gitignore` block so `git status` never exposes them as untracked!).
   - For every skill `S ∈ effective_enabled`: `/.agents/skills/<S>/` and `/<D>/<S>` for each `D ∈ active_target_dirs`.
   - For every **deferred/preserved deployment** `S ∈ ledger.deployed` still remaining after the transaction (e.g., preserved due to `any_missing_preset` or unconfirmed edit-loss): `/.agents/skills/<S>/` (if present) and `/<link>` for each `link ∈ ledger.deployed[S].links`.
2. **Never** emit a blanket `/.agents/skills/` ignore rule (which would hide `Unmanaged` project-local skills), and **never** emit `/.skills-companion.toml`.
3. **Block update / removal rules**:
   - On `skc gitignore --remove`: strip the fenced block (and any single trailing blank line introduced with it) from `.gitignore`, preserving all user lines outside the markers verbatim, and set `gitignore = false` if `.skills-companion.toml` exists.
   - On `skc gitignore` (or TUI `i` followed by Save): set `gitignore = true` if `.skills-companion.toml` exists, and update `.gitignore` as below.
   - On any other mutation (`init`, `enable`, `disable`, `preset`, `agents`, `sync`, `update`): automatically update `.gitignore` whenever (`manifest.gitignore == true` or `.gitignore` already contains a managed block) and managed state or changes exist (leaving untouched empty workspaces as pure no-ops on `sync`).
   - Otherwise, when updating `.gitignore`:
     - If `managed_ignore_entries` is non-empty: replace the existing fenced block in-place (or append after a newline if absent; create `.gitignore` if missing) via atomic temp-file write + `rename`.
     - Remove the fenced block automatically **only when `managed_ignore_entries` is completely empty** (i.e., `effective_enabled` is empty, `ledger.deployed` is empty, AND neither `.agents/.skills-companion-state.json` nor `.agents/.skills-companion.lock` exists on disk).
4. **Git index safety**: Never execute `git rm --cached`. If any path in `managed_ignore_entries` is currently tracked in the Git index (`git ls-files`), emit an informational warning explaining that already-committed files remain tracked by Git until manually untracked.

---

## 7. Verification & Acceptance Test Specification

All 12 integration & acceptance scenarios below MUST be implemented as automated tests (passing plain `Catalog` structs to engine tests, and using `--skills-manager-cli` fixture scripts or isolated `HOME=<temp>` directories for end-to-end CLI tests):

1. **CLI pre-flight & refresh safety**:
   - Pointing `$HOME` at an uninitialized temp dir fails pre-flight with zero files or directories created.
   - Refreshing sequentially (`agents list`, `skills list`, `presets list`) against an initialized `skills-manager-cli >= 1.44.0` fixture creates zero new files, leaves central skill files byte-identical, and leaves all logical catalog/preset/agent/setting values unchanged (accounting for `skills-manager-cli`'s own `updated_at`/`added_at` reindex timestamps in `scenarios*`).
2. **Missing preset safeguards (stale cleanup, override pruning, explicit disable & `.gitignore`)**:
   - Deploy preset `Rust` (`rust-best-practices`, `rust-review`) with `gitignore = true`, alongside an `Unmanaged` `.agents/skills/my-local-skill/SKILL.md`. Also enable preset `Jeffrey` and disable `rust-review` (`[skills] disabled = ["rust-review"]`).
   - Remove `Rust` from the local catalog and run `sync` + `skc preset disable Jeffrey`: verify (a) `Missing Preset` is reported and deployed `Rust` skills are preserved, (b) `rust-review` remains preserved in `[skills] disabled`, and (c) the `.gitignore` block retains entries for the preserved copies, symlinks, state ledger, and lock file (`git status` reports zero newly untracked managed files).
   - While `Rust` is still missing, run explicit `skc disable rust-best-practices`: verify `rust-best-practices` is added to `[skills] disabled` and its guarded copy/symlinks/ledger entry are removed (while any other preserved member stays intact).
   - Restore `Rust` and run `sync` → verify both `rust-review` and `rust-best-practices` remain `Disabled (Override)` and `my-local-skill` survives; also verify a resolved preset dropping a member cleans up that clean member on `sync`.
3. **Embedded `.git` protection**:
   - Deploy a clean skill `S`, run `git init` and commit its existing files inside `.agents/skills/S/` (so `live_hash == deployed_hash == central_hash`).
   - Verify: (a) `skc disable S` refuses with a Class B `Embedded Git Repository` blocker (preserving `.git`) unless confirmed / `--force`; (b) `skc sync --update` is a clean no-op while `S` is already in sync; (c) after changing a file in the central library copy (making `S` `Outdated`), `skc sync --update` refuses with `Embedded Git Repository` unless confirmed / `--force`.
4. **Concurrent mutation serialization & commit-time re-preflight**:
   - (a) Run concurrent `enable A` and `enable B` (parallel CLI runs and stale-snapshot TUI commit after CLI enables `A`): verify either both `A` and `B` survive, OR one caller cleanly receives a lock/stale-snapshot Class A error with zero lost updates.
   - (b) Start a TUI preset disable for `{A, B}` where `A` is modified and `B` is clean (confirmation dialog warns only about `A`), then modify `B` on disk before confirming: verify commit-time re-preflight under the lock aborts with zero writes and presents a revised confirmation listing `{A, B}`.
5. **Crash recovery (copy-swap, interrupted disable & `sync --update` retry)**:
   - (a) Simulate a crash after `sync --update` swaps `.agents/skills/S/` to `central_hash` but before writing the ledger (`live_hash == central_hash != deployed_hash`): verify `S` is classified as `Enabled (NeedRepair)` (not `Modified`), and `skc sync` repairs `deployed[S].content_hash` without `--force`.
   - (b) Simulate crashes during `disable S` after `.skills-companion.toml` is written — both **before** deleting `.agents/skills/<S>` and **immediately after** deleting `.agents/skills/<S>` while its ledger entry and a dangling managed symlink remain: verify both `skc sync` and retrying `skc disable S` finish removing symlinks, `.agents/skills/<S>` (if present, respecting edit-loss/embedded-`.git` guards), and the ledger entry (leaving zero stranded `Unmanaged` copies).
   - (c) Interrupt `sync --update` after updating 1 of 2 `Outdated` skills (and also delete a symlink on the untouched `Outdated` skill): verify plain `skc sync` repairs the missing symlink while preserving the untouched skill's original `deployed_hash` and `Enabled (Outdated)` status (never misclassifying it as `Modified`), and retrying `skc sync --update` updates it cleanly without `--force`.
6. **Manifest-first execution & convergent recovery**:
   - (a) Injecting a manifest write failure during `preset enable` leaves zero skill copies, symlinks, or ledger entries on disk.
   - (b) Injecting an I/O failure *after* manifest write and the 1st skill's deployment leaves both `skc sync` and retrying `preset enable` converging to the exact same state (completing the 2nd skill without undoing the 1st).
7. **Unmanaged collision vs. fresh-clone adoption**:
   - (a) When `.agents/skills/review/` has no ledger entry and differs from the central library while `review` is added to the manifest, `sync` refuses to link or overwrite it (`Conflict (Unmanaged)`) until confirmed / `--force`.
   - (b) When `.agents/skills/review/` has no ledger entry and is byte-identical (`live_hash == central_hash`, simulating a fresh clone of vendored copies), `sync` adopts it cleanly into the ledger and creates symlinks.
8. **Resolved-path containment (even with `--force`)**:
   - Symlink `<project-root>/.codex/skills` to an external directory outside `<project-root>` (simulating `~/.codex/skills`). Verify both `skc enable foo` and `skc enable foo --force` fail unconditionally in preflight with zero writes outside `<project-root>` and zero manifest changes.
9. **Unconditional missing-source blocker**:
   - Run `skc enable A B`, `skc enable A B --force`, and TUI confirmation when `A` exists and `B` is missing from the library → verify all fail unconditionally leaving `A`, `.skills-companion.toml`, ledger, and disk untouched.
10. **Effective-set `enable` idempotency & stale-override recovery**:
    - (a) Running `enable S` when `S` is already active via preset `P` leaves `.skills-companion.toml` unchanged so disabling `P` later removes `S`.
    - (b) When `S` has a stale `[skills] disabled` override after upstream removes `S` from `P`, running `enable S` removes the stale override, adds `S` to `[skills] enabled`, and deploys `S`.
11. **All-or-nothing preflight on Class B conflicts & TUI cancel**:
    - When a 2-skill preset hits an unmanaged conflict on the 2nd skill (or the user cancels the TUI confirmation dialog), zero changes are written to `.skills-companion.toml`, ledger, `.gitignore`, or disk; after resolving or passing `--force`, retrying converges cleanly.
12. **Obsolete symlink cleanup, shared-directory toggles & final-skill `.gitignore` cleanliness**:
    - (a) Deploy `S` when custom agent `foo` uses `.foo-old/skills`, change `foo`'s `project_relative_skills_dir` to `.foo-new/skills`, and run `sync` → verify `.foo-new/skills/S` is created, `.foo-old/skills/S` (recorded in ledger `links` and verified as a managed symlink) is removed, and a non-managed directory in `.foo-old/skills` is preserved untouched.
    - (b) Disabling one of two enabled agents sharing `.trae/skills` preserves the symlink and reports it as still linked, while disabling both removes managed symlinks and leaves unmanaged local files and empty directories intact.
    - (c) Enable a single skill with `gitignore = true` and then disable that final skill → verify `git status --porcelain` reports zero untracked `.agents/.skills-companion-state.json` or `.agents/.skills-companion.lock` files.

---

## 8. Decision Summary

| Topic | Decision |
|---|---|
| Skills Manager integration | Sequential read-only `list` subprocess calls to bundled `skills-manager-cli >= 1.44.0 --json` (invoked without `--skills-root`, gated by pure read-only pre-flight checks on `$HOME/.skills-manager/skills-manager.db` + binary) |
| Deployment ledger | Local `.agents/.skills-companion-state.json` records deployed skill names, deployed SHA-256 hashes, and project-relative `links` |
| Transaction, concurrency, blocker classes & containment | Persistent advisory lock (`.agents/.skills-companion.lock`) + manifest/ledger snapshot check + full preflight re-check under lock (re-prompts TUI if a new edit/conflict appears while a dialog is open); Class A hard blockers vs. Class B confirmable blockers (including embedded `.git`); **manifest-first** atomic write and crash-reconciled recovery |
| Missing preset safety | Any unresolved preset in `[presets] enabled` (`Missing Preset`) blocks passive `sync` stale cleanup, preserves `[skills] disabled` overrides during preset disables, and retains managed `.gitignore` entries for deferred deployments; explicit `disable <skill>` records `[skills] disabled` and removes the guarded deployment |
| Agent toggle semantics | Controls `skills-companion`-managed symlinks for non-canonical directories (`project_relative_skills_dir != ".agents/skills"`), respecting shared target directories and transparently noting canonical/shared visibility |
| Empty `<agent>/skills/` directories | Leave intact when empty (do not prune) |
| Packaging & `skc` alias | Single `skills-companion` binary; `skc` created via symlink by users or package managers (e.g., Homebrew) |
