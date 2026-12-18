//! `clap` CLI definitions and subcommand dispatch.

pub mod render;

use std::collections::HashMap;
use std::env;
use std::io::{self, IsTerminal, Write};
use std::path::{Path, PathBuf};

use anyhow::anyhow;
use clap::{Parser, Subcommand};

use crate::tui;
use agent_env::project::manifest::{Manifest, resolve_project_root};
use agent_env::project::mcp::{commands as mcp_commands, exec::Approval};
use agent_env::project::{CommitOutcome, Project, Request, exec::FaultHook, resolve_cli_items};
use agent_env::registry::load_skills;
use agent_env::registry::{self, Registry};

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

    /// Approve manifest creation and destructive changes. Hard blockers still apply.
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

    /// Enable matching skills and MCP servers immediately.
    Enable {
        #[arg(required = true, value_name = "NAME_OR_ID")]
        items: Vec<String>,
    },

    /// Disable matching skills and MCP servers immediately.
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

    /// Manage project agents for skill links and MCP deployment.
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

    /// Confirm creation of a missing project manifest with all installed agents enabled.
    Init,
}

#[derive(Debug, Subcommand)]
pub enum PresetCommand {
    /// List presets with project selection and member counts.
    List,
    /// Enable presets and deploy skills and MCP servers immediately.
    Enable {
        #[arg(required = true)]
        presets: Vec<String>,
    },
    /// Disable presets and reconcile skills and MCP servers immediately.
    Disable {
        #[arg(required = true)]
        presets: Vec<String>,
    },
}

#[derive(Debug, Subcommand)]
pub enum AgentsCommand {
    /// List supported agents, project selections and target directories.
    List,
    /// Remove agents from the project’s enabled list.
    Disable {
        #[arg(required = true)]
        agents: Vec<String>,
    },
    /// Enable supported agents for this project.
    Enable {
        #[arg(required = true)]
        agents: Vec<String>,
    },
}

struct CliContext {
    project: Project,
    force: bool,
}

pub(crate) fn confirm_initialization(path: &Path) -> anyhow::Result<bool> {
    anyhow::ensure!(
        io::stdin().is_terminal() && io::stderr().is_terminal(),
        "Initialization requires an interactive terminal. Run agent-env init --force to create '{}'.",
        path.display()
    );
    eprint!("Create project manifest '{}'? [y/N] ", path.display());
    io::stderr().flush()?;
    let mut answer = String::new();
    io::stdin().read_line(&mut answer)?;
    Ok(matches!(
        answer.trim().to_ascii_lowercase().as_str(),
        "y" | "yes"
    ))
}

