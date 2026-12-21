# agent-env Desktop — UI Improvement Proposal

**Status** Proposed. Terminology decisions (§1.3) accepted.

Source: 20 screenshots in `tmp/screenshots/` (Graphite theme, Light mode, macOS).

## TL;DR

The visual base is good: a warm palette, card-based detail pages, a consistent icon hue per type, and a clear sidebar. The main problems are **consistency** and **clarity of state**, not styling:

1. **Dialogs** use five different layouts. Destructive actions are not styled as destructive, and raw paths and hashes show up in dialog text.
2. **Health and status** are shown in too many ways ("Needs repair", "Repair(Modified)", "Unavailable", "Missing", "Create"). The text explains what is broken but not what Repair will do.
3. **Overloaded words**: "Library" (global catalog vs. project list) and "Enabled" (in the project vs. in the preset) each mean two things.
4. **Long absolute paths** take over headers, detail cards and dialogs.
5. **Repeated patterns don't match**: breadcrumbs, filters (dropdown vs. chips), type markers (letters vs. icons) and form layouts change from screen to screen.

---

## 1. Cross-cutting issues

### 1.1 Dialogs: one standard, destructive semantics

| Screenshot | Problem |
|---|---|
| [03](../../tmp/screenshots/03-dialog-initialize-project.png) | Primary button on the left, Cancel on the right, neither styled as primary. The full `/private/var/folders/...` path wraps over 3 lines. |
| [08](../../tmp/screenshots/08-dialog-disable-missing.png) | Cancel on the left. Title says "selections", the trigger says "servers". "1 missing MCP **servers**" is a plural bug. |
| [13](../../tmp/screenshots/13-dialog-unsaved-changes.png) | The orange Save button is taller and sits lower than Cancel/Discard. Discard is not marked as destructive. |
| [15](../../tmp/screenshots/15-dialog-delete-mcp-server.png), [19](../../tmp/screenshots/19-dialog-delete-preset.png) | Delete looks the same as Cancel. The body is a paragraph of manual follow-up steps. |
| [20](../../tmp/screenshots/20-dialog-apply-local-changes.png) | Apply is on the left. The body starts lowercase and shows a raw engine error with the full path and a sha256 hash. A destructive overwrite is labeled "Apply". |
| [17](../../tmp/screenshots/17-dialog-import-presets.png) | ✅ The good one: title, subtitle, structured content, outlined Cancel, filled primary on the right. |

**Proposal:** use the 17 layout for every dialog.
- Layout: title, one-sentence summary, optional structured details (list, collapsible "Details"), then a right-aligned footer: `[Cancel] [Secondary] [Primary]`.
- Use a **destructive variant** (red fill or red text) for Delete, Discard, Overwrite, and Disable when it removes deployments.
- Name the button after the verb: "Overwrite local edits", "Delete server", "Disable 1 server".
- Never show raw engine errors as the body. Map them to a human message and put the path or hash under a collapsible "Details" with Copy.
- **Make delete actionable:** "pg-readonly is used by **Backend Tools** and enabled in **acme-web**." Offer `[Delete]` and `[Delete and disable in 1 project]` instead of explaining the manual steps.
- Fix pluralization everywhere ("1 missing MCP server").
- The dim overlay leaves the sidebar bright. Either dim the whole window or present the dialog as a sheet.

### 1.2 Health and status vocabulary

The same concept looks different on each screen:
- Project rows ([04](../../tmp/screenshots/04-project-workspace.png), [20](../../tmp/screenshots/20-dialog-apply-local-changes.png)) use a yellow row border, **orange description text**, a `Repair` button, a `Repair(Modified)` button (missing space), an `Unavailable` chip and a `⚠ Missing` chip.
- Detail pages ([05](../../tmp/screenshots/05-project-skill-detail.png), [06](../../tmp/screenshots/06-project-mcp-detail.png)) show "Needs repair" as plain text, and "Create" chips with no explanation.

**Proposal:** define one taxonomy and render it the same way everywhere.

| State | Chip | Meaning shown on hover and in details | Action |
|---|---|---|---|
| In sync | none (or a subtle ✓) | — | — |
| Needs repair | `● Needs repair` (amber) | "Symlink missing for Claude Code" | Repair |
| Modified | `● Modified` (amber) | "Local edits in .agents/skills/release-notes" | Review… (diff / overwrite / keep) |
| Unavailable | `● Unavailable` (red) | "LOCAL_SEARCH_TOKEN is not set" | Recheck / Edit server |
| Missing | `▲ Missing` (red) | "Not in the MCP Library" | Disable / Restore |

