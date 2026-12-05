//! Binary entrypoint for `agent-env`.

fn main() -> anyhow::Result<()> {
    agent_env::cli::run()
}
