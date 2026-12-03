//! `clap` CLI definitions and subcommand dispatch.

pub mod render;

use std::env;
use std::path::PathBuf;

use anyhow::anyhow;
use clap::{Parser, Subcommand};

use crate::config::{Manifest, resolve_project_root};
use crate::engine::{CommitOutcome, MutationIntent, evaluate_project, plan_mutation, run_mutation};
use crate::ledger::StateLedger;
use crate::skills_manager::load_catalog;
use crate::tui;

/// Project-level skills manager companion CLI and TUI.
#[derive(Debug, Parser)]
#[command(name = "skills-companion", version, about)]
pub struct Cli {
    /// Target project directory (defaults to nearest manifest, Git root, or cwd).
    #[arg(long, global = true, value_name = "PATH")]
    pub project: Option<PathBuf>,

    /// Override path to the `skills-manager-cli` executable.
    #[arg(
        long = "skills-manager-cli",
        global = true,
        env = "SKILLS_MANAGER_CLI",
        value_name = "PATH"
    )]
    pub skills_manager_cli: Option<PathBuf>,

    /// Confirm Class B destructive/overwriting guards (never bypasses Class A hard blockers).
    #[arg(long, global = true)]
    pub force: bool,

    #[command(subcommand)]
    pub command: Option<Command>,
}

#[derive(Debug, Subcommand)]
pub enum Command {
    /// Show project root, active/disabled agents, enabled presets/skills, and Git awareness.
    Status,

    /// List library skills with project and global deployment status.
    List {
        /// Show only effectively enabled project skills.
        #[arg(long)]
        enabled: bool,
        /// Show only skills with global deployments.
        #[arg(long)]
        global: bool,
        /// Show only drifted or repair-needed skills.
        #[arg(long)]
        drifted: bool,
        /// Filter by preset name.
        #[arg(long, value_name = "NAME")]
        preset: Option<String>,
        /// Filter by tag.
        #[arg(long, value_name = "TAG")]
        tag: Option<String>,
    },

    /// Enable skill(s) in `.skills-companion.toml` and materialize canonical copies & symlinks.
    Enable {
        #[arg(required = true)]
        skills: Vec<String>,
    },

    /// Disable skill(s) in `.skills-companion.toml` and remove managed copies & symlinks.
    Disable {
        #[arg(required = true)]
        skills: Vec<String>,
    },

    /// Materialize missing enabled skills, repair links, and clean stale deployments.
    Sync {
        /// Also refresh skill content from the central library.
        #[arg(long)]
        update: bool,
        /// Preview the sync plan and blockers without writing project files.
        #[arg(long)]
        dry_run: bool,
    },

    /// Inspect or toggle Skills Manager presets for this project.
    Preset {
        #[command(subcommand)]
        action: PresetCommand,
    },

    /// Inspect or toggle non-canonical agent symlink targets for this project.
    Agents {
        #[command(subcommand)]
        action: AgentsCommand,
    },

    /// Populate/update (or `--remove`) the managed `.gitignore` block.
    Gitignore {
        /// Strip the managed `.gitignore` block and set `gitignore = false`.
        #[arg(long)]
        remove: bool,
    },

    /// Create a minimal `.skills-companion.toml` in the resolved project root.
    Init,
}

#[derive(Debug, Subcommand)]
pub enum PresetCommand {
    /// List Skills Manager presets with project active/overridden counts.
    List,
    /// Enable preset(s) in `.skills-companion.toml` and deploy non-overridden members.
    Enable {
        #[arg(required = true)]
        presets: Vec<String>,
    },
    /// Disable preset(s) in `.skills-companion.toml` and clean dropped members when safe.
    Disable {
        #[arg(required = true)]
        presets: Vec<String>,
    },
}

#[derive(Debug, Subcommand)]
pub enum AgentsCommand {
    /// List eligible non-canonical agents, target directories, and shared-dir notes.
    List,
    /// Exclude non-canonical agent(s) in `[agents] disabled`.
    Disable {
        #[arg(required = true)]
        agents: Vec<String>,
    },
    /// Re-enable symlinking for previously excluded non-canonical agent(s).
    Enable {
        #[arg(required = true)]
        agents: Vec<String>,
    },
    /// Clear `[agents] disabled` and restore symlinks for all eligible agents.
    Reset,
}

