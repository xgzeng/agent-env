//! Binary entrypoint for `skills-companion`.

fn main() -> anyhow::Result<()> {
    skills_companion::cli::run()
}
