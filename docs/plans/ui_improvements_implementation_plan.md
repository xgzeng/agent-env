# Desktop UI improvements

Proposed implementation plan for [ui-improvements](../proposals/ui-improvements.md). The Resources and Included terminology decisions are accepted. Other choices below are recommendations for implementation. Screen numbers refer to the proposal's 20 macOS Graphite Light captures.

## Delivery sequence

Start with **A** (dialogs), **C** (issue classification), **E** (layout) and **F1** (accepted terminology rename, which has no prerequisites). A and C meet in **D1**, where semantic warning/danger tokens are introduced and users can see why an item needs attention and review consequences before making changes. Ship the P0 fixes together once **V0** verifies **B**, **D1** and **E** end-to-end and syncs the docs. P1 finishes batch repair (**D2**), navigation/filtering (**F2**), paths (**G**) and selection sources/refresh (**H**). P2 improves large catalogs, diff review (**D3**), editing, theme polish and final release verification (**N**).

Use `br ready -l ui-improvements` to find available work. Each row maps to a Beads title beginning with the task code after “UI”. Dependencies capture implementation prerequisites. Priority determines which ready work to pick first.

| Task | Priority | Requires | Unblocks | Screens |
|---|---|---|---|---|
| A · Standardize modal layout and confirmation copy | P0 | — | B D1 G | 03, 08, 13, 15, 17, 19, 20 |
| B · Safe deletion in sidebar and registry | P0 | A | F2 I V0 | 15, 19 |
| C · Derive one issue summary per project resource | P0 | — | D1 | 04–06, 08, 20 |
| D1 · Unify project warnings, chips and review actions | P0 | A C | D2 D3 F2 H M V0 | 04–06, 08, 20 |
| E · Fix odd grids and switch focus geometry | P0 | — | J L M V0 | 04, 09, 11, 13, 16, 18, 20 |
| V0 · Verify P0 checkpoint and sync docs | P0 | B D1 E | N | 03–06, 08, 09, 11, 13, 15, 19, 20 |
| F1 · Rename project Library to Resources and preset Enabled to Included | P1 | — | F2 | 01, 04, 18 |
| F2 · Standardize breadcrumbs, type icons and counted filters | P1 | B D1 F1 | H I K L | 04–06, 09, 11, 16, 18 |
| D2 · Batch Repair all and per-agent planned changes | P1 | D1 | N | 04–06, 20 |
| G · Shorten paths without losing their identity | P1 | A | N | 03–06, 20 |
| H · Explain selection sources and add project refresh | P1 | D1 F2 | N | 04–06 |
| D3 · Local-edit diff viewer for Review… | P2 | D1 | N | 05, 06, 20 |
| I · Show scoped usage in libraries and delete dialogs | P2 | B F2 | J K | 09, 11, 12, 15, 19 |
| J · Improve empty workspace and library cards | P2 | E I | N | 01, 02, 09, 11, 16 |
| K · Unify server testing and inspector recovery | P2 | F2 I | N | 06, 07, 12–14 |
| L · Scale the preset member editor | P2 | E F2 | N | 16–18 |
| M · Refine off-state switches and cross-theme contrast | P2 | D1 E | N | 02, 04–06, 18, 20 |
| N · Verify the desktop workflow, captures and documentation | P2 | V0 D2 D3 G H J K L M | Release | 01–20 |

## Scope and safeguards

- Keep project writes in the existing plan, apply and confirm flow in `src/project/session.rs`. A desktop label cannot grant permission. Refresh reads current state. Repair changes deployments. Recheck contacts a server. Keep these actions separate so browsing does not trigger writes.
- **Delete and disable in N projects** needs a separate design. Recents cannot establish every affected project, and registry deletion and project writes have distinct failure and approval paths. Ship navigation to affected items first. Before offering combined execution, define explicit project scope, preflight each target, obtain individual approvals, report partial completion and support retry without losing the definition needed for cleanup.
- For Missing, offer Disable where supported and a route to the relevant Library to restore the definition manually. A missing name alone cannot reconstruct its configuration. Avoid automatic project status dots until a current snapshot is available. A cached dot for an unopened project could mislead.
- No manifest, registry format, CLI or TUI behavior changes are planned (the TUI already uses "Library" only for the global catalog). Keep the shared engine authoritative. Desktop paths below are relative to `apps/desktop/src/` unless prefixed with `src/` or `apps/`.

