//! `clap` CLI definitions and subcommand dispatch.

pub mod render;

use std::collections::{BTreeSet, HashMap};
use std::env;
use std::path::{Path, PathBuf};

use anyhow::anyhow;
use clap::{Args, Parser, Subcommand};

use crate::tui;
use agent_env::config::{Manifest, resolve_project_root};
use agent_env::engine::plan::SelectionAction;
use agent_env::engine::{
    CommitOutcome, MutationIntent, ProjectState, commit_mutation, evaluate_project,
    evaluate_project_with_known_mcp_presets, plan_mutation, run_mutation,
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

/// Limits a shared command to one catalog. The default includes both.
#[derive(Debug, Args)]
pub struct Scope {
    /// Use skills and skill presets only.
    #[arg(long, global = true, conflicts_with = "mcp")]
    skill: bool,

    /// Use MCP servers and MCP presets only.
    #[arg(long, global = true)]
    mcp: bool,
}

#[derive(Debug, Subcommand)]
pub enum Command {
    /// Show the project, agent targets, skill and MCP status, and Git information.
    Status,

    /// List skills, MCP servers, and presets with deployment status.
    List {
        #[command(flatten)]
        scope: Scope,
        /// Show only effectively enabled project skills.
        #[arg(long, conflicts_with = "mcp")]
        enabled: bool,
        /// Show only skills with global deployments.
        #[arg(long, conflicts_with = "mcp")]
        global: bool,
        /// Show only drifted or repair-needed skills.
        #[arg(long, conflicts_with = "mcp")]
        drifted: bool,
        /// Filter by preset name.
        #[arg(long, value_name = "NAME", conflicts_with = "mcp")]
        preset: Option<String>,
        /// Filter by tag.
        #[arg(long, value_name = "TAG", conflicts_with = "mcp")]
        tag: Option<String>,
    },

    /// Enable matching skills and stage matching MCP servers.
    Enable {
        #[command(flatten)]
        scope: Scope,
        #[arg(required = true, value_name = "NAME_OR_ID")]
        items: Vec<String>,
    },

    /// Disable matching skills and stage matching MCP server exclusions.
    Disable {
        #[command(flatten)]
        scope: Scope,
        #[arg(required = true, value_name = "NAME_OR_ID")]
        items: Vec<String>,
    },

    /// Reconcile selected skills and MCP servers.
    Sync {
        #[command(flatten)]
        scope: Scope,
        /// Also refresh skill content from the central library.
        #[arg(long, conflicts_with = "mcp")]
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

    /// Inspect or toggle skill and MCP presets for this project.
    Preset {
        #[command(flatten)]
        scope: Scope,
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
    fn scope(&self) -> Option<&Scope> {
        match self {
            Self::List { scope, .. }
            | Self::Enable { scope, .. }
            | Self::Disable { scope, .. }
            | Self::Sync { scope, .. }
            | Self::Preset { scope, .. } => Some(scope),
            _ => None,
        }
    }

    fn mcp_only(&self) -> bool {
        matches!(self, Self::Relinquish { .. }) || self.scope().is_some_and(|scope| scope.mcp)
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
        let mcp_presets = loaded_registry
            .map(Registry::preset_keys)
            .unwrap_or_default();
        evaluate_project_with_known_mcp_presets(
            self.root,
            self.catalog,
            manifest,
            &ledger,
            &mcp_presets,
        )
    }
}

/// Parses CLI arguments and executes either the requested subcommand or the interactive TUI.
pub fn run() -> anyhow::Result<()> {
    let cli = Cli::parse();
    // Clap can collect conflicting global flags at different preset nesting levels.
    if cli
        .command
        .as_ref()
        .and_then(Command::scope)
        .is_some_and(|scope| scope.skill && scope.mcp)
    {
        clap::Error::raw(
            clap::error::ErrorKind::ArgumentConflict,
            "--skill cannot be used with --mcp",
        )
        .exit();
    }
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
        Command::List { scope, .. } if scope.mcp => list_mcp(ctx),
        Command::List {
            scope,
            enabled,
            global,
            drifted,
            preset,
            tag,
        } => cmd_list(
            ctx,
            &scope,
            render::SkillListFilter {
                enabled_only: enabled,
                global_only: global,
                drifted_only: drifted,
                preset: preset.as_deref(),
                tag: tag.as_deref(),
            },
        ),
        Command::Preset { scope, action } => match action {
            PresetCommand::List => list_presets(ctx, &scope),
            PresetCommand::Enable { presets } => {
                select_and_print(ctx, &scope, SelectionAction::EnablePreset, presets)
            }
            PresetCommand::Disable { presets } => {
                select_and_print(ctx, &scope, SelectionAction::DisablePreset, presets)
            }
        },
        Command::Agents {
            action: AgentsCommand::List,
        } => {
            let manifest = Manifest::load(ctx.root)?;
            let ledger = StateLedger::load(ctx.root)?;
            let state = evaluate_project(ctx.root, ctx.catalog, &manifest, &ledger)?;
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
        Command::Enable { scope, items } => {
            select_and_print(ctx, &scope, SelectionAction::Enable, items)
        }
        Command::Disable { scope, items } => {
            select_and_print(ctx, &scope, SelectionAction::Disable, items)
        }
        Command::Sync { scope, dry_run, .. } if scope.mcp => sync_mcp(ctx, dry_run),
        Command::Sync {
            scope,
            update,
            dry_run: true,
        } => cmd_sync_dry_run(ctx, update, scope.skill),
        Command::Sync {
            scope,
            update,
            dry_run: false,
        } => exec_and_print(ctx, sync_intent(update, scope.skill)?, false),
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
    print!("{}", render::format_status(&state, &manifest));
    print!(
        "{}",
        render_mcp_status(ctx, &manifest, &reg_path, loaded.as_ref(), false)
    );
    Ok(())
}

fn cmd_list(
    ctx: &CliContext<'_>,
    scope: &Scope,
    filter: render::SkillListFilter<'_>,
) -> anyhow::Result<()> {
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
        println!("Skill presets:");
        print!(
            "{}",
            render::format_preset_list(&state, ctx.catalog, &manifest)
        );
    }
    if !scope.skill && !filtered {
        print!(
            "{}",
            render_mcp_status(ctx, &manifest, &reg_path, loaded.as_ref(), true)
        );
    }
    Ok(())
}

fn cmd_sync_dry_run(ctx: &CliContext<'_>, update: bool, skills_only: bool) -> anyhow::Result<()> {
    let intent = sync_intent(update, skills_only)?;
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

fn sync_intent(update: bool, skills_only: bool) -> anyhow::Result<MutationIntent> {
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

fn load_known_mcp_presets(path: &Path) -> BTreeSet<String> {
    registry::load(path)
        .ok()
        .flatten()
        .map(|reg| reg.preset_keys())
        .unwrap_or_default()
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
            ctx.catalog,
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

fn list_mcp(ctx: &CliContext<'_>) -> anyhow::Result<()> {
    let manifest = Manifest::load(ctx.root)?;
    let reg_path = mcp_commands::registry_path()?;
    let loaded = registry::load(&reg_path).ok().flatten();
    print!(
        "{}",
        render_mcp_status(ctx, &manifest, &reg_path, loaded.as_ref(), true)
    );
    for adapter in agent_env::agent::mcp_agents() {
        let status = if adapter.has_verified_mcp_mappings() {
            "verified mappings"
        } else {
            "verification pending"
        };
        println!("MCP target {} ({status})", adapter.key());
    }
    Ok(())
}

fn list_presets(ctx: &CliContext<'_>, scope: &Scope) -> anyhow::Result<()> {
    let manifest = Manifest::load(ctx.root)?;
    let reg_path = mcp_commands::registry_path()?;
    let loaded_result = registry::load(&reg_path);
    let loaded_ref = loaded_result.as_ref().ok().and_then(Option::as_ref);

    if !scope.mcp {
        let state = ctx.evaluate_with_registry(&manifest, loaded_ref)?;
        if !scope.skill {
            println!("Skill presets:");
        }
        print!(
            "{}",
            render::format_preset_list(&state, ctx.catalog, &manifest)
        );
    }
    if !scope.skill {
        if !scope.mcp {
            println!("MCP presets:");
        }
        match loaded_result? {
            Some(reg) if !reg.presets.is_empty() => print!(
                "{}",
                mcp_commands::registry_listing(
                    &reg,
                    &manifest,
                    ctx.catalog,
                    RegistryListing::Presets,
                )
            ),
            _ => println!("No MCP presets configured."),
        }
    }
    Ok(())
}

fn select_and_print(
    ctx: &CliContext<'_>,
    scope: &Scope,
    action: SelectionAction,
    names: Vec<String>,
) -> anyhow::Result<()> {
    if scope.skill {
        return exec_and_print(ctx, action.skill_intent(names), false);
    }

    let registry_path = mcp_commands::registry_path()?;
    if scope.mcp {
        let changes: Vec<_> = names.into_iter().map(|id| action.mcp_change(id)).collect();
        let protected = mcp_commands::protected_paths(ctx.catalog);
        if mcp_commands::stage_selections(ctx.root, &registry_path, &changes, &protected)? {
            println!("MCP selection saved. Run sync to apply native config changes.");
        } else {
            println!("The MCP selection is already staged.");
        }
        return Ok(());
    }

    let mcp_presets = load_known_mcp_presets(&registry_path);
    let intent = MutationIntent::Select {
        names,
        action,
        registry_path,
    };
    let plan = plan_mutation(ctx.root, ctx.catalog, &intent)?;
    let staged_mcp = plan.initial_manifest.mcps != plan.target_manifest.mcps
        || mcp_presets.iter().any(|id| {
            plan.initial_manifest.presets.is_enabled(id)
                != plan.target_manifest.presets.is_enabled(id)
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

fn sync_mcp(ctx: &CliContext<'_>, dry_run: bool) -> anyhow::Result<()> {
    let path = mcp_commands::registry_path()?;
    let protected = mcp_commands::protected_paths(ctx.catalog);
    let approval = ctx.mcp_approval();
    if dry_run {
        let manifest = Manifest::load(ctx.root)?;
        let plan = mcp_plan::plan(ctx.root, &path, &manifest, ctx.catalog, &protected);
        let preview = render::format_mcp_plan(&plan);
        if preview.is_empty() {
            println!("MCP is already in sync.");
        } else {
            print!("{preview}");
        }
        return mcp_commands::validate(&plan, approval);
    }

    let outcome = mcp_commands::sync(ctx.root, &path, ctx.catalog, &protected, approval)?;
    for (target, action) in &outcome.completed {
        println!("{}", render::format_mcp_action(target, action));
    }
    for file in &outcome.abandoned {
        println!("Unverified MCP staging file left at '{}'.", file.display());
    }
    for warning in &outcome.warnings {
        println!("Warning: {warning}");
    }
    if let Some(error) = outcome.failure {
        let pending: Vec<String> = outcome
            .pending
            .iter()
            .map(|(target, action)| render::format_mcp_action(target, action))
            .collect();
        return Err(anyhow!(
            "{}",
            render::format_partial_failure(&error, false, "", &pending)
        ));
    }
    if outcome.completed.is_empty() {
        println!("MCP is already in sync.");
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
        let selection = reg.selection(&manifest, &Catalog::default());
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
        let ledger = StateLedger::load(ctx.root)?;
        Some(evaluate_project(ctx.root, ctx.catalog, &manifest, &ledger)?)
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
