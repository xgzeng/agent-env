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

/// Default timeout for a full MCP server capability inspection.
pub const INSPECT_TIMEOUT: Duration = Duration::from_secs(15);

const SHUTDOWN_TIMEOUT: Duration = Duration::from_secs(2);
const MAX_STDERR_BYTES: u64 = 512;

/// Server implementation metadata reported during MCP `initialize`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InspectedServerInfo {
    /// Programmatic server name.
    pub name: String,
    /// Optional human-readable server title.
    pub title: Option<String>,
    /// Server version string.
    pub version: String,
    /// Optional server description.
    pub description: Option<String>,
    /// Optional server website URL.
    pub website_url: Option<String>,
}

/// Capabilities advertised by an MCP server during `initialize`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct InspectedCapabilities {
    /// Server advertises the `tools` capability.
    pub tools: bool,
    /// Server advertises `tools.listChanged`.
    pub tools_list_changed: bool,
    /// Server advertises the `resources` capability.
    pub resources: bool,
    /// Server advertises `resources.subscribe`.
    pub resources_subscribe: bool,
    /// Server advertises `resources.listChanged`.
    pub resources_list_changed: bool,
    /// Server advertises the `prompts` capability.
    pub prompts: bool,
    /// Server advertises `prompts.listChanged`.
    pub prompts_list_changed: bool,
    /// Server advertises the `logging` capability.
    pub logging: bool,
    /// Server advertises the `completions` capability.
    pub completions: bool,
    /// Sorted names of any experimental capability keys advertised.
    pub experimental: Vec<String>,
}

/// Optional behavioral hints attached to an MCP tool.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct InspectedToolAnnotations {
    /// Optional display title from annotations.
    pub title: Option<String>,
    /// Hint that the tool does not modify its environment.
    pub read_only_hint: Option<bool>,
    /// Hint that the tool may perform destructive updates.
    pub destructive_hint: Option<bool>,
    /// Hint that repeated calls with the same arguments have no extra effect.
    pub idempotent_hint: Option<bool>,
    /// Hint that the tool interacts with external entities.
    pub open_world_hint: Option<bool>,
}

/// Tool metadata returned by `tools/list`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InspectedTool {
    /// Programmatic tool name.
    pub name: String,
    /// Optional human-readable title.
    pub title: Option<String>,
    /// Optional tool description.
    pub description: Option<String>,
    /// JSON Schema for tool input parameters.
    pub input_schema: serde_json::Value,
    /// Optional JSON Schema for structured tool output.
    pub output_schema: Option<serde_json::Value>,
    /// Optional behavioral annotations.
    pub annotations: Option<InspectedToolAnnotations>,
}

/// Resource metadata returned by `resources/list`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InspectedResource {
    /// Resource URI.
    pub uri: String,
    /// Programmatic resource name.
    pub name: String,
    /// Optional human-readable title.
    pub title: Option<String>,
    /// Optional resource description.
    pub description: Option<String>,
    /// Optional MIME type.
    pub mime_type: Option<String>,
    /// Optional raw byte size.
    pub size: Option<u64>,
}

/// Resource template metadata returned by `resources/templates/list`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InspectedResourceTemplate {
    /// RFC 6570 URI template.
    pub uri_template: String,
    /// Programmatic template name.
    pub name: String,
    /// Optional human-readable title.
    pub title: Option<String>,
    /// Optional template description.
    pub description: Option<String>,
    /// Optional MIME type.
    pub mime_type: Option<String>,
}

/// Prompt argument metadata returned by `prompts/list`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InspectedPromptArgument {
    /// Argument name.
    pub name: String,
    /// Optional human-readable title.
    pub title: Option<String>,
    /// Optional argument description.
    pub description: Option<String>,
    /// Whether the argument is required.
    pub required: bool,
}

/// Prompt metadata returned by `prompts/list`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InspectedPrompt {
    /// Programmatic prompt name.
    pub name: String,
    /// Optional human-readable title.
    pub title: Option<String>,
    /// Optional prompt description.
    pub description: Option<String>,
    /// Arguments accepted by the prompt.
    pub arguments: Vec<InspectedPromptArgument>,
}

