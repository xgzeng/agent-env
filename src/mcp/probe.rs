//! Live MCP server connection probes powered by the official `rmcp` client SDK.

use std::collections::{BTreeMap, HashMap};
use std::process::Stdio;
use std::time::{Duration, Instant};

use http::{HeaderName, HeaderValue};
use rmcp::model::{ClientConfig, Implementation};
use rmcp::service::{RoleClient, RunningService, ServiceExt};
use rmcp::transport::streamable_http_client::StreamableHttpClientTransportConfig;
use rmcp::transport::{StreamableHttpClientTransport, TokioChildProcess};
use tokio::io::AsyncReadExt;
use tokio::process::{ChildStderr, Command};

use super::registry::{Connection, Server};

/// Default timeout for a live MCP server check.
pub const DEFAULT_TIMEOUT: Duration = Duration::from_secs(10);

const SHUTDOWN_TIMEOUT: Duration = Duration::from_secs(2);
const MAX_STDERR_BYTES: u64 = 512;

/// Result of probing a single MCP server over its configured transport.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProbeOutcome {
    /// Whether the MCP `initialize` handshake succeeded.
    pub ok: bool,
    /// Human-readable status or failure summary.
    pub message: String,
    /// Server name reported during `initialize`, when available.
    pub server_name: Option<String>,
    /// Server version reported during `initialize`, when available.
    pub server_version: Option<String>,
    /// Number of tools reported by `tools/list`, when advertised and retrieved.
    pub tool_count: Option<usize>,
    /// Wall-clock duration of the probe.
    pub elapsed: Duration,
}

impl ProbeOutcome {
    /// Creates a successful probe outcome with a formatted summary message.
    #[must_use]
    pub fn connected(
        server_name: Option<String>,
        server_version: Option<String>,
        tool_count: Option<usize>,
        elapsed: Duration,
    ) -> Self {
        let label = match (server_name.as_deref(), server_version.as_deref()) {
            (Some(name), Some(version)) if !name.is_empty() && !version.is_empty() => {
                format!("{name} {version}")
            }
            (Some(name), _) if !name.is_empty() => name.to_owned(),
            _ => "MCP server".to_owned(),
        };
        let tools_part = match tool_count {
            Some(1) => " · 1 tool".to_owned(),
            Some(n) => format!(" · {n} tools"),
            None => String::new(),
        };
        let message = format!(
            "Connected · {label}{tools_part} ({} ms)",
            elapsed.as_millis()
        );
        Self {
            ok: true,
            message,
            server_name,
            server_version,
            tool_count,
            elapsed,
        }
    }

    /// Creates a failed probe outcome with a concise error message.
    #[must_use]
    pub fn failed(message: impl Into<String>, elapsed: Duration) -> Self {
        Self {
            ok: false,
            message: message.into(),
            server_name: None,
            server_version: None,
            tool_count: None,
            elapsed,
        }
    }
}

fn probe_client_config() -> ClientConfig {
    let mut config = ClientConfig::default();
    config.client_info = Implementation::new("agent-env", env!("CARGO_PKG_VERSION"));
    config
}

/// Probes an MCP server synchronously using a dedicated single-threaded Tokio runtime.
#[must_use]
pub fn check_server(server: &Server, timeout: Duration) -> ProbeOutcome {
    let started = Instant::now();
    let runtime = match tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
    {
        Ok(rt) => rt,
        Err(err) => {
            return ProbeOutcome::failed(
                format!("Failed to initialize async runtime: {err}"),
                started.elapsed(),
            );
        }
    };
    let outcome = runtime.block_on(check_server_async(server, timeout));
    runtime.shutdown_timeout(Duration::from_millis(200));
    outcome
}

