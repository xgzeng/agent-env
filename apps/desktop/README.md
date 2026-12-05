# agent-env desktop prototype

Run `cargo run -p agent-env-desktop` on macOS. Choose a repository with
the + button beside Recent Projects. The desktop package uses the same
Skills Manager installation, project manifest, MCP registry, and transaction
engine as the terminal application.

Choose skills, servers, presets, or project settings to stage a draft.
Sync queues reconciliation and Save commits the draft. The prototype reports
operations requiring additional confirmation and leaves those decisions to
the TUI. Native macOS MCP deployment still requires client verification.

Use `cargo test --workspace --locked` for Rust checks and `nsh test` from
this directory for the Native Shell window smoke test (CLI 0.8.1).
