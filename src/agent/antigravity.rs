//! Antigravity CLI coding agent adapter (`.agents/skills` and `.agents/mcp_config.json`).

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use anyhow::Result;
use serde_json::{Map, json};

use crate::mcp::adapters::RenderOutcome;
use crate::mcp::capabilities::{Capabilities, Mapping};
use crate::mcp::exec::FaultPoint;
use crate::mcp::journal::{Fingerprint, Staging};
use crate::mcp::registry::{Connection, Server};

use super::file_mcp::{FileMcpSpec, Format, NativeEntry};
use super::{AgentAdapter, McpEntry, SkillInstallDir};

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

const MAPPINGS: &[Mapping] = if cfg!(target_os = "linux") {
    &[Mapping::Stdio, Mapping::Http]
} else {
    &[]
};

const LINUX: bool = cfg!(target_os = "linux");

const CAPABILITIES: Capabilities = Capabilities {
    mappings: MAPPINGS,
    removal: LINUX,
    recovery: LINUX,
};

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

    fn mcp_capabilities(&self) -> Capabilities {
        CAPABILITIES
    }

    fn inspect_mcp(
        &self,
        root: &Path,
        protected: &[PathBuf],
    ) -> Result<(Option<Fingerprint>, BTreeMap<String, McpEntry>)> {
        SPEC.inspect(root, protected)
    }

    fn preview_mcp_server(&self, id: &str, server: &Server) -> RenderOutcome<McpEntry> {
        SPEC.preview(id, server, CAPABILITIES)
    }

    fn preview_mcp_server_with_capabilities(
        &self,
        id: &str,
        server: &Server,
        capabilities: Capabilities,
    ) -> RenderOutcome<McpEntry> {
        SPEC.preview(id, server, capabilities)
    }

    fn apply_mcp_changes_with_hook(
        &self,
        root: &Path,
        protected: &[PathBuf],
        expected_snapshot: Option<Fingerprint>,
        changes: &[(&str, Option<&Server>)],
        on_staged: &mut dyn FnMut(Staging) -> Result<()>,
        on_fault: &mut dyn FnMut(FaultPoint) -> Result<()>,
    ) -> Result<()> {
        SPEC.apply_changes(
            root,
            protected,
            expected_snapshot,
            changes,
            CAPABILITIES,
            on_staged,
            on_fault,
        )
    }

    fn cleanup_mcp_staging(
        &self,
        root: &Path,
        protected: &[PathBuf],
        staging: &Staging,
        abandoned: &mut Vec<PathBuf>,
    ) -> Result<()> {
        SPEC.cleanup_staging(root, protected, staging, abandoned)
    }

    fn mcp_ignore_patterns(&self, prefix: &str) -> Vec<String> {
        SPEC.ignore_patterns(prefix)
    }
}

fn render_connection(connection: &Connection) -> RenderOutcome<NativeEntry> {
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