- Keep the **description text neutral**. Orange body text hurts readability and makes three warnings look like a wall of yellow.
- Put **one** issues banner above the list instead of a Repair button on every row: "3 items need attention · [Repair all] [Show only issues]". Per-row actions can show on hover or in the detail page.
- On detail pages, replace `Status: Needs repair` with **diagnosis + plan**, e.g. "Claude Code: missing in `.mcp.json` → Repair will add the entry". The current "Create" chip is the planned action; label it that way.
- Choose a warning hue that is clearly different from the Graphite **accent orange**. Right now on-toggles, primary buttons, preset chips and warnings are all orange or amber.

> [!NOTE]
> 02_DESIGN.md describes "an inline warning icon … reveals the reason on hover", but the screenshots show Repair buttons on the rows. Whichever direction wins, update the design doc to match.

### 1.3 Terminology

- **"Library"** is both the global catalog (sidebar section, "Skill Library", "MCP Library") and the project's item list ("Open a project to view its Library", [01](../../tmp/screenshots/01-empty-workspace.png)). **Decision:** rename the project list to **"Resources"** (e.g. "Open a project to view its Resources."). "Library" now refers only to the global catalog.
- **"Enabled"** in Preset detail ([18](../../tmp/screenshots/18-preset-detail.png)) means *member of this preset* ("2 of 5 enabled", column "Enabled"). In projects it means *deployed*. **Decision:** use **"Included" / "2 of 5 included"** for preset membership. "Enabled" now refers only to project deployment.
- Use one name per type: "MCP" in the sidebar, "MCP Library" and "MCP Servers" elsewhere. Suggest sidebar **"MCP Servers"**.

### 1.4 Paths

The temp-dir paths in the screenshots are an extreme case, but real paths will also be long.
- In headers (04), show `~/…/acme-web` with middle truncation, plus a copy button and Reveal in Finder.
- In detail cards (05), show **project-relative** paths (`.agents/skills/rust-best-practices`) and `~`-abbreviate central paths. Show the full path on hover or copy.
- In dialogs, never put full paths in the body (see 1.1).

### 1.5 Navigation and breadcrumbs

Current variants:
- `PROJECTS / acme-web`
- `PROJECTS / ‹ acme-web / rust-best-practices` (the back chevron sits in the middle of the trail)
- `PRESETS` (one crumb)
- `‹ Presets / Core Workflow` (no root, different case)