/// Full read-only capability snapshot returned by inspecting a live MCP server.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InspectionReport {
    /// Whether the MCP `initialize` handshake succeeded.
    pub ok: bool,
    /// Human-readable status or failure summary.
    pub message: String,
    /// Negotiated MCP protocol version, when connected.
    pub protocol_version: Option<String>,
    /// Server implementation identity reported during `initialize`.
    pub server_info: Option<InspectedServerInfo>,
    /// Optional server instructions for clients.
    pub instructions: Option<String>,
    /// Capabilities advertised during `initialize`.
    pub capabilities: InspectedCapabilities,
    /// Tools returned by `tools/list`.
    pub tools: Vec<InspectedTool>,
    /// Non-fatal error if `tools/list` failed.
    pub tools_error: Option<String>,
    /// Resources returned by `resources/list`.
    pub resources: Vec<InspectedResource>,
    /// Non-fatal error if `resources/list` failed.
    pub resources_error: Option<String>,
    /// Resource templates returned by `resources/templates/list`.
    pub resource_templates: Vec<InspectedResourceTemplate>,
    /// Non-fatal error if `resources/templates/list` failed.
    pub resource_templates_error: Option<String>,
    /// Prompts returned by `prompts/list`.
    pub prompts: Vec<InspectedPrompt>,
    /// Non-fatal error if `prompts/list` failed.
    pub prompts_error: Option<String>,
    /// Wall-clock duration of the inspection.
    pub elapsed: Duration,
}

impl InspectionReport {
    /// Creates a failed inspection report with a concise error message.
    #[must_use]
    pub fn failed(message: impl Into<String>, elapsed: Duration) -> Self {
        Self {
            ok: false,
            message: message.into(),
            protocol_version: None,
            server_info: None,
            instructions: None,
            capabilities: InspectedCapabilities::default(),
            tools: Vec::new(),
            tools_error: None,
            resources: Vec::new(),
            resources_error: None,
            resource_templates: Vec::new(),
            resource_templates_error: None,
            prompts: Vec::new(),
            prompts_error: None,
            elapsed,
        }
    }
}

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
    match connect_server(server, timeout).await {
        Ok((service, started)) => finish_probe(service, started, timeout).await,
        Err((message, elapsed)) => ProbeOutcome::failed(message, elapsed),
    }
}

/// Inspects an MCP server synchronously using a dedicated single-threaded Tokio runtime.
#[must_use]
pub fn inspect_server(server: &Server, timeout: Duration) -> InspectionReport {
    let started = Instant::now();
    let runtime = match tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
    {
        Ok(rt) => rt,
        Err(err) => {
            return InspectionReport::failed(
                format!("Failed to initialize async runtime: {err}"),
                started.elapsed(),
            );
        }
    };
    let report = runtime.block_on(inspect_server_async(server, timeout));
    runtime.shutdown_timeout(Duration::from_millis(200));
    report
}

/// Inspects an MCP server asynchronously, collecting server info, capabilities,
/// instructions, tools, resources, resource templates, and prompts.
#[must_use]
pub async fn inspect_server_async(server: &Server, timeout: Duration) -> InspectionReport {
    match connect_server(server, timeout).await {
        Ok((service, started)) => finish_inspection(service, started, timeout).await,
        Err((message, elapsed)) => InspectionReport::failed(message, elapsed),
    }
}