/// Probes multiple MCP servers concurrently and returns outcomes in input order.
#[must_use]
pub fn check_servers(
    servers: &[(&str, &Server)],
    timeout: Duration,
) -> Vec<(String, ProbeOutcome)> {
    if servers.is_empty() {
        return Vec::new();
    }
    let runtime = match tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
    {
        Ok(rt) => rt,
        Err(err) => {
            let msg = format!("Failed to initialize async runtime: {err}");
            return servers
                .iter()
                .map(|(id, _)| {
                    (
                        (*id).to_owned(),
                        ProbeOutcome::failed(msg.clone(), Duration::ZERO),
                    )
                })
                .collect();
        }
    };
    let outcomes = runtime.block_on(async {
        let mut join_set = tokio::task::JoinSet::new();
        for (idx, (id, server)) in servers.iter().enumerate() {
            let id = (*id).to_owned();
            let server = (*server).clone();
            join_set.spawn(async move {
                let outcome = check_server_async(&server, timeout).await;
                (idx, id, outcome)
            });
        }
        let mut results: Vec<Option<(String, ProbeOutcome)>> = vec![None; servers.len()];
        while let Some(joined) = join_set.join_next().await {
            if let Ok((idx, id, outcome)) = joined {
                results[idx] = Some((id, outcome));
            }
        }
        results
            .into_iter()
            .enumerate()
            .map(|(idx, item)| {
                item.unwrap_or_else(|| {
                    (
                        servers[idx].0.to_owned(),
                        ProbeOutcome::failed("Probe task cancelled.", Duration::ZERO),
                    )
                })
            })
            .collect()
    });
    runtime.shutdown_timeout(Duration::from_millis(200));
    outcomes
}

/// Probes an MCP server asynchronously over stdio or Streamable HTTP using `rmcp`.
#[must_use]
pub async fn check_server_async(server: &Server, timeout: Duration) -> ProbeOutcome {
    match &server.connection {
        Connection::Stdio { command, args, env } => probe_stdio(command, args, env, timeout).await,
        Connection::Http {
            url,
            bearer_token_env_var,
            header_env,
        } => probe_http(url, bearer_token_env_var.as_deref(), header_env, timeout).await,
    }
}

fn resolve_env_map(
    mapping: &BTreeMap<String, String>,
) -> Result<Vec<(String, String)>, Vec<String>> {
    let mut resolved = Vec::with_capacity(mapping.len());
    let mut missing = Vec::new();
    for (dest, source) in mapping {
        match std::env::var(source) {
            Ok(value) => resolved.push((dest.clone(), value)),
            Err(_) => missing.push(source.clone()),
        }
    }
    if missing.is_empty() {
        Ok(resolved)
    } else {
        Err(missing)
    }
}

fn spawn_stderr_collector(stderr: Option<ChildStderr>) -> Option<tokio::task::JoinHandle<String>> {
    let stderr = stderr?;
    Some(tokio::spawn(async move {
        let mut buf = Vec::new();
        let _ = stderr.take(MAX_STDERR_BYTES).read_to_end(&mut buf).await;
        String::from_utf8_lossy(&buf).trim().to_owned()
    }))
}

async fn finish_probe(
    service: RunningService<RoleClient, ClientConfig>,
    started: Instant,
    timeout: Duration,
) -> ProbeOutcome {
    let peer_info = service.peer_info();
    let server_info = peer_info
        .as_ref()
        .and_then(|info| info.server_info.as_ref());
    let server_name = server_info.map(|info| info.name.clone());
    let server_version = server_info.map(|info| info.version.clone());
    let supports_tools = peer_info
        .as_ref()
        .is_some_and(|info| info.capabilities.tools.is_some());

    let tool_count = if supports_tools {
        let remaining = timeout.saturating_sub(started.elapsed());
        if remaining.is_zero() {
            None
        } else {
            tokio::time::timeout(remaining, service.list_all_tools())
                .await
                .ok()
                .and_then(Result::ok)
                .map(|tools| tools.len())
        }
    } else {
        None
    };

    let elapsed = started.elapsed();
    let _ = tokio::time::timeout(SHUTDOWN_TIMEOUT, service.cancel()).await;
    ProbeOutcome::connected(server_name, server_version, tool_count, elapsed)
}