## Checks for each change

Add focused tests beside the affected Rust module and use `cargo test --locked -p agent-env-desktop`. Exercise keyboard and pointer interactions in Native Shell. Record the platform and any unverified scenario. Keep [product requirements](../01_PRD.md) and [technical design](../02_DESIGN.md) synchronized in the same change as the behavior. Specifically reconcile warning placement, Refresh, agent states, availability badges, sidebar actions and editor testing. Review the [CLI reference](../03_CLI_REFERENCE.md) for shared terminology without renaming CLI output.

## P0 · Safety and consistency

### A. Standardize modal layout and confirmation copy

Use `presets/import_dialog.rs` as the visual reference. Share the shell in `dialogs.rs` with import, `ProjectPrompt` and `RegistryPrompt`. Mount above the entire window in `lib.rs`, dim the sidebar too, contain focus and scroll long details independently. Give every prompt a title, a one-sentence consequence, optional structured content and equal-height right-aligned Cancel, optional secondary, primary buttons. Extend `ui/primitives.rs` with destructive styling. Save stays primary beside destructive Discard. Escape cancels and restores focus. Enter must never implicitly authorize data loss.

Map every `src/blocker.rs` `ConfirmableBlocker` by variant, keeping the original `Confirmation` intact. Distinguish Initialize and open, Overwrite local edits, removal, replacement of foreign targets and embedded Git loss. When a request triggers several confirmations, list all consequences in one dialog (including initialization). Use a specific destructive verb for the actual operation. Put paths and fingerprints in collapsible, copyable Details. Allowlist fields so MCP writes, secret values and raw engine errors never reach text or clipboard. Give unknown failures a safe summary and recovery action.

Use `plural()` for 0/1/many servers, presets and affected projects. Match the trigger, title and action, e.g. `Disable 1 server`. Test each variant, mixed blockers, long names, Copy, cancellation without writes, stale confirmation, failed Save retaining its draft, and successful navigation exactly once. Check Save alignment at narrow and wide window sizes.

**Done when:** Every dialog shares the `import_dialog.rs` shell over the dimmed full window, destructive actions use destructive styling and verb labels, raw paths/hashes stay inside collapsible Details, pluralization is fixed, and unit tests cover all `ConfirmableBlocker` variants and cancellation/save edge cases.

### B. Safe deletion in sidebar and registry

In `sidebar.rs` reuse `preset_actions` and bind the menu to the clicked preset, independent of selection. Offer a keyboard-accessible ellipsis menu and secondary click. Align Library, Presets and Projects headings and plus buttons while preserving overview access, counts and scrolling. Label project removal `Remove from recents` and keep it local to the recent list.

In `registry/editor.rs` and `lib.rs` show the actual deletion target and affected drafts. List referencing presets with links to edit membership. `src/registry/editor.rs` rejects `DeleteServer` while references remain, so disable deletion until they are removed and revalidate on commit. For an allowed delete, state that deployments may remain and point to project cleanup. Test deleting another preset while editing, deleting the active one, stale references, cancel and focus return. Assert project files and unrelated drafts survive.

**Done when:** Sidebar hover-trash for presets is replaced by a per-row menu bound to the clicked item, sidebar headings and `+` buttons align, project removal is labeled `Remove from recents`, server deletion is disabled with preset links while referenced, and tests verify unrelated drafts and project files survive.

### C. Derive one issue summary per project resource

