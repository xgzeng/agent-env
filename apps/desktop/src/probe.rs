//! Live MCP server connection probes for stdio and Streamable HTTP transports.

use std::collections::BTreeMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

use agent_env::mcp::registry::{Connection, Server};

const PROBE_TIMEOUT: Duration = Duration::from_secs(5);
const INITIALIZE_REQUEST: &str = r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2024-11-05","capabilities":{},"clientInfo":{"name":"agent-env","version":"0.2.0"}}}"#;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ProbeOutcome {
    pub ok: bool,
    pub message: String,
}

impl ProbeOutcome {
    fn ok(message: impl Into<String>) -> Self {
        Self {
            ok: true,
            message: message.into(),
        }
    }

    fn err(message: impl Into<String>) -> Self {
        Self {
            ok: false,
            message: message.into(),
        }
    }
}

pub(crate) fn check_server(server: &Server) -> ProbeOutcome {
    match &server.connection {
        Connection::Stdio { command, args, env } => probe_stdio(command, args, env),
        Connection::Http {
            url,
            bearer_token_env_var,
            header_env,
        } => probe_http(url, bearer_token_env_var.as_deref(), header_env),
    }
}

fn resolve_env_map(mapping: &BTreeMap<String, String>) -> Result<Vec<(String, String)>, Vec<String>> {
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

fn parse_mcp_jsonrpc(text: &str) -> Option<Result<String, String>> {
    let value: serde_json::Value = serde_json::from_str(text.trim()).ok()?;
    if value.get("jsonrpc").is_none() && value.get("result").is_none() && value.get("error").is_none()
    {
        return None;
    }
    if let Some(error) = value.get("error") {
        let msg = error
            .get("message")
            .and_then(|v| v.as_str())
            .unwrap_or("JSON-RPC error");
        return Some(Err(format!("Server error: {msg}")));
    }
    if let Some(result) = value.get("result") {
        let info = result.get("serverInfo");
        let name = info.and_then(|i| i.get("name")).and_then(|v| v.as_str());
        let version = info.and_then(|i| i.get("version")).and_then(|v| v.as_str());
        let label = match (name, version) {
            (Some(n), Some(v)) if !v.is_empty() => format!("{n} {v}"),
            (Some(n), _) => n.to_owned(),
            _ => "MCP server".to_owned(),
        };
        return Some(Ok(label));
    }
    None
}

fn probe_stdio(command: &str, args: &[String], env: &BTreeMap<String, String>) -> ProbeOutcome {
    let resolved_env = match resolve_env_map(env) {
        Ok(vars) => vars,
        Err(missing) => {
            return ProbeOutcome::err(format!(
                "Missing environment variable(s): {}",
                missing.join(", ")
            ));
        }
    };

    let started = Instant::now();
    let mut child = match Command::new(command)
        .args(args)
        .envs(resolved_env)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
    {
        Ok(child) => child,
        Err(err) => {
            return ProbeOutcome::err(format!("Failed to start `{command}`: {err}"));
        }
    };

    if let Some(mut stdin) = child.stdin.take() {
        let payload = format!("{INITIALIZE_REQUEST}\n");
        if let Err(err) = stdin.write_all(payload.as_bytes()).and_then(|_| stdin.flush()) {
            let _ = child.kill();
            let _ = child.wait();
            return ProbeOutcome::err(format!("Failed to write initialize request: {err}"));
        }
        // Keep stdin open briefly until response or drop cleanly? Dropping stdin can cause some
        // servers to exit after answering; reading stdout first while stdin is closed is fine
        // for one-shot initialize, or we can keep stdin alive in the channel scope.
        // We'll hold it in a variable until we finish reading stdout.
        let stdout = child.stdout.take();
        let stderr = child.stderr.take();
        let (tx, rx) = mpsc::channel();
        if let Some(stdout) = stdout {
            thread::spawn(move || {
                let reader = BufReader::new(stdout);
                for line in reader.lines().map_while(Result::ok) {
                    if let Some(parsed) = parse_mcp_jsonrpc(&line) {
                        let _ = tx.send(parsed);
                        return;
                    }
                }
            });
        }

        let outcome = match rx.recv_timeout(PROBE_TIMEOUT) {
            Ok(Ok(info)) => ProbeOutcome::ok(format!(
                "Connected · {info} ({} ms)",
                started.elapsed().as_millis()
            )),
            Ok(Err(err)) => ProbeOutcome::err(err),
            Err(mpsc::RecvTimeoutError::Timeout) => {
                ProbeOutcome::err("Timed out after 5s waiting for MCP initialize response.")
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                let mut err_text = String::new();
                if let Some(stderr) = stderr {
                    let _ = stderr.take(256).read_to_string(&mut err_text);
                }
                let snippet = err_text.trim();
                if snippet.is_empty() {
                    ProbeOutcome::err("Process exited before returning an MCP initialize response.")
                } else {
                    ProbeOutcome::err(format!("Process exited without MCP response: {snippet}"))
                }
            }
        };

        drop(stdin);
        let _ = child.kill();
        let _ = child.wait();
        return outcome;
    }

    let _ = child.kill();
    let _ = child.wait();
    ProbeOutcome::err("Unable to open stdin pipe for stdio server.")
}

fn curl_escape(value: &str) -> String {
    let mut out = String::with_capacity(value.len() + 2);
    out.push('"');
    for ch in value.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            other => out.push(other),
        }
    }
    out.push('"');
    out
}

