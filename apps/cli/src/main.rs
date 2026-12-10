//! Binary entrypoint for `agent-env`.

fn main() -> anyhow::Result<()> {
    agent_env_cli::cli::run()
}
