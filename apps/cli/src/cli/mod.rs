//! `clap` CLI definitions and subcommand dispatch.

pub mod render;

use std::collections::HashMap;
use std::env;
use std::path::{Path, PathBuf};

use anyhow::anyhow;
use clap::{Parser, Subcommand};

use crate::tui;
use agent_env::config::{Manifest, resolve_project_root};
use agent_env::engine::plan::SelectionAction;
use agent_env::engine::{
    CommitOutcome, MutationIntent, ProjectState, commit_mutation, evaluate_project, plan_mutation,
    run_mutation,
};
use agent_env::ledger::StateLedger;
use agent_env::mcp::{
    commands::{self as mcp_commands, RegistryListing},
    exec::Approval,
    plan as mcp_plan,
    registry::{self, Registry},
};
use agent_env::skills_manager::{Catalog, load_catalog};

/// Manage project-level coding agent skills and MCP servers.
#[derive(Debug, Parser)]
#[command(name = "agent-env", version, about)]
pub struct Cli {
    /// Target project directory (defaults to the current working directory).
    #[arg(short = 'p', long, global = true, value_name = "PATH")]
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
    /// Show the project, agent targets, skill and MCP status, and Git information.
    Status,

    /// List skills, MCP servers, and presets with deployment status.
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

    /// Enable matching skills and stage matching MCP servers.
    Enable {
        #[arg(required = true, value_name = "NAME_OR_ID")]
        items: Vec<String>,
    },

    /// Disable matching skills and stage matching MCP server exclusions.
    Disable {
        #[arg(required = true, value_name = "NAME_OR_ID")]
        items: Vec<String>,
    },

    /// Reconcile selected skills and MCP servers.
    Sync {
        /// Also refresh skill content from the central library.
        #[arg(long)]
        update: bool,
        /// Preview the sync plan and blockers without writing project files.
        #[arg(long)]
        dry_run: bool,
    },

    /// Clear a conflicted MCP ownership record while preserving its native entry.
    Relinquish { agent: String, id: String },

    /// Probe MCP servers with a live initialize handshake and tool discovery.
    Check {
        /// Registry server ID(s) to check (defaults to the project's enabled MCP servers).
        #[arg(value_name = "ID", conflicts_with = "all")]
        servers: Vec<String>,
        /// Check every MCP server defined in the per-user registry.
        #[arg(long)]
        all: bool,
        /// Per-server timeout in seconds.
        #[arg(long, default_value_t = 10, value_name = "SECONDS")]
        timeout: u64,
    },

    /// Inspect or toggle presets for this project.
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

    /// Create a minimal `.agent-env.toml` in the resolved project root.
    Init,
}

#[derive(Debug, Subcommand)]
pub enum PresetCommand {
    /// List presets with project selection and member counts.
    List,
    /// Enable presets and deploy skill members or stage MCP members for sync.
    Enable {
        #[arg(required = true)]
        presets: Vec<String>,
    },
    /// Disable presets and clean dropped skills or stage MCP changes for sync.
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
    /// Clear `[agents]` exclusions and restore symlinks for all eligible agents.
    Reset,
}

impl Command {
    fn mcp_only(&self) -> bool {
        matches!(self, Self::Relinquish { .. })
    }
}

struct CliContext<'a> {
    root: &'a Path,
    catalog: &'a Catalog,
    force: bool,
}

impl<'a> CliContext<'a> {
    fn mcp_approval(&self) -> Approval {
        if self.force {
            Approval::Confirmed
        } else {
            Approval::None
        }
    }

    fn evaluate_with_registry(
        &self,
        manifest: &Manifest,
        loaded_registry: Option<&Registry>,
    ) -> anyhow::Result<ProjectState> {
        let ledger = StateLedger::load(self.root)?;
        evaluate_project(self.root, self.catalog, loaded_registry, manifest, &ledger)
    }
}

