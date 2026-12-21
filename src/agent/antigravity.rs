//! Antigravity CLI coding agent adapter (`.agents/skills` and `.agents/mcp_config.json`).

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use anyhow::Result;
use serde_json::{Map, json};

use crate::agent::mcp_capabilities::Capabilities;
use crate::mcp::{Connection, McpServer};
use crate::project::mcp::exec::FaultPoint;

use super::file_mcp::{FileMcpSpec, Format, NativeEntry};
use super::{AgentAdapter, McpEntry, RenderOutcome, SkillInstallDir};

/// Built-in adapter for Antigravity CLI (`agy`).
pub struct AntigravityAgent;

const SPEC: FileMcpSpec = FileMcpSpec {
    relative_path: ".agents/mcp_config.json",
    format: Format::Json {
        section: "mcpServers",
    },
    render_connection,
    is_connection_key,
};

const MCP_SUPPORTED_ON_PLATFORM: bool = cfg!(any(target_os = "linux", target_os = "macos"));

impl AgentAdapter for AntigravityAgent {
    fn key(&self) -> &'static str {
        "antigravity"
    }

    fn display_name(&self) -> &'static str {
        "Antigravity"
    }

    fn binary_names(&self) -> &'static [&'static str] {
        &["agy"]
    }

    fn global_skills_dir(&self, home: &Path) -> Option<PathBuf> {
        Some(home.join(".gemini").join("antigravity").join("skills"))
    }

    fn skill_install_dir(&self) -> SkillInstallDir {
        SkillInstallDir::Canonical
    }

    fn supports_mcp(&self) -> bool {
        true
    }

    fn mcp_config_path(&self) -> Option<&'static str> {
        Some(SPEC.relative_path)
    }

    fn mcp_capabilities(&self) -> Capabilities {
        Capabilities {
            removal: MCP_SUPPORTED_ON_PLATFORM,
            recovery: MCP_SUPPORTED_ON_PLATFORM,
        }
    }

    fn inspect_mcp(
        &self,
        root: &Path,
        protected: &[PathBuf],
    ) -> Result<BTreeMap<String, McpEntry>> {
        SPEC.inspect(root, protected)
    }

    fn preview_mcp_server(&self, id: &str, server: &McpServer) -> RenderOutcome<McpEntry> {
        SPEC.preview(id, server)
    }

    fn apply_mcp_changes_with_hook(
        &self,
        root: &Path,
        protected: &[PathBuf],
        changes: &BTreeMap<String, Option<McpServer>>,
        on_fault: &mut dyn FnMut(FaultPoint) -> Result<()>,
    ) -> Result<()> {
        SPEC.apply_changes(root, protected, changes, on_fault)
    }

    fn cleanup_mcp_staging(&self, root: &Path, protected: &[PathBuf]) -> Result<()> {
        SPEC.cleanup_staging(root, protected)
    }

    fn mcp_ignore_patterns(&self, prefix: &str) -> Vec<String> {
        SPEC.ignore_patterns(prefix)
    }
}

fn render_connection(connection: &Connection) -> RenderOutcome<NativeEntry> {
    if !MCP_SUPPORTED_ON_PLATFORM {
        return RenderOutcome::Unsupported("MCP deployment is unsupported on this platform");
    }
    let mut fields = Map::new();
    match connection {
        Connection::Stdio { command, args, env } => {
            fields.insert("command".into(), json!(command));
            if !args.is_empty() {
                fields.insert("args".into(), json!(args));
            }
            if !env.is_empty() {
                return RenderOutcome::Unsupported(
                    "stdio environment references are unsupported by the Antigravity CLI mapping",
                );
            }
        }
        Connection::Http {
            url,
            bearer_token_env_var,
            header_env,
        } => {
            fields.insert("serverUrl".into(), json!(url));
            if bearer_token_env_var.is_some() || !header_env.is_empty() {
                return RenderOutcome::Unsupported(
                    "HTTP credential references are unsupported by the Antigravity CLI mapping",
                );
            }
        }
    }
    RenderOutcome::Rendered(NativeEntry::Json(fields))
}

fn is_connection_key(key: &str) -> bool {
    matches!(
        key,
        "type"
            | "command"
            | "args"
            | "env"
            | "cwd"
            | "url"
            | "serverUrl"
            | "httpUrl"
            | "headers"
            | "oauth"
            | "authProviderType"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plain_stdio_and_cleanup_supported_on_linux_and_macos() {
        let connection = Connection::Stdio {
            command: "fixture".into(),
            args: vec![],
            env: BTreeMap::new(),
        };
        let supported = cfg!(any(target_os = "linux", target_os = "macos"));
        let capabilities = AntigravityAgent.mcp_capabilities();
        assert_eq!(capabilities.removal, supported);
        assert_eq!(capabilities.recovery, supported);
        assert_eq!(
            matches!(render_connection(&connection), RenderOutcome::Rendered(_)),
            supported
        );
    }
}
