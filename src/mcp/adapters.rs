//! Format-neutral rendering outcome shared by [`crate::agent::AgentAdapter`] MCP previews.

/// Result of previewing or rendering a registry server for an agent.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RenderOutcome<T> {
    /// Successfully rendered value.
    Rendered(T),
    /// Unavailable server-to-agent mapping (with no credential values).
    Unsupported(&'static str),
}
