//! Binary entrypoint for `agent-companion`.

fn main() -> anyhow::Result<()> {
    agent_companion::cli::run()
}
