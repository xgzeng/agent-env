//! Unified coding agent adaptation for both Skills and MCP servers.
//!
//! Each supported coding agent implements [`AgentAdapter`], encapsulating host binary
//! detection, project skill installation directory, global protected directories, and
//! high-level MCP server inspection, preview, atomic add/remove, and staging cleanup
//! without leaking native config file paths or serialization formats.

mod antigravity;
mod claude_code;
mod codex;
mod file_mcp;
pub mod mcp_capabilities;
mod strict_json;

use std::collections::{BTreeMap, BTreeSet};
use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::OnceLock;
use std::thread;
use std::time::{Duration, Instant};

use anyhow::{Result, bail};
use rustix::fs::{Access, access};

use crate::agent::mcp_capabilities::Capabilities;
use crate::mcp::McpServer;
use crate::project::mcp::exec::FaultPoint;
use crate::project::mcp::journal::{Fingerprint, Staging};

pub use antigravity::AntigravityAgent;
pub use claude_code::ClaudeCodeAgent;
pub use codex::CodexAgent;

const SHELL_PATH_TIMEOUT: Duration = Duration::from_secs(2);

/// How an agent consumes project-level skills.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SkillInstallDir {
    /// Agent reads `.agents/skills/` directly (no per-agent symlinks).
    Canonical,
    /// Agent reads skills from a project-relative symlink directory (e.g. `.codex/skills`).
    SymlinkDir(&'static str),
    /// Agent has no project-level skill directory.
    None,
}

impl SkillInstallDir {
    /// Returns the relative directory string for display or symlinking.
    #[must_use]
    pub const fn as_display_dir(self) -> &'static str {
        match self {
            Self::Canonical => ".agents/skills",
            Self::SymlinkDir(dir) => dir,
            Self::None => "",
        }
    }
}

/// Result of previewing or rendering a registry server for an agent.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RenderOutcome<T> {
    /// Successfully rendered value.
    Rendered(T),
    /// Unavailable server-to-agent mapping (with no credential values).
    Unsupported(&'static str),
}

/// Secret-safe fingerprints and unrelated-field metadata for an MCP server entry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct McpEntry {
    /// Fingerprint of the full native entry (for adoption and crash recovery).
    pub full: Fingerprint,
    /// Fingerprint of adapter-owned connection fields (for edit-loss detection).
    pub connection: Fingerprint,
    /// Top-level user-managed keys that removal would discard (e.g. `approval`, `tools`).
    pub unrelated_keys: Vec<String>,
}

/// Unified adapter describing how `agent-env` integrates with a coding agent
/// for both skill deployment and MCP server management.
pub trait AgentAdapter: Send + Sync {
    /// Stable agent key used in `.agent-env.toml`, `.agent-env.lock`, and CLI commands.
    fn key(&self) -> &'static str;

    /// Human-readable agent name for CLI, TUI, and desktop UI.
    fn display_name(&self) -> &'static str;