async fn probe_stdio(
    command: &str,
    args: &[String],
    env: &BTreeMap<String, String>,
    timeout: Duration,
) -> ProbeOutcome {
    let started = Instant::now();
    let resolved_env = match resolve_env_map(env) {
        Ok(vars) => vars,
        Err(missing) => {
            return ProbeOutcome::failed(
                format!("Missing environment variable(s): {}", missing.join(", ")),
                started.elapsed(),
            );
        }
    };

    let mut cmd = Command::new(command);
    cmd.args(args).envs(resolved_env);

    let (transport, stderr) = match TokioChildProcess::builder(cmd)
        .stderr(Stdio::piped())
        .spawn()
    {
        Ok(pair) => pair,
        Err(err) => {
            return ProbeOutcome::failed(
                format!("Failed to start `{command}`: {err}"),
                started.elapsed(),
            );
        }
    };

    let stderr_handle = spawn_stderr_collector(stderr);

    match tokio::time::timeout(timeout, probe_client_config().serve(transport)).await {
        Ok(Ok(service)) => finish_probe(service, started, timeout).await,
        Ok(Err(err)) => {
            let stderr_text = match stderr_handle {
                Some(handle) => tokio::time::timeout(Duration::from_millis(200), handle)
                    .await
                    .ok()
                    .and_then(Result::ok)
                    .unwrap_or_default(),
                None => String::new(),
            };
            let msg = if stderr_text.is_empty() {
                format!("MCP handshake failed: {err}")
            } else {
                format!("MCP handshake failed: {err} ({stderr_text})")
            };
            ProbeOutcome::failed(msg, started.elapsed())
        }
        Err(_) => ProbeOutcome::failed(
            format!(
                "Timed out after {}s waiting for MCP initialize response.",
                timeout.as_secs()
            ),
            started.elapsed(),
        ),
    }
}

