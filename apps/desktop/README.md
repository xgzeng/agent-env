# agent-env desktop

Run `mise run app` from the repository root to build and launch the app on
Linux or macOS. The desktop build requires Rust 1.97 or newer. On Arch Linux,
it also needs GTK 4.14 or newer, Clang, and pkgconf (`gtk4`, `clang`, and
`pkgconf`). Run it from a graphical session with Wayland or X11. For
development, run `cargo run -p agent-env-desktop --locked`.

On macOS, build and open a Finder-launchable bundle with these commands.

```sh
sh apps/desktop/package-macos.sh
open apps/desktop/.nsh/out/agent-env.app
```

The script builds the locked Cargo release binary for this Mac and applies an
ad hoc signature for local testing. Pass a different output directory to build
another copy alongside an existing bundle. Choose a repository with the + button
beside Projects. Newly opened repositories appear first. Selecting a listed
repository keeps its position. Hover over a project and choose **Remove from recents**,
or focus the row and press Delete. The current project stays open and its
files stay on disk. The desktop package uses the same
Skills Manager installation, project manifest, MCP registry, and transaction
engine as the terminal application.

When you select a folder from the picker or Projects list, the app checks
for `.agent-env.toml`. If it is missing, review the path and choose
**Initialize and open** to create the manifest with installed agents enabled.
**Cancel** keeps your current view and Projects list unchanged.

Search **Resources** by name and use the counted type and status filters. The warning banner covers the whole project. **Show only issues** filters the list. **Repair all** checks the project plan and batches eligible repairs. Use **Review…** to compare local edits and decide whether to overwrite them. Copy and Reveal use full paths even when the visible label is shortened. Item names use different hues for each type. Enabled names are bold with a tinted background. Rows show available descriptions and flag items that need attention with a warning icon. Hover over the icon to see the status. Expand a preset to change individual members. Skill and MCP presets with the same case-sensitive name share one row and switch. A partially enabled row turns both on when toggled. Expand Others to see skills and MCP servers that belong to no preset. The Enabled switch at the right of each editable row applies the selection immediately.
Open an item name to inspect its selection and deployment details. Click an agent icon to include or exclude that agent. Disabled icons appear in grayscale. Hover over an icon to see the agent name. Known agents show bundled vendor marks, and custom or unrecognized agents show their initial. Git tracking reports the status of managed paths. Refresh reloads the project and its resources from disk.

### Skill Library (Browse-Only)

The sidebar's **Library** section lists **Skills** above **MCP Servers**, showing the
installed skill count on the right. Click the sidebar toggle button (or press
`Ctrl+B` / `Cmd+B`) to hide or show the sidebar; its state is remembered across
launches. The sidebar footer opens the runtime **Theme and appearance** menu to
switch between `nsh-base`'s built-in **Default** theme and bundled `cssVars`
presets (**Graphite**, **Nord**), load any custom shadcn/NSH `theme.json` file,
and toggle **System**, **Light**, or **Dark** appearance; choices persist across
launches. Open **Skills** to search and filter your
central Skills Manager catalog by scope (`All`, `In presets`,
`Standalone`), preset, or tag. Click any skill card to inspect its metadata,
frontmatter, and rendered `SKILL.md` documentation.
The Skill Library is read-only. Under **Presets**, use **Included** to choose
which skills and MCP servers belong to a preset. In a project's **Resources**
list, **Enabled** controls deployment to that project.

### MCP Library

The sidebar's **Library** section holds the **MCP Servers** row, which shows
the server count on the right. Open it
to manage servers, or select an item under **Presets** to edit its name,
description, or membership. The plus icon beside **Presets**
creates an empty preset. The **Included** switches save membership immediately. Each card shows a count such as **2 of 5 included**. Preset
fields save when you leave the field or press Enter. Use **Save** to apply
server edits or **Cancel** to discard them. Open **Add server** and choose **Add stdio server** or **Add HTTP server** to create a server with the next available
default name. The transport stays fixed for that server. A terminal or globe
icon identifies it in the list. Replace the placeholder command or endpoint. Enter a stdio command and its
arguments together, quoting arguments with spaces. The Environment table
maps child process variables to source variable names. Fill the last blank
row in the Environment or Headers table and click its plus icon to add the
mapping to the server draft. Use **Test connection** to run the draft command or contact its endpoint. The editor reports capabilities inline and leaves the registry untouched. Enter a bearer token variable without the displayed dollar sign. Save is available only for changed drafts. The card menu retains **Check** and **Inspect** for saved servers.