Add a desktop presentation module consumed by `library.rs` and `inspector.rs`. Key rows by `(ResourceKind, name)` so names can overlap. Derive a primary chip, ordered reasons, target, proposed action and allowed controls from `Project::items()`, `ProjectStatus`, `mcp_plan()`, `repair_detail` and `HealthMonitor`. Use typed facts for branching, never parse display strings. Keep labels local to desktop.

Apply this precedence for simultaneous findings. A failed registry load gets one project alert with Reload and suppresses missing cleanup. Confirmed missing definitions get red Missing and Disable where eligible. Local edits get amber Modified and Review. Foreign conflicts, unsupported targets and unknown state retain explicit explanations and guarded actions. Failed probes get red Unavailable with Recheck or Edit. Safe drift gets amber Needs repair with Repair. Healthy rows have no chip. Pending or unchecked probes imply no failure. Preserve secondary reasons and distinguish intentional overrides and unmanaged files from drift.

Table-test mixed failures, absent registry with no selections, missing preset members, stale health, name collisions, disabled resources and two targets on one row. Count distinct affected rows once and keep non-row blockers separate.

**Done when:** One desktop presentation module derives all row/detail issue summaries from typed engine facts with deterministic precedence, and table tests cover mixed failures, name collisions, disabled resources and multi-target rows.

### D1. Unify project warnings, chips and review actions

Define semantic warning and danger color tokens in `ui/tokens.rs` and `ui/themes.rs` distinct from the Graphite orange accent, pairing every warning chip with a label or shape so meaning survives grayscale.

Render one actionable banner above the project list in `library.rs` and `lib.rs`. Remove duplicate header messages only when represented, retaining unrelated blockers. Show total affected resources and `Show only issues` (batch `Repair all` follows in D2). The banner describes the whole project even while search filters the list. Group missing servers and presets separately using `missing_enabled` and `disable_missing`. Keep descriptions neutral, reserve consistent icon space, add full-row hover and keyboard access to details, and replace `Repair(Modified)` with `Review…`. A missing server reads “Not found in MCP Library”.

In `inspector.rs` use the same chip and hover reason. For local edits, `Review…` presents Overwrite local edits (reusing the original confirmation) and `Keep local edits`, which cancels the overwrite without modifying project state (inline diffing follows in D3). Keep the toggle and one primary action visible in the detail header, with Inspect and Edit in the secondary menu when applicable. Show variable names and set/unset only, with a top-aligned fix hint and Recheck.

**Done when:** Semantic warning/danger tokens are separate from Graphite orange, one project banner replaces duplicate header warnings, row descriptions stay neutral, `Repair(Modified)` is replaced by `Review…` with safe Overwrite/Keep actions, detail headers no longer wrap under action buttons, and docs reflect the new warning presentation.

### E. Fix odd grids and switch focus geometry

In `ui/primitives.rs` measure `two_col_grid` with 1, 2, 3 and 5 cards. The existing blank flex child lacks card decoration. Give both columns identical outer wrappers, flex basis, minimum width and gap, including the empty slot. Check actual card edges for Skills, MCP and Presets at narrow and wide widths with long descriptions. Keep the empty slot out of focus order.

Fix `enable_switch` so keyboard focus draws a visible ring without a grey rectangle or layout shift. Check pointer and keyboard transitions on project and preset rows.

**Done when:** Odd-count grids in Skills, MCP and Presets align identically with even rows at narrow and wide widths, empty grid slots are unfocusable, and `enable_switch` renders a clean focus ring with no grey box or shift.

### V0. Verify P0 checkpoint and sync docs

Before shipping the P0 batch (`A`, `B`, `C`, `D1`, `E`), run `cargo test --locked -p agent-env-desktop` and walk through the P0 reference scenarios (03–06, 08, 09, 11, 13, 15, 19, 20) in Native Shell with both pointer and keyboard navigation. Verify modal stacking/focus restore, safe sidebar deletion, neutral warning rows, odd-grid alignment and switch focus rings. Reconcile `docs/01_PRD.md` and `docs/02_DESIGN.md` with the shipped P0 behavior (warning presentation, sidebar deletion menu, dialog behavior).