    /// Executable binary name(s) checked on the resolved login-shell `PATH`.
    fn binary_names(&self) -> &'static [&'static str];

    /// Global user-level skills directory protected from project containment overlap.
    fn global_skills_dir(&self, home: &Path) -> Option<PathBuf>;

    /// Project-level skill installation directory for this agent.
    fn skill_install_dir(&self) -> SkillInstallDir;

    /// Returns `true` if this agent supports native MCP server management.
    fn supports_mcp(&self) -> bool {
        false
    }

    /// Platform-verified MCP capabilities (mappings, removal, recovery).
    fn mcp_capabilities(&self) -> Capabilities {
        Capabilities::UNSUPPORTED
    }

    /// Indicates whether this build has verified MCP rendering mappings for this agent.
    fn has_verified_mcp_mappings(&self) -> bool {
        !self.mcp_capabilities().mappings.is_empty()
    }

    /// Inspects the agent's current project MCP servers (state fingerprint + entries).
    fn inspect_mcp(
        &self,
        _root: &Path,
        _protected: &[PathBuf],
    ) -> Result<(Option<Fingerprint>, BTreeMap<String, McpEntry>)> {
        bail!(
            "agent '{}' does not support MCP servers",
            self.display_name()
        )
    }

    /// Checks whether `server` can be represented by this agent and returns its expected entry.
    fn preview_mcp_server(&self, _id: &str, _server: &McpServer) -> RenderOutcome<McpEntry> {
        RenderOutcome::Unsupported("this agent does not support MCP servers")
    }

    /// Internal capability-override preview helper for capability matrix tests.
    #[doc(hidden)]
    fn preview_mcp_server_with_capabilities(
        &self,
        id: &str,
        server: &McpServer,
        _capabilities: Capabilities,
    ) -> RenderOutcome<McpEntry> {
        self.preview_mcp_server(id, server)
    }

    /// Applies a batch of MCP server add/remove changes (`Some` = add/update, `None` = remove)
    /// atomically, invoking `on_staged` before commit so the recovery journal can persist staging.
    fn apply_mcp_changes(
        &self,
        root: &Path,
        protected: &[PathBuf],
        expected_snapshot: Option<Fingerprint>,
        changes: &[(&str, Option<&McpServer>)],
        on_staged: &mut dyn FnMut(Staging) -> Result<()>,
    ) -> Result<()> {
        self.apply_mcp_changes_with_hook(
            root,
            protected,
            expected_snapshot,
            changes,
            on_staged,
            &mut |_| Ok(()),
        )
    }

    /// Internal test-hooked variant of [`Self::apply_mcp_changes`] for crash-recovery tests.
    #[doc(hidden)]
    fn apply_mcp_changes_with_hook(
        &self,
        _root: &Path,
        _protected: &[PathBuf],
        _expected_snapshot: Option<Fingerprint>,
        _changes: &[(&str, Option<&McpServer>)],
        _on_staged: &mut dyn FnMut(Staging) -> Result<()>,
        _on_fault: &mut dyn FnMut(FaultPoint) -> Result<()>,
    ) -> Result<()> {
        bail!(
            "agent '{}' does not support MCP servers",
            self.display_name()
        )
    }

    /// Cleans up a previously recorded staging artifact during crash recovery.
    fn cleanup_mcp_staging(
        &self,
        _root: &Path,
        _protected: &[PathBuf],
        _staging: &Staging,
        _abandoned: &mut Vec<PathBuf>,
    ) -> Result<()> {
        Ok(())
    }

    /// Returns `.gitignore` patterns for any private staging files this adapter may create.
    fn mcp_ignore_patterns(&self, _prefix: &str) -> Vec<String> {
        Vec::new()
    }
}

/// All built-in coding agent adapters supported by `agent-env`.
pub const BUILTIN: &[&dyn AgentAdapter] = &[&CodexAgent, &ClaudeCodeAgent, &AntigravityAgent];

/// Looks up a built-in agent adapter by stable key.
#[must_use]
pub fn find(key: &str) -> Option<&'static dyn AgentAdapter> {
    BUILTIN.iter().copied().find(|adapter| adapter.key() == key)
}

/// Returns the human-readable display name for `key`, falling back to `key` if unknown.
#[must_use]
pub fn display_name(key: &str) -> &str {
    find(key).map(AgentAdapter::display_name).unwrap_or(key)
}

/// Iterates over all built-in agents that support native MCP server management.
pub fn mcp_agents() -> impl Iterator<Item = &'static dyn AgentAdapter> {
    BUILTIN
        .iter()
        .copied()
        .filter(|adapter| adapter.supports_mcp())
}

/// Agent keys available on this host.
pub type InstalledAgents = std::collections::BTreeSet<String>;

/// Returns the set of built-in agent keys whose binary is present on the resolved login-shell `PATH`.
#[must_use]
pub fn detect_installed() -> InstalledAgents {
    detect_installed_in_dirs(resolved_path_dirs())
}

