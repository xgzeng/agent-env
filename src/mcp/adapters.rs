//! Semantic entry comparisons and targeted edits for native MCP configuration.

use std::collections::BTreeMap;
use std::fmt;
use std::path::PathBuf;

use serde_json::{Map, Value, json};
use toml_edit::{DocumentMut, Item, Table};

use crate::error::AppError;

use super::capabilities::{Capabilities, Mapping};
use super::journal::Fingerprint;
use super::paths::Target;
use super::registry::{Connection, Server, valid_id};

/// Details of an unavailable server-to-target mapping, with no credential values.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum UnsupportedMapping {
    /// The target's actual client behavior is still awaiting verification.
    #[error("this transport or credential mapping is unverified for the target and platform")]
    Unverified,
    /// The ID cannot be expressed as a native key by this client.
    #[error("the server ID uses unsupported characters")]
    ServerId,
    /// The target cannot forward an environment variable under a different name.
    #[error("renaming a forwarded stdio environment variable is unverified")]
    EnvironmentRename,
    /// The CLI has no verified mapping for explicit stdio environment references.
    #[error("stdio environment references are unsupported by the Antigravity CLI mapping")]
    AntigravityEnvironmentReference,
    /// The CLI has no verified mapping for HTTP authentication references.
    #[error("HTTP credential references are unsupported by the Antigravity CLI mapping")]
    AntigravityHttpReference,
    /// A typed registry entry cannot be represented in the native serialization.
    #[error("the connection cannot be serialized in the target format")]
    NativeRepresentation,
}

/// Renders a definition using mappings verified for the current platform.
///
/// # Errors
///
/// Refuses unknown target capabilities and unsupported IDs and reference shapes.
pub fn render_entry(
    target: Target,
    id: &str,
    server: &Server,
) -> Result<NativeEntry, UnsupportedMapping> {
    render_with_capabilities(target, id, server, Capabilities::for_target(target))
}

pub(crate) fn render_with_capabilities(
    target: Target,
    id: &str,
    server: &Server,
    capabilities: Capabilities,
) -> Result<NativeEntry, UnsupportedMapping> {
    use Mapping::{
        Http, HttpBearer, HttpBearerAndHeaders, HttpHeaders, Stdio, StdioIdentity, StdioRename,
    };

    if !valid_id(id) {
        return Err(UnsupportedMapping::ServerId);
    }
    let entry = render_candidate(target, &server.connection)?;
    let supports = |mapping| capabilities.mappings.contains(&mapping);
    let verified = match &server.connection {
        Connection::Stdio { env, .. } if env.is_empty() => supports(Stdio),
        Connection::Stdio { env, .. } => env.iter().all(|(dest, source)| {
            supports(if dest == source {
                StdioIdentity
            } else {
                StdioRename
            })
        }),
        Connection::Http {
            bearer_token_env_var,
            header_env,
            ..
        } => match (bearer_token_env_var.is_some(), !header_env.is_empty()) {
            (false, false) => supports(Http),
            (true, false) => supports(HttpBearer),
            (false, true) => supports(HttpHeaders),
            (true, true) => supports(HttpBearerAndHeaders),
        },
    };
    if !verified {
        return Err(UnsupportedMapping::Unverified);
    }
    Ok(entry)
}