/// Parses CLI arguments and executes either the requested subcommand or the interactive TUI.
pub fn run() -> anyhow::Result<()> {
    let cli = Cli::parse();
    let cwd = env::current_dir()?;
    if let Some(Command::Check {
        servers,
        all,
        timeout,
    }) = cli.command
    {
        let timeout = std::time::Duration::from_secs(timeout.max(1));
        return check_mcp(cli.project.as_deref(), &cwd, &servers, all, timeout);
    }
    let project_root = resolve_project_root(cli.project.as_deref(), &cwd)?;
    let catalog = if cli.command.as_ref().is_some_and(Command::mcp_only) {
        Catalog::detect_agents_only()
    } else {
        load_catalog(cli.skills_manager_cli.as_deref())?
    };

    let Some(command) = cli.command else {
        return tui::run_with_catalog_path(&project_root, catalog, cli.skills_manager_cli);
    };

    let ctx = CliContext {
        root: &project_root,
        catalog: &catalog,
        force: cli.force,
    };
    dispatch(&ctx, command)
}

fn dispatch(ctx: &CliContext<'_>, command: Command) -> anyhow::Result<()> {
    match command {
        Command::Status => cmd_status(ctx),
        Command::List {
            enabled,
            global,
            drifted,
            preset,
            tag,
        } => cmd_list(
            ctx,
            render::SkillListFilter {
                enabled_only: enabled,
                global_only: global,
                drifted_only: drifted,
                preset: preset.as_deref(),
                tag: tag.as_deref(),
            },
        ),
        Command::Preset { action } => match action {
            PresetCommand::List => list_presets(ctx),
            PresetCommand::Enable { presets } => {
                select_and_print(ctx, SelectionAction::EnablePreset, presets)
            }
            PresetCommand::Disable { presets } => {
                select_and_print(ctx, SelectionAction::DisablePreset, presets)
            }
        },
        Command::Agents {
            action: AgentsCommand::List,
        } => {
            let manifest = Manifest::load(ctx.root)?;
            let reg_path = mcp_commands::registry_path()?;
            let loaded = registry::load(&reg_path).ok().flatten();
            let state = ctx.evaluate_with_registry(&manifest, loaded.as_ref())?;
            print!("{}", render::format_agents_list(&state));
            Ok(())
        }
        Command::Agents { action } => {
            let intent = match action {
                AgentsCommand::Disable { agents } => MutationIntent::DisableAgents(agents),
                AgentsCommand::Enable { agents } => MutationIntent::EnableAgents(agents),
                AgentsCommand::Reset => MutationIntent::ResetAgents,
                AgentsCommand::List => unreachable!(),
            };
            exec_and_print(ctx, intent, true)
        }
        Command::Init => exec_and_print(ctx, MutationIntent::Init, false),
        Command::Enable { items } => select_and_print(ctx, SelectionAction::Enable, items),
        Command::Disable { items } => select_and_print(ctx, SelectionAction::Disable, items),
        Command::Sync {
            update,
            dry_run: true,
        } => cmd_sync_dry_run(ctx, update),
        Command::Sync {
            update,
            dry_run: false,
        } => exec_and_print(ctx, sync_intent(update)?, false),
        Command::Relinquish { agent, id } => relinquish_mcp(ctx, &agent, &id),
        Command::Gitignore { remove } => {
            exec_and_print(ctx, MutationIntent::UpdateGitignore { remove }, false)
        }
        Command::Check { .. } => unreachable!("handled before loading Skills Manager catalog"),
    }
}

fn cmd_status(ctx: &CliContext<'_>) -> anyhow::Result<()> {
    let manifest = Manifest::load(ctx.root)?;
    let reg_path = mcp_commands::registry_path()?;
    let loaded = registry::load(&reg_path).ok().flatten();
    let state = ctx.evaluate_with_registry(&manifest, loaded.as_ref())?;
    print!(
        "{}",
        render::format_status(&state, loaded.as_ref(), &manifest)
    );
    print!(
        "{}",
        render_mcp_status(ctx, &manifest, &reg_path, loaded.as_ref(), false)
    );
    Ok(())
}