/// Pure, testable binary detector checking `BUILTIN` adapters against explicit `PATH` directories.
#[must_use]
pub fn detect_installed_in_dirs(dirs: &[PathBuf]) -> BTreeSet<String> {
    BUILTIN
        .iter()
        .filter(|adapter| {
            adapter
                .binary_names()
                .iter()
                .any(|bin| is_binary_in_dirs(bin, dirs))
        })
        .map(|adapter| adapter.key().to_owned())
        .collect()
}

/// Returns the cached list of unique absolute directories from the current process `PATH`
/// merged with the user's login-shell `PATH`.
#[must_use]
pub fn resolved_path_dirs() -> &'static [PathBuf] {
    static PATH_DIRS: OnceLock<Vec<PathBuf>> = OnceLock::new();
    PATH_DIRS.get_or_init(resolve_full_path_dirs).as_slice()
}

fn resolve_full_path_dirs() -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    let mut seen = BTreeSet::new();

    if let Some(current) = env::var_os("PATH") {
        push_absolute_paths(&current, &mut seen, &mut dirs);
    }

    if let Some(shell_path) = query_login_shell_path() {
        push_absolute_paths(&shell_path, &mut seen, &mut dirs);
    }

    dirs
}

fn push_absolute_paths(
    raw: &std::ffi::OsStr,
    seen: &mut BTreeSet<PathBuf>,
    dirs: &mut Vec<PathBuf>,
) {
    for dir in env::split_paths(raw) {
        if dir.is_absolute() && seen.insert(dir.clone()) {
            dirs.push(dir);
        }
    }
}