fn render_candidate(
    target: Target,
    connection: &Connection,
) -> Result<NativeEntry, UnsupportedMapping> {
    let mut fields = Map::new();
    match connection {
        Connection::Stdio { command, args, env } => {
            if target == Target::Codex && env.iter().any(|(dest, source)| dest != source) {
                return Err(UnsupportedMapping::EnvironmentRename);
            }
            fields.insert("command".into(), json!(command));
            if !args.is_empty() {
                fields.insert("args".into(), json!(args));
            }
            if !env.is_empty() {
                match target {
                    Target::Codex => {
                        fields.insert("env_vars".into(), json!(env.keys().collect::<Vec<_>>()));
                    }
                    Target::ClaudeCode => {
                        let expanded: BTreeMap<_, _> = env
                            .iter()
                            .map(|(key, source)| (key, format!("${{{source}}}")))
                            .collect();
                        fields.insert("env".into(), json!(expanded));
                    }
                    Target::Antigravity => {
                        return Err(UnsupportedMapping::AntigravityEnvironmentReference);
                    }
                }
            }
        }
        Connection::Http {
            url,
            bearer_token_env_var,
            header_env,
        } => {
            if target == Target::ClaudeCode {
                fields.insert("type".into(), json!("http"));
            }
            let url_key = if target == Target::Antigravity {
                "serverUrl"
            } else {
                "url"
            };
            fields.insert(url_key.into(), json!(url));
            match target {
                Target::Codex => {
                    if let Some(name) = bearer_token_env_var {
                        fields.insert("bearer_token_env_var".into(), json!(name));
                    }
                    if !header_env.is_empty() {
                        fields.insert("env_http_headers".into(), json!(header_env));
                    }
                }
                Target::ClaudeCode => {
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
                Target::Antigravity if bearer_token_env_var.is_some() || !header_env.is_empty() => {
                    return Err(UnsupportedMapping::AntigravityHttpReference);
                }
                Target::Antigravity => (),
            }
        }
    }
    if target == Target::Codex {
        return match toml::Value::try_from(fields) {
            Ok(toml::Value::Table(fields)) => Ok(NativeEntry::Toml(fields)),
            _ => Err(UnsupportedMapping::NativeRepresentation),
        };
    }
    Ok(NativeEntry::Json(fields))
}

fn connection_key(target: Target, key: &str) -> bool {
    match target {
        Target::Codex => matches!(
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
        ),
        Target::ClaudeCode => matches!(
            key,
            "type"
                | "command"
                | "args"
                | "env"
                | "cwd"
                | "url"
                | "headers"
                | "headersHelper"
                | "oauth"
        ),
        Target::Antigravity => matches!(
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
        ),
    }
}

/// Parsed whole-entry data, with Debug output redacted.
#[derive(Clone, PartialEq)]
pub enum NativeEntry {
    /// Codex entry table, retaining native TOML value types.
    Toml(toml::Table),
    /// Claude Code or Antigravity entry object.
    Json(Map<String, Value>),
}

impl fmt::Debug for NativeEntry {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("NativeEntry { .. }")
    }
}

impl NativeEntry {
    /// Captures the complete native entry for adoption or recovery.
    ///
    /// # Errors
    ///
    /// Reports serialization failures without including a native value.
    pub fn fingerprint(&self, target: Target) -> Result<Fingerprint, AppError> {
        match self {
            Self::Toml(fields) => toml::to_string(fields)
                .map(|canonical| Fingerprint::from_bytes(canonical.as_bytes()))
                .map_err(|_| invalid(target, "entry cannot be fingerprinted")),
            Self::Json(fields) => Ok(Fingerprint::from_value(&Value::Object(fields.clone()))),
        }
    }

    /// Captures just the adapter-owned connection fields, including key presence.
    ///
    /// # Errors
    ///
    /// Reports serialization failures without including a native value.
    pub fn connection_fingerprint(&self, target: Target) -> Result<Fingerprint, AppError> {
        let fields = match self {
            Self::Toml(values) => Self::Toml(
                values
                    .iter()
                    .filter(|(key, _)| connection_key(target, key))
                    .map(|(key, value)| (key.clone(), value.clone()))
                    .collect(),
            ),
            Self::Json(values) => Self::Json(
                values
                    .iter()
                    .filter(|(key, _)| connection_key(target, key))
                    .map(|(key, value)| (key.clone(), value.clone()))
                    .collect(),
            ),
        };
        fields.fingerprint(target)
    }

    /// Names top-level extra fields that would be discarded by removal.
    #[must_use]
    pub fn unrelated_keys(&self, target: Target) -> Vec<String> {
        let unrelated = |key: &&String| !connection_key(target, key);
        match self {
            Self::Toml(fields) => fields.keys().filter(unrelated).cloned().collect(),
            Self::Json(fields) => fields.keys().filter(unrelated).cloned().collect(),
        }
    }
}

enum Document {
    Toml(DocumentMut),
    Json(Map<String, Value>),
}

/// Editable native configuration. Only the named server entry is changed by edits.
pub struct NativeConfig {
    target: Target,
    document: Document,
}

impl fmt::Debug for NativeConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("NativeConfig")
            .field("target", &self.target)
            .finish_non_exhaustive()
    }
}

