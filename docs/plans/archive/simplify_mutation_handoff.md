> **Completed.** Historical handoff for Steps 3–8. The [technical design](../../02_DESIGN.md) describes the implemented behavior.

# Handoff — Simplify Project Resource Mutation & Deployment (Steps 3–8)

**Companion Proposal:** [docs/proposals/archive/simplify-mutation.md](../../proposals/archive/simplify-mutation.md)

**Mandatory Repo Rules:** [AGENTS.md](../../../AGENTS.md)
- Official docs ([docs/01_PRD.md](../../01_PRD.md), [docs/02_DESIGN.md](../../02_DESIGN.md), [docs/03_CLI_REFERENCE.md](../../03_CLI_REFERENCE.md)) **must always match the code** at the end of any stopping point.
- **No backward compatibility** is required for on-disk private state/lock formats (`.agent-env.lock`) or internal Rust APIs unless explicitly requested by the user.

---

## 1. Accepted Design Decisions

All five open design questions were confirmed by the user:

1. **CLI MCP behavior**: **Apply immediately** on `enable`, `disable`, `preset enable/disable`, and `agents enable/disable/reset` (matching TUI and Desktop). `sync` is simply `Request::sync()` (empty `edits`).
2. **Out-of-scope confirmables / conflicts**: **Defer with a warning** instead of blocking an item-focused request.
3. **Missing preset**: **Freeze passive removals** while any enabled preset is unresolved in `presets.toml`.
4. **Override pruning**: **Never prune** explicit `false` overrides automatically on preset disable.
5. **Post-crash approvals**: **Drop crash-persisted approval reuse**; if an interrupted action still requires confirmation on retry, prompt/require `--force` fresh.

---

## 2. Current Baseline (Steps 1 & 2 Complete — 147/147 Tests Green)

### What is already done
- **Step 1 (Dead code & `.gitignore` pass)**:
  - Removed unused `project::run_mutation` and `project::mcp::commands::{stage_selections, change_selection, sync, validate, protected_paths}`.
  - Replaced `git::mcp_ignore_entries` with `git::check_gitignore_accessible` preflight validation and consolidated `.gitignore` updates in `src/project/exec.rs` into a single pass at the end of `apply_deployments`.
- **Step 2 (Unified `Edit` & `Request` model)**:
  - Created `src/project/edit.rs` with `Edit` (`Set`, `Agent`, `ResetAgents`, `Gitignore`, `Init`), `Refresh` (`None`, `Items`, `All`), `Request`, `resolve_cli_items` (resolving CLI names across skills and MCP servers *before* planning), and the unified `set_override` manifest rule shared by `[skills]` and `[mcps]`.
  - Deleted `MutationIntent` (all 17 variants), `SelectionAction`, and `mcp::commands::SelectionChange` across `src/`, `apps/cli/`, `apps/desktop/`, and all integration/unit tests.

### Transitional shims still present (to remove in Steps 3–7)
- `plan_command` in `src/project/plan.rs` & `Project::plan_command` in `src/project/session.rs` & `replan_for_commit` in `src/project/exec.rs` (keeps CLI MCP staged until Step 3).
- `single_item_target`, `is_gitignore_only`, `resolve_reconcile_scope`, and `plan_mcp_phase` scoping in `src/project/plan.rs`, plus `Snapshot::cleanup_scope` in `src/project/mcp/plan.rs` (to remove in Step 4).
- Separate skill/MCP missing-preset retention branches in `src/project/plan.rs` and `src/project/mcp/plan.rs` (to unify in Step 5).
- `toml_snapshot`, `ledger_snapshot`, `request_touches_registry`, `HardBlocker::stale_snapshot` / `is_stale`, and the pre-lock no-op fast-path replan in `src/project/exec.rs` (to simplify in Step 6).
- Shared `.agent-env.lock` state+lock storage with `.agent-env.lock.recovery` (`src/project/storage.rs`), skill `PendingCleanup` nonces (`src/fs_ops.rs`, `src/project/ledger.rs`), and MCP `Transition`/`Recovery`/`PendingFile`/`Staging` journal (`src/project/mcp/journal.rs`, `src/project/mcp/exec.rs`) (to simplify in Step 7).