fn cmd_list(ctx: &CliContext<'_>, filter: render::SkillListFilter<'_>) -> anyhow::Result<()> {
    let manifest = Manifest::load(ctx.root)?;
    let reg_path = mcp_commands::registry_path()?;
    let loaded = registry::load(&reg_path).ok().flatten();
    let state = ctx.evaluate_with_registry(&manifest, loaded.as_ref())?;
    let filtered = filter.is_active();
    if !filtered {
        println!("Skills:");
    }
    print!("{}", render::format_skill_list(&state, filter));
    if !filtered {
        println!("Presets:");
        print!(
            "{}",
            render::format_preset_list(&state, loaded.as_ref(), &manifest)
        );
        print!(
            "{}",
            render_mcp_status(ctx, &manifest, &reg_path, loaded.as_ref(), true)
        );
    }
    Ok(())
}

fn cmd_sync_dry_run(ctx: &CliContext<'_>, update: bool) -> anyhow::Result<()> {
    let intent = sync_intent(update)?;
    let plan = plan_mutation(ctx.root, ctx.catalog, &intent)?;
    print!("{}", render::format_sync_preview(&plan));

    if !plan.hard_blockers.is_empty() {
        return Err(anyhow!(
            "{}",
            render::format_hard_blockers(&plan.hard_blockers)
        ));
    }
    if !ctx.force && !plan.confirmable_blockers.is_empty() {
        return Err(anyhow!("Applying this plan requires --force."));
    }
    Ok(())
}

fn sync_intent(update: bool) -> anyhow::Result<MutationIntent> {
    Ok(MutationIntent::Combined {
        skills: Box::new(MutationIntent::Sync { update }),
        registry_path: mcp_commands::registry_path()?,
    })
}

fn render_mcp_status(
    ctx: &CliContext<'_>,
    manifest: &Manifest,
    registry_path: &Path,
    loaded_registry: Option<&Registry>,
    listing: bool,
) -> String {
    let mut text = String::new();
    if listing && let Some(reg) = loaded_registry {
        text.push_str(&mcp_commands::registry_listing(
            reg,
            manifest,
            RegistryListing::All,
        ));
    }
    let planned = mcp_plan::plan(
        ctx.root,
        registry_path,
        manifest,
        ctx.catalog,
        &mcp_commands::protected_paths(ctx.catalog),
    );
    text.push_str(&render::format_mcp_status(&planned));
    text.push_str(&render::format_mcp_plan(&planned));
    text
}

fn list_presets(ctx: &CliContext<'_>) -> anyhow::Result<()> {
    let manifest = Manifest::load(ctx.root)?;
    let reg_path = mcp_commands::registry_path()?;
    let loaded = registry::load(&reg_path)?;
    let state = ctx.evaluate_with_registry(&manifest, loaded.as_ref())?;
    print!(
        "{}",
        render::format_preset_list(&state, loaded.as_ref(), &manifest)
    );
    Ok(())
}

fn select_and_print(
    ctx: &CliContext<'_>,
    action: SelectionAction,
    names: Vec<String>,
) -> anyhow::Result<()> {
    let registry_path = mcp_commands::registry_path()?;
    let loaded = registry::load(&registry_path).ok().flatten();
    let intent = MutationIntent::Select {
        names,
        action,
        registry_path,
    };
    let plan = plan_mutation(ctx.root, ctx.catalog, &intent)?;
    let staged_mcp = plan.initial_manifest.mcps != plan.target_manifest.mcps
        || loaded.as_ref().is_some_and(|reg| {
            reg.selection(&plan.initial_manifest) != reg.selection(&plan.target_manifest)
        });
    let outcome = commit_mutation(ctx.root, ctx.catalog, &plan, None, ctx.force)?;
    print!(
        "{}",
        render::render_outcome(&outcome, None).map_err(|err| anyhow!(err))?
    );
    if staged_mcp {
        println!("MCP selection saved. Run sync to apply native config changes.");
    }
    Ok(())
}

