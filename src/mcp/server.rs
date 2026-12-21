use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use url::Url;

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

/// Tests the portable native key syntax used by MCP server filenames and project selections.
#[must_use]
pub fn valid_id(id: &str) -> bool {
    !id.is_empty()
        && id
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-'))
}

impl Connection {
    /// Returns a credential-free explanation for an invalid connection, if any.
    #[must_use]
    pub fn validation_error(&self) -> Option<&'static str> {
        match self {
            Connection::Stdio { command, args, env } => {
                if command.trim().is_empty()
                    || command.contains('\0')
                    || args.iter().any(|arg| arg.contains('\0'))
                {
                    return Some("invalid stdio command or argument");
                }
                if env
                    .iter()
                    .any(|(target, source)| !valid_env_name(target) || !valid_env_name(source))
                {
                    return Some("invalid stdio environment reference");
                }
            }
            Connection::Http {
                url,
                bearer_token_env_var,
                header_env,
            } => {
                let valid_url = Url::parse(url).is_ok_and(|parsed| {
                    matches!(parsed.scheme(), "http" | "https")
                        && parsed.host().is_some()
                        && parsed.username().is_empty()
                        && parsed.password().is_none()
                        && parsed.fragment().is_none()
                });
                if !valid_url || url.chars().any(char::is_whitespace) {
                    return Some("invalid HTTP endpoint or embedded credentials");
                }
                if bearer_token_env_var
                    .as_deref()
                    .is_some_and(|name| !valid_env_name(name))
                    || header_env.iter().any(|(header, source)| {
                        !valid_header_name(header) || !valid_env_name(source)
                    })
                {
                    return Some("invalid HTTP credential reference");
                }
                let headers: BTreeSet<_> = header_env
                    .keys()
                    .map(|header| header.to_ascii_lowercase())
                    .collect();
                if headers.len() != header_env.len()
                    || (bearer_token_env_var.is_some() && headers.contains("authorization"))
                {
                    return Some("conflicting HTTP credential references");
                }
            }
        }
        None
    }
}

fn valid_env_name(name: &str) -> bool {
    let mut bytes = name.bytes();
    bytes
        .next()
        .is_some_and(|byte| byte.is_ascii_alphabetic() || byte == b'_')
        && bytes.all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
}

fn valid_header_name(name: &str) -> bool {
    !name.is_empty()
        && name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"!#$%&'*+-.^_`|~".contains(&byte))
}