---

## 3. Step-by-Step Guide for Remaining Work

Keep tests compiling and passing after each step (`cargo fmt`, `cargo clippy --workspace --all-targets --locked -- -D warnings`, `cargo test --workspace --locked`).

### Step 3 — Unify immediate deployment across CLI and UIs

**Goal:** Make CLI `enable`, `disable`, `preset enable/disable`, and `agents enable/disable/reset` deploy both skills and native MCP configs immediately, using the exact same `Project::plan(&request)` path as TUI and Desktop.

1. **`src/project/plan.rs`**:
   - Delete `pub(super) fn plan_command`.
   - Remove `reconcile_mcp: bool` from `plan_request` and `plan_mcp_phase` (MCP is always planned when `snapshot.native.is_some()` and not skipped).
2. **`src/project/session.rs`**:
   - Delete `Project::plan_command`.
3. **`src/project/exec.rs`**:
   - Delete `replan_for_commit` and call `plan_mutation_with_registry_and_protected` directly in both call sites (remove `plan_command` and `ProjectSnapshot` imports from `exec.rs`).
4. **`apps/cli/src/cli/mod.rs`**:
   - Replace all `ctx.project.plan_command(&request)` calls with `ctx.project.plan(&request)`.
   - Delete `apply_selection_and_print` (and its `"MCP selection saved. Run sync to apply native config changes."` message); route `PresetCommand::{Enable, Disable}` and `select_items_and_print` directly through `exec_and_print(ctx, request, false)`.
   - Remove `"MCP targeting reconciles on the next sync."` from `exec_and_print`.
5. **Tests to update for immediate CLI MCP apply**:
   - `apps/cli/tests/cli_smoke.rs`:
     - `mcp_cli_stages_previews_adopts_and_reconciles_unified_workflows` (around lines 384–461): `preset enable tools` and `agents disable/enable codex` will now apply MCP immediately rather than waiting for `sync`. To test `Adopt` and `UnmanagedConflict` via CLI, seed `.codex/config.toml` *before* running `preset enable tools` (or write `.agent-env.toml` directly for `sync --dry-run` / `sync` tests).
     - `selection_matches_both_catalogs_and_unifies_presets` (line 551): `.codex/config.toml` will now exist immediately after `enable alpha beta extra` because `codex` is installed and `alpha`/`extra` are MCP servers!
     - `one_registry_drives_two_repositories_without_cross_project_changes` (lines 629–723): `preset enable` / `enable` / `preset disable` / `disable` apply immediately without needing a follow-up `sync` (keep `sync` where testing external edits to `presets.toml` / `mcps/*.toml`).
     - `mcp_created_and_adopted_entries_preserve_tool_settings_and_confirm_manual_connection_edits` (lines 865–914): `enable search` immediately creates/adopts; `disable search` with extra `approval` field will immediately hit the confirmable removal guard (`run(&["disable", "search"], false)` -> `run(&["--force", "disable", "search"], true)`).
     - Linux-gated tests `canonical_agents_stage_mcp_removal_and_respect_host_installation` (line 920) & `antigravity_cli_respects_installation_mapping_and_ownership` (line 1117): update `agents disable/enable` and `disable example` assertions for immediate MCP reconciliation (keep `#[cfg(target_os = "linux")]` compiling cleanly).
6. **Docs**: Update `docs/01_PRD.md` (MCP-4 and CLI sections), `docs/02_DESIGN.md` (§1.1, §4.1 item 5, §9.1), `docs/03_CLI_REFERENCE.md` (`enable`/`disable`, `preset`, `agents`), and `README.md` if it mentions staged CLI MCP selections.

---

### Step 4 — Full project reconciliation with deferral filter