**Done when:** All P0 tests pass, P0 interactive scenarios are verified on macOS (recording any Linux gaps), and PRD/Design docs match shipped P0 behavior.

## P1 · Navigation and selection

### F1. Rename project Library to Resources and preset Enabled to Included

Apply the accepted terminology decisions across the desktop app: use **Resources** for project item lists (e.g. “Open a project to view its Resources.”), **Library** only for global catalogs, **Included** and “2 of 5 included” for preset membership, **Enabled** for project deployment, and **MCP Servers** in the sidebar. Keep protocol **Resources** in MCP Inspector unchanged (or clearly scoped to server protocol capabilities). Audit empty states, accessibility labels, test selectors, `docs/01_PRD.md`, `docs/02_DESIGN.md` and `docs/03_CLI_REFERENCE.md` (without renaming CLI/TUI output).

**Done when:** No project view calls the project item list “Library”, preset detail uses “Included” everywhere, sidebar reads “MCP Servers”, and tests and docs are updated.

### F2. Standardize breadcrumbs, type icons and counted filters

In `ui/primitives.rs` standardize sentence-case root-first trails (e.g. `Projects / acme-web / rust-best-practices`) with a separate Back control on the left. Preserve route origin and unsaved-change guards. Replace letter badges (`P`/`S`/`M`) in the project list with layers, book, terminal and globe icons plus readable fallback names when transport is unknown. Use counted chips for finite filter groups, including `Needs attention`. Retain searchable selectors for long preset or tag lists. Compute counts after search and other groups, ignoring the current group. Disable empty options while allowing active filters to be cleared. Test back from nested routes, simultaneous filters, zero results and banner-to-chip navigation.

**Done when:** Every screen uses sentence-case root-first breadcrumbs with a separate Back button, project rows use type icons instead of letters, and finite filters use counted chips with disabled zero-count options.

### D2. Batch Repair all and per-agent planned changes

Extend the project banner from D1 with `Repair all` showing the eligible count. Batch eligible `repair_item_request` values via `Request::batch` and `Workspace::apply`. Exclude missing, review-only and probe-only items. Check expanded preset membership and project-wide effects in `Project::plan` before presenting scope. Never bypass blockers or auto-confirm other edits. Recompute from disk after completion or partial failure.

In `inspector.rs` add visible per-agent diagnosis and planned-change copy (replacing opaque `Create` chips), e.g. “Claude Code is missing an entry in `.mcp.json`. Repair will add it.” Test zero eligible, filtered lists, mixed drift and edits, cancellation, changed files between review and confirm, and repeated repair with no remaining changes.

**Done when:** `Repair all` batches only eligible items with accurate counts and project-wide preflight, per-agent detail rows explain both diagnosis and planned change, and tests cover partial failure, cancellation and stale-file rechecks.

### G. Shorten paths without losing their identity

Share a path formatter across `dialogs.rs`, `lib.rs`, `inspector.rs` and `skills/detail.rs`. Use component-aware `Path::strip_prefix` for project-relative deployment paths and home abbreviation. Preserve the basename under middle truncation, including outside home. Keep original paths for hover, accessible descriptions, explicit Copy and native Reveal in Finder or Linux file manager. Handle unavailable reveal actions with a useful error. For initialization show the chosen folder and an expandable full destination before approval.

Test sibling prefixes, Unicode, long components, duplicate folder names and missing targets. Check exact clipboard content for a full path and verify that raw absolute paths stay out of dialog summaries.

**Done when:** Project headers, detail cards and dialogs use the shared formatter with Copy and Reveal actions, full paths never leak into dialog summaries, and path-formatter edge cases are unit-tested.

### H. Explain selection sources and add project refresh