/// Parses CLI arguments and executes either the requested subcommand or the interactive TUI.
pub fn run() -> anyhow::Result<()> {
    let cli = Cli::parse();
    let cwd = env::current_dir()?;
    let project_root = resolve_project_root(cli.project.as_deref(), &cwd)?;
    let catalog = load_catalog(cli.skills_manager_cli.as_deref())?;

    let Some(command) = cli.command else {
        return tui::run(&project_root, catalog);
    };

    match command {
        Command::Status => {
            let manifest = Manifest::load(&project_root)?;
            let ledger = StateLedger::load(&project_root)?;
            let state = evaluate_project(&project_root, &catalog, &manifest, &ledger)?;
            print!("{}", render::format_status(&state, &manifest));
            Ok(())
        }
        Command::List {
            enabled,
            global,
            drifted,
            preset,
            tag,
        } => {
            let manifest = Manifest::load(&project_root)?;
            let ledger = StateLedger::load(&project_root)?;
            let state = evaluate_project(&project_root, &catalog, &manifest, &ledger)?;
            print!(
                "{}",
                render::format_skill_list(
                    &state,
                    enabled,
                    global,
                    drifted,
                    preset.as_deref(),
                    tag.as_deref(),
                )
            );
            Ok(())
        }
        Command::Preset {
            action: PresetCommand::List,
        } => {
            let manifest = Manifest::load(&project_root)?;
            let ledger = StateLedger::load(&project_root)?;
            let state = evaluate_project(&project_root, &catalog, &manifest, &ledger)?;
            print!(
                "{}",
                render::format_preset_list(&state, &catalog, &manifest)
            );
            Ok(())
        }
        Command::Agents {
            action: AgentsCommand::List,
        } => {
            let manifest = Manifest::load(&project_root)?;
            let ledger = StateLedger::load(&project_root)?;
            let state = evaluate_project(&project_root, &catalog, &manifest, &ledger)?;
            print!("{}", render::format_agents_list(&state));
            Ok(())
        }
        Command::Init => exec_and_print(&project_root, &catalog, MutationIntent::Init, cli.force, false),
        Command::Enable { skills } => {
            exec_and_print(&project_root, &catalog, MutationIntent::EnableSkills(skills), cli.force, false)
        }
        Command::Disable { skills } => {
            exec_and_print(&project_root, &catalog, MutationIntent::DisableSkills(skills), cli.force, false)
        }
        Command::Sync {
            update,
            dry_run: true,
        } => {
            let plan = plan_mutation(&project_root, &catalog, &MutationIntent::Sync { update })?;
            print!("{}", render::format_sync_preview(&plan));

            if !plan.hard_blockers.is_empty() {
                return Err(anyhow!(
                    "{}",
                    render::format_hard_blockers(&plan.hard_blockers)
                ));
            }
            if !cli.force && !plan.confirmable_blockers.is_empty() {
                return Err(anyhow!("Applying this plan requires --force."));
            }
            Ok(())
        }
        Command::Sync {
            update,
            dry_run: false,
        } => exec_and_print(
            &project_root,
            &catalog,
            MutationIntent::Sync { update },
            cli.force,
            false,
        ),
        Command::Preset {
            action: PresetCommand::Enable { presets },
        } => exec_and_print(
            &project_root,
            &catalog,
            MutationIntent::EnablePresets(presets),
            cli.force,
            false,
        ),
        Command::Preset {
            action: PresetCommand::Disable { presets },
        } => exec_and_print(
            &project_root,
            &catalog,
            MutationIntent::DisablePresets(presets),
            cli.force,
            false,
        ),
        Command::Agents {
            action: AgentsCommand::Disable { agents },
        } => exec_and_print(
            &project_root,
            &catalog,
            MutationIntent::DisableAgents(agents),
            cli.force,
            true,
        ),
        Command::Agents {
            action: AgentsCommand::Enable { agents },
        } => exec_and_print(
            &project_root,
            &catalog,
            MutationIntent::EnableAgents(agents),
            cli.force,
            true,
        ),
        Command::Agents {
            action: AgentsCommand::Reset,
        } => exec_and_print(
            &project_root,
            &catalog,
            MutationIntent::ResetAgents,
            cli.force,
            true,
        ),
        Command::Gitignore { remove } => exec_and_print(
            &project_root,
            &catalog,
            MutationIntent::UpdateGitignore { remove },
            cli.force,
            false,
        ),
    }
}

fn exec_and_print(
    project_root: &std::path::Path,
    catalog: &crate::skills_manager::Catalog,
    intent: MutationIntent,
    force: bool,
    include_agent_notes: bool,
) -> anyhow::Result<()> {
    let outcome = run_mutation(project_root, catalog, &intent, force)?;
    let state_after = if include_agent_notes && matches!(outcome, CommitOutcome::Applied(_)) {
        let manifest = Manifest::load(project_root)?;
        let ledger = StateLedger::load(project_root)?;
        Some(evaluate_project(project_root, catalog, &manifest, &ledger)?)
    } else {
        None
    };

    match render::render_outcome(&outcome, state_after.as_ref()) {
        Ok(text) => {
            print!("{text}");
            Ok(())
        }
        Err(err_text) => Err(anyhow!("{err_text}")),
    }
}