**Goal:** Always diff the full desired project state against observed disk state, and replace per-request scoping (`resolve_reconcile_scope` / `plan_scoped` / `cleanup_scope`) with an approval/blocker **deferral filter**.

1. **Derive `Focus` from `Request`** (e.g. `Request::focus(loaded_registry)`):
   - `Focus::All` when:
     - `request.edits.is_empty()` and `matches!(request.refresh, Refresh::None | Refresh::All)` (`sync` / `sync --update`), OR
     - `request.edits` contains `Edit::Agent { .. }`, `Edit::ResetAgents`, or `Edit::Init`.
   - `Focus::Items { skills: BTreeSet<String>, mcps: BTreeSet<String> }` when `request` consists only of `Edit::Set`, `Edit::Gitignore`, and/or `Refresh::Items`:
     - `(ItemKind::Skill, s)` -> insert `s` into `skills`.
     - `(ItemKind::McpServer, m)` -> insert `m` (and `reg.server_key(id)` if resolved) into `mcps`.
     - `(ItemKind::Preset, p)` -> if resolved in `loaded_registry`, extend `skills` with `preset.skills` and `mcps` with `preset.mcps` (mapped through `server_key`). If `p` is *not* in `loaded_registry` and is being disabled (`enabled: false`), treat newly unretained stale skills and unretained owned MCP servers as in-focus so disabling a missing preset cleans up its orphaned deployments.
     - Pure `Edit::Gitignore` has empty `skills` and empty `mcps`.
2. **Skill planner (`plan_skill_ops` in `src/project/plan.rs`)**:
   - Remove `skill_scope: Option<&BTreeSet<String>>`. Plan across all `target_state.skills`.
   - For each skill: collect its candidate `PlannedSkillOp` and any per-skill `ConfirmableBlocker`s (`UnmanagedCanonicalCollision`, `LocalEditLoss`, `EmbeddedGitRepo`, `ForeignSymlinkTarget`).
   - If the skill is **out of focus** (`Focus::Items` where `!skills.contains(name)`):
     - If the op has **confirmable blockers**: drop the op and its confirmable blockers, and push a warning (`"Deferred skill '<name>': confirmation required"`).
     - Note on pure `Edit::Gitignore`: verify `apps/desktop/src/project/tests.rs:358` (`p.apply(Request::set_gitignore(false))`) — clean projects have zero skill/MCP ops anyway.
3. **MCP planner (`src/project/mcp/plan.rs`)**:
   - Delete `Snapshot::cleanup_scope` and `scope: Option<&BTreeSet<String>>` filtering of `desired`/`owned`.
   - Pass `Focus` (or `mcp_focus: Option<&BTreeSet<String>>` where `None` means `Focus::All`).
   - **Important invariant to preserve (`MCP-8`)**: Keep `needs_registry` in `mcp/plan.rs` (`manifest.presets.has_enabled() || manifest.mcps.has_enabled() || state.owned... || !state.pending.is_empty()`) so a malformed/missing registry still blocks mutations when the project has active presets/MCP (`apps/desktop/src/project/tests.rs:424` asserts this!).
   - For any server `id` that is **out of focus** (`mcp_focus.is_some_and(|set| !set.contains(id))`):
     - If planning `id` hits `confirm == true` (`McpEdit`), `UnmanagedConflict`, `UnsupportedMapping`, or `RecoveryConflict` (or pending work on another server before Step 7): do **not** push to `plan.blockers`, `file.actions`, or `file.changes`; keep `file.statuses.insert(id, status)` and push a `warning` instead!
     - Verify `apps/cli/tests/concurrency_and_crash.rs:1452` (`scoped_mcp_sync_preserves_other_native_entries_and_unrelated_drift`): toggling/repairing `"first"` while `"second"` has `[mcp_servers.second] command = 'unmanaged'` succeeds without touching `"second"`, while `Request::sync()` (`Focus::All`) still blocks on `"second"`.
   - Update `apps/desktop/src/project/tests.rs:748` (`missing_preset_cleanup_...`): under full reconciliation, `manifest.skills.enable("pending")` IS now deployed (`.agents/skills/pending/SKILL.md` exists!) when `disable_missing` runs.