Use **Search members** and **Included only** in a preset. Totals cover all members even when filtered. Missing entries can be removed. The Usage section reports matches among recent projects and flags skipped or unreadable manifests.

Open a server’s
three-dot menu in MCP Library to delete it. If presets use that server, follow each
**Edit preset** link and turn off **Included** for the server before deleting it.
To delete a preset, right-click its sidebar row or open its three-dot menu
and choose **Delete**. Check the name and any draft warning before confirming.

These edits apply to the per-user registry. Opening MCP Library or a preset
clears the current project view. Select a recent project to reopen it with
the latest definitions. A deleted item may still have deployments in a
project. Use the missing-selection actions in that project's Resources list to
reconcile them.

Agent marks come from the light PNG variants in Lobe Icons
`@lobehub/icons-static-png` 1.97.0 and are resized for the desktop controls.
[Icon source](https://github.com/lobehub/lobe-icons) · [MIT license](assets/agents/LICENSE)

The app asks for confirmation before removing or overwriting local edits. If an action stops partway, the app lists completed and pending operations. Closing the main window quits the app. Native macOS MCP verification covers Codex and Claude Code. See the [compatibility matrix](../../docs/02_DESIGN.md#94-target-verification-and-open-design-work) for Antigravity CLI limitations.

Use `cargo test --workspace --locked` for Rust checks and `nsh test` from
this directory for the Native Shell window smoke test (CLI 0.9.0).


Run the disposable GUI/TUI parity walkthrough on macOS with Python 3.11 or newer:

```sh
python3 apps/desktop/tests/parity.py --release
```

Run this command from the repository root with Native Shell 0.9.0 on PATH, or set `NSH_BIN` to its executable. The walkthrough provisions disposable projects and checks that project operations preserve the registry, then creates a new registry through the desktop and reads it with the CLI.

The macOS 27.2.1 arm64 release bundle and GUI/TUI parity walkthrough passed with the repository’s Native Shell 0.9.0 toolchain. Native deletion and geometry tests exercised keyboard focus, cancellation, odd card counts and switches in light and dark appearances. The desktop suite also covers short windows. Native Linux GTK behavior still needs verification on a Linux host.

Run these checks separately from the repository root. The scripts generate temporary test entries in the desktop app directory.

```sh
(cd apps/desktop && nsh test)
python3 -B apps/desktop/tests/geometry.py --native
python3 -B apps/desktop/tests/deletion.py --native
python3 -B apps/desktop/tests/paths.py
python3 -B apps/desktop/tests/members.py
python3 -B apps/desktop/tests/connection.py
python3 -B apps/desktop/tests/capture.py --check
python3 -B apps/desktop/tests/capture.py
```

The last command requires a graphical session. It writes 20 numbered PNGs per Graphite appearance and window size (960 and 1440 points wide) under `tmp/screenshots-after/`. Open `tmp/screenshots-after/index.html` to compare each capture with its numbered original in `tmp/screenshots/`. Use `--quick` for one compact light pass. The `--check` option runs the navigation assertions headlessly with macOS and Linux platform settings.

### MCP Library interaction motion

The MCP Library uses the workspace's existing hover, focus, and press styles.
Navigating to an editor or changing transport replaces the pane or field group
in place. Server row menus use the standard menu popup. Confirmation uses the
existing modal overlay. Preset membership
uses the project resource switch track and thumb transitions. Paired project
presets reuse the same switch and disclosure motion. The controls
follow the runtime's reduced-motion settings.