**Proposal:** one breadcrumb style in sentence case, with the root always present (`Projects / acme-web / rust-best-practices`). Put a separate back button (or ⌘[) on the left, not inside the trail.

### 1.6 Type markers and filters

- The project list uses letter badges **P / S / M**. Every other screen uses the hue-coded **layers / book / terminal / globe** icons. Use the icons in the project list too.
- The project list filters with **dropdowns** (`Type · All`, `Status · All`). The library pages use **chips** (`All · 5`, `In presets · 3`). Pick one pattern. Chips with counts work well, especially a `Needs attention · 3` chip.
- Hide or disable zero-count chips ("Skills only · 0", "MCP only · 0" in [16](../../tmp/screenshots/16-presets-overview.png)).

### 1.7 Sidebar

- Section headers are misaligned. `PRESETS` is indented more (x≈50 vs 32), has a count, and is a selectable nav item. `LIBRARY` and `PROJECTS` are plain headers, and the two `+` buttons don't line up. Make all three sections share one structure.
- **Hover trash icons in navigation are risky.** In [19](../../tmp/screenshots/19-dialog-delete-preset.png), the user is viewing *Core Workflow* but deletes *Backend Tools* from the sidebar. Move delete into a context menu (right-click / `…`), keep "Remove from recents" non-destructive, and use clearly different wording from "delete".
- Consider status dots on project rows when a project has issues.

### 1.8 Toggle states

The off-state switches are a **dark, high-contrast pill** ([04](../../tmp/screenshots/04-project-workspace.png), [18](../../tmp/screenshots/18-preset-detail.png)). They draw more attention than the on-state. Use a light neutral track for off. Fix the grey box behind the focused toggle in 20, which looks like a rendering glitch rather than a focus ring.

---

## 2. Screen-specific findings

### Empty workspace (01, 02)
- One sentence and nothing to click. Replace it with a real empty state: an **Open project…** button, the recent projects, and a short summary of the library (5 skills · 3 MCP servers · 2 presets).
- The theme menu (02) is fine.

### Project workspace (04, 08, 20)
- **Duplicate error messages:** raw `missing MCP server 'retired-analytics'` under the header, plus "1 missing MCP servers [Disable missing servers]" inside the card. Merge them into one alert banner with actions.
- **Agents bar:** three unlabeled icons, with no section title and no clear state. Add an "Agents" label, show the name next to or under each icon (or at least a tooltip), and make on/off obvious (check badge or dimmed grayscale, as the design doc specifies). Put Agents and Git in clearly separate groups.
- **Refresh** is missing from the header, although 02_DESIGN.md says it lives there.
- **Inherited vs explicit selection:** a member of an enabled preset shows the same switch as a directly selected item. Add a caption like "via Core Workflow" or an "inherited" switch style. The detail page already makes this distinction ("Selected directly and via presets").
- The row border and indent change on warning rows (content shifts by about 20px). Rows also lack a hover state or chevron to show they open details.
- The missing item `retired-analytics` has no description. Show "Not found in MCP Library".

### Project item detail (05, 06)
- Header in 06: Repair, Inspect server, Edit server and the toggle squeeze the description onto two lines. Keep the toggle and one primary action, and move the rest into an overflow menu or a secondary toolbar row.
- 05 lists the presets twice ("Enabled presets" in PROJECT and "Presets" in METADATA).
- **Availability** (06): give a fix hint, e.g. "Set `LOCAL_SEARCH_TOKEN` in your environment, then Recheck". In the Environment row, show whether each variable is set or unset. Align the "Availability" label to the top of its content.

### MCP Inspector (07)
- When inspection fails, the page is one red line and a large empty area. Add a proper error state with the cause, a suggested fix, and **Edit server** and **Re-inspect** buttons. Show the Overview, Tools, Resources and Prompts tab skeleton so users know what a successful inspection shows.

### Skill / MCP libraries (09, 11)
- **Grid bug:** the last card in an odd-count row is wider than the cards above it (`sql-tuning`, `pg-readonly` end at x≈1181 vs 1151).
- The `GITHUB` badge takes the title row and cuts descriptions to about 30 characters. Move the source into the card footer.
- Add **"Used in N projects"** to the cards. Show availability status on MCP cards after Check all; the design doc says the badges exist, but none appear in 11.
- MCP Library header: the two "Add" buttons force the subtitle onto two lines. Replace them with a single **Add server ▾** split button (HTTP / stdio).
- Skill Library: the Preset dropdown and the scope chips overlap in meaning. Consider making presets chips too. Add **Open in Skills Manager**.

### MCP editor (12, 13, 14)
- The name and description are editable inline (13 shows "local-search-edited") but nothing shows that they are editable. Add input styling on hover or focus, or a pencil icon.
- The two transports use different layouts: label-left for HTTP Endpoint and Bearer, label-top for stdio Command. Choose one.
- The "Bearer Token" label with an "Environment variable name" placeholder is misleading. Rename it **"Bearer token variable"** and show a `$` prefix like the stdio command field.
- Footer: `Inspect` and `Check` are hard to tell apart and both are orange outlines. Merge them into **Test connection**, which runs the probe and shows the inspection results inline. Show a dirty indicator ("Unsaved changes") and disable Save while the form is clean. Move the secrets warning to the field hints so it doesn't compete with the buttons.
- Show which presets and projects use this server, so users see the impact before saving.

### Presets (16, 17, 18)
- Preset detail lists **every** skill and server with a switch. That won't scale. Add search and an "Included only" filter, and consider "Add member…" instead of the full list.
- Rename "Enabled" to "Included" (see 1.3).
- The hover highlight on `api-design` (18) covers only part of the row. Highlight the full row.
- There is no visible way to edit the name or description, the same issue as in the MCP editor.

---

## 3. Prioritized roadmap

| Priority | Item | Screens |
|---|---|---|
| **P0** | Unified dialog component: button order, destructive variant, human messages + collapsible details | 03, 08, 13, 15, 19, 20 |
| **P0** | Status taxonomy + issues banner + diagnosis/plan on detail pages | 04, 05, 06, 20 |
| **P0** | Move sidebar delete into a context menu | 03, 19 |
| **P0** | Bugs: pluralization, `Repair(Modified)` spacing, last-card width, Save button misalignment, toggle focus box | 04, 08, 09, 11, 13, 20 |
| **P1** | Terminology: project "Library" → Resources; preset "Enabled" → Included | 01, 04, 18 |
| **P1** | Path display: relative, `~`, truncation, copy/reveal | 03, 04, 05, 20 |
| **P1** | Agents bar labels/state; add Refresh to header | 04 |
| **P1** | Inherited-vs-explicit selection indicator | 04 |
| **P1** | Consistent breadcrumbs, type icons, filter pattern | all |
| **P2** | Empty states (workspace, inspector error) | 01, 07 |
| **P2** | Library cards: usage counts, availability badges, Add server split button | 09, 11 |
| **P2** | Editor: inline-edit affordance, unified layout, Test connection, dirty state | 12, 14 |
| **P2** | Preset member editor scalability | 18 |
| **P2** | Lighter off-state toggles; separate warning hue from accent | global |

> [!IMPORTANT]
> Per AGENTS.md, any changes that land must be reflected in `docs/01_PRD.md` and `docs/02_DESIGN.md`. Several items above (warning icon vs Repair buttons, Refresh placement, MCP card badges, agent icon state) already look out of sync with the design doc.