---

### Step 5 — Simplify missing-preset and override retention rules

**Goal:** Consolidate missing-definition retention into one shared concept across skills and MCP.

1. Verify the single rule across `src/project/state.rs`, `src/project/plan.rs`, `src/project/selection.rs`, and `src/project/mcp/plan.rs`:
   - Missing skill or missing MCP server that remains selected -> retain existing deployment on disk / eligible agents and emit a warning.
   - Any unresolved enabled preset (`!target_state.missing_presets.is_empty()`) -> freeze passive removals for any deployed skill or owned MCP server not explicitly disabled in the current `Request` (`explicit_disable_skills` / `explicit_disable_mcps` or `manifest.*.is_disabled(id)`).
2. Clean up warning text in `src/project/plan.rs` (remove mention of `"and override pruning"` from `"Missing Preset(s) in registry: ..."` since overrides are never auto-pruned; check if any test matches that substring first — `safety_and_sync.rs:179` checks `status` output `"Missing Preset(s): Rust"`, not the warning string).
3. Verify `acceptance_2_missing_preset_safeguards` (`apps/cli/tests/safety_and_sync.rs:113`) and `one_registry_drives_two_repositories_without_cross_project_changes` (`apps/cli/tests/cli_smoke.rs:666`).

---

### Step 6 — Switch concurrency check to locked edit replay

**Goal:** Replace the 4 snapshot/staleness checks + pre-lock fast-path replan in `src/project/exec.rs` with a single locked replay check.

1. **How locked replay works (`src/project/exec.rs`)**:
   - Remove `toml_snapshot` and `ledger_snapshot` from `PlannedMutation` and `ProjectSnapshot` (and delete `manifest::snapshot_hash` if unused).
   - Remove `request_touches_registry` and the pre-lock `!plan.has_changes()` fast-path replan (wait: preserve the invariant that a pure no-op `sync` on an **untouched empty workspace** does NOT create `.agent-env.lock`! Simply check `if !plan.has_changes() && !lock_path.exists() && matches!(hook, FaultHook::None)` -> verify fresh lock-free `plan_mutation` also has `!current.has_changes()` and `current.hard_blockers.is_empty()` and return `Applied` without creating `.agent-env.lock`!).
   - Under `ProjectLock` in `revalidate_under_lock`:
     1. Load fresh `ProjectSnapshot` and run `fresh.plan(catalog, &plan.request, protected)` -> `refreshed`.
     2. If `!refreshed.hard_blockers.is_empty()`, return `CommitOutcome::HardBlocked(refreshed.hard_blockers)`.
     3. Compare planned work between `plan` and `refreshed`:
        - Skill ops (`plan.skill_ops == refreshed.skill_ops`),
        - MCP file actions/changes (`plan.mcp.as_ref().map(|p| &p.files) == refreshed.mcp.as_ref().map(|p| &p.files)`),
        - Manifest write effect (`plan.manifest_changed == refreshed.manifest_changed`, and any keys touched by `plan.request` produce the same change),
        - Gitignore plan (`plan.gitignore_plan == refreshed.gitignore_plan`).
     4. If planned work differs OR `refreshed.confirmable_blockers` is not a subset of `confirmed` (when `!force`):
        - Return `CommitOutcome::NeedsConfirmation { plan: Box::new(refreshed), blockers, revised: true }` (or a dedicated `CommitOutcome::Revised(Box<PlannedMutation>)` / `NeedsConfirmation` when confirmables exist and a stale/revised error message on CLI/UI when `blockers.is_empty()`).