async fn connect_server(
    server: &Server,
    timeout: Duration,
) -> Result<(RunningService<RoleClient, ClientConfig>, Instant), (String, Duration)> {
    match &server.connection {
        Connection::Stdio { command, args, env } => {
            connect_stdio(command, args, env, timeout).await
        }
        Connection::Http {
            url,
            bearer_token_env_var,
            header_env,
        } => connect_http(url, bearer_token_env_var.as_deref(), header_env, timeout).await,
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

fn is_method_not_found(err: &impl std::fmt::Display) -> bool {
    let text = err.to_string();
    text.contains("-32601") || text.to_ascii_lowercase().contains("method not found")
}

async fn finish_inspection(
    service: RunningService<RoleClient, ClientConfig>,
    started: Instant,
    timeout: Duration,
) -> InspectionReport {
    let peer_info = service.peer_info();
    let protocol_version = peer_info
        .as_ref()
        .map(|info| info.protocol_version.to_string());
    let instructions = peer_info
        .as_ref()
        .and_then(|info| info.instructions.clone())
        .filter(|text| !text.trim().is_empty());
    let server_info = peer_info
        .as_ref()
        .and_then(|info| info.server_info.as_ref())
        .map(|info| InspectedServerInfo {
            name: info.name.clone(),
            title: info.title.clone(),
            version: info.version.clone(),
            description: info.description.clone(),
            website_url: info.website_url.clone(),
        });

    let capabilities = peer_info
        .as_ref()
        .map_or_else(InspectedCapabilities::default, |info| {
            let caps = &info.capabilities;
            let mut experimental: Vec<String> = caps
                .experimental
                .as_ref()
                .map(|map| map.keys().cloned().collect())
                .unwrap_or_default();
            experimental.sort_unstable();
            InspectedCapabilities {
                tools: caps.tools.is_some(),
                tools_list_changed: caps
                    .tools
                    .as_ref()
                    .and_then(|c| c.list_changed)
                    .unwrap_or(false),
                resources: caps.resources.is_some(),
                resources_subscribe: caps
                    .resources
                    .as_ref()
                    .and_then(|c| c.subscribe)
                    .unwrap_or(false),
                resources_list_changed: caps
                    .resources
                    .as_ref()
                    .and_then(|c| c.list_changed)
                    .unwrap_or(false),
                prompts: caps.prompts.is_some(),
                prompts_list_changed: caps
                    .prompts
                    .as_ref()
                    .and_then(|c| c.list_changed)
                    .unwrap_or(false),
                logging: caps.logging.is_some(),
                completions: caps.completions.is_some(),
                experimental,
            }
        });

    let remaining = timeout.saturating_sub(started.elapsed());

    let tools_fut = async {
        if !capabilities.tools {
            return (Vec::new(), None);
        }
        if remaining.is_zero() {
            return (
                Vec::new(),
                Some("Timed out before listing tools.".to_owned()),
            );
        }
        match tokio::time::timeout(remaining, service.list_all_tools()).await {
            Ok(Ok(list)) => {
                let items = list
                    .into_iter()
                    .map(|tool| InspectedTool {
                        name: tool.name.into_owned(),
                        title: tool.title,
                        description: tool.description.map(std::borrow::Cow::into_owned),
                        input_schema: serde_json::Value::Object((*tool.input_schema).clone()),
                        output_schema: tool
                            .output_schema
                            .map(|schema| serde_json::Value::Object((*schema).clone())),
                        annotations: tool.annotations.map(|ann| InspectedToolAnnotations {
                            title: ann.title,
                            read_only_hint: ann.read_only_hint,
                            destructive_hint: ann.destructive_hint,
                            idempotent_hint: ann.idempotent_hint,
                            open_world_hint: ann.open_world_hint,
                        }),
                    })
                    .collect();
                (items, None)
            }
            Ok(Err(err)) => (Vec::new(), Some(format!("Failed to list tools: {err}"))),
            Err(_) => (Vec::new(), Some("Timed out listing tools.".to_owned())),
        }
    };

    let resources_fut = async {
        if !capabilities.resources {
            return (Vec::new(), None);
        }
        if remaining.is_zero() {
            return (
                Vec::new(),
                Some("Timed out before listing resources.".to_owned()),
            );
        }
        match tokio::time::timeout(remaining, service.list_all_resources()).await {
            Ok(Ok(list)) => {
                let items = list
                    .into_iter()
                    .map(|res| InspectedResource {
                        uri: res.uri,
                        name: res.name,
                        title: res.title,
                        description: res.description,
                        mime_type: res.mime_type,
                        size: res.size,
                    })
                    .collect();
                (items, None)
            }
            Ok(Err(err)) => (Vec::new(), Some(format!("Failed to list resources: {err}"))),
            Err(_) => (Vec::new(), Some("Timed out listing resources.".to_owned())),
        }
    };

    let templates_fut = async {
        if !capabilities.resources {
            return (Vec::new(), None);
        }
        if remaining.is_zero() {
            return (Vec::new(), None);
        }
        match tokio::time::timeout(remaining, service.list_all_resource_templates()).await {
            Ok(Ok(list)) => {
                let items = list
                    .into_iter()
                    .map(|tpl| InspectedResourceTemplate {
                        uri_template: tpl.uri_template,
                        name: tpl.name,
                        title: tpl.title,
                        description: tpl.description,
                        mime_type: tpl.mime_type,
                    })
                    .collect();
                (items, None)
            }
            Ok(Err(err)) if is_method_not_found(&err) => (Vec::new(), None),
            Ok(Err(err)) => (
                Vec::new(),
                Some(format!("Failed to list resource templates: {err}")),
            ),
            Err(_) => (
                Vec::new(),
                Some("Timed out listing resource templates.".to_owned()),
            ),
        }
    };

    let prompts_fut = async {
        if !capabilities.prompts {
            return (Vec::new(), None);
        }
        if remaining.is_zero() {
            return (
                Vec::new(),
                Some("Timed out before listing prompts.".to_owned()),
            );
        }
        match tokio::time::timeout(remaining, service.list_all_prompts()).await {
            Ok(Ok(list)) => {
                let items = list
                    .into_iter()
                    .map(|prompt| InspectedPrompt {
                        name: prompt.name,
                        title: prompt.title,
                        description: prompt.description,
                        arguments: prompt
                            .arguments
                            .unwrap_or_default()
                            .into_iter()
                            .map(|arg| InspectedPromptArgument {
                                name: arg.name,
                                title: arg.title,
                                description: arg.description,
                                required: arg.required.unwrap_or(false),
                            })
                            .collect(),
                    })
                    .collect();
                (items, None)
            }
            Ok(Err(err)) => (Vec::new(), Some(format!("Failed to list prompts: {err}"))),
            Err(_) => (Vec::new(), Some("Timed out listing prompts.".to_owned())),
        }
    };

    let (
        (tools, tools_error),
        (resources, resources_error),
        (resource_templates, resource_templates_error),
        (prompts, prompts_error),
    ) = tokio::join!(tools_fut, resources_fut, templates_fut, prompts_fut);

    let elapsed = started.elapsed();
    let _ = tokio::time::timeout(SHUTDOWN_TIMEOUT, service.cancel()).await;

    let label = match server_info.as_ref() {
        Some(info) if !info.name.is_empty() && !info.version.is_empty() => {
            format!("{} {}", info.name, info.version)
        }
        Some(info) if !info.name.is_empty() => info.name.clone(),
        _ => "MCP server".to_owned(),
    };
    let message = format!("Connected · {label} ({} ms)", elapsed.as_millis());

    InspectionReport {
        ok: true,
        message,
        protocol_version,
        server_info,
        instructions,
        capabilities,
        tools,
        tools_error,
        resources,
        resources_error,
        resource_templates,
        resource_templates_error,
        prompts,
        prompts_error,
        elapsed,
    }
}

async fn connect_stdio(
    command: &str,
    args: &[String],
    env: &BTreeMap<String, String>,
    timeout: Duration,
) -> Result<(RunningService<RoleClient, ClientConfig>, Instant), (String, Duration)> {
    let started = Instant::now();
    let resolved_env = resolve_env_map(env).map_err(|missing| {
        (
            format!("Missing environment variable(s): {}", missing.join(", ")),
            started.elapsed(),
        )
    })?;

    let mut cmd = Command::new(command);
    cmd.args(args).envs(resolved_env);

    let (transport, stderr) = TokioChildProcess::builder(cmd)
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|err| {
            (
                format!("Failed to start `{command}`: {err}"),
                started.elapsed(),
            )
        })?;

    let stderr_handle = spawn_stderr_collector(stderr);

    match tokio::time::timeout(timeout, probe_client_config().serve(transport)).await {
        Ok(Ok(service)) => Ok((service, started)),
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
            Err((msg, started.elapsed()))
        }
        Err(_) => Err((
            format!(
                "Timed out after {}s waiting for MCP initialize response.",
                timeout.as_secs()
            ),
            started.elapsed(),
        )),
    }
}

