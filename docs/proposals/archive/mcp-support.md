# Proposal for Project MCP Support

**Status:** Implemented for the Linux MCP milestone (archived). The [PRD](../../01_PRD.md#10-project-mcp-support) carries the product requirements.

Skills Companion already lets users choose which skills belong in a repository.
The proposed milestone extends that workflow to Model Context Protocol (MCP)
servers. Skills Companion owns a local MCP registry that each user can reuse
across projects. It holds server definitions and MCP presets. Skills Manager
continues to supply skills, skill presets, and agent availability. Users browse
both catalogs in one list and choose what to enable for the current project.
[Current product requirements](../../01_PRD.md)

## First-Release Scope

Manage project MCP configuration for Codex, Claude Code, and Google Antigravity CLI
on Linux. Antigravity IDE support and native macOS MCP verification are
planned for later releases.
The Skills Companion CLI is the interface for agent-driven operations and
supports inspecting, previewing, applying, and removing project entries.
The combined project sync handles skills and MCP, and a dedicated MCP sync
handles MCP alone. Use `skc sync --skills-only` for skills alone. All three
scopes support a dry-run preview. Central registry editing
through a Skills Manager–style UI is planned for a later iteration.

## Requirements

| ID | Requirement |
| --- | --- |
| MCP-1 | Skills Companion maintains a local, per-user MCP registry outside individual projects. Store server definitions and MCP preset membership under stable IDs. Use each server ID verbatim as the native MCP entry key on every target. A display name can change independently of its ID. Reject duplicate registry IDs and IDs a target cannot represent. Evaluate existing entries under the same key using MCP-5. The project manifest records only MCP preset selections and per-server enable or disable selections by ID. Existing skill workflows continue to work with the same manifest. |
| MCP-2 | Support Codex, Claude Code, and Google Antigravity CLI (`agy`) in the first MCP release on Linux. Resolve enabled server IDs from the registry and write project-scoped entries to the files listed below. List the supported targets and explain why a requested definition cannot be represented by a target. |
| MCP-3 | Registry definitions support local stdio servers defined by an executable and argument list, and remote Streamable HTTP servers defined by an endpoint. Document the supported credential reference and authentication combinations by target and transport. Leave credential resolution, OAuth login, server startup, and client trust or approval to the target agent. A requested credential mapping the target cannot use blocks apply and identifies the server, agent, and unsupported mapping without printing any credential value. |
| MCP-4 | Provide CLI commands to list registry items and their project status, enable or disable servers and presets, and preview and apply changes. CLI enable and disable update project selections in the manifest. Native MCP entries reconcile on the next explicit sync that includes MCP or on TUI save. Show missing registry definitions, deployment drift, and same-name conflicts. A preview shows target files, server actions, and blockers with zero project writes, server launches, or network connections to configured endpoints. |
| MCP-5 | Preserve unrelated native configuration and unmanaged server entries. Treat a same-name entry that exactly matches the rendered target configuration as already applied. On apply, record it as managed for that server ID and agent without rewriting the native config. A differing same-name unmanaged entry blocks apply and reports the server ID, agent, and file path. A manual edit to a known managed entry requires confirmation before replacing or removing it. Disabling a server removes only entries with verified ownership. |
| MCP-6 | Serialize all project writes through the existing project lock, including combined sync, MCP-only sync, TUI save, and CLI selection or agent changes. Revalidate the relevant manifest, ownership and recovery records, registry inputs, and target files under the lock before applying the plan. Check path containment and replace each native config atomically using the file-level concurrency checks below. Persist recovery information before each planned MCP write. After interruption, verify completed writes against the expected result, finish recording ownership, and continue reconciliation. If the live entry differs from both the recorded before and after states, report a conflict and preserve it. Repeating a successful sync is a no-op. |
| MCP-7 | Write credential references to target files. Keep resolved secret values out of generated project data, previews, logs, and deployment metadata, including recovery records and confirmation output. Preserve agent-managed approval settings, global config files, and the Git index. Create or update native MCP entries on explicit apply. |
| MCP-8 | If an ID is absent from a valid registry, report it and preserve project selections and overrides. Retain verified deployments on eligible agents when the missing definition prevents determining whether they are still wanted. Explicit server or agent disables can still remove verified entries. If the registry file itself is absent, unreadable, or malformed, report the path and block apply in a scope that includes MCP when the project has an enabled MCP selection, managed MCP entries, or pending MCP recovery. Preserve the existing deployments. In any project, `skc sync --skills-only` can preview and apply skill reconciliation without reading the MCP registry. |
| MCP-9 | Deploy an enabled server only to supported agents enabled in Skills Manager, installed locally, and active under the existing `[agents].disabled` setting. Determine installation as specified in [PRD §10](../../01_PRD.md#10-project-mcp-support). Reuse `skc agents list/enable/disable/reset` for project-level MCP targeting. CLI agent changes take effect for MCP on the next explicit sync that includes MCP. Apply removes verified managed entries from agents that become ineligible and restores eligible entries when agents are re-enabled. The project's server selection stays in effect throughout. |
| MCP-10 | Show skills, MCP servers, skill presets, and MCP presets together in the main TUI list and the CLI project listing. Identify each row by type so matching names are unambiguous. In the TUI, show preset members within their groups and use the existing search, preview, toggle, and save workflow for both item types. |
| MCP-11 | An enabled MCP preset enables its member servers. Project-level per-server overrides take precedence. A server stays enabled if explicitly selected or covered by another enabled preset, unless explicitly disabled. Show preset selection separately from whether all or only some of its members are enabled. |
| MCP-12 | Document how to populate the local registry for this iteration. Build the registry management UI for editing server definitions, presets, and preset membership in a later iteration. Project enable, disable, and apply operations use the registry as a read-only source. |
| MCP-13 | Support combined sync through `skc sync`, skills-only sync through `skc sync --skills-only`, and a dedicated MCP-only sync. All three sync scopes support dry runs. The skills-only scope uses the existing skill planner and project lock, preserves MCP selections, native entries, ownership and pending recovery, and ignores MCP blockers. Combined sync and TUI save preflight skills and MCP together. Before any TUI save that would change MCP files or ownership, show the pending MCP actions for explicit review, including changes driven by the registry. A changed plan requires renewed review. A blocker in either scope stops project changes, including TUI manifest writes, until resolved or confirmed where applicable. A blocked or cancelled save keeps the draft. The MCP-only command previews and applies MCP changes exclusively. |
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

Agent controls must cover MCP targets that use the canonical skill directory.
For example, disabling the Antigravity target for the project removes its managed MCP
entries from `.agents/mcp_config.json` on apply. Canonical skill copies remain
available under `.agents/skills/`. The CLI should explain the effect on both
MCP configuration and skill discovery.

## Acceptance Scenarios

1. With one local server and one remote server in the user's registry,
   enable both IDs in a project. Use the CLI to preview and apply the plan.
   For each target and transport verified as eligible in the pre-design
   compatibility matrix, verify discovery through native project configuration. Verify that the
   manifest records only the selected IDs.
2. Start with unrelated Codex settings and user-managed servers in Claude
   Code and Antigravity CLI. Apply twice, then disable a registry item for the
   project. Verify that the second apply is a no-op and disabling the item
   removes only its verified managed entries.
3. Start with a same-name entry whose configuration exactly matches the
   registry definition rendered for that agent. Verify that the dry run
   reports the match, apply records it as managed without changing the
   native file, and a later disable removes it. With a differing same-name
   unmanaged entry, verify that apply reports the server ID, agent, and path,
   and preserves the file. Verify that malformed files and concurrent
   edits also block apply and preserve existing user data.
4. For each supported authenticated target and transport, use a test
   credential and verify that the agent connects to a test server after
   apply. Verify that project files, previews, and diagnostics omit the
   literal value. Verify that an unsupported credential mapping blocks apply
   before any target files are written.
5. Open an existing skills-only repository. Verify that its CLI and TUI
   workflows work as before and create no MCP configuration files.
6. Remove a definition from the registry while its ID is enabled in a
   project. Verify that sync reports the missing ID and preserves the project
   selection and deployed entries. Explicitly disable the ID and verify that
   its verified managed entries can still be removed.
7. With the same server enabled for all three agents, disable the Antigravity CLI target for
   the project. Verify that preview and apply remove only its managed MCP
   entry, and that re-enabling Antigravity restores the entry on apply.
   Repeat with an agent disabled in Skills Manager and verify that project
   controls respect the global setting.
8. Open a project with a skill and an MCP server that share a display name.
   Verify that the TUI and CLI show both with distinct types. In the TUI,
   find both by search and toggle the MCP server under its preset. Verify
   that saving changes the intended MCP selection.
9. Enable two MCP presets with overlapping membership. Disable one member
   explicitly and verify both preset groups reflect the override wherever
   that member appears. Disable one preset and verify that the remaining
   preset still enables shared members that have no disable override.
10. Remove an enabled MCP preset from the central registry. Verify sync
    reports the missing preset, preserves existing deployments that depend
    on it, and retains per-server overrides.
11. Populate the local registry with a server and preset once. Enable the
    preset in one repository and the server directly in another. Disable it
    in the second repository and verify that the registry and first
    repository still have their original definitions and selections.
12. Stage a skill repair and an MCP change in the same project. Verify that
    combined sync previews and applies both, and that the MCP-only sync
    previews and applies just the MCP change. Introduce a malformed MCP
    config and verify that the combined dry run reports the blocker and
    the skill repair, combined apply makes zero writes, and TUI save makes
    zero writes while keeping the draft.
13. Change a registry server definition and the membership of an enabled
    preset. Verify that a normal sync preview shows the changes and applying
    the sync reconciles eligible entries while respecting project overrides.
14. Interrupt an existing managed MCP server update after replacing its
    native entry and before finalizing ownership. Verify that retry
    recognizes the expected new entry, completes ownership recording, and
    finishes any remaining changes. Repeat with an intervening manual edit
    and verify that retry reports a conflict and preserves the edit.
15. Enable and disable an MCP server or preset through the CLI. Verify that
    the manifest changes immediately and the native config changes only on
    apply. Disable an agent through the CLI and verify that the preview
    reports the pending MCP removal.
16. Change a server's display name and verify that its native entry key
    stays the same. Supply duplicate server IDs and verify that preflight
    rejects them without writing a target file.
17. Run combined sync and MCP-only sync concurrently in the same project.
    Verify that the losing writer reports lock contention or a stale plan
    and makes no deployment or ownership changes. Retry and verify that
    the project converges.
18. With managed MCP entries present, test an absent, unreadable, and
    malformed registry. Verify that apply reports the failure and preserves
    project state. Repeat in a skills-only project and verify that skill
    operations still work. With a malformed registry, open the TUI, verify it
    reports the registry error, and save a skill change. In the project with managed MCP entries and a
    broken registry, stage a skill repair. Verify `skc sync --skills-only
    --dry-run` previews it with zero writes and `skc sync --skills-only`
    applies it while preserving MCP files, selections, ownership, and any
    pending MCP recovery record.
19. Change an enabled server centrally, then stage only a skill change in
    the TUI. Verify that the save review includes the MCP change. Cancel
    and verify that nothing is applied and the draft is retained. Change
    the registry after preview and verify that save requires renewed review.
20. Manually edit a managed entry. Verify apply pauses before replacing or
    removing it, and that explicit confirmation applies only the reviewed
    changes while preserving unrelated entries. Repeat with a differing
    unmanaged entry and verify that `--force` still reports a hard blocker.
21. After planning a Codex entry update, change an unrelated setting in
    the same file before the final snapshot check. Verify apply reports a
    stale plan and preserves the edit. Retry from a fresh plan and verify
    both the edited setting and the desired MCP entry are present.
22. Add a test-only literal authorization header to a managed entry, approve
    removal, and interrupt apply after the journal is durable. Verify a retry
    with the same live entry and desired removal completes removal without fresh approval. Verify the literal is absent from the journal, ledger,
    preview, confirmation, and diagnostics.

23. For both a created and an adopted entry, add a tool approval setting and
    change the registry endpoint. Verify sync updates the endpoint and preserves
    the setting without prompting. Add a previously absent native header and
    verify the next update requires confirmation. Switch transports and verify
    obsolete connection keys are cleared. Disable the server and verify removal
    lists the approval field by name and waits for confirmation.

## Additional Release Requirements and Acceptance Checks

- Recovery and preview use the same classification. List, status, and dry run
  evaluate the journal in memory. If a write already landed, preview the
  remaining work using the recovered ownership, even for a first-time create.
  If the entry still matches the before state, replan against current inputs.
  Persist approval for the reviewed agent, server, action and before/after
  fingerprints in the journal. Across retries, require fresh confirmation if
  the planned write differs from that approval. A different live
  state requires resolution. Provide an explicit, entry-specific action to
  relinquish ownership and clear its journal record under lock after rechecking
  the reviewed fingerprint or absence marker. Leave an already deleted entry
  absent and preserve any existing native entry. An enabled selection
  then follows the ordinary unmanaged-entry rules. Test this after an
  interrupted creation and update, including a subsequent successful sync
  after the user disables the selection.
- For a late conflict in a multi-file apply, finalize verified completed
  writes independently. Stop remaining writes and report completed and pending
  actions, including whether the manifest was saved. Reload durable state in
  the TUI and retain outstanding intent for fresh review. Test a conflict on
  the second file after the first replacement. The zero-write blocker guarantee
  applies to blockers detected before mutation begins.
- Create native staging files with owner-only access, preserve existing native
  file access restrictions on replacement, and clean up verified abandoned
  staging files on retry. Test interruption before rename with an unrelated
  credential already in the native file. Redact values from errors, previews,
  and confirmations, including parser diagnostics.
- Never add shared native config paths to the managed Git ignore block. With
  managed ignores enabled, retain ignore coverage for private MCP bookkeeping
  and temporary files across skill-only operations and removal of the last
  skill. Preserve existing user ignore rules and TOML comments and formatting
  outside changed entries. Leave the native file in place after final removal.
- CLI selections stage intent. Validate new enables against the registry and
  distinguish servers from presets explicitly. Allow disabling a missing ID.
  Report deferred deployment and any immediate skill changes from an agent
  command. A missing registry is an empty catalog for a project without MCP
  state. Report malformed or unreadable registries on MCP inspection. Direct
  skill commands and skills-only sync, including `--update`, need no registry.
- TUI agent controls include supported canonical-directory MCP targets. Reload
  refreshes both catalogs. Save reviews pending deployment changes even with
  an empty edit draft. Test a registry-only update and a CLI-staged selection.
- An unsupported credential mapping on an eligible target blocks the entire
  requested MCP apply. Preview identifies the affected pair. Verify mixed
  capabilities with two servers. Unverified mappings are unavailable.
- Existing binaries must fail before rewriting a manifest or ledger containing
  MCP data they cannot preserve. Test an old-client mutation after the first
  MCP selection and during pending cleanup. Keep legacy skills-only projects
  readable. Choose the schema versions and metadata layout in technical design.

## Decisions Before Technical Design

- Before choosing the registry format, record the tested target versions,
  transports and credential mappings in a compatibility matrix. Test Antigravity
  CLI workspace discovery, accepted HTTP keys and credential references.
  Record Skills Manager eligibility on a CLI-only install.
- Choose the registry's storage location, format, and initial population
  workflow. Settle the MCP manifest table names and CLI syntax for listing,
  server and preset selection, sync, and relinquishing ownership.