2. **Watch out for 3 existing concurrency tests**:
   - `apps/desktop/src/project/tests.rs:306, 315, 366` (`partial_and_stale_actions_reload_and_require_an_explicit_retry`): lines 306 & 366 append `# external\n` comment bytes to `.agent-env.toml` and line 313 changes `deployed_at` in the ledger, expecting `p.apply(...)` to reject stale state! Under pure edit-replay (§2.5: *"Because commits replay the edits under the lock against freshly read inputs, a manifest change made by someone else in the meantime is kept, not lost. The only check needed: `replan(request) -> if ops != reviewed ops -> return Revised`"*), benign comment edits or unrelated manifest changes that don't alter `ops` succeed and preserve the external manifest bytes! Update lines 306–320 & 366–375 of `apps/desktop/src/project/tests.rs` (and `apps/cli/src/tui/tests.rs:724` where `manifest.gitignore` is flipped externally — note flipping `manifest.gitignore` *does* change `gitignore_plan` from `Sync` to `None`, so comparing `gitignore_plan` catches `tui/tests.rs:727` automatically!).
   - `apps/desktop/src/project/tests.rs:438` (`managed_native_file_and_skill_link_stay_at_open_snapshot_until_reload`): deleting `.claude/skills/sample` externally causes `refreshed.skill_ops` under full reconciliation (Step 4) to gain `ReconcileLinksOnly("sample")`, which differs from `plan.skill_ops` (`[CopyAndRecord("new")]`), automatically triggering the revised-plan abort and reload!
   - `apps/cli/tests/concurrency_and_crash.rs:55` (`acceptance_4_concurrent_cli_and_stale_snapshot`): `enable A` and `enable B` running concurrently will NOW both succeed and preserve **both** `A` and `B` in `.agent-env.toml` (which Acceptance Test #4 in `02_DESIGN.md` §7 item 4a explicitly allows: *"verify either both `A` and `B` survive, OR one caller cleanly receives a lock/stale-snapshot error with zero lost updates"*!).

---

### Step 7 — Split state from lock file and simplify recovery

**Goal:** Eliminate `src/project/storage.rs` (`.agent-env.lock.recovery` + same-inode rewrite dance), skill `PendingCleanup` nonces, and the complex MCP `Transition`/`Staging`/`FileIdentity` journal.

1. **Separate `.agent-env.lock` from `.agent-env.state.toml`**:
   - `.agent-env.lock` (`ProjectLock::REL_PATH`): empty advisory `flock` file only, never read or parsed as TOML.
   - `.agent-env.state.toml` (e.g. `PROJECT_STATE_FILE = ".agent-env.state.toml"`): plain versioned TOML document containing `version = 1`, `[skills]` (`deployed: BTreeMap<String, DeployedSkill>`), and `[mcp]` (`owned: BTreeMap<String, BTreeMap<String, OwnedMcpEntry>>`).
   - Read directly via `paths::read_project_file`; write under `ProjectLock` via standard sibling temp-file `.agent-env.state.toml.tmp.<nonce>` + `sync_all` + `rename` + parent dir `sync_directory`.
   - Delete `src/project/storage.rs` (329 lines) completely!
   - Update `private_state_ignore_entries()` in `src/project/git.rs` (and its unit test at `git.rs:521`, plus `safety_and_sync.rs:198`) to cover `/.agent-env.lock`, `/.agent-env.state.toml`, `/.agent-env.state.toml.tmp.*`, `/.agents/skills/.agent-env-*`, and MCP staging patterns whenever `.agent-env.lock` or `.agent-env.state.toml` is present.
2. **Prefix-based staging sweep under `ProjectLock`**:
   - Rename skill temporary directories in `src/fs_ops.rs` from `.tmp-<S>-<nonce>` / `.old-<S>-<nonce>` / `.del-<S>-<nonce>` to reserved prefix `.agent-env-tmp-<S>-<nonce>` / `.agent-env-old-<S>-<nonce>` / `.agent-env-del-<S>-<nonce>` under `.agents/skills/`.
   - **Critical test detail**: `src/project/exec.rs:824` creates `.agents/skills/.old-review-notes` to verify user dot-directories are never swept. Sweeping only `.agents/skills/.agent-env-*` (after checking containment and `OFlags::NOFOLLOW` / `symlink_metadata`) preserves `.old-review-notes` while deleting `PendingCleanup` from `StateLedger` and `fs_ops.rs`!
   - Sweep `<mcp-parent-dir>/.agent-env-mcp-stage.*` regular files under `ProjectLock` for capabilities-enabled MCP agents (respecting `adapter.mcp_capabilities().recovery` on macOS where Antigravity recovery is gated — see `concurrency_and_crash.rs:1353` `unverified_mcp_operations_preserve_native_ledger_and_staging`!).
3. **Simplified MCP ownership (`OwnedEntry` with pending fingerprint)**:
   - Replace `owned` + `pending: BTreeMap<String, PendingFile>` in `src/project/mcp/journal.rs` with:
     ```rust
     pub struct OwnedEntry {
         /// Last confirmed deployed connection fingerprint (`None` if newly creating).
         pub deployed: Option<Fingerprint>,
         /// Connection fingerprint currently being written (`Some(None)` when removing).
         pub pending: Option<Option<Fingerprint>>,
     }
     ```
     (Or store `deployed: Option<Fingerprint>` + `pending_after: Option<EntryState>` so whole-entry adoption/recovery still distinguishes untouched vs user-edited entries cleanly without storing raw secrets.)
   - Before replacing an agent's native config file, write `pending` for each changing server in that file to `.agent-env.state.toml`. After atomic replacement succeeds, update `deployed` and clear `pending`.
   - On the next plan/reconcile:
     - If `live` matches `pending` -> finalize `deployed` (no native write needed, `ActionKind::Recover` or silent finalize).
     - If `live` matches `deployed` -> normal replan against current registry (no post-crash approval reuse; if confirmable, ask fresh).
     - If `pending.is_some()` and `live` matches *neither* `deployed` nor `pending` -> `RecoveryConflict` (resolvable via `agent-env relinquish <agent> <id> --force`, which simply deletes `owned[agent][id]`).
   - Update `concurrency_and_crash.rs` MCP journal/staging tests (`lines 550–620`, `1200–1448`) and `apps/desktop/src/project/tests.rs:823` (`server_status_counts_uninspected_targets_and_pending_recovery`) to match the new `OwnedEntry` struct.

---

### Step 8 — Update official documentation & run final verification

Per [AGENTS.md](../../../AGENTS.md), verify all three official specs match the final code:
1. [docs/01_PRD.md](../../01_PRD.md):
   - Update `.agent-env.lock` / `.agent-env.state.toml` description, immediate CLI MCP deployment in `MCP-4`, and missing-preset / override rules.
2. [docs/02_DESIGN.md](../../02_DESIGN.md):
   - Update Mermaid architecture diagram, §1.3–1.4, §3.3–3.4 (separate advisory lock file `.agent-env.lock` and atomic state file `.agent-env.state.toml`), §4.1 (`Edit`, `Request`, `set_override`, missing-preset freeze, deferral filter), §5.2–5.4 (locked edit replay, prefix staging sweep), §6.2 (`.gitignore` entries), and §9.1–9.3 (immediate CLI apply, simplified `OwnedEntry` MCP recovery).
3. [docs/03_CLI_REFERENCE.md](../../03_CLI_REFERENCE.md) & [README.md](../../../README.md):
   - Update `enable`/`disable`, `preset`, `agents`, `sync`, and state file descriptions.

#### Final verification commands
Note: On macOS inside the terminal sandbox, `cargo check`, `cargo fmt`, `cargo clippy`, and `cargo doc` run sandboxed, while `cargo test` linking (`cc` -> `xcode-select`) requires running outside the sandbox (`BypassSandbox: true`).

```sh
cargo fmt --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo doc --no-deps --locked
cargo test --workspace --locked
```
