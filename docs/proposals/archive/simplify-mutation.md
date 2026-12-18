# Proposal — Simplify Project Resource Mutation & Deployment

**Status:** Implemented (all five decisions confirmed). See [the technical design](../../02_DESIGN.md) for the final state format and replay rules.

## 1. Problem

The project mutation engine (`src/project/` and `src/project/mcp/`) grew around commands rather than desired state. Each command acquired its own manifest algebra, scoping rule, concurrency check, and crash-recovery mechanism, with separate implementations for skills and MCP:

1. **17 `MutationIntent` variants**, including 6 wrapper/translator variants (`Select`, `Combined`, `Batch`, `ReconcileItem`, `McpSelection`, `DisableMissingMcp`), alongside `SelectionAction` and `SelectionChange`.
2. **Two manifest-editing paths** (`apply_intent` vs `mcp::commands::change_selections_from_registry`) with divergent override rules.
3. **Asymmetric staged vs. immediate CLI behavior**: CLI `enable`/`disable`/`agents` deployed skills immediately while staging MCP until `sync`, whereas TUI and desktop applied both immediately.
4. **Per-intent scoping** (`resolve_reconcile_scope`, `plan_mcp_phase`, `cleanup_scope`) with cross-server pending-recovery blockers.
5. **Sprawling missing-preset algebra** across skill enable/disable branches, override pruning, stale cleanup, `.gitignore` retention, and MCP retention.
6. **Four overlapping concurrency checks** plus a no-op fast-path replan.
7. **Two separate crash-recovery mechanisms** (skill `pending_cleanup` nonces vs. MCP `journal.rs` entry transitions/approvals/staging inodes) multiplexed onto `.agent-env.lock` via `.agent-env.lock.recovery` in-place rewrites.

## 2. Target Architecture: Edit Manifest -> Full Reconcile

Every mutation follows one pipeline:

1. **Pure manifest edits (`Edit` & `Request`)**:
   - `Edit::Set { kind: ItemKind, name: String, enabled: bool }`
   - `Edit::Agent { key: String, enabled: bool }`
   - `Edit::ResetAgents`
   - `Edit::Gitignore(bool)`
   - `Edit::Init`
   - Combined with `Refresh` (`None`, `Items(BTreeSet<(ItemKind, String)>)`, `All`) in `Request`.
   - CLI name matching resolves user arguments to `(ItemKind, name)` edits before planning.
2. **Unified override rule** for both skills and MCP servers:
   - Given `inherited = covered_by_enabled_preset(item)`: if `desired == inherited`, remove explicit override; otherwise record `desired`.
   - No automatic override pruning on preset disable.
3. **Immediate full-project reconciliation across CLI, TUI, and desktop**:
   - CLI `enable`/`disable`/`preset`/`agents` reconcile both skills and MCP immediately, matching TUI and desktop. `sync` is `Request` with empty `edits`.
   - The planner always diffs the whole project's desired state against observed state.
   - Request scope only determines which items may prompt for confirmation (or fail on item-scoped conflicts); out-of-scope actions that require confirmation or hit unrelated item-level drift are deferred with a warning rather than blocking the requested edit.
4. **Single missing-definition rule**:
   - Missing skills/servers that remain selected retain their verified deployments with a warning.
   - Any unresolved enabled preset freezes passive removals (retaining deployed skills and owned MCP entries not explicitly disabled) without pruning overrides.
5. **Single concurrency check via locked edit replay**:
   - Under `.agent-env.lock`, replay `Request` against freshly loaded manifest, state, registry, and disk observations. If the planned operations or confirmable blockers differ from the reviewed plan, return the revised plan for review (or ask the CLI user to re-run).
6. **Split lock file from state file & idempotent recovery**:
   - `.agent-env.lock` is an empty advisory `flock` file; deployment state lives in `.agent-env.state.toml` written via standard atomic temp-file + `rename` (eliminating `.agent-env.lock.recovery` and in-place inode rewrites).
   - Leftover staging entries (`.agents/skills/.agent-env-*` and `<dir>/.agent-env-mcp-stage.*`) are swept by reserved prefix under the project lock.
   - MCP ownership records `owned[agent][server] = { deployed: Option<Fingerprint>, pending: Option<Option<Fingerprint>> }` before native writes so an interrupted write matching either fingerprint converges cleanly on the next reconcile without reusing crash-stale approvals.

## 3. Accepted Decisions

1. **CLI MCP behavior**: Apply immediately on `enable`/`disable`/`preset`/`agents` (consistent with TUI and desktop).
2. **Out-of-scope confirmables**: Defer with a warning instead of blocking the requested edit.
3. **Missing preset**: Freeze passive removals while any enabled preset is unresolved.
4. **Override pruning**: Never prune explicit overrides automatically.
5. **Crash approvals**: Drop post-crash approval reuse; require fresh review/confirmation if confirmable edits remain.