fn query_login_shell_path() -> Option<std::ffi::OsString> {
    let shell = env::var_os("SHELL")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute() && fs::metadata(p).is_ok_and(|m| m.is_file()))
        .unwrap_or_else(|| PathBuf::from("/bin/sh"));

    let mut child = Command::new(&shell)
        .args(["-lc", r#"printf "%s" "$PATH""#])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;

    let deadline = Instant::now() + SHELL_PATH_TIMEOUT;
    loop {
        match child.try_wait() {
            Ok(Some(status)) => {
                if !status.success() {
                    return None;
                }
                let output = child.wait_with_output().ok()?;
                if output.stdout.is_empty() {
                    return None;
                }
                use std::os::unix::ffi::OsStringExt;
                return Some(std::ffi::OsString::from_vec(output.stdout));
            }
            Ok(None) => {
                if Instant::now() >= deadline {
                    let _ = child.kill();
                    let _ = child.wait();
                    return None;
                }
                thread::sleep(Duration::from_millis(15));
            }
            Err(_) => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
        }
    }
}

fn is_binary_in_dirs(name: &str, dirs: &[PathBuf]) -> bool {
    dirs.iter().any(|dir| {
        let candidate = dir.join(name);
        fs::metadata(&candidate).is_ok_and(|m| m.is_file())
            && access(&candidate, Access::EXEC_OK).is_ok()
    })
}

/// Checks whether an agent key is eligible for project-level `[agents]` enable/disable control.
///
/// # Errors
///
/// Rejects unknown agent keys, uninstalled agents, and agents with neither a symlink skill
/// directory nor MCP support.
pub fn check_toggle_eligible(key: &str, installed: &BTreeSet<String>) -> Result<()> {
    let Some(adapter) = find(key) else {
        bail!("agent '{key}' is not eligible for project control: unknown agent key");
    };
    if !installed.contains(key) {
        bail!("agent '{key}' is not eligible for project control: agent is not installed");
    }
    if adapter.supports_mcp() {
        return Ok(());
    }
    match adapter.skill_install_dir() {
        SkillInstallDir::SymlinkDir(_) => Ok(()),
        SkillInstallDir::Canonical => bail!(
            "agent '{key}' is not eligible for project control: canonical '.agents/skills' agent cannot be disabled for symlinking"
        ),
        SkillInstallDir::None => bail!(
            "agent '{key}' is not eligible for project control: agent has no project skill directory"
        ),
    }
}

/// Collects sorted, deduplicated `.gitignore` staging patterns from all MCP-capable adapters.
#[must_use]
pub fn mcp_staging_ignore_patterns(prefix: &str) -> Vec<String> {
    let mut patterns = BTreeSet::new();
    for adapter in mcp_agents() {
        patterns.extend(adapter.mcp_ignore_patterns(prefix));
    }
    patterns.into_iter().collect()
}

/// Collects global agent skill directories that project containment must never overlap.
#[must_use]
pub fn protected_global_dirs(home: &Path) -> Vec<PathBuf> {
    let mut dirs = vec![home.join(".agents").join("skills")];
    for adapter in BUILTIN {
        if let Some(dir) = adapter.global_skills_dir(home) {
            dirs.push(dir);
        }
    }
    dirs
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;
    use std::fs;
    use std::os::unix::fs::PermissionsExt;
    use std::path::PathBuf;

    use tempfile::TempDir;

    use super::{
        BUILTIN, SkillInstallDir, check_toggle_eligible, detect_installed_in_dirs, find,
        mcp_staging_ignore_patterns, push_absolute_paths,
    };

    #[test]
    fn detect_installed_in_dirs_checks_regular_executable_files() {
        let tmp = TempDir::new().unwrap();
        let bin = tmp.path().join("bin");
        fs::create_dir_all(&bin).unwrap();

        // Executable regular file -> detected
        let codex = bin.join("codex");
        fs::write(&codex, "#!/bin/sh\nexit 0\n").unwrap();
        fs::set_permissions(&codex, fs::Permissions::from_mode(0o755)).unwrap();

        // Non-executable file -> ignored
        let claude = bin.join("claude");
        fs::write(&claude, "#!/bin/sh\nexit 0\n").unwrap();
        fs::set_permissions(&claude, fs::Permissions::from_mode(0o644)).unwrap();

        // Directory named `agy` -> ignored
        fs::create_dir(bin.join("agy")).unwrap();

        let installed = detect_installed_in_dirs(&[bin]);
        assert!(installed.contains("codex"));
        assert!(!installed.contains("claude_code"));
        assert!(!installed.contains("antigravity"));
    }

    #[test]
    fn push_absolute_paths_deduplicates_and_drops_relative_entries() {
        let mut seen = BTreeSet::new();
        let mut dirs = Vec::new();
        push_absolute_paths(
            std::ffi::OsStr::new("/usr/local/bin:relative/bin:/usr/bin:/usr/local/bin"),
            &mut seen,
            &mut dirs,
        );
        assert_eq!(
            dirs,
            vec![PathBuf::from("/usr/local/bin"), PathBuf::from("/usr/bin")]
        );
    }

    #[test]
    fn toggle_eligibility_and_staging_patterns_match_builtin_adapters() {
        assert_eq!(BUILTIN.len(), 3);
        assert_eq!(
            find("codex").unwrap().skill_install_dir(),
            SkillInstallDir::SymlinkDir(".codex/skills")
        );
        assert_eq!(
            find("claude_code").unwrap().skill_install_dir(),
            SkillInstallDir::SymlinkDir(".claude/skills")
        );
        assert_eq!(
            find("antigravity").unwrap().skill_install_dir(),
            SkillInstallDir::Canonical
        );

        let installed: BTreeSet<String> = ["codex".into(), "antigravity".into()].into();
        assert!(check_toggle_eligible("codex", &installed).is_ok());
        assert!(check_toggle_eligible("antigravity", &installed).is_ok());
        assert!(check_toggle_eligible("claude_code", &installed).is_err());
        assert!(check_toggle_eligible("unknown", &installed).is_err());

        let patterns = mcp_staging_ignore_patterns(".agent-env-mcp-stage.");
        assert_eq!(
            patterns,
            vec![
                "/.agent-env-mcp-stage.*",
                "/.agents/.agent-env-mcp-stage.*",
                "/.codex/.agent-env-mcp-stage.*",
            ]
        );
    }
}
