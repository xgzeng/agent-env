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
repository keeps its position. Hover over a project and click the trash icon,
or focus the row and press Delete, to remove it from Projects. Its repository
and files stay on disk. The desktop package uses the same
Skills Manager installation, project manifest, MCP registry, and transaction
engine as the terminal application.

Search the Library by name or ID and filter by type or status. Item names use different hues for each type. Enabled names are bold with a tinted background. Rows show available descriptions and flag items that need attention with a warning icon. Hover over the icon to see the status. Expand a preset to change individual members. Expand Others to see skills and MCP servers that belong to no preset. The Enabled switch at the right of each editable row applies the selection immediately.
Open an item name to inspect its selection and deployment details. Click an agent icon to include or exclude that agent. Disabled icons appear in grayscale. Hover over an icon to see the agent name. Known agents show bundled vendor marks, and custom or unrecognized agents show their initial. Git tracking reports the status of managed paths. Refresh reloads the Library and project from disk.

Agent marks come from the light PNG variants in Lobe Icons
`@lobehub/icons-static-png` 1.97.0 and are resized for the desktop controls.
[Icon source](https://github.com/lobehub/lobe-icons) · [MIT license](assets/agents/LICENSE)

The app asks for confirmation before removing or overwriting local edits. If an action stops partway, the app lists completed and pending operations. Closing the main window quits the app. Native macOS MCP deployment supports Codex and Claude Code.

Use `cargo test --workspace --locked` for Rust checks and `nsh test` from
this directory for the Native Shell window smoke test (CLI 0.8.1).


Run the disposable GUI/TUI parity walkthrough on macOS with Python 3.11 or newer:

```sh
python3 apps/desktop/tests/parity.py --release
```

Run this command from the repository root with Native Shell 0.8.1 on PATH, or set `NSH_BIN` to its executable. The walkthrough provisions its own catalog, registry, home and two repositories. It drives Native Shell controls and the terminal binary and compares the results after each action.
