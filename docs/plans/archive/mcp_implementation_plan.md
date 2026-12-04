# Project MCP implementation plan

**Status:** Completed (archived). The local registry, scoped CLI, and reviewed TUI workflows are implemented. Linux rendering is verified for Codex, Claude Code, and Antigravity CLI. Antigravity IDE support is deferred to `skills-companion-t1-cargo-scaffold-antigravity-ide-mcp-8tb`. Native macOS verification and enablement are deferred to `skills-companion-t1-cargo-scaffold-macos-mcp-compat-vhg`. This plan sequences the accepted [PRD §10](../../01_PRD.md#10-project-mcp-support) and [technical design §9](../../02_DESIGN.md#9-project-mcp-milestone--initial-design).

A user should be able to define a server once, select it in two repositories, preview exactly which project files will change, and sync each repository independently. The first implementation slice ends at a read-only preview. Native writes follow once ownership and interruption handling can be tested together.

## Work packages and dependencies

| Package | Depends on | Deliverable |
| --- | --- | --- |
| A. Target verification | None | Evidence for target eligibility and supported transports and credential references |
| B. Project selections | None | Compatible manifest codec and deterministic selection resolution |
| C. Registry and adapters | A | Hand-populated registry and pure native configuration renderers |
| D. Read-only planning | B, C | CLI list, status, and dry run with recovery-aware classification |
| E. Apply and recovery | D | Locked writes, adoption, conflict resolution, and crash recovery |
| F. CLI and TUI integration | E | Staged selections and combined, skills-only, and MCP-only workflows |
| G. Release verification | F | Compatibility evidence, regression results, and operator instructions |

### A. Verify target behavior before choosing the registry format

Use disposable project directories on Linux for first-release verification. For each Codex, Claude Code, and Antigravity CLI combination tested, record client version, installation type, Skills Manager availability result, native path, transport, credential reference, and observed outcome. For stdio, verify the child receives the intended environment mapping. For HTTP, make an authenticated request to a controlled endpoint with a test credential. Record success or failure without retaining credential values. Exercise client trust and approval through each client's normal flow.

Specifically test Antigravity CLI workspace discovery and accepted HTTP keys, and verify that eligibility works on a CLI-only install and excludes an IDE-only install. Distinguish unsupported mappings from untested ones. Both remain unavailable to the renderer. Feed verified shapes into design §9.4 before freezing the per-user registry path, serialization, and manual setup example.

### B. Implement project selections independently of adapters

Extend `src/config.rs` with the proposed MCP preset and server tables. Keep v1 as the default for absent and versionless manifests, and accept explicit v2. Upgrade when an MCP selection or override is first persisted and retain v2 through cleanup. Test a versionless legacy manifest, a new skills-only project, and v1 compatibility with the old binary. Verify that the old binary rejects a mutation before rewriting the manifest or ledger after the first MCP selection, during pending cleanup, and after cleanup completes. Start with in-memory registry fixtures so this work can proceed during A.

Resolve the union of explicitly enabled servers and known enabled preset members, then subtract disabled IDs. Return unresolved enabled presets separately so D can distinguish an indeterminate selection from a removal. Preserve missing selections and overrides. Test overlapping presets, a missing preset, an explicitly disabled missing server, and a display-name change. Reuse agent exclusions while allowing a canonical-directory MCP target to be disabled independently of canonical skill copies.

### C. Build registry loading and native adapters

Implement the format selected in A and document initial population. Validate IDs, duplicate definitions, transport shape, and references. Expose distinct absent, malformed, unreadable, and valid registry results. Keep project selection operations read-only with respect to this file.

Give each adapter a target path, owned connection keys, capability checks, and parse/render operations. Compare complete parsed entries for adoption and only the connection fields for deployed drift. Exercise a transport switch, a manually added header, unrelated tool settings, and comments outside edited Codex TOML sections. Reject unsupported mappings with agent and server identifiers. Use secret sentinel fixtures to verify redaction, including parser errors.

### D. Deliver the read-only slice

Dispatch the scope in `src/engine/plan.rs` before reading domain-specific inputs. Test MCP-only preview with a malformed skill ledger and skills-only preview with an unreadable registry and malformed MCP state. Follow design §9.2 for shared ignore bookkeeping so either scope retains the other domain's private paths without loading its state.

Validate native paths before reading bytes. Test a symlinked config file, a dangling symlink, a symlinked parent, and a non-regular file. Combine all actions for each valid native file against one snapshot. Classify pending MCP state in memory before evaluating drift. Show actions, paths, conflicts, and blockers in list, status, and preview. Exact unmanaged matches propose adoption. Differing unmanaged matches block.

When a registry definition disappears or an unresolved enabled preset makes selection uncertain, retain verified deployments for eligible agents. Explicit server disables and agent ineligibility still allow guarded removal. Test a missing preset alongside a resolved preset that drops a member, then restore or deselect the missing preset and verify that stale entries can be cleaned up.

Test combined preview with both a skill repair and malformed MCP config. Verify that preview creates no lock, metadata, or native file and makes no server launches or endpoint connections.

### E. Apply under the project lock

Extend `src/engine/exec.rs` to reload scoped inputs and replan under the existing lock. Gate all requested work before committing the manifest. Compare the reviewed MCP actions with the locked replan, including ownership-only adoption and other changes without confirmation blockers. Return the revised plan for fresh review if that action set changes. Return a structured partial outcome for failures after mutation begins, including whether the manifest was saved and which actions completed or remain pending. Test an MCP-only apply with a malformed skill ledger and a skills-only apply with unreadable or malformed MCP inputs.

Implement the ordered manifest, journal, staging, replacement, and ownership writes in design §9.3. Verify the staging identity before cleanup, preserve native access restrictions, and repeat path and full-file snapshot checks before replacement. Use fault hooks in `tests/concurrency_and_crash.rs` before staging identity is recorded, before rename, after rename, and before ownership finalization. Cover recovery with both completed and conflicting entries in one file, a late second-file conflict, concurrent syncs, edits to unrelated fields, and first creation interrupted before ownership is recorded. Exercise relinquishment for changed and deleted entries. Verify a second apply is a no-op and that native secrets stay out of the journal and diagnostics.

### F. Connect user workflows

Wire `src/cli` and `src/tui` to the scope, review, and partial outcomes delivered in E. CLI server and preset toggles persist selections under lock and defer native reconciliation. Keep skill command behavior and explain agent toggles that immediately affect skills and stage MCP work. Enable TUI save for registry-only drift and CLI-staged selections with an empty draft. Present revised plans for review. After a partial commit, reload the saved project state and retain outstanding intent. Keep the draft on cancellation.

Cover typed rows with identical display names, overlapping preset groups, canonical agent toggles, and TUI startup and skill save with a broken registry in a skills-only project. Update the managed ignore block for private bookkeeping and staging paths while preserving user rules and the Git index.

### G. Release checks

Run `cargo test`, including CLI smoke, safety/sync, and concurrency/crash suites. Exercise the two-repository workflow with one registry. Run supported live client checks separately from deterministic CI fixtures. Trace each of the [23 acceptance scenarios and additional release checks](../../proposals/archive/mcp-support.md#acceptance-scenarios) to a passing test or a recorded manual result. Update the PRD, design, and user-facing registry setup and command examples to reflect verified behavior before release.

#### Acceptance evidence so far

The [CLI smoke tests](../../../tests/cli_smoke.rs), [crash and concurrency tests](../../../tests/concurrency_and_crash.rs), [TUI tests](../../../src/tui/mod.rs), and [adapter tests](../../../src/mcp/adapters.rs) cover the local implementation. The [compatibility matrix](../../02_DESIGN.md#94-target-verification-and-open-design-work) records live results separately.

| Scenario | Evidence and remaining verification |
| --- | --- |
| 1 | `one_registry_drives_two_repositories_without_cross_project_changes` applies stdio and HTTP definitions and checks ID-based selection. The [live probe](../../../tests/live/mcp_compat.py) loaded Skills Companion's generated configs in Codex and Claude Code on Linux. Separate interactive runs confirmed native workspace trust in both clients and per-project MCP approval in Claude Code. Signed-in Antigravity CLI started plain stdio and HTTP from Skills Companion-generated config after workspace trust. |
| 2 | `antigravity_cli_respects_installation_mapping_and_ownership` applies across all three Linux targets, verifies no-op retries, and disables a selected server. Its managed entries are removed while unrelated Codex settings and unmanaged Claude Code and Antigravity entries remain. |
| 3 | The CLI scope test proves byte-preserving adoption, guarded removal, a differing unmanaged collision even under `--force`, and the malformed-file gate. The crash suite covers same-file and second-file conflicts. |
| 4 | The live probe authenticated Skills Companion's generated Codex and Claude Code configurations on Linux. The mixed-capability CLI fixture verifies all writes stop when one mapping is unsupported. In both global and workspace tests, Antigravity CLI accepted literal test headers with either URL key and passed the tested environment references through unchanged. No Antigravity CLI credential reference is verified. |
| 5 | Existing skill suites and `tui_with_bad_registry_still_saves_skills_in_legacy_projects` pass. |
| 6 | The two-repository test removes a definition, verifies retention, then disables the missing ID and removes its deployment. |
| 7 | CLI and TUI fixtures verify canonical-directory agent controls, global eligibility, and preservation of canonical skill copies. The three-target fixture verifies that disabling Antigravity removes only the owned entry and that re-enabling it restores the entry while preserving other agents. |
| 8 | The TUI test searches matching display names, stages the MCP row, and saves its override. The canonical-agent CLI fixture verifies the listing includes all four item types with overlapping names. |
| 9 | The TUI test displays one server under both presets, and the resolver test checks that shared membership survives disabling one preset. |
| 10 | The two-repository test removes an enabled preset, checks deployment retention, and checks that an override remains. |
| 11 | The two-repository test stages a preset and a direct selection independently, then verifies that disabling one project leaves the other project and registry byte-identical. |
| 12 | The CLI scope test proves combined and isolated preview and apply, including a repair and native update in one transaction. The malformed-config tests verify that combined CLI apply preserves deployment and a blocked TUI save keeps the skill draft. |
| 13 | The two-repository test changes an endpoint and preset membership, then applies the normal combined sync. |
| 14 | `mcp_recovers_managed_update_and_can_relinquish_a_deleted_entry` recovers a replacement after rename, then detects deletion of a different interrupted update as a conflict. The mixed-entry fixture verifies that an external edit and a completed entry can coexist in one pending file without lost ownership. |
| 15 | The CLI scope test verifies native bytes remain unchanged after a preset or agent toggle, previews the removal, and reconciles after agent re-enable. The two-repository test exercises an explicit server toggle. |
| 16 | The two-repository test checks the native key after a display name change. The CLI scope test rejects a duplicate server definition and verifies no changes to the manifest, native bytes, or private state. |
| 17 | `combined_workspace_and_mcp_cli_contend_and_retry_completes_both_domains` runs the MCP-only CLI while a combined writer holds the lock, verifies contention, and checks the retried plan has no remaining deployment actions. |
| 18 | The CLI scope test verifies absent, unreadable, and malformed registries preserve active deployments and ownership. A crash fixture verifies a skill-only repair preserves a valid pending journal, native bytes, and the manifest. The degraded TUI fixture verifies a legacy skill save. |
| 19 | The TUI test verifies registry drift, review with a staged skill edit, cancellation, and renewed review when the registry changes after preview. When a matching unmanaged entry appears during review, the TUI presents a revised adoption plan and writes ownership only after renewed approval. The native config stays byte-identical. |
| 20 | CLI tests reject a differing unmanaged entry under `--force` and require confirmation before replacing or removing manual edits. The crash suite verifies that a later unrelated edit survives a previously approved removal. |
| 21 | The managed-update test injects an unrelated Codex setting before the final snapshot check. The stale plan stops and a fresh update preserves the setting. |
| 22 | `mcp_retries_approved_removal_without_persisting_native_credentials` verifies redaction and reuse of exact durable approval. |
| 23 | `mcp_created_and_adopted_entries_preserve_tool_settings_and_confirm_manual_connection_edits` exercises both origins, endpoint changes, a manual header, a transport switch, and confirmation that names the approval field before removal. |

Supplemental fixtures cover retaining private ignore rules after the last skill
is removed, owner-only staging with an unrelated native credential, and a
TUI partial apply with retained pending deployment.
`mcp_retries_before_and_after_native_rename_without_losing_ownership` verifies
that status, MCP list, and dry run agree on first-write recovery while leaving
the native file and journal byte-identical.
`mcp_relinquishes_one_conflict_and_keeps_the_other_completed_entry` rejects
stale or unconfirmed relinquishment, reports a relinquished entry as an
unmanaged collision while enabled, and verifies a successful CLI sync after
disable that preserves the user's entry and recovers the other entry.
The managed-update fixture also verifies relinquishment of a deleted entry.
The pre-MCP binary check remains recorded in the manifest bead.
The Linux Antigravity CLI probe verified both supported transports against the
config generated from the documented registry workflow.