async fn connect_http(
    url: &str,
    bearer_env: Option<&str>,
    header_env: &BTreeMap<String, String>,
    timeout: Duration,
) -> Result<(RunningService<RoleClient, ClientConfig>, Instant), (String, Duration)> {
    let started = Instant::now();
    if !url.starts_with("http://") && !url.starts_with("https://") {
        return Err((
            "Endpoint must start with http:// or https://.".to_owned(),
            started.elapsed(),
        ));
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
        return Err((
            format!("Missing environment variable(s): {}", missing.join(", ")),
            started.elapsed(),
        ));
    }

    let mut custom_headers = HashMap::with_capacity(resolved_headers.len());
    for (name, value) in resolved_headers {
        let header_name = HeaderName::from_bytes(name.as_bytes()).map_err(|err| {
            (
                format!("Invalid HTTP header name `{name}`: {err}"),
                started.elapsed(),
            )
        })?;
        let mut header_value = HeaderValue::from_str(&value).map_err(|err| {
            (
                format!("Invalid HTTP header value for `{name}`: {err}"),
                started.elapsed(),
            )
        })?;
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
        Ok(Ok(service)) => Ok((service, started)),
        Ok(Err(err)) => Err((format!("HTTP MCP probe failed: {err}"), started.elapsed())),
        Err(_) => Err((
            format!(
                "Timed out after {}s waiting for MCP initialize response.",
                timeout.as_secs()
            ),
            started.elapsed(),
        )),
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

    #[test]
    fn stdio_inspect_collects_all_capabilities() {
        let script = r#"
while IFS= read -r line; do
  case "$line" in
    *'"method":"initialize"'*)
      id=$(printf '%s' "$line" | sed -n 's/.*"id":\([0-9]*\).*/\1/p')
      printf '{"jsonrpc":"2.0","id":%s,"result":{"protocolVersion":"2024-11-05","capabilities":{"tools":{"listChanged":true},"resources":{"subscribe":true},"prompts":{},"logging":{}},"serverInfo":{"name":"full-mcp","version":"2.3.4"},"instructions":"Use echo for testing."}}\n' "$id"
      ;;
    *'"method":"tools/list"'*)
      id=$(printf '%s' "$line" | sed -n 's/.*"id":\([0-9]*\).*/\1/p')
      printf '{"jsonrpc":"2.0","id":%s,"result":{"tools":[{"name":"echo","description":"Echo input text","inputSchema":{"type":"object","properties":{"text":{"type":"string","description":"Text to echo"}},"required":["text"]},"annotations":{"readOnlyHint":true}}]}}\n' "$id"
      ;;
    *'"method":"resources/list"'*)
      id=$(printf '%s' "$line" | sed -n 's/.*"id":\([0-9]*\).*/\1/p')
      printf '{"jsonrpc":"2.0","id":%s,"result":{"resources":[{"uri":"file:///README.md","name":"readme","description":"Project readme","mimeType":"text/markdown","size":128}]}}\n' "$id"
      ;;
    *'"method":"resources/templates/list"'*)
      id=$(printf '%s' "$line" | sed -n 's/.*"id":\([0-9]*\).*/\1/p')
      printf '{"jsonrpc":"2.0","id":%s,"result":{"resourceTemplates":[{"uriTemplate":"file:///{path}","name":"project-file","description":"Read a file","mimeType":"text/plain"}]}}\n' "$id"
      ;;
    *'"method":"prompts/list"'*)
      id=$(printf '%s' "$line" | sed -n 's/.*"id":\([0-9]*\).*/\1/p')
      printf '{"jsonrpc":"2.0","id":%s,"result":{"prompts":[{"name":"review","description":"Code review prompt","arguments":[{"name":"diff","description":"Unified diff","required":true},{"name":"focus","required":false}]}]}}\n' "$id"
      ;;
  esac