In `lib.rs` separate labeled Agents and Git groups. Pair each agent icon with its name or accessible tooltip, check active agents and mute inactive ones. Add Refresh in the header using `Project::refresh` with current catalog inputs. Preserve valid filters, selection and scroll position, invalidate obsolete health results and handle a disappeared manifest through the open guard. Refresh must never apply a repair.

Use `ItemSelection` and effective preset membership in `library.rs` and `inspector.rs`. Show direct, via named presets, both, and explicit exclusion. Distinguish deployed membership from available catalog membership and remove duplicate preset lists. Test overlapping presets, pending membership changes, explicit off, disk edits, refresh failure and recovery without manifest writes.

**Done when:** Project headers have a working read-only Refresh button, Agents and Git sit in separate labeled groups with clear on/off agent states, rows distinguish direct vs. preset-inherited selections, and detail pages show each preset list once.

## P2 · Catalogs, editing and verification

### D3. Local-edit diff viewer for Review…

Enhance the `Review…` flow from D1 with an inline comparison before overwriting local edits. Restrict comparisons to the intended roots, skip symlinks and omit sensitive content. Show a bounded text diff for readable skill files, file summaries for binary or large changes and field names only for MCP changes. Preserve `Keep local edits` (cancel without writes) and `Overwrite local edits` (reusing the original confirmation).

**Done when:** `Review…` renders safe bounded diffs for skill edits, summaries for binary/large files and field-only summaries for MCP edits, skipping symlinks and never exposing secrets.

### I. Show scoped usage in libraries and delete dialogs

Add a read-only usage summary shared by `skills/library.rs`, `registry/library_view.rs`, `registry/server_form.rs` and `dialogs.rs`. Read only known recent project manifests off the render thread without initialization, reconciliation or probing. Resolve direct and saved preset selections with existing selection rules and exclusions. Treat a missing manifest as unknown and never open a project session to collect counts. Deduplicate by project root and count each resource once per project. Label “Enabled in N recent projects” as selection evidence only. Show skipped or unreadable counts and distinguish unknown from zero. List matching projects as guarded navigation links and list registry preset references separately.

Invalidate after changes to recents, selections or registry and on refresh. Ignore late results for an old snapshot. Verify duplicate roots, broken manifests, unavailable catalogs and exclusions with disposable fixtures. Assert no writes. Usage is advisory and never authorizes deletion.

**Done when:** Library cards, server editor and delete dialogs display non-blocking “Enabled in N recent projects” usage with guarded links, zero disk writes occur during scanning, and stale snapshots are discarded.

### J. Improve empty workspace and library cards

In `lib.rs` offer `Open project…`, recent projects and counts of skills, servers and presets, distinguishing unavailable data from empty catalogs. Reuse existing navigation and initialization prompts. In `skills/library.rs` move source badges to card footers. In `registry/library_view.rs` expose cached health after `Check all`, including pending and failure states. Use one `Add server` split control with explicit stdio and HTTP choices, avoiding creation on menu open. Intentionally keep per-card `Check` and `Inspect` in the library for quick non-editing checks (while the editor merges them into `Test connection` in K).

Test no recents, missing Skills Manager, interrupted checks, both transports, odd grids and canceled navigation. Confirm library entry starts no automatic probe. Offer `Open in Skills Manager` only if a supported launch mechanism is verified on that host.

**Done when:** Empty workspace offers actionable navigation and catalog counts, Skill cards put source in the footer, MCP cards show cached health badges and use a single `Add server` split control, and entering the library triggers no automatic probes.

### K. Unify server testing and inspector recovery

In `registry/server_form.rs` and `ui/primitives.rs` show editable affordances for inline title/description, consistent top labels across stdio and HTTP, “Bearer token variable” with a visual `$` prefix, and secret guidance beside mappings. Keep the prefix out of stored values. Use `Editor::dirty` for `Unsaved changes` and Save availability, retaining validation and discard guards.