impl NativeConfig {
    /// Parses native config bytes or creates an empty in-memory document when absent.
    ///
    /// # Errors
    ///
    /// Rejects invalid UTF-8, invalid syntax, and malformed server maps.
    pub fn parse(target: Target, bytes: Option<&[u8]>) -> Result<Self, AppError> {
        let document = match target {
            Target::Codex => {
                let text = std::str::from_utf8(bytes.unwrap_or_default())
                    .map_err(|_| invalid(target, "expected UTF-8 TOML"))?;
                Document::Toml(text.parse().map_err(|_| invalid(target, "invalid TOML"))?)
            }
            Target::ClaudeCode | Target::Antigravity => {
                let parsed = match bytes {
                    None => Map::new(),
                    Some(bytes) => match super::strict_json::parse(bytes) {
                        Ok(Value::Object(object)) => object,
                        _ => {
                            return Err(invalid(target, "expected a JSON object with unique keys"));
                        }
                    },
                };
                Document::Json(parsed)
            }
        };
        let config = Self { target, document };
        config.entries()?;
        Ok(config)
    }

    /// Extracts parsed server entries by ID without exposing raw source text.
    ///
    /// # Errors
    ///
    /// Rejects a server map or entry of the wrong structural type.
    pub fn entries(&self) -> Result<BTreeMap<String, NativeEntry>, AppError> {
        let invalid_map = || {
            invalid(
                self.target,
                "expected an object for the server map and each entry",
            )
        };
        match &self.document {
            Document::Toml(doc) => {
                let semantic: toml::Table = toml::from_str(&doc.to_string())
                    .map_err(|_| invalid(self.target, "invalid TOML"))?;
                semantic.get("mcp_servers").map_or_else(
                    || Ok(BTreeMap::new()),
                    |servers| {
                        servers
                            .as_table()
                            .ok_or_else(invalid_map)?
                            .iter()
                            .map(|(id, value)| {
                                let entry = value.as_table().ok_or_else(invalid_map)?;
                                Ok((id.clone(), NativeEntry::Toml(entry.clone())))
                            })
                            .collect()
                    },
                )
            }
            Document::Json(doc) => doc.get("mcpServers").map_or_else(
                || Ok(BTreeMap::new()),
                |servers| {
                    servers
                        .as_object()
                        .ok_or_else(invalid_map)?
                        .iter()
                        .map(|(id, value)| {
                            let entry = value.as_object().ok_or_else(invalid_map)?;
                            Ok((id.clone(), NativeEntry::Json(entry.clone())))
                        })
                        .collect()
                },
            ),
        }
    }

    /// Applies connection fields while preserving other fields of an existing entry.
    ///
    /// # Errors
    ///
    /// Reports mismatched formats or entries that cannot be represented in the document.
    pub fn update(&mut self, id: &str, desired: &NativeEntry) -> Result<(), AppError> {
        let invalid_entry = || invalid(self.target, "entry does not fit the native configuration");
        match (&mut self.document, desired) {
            (Document::Toml(doc), NativeEntry::Toml(fields)) => {
                let new_table = toml::to_string(fields)
                    .map_err(|_| invalid_entry())?
                    .parse::<DocumentMut>()
                    .map_err(|_| invalid_entry())?
                    .into_table();
                let servers = doc
                    .entry("mcp_servers")
                    .or_insert_with(|| {
                        let mut table = Table::new();
                        table.set_implicit(true);
                        Item::Table(table)
                    })
                    .as_table_like_mut()
                    .ok_or_else(invalid_entry)?;
                if let Some(entry) = servers.get_mut(id) {
                    let entry = entry.as_table_like_mut().ok_or_else(invalid_entry)?;
                    let old_keys: Vec<_> = entry
                        .iter()
                        .filter(|(key, _)| connection_key(self.target, key))
                        .map(|(key, _)| key.to_owned())
                        .collect();
                    for key in old_keys {
                        entry.remove(&key);
                    }
                    for (key, value) in new_table {
                        entry.insert(&key, value);
                    }
                } else {
                    servers.insert(id, Item::Table(new_table));
                }
            }
            (Document::Json(doc), NativeEntry::Json(fields)) => {
                let servers = doc
                    .entry("mcpServers")
                    .or_insert_with(|| json!({}))
                    .as_object_mut()
                    .ok_or_else(invalid_entry)?;
                let entry = servers
                    .entry(id)
                    .or_insert_with(|| json!({}))
                    .as_object_mut()
                    .ok_or_else(invalid_entry)?;
                entry.retain(|key, _| !connection_key(self.target, key));
                entry.extend(fields.clone());
            }
            _ => return Err(invalid_entry()),
        }
        Ok(())
    }

    /// Removes an entry from the in-memory document while leaving its file intact.
    pub fn remove(&mut self, id: &str) {
        match &mut self.document {
            Document::Toml(doc) => {
                if let Some(servers) = doc.get_mut("mcp_servers").and_then(Item::as_table_like_mut)
                {
                    servers.remove(id);
                }
            }
            Document::Json(doc) => {
                if let Some(servers) = doc.get_mut("mcpServers").and_then(Value::as_object_mut) {
                    servers.remove(id);
                }
            }
        }
    }