done
"#;
        let server = Server {
            name: Some("FullMock".into()),
            description: None,
            connection: Connection::Stdio {
                command: "sh".into(),
                args: vec!["-c".into(), script.into()],
                env: BTreeMap::new(),
            },
        };
        let report = inspect_server(&server, Duration::from_secs(5));
        assert!(report.ok, "expected ok, got: {}", report.message);
        assert_eq!(report.protocol_version.as_deref(), Some("2024-11-05"));
        assert_eq!(
            report.instructions.as_deref(),
            Some("Use echo for testing.")
        );
        let info = report.server_info.as_ref().expect("server_info present");
        assert_eq!(info.name, "full-mcp");
        assert_eq!(info.version, "2.3.4");
        assert!(report.capabilities.tools);
        assert!(report.capabilities.tools_list_changed);
        assert!(report.capabilities.resources);
        assert!(report.capabilities.resources_subscribe);
        assert!(report.capabilities.prompts);
        assert!(report.capabilities.logging);
        assert!(!report.capabilities.completions);

        assert_eq!(report.tools.len(), 1);
        assert_eq!(report.tools[0].name, "echo");
        assert_eq!(
            report.tools[0].description.as_deref(),
            Some("Echo input text")
        );
        assert_eq!(
            report.tools[0]
                .annotations
                .as_ref()
                .and_then(|a| a.read_only_hint),
            Some(true)
        );
        assert!(report.tools_error.is_none());

        assert_eq!(report.resources.len(), 1);
        assert_eq!(report.resources[0].uri, "file:///README.md");
        assert_eq!(report.resources[0].size, Some(128));
        assert!(report.resources_error.is_none());

        assert_eq!(report.resource_templates.len(), 1);
        assert_eq!(report.resource_templates[0].uri_template, "file:///{path}");
        assert!(report.resource_templates_error.is_none());

        assert_eq!(report.prompts.len(), 1);
        assert_eq!(report.prompts[0].name, "review");
        assert_eq!(report.prompts[0].arguments.len(), 2);
        assert!(report.prompts[0].arguments[0].required);
        assert!(!report.prompts[0].arguments[1].required);
        assert!(report.prompts_error.is_none());
    }

    #[test]
    fn stdio_inspect_ignores_method_not_found_for_resource_templates() {
        let script = r#"
while IFS= read -r line; do
  case "$line" in
    *'"method":"initialize"'*)
      id=$(printf '%s' "$line" | sed -n 's/.*"id":\([0-9]*\).*/\1/p')
      printf '{"jsonrpc":"2.0","id":%s,"result":{"protocolVersion":"2024-11-05","capabilities":{"resources":{}},"serverInfo":{"name":"res-mcp","version":"1.0.0"}}}\n' "$id"
      ;;
    *'"method":"resources/list"'*)
      id=$(printf '%s' "$line" | sed -n 's/.*"id":\([0-9]*\).*/\1/p')
      printf '{"jsonrpc":"2.0","id":%s,"result":{"resources":[]}}\n' "$id"
      ;;
    *'"method":"resources/templates/list"'*)
      id=$(printf '%s' "$line" | sed -n 's/.*"id":\([0-9]*\).*/\1/p')
      printf '{"jsonrpc":"2.0","id":%s,"error":{"code":-32601,"message":"Method not found"}}\n' "$id"
      ;;
  esac
done
"#;
        let server = Server {
            name: Some("ResMock".into()),
            description: None,
            connection: Connection::Stdio {
                command: "sh".into(),
                args: vec!["-c".into(), script.into()],
                env: BTreeMap::new(),
            },
        };
        let report = inspect_server(&server, Duration::from_secs(5));
        assert!(report.ok, "expected ok, got: {}", report.message);
        assert!(report.resource_templates.is_empty());
        assert!(report.resource_templates_error.is_none());
    }
}
