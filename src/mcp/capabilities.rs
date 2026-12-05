//! Capabilities verified against native clients for the current operating system.

use super::paths::Target;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Mapping {
    Stdio,
    StdioIdentity,
    StdioRename,
    Http,
    HttpBearer,
    HttpHeaders,
    HttpBearerAndHeaders,
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct Capabilities {
    pub mappings: &'static [Mapping],
    pub removal: bool,
    pub recovery: bool,
}

impl Capabilities {
    pub const fn for_target(target: Target) -> Self {
        use Mapping::{
            Http, HttpBearer, HttpBearerAndHeaders, HttpHeaders, Stdio, StdioIdentity, StdioRename,
        };

        let desktop = cfg!(any(target_os = "linux", target_os = "macos"));
        let mappings: &[_] = match target {
            Target::Codex if desktop => &[
                Stdio,
                StdioIdentity,
                Http,
                HttpBearer,
                HttpHeaders,
                HttpBearerAndHeaders,
            ],
            Target::ClaudeCode if desktop => &[
                Stdio,
                StdioIdentity,
                StdioRename,
                Http,
                HttpBearer,
                HttpHeaders,
                HttpBearerAndHeaders,
            ],
            Target::Antigravity if cfg!(target_os = "linux") => &[Stdio, Http],
            _ => &[],
        };
        let (removal, recovery) = match target {
            Target::Codex | Target::ClaudeCode => (desktop, desktop),
            Target::Antigravity => (cfg!(target_os = "linux"), cfg!(target_os = "linux")),
        };
        Self {
            mappings,
            removal,
            recovery,
        }
    }

    pub fn require_recovery(self, target: Target) -> Result<(), crate::error::AppError> {
        if self.recovery {
            Ok(())
        } else {
            Err(crate::error::AppError::McpApply {
                reason: format!(
                    "MCP recovery for {} at '{}' is unverified on this platform",
                    target.agent_key(),
                    target.relative_path()
                ),
            })
        }
    }
}
