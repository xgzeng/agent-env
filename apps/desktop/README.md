# agent-env desktop prototype

Run `cargo run -p agent-env-desktop` on macOS. Choose a repository with
the + button beside Recent Projects. The desktop package uses the same
Skills Manager installation, project manifest, MCP registry, and transaction
engine as the terminal application.

Search the Library by name or ID and filter by type or status. Expand a preset to change individual members. The Use column stages selections, and Status shows deployment state or Pending. Discard clears the project draft, including queued Sync.
Open an item name to inspect its selection and deployment details. An outdated or locally modified skill offers Queue skill update. Agent details show target directories and peers. Git tracking reports the status of managed paths. Refresh reloads inputs and retains pending changes.

Sync queues reconciliation and Save commits the draft. Save asks for confirmation when an operation would overwrite local edits. Switching projects, closing the window, or quitting with pending edits offers Save, Discard, and Cancel. If a save stops partway, the project lists completed and pending operations and retains the outstanding work for retry. Native macOS MCP deployment supports Codex and Claude Code.

Use `cargo test --workspace --locked` for Rust checks and `nsh test` from
this directory for the Native Shell window smoke test (CLI 0.8.1).


Run the disposable GUI/TUI parity walkthrough on macOS with Python 3.11 or newer:

```sh
python3 apps/desktop/tests/parity.py --release
```

Run this command from the repository root with Native Shell 0.8.1 on PATH, or set `NSH_BIN` to its executable. The walkthrough provisions its own catalog, registry, home and two repositories. It drives Native Shell controls and the terminal binary and compares the results after each Save.