impl CliContext {
    fn execute(
        &mut self,
        plan: &agent_env::project::PlannedMutation,
    ) -> anyhow::Result<CommitOutcome> {
        let mut approved = None;
        if !self.force
            && plan.hard_blockers.is_empty()
            && let [blocker @ agent_env::blocker::ConfirmableBlocker::CreateManifest { path }] =
                plan.confirmable_blockers.as_slice()
        {
            if !confirm_initialization(path)? {
                return Err(anyhow!("Project initialization cancelled."));
            }
            approved = Some([blocker.clone()].into());
        }
        self.project
            .execute(plan, approved.as_ref(), self.force, &mut FaultHook::None)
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
    if let Some(Command::Relinquish { agent, id }) = &cli.command {
        let protected = Registry::default().default_protected_paths();
        let approval = if cli.force {
            Approval::Confirmed
        } else {
            Approval::None
        };
        mcp_commands::relinquish(&project_root, &protected, agent, id, approval)?;
        println!("Cleared MCP ownership for '{id}' on {agent}.");
        return Ok(());
    }
    let skills = load_skills(cli.skills_manager_cli.as_deref())?;
    let Some(command) = cli.command else {
        return tui::run_with_catalog_path(&project_root, skills, cli.skills_manager_cli);
    };
    let protected = skills.default_protected_paths();
    let project = Project::with_inputs(
        &project_root,
        skills,
        Some(registry::default_dir()?),
        protected,
    )?;
    dispatch(
        &mut CliContext {
            project,
            force: cli.force,
        },
        command,
    )
}

fn dispatch(ctx: &mut CliContext, command: Command) -> anyhow::Result<()> {
    match command {
        Command::Status => cmd_status(ctx),
        Command::List {
            enabled,
            drifted,
            preset,
            tag,
        } => cmd_list(
            ctx,
            render::SkillListFilter {
                enabled_only: enabled,
                drifted_only: drifted,
                preset: preset.as_deref(),
                tag: tag.as_deref(),
            },
        ),
        Command::Preset { action } => match action {
            PresetCommand::List => list_presets(ctx),
            PresetCommand::Enable { presets } => {
                exec_and_print(ctx, Request::enable_presets(presets), false)
            }
            PresetCommand::Disable { presets } => {
                exec_and_print(ctx, Request::disable_presets(presets), false)
            }
        },
        Command::Agents {
            action: AgentsCommand::List,
        } => {
            print!("{}", render::format_agents_list(ctx.project.state()));
            Ok(())
        }
        Command::Agents { action } => {
            let request = match action {
                AgentsCommand::Disable { agents } => Request::disable_agents(agents),
                AgentsCommand::Enable { agents } => Request::enable_agents(agents),
                AgentsCommand::List => unreachable!(),
            };
            exec_and_print(ctx, request, true)
        }
        Command::Init => exec_and_print(ctx, Request::init(), false),
        Command::Enable { items } => select_items_and_print(ctx, &items, true),
        Command::Disable { items } => select_items_and_print(ctx, &items, false),
        Command::Sync {
            update,
            dry_run: true,
        } => cmd_sync_dry_run(ctx, update),
        Command::Sync {
            update,
            dry_run: false,
        } => exec_and_print(ctx, sync_request(update), false),
        Command::Relinquish { .. } => unreachable!("handled before loading skills"),
        Command::Gitignore { remove } => {
            exec_and_print(ctx, Request::cli_gitignore(!remove), false)
        }
        Command::Check { .. } => unreachable!("handled before loading Skills Manager catalog"),
    }
}

fn cmd_status(ctx: &CliContext) -> anyhow::Result<()> {
    let project = &ctx.project;
    print!(
        "{}",
        render::format_status(project.state(), project.definitions(), project.manifest())
    );
    print!("{}", render_mcp_status(project, false));
    Ok(())
}

fn cmd_list(ctx: &CliContext, filter: render::SkillListFilter<'_>) -> anyhow::Result<()> {
    let project = &ctx.project;
    let filtered = filter.is_active();
    if !filtered {
        println!("Skills:");
    }
    print!("{}", render::format_skill_list(project.state(), filter));
    if !filtered {
        println!("Presets:");
        print!(
            "{}",
            render::format_preset_list(project.state(), project.definitions(), project.manifest())
        );
        print!("{}", render_mcp_status(project, true));
    }
    Ok(())
}

fn cmd_sync_dry_run(ctx: &CliContext, update: bool) -> anyhow::Result<()> {
    let request = sync_request(update);
    let plan = ctx.project.plan(&request)?;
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

fn sync_request(update: bool) -> Request {
    if update {
        Request::sync_update()
    } else {
        Request::sync()
    }
}

fn render_mcp_status(project: &Project, listing: bool) -> String {
    let loaded_registry = project.definitions();
    let manifest = project.manifest();
    let mut text = String::new();
    if listing && let Some(reg) = loaded_registry {
        text.push_str(&render::format_mcp_listing(reg, manifest));
    }
    if let Some(planned) = project.mcp_plan() {
        text.push_str(&render::format_mcp_status(planned));
        text.push_str(&render::format_mcp_plan(planned));
    }
    text
}

fn list_presets(ctx: &CliContext) -> anyhow::Result<()> {
    let project = &ctx.project;
    if let Some(registry::RegistryLoad::Failed(reason)) = project.registry_load() {
        return Err(anyhow!("{reason}"));
    }
    print!(
        "{}",
        render::format_preset_list(project.state(), project.definitions(), project.manifest())
    );
    Ok(())
}

fn select_items_and_print(
    ctx: &mut CliContext,
    names: &[String],
    enabled: bool,
) -> anyhow::Result<()> {
    let owned_mcps = ctx.project.owned_mcp_keys();
    let request = match resolve_cli_items(
        ctx.project.registry(),
        ctx.project.registry_load(),
        ctx.project.manifest(),
        ctx.project.state(),
        &owned_mcps,
        names,
        enabled,
    ) {
        Ok(request) => request,
        Err(blockers) => return Err(anyhow!("{}", render::format_hard_blockers(&blockers))),
    };
    exec_and_print(ctx, request, false)
}

fn check_mcp(
    project: Option<&Path>,
    cwd: &Path,
    server_ids: &[String],
    all: bool,
    timeout: std::time::Duration,
) -> anyhow::Result<()> {
    let project_manifest = if !all && server_ids.is_empty() {
        let root = resolve_project_root(project, cwd)?;
        Some(Manifest::load(&root)?.ok_or_else(|| anyhow!(
            "Project manifest is missing at '{}'. Run `agent-env init` in the project directory or pass server IDs or --all.",
            Manifest::path_in(&root).display()
        ))?)
    } else {
        None
    };
    let path = registry::default_dir()?;
    let Some(reg) = registry::load(&path)? else {
        return Err(anyhow!("MCP registry is missing at '{}'", path.display()));
    };

    let targets: Vec<String> = if let Some(manifest) = project_manifest {
        let selection = manifest.mcp_selection(&reg);
        if selection.enabled_servers.is_empty() {
            println!("No MCP servers enabled for this project. Pass server IDs or --all.");
            return Ok(());
        }
        selection.enabled_servers.into_iter().collect()
    } else if all {
        if reg.mcp_servers.is_empty() {
            println!("No MCP servers configured in registry.");
            return Ok(());
        }
        reg.mcp_servers.keys().cloned().collect()
    } else {
        server_ids.to_vec()
    };

    let mut to_probe: Vec<(&str, &agent_env::mcp::McpServer)> = Vec::new();
    let mut missing: Vec<String> = Vec::new();
    for id in &targets {
        if let Some(server) = reg.mcp_servers.get(id) {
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
                .mcp_servers
                .get(id)
                .map(|s| s.name.as_str())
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

fn exec_and_print(
    ctx: &mut CliContext,
    request: Request,
    include_agent_notes: bool,
) -> anyhow::Result<()> {
    let plan = ctx.project.plan(&request)?;
    let outcome = ctx.execute(&plan)?;
    let state_after = if include_agent_notes && matches!(outcome, CommitOutcome::Applied(_)) {
        ctx.project.refresh_local()?;
        Some(ctx.project.state())
    } else {
        None
    };

    match render::render_outcome(&outcome, state_after) {
        Ok(text) => {
            print!("{text}");
            Ok(())
        }
        Err(err_text) => Err(anyhow!("{err_text}")),
    }
}