async fn probe_http(
    url: &str,
    bearer_env: Option<&str>,
    header_env: &BTreeMap<String, String>,
    timeout: Duration,
) -> ProbeOutcome {
    let started = Instant::now();
    if !url.starts_with("http://") && !url.starts_with("https://") {
        return ProbeOutcome::failed(
            "Endpoint must start with http:// or https://.",
            started.elapsed(),
        );
    }

    let mut missing = Vec::new();
    let bearer = bearer_env.and_then(|var| match std::env::var(var) {
        Ok(val) => Some(val),
        Err(_) => {
            missing.push(var.to_owned());
            None
        }
    });
    let resolved_headers = match resolve_env_map(header_env) {
        Ok(list) => list,
        Err(vars) => {
            missing.extend(vars);
            Vec::new()
        }
    };
    if !missing.is_empty() {
        return ProbeOutcome::failed(
            format!("Missing environment variable(s): {}", missing.join(", ")),
            started.elapsed(),
        );
    }

    let mut custom_headers = HashMap::with_capacity(resolved_headers.len());
    for (name, value) in resolved_headers {
        let header_name = match HeaderName::from_bytes(name.as_bytes()) {
            Ok(name) => name,
            Err(err) => {
                return ProbeOutcome::failed(
                    format!("Invalid HTTP header name `{name}`: {err}"),
                    started.elapsed(),
                );
            }
        };
        let mut header_value = match HeaderValue::from_str(&value) {
            Ok(value) => value,
            Err(err) => {
                return ProbeOutcome::failed(
                    format!("Invalid HTTP header value for `{name}`: {err}"),
                    started.elapsed(),
                );
            }
        };
        header_value.set_sensitive(true);
        custom_headers.insert(header_name, header_value);
    }

    let mut config = StreamableHttpClientTransportConfig::with_uri(url.to_owned());
    if let Some(token) = bearer {
        config = config.auth_header(token);
    }
    if !custom_headers.is_empty() {
        config = config.custom_headers(custom_headers);
    }

    let transport = StreamableHttpClientTransport::from_config(config);

    match tokio::time::timeout(timeout, probe_client_config().serve(transport)).await {
        Ok(Ok(service)) => finish_probe(service, started, timeout).await,
        Ok(Err(err)) => {
            ProbeOutcome::failed(format!("HTTP MCP probe failed: {err}"), started.elapsed())
        }
        Err(_) => ProbeOutcome::failed(
            format!(
                "Timed out after {}s waiting for MCP initialize response.",
                timeout.as_secs()
            ),
            started.elapsed(),
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stdio_probe_succeeds_against_mock_mcp_server() {
        let script = concat!(
            r#"read line; "#,
            r#"printf '{"jsonrpc":"2.0","id":0,"result":{"protocolVersion":"2024-11-05","capabilities":{},"serverInfo":{"name":"mock-mcp","version":"1.2.3"}}}\n'; "#,
            r#"read notif"#,
        );
        let server = Server {
            name: Some("Mock".into()),
            description: None,
            connection: Connection::Stdio {
                command: "sh".into(),
                args: vec!["-c".into(), script.into()],
                env: BTreeMap::new(),
            },
        };
        let outcome = check_server(&server, Duration::from_secs(5));
        assert!(outcome.ok, "expected ok, got: {}", outcome.message);
        assert_eq!(outcome.server_name.as_deref(), Some("mock-mcp"));
        assert_eq!(outcome.server_version.as_deref(), Some("1.2.3"));
        assert!(
            outcome.message.contains("mock-mcp 1.2.3"),
            "{}",
            outcome.message
        );
    }

    #[test]
    fn stdio_probe_counts_tools_when_advertised() {
        let script = concat!(
            r#"read line; "#,
            r#"printf '{"jsonrpc":"2.0","id":0,"result":{"protocolVersion":"2024-11-05","capabilities":{"tools":{}},"serverInfo":{"name":"tool-mcp","version":"0.1.0"}}}\n'; "#,
            r#"read notif; "#,
            r#"read req; "#,
            r#"printf '{"jsonrpc":"2.0","id":1,"result":{"tools":[{"name":"echo","description":"Echo","inputSchema":{"type":"object"}}]}}\n'; "#,
            r#"read done"#,
        );
        let server = Server {
            name: Some("ToolsMock".into()),
            description: None,
            connection: Connection::Stdio {
                command: "sh".into(),
                args: vec!["-c".into(), script.into()],
                env: BTreeMap::new(),
            },
        };
        let outcome = check_server(&server, Duration::from_secs(5));
        assert!(outcome.ok, "expected ok, got: {}", outcome.message);
        assert_eq!(outcome.tool_count, Some(1));
        assert!(outcome.message.contains("1 tool"), "{}", outcome.message);
    }

    #[test]
    fn stdio_probe_reports_missing_env_var() {
        let server = Server {
            name: Some("NeedsEnv".into()),
            description: None,
            connection: Connection::Stdio {
                command: "true".into(),
                args: vec![],
                env: [("CHILD_KEY".into(), "AGENT_ENV_TEST_MISSING_VAR_9999".into())].into(),
            },
        };
        let outcome = check_server(&server, Duration::from_secs(5));
        assert!(!outcome.ok);
        assert!(
            outcome.message.contains("AGENT_ENV_TEST_MISSING_VAR_9999"),
            "{}",
            outcome.message
        );
    }

    #[test]
    fn stdio_probe_times_out_promptly_on_hanging_process() {
        let started = Instant::now();
        let server = Server {
            name: Some("Hangs".into()),
            description: None,
            connection: Connection::Stdio {
                command: "sh".into(),
                args: vec!["-c".into(), "sleep 30".into()],
                env: BTreeMap::new(),
            },
        };
        let outcome = check_server(&server, Duration::from_secs(1));
        assert!(!outcome.ok);
        assert!(outcome.message.contains("Timed out"), "{}", outcome.message);
        assert!(
            started.elapsed() < Duration::from_secs(4),
            "probe hung for {:?}",
            started.elapsed()
        );
    }

    #[test]
    fn http_probe_rejects_non_http_scheme() {
        let server = Server {
            name: Some("BadScheme".into()),
            description: None,
            connection: Connection::Http {
                url: "ftp://example.com/mcp".into(),
                bearer_token_env_var: None,
                header_env: BTreeMap::new(),
            },
        };
        let outcome = check_server(&server, Duration::from_secs(5));
        assert!(!outcome.ok);
        assert!(outcome.message.contains("http://"), "{}", outcome.message);
    }
}
