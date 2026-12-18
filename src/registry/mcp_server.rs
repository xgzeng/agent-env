use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// A centrally defined MCP server loaded from `mcps/<name>.toml`.
#[derive(Clone, PartialEq, Eq)]
pub struct McpServer {
    /// Required unique identifier (`[A-Za-z0-9_-]+`), matching the `mcps/<name>.toml` file stem
    /// and used verbatim as the native MCP entry key.
    pub name: String,
    /// Optional summary for display in the Library.
    pub description: Option<String>,
    /// Default transport configuration and credential references.
    pub connection: Connection,
}

impl std::fmt::Debug for McpServer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("McpServer")
            .field("name", &self.name)
            .field("connection", &self.connection)
            .finish()
    }
}

/// Transport chosen when creating a server in the MCP Library.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum McpTransportType {
    /// Local subprocess.
    #[default]
    Stdio,
    /// Streamable HTTP endpoint.
    Http,
}

/// A transport definition with credential references resolved only by the target agent.
#[derive(Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(tag = "transport", rename_all = "snake_case", deny_unknown_fields)]
pub enum Connection {
    /// Local subprocess with configurable environment forwarding.
    Stdio {
        /// Executable name or path.
        command: String,
        /// Literal arguments. Store credentials in environment references instead.
        #[serde(default)]
        args: Vec<String>,
        /// Child environment variable names mapped to source environment names.
        #[serde(default)]
        env: BTreeMap<String, String>,
    },
    /// Streamable HTTP with environment-based authentication references.
    Http {
        /// HTTP or HTTPS endpoint.
        url: String,
        /// Source variable for the bearer token, when configured.
        bearer_token_env_var: Option<String>,
        /// HTTP header names mapped to source environment variables.
        #[serde(default)]
        header_env: BTreeMap<String, String>,
    },
}

impl Connection {
    /// Returns the transport family of this definition.
    #[must_use]
    pub const fn transport(&self) -> McpTransportType {
        match self {
            Self::Stdio { .. } => McpTransportType::Stdio,
            Self::Http { .. } => McpTransportType::Http,
        }
    }

    /// Formats a concise transport summary (`stdio: <command> [args]` or `http: <url>`).
    #[must_use]
    pub fn summary(&self) -> String {
        match self {
            Self::Stdio { command, args, .. } => {
                if args.is_empty() {
                    format!("stdio: {command}")
                } else {
                    format!("stdio: {command} {}", args.join(" "))
                }
            }
            Self::Http { url, .. } => format!("http: {url}"),
        }
    }
}

impl std::fmt::Debug for Connection {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Stdio { .. } => f.write_str("Stdio { .. }"),
            Self::Http { .. } => f.write_str("Http { .. }"),
        }
    }
}