fn probe_http(
    url: &str,
    bearer_env: Option<&str>,
    header_env: &BTreeMap<String, String>,
) -> ProbeOutcome {
    if !url.starts_with("http://") && !url.starts_with("https://") {
        return ProbeOutcome::err("Endpoint must start with http:// or https://.");
    }

    let mut missing = Vec::new();
    let bearer = bearer_env.and_then(|var| match std::env::var(var) {
        Ok(val) => Some(val),
        Err(_) => {
            missing.push(var.to_owned());
            None
        }
    });
    let headers = match resolve_env_map(header_env) {
        Ok(list) => list,
        Err(vars) => {
            missing.extend(vars);
            Vec::new()
        }
    };
    if !missing.is_empty() {
        return ProbeOutcome::err(format!(
            "Missing environment variable(s): {}",
            missing.join(", ")
        ));
    }

    let mut config = String::new();
    config.push_str(&format!("url = {}\n", curl_escape(url)));
    config.push_str("request = \"POST\"\n");
    config.push_str("header = \"Content-Type: application/json\"\n");
    config.push_str("header = \"Accept: application/json, text/event-stream\"\n");
    if let Some(token) = bearer {
        config.push_str(&format!(
            "header = {}\n",
            curl_escape(&format!("Authorization: Bearer {token}"))
        ));
    }
    for (name, val) in headers {
        config.push_str(&format!(
            "header = {}\n",
            curl_escape(&format!("{name}: {val}"))
        ));
    }
    config.push_str(&format!("data-raw = {}\n", curl_escape(INITIALIZE_REQUEST)));

    let started = Instant::now();
    let mut child = match Command::new("curl")
        .args([
            "--silent",
            "--show-error",
            "--max-time",
            "5",
            "--write-out",
            "\n%{http_code}",
            "--config",
            "-",
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
    {
        Ok(child) => child,
        Err(err) => return ProbeOutcome::err(format!("Failed to run curl: {err}")),
    };

    if let Some(mut stdin) = child.stdin.take() {
        let _ = stdin.write_all(config.as_bytes());
    }

    let output = match child.wait_with_output() {
        Ok(output) => output,
        Err(err) => return ProbeOutcome::err(format!("HTTP probe failed: {err}")),
    };

    let elapsed = started.elapsed().as_millis();
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        let msg = stderr.trim();
        return ProbeOutcome::err(if msg.is_empty() {
            "HTTP request failed.".to_owned()
        } else {
            format!("HTTP request failed: {msg}")
        });
    }

    let stdout = String::from_utf8_lossy(&output.stdout);
    let (body, status_str) = stdout.rsplit_once('\n').unwrap_or(("", stdout.trim()));
    let status: u16 = status_str.trim().parse().unwrap_or(0);

    if !(200..300).contains(&status) {
        return ProbeOutcome::err(format!("HTTP {status} ({elapsed} ms)"));
    }

    // Try direct JSON first, then SSE `data: {...}` lines.
    if let Some(parsed) = parse_mcp_jsonrpc(body) {
        return match parsed {
            Ok(info) => ProbeOutcome::ok(format!("Connected · HTTP {status} · {info} ({elapsed} ms)")),
            Err(err) => ProbeOutcome::err(err),
        };
    }
    for line in body.lines() {
        if let Some(data) = line.strip_prefix("data:")
            && let Some(parsed) = parse_mcp_jsonrpc(data)
        {
            return match parsed {
                Ok(info) => {
                    ProbeOutcome::ok(format!("Connected · HTTP {status} · {info} ({elapsed} ms)"))
                }
                Err(err) => ProbeOutcome::err(err),
            };
        }
    }

    ProbeOutcome::ok(format!("Reachable · HTTP {status} ({elapsed} ms)"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stdio_probe_succeeds_against_mock_mcp_server() {
        let server = Server {
            name: Some("Mock".into()),
            description: None,
            connection: Connection::Stdio {
                command: "sh".into(),
                args: vec![
                    "-c".into(),
                    r#"read line; printf '{"jsonrpc":"2.0","id":1,"result":{"serverInfo":{"name":"mock-mcp","version":"1.2.3"}}}\n'"#
                        .into(),
                ],
                env: BTreeMap::new(),
            },
        };
        let outcome = check_server(&server);
        assert!(outcome.ok, "expected ok, got: {}", outcome.message);
        assert!(outcome.message.contains("mock-mcp 1.2.3"), "{}", outcome.message);
    }

    #[test]
    fn stdio_probe_reports_missing_env_var() {
        let server = Server {
            name: Some("NeedsEnv".into()),
            description: None,
            connection: Connection::Stdio {
                command: "true".into(),
                args: vec![],
                env: [(
                    "CHILD_KEY".into(),
                    "AGENT_ENV_TEST_MISSING_VAR_9999".into(),
                )]
                .into(),
            },
        };
        let outcome = check_server(&server);
        assert!(!outcome.ok);
        assert!(
            outcome.message.contains("AGENT_ENV_TEST_MISSING_VAR_9999"),
            "{}",
            outcome.message
        );
    }
}
