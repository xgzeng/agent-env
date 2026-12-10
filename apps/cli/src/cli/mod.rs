//! `clap` CLI definitions and subcommand dispatch.

pub mod render;

use std::env;
use std::path::{Path, PathBuf};

use anyhow::anyhow;
use clap::{Args, Parser, Subcommand};

use agent_env::config::{Manifest, resolve_project_root};
use agent_env::engine::plan::SelectionAction;
use agent_env::engine::{
    CommitOutcome, MutationIntent, commit_mutation, evaluate_project,
    evaluate_project_with_known_mcp_presets, plan_mutation, run_mutation,
};
use agent_env::ledger::StateLedger;
use agent_env::mcp::{
    commands::{self as mcp_commands, RegistryListing},
    exec::Approval,
    paths::Target,
    plan as mcp_plan, registry,
};
use agent_env::skills_manager::{Catalog, load_agents_catalog, load_catalog};
use crate::tui;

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
        load_agents_catalog(cli.skills_manager_cli.as_deref())?
    } else {
        load_catalog(cli.skills_manager_cli.as_deref())?
    };

    let Some(command) = cli.command else {
        return tui::run_with_catalog_path(&project_root, catalog, cli.skills_manager_cli);
    };

    let mcp_approval = if cli.force {
        Approval::Confirmed
    } else {
        Approval::None
    };

    match command {
        Command::Status => {
            let manifest = Manifest::load(&project_root)?;
            let ledger = StateLedger::load(&project_root)?;
            let mcp_presets = load_known_mcp_presets();
            let state = evaluate_project_with_known_mcp_presets(
                &project_root,
                &catalog,
                &manifest,
                &ledger,
                &mcp_presets,
            )?;
            print!("{}", render::format_status(&state, &manifest));
            print!(
                "{}",
                render_mcp_status(&project_root, &manifest, &catalog, false)?
            );
            Ok(())
        }
        Command::List { scope, .. } if scope.mcp => list_mcp(&project_root, &catalog),
        Command::List {
            scope,
            enabled,
            global,
            drifted,
            preset,
            tag,
        } => {
            let manifest = Manifest::load(&project_root)?;
            let ledger = StateLedger::load(&project_root)?;
            let mcp_presets = load_known_mcp_presets();
            let state = evaluate_project_with_known_mcp_presets(
                &project_root,
                &catalog,
                &manifest,
                &ledger,
                &mcp_presets,
            )?;
            let filtered = enabled || global || drifted || preset.is_some() || tag.is_some();
            if !filtered {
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
            if !filtered {
                println!("Skill presets:");
                print!(
                    "{}",
                    render::format_preset_list(&state, &catalog, &manifest)
                );
            }
            if !scope.skill && !filtered {
                print!(
                    "{}",
                    render_mcp_status(&project_root, &manifest, &catalog, true)?
                );
            }
            Ok(())
        }
        Command::Preset { scope, action } => match action {
            PresetCommand::List => list_presets(&project_root, &catalog, &scope),
            PresetCommand::Enable { presets } => select_and_print(
                &project_root,
                &catalog,
                &scope,
                SelectionAction::EnablePreset,
                presets,
                cli.force,
            ),
            PresetCommand::Disable { presets } => select_and_print(
                &project_root,
                &catalog,
                &scope,
                SelectionAction::DisablePreset,
                presets,
                cli.force,
            ),
        },
        Command::Agents {
            action: AgentsCommand::List,
        } => {
            let manifest = Manifest::load(&project_root)?;
            let ledger = StateLedger::load(&project_root)?;
            let state = evaluate_project(&project_root, &catalog, &manifest, &ledger)?;
            print!("{}", render::format_agents_list(&state));
            Ok(())
        }
        Command::Init => exec_and_print(
            &project_root,
            &catalog,
            MutationIntent::Init,
            cli.force,
            false,
        ),
        Command::Enable { scope, items } => select_and_print(
            &project_root,
            &catalog,
            &scope,
            SelectionAction::Enable,
            items,
            cli.force,
        ),
        Command::Disable { scope, items } => select_and_print(
            &project_root,
            &catalog,
            &scope,
            SelectionAction::Disable,
            items,
            cli.force,
        ),
        Command::Sync { scope, dry_run, .. } if scope.mcp => {
            sync_mcp(&project_root, &catalog, dry_run, mcp_approval)
        }
        Command::Sync {
            scope,
            update,
            dry_run: true,
        } => {
            let intent = sync_intent(update, scope.skill)?;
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
            scope,
            update,
            dry_run: false,
        } => exec_and_print(
            &project_root,
            &catalog,
            sync_intent(update, scope.skill)?,
            cli.force,
            false,
        ),
        Command::Relinquish { agent, id } => {
            relinquish_mcp(&project_root, &catalog, &agent, &id, mcp_approval)
        }
        Command::Check { .. } => unreachable!("handled before loading Skills Manager catalog"),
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

fn sync_intent(update: bool, skills_only: bool) -> Result<MutationIntent, agent_env::error::AppError> {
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

fn load_known_mcp_presets() -> std::collections::BTreeSet<String> {
    mcp_commands::registry_path()
        .ok()
        .and_then(|path| registry::load(&path).ok().flatten())
        .map(|reg| reg.preset_keys())
        .unwrap_or_default()
}

fn render_mcp_status(
    root: &Path,
    manifest: &Manifest,
    catalog: &Catalog,
    listing: bool,
) -> anyhow::Result<String> {
    let path = mcp_commands::registry_path()?;
    let mut text = String::new();
    if listing && let Ok(Some(registry)) = registry::load(&path) {
        text.push_str(&mcp_commands::registry_listing(
            &registry,
            manifest,
            catalog,
            RegistryListing::All,
        ));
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

fn list_mcp(root: &Path, catalog: &Catalog) -> anyhow::Result<()> {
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
    Ok(())
}

fn list_presets(root: &Path, catalog: &Catalog, scope: &Scope) -> anyhow::Result<()> {
    let manifest = Manifest::load(root)?;
    let mcp_presets = load_known_mcp_presets();
    if !scope.mcp {
        let ledger = StateLedger::load(root)?;
        let state = evaluate_project_with_known_mcp_presets(
            root,
            catalog,
            &manifest,
            &ledger,
            &mcp_presets,
        )?;
        if !scope.skill {
            println!("Skill presets:");
        }
        print!("{}", render::format_preset_list(&state, catalog, &manifest));
    }
    if !scope.skill {
        let path = mcp_commands::registry_path()?;
        if !scope.mcp {
            println!("MCP presets:");
        }
        match registry::load(&path)? {
            Some(registry) if !registry.presets.is_empty() => print!(
                "{}",
                mcp_commands::registry_listing(
                    &registry,
                    &manifest,
                    catalog,
                    RegistryListing::Presets,
                )
            ),
            _ => println!("No MCP presets configured."),
        }
    }
    Ok(())
}

fn select_and_print(
    root: &Path,
    catalog: &Catalog,
    scope: &Scope,
    action: SelectionAction,
    names: Vec<String>,
    force: bool,
) -> anyhow::Result<()> {
    if scope.skill {
        return exec_and_print(root, catalog, action.skill_intent(names), force, false);
    }

    let registry_path = mcp_commands::registry_path()?;
    if scope.mcp {
        let changes: Vec<_> = names.into_iter().map(|id| action.mcp_change(id)).collect();
        let protected = mcp_commands::protected_paths(catalog);
        if mcp_commands::stage_selections(root, &registry_path, &changes, &protected)? {
            println!("MCP selection saved. Run sync to apply native config changes.");
        } else {
            println!("The MCP selection is already staged.");
        }
        return Ok(());
    }

    let mcp_presets = load_known_mcp_presets();
    let intent = MutationIntent::Select {
        names,
        action,
        registry_path,
    };
    let plan = plan_mutation(root, catalog, &intent)?;
    let staged_mcp = plan.initial_manifest.mcps != plan.target_manifest.mcps
        || mcp_presets.iter().any(|id| {
            plan.initial_manifest.presets.is_enabled(id)
                != plan.target_manifest.presets.is_enabled(id)
        });
    let outcome = commit_mutation(root, catalog, &plan, None, force)?;
    print!(
        "{}",
        render::render_outcome(&outcome, None).map_err(|err| anyhow!(err))?
    );
    if staged_mcp {
        println!("MCP selection saved. Run sync to apply native config changes.");
    }
    Ok(())
}

fn sync_mcp(
    root: &Path,
    catalog: &Catalog,
    dry_run: bool,
    approval: Approval,
) -> anyhow::Result<()> {
    let path = mcp_commands::registry_path()?;
    let protected = mcp_commands::protected_paths(catalog);
    if dry_run {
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

    let mut results = agent_env::mcp::probe::check_servers(&to_probe, timeout)
        .into_iter()
        .collect::<std::collections::HashMap<_, _>>();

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

fn relinquish_mcp(
    root: &Path,
    catalog: &Catalog,
    agent: &str,
    id: &str,
    approval: Approval,
) -> anyhow::Result<()> {
    let target = Target::ALL
        .into_iter()
        .find(|target| target.agent_key() == agent)
        .ok_or_else(|| anyhow!("Unknown MCP target agent '{agent}'"))?;
    let protected = mcp_commands::protected_paths(catalog);
    mcp_commands::relinquish(root, &protected, target, id, approval)?;
    println!("Cleared MCP ownership for '{id}' on {agent}.");
    Ok(())
}

fn exec_and_print(
    project_root: &Path,
    catalog: &Catalog,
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