    /// Serializes the updated native file for the apply stage.
    ///
    /// # Errors
    ///
    /// Reports serialization failures without including configuration values.
    pub fn to_bytes(&self) -> Result<Vec<u8>, AppError> {
        match &self.document {
            Document::Toml(doc) => Ok(doc.to_string().into_bytes()),
            Document::Json(doc) => {
                let mut bytes = serde_json::to_vec_pretty(doc)
                    .map_err(|_| invalid(self.target, "configuration cannot be serialized"))?;
                bytes.push(b'\n');
                Ok(bytes)
            }
        }
    }
}

fn invalid(target: Target, reason: &'static str) -> AppError {
    AppError::InvalidMcpConfig {
        path: PathBuf::from(target.relative_path()),
        reason,
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::{NativeConfig, NativeEntry, Target, render_candidate};
    use crate::mcp::registry::Connection;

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
        let mut doc = NativeConfig::parse(Target::Codex, Some(input)).unwrap();
        let desired = render_candidate(
            Target::Codex,
            &Connection::Http {
                url: "https://example.test/mcp".into(),
                bearer_token_env_var: Some("NEW_REF".into()),
                header_env: Default::default(),
            },
        )
        .unwrap();
        doc.update("tools", &desired).unwrap();
        let output = String::from_utf8(doc.to_bytes().unwrap()).unwrap();
        assert!(output.contains("model = \"example\" # keep this inline comment"));
        assert!(output.contains("# keep the unmanaged server\n[mcp_servers.unmanaged]"));
        assert!(!output.contains("old-command"));
        assert!(!output.contains("OLD_REF"));

        let entry = doc.entries().unwrap().remove("tools").unwrap();
        assert_ne!(entry, desired);
        assert_eq!(entry.unrelated_keys(Target::Codex), ["approval"]);
        assert_eq!(
            entry.connection_fingerprint(Target::Codex).unwrap(),
            desired.connection_fingerprint(Target::Codex).unwrap()
        );
    }

    #[test]
    fn json_edits_preserve_other_entries_and_detect_added_connection_fields() {
        for target in [Target::ClaudeCode, Target::Antigravity] {
            let input = br#"{"feature":true,"mcpServers":{"example":{"command":"before","tools":{"x":true}},"other":{"command":"keep"}}}"#;
            let mut doc = NativeConfig::parse(target, Some(input)).unwrap();
            let baseline = doc.entries().unwrap().remove("example").unwrap();
            let NativeEntry::Json(mut changed) = baseline.clone() else {
                panic!("expected JSON native entry")
            };
            changed.insert(
                "headers".into(),
                json!({"Authorization": "literal-test-secret"}),
            );
            assert_ne!(
                baseline.connection_fingerprint(target).unwrap(),
                NativeEntry::Json(changed)
                    .connection_fingerprint(target)
                    .unwrap()
            );

            let desired = render_candidate(
                target,
                &Connection::Http {
                    url: "https://example.test/mcp".into(),
                    bearer_token_env_var: None,
                    header_env: Default::default(),
                },
            )
            .unwrap();
            doc.update("example", &desired).unwrap();
            assert_eq!(
                doc.entries().unwrap()["example"].unrelated_keys(target),
                ["tools"]
            );
            doc.remove("example");
            let output: serde_json::Value =
                serde_json::from_slice(&doc.to_bytes().unwrap()).unwrap();
            assert_eq!(
                output,
                json!({"feature":true,"mcpServers":{"other":{"command":"keep"}}})
            );
        }
    }

    #[test]
    fn native_parser_errors_hide_config_values() {
        for target in [Target::Codex, Target::ClaudeCode, Target::Antigravity] {
            let err = NativeConfig::parse(target, Some(b"{ fixture-secret")).unwrap_err();
            assert!(!err.to_string().contains("fixture-secret"));
            assert!(!format!("{err:?}").contains("fixture-secret"));
        }
    }

    #[test]
    fn json_refuses_duplicate_native_keys_instead_of_erasing_one_entry() {
        let duplicate = br#"{"mcpServers":{"one":{"command":"old"},"one":{"command":"other"}}}"#;
        for target in [Target::ClaudeCode, Target::Antigravity] {
            assert!(NativeConfig::parse(target, Some(duplicate)).is_err());
        }
    }
}