fn check_mcp(
    project: Option<&Path>,
    cwd: &Path,
    server_ids: &[String],
    all: bool,
    timeout: std::time::Duration,
) -> anyhow::Result<()> {
    let path = mcp_commands::registry_path()?;
    let Some(reg) = registry::load(&path)? else {
        return Err(anyhow!("MCP registry is missing at '{}'", path.display()));
    };

    let targets: Vec<String> = if all {
        if reg.servers.is_empty() {
            println!("No MCP servers configured in registry.");
            return Ok(());
        }
        reg.servers.keys().cloned().collect()
    } else if !server_ids.is_empty() {
        server_ids.to_vec()
    } else {
        let project_root = resolve_project_root(project, cwd)?;
        let manifest = Manifest::load(&project_root)?;
        let selection = reg.selection(&manifest);
        if selection.enabled_servers.is_empty() {
            println!("No MCP servers enabled for this project. Pass server IDs or --all.");
            return Ok(());
        }
        selection.enabled_servers.into_iter().collect()
    };

    let mut to_probe: Vec<(&str, &registry::Server)> = Vec::new();
    let mut missing: Vec<String> = Vec::new();
    for id in &targets {
        if let Some(server) = reg.servers.get(id) {
            to_probe.push((id.as_str(), server));
        } else {
            missing.push(id.clone());
        }
    }

    let mut results: HashMap<_, _> = agent_env::mcp::probe::check_servers(&to_probe, timeout)
        .into_iter()
        .collect();

    let mut failed = 0usize;
    for id in &targets {
        if let Some(outcome) = results.remove(id) {
            let label = reg
                .servers
                .get(id)
                .and_then(|s| s.name.as_deref())
                .filter(|n| !n.is_empty() && *n != id)
                .map(|n| format!("[{id}] {n}"))
                .unwrap_or_else(|| format!("[{id}]"));
            if outcome.ok {
                println!("OK   {label}: {}", outcome.message);
            } else {
                failed += 1;
                println!("FAIL {label}: {}", outcome.message);
            }
        } else if missing.contains(id) {
            failed += 1;
            println!("FAIL [{id}]: unknown MCP server in registry");
        }
    }

    if failed > 0 {
        return Err(anyhow!(
            "{failed} of {} MCP server check(s) failed.",
            targets.len()
        ));
    }
    Ok(())
}

fn relinquish_mcp(ctx: &CliContext<'_>, agent: &str, id: &str) -> anyhow::Result<()> {
    let protected = mcp_commands::protected_paths(ctx.catalog);
    mcp_commands::relinquish(ctx.root, &protected, agent, id, ctx.mcp_approval())?;
    println!("Cleared MCP ownership for '{id}' on {agent}.");
    Ok(())
}

fn exec_and_print(
    ctx: &CliContext<'_>,
    intent: MutationIntent,
    include_agent_notes: bool,
) -> anyhow::Result<()> {
    let outcome = run_mutation(ctx.root, ctx.catalog, &intent, ctx.force)?;
    let state_after = if include_agent_notes && matches!(outcome, CommitOutcome::Applied(_)) {
        let manifest = Manifest::load(ctx.root)?;
        let reg_path = mcp_commands::registry_path()?;
        let loaded = registry::load(&reg_path).ok().flatten();
        Some(ctx.evaluate_with_registry(&manifest, loaded.as_ref())?)
    } else {
        None
    };

    match render::render_outcome(&outcome, state_after.as_ref()) {
        Ok(text) => {
            print!("{text}");
            if include_agent_notes {
                println!("MCP targeting reconciles on the next sync.");
            }
            Ok(())
        }
        Err(err_text) => Err(anyhow!("{err_text}")),
    }
}
