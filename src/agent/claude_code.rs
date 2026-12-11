//! Claude Code coding agent adapter (`.claude/skills` and `.mcp.json`).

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

/// Built-in adapter for Anthropic Claude Code.
pub struct ClaudeCodeAgent;

const SPEC: FileMcpSpec = FileMcpSpec {
    relative_path: ".mcp.json",
    format: Format::Json {
        section: "mcpServers",
    },
    render_connection,
    is_connection_key,
};

const MAPPINGS: &[Mapping] = if cfg!(any(target_os = "linux", target_os = "macos")) {
    &[
        Mapping::Stdio,
        Mapping::StdioIdentity,
        Mapping::StdioRename,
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

impl AgentAdapter for ClaudeCodeAgent {
    fn key(&self) -> &'static str {
        "claude_code"
    }

    fn display_name(&self) -> &'static str {
        "Claude Code"
    }

    fn binary_names(&self) -> &'static [&'static str] {
        &["claude"]
    }

    fn global_skills_dir(&self, home: &Path) -> Option<PathBuf> {
        Some(home.join(".claude").join("skills"))
    }

    fn skill_install_dir(&self) -> SkillInstallDir {
        SkillInstallDir::SymlinkDir(".claude/skills")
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
                let expanded: BTreeMap<_, _> = env
                    .iter()
                    .map(|(key, source)| (key, format!("${{{source}}}")))
                    .collect();
                fields.insert("env".into(), json!(expanded));
            }
        }
        Connection::Http {
            url,
            bearer_token_env_var,
            header_env,
        } => {
            fields.insert("type".into(), json!("http"));
            fields.insert("url".into(), json!(url));
            let mut headers: BTreeMap<_, _> = header_env
                .iter()
                .map(|(header, source)| (header.clone(), format!("${{{source}}}")))
                .collect();
            if let Some(name) = bearer_token_env_var {
                headers.insert("Authorization".into(), format!("Bearer ${{{name}}}"));
            }
            if !headers.is_empty() {
                fields.insert("headers".into(), json!(headers));
            }
        }
    }
    RenderOutcome::Rendered(NativeEntry::Json(fields))
}

fn is_connection_key(key: &str) -> bool {
    matches!(
        key,
        "type" | "command" | "args" | "env" | "cwd" | "url" | "headers" | "headersHelper" | "oauth"
    )
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::{ClaudeCodeAgent, SPEC};
    use crate::agent::AgentAdapter;
    use crate::agent::file_mcp::NativeConfig;
    use crate::mcp::adapters::RenderOutcome;
    use crate::mcp::registry::Connection;

    #[test]
    fn json_edits_preserve_other_entries_and_detect_added_connection_fields() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join(".mcp.json");
        let input = br#"{"feature":true,"mcpServers":{"example":{"command":"before","tools":{"x":true}},"other":{"command":"keep"}}}"#;
        std::fs::write(&path, input).unwrap();
        let (_, before) = ClaudeCodeAgent.inspect_mcp(tmp.path(), &[]).unwrap();

        let edited = br#"{"feature":true,"mcpServers":{"example":{"command":"before","headers":{"Authorization":"literal-test-secret"},"tools":{"x":true}},"other":{"command":"keep"}}}"#;
        std::fs::write(&path, edited).unwrap();
        let (_, after) = ClaudeCodeAgent.inspect_mcp(tmp.path(), &[]).unwrap();
        assert_ne!(before["example"].connection, after["example"].connection);

        let mut doc = NativeConfig::parse(&SPEC, Some(input)).unwrap();
        let RenderOutcome::Rendered(desired) = (SPEC.render_connection)(&Connection::Http {
            url: "https://example.test/mcp".into(),
            bearer_token_env_var: None,
            header_env: Default::default(),
        }) else {
            panic!("expected rendered entry");
        };
        doc.update("example", &desired).unwrap();
        std::fs::write(&path, doc.to_bytes().unwrap()).unwrap();
        let (_, updated) = ClaudeCodeAgent.inspect_mcp(tmp.path(), &[]).unwrap();
        assert_eq!(updated["example"].unrelated_keys, ["tools"]);

        doc.remove("example");
        let output: serde_json::Value = serde_json::from_slice(&doc.to_bytes().unwrap()).unwrap();
        assert_eq!(
            output,
            json!({"feature":true,"mcpServers":{"other":{"command":"keep"}}})
        );
    }

    #[test]
    fn json_refuses_duplicate_native_keys_and_hides_values() {
        let dup = br#"{"mcpServers":{"dup":{"command":"a"},"dup":{"command":"b"}}}"#;
        assert!(NativeConfig::parse(&SPEC, Some(dup)).is_err());

        let secret = "fixture-secret-token";
        let malformed = format!(r#"{{"mcpServers":"{secret}"}}"#);
        let err = NativeConfig::parse(&SPEC, Some(malformed.as_bytes())).unwrap_err();
        assert!(!err.to_string().contains(secret));
    }
}
