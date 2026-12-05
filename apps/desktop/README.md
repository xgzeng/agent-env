# agent-env desktop

On macOS, run `mise run app` from the repository root to build and launch the
desktop app. To build and open a Finder-launchable bundle, run:

```sh
sh apps/desktop/package-macos.sh
open apps/desktop/.nsh/out/agent-env.app
```

The script builds the locked Cargo release binary for this Mac and applies an
ad hoc signature for local testing. Pass a different output directory to build
another copy alongside an existing bundle. For development, run
`cargo run -p agent-env-desktop --locked`. Choose a repository with the + button
beside Projects. Newly opened repositories appear first. Selecting a listed
repository keeps its position. The desktop package uses the same
Skills Manager installation, project manifest, MCP registry, and transaction
engine as the terminal application.

Search the Library by name or ID and filter by type or status. Expand a preset to change individual members. Toggling Use applies the selection immediately. Status shows the resulting deployment state.
Open an item name to inspect its selection and deployment details. Click a named agent toggle to include or exclude that agent. Known agents show bundled vendor marks, and custom or unrecognized agents show their initial. Git tracking reports the status of managed paths. Refresh reloads the Library and project from disk.

Agent marks come from the light PNG variants in Lobe Icons
`@lobehub/icons-static-png` 1.97.0 and are resized for the desktop controls.
[Icon source](https://github.com/lobehub/lobe-icons) · [MIT license](assets/agents/LICENSE)

Sync beside an eligible row reconciles that skill or MCP server. Sync on a preset covers its members. The app asks for confirmation before overwriting local edits. If an action stops partway, the app lists completed and pending operations. Closing the main window quits the app. Native macOS MCP deployment supports Codex and Claude Code.

Use `cargo test --workspace --locked` for Rust checks and `nsh test` from
this directory for the Native Shell window smoke test (CLI 0.8.1).


Run the disposable GUI/TUI parity walkthrough on macOS with Python 3.11 or newer:

```sh
python3 apps/desktop/tests/parity.py --release
```

Run this command from the repository root with Native Shell 0.8.1 on PATH, or set `NSH_BIN` to its executable. The walkthrough provisions its own catalog, registry, home and two repositories. It drives Native Shell controls and the terminal binary and compares the results after each action.
