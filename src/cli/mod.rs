//! `clap` CLI definitions and subcommand dispatch.

pub mod render;

use std::env;
use std::path::PathBuf;

use anyhow::anyhow;
use clap::{Parser, Subcommand};

use crate::config::{Manifest, resolve_project_root};
use crate::engine::{CommitOutcome, MutationIntent, evaluate_project, plan_mutation, run_mutation};
use crate::ledger::StateLedger;
use crate::mcp::{
    commands as mcp_commands, exec::Approval, paths::Target, plan as mcp_plan, registry,
};
use crate::skills_manager::{load_agents_catalog, load_catalog};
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

    /// Reconcile selected skills and MCP servers.
    Sync {
        /// Also refresh skill content from the central library.
        #[arg(long)]
        update: bool,
        /// Preview the sync plan and blockers without writing project files.
        #[arg(long)]
        dry_run: bool,
        /// Reconcile skills without reading the MCP registry or deployment state.
        #[arg(long)]
        skills_only: bool,
    },

    /// Inspect, select, and apply project MCP servers and presets.
    Mcp {
        #[command(subcommand)]
        action: McpCommand,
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

/// Project MCP subcommands.
#[derive(Debug, Subcommand)]
pub enum McpCommand {
    /// List registry entries and their project status.
    List,
    /// Stage a direct server selection.
    Enable { id: String },
    /// Stage a server disable override.
    Disable { id: String },
    /// Stage an MCP preset selection.
    Preset {
        #[command(subcommand)]
        action: McpPresetCommand,
    },
    /// Reconcile MCP entries without reading the skill ledger.
    Sync {
        /// Preview paths, actions and blockers without applying the plan.
        #[arg(long)]
        dry_run: bool,
    },
    /// Clear a conflicted ownership record while preserving its native entry.
    Relinquish { agent: String, id: String },
}

/// Project MCP preset selection commands.
#[derive(Debug, Subcommand)]
pub enum McpPresetCommand {
    /// Stage a preset selection.
    Enable { id: String },
    /// Remove the staged preset selection.
    Disable { id: String },
}

/// Parses CLI arguments and executes either the requested subcommand or the interactive TUI.
pub fn run() -> anyhow::Result<()> {
    let cli = Cli::parse();
    let cwd = env::current_dir()?;
    let project_root = resolve_project_root(cli.project.as_deref(), &cwd)?;
    let catalog = if matches!(&cli.command, Some(Command::Mcp { .. })) {
        load_agents_catalog(cli.skills_manager_cli.as_deref())?
    } else {
        load_catalog(cli.skills_manager_cli.as_deref())?
    };

    let Some(command) = cli.command else {
        return tui::run_with_catalog_path(&project_root, catalog, cli.skills_manager_cli);
    };

    match command {
        Command::Status => {
            let manifest = Manifest::load(&project_root)?;
            let ledger = StateLedger::load(&project_root)?;
            let state = evaluate_project(&project_root, &catalog, &manifest, &ledger)?;
            print!("{}", render::format_status(&state, &manifest));
            print!(
                "{}",
                render_mcp_status(&project_root, &manifest, &catalog, false)?
            );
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
            let combined = !enabled && !global && !drifted && preset.is_none() && tag.is_none();
            if combined {
                println!("Skills:");
            }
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
            if combined {
                println!("Skill presets:");
                print!(
                    "{}",
                    render::format_preset_list(&state, &catalog, &manifest)
                );
                print!(
                    "{}",
                    render_mcp_status(&project_root, &manifest, &catalog, true)?
                );
            }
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
            skills_only,
        } => {
            let intent = sync_intent(update, skills_only)?;
            let plan = plan_mutation(&project_root, &catalog, &intent)?;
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
            skills_only,
        } => exec_and_print(
            &project_root,
            &catalog,
            sync_intent(update, skills_only)?,
            cli.force,
            false,
        ),
        Command::Mcp { action } => run_mcp(&project_root, &catalog, action, cli.force),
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

fn sync_intent(update: bool, skills_only: bool) -> Result<MutationIntent, crate::error::AppError> {
    let skills = MutationIntent::Sync { update };
    if skills_only {
        Ok(skills)
    } else {
        Ok(MutationIntent::Combined {
            skills: Box::new(skills),
            registry_path: mcp_commands::registry_path()?,
        })
    }
}

fn render_mcp_status(
    root: &std::path::Path,
    manifest: &Manifest,
    catalog: &crate::skills_manager::Catalog,
    listing: bool,
) -> anyhow::Result<String> {
    let path = mcp_commands::registry_path()?;
    let mut text = String::new();
    if listing && let Ok(Some(registry)) = registry::load(&path) {
        text.push_str(&mcp_commands::registry_listing(&registry, manifest));
    }
    let planned = mcp_plan::plan(
        root,
        &path,
        manifest,
        catalog,
        &mcp_commands::protected_paths(catalog),
    );
    text.push_str(&render::format_mcp_status(&planned));
    text.push_str(&render::format_mcp_plan(&planned));
    Ok(text)
}

fn run_mcp(
    root: &std::path::Path,
    catalog: &crate::skills_manager::Catalog,
    action: McpCommand,
    force: bool,
) -> anyhow::Result<()> {
    use mcp_commands::SelectionChange;

    let path = mcp_commands::registry_path()?;
    let protected = mcp_commands::protected_paths(catalog);
    let approval = if force {
        Approval::Confirmed
    } else {
        Approval::None
    };
    let change = match action {
        McpCommand::List => {
            let manifest = Manifest::load(root)?;
            print!("{}", render_mcp_status(root, &manifest, catalog, true)?);
            for target in Target::ALL {
                let status = if target.has_verified_mappings() {
                    "verified mappings"
                } else {
                    "verification pending"
                };
                println!(
                    "MCP target {} ({status}) at {}",
                    target.agent_key(),
                    target.relative_path()
                );
            }
            return Ok(());
        }
        McpCommand::Sync { dry_run: true } => {
            let manifest = Manifest::load(root)?;
            let plan = mcp_plan::plan(root, &path, &manifest, catalog, &protected);
            let preview = render::format_mcp_plan(&plan);
            if preview.is_empty() {
                println!("MCP is already in sync.");
            } else {
                print!("{preview}");
            }
            return mcp_commands::validate(&plan, approval).map_err(Into::into);
        }
        McpCommand::Sync { dry_run: false } => {
            let outcome = mcp_commands::sync(root, &path, catalog, &protected, approval)?;
            for (target, action) in &outcome.completed {
                println!("{}", render::format_mcp_action(*target, action));
            }
            for file in &outcome.abandoned {
                println!("Unverified MCP staging file left at '{}'.", file.display());
            }
            for warning in &outcome.warnings {
                println!("Warning: {warning}");
            }
            if let Some(error) = outcome.failure {
                let pending = outcome
                    .pending
                    .iter()
                    .map(|(target, action)| render::format_mcp_action(*target, action))
                    .collect::<Vec<_>>()
                    .join("\n");
                return Err(anyhow!(
                    "{error}\nManifest saved: false\nPending actions:\n{pending}"
                ));
            }
            if outcome.completed.is_empty() {
                println!("MCP is already in sync.");
            }
            return Ok(());
        }
        McpCommand::Relinquish { agent, id } => {
            let target = Target::ALL
                .into_iter()
                .find(|target| target.agent_key() == agent)
                .ok_or_else(|| anyhow!("Unknown MCP target agent '{agent}'"))?;
            mcp_commands::relinquish(root, &protected, target, &id, approval)?;
            println!("Cleared MCP ownership for '{id}' on {agent}.");
            return Ok(());
        }
        McpCommand::Enable { id } => SelectionChange::EnableServer(id),
        McpCommand::Disable { id } => SelectionChange::DisableServer(id),
        McpCommand::Preset {
            action: McpPresetCommand::Enable { id },
        } => SelectionChange::EnablePreset(id),
        McpCommand::Preset {
            action: McpPresetCommand::Disable { id },
        } => SelectionChange::DisablePreset(id),
    };
    if mcp_commands::stage_selection(root, &path, &change, &protected)? {
        println!("MCP selection saved. Run sync to apply native config changes.");
    } else {
        println!("The MCP selection is already staged.");
    }
    Ok(())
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
            if include_agent_notes {
                println!("MCP targeting reconciles on the next sync that includes MCP.");
            }
            Ok(())
        }
        Err(err_text) => Err(anyhow!("{err_text}")),
    }
}