Replace editor `Check` and `Inspect` with `Test connection` (editor-specific, distinct from library per-card Check/Inspect in J). Validate the current draft and explain that testing launches the draft command or contacts its endpoint, then explicitly run one inspection using `registry/probe.rs` and `mcp_inspector`, deriving availability from the report. Render results inline and keep the draft intact. Never cache an unsaved draft as the saved definition. Discard stale results after edits, retries or navigation. Preserve project and library inspection routes. On failure show safe cause, suggested fix, `Edit server`, `Re-inspect` and inactive `Overview`, `Tools`, `Resources` and `Prompts` tabs.

Test invalid drafts with no launch, clean and reverted forms, missing variables, timeout, retry, stale completion and success with local fixtures. Check that Save is never implicit, results omit secrets and the saved cache changes only for an identical saved definition.

**Done when:** Both transport forms share one top-label layout with clear inline-edit cues and dirty-state Save button, `Test connection` inspects drafts inline without polluting the saved cache, and MCP Inspector failure states show cause, fix hint and tab skeleton.

### L. Scale the preset member editor

In `presets/detail.rs` give name and description visible editing cues. Search skills and servers by name, add `Included only`, keep full membership totals independent of filtering, and highlight the whole row. Keep missing members removable. Retain immediate membership saves and blur or Enter metadata commits. Preserve unsaved metadata across toggles and restore previous membership on failure.

Test large lists, keyboard traversal, the last visible member disappearing, empty results, unavailable Skills Manager, duplicate names, failed writes and import refresh. Keep the full list searchable so users can still discover excluded items.

**Done when:** Preset detail supports name search and `Included only` filtering with full-row hover, visible inline-edit cues, preserved totals and safe rollback on failed saves.

### M. Refine off-state switches and cross-theme contrast

Building on `E`'s switch focus geometry and `D1`'s semantic warning/danger tokens, update `ui/tokens.rs`, `ui/themes.rs` and shared primitives so off-state switch tracks use a light neutral in light mode and a muted neutral in dark mode, with clear disabled, hover and focus states. Verify contrast and grayscale legibility of warnings, destructive buttons, accents and switches across all bundled themes (`Default`, `Graphite`, `Nord`) in Light and Dark modes, including live appearance changes while a dialog is open.

**Done when:** Off-state switches no longer overpower on-state switches, and all bundled themes pass light/dark and live-switch contrast checks for warnings, destructive controls and focus rings.

### N. Verify the desktop workflow, captures and documentation

Extend `apps/desktop/App.test.tsx` and `apps/desktop/tests/parity.py` as applicable. Use disposable projects and local MCP fixtures, and add a repeatable screenshot capture pass (via `nsh test` screenshot support in `apps/desktop/.nsh/types/nsh/test.d.ts`, writing to an ignored output directory such as `tmp/screenshots-after/`) covering all 20 reference scenarios for before/after comparison. Walk through opening, cancellation, repair review, missing cleanup, preset editing, testing an unsaved server and returning to a refreshed project. Compare manifest, registry and deployed files before and after each operation. Log step, expected result and observed outcome with safe fixture labels.

Run `cargo test --workspace --locked`, `nsh test` from `apps/desktop`, and `python3 apps/desktop/tests/parity.py --release` from the root on macOS. Record platform gaps explicitly. Check Linux and macOS, Graphite light and dark, compact and wide windows, keyboard-only navigation, long paths, odd grids, focus restoration and all 20 reference scenarios. Reconcile `docs/01_PRD.md`, `docs/02_DESIGN.md` and `apps/desktop/README.md` with shipped behavior and check `docs/03_CLI_REFERENCE.md` accuracy.

**Done when:** All workspace, NSH and parity test suites pass, all 20 reference scenarios are reproducibly captured and checked across light/dark and narrow/wide layouts, and PRD, Design, desktop README and CLI Reference are reconciled.
