//! Codex coding agent adapter (`.codex/skills` and `.codex/config.toml`).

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

/// Built-in adapter for OpenAI Codex CLI.
pub struct CodexAgent;

const SPEC: FileMcpSpec = FileMcpSpec {
    relative_path: ".codex/config.toml",
    format: Format::Toml {
        section: "mcp_servers",
    },
    render_connection,
    is_connection_key,
};

const MAPPINGS: &[Mapping] = if cfg!(any(target_os = "linux", target_os = "macos")) {
    &[
        Mapping::Stdio,
        Mapping::StdioIdentity,
        Mapping::Http,
        Mapping::HttpBearer,
        Mapping::HttpHeaders,
        Mapping::HttpBearerAndHeaders,
    ]
} else {
    &[]
};

const DESKTOP: bool = cfg!(any(target_os = "linux", target_os = "macos"));

const CAPABILITIES: Capabilities = Capabilities {
    mappings: MAPPINGS,
    removal: DESKTOP,
    recovery: DESKTOP,
};

impl AgentAdapter for CodexAgent {
    fn key(&self) -> &'static str {
        "codex"
    }

    fn display_name(&self) -> &'static str {
        "Codex"
    }

    fn binary_names(&self) -> &'static [&'static str] {
        &["codex"]
    }

    fn global_skills_dir(&self, home: &Path) -> Option<PathBuf> {
        Some(home.join(".codex").join("skills"))
    }

    fn skill_install_dir(&self) -> SkillInstallDir {
        SkillInstallDir::SymlinkDir(".codex/skills")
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
            if env.iter().any(|(dest, source)| dest != source) {
                return RenderOutcome::Unsupported(
                    "renaming a forwarded stdio environment variable is unverified",
                );
            }
            fields.insert("command".into(), json!(command));
            if !args.is_empty() {
                fields.insert("args".into(), json!(args));
            }
            if !env.is_empty() {
                fields.insert("env_vars".into(), json!(env.keys().collect::<Vec<_>>()));
            }
        }
        Connection::Http {
            url,
            bearer_token_env_var,
            header_env,
        } => {
            fields.insert("url".into(), json!(url));
            if let Some(name) = bearer_token_env_var {
                fields.insert("bearer_token_env_var".into(), json!(name));
            }
            if !header_env.is_empty() {
                fields.insert("env_http_headers".into(), json!(header_env));
            }
        }
    }
    match toml::Value::try_from(fields) {
        Ok(toml::Value::Table(fields)) => RenderOutcome::Rendered(NativeEntry::Toml(fields)),
        _ => RenderOutcome::Unsupported("the connection cannot be serialized in the target format"),
    }
}

fn is_connection_key(key: &str) -> bool {
    matches!(
        key,
        "command"
            | "args"
            | "env"
            | "env_vars"
            | "cwd"
            | "url"
            | "bearer_token_env_var"
            | "http_headers"
            | "env_http_headers"
            | "http_headers_helper"
            | "auth"
            | "oauth_resource"
            | "oauth_scopes"
    )
}

#[cfg(test)]
mod tests {
    use super::{CodexAgent, SPEC};
    use crate::agent::AgentAdapter;
    use crate::agent::file_mcp::NativeConfig;
    use crate::mcp::adapters::RenderOutcome;
    use crate::mcp::registry::{Connection, Server};

    #[test]
    fn codex_switches_transport_and_preserves_unrelated_comments_and_tool_settings() {
        let input = br#"# keep the project setting
model = "example" # keep this inline comment

# keep the unmanaged server
[mcp_servers.unmanaged]
command = "unmanaged-command"

[mcp_servers.tools]
command = "old-command"
args = ["old-arg"]
env_vars = ["OLD_REF"]
approval = "keep"
"#;
        let mut doc = NativeConfig::parse(&SPEC, Some(input)).unwrap();
        let server = Server {
            name: None,
            description: None,
            connection: Connection::Http {
                url: "https://example.test/mcp".into(),
                bearer_token_env_var: Some("NEW_REF".into()),
                header_env: Default::default(),
            },
        };
        let RenderOutcome::Rendered(desired) = (SPEC.render_connection)(&server.connection) else {
            panic!("expected rendered entry");
        };
        doc.update("tools", &desired).unwrap();
        let output = String::from_utf8(doc.to_bytes().unwrap()).unwrap();
        assert!(output.contains("model = \"example\" # keep this inline comment"));
        assert!(output.contains("# keep the unmanaged server\n[mcp_servers.unmanaged]"));
        assert!(!output.contains("old-command"));
        assert!(!output.contains("OLD_REF"));

        let tmp = tempfile::tempdir().unwrap();
        let native = tmp.path().join(".codex/config.toml");
        std::fs::create_dir_all(native.parent().unwrap()).unwrap();
        std::fs::write(&native, output).unwrap();
        let (_, entries) = CodexAgent.inspect_mcp(tmp.path(), &[]).unwrap();
        let entry = &entries["tools"];
        let RenderOutcome::Rendered(preview) = CodexAgent.preview_mcp_server("tools", &server)
        else {
            panic!("expected preview");
        };
        assert_ne!(entry.full, preview.full);
        assert_eq!(entry.connection, preview.connection);
        assert_eq!(entry.unrelated_keys, ["approval"]);
    }

    #[test]
    fn native_parser_errors_hide_config_values() {
        let secret = "fixture-secret-token";
        let malformed = format!("bad = \"{secret}\" [");
        let err = NativeConfig::parse(&SPEC, Some(malformed.as_bytes())).unwrap_err();
        assert!(!err.to_string().contains(secret));
    }
}
